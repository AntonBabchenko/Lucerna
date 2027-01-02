//! Single-mod install pipeline:
//! resolve instance → fetch ModVersion → cache lookup → cold path →
//! verify SHA-1 → copy into `{instance}/.minecraft/mods/` → record
//! in `{instance}/lucerna/installed-mods.json`.

use std::path::Path;

use chrono::Utc;
use sha1::{Digest, Sha1};
use tokio::fs;

use crate::error::Error;
use crate::mods::cache;
use crate::mods::installed;
use crate::mods::platform::*;

/// Outcome of installing one mod. Callers can chain events off these.
#[derive(Debug)]
pub struct Installed {
    pub sha1: String,
    pub filename: String,
    pub name: String,
    /// `None` when the destination already held a byte-identical jar and no
    /// store call was made — distinct from `Copied`, which means a real
    /// hardlink attempt fell back to a copy.
    pub placement: Option<crate::mods::store::Placement>,
    /// Whether the bytes were fetched fresh; comes from `fetch_to_cache`.
    pub fetched: crate::tasks::Fetched,
    pub source: crate::mods::platform::ModSource,
}

/// Outcome of `update_one`: the new primary install, the required-
/// dependency installs that ran, and the SHA-1 of the old jar removed.
#[derive(Debug)]
pub struct UpdateOutcome {
    pub primary: Installed,
    pub deps: Vec<Installed>,
    pub removed_sha1: String,
}

/// Progress emitter — caller supplies the function that turns a
/// progress tick into a Tauri event. Lets us unit-test the pipeline
/// without depending on `tauri::AppHandle`.
pub type ProgressFn = Box<dyn Fn(ModInstallPhase, u64, Option<u64>) + Send + Sync>;

/// Coarse-grained phase for a single mod install tick. Named with the
/// `Mod-` prefix at the type level (not just via `#[specta(rename)]`)
/// because the bindings exporter dedupes on the Rust type name and
/// `versions::install::InstallPhase` already owns the short name.
#[derive(Debug, Clone, Copy, serde::Serialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ModInstallPhase {
    Downloading,
    Verifying,
    Copying,
}

/// Per-tick IPC payload bundled over a `Channel<ProgressTick>`. Carries
/// the same shape as the internal `ProgressFn` callback, but converted
/// to `f64` (specta forbids BigInt-style `u64` exports). Used by the
/// modpack import command to forward per-mod ticks to the UI without
/// allocating an Event variant per modpack import session.
#[derive(Debug, Clone, Copy, serde::Serialize, specta::Type)]
pub struct ProgressTick {
    pub phase: ModInstallPhase,
    pub current: f64,
    pub total: Option<f64>,
}

/// Shared "N of M items" counter for a multi-item install operation
/// (`install_batch`, `update_one`). Exists because `ProgressFn` cannot carry
/// an item index without widening its signature — and `ProgressFn` has ~15
/// construction sites across the mods pipeline, so that widening is a large
/// blast radius for one feature. Instead, the loop that owns the item list
/// (and therefore knows the total and which item is current) writes here;
/// the command-layer `ProgressFn` closure only reads a snapshot on every
/// tick and stamps it onto the emitted event.
///
/// `total` stays `0` until the owning loop knows the full item count — e.g.
/// manifest-extra candidates in `mods_install_with_deps` are downloaded
/// before `install_seq` is assembled, so their ticks read `0/0` honestly
/// rather than a fabricated count.
///
/// Only the cache-warm pass (Downloading/Verifying) advances `current` — see
/// `install_batch` and `update_one` for why. `AtomicU32` (not `Cell`) because
/// the containing `ProgressFn` closure is `Send + Sync + 'static`, so the
/// count must tolerate being read from that bound; `Relaxed` ordering is
/// enough because every write happens-before its corresponding `progress()`
/// call in the same sequential async task — there is no cross-thread race to
/// guard against, only a display value to snapshot.
#[derive(Debug, Default)]
pub struct ProgressCount {
    pub current: std::sync::atomic::AtomicU32,
    pub total: std::sync::atomic::AtomicU32,
}

impl ProgressCount {
    /// Snapshot `(current, total)` for one progress tick.
    pub fn snapshot(&self) -> (u32, u32) {
        use std::sync::atomic::Ordering::Relaxed;
        (self.current.load(Relaxed), self.total.load(Relaxed))
    }
}

/// Where the cached bytes came from, plus the path they landed at.
///
/// The `fetched` flag is only correct AT THIS LAYER: `install_batch` warms the
/// cache before `install_one` runs, so a caller that re-derives it later always
/// sees a hit.
#[derive(Debug)]
pub(crate) struct Fetch {
    pub path: std::path::PathBuf,
    pub fetched: crate::tasks::Fetched,
}

/// Ensure the file with content-hash `sha` (lowercase hex) is present in
/// the shared content-addressed cache. Cache hit: returns the cached
/// path immediately. Cache miss: streams the file through the audited
/// chokepoint, SHA-verifies it, and promotes it into the cache. Shared
/// by `install_one` and `install_asset`.
pub(crate) async fn fetch_to_cache(
    data_dir: &Path,
    url: &str,
    sha: &str,
    size: f64,
    initiator: &str,
    progress: &ProgressFn,
) -> Result<Fetch, Error> {
    // No-TOFU (Principle B.6): refuse to install a file whose integrity we cannot
    // verify, before any I/O. Mirrors install_asset's guard so the invariant holds
    // at the sink, not only on the summary-formation path. An empty expected hash
    // would otherwise skip verification in download_inner.
    if sha.trim().is_empty() {
        return Err(Error::ModsSha1Unavailable);
    }
    let cached = cache::verify_or_evict(data_dir, sha).await?;
    let cached_path = cache::cache_path_for(data_dir, sha);
    let fetched = if cached {
        crate::tasks::Fetched::Cached
    } else {
        crate::tasks::Fetched::Downloaded
    };
    if !cached {
        let tmp = cached_path.with_extension("tmp");
        // download_inner verifies SHA-1 internally, deletes the partial
        // on mismatch, and creates tmp's parent (the cache root).
        crate::network::download::download_inner(
            url,
            &tmp,
            crate::network::download::Checksum::Sha1(sha.to_string()),
            initiator,
            |dp| {
                progress(
                    ModInstallPhase::Downloading,
                    dp.bytes_done as u64,
                    dp.bytes_total.map(|t| t as u64),
                );
            },
        )
        .await
        .map_err(|e| match e {
            Error::HashMismatch { expected, got, .. } => Error::ModsSha1Mismatch { expected, got },
            Error::Io { path, details } => Error::ModsCacheIo {
                details: format!("{path}: {details}"),
            },
            Error::Network {
                url,
                failure,
                details,
            } => Error::ModsNetwork {
                url,
                failure,
                details,
            },
            other => other,
        })?;
        progress(ModInstallPhase::Verifying, size as u64, Some(size as u64));
        fs::rename(&tmp, &cached_path)
            .await
            .map_err(|e| Error::ModsCacheIo {
                details: e.to_string(),
            })?;
    }
    Ok(Fetch {
        path: cached_path,
        fetched,
    })
}

/// Download an md5-only file (ATLauncher server/direct mods), verifying the
/// supplied md5, then promote it into the sha1-keyed content cache under the
/// sha1 computed over the same bytes. Returns `(cache_path, computed_sha1)`.
///
/// Unlike `fetch_to_cache`, the cache key is not known up front — it is the
/// sha1 the download returns. So this always downloads to a temp, verifies
/// md5, then renames into the cache under the computed sha1 (a no-op cost if
/// the sha1 already happens to be cached, which is fine).
pub(crate) async fn fetch_to_cache_md5(
    data_dir: &Path,
    url: &str,
    md5_hex: &str,
    size: f64,
    initiator: &str,
    progress: &ProgressFn,
) -> Result<(std::path::PathBuf, String), Error> {
    let tmp = cache::cache_path_for(data_dir, md5_hex).with_extension("md5tmp");
    let computed_sha1 = crate::network::download::download_inner(
        url,
        &tmp,
        crate::network::download::Checksum::Md5(md5_hex.to_ascii_lowercase()),
        initiator,
        |dp| {
            progress(
                ModInstallPhase::Downloading,
                dp.bytes_done as u64,
                dp.bytes_total.map(|t| t as u64),
            );
        },
    )
    .await
    .map_err(|e| match e {
        Error::HashMismatch { expected, got, .. } => Error::ModsSha1Mismatch { expected, got },
        Error::Io { path, details } => Error::ModsCacheIo {
            details: format!("{path}: {details}"),
        },
        Error::Network {
            url,
            failure,
            details,
        } => Error::ModsNetwork {
            url,
            failure,
            details,
        },
        other => other,
    })?;

    progress(ModInstallPhase::Verifying, size as u64, Some(size as u64));
    let cached_path = cache::cache_path_for(data_dir, &computed_sha1);
    fs::rename(&tmp, &cached_path)
        .await
        .map_err(|e| Error::ModsCacheIo {
            details: e.to_string(),
        })?;
    Ok((cached_path, computed_sha1))
}

/// Pre-I/O guards shared by every mod-install path: the platform-supplied
/// filename must be a safe single segment (a hostile `../../evil.jar` would
/// otherwise `join` outside the instance `mods/` directory), distribution must
/// be allowed, and a SHA-1 must be present (no-TOFU). Returns the normalized
/// (trimmed, lowercased) SHA-1. Kept in one place so the single-install,
/// update and batch pipelines cannot drift apart.
pub(crate) fn guard_version(v: &ModVersion) -> Result<String, Error> {
    if !crate::mods::modpack::path_safety::is_safe_filename(&v.primary_file.filename) {
        return Err(Error::ModsUnsafeFilename {
            filename: v.primary_file.filename.clone(),
        });
    }
    if !v.primary_file.distribution_allowed {
        return Err(Error::ModsDistributionDisabled {
            platform: match v.source {
                ModSource::Modrinth => "modrinth",
                ModSource::Curseforge => "curseforge",
                ModSource::Ftb => "ftb", // FTB: pack-managed, not individually distributable.
                ModSource::Atlauncher => "atlauncher", // ATLauncher: pack-managed, not individually distributable.
                ModSource::Hangar => "hangar",
                // VT builds on demand — there is no individual file to
                // distribute, and no VT pack ever reaches a mod install.
                ModSource::VanillaTweaks => "vanillatweaks",
            }
            .into(),
            project_id: v.project_id.clone(),
        });
    }
    match v.primary_file.sha1.as_deref().map(str::trim) {
        Some(s) if !s.is_empty() => Ok(s.to_ascii_lowercase()),
        _ => Err(Error::ModsSha1Unavailable),
    }
}

