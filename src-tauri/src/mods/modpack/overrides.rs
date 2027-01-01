//! Extract `overrides/` and (Modrinth-only) `client-overrides/` from a
//! modpack zip into `{instance_root}/.minecraft/`. Zip-slip-safe.

use std::collections::HashSet;
use std::io::{Cursor, Read};
use std::path::{Component, Path};

use sha1::{Digest, Sha1};
use tokio::fs;

use crate::error::Error;
use crate::mods::modpack::friend;
use crate::mods::modpack::schema::{SkipReason, SkippedOverride};

pub(crate) const PER_FILE_CAP: u64 = 200 * 1024 * 1024;
pub(crate) const AGGREGATE_CAP: u64 = 2 * 1024 * 1024 * 1024;

/// What `extract` produced: the bundled assets it wrote to disk, plus any
/// `overrides/` entries it deliberately skipped for exceeding the per-file
/// cap. Skipping (rather than aborting the whole import) keeps a single
/// oversized non-mod blob — e.g. a `.rar` an author left in `mods/`, which
/// Minecraft can't load — from killing an otherwise-valid pack install.
#[derive(Debug, Default)]
pub struct ExtractOutcome {
    pub extracted: Vec<ExtractedAsset>,
    pub skipped: Vec<SkippedOverride>,
}

/// What we keep about a zip entry once we've finished inspecting it.
/// Owns its bytes (or nothing, for a directory), so we can drop the
/// underlying non-`Send` `ZipFile<'_>` before doing async IO.
enum EntryKind {
    Dir,
    File(Vec<u8>),
    /// Over the per-file cap — recorded as skipped and NOT read into
    /// memory (so a zip-bomb's declared size never forces an allocation).
    Oversized(u64),
    /// Belongs to a world the instance already has — see
    /// [`ProtectedWorlds`]. Nothing is read or written.
    KeptWorld,
    /// A file the instance syncs with others — see [`SyncedFiles`]; its
    /// declared size. Nothing is read or written.
    Synced(u64),
}

/// A file the extractor placed under a tracked directory (`mods/`,
/// `resourcepacks/`, `shaderpacks/`). The orchestrator folds these into
/// `pack_origin.files` as bundled entries so the drawer badges them
/// "pack". `url` stays empty — the bytes came from inside the archive,
/// so Restore is not possible without re-importing.
#[derive(Debug, Clone)]
pub struct ExtractedAsset {
    pub install_path: String,
    pub filename: String,
    pub sha1: String,
    pub size: u64,
}

/// Which extracted files the orchestrator should record in pack_origin.
/// Bundled jars under `mods/`, plus top-level (single-segment) files
/// directly under `resourcepacks/` / `shaderpacks/` that are actually
/// loadable packs (`.zip` / `.zip.disabled`). A non-`.zip` file in those
/// dirs (e.g. a `.rar`/`.7z`/`.txt` download note an author bundled) is
/// extracted to disk but not itemised as that asset type. Folder-form
/// resourcepacks and bulk config trees are intentionally not itemised.
pub(crate) fn is_tracked_bundled_path(rel: &str) -> bool {
    if rel.starts_with("mods/") && (rel.ends_with(".jar") || rel.ends_with(".jar.disabled")) {
        return true;
    }
    let is_zip_pack = rel.ends_with(".zip") || rel.ends_with(".zip.disabled");
    for prefix in ["resourcepacks/", "shaderpacks/"] {
        if let Some(after) = rel.strip_prefix(prefix) {
            if !after.is_empty() && !after.contains('/') && is_zip_pack {
                return true;
            }
        }
    }
    false
}

/// Whether an archive path's first component names the game's `saves/`
/// folder, compared the way the filesystem will resolve the write: ASCII
/// case-insensitively (Windows and macOS fold `Saves`), and on Windows
/// without the trailing dots and spaces Win32 strips (`saves.` is `saves`).
fn names_saves(component: &str) -> bool {
    let name = if cfg!(windows) {
        component.trim_end_matches(['.', ' '])
    } else {
        component
    };
    name.eq_ignore_ascii_case("saves")
}

/// The `(saves, world)` components of a world-scoped override path, as the
/// archive spells them, or `None`. Read from path components rather than
/// split on `/`, so `saves//W/level.dat` is world `W` — exactly where the
/// write lands.
fn world_key(rel: &str) -> Option<(String, String)> {
    let mut parts = Path::new(rel).components().map_while(|c| match c {
        Component::Normal(s) => s.to_str(),
        _ => None,
    });
    let first = parts.next()?;
    let world = parts.next()?;
    names_saves(first).then(|| (first.to_string(), world.to_string()))
}

