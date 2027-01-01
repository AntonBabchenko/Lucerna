use super::*;

// =========================================================================
// Modpack import (v0.5.0 sub-feature 4)
// =========================================================================

/// Read a `.mrpack` / `.zip` from disk and return a parsed summary
/// (resolved mod files, overrides count, loader, mc version). The UI
/// uses this for the picker dialog before the user commits to import.
/// For `.ftbpack.json` / `.atlpack.json` sidecar files the summary is
/// deserialised directly — no archive parsing needed.
#[tauri::command]
#[specta::specta]
pub async fn modpack_inspect(path: String) -> Result<ModpackSummary, crate::error::Error> {
    if is_staged_summary_sidecar(&path) {
        return read_staged_sidecar(&path).await;
    }
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| crate::error::Error::Io {
            path: path.clone(),
            details: e.to_string(),
        })?;
    modpack::import::inspect(&bytes, "https://api.curseforge.com").await
}

/// Run the full import: create an instance, download every selected
/// mod (subject to license / distribution allowance), then optionally
/// extract overrides into the instance's `.minecraft/`. Streams two
/// kinds of progress over typed channels:
/// - `on_progress`: coarse-grained `ModpackProgress` phases.
/// - `on_install_progress`: per-mod `ProgressTick` (download / verify
///   / copy bytes). The per-mod stream is keyed by phase only, not by
///   `project_id` — the UI correlates it with the `InstallingFile`
///   phase emitted on `on_progress`.
///
/// For `.ftbpack.json` / `.atlpack.json` sidecar files the summary is
/// deserialised directly and the archive path is skipped entirely (no bytes
/// to read, no overrides).
///
/// A `path` staged by `modpack_fetch_to_temp` is deleted when this returns,
/// whatever the outcome; a pack the user picked or dropped is never touched.
#[tauri::command]
#[specta::specta]
#[allow(clippy::too_many_arguments)]
pub async fn modpack_import(
    app: tauri::AppHandle,
    path: String,
    selected_shas: Vec<String>,
    apply_overrides: bool,
    // Optional provenance hints from the Browse sub-tab. When the user
    // imports straight off a `ModpackHit` the UI already has these and
    // can pass them through, letting the orchestrator skip a Modrinth
    // /v2/version round-trip. Drag-drop imports pass `null` and the
    // orchestrator auto-looks-up.
    hint_project_id: Option<String>,
    hint_source: Option<crate::mods::platform::ModSource>,
    hint_version_id: Option<String>,
    on_progress: Channel<ModpackProgress>,
    on_install_progress: Channel<crate::mods::install::ProgressTick>,
) -> Result<crate::mods::modpack::schema::ModpackImportOutcome, crate::error::Error> {
    // Bound first, so the staged archive goes however this returns, a refusal
    // included. Confined to staged files (`stage::ConsumeGuard`).
    let _staged = crate::mods::modpack::source::stage::ConsumeGuard::new(&app, &path);
    crate::data_root::reject_if_root_unusable(&app)?;
    let install_progress: crate::mods::install::ProgressFn =
        Box::new(move |phase, current, total| {
            let _ = on_install_progress.send(crate::mods::install::ProgressTick {
                phase,
                current: current as f64,
                total: total.map(|t| t as f64),
            });
        });

    // Sidecar path: the `.ftbpack.json` / `.atlpack.json` file holds a
    // pre-resolved `ModpackSummary` serialised by the source's
    // `stage_version_to_temp`.  No archive bytes exist, so overrides
    // extraction is skipped (`archive_bytes = None`).
    if is_staged_summary_sidecar(&path) {
        let summary = read_staged_sidecar(&path).await?;
        on_progress.send(ModpackProgress::Inspecting).ok();
        let outcome = modpack::import::install_resolved_pack(
            &app,
            summary,
            &selected_shas,
            apply_overrides,
            None, // no archive bytes, no overrides
            "https://api.curseforge.com",
            hint_project_id,
            hint_source,
            hint_version_id,
            &|p| {
                let _ = on_progress.send(p);
            },
            install_progress,
        )
        .await?;
        crate::commands::join_new_instance(
            &app,
            &outcome.instance.id,
            crate::settings_sync::creation::Origin::ModpackImport,
        );
        journal_pack_import(&app, &outcome.instance, outcome.details.clone());
        return Ok(outcome);
    }

    // Archive path (Modrinth `.mrpack` / CurseForge `.zip`).
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| crate::error::Error::Io {
            path: path.clone(),
            details: e.to_string(),
        })?;
    let outcome = modpack::import::import(
        &app,
        &bytes,
        &selected_shas,
        apply_overrides,
        "https://api.curseforge.com",
        hint_project_id,
        hint_source,
        hint_version_id,
        &|p| {
            let _ = on_progress.send(p);
        },
        install_progress,
    )
    .await?;
    crate::commands::join_new_instance(
        &app,
        &outcome.instance.id,
        crate::settings_sync::creation::Origin::ModpackImport,
    );
    journal_pack_import(&app, &outcome.instance, outcome.details.clone());
    Ok(outcome)
}

