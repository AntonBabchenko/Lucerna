//! Orchestrates: inspect → resolve name → create_instance → install N mods
//! → extract overrides. Emits typed progress events at each phase.

use crate::error::Error;
use crate::mods::install::{fetch_to_cache, install_asset, install_one, ProgressFn};
use crate::mods::installed::{PackOrigin, PackOriginFile};
use crate::mods::modpack::detect::detect_format;
use crate::mods::modpack::overrides;
use crate::mods::modpack::schema::*;
use crate::mods::modpack::{curseforge as cf_parse, modrinth as mr_parse};
use crate::mods::platform::{ModFile, ModSource, ModVersion};
use crate::tasks::{DetailOutcome, Fetched, TaskDetail, TaskOrigin};
use futures_util::stream::{self, StreamExt};

/// Concurrent download fan-out width for the modpack pre-warm pass. Matches
/// `assets`/`jre`/`libraries` so the network saturates the same way.
const MODPACK_PREWARM_CONCURRENCY: usize = 8;

pub async fn inspect(bytes: &[u8], cf_base: &str) -> Result<ModpackSummary, Error> {
    let fmt = detect_format(bytes)?;
    match fmt {
        ModpackFormat::Modrinth => mr_parse::parse(bytes),
        ModpackFormat::Curseforge => cf_parse::parse(bytes, cf_base).await,
        // FTB: pack-managed source — FTB packs are imported via the API
        // sidecar path (not a local archive). This arm is unreachable for
        // drag-drop inspect but required for exhaustiveness.
        ModpackFormat::Ftb => Err(Error::ModpackFormatUnknown),
        // ATLauncher: pack-managed source — imported via the API path.
        // Unreachable for drag-drop inspect but required for exhaustiveness.
        ModpackFormat::Atlauncher => Err(Error::ModpackFormatUnknown),
    }
}

/// Best-effort: if `install_path` lands in `resourcepacks/` or `shaderpacks/`,
/// record the file in the per-instance assets registry so it shows in the
/// Add-ons → Installed view. Non-asset paths (mods/, config/, …) are ignored —
/// they have no Installed tab. A registry-write failure is logged, never fatal:
/// the file is already on disk and tracked in `pack_origin`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn register_asset_if_applicable(
    instance_root: &std::path::Path,
    install_path: &str,
    filename: &str,
    sha1: &str,
    name: &str,
    source: Option<ModSource>,
    project_id: Option<String>,
    version_id: Option<String>,
) {
    let Some(kind) = crate::mods::install::content_kind_for_install_path(install_path) else {
        return;
    };
    let asset = crate::mods::assets::make_asset(
        kind,
        filename,
        sha1,
        source,
        project_id,
        version_id,
        name,
        chrono::Utc::now().to_rfc3339(),
    );
    if let Err(e) = crate::mods::assets::add(instance_root, asset).await {
        crate::diag!("[modpack::import] asset registry add failed (non-fatal): {e}");
    }
}

/// Build the immutable origin snapshot from the resolved summary and
/// the user-selected file slice. Pure: no I/O, easy to unit-test. Called
/// once at the end of a successful import; the snapshot lives in
/// `installed-mods.json` so the launcher can later diff against the live
/// installed-mods list without re-parsing the .mrpack/.zip.
pub fn build_pack_origin(
    summary: &ModpackSummary,
    selected: &[&ModpackFile],
    mrpack_project_id: Option<String>,
    pack_name: &str,
) -> PackOrigin {
    let source = match summary.format {
        ModpackFormat::Modrinth => ModSource::Modrinth,
        ModpackFormat::Curseforge => ModSource::Curseforge,
        // FTB: pack-managed source — provenance is Ftb.
        ModpackFormat::Ftb => ModSource::Ftb,
        // ATLauncher: pack-managed source — provenance is Atlauncher.
        ModpackFormat::Atlauncher => ModSource::Atlauncher,
    };
    let files = selected
        .iter()
        .map(|f| PackOriginFile {
            sha1: f.sha1.clone(),
            name: f.name.clone(),
            filename: f.filename.clone(),
            install_path: f.install_path.clone(),
            url: f.url.clone(),
            size: f.size,
            project_id: f.project_id.clone(),
            version_id: f.version_id.clone(),
            env_client: f.env_client,
            source: f.source,
        })
        .collect();
    PackOrigin {
        project_id: mrpack_project_id,
        source,
        project_name: pack_name.to_string(),
        version: summary.version.clone(),
        files,
        missing_mods: summary
            .unresolvable
            .iter()
            .filter(|u| {
                matches!(
                    u.reason,
                    UnresolvableReason::DistributionDisabled
                        | UnresolvableReason::HostNotAllowed
                        | UnresolvableReason::MissingChecksum
                        | UnresolvableReason::SourceUnavailable
                        | UnresolvableReason::UnsupportedType
                )
            })
            .cloned()
            .collect(),
        // Populated by the orchestrator after override extraction reports
        // which oversized bundled files it skipped. build_pack_origin is
        // pure (no archive access), so it always starts empty here.
        skipped_overrides: vec![],
        resolved_missing: Vec::new(),
        manual_supplied: vec![],
        // Populated by the orchestrator after it scans the installed mods for
        // jars built for a loader family this instance cannot load.
        // build_pack_origin is pure (no disk access), so it starts empty.
        inert_loader_jars: vec![],
        share: None,
    }
}

/// Rebuild the `pack_origin` notes for a freshly-applied pack version.
///
/// `build_pack_origin` is pure — no disk or archive access — so it always starts
/// `skipped_overrides` / `resolved_missing` / `inert_loader_jars` empty and the
/// import orchestrator fills them in afterwards. An apply has no orchestrator
/// pass, so without this the drawer's "Bundled files skipped" / "Files that
/// won't load" sections and the user's resolved-missing acknowledgments are
/// wiped on every version change.
///
/// The two carried fields describe state an apply cannot alter:
/// - `skipped_overrides` — an apply deliberately never re-extracts the archive's
///   `overrides/`, so the oversized bundled files it skipped at import time are
///   still exactly where they were. The note stays true by construction.
/// - `manual_supplied` — kept for entries the new version still lists.
/// - `resolved_missing` — the user's "I installed a substitute for this blocked
///   mod" acknowledgments. `missing_mod_state` already self-heals these against
///   the live registry, so an entry that no longer applies is inert, not wrong.
///
/// `inert_loader_jars` is **not** carried: it is a disk classification, and the
/// caller passes a freshly-computed one. Carrying it would go stale on a loader
/// change (an inert jar may now load, and vice versa), and clearing it would
/// blank the warning at exactly the moment a loader migration makes it most
/// useful. Recomputing is both cheaper to reason about and always accurate.
pub(crate) fn with_carried_notes(
    mut new_origin: PackOrigin,
    old: PackOrigin,
    fresh_inert_loader_jars: Vec<InertLoaderJar>,
) -> PackOrigin {
    // Which friend's file this is: without it no newer one would find the instance.
    new_origin.share = old.share;
    new_origin.skipped_overrides = old.skipped_overrides;
    new_origin.resolved_missing = old.resolved_missing;
    // A supply note outlives an update by the same rule the diff keeps the file
    // by (spec §4.5): the new pack lists the same key, the same sha1, or the same
    // md5 the note's key names. The note is re-keyed to that new entry.
    new_origin.manual_supplied = old
        .manual_supplied
        .into_iter()
        .filter_map(|mut s| {
            let md5 = s.key.strip_prefix("md5:").map(str::to_string);
            let entry = new_origin
                .missing_mods
                .iter()
                .find(|e| crate::mods::manual_downloads::state::entry_key(e) == s.key)
                .or_else(|| {
                    new_origin.missing_mods.iter().find(|e| {
                        e.sha1
                            .as_deref()
                            .is_some_and(|x| x.eq_ignore_ascii_case(&s.sha1))
                            || md5.as_deref().is_some_and(|m| {
                                e.meta
                                    .md5
                                    .as_deref()
                                    .is_some_and(|x| x.eq_ignore_ascii_case(m))
                            })
                    })
                })?;
            s.key = crate::mods::manual_downloads::state::entry_key(entry);
            Some(s)
        })
        .collect();
    new_origin.inert_loader_jars = fresh_inert_loader_jars;
    new_origin
}

/// Scan jars in `mods_dir`, returning those built for a loader family the
/// `instance_loader` cannot load (inert here). Best-effort: an unreadable jar
/// is skipped, never fatal. Deduped by filename. Loader-FAMILY only (delegates
/// to `compat_verdict`; MC-version mismatch is deliberately ignored — it
/// false-positives on bundled jars). A Vanilla instance has no loader family,
/// so nothing is ever flagged.
///
/// `instance_mc` feeds compat_verdict's per-loader descriptor acceptance
/// (spec D7): NeoForge opens Forge's `mods.toml` only in the 1.20.1–1.20.4
/// era, so whether a forge-toml jar is inert on a NeoForge instance depends
/// on the Minecraft version. This function still never judges the MC version
/// AXIS itself — the parameter only disambiguates the loader's own reader.
pub(crate) fn classify_inert_loader_jars(
    mods_dir: &std::path::Path,
    instance_loader: crate::instances::schema::LoaderKind,
    instance_mc: &str,
) -> Vec<InertLoaderJar> {
    let Ok(entries) = std::fs::read_dir(mods_dir) else {
        return Vec::new();
    };
    // Same exception the live compat scan makes: with Sinytra Connector present
    // a Fabric jar on a Forge-family instance is loaded, not inert, so listing
    // it under "files that won't load" would be wrong here too.
    let connector = dir_has_connector(mods_dir);
    let mut out: Vec<InertLoaderJar> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("jar") {
            continue;
        }
        let Some(filename) = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(meta) = crate::mods::local::read_jar_meta(&bytes) else {
            continue;
        };
        let verdict =
            crate::mods::local::compat_verdict(&meta, instance_loader, instance_mc, connector);
        if verdict.loader_mismatch {
            out.push(InertLoaderJar {
                filename,
                // loader_mismatch is only set when the jar declares a non-empty
                // family set, so compat_verdict always carries a detected_loader
                // label here — the unwrap_or_default "" fallback is unreachable.
                detected_loader: verdict.detected_loader.unwrap_or_default(),
            });
        }
    }
    dedupe_inert(out)
}