/// The shipped worlds an extraction must not write into: those that already
/// held something when the operation began. A played world is the player's,
/// not the pack's — writing the pack's `level.dat` and regions over it
/// reverts part of it and leaves a mixed world — so such a world is skipped
/// whole, while a missing one is restored in full.
///
/// The CALLER takes it, before the operation's first write, and hands it to
/// [`extract`]: a first import installs the index's files (which may land in
/// `saves/<world>/`) before it extracts the overrides, and a check made at
/// extraction time would mistake the world that import just started for the
/// player's. `Default` protects nothing.
#[derive(Debug, Default)]
pub struct ProtectedWorlds(HashSet<(String, String)>);

impl ProtectedWorlds {
    /// Which of the archive's shipped worlds already hold something under the
    /// instance's `.minecraft/`. An empty folder counts as missing: it holds
    /// nothing of the player's, and a failed earlier extraction can leave
    /// one behind. "Could not tell" protects the world — the restrictive
    /// answer — and the log says it was not checked.
    pub fn snapshot(bytes: &[u8], instance_root: &Path) -> Result<Self, Error> {
        let mut zip = open_archive(bytes)?;
        let mc_dir = instance_root.join(".minecraft");
        let mut seen = HashSet::new();
        let mut protected = HashSet::new();
        let mut kept: Vec<String> = vec![];
        for (_, rel) in work_list(&mut zip)? {
            let Some(key) = world_key(&rel) else {
                continue;
            };
            if !seen.insert(key.clone()) {
                continue;
            }
            let dir = mc_dir.join(&key.0).join(&key.1);
            match holds_something(&dir) {
                Ok(false) => {}
                Ok(true) => {
                    kept.push(format!("{}/{}", key.0, key.1));
                    protected.insert(key);
                }
                Err(e) => {
                    crate::diag!(
                        "[modpack::overrides] could not check {} ({e}); that world is left untouched",
                        dir.display()
                    );
                    protected.insert(key);
                }
            }
        }
        if !kept.is_empty() {
            kept.sort_unstable();
            crate::diag!(
                "[modpack::overrides] these worlds already exist and are left as they are: {}",
                kept.join(", ")
            );
        }
        Ok(Self(protected))
    }

    fn covers(&self, rel: &str) -> bool {
        world_key(rel).is_some_and(|key| self.0.contains(&key))
    }
}

/// The files a re-import leaves as they are because this instance shares them
/// with other instances (settings sync, spec 2026-10-15 §B8): the pack's copy
/// would replace the instance's own, then spread to every instance sharing it
/// at the next sync point. Each is recorded as skipped, with
/// [`SkipReason::Synced`]. Names are relative to `.minecraft/` and compared
/// ignoring ASCII case — on Windows and macOS `Servers.DAT` is the same file.
/// `Default` keeps nothing (a first import: its join applies afterwards).
#[derive(Debug, Default)]
pub struct SyncedFiles(Vec<&'static str>);

impl SyncedFiles {
    pub fn new(files: Vec<&'static str>) -> Self {
        Self(files)
    }

    pub(crate) fn covers(&self, rel: &str) -> bool {
        self.0.iter().any(|f| f.eq_ignore_ascii_case(rel))
    }
}

/// Whether `path` exists and is not an empty directory. `NotFound` is a real
/// "no"; any other failure is returned, never folded into either answer.
fn holds_something(path: &Path) -> std::io::Result<bool> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    if !meta.is_dir() {
        return Ok(true);
    }
    // An unreadable first entry still counts as something: restrictive.
    Ok(std::fs::read_dir(path)?.next().is_some())
}

pub(crate) fn open_archive(bytes: &[u8]) -> Result<zip::ZipArchive<Cursor<&[u8]>>, Error> {
    zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| Error::ModpackInvalidArchive {
        details: e.to_string(),
    })
}