/// Open the freshly-created instance's journal with the import that made it.
/// Shared by the sidecar and archive paths so the two cannot record the pack
/// differently. Silent on a path failure — the import itself succeeded.
///
/// `mint_and_record` persists `details` under a fresh task id BEFORE the
/// journal write below (chained via `with_report_id`), so the row always
/// names a report that already exists on disk.
fn journal_pack_import(
    app: &tauri::AppHandle,
    imported: &crate::instances::schema::InstanceWithStatus,
    details: Vec<crate::tasks::TaskDetail>,
) {
    if let Ok(inst_root) = instance_root(app, &imported.id) {
        let task_id = crate::reports::mint_and_record(&inst_root, details);
        crate::journal::record(
            &inst_root,
            crate::journal::content_versioned(
                crate::journal::ContentAction::ModpackImported,
                imported
                    .mrpack_name
                    .clone()
                    .unwrap_or_else(|| imported.name.clone()),
                None,
                imported.mrpack_version.clone(),
            )
            .with_report_id(task_id),
        );
    }
}

/// Search a modpack catalogue. `source` selects Modrinth (anonymous)
/// or CurseForge (requires a stored API key — a missing key surfaces
/// as `ModsPlatformAuth`, which the UI maps to the key banner).
#[tauri::command]
#[specta::specta]
pub async fn modpack_search(
    source: crate::mods::platform::ModSource,
    query: String,
    page: u32,
    mc_version: Option<String>,
    loader: Option<crate::mods::platform::LoaderKind>,
    sort: ModpackSort,
    page_size: u32,
) -> Result<ModpackSearchPage, crate::error::Error> {
    modpack::source::modpack_source_for(source)
        .search(&query, page, mc_version.as_deref(), loader, sort, page_size)
        .await
}

/// What an inbound import link resolved to.
#[derive(Debug, Clone, Serialize, Type)]
pub struct ResolvedImportUrl {
    pub hit: ModpackHit,
    /// `None` when the link named no version, or named one that no longer
    /// exists — the UI then shows the full version list instead of failing the
    /// whole import over a stale link.
    pub version_id: Option<String>,
}

/// Resolve an inbound import link — a `lucerna://…` deeplink the OS handed us,
/// or a platform page URL the user pasted — to the pack it names.
///
/// **Read-only by design.** One metadata GET; no download, no install. The
/// returned hit is handed to the same detail modal and import picker the Browse
/// flow uses, so a link can only ever *open a confirmation*, never install
/// something behind the user's back (design spec §2).
#[tauri::command]
#[specta::specta]
pub async fn modpack_resolve_url(url: String) -> Result<ResolvedImportUrl, crate::error::Error> {
    let target = crate::deeplink::parse_import_url(&url)?;
    let source = modpack::source::modpack_source_for(target.source);
    let hit = source.resolve_project_hit(&target.project).await?;
    // A version reference that no longer resolves must not sink the import:
    // resolve what we can and let the UI show the version list. Matched against
    // the id first, then Modrinth's human version number (page URLs carry that,
    // not the id).
    let version_id = match &target.version {
        None => None,
        Some(want) => source
            .get_versions(&hit.project_id)
            .await
            .ok()
            .and_then(|versions| {
                versions
                    .iter()
                    .find(|v| &v.id == want || &v.version_number == want)
                    .map(|v| v.id.clone())
            }),
    };
    Ok(ResolvedImportUrl { hit, version_id })
}

/// Pull a modpack version's archive to a staged file under the OS temp
/// dir, and return the absolute path for the UI to hand to
/// `modpack_inspect` / `modpack_import`, or to `modpack_compute_update` /
/// `modpack_apply_update`. Modrinth versions resolve to a primary
/// `.mrpack`; CurseForge versions resolve a file's `downloadUrl` to a
/// `.zip`; FTB and ATLauncher versions stage their resolved summary
/// (`.ftbpack.json` / `.atlpack.json`).
///
/// The path is single-use: `modpack_import` and `modpack_apply_update`
/// delete the file when they return, whatever the outcome, so trying again
/// means staging again. A file no operation consumes (a dialog closed, a
/// preview that failed) is removed once it is a day old. The rules live in
/// `mods::modpack::source::stage`.
#[tauri::command]
#[specta::specta]
pub async fn modpack_fetch_to_temp(
    app: tauri::AppHandle,
    source: crate::mods::platform::ModSource,
    project_id: String,
    version_id: String,
) -> Result<String, crate::error::Error> {
    modpack::source::modpack_source_for(source)
        .stage_version_to_temp(&app, &project_id, &version_id)
        .await
}

/// Return the pack-origin snapshot + a live diff for a pack-imported
/// instance. Returns `None` for instances that were manually created
/// (no .mrpack/.zip ever ran through the import pipeline) and for
/// pre-bundle-2 imports that pre-date the `pack_origin` field. Single
/// IPC round-trip combines `get_pack_origin` + the modified-check so
/// the UI doesn't have to make two calls per card.
#[tauri::command]
#[specta::specta]
pub async fn modpack_status(
    app: tauri::AppHandle,
    instance_id: String,
) -> crate::error::Result<Option<ModpackStatus>> {
    let inst_root = instance_root(&app, &instance_id)?;
    let origin = match crate::mods::installed::get_pack_origin(&inst_root).await? {
        Some(o) => o,
        None => return Ok(None),
    };
    let installed = crate::mods::installed::list(&inst_root).await?;
    // Asset (non-mods/) origin files: an asset is "present" iff its file
    // exists at the declared path under the instance's .minecraft/.
    let mc_dir = inst_root.join(".minecraft");
    let mut asset_present: std::collections::HashSet<String> = Default::default();
    for f in &origin.files {
        if !crate::mods::modpack::import::is_tracked_mod(&f.install_path)
            && tokio::fs::try_exists(mc_dir.join(&f.install_path))
                .await
                .unwrap_or(false)
        {
            asset_present.insert(f.install_path.clone());
        }
    }
    let on_disk =
        crate::mods::manual_downloads::evidence::on_disk_shas(&inst_root, &origin, &installed)
            .await;
    let mut st =
        crate::mods::modpack::import::compute_status(origin, &installed, &asset_present, &on_disk);
    // `compute_status` is pure; reading the completer's manifest needs the
    // instance directory, so it happens here.
    st.pack_completion = crate::mods::pack_completion::read(&inst_root);
    Ok(Some(st))
}