/// Install one resolved version into an instance and record it in the registry.
///
/// `display_name` is the **project** title, when the caller could resolve one.
/// `ModVersion.name` is not it: on Modrinth that field is the version title
/// ("b0.25.8"), on CurseForge the file display name. Recording it made the
/// compat panel, the install toast and the migration plan all print a version
/// string where a mod name belongs.
///
/// `None` keeps the historical behaviour — correct for a local jar, which has
/// no project — and `installed::backfill_display_names` repairs any platform
/// row that arrives this way once the summary cache is warm.
pub async fn install_one(
    data_dir: &Path,
    instance_root: &Path,
    version: ModVersion,
    display_name: Option<String>,
    progress: &ProgressFn,
) -> Result<Installed, Error> {
    // Guards FIRST — before any network or filesystem I/O.
    let sha_lower = guard_version(&version)?;
    let record_name = display_name.unwrap_or_else(|| version.name.clone());

    let fetch = fetch_to_cache(
        data_dir,
        &version.primary_file.url,
        &sha_lower,
        version.primary_file.size,
        "mods",
        progress,
    )
    .await?;
    let cached_path = fetch.path;

    // 3. Copy into instance
    progress(ModInstallPhase::Copying, 0, None);
    let dest_dir = installed::mods_dir(instance_root);
    fs::create_dir_all(&dest_dir)
        .await
        .map_err(|e| Error::ModsInstancePath {
            path: dest_dir.display().to_string(),
            details: e.to_string(),
        })?;
    let dest = dest_dir.join(&version.primary_file.filename);
    let mut newly_copied = false;
    // `None` unless a real `store::materialize` call runs below — the
    // idempotent branch (destination already byte-identical) makes no store
    // call, so it must never claim a placement it didn't produce.
    let mut placement: Option<crate::mods::store::Placement> = None;
    if fs::try_exists(&dest)
        .await
        .map_err(|e| Error::ModsInstancePath {
            path: dest.display().to_string(),
            details: e.to_string(),
        })?
    {
        let existing_bytes = fs::read(&dest).await.map_err(|e| Error::ModsInstancePath {
            path: dest.display().to_string(),
            details: e.to_string(),
        })?;
        let existing_sha = hex::encode(Sha1::digest(&existing_bytes));
        if existing_sha.eq_ignore_ascii_case(&sha_lower) {
            // Idempotent re-install: same content already in place. Record + return.
        } else {
            return Err(Error::ModsFilenameConflict {
                filename: version.primary_file.filename.clone(),
                existing_sha,
                incoming_sha: sha_lower,
            });
        }
    } else {
        // Hardlink the shared store entry into the instance (copy fallback on
        // any link failure). `install_one` always carries full provenance —
        // source + project_id + version_id — so the linked bytes are always
        // re-downloadable, which is the precondition for sharing them.
        let placed = crate::mods::store::materialize(
            &cached_path,
            &dest,
            crate::mods::store::LinkPolicy::LinkIfPossible,
        )
        .await
        .map_err(|e| Error::ModsInstancePath {
            path: e.path.display().to_string(),
            details: e.details(),
        })?;
        placement = Some(placed);
        newly_copied = true;
    }

    // The bytes at `dest` were SHA-verified above (fresh copy) or matched by
    // digest (idempotent re-install) — seed the reconcile hash cache so the
    // next `list()` stats instead of re-reading the whole jar.
    installed::seed_hash_cache(&dest, &sha_lower);

    // 4. Record. If recording fails after we copied the jar, remove the copy —
    // a jar must not land without its registry record (it would resurface as an
    // anonymous entry via reconcile()). A pre-existing file is never removed.
    let record = installed::add(
        instance_root,
        InstalledMod {
            filename: version.primary_file.filename.clone(),
            sha1: sha_lower.clone(),
            source: Some(version.source),
            project_id: Some(version.project_id.clone()),
            version_id: Some(version.version_id.clone()),
            name: record_name.clone(),
            version_number: Some(version.version_number.clone()),
            installed_at: Utc::now().to_rfc3339(),
            enabled: true,
            enrich_attempted: false,
            requires: Vec::new(),
        },
    )
    .await;
    if let Err(e) = record {
        if newly_copied {
            if let Err(re) = fs::remove_file(&dest).await {
                crate::diag!(
                    "install_one: could not clean up {} after registry failure: {re}",
                    dest.display()
                );
            }
        }
        return Err(e);
    }

    Ok(Installed {
        sha1: sha_lower,
        filename: version.primary_file.filename,
        name: record_name,
        placement,
        // Only locally honest: `install_batch` warms the cache in its own
        // phase 1 before `install_one` runs in phase 2, so within a batch
        // this always reads `Cached`. Fixing that is a later, batch-layer task.
        fetched: fetch.fetched,
        source: version.source,
    })
}

/// Outcome of `install_asset`. Unlike `Installed::placement` this is never
/// `Option`: `install_asset` has no idempotent-skip branch — every
/// successful call runs `store::materialize` — so a real placement always
/// exists. In practice always `Placement::Copied` (`install_asset` always
/// passes `LinkPolicy::ForceCopy`), but captured from the actual
/// `materialize` return rather than assumed by the caller, so this stays
/// honest if that policy ever changes.
#[derive(Debug)]
pub struct AssetInstalled {
    pub fetched: crate::tasks::Fetched,
    pub placement: crate::mods::store::Placement,
}

/// Install a downloaded file to an arbitrary declared path under the
/// instance's `.minecraft/`. Unlike `install_one` this does NOT record
/// anything in `installed-mods.json` — assets (resourcepacks, shaders,
/// configs) are not mods; the modpack import orchestrator tracks them in
/// `pack_origin` instead.
pub async fn install_asset(
    data_dir: &Path,
    instance_root: &Path,
    url: &str,
    sha: &str,
    size: f64,
    install_path: &str,
    progress: &ProgressFn,
) -> Result<AssetInstalled, Error> {
    // Empty/whitespace sha1 guard FIRST (no-TOFU, Principle B.6): refuse to
    // install a file whose integrity we cannot verify, before any I/O.
    if sha.trim().is_empty() {
        return Err(Error::ModsSha1Unavailable);
    }
    // String-level guard FIRST — before any directory is created — so an
    // escaping path can never cause a mkdir outside `.minecraft/`.
    if !crate::mods::modpack::path_safety::is_safe_relative_path(install_path) {
        return Err(Error::ModpackOverridesPathEscape {
            entry: install_path.to_string(),
        });
    }
    let sha_lower = sha.to_ascii_lowercase();
    let fetch = fetch_to_cache(data_dir, url, &sha_lower, size, "modpacks", progress).await?;
    let cached_path = fetch.path;

    progress(ModInstallPhase::Copying, 0, None);
    let mc_dir = instance_root.join(".minecraft");
    let dest = mc_dir.join(install_path);
    let parent = dest.parent().ok_or_else(|| Error::ModsInstancePath {
        path: dest.display().to_string(),
        details: "asset path has no parent directory".into(),
    })?;
    fs::create_dir_all(parent)
        .await
        .map_err(|e| Error::ModsInstancePath {
            path: parent.display().to_string(),
            details: e.to_string(),
        })?;
    // Defense in depth: the canonical parent must stay inside `.minecraft/`
    // (catches symlink-based escapes the string check cannot see).
    let mc_canon =
        crate::pathsafe::ResolvedPath::resolve(&mc_dir).map_err(|e| Error::ModsInstancePath {
            path: mc_dir.display().to_string(),
            details: e.to_string(),
        })?;
    let parent_canon =
        crate::pathsafe::ResolvedPath::resolve(parent).map_err(|e| Error::ModsInstancePath {
            path: parent.display().to_string(),
            details: e.to_string(),
        })?;
    if !parent_canon.is_within(&mc_canon) {
        return Err(Error::ModpackOverridesPathEscape {
            entry: install_path.to_string(),
        });
    }
    // ForceCopy: resource packs / shaders / pack config files are not linked
    // this session — an asset's `install_path` comes from the pack manifest and
    // may point at `config/`, which the game rewrites in place, so linking it
    // would leak one instance's edits into another. Routed through the
    // chokepoint anyway for the temp-then-rename guarantee: this copy is
    // unconditional over an existing destination, and that destination may be a
    // link.
    let placement = crate::mods::store::materialize(
        &cached_path,
        &dest,
        crate::mods::store::LinkPolicy::ForceCopy,
    )
    .await
    .map_err(|e| Error::ModsInstancePath {
        path: e.path.display().to_string(),
        details: e.details(),
    })?;
    Ok(AssetInstalled {
        fetched: fetch.fetched,
        placement,
    })
}

/// Directory under `.minecraft/` for a non-mod content kind.
fn asset_dir(kind: crate::mods::platform::ContentKind) -> &'static str {
    use crate::mods::platform::ContentKind::*;
    match kind {
        ResourcePack => "resourcepacks",
        Shader => "shaderpacks",
        Mod => "mods", // assets path is rp/shader only; never used for Mod
        // Unreachable in practice: `assets::require_asset_kind` rejects
        // Plugin (server-only content) at the asset-command boundary, the
        // same way it rejects Mod. Plugins live in a server's
        // runtime/plugins/ (servers_runtime plugin fs module), never under
        // a client instance's .minecraft/.
        Plugin => "plugins",
        // Unreachable for the same reason, and more strongly: a datapack has
        // NO directory under `.minecraft/` at all. Its library is
        // `<instance>/datapacks/` and its real home is
        // `saves/<world>/datapacks/`. Note this is unreachable by CONVENTION,
        // not by construction — `asset_subpath` and `safe_asset_remove_path`
        // are both `pub` over an unconstrained ContentKind, and the l10n
        // callers bypass `require_asset_kind` entirely with a hardcoded
        // ResourcePack. The convention is held by
        // `assets::tests::require_asset_kind_rejects_datapack`; do not drop
        // that test on the strength of this comment.
        Datapack => "datapacks",
    }
}

/// `<asset_dir>/<filename>` — the install path under `.minecraft/`. Shared by
/// `install_asset_tracked` and the uninstall command (Task 7).
pub fn asset_subpath(kind: crate::mods::platform::ContentKind, filename: &str) -> String {
    format!("{}/{}", asset_dir(kind), filename)
}

/// Inverse of `asset_dir`: map an install path to the asset kind it lands in,
/// or `None` for non-asset paths (`mods/`, `config/`, `scripts/`, …). Used by
/// the modpack importer to decide which staged files also belong in the
/// per-instance assets registry.
pub fn content_kind_for_install_path(
    install_path: &str,
) -> Option<crate::mods::platform::ContentKind> {
    use crate::mods::platform::ContentKind;
    if install_path.starts_with("resourcepacks/") {
        Some(ContentKind::ResourcePack)
    } else if install_path.starts_with("shaderpacks/") {
        Some(ContentKind::Shader)
    } else {
        None
    }
}

/// Resolve the on-disk path for an asset removal, rejecting any filename that
/// would escape the instance's `.minecraft/` directory.
///
/// Defense-in-depth: `install_asset` validates the same way on the install
/// path, so a registry basename always passes.  This guard closes the
/// asymmetry on the uninstall path.
///
/// We validate both the raw `filename` and the composed relative path
/// (`<asset_dir>/<filename>`).  Validating the filename alone catches
/// absolute paths and traversals that `asset_subpath` would otherwise
/// silently embed inside the composed string.
pub fn safe_asset_remove_path(
    instance_root: &std::path::Path,
    kind: crate::mods::platform::ContentKind,
    filename: &str,
) -> Result<std::path::PathBuf, Error> {
    // Validate the bare filename first — catches `/abs`, `..` in the name,
    // backslashes, empty string, etc.
    if !crate::mods::modpack::path_safety::is_safe_relative_path(filename) {
        return Err(Error::ModpackOverridesPathEscape {
            entry: filename.to_string(),
        });
    }
    // Then validate the full relative path as a belt-and-suspenders check.
    let rel = asset_subpath(kind, filename);
    if !crate::mods::modpack::path_safety::is_safe_relative_path(&rel) {
        return Err(Error::ModpackOverridesPathEscape {
            entry: filename.to_string(),
        });
    }
    let mc_dir = instance_root.join(".minecraft");
    let dest = mc_dir.join(&rel);
    // Defense in depth (mirrors install_asset): the canonical parent must stay
    // inside `.minecraft/`, catching symlink-based escapes the string checks
    // cannot see (e.g. a symlink under shaderpacks/ redirecting the delete out
    // of the instance). An absent asset dir is the one case that skips the
    // check: there is nothing to remove, and remove_file will no-op. Resolving
    // it tells "absent" (NotFound) apart from "could not read", which refuses —
    // `exists()` would have answered false for both.
    if let Some(parent) = dest.parent() {
        let parent_canon = match crate::pathsafe::ResolvedPath::resolve(parent) {
            Ok(resolved) => Some(resolved),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                return Err(Error::ModsInstancePath {
                    path: parent.display().to_string(),
                    details: e.to_string(),
                })
            }
        };
        if let Some(parent_canon) = parent_canon {
            let mc_canon = crate::pathsafe::ResolvedPath::resolve(&mc_dir).map_err(|e| {
                Error::ModsInstancePath {
                    path: mc_dir.display().to_string(),
                    details: e.to_string(),
                }
            })?;
            if !parent_canon.is_within(&mc_canon) {
                return Err(Error::ModpackOverridesPathEscape {
                    entry: filename.to_string(),
                });
            }
        }
    }
    Ok(dest)
}