/// Sync twin of `local::connector_installed` for the raw-directory scan: this
/// path runs before (or without) a mod registry, so it filters candidates by
/// filename alone and proves them by descriptor.
fn dir_has_connector(mods_dir: &std::path::Path) -> bool {
    let Ok(entries) = std::fs::read_dir(mods_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("jar") {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // No registry here, so there is no display name to match on.
        if !crate::mods::local::looks_like_connector(name, "") {
            continue;
        }
        if std::fs::read(&path).is_ok_and(|b| crate::mods::local::jar_is_connector(&b)) {
            return true;
        }
    }
    false
}

/// Collapse duplicate `InertLoaderJar` entries by filename, keeping first seen.
fn dedupe_inert(mut jars: Vec<InertLoaderJar>) -> Vec<InertLoaderJar> {
    let mut seen = std::collections::HashSet::new();
    jars.retain(|j| seen.insert(j.filename.clone()));
    jars
}

/// A pack-origin file is a *tracked mod* iff it lands as a direct child
/// of `mods/` with a `.jar` extension — exactly what the installed-mods
/// scan (and Forge's loader) recognises. Anything else under `mods/` —
/// a `.zip` resource pack, or a nested `mods/<repo>/…/x.jar` bundled
/// library — is an asset whose presence is verified on disk, not via
/// the mod registry.
pub(crate) fn is_tracked_mod(install_path: &str) -> bool {
    install_path
        .strip_prefix("mods/")
        .is_some_and(|rest| !rest.is_empty() && !rest.contains('/') && rest.ends_with(".jar"))
}

/// Diff the immutable pack-origin snapshot against live instance state.
/// A `mods/*` origin file is "present" iff its SHA-1 is in the installed
/// mod registry; a non-`mods/` (asset) origin file is "present" iff its
/// `install_path` is in `asset_present` (computed by the caller via a
/// filesystem stat). A `missing_mods` entry is judged from `on_disk` — the
/// sha1 of the bytes on disk now (`manual_downloads::evidence`), never from a
/// file name or the registry's recorded digest. Pure — unit-tested independently.
pub fn compute_status(
    origin: PackOrigin,
    installed: &[crate::mods::platform::InstalledMod],
    asset_present: &std::collections::HashSet<String>,
    on_disk: &std::collections::HashSet<String>,
) -> crate::mods::modpack::schema::ModpackStatus {
    let installed_shas: Vec<String> = installed
        .iter()
        .map(|m| m.sha1.to_ascii_lowercase())
        .collect();
    let installed_set: std::collections::HashSet<&String> = installed_shas.iter().collect();

    let missing_mods = crate::mods::manual_downloads::state::statuses(&origin, installed, on_disk);
    let supplied_shas =
        crate::mods::manual_downloads::state::supplied_shas(&origin, &missing_mods, on_disk);

    // Mod SHAs the pack declared (and files supplied for it) — used for the
    // user-additions count.
    let origin_mod_shas: std::collections::HashSet<String> = origin
        .files
        .iter()
        .filter(|f| is_tracked_mod(&f.install_path))
        .map(|f| f.sha1.to_ascii_lowercase())
        .chain(supplied_shas.iter().cloned())
        .collect();

    let removed_files: Vec<PackOriginFile> = origin
        .files
        .iter()
        .filter(|f| {
            if is_tracked_mod(&f.install_path) {
                !installed_set.contains(&f.sha1.to_ascii_lowercase())
            } else {
                !asset_present.contains(&f.install_path)
            }
        })
        .cloned()
        .collect();

    let added_count: u32 = installed_shas
        .iter()
        .filter(|s| !origin_mod_shas.contains(*s))
        .count() as u32;

    let is_modified = !removed_files.is_empty() || added_count > 0;

    crate::mods::modpack::schema::ModpackStatus {
        origin,
        installed_shas,
        removed_files,
        added_count,
        is_modified,
        missing_mods,
        // Reading the completer's manifest needs the instance directory; this
        // function is pure, so the command fills it in afterwards.
        pack_completion: None,
        supplied_shas,
    }
}

/// Diff a new pack version's `files[]` against the installed
/// `pack_origin`. Only URL-bearing entries are considered on both sides
/// — `overrides/`-bundled entries (empty `url`) are excluded; a normal
/// update never touches `overrides/`. Files are matched by `project_id`;
/// equal SHA-1 = unchanged, different = updated, unmatched = added/removed.
/// Pure — unit-tested independently.
pub fn compute_update_diff(
    new_summary: &crate::mods::modpack::schema::ModpackSummary,
    current_origin: &PackOrigin,
    supplied: &[crate::mods::manual_downloads::state::SuppliedOld],
    instance_mc_version: &str,
    instance_loader: crate::mods::platform::LoaderKind,
    instance_loader_version: &Option<String>,
) -> crate::mods::modpack::schema::ModpackUpdateDiff {
    use crate::mods::modpack::schema::{ModpackUpdateDiff, ModpackUpdateEntry, ModpackVersionBump};
    use std::collections::HashMap;

    let old_by_project: HashMap<&str, &PackOriginFile> = current_origin
        .files
        .iter()
        .filter(|f| !f.url.is_empty())
        .map(|f| (f.project_id.as_str(), f))
        .collect();
    let new_by_project: HashMap<&str, &ModpackFile> = new_summary
        .files
        .iter()
        .filter(|f| !f.url.is_empty())
        .map(|f| (f.project_id.as_str(), f))
        .collect();

    let mut added = vec![];
    let mut updated = vec![];
    for (pid, nf) in &new_by_project {
        match old_by_project.get(pid) {
            None => added.push((*nf).clone()),
            Some(of) => {
                if !of.sha1.eq_ignore_ascii_case(&nf.sha1) {
                    updated.push(ModpackUpdateEntry {
                        old: (*of).clone(),
                        new: (*nf).clone(),
                    });
                }
            }
        }
    }
    let removed: Vec<PackOriginFile> = old_by_project
        .iter()
        .filter(|(pid, _)| !new_by_project.contains_key(*pid))
        .map(|(_, of)| (*of).clone())
        .collect();

    use crate::mods::manual_downloads::state::{entry_key, is_actionable};
    // Supplied files (spec §4.5): kept when the new version still lists the
    // same file — same key, sha1 or md5 — removed otherwise.
    let new_keys: std::collections::HashSet<String> =
        new_summary.unresolvable.iter().map(entry_key).collect();
    let new_shas: std::collections::HashSet<String> = new_summary
        .files
        .iter()
        .map(|f| f.sha1.to_ascii_lowercase())
        .chain(
            new_summary
                .unresolvable
                .iter()
                .filter_map(|u| u.sha1.as_deref().map(str::to_ascii_lowercase)),
        )
        .collect();
    let new_md5s: std::collections::HashSet<String> = new_summary
        .unresolvable
        .iter()
        .filter_map(|u| u.meta.md5.as_deref().map(str::to_ascii_lowercase))
        .collect();
    let kept: std::collections::HashSet<String> = supplied
        .iter()
        .filter(|s| {
            new_keys.contains(&s.key)
                || new_shas.contains(&s.file.sha1.to_ascii_lowercase())
                || s.md5.as_ref().is_some_and(|m| new_md5s.contains(m))
        })
        .map(|s| s.file.sha1.to_ascii_lowercase())
        .collect();
    let mut removed = removed;
    removed.extend(
        supplied
            .iter()
            .filter(|s| !kept.contains(&s.file.sha1.to_ascii_lowercase()))
            .map(|s| s.file.clone()),
    );
    // A supplied file the new version can now download is already in place.
    added.retain(|f| !kept.contains(&f.sha1.to_ascii_lowercase()));
    let manual_downloads = new_summary
        .unresolvable
        .iter()
        .filter(|u| is_actionable(u))
        .filter(|u| {
            let key = entry_key(u);
            !supplied.iter().any(|s| {
                s.key == key
                    || u.sha1
                        .as_deref()
                        .is_some_and(|x| x.eq_ignore_ascii_case(&s.file.sha1))
                    || (u.meta.md5.is_some()
                        && u.meta.md5.as_deref().map(str::to_ascii_lowercase) == s.md5)
            })
        })
        .count() as u32;

    let version_bump = if new_summary.game_version != instance_mc_version
        || new_summary.loader != instance_loader
        || &new_summary.loader_version != instance_loader_version
    {
        Some(ModpackVersionBump {
            old_game_version: instance_mc_version.to_string(),
            new_game_version: new_summary.game_version.clone(),
            old_loader_version: instance_loader_version.clone(),
            new_loader_version: new_summary.loader_version.clone(),
        })
    } else {
        None
    };

    ModpackUpdateDiff {
        added,
        removed,
        updated,
        version_bump,
        new_version_number: new_summary.version.clone(),
        manual_downloads,
    }
}

/// Sha1s (new-version, lowercased) of updated pack files whose OLD installed
/// record the user had disabled — the update must re-install them disabled,
/// not silently re-enable them. `added` files are never carried (new content,
/// no prior user intent).
pub(crate) fn carry_disabled_shas(
    installed: &[crate::mods::platform::InstalledMod],
    diff: &crate::mods::modpack::schema::ModpackUpdateDiff,
) -> Vec<String> {
    let disabled: std::collections::HashSet<String> = installed
        .iter()
        .filter(|m| !m.enabled)
        .map(|m| m.sha1.to_ascii_lowercase())
        .collect();
    diff.updated
        .iter()
        .filter(|e| disabled.contains(&e.old.sha1.to_ascii_lowercase()))
        .map(|e| e.new.sha1.to_ascii_lowercase())
        .collect()
}

/// Synthesise a `ModVersion` from a live `ModpackFile` so both the
/// import orchestrator and the update orchestrator can feed it to
/// `install_one`. Shared helper — extract once, use everywhere.
pub fn modpack_file_to_mod_version(
    file: &ModpackFile,
    game_version: &str,
    loader: crate::mods::platform::LoaderKind,
) -> ModVersion {
    // Emit None for an empty/whitespace sha1 so install_one's sha-guard
    // (`ok_or(Error::ModsSha1Unavailable)`) rejects the file rather than
    // silently installing an unverifiable archive (no-TOFU, Principle B.6).
    let sha1 = {
        let s = file.sha1.trim();
        if s.is_empty() {
            None
        } else {
            Some(s.to_string())
        }
    };
    ModVersion {
        source: file.source,
        project_id: file.project_id.clone(),
        version_id: file.version_id.clone(),
        name: file.name.clone(),
        version_number: String::new(),
        mc_versions: vec![game_version.to_string()],
        loaders: vec![loader],
        primary_file: ModFile {
            filename: file.filename.clone(),
            url: file.url.clone(),
            sha1,
            size: file.size,
            distribution_allowed: true,
            sha256: None,
        },
        deps: vec![],
        published_at: None,
    }
}

/// Synthesise a `ModVersion` from a frozen `PackOriginFile` so the
/// restore path can reuse `install_one`. The pack-origin snapshot
/// carries every field needed (sha, url, project_id, version_id,
/// env_client) — the only fields we have to fabricate are
/// `mc_versions`, `loaders`, and `version_number` (the snapshot never
/// recorded a display version_number since the .mrpack/.zip parsers
/// drop it; we leave it blank like the original import did).
/// `distribution_allowed` is set to `true` because the origin file is
/// only ever written for files we successfully installed via the import
/// pipeline, which already enforces the distribution-allowed check.
pub fn pack_origin_file_to_mod_version(
    f: &PackOriginFile,
    mc_version: &str,
    loader: crate::mods::platform::LoaderKind,
) -> ModVersion {
    // Emit None for an empty/whitespace sha1 so install_one's sha-guard
    // rejects the file rather than installing an unverifiable archive
    // (no-TOFU, Principle B.6). The pack-origin snapshot is only written
    // for successfully installed files, so an empty sha here is a
    // defensive guard against corrupt snapshot data.
    let sha1 = {
        let s = f.sha1.trim();
        if s.is_empty() {
            None
        } else {
            Some(s.to_string())
        }
    };
    ModVersion {
        source: f.source,
        project_id: f.project_id.clone(),
        version_id: f.version_id.clone(),
        name: f.name.clone(),
        version_number: String::new(),
        mc_versions: vec![mc_version.to_string()],
        loaders: vec![loader],
        primary_file: ModFile {
            filename: f.filename.clone(),
            url: f.url.clone(),
            sha1,
            size: f.size,
            distribution_allowed: true,
            sha256: None,
        },
        deps: vec![],
        published_at: None,
    }
}

/// Pick the pack's display name. The platform project name (Modrinth
/// `title` / CurseForge `name`) is authoritative; the archive's internal
/// `name` field is author-controlled free text — some authors set it to
/// the version string — so it is used only as a fallback when no platform
/// metadata could be fetched. An empty / whitespace-only platform name is
/// treated as "not available".
fn resolve_pack_name(platform_name: Option<&str>, archive_name: &str) -> String {
    match platform_name.map(str::trim) {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => archive_name.to_string(),
    }
}

pub fn resolve_name(desired: &str, existing: &[String]) -> Result<String, Error> {
    if !existing.iter().any(|e| e == desired) {
        return Ok(desired.into());
    }
    for n in 2..=999u32 {
        let candidate = format!("{desired} ({n})");
        if !existing.iter().any(|e| e == &candidate) {
            return Ok(candidate);
        }
    }
    Err(Error::ModpackInstanceCreationFailed {
        details: format!("name collision: 999 suffix attempts exhausted for '{desired}'"),
    })
}

/// Selected files eligible for the concurrent pre-warm pass: sha1-keyed
/// (no `md5`), non-empty sha1, deduplicated by lowercased sha1. Returns
/// `(url, sha1_lower, size)` ready to feed straight to `fetch_to_cache`.
///
/// - **md5 files are excluded** — ATLauncher's `fetch_to_cache_md5` keys the
///   cache on the *computed* sha1 (unknown up front), so it cannot cache-hit
///   and pre-warming would double-download. They stay on the serial path.
/// - **empty-sha files are excluded** — the serial path rejects them anyway
///   (no-TOFU), so there is nothing to warm.
/// - **deduplicated by sha1** so no two concurrent tasks race on the same
///   `<sha>.tmp` (the cache miss-path writes a sha-keyed temp file).
///
/// The lowercasing mirrors `install_one`/`install_asset`, which both
/// `sha.to_ascii_lowercase()` before `fetch_to_cache` — matching the key
/// guarantees the serial loop's fetch is an instant cache hit.
/// Concurrent cache pre-warm for a set of pack files — see the HIGH-5 comment
/// in `install_resolved_pack` for the rationale. Dedups by sha1; md5-keyed and
/// empty-sha files are excluded; errors are swallowed (the caller's serial
/// apply loop stays the single source of truth for per-file success/failure).
/// Shared by fresh import and `modpack_apply_update`.
pub async fn prewarm_cache(
    data_dir: &std::path::Path,
    files: &[&ModpackFile],
    progress: &crate::mods::install::ProgressFn,
) {
    let targets = prewarm_targets(files);
    if targets.is_empty() {
        return;
    }
    stream::iter(targets)
        .map(|(url, sha, size)| async move {
            let _ = fetch_to_cache(data_dir, &url, &sha, size, "modpacks", progress).await;
        })
        .buffer_unordered(MODPACK_PREWARM_CONCURRENCY)
        .collect::<Vec<()>>()
        .await;
}

fn prewarm_targets(selected: &[&ModpackFile]) -> Vec<(String, String, f64)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for f in selected {
        if f.md5.is_some() {
            continue;
        }
        let sha = f.sha1.trim().to_ascii_lowercase();
        if sha.is_empty() {
            continue;
        }
        if seen.insert(sha.clone()) {
            out.push((f.url.clone(), sha, f.size));
        }
    }
    out
}

/// Build one `TaskDetail` row for a `ModpackFile` seen by the fresh-import
/// per-file loop. `sha1` is a parameter — not derived from `file.sha1`
/// internally — because the ATLauncher md5-resolve-failure path never
/// learns the real sha1 and must report `None`, not the md5-as-sha1
/// selection token. Trimmed and empty-checked the same way
/// `modpack_file_to_mod_version` treats `ModFile.sha1`, so a blank sha1
/// never surfaces as a fake identity. `bytes` is the manifest's DECLARED
/// size (`ModpackFile::size`) — never verified against what actually
/// landed on disk.
///
/// `pub(crate)`: also reused by `mods::modpack::apply` (the modpack-update
/// phase 2) so the two per-file install reports stay byte-for-byte consistent
/// instead of drifting apart.
pub(crate) fn modpack_file_detail(
    file: &ModpackFile,
    sha1: Option<&str>,
    outcome: DetailOutcome,
) -> TaskDetail {
    TaskDetail {
        name: file.name.clone(),
        install_path: file.install_path.clone(),
        origin: file.source.into(),
        host: crate::network::request::host_of(&file.url),
        bytes: Some(file.size),
        sha1: sha1
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        outcome,
    }
}

/// Build the `TaskDetail` row for a file the archive extractor wrote
/// directly to disk (`overrides/`). `ExtractedAsset` carries no
/// name/url/source (see its own doc comment), so this row always reports
/// `TaskOrigin::Archive` and `host: None` — mirrors how the origin snapshot
/// folds these in with an empty `url` a few lines below in
/// `install_resolved_pack`.
///
/// `fetched`/`placement`: the bytes came from the archive already held in
/// memory — no `fetch_to_cache` cache decision applies — and were written
/// via `store::place_bytes`, an independent per-instance copy, never a
/// `mod-cache/`-linked entry, so `Placement::Copied` is accurate.
/// `Fetched::Downloaded` is the closer of the two available variants: the
/// bytes are NOT "already sitting in the cache from a prior install" (the
/// definition of `Cached`) — they are fresh to this import.
pub(crate) fn extracted_asset_detail(asset: &overrides::ExtractedAsset) -> TaskDetail {
    TaskDetail {
        name: asset
            .filename
            .trim_end_matches(".jar")
            .trim_end_matches(".disabled")
            .to_string(),
        install_path: asset.install_path.clone(),
        origin: TaskOrigin::Archive,
        host: None,
        bytes: Some(asset.size as f64),
        sha1: Some(asset.sha1.clone()),
        outcome: DetailOutcome::Installed {
            fetched: Fetched::Downloaded,
            placement: crate::mods::store::Placement::Copied,
        },
    }
}

/// Build the `TaskDetail` row for an `overrides/` entry the extractor
/// skipped. A skipped entry is never read into memory (see
/// `overrides::extract`), so no sha1 exists to report.
fn skipped_override_detail(skipped: &SkippedOverride) -> TaskDetail {
    let reason = match skipped.reason {
        SkipReason::Size => "exceeds the per-file size cap",
        SkipReason::Synced => "this instance shares the file with other instances",
    };
    let name = skipped
        .path
        .rsplit('/')
        .next()
        .unwrap_or(&skipped.path)
        .to_string();
    TaskDetail {
        name,
        install_path: skipped.path.clone(),
        origin: TaskOrigin::Archive,
        host: None,
        bytes: Some(skipped.size),
        sha1: None,
        outcome: DetailOutcome::Skipped {
            reason: reason.to_string(),
        },
    }
}

/// The fresh-import per-file install loop, extracted from
/// `install_resolved_pack` so it can be driven directly in tests: it needs
/// only plain paths (`data_dir`/`instance_root`), not an `AppHandle`, and
/// this codebase has no test harness for mocking one (`install_resolved_pack`
/// itself has never been unit-tested end-to-end — only its pure helpers,
/// e.g. `build_pack_origin`, are).
///
/// Returns the pre-existing `(failures, resolved_for_origin)` pair
/// unchanged, plus one `TaskDetail` row per file for the install report.
/// Behaviour is otherwise identical to the loop this replaces — see the
/// inline comments carried over from there for the ATLauncher md5
/// pre-resolve step and the 97e2bd3 "record even on failure" invariant.
#[allow(clippy::too_many_arguments)]
async fn install_selected_files(
    data_dir: &std::path::Path,
    instance_root: &std::path::Path,
    selected: &[&ModpackFile],
    game_version: &str,
    loader: crate::mods::platform::LoaderKind,
    on_progress: &(dyn Fn(ModpackProgress) + Send + Sync),
    install_progress: &ProgressFn,
) -> (Vec<(String, String)>, Vec<ModpackFile>, Vec<TaskDetail>) {
    let total = selected.len() as u32;
    let mut failures: Vec<(String, String)> = vec![];
    let mut resolved_for_origin: Vec<ModpackFile> = Vec::with_capacity(selected.len());
    let mut details: Vec<TaskDetail> = Vec::with_capacity(selected.len());

    for (idx, file) in selected.iter().enumerate() {
        on_progress(ModpackProgress::InstallingFile {
            current: idx as u32 + 1,
            total,
            file_name: file.name.clone(),
        });

        // ATLauncher md5 files: the summary's sha1 holds the md5 (selection token).
        // Pre-resolve the real sha1 by downloading + md5-verifying into the
        // sha1-keyed cache, then run the normal install path on a clone whose
        // sha1 is the real one (guaranteed cache hit — no second download).
        let resolved_owned;
        let file: &ModpackFile = if let Some(md5) = &file.md5 {
            match crate::mods::install::fetch_to_cache_md5(
                data_dir,
                &file.url,
                md5,
                file.size,
                "modpacks",
                install_progress,
            )
            .await
            {
                Ok((_, real_sha1)) => {
                    let mut c = (*file).clone();
                    c.sha1 = real_sha1;
                    c.md5 = None;
                    resolved_owned = c;
                    &resolved_owned
                }
                Err(e) => {
                    let reason = e.to_string();
                    failures.push((file.install_path.clone(), reason.clone()));
                    // The real sha1 was never computed here — report `None`,
                    // not the md5-as-sha1 selection token (which PackOrigin
                    // also refuses to persist, per the debug_assert in the
                    // caller).
                    details.push(modpack_file_detail(
                        file,
                        None,
                        DetailOutcome::Failed { reason },
                    ));
                    continue;
                }
            }
        } else {
            file
        };

        if file.install_path.starts_with("mods/") {
            let mv = modpack_file_to_mod_version(file, game_version, loader);
            match install_one(data_dir, instance_root, mv, None, install_progress).await {
                Ok(installed) => {
                    // `placement: None` is install_one's idempotent-skip
                    // branch (destination already byte-identical, no store
                    // call made) — exactly `DetailOutcome::Unchanged`'s
                    // definition, not a lie-by-omission `Installed`.
                    let outcome = match installed.placement {
                        Some(placement) => DetailOutcome::Installed {
                            fetched: installed.fetched,
                            placement,
                        },
                        None => DetailOutcome::Unchanged,
                    };
                    details.push(modpack_file_detail(file, Some(&installed.sha1), outcome));
                }
                Err(e) => {
                    let reason = e.to_string();
                    failures.push((file.install_path.clone(), reason.clone()));
                    details.push(modpack_file_detail(
                        file,
                        Some(&file.sha1),
                        DetailOutcome::Failed { reason },
                    ));
                }
            }
        } else {
            match install_asset(
                data_dir,
                instance_root,
                &file.url,
                &file.sha1,
                file.size,
                &file.install_path,
                install_progress,
            )
            .await
            {
                Ok(asset) => {
                    register_asset_if_applicable(
                        instance_root,
                        &file.install_path,
                        &file.filename,
                        &file.sha1,
                        &file.name,
                        Some(file.source),
                        (!file.project_id.is_empty()).then(|| file.project_id.clone()),
                        (!file.version_id.is_empty()).then(|| file.version_id.clone()),
                    )
                    .await;
                    details.push(modpack_file_detail(
                        file,
                        Some(&file.sha1),
                        DetailOutcome::Installed {
                            fetched: asset.fetched,
                            placement: asset.placement,
                        },
                    ));
                }
                Err(e) => {
                    let reason = e.to_string();
                    failures.push((file.install_path.clone(), reason.clone()));
                    details.push(modpack_file_detail(
                        file,
                        Some(&file.sha1),
                        DetailOutcome::Failed { reason },
                    ));
                }
            }
        }

        // Record in the pack origin regardless of install outcome: a file that
        // failed to install must still appear in the snapshot so it surfaces as
        // `removed_files` (with a Restore affordance), matching pre-97e2bd3
        // behaviour. (ATL md5 files whose md5-fetch failed already `continue`d
        // above and are intentionally excluded — we never persist an md5 token.)
        resolved_for_origin.push((*file).clone());
    }

    (failures, resolved_for_origin, details)
}