/// Record that the user installed a substitute (from `substitute_source` /
/// `substitute_project_id`, typically Modrinth) for a blocked `missing_mods`
/// entry identified by `(entry_filename, entry_mod_name)`. Looks the installed
/// substitute's SHA-1 up in the registry, then upserts a `ResolvedMissing`
/// onto the instance's `PackOrigin` so `modpack_status` reports the entry as
/// `Substituted`. Idempotent. Errors `ModsNotFound` when the substitute jar is
/// not in the registry yet, or the instance has no pack origin.
///
/// Under the shared maintenance claim: the upsert reads `pack_origin` and
/// writes it back, so overlapping a pack update it would restore the OLD
/// origin over the one the update just wrote.
#[tauri::command]
#[specta::specta]
pub async fn modpack_resolve_missing_with(
    app: tauri::AppHandle,
    instance_id: String,
    entry_filename: String,
    entry_mod_name: String,
    substitute_source: ModSource,
    substitute_project_id: String,
) -> crate::error::Result<()> {
    let write = crate::instances::maintenance::claim_shared_write(&instance_id)?;
    let inst_root = instance_root(&app, &instance_id)?;
    let installed = crate::mods::installed::list(&inst_root).await?;
    let sha1 = installed
        .iter()
        .find(|m| {
            m.source == Some(substitute_source)
                && m.project_id.as_deref() == Some(substitute_project_id.as_str())
        })
        .map(|m| m.sha1.to_ascii_lowercase())
        .ok_or_else(|| crate::error::Error::ModsNotFound {
            platform: "substitute".into(),
        })?;

    // One locked edit, not get → set: two substitutes resolved back to back
    // would otherwise both read the same origin, and the second write would
    // erase the first one's overlay row.
    let recorded = crate::mods::installed::update_pack_origin(&inst_root, |origin| {
        // Upsert: one overlay row per (filename, mod_name).
        origin.resolved_missing.retain(|r| {
            !(r.filename.eq_ignore_ascii_case(&entry_filename) && r.mod_name == entry_mod_name)
        });
        origin
            .resolved_missing
            .push(crate::mods::installed::ResolvedMissing {
                filename: entry_filename,
                mod_name: entry_mod_name,
                sha1,
            });
    })
    .await?;
    if !recorded {
        return Err(crate::error::Error::ModsNotFound {
            platform: "pack_origin".into(),
        });
    }
    drop(write);
    Ok(())
}