/// Every `client-overrides/` then `overrides/` entry, as `(index, path
/// relative to .minecraft)`. An `overrides/` entry that a `client-overrides/`
/// entry also names is dropped, so the client one wins.
pub(crate) fn work_list(
    zip: &mut zip::ZipArchive<Cursor<&[u8]>>,
) -> Result<Vec<(usize, String)>, Error> {
    let mut work: Vec<(usize, String)> = vec![];
    let mut client_paths: HashSet<String> = Default::default();
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|e| Error::ModpackInvalidArchive {
            details: e.to_string(),
        })?;
        let name = crate::zip_entry::name(&entry).into_owned();
        if let Some(rel) = name.strip_prefix("client-overrides/") {
            if !rel.is_empty() {
                client_paths.insert(rel.to_string());
                work.push((i, rel.to_string()));
            }
        }
    }
    // overrides/ comes second so client-overrides/ wins on conflict.
    let mut overrides_work: Vec<(usize, String)> = vec![];
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|e| Error::ModpackInvalidArchive {
            details: e.to_string(),
        })?;
        let name = crate::zip_entry::name(&entry).into_owned();
        if let Some(rel) = name.strip_prefix("overrides/") {
            if !rel.is_empty() && !client_paths.contains(rel) {
                overrides_work.push((i, rel.to_string()));
            }
        }
    }
    work.extend(overrides_work);
    Ok(work)
}

