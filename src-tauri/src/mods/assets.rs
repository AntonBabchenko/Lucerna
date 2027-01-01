//! Tracks resource packs and shaders installed into an instance, in
//! `<instance_root>/installed-assets.json`. Parallel to `installed.rs`
//! (mods) but simpler: no enable/disable, no dependency closure.
//!
//! Every read-modify-write of the file holds [`registry_lock`] — for the same
//! lost-update reason `installed.rs` does. Readers (`list_all`, `list`) do not
//! need it: the rename in `write_all` hands them a whole file.

use std::path::Path;

use tokio::fs;

use crate::error::Error;
use crate::mods::platform::{AssetListing, ContentKind, InstalledAsset, ModSource};
use crate::mods::registry_lock;

pub(crate) fn registry_path(instance_root: &Path) -> std::path::PathBuf {
    instance_root.join("installed-assets.json")
}

/// Guard the asset commands against non-asset `ContentKind`s.
///
/// The asset subsystem only manages resource packs and shaders. If `Mod`
/// reached these commands, `asset_dir(Mod)` resolves to `mods` — so an
/// uninstall would delete from `.minecraft/mods/` while the assets registry
/// (which never tracks mods) finds nothing, silently orphaning the mods
/// registry. `Plugin` is server-only content (a server's `runtime/plugins/`,
/// managed by the servers_runtime plugin fs module) — letting it through
/// would read/write `.minecraft/plugins/` in a CLIENT instance. We reject
/// both at the boundary.
///
/// Reuses [`Error::ModpackOverridesPathEscape`] (no new variant per the
/// bindings-freeze constraint): a rejected kind would route the asset
/// write/delete outside the resourcepacks/shaderpacks subtree the asset
/// commands are allowed to touch.
pub fn require_asset_kind(kind: ContentKind) -> Result<(), Error> {
    match kind {
        ContentKind::Mod => Err(Error::ModpackOverridesPathEscape {
            entry: "mods (asset commands accept resource packs and shaders only)".to_string(),
        }),
        ContentKind::Plugin => Err(Error::ModpackOverridesPathEscape {
            entry: "plugins (asset commands accept resource packs and shaders only)".to_string(),
        }),
        ContentKind::Datapack => Err(Error::ModpackOverridesPathEscape {
            entry: "datapacks (asset commands accept resource packs and shaders only)".to_string(),
        }),
        ContentKind::ResourcePack | ContentKind::Shader => Ok(()),
    }
}

fn io_err(path: &Path, e: std::io::Error) -> Error {
    Error::ModsInstancePath {
        path: path.display().to_string(),
        details: e.to_string(),
    }
}

pub async fn list_all(instance_root: &Path) -> Result<Vec<InstalledAsset>, Error> {
    let path = registry_path(instance_root);
    match fs::read(&path).await {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| Error::ModsDecode {
            platform: "installed-assets.json".into(),
            details: e.to_string(),
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(io_err(&path, e)),
    }
}

pub async fn list(instance_root: &Path, kind: ContentKind) -> Result<Vec<InstalledAsset>, Error> {
    Ok(list_all(instance_root)
        .await?
        .into_iter()
        .filter(|a| a.kind == kind)
        .collect())
}

async fn write_all(instance_root: &Path, items: &[InstalledAsset]) -> Result<(), Error> {
    let path = registry_path(instance_root);
    let json = serde_json::to_vec_pretty(items).map_err(|e| Error::ModsDecode {
        platform: "installed-assets.json".into(),
        details: e.to_string(),
    })?;
    // Atomic write (mirrors installed.rs): write to a temp file then rename
    // over the target, so a crash mid-write can't leave a truncated registry.
    // One fixed temp name is safe only because every caller holds
    // `registry_lock`; two unlocked writers would share it and one rename would
    // fail (`installed::WRITE_SEQ` records that incident).
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &json).await.map_err(|e| io_err(&tmp, e))?;
    fs::rename(&tmp, &path).await.map_err(|e| io_err(&path, e))
}

pub async fn add(instance_root: &Path, asset: InstalledAsset) -> Result<(), Error> {
    let _guard = registry_lock::lock(&registry_path(instance_root)).await;
    let mut items = list_all(instance_root).await?;
    items.retain(|a| !(a.kind == asset.kind && a.filename == asset.filename));
    items.push(asset);
    write_all(instance_root, &items).await
}

pub async fn remove(instance_root: &Path, kind: ContentKind, filename: &str) -> Result<(), Error> {
    let _guard = registry_lock::lock(&registry_path(instance_root)).await;
    let mut items = list_all(instance_root).await?;
    items.retain(|a| !(a.kind == kind && a.filename == filename));
    write_all(instance_root, &items).await
}