/// Re-install a single file that was part of the original pack but is
/// no longer in the instance (= it shows up in `ModpackStatus.removed_files`).
/// Looks the file up by `sha1` in the frozen origin snapshot,
/// synthesises a `ModVersion` from the snapshot fields, and calls
/// `install_one`. Errors `ModsNotFound { source: "pack_origin" }` if
/// `sha1` is not in the origin (= caller has stale data, or the
/// instance has no origin at all). Under the shared maintenance claim.
#[tauri::command]
#[specta::specta]
pub async fn modpack_restore_file(
    app: tauri::AppHandle,
    instance_id: String,
    sha1: String,
) -> crate::error::Result<()> {
    // Taken before `pack_origin` is read: the file to restore is looked up in
    // it, and a pack update overlapping this would have replaced that origin.
    let write = crate::instances::maintenance::claim_shared_write(&instance_id)?;
    let inst_root = instance_root(&app, &instance_id)?;
    let dd = data_dir(&app)?;
    let origin = crate::mods::installed::get_pack_origin(&inst_root)
        .await?
        .ok_or_else(|| crate::error::Error::ModsNotFound {
            platform: "pack_origin".into(),
        })?;
    let file = origin
        .files
        .iter()
        .find(|f| f.sha1.eq_ignore_ascii_case(&sha1))
        .cloned()
        .ok_or_else(|| crate::error::Error::ModsNotFound {
            platform: "pack_origin".into(),
        })?;
    // Bundled-from-overrides entries carry no URL — the bytes lived
    // inside the .mrpack archive and we don't keep that archive after
    // import. Tell the UI to gray out / disable the Restore button via
    // a typed error instead of trying to install_one a no-URL file.
    if file.url.is_empty() {
        return Err(crate::error::Error::ModpackBundledNoUrl {
            mod_name: file.name.clone(),
        });
    }
    // Re-use the same per-mod progress wiring as `mods_install_with_deps`
    // so the UI surfaces the same Downloading/Verifying/Copying states.
    // This restores exactly one file, so the "N of M" counter is a
    // constant 1 of 1 — no shared `ProgressCount` needed, unlike the
    // multi-item install/update paths.
    let app_for_progress = app.clone();
    let instance_id_for_progress = instance_id.clone();
    let project_id_for_progress = file.project_id.clone();
    let prog: crate::mods::install::ProgressFn = Box::new(move |phase, done, total| {
        let payload = match phase {
            crate::mods::install::ModInstallPhase::Downloading => ModInstallProgress::Downloading {
                instance_id: instance_id_for_progress.clone(),
                project_id: project_id_for_progress.clone(),
                bytes_done: done as f64,
                bytes_total: total.map(|t| t as f64),
                current: 1,
                total: 1,
            },
            crate::mods::install::ModInstallPhase::Verifying => ModInstallProgress::Verifying {
                instance_id: instance_id_for_progress.clone(),
                project_id: project_id_for_progress.clone(),
                bytes_done: done as f64,
                current: 1,
                total: 1,
            },
            crate::mods::install::ModInstallPhase::Copying => ModInstallProgress::Copying {
                instance_id: instance_id_for_progress.clone(),
                project_id: project_id_for_progress.clone(),
                current: 1,
                total: 1,
            },
        };
        let _ = payload.emit(&app_for_progress);
    });

    if file.install_path.starts_with("mods/") {
        let (mc_version, loader) = read_active_mc_and_loader(&app, &instance_id)?;
        let mv = crate::mods::modpack::import::pack_origin_file_to_mod_version(
            &file,
            &mc_version,
            loader,
        );
        crate::mods::install::install_one(&dd, &inst_root, mv, None, &prog).await?;
    } else {
        crate::mods::install::install_asset(
            &dd,
            &inst_root,
            &file.url,
            &file.sha1,
            file.size,
            &file.install_path,
            &prog,
        )
        .await?;
    }
    // Restoring a pack file is an install from the user's point of view; the
    // action reflects WHAT was restored so the history reads consistently with
    // the rest of the mod/asset rows.
    let restored_action = if file.install_path.starts_with("mods/") {
        crate::journal::ContentAction::ModInstalled
    } else {
        crate::journal::ContentAction::AssetInstalled
    };
    crate::journal::record(
        &inst_root,
        crate::journal::content(restored_action, file.name.clone()),
    );
    drop(write);
    let _ = ModInstalled {
        instance_id: instance_id.clone(),
        sha1: file.sha1.clone(),
        filename: file.filename.clone(),
        name: file.name.clone(),
    }
    .emit(&app);
    Ok(())
}

/// List the published versions of a modpack project. Modrinth versions
/// come from `/v2/project/{id}/version`; CurseForge versions are the
/// project's files (`/v1/mods/{id}/files`).
#[tauri::command]
#[specta::specta]
pub async fn modpack_get_versions(
    source: crate::mods::platform::ModSource,
    project_id: String,
) -> crate::error::Result<Vec<crate::mods::modpack::schema::ModpackVersionEntry>> {
    modpack::source::modpack_source_for(source)
        .get_versions(&project_id)
        .await
}

/// Fetch a modpack project's description + gallery for the detail modal's
/// Overview tab. Modrinth: `/v2/project/{id}`. CurseForge: `/v1/mods/{id}`
/// + the description endpoint.
#[tauri::command]
#[specta::specta]
pub async fn modpack_project(
    source: crate::mods::platform::ModSource,
    project_id: String,
) -> crate::error::Result<crate::mods::modpack::schema::ModpackProject> {
    modpack::source::modpack_source_for(source)
        .get_project(&project_id)
        .await
}

/// Capability descriptor for a modpack source — read by the UI to drive
/// source-specific affordances (hide the API-key prompt, grey out server
/// filters, hide export) without hardcoding per-source branches.
#[tauri::command]
#[specta::specta]
pub async fn modpack_source_caps(
    source: crate::mods::platform::ModSource,
) -> Result<crate::mods::modpack::source::SourceCaps, crate::error::Error> {
    Ok(modpack::source::modpack_source_for(source).caps())
}

/// Resolve the update status of one pack instance for all sources. Pure
/// preconditions live in `update_status::precheck`; the network list comes
/// from the per-source `get_versions`; a transient error becomes
/// `CheckFailed` so a single offline pack never poisons a batch sweep.
pub(crate) async fn compute_modpack_update_status(
    app: &tauri::AppHandle,
    instance_id: &str,
) -> crate::error::Result<crate::mods::modpack::update_status::ModpackUpdateStatus> {
    use crate::mods::modpack::update_status::{precheck, status_from_versions};

    let inst = crate::instances::read_instance(app, instance_id)?;
    let cf_key_present = crate::mods::curseforge::keyring::resolve().is_some();
    let (source, project_id, version_id) = match precheck(
        inst.mrpack_source,
        inst.mrpack_project_id.as_deref(),
        inst.mrpack_version_id.as_deref(),
        cf_key_present,
    ) {
        Ok(provenance) => provenance,
        // precheck's Err is Box<ModpackUpdateStatus>; deref to return the status.
        Err(status) => return Ok(*status),
    };

    match modpack::source::modpack_source_for(source)
        .get_versions(&project_id)
        .await
    {
        Ok(versions) => Ok(status_from_versions(versions, &version_id)),
        Err(e) => Ok(
            crate::mods::modpack::update_status::ModpackUpdateStatus::CheckFailed {
                message: e.to_string(),
            },
        ),
    }
}