/// Download + install a resource pack or shader `version`, then record it in
/// the per-instance assets registry under `name`. Routes by `kind`; never
/// touches installed-mods.json. Returns the row as recorded.
///
/// `name` is the pack's display name: its project title, which the caller
/// resolves (`commands::project_titles_for`, as mod installs do). It is never
/// taken from `version` — `ModVersion.name` is the platform's VERSION title
/// (Modrinth's «26.2», CurseForge's file display name), not the pack's name.
pub async fn install_asset_tracked(
    data_dir: &Path,
    instance_root: &Path,
    kind: crate::mods::platform::ContentKind,
    version: &ModVersion,
    name: &str,
    progress: &ProgressFn,
) -> Result<crate::mods::platform::InstalledAsset, Error> {
    let file = &version.primary_file;
    // No-TOFU: refuse before any download/IO when the platform omits a SHA-1.
    // Mirrors `install_one`'s `ok_or(Error::ModsSha1Unavailable)?` so an asset
    // is never written without an integrity check (CurseForge can omit SHA-1).
    let sha = file.sha1.as_deref().ok_or(Error::ModsSha1Unavailable)?;
    let install_path = asset_subpath(kind, &file.filename);
    install_asset(
        data_dir,
        instance_root,
        &file.url,
        sha,
        file.size,
        &install_path,
        progress,
    )
    .await?;
    let row = crate::mods::platform::InstalledAsset {
        kind,
        filename: file.filename.clone(),
        sha1: sha.to_ascii_lowercase(),
        source: Some(version.source),
        project_id: Some(version.project_id.clone()),
        version_id: Some(version.version_id.clone()),
        name: name.to_string(),
        version_number: Some(version.version_number.clone()),
        installed_at: Utc::now().to_rfc3339(),
    };
    crate::mods::assets::add(instance_root, row.clone()).await?;
    Ok(row)
}

/// Disable: rename `.jar` → `.jar.disabled` and flip JSON flag.
pub async fn disable(instance_root: &Path, sha1: &str) -> Result<(), Error> {
    flip_enabled(instance_root, sha1, false).await
}

pub async fn enable(instance_root: &Path, sha1: &str) -> Result<(), Error> {
    flip_enabled(instance_root, sha1, true).await
}

async fn flip_enabled(instance_root: &Path, sha1: &str, enable: bool) -> Result<(), Error> {
    let dir = installed::mods_dir(instance_root);
    let mods = installed::list(instance_root).await?;
    let target = mods
        .iter()
        .find(|m| m.sha1.eq_ignore_ascii_case(sha1))
        .ok_or_else(|| Error::ModsNotFound {
            platform: "installed".into(),
        })?;
    let current_name = if target.enabled {
        target.filename.clone()
    } else {
        format!("{}.disabled", target.filename)
    };
    let desired_name = if enable {
        target.filename.clone()
    } else {
        format!("{}.disabled", target.filename)
    };
    if current_name != desired_name {
        let from = dir.join(&current_name);
        let to = dir.join(&desired_name);
        // A rename replaces its target: another jar under that name would be gone.
        let taken = fs::try_exists(&to)
            .await
            .map_err(|e| Error::ModsInstancePath {
                path: to.display().to_string(),
                details: e.to_string(),
            })?;
        if taken {
            return Err(Error::ModsFilenameConflict {
                filename: desired_name,
                existing_sha: String::new(),
                incoming_sha: target.sha1.clone(),
            });
        }
        fs::rename(&from, &to)
            .await
            .map_err(|e| Error::ModsInstancePath {
                path: from.display().to_string(),
                details: e.to_string(),
            })?;
    }
    installed::set_enabled(instance_root, sha1, enable).await
}

pub async fn uninstall(instance_root: &Path, sha1: &str) -> Result<(), Error> {
    let dir = installed::mods_dir(instance_root);
    let mods = installed::list(instance_root).await?;
    if let Some(target) = mods.iter().find(|m| m.sha1.eq_ignore_ascii_case(sha1)) {
        let candidate = dir.join(&target.filename);
        let disabled = dir.join(format!("{}.disabled", target.filename));
        for p in [&candidate, &disabled] {
            if fs::try_exists(p)
                .await
                .map_err(|e| Error::ModsInstancePath {
                    path: p.display().to_string(),
                    details: e.to_string(),
                })?
            {
                fs::remove_file(p)
                    .await
                    .map_err(|e| Error::ModsInstancePath {
                        path: p.display().to_string(),
                        details: e.to_string(),
                    })?;
                break;
            }
        }
    }
    installed::remove(instance_root, sha1).await
}

/// The plan of `update_one`'s swap, built under the transaction's lock so the
/// old row, its enabled state and the plan come from one registry read: the old
/// jar set aside (nothing when no row carries `old_sha1` — a writer the shared
/// claim admitted removed it first, as `uninstall` used to tolerate), the
/// target and its pruned dependencies placed. Also says whether the old mod was
/// enabled, so the new one can be switched off to match.
async fn plan_mod_update(
    instance_root: &Path,
    old_sha1: &str,
    target: &ModVersion,
    required_deps: &[ModVersion],
) -> Result<(crate::mods::txn::Plan, bool), Error> {
    let rows = installed::list(instance_root).await?;
    let old_row = rows
        .iter()
        .find(|m| m.sha1.eq_ignore_ascii_case(old_sha1))
        .cloned();
    let was_enabled = old_row.as_ref().map(|m| m.enabled).unwrap_or(true);
    let stage: Vec<crate::mods::txn::StageEntry> = old_row
        .iter()
        .map(|row| crate::mods::txn::StageEntry {
            rel: format!("mods/{}", installed::on_disk_name(row)),
            sha1: row.sha1.to_ascii_lowercase(),
            row: Some(row.clone()),
        })
        .collect();
    let staged: std::collections::HashSet<String> =
        stage.iter().map(|s| s.rel.to_ascii_lowercase()).collect();
    let mut create = Vec::with_capacity(1 + required_deps.len());
    for v in std::iter::once(target).chain(required_deps.iter()) {
        create.push(
            crate::mods::txn::plan_create(
                instance_root,
                &rows,
                format!("mods/{}", v.primary_file.filename),
                guard_version(v)?,
                Some(v.project_id.clone()),
                &staged,
            )
            .await?,
        );
    }
    let plan = crate::mods::txn::Plan {
        kind: crate::mods::txn::TxnKind::ModUpdate {
            name: target.name.clone(),
            from: old_row.as_ref().and_then(|r| r.version_number.clone()),
            to: target.version_number.clone(),
        },
        stage,
        create,
        prior_pack_origin: None,
        prior_instance: None,
        set_aside: crate::mods::txn::SetAsideDisposal::Delete,
    };
    Ok((plan, was_enabled))
}

/// Update one installed mod to `target`, installing `target`'s required
/// dependencies (`required_deps`) and removing the old jar (`old_sha1`).
/// The new install preserves the old mod's enabled/disabled state.
///
/// Order is "warm the cache, then swap": every download (target + deps)
/// is fetched into the shared cache FIRST, so a network failure aborts
/// before the instance is touched. Only then is the old jar swapped for
/// the new files from the warm cache. Mirrors the two-phase shape of
/// `modpack_apply_update`.
///
/// The swap runs in a content transaction (`mods::txn`): the old jar is set
/// aside, not deleted, until the update commits, so any failure after that —
/// a name taken by another file, a registry write, a cache entry evicted
/// between the phases — puts the old version back, enabled state and row
/// included, and returns the original error. A crash mid-swap is undone at
/// the next start. With the old jar out of the way first, a same-named update
/// (`mod.jar` → `mod.jar`) never meets a filename conflict.
///
/// `count` drives the "N of M" counter the caller stamps onto its progress
/// events. The total (`1 + required_deps.len()`) is known up front — unlike
/// `install_batch`, there is no manifest-extras discovery step here — so it
/// is set before phase 1 starts. Phase 1 (the cache warm, below) is what
/// advances `current`: it is where the network time is actually spent.
/// Phase 2 (the swap) intentionally does NOT advance `current` again — see
/// its comment.
pub async fn update_one(
    data_dir: &Path,
    instance_root: &Path,
    old_sha1: &str,
    target: ModVersion,
    required_deps: Vec<ModVersion>,
    progress: &ProgressFn,
    count: &ProgressCount,
) -> Result<UpdateOutcome, Error> {
    // Phase 1 — warm the cache. Filename- and distribution-check then fetch
    // each file; nothing on the instance is touched, so any failure aborts
    // cleanly. The filename guard runs before `fetch_to_cache` so a hostile
    // API filename is rejected before any network I/O — mirroring the
    // guard-first ordering in `install_one`. `current` is stamped BEFORE the
    // fetch call for each item — a cache-hit item can complete with zero
    // progress ticks of its own, so the counter can't be inferred from tick
    // counts; it must be set at the item boundary the loop already owns.
    let items: Vec<&ModVersion> = std::iter::once(&target)
        .chain(required_deps.iter())
        .collect();
    count
        .total
        .store(items.len() as u32, std::sync::atomic::Ordering::Relaxed);
    for (i, v) in items.iter().enumerate() {
        count
            .current
            .store(i as u32 + 1, std::sync::atomic::Ordering::Relaxed);
        let sha = guard_version(v)?;
        fetch_to_cache(
            data_dir,
            &v.primary_file.url,
            &sha,
            v.primary_file.size,
            "mods",
            progress,
        )
        .await?;
    }

    // Phase 2 — swap, inside a content transaction. Set the old jar aside,
    // then install from the warm cache (install_one's internal fetch_to_cache
    // is now a cache hit). Deliberately does NOT touch `count.current` again:
    // every item already advanced it during phase 1 above, so every Copying
    // tick from here on reads `current == total` — a second 1..N pass here
    // would make the counter run backwards from the UI's point of view.
    //
    // The registry is read here, under the transaction's lock, so the old row,
    // its enabled state and the plan all come from one read. No row for
    // `old_sha1` (a concurrent writer removed it first) is not an error: there
    // is simply nothing to set aside, as `uninstall` used to no-op.
    let lock = crate::mods::txn::lock(instance_root).await;
    let (plan, was_enabled) =
        plan_mod_update(instance_root, old_sha1, &target, &required_deps).await?;
    let txn = crate::mods::txn::begin(lock, plan).await?;
    let outcome: Result<UpdateOutcome, Error> = async {
        for entry in &txn.plan().stage {
            txn.stage(entry).await?;
        }
        let primary = install_one(data_dir, instance_root, target, None, progress).await?;
        let mut deps = Vec::new();
        for d in required_deps {
            deps.push(install_one(data_dir, instance_root, d, None, progress).await?);
        }
        // install_one always lands a mod enabled — restore a disabled state.
        if !was_enabled {
            disable(instance_root, &primary.sha1).await?;
        }
        Ok(UpdateOutcome {
            primary,
            deps,
            removed_sha1: old_sha1.to_ascii_lowercase(),
        })
    }
    .await;
    txn.finish(outcome).await
}