/// «Choose at least one mod» applies to a pack that lists files: picking none
/// of them is refused. A pack that lists none — every mod rides in its
/// overrides, as in Lucerna's own export of an instance with mods from disk —
/// has nothing to pick and imports its overrides, loader and version; one
/// with only mods it could not resolve imports so they can be completed by
/// hand. A pack with none of these has nothing to install and is refused.
pub(crate) fn selection_refusal(summary: &ModpackSummary, selected: usize) -> Option<Error> {
    let listed_files = !summary.files.is_empty();
    let carries_content = listed_files
        || !summary.unresolvable.is_empty()
        || summary.has_overrides
        || summary.has_client_overrides;
    let refused = (listed_files && selected == 0) || !carries_content;
    refused.then_some(Error::ModpackNoFilesSelected)
}

/// Shared install pipeline for a pack whose manifest has already been
/// resolved into a `ModpackSummary`. Called by `import()` (Modrinth/CF
/// archive path, passes `archive_bytes = Some(bytes)`) and by the FTB
/// sidecar path in `commands.rs` (passes `archive_bytes = None`).
///
/// `archive_bytes` is `None` for FTB packs — they have no local archive
/// and therefore no overrides to extract; the overrides block is guarded
/// by this option. All other behaviour is identical for every format.
///
/// Returns a `ModpackImportOutcome` — the created instance plus the per-file
/// `TaskDetail` rows and the two non-fatal notes. They are NOT carried on
/// `InstanceWithStatus` itself (that type is the general instance schema,
/// reused far beyond one import), and they are deliberately NOT sent on the
/// progress channel either (see `ModpackProgress::Done`). The caller
/// (`commands::modpack_cmds::journal_pack_import`) persists the rows into an
/// install report and stamps the journal row that names it.
#[allow(clippy::too_many_arguments)]
pub async fn install_resolved_pack(
    app: &tauri::AppHandle,
    summary: ModpackSummary,
    selected_shas: &[String],
    apply_overrides: bool,
    archive_bytes: Option<&[u8]>, // None for FTB — no overrides
    cf_base: &str,
    // Browse-flow hints. When the import was kicked off from the
    // Modpacks → Browse sub-tab the UI already knows the source
    // platform and the pack's project_id (it came from a `ModpackHit`),
    // so we pass them through and skip the version→project lookup.
    // Drag-drop imports pass `None` here and we auto-look-up below.
    hint_project_id: Option<String>,
    hint_source: Option<crate::mods::platform::ModSource>,
    hint_version_id: Option<String>,
    // `Send + Sync` so the resulting future is `Send` — required by
    // the Tauri command boundary in `commands::modpack_import`. The
    // wrapped channel closure already satisfies these bounds.
    on_progress: &(dyn Fn(ModpackProgress) + Send + Sync),
    install_progress: ProgressFn,
) -> Result<crate::mods::modpack::schema::ModpackImportOutcome, Error> {
    if let Some(refusal) = selection_refusal(&summary, selected_shas.len()) {
        return Err(refusal);
    }

    // Best-effort project-metadata fetch. The .mrpack / .zip archive
    // carries an author-controlled `name` field — some authors set it to
    // a version string — so we prefer the platform's canonical project
    // name. We also need the pack's project_id + a short description for
    // the Imported drawer. Failures are silent: fields stay None and we
    // fall back to the archive name.
    //
    // Two paths:
    //   * Browse-flow gave us the project_id already (`hint_project_id`)
    //     — fetch the project record directly.
    //   * Drag-drop or no hints — do the version→project lookup first.
    //
    // CurseForge drag-drop: no resolvable project_id, so no backfill —
    // `pack_meta` stays default and the archive name is used.
    let parser_source = match summary.format {
        ModpackFormat::Modrinth => Some(crate::mods::platform::ModSource::Modrinth),
        ModpackFormat::Curseforge => Some(crate::mods::platform::ModSource::Curseforge),
        // FTB: pack-managed source — provenance is Ftb.
        ModpackFormat::Ftb => Some(crate::mods::platform::ModSource::Ftb),
        // ATLauncher: pack-managed source — provenance is Atlauncher.
        ModpackFormat::Atlauncher => Some(crate::mods::platform::ModSource::Atlauncher),
    };
    let (mrpack_project_id, pack_meta, mrpack_source) =
        match (hint_project_id.as_deref(), hint_source, summary.format) {
            (
                Some(pid),
                Some(crate::mods::platform::ModSource::Modrinth),
                ModpackFormat::Modrinth,
            ) => {
                let meta = fetch_modrinth_project(pid).await.unwrap_or_default();
                (Some(pid.to_string()), meta, parser_source)
            }
            (
                Some(pid),
                Some(crate::mods::platform::ModSource::Curseforge),
                ModpackFormat::Curseforge,
            ) => {
                // Browse-flow CF import: backfill the pack's project name +
                // short summary. Best-effort — failure keeps them None.
                let key = crate::mods::curseforge::keyring::resolve();
                let (cf_name, cf_summary) =
                    crate::mods::modpack::cf_api::fetch_summary(cf_base, key.as_deref(), pid)
                        .await
                        .unwrap_or((None, None));
                (
                    Some(pid.to_string()),
                    PackMeta {
                        name: cf_name,
                        description: cf_summary,
                        slug: None,
                    },
                    parser_source,
                )
            }
            // A friend's file is no catalogue's pack: its version is a date, and
            // asking Modrinth about it could only find somebody else's.
            (_, _, ModpackFormat::Modrinth) if summary.share.is_some() => {
                (None, PackMeta::default(), None)
            }
            (_, _, ModpackFormat::Modrinth) => {
                let (pid, meta) = fetch_modrinth_metadata(&summary.version)
                    .await
                    .unwrap_or((None, PackMeta::default()));
                (pid, meta, parser_source)
            }
            (_, _, ModpackFormat::Curseforge) => (None, PackMeta::default(), parser_source),
            // FTB: pack-managed source — project metadata is fetched by the
            // FtbModpackSource adapter before import; nothing to back-fill here.
            (_, _, ModpackFormat::Ftb) => (None, PackMeta::default(), parser_source),
            // ATLauncher: pack-managed source — project metadata is fetched by the
            // ATLauncher adapter before import; nothing to back-fill here.
            (_, _, ModpackFormat::Atlauncher) => (None, PackMeta::default(), parser_source),
        };
    let PackMeta {
        name: platform_name,
        description: mrpack_summary,
        slug: pack_slug,
    } = pack_meta;
    let pack_name = resolve_pack_name(platform_name.as_deref(), &summary.name);

    let existing: Vec<String> = crate::instances::list_instances_with_status(app)?
        .into_iter()
        .map(|i| i.name)
        .collect();
    let final_name = resolve_name(&pack_name, &existing)?;

    on_progress(ModpackProgress::CreatingInstance {
        name: final_name.clone(),
    });
    // Keep a clone for the pack_origin snapshot we write later — the
    // value gets moved into `create_instance` below.
    let mrpack_project_id_for_origin = mrpack_project_id.clone();
    let inst = crate::instances::create_instance(
        app,
        final_name,
        summary.game_version.clone(),
        summary.loader,
        summary.loader_version.clone(),
        None, // heap: adaptive default, editable afterwards in Manage
        crate::instances::schema::PackOrigin {
            name_and_version: Some((pack_name.clone(), summary.version.clone())),
            project_id: mrpack_project_id,
            source: mrpack_source,
            summary: mrpack_summary,
            version_id: hint_version_id,
            slug: pack_slug,
        },
        None,
        None,
    )
    .map_err(|e| Error::ModpackInstanceCreationFailed {
        details: e.to_string(),
    })?;

    // `create_instance` resolved this same path a moment ago.
    let instance_root = crate::paths::instance_dir(app, &inst.id).map_err(|e| Error::Io {
        path: "<instance_dir>".into(),
        details: e.to_string(),
    })?;
    // From here every way out but success removes the unfinished instance: a
    // returned error below (where a removal that fails can still be reported),
    // and a panic or a dropped future through this guard (the app closing
    // mid-import). A partial failure is a success here — the instance stands.
    let cleanup = crate::naming::DirCleanup::new(&instance_root);
    let populated: Result<_, Error> = async {
        let data_dir = crate::paths::app_dir(app).map_err(|e| Error::Io {
            path: "<app_dir>".into(),
            details: e.to_string(),
        })?;
        // Which shipped worlds already exist, decided before this import writes
        // anything: the index's files are installed first and may land in
        // saves/<world>/, which a later check would mistake for the player's.
        let protected_worlds = match archive_bytes {
            Some(bytes) if apply_overrides => {
                overrides::ProtectedWorlds::snapshot(bytes, &instance_root)?
            }
            _ => overrides::ProtectedWorlds::default(),
        };

        let selected: Vec<&ModpackFile> = summary
            .files
            .iter()
            .filter(|f| {
                selected_shas
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(&f.sha1))
            })
            .collect();
        // Concurrent pre-warm (HIGH-5): download every sha1-keyed selected file
        // into the shared content cache, up to MODPACK_PREWARM_CONCURRENCY at a
        // time, BEFORE the serial install loop below. The loop is otherwise
        // unchanged — each per-file `fetch_to_cache` then becomes an instant cache
        // hit, so total wall-clock collapses from sum(per-file network latency) to
        // roughly one concurrent batch of network time plus the sum of local
        // copies. Errors are deliberately swallowed here: the serial loop stays the
        // single source of truth for per-file success/failure, ordering, and the
        // origin snapshot — a pre-warm miss just means that file's serial fetch
        // re-attempts (and fails identically). The install-time guards (filename
        // safety, distribution, path-escape) also stay in the serial loop;
        // pre-warm only populates the SHA-verified, content-addressed cache, never
        // the instance. (ATLauncher md5 files are excluded — see `prewarm_targets`.)
        prewarm_cache(&data_dir, &selected, &install_progress).await;

        let (failures, resolved_for_origin, mut details) = install_selected_files(
            &data_dir,
            &instance_root,
            &selected,
            &summary.game_version,
            summary.loader,
            on_progress,
            &install_progress,
        )
        .await;

        // md5-in-sha1 selection tokens must never reach the persisted PackOrigin.
        debug_assert!(
            resolved_for_origin.iter().all(|f| f.md5.is_none()),
            "md5-in-sha1 selection token must be resolved to a real sha1 before PackOrigin"
        );

        // Bundled assets from overrides/ (mods/*.jar plus top-level
        // resourcepacks/ and shaderpacks/ files) are tracked here so the
        // origin snapshot below captures them. Without this, the drawer's
        // scan-reconcile-driven InstalledMod entries land with source=None
        // and fall into the "manual" badge even though the bytes came
        // straight from the pack archive.
        // FTB packs have no archive and therefore no overrides — `archive_bytes`
        // is `None` for that path and the block is skipped entirely.
        let mut bundled_assets: Vec<crate::mods::modpack::overrides::ExtractedAsset> = vec![];
        // Oversized `overrides/` blobs the extractor skipped (e.g. a `.rar` left
        // in `mods/`). Surfaced informationally — the import still succeeds.
        let mut skipped_overrides: Vec<crate::mods::modpack::schema::SkippedOverride> = vec![];
        if apply_overrides && (summary.has_overrides || summary.has_client_overrides) {
            if let Some(bytes) = archive_bytes {
                let bytes_clone = bytes.to_vec();
                // A first import keeps no synced files: the instance joins
                // settings sync after this returns, and its join applies then.
                let outcome = overrides::extract(
                    &bytes_clone,
                    &instance_root,
                    &protected_worlds,
                    &overrides::SyncedFiles::default(),
                    |c, t| {
                        on_progress(ModpackProgress::ExtractingOverrides {
                            current: c,
                            total: t,
                        });
                    },
                )
                .await?;
                bundled_assets = outcome.extracted;
                skipped_overrides = outcome.skipped;
            }
        }
        // One TaskDetail row per bundled/skipped overrides entry, alongside the
        // rows `install_selected_files` already produced for the manifest-listed
        // files.
        details.extend(bundled_assets.iter().map(extracted_asset_detail));
        details.extend(skipped_overrides.iter().map(skipped_override_detail));

        // Persist the origin snapshot. Best-effort — the import itself
        // is already done at this point; a write failure here only loses
        // the modified/restore affordance, not any installed mod or
        // instance. Log and continue.
        // Use `resolved_for_origin` (real sha1s, md5 cleared) instead of `selected`
        // so ATLauncher md5 files are recorded with their real sha1, not the
        // transient md5-as-selection-token.
        let resolved_refs: Vec<&ModpackFile> = resolved_for_origin.iter().collect();
        let manual_downloads = summary
            .unresolvable
            .iter()
            .filter(|u| {
                matches!(
                    u.reason,
                    UnresolvableReason::DistributionDisabled
                        | UnresolvableReason::HostNotAllowed
                        | UnresolvableReason::MissingChecksum
                        | UnresolvableReason::SourceUnavailable
                )
            })
            .count() as u32;
        let mut origin = build_pack_origin(
            &summary,
            &resolved_refs,
            mrpack_project_id_for_origin,
            &pack_name,
        );
        // Fold bundled-from-overrides jars into the origin so they badge
        // as "pack" in the drawer. `url` stays empty (bundled bytes have
        // no remote source) — the Restore path checks for this and
        // returns a typed error instead of trying to install_one a no-URL
        // entry.
        let bundled_source = origin.source;
        for m in &bundled_assets {
            origin.files.push(crate::mods::installed::PackOriginFile {
                sha1: m.sha1.clone(),
                name: m
                    .filename
                    .trim_end_matches(".jar")
                    .trim_end_matches(".disabled")
                    .to_string(),
                filename: m.filename.clone(),
                install_path: m.install_path.clone(),
                url: String::new(),
                size: m.size as f64,
                project_id: String::new(),
                version_id: String::new(),
                env_client: crate::mods::modpack::schema::EnvSupport::Required,
                source: bundled_source,
            });
        }
        // Bundled resource packs / shaders from overrides/ also belong in the
        // assets registry so they show under Add-ons → Installed. Bundled mods and
        // other files are skipped (content_kind_for_install_path returns None).
        for m in &bundled_assets {
            register_asset_if_applicable(
                &instance_root,
                &m.install_path,
                &m.filename,
                &m.sha1,
                &m.filename,
                None,
                None,
                None,
            )
            .await;
        }
        // Scan the freshly-installed mods folder for jars built for a loader
        // family this instance cannot load (inert — e.g. a Fabric jar on a Forge
        // instance). Best-effort and non-fatal: the import already succeeded; this
        // is surfaced for transparency only. Loader-family only, so it never
        // false-positives on a bundled multi-loader or descriptor-less jar.
        let mods_dir = instance_root.join(".minecraft").join("mods");
        // Reads + zip-parses every jar in `mods/` — a full pass over the pack, so
        // run it on a blocking thread instead of the async runtime. Join failure
        // degrades to "no inert jars found" (the scan is best-effort anyway).
        let inert_loader_jars = {
            let mods_dir = mods_dir.clone();
            let loader = summary.loader;
            let game_version = summary.game_version.clone();
            tokio::task::spawn_blocking(move || {
                classify_inert_loader_jars(&mods_dir, loader, &game_version)
            })
            .await
            .unwrap_or_default()
        };

        // Record the skipped oversized overrides so the Imported drawer can
        // show the informational "skipped" note after a restart (the returned
        // outcome below only reaches the live import toast).
        origin.skipped_overrides = skipped_overrides.clone();
        origin.inert_loader_jars = inert_loader_jars.clone();
        if let (Some(info), Some(bytes)) = (&summary.share, archive_bytes) {
            origin.share = Some(crate::mods::modpack::friend::received(
                info,
                bytes,
                apply_overrides,
            )?);
            // Not best-effort here: without the record a newer file from the
            // friend could never find this instance.
            crate::mods::installed::set_pack_origin(&instance_root, origin).await?;
        } else if let Err(e) = crate::mods::installed::set_pack_origin(&instance_root, origin).await
        {
            crate::diag!("[modpack::import] set_pack_origin failed (non-fatal): {e}");
        }

        // Final phase: hash-enrich the override-bundled mods so the
        // Installed view shows their icons on first open. Best-effort — the
        // import (instance + mods on disk) is already complete; a failure
        // here only delays enrichment to the Installed-view backfill.
        on_progress(ModpackProgress::Enriching);
        let cf_key = crate::mods::curseforge::keyring::resolve();
        if let Err(e) = crate::mods::enrich::enrich_instance(
            &instance_root,
            "https://api.modrinth.com",
            cf_base,
            cf_key.as_deref(),
        )
        .await
        {
            crate::diag!("[modpack::import] enrich_instance failed (non-fatal): {e}");
        }

        // Phase marker only — the result rides the return value below.
        on_progress(ModpackProgress::Done);
        Ok((
            failures,
            skipped_overrides,
            inert_loader_jars,
            details,
            manual_downloads,
        ))
    }
    .await;
    cleanup.keep();
    let (failures, skipped_overrides, inert_loader_jars, details, manual_downloads) =
        match populated {
            Ok(parts) => parts,
            Err(cause) => return Err(discard_failed_import(&inst, &instance_root, cause)),
        };

    if failures.is_empty() {
        Ok(crate::mods::modpack::schema::ModpackImportOutcome {
            instance: inst,
            skipped_overrides,
            inert_loader_jars,
            details,
            manual_downloads,
        })
    } else {
        Err(Error::ModpackPartialFailure {
            instance_id: inst.id,
            failed: failures,
        })
    }
}

