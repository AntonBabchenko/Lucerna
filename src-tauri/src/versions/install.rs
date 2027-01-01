//! Orchestrator for the version install pipeline.
//!
//! Fetches the per-version JSON, runs (libraries, assets, client) in
//! sequence, and emits typed `InstallProgress` events along the way.
//! Idempotent: re-running on a complete install does no network work
//! (every file passes the SHA precheck and is skipped).

use crate::error::{Error, Result};
use crate::paths::versions_dir;
use crate::tasks::TaskDetail;
use crate::versions::manifest::list_manifest;
use crate::versions::version_json::{parse, VersionDetails};
use serde::Serialize;
use specta::Type;
use tauri_specta::Event;

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InstallPhase {
    Manifest,
    ForgeInstall,
    Jre,
    Libraries,
    Assets,
    Client,
    Complete,
}

#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct InstallProgress {
    pub version_id: String,
    pub phase: InstallPhase,
    pub files_done: u32,
    pub files_total: u32,
    /// Cumulative bytes within the current phase.
    pub bytes_done: f64,
    /// Free-form sub-step label shown by the UI during long-running
    /// phases (currently only `ForgeInstall`). `None` for phases that
    /// don't have meaningful sub-steps.
    pub current_step: Option<String>,
}

/// Borrow the `asset_index` field, returning a typed error if the
/// merged JSON did not provide it. Used to be a `.expect()` — replaced
/// to keep a tampered or schema-shifted upstream manifest from
/// panicking the installer.
fn require_asset_index(
    details: &VersionDetails,
) -> Result<&crate::versions::version_json::AssetIndexRef> {
    details.asset_index.as_ref().ok_or_else(|| {
        Error::io(
            "<version_json>",
            "merged JSON missing assetIndex — upstream schema change?",
        )
    })
}

/// Borrow the `downloads` field, returning a typed error if the
/// merged JSON did not provide it. Same rationale as
/// `require_asset_index`.
fn require_client_downloads(
    details: &VersionDetails,
) -> Result<&crate::versions::version_json::Downloads> {
    details.downloads.as_ref().ok_or_else(|| {
        Error::io(
            "<version_json>",
            "merged JSON missing downloads — upstream schema change?",
        )
    })
}

/// Whose install this is, which decides phase 1b once the version's JSON is
/// known.
#[derive(Debug, Clone, Copy)]
pub enum JreFor<'a> {
    /// A bare version: Lucerna's runtime is installed.
    Version,
    /// An instance (by id): Lucerna's runtime is skipped when the instance
    /// resolves to a usable Java of its own or of Settings
    /// (`java::install_phase`).
    Instance(&'a str),
}

/// What `install_version` does with Lucerna's Java runtime (phase 1b).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JrePhase {
    /// Download it if needed (the default for every version install).
    Install,
    /// The instance runs on this Java instead; do not download Lucerna's.
    Skip { java: std::path::PathBuf },
}