/// Apply one asset (resource pack / shader) update with replace semantics.
///
/// Ordering mirrors `update_one`'s "a failure never strands the instance":
/// guards run before any I/O, the new version is fully installed (fetch →
/// verify → copy → registry add) before the superseded file/row is removed,
/// and a same-filename update skips removal entirely (the copy overwrote the
/// file and `assets::add` replaced the row).
///
/// `name` is the row's display name — the pack's project title, as for
/// [`install_asset_tracked`]; never `target.name`, the version's title.
pub async fn update_asset(
    data_dir: &Path,
    instance_root: &Path,
    kind: crate::mods::platform::ContentKind,
    old_filename: &str,
    target: ModVersion,
    name: &str,
    progress: &ProgressFn,
) -> Result<crate::mods::platform::AssetUpdateOutcome, Error> {
    if !crate::mods::modpack::path_safety::is_safe_filename(&target.primary_file.filename) {
        return Err(Error::ModsUnsafeFilename {
            filename: target.primary_file.filename.clone(),
        });
    }
    if !target.primary_file.distribution_allowed {
        return Err(Error::ModsDistributionDisabled {
            platform: match target.source {
                ModSource::Modrinth => "modrinth",
                ModSource::Curseforge => "curseforge",
                ModSource::Ftb => "ftb", // FTB: pack-managed, not individually distributable.
                ModSource::Atlauncher => "atlauncher", // ATLauncher: pack-managed, not individually distributable.
                ModSource::Hangar => "hangar",
                // VT builds on demand — there is no individual file to
                // distribute, and no VT pack ever reaches a mod install.
                ModSource::VanillaTweaks => "vanillatweaks",
            }
            .into(),
            project_id: target.project_id.clone(),
        });
    }

    let new_filename = target.primary_file.filename.clone();
    install_asset_tracked(data_dir, instance_root, kind, &target, name, progress).await?;

    if old_filename != new_filename {
        let old_path = safe_asset_remove_path(instance_root, kind, old_filename)?;
        match fs::remove_file(&old_path).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Already gone: its row goes below.
            }
            Err(e) => {
                // The pack list reads the folder, so a file that stays keeps its
                // row — dropping it would bring the file back as a manual pack —
                // and the caller is told: the game still sees both versions.
                crate::diag!(
                    "assets: could not remove the superseded {}: {e}",
                    old_path.display()
                );
                return Ok(crate::mods::platform::AssetUpdateOutcome {
                    old_file_kept: Some(e.to_string()),
                });
            }
        }
        crate::mods::assets::remove(instance_root, kind, old_filename).await?;
    }
    Ok(crate::mods::platform::AssetUpdateOutcome {
        old_file_kept: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn test_lock() -> std::sync::MutexGuard<'static, ()> {
        crate::test_env_lock()
    }

    fn nop_progress() -> ProgressFn {
        Box::new(|_, _, _| {})
    }

    fn fake_version(url: String, sha: String, bytes_len: u64, filename: &str) -> ModVersion {
        ModVersion {
            source: ModSource::Modrinth,
            project_id: "p".into(),
            version_id: "v".into(),
            name: "Mod".into(),
            version_number: "1.0".into(),
            mc_versions: vec!["1.20.1".into()],
            loaders: vec![LoaderKind::Fabric],
            primary_file: ModFile {
                filename: filename.into(),
                url,
                sha1: Some(sha),
                size: bytes_len as f64,
                distribution_allowed: true,
                sha256: None,
            },
            deps: vec![],
            published_at: None,
        }
    }

    #[test]
    fn content_kind_maps_asset_paths_only() {
        use crate::mods::platform::ContentKind;
        assert_eq!(
            content_kind_for_install_path("resourcepacks/Faithful.zip"),
            Some(ContentKind::ResourcePack)
        );
        assert_eq!(
            content_kind_for_install_path("shaderpacks/BSL.zip"),
            Some(ContentKind::Shader)
        );
        assert_eq!(content_kind_for_install_path("mods/sodium.jar"), None);
        assert_eq!(content_kind_for_install_path("config/sodium.toml"), None);
        assert_eq!(content_kind_for_install_path("options.txt"), None);
    }

    #[tokio::test]
    async fn install_one_rejects_unsafe_filename_before_io() {
        let _g = test_lock();
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        // Escaping filename from a hostile API response. No mock server / allowed
        // hosts are configured: the guard must reject before any network or
        // filesystem work happens.
        let v = fake_version(
            "http://127.0.0.1:1/evil.jar".into(),
            "0".repeat(40),
            3,
            "../../evil.jar",
        );
        let err = install_one(td_data.path(), td_inst.path(), v, None, &nop_progress())
            .await
            .unwrap_err();
        assert!(
            matches!(err, Error::ModsUnsafeFilename { ref filename } if filename == "../../evil.jar"),
            "expected ModsUnsafeFilename, got {err:?}"
        );
        // Nothing was written: neither an escaped file nor the mods dir itself.
        assert!(!td_inst.path().join("evil.jar").exists());
        assert!(!installed::mods_dir(td_inst.path()).exists());
    }

    #[tokio::test]
    async fn cold_download_populates_cache_and_installs() {
        let s = MockServer::start().await;
        let payload = b"hello-mod-bytes";
        let sha = hex::encode(Sha1::digest(payload));
        Mock::given(method("GET"))
            .and(path("/x.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.to_vec()))
            .mount(&s)
            .await;

        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let v = fake_version(
            format!("{}/x.jar", s.uri()),
            sha.clone(),
            payload.len() as u64,
            "x.jar",
        );
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let installed = install_one(td_data.path(), td_inst.path(), v, None, &nop_progress())
            .await
            .unwrap();
        assert_eq!(installed.sha1, sha);
        assert!(installed::mods_dir(td_inst.path()).join("x.jar").exists());
        assert!(cache::cache_path_for(td_data.path(), &sha).exists());
        let list = installed::list(td_inst.path()).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].source, Some(ModSource::Modrinth));
    }

    #[tokio::test]
    async fn idempotent_reinstall_succeeds() {
        let s = MockServer::start().await;
        let payload = b"abc";
        let sha = hex::encode(Sha1::digest(payload));
        Mock::given(method("GET"))
            .and(path("/y.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.to_vec()))
            .expect(1) // second install should hit cache, not network
            .mount(&s)
            .await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let v = || fake_version(format!("{}/y.jar", s.uri()), sha.clone(), 3, "y.jar");
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        // First install: a real store call was made — the destination did not
        // exist, so `materialize` ran and hardlinked the cached bytes in.
        let first = install_one(td_data.path(), td_inst.path(), v(), None, &nop_progress())
            .await
            .unwrap();
        assert_eq!(
            first.placement,
            Some(crate::mods::store::Placement::Linked),
            "first install must report a real store placement"
        );
        // Second install: the destination already holds byte-identical content,
        // so install_one falls through the idempotent branch and calls no store
        // function at all. Reporting `Linked` here would be a lie.
        let second = install_one(td_data.path(), td_inst.path(), v(), None, &nop_progress())
            .await
            .unwrap();
        assert_eq!(
            second.placement, None,
            "idempotent re-install must not claim a store operation that never happened"
        );
    }

    /// `ModVersion.name` is the platform VERSION title (Modrinth) or FILE
    /// display name (CurseForge) — "b0.25.8", not "Open Parties and Claims".
    /// Recording it made every surface that reads the registry print a version
    /// string where the user expects a mod name. The caller now supplies the
    /// project title.
    #[tokio::test]
    async fn install_one_records_the_supplied_display_name() {
        let s = MockServer::start().await;
        let payload = b"opac";
        let sha = hex::encode(Sha1::digest(payload));
        Mock::given(method("GET"))
            .and(path("/opac.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.to_vec()))
            .mount(&s)
            .await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);

        let v = fake_version(format!("{}/opac.jar", s.uri()), sha, 4, "opac.jar");
        assert_eq!(v.name, "Mod", "fixture sanity: the version title differs");

        let installed = install_one(
            td_data.path(),
            td_inst.path(),
            v,
            Some("Open Parties and Claims".to_string()),
            &nop_progress(),
        )
        .await
        .unwrap();
        assert_eq!(installed.name, "Open Parties and Claims");

        let rows = crate::mods::installed::list(td_inst.path()).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].name, "Open Parties and Claims",
            "the registry must hold the project title, not the version title"
        );
    }

    /// `None` must preserve the historical behaviour byte for byte: a local jar
    /// has no project title, and the lazy backfill — not a guess here — repairs
    /// platform rows that arrive this way.
    #[tokio::test]
    async fn install_one_falls_back_to_the_version_title_without_a_display_name() {
        let s = MockServer::start().await;
        let payload = b"plain";
        let sha = hex::encode(Sha1::digest(payload));
        Mock::given(method("GET"))
            .and(path("/plain.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.to_vec()))
            .mount(&s)
            .await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);

        let v = fake_version(format!("{}/plain.jar", s.uri()), sha, 5, "plain.jar");
        let expected = v.name.clone();
        let installed = install_one(td_data.path(), td_inst.path(), v, None, &nop_progress())
            .await
            .unwrap();
        assert_eq!(installed.name, expected);

        let rows = crate::mods::installed::list(td_inst.path()).await.unwrap();
        assert_eq!(rows[0].name, expected);
    }

    #[tokio::test]
    async fn install_one_removes_copied_jar_when_registry_add_fails() {
        let s = MockServer::start().await;
        let payload = b"cleanup-bytes";
        let sha = hex::encode(Sha1::digest(payload));
        Mock::given(method("GET"))
            .and(path("/c.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.to_vec()))
            .mount(&s)
            .await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        // Make `installed::add` fail: `lucerna` exists as a FILE, so the
        // registry's create_dir_all errors after the jar was already copied.
        fs::write(td_inst.path().join("lucerna"), b"not a dir")
            .await
            .unwrap();
        let v = fake_version(
            format!("{}/c.jar", s.uri()),
            sha.clone(),
            payload.len() as u64,
            "c.jar",
        );
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let err = install_one(td_data.path(), td_inst.path(), v, None, &nop_progress())
            .await
            .unwrap_err();
        assert!(matches!(err, Error::ModsInstancePath { .. }), "got {err:?}");
        // The copied jar must not be stranded without a registry record.
        assert!(!installed::mods_dir(td_inst.path()).join("c.jar").exists());
    }

    #[tokio::test]
    async fn filename_conflict_with_different_sha_errors() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/z.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"second".to_vec()))
            .mount(&s)
            .await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let dir = installed::mods_dir(td_inst.path());
        fs::create_dir_all(&dir).await.unwrap();
        fs::write(dir.join("z.jar"), b"first").await.unwrap(); // pre-existing different bytes
        let sha = hex::encode(Sha1::digest(b"second"));
        let v = fake_version(format!("{}/z.jar", s.uri()), sha, 6, "z.jar");
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let err = install_one(td_data.path(), td_inst.path(), v, None, &nop_progress())
            .await
            .unwrap_err();
        assert!(
            matches!(err, Error::ModsFilenameConflict { .. }),
            "expected ModsFilenameConflict, got {err:?}"
        );
    }

    #[tokio::test]
    async fn distribution_disabled_short_circuits() {
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let mut v = fake_version("https://example/x.jar".into(), "a".into(), 0, "x.jar");
        v.primary_file.distribution_allowed = false;
        let err = install_one(td_data.path(), td_inst.path(), v, None, &nop_progress())
            .await
            .unwrap_err();
        matches!(err, Error::ModsDistributionDisabled { .. });
    }

    #[tokio::test]
    async fn disable_then_enable_round_trip() {
        let s = MockServer::start().await;
        let payload = b"dd";
        let sha = hex::encode(Sha1::digest(payload));
        Mock::given(method("GET"))
            .and(path("/d.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.to_vec()))
            .mount(&s)
            .await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let v = fake_version(format!("{}/d.jar", s.uri()), sha.clone(), 2, "d.jar");
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_one(td_data.path(), td_inst.path(), v, None, &nop_progress())
            .await
            .unwrap();
        disable(td_inst.path(), &sha).await.unwrap();
        assert!(installed::mods_dir(td_inst.path())
            .join("d.jar.disabled")
            .exists());
        let plain = installed::mods_dir(td_inst.path()).join("d.jar");
        assert!(!plain.exists());
        // Another jar took the name meanwhile: it is never replaced.
        std::fs::write(&plain, "mine").unwrap();
        let err = enable(td_inst.path(), &sha).await.unwrap_err();
        assert!(matches!(err, Error::ModsFilenameConflict { .. }), "{err:?}");
        assert_eq!(std::fs::read_to_string(&plain).unwrap(), "mine");
        std::fs::remove_file(&plain).unwrap();
        enable(td_inst.path(), &sha).await.unwrap();
        assert!(installed::mods_dir(td_inst.path()).join("d.jar").exists());
    }

    #[tokio::test]
    async fn install_asset_empty_sha1_rejects_before_io() {
        // An empty sha1 must be rejected immediately — no network I/O, no
        // directory creation — so the no-TOFU guard fires before any side-effect.
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        // Pass a dummy URL that would trigger a real request if not guarded.
        let r = install_asset(
            td_data.path(),
            td_inst.path(),
            "http://127.0.0.1:1/unreachable.zip",
            "",
            100.0,
            "resourcepacks/RP.zip",
            &nop_progress(),
        )
        .await;
        assert!(
            matches!(r, Err(Error::ModsSha1Unavailable)),
            "empty sha1 must return ModsSha1Unavailable, got {r:?}"
        );
        // Guard must also fire for whitespace-only sha1.
        let r2 = install_asset(
            td_data.path(),
            td_inst.path(),
            "http://127.0.0.1:1/unreachable.zip",
            "   ",
            100.0,
            "resourcepacks/RP.zip",
            &nop_progress(),
        )
        .await;
        assert!(
            matches!(r2, Err(Error::ModsSha1Unavailable)),
            "whitespace sha1 must return ModsSha1Unavailable, got {r2:?}"
        );
    }

    #[tokio::test]
    async fn fetch_to_cache_empty_sha1_rejects_before_io() {
        // No-TOFU: an empty sha1 must be rejected immediately — before any network
        // I/O or cache write — so the mod sink is fail-closed, not just the asset sink.
        let data = TempDir::new().unwrap();
        let noop: ProgressFn = Box::new(|_, _, _| {});
        let r = fetch_to_cache(
            data.path(),
            "https://edge.forgecdn.net/files/1/2/x.jar",
            "", // empty sha — must reject
            100.0,
            "mods",
            &noop,
        )
        .await;
        assert!(
            matches!(r, Err(Error::ModsSha1Unavailable)),
            "empty sha must be rejected with ModsSha1Unavailable, got {r:?}"
        );
        // Guard must also fire for whitespace-only sha1.
        let r2 = fetch_to_cache(
            data.path(),
            "https://edge.forgecdn.net/files/1/2/x.jar",
            "   ", // whitespace-only sha — must also reject
            100.0,
            "mods",
            &noop,
        )
        .await;
        assert!(
            matches!(r2, Err(Error::ModsSha1Unavailable)),
            "whitespace sha must be rejected with ModsSha1Unavailable, got {r2:?}"
        );
    }

    #[tokio::test]
    async fn fetch_to_cache_reports_downloaded_then_cached() {
        let s = MockServer::start().await;
        let payload = b"fetch-to-cache-provenance-bytes";
        let sha = hex::encode(Sha1::digest(payload));
        Mock::given(method("GET"))
            .and(path("/f.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.to_vec()))
            .expect(1) // second call must be a cache hit, not a second download
            .mount(&s)
            .await;
        let td_data = TempDir::new().unwrap();
        let url = format!("{}/f.jar", s.uri());
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);

        let first = fetch_to_cache(
            td_data.path(),
            &url,
            &sha,
            payload.len() as f64,
            "mods",
            &nop_progress(),
        )
        .await
        .unwrap();
        assert_eq!(first.fetched, crate::tasks::Fetched::Downloaded);

        let second = fetch_to_cache(
            td_data.path(),
            &url,
            &sha,
            payload.len() as f64,
            "mods",
            &nop_progress(),
        )
        .await
        .unwrap();
        assert_eq!(second.fetched, crate::tasks::Fetched::Cached);
        assert_eq!(first.path, second.path);
    }

    #[tokio::test]
    async fn install_asset_writes_to_declared_path() {
        let body = b"resourcepack-bytes";
        let sha = hex::encode(Sha1::digest(body));
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/rp.zip"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.to_vec()))
            .mount(&s)
            .await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_asset(
            td_data.path(),
            td_inst.path(),
            &format!("{}/rp.zip", s.uri()),
            &sha,
            body.len() as f64,
            "resourcepacks/RP.zip",
            &nop_progress(),
        )
        .await
        .unwrap();
        let dest = td_inst.path().join(".minecraft/resourcepacks/RP.zip");
        assert_eq!(tokio::fs::read(&dest).await.unwrap(), body);
    }

    /// `install_asset` used to discard `fetch_to_cache`'s provenance and
    /// `store::materialize`'s placement, returning bare `()`. The install
    /// report (a later consumer) needs both. `placement` must be the REAL
    /// value `materialize` returned, not a caller-side assumption — even
    /// though `install_asset` always passes `LinkPolicy::ForceCopy`, so it is
    /// captured from the actual call, not hardcoded.
    #[tokio::test]
    async fn install_asset_reports_fetched_and_placement() {
        let body = b"tracked-provenance-bytes";
        let sha = hex::encode(Sha1::digest(body));
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/rp2.zip"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.to_vec()))
            .mount(&s)
            .await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let outcome = install_asset(
            td_data.path(),
            td_inst.path(),
            &format!("{}/rp2.zip", s.uri()),
            &sha,
            body.len() as f64,
            "resourcepacks/RP2.zip",
            &nop_progress(),
        )
        .await
        .unwrap();
        assert_eq!(outcome.fetched, crate::tasks::Fetched::Downloaded);
        assert_eq!(outcome.placement, crate::mods::store::Placement::Copied);
    }

    #[tokio::test]
    async fn install_asset_rejects_path_escape() {
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let r = install_asset(
            td_data.path(),
            td_inst.path(),
            "http://127.0.0.1:1/x",
            "0000000000000000000000000000000000000000",
            1.0,
            "../../escape.zip",
            &nop_progress(),
        )
        .await;
        assert!(
            matches!(r, Err(Error::ModpackOverridesPathEscape { .. })),
            "got: {r:?}"
        );
    }

    #[tokio::test]
    async fn uninstall_removes_file_and_record_but_keeps_cache() {
        let s = MockServer::start().await;
        let payload = b"uu";
        let sha = hex::encode(Sha1::digest(payload));
        Mock::given(method("GET"))
            .and(path("/u.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.to_vec()))
            .mount(&s)
            .await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let v = fake_version(format!("{}/u.jar", s.uri()), sha.clone(), 2, "u.jar");
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_one(td_data.path(), td_inst.path(), v, None, &nop_progress())
            .await
            .unwrap();
        uninstall(td_inst.path(), &sha).await.unwrap();
        assert!(!installed::mods_dir(td_inst.path()).join("u.jar").exists());
        assert!(cache::cache_path_for(td_data.path(), &sha).exists()); // cache survives
        assert!(installed::list(td_inst.path()).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn update_one_swaps_the_installed_version() {
        let s = MockServer::start().await;
        let v1_bytes = b"version-one";
        let v2_bytes = b"version-two";
        let v1_sha = hex::encode(Sha1::digest(v1_bytes));
        let v2_sha = hex::encode(Sha1::digest(v2_bytes));
        Mock::given(method("GET"))
            .and(path("/v1.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(v1_bytes.to_vec()))
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path("/v2.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(v2_bytes.to_vec()))
            .mount(&s)
            .await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let v1 = fake_version(
            format!("{}/v1.jar", s.uri()),
            v1_sha.clone(),
            v1_bytes.len() as u64,
            "v1.jar",
        );
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_one(td_data.path(), td_inst.path(), v1, None, &nop_progress())
            .await
            .unwrap();
        let v2 = fake_version(
            format!("{}/v2.jar", s.uri()),
            v2_sha.clone(),
            v2_bytes.len() as u64,
            "v2.jar",
        );
        let outcome = update_one(
            td_data.path(),
            td_inst.path(),
            &v1_sha,
            v2,
            vec![],
            &nop_progress(),
            &ProgressCount::default(),
        )
        .await
        .unwrap();
        assert_eq!(outcome.removed_sha1, v1_sha);
        assert_eq!(outcome.primary.sha1, v2_sha);
        assert!(installed::mods_dir(td_inst.path()).join("v2.jar").exists());
        assert!(!installed::mods_dir(td_inst.path()).join("v1.jar").exists());
        let list = installed::list(td_inst.path()).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].sha1, v2_sha);
    }

    #[tokio::test]
    async fn update_one_preserves_disabled_state() {
        let s = MockServer::start().await;
        let v1b = b"d-one";
        let v2b = b"d-two";
        let v1s = hex::encode(Sha1::digest(v1b));
        let v2s = hex::encode(Sha1::digest(v2b));
        Mock::given(method("GET"))
            .and(path("/d1.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(v1b.to_vec()))
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path("/d2.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(v2b.to_vec()))
            .mount(&s)
            .await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_one(
            td_data.path(),
            td_inst.path(),
            fake_version(
                format!("{}/d1.jar", s.uri()),
                v1s.clone(),
                v1b.len() as u64,
                "d1.jar",
            ),
            None,
            &nop_progress(),
        )
        .await
        .unwrap();
        disable(td_inst.path(), &v1s).await.unwrap();
        let v2 = fake_version(
            format!("{}/d2.jar", s.uri()),
            v2s.clone(),
            v2b.len() as u64,
            "d2.jar",
        );
        update_one(
            td_data.path(),
            td_inst.path(),
            &v1s,
            v2,
            vec![],
            &nop_progress(),
            &ProgressCount::default(),
        )
        .await
        .unwrap();
        assert!(installed::mods_dir(td_inst.path())
            .join("d2.jar.disabled")
            .exists());
        let list = installed::list(td_inst.path()).await.unwrap();
        assert_eq!(list.len(), 1);
        assert!(!list[0].enabled);
    }

    #[tokio::test]
    async fn update_one_aborts_before_swap_when_download_fails() {
        let s = MockServer::start().await;
        let v1b = b"keep-me";
        let v1s = hex::encode(Sha1::digest(v1b));
        Mock::given(method("GET"))
            .and(path("/k1.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(v1b.to_vec()))
            .mount(&s)
            .await;
        // No mock for /missing.jar — wiremock answers 404, so the
        // pre-warm download fails before the swap.
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_one(
            td_data.path(),
            td_inst.path(),
            fake_version(
                format!("{}/k1.jar", s.uri()),
                v1s.clone(),
                v1b.len() as u64,
                "k1.jar",
            ),
            None,
            &nop_progress(),
        )
        .await
        .unwrap();
        let bad = fake_version(
            format!("{}/missing.jar", s.uri()),
            "ffff".into(),
            5,
            "missing.jar",
        );
        let r = update_one(
            td_data.path(),
            td_inst.path(),
            &v1s,
            bad,
            vec![],
            &nop_progress(),
            &ProgressCount::default(),
        )
        .await;
        assert!(r.is_err());
        // The old version must be untouched.
        assert!(installed::mods_dir(td_inst.path()).join("k1.jar").exists());
        let list = installed::list(td_inst.path()).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].sha1, v1s);
    }

    #[tokio::test]
    async fn update_one_installs_required_deps() {
        let s = MockServer::start().await;
        let oldb = b"primary-v1";
        let pb = b"primary-v2";
        let db = b"dep-bytes";
        let olds = hex::encode(Sha1::digest(oldb));
        let ps = hex::encode(Sha1::digest(pb));
        let ds = hex::encode(Sha1::digest(db));
        for (p, body) in [
            ("/old.jar", oldb.to_vec()),
            ("/p2.jar", pb.to_vec()),
            ("/dep.jar", db.to_vec()),
        ] {
            Mock::given(method("GET"))
                .and(path(p))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
                .mount(&s)
                .await;
        }
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_one(
            td_data.path(),
            td_inst.path(),
            fake_version(
                format!("{}/old.jar", s.uri()),
                olds.clone(),
                oldb.len() as u64,
                "old.jar",
            ),
            None,
            &nop_progress(),
        )
        .await
        .unwrap();
        let target = fake_version(
            format!("{}/p2.jar", s.uri()),
            ps.clone(),
            pb.len() as u64,
            "p2.jar",
        );
        let dep = fake_version(
            format!("{}/dep.jar", s.uri()),
            ds.clone(),
            db.len() as u64,
            "dep.jar",
        );
        update_one(
            td_data.path(),
            td_inst.path(),
            &olds,
            target,
            vec![dep],
            &nop_progress(),
            &ProgressCount::default(),
        )
        .await
        .unwrap();
        assert!(installed::mods_dir(td_inst.path()).join("p2.jar").exists());
        assert!(installed::mods_dir(td_inst.path()).join("dep.jar").exists());
        let list = installed::list(td_inst.path()).await.unwrap();
        assert_eq!(list.len(), 2);
    }

    /// Serve `files` (path, bytes) from one mock server; returns it with the
    /// SHA-1 of each body, in order.
    async fn serve(files: &[(&str, &[u8])]) -> (MockServer, Vec<String>) {
        let s = MockServer::start().await;
        let mut shas = Vec::new();
        for (p, body) in files {
            Mock::given(method("GET"))
                .and(path(*p))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(body.to_vec()))
                .mount(&s)
                .await;
            shas.push(hex::encode(Sha1::digest(body)));
        }
        (s, shas)
    }

    #[tokio::test]
    async fn update_one_puts_the_old_version_back_when_a_dependency_cannot_be_placed() {
        let (s, shas) = serve(&[("/v1.jar", b"v1"), ("/v2.jar", b"v2"), ("/d.jar", b"d")]).await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let root = td_inst.path();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let v1 = fake_version(format!("{}/v1.jar", s.uri()), shas[0].clone(), 2, "v1.jar");
        install_one(td_data.path(), root, v1, None, &nop_progress())
            .await
            .unwrap();
        // Another file already holds the dependency's name.
        std::fs::write(installed::mods_dir(root).join("d.jar"), b"users-own").unwrap();
        let v2 = fake_version(format!("{}/v2.jar", s.uri()), shas[1].clone(), 2, "v2.jar");
        let dep = fake_version(format!("{}/d.jar", s.uri()), shas[2].clone(), 1, "d.jar");

        let r = update_one(
            td_data.path(),
            root,
            &shas[0],
            v2,
            vec![dep],
            &nop_progress(),
            &ProgressCount::default(),
        )
        .await;

        assert!(
            matches!(r, Err(Error::ModsFilenameConflict { .. })),
            "the original error, unchanged: {:?}",
            r.err()
        );
        let mods = installed::mods_dir(root);
        assert!(mods.join("v1.jar").exists(), "the old version is back");
        assert!(!mods.join("v2.jar").exists(), "the new version is gone");
        assert_eq!(std::fs::read(mods.join("d.jar")).unwrap(), b"users-own");
        let rows = installed::list(root).await.unwrap();
        assert!(rows.iter().any(|m| m.sha1 == shas[0]));
        assert!(!rows.iter().any(|m| m.sha1 == shas[1]));
    }

    #[tokio::test]
    async fn update_one_keeps_a_disabled_old_version_disabled_on_the_way_back() {
        let (s, shas) = serve(&[("/v1.jar", b"v1"), ("/v2.jar", b"v2"), ("/d.jar", b"d")]).await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let root = td_inst.path();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let v1 = fake_version(format!("{}/v1.jar", s.uri()), shas[0].clone(), 2, "v1.jar");
        install_one(td_data.path(), root, v1, None, &nop_progress())
            .await
            .unwrap();
        disable(root, &shas[0]).await.unwrap();
        std::fs::write(installed::mods_dir(root).join("d.jar"), b"users-own").unwrap();
        let v2 = fake_version(format!("{}/v2.jar", s.uri()), shas[1].clone(), 2, "v2.jar");
        let dep = fake_version(format!("{}/d.jar", s.uri()), shas[2].clone(), 1, "d.jar");

        let r = update_one(
            td_data.path(),
            root,
            &shas[0],
            v2,
            vec![dep],
            &nop_progress(),
            &ProgressCount::default(),
        )
        .await;

        assert!(r.is_err());
        assert!(installed::mods_dir(root).join("v1.jar.disabled").exists());
        let rows = installed::list(root).await.unwrap();
        let old = rows.iter().find(|m| m.sha1 == shas[0]).unwrap();
        assert!(!old.enabled);
    }

    #[tokio::test]
    async fn update_one_replaces_a_same_named_file_without_a_conflict() {
        let (s, shas) = serve(&[("/a/mod.jar", b"old-bytes"), ("/b/mod.jar", b"new-bytes")]).await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let root = td_inst.path();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let v1 = fake_version(
            format!("{}/a/mod.jar", s.uri()),
            shas[0].clone(),
            9,
            "mod.jar",
        );
        install_one(td_data.path(), root, v1, None, &nop_progress())
            .await
            .unwrap();
        let v2 = fake_version(
            format!("{}/b/mod.jar", s.uri()),
            shas[1].clone(),
            9,
            "mod.jar",
        );

        update_one(
            td_data.path(),
            root,
            &shas[0],
            v2,
            vec![],
            &nop_progress(),
            &ProgressCount::default(),
        )
        .await
        .unwrap();

        assert_eq!(
            std::fs::read(installed::mods_dir(root).join("mod.jar")).unwrap(),
            b"new-bytes"
        );
        let rows = installed::list(root).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].sha1, shas[1]);
    }

    #[tokio::test]
    async fn update_one_proceeds_when_the_old_row_is_gone() {
        let (s, shas) = serve(&[("/v2.jar", b"v2")]).await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let root = td_inst.path();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let v2 = fake_version(format!("{}/v2.jar", s.uri()), shas[0].clone(), 2, "v2.jar");

        update_one(
            td_data.path(),
            root,
            "0000000000000000000000000000000000000000",
            v2,
            vec![],
            &nop_progress(),
            &ProgressCount::default(),
        )
        .await
        .unwrap();

        assert!(installed::mods_dir(root).join("v2.jar").exists());
    }

    /// Unlike `install_batch`, `mods_update_one` has no manifest-extras
    /// discovery step — the target + its required deps are the whole set
    /// before phase 1 starts, so `count.total` is `1 + required_deps.len()`
    /// from the very first tick (never `0`, unlike the install-with-deps
    /// path's manifest-extra window).
    #[tokio::test]
    async fn update_one_progress_total_is_target_plus_required_deps() {
        let s = MockServer::start().await;
        let oldb = b"total-v1";
        let pb = b"total-v2";
        let d1b = b"total-dep1";
        let d2b = b"total-dep2";
        let olds = hex::encode(Sha1::digest(oldb));
        let ps = hex::encode(Sha1::digest(pb));
        let d1s = hex::encode(Sha1::digest(d1b));
        let d2s = hex::encode(Sha1::digest(d2b));
        for (p, body) in [
            ("/t-old.jar", oldb.to_vec()),
            ("/t-p2.jar", pb.to_vec()),
            ("/t-d1.jar", d1b.to_vec()),
            ("/t-d2.jar", d2b.to_vec()),
        ] {
            Mock::given(method("GET"))
                .and(path(p))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
                .mount(&s)
                .await;
        }
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_one(
            td_data.path(),
            td_inst.path(),
            fake_version(
                format!("{}/t-old.jar", s.uri()),
                olds.clone(),
                oldb.len() as u64,
                "t-old.jar",
            ),
            None,
            &nop_progress(),
        )
        .await
        .unwrap();
        let target = fake_version(
            format!("{}/t-p2.jar", s.uri()),
            ps.clone(),
            pb.len() as u64,
            "t-p2.jar",
        );
        let dep1 = fake_version(
            format!("{}/t-d1.jar", s.uri()),
            d1s.clone(),
            d1b.len() as u64,
            "t-d1.jar",
        );
        let dep2 = fake_version(
            format!("{}/t-d2.jar", s.uri()),
            d2s.clone(),
            d2b.len() as u64,
            "t-d2.jar",
        );

        let count = ProgressCount::default();
        let outcome = update_one(
            td_data.path(),
            td_inst.path(),
            &olds,
            target,
            vec![dep1, dep2],
            &nop_progress(),
            &count,
        )
        .await
        .unwrap();
        assert_eq!(outcome.deps.len(), 2);
        // 1 (target) + 2 (required deps) = 3, and by the time update_one
        // returns current has advanced through every item in phase 1.
        let (current, total) = count.snapshot();
        assert_eq!(total, 3);
        assert_eq!(current, 3);
    }

    #[tokio::test]
    async fn update_one_rejects_distribution_disabled_target() {
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let mut v = fake_version("https://example/x.jar".into(), "aa".into(), 0, "x.jar");
        v.primary_file.distribution_allowed = false;
        let r = update_one(
            td_data.path(),
            td_inst.path(),
            "nonexistent",
            v,
            vec![],
            &nop_progress(),
            &ProgressCount::default(),
        )
        .await;
        assert!(matches!(r, Err(Error::ModsDistributionDisabled { .. })));
    }

    #[tokio::test]
    async fn update_one_rejects_unsafe_target_filename_before_io() {
        let _g = test_lock();
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        // Hostile filename on the update target. No mock server / allowed hosts:
        // the Phase-1 guard must reject before any cache-warming network I/O.
        let v = fake_version(
            "http://127.0.0.1:1/evil.jar".into(),
            "0".repeat(40),
            0,
            "../../evil.jar",
        );
        let r = update_one(
            td_data.path(),
            td_inst.path(),
            "nonexistent",
            v,
            vec![],
            &nop_progress(),
            &ProgressCount::default(),
        )
        .await;
        assert!(
            matches!(&r, Err(Error::ModsUnsafeFilename { filename }) if filename == "../../evil.jar"),
            "expected ModsUnsafeFilename, got {r:?}"
        );
        assert!(!installed::mods_dir(td_inst.path()).exists());
    }

    /// A pack version served from `s` at `/{filename}`.
    async fn served_asset(s: &MockServer, filename: &str, body: &[u8]) -> ModVersion {
        Mock::given(method("GET"))
            .and(path(format!("/{filename}")))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.to_vec()))
            .mount(s)
            .await;
        fake_version(
            format!("{}/{filename}", s.uri()),
            hex::encode(Sha1::digest(body)),
            body.len() as u64,
            filename,
        )
    }

    /// The row is named after the project, never after the version: Modrinth's
    /// «Fast Better Grass» names its versions by number, so its version title
    /// is «26.2» — the name the Installed list and the removal toast printed.
    #[tokio::test]
    async fn install_asset_tracked_records_the_name_it_is_given_not_the_version_title() {
        use crate::mods::platform::ContentKind;
        let s = MockServer::start().await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let mut v = served_asset(&s, "FastBetterGrass-26.2.zip", b"fbg-bytes").await;
        v.name = "26.2".into();

        let row = install_asset_tracked(
            td_data.path(),
            td_inst.path(),
            ContentKind::ResourcePack,
            &v,
            "Fast Better Grass",
            &nop_progress(),
        )
        .await
        .unwrap();

        let listed = crate::mods::assets::list(td_inst.path(), ContentKind::ResourcePack)
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Fast Better Grass");
        assert_eq!(row, listed[0], "the returned row is the recorded one");
    }

    #[tokio::test]
    async fn install_asset_tracked_routes_shader_and_records() {
        use crate::mods::platform::ContentKind;
        let body = b"shader-bytes";
        let sha = hex::encode(Sha1::digest(body));
        let s = MockServer::start().await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let v = served_asset(&s, "Complementary-r5.3.zip", body).await;
        install_asset_tracked(
            td_data.path(),
            td_inst.path(),
            ContentKind::Shader,
            &v,
            "Complementary",
            &nop_progress(),
        )
        .await
        .unwrap();
        assert!(td_inst
            .path()
            .join(".minecraft/shaderpacks/Complementary-r5.3.zip")
            .exists());
        let listed = crate::mods::assets::list(td_inst.path(), ContentKind::Shader)
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].filename, "Complementary-r5.3.zip");
        assert_eq!(listed[0].sha1, sha.to_ascii_lowercase());
    }

    #[tokio::test]
    async fn install_asset_tracked_routes_resourcepack() {
        use crate::mods::platform::ContentKind;
        let body = b"resourcepack-tracked-bytes";
        let s = MockServer::start().await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let v = served_asset(&s, "Faithful.zip", body).await;
        install_asset_tracked(
            td_data.path(),
            td_inst.path(),
            ContentKind::ResourcePack,
            &v,
            "Faithful",
            &nop_progress(),
        )
        .await
        .unwrap();
        assert!(td_inst
            .path()
            .join(".minecraft/resourcepacks/Faithful.zip")
            .exists());
        let listed = crate::mods::assets::list(td_inst.path(), ContentKind::ResourcePack)
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].filename, "Faithful.zip");
    }

    #[tokio::test]
    async fn install_asset_tracked_none_sha_rejects_no_file_no_registry() {
        // No-TOFU: a missing SHA-1 must abort before any IO — no file on disk
        // and no registry entry. Mirrors install_one's ModsSha1Unavailable gate.
        use crate::mods::platform::ContentKind;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let mut v = fake_version(
            "http://127.0.0.1:1/unreachable.zip".into(),
            String::new(),
            100,
            "NoSha.zip",
        );
        v.primary_file.sha1 = None;
        let r = install_asset_tracked(
            td_data.path(),
            td_inst.path(),
            ContentKind::Shader,
            &v,
            "NoSha",
            &nop_progress(),
        )
        .await;
        assert!(
            matches!(r, Err(Error::ModsSha1Unavailable)),
            "None sha must return ModsSha1Unavailable, got {r:?}"
        );
        // No file written.
        assert!(!td_inst
            .path()
            .join(".minecraft/shaderpacks/NoSha.zip")
            .exists());
        // No registry entry.
        let listed = crate::mods::assets::list(td_inst.path(), ContentKind::Shader)
            .await
            .unwrap();
        assert!(listed.is_empty());
    }

    // ── update_asset (replace semantics) ─────────────────────────────────

    /// Install `filename` with `body` served from the mock server, so an
    /// update_asset test starts from a realistic installed state (file on
    /// disk + registry row with platform identity, version_id "v1").
    async fn seed_installed_asset(
        s: &MockServer,
        td_data: &TempDir,
        td_inst: &TempDir,
        filename: &str,
        body: &[u8],
    ) {
        use crate::mods::platform::ContentKind;
        let mut v = served_asset(s, filename, body).await;
        v.version_id = "v1".into();
        install_asset_tracked(
            td_data.path(),
            td_inst.path(),
            ContentKind::Shader,
            &v,
            "Pack",
            &nop_progress(),
        )
        .await
        .unwrap();
    }

    /// A `ModVersion` targeting `filename` on the mock server, with the
    /// updated identity (version_id "v2").
    fn asset_target(s: &MockServer, filename: &str, body: &[u8]) -> ModVersion {
        let sha = hex::encode(Sha1::digest(body));
        let mut v = fake_version(
            format!("{}/{filename}", s.uri()),
            sha,
            body.len() as u64,
            filename,
        );
        v.version_id = "v2".into();
        v.version_number = "2.0".into();
        v
    }

    #[tokio::test]
    async fn update_asset_replaces_old_file_and_registry_row() {
        use crate::mods::platform::ContentKind;
        let s = MockServer::start().await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        seed_installed_asset(&s, &td_data, &td_inst, "BSL_v8.2.zip", b"old-bytes").await;

        let new_body = b"new-bytes";
        Mock::given(method("GET"))
            .and(path("/BSL_v8.3.zip"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(new_body.to_vec()))
            .mount(&s)
            .await;
        let outcome = update_asset(
            td_data.path(),
            td_inst.path(),
            ContentKind::Shader,
            "BSL_v8.2.zip",
            asset_target(&s, "BSL_v8.3.zip", new_body),
            "Pack",
            &nop_progress(),
        )
        .await
        .unwrap();
        assert_eq!(outcome.old_file_kept, None);

        let dir = td_inst.path().join(".minecraft/shaderpacks");
        assert!(dir.join("BSL_v8.3.zip").exists());
        assert!(
            !dir.join("BSL_v8.2.zip").exists(),
            "old file must be removed"
        );
        let listed = crate::mods::assets::list(td_inst.path(), ContentKind::Shader)
            .await
            .unwrap();
        assert_eq!(listed.len(), 1, "exactly one registry row after update");
        assert_eq!(listed[0].filename, "BSL_v8.3.zip");
        assert_eq!(listed[0].version_id.as_deref(), Some("v2"));
    }

    /// An update renames nothing: the new row carries the project title it is
    /// given, not the target version's title.
    #[tokio::test]
    async fn update_asset_records_the_name_it_is_given_not_the_target_title() {
        use crate::mods::platform::ContentKind;
        let s = MockServer::start().await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        seed_installed_asset(&s, &td_data, &td_inst, "FBG-26.1.zip", b"old-bytes").await;
        let new_body = b"new-bytes";
        Mock::given(method("GET"))
            .and(path("/FBG-26.2.zip"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(new_body.to_vec()))
            .mount(&s)
            .await;
        let mut target = asset_target(&s, "FBG-26.2.zip", new_body);
        target.name = "26.2".into();

        update_asset(
            td_data.path(),
            td_inst.path(),
            ContentKind::Shader,
            "FBG-26.1.zip",
            target,
            "Fast Better Grass",
            &nop_progress(),
        )
        .await
        .unwrap();

        let listed = crate::mods::assets::list(td_inst.path(), ContentKind::Shader)
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].filename, "FBG-26.2.zip");
        assert_eq!(listed[0].name, "Fast Better Grass");
    }

    /// The pack list reads the folder: an old file that cannot be removed keeps
    /// its row, and the update says so instead of hiding it.
    #[tokio::test]
    async fn update_asset_keeps_and_reports_an_old_file_it_cannot_remove() {
        use crate::mods::platform::ContentKind;
        let s = MockServer::start().await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        seed_installed_asset(&s, &td_data, &td_inst, "BSL_v8.2.zip", b"old-bytes").await;
        // A directory where the old file was: `remove_file` fails on every OS,
        // as it does on Windows for a pack the running game holds open.
        let dir = td_inst.path().join(".minecraft/shaderpacks");
        std::fs::remove_file(dir.join("BSL_v8.2.zip")).unwrap();
        std::fs::create_dir_all(dir.join("BSL_v8.2.zip").join("inner")).unwrap();

        let new_body = b"new-bytes";
        Mock::given(method("GET"))
            .and(path("/BSL_v8.3.zip"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(new_body.to_vec()))
            .mount(&s)
            .await;
        let outcome = update_asset(
            td_data.path(),
            td_inst.path(),
            ContentKind::Shader,
            "BSL_v8.2.zip",
            asset_target(&s, "BSL_v8.3.zip", new_body),
            "Pack",
            &nop_progress(),
        )
        .await
        .unwrap();

        assert!(outcome.old_file_kept.is_some(), "the kept file is reported");
        let listed = crate::mods::assets::list(td_inst.path(), ContentKind::Shader)
            .await
            .unwrap();
        let mut names: Vec<_> = listed.iter().map(|a| a.filename.as_str()).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            ["BSL_v8.2.zip", "BSL_v8.3.zip"],
            "the old row stays with its file"
        );
    }

    #[tokio::test]
    async fn update_asset_same_filename_overwrites_in_place() {
        use crate::mods::platform::ContentKind;
        let s = MockServer::start().await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        seed_installed_asset(&s, &td_data, &td_inst, "BSL.zip", b"old-bytes").await;

        let new_body = b"same-name-new-bytes";
        // Distinct URL path — same filename, new content.
        Mock::given(method("GET"))
            .and(path("/v2/BSL.zip"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(new_body.to_vec()))
            .mount(&s)
            .await;
        let sha = hex::encode(Sha1::digest(new_body));
        let mut target = fake_version(
            format!("{}/v2/BSL.zip", s.uri()),
            sha.clone(),
            new_body.len() as u64,
            "BSL.zip",
        );
        target.version_id = "v2".into();
        update_asset(
            td_data.path(),
            td_inst.path(),
            ContentKind::Shader,
            "BSL.zip",
            target,
            "Pack",
            &nop_progress(),
        )
        .await
        .unwrap();

        let listed = crate::mods::assets::list(td_inst.path(), ContentKind::Shader)
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].sha1, sha);
        assert!(td_inst
            .path()
            .join(".minecraft/shaderpacks/BSL.zip")
            .exists());
    }

    #[tokio::test]
    async fn update_asset_download_failure_leaves_old_intact() {
        use crate::mods::platform::ContentKind;
        let s = MockServer::start().await;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        seed_installed_asset(&s, &td_data, &td_inst, "BSL_v8.2.zip", b"old-bytes").await;

        Mock::given(method("GET"))
            .and(path("/BSL_v8.3.zip"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&s)
            .await;
        let r = update_asset(
            td_data.path(),
            td_inst.path(),
            ContentKind::Shader,
            "BSL_v8.2.zip",
            asset_target(&s, "BSL_v8.3.zip", b"never-served"),
            "Pack",
            &nop_progress(),
        )
        .await;
        assert!(r.is_err(), "404 download must fail the update");

        let dir = td_inst.path().join(".minecraft/shaderpacks");
        assert!(dir.join("BSL_v8.2.zip").exists(), "old file must survive");
        let listed = crate::mods::assets::list(td_inst.path(), ContentKind::Shader)
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].filename, "BSL_v8.2.zip");
    }

    #[tokio::test]
    async fn update_asset_rejects_unsafe_target_filename() {
        use crate::mods::platform::ContentKind;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let target = fake_version(
            "http://127.0.0.1:1/unreachable.zip".into(),
            "aa".into(),
            1,
            "../../evil.zip",
        );
        let r = update_asset(
            td_data.path(),
            td_inst.path(),
            ContentKind::Shader,
            "old.zip",
            target,
            "Pack",
            &nop_progress(),
        )
        .await;
        assert!(
            matches!(&r, Err(Error::ModsUnsafeFilename { filename }) if filename == "../../evil.zip"),
            "expected ModsUnsafeFilename, got {r:?}"
        );
    }

    #[tokio::test]
    async fn update_asset_rejects_distribution_disabled() {
        use crate::mods::platform::ContentKind;
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();
        let mut target = fake_version(
            "http://127.0.0.1:1/unreachable.zip".into(),
            "aa".into(),
            1,
            "Pack.zip",
        );
        target.primary_file.distribution_allowed = false;
        let r = update_asset(
            td_data.path(),
            td_inst.path(),
            ContentKind::Shader,
            "old.zip",
            target,
            "Pack",
            &nop_progress(),
        )
        .await;
        assert!(
            matches!(r, Err(Error::ModsDistributionDisabled { .. })),
            "expected ModsDistributionDisabled"
        );
    }

    #[tokio::test]
    async fn fetch_to_cache_md5_warms_cache_and_returns_sha1() {
        use md5::Digest as _;
        let body = b"atl-md5-mod";
        let md5_hex = hex::encode(md5::Md5::digest(body));
        let sha1_hex = hex::encode(Sha1::digest(body));
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/m.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.to_vec()))
            .mount(&s)
            .await;
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let data = TempDir::new().unwrap();
        let noop: ProgressFn = Box::new(|_, _, _| {});
        let (path, got_sha1) = fetch_to_cache_md5(
            data.path(),
            &format!("{}/m.jar", s.uri()),
            &md5_hex,
            body.len() as f64,
            "modpacks",
            &noop,
        )
        .await
        .unwrap();
        assert_eq!(got_sha1, sha1_hex);
        assert!(
            path.exists(),
            "cache entry must exist under the computed sha1"
        );
        assert_eq!(path, cache::cache_path_for(data.path(), &sha1_hex));
    }

    #[test]
    fn safe_asset_remove_path_rejects_escape() {
        use crate::mods::platform::ContentKind;
        let root = std::path::Path::new("/tmp/inst");
        // Traversal with ..
        assert!(
            safe_asset_remove_path(root, ContentKind::Shader, "../../evil").is_err(),
            "../../evil should be rejected"
        );
        // Backslash separator
        assert!(
            safe_asset_remove_path(root, ContentKind::Shader, r"sub\evil.zip").is_err(),
            r"sub\evil.zip should be rejected"
        );
        // Absolute path component
        assert!(
            safe_asset_remove_path(root, ContentKind::Shader, "/abs/evil.zip").is_err(),
            "/abs/evil.zip should be rejected"
        );
        // Empty filename produces empty rel → rejected
        assert!(
            safe_asset_remove_path(root, ContentKind::ResourcePack, "").is_err(),
            "empty filename should be rejected"
        );
        // Normal basename is accepted
        assert!(
            safe_asset_remove_path(root, ContentKind::Shader, "Complementary.zip").is_ok(),
            "Complementary.zip should be accepted"
        );
        assert!(
            safe_asset_remove_path(root, ContentKind::ResourcePack, "Faithful.zip").is_ok(),
            "Faithful.zip should be accepted"
        );
    }

    // ====================================================================
    // Shared-physical-file lifecycle
    //
    // The three properties the hardlink store must hold, each verified
    // against real NTFS semantics during design:
    //   * one mod installed into two instances is ONE physical file;
    //   * uninstalling from one instance leaves the other's bytes readable
    //     (the filesystem is the refcount — there is no refcount store);
    //   * disabling in one instance does not leak into the other (disable is
    //     a rename, which touches only that directory entry).
    //
    // No mock server: pre-seeding the cache makes `fetch_to_cache` a hit, so
    // the declared URL is never fetched.
    // ====================================================================

    /// Same-physical-file probe with no platform-specific API: mutate one name
    /// in place and see whether the other observes it. This is the one place
    /// allowed to write through a link — it asserts the very property
    /// production code must never rely on.
    fn shares_bytes_with(a: &Path, b: &Path, restore: &[u8]) -> bool {
        std::fs::write(a, b"MUTATED-THROUGH-OTHER-NAME").expect("mutate a");
        let shared = std::fs::read(b).expect("read b") == b"MUTATED-THROUGH-OTHER-NAME";
        std::fs::write(a, restore).expect("restore a");
        shared
    }

    #[tokio::test]
    async fn one_mod_in_two_instances_is_one_physical_file() {
        // Physical sharing requires the link path, so `FORCE_LINK_FAILURE` must
        // be absent. A test that installs no seam scope is NOT serialized
        // against one that does, and `test_seam::resolve` reads a
        // process-global table — so a sibling's forced-failure scope leaks in.
        // Taking the same mutex `scope` uses closes that race.
        let _lock = test_lock();
        let payload = b"SHARED-MOD-BYTES";
        let sha = hex::encode(Sha1::digest(payload));
        let td_data = TempDir::new().unwrap();
        let a = TempDir::new().unwrap();
        let b = TempDir::new().unwrap();
        cache::write_bytes(td_data.path(), &sha, payload)
            .await
            .unwrap();
        let v = || {
            fake_version(
                "https://example.invalid/s.jar".into(),
                sha.clone(),
                16,
                "s.jar",
            )
        };

        install_one(td_data.path(), a.path(), v(), None, &nop_progress())
            .await
            .unwrap();
        install_one(td_data.path(), b.path(), v(), None, &nop_progress())
            .await
            .unwrap();

        let ja = installed::mods_dir(a.path()).join("s.jar");
        let jb = installed::mods_dir(b.path()).join("s.jar");
        assert!(ja.exists() && jb.exists());
        assert!(
            shares_bytes_with(&ja, &jb, payload),
            "the two instances must share one physical file"
        );
    }

    #[tokio::test]
    async fn uninstalling_from_one_instance_leaves_the_other_intact() {
        let payload = b"SHARED-MOD-BYTES";
        let sha = hex::encode(Sha1::digest(payload));
        let td_data = TempDir::new().unwrap();
        let a = TempDir::new().unwrap();
        let b = TempDir::new().unwrap();
        cache::write_bytes(td_data.path(), &sha, payload)
            .await
            .unwrap();
        let v = || {
            fake_version(
                "https://example.invalid/s.jar".into(),
                sha.clone(),
                16,
                "s.jar",
            )
        };
        install_one(td_data.path(), a.path(), v(), None, &nop_progress())
            .await
            .unwrap();
        install_one(td_data.path(), b.path(), v(), None, &nop_progress())
            .await
            .unwrap();

        uninstall(a.path(), &sha).await.unwrap();

        assert!(!installed::mods_dir(a.path()).join("s.jar").exists());
        assert_eq!(
            std::fs::read(installed::mods_dir(b.path()).join("s.jar")).unwrap(),
            payload,
            "the surviving instance must keep readable bytes"
        );
        assert_eq!(
            std::fs::read(cache::cache_path_for(td_data.path(), &sha)).unwrap(),
            payload,
            "an instance-level uninstall must not touch the store entry"
        );
    }

    #[tokio::test]
    async fn disabling_in_one_instance_does_not_leak_into_the_other() {
        let payload = b"SHARED-MOD-BYTES";
        let sha = hex::encode(Sha1::digest(payload));
        let td_data = TempDir::new().unwrap();
        let a = TempDir::new().unwrap();
        let b = TempDir::new().unwrap();
        cache::write_bytes(td_data.path(), &sha, payload)
            .await
            .unwrap();
        let v = || {
            fake_version(
                "https://example.invalid/s.jar".into(),
                sha.clone(),
                16,
                "s.jar",
            )
        };
        install_one(td_data.path(), a.path(), v(), None, &nop_progress())
            .await
            .unwrap();
        install_one(td_data.path(), b.path(), v(), None, &nop_progress())
            .await
            .unwrap();

        disable(a.path(), &sha).await.unwrap();

        assert!(installed::mods_dir(a.path())
            .join("s.jar.disabled")
            .exists());
        assert!(
            installed::mods_dir(b.path()).join("s.jar").exists(),
            "B's enabled name must be untouched — disable renames one directory entry"
        );
        let b_mods = installed::list(b.path()).await.unwrap();
        assert_eq!(b_mods.len(), 1);
        assert!(b_mods[0].enabled, "B's registry must still say enabled");
    }

    /// A re-install of a DIFFERENT version over a shared jar must not write
    /// through the link. `install_one` refuses a same-filename/different-bytes
    /// install with `ModsFilenameConflict`, so the shared bytes stay intact —
    /// this pins that the guard fires before any write, now that a write would
    /// hit every instance rather than one.
    #[tokio::test]
    async fn conflicting_reinstall_over_a_shared_jar_leaves_bytes_untouched() {
        let old = b"OLD-SHARED-BYTES";
        let new = b"NEW-DIFFERENT-BYTES";
        let old_sha = hex::encode(Sha1::digest(old));
        let new_sha = hex::encode(Sha1::digest(new));
        let td_data = TempDir::new().unwrap();
        let a = TempDir::new().unwrap();
        let b = TempDir::new().unwrap();
        cache::write_bytes(td_data.path(), &old_sha, old)
            .await
            .unwrap();
        cache::write_bytes(td_data.path(), &new_sha, new)
            .await
            .unwrap();
        let shared = || {
            fake_version(
                "https://example.invalid/s.jar".into(),
                old_sha.clone(),
                old.len() as u64,
                "s.jar",
            )
        };
        install_one(td_data.path(), a.path(), shared(), None, &nop_progress())
            .await
            .unwrap();
        install_one(td_data.path(), b.path(), shared(), None, &nop_progress())
            .await
            .unwrap();

        let clashing = fake_version(
            "https://example.invalid/s.jar".into(),
            new_sha.clone(),
            new.len() as u64,
            "s.jar",
        );
        let err = install_one(td_data.path(), a.path(), clashing, None, &nop_progress())
            .await
            .unwrap_err();

        assert!(
            matches!(err, Error::ModsFilenameConflict { .. }),
            "expected a filename conflict, got {err:?}"
        );
        assert_eq!(
            std::fs::read(installed::mods_dir(b.path()).join("s.jar")).unwrap(),
            old,
            "the other instance's shared bytes must be untouched"
        );
    }
}