/// Per-instance modpack update check across all four sources. Returns an
/// explicit status that distinguishes "up to date" from "not checkable"
/// (the former Modrinth-only `modpack_check_update` has been removed).
#[tauri::command]
#[specta::specta]
pub async fn modpack_update_status(
    app: tauri::AppHandle,
    instance_id: String,
) -> crate::error::Result<crate::mods::modpack::update_status::ModpackUpdateStatus> {
    compute_modpack_update_status(&app, &instance_id).await
}

/// Batch update-check for many pack instances at once. Bounds concurrency so
/// a large library doesn't fan out dozens of simultaneous requests (per-IP
/// rate-limit safety). A per-instance failure is captured as `CheckFailed`
/// in that entry's status — it never aborts the whole sweep.
#[tauri::command]
#[specta::specta]
pub async fn modpacks_check_updates(
    app: tauri::AppHandle,
    instance_ids: Vec<String>,
) -> crate::error::Result<Vec<crate::mods::modpack::update_status::ModpackInstanceUpdate>> {
    use crate::mods::modpack::update_status::{ModpackInstanceUpdate, ModpackUpdateStatus};
    use futures_util::stream::{self, StreamExt};

    const CHECK_UPDATES_CONCURRENCY: usize = 6;

    let out: Vec<ModpackInstanceUpdate> = stream::iter(instance_ids)
        .map(|instance_id| {
            let app = app.clone();
            async move {
                let status = compute_modpack_update_status(&app, &instance_id)
                    .await
                    .unwrap_or_else(|e| ModpackUpdateStatus::CheckFailed {
                        message: e.to_string(),
                    });
                ModpackInstanceUpdate {
                    instance_id,
                    status,
                }
            }
        })
        .buffer_unordered(CHECK_UPDATES_CONCURRENCY)
        .collect()
        .await;
    Ok(out)
}

/// Diff a downloaded new-version `.mrpack` (already fetched to
/// `mrpack_path` via `modpack_fetch_to_temp`) against the instance's
/// current `pack_origin`. Returns the diff for the confirm dialog. The file
/// is only read here: the `modpack_apply_update` that follows consumes it.
#[tauri::command]
#[specta::specta]
pub async fn modpack_compute_update(
    app: tauri::AppHandle,
    instance_id: String,
    mrpack_path: String,
) -> crate::error::Result<crate::mods::modpack::schema::ModpackUpdateDiff> {
    let inst = crate::instances::read_instance(&app, &instance_id)?;
    let inst_root = instance_root(&app, &instance_id)?;
    let origin = crate::mods::installed::get_pack_origin(&inst_root)
        .await?
        .ok_or_else(|| crate::error::Error::ModsNotFound {
            platform: "pack_origin".into(),
        })?;
    let bytes = tokio::fs::read(&mrpack_path)
        .await
        .map_err(|e| crate::error::Error::Io {
            path: mrpack_path.clone(),
            details: e.to_string(),
        })?;
    let summary =
        crate::mods::modpack::import::inspect(&bytes, "https://api.curseforge.com").await?;
    let supplied = crate::mods::manual_downloads::supplied_old_for(&inst_root).await;
    Ok(crate::mods::modpack::import::compute_update_diff(
        &summary,
        &origin,
        &supplied,
        &inst.mc_version,
        inst.loader,
        &inst.loader_version,
    ))
}

/// The per-file progress of a pack update, sent over its channel.
pub(super) fn install_progress_to(
    channel: &Channel<crate::mods::install::ProgressTick>,
) -> crate::mods::install::ProgressFn {
    let ch = channel.clone();
    Box::new(move |phase, current, total| {
        let _ = ch.send(crate::mods::install::ProgressTick {
            phase,
            current: current as f64,
            total: total.map(|t| t as f64),
        });
    })
}

/// Download every file of a pack update into the shared cache. The instance is
/// not touched, so a failure here changes nothing.
pub(super) async fn download_all(
    dd: &std::path::Path,
    to_fetch: &[&crate::mods::modpack::schema::ModpackFile],
    on_progress: &Channel<ModpackProgress>,
    install_progress: &crate::mods::install::ProgressFn,
) -> crate::error::Result<()> {
    // Concurrent pre-warm (same 8-way fan-out as fresh import). A major pack
    // bump changes hundreds of files; fetching them one-by-one was the single
    // largest wall-clock cost of an update. The serial loop below stays the
    // source of truth for per-file success/failure — it just hits warm cache.
    crate::mods::modpack::import::prewarm_cache(dd, to_fetch, install_progress).await;
    let total = to_fetch.len() as u32;
    for (idx, f) in to_fetch.iter().enumerate() {
        let _ = on_progress.send(ModpackProgress::InstallingFile {
            current: idx as u32 + 1,
            total,
            file_name: f.name.clone(),
        });
        crate::mods::install::fetch_to_cache(
            dd,
            &f.url,
            &f.sha1.to_ascii_lowercase(),
            f.size,
            "modpacks",
            install_progress,
        )
        .await?;
    }
    Ok(())
}