/// Drive the full install pipeline for `version_id`.
///
/// Phases:
/// 1. Manifest — fetch + cache the per-version JSON.
/// 2. Libraries — download every library that should install on the
///    current platform.
/// 3. Assets — download the asset index and every missing object
///    concurrently (8 at a time).
/// 4. Client — download the client.jar.
///
/// Returns a per-file install report. Rows accumulate in pipeline order —
/// version JSON, JRE, libraries, assets, client — so the report reads the way
/// the install ran. Assets and the JRE collapse to one aggregated row each
/// (see [`super::report::phase_row`] for why); everything else is per-file.
///
/// A failed install returns no report at all: every phase short-circuits on
/// its first error, so there is no partial truth to report.
///
/// `jre_for` decides phase 1b after phase 1, from the version's JSON: an
/// instance's install, repair and the logs fix skip Lucerna's runtime when the
/// instance resolves to a usable Java of its own or of Settings; a bare
/// version install always installs it.
pub async fn install_version(
    version_id: &str,
    app: &tauri::AppHandle,
    jre_for: JreFor<'_>,
) -> Result<Vec<TaskDetail>> {
    let mut report: Vec<TaskDetail> = Vec::new();

    emit(app, version_id, InstallPhase::Manifest, 0, 1, 0.0);

    // Phase 1: per-version JSON. Existence is probed BEFORE the call — once
    // `ensure_version_json` returns, "was it already there" is unrecoverable.
    let json_path = version_json_path(app, version_id)?;
    let json_was_cached = tokio::fs::metadata(&json_path).await.is_ok();
    take_over_reissue(version_id, app).await;
    let details = ensure_version_json(version_id, app).await?;
    emit(app, version_id, InstallPhase::Manifest, 1, 1, 0.0);

    // A Forge/NeoForge install whose declared processor outputs are missing or
    // stale is rebuilt here: on Install, and on Repair, which runs a full install
    // for any locally produced library problem (spec 2026-10-16 §5.3).
    if let Some((loader, loader_ver, mc)) = crate::versions::loaders::parse_synth_id(version_id) {
        let flavor = match loader {
            crate::versions::loaders::Loader::Forge => Some(crate::forge::ForgeFlavor::Forge),
            crate::versions::loaders::Loader::NeoForge => Some(crate::forge::ForgeFlavor::NeoForge),
            _ => None,
        };
        if let Some(flavor) = flavor {
            let emit_rebuild = || {
                InstallProgress {
                    version_id: version_id.to_string(),
                    phase: InstallPhase::ForgeInstall,
                    files_done: 0,
                    files_total: 1,
                    bytes_done: 0.0,
                    current_step: Some(format!(
                        "Rebuilding {} {loader_ver} files for {mc}",
                        loader.display_name()
                    )),
                }
                .emit(app)
                .ok();
            };
            crate::forge::installer::processors::ensure_processor_outputs(
                flavor,
                &mc,
                &loader_ver,
                &details.main_class,
                app,
                emit_rebuild,
            )
            .await?;
        }
    }
    report.push(super::report::file_row(
        format!("{version_id}.json"),
        json_path.display().to_string(),
        "",
        "",
        tokio::fs::metadata(&json_path).await.ok().map(|m| m.len()),
        !json_was_cached,
    ));

    // Detect platform (used by libraries below; JRE has its own
    // platform detection inside the jre module).
    let os = current_os();
    let arch = current_arch();

    // Phase 1b: JRE. Pre-1.13 versions have no `javaVersion` field;
    // fall back to Mojang's `jre-legacy` (Java 8) which is what
    // Prism Launcher does and what those MC versions need.
    let component = details
        .java_version
        .as_ref()
        .map(|jv| jv.component.as_str())
        .unwrap_or(crate::jre::DEFAULT_LEGACY_COMPONENT)
        .to_string();
    emit(app, version_id, InstallPhase::Jre, 0, 1, 0.0);
    let jre = match jre_for {
        JreFor::Version => JrePhase::Install,
        JreFor::Instance(id) => crate::java::install_phase::for_instance(app, id, &details).await,
    };
    if let JrePhase::Skip { java } = &jre {
        emit(app, version_id, InstallPhase::Jre, 1, 1, 0.0);
        // The Java it runs on instead, by its path: `name` is an artefact
        // identifier (see `phase_row`), never UI copy.
        report.push(super::report::phase_row(
            java.display().to_string(),
            java.display().to_string(),
            None,
            0,
        ));
    } else {
        let major = crate::java::required_major(&details);
        // The byte total of `ensure_jre` surfaces only through its progress
        // callback. Latch the last tick here rather than widening a function
        // other call sites share.
        let jre_bytes = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let outcome = {
            let app_clone = app.clone();
            let version_id_owned = version_id.to_string();
            let jre_bytes = std::sync::Arc::clone(&jre_bytes);
            crate::jre::ensure_jre(&component, app, move |done, total, bytes| {
                jre_bytes.store(bytes, std::sync::atomic::Ordering::Relaxed);
                InstallProgress {
                    version_id: version_id_owned.clone(),
                    phase: InstallPhase::Jre,
                    files_done: done,
                    files_total: total,
                    bytes_done: bytes as f64,
                    current_step: None,
                }
                .emit(&app_clone)
                .ok();
            })
            .await
            .map_err(|e| {
                crate::jre::unavailable(
                    e,
                    &component,
                    major,
                    crate::error::JreStage::GameRuntime,
                    app,
                )
            })?
        };
        // A download ends with total/total on its last file; nothing to
        // download emits nothing.
        if outcome != crate::jre::JreOutcome::Installed {
            emit(app, version_id, InstallPhase::Jre, 1, 1, 0.0);
        }
        report.push(super::report::phase_row(
            format!("runtime/{component}"),
            format!("runtime/{component}"),
            None,
            jre_bytes.load(std::sync::atomic::Ordering::Relaxed),
        ));
    }

    // Phase 2: libraries
    let lib_count = details.libraries.len() as u32;
    emit(app, version_id, InstallPhase::Libraries, 0, lib_count, 0.0);
    let libs = super::libraries::ensure_libraries(&details.libraries, os, arch, app).await?;
    emit(
        app,
        version_id,
        InstallPhase::Libraries,
        lib_count,
        lib_count,
        0.0,
    );
    for lib in &libs {
        let name = lib
            .rel_path
            .rsplit('/')
            .next()
            .unwrap_or(&lib.rel_path)
            .to_string();
        report.push(super::report::file_row(
            name,
            format!("libraries/{}", lib.rel_path),
            &lib.url,
            &lib.sha1,
            Some(lib.size),
            lib.downloaded,
        ));
    }

    // Phase 3: assets
    // After ensure_version_json returns, the merged JSON always has
    // asset_index as Some — vanilla parent supplies it; loader profiles
    // inherit it via merge_inherits.
    let asset_index = require_asset_index(&details)?;
    let app_clone = app.clone();
    let version_id_owned = version_id.to_string();
    // Same latching trick as the JRE above — `ensure_assets` returns `()` and
    // its byte counter surfaces only through the progress callback. Skipped
    // objects contribute 0, so this ends up as bytes actually transferred.
    let asset_bytes = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let asset_bytes_cb = std::sync::Arc::clone(&asset_bytes);
    // No instance context here (we install a version, not an instance), so
    // `game_dir` is None. Legacy `virtual` indexes still materialise into the
    // version-scoped `<assets>/virtual/<id>/`; `map_to_resources` needs a
    // per-instance dir and is handled at launch time (see deferral note).
    super::assets::ensure_assets(asset_index, None, app, move |done, total, bytes| {
        asset_bytes_cb.store(bytes, std::sync::atomic::Ordering::Relaxed);
        InstallProgress {
            version_id: version_id_owned.clone(),
            phase: InstallPhase::Assets,
            files_done: done,
            files_total: total,
            bytes_done: bytes as f64,
            current_step: None,
        }
        .emit(&app_clone)
        .ok();
    })
    .await?;
    report.push(super::report::phase_row(
        "assets/objects",
        "assets/objects",
        crate::network::request::host_of(super::assets::ASSET_BASE_URL),
        asset_bytes.load(std::sync::atomic::Ordering::Relaxed),
    ));

    // Phase 4: client
    // Same invariant: vanilla parent always supplies downloads.
    let client_download = require_client_downloads(&details)?;
    emit(app, version_id, InstallPhase::Client, 0, 1, 0.0);
    // The vanilla client jar is downloaded to `versions/<mc>/<mc>.jar` only;
    // for a synth install (Fabric/Quilt/Forge/NeoForge) that is the parent
    // MC's id. A loader profile whose ignore list names its version jar
    // (`-DignoreList=…,${version_name}.jar`, BootstrapLauncher-era Forge and
    // NeoForge) gets a link or copy under exactly that name at launch
    // (`launch::version_jar`). Under any other name the module layer picks the
    // jar up and the game fails with a JPMS ResolutionException. That, not
    // duplication as such, is what broke NeoForge 21.x in v0.4.1 (spec
    // 2026-10-16 §2.2).
    let client_dest_id = crate::versions::loaders::parse_synth_id(version_id)
        .map(|(_loader, _lv, mc)| mc)
        .unwrap_or_else(|| version_id.to_string());
    let client_downloaded =
        super::client::ensure_client(&client_dest_id, &client_download.client, app).await?;
    emit(app, version_id, InstallPhase::Client, 1, 1, 0.0);
    report.push(super::report::file_row(
        format!("{client_dest_id}.jar"),
        format!("versions/{client_dest_id}/{client_dest_id}.jar"),
        &client_download.client.url,
        &client_download.client.sha1,
        Some(client_download.client.size),
        client_downloaded,
    ));

    emit(app, version_id, InstallPhase::Complete, 1, 1, 0.0);
    Ok(report)
}