/// The import failed after creating `inst`: remove it, so the list does not
/// keep a profile the toast says was never imported. Refused like any other
/// removal while a game runs in it or a maintenance holds it.
fn discard_failed_import(
    inst: &crate::instances::schema::InstanceWithStatus,
    instance_root: &std::path::Path,
    cause: Error,
) -> Error {
    let removed = crate::instances::maintenance::write_allowed(&inst.id)
        .and_then(|()| crate::instances::remove_instance_dir(instance_root));
    failed_import_error(cause, removed, &inst.name, instance_root)
}

/// What a failed import reports once it tried to remove its instance: the
/// import's own failure when nothing is left, else `ModpackImportLeftover`
/// naming the folder still on disk — this runs because something already
/// failed, so its own failure is put on record (Fallback discipline Q4).
fn failed_import_error(
    cause: Error,
    removed: Result<(), Error>,
    name: &str,
    instance_root: &std::path::Path,
) -> Error {
    match removed {
        Ok(()) => cause,
        Err(e) => {
            crate::diag!(
                "[modpack::import] the import failed ({cause}) and its unfinished instance \
                 {} could not be removed: {e}",
                instance_root.display()
            );
            // The cause rides as its English Display text, like
            // `ModpackInstanceCreationFailed`'s details: the toast leads with the
            // localized leftover sentence and shows this as the detail tail.
            Error::ModpackImportLeftover {
                name: name.to_string(),
                path: instance_root.display().to_string(),
                details: cause.to_string(),
            }
        }
    }
}

/// Thin wrapper: inspect the archive bytes into a `ModpackSummary`, then
/// delegate to `install_resolved_pack`. Exists for the Modrinth / CurseForge
/// archive (`.mrpack` / `.zip`) import path. FTB imports bypass this and
/// call `install_resolved_pack` directly via the sidecar branch in
/// `commands::modpack_import`.
#[allow(clippy::too_many_arguments)]
pub async fn import(
    app: &tauri::AppHandle,
    bytes: &[u8],
    selected_shas: &[String],
    apply_overrides: bool,
    cf_base: &str,
    hint_project_id: Option<String>,
    hint_source: Option<crate::mods::platform::ModSource>,
    hint_version_id: Option<String>,
    on_progress: &(dyn Fn(ModpackProgress) + Send + Sync),
    install_progress: ProgressFn,
) -> Result<crate::mods::modpack::schema::ModpackImportOutcome, Error> {
    on_progress(ModpackProgress::Inspecting);
    let summary = inspect(bytes, cf_base).await?;
    install_resolved_pack(
        app,
        summary,
        selected_shas,
        apply_overrides,
        Some(bytes),
        cf_base,
        hint_project_id,
        hint_source,
        hint_version_id,
        on_progress,
        install_progress,
    )
    .await
}

/// Best-effort project metadata backfilled from the mod platform.
/// `name` is the platform's canonical project name (Modrinth `title` /
/// CurseForge `name`) — used to name the instance. `description` is the
/// short blurb shown in the Imported drawer. Both are `Option` because
/// each fetch is best-effort: a network failure or non-2xx response
/// leaves them `None`.
#[derive(Default)]
struct PackMeta {
    name: Option<String>,
    description: Option<String>,
    /// The platform's URL slug (`redstone-survival-optimization`). ASCII by
    /// construction, which is why `naming::derive_base` prefers it over
    /// transliterating a CJK/Cyrillic pack title. Transient — used to pick the
    /// directory name at create time and never persisted.
    ///
    /// Modrinth only: CurseForge's `cf_api::fetch_summary` returns just
    /// `(name, summary)`, so CF packs fall through to transliteration. A
    /// readability gap, never a correctness one.
    slug: Option<String>,
}

/// Modrinth `version_id` → `(project_id, PackMeta)`. Two hops:
///   1. `GET /v2/version/{version_id}` → `project_id`.
///   2. `GET /v2/project/{project_id}` → `(title, description)`.
///
/// The eat-the-error-and-return-default pattern (rather than propagating)
/// is intentional — metadata is nice-to-have, not blocking. Callers use
/// `.unwrap_or((None, PackMeta::default()))` so a 404 or transient network
/// failure can never abort an otherwise-successful import.
async fn fetch_modrinth_metadata(version_id: &str) -> Result<(Option<String>, PackMeta), Error> {
    #[derive(serde::Deserialize)]
    struct V {
        project_id: String,
    }

    let v_url = format!("https://api.modrinth.com/v2/version/{version_id}");
    let v_resp = crate::network::request::get(
        &v_url,
        &[("user-agent", "AntonBabchenko/Lucerna")],
        "modpacks",
    )
    .await
    .map_err(|e| Error::mods_network(v_url.clone(), e))?;
    if !(200..300).contains(&v_resp.status) {
        return Ok((None, PackMeta::default()));
    }
    let v: V = serde_json::from_slice(&v_resp.body).map_err(|e| Error::ModsDecode {
        platform: "modrinth".into(),
        details: e.to_string(),
    })?;
    let project_id = v.project_id;
    let meta = fetch_modrinth_project(&project_id).await?;
    Ok((Some(project_id), meta))
}