/// Back up every world of the instance, as a pack update offers to.
pub(super) async fn back_up_all_worlds(
    app: &tauri::AppHandle,
    instance_id: &str,
    on_progress: &Channel<ModpackProgress>,
) -> crate::error::Result<()> {
    // The domain function, not the `backup_world` command: that one opens
    // with `write_allowed`, which refuses under this command's own claim.
    // `list_world_names` is the list the confirm dialog counted, so what is
    // backed up is what the user was told about.
    let worlds = crate::worlds::list_world_names(app, instance_id)?;
    let total = worlds.len() as u32;
    for (idx, world) in worlds.iter().enumerate() {
        let _ = on_progress.send(ModpackProgress::BackingUpWorld {
            current: idx as u32 + 1,
            total,
            world_name: world.folder_name.clone(),
        });
        crate::worlds::backup::backup_world(app, instance_id, &world.folder_name).await?;
    }
    Ok(())
}

/// Apply a modpack update in place. Phase 1 downloads every new/changed
/// file into the shared cache (the instance is NOT touched — a failure
/// here aborts cleanly). With `backup_worlds`, every world is then zipped
/// into the instance's backups (a failed backup stops the update before
/// anything changed). Phase 2 (`mods::modpack::apply`) is all or nothing:
/// it sets the old files aside, installs the new ones from the warm cache
/// and rewrites `pack_origin` + the instance's version metadata — or, when
/// any step fails, undoes every step and returns `ModpackUpdateRolledBack`.
/// `overrides/`-bundled content is not touched.
///
/// The whole command runs under the instance's maintenance claim
/// (`instances::maintenance::claim_write`), refused with `InstanceBusy` while
/// the game runs or starts, while another long operation — a world
/// migration, a mod migration, a clone, another update — holds the instance,
/// or while a single mod, asset or pack-file writer is still in flight.
///
/// `mrpack_path`, staged by `modpack_fetch_to_temp`, is deleted when this
/// returns, whatever the outcome, so applying again means staging again.
#[tauri::command]
#[specta::specta]
pub async fn modpack_apply_update(
    app: tauri::AppHandle,
    instance_id: String,
    mrpack_path: String,
    new_version_id: String,
    backup_worlds: bool,
    on_progress: Channel<ModpackProgress>,
    on_install_progress: Channel<crate::mods::install::ProgressTick>,
) -> crate::error::Result<crate::mods::modpack::schema::ModpackUpdateOutcome> {
    // Bound first, so the staged archive goes however this returns, a refusal
    // included. Its drop is synchronous, so nothing is awaited after
    // `drop(claim)` below.
    let _staged = crate::mods::modpack::source::stage::ConsumeGuard::new(&app, &mrpack_path);
    // First, before anything is read. The diff, the carry-disabled snapshot
    // and the instance's Minecraft/loader below all describe the tree phase 2
    // rewrites; taken after them — or after phase 1's downloads, to keep Play
    // available meanwhile — the claim would protect a write computed from a
    // state a concurrent writer may already have changed. While it is held,
    // everything that consults the maintenance gate refuses this instance —
    // Play, world and datapack writers, a Minecraft-version change, a world
    // migration, a mod migration apply, a clone, and every single mod, asset or
    // pack-file writer (the shared claim). Every early `?` below releases it
    // through `Drop`.
    let claim = crate::instances::maintenance::claim_write(&instance_id)?;
    let inst = crate::instances::read_instance(&app, &instance_id)?;
    let inst_root = instance_root(&app, &instance_id)?;
    let dd = data_dir(&app)?;
    let origin = crate::mods::installed::get_pack_origin(&inst_root)
        .await?
        .ok_or_else(|| crate::error::Error::ModsNotFound {
            platform: "pack_origin".into(),
        })?;
    // What the journal row for the version bump names as its starting point,
    // captured up front: phase 2 rewrites the pack record on disk.
    let previous_pack_name = origin.project_name.clone();
    let previous_version = origin.version.clone();
    let bytes = tokio::fs::read(&mrpack_path)
        .await
        .map_err(|e| crate::error::Error::Io {
            path: mrpack_path.clone(),
            details: e.to_string(),
        })?;
    let summary =
        crate::mods::modpack::import::inspect(&bytes, "https://api.curseforge.com").await?;
    let supplied = crate::mods::manual_downloads::supplied_old_for(&inst_root).await;
    let diff = crate::mods::modpack::import::compute_update_diff(
        &summary,
        &origin,
        &supplied,
        &inst.mc_version,
        inst.loader,
        &inst.loader_version,
    );
    // Snapshot BEFORE any file is touched: which updated mods the user had
    // disabled, so the fresh versions can be re-disabled after install.
    let installed_before = crate::mods::installed::list(&inst_root).await?;
    let carry_disabled =
        crate::mods::modpack::import::carry_disabled_shas(&installed_before, &diff);

    let install_progress = install_progress_to(&on_install_progress);

    // ---- Phase 1: download every new/changed file into the cache. ----
    let to_fetch: Vec<&crate::mods::modpack::schema::ModpackFile> = diff
        .added
        .iter()
        .chain(diff.updated.iter().map(|e| &e.new))
        .collect();
    download_all(&dd, &to_fetch, &on_progress, &install_progress).await?;

    // ---- Worlds, before anything changes. ----
    if backup_worlds {
        back_up_all_worlds(&app, &instance_id, &on_progress).await?;
    }

    // ---- Phase 2: all or nothing (cache is warm). On `Err` every step was
    // undone and nothing was written; the views that read the instance
    // mid-swap are told to read it again. ----
    // Said once, so the last download or backup line does not stand for it.
    let _ = on_progress.send(ModpackProgress::ApplyingChanges);
    let applied = match crate::mods::modpack::apply::apply_update_txn(
        crate::mods::modpack::apply::PackApply {
            data_dir: &dd,
            inst_root: &inst_root,
            diff: &diff,
            summary: &summary,
            old_origin: &origin,
            carry_disabled: &carry_disabled,
            new_version_id: &new_version_id,
        },
        &install_progress,
    )
    .await
    {
        Ok(applied) => applied,
        Err(e) => {
            let _ = crate::commands::ModsReconciled {
                instance_id: instance_id.clone(),
            }
            .emit(&app);
            return Err(e);
        }
    };
    let crate::mods::modpack::apply::AppliedUpdate {
        details,
        inert_loader_jars,
    } = applied;
    let updated_inst = crate::instances::read_with_status(&app, &instance_id)?;
    // One row for the whole version bump, with the file churn as detail —
    // the per-mod installs above are the mechanism, not the user's action.
    // `mint_and_record` persists `details` (phase 2's per-file rows) under a
    // fresh id BEFORE the journal write below, so the row always names a
    // report that already exists on disk.
    let task_id = crate::reports::mint_and_record(&inst_root, details.clone());
    crate::journal::record(
        &inst_root,
        crate::journal::JournalEvent::Content {
            action: crate::journal::ContentAction::ModpackUpdated,
            subject: previous_pack_name,
            from_version: Some(previous_version),
            to_version: Some(summary.version.clone()),
            affected: Some((diff.added.len() + diff.updated.len() + diff.removed.len()) as f64),
            report_id: Some(task_id),
        },
    );
    // The journal row was the last write; the instance is whole again.
    drop(claim);
    // Phase marker only — the result rides the return value below.
    let _ = on_progress.send(ModpackProgress::Done);
    Ok(crate::mods::modpack::schema::ModpackUpdateOutcome {
        instance: updated_inst,
        inert_loader_jars,
        details,
        manual_downloads: diff.manual_downloads,
    })
}