/// Install and Repair ask for the version as Mojang has it now, like a launch
/// does (`versions::refresh`). Without the network, or with a game running,
/// they work on the cached one.
async fn take_over_reissue(version_id: &str, app: &tauri::AppHandle) {
    let mc = crate::versions::loaders::parse_synth_id(version_id)
        .map_or_else(|| version_id.to_string(), |(_, _, mc)| mc);
    let done = match list_manifest().await {
        Ok(list) => {
            let playing = || {
                crate::launch::spawn::is_any_running() || crate::launch::spawn::is_any_starting()
            };
            crate::versions::refresh::refresh_version(&mc, &list, playing, app, |_, _, _| {}).await
        }
        Err(e) => Err(e),
    };
    if let Err(e) = done {
        crate::diag!("versions: could not look for a re-issue of {mc}: {e}");
    }
}

/// Fetch + cache the per-version JSON. Stored at
/// `<versions_dir>/<id>/<id>.json`.
///
/// Handles two id flavours:
/// 1. Vanilla — looked up in the Mojang manifest.
/// 2. Synthesised loader id (`fabric-loader-...`, `quilt-loader-...`)
///    — recursively resolves the parent and merges via
///    `versions::resolve::merge_inherits`. Recursion depth capped at
///    4 to defend against loop-shaped `inheritsFrom` chains.
pub(crate) async fn ensure_version_json(
    version_id: &str,
    app: &tauri::AppHandle,
) -> Result<VersionDetails> {
    ensure_version_json_inner(version_id, app, 0).await
}