/// Modrinth `project_id` → project `(title, description)` as a `PackMeta`.
/// Used directly when the project_id is already known (browse-flow hint),
/// and as the second hop of `fetch_modrinth_metadata`. Same
/// silent-on-failure semantics — a non-2xx response yields a default
/// (all-`None`) `PackMeta`.
async fn fetch_modrinth_project(project_id: &str) -> Result<PackMeta, Error> {
    #[derive(serde::Deserialize)]
    struct P {
        title: Option<String>,
        description: Option<String>,
        /// Already in this response — reading it costs no extra request.
        slug: Option<String>,
    }

    let p_url = format!("https://api.modrinth.com/v2/project/{project_id}");
    let p_resp = crate::network::request::get(
        &p_url,
        &[("user-agent", "AntonBabchenko/Lucerna")],
        "modpacks",
    )
    .await
    .map_err(|e| Error::mods_network(p_url.clone(), e))?;
    if !(200..300).contains(&p_resp.status) {
        return Ok(PackMeta::default());
    }
    let p: P = serde_json::from_slice(&p_resp.body).map_err(|e| Error::ModsDecode {
        platform: "modrinth".into(),
        details: e.to_string(),
    })?;
    Ok(PackMeta {
        name: p.title,
        description: p.description,
        slug: p.slug,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // A pack whose mods all ride in overrides/ (Lucerna's own CurseForge or
    // .mrpack export of an instance with mods from disk) lists no files: there
    // is nothing to select and it must import (v0.28 regression pass, F5).
    #[test]
    fn a_pack_that_lists_no_files_needs_no_selection() {
        let mut summary = sample_summary(ModpackFormat::Curseforge);
        summary.has_overrides = true;
        assert!(selection_refusal(&summary, 0).is_none());

        let mut client_only = sample_summary(ModpackFormat::Modrinth);
        client_only.has_client_overrides = true;
        assert!(selection_refusal(&client_only, 0).is_none());
    }

    #[test]
    fn a_pack_with_only_unresolvable_mods_imports_for_completion() {
        let mut summary = sample_summary(ModpackFormat::Curseforge);
        summary.unresolvable = vec![ModpackUnresolvable {
            reason: UnresolvableReason::DistributionDisabled,
            mod_name: "Blocked".into(),
            manual_action_url: "https://www.curseforge.com/projects/1".into(),
            filename: "blocked.jar".into(),
            size: 1.0,
            sha1: None,
            project_id: Some("1".into()),
            meta: Default::default(),
        }];
        assert!(selection_refusal(&summary, 0).is_none());
    }

    #[test]
    fn a_pack_with_nothing_to_install_is_refused() {
        let summary = sample_summary(ModpackFormat::Curseforge);
        assert!(matches!(
            selection_refusal(&summary, 0),
            Some(Error::ModpackNoFilesSelected)
        ));
    }

    #[test]
    fn a_pack_that_lists_files_needs_one_selected() {
        let mut summary = sample_summary(ModpackFormat::Modrinth);
        summary.files = vec![sample_file("a"), sample_file("b"), sample_file("c")];
        summary.has_overrides = true;
        assert!(matches!(
            selection_refusal(&summary, 0),
            Some(Error::ModpackNoFilesSelected)
        ));
        assert!(selection_refusal(&summary, 1).is_none());
    }

    #[tokio::test]
    async fn register_asset_tracks_resourcepacks_skips_mods() {
        use crate::mods::platform::{ContentKind, ModSource};
        let td = tempfile::tempdir().unwrap();
        let root = td.path();

        // A resource pack → tracked.
        register_asset_if_applicable(
            root,
            "resourcepacks/Faithful.zip",
            "Faithful.zip",
            "AABB",
            "Faithful",
            Some(ModSource::Modrinth),
            Some("pid".into()),
            Some("vid".into()),
        )
        .await;
        // A mod → ignored.
        register_asset_if_applicable(
            root,
            "mods/sodium.jar",
            "sodium.jar",
            "CCDD",
            "Sodium",
            Some(ModSource::Modrinth),
            None,
            None,
        )
        .await;

        let rps = crate::mods::assets::list(root, ContentKind::ResourcePack)
            .await
            .unwrap();
        assert_eq!(rps.len(), 1);
        assert_eq!(rps[0].filename, "Faithful.zip");
        assert_eq!(rps[0].sha1, "aabb");
        assert_eq!(rps[0].project_id.as_deref(), Some("pid"));
        // No mod leaked into the asset registry.
        assert!(crate::mods::assets::list(root, ContentKind::Shader)
            .await
            .unwrap()
            .is_empty());
    }

    #[test]
    fn resolve_name_returns_desired_when_free() {
        assert_eq!(resolve_name("Pack", &[]).unwrap(), "Pack");
    }

    #[test]
    fn resolve_name_suffixes_on_collision() {
        let existing = vec!["Pack".to_string()];
        assert_eq!(resolve_name("Pack", &existing).unwrap(), "Pack (2)");
    }

    #[test]
    fn resolve_name_walks_until_free() {
        let existing = vec![
            "Pack".to_string(),
            "Pack (2)".to_string(),
            "Pack (3)".to_string(),
        ];
        assert_eq!(resolve_name("Pack", &existing).unwrap(), "Pack (4)");
    }

    #[test]
    fn resolve_name_errors_when_999_exhausted() {
        let mut existing = vec!["Pack".to_string()];
        for i in 2..=999 {
            existing.push(format!("Pack ({i})"));
        }
        assert!(matches!(
            resolve_name("Pack", &existing),
            Err(Error::ModpackInstanceCreationFailed { .. })
        ));
    }

    #[test]
    fn resolve_pack_name_prefers_platform_name() {
        assert_eq!(
            resolve_pack_name(Some("Sodium Plus"), "2.3.7"),
            "Sodium Plus"
        );
    }

    #[test]
    fn resolve_pack_name_falls_back_when_platform_name_absent() {
        assert_eq!(resolve_pack_name(None, "2.3.7"), "2.3.7");
    }

    #[test]
    fn resolve_pack_name_falls_back_when_platform_name_blank() {
        assert_eq!(resolve_pack_name(Some(""), "Cool Pack"), "Cool Pack");
        assert_eq!(resolve_pack_name(Some("   "), "Cool Pack"), "Cool Pack");
    }

    #[test]
    fn resolve_pack_name_trims_platform_name() {
        assert_eq!(
            resolve_pack_name(Some("  Sodium Plus  "), "2.3.7"),
            "Sodium Plus"
        );
    }

    fn sample_summary(format: ModpackFormat) -> ModpackSummary {
        ModpackSummary {
            format,
            name: "Cool Pack".into(),
            version: "1.2.3".into(),
            game_version: "1.20.1".into(),
            loader: crate::mods::platform::LoaderKind::Fabric,
            loader_version: Some("0.15.7".into()),
            files: vec![],
            unresolvable: vec![],
            has_overrides: false,
            has_client_overrides: false,
            has_saves_in_overrides: false,
            share: None,
        }
    }

    fn sample_file(sha: &str) -> ModpackFile {
        ModpackFile {
            project_id: "proj-".to_string() + sha,
            version_id: "ver-".to_string() + sha,
            name: "Mod ".to_string() + sha,
            filename: format!("{sha}.jar"),
            install_path: format!("mods/{sha}.jar"),
            sha1: sha.into(),
            md5: None,
            url: format!("https://example.com/{sha}.jar"),
            size: 42.0,
            env_client: EnvSupport::Required,
            source: ModSource::Modrinth,
        }
    }

    #[test]
    fn prewarm_targets_dedups_lowercases_and_excludes_md5_and_empty() {
        let a = sample_file("aaa");
        let a_dup = sample_file("aaa"); // same sha1 — must dedup to one entry
        let a_upper = sample_file("AAA"); // same content id after lowercasing — dedup
        let b = sample_file("bbb");
        let mut md5_file = sample_file("ccc");
        md5_file.md5 = Some("deadbeef".into()); // ATLauncher md5 — excluded
        let mut empty = sample_file("ddd");
        empty.sha1 = "   ".into(); // whitespace-only — excluded (no-TOFU)

        let selected: Vec<&ModpackFile> = vec![&a, &a_dup, &a_upper, &b, &md5_file, &empty];
        let targets = prewarm_targets(&selected);

        // Surviving content ids: "aaa" (once, lowercased) + "bbb".
        let shas: Vec<&str> = targets.iter().map(|(_, s, _)| s.as_str()).collect();
        assert_eq!(targets.len(), 2, "got {shas:?}");
        assert!(shas.contains(&"aaa"));
        assert!(shas.contains(&"bbb"));
        assert!(!shas.contains(&"ccc"), "md5 files must be excluded");
        assert!(
            !shas.contains(&"AAA"),
            "sha must be lowercased before dedup"
        );

        // url + size are carried through for a surviving target.
        let (url, _, size) = targets.iter().find(|(_, s, _)| s == "bbb").unwrap();
        assert_eq!(url, "https://example.com/bbb.jar");
        assert_eq!(*size, 42.0);
    }

    #[test]
    fn build_pack_origin_marks_ftb_source() {
        let summary = sample_summary(ModpackFormat::Ftb);
        let f = sample_file("ddd");
        let origin = build_pack_origin(&summary, &[&f], Some("91".into()), &summary.name);
        assert_eq!(origin.source, ModSource::Ftb);
    }

    #[test]
    fn build_pack_origin_captures_selected_files() {
        let summary = sample_summary(ModpackFormat::Modrinth);
        let f1 = sample_file("aaa");
        let f2 = sample_file("bbb");
        let selected = vec![&f1, &f2];
        let origin = build_pack_origin(&summary, &selected, Some("ABC123".into()), &summary.name);
        assert_eq!(origin.project_name, "Cool Pack");
        assert_eq!(origin.version, "1.2.3");
        assert_eq!(origin.project_id.as_deref(), Some("ABC123"));
        assert_eq!(origin.source, ModSource::Modrinth);
        assert_eq!(origin.files.len(), 2);
        assert_eq!(origin.files[0].sha1, "aaa");
        assert_eq!(origin.files[0].name, "Mod aaa");
        assert_eq!(origin.files[0].url, "https://example.com/aaa.jar");
        assert_eq!(origin.files[1].sha1, "bbb");
    }

    #[test]
    fn build_pack_origin_marks_curseforge_source() {
        let summary = sample_summary(ModpackFormat::Curseforge);
        let f = sample_file("ccc");
        let origin = build_pack_origin(&summary, &[&f], None, &summary.name);
        assert_eq!(origin.source, ModSource::Curseforge);
        assert!(origin.project_id.is_none());
    }

    #[test]
    fn build_pack_origin_with_no_selected_files_yields_empty_files_vec() {
        let summary = sample_summary(ModpackFormat::Modrinth);
        let origin = build_pack_origin(&summary, &[], None, &summary.name);
        assert!(origin.files.is_empty());
        assert_eq!(origin.project_name, "Cool Pack");
    }

    #[test]
    fn build_pack_origin_uses_pack_name_not_summary_name() {
        // summary.name is "Cool Pack" (see sample_summary); the explicit
        // pack_name argument must win.
        let summary = sample_summary(ModpackFormat::Modrinth);
        let f = sample_file("aaa");
        let origin = build_pack_origin(&summary, &[&f], None, "Sodium Plus");
        assert_eq!(origin.project_name, "Sodium Plus");
    }

    fn pack_file(sha: &str) -> PackOriginFile {
        PackOriginFile {
            sha1: sha.into(),
            name: format!("Mod {sha}"),
            filename: format!("{sha}.jar"),
            install_path: format!("mods/{sha}.jar"),
            url: format!("https://example.com/{sha}.jar"),
            size: 1.0,
            project_id: format!("p-{sha}"),
            version_id: format!("v-{sha}"),
            env_client: EnvSupport::Required,
            source: ModSource::Modrinth,
        }
    }

    /// carry_disabled_shas: a disabled OLD sha in `updated` carries its NEW
    /// sha; enabled olds and `added` files never carry.
    #[test]
    fn carry_disabled_maps_old_disabled_to_new_sha() {
        use crate::mods::modpack::schema::{ModpackUpdateDiff, ModpackUpdateEntry};
        // Registry sha uppercased vs the pack's lowercased entry — the pair
        // only matches if the comparison is genuinely case-insensitive.
        let mut off = installed("OLDA", true);
        off.enabled = false;
        let on = installed("oldB", true);
        let diff = ModpackUpdateDiff {
            added: vec![sample_file("addX")],
            removed: vec![],
            updated: vec![
                ModpackUpdateEntry {
                    old: pack_file("oldA"),
                    new: sample_file("newA"),
                },
                ModpackUpdateEntry {
                    old: pack_file("oldB"),
                    new: sample_file("newB"),
                },
            ],
            version_bump: None,
            new_version_number: "2.0".into(),
            manual_downloads: 0,
        };
        let carry = carry_disabled_shas(&[off, on], &diff);
        // Only the disabled old carries; matching is case-insensitive and the
        // output is lowercased.
        assert_eq!(carry, vec!["newa".to_string()]);
    }

    /// An updated pair whose old sha is not installed at all carries nothing.
    #[test]
    fn carry_disabled_ignores_unknown_old_sha() {
        use crate::mods::modpack::schema::{ModpackUpdateDiff, ModpackUpdateEntry};
        let diff = ModpackUpdateDiff {
            added: vec![],
            removed: vec![],
            updated: vec![ModpackUpdateEntry {
                old: pack_file("gone"),
                new: sample_file("newG"),
            }],
            version_bump: None,
            new_version_number: "2.0".into(),
            manual_downloads: 0,
        };
        assert!(carry_disabled_shas(&[], &diff).is_empty());
    }

    fn installed(sha: &str, with_source: bool) -> crate::mods::platform::InstalledMod {
        crate::mods::platform::InstalledMod {
            filename: format!("{sha}.jar"),
            sha1: sha.into(),
            source: if with_source {
                Some(ModSource::Modrinth)
            } else {
                None
            },
            project_id: if with_source {
                Some(format!("p-{sha}"))
            } else {
                None
            },
            version_id: if with_source {
                Some(format!("v-{sha}"))
            } else {
                None
            },
            name: format!("Mod {sha}"),
            version_number: None,
            installed_at: chrono::Utc::now().to_rfc3339(),
            enabled: true,
            enrich_attempted: false,
            requires: Vec::new(),
        }
    }

    #[test]
    fn compute_status_clean_when_origin_matches_installed_exactly() {
        let origin = PackOrigin {
            project_id: None,
            source: ModSource::Modrinth,
            project_name: "P".into(),
            version: "1".into(),
            files: vec![pack_file("a"), pack_file("b")],
            missing_mods: vec![],
            skipped_overrides: vec![],
            resolved_missing: Vec::new(),
            manual_supplied: vec![],
            inert_loader_jars: vec![],
            share: None,
        };
        let installed = vec![installed("a", true), installed("b", true)];
        let s = compute_status(
            origin,
            &installed,
            &std::collections::HashSet::new(),
            &disk(&installed),
        );
        assert!(!s.is_modified);
        assert_eq!(s.added_count, 0);
        assert!(s.removed_files.is_empty());
        assert_eq!(s.installed_shas.len(), 2);
    }

    #[test]
    fn compute_status_flags_removed_file_when_pack_sha_missing() {
        let origin = PackOrigin {
            project_id: None,
            source: ModSource::Modrinth,
            project_name: "P".into(),
            version: "1".into(),
            files: vec![pack_file("a"), pack_file("b")],
            missing_mods: vec![],
            skipped_overrides: vec![],
            resolved_missing: Vec::new(),
            manual_supplied: vec![],
            inert_loader_jars: vec![],
            share: None,
        };
        // "b" no longer installed.
        let installed = vec![installed("a", true)];
        let s = compute_status(
            origin,
            &installed,
            &std::collections::HashSet::new(),
            &disk(&installed),
        );
        assert!(s.is_modified);
        assert_eq!(s.removed_files.len(), 1);
        assert_eq!(s.removed_files[0].sha1, "b");
        assert_eq!(s.added_count, 0);
    }

    #[test]
    fn compute_status_flags_added_count_when_installed_sha_not_in_origin() {
        let origin = PackOrigin {
            project_id: None,
            source: ModSource::Modrinth,
            project_name: "P".into(),
            version: "1".into(),
            files: vec![pack_file("a")],
            missing_mods: vec![],
            skipped_overrides: vec![],
            resolved_missing: Vec::new(),
            manual_supplied: vec![],
            inert_loader_jars: vec![],
            share: None,
        };
        // User added "z" manually.
        let installed = vec![installed("a", true), installed("z", false)];
        let s = compute_status(
            origin,
            &installed,
            &std::collections::HashSet::new(),
            &disk(&installed),
        );
        assert!(s.is_modified);
        assert!(s.removed_files.is_empty());
        assert_eq!(s.added_count, 1);
    }

    #[test]
    fn compute_status_asset_present_when_on_disk() {
        let mut rp = pack_file("rp1");
        rp.install_path = "resourcepacks/RP.zip".into();
        let origin = PackOrigin {
            project_id: None,
            source: ModSource::Modrinth,
            project_name: "P".into(),
            version: "1".into(),
            files: vec![pack_file("a"), rp],
            missing_mods: vec![],
            skipped_overrides: vec![],
            resolved_missing: Vec::new(),
            manual_supplied: vec![],
            inert_loader_jars: vec![],
            share: None,
        };
        let installed = vec![installed("a", true)];
        let present: std::collections::HashSet<String> =
            ["resourcepacks/RP.zip".to_string()].into_iter().collect();
        let s = compute_status(origin, &installed, &present, &disk(&installed));
        assert!(!s.is_modified);
        assert!(s.removed_files.is_empty());
    }

    #[test]
    fn compute_status_asset_removed_when_absent_from_disk() {
        let mut rp = pack_file("rp1");
        rp.install_path = "resourcepacks/RP.zip".into();
        let origin = PackOrigin {
            project_id: None,
            source: ModSource::Modrinth,
            project_name: "P".into(),
            version: "1".into(),
            files: vec![pack_file("a"), rp],
            missing_mods: vec![],
            skipped_overrides: vec![],
            resolved_missing: Vec::new(),
            manual_supplied: vec![],
            inert_loader_jars: vec![],
            share: None,
        };
        let installed = vec![installed("a", true)];
        let s = compute_status(
            origin,
            &installed,
            &std::collections::HashSet::new(),
            &disk(&installed),
        );
        assert!(s.is_modified);
        assert_eq!(s.removed_files.len(), 1);
        assert_eq!(s.removed_files[0].install_path, "resourcepacks/RP.zip");
    }

    #[test]
    fn compute_status_sha_comparison_is_case_insensitive() {
        let mut f = pack_file("ABC");
        f.sha1 = "ABC".into();
        let origin = PackOrigin {
            project_id: None,
            source: ModSource::Modrinth,
            project_name: "P".into(),
            version: "1".into(),
            files: vec![f],
            missing_mods: vec![],
            skipped_overrides: vec![],
            resolved_missing: Vec::new(),
            manual_supplied: vec![],
            inert_loader_jars: vec![],
            share: None,
        };
        let mut m = installed("ABC", true);
        m.sha1 = "abc".into();
        let rows = [m];
        let s = compute_status(
            origin,
            &rows,
            &std::collections::HashSet::new(),
            &disk(&rows),
        );
        assert!(!s.is_modified);
    }

    #[test]
    fn modpack_file_to_mod_version_empty_sha1_yields_none() {
        // An empty sha1 in a ModpackFile must produce None in primary_file.sha1
        // so that install_one's sha guard (ok_or(ModsSha1Unavailable)) rejects it.
        let mut f = mp_file("proj", "");
        f.sha1 = String::new();
        let v =
            modpack_file_to_mod_version(&f, "1.20.1", crate::mods::platform::LoaderKind::Fabric);
        assert!(
            v.primary_file.sha1.is_none(),
            "empty sha1 must become None, not Some(\"\")"
        );
    }

    #[test]
    fn modpack_file_to_mod_version_whitespace_sha1_yields_none() {
        let mut f = mp_file("proj", "   ");
        f.sha1 = "   ".to_string();
        let v =
            modpack_file_to_mod_version(&f, "1.20.1", crate::mods::platform::LoaderKind::Fabric);
        assert!(
            v.primary_file.sha1.is_none(),
            "whitespace sha1 must become None"
        );
    }

    #[test]
    fn pack_origin_file_to_mod_version_empty_sha1_yields_none() {
        // Same guard for the restore path.
        let mut f = pack_file("aaa");
        f.sha1 = String::new();
        let v = pack_origin_file_to_mod_version(
            &f,
            "1.20.1",
            crate::mods::platform::LoaderKind::Fabric,
        );
        assert!(
            v.primary_file.sha1.is_none(),
            "empty sha1 in PackOriginFile must produce None"
        );
    }

    #[test]
    fn pack_origin_file_to_mod_version_round_trip() {
        let f = pack_file("aaa");
        let v = pack_origin_file_to_mod_version(
            &f,
            "1.20.1",
            crate::mods::platform::LoaderKind::Fabric,
        );
        assert_eq!(v.source, ModSource::Modrinth);
        assert_eq!(v.project_id, "p-aaa");
        assert_eq!(v.version_id, "v-aaa");
        assert_eq!(v.primary_file.filename, "aaa.jar");
        assert_eq!(v.primary_file.url, "https://example.com/aaa.jar");
        assert_eq!(v.primary_file.sha1.as_deref(), Some("aaa"));
        assert!(v.primary_file.distribution_allowed); // see synthesis comment
        assert_eq!(v.mc_versions, vec!["1.20.1"]);
        assert_eq!(v.loaders, vec![crate::mods::platform::LoaderKind::Fabric]);
    }

    fn mp_file(project: &str, sha: &str) -> ModpackFile {
        ModpackFile {
            project_id: project.into(),
            version_id: format!("v-{sha}"),
            name: format!("Mod {project}"),
            filename: format!("{project}.jar"),
            install_path: format!("mods/{project}.jar"),
            sha1: sha.into(),
            md5: None,
            url: format!("https://cdn.modrinth.com/data/{project}/x/{project}.jar"),
            size: 1.0,
            env_client: EnvSupport::Required,
            source: ModSource::Modrinth,
        }
    }

    fn origin_with(files: Vec<PackOriginFile>) -> PackOrigin {
        PackOrigin {
            project_id: Some("PACK".into()),
            source: ModSource::Modrinth,
            project_name: "P".into(),
            version: "1.0".into(),
            files,
            missing_mods: vec![],
            skipped_overrides: vec![],
            resolved_missing: Vec::new(),
            manual_supplied: vec![],
            inert_loader_jars: vec![],
            share: None,
        }
    }

    #[test]
    fn diff_classifies_added_removed_updated_unchanged() {
        let mut a_old = pack_file("aaa");
        a_old.project_id = "A".into();
        let mut b_old = pack_file("bbb");
        b_old.project_id = "B".into();
        let mut c_old = pack_file("ccc");
        c_old.project_id = "C".into();
        let origin = origin_with(vec![a_old, b_old, c_old]);
        let new_files = vec![
            mp_file("A", "aaa"),
            mp_file("B", "bbb-2"),
            mp_file("D", "ddd"),
        ];
        let summary = ModpackSummary {
            files: new_files,
            ..sample_summary(ModpackFormat::Modrinth)
        };
        let diff = compute_update_diff(
            &summary,
            &origin,
            &[],
            "1.20.1",
            crate::mods::platform::LoaderKind::Fabric,
            &Some("0.15.7".into()),
        );
        assert_eq!(diff.added.len(), 1);
        assert_eq!(diff.added[0].project_id, "D");
        assert_eq!(diff.removed.len(), 1);
        assert_eq!(diff.removed[0].project_id, "C");
        assert_eq!(diff.updated.len(), 1);
        assert_eq!(diff.updated[0].new.project_id, "B");
        assert!(diff.version_bump.is_none());
    }

    #[test]
    fn diff_excludes_bundled_no_url_entries() {
        let mut bundled = pack_file("bun");
        bundled.project_id = String::new();
        bundled.url = String::new();
        let origin = origin_with(vec![bundled]);
        let summary = ModpackSummary {
            files: vec![],
            ..sample_summary(ModpackFormat::Modrinth)
        };
        let diff = compute_update_diff(
            &summary,
            &origin,
            &[],
            "1.20.1",
            crate::mods::platform::LoaderKind::Fabric,
            &Some("0.15.7".into()),
        );
        assert!(
            diff.removed.is_empty(),
            "bundled entry must not be in removed"
        );
    }

    #[test]
    fn diff_detects_version_bump() {
        let origin = origin_with(vec![]);
        let mut summary = ModpackSummary {
            files: vec![],
            ..sample_summary(ModpackFormat::Modrinth)
        };
        summary.game_version = "1.20.4".into();
        let diff = compute_update_diff(
            &summary,
            &origin,
            &[],
            "1.20.1",
            crate::mods::platform::LoaderKind::Fabric,
            &Some("0.15.7".into()),
        );
        let bump = diff.version_bump.expect("expected a version bump");
        assert_eq!(bump.old_game_version, "1.20.1");
        assert_eq!(bump.new_game_version, "1.20.4");
    }

    fn supplied(
        key: &str,
        sha: &str,
        md5: Option<&str>,
    ) -> crate::mods::manual_downloads::state::SuppliedOld {
        crate::mods::manual_downloads::state::SuppliedOld {
            key: key.into(),
            md5: md5.map(str::to_string),
            file: PackOriginFile {
                sha1: sha.into(),
                name: "S".into(),
                filename: "s.jar".into(),
                install_path: "mods/s.jar".into(),
                url: String::new(),
                size: 1.0,
                project_id: "1".into(),
                version_id: String::new(),
                env_client: crate::mods::modpack::schema::EnvSupport::Required,
                source: ModSource::Curseforge,
            },
        }
    }

    #[test]
    fn a_supplied_file_stays_while_the_new_version_keeps_it_and_leaves_otherwise() {
        use crate::mods::modpack::schema::ManualFileMeta;
        let origin = origin_with(vec![]);
        let mut same = missing_entry(Some("s1"), "s.jar", "S", Some("1"));
        same.meta = ManualFileMeta {
            file_id: Some("5".into()),
            ..ManualFileMeta::default()
        };
        let mut summary = sample_summary(ModpackFormat::Curseforge);
        summary.files = vec![];
        summary.unresolvable = vec![same];
        let kept = supplied("file:5", "s1", None);
        let gone = supplied("file:6", "s2", None);
        let by_md5 = supplied("md5:m", "s3", Some("m"));
        let mut md5_entry = missing_entry(None, "m.jar", "M", Some("2"));
        md5_entry.meta = ManualFileMeta {
            md5: Some("m".into()),
            ..ManualFileMeta::default()
        };
        summary.unresolvable.push(md5_entry);
        let new_blocked = missing_entry(Some("n1"), "n.jar", "N", Some("3"));
        summary.unresolvable.push(new_blocked);
        let diff = compute_update_diff(
            &summary,
            &origin,
            &[kept, gone, by_md5],
            "1.20.1",
            crate::mods::platform::LoaderKind::Forge,
            &None,
        );
        let removed: Vec<&str> = diff.removed.iter().map(|f| f.sha1.as_str()).collect();
        assert_eq!(removed, vec!["s2"]);
        assert_eq!(
            diff.manual_downloads, 1,
            "only the new blocked file still needs a download"
        );
    }

    #[test]
    fn a_supplied_file_the_new_version_can_download_is_not_added_twice() {
        let origin = origin_with(vec![]);
        let summary = ModpackSummary {
            files: vec![mp_file("1", "s1")],
            ..sample_summary(ModpackFormat::Curseforge)
        };
        let diff = compute_update_diff(
            &summary,
            &origin,
            &[supplied("file:5", "s1", None)],
            "1.20.1",
            crate::mods::platform::LoaderKind::Forge,
            &None,
        );
        assert!(diff.added.is_empty());
        assert!(diff.removed.is_empty());
    }

    #[test]
    fn pack_origin_lookup_finds_file_by_lowercase_sha() {
        let origin = PackOrigin {
            project_id: None,
            source: ModSource::Modrinth,
            project_name: "P".into(),
            version: "1".into(),
            files: vec![pack_file("AbCdEf"), pack_file("zzz")],
            missing_mods: vec![],
            skipped_overrides: vec![],
            resolved_missing: Vec::new(),
            manual_supplied: vec![],
            inert_loader_jars: vec![],
            share: None,
        };
        let mut wanted = origin.files[0].clone();
        wanted.sha1 = "AbCdEf".into();
        let found = origin
            .files
            .iter()
            .find(|f| f.sha1.eq_ignore_ascii_case("abcdef"));
        assert!(found.is_some());
        let none = origin
            .files
            .iter()
            .find(|f| f.sha1.eq_ignore_ascii_case("missing"));
        assert!(none.is_none());
    }

    #[test]
    fn is_tracked_mod_only_matches_top_level_jar() {
        assert!(is_tracked_mod("mods/sodium.jar"));
        assert!(!is_tracked_mod("mods/Emis_Rlcraft.zip"));
        assert!(!is_tracked_mod(
            "mods/memory_repo/com/x/llibrary/llibrary.jar"
        ));
        assert!(!is_tracked_mod("resourcepacks/RLHats.zip"));
        assert!(!is_tracked_mod("mods/"));
    }

    #[test]
    fn compute_status_zip_in_mods_dir_checked_on_disk() {
        let mut zip = pack_file("z");
        zip.install_path = "mods/Emis_Rlcraft.zip".into();
        let origin = PackOrigin {
            project_id: None,
            source: ModSource::Curseforge,
            project_name: "P".into(),
            version: "1".into(),
            files: vec![pack_file("a"), zip],
            missing_mods: vec![],
            skipped_overrides: vec![],
            resolved_missing: Vec::new(),
            manual_supplied: vec![],
            inert_loader_jars: vec![],
            share: None,
        };
        let installed = vec![installed("a", true)];
        let present: std::collections::HashSet<String> =
            ["mods/Emis_Rlcraft.zip".to_string()].into_iter().collect();
        let s = compute_status(origin, &installed, &present, &disk(&installed));
        assert!(
            !s.is_modified,
            "a .zip present on disk must not be 'removed'"
        );
    }

    #[test]
    fn build_pack_origin_keeps_only_manually_installable_unresolvable() {
        use crate::mods::modpack::schema::{ModpackUnresolvable, UnresolvableReason};
        let mut summary = sample_summary(ModpackFormat::Modrinth);
        summary.unresolvable = vec![
            ModpackUnresolvable {
                reason: UnresolvableReason::DistributionDisabled,
                mod_name: "SRP".into(),
                manual_action_url: "https://www.curseforge.com/projects/1".into(),
                filename: "srp.jar".into(),
                size: 1.0,
                sha1: None,
                project_id: None,
                meta: Default::default(),
            },
            ModpackUnresolvable {
                reason: UnresolvableReason::HostNotAllowed,
                mod_name: "mods/x.jar".into(),
                manual_action_url: "https://github.com/x.jar".into(),
                filename: "x.jar".into(),
                size: 2.0,
                sha1: Some("ab".into()),
                project_id: None,
                meta: Default::default(),
            },
            ModpackUnresolvable {
                reason: UnresolvableReason::UnsafePath,
                mod_name: "../escape.jar".into(),
                manual_action_url: String::new(),
                filename: "escape.jar".into(),
                size: 3.0,
                sha1: None,
                project_id: None,
                meta: Default::default(),
            },
            ModpackUnresolvable {
                reason: UnresolvableReason::MissingChecksum,
                mod_name: "nohash.jar".into(),
                manual_action_url: String::new(),
                filename: "nohash.jar".into(),
                size: 4.0,
                sha1: None,
                project_id: None,
                meta: Default::default(),
            },
        ];
        let origin = build_pack_origin(&summary, &[], None, "Test Pack");
        // DistributionDisabled + HostNotAllowed + MissingChecksum are kept (3 total).
        // UnsafePath is excluded.
        assert_eq!(origin.missing_mods.len(), 3);
        assert!(origin
            .missing_mods
            .iter()
            .all(|m| !matches!(m.reason, UnresolvableReason::UnsafePath)));
        assert!(origin
            .missing_mods
            .iter()
            .any(|m| matches!(m.reason, UnresolvableReason::MissingChecksum)));
    }

    #[test]
    fn compute_status_nested_mods_jar_checked_on_disk() {
        let mut nested = pack_file("n");
        nested.install_path = "mods/memory_repo/com/x/llibrary.jar".into();
        let origin = PackOrigin {
            project_id: None,
            source: ModSource::Curseforge,
            project_name: "P".into(),
            version: "1".into(),
            files: vec![pack_file("a"), nested],
            missing_mods: vec![],
            skipped_overrides: vec![],
            resolved_missing: Vec::new(),
            manual_supplied: vec![],
            inert_loader_jars: vec![],
            share: None,
        };
        let installed = vec![installed("a", true)];
        let present: std::collections::HashSet<String> =
            ["mods/memory_repo/com/x/llibrary.jar".to_string()]
                .into_iter()
                .collect();
        let s = compute_status(origin, &installed, &present, &disk(&installed));
        assert!(
            !s.is_modified,
            "a nested mods/ jar present on disk must not be 'removed'"
        );
    }

    fn missing_entry(
        sha1: Option<&str>,
        filename: &str,
        name: &str,
        project_id: Option<&str>,
    ) -> ModpackUnresolvable {
        ModpackUnresolvable {
            reason: UnresolvableReason::DistributionDisabled,
            mod_name: name.to_string(),
            manual_action_url: "https://www.curseforge.com/projects/1".into(),
            filename: filename.to_string(),
            size: 1.0,
            sha1: sha1.map(|s| s.to_string()),
            project_id: project_id.map(|s| s.to_string()),
            meta: Default::default(),
        }
    }

    fn installed_mod(
        sha1: &str,
        filename: &str,
        name: &str,
        enabled: bool,
        project_id: Option<&str>,
    ) -> crate::mods::platform::InstalledMod {
        crate::mods::platform::InstalledMod {
            filename: filename.to_string(),
            sha1: sha1.to_string(),
            source: None,
            project_id: project_id.map(|s| s.to_string()),
            version_id: None,
            name: name.to_string(),
            version_number: None,
            installed_at: chrono::Utc::now().to_rfc3339(),
            enabled,
            enrich_attempted: false,
            requires: Vec::new(),
        }
    }

    /// In these tests the registry rows ARE the bytes on disk.
    fn disk(rows: &[crate::mods::platform::InstalledMod]) -> std::collections::HashSet<String> {
        rows.iter().map(|m| m.sha1.to_ascii_lowercase()).collect()
    }

    fn origin_with_missing(missing: Vec<ModpackUnresolvable>) -> PackOrigin {
        let mut o = origin_with(vec![]);
        o.missing_mods = missing;
        o
    }

    #[test]
    fn carried_notes_keep_only_the_supply_rows_whose_entry_is_still_there() {
        use crate::mods::installed::{ManualSupplied, SupplyVerified};
        use crate::mods::modpack::schema::ManualFileMeta;
        let mut old = origin_with_missing(vec![]);
        old.manual_supplied = vec![
            ManualSupplied {
                key: "file:5".into(),
                sha1: "aa".into(),
                verified: SupplyVerified::Md5,
            },
            ManualSupplied {
                key: "file:9".into(),
                sha1: "bb".into(),
                verified: SupplyVerified::User,
            },
        ];
        let mut kept = missing_entry(None, "x.jar", "X", Some("1"));
        kept.meta = ManualFileMeta {
            file_id: Some("5".into()),
            ..ManualFileMeta::default()
        };
        let new_origin = origin_with_missing(vec![kept]);
        let carried = with_carried_notes(new_origin, old, vec![]);
        assert_eq!(carried.manual_supplied.len(), 1);
        assert_eq!(carried.manual_supplied[0].key, "file:5");
    }

    #[test]
    fn a_note_follows_its_file_to_the_entry_the_new_pack_keys_differently() {
        use crate::mods::installed::{ManualSupplied, SupplyVerified};
        use crate::mods::modpack::schema::ManualFileMeta;
        let mut old = origin_with_missing(vec![]);
        old.manual_supplied = vec![ManualSupplied {
            key: "md5:m".into(),
            sha1: "aa".into(),
            verified: SupplyVerified::Md5,
        }];
        let mut e = missing_entry(None, "x.jar", "X", Some("1"));
        e.meta = ManualFileMeta {
            file_id: Some("7".into()),
            md5: Some("m".into()),
            ..ManualFileMeta::default()
        };
        let carried = with_carried_notes(origin_with_missing(vec![e]), old, vec![]);
        assert_eq!(carried.manual_supplied.len(), 1);
        assert_eq!(carried.manual_supplied[0].key, "file:7");
    }

    #[test]
    fn missing_state_installed_by_sha1() {
        let origin = origin_with_missing(vec![missing_entry(Some("aa"), "srp.jar", "SRP", None)]);
        let installed = vec![installed_mod("AA", "whatever.jar", "Whatever", true, None)];
        let st = compute_status(origin, &installed, &Default::default(), &disk(&installed));
        assert_eq!(st.missing_mods[0].state, MissingModState::Installed);
    }

    #[test]
    fn same_name_other_bytes_is_not_installed() {
        let origin = origin_with_missing(vec![missing_entry(Some("aa"), "srp.jar", "SRP", None)]);
        let installed = vec![installed_mod("zz", "srp.jar", "Whatever", true, None)];
        let st = compute_status(origin, &installed, &Default::default(), &disk(&installed));
        assert_ne!(st.missing_mods[0].state, MissingModState::Installed);
        assert_eq!(st.missing_mods[0].state, MissingModState::DifferentVersion);
    }

    #[test]
    fn a_registry_row_whose_bytes_changed_is_not_installed() {
        let origin = origin_with_missing(vec![missing_entry(Some("aa"), "srp.jar", "SRP", None)]);
        let installed = vec![installed_mod("aa", "srp.jar", "SRP", true, None)];
        let on_disk: std::collections::HashSet<String> = ["zz".to_string()].into();
        let st = compute_status(origin, &installed, &Default::default(), &on_disk);
        assert_ne!(st.missing_mods[0].state, MissingModState::Installed);
    }

    #[test]
    fn an_md5_note_and_a_user_note_close_entries() {
        use crate::mods::installed::{ManualSupplied, SupplyVerified};
        use crate::mods::modpack::schema::ManualFileMeta;
        let mut by_md5 = missing_entry(None, "a.jar", "A", None);
        by_md5.meta = ManualFileMeta {
            md5: Some("m1".into()),
            ..ManualFileMeta::default()
        };
        let no_hash = missing_entry(None, "b.jar", "B", None);
        let mut origin = origin_with_missing(vec![by_md5, no_hash]);
        origin.manual_supplied = vec![
            ManualSupplied {
                key: "md5:m1".into(),
                sha1: "s1".into(),
                verified: SupplyVerified::Md5,
            },
            ManualSupplied {
                key: "name:B|b.jar".into(),
                sha1: "s2".into(),
                verified: SupplyVerified::User,
            },
        ];
        let on_disk: std::collections::HashSet<String> =
            ["s1".to_string(), "s2".to_string()].into();
        let st = compute_status(origin, &[], &Default::default(), &on_disk);
        assert_eq!(st.missing_mods[0].state, MissingModState::Installed);
        assert_eq!(st.missing_mods[1].state, MissingModState::ChosenUnverified);
        assert_eq!(st.supplied_shas, vec!["s1".to_string(), "s2".to_string()]);
    }

    #[test]
    fn a_supplied_jar_is_not_a_user_addition() {
        let origin = origin_with_missing(vec![missing_entry(Some("aa"), "srp.jar", "SRP", None)]);
        let installed = vec![installed_mod("aa", "srp.jar", "SRP", true, None)];
        let st = compute_status(origin, &installed, &Default::default(), &disk(&installed));
        assert_eq!(st.added_count, 0);
        assert!(!st.is_modified);
    }

    #[test]
    fn missing_state_different_version_by_project_id() {
        let origin = origin_with_missing(vec![missing_entry(
            Some("aa"),
            "srp.jar",
            "SRP",
            Some("p1"),
        )]);
        let installed = vec![installed_mod(
            "zz",
            "srp-2.8.jar",
            "Whatever",
            true,
            Some("p1"),
        )];
        let st = compute_status(origin, &installed, &Default::default(), &disk(&installed));
        assert_eq!(st.missing_mods[0].state, MissingModState::DifferentVersion);
    }

    #[test]
    fn missing_state_different_version_by_name() {
        let origin =
            origin_with_missing(vec![missing_entry(None, "srp.jar", "Scape and Run", None)]);
        let installed = vec![installed_mod(
            "zz",
            "other.jar",
            "scape and run",
            true,
            None,
        )];
        let st = compute_status(origin, &installed, &Default::default(), &disk(&installed));
        assert_eq!(st.missing_mods[0].state, MissingModState::DifferentVersion);
    }

    #[test]
    fn missing_state_missing_when_nothing_matches() {
        let origin = origin_with_missing(vec![missing_entry(
            Some("aa"),
            "srp.jar",
            "SRP",
            Some("p1"),
        )]);
        let installed = vec![installed_mod("zz", "other.jar", "Other", true, Some("p2"))];
        let st = compute_status(origin, &installed, &Default::default(), &disk(&installed));
        assert_eq!(st.missing_mods[0].state, MissingModState::Missing);
    }

    #[test]
    fn missing_state_pinned_file_wins_over_project_id() {
        let origin = origin_with_missing(vec![missing_entry(
            Some("aa"),
            "srp.jar",
            "SRP",
            Some("p1"),
        )]);
        let installed = vec![installed_mod("aa", "srp.jar", "SRP", true, Some("p1"))];
        let st = compute_status(origin, &installed, &Default::default(), &disk(&installed));
        assert_eq!(st.missing_mods[0].state, MissingModState::Installed);
    }

    #[test]
    fn missing_state_different_version_for_a_disabled_jar() {
        // A disabled jar still counts: `missing_mod_state` reconciles
        // against every installed mod regardless of `enabled`, so a
        // different version the user toggled off still classifies as
        // `different_version`, not `missing`.
        let origin = origin_with_missing(vec![missing_entry(
            Some("aa"),
            "srp.jar",
            "SRP",
            Some("p1"),
        )]);
        let installed = vec![installed_mod(
            "zz",
            "srp-2.8.jar",
            "Whatever",
            false,
            Some("p1"),
        )];
        let st = compute_status(origin, &installed, &Default::default(), &disk(&installed));
        assert_eq!(st.missing_mods[0].state, MissingModState::DifferentVersion);
    }

    #[test]
    fn missing_state_different_version_by_filename_stem() {
        // The pack pinned srparasites 2.7.1; the user hand-dropped 2.8.0 —
        // different sha1, different exact filename, no project_id, and the
        // descriptor name ("Scape and Run") does not match the pack's
        // file display name. Only the filename stem connects them.
        let origin = origin_with_missing(vec![missing_entry(
            Some("aa"),
            "srparasites-1.12.2-2.7.1.jar",
            "SRP v 2.7.1",
            None,
        )]);
        let installed = vec![installed_mod(
            "zz",
            "srparasites-1.12.2-2.8.0.jar",
            "Scape and Run: Parasites",
            true,
            None,
        )];
        let st = compute_status(origin, &installed, &Default::default(), &disk(&installed));
        assert_eq!(st.missing_mods[0].state, MissingModState::DifferentVersion);
    }

    #[test]
    fn missing_state_substituted_when_resolved_sha_installed() {
        let mut origin = origin_with_missing(vec![missing_entry(
            None,
            "ctp.jar",
            "Create Train Parts",
            Some("123"),
        )]);
        origin.resolved_missing = vec![crate::mods::installed::ResolvedMissing {
            filename: "ctp.jar".into(),
            mod_name: "Create Train Parts".into(),
            sha1: "deadbeef".into(),
        }];
        // The substitute jar has a DISTINCT name/filename/id from the entry, so
        // it matches ONLY via the recorded overlay sha1 (DEADBEEF == deadbeef).
        let installed = vec![installed_mod(
            "DEADBEEF",
            "create-train-parts-fabric.jar",
            "Create: Trains & Parts (Modrinth)",
            true,
            Some("modrinth-abc"),
        )];
        let st = compute_status(origin, &installed, &Default::default(), &disk(&installed));
        assert_eq!(st.missing_mods[0].state, MissingModState::Substituted);
    }

    #[test]
    fn missing_state_reverts_to_missing_when_substitute_removed() {
        let mut origin = origin_with_missing(vec![missing_entry(
            None,
            "ctp.jar",
            "Create Train Parts",
            Some("123"),
        )]);
        origin.resolved_missing = vec![crate::mods::installed::ResolvedMissing {
            filename: "ctp.jar".into(),
            mod_name: "Create Train Parts".into(),
            sha1: "deadbeef".into(),
        }];
        // Substitute jar no longer present -> overlay must not falsely close it.
        let installed: Vec<crate::mods::platform::InstalledMod> = vec![];
        let st = compute_status(origin, &installed, &Default::default(), &disk(&installed));
        assert_eq!(st.missing_mods[0].state, MissingModState::Missing);
    }

    #[test]
    fn missing_state_falls_through_to_different_version_when_substitute_gone() {
        let mut origin = origin_with_missing(vec![missing_entry(
            None,
            "ctp.jar",
            "Create Train Parts",
            Some("123"),
        )]);
        origin.resolved_missing = vec![crate::mods::installed::ResolvedMissing {
            filename: "ctp.jar".into(),
            mod_name: "Create Train Parts".into(),
            sha1: "deadbeef".into(),
        }];
        // The recorded substitute (deadbeef) is NOT installed, but a different
        // version of the same mod IS present (matches the entry by display name).
        let installed = vec![installed_mod(
            "0000",
            "create-train-parts-1.2.3.jar",
            "Create Train Parts",
            true,
            Some("123"),
        )];
        let st = compute_status(origin, &installed, &Default::default(), &disk(&installed));
        assert_eq!(st.missing_mods[0].state, MissingModState::DifferentVersion);
    }

    /// ATLauncher md5 files use the md5 as a transient selection token in sha1.
    /// After pre-resolution, the PackOrigin must carry the REAL computed sha1,
    /// not the md5 token. This test drives the fetch_to_cache_md5 + resolve +
    /// build_pack_origin pipeline that the install loop executes for such files.
    #[tokio::test]
    async fn atl_md5_origin_records_real_sha1_not_md5() {
        use sha1::Sha1;
        use tempfile::TempDir;
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let body: &[u8] = b"atl-mod-body-bytes";
        // Compute expected checksums for the test body.
        let md5_hex = {
            use md5::Digest as _;
            hex::encode(md5::Md5::digest(body))
        };
        let real_sha1_hex = {
            use sha1::Digest as _;
            hex::encode(Sha1::digest(body))
        };

        // Serve the file from a mock server.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/m.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.to_vec()))
            .mount(&server)
            .await;

        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let data_dir = TempDir::new().unwrap();
        let noop: crate::mods::install::ProgressFn = Box::new(|_, _, _| {});

        // Build an ATLauncher-style ModpackFile: sha1 holds the md5 (selection token),
        // md5 field is Some (signals ATL md5 pre-resolve).
        let atl_file = ModpackFile {
            project_id: "m.jar".into(),
            version_id: md5_hex.clone(),
            name: "TestMod".into(),
            filename: "m.jar".into(),
            install_path: "mods/m.jar".into(),
            sha1: md5_hex.clone(), // transient selection token
            md5: Some(md5_hex.clone()),
            url: format!("{}/m.jar", server.uri()),
            size: body.len() as f64,
            env_client: EnvSupport::Required,
            source: crate::mods::platform::ModSource::Atlauncher,
        };

        // Simulate what the install loop now does for md5 files:
        // call fetch_to_cache_md5, get real sha1, clone file with real sha1.
        let (_, got_real_sha1) = crate::mods::install::fetch_to_cache_md5(
            data_dir.path(),
            &atl_file.url,
            &md5_hex,
            atl_file.size,
            "modpacks",
            &noop,
        )
        .await
        .expect("fetch_to_cache_md5 must succeed");

        assert_eq!(
            got_real_sha1, real_sha1_hex,
            "fetch_to_cache_md5 must return the real sha1, not the md5"
        );

        // Build the resolved file (md5 cleared, real sha1 in place) as the loop does.
        let mut resolved = atl_file.clone();
        resolved.sha1 = got_real_sha1.clone();
        resolved.md5 = None;

        // build_pack_origin must record the real sha1, not the md5 token.
        let summary = sample_summary(ModpackFormat::Atlauncher);
        let origin = build_pack_origin(&summary, &[&resolved], None, "TestPack");

        assert_eq!(origin.files.len(), 1);
        assert_eq!(
            origin.files[0].sha1, real_sha1_hex,
            "PackOrigin must carry the real sha1, not the md5 selection token"
        );
        assert_ne!(
            origin.files[0].sha1, md5_hex,
            "PackOrigin must NOT carry the md5 as sha1"
        );
    }

    /// Regression test for the bug introduced in 97e2bd3: a non-md5 file whose
    /// install attempt fails must still be recorded in `resolved_for_origin` so
    /// that `build_pack_origin` captures it, and `compute_status` later surfaces
    /// it as a `removed_files` entry (with a Restore affordance). Before 97e2bd3
    /// `build_pack_origin` received `&selected` = ALL user-selected files; after
    /// that commit only successfully-installed files were pushed, so a failed
    /// install silently vanished from the origin.
    ///
    /// This test exercises the accumulation logic directly: it calls the same
    /// `build_pack_origin` helper that the install loop uses, passing a slice
    /// that includes a "failed" file (a file that would not have been pushed
    /// under the regressed code). It then asserts that `compute_status` flags
    /// that file's sha1 as removed — i.e. in the origin but not installed.
    #[test]
    fn failed_install_still_recorded_in_origin() {
        // Two files were selected for install.
        let good_file = sample_file("aaaa1111");
        let failed_file = sample_file("bbbb2222"); // this one "failed" to install

        // Pre-97e2bd3 semantics: both files go into resolved_for_origin,
        // regardless of install success/failure (only ATL md5-fetch failures
        // skip via `continue` — those files never reach this point). After the
        // fix, the install loop pushes both; we simulate that here.
        let resolved_refs: Vec<&ModpackFile> = vec![&good_file, &failed_file];

        let summary = sample_summary(ModpackFormat::Modrinth);
        let origin = build_pack_origin(&summary, &resolved_refs, None, "Test Pack");

        // Origin must record both files.
        assert_eq!(origin.files.len(), 2, "both files must be in the origin");
        let shas: Vec<&str> = origin.files.iter().map(|f| f.sha1.as_str()).collect();
        assert!(
            shas.contains(&"aaaa1111"),
            "good file sha must be in origin"
        );
        assert!(
            shas.contains(&"bbbb2222"),
            "failed file sha must be in origin even though install failed"
        );

        // Now simulate a world where only the good file ended up installed on disk.
        // compute_status must report the failed file as `removed_files` (Restore affordance).
        let installed_on_disk = vec![installed("aaaa1111", true)];
        let status = compute_status(
            origin,
            &installed_on_disk,
            &std::collections::HashSet::new(),
            &disk(&installed_on_disk),
        );

        assert!(
            status.is_modified,
            "pack must be flagged as modified when a file is missing from disk"
        );
        assert_eq!(
            status.removed_files.len(),
            1,
            "exactly one file must appear in removed_files"
        );
        assert_eq!(
            status.removed_files[0].sha1, "bbbb2222",
            "the failed-install file must surface as removed_files so Restore is available"
        );
    }

    // ── Per-file install report (`TaskDetail`) ──────────────────────────────

    #[test]
    fn modpack_file_detail_derives_origin_host_and_declared_bytes() {
        let file = sample_file("cafef00d");
        let detail = modpack_file_detail(&file, Some(&file.sha1), DetailOutcome::Unchanged);
        assert_eq!(detail.name, file.name);
        assert_eq!(detail.install_path, file.install_path);
        assert_eq!(detail.origin, TaskOrigin::Modrinth);
        assert_eq!(
            detail.host.as_deref(),
            Some("example.com"),
            "host must be parsed from the file's url"
        );
        assert_eq!(
            detail.bytes,
            Some(42.0),
            "bytes reports the manifest's DECLARED size, never a measured one"
        );
        assert_eq!(detail.sha1.as_deref(), Some("cafef00d"));
    }

    #[test]
    fn modpack_file_detail_reports_no_sha1_when_unresolved() {
        let file = sample_file("irrelevant");
        // Whitespace-only sha1 (mirrors modpack_file_to_mod_version's own
        // empty-sha1-to-None convention) must not surface as a fake identity.
        let whitespace = modpack_file_detail(
            &file,
            Some("   "),
            DetailOutcome::Failed {
                reason: "boom".into(),
            },
        );
        assert_eq!(whitespace.sha1, None);
        // No sha1 known at all (the ATL md5-resolve-failure case: the real
        // sha1 was never computed).
        let none = modpack_file_detail(
            &file,
            None,
            DetailOutcome::Failed {
                reason: "boom".into(),
            },
        );
        assert_eq!(none.sha1, None);
    }

    #[test]
    fn extracted_asset_detail_reports_archive_origin_and_no_host() {
        let asset = overrides::ExtractedAsset {
            install_path: "mods/foo.jar".into(),
            filename: "foo.jar".into(),
            sha1: "abc123".into(),
            size: 555,
        };
        let detail = extracted_asset_detail(&asset);
        assert_eq!(detail.origin, TaskOrigin::Archive);
        assert_eq!(
            detail.host, None,
            "an archive-extracted file has no remote host"
        );
        assert_eq!(detail.install_path, "mods/foo.jar");
        assert_eq!(detail.name, "foo", "name strips the .jar suffix");
        assert_eq!(detail.bytes, Some(555.0));
        assert_eq!(detail.sha1.as_deref(), Some("abc123"));
        assert_eq!(
            detail.outcome,
            DetailOutcome::Installed {
                fetched: Fetched::Downloaded,
                placement: crate::mods::store::Placement::Copied,
            }
        );
    }

    #[test]
    fn skipped_override_detail_reports_skipped_with_no_sha1() {
        let skipped = SkippedOverride {
            path: "mods/mods.rar".into(),
            size: 999.0,
            reason: SkipReason::Size,
        };
        let detail = skipped_override_detail(&skipped);
        assert_eq!(detail.origin, TaskOrigin::Archive);
        assert_eq!(detail.host, None);
        assert_eq!(detail.install_path, "mods/mods.rar");
        assert_eq!(detail.name, "mods.rar");
        assert_eq!(detail.bytes, Some(999.0));
        assert_eq!(
            detail.sha1, None,
            "an oversized override is never read into memory, so no sha1 exists"
        );
        match detail.outcome {
            DetailOutcome::Skipped { reason } => assert!(!reason.is_empty()),
            other => panic!("expected Skipped outcome, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn install_selected_files_reports_one_detail_row_per_installed_file() {
        use sha1::{Digest, Sha1};
        use tempfile::TempDir;
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mod_body: &[u8] = b"mod-report-bytes";
        let mod_sha1 = hex::encode(Sha1::digest(mod_body));
        let asset_body: &[u8] = b"resourcepack-report-bytes";
        let asset_sha1 = hex::encode(Sha1::digest(asset_body));

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/mod.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(mod_body.to_vec()))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/rp.zip"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(asset_body.to_vec()))
            .mount(&server)
            .await;

        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();

        let mut mod_file = sample_file(&mod_sha1);
        mod_file.filename = "mod.jar".into();
        mod_file.install_path = "mods/mod.jar".into();
        mod_file.url = format!("{}/mod.jar", server.uri());

        let mut asset_file = sample_file(&asset_sha1);
        asset_file.filename = "rp.zip".into();
        asset_file.install_path = "resourcepacks/rp.zip".into();
        asset_file.url = format!("{}/rp.zip", server.uri());

        let selected: Vec<&ModpackFile> = vec![&mod_file, &asset_file];
        let noop: crate::mods::install::ProgressFn = Box::new(|_, _, _| {});
        let on_progress: &(dyn Fn(ModpackProgress) + Send + Sync) = &|_| {};

        let (failures, resolved_for_origin, details) = install_selected_files(
            td_data.path(),
            td_inst.path(),
            &selected,
            "1.20.1",
            crate::mods::platform::LoaderKind::Fabric,
            on_progress,
            &noop,
        )
        .await;

        assert!(
            failures.is_empty(),
            "expected no failures, got {failures:?}"
        );
        assert_eq!(resolved_for_origin.len(), 2);
        assert_eq!(details.len(), 2, "one TaskDetail row per selected file");

        let mod_detail = details
            .iter()
            .find(|d| d.install_path == "mods/mod.jar")
            .expect("mod file must have a detail row");
        assert_eq!(mod_detail.origin, TaskOrigin::Modrinth);
        assert_eq!(mod_detail.host.as_deref(), Some("127.0.0.1"));
        assert_eq!(mod_detail.sha1.as_deref(), Some(mod_sha1.as_str()));
        assert_eq!(mod_detail.bytes, Some(42.0));
        assert_eq!(
            mod_detail.outcome,
            DetailOutcome::Installed {
                fetched: Fetched::Downloaded,
                placement: crate::mods::store::Placement::Linked,
            },
            "a fresh mods/ install must report the REAL fetched+placement from install_one"
        );

        let asset_detail = details
            .iter()
            .find(|d| d.install_path == "resourcepacks/rp.zip")
            .expect("asset file must have a detail row");
        assert_eq!(asset_detail.origin, TaskOrigin::Modrinth);
        assert_eq!(
            asset_detail.outcome,
            DetailOutcome::Installed {
                fetched: Fetched::Downloaded,
                placement: crate::mods::store::Placement::Copied,
            },
            "install_asset always force-copies — never linked"
        );
    }

    #[tokio::test]
    async fn install_selected_files_reports_failed_detail_when_install_errors() {
        use tempfile::TempDir;

        let td_data = TempDir::new().unwrap();
        let td_inst = TempDir::new().unwrap();

        // A host that is never on the allowlist and never seam-permitted:
        // fails fast in the network chokepoint, no real dial, no mock server
        // needed.
        let mut file = sample_file("deadbeefcafe");
        file.url = "https://not-on-allowlist.example.invalid/x.jar".into();

        let selected: Vec<&ModpackFile> = vec![&file];
        let noop: crate::mods::install::ProgressFn = Box::new(|_, _, _| {});
        let on_progress: &(dyn Fn(ModpackProgress) + Send + Sync) = &|_| {};

        let (failures, resolved_for_origin, details) = install_selected_files(
            td_data.path(),
            td_inst.path(),
            &selected,
            "1.20.1",
            crate::mods::platform::LoaderKind::Fabric,
            on_progress,
            &noop,
        )
        .await;

        assert_eq!(failures.len(), 1, "the failure must still be counted");
        assert_eq!(
            resolved_for_origin.len(),
            1,
            "a failed file must still be recorded in the origin snapshot (97e2bd3)"
        );
        assert_eq!(details.len(), 1);
        assert_eq!(details[0].sha1.as_deref(), Some("deadbeefcafe"));
        match &details[0].outcome {
            DetailOutcome::Failed { reason } => assert!(
                !reason.is_empty(),
                "a failed row must carry a non-empty reason"
            ),
            other => panic!("expected a Failed outcome, got {other:?}"),
        }
    }

    // ── classify_inert_loader_jars (import-time wrong-loader detection) ────────

    /// Build an in-memory `.jar` (zip) from (entry-name, body) pairs.
    fn inert_jar(entries: &[(&str, &str)]) -> Vec<u8> {
        use std::io::Write;
        let mut buf = Vec::new();
        {
            let mut w = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            for (name, body) in entries {
                w.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                w.write_all(body.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        buf
    }

    /// A Fabric-only descriptor (read_jar_meta detects family Fabric).
    const FABRIC_DESCRIPTOR: (&str, &str) =
        ("fabric.mod.json", r#"{"name":"Sodium","id":"sodium"}"#);
    /// A Forge descriptor (read_jar_meta detects family Forge).
    const FORGE_DESCRIPTOR: (&str, &str) = ("META-INF/mods.toml", "modLoader=\"javafml\"\n");

    use crate::instances::schema::LoaderKind;

    async fn write_jar(dir: &std::path::Path, name: &str, bytes: &[u8]) {
        tokio::fs::create_dir_all(dir).await.unwrap();
        tokio::fs::write(dir.join(name), bytes).await.unwrap();
    }

    #[tokio::test]
    async fn classify_flags_fabric_jar_on_forge_instance() {
        let td = tempfile::tempdir().unwrap();
        let dir = td.path().join("mods");
        write_jar(&dir, "sodium.jar", &inert_jar(&[FABRIC_DESCRIPTOR])).await;
        let out = classify_inert_loader_jars(&dir, LoaderKind::Forge, "1.20.1");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].filename, "sodium.jar");
        assert_eq!(out[0].detected_loader, "Fabric");
    }

    #[tokio::test]
    async fn classify_does_not_flag_forge_jar_on_forge_instance() {
        let td = tempfile::tempdir().unwrap();
        let dir = td.path().join("mods");
        write_jar(&dir, "jei.jar", &inert_jar(&[FORGE_DESCRIPTOR])).await;
        let out = classify_inert_loader_jars(&dir, LoaderKind::Forge, "1.20.1");
        assert!(out.is_empty(), "same-family jar is not inert: {out:?}");
    }

    #[tokio::test]
    async fn classify_does_not_flag_descriptorless_jar() {
        let td = tempfile::tempdir().unwrap();
        let dir = td.path().join("mods");
        write_jar(
            &dir,
            "lib.jar",
            &inert_jar(&[("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\n")]),
        )
        .await;
        let out = classify_inert_loader_jars(&dir, LoaderKind::Forge, "1.20.1");
        assert!(out.is_empty(), "no descriptor → never flagged: {out:?}");
    }

    #[tokio::test]
    async fn classify_does_not_flag_fabric_jar_on_quilt_instance() {
        // Quilt loads Fabric mods (same family) — never inert.
        let td = tempfile::tempdir().unwrap();
        let dir = td.path().join("mods");
        write_jar(&dir, "sodium.jar", &inert_jar(&[FABRIC_DESCRIPTOR])).await;
        let out = classify_inert_loader_jars(&dir, LoaderKind::Quilt, "1.20.1");
        assert!(out.is_empty(), "Fabric on Quilt is loadable: {out:?}");
    }

    #[tokio::test]
    async fn classify_vanilla_instance_flags_nothing() {
        // Vanilla has no loader family — compat_verdict never reports a mismatch.
        let td = tempfile::tempdir().unwrap();
        let dir = td.path().join("mods");
        write_jar(&dir, "sodium.jar", &inert_jar(&[FABRIC_DESCRIPTOR])).await;
        write_jar(&dir, "jei.jar", &inert_jar(&[FORGE_DESCRIPTOR])).await;
        let out = classify_inert_loader_jars(&dir, LoaderKind::Vanilla, "1.20.1");
        assert!(out.is_empty(), "Vanilla instance flags nothing: {out:?}");
    }

    #[tokio::test]
    async fn classify_missing_dir_returns_empty() {
        let td = tempfile::tempdir().unwrap();
        let dir = td.path().join("does-not-exist");
        let out = classify_inert_loader_jars(&dir, LoaderKind::Forge, "1.20.1");
        assert!(out.is_empty());
    }

    #[tokio::test]
    async fn classify_skips_unreadable_jar_but_keeps_flagging_real_one() {
        let td = tempfile::tempdir().unwrap();
        let dir = td.path().join("mods");
        // A "jar" that is not a valid zip — read_jar_meta errors → skipped.
        write_jar(&dir, "broken.jar", b"not a zip at all").await;
        // A genuine Fabric jar alongside it — still flagged.
        write_jar(&dir, "sodium.jar", &inert_jar(&[FABRIC_DESCRIPTOR])).await;
        let out = classify_inert_loader_jars(&dir, LoaderKind::Forge, "1.20.1");
        assert_eq!(out.len(), 1, "broken jar skipped, real one kept: {out:?}");
        assert_eq!(out[0].filename, "sodium.jar");
    }

    #[tokio::test]
    async fn classify_ignores_non_jar_files() {
        let td = tempfile::tempdir().unwrap();
        let dir = td.path().join("mods");
        // A Fabric descriptor inside a .txt — not a .jar, never read.
        write_jar(&dir, "readme.txt", &inert_jar(&[FABRIC_DESCRIPTOR])).await;
        let out = classify_inert_loader_jars(&dir, LoaderKind::Forge, "1.20.1");
        assert!(out.is_empty(), "non-jar files are ignored: {out:?}");
    }

    #[test]
    fn dedupe_inert_collapses_duplicate_filenames() {
        let jars = vec![
            InertLoaderJar {
                filename: "x.jar".into(),
                detected_loader: "Fabric".into(),
            },
            InertLoaderJar {
                filename: "x.jar".into(),
                detected_loader: "Fabric".into(),
            },
            InertLoaderJar {
                filename: "y.jar".into(),
                detected_loader: "Forge".into(),
            },
        ];
        let out = dedupe_inert(jars);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].filename, "x.jar");
        assert_eq!(out[1].filename, "y.jar");
    }

    // --- with_carried_notes ---

    #[test]
    fn carried_notes_keep_which_friends_file_the_instance_came_from() {
        let share = crate::mods::installed::ShareReceived {
            share_id: "id".into(),
            revision: 3,
            created_unix_ms: 1.0,
            baseline: Default::default(),
            friend_owned: vec![],
        };
        let old = PackOrigin {
            share: Some(share.clone()),
            ..noted_origin()
        };
        let out = with_carried_notes(rebuilt_origin(), old, vec![]);
        assert_eq!(out.share, Some(share));
    }

    fn noted_origin() -> PackOrigin {
        PackOrigin {
            project_id: Some("proj".into()),
            source: ModSource::Modrinth,
            project_name: "Pack".into(),
            version: "1.0.0".into(),
            files: vec![],
            missing_mods: vec![],
            skipped_overrides: vec![SkippedOverride {
                path: "mods/mods.rar".into(),
                size: 261_361_205.0,
                reason: SkipReason::Size,
            }],
            resolved_missing: vec![crate::mods::installed::ResolvedMissing {
                filename: "blocked.jar".into(),
                mod_name: "Blocked Mod".into(),
                sha1: "aabb".into(),
            }],
            manual_supplied: vec![],
            inert_loader_jars: vec![InertLoaderJar {
                filename: "fabric-only.jar".into(),
                detected_loader: "Fabric".into(),
            }],
            share: None,
        }
    }

    fn rebuilt_origin() -> PackOrigin {
        PackOrigin {
            project_id: Some("proj".into()),
            source: ModSource::Modrinth,
            // Deliberately different from `noted_origin()`'s name so the
            // "does not touch the new origin's own fields" test can actually
            // distinguish leaving it alone from overwriting it from `old`.
            project_name: "Pack (renamed)".into(),
            version: "2.0.0".into(),
            files: vec![],
            missing_mods: vec![],
            skipped_overrides: vec![],
            resolved_missing: vec![],
            manual_supplied: vec![],
            inert_loader_jars: vec![],
            share: None,
        }
    }

    fn fresh_inert() -> Vec<InertLoaderJar> {
        vec![InertLoaderJar {
            filename: "forge-only.jar".into(),
            detected_loader: "Forge".into(),
        }]
    }

    #[test]
    fn carried_notes_keep_skipped_overrides_across_an_apply() {
        // An apply never re-extracts `overrides/`, so a skipped oversized
        // bundled file is still on disk and still skipped — the note stays true.
        let out = with_carried_notes(rebuilt_origin(), noted_origin(), fresh_inert());
        assert_eq!(out.skipped_overrides.len(), 1);
        assert_eq!(out.skipped_overrides[0].path, "mods/mods.rar");
    }

    #[test]
    fn carried_notes_keep_resolved_missing_across_an_apply() {
        // The user's "I installed a substitute for this blocked mod"
        // acknowledgment must not reset on every version change.
        let out = with_carried_notes(rebuilt_origin(), noted_origin(), fresh_inert());
        assert_eq!(out.resolved_missing.len(), 1);
        assert_eq!(out.resolved_missing[0].filename, "blocked.jar");
    }

    #[test]
    fn carried_notes_take_inert_jars_from_the_fresh_scan_not_the_old_origin() {
        // The old verdict goes stale the moment the loader family changes (an
        // inert jar may now load, and vice versa), so the caller re-classifies
        // the mods dir and this must use that result verbatim.
        let out = with_carried_notes(rebuilt_origin(), noted_origin(), fresh_inert());
        assert_eq!(out.inert_loader_jars.len(), 1);
        assert_eq!(out.inert_loader_jars[0].filename, "forge-only.jar");
    }

    #[test]
    fn carried_notes_accept_an_empty_fresh_inert_scan() {
        // Nothing inert on disk any more → the warning must actually clear,
        // not resurrect the old origin's entry.
        let out = with_carried_notes(rebuilt_origin(), noted_origin(), vec![]);
        assert!(out.inert_loader_jars.is_empty());
        // The two genuinely-carried notes are unaffected.
        assert_eq!(out.skipped_overrides.len(), 1);
        assert_eq!(out.resolved_missing.len(), 1);
    }

    #[test]
    fn carried_notes_do_not_touch_the_new_origins_own_fields() {
        // Both fixtures differ on these, so the assertions distinguish "left
        // alone" from "overwritten from `old`".
        let out = with_carried_notes(rebuilt_origin(), noted_origin(), fresh_inert());
        assert_eq!(out.version, "2.0.0");
        assert_eq!(out.project_name, "Pack (renamed)");
    }

    // ── a failed import removes its unfinished instance (v0.29 regression, F2) ──

    #[test]
    fn a_removed_instance_leaves_the_imports_own_failure() {
        let cause = Error::ModpackOverridesPathEscape {
            entry: "config/x".into(),
        };
        let out = failed_import_error(
            cause,
            Ok(()),
            "RLCraft",
            std::path::Path::new("C:/d/rlcraft"),
        );
        assert!(
            matches!(&out, Error::ModpackOverridesPathEscape { entry } if entry == "config/x"),
            "{out:?}"
        );
    }

    #[test]
    fn an_instance_that_could_not_be_removed_is_named_with_its_folder() {
        let cause = Error::ModpackOverridesPathEscape {
            entry: "config/x".into(),
        };
        let details = cause.to_string();
        let refused = Err(Error::io(
            "C:/d/rlcraft",
            std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        ));
        let out = failed_import_error(
            cause,
            refused,
            "RLCraft",
            std::path::Path::new("C:/d/rlcraft"),
        );
        match out {
            Error::ModpackImportLeftover {
                name,
                path,
                details: d,
            } => {
                assert_eq!(name, "RLCraft");
                assert_eq!(
                    path,
                    std::path::Path::new("C:/d/rlcraft").display().to_string()
                );
                assert_eq!(d, details, "the import's own failure rides along");
            }
            other => panic!("expected ModpackImportLeftover, got {other:?}"),
        }
    }
}