/// Re-fetch the instance's current modpack version and re-extract its
/// `overrides/` — recovers bundled mods/files that a per-file Restore
/// cannot. Modrinth pack instances only.
///
/// Runs under the instance's EXCLUSIVE maintenance claim
/// (`instances::maintenance::claim_write`), like `modpack_apply_update`: it is
/// a pack-level rewrite, not a per-item write, so it is refused with
/// `InstanceBusy` while the game runs or starts, while another long operation
/// holds the instance, or while a single mod or asset writer is in flight.
#[tauri::command]
#[specta::specta]
pub async fn modpack_reimport_overrides(
    app: tauri::AppHandle,
    instance_id: String,
    on_progress: Channel<ModpackProgress>,
) -> crate::error::Result<()> {
    // Exclusive, and refusing a running game — unlike the per-item writers.
    // `overrides/` carries `config/` and `options.txt`-class files the game
    // rewrites on exit (a reimport under a live game is silently undone when
    // it closes) and jars a live JVM may hold open; and the extraction
    // overwrites across the whole tree, which a pack update, a mod migration
    // or a clone must not interleave with. Taken before the instance's pack
    // identity is read, since that decides which archive is re-extracted.
    let claim = crate::instances::maintenance::claim_write(&instance_id)?;
    let inst = crate::instances::read_instance(&app, &instance_id)?;
    let inst_root = instance_root(&app, &instance_id)?;
    let (project_id, version_id) = match (
        inst.mrpack_source,
        inst.mrpack_project_id.as_deref(),
        inst.mrpack_version_id.as_deref(),
    ) {
        (Some(crate::mods::platform::ModSource::Modrinth), Some(pid), Some(vid)) => {
            (pid.to_string(), vid.to_string())
        }
        _ => {
            return Err(crate::error::Error::ModsNotFound {
                platform: "modrinth".into(),
            })
        }
    };

    // Consumed right here, so fetched into memory rather than staged: a copy
    // on disk would only be one more file to clean up.
    let bytes =
        crate::mods::modpack::source::modrinth::fetch_version_archive(&project_id, &version_id)
            .await?;
    // Worlds the player already has are never written. Taken before the
    // extraction — this command writes nothing else first.
    let protected = crate::mods::modpack::overrides::ProtectedWorlds::snapshot(&bytes, &inst_root)?;
    // Nor the files this instance shares with others (settings sync): the
    // pack's copy would spread to every instance sharing them. The claim keeps
    // a join or stop from changing that set under the extraction.
    let synced = crate::mods::modpack::overrides::SyncedFiles::new(
        crate::settings_sync::synced_files(&inst_root)?,
    );
    let outcome = crate::mods::modpack::overrides::extract(
        &bytes,
        &inst_root,
        &protected,
        &synced,
        |c, t| {
            let _ = on_progress.send(ModpackProgress::ExtractingOverrides {
                current: c,
                total: t,
            });
        },
    )
    .await?;
    // Persist, don't just announce. The drawer's "Bundled files skipped" and
    // "Files that won't load" sections read `pack_origin`, not this event — so
    // reporting the fresh lists only here left the persisted ones stale after a
    // reimport. That staleness used to be cleared by accident on the next
    // version apply (which wiped the notes); now that an apply correctly carries
    // them forward, a stale note would survive indefinitely.
    //
    // Re-extracting `overrides/` can drop bundled jars into `mods/`, so the
    // inert-loader classification is redone here too rather than left alone.
    let inert_loader_jars = crate::mods::modpack::import::classify_inert_loader_jars(
        &crate::mods::installed::mods_dir(&inst_root),
        inst.loader,
        &inst.mc_version,
    );
    // One locked edit rather than get → set, the spelling every partial origin
    // edit uses. `false` — no pack origin — has nothing to refresh, exactly as
    // before.
    let skipped = outcome.skipped.clone();
    crate::mods::installed::update_pack_origin(&inst_root, move |origin| {
        origin.skipped_overrides = skipped;
        origin.inert_loader_jars = inert_loader_jars;
    })
    .await?;
    // `pack_origin` was the last write.
    drop(claim);

    // Phase marker only. This path's caller (`ImportedDetailDrawer`'s
    // `reimportPackFiles`) discards the result and re-reads the instance, and
    // the drawer's "skipped"/"won't load" sections read `pack_origin` — which
    // was just refreshed above — so there is nothing for a payload to carry.
    let _ = on_progress.send(ModpackProgress::Done);
    Ok(())
}