/// Repair rows whose `name` is a platform VERSION title instead of the pack's
/// project title. Every platform install before 2026-11 recorded
/// `ModVersion.name` — Modrinth's version title («26.2» for a project that
/// numbers its versions) or CurseForge's file display name.
///
/// The twin of [`crate::mods::installed::backfill_display_names`] over this
/// registry, with its contract: `resolve` maps `(source, project_id)` to a
/// project title from what the caller can read OFFLINE (the command layer
/// passes a cache-only resolver); only platform rows are offered — a manual
/// pack's file-derived name is all that is known about it; a resolved row is
/// overwritten unconditionally, the project summary being the authority on its
/// name; nothing is written when nothing changed.
///
/// The registry lock is not held across `resolve`, the caller's future: the
/// rows are re-read under it afterwards, so a row added meanwhile survives.
pub async fn backfill_display_names<F, Fut>(instance_root: &Path, resolve: F) -> Result<(), Error>
where
    F: FnOnce(Vec<(ModSource, String)>) -> Fut,
    Fut: std::future::Future<Output = std::collections::HashMap<(ModSource, String), String>>,
{
    let guard = registry_lock::lock(&registry_path(instance_root)).await;
    let items = list_all(instance_root).await?;
    drop(guard);
    // Deduplicated: a pack's resource and shader rows, or two files of one
    // project, are asked for once. Sorted for a deterministic resolver input.
    let mut wanted: Vec<(ModSource, String)> = items
        .into_iter()
        .filter_map(|a| Some((a.source?, a.project_id?)))
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();
    if wanted.is_empty() {
        return Ok(());
    }
    wanted.sort_by(|a, b| a.1.cmp(&b.1));
    let names = resolve(wanted).await;
    let _guard = registry_lock::lock(&registry_path(instance_root)).await;
    let mut items = list_all(instance_root).await?;
    if apply_display_names(&mut items, &names) {
        write_all(instance_root, &items).await?;
    }
    Ok(())
}

/// Pure half of [`backfill_display_names`]: names every platform row the
/// resolver answered for, and says whether any changed — the caller writes
/// only then, so a steady registry costs no write.
pub(crate) fn apply_display_names(
    items: &mut [InstalledAsset],
    names: &std::collections::HashMap<(ModSource, String), String>,
) -> bool {
    let mut changed = false;
    for a in items.iter_mut() {
        let (Some(source), Some(pid)) = (a.source, a.project_id.clone()) else {
            continue;
        };
        if let Some(name) = names.get(&(source, pid)) {
            if a.name != *name {
                a.name = name.clone();
                changed = true;
            }
        }
    }
    changed
}

/// The Installed list of one kind: the registry reconciled with the pack
/// folder, and the unpacked pack folders in it (`mods::asset_folder`).
///
/// `may_write` is whether the caller holds the instance's shared maintenance
/// claim. Without it nothing is reconciled — a pack update or a clone may be
/// swapping the folder's files, and dropping a row its rollback needs would
/// lose the pack's provenance — and `files` is the registry as it is.
///
/// The folder is read, and new zips hashed, under the registry lock, as mods
/// do: an install places its file before it adds its row, so a scan taken
/// outside the lock could see the row without the file and drop it.
pub async fn listing(
    instance_root: &Path,
    kind: ContentKind,
    may_write: bool,
) -> Result<AssetListing, Error> {
    use crate::mods::asset_folder;
    let dir = asset_folder::pack_dir(instance_root, kind);
    // Read before the assets registry lock: `get_pack_origin` takes the mods
    // registry's (the order `backfill_from_pack_origin_if_missing` keeps).
    // Could not tell → reconcile nothing this time, rather than persist pack
    // files as manual rows.
    let origin = if may_write {
        match crate::mods::installed::get_pack_origin(instance_root).await {
            Ok(origin) => Some(origin),
            Err(e) => {
                crate::diag!("assets: pack origin unreadable, folder not reconciled: {e}");
                None
            }
        }
    } else {
        None
    };
    let _guard = registry_lock::lock(&registry_path(instance_root)).await;
    let all = list_all(instance_root).await?;
    let Some(entries) = asset_folder::read_entries(&dir).await else {
        let files = all.into_iter().filter(|a| a.kind == kind).collect();
        return Ok(AssetListing {
            files,
            folders: None,
        });
    };
    let folders = Some(asset_folder::folder_packs(&dir, kind, &entries).await);
    let Some(origin) = origin else {
        let files = all.into_iter().filter(|a| a.kind == kind).collect();
        return Ok(AssetListing { files, folders });
    };
    let (this, other): (Vec<_>, Vec<_>) = all.into_iter().partition(|a| a.kind == kind);
    let matched = asset_folder::match_rows(this, &entries);
    let mut rows = matched.rows;
    let mut changed = matched.changed;
    for name in matched.adopt {
        let path = dir.join(&name);
        // Only a zip the game reads as a pack of this kind becomes a row: a
        // backup archive left in the folder is no pack, there or here.
        let probe = path.clone();
        match tokio::task::spawn_blocking(move || asset_folder::zip_is_pack(&probe, kind)).await {
            Ok(Ok(true)) => {}
            Ok(Ok(false)) => continue,
            Ok(Err(e)) => {
                crate::diag!(
                    "assets: could not tell whether {} is a pack: {e}",
                    path.display()
                );
                continue;
            }
            Err(join) => {
                crate::diag!(
                    "assets: pack check of {} did not run: {join}",
                    path.display()
                );
                continue;
            }
        }
        match crate::mods::txn::file_sha1(&path).await {
            Ok(Some(sha)) => {
                rows.push(adopted(kind, &name, &sha, origin.as_ref()));
                changed = true;
            }
            Ok(None) => {
                // Gone since the folder was read: the next listing sees the truth.
            }
            Err(e) => crate::diag!("assets: not adopting {}, unreadable: {e}", path.display()),
        }
    }
    if changed {
        let mut merged = other;
        merged.extend(rows.iter().cloned());
        if let Err(e) = write_all(instance_root, &merged).await {
            crate::diag!("assets: reconciled registry not saved, redone next listing: {e}");
        }
    }
    Ok(AssetListing {
        files: rows,
        folders,
    })
}