/// Extract the archive's overrides into `instance_root/.minecraft/`, never
/// writing into a world `protected` names — take it with
/// [`ProtectedWorlds::snapshot`] before the operation's first write — nor
/// over a file `synced` names.
pub async fn extract<F: FnMut(u32, u32)>(
    bytes: &[u8],
    instance_root: &Path,
    protected: &ProtectedWorlds,
    synced: &SyncedFiles,
    mut on_progress: F,
) -> Result<ExtractOutcome, Error> {
    let mc_dir = instance_root.join(".minecraft");
    fs::create_dir_all(&mc_dir).await.map_err(|e| Error::Io {
        path: mc_dir.display().to_string(),
        details: e.to_string(),
    })?;
    let mc_dir_canon = crate::pathsafe::ResolvedPath::resolve(&mc_dir).map_err(|e| Error::Io {
        path: mc_dir.display().to_string(),
        details: e.to_string(),
    })?;

    let mut zip = open_archive(bytes)?;
    let mut work = work_list(&mut zip)?;
    // A friend's own Lucerna leaves these out; a file made otherwise could
    // still carry somebody's invite codes and passwords.
    if crate::zip_entry::names(&zip).any(|n| n == friend::format::ENTRY_NAME) {
        work.retain(|(_, rel)| !friend::is_connection_config(rel));
    }

    let total = work.len() as u32;
    on_progress(0, total);
    let mut aggregate: u64 = 0;
    let mut extracted: Vec<ExtractedAsset> = vec![];
    let mut skipped: Vec<SkippedOverride> = vec![];

    for (idx, (zip_idx, rel)) in work.into_iter().enumerate() {
        // Pull everything we need out of the `ZipFile` (non-`Send`,
        // borrows from `zip`) into owned values, then drop it BEFORE
        // any `.await`. The tokio fs/io ops below can therefore run
        // inside a `Send` future — needed by the Tauri command boundary.
        let kind: EntryKind = {
            let mut entry = zip
                .by_index(zip_idx)
                .map_err(|e| Error::ModpackInvalidArchive {
                    details: e.to_string(),
                })?;

            // Reject symlinks.
            if let Some(mode) = entry.unix_mode() {
                if mode & 0o170000 == 0o120000 {
                    return Err(Error::ModpackOverridesPathEscape { entry: rel });
                }
            }

            if !crate::mods::modpack::path_safety::is_safe_relative_path(&rel) {
                return Err(Error::ModpackOverridesPathEscape { entry: rel });
            }

            if protected.covers(&rel) {
                EntryKind::KeptWorld
            } else if synced.covers(&rel) {
                // The declared size, for display only: nothing is read.
                EntryKind::Synced(entry.size())
            } else if entry.is_dir() {
                EntryKind::Dir
            } else {
                // The declared `entry.size()` is attacker-controlled (central
                // directory field), so it is only a cheap early reject — never
                // the source of truth for the caps. Read the body through a
                // `take(PER_FILE_CAP + 1)` limiter and enforce the caps on the
                // ACTUAL bytes read.
                let declared = entry.size();
                if declared > PER_FILE_CAP {
                    // Declared oversize: skip without reading (so a zip-bomb's
                    // declared size never forces an allocation). An oversized
                    // override is an inert non-mod blob (MC loads `mods/*.jar`
                    // only); the rest of the pack installs and the user is told
                    // what was left out.
                    EntryKind::Oversized(declared)
                } else {
                    // Cap-bounded read: at most PER_FILE_CAP + 1 bytes. If the
                    // limiter yields more than PER_FILE_CAP the declared size
                    // lied — treat it as oversized (skip), matching the
                    // declared-oversize branch.
                    let mut buf = Vec::new();
                    let read = entry
                        .by_ref()
                        .take(PER_FILE_CAP + 1)
                        .read_to_end(&mut buf)
                        .map_err(|e| Error::Io {
                            path: rel.clone(),
                            details: e.to_string(),
                        })? as u64;
                    if read > PER_FILE_CAP {
                        EntryKind::Oversized(read)
                    } else {
                        // Debit the aggregate by the ACTUAL bytes, not the
                        // declared size, then enforce the aggregate cap.
                        aggregate = aggregate.saturating_add(read);
                        if aggregate > AGGREGATE_CAP {
                            return Err(Error::ModpackOverridesTooLarge {
                                entry: "<aggregate>".into(),
                                size: aggregate as f64,
                                cap: AGGREGATE_CAP as f64,
                            });
                        }
                        EntryKind::File(buf)
                    }
                }
            }
            // `entry` (ZipFile<'_>) goes out of scope here — no `.await`
            // beyond this point holds it.
        };

        let target = mc_dir.join(&rel);
        match kind {
            // Nothing written: the world is the player's — see
            // `ProtectedWorlds`.
            EntryKind::KeptWorld => {}
            EntryKind::Oversized(size) => {
                // Nothing written. Record it so the import surfaces a
                // non-fatal "skipped" note instead of failing.
                skipped.push(SkippedOverride {
                    path: rel,
                    size: size as f64,
                    reason: SkipReason::Size,
                });
            }
            // Nothing written: the instance keeps its own — see `SyncedFiles`.
            EntryKind::Synced(size) => {
                skipped.push(SkippedOverride {
                    path: rel,
                    size: size as f64,
                    reason: SkipReason::Synced,
                });
            }
            EntryKind::Dir => {
                fs::create_dir_all(&target).await.map_err(|e| Error::Io {
                    path: target.display().to_string(),
                    details: e.to_string(),
                })?;
            }
            EntryKind::File(buf) => {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).await.map_err(|e| Error::Io {
                        path: parent.display().to_string(),
                        details: e.to_string(),
                    })?;
                    let parent_canon =
                        crate::pathsafe::ResolvedPath::resolve(parent).map_err(|e| Error::Io {
                            path: parent.display().to_string(),
                            details: e.to_string(),
                        })?;
                    if !parent_canon.is_within(&mc_dir_canon) {
                        return Err(Error::ModpackOverridesPathEscape { entry: rel });
                    }
                }
                // Temp-then-rename, not `File::create`: re-importing pack files
                // extracts into an EXISTING instance, and an
                // `overrides/mods/*.jar` target may be a hardlink shared with
                // other instances — truncating it in place would corrupt that
                // mod everywhere. `place_bytes` also keeps the explicit flush a
                // tokio `File` needs (it does not flush on drop, which once
                // truncated overrides on Linux/macOS — the root of the
                // `extracts_normal_file` failure, and a real data bug).
                crate::mods::store::place_bytes(&target, &buf)
                    .await
                    .map_err(|e| Error::Io {
                        path: e.path.display().to_string(),
                        details: e.details(),
                    })?;

                if is_tracked_bundled_path(&rel) {
                    let filename = rel.rsplit('/').next().unwrap_or(&rel).to_string();
                    let sha1 = hex::encode(Sha1::digest(&buf));
                    extracted.push(ExtractedAsset {
                        install_path: rel.clone(),
                        filename,
                        sha1,
                        size: buf.len() as u64,
                    });
                }
            }
        }
        on_progress(idx as u32 + 1, total);
    }
    Ok(ExtractOutcome { extracted, skipped })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;

    fn make_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut w = zip::ZipWriter::new(Cursor::new(&mut buf));
            for (name, body) in files {
                w.start_file(*name, SimpleFileOptions::default()).unwrap();
                w.write_all(body).unwrap();
            }
            w.finish().unwrap();
        }
        buf
    }

    #[tokio::test]
    async fn a_friends_invite_codes_and_profiles_are_never_taken() {
        for (is_friends, taken) in [(true, false), (false, true)] {
            let mut files: Vec<(&str, &[u8])> = vec![
                ("overrides/config/E4all/profiles.json", b"secret"),
                ("overrides/config/foo.toml", b"k=v"),
            ];
            if is_friends {
                files.push(("lucerna-share.json", b"{}"));
            }
            let inst = TempDir::new().unwrap();
            extract(
                &make_zip(&files),
                inst.path(),
                &ProtectedWorlds::default(),
                &SyncedFiles::default(),
                |_, _| {},
            )
            .await
            .unwrap();
            let config = inst.path().join(".minecraft/config");
            assert!(config.join("foo.toml").exists());
            assert_eq!(config.join("E4all/profiles.json").exists(), taken);
        }
    }

    #[tokio::test]
    async fn extracts_normal_file() {
        let zip = make_zip(&[("overrides/config/foo.toml", b"k=v")]);
        let inst = TempDir::new().unwrap();
        extract(
            &zip,
            inst.path(),
            &ProtectedWorlds::default(),
            &SyncedFiles::default(),
            |_, _| {},
        )
        .await
        .unwrap();
        let target = inst.path().join(".minecraft/config/foo.toml");
        assert_eq!(tokio::fs::read(&target).await.unwrap(), b"k=v");
    }

    /// A data root long enough that `.minecraft` stays under Windows' MAX_PATH
    /// (260) while a pack's deep `config/` file passes it. Both paths must be
    /// resolved the same way for the inside-the-instance check: `dunce` keeps
    /// `\\?\` on the long one only, which once refused RLCraft on a 161-character
    /// root as an "escape". Red only on Windows, where the verbatim prefix
    /// exists; elsewhere it pins that the long path still extracts.
    #[tokio::test]
    async fn extracts_a_file_whose_parent_passes_max_path() {
        let deep = format!(
            "overrides/config/{}/{}/layout.json",
            "b".repeat(40),
            "c".repeat(40)
        );
        let zip = make_zip(&[(deep.as_str(), b"{}")]);
        let tmp = TempDir::new().unwrap();
        let inst = tmp.path().join("a".repeat(150));
        assert!(
            inst.join(".minecraft").as_os_str().len() < 260,
            "the root stays short"
        );
        extract(
            &zip,
            &inst,
            &ProtectedWorlds::default(),
            &SyncedFiles::default(),
            |_, _| {},
        )
        .await
        .expect("a long path inside the instance is not an escape");
        let target = inst.join(".minecraft").join(&deep["overrides/".len()..]);
        assert!(target.as_os_str().len() > 260, "the file's path is long");
        assert_eq!(tokio::fs::read(&target).await.unwrap(), b"{}");
    }

    #[tokio::test]
    async fn rejects_path_traversal() {
        let zip = make_zip(&[("overrides/../escape.txt", b"!")]);
        let inst = TempDir::new().unwrap();
        let r = extract(
            &zip,
            inst.path(),
            &ProtectedWorlds::default(),
            &SyncedFiles::default(),
            |_, _| {},
        )
        .await;
        assert!(matches!(r, Err(Error::ModpackOverridesPathEscape { .. })));
    }

    #[tokio::test]
    async fn rejects_absolute_path() {
        let zip = make_zip(&[("overrides//etc/passwd", b"!")]);
        let inst = TempDir::new().unwrap();
        let r = extract(
            &zip,
            inst.path(),
            &ProtectedWorlds::default(),
            &SyncedFiles::default(),
            |_, _| {},
        )
        .await;
        assert!(matches!(r, Err(Error::ModpackOverridesPathEscape { .. })));
    }

    #[tokio::test]
    async fn rejects_drive_letter() {
        let zip = make_zip(&[("overrides/C:/windows/system32.txt", b"!")]);
        let inst = TempDir::new().unwrap();
        let r = extract(
            &zip,
            inst.path(),
            &ProtectedWorlds::default(),
            &SyncedFiles::default(),
            |_, _| {},
        )
        .await;
        assert!(matches!(r, Err(Error::ModpackOverridesPathEscape { .. })));
    }

    #[tokio::test]
    async fn client_overrides_win_on_conflict() {
        let zip = make_zip(&[
            ("overrides/options.txt", b"from-overrides"),
            ("client-overrides/options.txt", b"from-client"),
        ]);
        let inst = TempDir::new().unwrap();
        extract(
            &zip,
            inst.path(),
            &ProtectedWorlds::default(),
            &SyncedFiles::default(),
            |_, _| {},
        )
        .await
        .unwrap();
        let bytes = tokio::fs::read(inst.path().join(".minecraft/options.txt"))
            .await
            .unwrap();
        assert_eq!(bytes, b"from-client");
    }

    #[tokio::test]
    async fn progress_callback_fires_total_then_each() {
        let zip = make_zip(&[("overrides/a.txt", b"a"), ("overrides/b.txt", b"b")]);
        let inst = TempDir::new().unwrap();
        let calls = std::sync::Mutex::new(vec![]);
        extract(
            &zip,
            inst.path(),
            &ProtectedWorlds::default(),
            &SyncedFiles::default(),
            |c, t| calls.lock().unwrap().push((c, t)),
        )
        .await
        .unwrap();
        let calls = calls.into_inner().unwrap();
        assert_eq!(calls[0], (0, 2));
        assert!(calls.iter().any(|p| *p == (1, 2)));
        assert!(calls.iter().any(|p| *p == (2, 2)));
    }

    // Symlink-mode entries (`mode & 0o170000 == 0o120000`) and aggregate
    // cap (`> 2 GiB`) branches are exercised in production by real
    // adversarial zips (created with Unix `zip`/`7z`) and by huge packs
    // respectively. They are not unit-tested here because:
    //   - `zip` 2.x's `SimpleFileOptions::unix_permissions` masks to `0o777`
    //     so the file-type bits (S_IFLNK) cannot be set via the safe API.
    //     Coverage would require hand-crafting raw central-directory bytes,
    //     which is out of scope for v1.
    //   - The aggregate cap test would need 11+ × 200 MiB entries (~80 s
    //     wall clock) without refactoring the caps to be parameters. Per-
    //     file cap is exercised below; the aggregate code path is a copy of
    //     the same pattern with `aggregate.saturating_add`.

    #[tokio::test]
    async fn returns_extracted_assets_for_mods_resourcepacks_shaders() {
        // extract() surfaces bundled jars under mods/, and TOP-LEVEL
        // files under resourcepacks/ and shaderpacks/. Folder-form
        // resourcepacks and bulk config files are extracted to disk but
        // NOT surfaced (not itemised in pack_origin).
        let zip = make_zip(&[
            ("overrides/mods/foo.jar", b"foo-bytes" as &[u8]),
            ("overrides/resourcepacks/RP.zip", b"rp-bytes" as &[u8]),
            ("overrides/shaderpacks/Sh.zip", b"sh-bytes" as &[u8]),
            ("overrides/resourcepacks/Folder/pack.mcmeta", b"{}" as &[u8]),
            ("overrides/config/foo.toml", b"k=v" as &[u8]),
            ("overrides/mods/notes.txt", b"not-a-jar" as &[u8]),
            // Non-loadable blobs an author left in the asset dirs: a .zip.txt
            // download note and a stray .txt. Extracted to disk, but NOT
            // itemised as a resourcepack/shader.
            (
                "overrides/shaderpacks/Sh.zip.txt",
                b"download here" as &[u8],
            ),
            ("overrides/resourcepacks/readme.txt", b"notes" as &[u8]),
        ]);
        let inst = TempDir::new().unwrap();
        let out = extract(
            &zip,
            inst.path(),
            &ProtectedWorlds::default(),
            &SyncedFiles::default(),
            |_, _| {},
        )
        .await
        .unwrap();
        let paths: std::collections::HashSet<&str> = out
            .extracted
            .iter()
            .map(|a| a.install_path.as_str())
            .collect();
        assert_eq!(
            paths,
            ["mods/foo.jar", "resourcepacks/RP.zip", "shaderpacks/Sh.zip"]
                .into_iter()
                .collect(),
            "got {:?}",
            out.extracted
        );
    }

    #[tokio::test]
    async fn per_file_cap_skips_oversized_does_not_abort() {
        // A pack with a normal mod jar PLUS one oversized blob (201 MiB,
        // > PER_FILE_CAP) — exactly the "mods.rar an author left in mods/"
        // shape. The oversized file must be skipped (recorded, not written)
        // while the normal file extracts; the import must NOT error.
        let mut buf = Vec::new();
        {
            let mut w = zip::ZipWriter::new(Cursor::new(&mut buf));
            w.start_file("overrides/mods/real.jar", SimpleFileOptions::default())
                .unwrap();
            w.write_all(b"real-mod-bytes").unwrap();
            w.start_file("overrides/mods/mods.rar", SimpleFileOptions::default())
                .unwrap();
            let block = vec![0u8; 1024 * 1024];
            for _ in 0..201 {
                w.write_all(&block).unwrap();
            }
            w.finish().unwrap();
        }
        let inst = TempDir::new().unwrap();
        let out = extract(
            &buf,
            inst.path(),
            &ProtectedWorlds::default(),
            &SyncedFiles::default(),
            |_, _| {},
        )
        .await
        .unwrap();

        // Normal jar extracted to disk and surfaced as a bundled asset.
        assert_eq!(
            tokio::fs::read(inst.path().join(".minecraft/mods/real.jar"))
                .await
                .unwrap(),
            b"real-mod-bytes"
        );
        assert!(out
            .extracted
            .iter()
            .any(|a| a.install_path == "mods/real.jar"));

        // Oversized blob skipped: recorded, never written to disk.
        assert_eq!(out.skipped.len(), 1);
        assert_eq!(out.skipped[0].path, "mods/mods.rar");
        assert!(out.skipped[0].size > PER_FILE_CAP as f64);
        assert!(
            !inst.path().join(".minecraft/mods/mods.rar").exists(),
            "oversized override must not be written"
        );
    }

    /// A played world `W` under the instance, holding `level.dat = USER`.
    fn played_world(inst: &TempDir) -> std::path::PathBuf {
        let world = inst.path().join(".minecraft/saves/W");
        std::fs::create_dir_all(&world).unwrap();
        std::fs::write(world.join("level.dat"), b"USER").unwrap();
        world
    }

    /// Snapshot, then extract — the order both real callers use.
    async fn snapshot_and_extract(zip: &[u8], inst: &TempDir) -> Result<ExtractOutcome, Error> {
        let protected = ProtectedWorlds::snapshot(zip, inst.path()).unwrap();
        extract(
            zip,
            inst.path(),
            &protected,
            &SyncedFiles::default(),
            |_, _| {},
        )
        .await
    }

    #[tokio::test]
    async fn an_existing_world_is_never_written() {
        // "Re-import pack files" extracts into an instance the user has
        // played. A pack shipping saves/W/ used to overwrite the player's
        // level.dat and the regions it shipped, reverting part of the world.
        let inst = TempDir::new().unwrap();
        let world = played_world(&inst);
        let zip = make_zip(&[
            ("overrides/saves/W/level.dat", b"PACK" as &[u8]),
            (
                "overrides/saves/W/region/r.0.0.mca",
                b"PACK-REGION" as &[u8],
            ),
            ("overrides/config/a.toml", b"k=v" as &[u8]),
        ]);
        snapshot_and_extract(&zip, &inst).await.unwrap();
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), b"USER");
        assert!(
            !world.join("region").exists(),
            "no part of the shipped world may be mixed into the player's"
        );
        assert_eq!(
            std::fs::read(inst.path().join(".minecraft/config/a.toml")).unwrap(),
            b"k=v",
            "files outside saves/ are still restored"
        );
    }

    #[tokio::test]
    async fn a_missing_world_is_restored_whole() {
        // The existence check is taken once, before anything is written: a
        // per-file check would see the folder this extraction just created
        // and drop the rest of the shipped world.
        let inst = TempDir::new().unwrap();
        let zip = make_zip(&[
            ("overrides/saves/N/level.dat", b"PACK" as &[u8]),
            (
                "overrides/saves/N/region/r.0.0.mca",
                b"PACK-REGION" as &[u8],
            ),
        ]);
        snapshot_and_extract(&zip, &inst).await.unwrap();
        let world = inst.path().join(".minecraft/saves/N");
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), b"PACK");
        assert_eq!(
            std::fs::read(world.join("region/r.0.0.mca")).unwrap(),
            b"PACK-REGION"
        );
    }

    #[tokio::test]
    async fn a_world_the_same_import_started_is_still_written() {
        // A first import installs the index's files BEFORE it extracts the
        // overrides, and an index file may land in saves/W/. The snapshot
        // is taken before that write, so W is still the pack's to fill.
        let inst = TempDir::new().unwrap();
        let zip = make_zip(&[("overrides/saves/W/level.dat", b"PACK" as &[u8])]);
        let protected = ProtectedWorlds::snapshot(&zip, inst.path()).unwrap();
        let from_index = inst.path().join(".minecraft/saves/W/datapacks");
        std::fs::create_dir_all(&from_index).unwrap();
        std::fs::write(from_index.join("dp.zip"), b"index file").unwrap();

        extract(
            &zip,
            inst.path(),
            &protected,
            &SyncedFiles::default(),
            |_, _| {},
        )
        .await
        .unwrap();

        assert_eq!(
            std::fs::read(inst.path().join(".minecraft/saves/W/level.dat")).unwrap(),
            b"PACK"
        );
    }

    #[tokio::test]
    async fn an_empty_world_folder_counts_as_missing() {
        // A failed earlier extraction can leave saves/W/ behind with nothing
        // in it. Nothing of the player's is there, so the world is restored.
        let inst = TempDir::new().unwrap();
        std::fs::create_dir_all(inst.path().join(".minecraft/saves/W")).unwrap();
        let zip = make_zip(&[("overrides/saves/W/level.dat", b"PACK" as &[u8])]);
        snapshot_and_extract(&zip, &inst).await.unwrap();
        assert_eq!(
            std::fs::read(inst.path().join(".minecraft/saves/W/level.dat")).unwrap(),
            b"PACK"
        );
    }

    #[tokio::test]
    async fn other_spellings_of_a_played_world_are_kept_too() {
        // client-overrides/ and a doubled separator both land in saves/W/;
        // the world is recognised by where the write resolves, not by how
        // the archive happens to spell it.
        let inst = TempDir::new().unwrap();
        let world = played_world(&inst);
        let zip = make_zip(&[
            ("overrides/saves//W/level.dat", b"PACK" as &[u8]),
            ("client-overrides/saves/W/icon.png", b"PACK-ICON" as &[u8]),
        ]);
        snapshot_and_extract(&zip, &inst).await.unwrap();
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), b"USER");
        assert!(!world.join("icon.png").exists());
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[tokio::test]
    async fn a_case_variant_of_saves_is_kept_where_the_filesystem_folds_case() {
        let inst = TempDir::new().unwrap();
        let world = played_world(&inst);
        let zip = make_zip(&[("overrides/Saves/W/level.dat", b"PACK" as &[u8])]);
        snapshot_and_extract(&zip, &inst).await.unwrap();
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), b"USER");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_trailing_dot_spelling_of_saves_is_kept_on_windows() {
        // Win32 strips a trailing dot from a path segment: saves./W is saves/W.
        let inst = TempDir::new().unwrap();
        let world = played_world(&inst);
        let zip = make_zip(&[("overrides/saves./W/level.dat", b"PACK" as &[u8])]);
        snapshot_and_extract(&zip, &inst).await.unwrap();
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), b"USER");
    }

    #[tokio::test]
    async fn a_path_escape_inside_a_kept_world_is_still_rejected() {
        // Skipping a kept world must not skip the safety check: a hostile
        // entry is an error, not a silently ignored file.
        let inst = TempDir::new().unwrap();
        played_world(&inst);
        let zip = make_zip(&[("overrides/saves/W/../../../escape.txt", b"!" as &[u8])]);
        let r = snapshot_and_extract(&zip, &inst).await;
        assert!(matches!(r, Err(Error::ModpackOverridesPathEscape { .. })));
    }

    #[tokio::test]
    async fn a_synced_file_is_left_as_it_is_and_recorded_as_synced() {
        let inst = TempDir::new().unwrap();
        let mc = inst.path().join(".minecraft");
        std::fs::create_dir_all(&mc).unwrap();
        std::fs::write(mc.join("servers.dat"), b"MINE").unwrap();
        let zip = make_zip(&[
            ("overrides/servers.dat", b"PACK" as &[u8]),
            ("client-overrides/Command_History.TXT", b"/pack"),
            ("overrides/config/a.toml", b"k=v"),
        ]);
        let synced = SyncedFiles::new(vec!["servers.dat", "command_history.txt"]);
        let out = extract(
            &zip,
            inst.path(),
            &ProtectedWorlds::default(),
            &synced,
            |_, _| {},
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(mc.join("servers.dat")).unwrap(), b"MINE");
        assert!(!mc.join("Command_History.TXT").exists());
        assert_eq!(std::fs::read(mc.join("config/a.toml")).unwrap(), b"k=v");
        let mut rows: Vec<(String, SkipReason)> = out
            .skipped
            .into_iter()
            .map(|s| (s.path, s.reason))
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            rows,
            [
                ("Command_History.TXT".to_string(), SkipReason::Synced),
                ("servers.dat".to_string(), SkipReason::Synced),
            ]
        );
    }
}