const MAX_INHERITS_DEPTH: u32 = 4;

/// Where [`ensure_version_json`] caches the per-version (or merged loader)
/// JSON.
///
/// Extracted so `install_version` can tell "already on disk" from "fetched"
/// for its report WITHOUT `ensure_version_json` having to report it: that
/// function is recursive and has four callers, three of which want nothing to
/// do with an install report.
pub(crate) fn version_json_path(
    app: &tauri::AppHandle,
    version_id: &str,
) -> Result<std::path::PathBuf> {
    let dir = versions_dir(app).map_err(|e| Error::io("<versions_dir>", e))?;
    Ok(version_json_in(&dir, version_id))
}

/// A version's JSON under a versions directory: `<versions_dir>/<id>/<id>.json`.
pub(crate) fn version_json_in(
    versions_dir: &std::path::Path,
    version_id: &str,
) -> std::path::PathBuf {
    versions_dir
        .join(version_id)
        .join(format!("{version_id}.json"))
}

/// A version's client jar under a versions directory: `<versions_dir>/<id>/<id>.jar`.
pub(crate) fn version_jar_in(
    versions_dir: &std::path::Path,
    version_id: &str,
) -> std::path::PathBuf {
    versions_dir
        .join(version_id)
        .join(format!("{version_id}.jar"))
}