/// The row for a `.zip` found in the folder without one. A file the modpack
/// placed — its sha1 is a `pack_origin` file of this kind, which is how a pack
/// update installs packs, without a row — keeps the pack's provenance, as the
/// backfill gives it; any other is a manual row named after the file.
/// `installed_at` is when Lucerna first saw it.
fn adopted(
    kind: ContentKind,
    filename: &str,
    sha1: &str,
    origin: Option<&crate::mods::installed::PackOrigin>,
) -> InstalledAsset {
    let now = chrono::Utc::now().to_rfc3339();
    let from_pack = origin.and_then(|o| {
        o.files.iter().find(|f| {
            f.sha1.eq_ignore_ascii_case(sha1)
                && crate::mods::install::content_kind_for_install_path(&f.install_path)
                    == Some(kind)
        })
    });
    match from_pack {
        Some(f) => make_asset(
            kind,
            filename,
            sha1,
            Some(f.source),
            (!f.project_id.is_empty()).then(|| f.project_id.clone()),
            (!f.version_id.is_empty()).then(|| f.version_id.clone()),
            &f.name,
            now,
        ),
        None => make_asset(
            kind,
            filename,
            sha1,
            None,
            None,
            None,
            crate::mods::asset_folder::zip_stem(filename),
            now,
        ),
    }
}

/// Build an `InstalledAsset` for a file discovered during modpack import or the
/// backfill. `installed_at` is supplied by the caller (tests pass a fixed
/// value; production passes `chrono::Utc::now().to_rfc3339()`). `sha1` is
/// lowercased here so registry lookups stay case-insensitive.
#[allow(clippy::too_many_arguments)]
pub fn make_asset(
    kind: ContentKind,
    filename: &str,
    sha1: &str,
    source: Option<ModSource>,
    project_id: Option<String>,
    version_id: Option<String>,
    name: &str,
    installed_at: String,
) -> InstalledAsset {
    InstalledAsset {
        kind,
        filename: filename.to_string(),
        sha1: sha1.to_ascii_lowercase(),
        source,
        project_id,
        version_id,
        name: name.to_string(),
        version_number: None,
        installed_at,
    }
}

/// Seed `installed-assets.json` from the instance's `pack_origin` resource-pack
/// / shader files — but ONLY when the registry file does not yet exist. This
/// retro-fits instances imported before assets were tracked: their packs are on
/// disk and recorded in `pack_origin`, just never registered. Guarded on
/// "file absent" so it never resurrects assets the user later uninstalled (that
/// leaves a present-but-shorter registry, which this skips). Best-effort and
/// idempotent: after the first run the file exists and this no-ops.
///
/// Note: `installed_at` is stamped at backfill time, not the original import
/// time — `PackOrigin` carries no per-import timestamp, so retro-fitted assets
/// read as "installed now". Acceptable: the field only drives display/sort for
/// these older instances, not correctness.
///
/// "Absent" is decided twice: once unlocked, so every listing after the first
/// exits without queueing, and again under the registry lock right before the
/// write — an `add` that landed in between created the file, and seeding over
/// it would erase the asset it registered.
pub async fn backfill_from_pack_origin_if_missing(instance_root: &Path) -> Result<(), Error> {
    if !registry_absent(instance_root).await? {
        return Ok(()); // registry already exists — leave it untouched
    }
    // Read with NO asset guard held: `get_pack_origin` takes the mods
    // registry's lock, and holding both at once would create an order to keep.
    let Some(origin) = crate::mods::installed::get_pack_origin(instance_root).await? else {
        return Ok(()); // not a pack-imported instance
    };
    let mut items: Vec<InstalledAsset> = Vec::new();
    for f in &origin.files {
        let Some(kind) = crate::mods::install::content_kind_for_install_path(&f.install_path)
        else {
            continue;
        };
        items.push(make_asset(
            kind,
            &f.filename,
            &f.sha1,
            Some(f.source),
            (!f.project_id.is_empty()).then(|| f.project_id.clone()),
            (!f.version_id.is_empty()).then(|| f.version_id.clone()),
            &f.name,
            chrono::Utc::now().to_rfc3339(),
        ));
    }
    if items.is_empty() {
        return Ok(()); // nothing to seed — avoid writing an empty registry
    }
    let _guard = registry_lock::lock(&registry_path(instance_root)).await;
    if !registry_absent(instance_root).await? {
        return Ok(()); // an `add` created it since the check above — keep its row
    }
    write_all(instance_root, &items).await
}