// Modpack export (v0.6.0):

/// Return a preview of what will be included in a modpack export for the
/// given instance: enabled mods (with their resolution metadata), which
/// optional content directories exist, and the cumulative saves size for
/// the privacy/size warning in the export dialog.
#[tauri::command]
#[specta::specta]
pub async fn export_preview(
    app: tauri::AppHandle,
    instance_id: String,
) -> Result<crate::mods::modpack::export::ExportPreview, crate::error::Error> {
    use crate::mods::modpack::export::{ExportModInfo, ExportPreview};
    let root = instance_root(&app, &instance_id)?;
    let mc = root.join(".minecraft");

    let mods = crate::mods::installed::list(&root).await?;
    let mod_infos: Vec<ExportModInfo> = mods
        .iter()
        .filter(|m| m.enabled)
        .map(|m| ExportModInfo {
            sha1: m.sha1.clone(),
            name: m.name.clone(),
            filename: m.filename.clone(),
            source: m.source,
            has_ids: m.project_id.is_some() && m.version_id.is_some(),
        })
        .collect();

    // The scanner the import and clone dialogs use: a linked category is
    // marked, and a broken or unreadable one is shown rather than missing.
    let content =
        tokio::task::spawn_blocking(move || crate::instances::import::model::scan_content(&mc))
            .await
            .map_err(|e| crate::error::Error::io("<export_preview scan>", e))?;

    Ok(ExportPreview {
        mods: mod_infos,
        content,
    })
}

/// Run a full modpack export for `instance_id`, writing a `.mrpack` or
/// CurseForge `.zip` to `dest_path`. Progress events (Resolving, Bundling,
/// Writing, Done) are delivered over `on_progress`. Returns `Ok(())` on
/// success; the `Done` event carries the resolved output path.
///
/// `dest_path` must be an absolute path outside the Lucerna program
/// directory, data root, and OS-default app-data dir, and must be named
/// `.mrpack` (Modrinth) or `.zip` (CurseForge) to match the chosen format:
/// the archive write truncates whatever is already at that path.
#[tauri::command]
#[specta::specta]
pub async fn export_modpack(
    app: tauri::AppHandle,
    instance_id: String,
    options: crate::mods::modpack::export::ExportOptions,
    dest_path: String,
    on_progress: tauri::ipc::Channel<crate::mods::modpack::export::ModpackExportProgress>,
) -> Result<(), crate::error::Error> {
    // The archive this command writes is decided entirely by `options.format`
    // — Modrinth produces a `.mrpack`, CurseForge a plain `.zip`. Matched
    // exhaustively so a new format is a compile error here rather than a
    // silently unconstrained destination; the two API-only sources have no
    // local archive at all and `run_export` refuses them a few lines later.
    let allowed_ext: &[&str] = match options.format {
        crate::mods::modpack::schema::ModpackFormat::Modrinth => &["mrpack"],
        crate::mods::modpack::schema::ModpackFormat::Curseforge
        | crate::mods::modpack::schema::ModpackFormat::Ftb
        | crate::mods::modpack::schema::ModpackFormat::Atlauncher => &["zip"],
    };
    crate::pathsafe::validate_export_dest(
        &app,
        std::path::Path::new(&dest_path),
        None,
        allowed_ext,
    )?;
    let root = instance_root(&app, &instance_id)?;
    let inst = crate::instances::read_instance(&app, &instance_id)?;
    let mods = crate::mods::installed::list(&root).await?;
    let enabled: Vec<crate::mods::platform::InstalledMod> =
        mods.into_iter().filter(|m| m.enabled).collect();

    let sink = move |p: crate::mods::modpack::export::ModpackExportProgress| {
        let _ = on_progress.send(p);
    };

    crate::mods::modpack::export::run_export(
        &root,
        &inst.mc_version,
        inst.loader,
        inst.loader_version.as_deref(),
        &enabled,
        &options,
        std::path::Path::new(&dest_path),
        &sink,
    )
    .await
}