/// Whether a vanilla version is installed under `versions_dir`: its JSON AND
/// its client jar — what `instances::status::ready_status` asks of it. The JSON
/// alone is not enough: an install writes it first and may stop there, a
/// repair scan and the Forge installers write a parent's JSON too, and a loader
/// profile is JSON-only by design.
pub(crate) fn vanilla_installed_in(versions_dir: &std::path::Path, version_id: &str) -> bool {
    version_json_in(versions_dir, version_id).is_file()
        && version_jar_in(versions_dir, version_id).is_file()
}

#[async_recursion::async_recursion]
async fn ensure_version_json_inner(
    version_id: &str,
    app: &tauri::AppHandle,
    depth: u32,
) -> Result<VersionDetails> {
    if depth > MAX_INHERITS_DEPTH {
        return Err(Error::io(
            "<resolve>",
            format!("inheritsFrom chain too deep (>{MAX_INHERITS_DEPTH}) starting at {version_id}"),
        ));
    }

    let path = version_json_path(app, version_id)?;

    // Disk fast-path — both vanilla and synth ids share this. A parse
    // failure means the cached file is corrupt (truncated write, disk
    // fault, hand-edit): self-heal by deleting it and falling through to
    // the network/synth path rather than surfacing a permanent error that
    // no amount of retrying could clear.
    if let Ok(raw) = tokio::fs::read_to_string(&path).await {
        match parse(&raw) {
            Ok(details) => return Ok(details),
            Err(e) => {
                crate::diag!(
                    "versions: cached {} is corrupt ({e}) — deleting and re-fetching",
                    path.display()
                );
                let _ = tokio::fs::remove_file(&path).await;
                // fall through to re-fetch
            }
        }
    }

    // Synthetic id dispatch
    if let Some((loader, loader_ver, mc_ver)) = crate::versions::loaders::parse_synth_id(version_id)
    {
        if matches!(
            loader,
            crate::versions::loaders::Loader::Forge | crate::versions::loaders::Loader::NeoForge
        ) {
            InstallProgress {
                version_id: version_id.to_string(),
                phase: InstallPhase::ForgeInstall,
                files_done: 0,
                files_total: 1,
                bytes_done: 0.0,
                current_step: Some(format!(
                    "Installing {} {loader_ver} for {mc_ver}",
                    loader.display_name()
                )),
            }
            .emit(app)
            .ok();
        }
        let child =
            crate::versions::loaders::fetch_profile(loader, &mc_ver, &loader_ver, app).await?;
        if matches!(
            loader,
            crate::versions::loaders::Loader::Forge | crate::versions::loaders::Loader::NeoForge
        ) {
            InstallProgress {
                version_id: version_id.to_string(),
                phase: InstallPhase::ForgeInstall,
                files_done: 1,
                files_total: 1,
                bytes_done: 0.0,
                current_step: None,
            }
            .emit(app)
            .ok();
        }
        let parent = ensure_version_json_inner(&mc_ver, app, depth + 1).await?;
        let merged = crate::versions::resolve::merge_inherits(child, parent);
        let text = serde_json::to_string(&merged)
            .map_err(|e| Error::io(path.display().to_string(), format!("serialise: {e}")))?;
        write_cache_atomic(&path, &text).await?;
        return Ok(merged);
    }

    // Vanilla path — manifest lookup + fetch.
    let entries = list_manifest().await?;
    let entry =
        entries
            .iter()
            .find(|e| e.id == version_id)
            .ok_or_else(|| Error::UnknownVersion {
                id: version_id.to_string(),
            })?;

    let (text, details) = crate::versions::refresh::fetch_upstream(entry).await?;
    write_cache_atomic(&path, &text).await?;
    if !entry.sha1.is_empty() {
        crate::versions::refresh::write_sidecar(&path, &entry.sha1).await?;
    }
    Ok(details)
}