/// Whether the registry file does not exist yet. Only `NotFound` counts as
/// absent: any other stat failure is an error, never a licence to seed over a
/// registry that could not be seen.
async fn registry_absent(instance_root: &Path) -> Result<bool, Error> {
    let path = registry_path(instance_root);
    match fs::metadata(&path).await {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(io_err(&path, e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(kind: ContentKind, filename: &str) -> InstalledAsset {
        InstalledAsset {
            kind,
            filename: filename.into(),
            sha1: "aa".into(),
            source: Some(ModSource::Modrinth),
            project_id: Some("p".into()),
            version_id: Some("v".into()),
            name: filename.into(),
            version_number: Some("1.0".into()),
            installed_at: "2026-06-04T00:00:00+00:00".into(),
        }
    }

    // ── display-name backfill ────────────────────────────────────────────

    type Names = std::collections::HashMap<(ModSource, String), String>;

    /// A platform row named after its version, as every install before the fix.
    fn versioned(filename: &str, project_id: &str, version_title: &str) -> InstalledAsset {
        InstalledAsset {
            project_id: Some(project_id.into()),
            name: version_title.into(),
            ..sample(ContentKind::ResourcePack, filename)
        }
    }

    fn manual(filename: &str) -> InstalledAsset {
        InstalledAsset {
            source: None,
            project_id: None,
            version_id: None,
            version_number: None,
            name: crate::mods::asset_folder::zip_stem(filename).to_string(),
            ..sample(ContentKind::ResourcePack, filename)
        }
    }

    async fn seed(root: &Path, rows: Vec<InstalledAsset>) {
        let _guard = registry_lock::lock(&registry_path(root)).await;
        write_all(root, &rows).await.unwrap();
    }

    fn name_of(rows: &[InstalledAsset], filename: &str) -> Option<String> {
        rows.iter()
            .find(|a| a.filename == filename)
            .map(|a| a.name.clone())
    }

    #[tokio::test]
    async fn backfill_names_a_platform_row_after_its_project() {
        let td = tempfile::tempdir().unwrap();
        seed(td.path(), vec![versioned("FBG.zip", "fbg", "26.2")]).await;

        backfill_display_names(td.path(), |wanted| async move {
            wanted
                .into_iter()
                .map(|k| (k, "Fast Better Grass".to_string()))
                .collect()
        })
        .await
        .unwrap();

        let after = list_all(td.path()).await.unwrap();
        assert_eq!(
            name_of(&after, "FBG.zip").as_deref(),
            Some("Fast Better Grass")
        );
    }

    /// A cold cache degrades to a no-op: never a worse name.
    #[tokio::test]
    async fn backfill_leaves_a_row_the_resolver_does_not_know() {
        let td = tempfile::tempdir().unwrap();
        seed(td.path(), vec![versioned("FBG.zip", "fbg", "26.2")]).await;

        backfill_display_names(td.path(), |_| async { Names::new() })
            .await
            .unwrap();

        let after = list_all(td.path()).await.unwrap();
        assert_eq!(name_of(&after, "FBG.zip").as_deref(), Some("26.2"));
    }

    /// A manual pack is never offered to the resolver — its file-derived name
    /// is all that is known — and the platform row beside it is, once.
    #[tokio::test]
    async fn backfill_asks_for_platform_rows_only_and_each_project_once() {
        let td = tempfile::tempdir().unwrap();
        let mut shader = versioned("FBG-shader.zip", "fbg", "26.2");
        shader.kind = ContentKind::Shader;
        seed(
            td.path(),
            vec![
                versioned("FBG.zip", "fbg", "26.2"),
                shader,
                manual("Mine.zip"),
            ],
        )
        .await;
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let rec = asked.clone();

        backfill_display_names(td.path(), |wanted| {
            rec.lock().unwrap().push(wanted.clone());
            async move {
                wanted
                    .into_iter()
                    .map(|k| (k, "Fast Better Grass".to_string()))
                    .collect()
            }
        })
        .await
        .unwrap();

        assert_eq!(
            asked.lock().unwrap().as_slice(),
            [vec![(ModSource::Modrinth, "fbg".to_string())]]
        );
        let after = list_all(td.path()).await.unwrap();
        assert_eq!(name_of(&after, "Mine.zip").as_deref(), Some("Mine"));
        assert_eq!(
            name_of(&after, "FBG-shader.zip").as_deref(),
            Some("Fast Better Grass"),
            "both kinds are repaired"
        );
    }

    /// Every Installed-list read runs this: a steady registry is not rewritten.
    #[tokio::test]
    async fn backfill_does_not_rewrite_an_unchanged_registry() {
        let td = tempfile::tempdir().unwrap();
        seed(
            td.path(),
            vec![versioned("FBG.zip", "fbg", "Fast Better Grass")],
        )
        .await;
        let path = registry_path(td.path());
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();

        backfill_display_names(td.path(), |wanted| async move {
            wanted
                .into_iter()
                .map(|k| (k, "Fast Better Grass".to_string()))
                .collect()
        })
        .await
        .unwrap();

        let after = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(before, after, "an unchanged registry must not be rewritten");
    }

    /// The resolver is the caller's future: the registry is not held across
    /// it, and a pack installed while it ran keeps its row.
    #[tokio::test]
    async fn backfill_keeps_a_row_added_while_the_resolver_ran() {
        let td = tempfile::tempdir().unwrap();
        let root = td.path();
        seed(root, vec![versioned("FBG.zip", "fbg", "26.2")]).await;

        let backfill = backfill_display_names(root, |wanted| async move {
            add(root, sample(ContentKind::Shader, "Late.zip"))
                .await
                .unwrap();
            wanted
                .into_iter()
                .map(|k| (k, "Fast Better Grass".to_string()))
                .collect::<Names>()
        });
        tokio::time::timeout(std::time::Duration::from_secs(10), backfill)
            .await
            .expect("backfill must not hold the registry across the resolver")
            .unwrap();

        let after = list_all(root).await.unwrap();
        assert_eq!(
            name_of(&after, "FBG.zip").as_deref(),
            Some("Fast Better Grass")
        );
        assert!(
            name_of(&after, "Late.zip").is_some(),
            "the row added while the resolver ran was erased"
        );
    }

    #[tokio::test]
    async fn add_list_remove_round_trip() {
        let td = tempfile::tempdir().unwrap();
        let root = td.path();
        add(root, sample(ContentKind::Shader, "BSL.zip"))
            .await
            .unwrap();
        add(root, sample(ContentKind::ResourcePack, "Faithful.zip"))
            .await
            .unwrap();
        let shaders = list(root, ContentKind::Shader).await.unwrap();
        assert_eq!(shaders.len(), 1);
        assert_eq!(shaders[0].filename, "BSL.zip");
        assert_eq!(list_all(root).await.unwrap().len(), 2);
        remove(root, ContentKind::Shader, "BSL.zip").await.unwrap();
        assert!(list(root, ContentKind::Shader).await.unwrap().is_empty());
        assert_eq!(
            list(root, ContentKind::ResourcePack).await.unwrap().len(),
            1
        );
    }

    #[tokio::test]
    async fn add_replaces_same_kind_and_filename() {
        let td = tempfile::tempdir().unwrap();
        let root = td.path();
        add(root, sample(ContentKind::Shader, "BSL.zip"))
            .await
            .unwrap();
        let mut updated = sample(ContentKind::Shader, "BSL.zip");
        updated.version_number = Some("2.0".into());
        add(root, updated).await.unwrap();
        let shaders = list(root, ContentKind::Shader).await.unwrap();
        assert_eq!(shaders.len(), 1);
        assert_eq!(shaders[0].version_number.as_deref(), Some("2.0"));
    }

    #[test]
    fn require_asset_kind_rejects_mod_accepts_assets() {
        assert!(matches!(
            require_asset_kind(ContentKind::Mod),
            Err(Error::ModpackOverridesPathEscape { .. })
        ));
        assert!(require_asset_kind(ContentKind::ResourcePack).is_ok());
        assert!(require_asset_kind(ContentKind::Shader).is_ok());
    }

    #[test]
    fn require_asset_kind_rejects_plugin() {
        // Plugins are server-only content (a server's runtime/plugins/, via
        // the servers_runtime plugin fs module) — a kind:"plugin" IPC payload
        // must never route an asset write/delete into a CLIENT instance's
        // .minecraft/plugins/.
        assert!(matches!(
            require_asset_kind(ContentKind::Plugin),
            Err(Error::ModpackOverridesPathEscape { .. })
        ));
    }

    #[test]
    fn require_asset_kind_rejects_datapack() {
        // This guard is the ONLY thing keeping Datapack away from `asset_dir`.
        // Both entry points into it — `asset_subpath` and
        // `safe_asset_remove_path` — are `pub` over an unconstrained
        // ContentKind, and the three l10n callers bypass this guard entirely
        // (they pass a hardcoded ResourcePack). So the `asset_dir` arm for
        // Datapack is unreachable by CONVENTION, not by construction, and this
        // test is the convention's only enforcement. A datapack's library lives
        // at the instance root and its real home is `saves/<world>/datapacks/`;
        // nothing about it belongs under `.minecraft/`.
        assert!(matches!(
            require_asset_kind(ContentKind::Datapack),
            Err(Error::ModpackOverridesPathEscape { .. })
        ));
    }

    #[tokio::test]
    async fn list_on_missing_file_is_empty() {
        let td = tempfile::tempdir().unwrap();
        assert!(list(td.path(), ContentKind::Shader)
            .await
            .unwrap()
            .is_empty());
    }

    #[test]
    fn make_asset_lowercases_sha_and_clears_version() {
        let a = make_asset(
            ContentKind::ResourcePack,
            "RP.zip",
            "AABBCC",
            Some(ModSource::Modrinth),
            Some("pid".into()),
            Some("vid".into()),
            "RP",
            "2026-06-12T00:00:00+00:00".into(),
        );
        assert_eq!(a.kind, ContentKind::ResourcePack);
        assert_eq!(a.sha1, "aabbcc");
        assert_eq!(a.version_number, None);
        assert_eq!(a.project_id.as_deref(), Some("pid"));
    }

    /// Record a pack origin holding one resource pack (`Faithful.zip`) and one
    /// mod jar — the shape an imported pack leaves before assets were tracked.
    async fn record_pack_origin_with_a_resource_pack(root: &Path) {
        use crate::mods::installed::{set_pack_origin, PackOrigin, PackOriginFile};
        use crate::mods::modpack::schema::EnvSupport;

        let rp = PackOriginFile {
            sha1: "AABB".into(),
            name: "Faithful.zip".into(),
            filename: "Faithful.zip".into(),
            install_path: "resourcepacks/Faithful.zip".into(),
            url: "https://cdn.modrinth.com/Faithful.zip".into(),
            size: 2048.0,
            project_id: "pid".into(),
            version_id: "vid".into(),
            env_client: EnvSupport::Required,
            source: ModSource::Modrinth,
        };
        let a_jar = PackOriginFile {
            install_path: "mods/sodium.jar".into(),
            filename: "sodium.jar".into(),
            name: "Sodium".into(),
            ..rp.clone()
        };
        set_pack_origin(
            root,
            PackOrigin {
                project_id: None,
                source: ModSource::Modrinth,
                project_name: "Pack".into(),
                version: "1.0".into(),
                files: vec![rp, a_jar],
                missing_mods: vec![],
                skipped_overrides: vec![],
                resolved_missing: vec![],
                manual_supplied: vec![],
                inert_loader_jars: vec![],
                share: None,
            },
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn backfill_seeds_assets_from_pack_origin_when_registry_absent() {
        let td = tempfile::tempdir().unwrap();
        let root = td.path();
        record_pack_origin_with_a_resource_pack(root).await;

        // Registry absent → backfill seeds only the resource pack.
        backfill_from_pack_origin_if_missing(root).await.unwrap();
        let rps = list(root, ContentKind::ResourcePack).await.unwrap();
        assert_eq!(rps.len(), 1);
        assert_eq!(rps[0].filename, "Faithful.zip");

        // Second run is a no-op (file now exists) and does not duplicate.
        backfill_from_pack_origin_if_missing(root).await.unwrap();
        assert_eq!(
            list(root, ContentKind::ResourcePack).await.unwrap().len(),
            1
        );
    }

    // ── concurrent read-modify-write ─────────────────────────────────────
    //
    // `add` / `remove` are read → mutate → write with `.await`s between, and
    // `join_all` polls every future to its first await before any finishes —
    // so without a lock they all read one snapshot and the last rename wins.

    /// Several resource packs and shaders installing into one instance at once.
    /// Every row must survive, and no writer may fail on a shared temp name.
    #[tokio::test]
    async fn concurrent_adds_keep_every_asset() {
        let td = tempfile::tempdir().unwrap();
        let root = td.path();
        let names: Vec<String> = (0..32).map(|i| format!("pack-{i:02}.zip")).collect();

        let results = futures_util::future::join_all(
            names
                .iter()
                .map(|n| add(root, sample(ContentKind::ResourcePack, n))),
        )
        .await;
        for r in &results {
            assert!(
                r.is_ok(),
                "concurrent add() must not fail: {:?}",
                r.as_ref().err()
            );
        }

        let mut kept: Vec<String> = list_all(root)
            .await
            .unwrap()
            .into_iter()
            .map(|a| a.filename)
            .collect();
        kept.sort();
        assert_eq!(kept, names, "a concurrent add erased another add's row");
    }

    /// The backfill decides "registry absent" and writes the whole file later.
    /// An asset installed in between was overwritten by the seeded list.
    #[tokio::test]
    async fn backfill_racing_an_add_keeps_the_added_asset() {
        let td = tempfile::tempdir().unwrap();
        let root = td.path();
        record_pack_origin_with_a_resource_pack(root).await;

        let (seeded, added) = tokio::join!(
            backfill_from_pack_origin_if_missing(root),
            add(root, sample(ContentKind::Shader, "BSL.zip")),
        );
        seeded.unwrap();
        added.unwrap();

        let all = list_all(root).await.unwrap();
        assert!(
            all.iter().any(|a| a.filename == "BSL.zip"),
            "the backfill erased an asset installed while it ran: {all:?}"
        );
    }

    // ── listing: the folder is the truth ─────────────────────────────────

    fn pack_dir(root: &Path, kind: ContentKind) -> std::path::PathBuf {
        crate::mods::asset_folder::pack_dir(root, kind)
    }

    fn put(root: &Path, kind: ContentKind, name: &str, bytes: &[u8]) {
        let d = pack_dir(root, kind);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(name), bytes).unwrap();
    }

    fn sha1_of(bytes: &[u8]) -> String {
        use sha1::Digest;
        hex::encode(sha1::Sha1::digest(bytes))
    }

    /// A zip holding `entries` (name, bytes) — what the folder needs for a file
    /// to count as a pack.
    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in entries {
            w.start_file(*name, opts).unwrap();
            w.write_all(bytes).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn resource_pack(tag: &str) -> Vec<u8> {
        zip_of(&[
            ("pack.mcmeta", tag.as_bytes()),
            ("assets/minecraft/x", b"x"),
        ])
    }

    #[tokio::test]
    async fn listing_adopts_a_hand_placed_zip_as_a_manual_row() {
        let td = tempfile::tempdir().unwrap();
        let bytes = resource_pack("mine");
        put(td.path(), ContentKind::ResourcePack, "Mine.zip", &bytes);
        let l = listing(td.path(), ContentKind::ResourcePack, true)
            .await
            .unwrap();
        assert_eq!(l.files.len(), 1);
        let a = &l.files[0];
        assert_eq!(a.filename, "Mine.zip");
        assert_eq!(a.name, "Mine");
        assert_eq!(a.source, None);
        assert_eq!(a.sha1, sha1_of(&bytes));
        // Persisted: a plain read sees it too.
        assert_eq!(
            list(td.path(), ContentKind::ResourcePack).await.unwrap(),
            l.files
        );
    }

    #[tokio::test]
    async fn listing_gives_a_pack_placed_zip_its_pack_origin() {
        let td = tempfile::tempdir().unwrap();
        record_pack_origin_with_a_resource_pack(td.path()).await;
        // A pack update places its packs without a registry row; the file's
        // bytes are the pack file's.
        let mut origin = crate::mods::installed::get_pack_origin(td.path())
            .await
            .unwrap()
            .unwrap();
        let bytes = resource_pack("faithful");
        origin.files[0].sha1 = sha1_of(&bytes).to_uppercase();
        crate::mods::installed::set_pack_origin(td.path(), origin)
            .await
            .unwrap();
        put(td.path(), ContentKind::ResourcePack, "Faithful.zip", &bytes);

        let l = listing(td.path(), ContentKind::ResourcePack, true)
            .await
            .unwrap();
        assert_eq!(l.files.len(), 1);
        let a = &l.files[0];
        assert_eq!(a.source, Some(ModSource::Modrinth));
        assert_eq!(a.project_id.as_deref(), Some("pid"));
        assert_eq!(a.version_id.as_deref(), Some("vid"));
        assert_eq!(a.name, "Faithful.zip");
    }

    #[tokio::test]
    async fn listing_adopts_only_zips_the_game_reads_as_packs() {
        let td = tempfile::tempdir().unwrap();
        // Not a zip at all, a zip without pack.mcmeta, and a shader without shaders/.
        put(
            td.path(),
            ContentKind::ResourcePack,
            "notes.zip",
            b"plain text",
        );
        let backup = zip_of(&[("world/level.dat", b"x")]);
        put(td.path(), ContentKind::ResourcePack, "backup.zip", &backup);
        let odd = zip_of(&[("readme.txt", b"x")]);
        put(td.path(), ContentKind::Shader, "Odd.zip", &odd);
        // A shader pack nested one folder down, as some are shipped.
        let bsl = zip_of(&[("BSL_v8/shaders/final.fsh", b"x")]);
        put(td.path(), ContentKind::Shader, "BSL.zip", &bsl);
        let r = listing(td.path(), ContentKind::ResourcePack, true)
            .await
            .unwrap();
        assert!(r.files.is_empty(), "no zip there is a resource pack");
        let s = listing(td.path(), ContentKind::Shader, true).await.unwrap();
        let names: Vec<_> = s.files.iter().map(|a| a.filename.as_str()).collect();
        assert_eq!(names, ["BSL.zip"]);
    }

    #[tokio::test]
    async fn listing_drops_a_row_whose_file_is_gone_and_keeps_the_other_kind() {
        let td = tempfile::tempdir().unwrap();
        add(td.path(), sample(ContentKind::ResourcePack, "Gone.zip"))
            .await
            .unwrap();
        add(td.path(), sample(ContentKind::Shader, "BSL.zip"))
            .await
            .unwrap();
        std::fs::create_dir_all(pack_dir(td.path(), ContentKind::ResourcePack)).unwrap();
        let l = listing(td.path(), ContentKind::ResourcePack, true)
            .await
            .unwrap();
        assert!(l.files.is_empty());
        assert_eq!(
            list(td.path(), ContentKind::Shader).await.unwrap().len(),
            1,
            "the other kind's rows are untouched"
        );
    }

    #[tokio::test]
    async fn listing_lists_folder_packs_by_the_games_rule_and_never_stores_them() {
        let td = tempfile::tempdir().unwrap();
        let rp = pack_dir(td.path(), ContentKind::ResourcePack);
        std::fs::create_dir_all(rp.join("Dev Pack")).unwrap();
        std::fs::write(rp.join("Dev Pack").join("pack.mcmeta"), b"{}").unwrap();
        std::fs::create_dir_all(rp.join("not a pack")).unwrap();
        let sh = pack_dir(td.path(), ContentKind::Shader);
        std::fs::create_dir_all(sh.join("MyShader").join("shaders")).unwrap();
        std::fs::create_dir_all(sh.join("Empty")).unwrap();
        std::fs::write(sh.join("BSL.zip.txt"), b"settings").unwrap();

        let r = listing(td.path(), ContentKind::ResourcePack, true)
            .await
            .unwrap();
        assert_eq!(r.folders, Some(vec!["Dev Pack".to_string()]));
        let s = listing(td.path(), ContentKind::Shader, true).await.unwrap();
        assert_eq!(s.folders, Some(vec!["MyShader".to_string()]));
        assert!(s.files.is_empty(), "a settings file is not a pack");
        assert!(
            list_all(td.path()).await.unwrap().is_empty(),
            "folders are never stored"
        );
    }

    #[tokio::test]
    async fn listing_without_the_claim_reconciles_nothing() {
        let td = tempfile::tempdir().unwrap();
        add(td.path(), sample(ContentKind::ResourcePack, "Gone.zip"))
            .await
            .unwrap();
        put(
            td.path(),
            ContentKind::ResourcePack,
            "New.zip",
            &resource_pack("n"),
        );
        let l = listing(td.path(), ContentKind::ResourcePack, false)
            .await
            .unwrap();
        assert_eq!(l.files.len(), 1, "no reconcile without the claim");
        assert_eq!(l.files[0].filename, "Gone.zip");
        assert_eq!(l.folders, Some(vec![]));
    }

    #[tokio::test]
    async fn a_missing_folder_drops_this_kinds_rows() {
        let td = tempfile::tempdir().unwrap();
        add(td.path(), sample(ContentKind::ResourcePack, "Gone.zip"))
            .await
            .unwrap();
        let l = listing(td.path(), ContentKind::ResourcePack, true)
            .await
            .unwrap();
        assert!(l.files.is_empty());
        assert_eq!(l.folders, Some(vec![]));
    }

    #[tokio::test]
    async fn a_steady_listing_does_not_rewrite_the_registry() {
        let td = tempfile::tempdir().unwrap();
        put(
            td.path(),
            ContentKind::ResourcePack,
            "A.zip",
            &resource_pack("a"),
        );
        listing(td.path(), ContentKind::ResourcePack, true)
            .await
            .unwrap();
        let path = registry_path(td.path());
        let before = std::fs::read(&path).unwrap();
        // Make the would-be rewrite observable: a rewrite restores the bytes.
        std::fs::write(&path, [before.as_slice(), b" "].concat()).unwrap();
        listing(td.path(), ContentKind::ResourcePack, true)
            .await
            .unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            [before.as_slice(), b" "].concat(),
            "nothing changed, so nothing was written"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_pack_folder_linked_to_nowhere_keeps_every_row() {
        let td = tempfile::tempdir().unwrap();
        add(td.path(), sample(ContentKind::ResourcePack, "Kept.zip"))
            .await
            .unwrap();
        let d = pack_dir(td.path(), ContentKind::ResourcePack);
        std::fs::create_dir_all(d.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(td.path().join("unmounted"), &d).unwrap();
        let l = listing(td.path(), ContentKind::ResourcePack, true)
            .await
            .unwrap();
        assert_eq!(
            l.folders, None,
            "a dangling link is could-not-tell, not empty"
        );
        assert_eq!(l.files.len(), 1);
        assert_eq!(
            list(td.path(), ContentKind::ResourcePack)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    /// A pack folder that cannot be listed is could-not-tell: every row stays
    /// and nothing is written. A file where the folder should be makes
    /// `read_dir` fail with something other than "not found" on every OS, with
    /// no permission games (those are platform primitives).
    #[tokio::test]
    async fn an_unreadable_folder_keeps_every_row() {
        let td = tempfile::tempdir().unwrap();
        add(td.path(), sample(ContentKind::ResourcePack, "Kept.zip"))
            .await
            .unwrap();
        let d = pack_dir(td.path(), ContentKind::ResourcePack);
        std::fs::create_dir_all(d.parent().unwrap()).unwrap();
        std::fs::write(&d, b"not a folder").unwrap();
        let l = listing(td.path(), ContentKind::ResourcePack, true)
            .await
            .unwrap();
        assert_eq!(l.folders, None, "could not tell, said as such");
        assert_eq!(l.files.len(), 1);
        assert_eq!(
            list(td.path(), ContentKind::ResourcePack)
                .await
                .unwrap()
                .len(),
            1
        );
    }
}