/// Write the cached version JSON atomically: create the parent dir, stream
/// to a sibling `<path>.tmp`, then rename onto `path`. This prevents a
/// crash/power-loss mid-write from leaving a truncated JSON that the disk
/// fast-path would later reject (self-healed above, but avoided entirely
/// here). Same-directory temp keeps the rename a cheap same-volume move.
pub(crate) async fn write_cache_atomic(path: &std::path::Path, text: &str) -> Result<()> {
    if let Some(parent_dir) = path.parent() {
        tokio::fs::create_dir_all(parent_dir)
            .await
            .map_err(|e| Error::io(parent_dir.display().to_string(), e))?;
    }
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    tokio::fs::write(&tmp, text)
        .await
        .map_err(|e| Error::io(tmp.display().to_string(), e))?;
    tokio::fs::rename(&tmp, path).await.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        Error::io(path.display().to_string(), e)
    })
}

pub(crate) fn current_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

pub(crate) fn current_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x64"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x86"
    }
}

fn emit(
    app: &tauri::AppHandle,
    version_id: &str,
    phase: InstallPhase,
    done: u32,
    total: u32,
    bytes: f64,
) {
    InstallProgress {
        version_id: version_id.to_string(),
        phase,
        files_done: done,
        files_total: total,
        bytes_done: bytes,
        current_step: None,
    }
    .emit(app)
    .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_os_returns_known_value() {
        let os = current_os();
        assert!(["windows", "macos", "linux"].contains(&os));
    }

    #[test]
    fn current_arch_returns_known_value() {
        let arch = current_arch();
        assert!(["x64", "aarch64", "x86"].contains(&arch));
    }

    #[test]
    fn install_progress_serializes_with_snake_case_phase() {
        let p = InstallProgress {
            version_id: "1.20.4".into(),
            phase: InstallPhase::Assets,
            files_done: 100,
            files_total: 600,
            bytes_done: 12345.0,
            current_step: None,
        };
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains(r#""phase":"assets""#), "got: {json}");
    }

    #[test]
    fn forge_install_phase_serializes_as_snake_case() {
        let p = InstallProgress {
            version_id: "forge-49.0.49-1.20.4".into(),
            phase: InstallPhase::ForgeInstall,
            files_done: 1,
            files_total: 5,
            bytes_done: 0.0,
            current_step: Some("Running BinaryPatcher".into()),
        };
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains(r#""phase":"forge_install""#), "got: {json}");
        assert!(
            json.contains(r#""current_step":"Running BinaryPatcher""#),
            "got: {json}"
        );
    }

    #[test]
    fn install_progress_default_current_step_is_none() {
        let p = InstallProgress {
            version_id: "1.20.4".into(),
            phase: InstallPhase::Assets,
            files_done: 0,
            files_total: 0,
            bytes_done: 0.0,
            current_step: None,
        };
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains(r#""current_step":null"#), "got: {json}");
    }

    #[test]
    fn max_inherits_depth_is_four() {
        // Smoke check that the cap is non-trivial. The actual cap is
        // exercised by an integration test (loaders_integration.rs).
        assert!(
            MAX_INHERITS_DEPTH >= 2,
            "must allow at least loader → vanilla"
        );
        assert!(MAX_INHERITS_DEPTH <= 10, "must not be unboundedly large");
    }

    fn synth_details() -> VersionDetails {
        // Minimal VersionDetails with asset_index = None and downloads = None.
        // Mirrors a Fabric/Quilt loader profile before merge_inherits runs.
        VersionDetails {
            id: "fabric-loader-0.15.7-1.20.4".into(),
            inherits_from: Some("1.20.4".into()),
            main_class: "net.fabricmc.loader.impl.launch.knot.KnotClient".into(),
            java_version: None,
            asset_index: None,
            assets: None,
            libraries: vec![],
            downloads: None,
            arguments: None,
            minecraft_arguments: None,
        }
    }

    #[test]
    fn require_asset_index_errors_when_missing() {
        let d = synth_details();
        assert!(
            require_asset_index(&d).is_err(),
            "expected Err when asset_index = None"
        );
    }

    #[test]
    fn require_client_downloads_errors_when_missing() {
        let d = synth_details();
        assert!(
            require_client_downloads(&d).is_err(),
            "expected Err when downloads = None"
        );
    }
}
