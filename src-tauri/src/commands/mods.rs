use super::*;

// =========================================================================
// TTL-cached versions helper (used by background sweeps only)
// =========================================================================

/// `versions(...)` through the shared TTL cache, with concurrent callers of one
/// key joined onto one fetch (`version_cache::get_or_fetch`). Used by the
/// sweeps — the compat probe's and the update check's per-project residue,
/// dependency naming — so repeat scans don't re-hit the network. NOT used by
/// the per-install resolution (installs want a fresh canonical version).
async fn cached_versions(
    source: ModSource,
    project_id: &str,
    mc: &str,
    loader: LoaderKind,
) -> crate::error::Result<Vec<ModVersion>> {
    crate::mods::version_cache::get_or_fetch(source, project_id, mc, loader, || async {
        platform_for(source)
            .versions(project_id, Some(mc), Some(loader))
            .await
    })
    .await
}

// =========================================================================
// Mod browser commands (v0.5.0 sub-feature 3)
// =========================================================================

#[tauri::command]
#[specta::specta]
pub async fn mods_search(query: ModSearchQuery) -> crate::error::Result<ModSearchPage> {
    crate::network::throttle::with_interactive(async move {
        platform_for(query.source).search(&query).await
    })
    .await
}

/// Pure (no network): given version-number strings and a required range +
/// family, return the indices that satisfy it (input order preserved, so the
/// first index is the newest satisfying version). The frontend already fetched
/// the versions via `mods_versions`; this avoids a second round-trip and powers
/// both smart-Update and the picker's satisfies badges.
#[tauri::command]
#[specta::specta]
pub fn mods_filter_satisfying(
    versions: Vec<String>,
    needed: String,
    family: crate::mods::version_range::RangeFamily,
) -> Vec<u32> {
    let refs: Vec<&str> = versions.iter().map(String::as_str).collect();
    crate::mods::version_range::satisfying_indices(&refs, &needed, family)
        .into_iter()
        // safe: a Vec<String> of version strings cannot approach 2^32 entries.
        .map(|i| i as u32)
        .collect()
}

#[tauri::command]
#[specta::specta]
pub async fn mods_project(
    source: ModSource,
    project_id: String,
) -> crate::error::Result<ModProject> {
    crate::mods::project_cache::get_or_fetch(source, &project_id, || async {
        platform_for(source).project(&project_id).await
    })
    .await
}

/// The configured mod-metadata cache TTL (days). Read from `app.json`; defaults
/// to 7 when unset. `0` = never expire.
fn mod_metadata_ttl_days(app: &tauri::AppHandle) -> crate::error::Result<u32> {
    let path = crate::paths::app_file(app).map_err(|e| crate::error::Error::io("<app_file>", e))?;
    Ok(crate::instances::store::read_app_json(&path)?
        .general
        .mod_metadata_ttl_days)
}

/// Offline display-name repair for one instance's registry.
///
/// Shared by the two commands that surface `InstalledMod.name`, and it must run
/// for BOTH. Wiring it only into the installed-list command would leave the
/// compatibility panel printing the old version string until the Installed tab
/// had been opened at least once — which is exactly the first paint this whole
/// change exists to fix.
///
/// Cache-only by construction: `get_many_cached` takes no fetcher, so this
/// cannot add a network round to a path that includes the launch gate.
async fn backfill_display_names(
    app: &tauri::AppHandle,
    inst_root: &std::path::Path,
) -> crate::error::Result<()> {
    let path = crate::paths::mods_cache_file(app)
        .map_err(|e| crate::error::Error::io("<mods_cache_file>", e))?;
    crate::mods::installed::backfill_display_names(inst_root, |wanted| async move {
        cached_project_titles(&path, wanted)
    })
    .await
}

/// The project titles the summary cache at `path` already holds for `wanted`,
/// keyed by `(source, project_id)`; an id it does not hold is absent. The
/// resolver of both display-name backfills — mods' and packs' — and offline by
/// construction: `get_many_cached` takes no fetcher.
pub(super) fn cached_project_titles(
    path: &std::path::Path,
    wanted: Vec<(ModSource, String)>,
) -> std::collections::HashMap<(ModSource, String), String> {
    let mut by_source: std::collections::HashMap<ModSource, Vec<String>> =
        std::collections::HashMap::new();
    for (source, pid) in wanted {
        by_source.entry(source).or_default().push(pid);
    }
    let mut out = std::collections::HashMap::new();
    for (source, ids) in by_source {
        for s in crate::mods::summary_cache::get_many_cached(path, source, &ids) {
            out.insert((source, s.project_id.clone()), s.name);
        }
    }
    out
}

/// Project titles for a set of versions, keyed by `(source, project_id)`.
///
/// Used at install time so the registry records the mod's — or the pack's —
/// name rather than `ModVersion.name` (the platform VERSION title). Goes
/// through the shared summary cache, so a warm cache costs nothing and a cold
/// one costs the same batched request the Installed list would make moments
/// later. Never fails: an unresolved id is absent from the map and its row
/// falls back to today's behaviour until a display-name backfill
/// (`installed::` or `assets::backfill_display_names`) repairs it.
pub(super) async fn project_titles_for(
    app: &tauri::AppHandle,
    versions: &[crate::mods::platform::ModVersion],
) -> std::collections::HashMap<(ModSource, String), String> {
    let mut out = std::collections::HashMap::new();
    let Ok(path) = crate::paths::mods_cache_file(app) else {
        return out;
    };
    let Ok(ttl) = mod_metadata_ttl_days(app) else {
        return out;
    };
    let mut by_source: std::collections::HashMap<ModSource, Vec<String>> =
        std::collections::HashMap::new();
    for v in versions {
        let ids = by_source.entry(v.source).or_default();
        if !ids.contains(&v.project_id) {
            ids.push(v.project_id.clone());
        }
    }
    for (source, ids) in by_source {
        let platform = platform_for(source);
        let summaries = crate::mods::summary_cache::get_many(
            &path,
            source,
            &ids,
            ttl,
            false,
            false,
            move |want: Vec<String>| async move {
                let refs: Vec<&str> = want.iter().map(String::as_str).collect();
                platform.summaries(&refs).await
            },
        )
        .await;
        for s in summaries {
            out.insert((source, s.project_id.clone()), s.name);
        }
    }
    out
}

/// The name an install summary gives `v`: its project title where `titles`
/// ([`project_titles_for`], plus any title the caller already resolved) knows
/// it, else the platform's VERSION title as the last resort.
pub(super) fn summary_name(
    v: &ModVersion,
    titles: &std::collections::HashMap<(ModSource, String), String>,
) -> String {
    titles
        .get(&(v.source, v.project_id.clone()))
        .cloned()
        .unwrap_or_else(|| v.name.clone())
}

/// Batch-fetch project summaries (name / slug / icon) for the installed list.
/// Serves fresh entries from the shared disk cache and batch-fetches the
/// missing/stale set in one request via `ModPlatform::summaries`, collapsing
/// the old per-mod `mods_project` fan-out (a 429 source on large instances)
/// into a handful of requests. Unknown ids are simply omitted — the caller
/// degrades that row.
#[tauri::command]
#[specta::specta]
pub async fn mods_projects(
    app: tauri::AppHandle,
    source: ModSource,
    project_ids: Vec<String>,
) -> crate::error::Result<Vec<ModSummary>> {
    let ttl = mod_metadata_ttl_days(&app)?;
    let path = crate::paths::mods_cache_file(&app)
        .map_err(|e| crate::error::Error::io("<mods_cache_file>", e))?;
    let platform = platform_for(source);
    let out = crate::mods::summary_cache::get_many(
        &path,
        source,
        &project_ids,
        ttl,
        // Display metadata only — a pre-migration entry without `loaders` is
        // perfectly serviceable here, so never re-fetch on its account.
        false,
        // The Installed tab's library chips read `library`: a pre-field entry is
        // re-fetched once (one batch per source), never on every open.
        true,
        move |ids: Vec<String>| async move {
            let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
            platform.summaries(&refs).await
        },
    )
    .await;
    Ok(out)
}

#[tauri::command]
#[specta::specta]
pub async fn mods_versions(
    source: ModSource,
    project_id: String,
    mc_version: Option<String>,
    loader: Option<LoaderKind>,
) -> crate::error::Result<Vec<ModVersion>> {
    platform_for(source)
        .versions(&project_id, mc_version.as_deref(), loader)
        .await
}

/// Cumulative changelog for an update: every version in `(base_version_id,
/// target_version_id]` of `project_id`, newest→oldest, each `body_html`
/// sanitized. Lazy — only called when the user opens the changelog. Unsupported
/// sources (FTB/ATLauncher) short-circuit to `ChangelogUnsupported`; the FE
/// gates the button so that is only a backstop.
#[tauri::command]
#[specta::specta]
pub async fn mods_changelog(
    source: ModSource,
    project_id: String,
    target_version_id: String,
    base_version_id: Option<String>,
) -> crate::error::Result<crate::mods::changelog::ChangelogResult> {
    if !crate::mods::platform::changelog_supported(source) {
        return Err(crate::error::Error::ChangelogUnsupported);
    }
    platform_for(source)
        .changelog_range(&project_id, &target_version_id, base_version_id.as_deref())
        .await
}

/// Every plugin build of `project_id` compatible with the given server core's
/// plugin-loader lineage (bukkit/spigot/paper/purpur), newest-first. The plugin
/// twin of [`mods_versions`]: it resolves the compatible loader slugs from the
/// core rather than a `LoaderKind`.
#[tauri::command]
#[specta::specta]
pub async fn mods_plugin_versions(
    source: ModSource,
    project_id: String,
    mc_version: Option<String>,
    core: crate::servers_runtime::schema::ServerCore,
) -> crate::error::Result<Vec<ModVersion>> {
    platform_for(source)
        .plugin_versions(
            &project_id,
            mc_version.as_deref(),
            core.plugin_loader_slugs(),
        )
        .await
}

/// Every datapack build of `project_id`, newest-first — the datapack twin of
/// [`mods_plugin_versions`]. A separate command for the same reason that one
/// exists: [`mods_versions`] types its loader as `Option<LoaderKind>`, which
/// cannot carry the raw `datapack` slug — and the unfiltered listing is
/// exactly the call that returns a mod jar for a hybrid project.
#[tauri::command]
#[specta::specta]
pub async fn mods_datapack_versions(
    source: ModSource,
    project_id: String,
    mc_version: Option<String>,
) -> crate::error::Result<Vec<ModVersion>> {
    platform_for(source)
        .datapack_versions(&project_id, mc_version.as_deref())
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn mods_resolve_deps(
    version: ModVersion,
    mc_version: String,
    loader: LoaderKind,
) -> crate::error::Result<ResolvedDeps> {
    platform_for(version.source)
        .resolve_deps(&version, &mc_version, loader)
        .await
}

/// Resolve the curated one-click Optimise set for an instance: classify each
/// catalog performance mod against the instance's loader+MC and installed mods
/// (skip already-installed, suppress the renderer when OptiFine is present).
/// Pure classification lives in `mods::optimise::resolve`; this only wires the
/// live Modrinth platform + the installed list into it.
#[tauri::command]
#[specta::specta]
pub async fn optimise_resolve(
    app: tauri::AppHandle,
    instance_id: String,
    mc_version: String,
    loader: LoaderKind,
) -> crate::error::Result<crate::mods::optimise::OptimisePlan> {
    let inst_root = instance_root(&app, &instance_id)?;
    let installed = crate::mods::installed::list(&inst_root).await?;
    let optifine = crate::mods::optimise::has_optifine_public(&installed);
    // Sodium installed from CurseForge is the catalog's Modrinth Sodium once its id there is
    // learned (spec 2026-10-08 aliases-everywhere).
    let aliases = crate::mods::cross_ids::load_alias_map(&inst_root, &installed).await;

    let mc = mc_version.clone();
    let plan = crate::mods::optimise::resolve(
        loader,
        &mc_version,
        &installed,
        &aliases,
        optifine,
        |mid| {
            let mc = mc.clone();
            async move {
                platform_for(crate::mods::platform::ModSource::Modrinth)
                    .versions(mid, Some(&mc), Some(loader))
                    .await
            }
        },
    )
    .await;
    Ok(plan)
}

/// Install `primary` plus the TRANSITIVE required closure of the primary and
/// each chosen optional, deduped, installed deps-first, then primary, then
/// chosen optionals. Emits:
///   - `mod-install-progress` repeatedly during downloads,
///   - `mod-installed` once per mod that lands successfully,
///   - `mod-install-failed` if any single step errors. The run is atomic:
///     downloads are fully warmed into the shared cache before the instance
///     is touched, and a commit-phase failure rolls back this run's files
///     and registry records to the pre-run state.
///
/// Returns an `InstallSummary` so the UI can show which dependencies were
/// pulled in automatically.
///
/// `primary` is a `VersionRef` (not a full `ModVersion`) so the caller
/// doesn't need to keep a heavy struct around — we re-fetch from the
/// platform here. This also re-validates against the live API.
///
/// `allow_off_platform` is the user's explicit yes to a build the platform
/// does not list for this instance's Minecraft + loader (see `find_version`).
/// Without it such a build is refused with `ModVersionNotForInstance` before
/// anything is resolved, downloaded or written.
///
/// Runs under the instance's SHARED maintenance claim
/// (`instances::maintenance::claim_shared_write`): refused with `InstanceBusy`
/// while a long operation holds the instance, admitted alongside other item
/// writers and while the game runs.
#[tauri::command]
#[specta::specta]
pub async fn mods_install_with_deps(
    app: tauri::AppHandle,
    instance_id: String,
    primary: VersionRef,
    optional_deps: Vec<VersionRef>,
    allow_off_platform: bool,
) -> crate::error::Result<crate::mods::platform::InstallSummary> {
    // Held from before the installed list is read (the dependency pruning is
    // computed from it) until the batch, the journal row and the `requires`
    // edges are written: a pack update, mod migration or clone that starts in
    // that window sees this install and refuses, instead of rewriting `mods/`
    // under it. Shared, so a second install on this instance still runs.
    let write = crate::instances::maintenance::claim_shared_write(&instance_id)?;
    let installed: crate::error::Result<crate::mods::platform::InstallSummary> =
        crate::network::throttle::with_interactive(async move {
            let inst_root = instance_root(&app, &instance_id)?;
            let dd = data_dir(&app)?;
            let (mc_version, loader) = read_active_mc_and_loader(&app, &instance_id)?;
            // A fresh install of a project the instance has — under its own id or its other
            // platform's, enabled or not — would be a second jar of one mod id (spec 2026-10-08
            // aliases-everywhere D1). A version switch is `mods_update_one`, never this command;
            // only a stale view or a double click asks for it.
            let rows = crate::mods::installed::list(&inst_root).await?;
            let aliases = crate::mods::cross_ids::load_alias_map(&inst_root, &rows).await;
            refuse_if_installed(&rows, &aliases, primary.source, &primary.project_id)?;
            let mut platform_box = platform_for(primary.source);
            let primary_v = find_version(
                &mut platform_box,
                &primary,
                &mc_version,
                loader,
                allow_off_platform,
            )
            .await?;
            let run = install_with_closure(
                &app,
                &instance_id,
                &inst_root,
                &dd,
                &mc_version,
                loader,
                primary_v,
                None,
                &optional_deps,
            )
            .await?;
            Ok(run.summary)
        })
        .await;
    // Committed or rolled back, with its records written: nothing of this
    // install is still in flight.
    drop(write);
    installed
}

/// What one closure install committed, beyond its summary.
struct ClosureInstall {
    summary: crate::mods::platform::InstallSummary,
    /// The registry BEFORE the run touched anything — `orphans::requires_edges`'
    /// snapshot.
    registry_before: Vec<InstalledMod>,
    /// What that registry had, by the view the run pruned by (own keys and their ids on the
    /// other platform) — `requires_edges`' «installed before».
    installed_before: std::collections::HashSet<crate::mods::deps::ProjectKey>,
    /// Every version the run installed, in install order, primary included.
    installed: Vec<ModVersion>,
}

/// The body `mods_install_with_deps` always ran, from "the primary version is
/// known" to "the batch, its journal row and the primary's edges are written"
/// (an edge write that fails is logged, not the install's verdict):
/// the primary's required closure (+ manifest extras, + chosen optionals),
/// warmed, then committed atomically by `install_batch`. Shared with the
/// dependency installs (§5.6) so a dependency brings its own closure exactly
/// like a Browse install. `primary_title`: a project title the caller already
/// resolved — used for the row, the journal subject and `primary_name`. Without
/// one, the row and `primary_name` take the cached project title (the version
/// title only when none is known); the journal subject stays the version title.
///
/// The same mod is never written twice (spec 2026-10-09 same-mod-by-id): a primary
/// whose jar carries a mod-id an installed jar carries is refused with
/// `ModsAlreadyInstalled` before anything is resolved, and a planned dependency
/// that does — or that an item kept before it does — is left out alone and
/// reported `Skipped`. Equal ids across Modrinth and CurseForge teach the alias.
///
/// The caller holds the instance's shared maintenance claim across the call.
#[allow(clippy::too_many_arguments)]
async fn install_with_closure(
    app: &tauri::AppHandle,
    instance_id: &str,
    inst_root: &std::path::Path,
    dd: &std::path::Path,
    mc_version: &str,
    loader: LoaderKind,
    primary_v: ModVersion,
    primary_title: Option<String>,
    optional_deps: &[VersionRef],
) -> crate::error::Result<ClosureInstall> {
    use crate::mods::deps::{resolve_closure, ProjectKey};
    use std::sync::Arc;

    let primary = VersionRef {
        source: primary_v.source,
        project_id: primary_v.project_id.clone(),
        version_id: primary_v.version_id.clone(),
    };
    // Built on the first chosen optional only: a client can cost a keyring read
    // (CurseForge's key), and the dependency installs pass none.
    let mut optional_platform: Option<Box<dyn crate::mods::platform::ModPlatform>> = None;

    // What the instance already has, in the two views `resolve_closure`
    // prunes by: by project (enabled or not) and by the file name of an
    // enabled jar, so a dependency already satisfied from another source
    // is pruned too. `deps::InstalledView` holds the rule and its reasons;
    // an update prunes by the very same one.
    let installed_mods = crate::mods::installed::list(&inst_root).await?;
    // …and under the other platform's ids of what is installed (spec 2026-10-08).
    let aliases = crate::mods::cross_ids::load_alias_map(&inst_root, &installed_mods).await;
    let crate::mods::deps::InstalledView {
        keys: installed,
        enabled_filenames: installed_filenames,
    } = crate::mods::deps::installed_view(&installed_mods, &aliases);

    // Shared Arc platform + loader-slug cache for the make_fetch factory.
    let platform_arc: Arc<dyn crate::mods::platform::ModPlatform> =
        platform_for(primary.source).into();
    let loader_cache = Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::<
        ProjectKey,
        bool,
    >::new()));

    // Factory: produce a fresh fetch closure that shares the Arc'd platform + cache.
    let make_fetch = || {
        let platform = platform_arc.clone();
        let loader_cache = loader_cache.clone();
        let mc = mc_version.to_string();
        move |v: ModVersion| {
            let platform = platform.clone();
            let loader_cache = loader_cache.clone();
            let mc = mc.clone();
            async move { fetch_one_level(platform.as_ref(), &loader_cache, &v, &mc, loader).await }
        }
    };

    // Progress callback closes over a clone of the AppHandle and the
    // primary's project_id (used to tag every progress event so the UI
    // can route the bar to the right card). Dep installs reuse the same
    // project_id tag — the UI shows them as part of the same operation.
    //
    // `count` is the shared "N of M" item counter (see `ProgressCount`).
    // It's 0/0 by default and stays that way for every tick emitted while
    // manifest extras / optional deps are still being resolved below — the
    // total genuinely isn't known yet at that point. `install_batch` (called
    // once `install_seq` is assembled) is what sets `count.total` and drives
    // `count.current`; this closure only reads a snapshot on every tick.
    let app_for_progress = app.clone();
    let instance_id_for_progress = instance_id.to_string();
    let project_id_for_progress = primary_v.project_id.clone();
    let count = std::sync::Arc::new(crate::mods::install::ProgressCount::default());
    let count_for_progress = count.clone();
    let prog: crate::mods::install::ProgressFn = Box::new(move |phase, done, total| {
        let (current, item_total) = count_for_progress.snapshot();
        let payload = match phase {
            crate::mods::install::ModInstallPhase::Downloading => ModInstallProgress::Downloading {
                instance_id: instance_id_for_progress.clone(),
                project_id: project_id_for_progress.clone(),
                bytes_done: done as f64,
                bytes_total: total.map(|t| t as f64),
                current,
                total: item_total,
            },
            crate::mods::install::ModInstallPhase::Verifying => ModInstallProgress::Verifying {
                instance_id: instance_id_for_progress.clone(),
                project_id: project_id_for_progress.clone(),
                bytes_done: done as f64,
                current,
                total: item_total,
            },
            crate::mods::install::ModInstallPhase::Copying => ModInstallProgress::Copying {
                instance_id: instance_id_for_progress.clone(),
                project_id: project_id_for_progress.clone(),
                current,
                total: item_total,
            },
        };
        let _ = payload.emit(&app_for_progress);
    });

    // The same mod already installed under another project — the same mod-id the loader
    // reads, from the other platform with other bytes, or a fork — is refused here, before
    // any dependency is resolved (spec 2026-10-09 same-mod-by-id D2): the loader would
    // refuse the second copy. Read from the download cache the batch fetches into anyway.
    let era = crate::mods::local::descriptor_era(mc_version);
    let have = installed_loader_ids(app, inst_root, loader, mc_version).await?;
    let primary_ids = planned_loader_ids(dd, &primary_v, loader, era, &prog).await?;
    if let Some(ids) = &primary_ids {
        let have_ids: Vec<_> = have.iter().map(|r| r.ids.clone()).collect();
        let met =
            crate::mods::same_mod::plan_conflicts(std::slice::from_ref(&primary_ids), &have_ids);
        if let Some(Some(crate::mods::same_mod::Meeting::Installed { row, id })) =
            met.into_iter().next()
        {
            let row = &have[row];
            let learned = teach_alias(inst_root, row, &primary_v, ids).await;
            announce_cross_ids(app, instance_id, learned);
            crate::diag!(
                "[same-mod] {} refused: {} is already installed with the mod id {id}",
                primary_v.name,
                row.name
            );
            return Err(crate::error::Error::ModsAlreadyInstalled {
                name: row.name.clone(),
            });
        }
    }

    // Compute the primary's transitive required closure. The executor only needs
    // the versions to download — collapse PlannedDep to ModVersion here (the
    // install-plan path keeps the reason; this one does not surface it).
    let primary_required: Vec<ModVersion> = resolve_closure(
        std::slice::from_ref(&primary_v),
        &installed,
        &installed_filenames,
        make_fetch(),
    )
    .await?
    .required
    .into_iter()
    .map(|p| p.version)
    .collect();

    // Best-effort: read the primary jar's manifest and fold in required
    // libraries the platform metadata omitted (e.g. Waystones requires Balm,
    // but CF metadata doesn't list it). Unlike the dialog, each extra candidate
    // is provides-verified over its DOWNLOADED jar before being committed:
    // verify-fail → skip + log, so we never install a wrong mod. Reading the
    // primary jar is best-effort — any failure yields no extras and preserves
    // the prior behaviour. Computed BEFORE `primary_required_ids` and
    // `install_seq` because both fold these extras in.
    let extras_raw = manifest_extra_root_versions(&dd, &primary_v, &mc_version, loader).await;
    let extras = dedup_extra_candidates(
        extras_raw,
        &installed,
        &installed_filenames,
        &primary_required,
    );
    let mut extra_install: Vec<ModVersion> = Vec::new();
    {
        use crate::mods::dep_resolve::jar_provides;
        let mut excl: std::collections::HashSet<ProjectKey> = installed.clone();
        for v in &primary_required {
            excl.insert(ProjectKey::of_version(v));
        }
        // Executor path only needs the candidate to download — the
        // `SelectionReason` is surfaced on the install-plan path, not here.
        for (needed_id, cand, _reason) in extras {
            if excl.contains(&ProjectKey::of_version(&cand)) {
                continue;
            }
            let sha = match cand.primary_file.sha1.as_deref() {
                Some(s) if !s.trim().is_empty() => s.to_ascii_lowercase(),
                _ => continue,
            };
            let Ok(cached) = crate::mods::install::fetch_to_cache(
                &dd,
                &cand.primary_file.url,
                &sha,
                cand.primary_file.size,
                "mods",
                &prog,
            )
            .await
            else {
                continue;
            };
            let Ok(bytes) = tokio::fs::read(&cached.path).await else {
                continue;
            };
            if !jar_provides(&bytes, &needed_id) {
                crate::diag!("dep_resolve: skipping '{needed_id}' — candidate did not provide it");
                continue;
            }
            excl.insert(ProjectKey::of_version(&cand));
            let sub = resolve_closure(
                std::slice::from_ref(&cand),
                &excl,
                &installed_filenames,
                make_fetch(),
            )
            .await?;
            for p in &sub.required {
                excl.insert(ProjectKey::of_version(&p.version));
            }
            extra_install.extend(sub.required.into_iter().map(|p| p.version));
            extra_install.push(cand);
        }
    }

    // Project IDs of the primary's transitive required closure plus any
    // manifest-discovered extras — persisted onto the primary's registry entry
    // for offline orphan detection.
    let mut primary_required_ids = crate::mods::orphans::requires_edges(
        &installed_mods,
        &installed,
        None,
        primary_required.iter().chain(extra_install.iter()),
    );

    // For each chosen optional: resolve it to a full version, then compute its
    // transitive sub-closure (excluding installed + already-collected deps).
    let mut dep_versions: Vec<ModVersion> = primary_required;
    let mut chosen_optionals: Vec<ModVersion> = Vec::new();
    // Assumption: chosen optionals share the primary's platform (the dialog only offers same-source optionals). A cross-source optional would resolve against the wrong platform.
    for opt in optional_deps {
        // Strict on purpose: the user's consent was about the PRIMARY build.
        // An optional dependency nobody confirmed stays on the platform's
        // own filtered answer.
        let platform_box = optional_platform.get_or_insert_with(|| platform_for(primary.source));
        let ov = find_version(platform_box, opt, &mc_version, loader, false).await?;
        let mut excl = installed.clone();
        for v in &dep_versions {
            excl.insert(ProjectKey::of_version(v));
        }
        for v in &extra_install {
            excl.insert(ProjectKey::of_version(v));
        }
        for v in &chosen_optionals {
            excl.insert(ProjectKey::of_version(v));
        }
        excl.insert(ProjectKey::of_version(&ov));
        let sub = resolve_closure(
            std::slice::from_ref(&ov),
            &excl,
            &installed_filenames,
            make_fetch(),
        )
        .await?;
        dep_versions.extend(sub.required.into_iter().map(|p| p.version));
        chosen_optionals.push(ov);
    }
    let dep_versions = dedup_versions(dep_versions.into_iter());

    // Install sequence: required deps + manifest-discovered extras first (both
    // before the primary, so the libs are present when the primary loads), then
    // primary, then chosen optionals.
    let mut install_seq = dep_versions.clone();
    install_seq.extend(extra_install.iter().cloned());
    let primary_at = install_seq.len();
    install_seq.push(primary_v.clone());
    install_seq.extend(chosen_optionals.iter().cloned());

    // Every other planned jar is read the same way, checked after the primary: one whose mod
    // the instance already has — or that an item kept before it carries — is left out, alone
    // (spec D3). Its own dependencies stay: they are the same mod's, which the copy already
    // installed needs too, so the plan is not resolved again. A skip is a row in the report.
    // Every guard first, as the batch runs them: a build it would refuse is refused before any
    // download. The reads are the downloads, so they drive the «k of N» counter (the batch then
    // finds every file in the cache).
    // A failure here is the batch's own and is announced as the batch announces it.
    let failed = |v: &ModVersion, error: crate::error::Error| {
        let _ = ModInstallFailed {
            instance_id: instance_id.to_string(),
            project_id: v.project_id.clone(),
            error: error.clone(),
        }
        .emit(app);
        error
    };
    for v in &install_seq {
        crate::mods::install::guard_version(v).map_err(|e| failed(v, e))?;
    }
    let check_order = crate::mods::same_mod::check_order(primary_at, install_seq.len());
    let mut plan_ids = Vec::with_capacity(check_order.len());
    count.total.store(
        install_seq.len() as u32,
        std::sync::atomic::Ordering::Relaxed,
    );
    for (k, &i) in check_order.iter().enumerate() {
        count
            .current
            .store(k as u32 + 1, std::sync::atomic::Ordering::Relaxed);
        let v = &install_seq[i];
        plan_ids.push(if i == primary_at {
            primary_ids.clone()
        } else {
            planned_loader_ids(dd, v, loader, era, &prog)
                .await
                .map_err(|e| failed(v, e))?
        });
    }
    let plan: Vec<&ModVersion> = check_order.iter().map(|&i| &install_seq[i]).collect();
    let dropped = drop_conflicting(inst_root, &plan, &plan_ids, &have).await;
    announce_cross_ids(app, instance_id, dropped.learned);
    let left_out = crate::mods::same_mod::left_out(&check_order, &dropped.at);
    let skipped_details = dropped.details;
    // A skipped dependency is no edge of the primary's: what answers for it was installed
    // before, and `requires_edges` never claims that (L1 of the review).
    let skipped_ids: std::collections::HashSet<&str> = left_out
        .iter()
        .map(|&i| install_seq[i].project_id.as_str())
        .collect();
    primary_required_ids.retain(|id| !skipped_ids.contains(id.as_str()));
    drop(skipped_ids);
    let install_seq: Vec<ModVersion> = install_seq
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !left_out.contains(i))
        .map(|(_, v)| v)
        .collect();

    // Project titles for the whole sequence, so every jar — primary AND its
    // dependencies — is recorded under its mod name instead of the platform
    // version title. Cache-first through `summary_cache`; ids it cannot resolve
    // are simply absent and fall back, then get repaired by the backfill.
    let mut titles = project_titles_for(app, &install_seq).await;
    // A title the caller already resolved (the missing-dependency path reads
    // it from the requiring mod) wins over the cache.
    if let Some(t) = &primary_title {
        titles.insert((primary_v.source, primary_v.project_id.clone()), t.clone());
    }

    let installed_all = match crate::mods::install_batch::install_batch(
        &dd,
        &inst_root,
        &install_seq,
        &titles,
        &prog,
        &count,
    )
    .await
    {
        Ok(v) => v,
        Err(f) => {
            let _ = ModInstallFailed {
                instance_id: instance_id.to_string(),
                project_id: f.project_id,
                error: f.error.clone(),
            }
            .emit(app);
            return Err(f.error);
        }
    };
    // The batch is atomic — emit the per-mod events only now that every item
    // has committed, so a rollback can never contradict an already-sent
    // success event.
    let mut installed_dependencies: Vec<String> = Vec::new();
    let mut primary_sha1: Option<String> = None;
    for (v, inst) in install_seq.iter().zip(installed_all.iter()) {
        let _ = ModInstalled {
            instance_id: instance_id.to_string(),
            sha1: inst.sha1.clone(),
            filename: inst.filename.clone(),
            name: inst.name.clone(),
        }
        .emit(app);
        if version_matches(v, &primary) {
            primary_sha1 = Some(inst.sha1.clone());
        } else {
            installed_dependencies.push(inst.name.clone());
        }
    }
    // Per-file provenance/outcome rows for this install, persisted below under
    // a freshly minted task id so the journal row can deep-link back to them.
    let mut details = mod_install_details(&install_seq, &installed_all);
    details.extend(skipped_details);
    // ONE journal row per user action, not one per written jar: "installed
    // Create" is the history the user recognises, with the dependency count as
    // supporting detail. Written after the batch COMMITS (so a rolled-back
    // install leaves no trace) but BEFORE the fallible `set_requires` below —
    // the jars are already durably on disk at this point, so a `set_requires`
    // failure must not erase the record of a change that really happened.
    // `mint_and_record` persists `details` under a fresh id BEFORE the journal
    // write, so the row below always names a report that already exists on
    // disk — never the reverse.
    let task_id = crate::reports::mint_and_record(&inst_root, details.clone());
    crate::journal::record(
        &inst_root,
        crate::journal::JournalEvent::Content {
            action: crate::journal::ContentAction::ModInstalled,
            // The mod's name, not its version title — the same name the toast shows.
            subject: summary_name(&primary_v, &titles),
            from_version: None,
            to_version: Some(primary_v.version_number.clone()),
            affected: Some(installed_all.len() as f64),
            report_id: Some(task_id),
        },
    );
    if let Some(sha1) = primary_sha1 {
        // Not the install's verdict: the run is committed, journalled and
        // announced (see `log_unrecorded_edges`).
        let edges =
            crate::mods::installed::set_requires(&inst_root, &sha1, primary_required_ids).await;
        log_unrecorded_edges(instance_id, &sha1, edges);
    }
    Ok(ClosureInstall {
        summary: crate::mods::platform::InstallSummary {
            // `titles` holds `primary_title` when the caller had one.
            primary_name: summary_name(&primary_v, &titles),
            installed_dependencies,
            details,
        },
        registry_before: installed_mods,
        installed_before: installed,
        installed: install_seq,
    })
}

/// Add what a dependency install pulled in to the DEPENDENT's `requires`, so
/// removing the dependent later offers it as an orphan (§5.6). A union with the
/// row as it is now (`installed::add_requires`), never an overwrite from the
/// run's snapshot: a second install for the same dependent may have committed
/// meanwhile. A dependent that is gone gets nothing.
async fn record_dependent_edges(
    inst_root: &std::path::Path,
    dependent_sha1: &str,
    run: &ClosureInstall,
) -> crate::error::Result<()> {
    match crate::mods::orphans::dependent_edges_after(
        &run.registry_before,
        &run.installed_before,
        dependent_sha1,
        run.installed.iter(),
    ) {
        Some(edges) => crate::mods::installed::add_requires(inst_root, dependent_sha1, edges).await,
        None => Ok(()),
    }
}

/// A finished install's `requires`-edge write, reported as what it is. By the
/// time it runs the jars are placed, journalled and announced, so its failure is
/// not the install's: the edges only feed orphan detection, and one that did
/// not land means those dependencies are never offered as orphans — the
/// restrictive direction — while `mods_find_orphans` re-checks every offer
/// against pre-flight regardless (A14). So it is logged, naming the instance
/// and the row, and never returned as the install's verdict.
fn log_unrecorded_edges(instance_id: &str, sha1: &str, result: crate::error::Result<()>) {
    if let Err(e) = result {
        crate::diag!(
            "mods: install finished in {instance_id}, but the requires edges of {sha1} were not recorded: {e}"
        );
    }
}

/// The end of a dependency install (§5.6): the run is committed, the dependent
/// records what it pulled in when it can ([`log_unrecorded_edges`] says why a
/// failure there is not the install's), and the summary is the answer either way.
async fn finish_dependency_install(
    instance_id: &str,
    inst_root: &std::path::Path,
    dependent_sha1: &str,
    run: ClosureInstall,
) -> crate::mods::platform::InstallSummary {
    let edges = record_dependent_edges(inst_root, dependent_sha1, &run).await;
    log_unrecorded_edges(instance_id, dependent_sha1, edges);
    run.summary
}

/// The end of an update (D9), as [`finish_dependency_install`] is of a
/// dependency install: the swap is on disk, journalled and announced, the new
/// row (`new_sha1`) records its `requires` edges when it can
/// ([`log_unrecorded_edges`] says why a failure there is not the update's), and
/// the summary is the answer either way.
async fn finish_update(
    instance_id: &str,
    inst_root: &std::path::Path,
    new_sha1: &str,
    requires: Vec<String>,
    summary: crate::mods::platform::InstallSummary,
) -> crate::mods::platform::InstallSummary {
    let edges = crate::mods::installed::set_requires(inst_root, new_sha1, requires).await;
    log_unrecorded_edges(instance_id, new_sha1, edges);
    summary
}

/// Refuse to install `(source, project_id)` when the registry already has a row
/// for that project, enabled or switched off: a second jar of one mod stops the
/// game on the duplicate mod id. A stale view or a double click asks for it, and
/// the refusal names the row the user already has. The project counts as listed
/// under its other platform's id too (`aliases`, spec 2026-10-08): Parasites from
/// Modrinth is the CurseForge Parasites an addon asks for. Pure: the dependency
/// installs and `mods_install_with_deps`' primary read the registry and call this
/// before anything is downloaded or written.
fn refuse_if_installed(
    installed: &[InstalledMod],
    aliases: &crate::mods::cross_ids::AliasMap,
    source: ModSource,
    project_id: &str,
) -> crate::error::Result<()> {
    let (own_source, own_id) = aliases
        .own_of(source, project_id)
        .cloned()
        .unwrap_or_else(|| (source, project_id.to_string()));
    match installed
        .iter()
        .find(|m| m.source == Some(own_source) && m.project_id.as_deref() == Some(own_id.as_str()))
    {
        Some(row) => Err(crate::error::Error::ModsAlreadyInstalled {
            name: row.name.clone(),
        }),
        None => Ok(()),
    }
}

/// One installed row with the ids its loader reads of it (spec 2026-10-09 same-mod-by-id D1).
struct InstalledIds {
    name: String,
    sha1: String,
    source: Option<ModSource>,
    project_id: Option<String>,
    ids: std::collections::BTreeSet<String>,
}

/// Every row the pre-flight can read, enabled or not — a disabled copy is still a copy, as for
/// `refuse_if_installed` and `InstalledView` — with the ids its loader reads. A row whose jar would
/// not read is left out (`ParsedInstance::unreadable`): it answers for nothing, never a guess. No
/// loader version: it decides the pre-flight's platform violations, not what a jar carries.
async fn installed_loader_ids(
    app: &tauri::AppHandle,
    inst_root: &std::path::Path,
    loader: LoaderKind,
    mc_version: &str,
) -> crate::error::Result<Vec<InstalledIds>> {
    let cache = super::jar_scan_cache_path(app);
    let parsed = crate::mods::preflight::parse_instance(
        inst_root,
        cache.as_deref(),
        loader,
        mc_version,
        None,
    )
    .await?;
    Ok(parsed
        .rows
        .iter()
        .map(|r| InstalledIds {
            name: r.parsed.name.clone(),
            sha1: r.parsed.sha1.to_ascii_lowercase(),
            source: r.source,
            project_id: r.project_id.clone(),
            ids: crate::mods::same_mod::loader_ids(&r.parsed.manifest, parsed.loader, parsed.era),
        })
        .collect())
}

/// The ids the loader would read of `v`'s jar, fetched into the download cache — the batch's own
/// fetch then finds it there. Guard and fetch errors are the install's own and propagate as the
/// batch would raise them. `None`: verified bytes that would not open as a jar — «could not tell»,
/// never «carries nothing»; the item is installed unchecked, as before (spec D6).
async fn planned_loader_ids(
    dd: &std::path::Path,
    v: &ModVersion,
    loader: LoaderKind,
    era: crate::mods::local::DescriptorEra,
    progress: &crate::mods::install::ProgressFn,
) -> crate::error::Result<Option<std::collections::BTreeSet<String>>> {
    match fetch_and_read_jar(dd, v, era, progress).await? {
        Some(jar) => Ok(Some(crate::mods::same_mod::loader_ids(
            &jar.manifest,
            loader,
            era,
        ))),
        None => {
            crate::diag!(
                "[same-mod] {} ({}) would not open as a jar — installed unchecked",
                v.version_id,
                v.primary_file.filename
            );
            Ok(None)
        }
    }
}

/// The alias an identity teaches (spec D5), written for a row still installed. A failed write is
/// said and changes nothing: the refusal or the skip stands, and the alias is a derived cache.
async fn teach_alias(
    inst_root: &std::path::Path,
    row: &InstalledIds,
    v: &ModVersion,
    ids: &std::collections::BTreeSet<String>,
) -> u32 {
    let Some((own, other)) = crate::mods::same_mod::alias_to_teach(
        (row.source, row.project_id.as_deref(), &row.ids),
        (v.source, &v.project_id, ids),
    ) else {
        return 0;
    };
    match crate::mods::cross_ids::remember(inst_root, &own, &other).await {
        Ok(true) => 1,
        Ok(false) => 0,
        Err(e) => {
            crate::diag!(
                "[same-mod] {} not remembered as {}'s alias: {e}",
                other.1,
                row.name
            );
            0
        }
    }
}

/// Tell every view holding this profile's graph or alias map to re-read (spec 2026-10-08
/// aliases-everywhere D4): the page listens and moves the profile's generation.
fn announce_cross_ids(app: &tauri::AppHandle, instance_id: &str, learned: u32) {
    if learned == 0 {
        return;
    }
    if let Err(e) = (ModsCrossIdsLearned {
        instance_id: instance_id.to_string(),
        learned,
    })
    .emit(app)
    {
        crate::diag!(
            "[cross-ids] learned {learned} in {instance_id}, but the views were not told: {e}"
        );
    }
}

/// A planned jar left out because the instance already has its mod — a row in the install's
/// report, so the report and the journal say what happened (spec D3).
fn skipped_detail(v: &ModVersion, reason: String) -> crate::tasks::TaskDetail {
    crate::tasks::TaskDetail {
        name: v.name.clone(),
        install_path: format!("mods/{}", v.primary_file.filename),
        origin: v.source.into(),
        host: crate::network::request::host_of(&v.primary_file.url),
        bytes: Some(v.primary_file.size),
        sha1: v.primary_file.sha1.clone(),
        outcome: crate::tasks::DetailOutcome::Skipped { reason },
    }
}

/// What dropping the conflicting items of a plan left (spec D3/D4).
struct Dropped {
    /// Positions in the plan handed in.
    at: std::collections::HashSet<usize>,
    details: Vec<crate::tasks::TaskDetail>,
    learned: u32,
}

/// Drop from `plan` — in the order it is checked — every item whose jar carries an id an installed
/// row carries, or an item kept before it; teach the aliases the identities among them show.
/// `ids[i]` is `plan[i]`'s, `None` when its jar would not open (never dropped, never shadows).
async fn drop_conflicting(
    inst_root: &std::path::Path,
    plan: &[&ModVersion],
    ids: &[Option<std::collections::BTreeSet<String>>],
    have: &[InstalledIds],
) -> Dropped {
    use crate::mods::same_mod::{plan_conflicts, Meeting};
    let have_ids: Vec<_> = have.iter().map(|r| r.ids.clone()).collect();
    let mut dropped = Dropped {
        at: std::collections::HashSet::new(),
        details: Vec::new(),
        learned: 0,
    };
    for (i, met) in plan_conflicts(ids, &have_ids).into_iter().enumerate() {
        let Some(met) = met else { continue };
        let (v, Some(own_ids)) = (plan[i], ids[i].as_ref()) else {
            continue;
        };
        let reason = match &met {
            Meeting::Installed { row, id } => {
                dropped.learned += teach_alias(inst_root, &have[*row], v, own_ids).await;
                format!(
                    "{} is already installed with the mod id {id}",
                    have[*row].name
                )
            }
            Meeting::Planned { item, id } => {
                format!(
                    "{} in this install has the mod id {id} too",
                    plan[*item].name
                )
            }
        };
        crate::diag!("[same-mod] {} not installed: {reason}", v.name);
        dropped.at.insert(i);
        dropped.details.push(skipped_detail(v, reason));
    }
    dropped
}

/// Install a dependency a known dependent needs (tree node, panel row, gate):
/// the newest build the platform lists for this instance, with its own required
/// closure, committed like a Browse install; then the dependent records what it
/// pulled in. A project the registry already lists (enabled or not) is refused
/// with `ModsAlreadyInstalled` before the platform is asked. No build listed for
/// this instance is `ModsDependencyUnresolvable`; a platform that cannot be
/// asked (network, a missing CurseForge key) is its own typed error — never a
/// guessed build.
///
/// Runs under the instance's SHARED maintenance claim, like every per-item mod
/// writer.
#[tauri::command]
#[specta::specta]
pub async fn mods_install_dependency(
    app: tauri::AppHandle,
    instance_id: String,
    dependent_sha1: String,
    source: ModSource,
    project_id: String,
) -> crate::error::Result<crate::mods::platform::InstallSummary> {
    // Held from before the installed list is read (the closure is pruned from
    // it) until the batch, its journal row and both rows' edges are written.
    let write = crate::instances::maintenance::claim_shared_write(&instance_id)?;
    let installed: crate::error::Result<crate::mods::platform::InstallSummary> =
        crate::network::throttle::with_interactive(async move {
            let inst_root = instance_root(&app, &instance_id)?;
            let dd = data_dir(&app)?;
            let (mc_version, loader) = read_active_mc_and_loader(&app, &instance_id)?;
            let installed = crate::mods::installed::list(&inst_root).await?;
            let aliases = crate::mods::cross_ids::load_alias_map(&inst_root, &installed).await;
            refuse_if_installed(&installed, &aliases, source, &project_id)?;
            let newest = platform_for(source)
                .versions(&project_id, Some(&mc_version), Some(loader))
                .await?
                .into_iter()
                .next()
                .ok_or_else(|| crate::error::Error::ModsDependencyUnresolvable {
                    project_ref: project_id.clone(),
                })?;
            let run = install_with_closure(
                &app,
                &instance_id,
                &inst_root,
                &dd,
                &mc_version,
                loader,
                newest,
                None,
                &[],
            )
            .await?;
            Ok(finish_dependency_install(&instance_id, &inst_root, &dependent_sha1, run).await)
        })
        .await;
    drop(write);
    installed
}

/// Build one `TaskDetail` row per installed jar for the plain (non-modpack)
/// `mods_install_with_deps` path. Pure — no I/O — so it is unit-testable
/// without an `AppHandle`.
///
/// `install_seq` and `installed_all` are the SAME order and length: the
/// caller already zips them this way for the `ModInstalled` events above.
/// Provenance (name/origin/host/bytes) comes from `install_seq[i]`
/// (`ModVersion`); outcome (placement/fetched/sha1) comes from
/// `installed_all[i]` (`Installed`, the verified on-disk result).
///
/// Mirrors `mods::modpack::import::modpack_file_detail`'s outcome-mapping
/// conventions byte-for-byte — `placement: None` (install_one's idempotent
/// "already byte-identical, no store call made" branch) maps to
/// `DetailOutcome::Unchanged` rather than a false `Installed`; an
/// empty/whitespace sha1 maps to `None` — but cannot reuse that helper
/// directly: its input is a `ModpackFile`, which carries its own
/// `install_path` from the pack manifest. Here the input is a `ModVersion`,
/// and `install_one` always writes into `{instance}/.minecraft/mods/`
/// (there is no per-file install_path to read), so the path is synthesised
/// as `mods/{filename}` from the verified installed filename instead.
fn mod_install_details(
    install_seq: &[ModVersion],
    installed_all: &[crate::mods::install::Installed],
) -> Vec<crate::tasks::TaskDetail> {
    install_seq
        .iter()
        .zip(installed_all.iter())
        .map(|(v, inst)| {
            let outcome = match inst.placement {
                Some(placement) => crate::tasks::DetailOutcome::Installed {
                    fetched: inst.fetched,
                    placement,
                },
                None => crate::tasks::DetailOutcome::Unchanged,
            };
            crate::tasks::TaskDetail {
                name: v.name.clone(),
                install_path: format!("mods/{}", inst.filename),
                origin: v.source.into(),
                host: crate::network::request::host_of(&v.primary_file.url),
                bytes: Some(v.primary_file.size),
                sha1: {
                    let s = inst.sha1.trim();
                    if s.is_empty() {
                        None
                    } else {
                        Some(s.to_string())
                    }
                },
                outcome,
            }
        })
        .collect()
}

/// `mods_update_one`'s answer, in the shape a fresh install returns (D9): the
/// target, the required dependencies the update installed — named by PROJECT
/// title where the summary cache knows it, as the install path's names are
/// (`update_one` records version titles) — and one report row per landed jar.
/// `install_seq` and `landed` share order and length (target, then the
/// dependencies `deps::prune_update_deps` left to install).
///
/// A dependency `update_one` still found in place byte for byte
/// (`placement: None` — the file landed after the registry snapshot the
/// pruning judged) was NOT installed by this update: it is left out of
/// `installed_dependencies` — which the UI announces whenever it is non-empty —
/// and its report row says `Unchanged`.
fn update_summary(
    install_seq: &[ModVersion],
    landed: &[crate::mods::install::Installed],
    titles: &std::collections::HashMap<(ModSource, String), String>,
) -> crate::mods::platform::InstallSummary {
    let installed_dependencies = install_seq
        .iter()
        .zip(landed)
        .skip(1)
        .filter(|(_, inst)| inst.placement.is_some())
        .map(|(v, inst)| {
            titles
                .get(&(v.source, v.project_id.clone()))
                .cloned()
                .unwrap_or_else(|| inst.name.clone())
        })
        .collect();
    crate::mods::platform::InstallSummary {
        primary_name: install_seq
            .first()
            .map(|v| v.name.clone())
            .unwrap_or_default(),
        installed_dependencies,
        details: mod_install_details(install_seq, landed),
    }
}

// =========================================================================
// Server browse-and-install kernel (S2 #3)
// =========================================================================

/// Lowercased filenames of the *enabled* `.jar`s already in `dir` (a server's
/// `mods/`). Used to prune dependencies that are already satisfied. A
/// `.jar.disabled` neither loads nor collides with a fresh `.jar`, so it is
/// deliberately excluded — matching the instance installer's enabled-only view.
/// Returns an empty set when `dir` is missing or unreadable (e.g. a fresh server
/// with no `mods/` yet) — the install then re-resolves the full closure, which
/// is wrong-but-safe (over-installs rather than under-installs).
fn enabled_jar_filenames(dir: &std::path::Path) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let low = e.file_name().to_string_lossy().to_ascii_lowercase();
            if low.ends_with(".jar") {
                out.insert(low);
            }
        }
    }
    out
}

/// Download `v` through `network::` and copy its jar into `dest` (created if
/// absent), returning the written filename. The platform-supplied filename is
/// guarded BEFORE any join. Registry/event bookkeeping is the caller's job —
/// the server commands reconcile their own sidecar registry after the copy.
async fn copy_version_into_dir(
    data_dir: &std::path::Path,
    dest: &std::path::Path,
    v: &ModVersion,
    progress: &crate::mods::install::ProgressFn,
) -> crate::error::Result<String> {
    let Some(sha) = v
        .primary_file
        .sha1
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
    else {
        return Err(crate::error::Error::ModsSha1Unavailable);
    };
    if !crate::mods::modpack::path_safety::is_safe_filename(&v.primary_file.filename) {
        return Err(crate::error::Error::ModsUnsafeFilename {
            filename: v.primary_file.filename.clone(),
        });
    }
    let cached = crate::mods::install::fetch_to_cache(
        data_dir,
        &v.primary_file.url,
        &sha,
        v.primary_file.size,
        "servers",
        progress,
    )
    .await?;
    tokio::fs::create_dir_all(dest)
        .await
        .map_err(|e| crate::error::Error::io(dest.display().to_string(), e))?;
    let out = dest.join(&v.primary_file.filename);
    // Defense-in-depth: `is_safe_filename` above already rejects traversal, but
    // re-assert containment after the join (the repo's two-layer pattern).
    if !out.starts_with(dest) {
        return Err(crate::error::Error::ModsUnsafeFilename {
            filename: v.primary_file.filename.clone(),
        });
    }
    tokio::fs::copy(&cached.path, &out)
        .await
        .map_err(|e| crate::error::Error::io(out.display().to_string(), e))?;
    Ok(v.primary_file.filename.clone())
}

/// Install a chosen mod version + its transitive REQUIRED closure (plus any
/// manifest-discovered required libraries) into an arbitrary `dest` mods dir.
///
/// The server-side counterpart of [`mods_install_with_deps`]: it reuses the
/// exact resolution path (`resolve_closure` + `fetch_one_level` +
/// `manifest_extra_root_versions`) but writes jars straight into `dest` with NO
/// instance registry, NO emitted events, and NO optional deps. Required deps are
/// installed faithfully — never dropped on a "client-only" flag, which would be
/// the libraryferret footgun (a mis-signalled lib a real server mod needs).
/// What `dest` already has prunes the closure, in the two views every pruner
/// uses: `installed` — its enabled jars' projects, which the caller reads from the
/// server's sidecar (same platform only: a server keeps no other-platform ids) —
/// and the file names of its enabled jars.
///
/// Best-effort per dependency: a dep that fails to resolve/download is recorded
/// in `unresolved` and the rest still install. The chosen primary is installed
/// last; a hard failure there propagates (the user explicitly picked it).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn install_version_into_dir(
    data_dir: &std::path::Path,
    dest: &std::path::Path,
    installed: &std::collections::HashSet<crate::mods::deps::ProjectKey>,
    source: ModSource,
    project_id: &str,
    version_id: &str,
    mc_version: &str,
    loader: LoaderKind,
) -> crate::error::Result<IntoDirInstall> {
    // Own the borrowed inputs before the async block so the future does not hold
    // references into the caller's frame (robust if this is ever spawned).
    let data_dir = data_dir.to_path_buf();
    let dest = dest.to_path_buf();
    let installed = installed.clone();
    let project_id = project_id.to_string();
    let version_id = version_id.to_string();
    let mc_version = mc_version.to_string();
    crate::network::throttle::with_interactive(async move {
        use crate::mods::deps::{resolve_closure, ProjectKey};
        use crate::mods::dep_resolve::{jar_provides, InstallMissingReport};
        use std::sync::Arc;

        let data_dir = data_dir.as_path();
        let dest = dest.as_path();
        let mc_version = mc_version.as_str();
        let mut report = InstallMissingReport::default();
        let nop: crate::mods::install::ProgressFn = Box::new(|_, _, _| {});

        // 1. Resolve the chosen version against the live API (mc + loader filtered).
        let vr = VersionRef {
            source,
            project_id,
            version_id,
        };
        let mut platform_box = platform_for(source);
        // Strict on purpose: the server browse-and-install flow has no
        // confirmation step, so nothing here could have consented.
        let primary_v = find_version(&mut platform_box, &vr, mc_version, loader, false).await?;

        // 2. Prune deps already present in `dest`: by project (`installed`, the
        //    caller's read of the server's sidecar) and by lowercased file name.
        let installed_filenames = enabled_jar_filenames(dest);

        // 3. Shared platform + loader cache + fetch factory (mirrors the instance path).
        let platform_arc: Arc<dyn crate::mods::platform::ModPlatform> = platform_for(source).into();
        let loader_cache = Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::<
            ProjectKey,
            bool,
        >::new()));
        let make_fetch = || {
            let platform = platform_arc.clone();
            let loader_cache = loader_cache.clone();
            let mc = mc_version.to_string();
            move |v: ModVersion| {
                let platform = platform.clone();
                let loader_cache = loader_cache.clone();
                let mc = mc.clone();
                async move {
                    fetch_one_level(platform.as_ref(), &loader_cache, &v, &mc, loader).await
                }
            }
        };

        // 4. Primary's transitive required closure. Collapse PlannedDep to
        //    ModVersion — the server path only needs versions to download.
        let primary_required: Vec<ModVersion> = resolve_closure(
            std::slice::from_ref(&primary_v),
            &installed,
            &installed_filenames,
            make_fetch(),
        )
        .await?
        .required
        .into_iter()
        .map(|p| p.version)
        .collect();

        // 5. Manifest-discovered required libs the platform metadata omits, each
        //    provides-verified over its DOWNLOADED jar before being committed.
        let extras_raw =
            manifest_extra_root_versions(data_dir, &primary_v, mc_version, loader).await;
        let extras =
            dedup_extra_candidates(extras_raw, &installed, &installed_filenames, &primary_required);
        let mut extra_install: Vec<ModVersion> = Vec::new();
        {
            let mut excl = installed.clone();
            for v in &primary_required {
                excl.insert(ProjectKey::of_version(v));
            }
            // Executor path only needs the candidate to download — the
            // `SelectionReason` is surfaced on the install-plan path, not here.
            for (needed_id, cand, _reason) in extras {
                if excl.contains(&ProjectKey::of_version(&cand)) {
                    continue;
                }
                let sha = match cand.primary_file.sha1.as_deref() {
                    Some(s) if !s.trim().is_empty() => s.to_ascii_lowercase(),
                    _ => continue,
                };
                let Ok(cached) = crate::mods::install::fetch_to_cache(
                    data_dir,
                    &cand.primary_file.url,
                    &sha,
                    cand.primary_file.size,
                    "servers",
                    &nop,
                )
                .await
                else {
                    continue;
                };
                let Ok(bytes) = tokio::fs::read(&cached.path).await else {
                    continue;
                };
                if !jar_provides(&bytes, &needed_id) {
                    continue;
                }
                excl.insert(ProjectKey::of_version(&cand));
                let sub = resolve_closure(
                    std::slice::from_ref(&cand),
                    &excl,
                    &installed_filenames,
                    make_fetch(),
                )
                .await?;
                for p in &sub.required {
                    excl.insert(ProjectKey::of_version(&p.version));
                }
                extra_install.extend(sub.required.into_iter().map(|p| p.version));
                extra_install.push(cand);
            }
        }

        // 6. Install dependencies first (best-effort), then the chosen primary.
        let mut written: Vec<crate::servers_runtime::installed::WrittenJar> = Vec::new();
        let deps = dedup_versions(primary_required.into_iter().chain(extra_install));
        for v in deps {
            match copy_version_into_dir(data_dir, dest, &v, &nop).await {
                Ok(filename) => {
                    report.installed.push(filename.clone());
                    written.push(crate::servers_runtime::installed::WrittenJar {
                        filename,
                        version: v,
                    });
                }
                Err(_) => report.unresolved.push(v.name.clone()),
            }
        }
        let primary_filename = copy_version_into_dir(data_dir, dest, &primary_v, &nop).await?;
        report.installed.push(primary_filename.clone());
        written.push(crate::servers_runtime::installed::WrittenJar {
            filename: primary_filename,
            version: primary_v,
        });
        Ok(IntoDirInstall { report, written })
    })
    .await
}

/// What [`install_version_into_dir`] did: the report the server commands return, and every jar
/// it wrote with the version it is — dependencies first, the primary last — so the caller
/// records each one's identity (spec 2026-10-08 aliases-everywhere D2).
pub(crate) struct IntoDirInstall {
    pub report: crate::mods::dep_resolve::InstallMissingReport,
    pub written: Vec<crate::servers_runtime::installed::WrittenJar>,
}

/// Download a Hangar-hosted plugin file (which carries a sha256, not the sha1
/// content-addressed cache key) straight into `dest`, verifying the sha256.
/// Returns the written filename. The platform-supplied filename is guarded
/// BEFORE any join, then the join is re-asserted for containment — the same
/// two-layer path-safety pattern as [`copy_version_into_dir`]. Registry/event
/// bookkeeping is the caller's job (the server commands reconcile their own
/// sidecar registry after the copy).
async fn download_plugin_sha256_into_dir(
    dest: &std::path::Path,
    v: &ModVersion,
    sha256: &str,
) -> crate::error::Result<String> {
    if !crate::servers_runtime::runtime::is_safe_mod_name(&v.primary_file.filename) {
        return Err(crate::error::Error::ModsUnsafeFilename {
            filename: v.primary_file.filename.clone(),
        });
    }
    tokio::fs::create_dir_all(dest)
        .await
        .map_err(|e| crate::error::Error::io(dest.display().to_string(), e))?;
    let out = dest.join(&v.primary_file.filename);
    // Defense-in-depth: `is_safe_mod_name` above already rejects traversal, but
    // re-assert containment after the join (the repo's two-layer pattern).
    if !out.starts_with(dest) {
        return Err(crate::error::Error::ModsUnsafeFilename {
            filename: v.primary_file.filename.clone(),
        });
    }
    crate::network::download::download_no_emit_with(
        &v.primary_file.url,
        &out,
        crate::network::download::Checksum::Sha256(sha256.to_ascii_lowercase()),
        // "servers" — same diag label as the sha1 cache path
        // (`copy_version_into_dir` → `fetch_to_cache`), so one server install's
        // jars land under one initiator regardless of digest kind.
        "servers",
    )
    .await?;
    Ok(v.primary_file.filename.clone())
}

/// Plugin twin of [`install_version_into_dir`]. Differences: versions resolve
/// via `plugin_versions` (plugin-loader slugs, not `LoaderKind`); the dependency
/// closure is a visited-set BFS over declared REQUIRED deps (plugin dep chains
/// are shallow; Hangar declares none — Modrinth-only in practice); files
/// without a sha1 (Hangar) download directly with sha256 verification instead
/// of the sha1 content-addressed cache.
///
/// Failure semantics mirror the twin: the CHOSEN version hard-fails (the user
/// explicitly picked it — an undistributable file, a missing digest, or a
/// download failure is a typed `Err`, never a fake-success report), while each
/// dependency is best-effort (recorded in `unresolved`, the rest still
/// install). Fail-closed throughout: a file with no verifiable digest is never
/// written.
///
/// Thin public wrapper — resolves the platform from `source` and delegates to
/// [`install_plugin_into_dir_with`], the seam tests drive with a
/// wiremock-backed `ModrinthClient::with_base` or an in-test stub platform.
pub(crate) async fn install_plugin_into_dir(
    data_dir: &std::path::Path,
    dest: &std::path::Path,
    source: ModSource,
    project_id: &str,
    version_id: &str,
    mc_version: &str,
    core: crate::servers_runtime::schema::ServerCore,
) -> crate::error::Result<crate::mods::dep_resolve::InstallMissingReport> {
    let platform = platform_for(source);
    install_plugin_into_dir_with(
        platform.as_ref(),
        data_dir,
        dest,
        project_id,
        version_id,
        mc_version,
        core,
    )
    .await
}

/// Cap on the visited-set BFS. The `visited` set already guarantees termination
/// (each project is enqueued at most once); this is a defensive backstop above
/// that guarantee, bounding a pathological dep graph.
const PLUGIN_DEP_VISIT_CAP: usize = 20;

/// Install kernel behind [`install_plugin_into_dir`], taking the `ModPlatform`
/// directly so tests can inject a wiremock base.
pub(crate) async fn install_plugin_into_dir_with(
    platform: &dyn crate::mods::platform::ModPlatform,
    data_dir: &std::path::Path,
    dest: &std::path::Path,
    project_id: &str,
    version_id: &str,
    mc_version: &str,
    core: crate::servers_runtime::schema::ServerCore,
) -> crate::error::Result<crate::mods::dep_resolve::InstallMissingReport> {
    // Own the borrowed inputs before the async block so the future does not hold
    // references into the caller's frame (robust if this is ever spawned).
    let data_dir = data_dir.to_path_buf();
    let dest = dest.to_path_buf();
    let project_id = project_id.to_string();
    let version_id = version_id.to_string();
    let mc_version = mc_version.to_string();
    crate::network::throttle::with_interactive(async move {
        use crate::mods::dep_resolve::InstallMissingReport;

        let data_dir = data_dir.as_path();
        let dest = dest.as_path();
        let mc = mc_version.as_str();
        let slugs = core.plugin_loader_slugs();
        let mut report = InstallMissingReport::default();
        let nop: crate::mods::install::ProgressFn = Box::new(|_, _, _| {});

        // 1. Resolve the chosen version among the project's plugin builds.
        let chosen = platform
            .plugin_versions(&project_id, Some(mc), slugs)
            .await?
            .into_iter()
            .find(|v| v.version_id == version_id)
            .ok_or_else(|| crate::error::Error::ModsNotFound {
                platform: "plugin".into(),
            })?;

        // 2. Dedup set = lowercased `.jar` filenames already enabled in `dest`
        //    (missing dir → empty set; the mods twin's collector, reused).
        let mut installed_filenames = enabled_jar_filenames(dest);

        // 3. The chosen primary. Already enabled → short-circuit to Ok with
        //    installed=[]. This DIVERGES from the mods twin, which re-copies the
        //    primary unconditionally (its instance registry can lag the disk);
        //    servers have no registry, so an enabled jar with the same filename
        //    IS the installed state, and its required closure — installed
        //    alongside it — is presumed satisfied too.
        let primary_low = chosen.primary_file.filename.to_ascii_lowercase();
        if !primary_low.is_empty() && installed_filenames.contains(&primary_low) {
            return Ok(report);
        }

        // The user explicitly picked this version, so its failures are HARD
        // errors (`?`), mirroring the twin's unconditional `?` on the primary —
        // an Ok report with the pick in `unresolved` would read as success.
        let filename = install_one_plugin(data_dir, dest, &chosen, &nop).await?;
        installed_filenames.insert(filename.to_ascii_lowercase());
        report.installed.push(filename);

        // 4. Visited-set BFS over declared REQUIRED deps, best-effort per dep
        //    (failures land in `unresolved`, the rest still install). `visited`
        //    keys on project_id (plugin deps are Modrinth-only in practice);
        //    the cap is a backstop above the visited-set termination guarantee.
        let mut visited: std::collections::HashSet<String> = std::collections::HashSet::new();
        visited.insert(chosen.project_id.clone());
        let mut queue: std::collections::VecDeque<ModVersion> = std::collections::VecDeque::new();
        enqueue_required_plugin_deps(
            platform,
            &chosen,
            mc,
            slugs,
            &mut visited,
            &mut queue,
            &mut report.unresolved,
        )
        .await;

        while let Some(v) = queue.pop_front() {
            if visited.len() > PLUGIN_DEP_VISIT_CAP {
                break;
            }

            // Already-enabled jar → skip entirely (download AND its dep walk):
            // the node is satisfied, so its required closure is presumed
            // satisfied too. This mirrors the mods twin, where
            // `resolve_closure`'s `installed_filenames` prunes traversal into an
            // already-present node.
            let filename_low = v.primary_file.filename.to_ascii_lowercase();
            if !filename_low.is_empty() && installed_filenames.contains(&filename_low) {
                continue;
            }

            match install_one_plugin(data_dir, dest, &v, &nop).await {
                Ok(filename) => {
                    installed_filenames.insert(filename.to_ascii_lowercase());
                    report.installed.push(filename);
                    // Enqueue this version's required deps only AFTER a
                    // successful install; a failed download does not expand.
                    enqueue_required_plugin_deps(
                        platform,
                        &v,
                        mc,
                        slugs,
                        &mut visited,
                        &mut queue,
                        &mut report.unresolved,
                    )
                    .await;
                }
                Err(_) => report.unresolved.push(v.name.clone()),
            }
        }

        Ok(report)
    })
    .await
}

/// Guard + fetch ONE plugin version into `dest`, returning the written
/// filename. Fail-closed gates fire before any I/O: an undistributable or
/// url-less file → [`Error::ModsDistributionDisabled`]; an unsafe filename →
/// [`Error::ModsUnsafeFilename`]; no verifiable digest →
/// [`Error::ModsSha1Unavailable`]. A sha1 file goes through the mods twin's
/// content-addressed cache; a sha256-only file (Hangar-hosted) downloads
/// directly with sha256 verification. The CALLER decides severity: hard `?`
/// for the user-picked primary, soft `unresolved` for dependencies.
async fn install_one_plugin(
    data_dir: &std::path::Path,
    dest: &std::path::Path,
    v: &ModVersion,
    progress: &crate::mods::install::ProgressFn,
) -> crate::error::Result<String> {
    // The url-empty check is a separate, independent signal from
    // distribution_allowed — not a case the two conditions "set together".
    // Modrinth's missing-primary-file fallback sets `url = "about:blank"`,
    // which is non-empty and would slip past an `is_empty()`-only check; its
    // `distribution_allowed: false` is what actually catches it. Hangar's
    // external-download versions are the mirror case: `url` is set (points at
    // the external page, not a file) while `distribution_allowed: false` is
    // what catches those too. Either flag alone already means "no fetchable
    // file"; `url.is_empty()` is kept as a defensive second signal for any
    // future platform that leaves `url` blank without setting the flag.
    if !v.primary_file.distribution_allowed || v.primary_file.url.is_empty() {
        return Err(crate::error::Error::ModsDistributionDisabled {
            platform: match v.source {
                ModSource::Modrinth => "modrinth",
                ModSource::Curseforge => "curseforge",
                ModSource::Ftb => "ftb", // FTB: pack-managed, not individually distributable.
                ModSource::Atlauncher => "atlauncher", // ATLauncher: pack-managed, not individually distributable.
                ModSource::Hangar => "hangar",
                // VT builds on demand, so its synthetic version carries an
                // empty `url` — the `url.is_empty()` guard above turns any
                // attempt to install one as a mod into this typed refusal
                // rather than a silent download of nothing.
                ModSource::VanillaTweaks => "vanillatweaks",
            }
            .into(),
            project_id: v.project_id.clone(),
        });
    }
    // Rejects empty filenames too (no Normal component).
    if !crate::servers_runtime::runtime::is_safe_mod_name(&v.primary_file.filename) {
        return Err(crate::error::Error::ModsUnsafeFilename {
            filename: v.primary_file.filename.clone(),
        });
    }
    let sha1 = v
        .primary_file
        .sha1
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let sha256 = v
        .primary_file
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if sha1.is_some() {
        // sha1 present → the mods twin's content-addressed cache path.
        copy_version_into_dir(data_dir, dest, v, progress).await
    } else if let Some(s256) = sha256 {
        // Hangar-hosted: no sha1, sha256 direct download instead.
        download_plugin_sha256_into_dir(dest, v, s256).await
    } else {
        // No verifiable digest → fail-closed, never written.
        Err(crate::error::Error::ModsSha1Unavailable)
    }
}

/// Enqueue the newest plugin build of each declared REQUIRED dependency of `v`
/// that has not been visited. A dep that resolves to zero versions (or errors)
/// is recorded straight into `unresolved` by its `project_id` — matching the
/// mods twin's best-effort "install what we can, name what we couldn't" stance.
///
/// Modrinth REQUIRED deps only — CurseForge `project_ref`s cannot be resolved on
/// the plugin platform (plugins are Modrinth/Hangar sourced) and are skipped.
async fn enqueue_required_plugin_deps(
    platform: &dyn crate::mods::platform::ModPlatform,
    v: &ModVersion,
    mc: &str,
    slugs: &[&str],
    visited: &mut std::collections::HashSet<String>,
    queue: &mut std::collections::VecDeque<ModVersion>,
    unresolved: &mut Vec<String>,
) {
    use crate::mods::platform::{DepKind, DepProjectRef};
    for dep in &v.deps {
        if dep.kind != DepKind::Required {
            continue;
        }
        let dep_pid = match &dep.project_ref {
            DepProjectRef::Modrinth { project_id, .. } => project_id.clone(),
            // Cross-source dep the plugin platform can't resolve — skip.
            DepProjectRef::Curseforge { .. } => continue,
        };
        if !visited.insert(dep_pid.clone()) {
            continue;
        }
        match platform.plugin_versions(&dep_pid, Some(mc), slugs).await {
            // Newest-first: the first entry is the newest compatible build.
            Ok(mut vs) if !vs.is_empty() => queue.push_back(vs.remove(0)),
            _ => unresolved.push(dep_pid),
        }
    }
}

// =========================================================================
// Transitive install-plan command (Task 3)
// =========================================================================

/// Resolve the full `InstallPlan` for `primary`:
/// - `required`: primary's transitive required closure (all must be installed)
/// - `optional`: each direct optional dep + its own transitive required sub-closure
/// - `incompatible` / `unresolvable`: refs from the primary's one-level scan
/// - `loader_requirements`: loader project refs (informational, not installed)
///
/// Already-installed mods are pruned from all lists.
#[tauri::command]
#[specta::specta]
pub async fn mods_resolve_install_plan(
    app: tauri::AppHandle,
    instance_id: String,
    primary: ModVersion,
    mc_version: String,
    loader: LoaderKind,
) -> crate::error::Result<InstallPlan> {
    crate::network::throttle::with_interactive(async move {
    use crate::mods::deps::{resolve_closure, ProjectKey};
    use std::sync::Arc;

    let root = instance_root(&app, &instance_id)?;
    // Mirror mods_install_with_deps: the same two views (`deps::InstalledView`),
    // so a dependency already satisfied — from this source or another — is not
    // offered for (re)install.
    let installed_mods = crate::mods::installed::list(&root).await?;
    let aliases = crate::mods::cross_ids::load_alias_map(&root, &installed_mods).await;
    let crate::mods::deps::InstalledView {
        keys: installed,
        enabled_filenames: installed_filenames,
    } = crate::mods::deps::installed_view(&installed_mods, &aliases);

    // Shared platform + loader-slug cache, cloned into each closure via Arc.
    let platform: Arc<dyn crate::mods::platform::ModPlatform> = platform_for(primary.source).into();
    let loader_cache = Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::<
        ProjectKey,
        bool,
    >::new()));

    // Factory: produce a fresh fetch closure that shares the Arc'd platform + cache.
    let make_fetch = || {
        let platform = platform.clone();
        let loader_cache = loader_cache.clone();
        let mc = mc_version.clone();
        move |v: ModVersion| {
            let platform = platform.clone();
            let loader_cache = loader_cache.clone();
            let mc = mc.clone();
            async move { fetch_one_level(platform.as_ref(), &loader_cache, &v, &mc, loader).await }
        }
    };

    // 1. One-level deps of the primary (required/optional/incompat/unresolvable).
    let top = fetch_one_level(
        platform.as_ref(),
        &loader_cache,
        &primary,
        &mc_version,
        loader,
    )
    .await?;

    // 2. Primary's transitive required closure; prune already-installed.
    //    The closure walker enqueues the root's required deps, so
    //    `primary_closure.required` already contains everything that a
    //    separate `direct_required` collect would have added — a second
    //    independent fetch would also open a theoretical version-skew
    //    window between two network calls to the same endpoint.
    let primary_closure = resolve_closure(
        std::slice::from_ref(&primary),
        &installed,
        &installed_filenames,
        make_fetch(),
    )
    .await?;
    // The transitive closure already includes the primary's direct requireds,
    // is deduplicated, and has installed mods pruned by `resolve_closure`.
    let mut required = primary_closure.required;

    // 2b. Best-effort: read the primary jar's manifest and fold in required
    //     libraries the platform metadata omitted (e.g. Waystones requires Balm,
    //     but CF metadata doesn't list it). Each resolved candidate brings its
    //     own transitive required sub-closure. Unresolved manifest ids are
    //     intentionally NOT surfaced here (InstallPlan.unresolvable carries
    //     DepProjectRefs, which a bare loader-id can't populate) — the preflight
    //     panel catches those. Reading the jar is best-effort: any failure
    //     yields no extras and preserves the prior behaviour.
    let extras_raw =
        manifest_extra_root_versions(&data_dir(&app)?, &primary, &mc_version, loader).await;
    // Only project `required` into owned versions and run the dedup pass when the
    // manifest actually yielded extras — the common case (no manifest extras)
    // skips the full clone + dedup entirely.
    let extras = if extras_raw.is_empty() {
        Vec::new()
    } else {
        let required_versions: Vec<ModVersion> =
            required.iter().map(|p| p.version.clone()).collect();
        dedup_extra_candidates(extras_raw, &installed, &installed_filenames, &required_versions)
    };
    if !extras.is_empty() {
        let mut excl = installed.clone();
        for p in &required {
            excl.insert(ProjectKey::of_version(&p.version));
        }
        for (_needed_id, cand, reason) in extras {
            if excl.contains(&ProjectKey::of_version(&cand)) {
                continue;
            }
            excl.insert(ProjectKey::of_version(&cand));
            let sub = resolve_closure(
                std::slice::from_ref(&cand),
                &excl,
                &installed_filenames,
                make_fetch(),
            )
            .await?;
            for p in sub.required {
                excl.insert(ProjectKey::of_version(&p.version));
                required.push(p);
            }
            // Carry the real range-aware reason threaded by
            // `manifest_extra_root_versions` (Task 7) for the candidate itself.
            required.push(PlannedDep {
                version: cand,
                selection_reason: reason,
            });
        }
    }

    // 3. Each direct optional + its transitive required sub-closure,
    //    excluding primary's requireds + installed.
    let mut exclude = installed.clone();
    for p in &required {
        exclude.insert(ProjectKey::of_version(&p.version));
    }
    let mut optional = Vec::new();
    // Skip loaders AND optionals already installed in this instance — offering
    // to "install" a mod the user already has is confusing. (The required list
    // is already installed-pruned by resolve_closure; this does the same for
    // the top-level optionals.)
    for opt in top.optional.iter().filter(|n| {
        !n.is_loader
            && !installed.contains(&ProjectKey::of_version(&n.version))
            && !installed_filenames.contains(&n.version.primary_file.filename.to_ascii_lowercase())
    }) {
        let sub = resolve_closure(
            std::slice::from_ref(&opt.version),
            &exclude,
            &installed_filenames,
            make_fetch(),
        )
        .await?;
        optional.push(OptionalDep {
            version: opt.version.clone(),
            requires: dedup_planned(sub.required.into_iter()),
        });
    }

    // 4. Loader refs seen at the primary's top level.
    let loader_requirements = top
        .required
        .iter()
        .chain(top.optional.iter())
        .filter(|n| n.is_loader)
        .map(|n| version_to_ref(&n.version))
        .collect();

    Ok(InstallPlan {
        required,
        optional,
        incompatible: top.incompatible,
        unresolvable: top.unresolvable,
        loader_requirements,
    })
    })
    .await
}

/// Reconciled view of `{instance}/.minecraft/mods/`: any jar present is
/// listed (with synthesized metadata if it wasn't installed via the
/// launcher), and stale registry entries with no file on disk are dropped.
#[tauri::command]
#[specta::specta]
pub async fn mods_list_installed(
    app: tauri::AppHandle,
    instance_id: String,
) -> crate::error::Result<Vec<InstalledMod>> {
    let inst_root = instance_root(&app, &instance_id)?;
    // Best-effort: a failed name repair must never fail the listing.
    if let Err(e) = backfill_display_names(&app, &inst_root).await {
        crate::diag!("[mods] display-name backfill failed: {e}");
    }
    // The ONLY caller of the taking form. Every other command uses `list` and
    // leaves the marker standing, so an external change cannot be swallowed by
    // whichever background listing happened to run first.
    let (mods, pending) = crate::mods::installed::list_taking_external_change(&inst_root).await?;
    if pending {
        // Fire-and-forget, exactly like the other mod events: a failed emit must
        // never fail the listing itself.
        let _ = ModsReconciled {
            instance_id: instance_id.clone(),
        }
        .emit(&app);
    }
    Ok(mods)
}

/// Rename `<name>.jar` to `<name>.jar.disabled` and flip the registry
/// flag so the next launch skips this mod. Emits `mod-toggle` with
/// `enabled: false`.
///
/// Under the shared maintenance claim: refused with `InstanceBusy` while a
/// long operation (a pack update, a mod migration, a clone, a world migration)
/// holds the instance; still allowed while the game runs.
#[tauri::command]
#[specta::specta]
pub async fn mods_disable(
    app: tauri::AppHandle,
    instance_id: String,
    sha1: String,
) -> crate::error::Result<()> {
    let write = crate::instances::maintenance::claim_shared_write(&instance_id)?;
    let inst_root = instance_root(&app, &instance_id)?;
    let identity = mod_identity(&inst_root, &sha1).await;
    crate::mods::install::disable(&inst_root, &sha1).await?;
    if let Some((name, version)) = identity {
        crate::journal::record(
            &inst_root,
            crate::journal::content_versioned(
                crate::journal::ContentAction::ModDisabled,
                name,
                version,
                None,
            ),
        );
    }
    drop(write);
    let _ = ModToggle {
        instance_id,
        sha1,
        enabled: false,
    }
    .emit(&app);
    Ok(())
}

/// Inverse of `mods_disable`. Emits `mod-toggle` with `enabled: true`.
/// Same shared maintenance claim as `mods_disable`.
#[tauri::command]
#[specta::specta]
pub async fn mods_enable(
    app: tauri::AppHandle,
    instance_id: String,
    sha1: String,
) -> crate::error::Result<()> {
    let write = crate::instances::maintenance::claim_shared_write(&instance_id)?;
    let inst_root = instance_root(&app, &instance_id)?;
    let identity = mod_identity(&inst_root, &sha1).await;
    crate::mods::install::enable(&inst_root, &sha1).await?;
    if let Some((name, version)) = identity {
        crate::journal::record(
            &inst_root,
            crate::journal::content_versioned(
                crate::journal::ContentAction::ModEnabled,
                name,
                version,
                None,
            ),
        );
    }
    drop(write);
    let _ = ModToggle {
        instance_id,
        sha1,
        enabled: true,
    }
    .emit(&app);
    Ok(())
}

/// Move the jar (enabled or disabled flavor) into the instance's trash and drop
/// its registry row; `mods_restore_uninstalled` undoes it until the entry is
/// purged (older than ten minutes at a later uninstall, or the next launcher
/// start). The shared cache copy survives. An unknown sha is already gone and
/// is skipped — the receipt then lists no items. Emits `mod-uninstalled` per
/// removed mod. Same shared maintenance claim as `mods_disable`.
#[tauri::command]
#[specta::specta]
pub async fn mods_uninstall(
    app: tauri::AppHandle,
    instance_id: String,
    sha1: String,
) -> crate::error::Result<crate::mods::trash::UninstallReceipt> {
    let write = crate::instances::maintenance::claim_shared_write(&instance_id)?;
    let inst_root = instance_root(&app, &instance_id)?;
    let trashed = crate::mods::trash::uninstall_to_trash(
        &inst_root,
        std::slice::from_ref(&sha1),
        std::time::SystemTime::now(),
    )
    .await?;
    drop(write);
    Ok(announce_trashed(&app, &instance_id, &inst_root, trashed))
}

/// `mods_uninstall` for several mods: ONE trash entry and ONE token, so a bulk
/// removal is one undo.
#[tauri::command]
#[specta::specta]
pub async fn mods_uninstall_many(
    app: tauri::AppHandle,
    instance_id: String,
    sha1s: Vec<String>,
) -> crate::error::Result<crate::mods::trash::UninstallReceipt> {
    let write = crate::instances::maintenance::claim_shared_write(&instance_id)?;
    let inst_root = instance_root(&app, &instance_id)?;
    let trashed =
        crate::mods::trash::uninstall_to_trash(&inst_root, &sha1s, std::time::SystemTime::now())
            .await?;
    drop(write);
    Ok(announce_trashed(&app, &instance_id, &inst_root, trashed))
}

/// One `ModRemoved` journal row and one `mod-uninstalled` per removed mod.
pub(crate) fn announce_trashed(
    app: &tauri::AppHandle,
    instance_id: &str,
    inst_root: &std::path::Path,
    trashed: crate::mods::trash::Trashed,
) -> crate::mods::trash::UninstallReceipt {
    for row in &trashed.removed {
        crate::journal::record(
            inst_root,
            crate::journal::content_versioned(
                crate::journal::ContentAction::ModRemoved,
                row.name.clone(),
                row.version_number.clone(),
                None,
            ),
        );
        let _ = ModUninstalled {
            instance_id: instance_id.to_string(),
            sha1: row.sha1.clone(),
        }
        .emit(app);
    }
    trashed.receipt
}

/// Undo a `mods_uninstall[_many]`: put the token's jars back and re-add their
/// registry rows verbatim. Never overwrites — a taken name or a project that is
/// installed again is skipped with its reason. `expired` when the entry was
/// purged. Emits `mod-installed` per restored mod, also for the ones restored
/// before an item failed (those jars ARE back). Shared maintenance claim.
#[tauri::command]
#[specta::specta]
pub async fn mods_restore_uninstalled(
    app: tauri::AppHandle,
    instance_id: String,
    token: String,
) -> crate::error::Result<crate::mods::trash::RestoreReport> {
    let write = crate::instances::maintenance::claim_shared_write(&instance_id)?;
    let inst_root = instance_root(&app, &instance_id)?;
    let outcome = crate::mods::trash::restore(&inst_root, &token).await?;
    drop(write);
    for row in &outcome.rows {
        crate::journal::record(
            &inst_root,
            crate::journal::content_versioned(
                crate::journal::ContentAction::ModRestored,
                row.name.clone(),
                None,
                row.version_number.clone(),
            ),
        );
        let _ = ModInstalled {
            instance_id: instance_id.clone(),
            sha1: row.sha1.clone(),
            filename: row.filename.clone(),
            name: row.name.clone(),
        }
        .emit(&app);
    }
    match outcome.failure {
        Some(e) => Err(e),
        None => Ok(outcome.report),
    }
}

/// Check every eligible installed user-mod for a newer version. For
/// each mod with platform identity that is not a modpack-origin mod,
/// ask for the versions available on the instance's MC + loader and
/// classify the result. Modrinth mods are answered from one hash batch
/// wherever that answer is provably the per-project listing's
/// (2026-09-21 spec, D7); the rest ask per project. A single mod's
/// query failure becomes that mod's `CheckFailed` state — the command
/// fails wholesale only on a catastrophic error (instance missing,
/// registry or hold list unreadable). Modpack-origin and hand-dropped mods
/// are absent from the result, and so are projects on hold
/// (`mods_set_hold`). The result is persisted for `mods_last_update_check`.
#[tauri::command]
#[specta::specta]
pub async fn mods_check_updates(
    app: tauri::AppHandle,
    instance_id: String,
) -> crate::error::Result<Vec<crate::mods::updates::ModUpdateCheck>> {
    use crate::mods::hash_probe::{BatchFailure, HashProbeCache};
    use crate::mods::updates::{
        batch_update_state, check_identity, classify_update, ModUpdateCheck, ModUpdateState,
    };
    use futures_util::stream::{self, StreamExt};

    let inst_root = instance_root(&app, &instance_id)?;
    let (mc_version, loader) = read_active_mc_and_loader(&app, &instance_id)?;
    let installed = crate::mods::installed::list(&inst_root).await?;
    let pack_origin = crate::mods::installed::get_pack_origin(&inst_root).await?;
    // Held projects are not checked at all (D9). An unreadable hold file fails
    // the check: offering an update the user said no to is the wrong answer.
    let holds = crate::mods::holds::load(&inst_root).await?;

    // Bound platform polling so a large instance doesn't fan out dozens of
    // simultaneous requests (which intermittently trips per-IP rate limits).
    const CHECK_UPDATES_CONCURRENCY: usize = 6;

    // Eligible mods paired with their original index, so output order
    // matches the installed list after the unordered concurrent poll.
    // Each task OWNS its `InstalledMod` (a small clone): borrowing `m`
    // across the `.await` made the `.map` closure fail the higher-ranked
    // lifetime bound `buffer_unordered` requires (`FnOnce` not general
    // enough). Owning the few fields each task needs sidesteps that.
    // Collecting eagerly here (rather than feeding the borrowing
    // `filter_map` straight to `stream::iter`) is what decouples those
    // borrows from the async closure's lifetimes — passing the lazy
    // iterator directly re-triggers the same HRTB failure.
    let eligible: Vec<(usize, InstalledMod, ModSource, String, String)> = installed
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            check_identity(m, pack_origin.as_ref(), &holds).map(
                |(source, project_id, version_id)| (i, m.clone(), source, project_id, version_id),
            )
        })
        .collect();

    // Batch half: keyed by the REGISTRY sha1 — the update check is a statement
    // about the registered file, as `classify_update` has always been.
    let modrinth_shas: Vec<String> = eligible
        .iter()
        .filter(|(_, _, source, _, _)| *source == ModSource::Modrinth)
        .map(|(_, m, _, _, _)| m.sha1.to_ascii_lowercase())
        .collect();
    let snapshot = HashProbeCache::global()
        .snapshot(
            &crate::mods::modrinth::ModrinthClient::new(),
            &modrinth_shas,
            &mc_version,
            loader,
        )
        .await;

    let mut results: Vec<(usize, ModUpdateCheck)> = Vec::with_capacity(eligible.len());
    let mut residue = Vec::new();
    for (i, m, source, project_id, version_id) in eligible {
        let decided = match (source, &snapshot) {
            (ModSource::Modrinth, Ok(snap)) => {
                let h = m.sha1.to_ascii_lowercase();
                match (snap.own.get(&h), snap.latest.get(&h)) {
                    (Some(own), Some(latest)) => batch_update_state(
                        &version_id,
                        &project_id,
                        &mc_version,
                        loader,
                        own.as_ref(),
                        latest,
                    ),
                    // Missing from the snapshot: decline, never guess.
                    _ => None,
                }
            }
            // Asked and failed — what a failed per-mod query has always
            // produced. The transport detail is in the launcher log.
            (ModSource::Modrinth, Err(BatchFailure::Unavailable)) => {
                Some(ModUpdateState::CheckFailed {
                    reason: "Modrinth could not be reached".into(),
                })
            }
            // CurseForge, or a refused request shape: the per-project listing.
            _ => None,
        };
        match decided {
            Some(state) => results.push((i, update_row(&m, source, project_id, version_id, state))),
            None => residue.push((i, m, source, project_id, version_id)),
        }
    }

    // Bounded-concurrency per-project poll for the residue — identical
    // per-mod semantics to before: same `classify_update`, same
    // `CheckFailed`-on-error.
    let listed: Vec<(usize, ModUpdateCheck)> = stream::iter(residue)
        .map(|(i, m, source, project_id, version_id)| {
            let mc = mc_version.clone();
            async move {
                let state = match cached_versions(source, &project_id, &mc, loader).await {
                    Ok(versions) => classify_update(&m, &versions),
                    Err(e) => ModUpdateState::CheckFailed {
                        reason: e.to_string(),
                    },
                };
                (i, update_row(&m, source, project_id, version_id, state))
            }
        })
        .buffer_unordered(CHECK_UPDATES_CONCURRENCY)
        .collect()
        .await;
    results.extend(listed);

    // Restore installed-list order: the poll yields completions out of order.
    results.sort_by_key(|(i, _)| *i);
    let results: Vec<ModUpdateCheck> = results.into_iter().map(|(_, c)| c).collect();
    // Persisted so «проверено …» and the badges survive a restart (D9). A failed
    // write costs only that: the fresh answer is still returned.
    let stored = crate::mods::update_check_store::StoredUpdateCheck {
        checked_at_secs: crate::mods::update_check_store::now_secs(),
        results: results.clone(),
    };
    if let Err(e) = crate::mods::update_check_store::save(&inst_root, &stored).await {
        crate::diag!(
            "mods: update check save failed ({}): {e}",
            crate::mods::update_check_store::store_path(&inst_root).display()
        );
    }
    Ok(results)
}

/// The last `mods_check_updates` result, with rows only for jars still installed
/// and projects not on hold. `None` = never checked, or the stored check is
/// unreadable (logged). Read-only.
#[tauri::command]
#[specta::specta]
pub async fn mods_last_update_check(
    app: tauri::AppHandle,
    instance_id: String,
) -> crate::error::Result<Option<crate::mods::update_check_store::StoredUpdateCheck>> {
    let inst_root = instance_root(&app, &instance_id)?;
    let Some(stored) = crate::mods::update_check_store::load(&inst_root).await else {
        return Ok(None);
    };
    let installed = crate::mods::installed::list(&inst_root).await?;
    let holds = crate::mods::holds::load(&inst_root).await?;
    Ok(Some(crate::mods::update_check_store::current_rows(
        stored, &installed, &holds,
    )))
}

/// The instance's held projects (`mods_set_hold`). Read-only.
#[tauri::command]
#[specta::specta]
pub async fn mods_list_holds(
    app: tauri::AppHandle,
    instance_id: String,
) -> crate::error::Result<Vec<crate::mods::holds::HeldProject>> {
    let inst_root = instance_root(&app, &instance_id)?;
    crate::mods::holds::load(&inst_root).await
}

/// Hold a project at its installed version («Не обновлять») or release it.
/// Keyed by project, so it survives updates and restores. Shared claim.
#[tauri::command]
#[specta::specta]
pub async fn mods_set_hold(
    app: tauri::AppHandle,
    instance_id: String,
    source: ModSource,
    project_id: String,
    hold: bool,
) -> crate::error::Result<()> {
    let write = crate::instances::maintenance::claim_shared_write(&instance_id)?;
    let inst_root = instance_root(&app, &instance_id)?;
    let project = crate::mods::holds::HeldProject { source, project_id };
    crate::mods::holds::set(&inst_root, project, hold).await?;
    drop(write);
    Ok(())
}

/// One `mods_check_updates` row.
fn update_row(
    m: &InstalledMod,
    source: ModSource,
    project_id: String,
    current_version_id: String,
    state: crate::mods::updates::ModUpdateState,
) -> crate::mods::updates::ModUpdateCheck {
    crate::mods::updates::ModUpdateCheck {
        sha1: m.sha1.clone(),
        name: m.name.clone(),
        source,
        project_id,
        current_version_id,
        current_version_number: m.version_number.clone(),
        state,
    }
}

/// The instance's modpack origin reduced to chip data: the pack name
/// and the SHA-1s of its bundled `mods/` files. `None` for an instance
/// that was not created from a modpack import.
#[tauri::command]
#[specta::specta]
pub async fn mods_pack_origin_summary(
    app: tauri::AppHandle,
    instance_id: String,
) -> crate::error::Result<Option<crate::mods::updates::PackOriginSummary>> {
    let inst_root = instance_root(&app, &instance_id)?;
    let pack_origin = crate::mods::installed::get_pack_origin(&inst_root).await?;
    Ok(pack_origin
        .as_ref()
        .map(crate::mods::updates::pack_origin_summary))
}

/// What one learning pass of [`mods_learn_cross_ids`] found.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct CrossIdsOutcome {
    /// How many installed projects got (or changed) their id on the other platform. Above zero,
    /// the dependency graph is stale: the command says so with `ModsCrossIdsLearned`.
    pub learned: u32,
}

/// One alias of an installed project: its id on the other platform, with its own identity.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct CrossAlias {
    pub alias_source: ModSource,
    pub alias_project_id: String,
    pub own_source: ModSource,
    pub own_project_id: String,
}

/// The instance's alias map (spec 2026-10-08 aliases-everywhere D3): each id on the other
/// platform an installed project is known by, with that project's own identity — what the
/// Browse badge and the version pickers consult besides the rows' own keys. Read-only; the
/// registry read reconciles, as `mods_list_installed`'s does. A sidecar that exists and cannot be
/// read is an error (the caller keeps what it had); an absent or unparsable one is no aliases.
#[tauri::command]
#[specta::specta]
pub async fn mods_cross_aliases(
    app: tauri::AppHandle,
    instance_id: String,
) -> crate::error::Result<Vec<CrossAlias>> {
    let inst_root = instance_root(&app, &instance_id)?;
    let rows = crate::mods::installed::list(&inst_root).await?;
    // A sidecar that is there and cannot be read is an error here, not «no aliases»: the browser
    // then keeps the map it had instead of dropping every alias match until the next read.
    let disk = crate::mods::cross_ids::read(&inst_root)
        .await
        .map_err(|e| {
            crate::error::Error::io(
                crate::mods::cross_ids::path(&inst_root)
                    .display()
                    .to_string(),
                e,
            )
        })?;
    let map = crate::mods::cross_ids::alias_map(&disk, &rows);
    let mut out: Vec<CrossAlias> = map
        .pairs()
        .map(
            |((alias_source, alias_id), (own_source, own_id))| CrossAlias {
                alias_source: *alias_source,
                alias_project_id: alias_id.clone(),
                own_source: *own_source,
                own_project_id: own_id.clone(),
            },
        )
        .collect();
    // A stable order for a map that has none.
    out.sort_by(|a, b| {
        (&a.alias_project_id, &a.own_project_id).cmp(&(&b.alias_project_id, &b.own_project_id))
    });
    Ok(out)
}

/// Learn the installed jars' identities on the other platform from their bytes (spec
/// 2026-10-08): Modrinth jars on CurseForge (Murmur2 confirmed by SHA-1, needs a key), CurseForge
/// jars on Modrinth (SHA-1). Best-effort and cheap when there is nothing to ask: no request and
/// no file read. Persists only its own sidecar, `lucerna/cross-ids.json`.
#[tauri::command]
#[specta::specta]
pub async fn mods_learn_cross_ids(
    app: tauri::AppHandle,
    instance_id: String,
) -> crate::error::Result<CrossIdsOutcome> {
    let inst_root = instance_root(&app, &instance_id)?;
    let cf_key = crate::mods::curseforge::keyring::resolve();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        // A clock before 1970 only makes every absent answer look fresh: asked again a week on.
        .unwrap_or(0);
    let learned = crate::mods::cross_ids::learn(
        &inst_root,
        "https://api.modrinth.com",
        "https://api.curseforge.com",
        cf_key.as_deref(),
        now,
    )
    .await?;
    announce_cross_ids(&app, &instance_id, learned);
    Ok(CrossIdsOutcome { learned })
}

/// Identify the instance's modpack override-bundled mods by file hash
/// and backfill their platform identity into the registry. Returns the
/// number of mods newly resolved. Best-effort and idempotent: a no-op
/// (returns 0) for instances that were not modpack-imported, or whose
/// pack mods are all already identified or already attempted.
#[tauri::command]
#[specta::specta]
pub async fn mods_enrich_pack_mods(
    app: tauri::AppHandle,
    instance_id: String,
) -> crate::error::Result<u32> {
    let inst_root = instance_root(&app, &instance_id)?;
    let cf_key = crate::mods::curseforge::keyring::resolve();
    crate::mods::enrich::enrich_instance(
        &inst_root,
        "https://api.modrinth.com",
        "https://api.curseforge.com",
        cf_key.as_deref(),
    )
    .await
}

/// Apply one mod update: resolve `target`'s required dependencies,
/// pre-warm the cache, swap the old jar (`old_sha1`) for `target` plus
/// the dependencies the instance does not already have, and preserve the old
/// mod's enabled state. Emits `mod-install-progress` during downloads,
/// `mod-uninstalled` for the old jar, `mod-installed` per landed mod, and
/// `mod-install-failed` on error. Optional dependencies are intentionally not
/// installed — see the spec ("Dependencies on update").
///
/// "Already has" is the install path's rule (`deps::prune_update_deps`): the
/// dependency's project is installed at any version, enabled or not, or an
/// enabled jar of the same file name is. Such a library is left as it is — no
/// second copy, no re-install over its record, a disabled one stays disabled.
/// So is one whose jar carries a mod-id an installed jar (the outgoing one
/// aside) already carries — the same mod from the other platform with other
/// bytes, or a fork — left out and reported `Skipped` (spec 2026-10-09
/// same-mod-by-id D4).
///
/// `target` is re-resolved through `find_version` — the same gate, the same
/// typed `ModVersionNotForInstance` and the same `allow_off_platform` consent
/// as `mods_install_with_deps` — so every network step happens before the old
/// jar is touched. The swap itself runs in a content transaction (`mods::txn`):
/// a local filesystem failure there puts the old version back and returns the
/// original error.
///
/// After the swap the new row inherits the outgoing row's `requires` edges
/// plus whatever this update resolved that was not installed before
/// (`orphans::requires_edges`).
///
/// Returns the `InstallSummary` a fresh install returns — the dependencies it
/// installed included (`update_summary`).
///
/// Under the shared maintenance claim for the whole update, as
/// `mods_install_with_deps`.
#[tauri::command]
#[specta::specta]
pub async fn mods_update_one(
    app: tauri::AppHandle,
    instance_id: String,
    old_sha1: String,
    target: ModVersion,
    allow_off_platform: bool,
) -> crate::error::Result<crate::mods::platform::InstallSummary> {
    let target = VersionRef {
        source: target.source,
        project_id: target.project_id,
        version_id: target.version_id,
    };
    // Held across the download and the swap: an exclusive claim taken between
    // them would rewrite `mods/` while this removes the old jar.
    let write = crate::instances::maintenance::claim_shared_write(&instance_id)?;
    update_mod_to(
        &write,
        app,
        instance_id,
        old_sha1,
        target,
        allow_off_platform,
    )
    .await
}

/// The body of [`mods_update_one`], for a caller that knows the version by its
/// id. `_claim`: the caller's shared claim on this instance, held to the end.
pub(crate) async fn update_mod_to(
    _claim: &crate::instances::maintenance::SharedWriteGuard,
    app: tauri::AppHandle,
    instance_id: String,
    old_sha1: String,
    target_ref: VersionRef,
    allow_off_platform: bool,
) -> crate::error::Result<crate::mods::platform::InstallSummary> {
    let updated: crate::error::Result<crate::mods::platform::InstallSummary> =
        crate::network::throttle::with_interactive(async move {
            let inst_root = instance_root(&app, &instance_id)?;
            let dd = data_dir(&app)?;
            let (mc_version, loader) = read_active_mc_and_loader(&app, &instance_id)?;

            // The same gate as an install: the target is resolved by its id
            // BEFORE anything is fetched or touched, a build the platform does
            // not list for this instance is refused unless the user agreed, and
            // from here on `target` is the PLATFORM'S record of that id — not
            // whatever the caller sent.
            let mut platform = platform_for(target_ref.source);
            let target = find_version(
                &mut platform,
                &target_ref,
                &mc_version,
                loader,
                allow_off_platform,
            )
            .await?;

            // Required dependencies of the target version (optional deps skipped),
            // as the platform resolves them: one level, and blind to what this
            // instance already has.
            let resolved = platform.resolve_deps(&target, &mc_version, loader).await?;
            let resolved_required: Vec<ModVersion> =
                resolved.required.into_iter().map(|r| r.version).collect();

            // ONE registry snapshot, taken before any jar is downloaded or anything
            // is touched: what the update may skip, the outgoing version's name for
            // the journal, and its `requires` edges. An unreadable registry stops
            // the update HERE — `update_one` would fail on the very same read later.
            let registry_before = crate::mods::installed::list(&inst_root).await?;
            let aliases =
                crate::mods::cross_ids::load_alias_map(&inst_root, &registry_before).await;
            // Only the dependencies the instance will not already have once the old
            // jar is swapped out, by the install path's rule: a library that is
            // installed — at another version, from another source under the same
            // file name, or switched off — is left exactly as it is.
            let required_deps = crate::mods::deps::prune_update_deps(
                &registry_before,
                &aliases,
                &old_sha1,
                &target,
                &resolved_required,
            );
            // Progress events tagged with the target's project_id so the UI can
            // route the bar to the right card (same pattern as install).
            //
            // Unlike `mods_install_with_deps`, there is no manifest-extras
            // discovery step here. The new dependencies' reads below count «k of
            // N» over the dependencies; then `update_one` sets `count.total` to
            // `1 + required_deps.len()` before its cache-warm loop, so `count`
            // never observes a `0` total while anything downloads.
            let app_for_progress = app.clone();
            let instance_id_for_progress = instance_id.clone();
            let project_id_for_progress = target.project_id.clone();
            let count = std::sync::Arc::new(crate::mods::install::ProgressCount::default());
            let count_for_progress = count.clone();
            let prog: crate::mods::install::ProgressFn = Box::new(move |phase, done, total| {
                let (current, item_total) = count_for_progress.snapshot();
                let payload = match phase {
                    crate::mods::install::ModInstallPhase::Downloading => {
                        ModInstallProgress::Downloading {
                            instance_id: instance_id_for_progress.clone(),
                            project_id: project_id_for_progress.clone(),
                            bytes_done: done as f64,
                            bytes_total: total.map(|t| t as f64),
                            current,
                            total: item_total,
                        }
                    }
                    crate::mods::install::ModInstallPhase::Verifying => {
                        ModInstallProgress::Verifying {
                            instance_id: instance_id_for_progress.clone(),
                            project_id: project_id_for_progress.clone(),
                            bytes_done: done as f64,
                            current,
                            total: item_total,
                        }
                    }
                    crate::mods::install::ModInstallPhase::Copying => ModInstallProgress::Copying {
                        instance_id: instance_id_for_progress.clone(),
                        project_id: project_id_for_progress.clone(),
                        current,
                        total: item_total,
                    },
                };
                let _ = payload.emit(&app_for_progress);
            });

            // A dependency whose mod the instance already has under another project — the
            // same mod-id the loader reads — or that an earlier one carries is left out (spec
            // 2026-10-09 same-mod-by-id D4). The outgoing row does not count: it leaves. Read
            // from the download cache `update_one` fetches into anyway, guards first; the reads
            // are the dependencies' downloads, so they drive the «k of N» counter. Nothing to
            // check — the common update — reads nothing.
            let mut skipped_details = Vec::new();
            let mut skipped_ids = std::collections::HashSet::new();
            let required_deps = if required_deps.is_empty() {
                required_deps
            } else {
                for d in &required_deps {
                    crate::mods::install::guard_version(d)?;
                }
                let era = crate::mods::local::descriptor_era(&mc_version);
                let have: Vec<InstalledIds> =
                    installed_loader_ids(&app, &inst_root, loader, &mc_version)
                        .await?
                        .into_iter()
                        .filter(|r| !r.sha1.eq_ignore_ascii_case(&old_sha1))
                        .collect();
                count.total.store(
                    required_deps.len() as u32,
                    std::sync::atomic::Ordering::Relaxed,
                );
                let mut dep_ids = Vec::with_capacity(required_deps.len());
                for (k, d) in required_deps.iter().enumerate() {
                    count
                        .current
                        .store(k as u32 + 1, std::sync::atomic::Ordering::Relaxed);
                    dep_ids.push(planned_loader_ids(&dd, d, loader, era, &prog).await?);
                }
                let plan: Vec<&ModVersion> = required_deps.iter().collect();
                let dropped = drop_conflicting(&inst_root, &plan, &dep_ids, &have).await;
                announce_cross_ids(&app, &instance_id, dropped.learned);
                skipped_details = dropped.details;
                let (kept, skipped): (Vec<_>, Vec<_>) = required_deps
                    .into_iter()
                    .enumerate()
                    .partition(|(i, _)| !dropped.at.contains(i));
                skipped_ids = skipped.into_iter().map(|(_, v)| v.project_id).collect();
                kept.into_iter().map(|(_, v)| v).collect()
            };

            // The summary's names, in `update_one`'s install order — the target, then
            // the PRUNED list it is handed below, so `update_summary` zips each name
            // with its own outcome. Cache-first and before anything is touched, like
            // every other network step here.
            let install_seq: Vec<ModVersion> = std::iter::once(target.clone())
                .chain(required_deps.iter().cloned())
                .collect();
            let titles = project_titles_for(&app, &install_seq).await;

            let target_project_id = target.project_id.clone();
            let previous = registry_before
                .iter()
                .find(|m| m.sha1.eq_ignore_ascii_case(&old_sha1))
                .map(|m| (m.name.clone(), m.version_number.clone()));
            // From the resolver's FULL answer, not the pruned list — as before the
            // pruning existed. `requires_edges` carries every edge the outgoing row
            // had (so one to a library this update now skips survives) and claims
            // no library that was installed before this update.
            // «Installed before» is the pruner's view: a library the user had under its other
            // platform's id is not claimed either (spec 2026-10-08 aliases-everywhere).
            let installed_before =
                crate::mods::deps::installed_view(&registry_before, &aliases).keys;
            // A dependency left out as the same mod as an installed jar is no edge: what
            // answers for it was there before, which `requires_edges` never claims.
            let requires = crate::mods::orphans::requires_edges(
                &registry_before,
                &installed_before,
                Some(old_sha1.as_str()),
                resolved_required
                    .iter()
                    .filter(|v| !skipped_ids.contains(&v.project_id)),
            );
            let target_name = target.name.clone();
            let target_version = target.version_number.clone();
            match crate::mods::install::update_one(
                &dd,
                &inst_root,
                &old_sha1,
                target,
                required_deps,
                &prog,
                &count,
            )
            .await
            {
                Ok(outcome) => {
                    crate::journal::record(
                        &inst_root,
                        crate::journal::content_versioned(
                            crate::journal::ContentAction::ModUpdated,
                            target_name,
                            previous.and_then(|(_, v)| v),
                            Some(target_version),
                        ),
                    );
                    let new_sha1 = outcome.primary.sha1.clone();
                    let _ = ModUninstalled {
                        instance_id: instance_id.clone(),
                        sha1: outcome.removed_sha1,
                    }
                    .emit(&app);
                    let landed: Vec<crate::mods::install::Installed> =
                        std::iter::once(outcome.primary)
                            .chain(outcome.deps)
                            .collect();
                    for inst in &landed {
                        let _ = ModInstalled {
                            instance_id: instance_id.clone(),
                            sha1: inst.sha1.clone(),
                            filename: inst.filename.clone(),
                            name: inst.name.clone(),
                        }
                        .emit(&app);
                    }
                    // The edges are written LAST and, as on the install path, are
                    // not the update's verdict (`finish_update`).
                    let mut summary = update_summary(&install_seq, &landed, &titles);
                    summary.details.extend(skipped_details);
                    Ok(finish_update(&instance_id, &inst_root, &new_sha1, requires, summary).await)
                }
                Err(e) => {
                    let _ = ModInstallFailed {
                        instance_id: instance_id.clone(),
                        project_id: target_project_id,
                        error: e.clone(),
                    }
                    .emit(&app);
                    // The update was undone (`update_one` rolls its swap back):
                    // any view that read the instance mid-swap reads it again.
                    let _ = ModsReconciled {
                        instance_id: instance_id.clone(),
                    }
                    .emit(&app);
                    Err(e)
                }
            }
        })
        .await;
    updated
}

/// Inspect a local mod `.jar`: read its descriptor and judge loader-family and
/// platform (Minecraft / loader-version range) compatibility against the
/// target instance.
///
/// Not write-free despite the name: the Connector probe below goes through
/// `installed::list`, which reconciles the registry against the mods folder and
/// persists when that changes. No *mod* file is touched.
///
/// Reads the instance's loader version off the record — same pattern as
/// `scan_instance_mod_compat` / `instance_dependency_preflight` — since the
/// platform axis needs it and a caller-supplied one could go stale or answer
/// about an instance that no longer exists.
#[tauri::command]
#[specta::specta]
pub async fn mods_inspect_local(
    app: tauri::AppHandle,
    instance_id: String,
    jar_path: String,
) -> crate::error::Result<crate::mods::local::CompatVerdict> {
    let inst = crate::instances::read_instance(&app, &instance_id)?;
    let root = instance_root(&app, &instance_id)?;
    let bytes =
        tokio::fs::read(&jar_path)
            .await
            .map_err(|e| crate::error::Error::ModsInstancePath {
                path: jar_path.clone(),
                details: format!("{} ({})", e, e.kind()),
            })?;
    // `inspect_jar` itself is infallible (best-effort, like every other jar
    // reader in this module) — surface a genuinely unreadable/non-jar file as
    // an error up front, or it would silently fall through as "no mismatch
    // detected" and let the user install garbage bytes.
    crate::mods::local::read_jar_meta(&bytes)?;
    // The drop dialog must make the same judgement the Installed tab does: on a
    // Sinytra Connector profile, warning "this Fabric jar won't load" about a
    // jar Connector will happily remap is the same false alarm, one step earlier.
    let connector = crate::mods::local::instance_has_connector(&root).await;
    Ok(crate::mods::local::inspect_jar(
        &bytes,
        inst.loader,
        &inst.mc_version,
        inst.loader_version.as_deref(),
        connector,
    ))
}

/// Install a local mod `.jar` into the instance as a manual mod. Emits
/// `mod-installed` on success so the Installed view refreshes the same
/// way it does after a platform install. Under the shared maintenance claim.
#[tauri::command]
#[specta::specta]
pub async fn mods_install_local(
    app: tauri::AppHandle,
    instance_id: String,
    jar_path: String,
) -> crate::error::Result<crate::mods::platform::InstalledMod> {
    let write = crate::instances::maintenance::claim_shared_write(&instance_id)?;
    let inst_root = instance_root(&app, &instance_id)?;
    let bytes =
        tokio::fs::read(&jar_path)
            .await
            .map_err(|e| crate::error::Error::ModsInstancePath {
                path: jar_path.clone(),
                details: format!("{} ({})", e, e.kind()),
            })?;
    let filename = std::path::Path::new(&jar_path)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| crate::error::Error::ModsInstancePath {
            path: jar_path.clone(),
            details: "dropped path has no filename".into(),
        })?
        .to_string();
    let meta = crate::mods::local::read_jar_meta(&bytes)?;
    let inst = crate::mods::local::install_local(
        &inst_root,
        &filename,
        &bytes,
        meta.display_name.as_deref(),
    )
    .await?;
    // A hand-dropped jar carries no platform version, so `to_version` stays
    // `None` — the history says "installed", not "installed vX" it cannot know.
    crate::journal::record(
        &inst_root,
        crate::journal::content(
            crate::journal::ContentAction::ModInstalled,
            inst.name.clone(),
        ),
    );
    drop(write);
    let _ = ModInstalled {
        instance_id,
        sha1: inst.sha1.clone(),
        filename: inst.filename.clone(),
        name: inst.name.clone(),
    }
    .emit(&app);
    Ok(inst)
}

/// Everything the compat classifier needs about one ENABLED installed mod.
struct GatheredMod {
    readable: bool,
    admission: crate::mods::local::JarAdmission,
    verdict: crate::mods::mc_compat::PlatformVerdict,
    mc_fit_bounded: bool,
    /// The jar's declared `minecraft` range, verbatim — message-only.
    declared_mc: Option<String>,
    identity: Result<(ModSource, String), crate::mods::migration::Ineligible>,
    availability: crate::mods::compat::LiveAvailability,
    /// Newest listed version number, when the platform answered with any.
    newest: Option<String>,
}

impl GatheredMod {
    fn class(&self) -> crate::mods::compat::ModPlatformClass {
        use crate::mods::compat::{classify, ClassifyFacts, IdentityKind};
        use crate::mods::migration::Ineligible;
        classify(&ClassifyFacts {
            readable: self.readable,
            rejected: self.admission == crate::mods::local::JarAdmission::Rejected,
            verdict: &self.verdict,
            mc_fit_bounded: self.mc_fit_bounded,
            identity: match &self.identity {
                Ok(_) => IdentityKind::Project,
                Err(Ineligible::PackOrigin) => IdentityKind::PackOwned,
                Err(Ineligible::NoProject) => IdentityKind::NoModPage,
            },
            availability: self.availability,
        })
    }
}

/// The ONE I/O pass behind both the compatibility chip's live half and the
/// migration plan (2026-09-20 spec, D8): jar facts through the shared reader,
/// one identity predicate (D2), one existence question per askable mod under
/// the loader that actually opens the jar (D3), weighed per file (D4) —
/// index-aligned with `installed`, which the caller has already filtered to
/// enabled mods. The questions are answered by `compat_probe::resolve_asks`:
/// the hash batch where exact, the per-project listing for the rest
/// (2026-09-21 spec). `on_tick(done, total)` reports the questions settled.
#[allow(clippy::too_many_arguments)]
async fn gather_compat_facts(
    inst_root: &std::path::Path,
    cache_path: Option<&std::path::Path>,
    installed: &[crate::mods::platform::InstalledMod],
    pack_origin: Option<&crate::mods::installed::PackOrigin>,
    mc: &str,
    loader: LoaderKind,
    loader_version: Option<&str>,
    on_tick: impl FnMut(u32, u32) + Send,
) -> Vec<GatheredMod> {
    use crate::mods::compat::LiveAvailability;
    use crate::mods::compat_probe::{resolve_asks, Ask};
    use crate::mods::local::{jar_admission, probe_loader, JarAdmission, JarFactsReader};
    use crate::mods::mc_compat::{mc_fit_is_bounded, platform_verdict, PlatformVerdict};
    use crate::mods::migration::Ineligible;
    use crate::mods::updates::{is_pack_origin_mod, replaceable_identity};

    let dir = crate::mods::installed::mods_dir(inst_root);
    let era = crate::mods::local::descriptor_era(mc);
    // Once for the whole pass: on a Connector profile every Fabric jar's
    // admission depends on this one fact.
    let connector = crate::mods::local::connector_installed(&dir, installed).await;

    // 1. Offline facts, sequentially — one blocking zip read at a time.
    let mut reader = JarFactsReader::open(&dir, cache_path);
    let mut out: Vec<GatheredMod> = Vec::with_capacity(installed.len());
    let mut asks: Vec<Ask> = Vec::new();
    // `ask_rows[k]` is the `out` row `asks[k]` answers for.
    let mut ask_rows: Vec<usize> = Vec::new();
    for (i, m) in installed.iter().enumerate() {
        let (disk_sha, facts) = reader.read(&m.filename).await;
        let identity = if is_pack_origin_mod(m, pack_origin) {
            Err(Ineligible::PackOrigin)
        } else {
            replaceable_identity(m, pack_origin).ok_or(Ineligible::NoProject)
        };
        let (readable, admission, verdict, mc_fit_bounded, declared_mc, ask_loader) = match &facts {
            Some((meta, manifest)) => {
                let admission = jar_admission(meta, loader, mc, connector);
                (
                    true,
                    admission,
                    platform_verdict(manifest, mc, loader, loader_version, era),
                    mc_fit_is_bounded(manifest, mc, loader, loader_version, era),
                    manifest
                        .platform
                        .iter()
                        .find(|d| d.dep_id == "minecraft")
                        .map(|d| d.range.clone()),
                    probe_loader(meta, admission, loader),
                )
            }
            // Could not read the jar: nothing is claimed and nothing is asked.
            None => (
                false,
                JarAdmission::Native,
                PlatformVerdict::Unknown,
                false,
                None,
                loader,
            ),
        };
        // Ask only where the answer can change the class: a readable jar the
        // instance opens, whose own declarations do not already condemn it.
        // Never on a Vanilla instance — nothing loads there, the instance-level
        // banner says so, and «no release for Vanilla» per jar would be noise.
        let askable = readable
            && loader != LoaderKind::Vanilla
            && admission != JarAdmission::Rejected
            && !matches!(verdict, PlatformVerdict::Violated { .. });
        if let (true, Ok((source, project_id))) = (askable, &identity) {
            ask_rows.push(i);
            asks.push(Ask {
                source: *source,
                project_id: project_id.clone(),
                loader: ask_loader,
                on_disk_sha1: disk_sha,
                registry_sha1: m.sha1.clone(),
                registry_version_id: m.version_id.clone(),
                verdict_fits: matches!(verdict, PlatformVerdict::Fits),
            });
        }
        out.push(GatheredMod {
            readable,
            admission,
            verdict,
            mc_fit_bounded,
            declared_mc,
            identity,
            availability: LiveAvailability::NotAsked,
            newest: None,
        });
    }
    reader.finish();

    // 2. Existence questions: the hash batch where its answer is provably the
    //    listing's, the per-project listing — through the shared, coalescing
    //    version cache, keyed by loader so a Fabric and a NeoForge question
    //    about one project cannot collide — for the rest.
    let resolved = resolve_asks(
        &asks,
        mc,
        &crate::mods::modrinth::ModrinthClient::new(),
        crate::mods::hash_probe::HashProbeCache::global(),
        |source, project_id, ask_loader| {
            let mc = mc.to_string();
            async move { cached_versions(source, &project_id, &mc, ask_loader).await }
        },
        on_tick,
    )
    .await;
    for (row, r) in ask_rows.into_iter().zip(resolved) {
        out[row].availability = r.availability;
        out[row].newest = r.newest;
    }
    out
}

/// For each installed mod in `id`, report whether any platform version
/// exists for the given target `mc` + `loader` — asked in one hash batch
/// per probe loader where that answer is exact, per project otherwise.
/// Non-destructive — no files are modified.
///
/// Mods with no platform identity (hand-dropped jars) and pack-origin
/// mods report [`ModCompatStatus::Unknown`]. A single mod's query
/// failure becomes [`ModCompatStatus::Unknown`] for that mod — the
/// command fails wholesale only on a catastrophic error (instance
/// missing, registry unreadable).
///
/// Both this command and `mods_plan_mc_migration` are projections of
/// `gather_compat_facts` — see the 2026-09-20 spec, D8.
#[tauri::command]
#[specta::specta]
pub async fn check_instance_mod_compat(
    app: tauri::AppHandle,
    id: String,
    mc: String,
    loader: crate::instances::schema::LoaderKind,
) -> crate::error::Result<Vec<crate::mods::compat::ModCompat>> {
    let inst_root = instance_root(&app, &id)?;
    let inst = crate::instances::read_instance(&app, &id)?;
    // Disabled mods are out of scope for every detector (locked decision,
    // 2026-08-03) — the loader never opens them.
    let installed: Vec<_> = crate::mods::installed::list(&inst_root)
        .await?
        .into_iter()
        .filter(|m| m.enabled)
        .collect();
    let pack_origin = crate::mods::installed::get_pack_origin(&inst_root).await?;
    // The loader VERSION is the record's — and only while the record still
    // describes the platform the frontend asked about. Mid-change they differ,
    // and measuring a range against another loader's number line would
    // manufacture violations; `None` makes the loader axis go silent instead.
    let loader_version = if inst.mc_version == mc && inst.loader == loader {
        inst.loader_version.clone()
    } else {
        None
    };
    let cache = jar_scan_cache_path(&app);
    let gathered = gather_compat_facts(
        &inst_root,
        cache.as_deref(),
        &installed,
        pack_origin.as_ref(),
        &mc,
        loader,
        loader_version.as_deref(),
        |_, _| {},
    )
    .await;
    Ok(installed
        .iter()
        .zip(gathered)
        .map(|(m, g)| {
            let class = g.class();
            crate::mods::compat::ModCompat {
                sha1: m.sha1.clone(),
                name: m.name.clone(),
                status: crate::mods::compat::compat_status(class, g.newest),
            }
        })
        .collect())
}

/// Offline loader-compatibility + platform scan of an instance's installed
/// mods (Layer 1). Network-free; reads each jar's descriptor.
///
/// Takes only the instance id: the MC version, loader and loader version are
/// read from the instance record here, not supplied by the caller. A frontend
/// that can pass a stale or partial platform triple is a frontend that can
/// make this scan answer about an instance that does not exist.
#[tauri::command]
#[specta::specta]
pub async fn scan_instance_mod_compat(
    app: tauri::AppHandle,
    id: String,
) -> crate::error::Result<Vec<crate::mods::compat::ModLocalCompat>> {
    let inst_root = instance_root(&app, &id)?;
    let inst = crate::instances::read_instance(&app, &id)?;
    let cache = jar_scan_cache_path(&app);
    crate::mods::local::scan_instance(
        &inst_root,
        cache.as_deref(),
        inst.loader,
        &inst.mc_version,
        inst.loader_version.as_deref(),
    )
    .await
}

/// Plan a Minecraft-version-change mod migration for `instance_id`: for every
/// installed mod, judge its jar against the instance's CURRENT platform
/// (`mc_compat::platform_verdict`, computed fresh here — not read off
/// `scan_instance`, whose `ModLocalCompat.platform_mismatch` bool already
/// collapses `Fits` and `Unknown` into the same `false`, which is exactly the
/// distinction design decision #4 needs to keep). Violated mods with a
/// [`replaceable_identity`](crate::mods::updates::replaceable_identity) are
/// asked, bounded-concurrency, for a build at the instance's current MC +
/// loader; each replaceable target's declared required deps are then asked
/// for too (same shape again), so anything a later apply would ALSO need to
/// pull in — e.g. BiomesOPlenty's mandatory `terrablender` + `glitchcore` —
/// is visible in the plan before anything is installed. Fits/Unknown mods are
/// weighed by `gather_compat_facts` — the same pass the compatibility chip
/// runs — and bucketed by `compat::classify`: a page listing THIS file
/// confirms an undeclared jar, a page listing nothing flags only a jar that
/// makes no bounded statement of its own. Never applies anything: this command
/// only reads and queries.
///
/// Reports progress on `on_progress` — the phase and `done / total` — so the
/// dialog can say how far along it is. Runs at interactive priority: a modal
/// the user is waiting on outranks a background sweep in the host queue.
#[tauri::command]
#[specta::specta]
pub async fn mods_plan_mc_migration(
    app: tauri::AppHandle,
    instance_id: String,
    on_progress: Channel<crate::mods::migration::MigrationPlanProgress>,
) -> crate::error::Result<crate::mods::migration::McMigrationPlan> {
    use crate::mods::mc_compat::PlatformVerdict;
    use crate::mods::migration::{
        build_migration_plan, fold_new_dependencies, CandidateQuery, MigrationPlanPhase,
        MigrationPlanProgress, ModMigrationInput, TargetRequirement,
    };
    use futures_util::stream::{self, StreamExt};

    // Same bound as `check_instance_mod_compat` / `mods_check_updates` —
    // dozens of simultaneous requests intermittently trip per-IP rate limits.
    const CHECK_UPDATES_CONCURRENCY: usize = 6;

    // Progress is advisory: a dialog closed mid-plan has dropped its end of
    // the channel, and a failed send must not fail the plan it was reporting.
    let report = |phase: MigrationPlanPhase, done: u32, total: u32| {
        if total > 0 {
            let _ = on_progress.send(MigrationPlanProgress { phase, done, total });
        }
    };

    crate::network::throttle::with_interactive(async move {
        let inst_root = instance_root(&app, &instance_id)?;
        let inst = crate::instances::read_instance(&app, &instance_id)?;
        // Disabled mods are out of scope (locked decision, 2026-08-03): they are
        // neither judged nor offered for replacement — observed live (2026-08-11),
        // the plan re-offered «Отключить» for a mod the user had already disabled
        // through this very dialog. To migrate a disabled mod, re-enable it first.
        // This also keeps the plan's counts consistent with the chip, which reads
        // the (enabled-only) offline scan.
        let installed: Vec<_> = crate::mods::installed::list(&inst_root)
            .await?
            .into_iter()
            .filter(|m| m.enabled)
            .collect();
        let pack_origin = crate::mods::installed::get_pack_origin(&inst_root).await?;

        let mc = inst.mc_version.clone();
        let loader = inst.loader;
        let cache = jar_scan_cache_path(&app);

        // 1 + 2b. Offline facts and existence probes — the SAME pass the chip's
        //    live check runs, so the two surfaces judge the same mods by the same
        //    facts (2026-09-20 spec, D8).
        let gathered = gather_compat_facts(
            &inst_root,
            cache.as_deref(),
            &installed,
            pack_origin.as_ref(),
            &mc,
            loader,
            inst.loader_version.as_deref(),
            |done, total| report(MigrationPlanPhase::CheckingInstalled, done, total),
        )
        .await;
        let mut inputs: Vec<ModMigrationInput> = installed
            .iter()
            .zip(gathered)
            .map(|(m, g)| ModMigrationInput {
                sha1: m.sha1.clone(),
                name: m.name.clone(),
                family_mismatch: g.admission == crate::mods::local::JarAdmission::Rejected,
                readable: g.readable,
                mc_fit_bounded: g.mc_fit_bounded,
                availability: g.availability,
                declared_mc: g.declared_mc,
                identity: g.identity,
                verdict: g.verdict,
                candidate: None,
            })
            .collect();

        // 2. REPLACEMENT queries — uncached, because the answer picks a concrete
        //    install target — for every mod the loader will reject (`Violated`, or
        //    rejected by family) that has a project to ask. Always the instance's
        //    own loader: the launcher does not propose Fabric builds for a
        //    Connector instance.
        let queries: Vec<(usize, ModSource, String)> = inputs
            .iter()
            .enumerate()
            .filter_map(|(i, inp)| {
                let broken =
                    inp.family_mismatch || matches!(inp.verdict, PlatformVerdict::Violated { .. });
                match (broken, &inp.identity) {
                    (true, Ok((source, project_id))) => Some((i, *source, project_id.clone())),
                    _ => None,
                }
            })
            .collect();

        // safe: bounded by the installed list, nowhere near 2^32.
        let query_total = queries.len() as u32;
        report(MigrationPlanPhase::FindingReplacements, 0, query_total);
        let mut results: Vec<(usize, CandidateQuery)> = Vec::with_capacity(queries.len());
        let mut pending = std::pin::pin!(stream::iter(queries)
            .map(|(i, source, project_id)| {
                let mc = mc.clone();
                async move {
                    let query = match platform_for(source)
                        .versions(&project_id, Some(&mc), Some(loader))
                        .await
                    {
                        Ok(versions) => CandidateQuery::Found(versions),
                        Err(_) => CandidateQuery::Failed,
                    };
                    (i, query)
                }
            })
            .buffer_unordered(CHECK_UPDATES_CONCURRENCY));
        while let Some(r) = pending.next().await {
            results.push(r);
            report(
                MigrationPlanPhase::FindingReplacements,
                results.len() as u32,
                query_total,
            );
        }
        for (i, q) in results {
            inputs[i].candidate = Some(q);
        }

        // 3. Pure bucketing: fits / replaceable / stranded / unjudged.
        let mut plan = build_migration_plan(inputs);

        // 4. Replacement closure: for every replaceable row's chosen target,
        //    resolve its declared required deps ONCE (the same
        //    `ModPlatform::resolve_deps` call `mods_update_one` itself makes —
        //    but here only to SHOW what it would pull in, never to install
        //    anything). A failed resolution degrades to "no extra deps found for
        //    this target" rather than failing the whole plan — this is a
        //    best-effort enrichment on top of an already-useful plan, not a
        //    field the caller can act on by itself.
        let dep_queries: Vec<(usize, ModVersion)> = plan
            .replaceable
            .iter()
            .enumerate()
            .map(|(i, row)| (i, row.target.clone()))
            .collect();
        // safe: bounded by the installed list.
        let dep_total = dep_queries.len() as u32;
        report(MigrationPlanPhase::ResolvingDependencies, 0, dep_total);
        let mut dep_results: Vec<(usize, Vec<ModVersion>)> = Vec::with_capacity(dep_queries.len());
        let mut pending = std::pin::pin!(stream::iter(dep_queries)
            .map(|(i, target)| {
                let mc = mc.clone();
                async move {
                    let required = match platform_for(target.source)
                        .resolve_deps(&target, &mc, loader)
                        .await
                    {
                        Ok(resolved) => resolved.required.into_iter().map(|r| r.version).collect(),
                        Err(_) => Vec::new(),
                    };
                    (i, required)
                }
            })
            .buffer_unordered(CHECK_UPDATES_CONCURRENCY));
        while let Some(r) = pending.next().await {
            dep_results.push(r);
            report(
                MigrationPlanPhase::ResolvingDependencies,
                dep_results.len() as u32,
                dep_total,
            );
        }
        let mut required_by_row: Vec<Vec<ModVersion>> = vec![Vec::new(); plan.replaceable.len()];
        for (i, required) in dep_results {
            required_by_row[i] = required;
        }
        let requirements: Vec<TargetRequirement> = plan
            .replaceable
            .iter()
            .zip(required_by_row)
            .map(|(row, required)| TargetRequirement {
                row_name: row.name.clone(),
                required,
            })
            .collect();

        // 5. What the instance already has a jar for, regardless of fit — the
        //    "post-migration mod set already contains this" test. The row → key
        //    rule of `deps::installed_view`, which `mods_install_with_deps`
        //    / `mods_resolve_install_plan` use for the same purpose — applied to
        //    this plan's `installed`, which holds enabled rows only (see above),
        //    with their ids on the other platform (spec 2026-10-08).
        let aliases = crate::mods::cross_ids::load_alias_map(&inst_root, &installed).await;
        let already_installed = crate::mods::deps::installed_view(&installed, &aliases).keys;
        plan.new_dependencies = fold_new_dependencies(&requirements, &already_installed);

        // 6. The pack-level verdict (2026-09-15 pack-origin remedy spec, D1). A
        //    pack-owned stranded mod cannot be fixed per mod: the remedy is the
        //    pack's. Asked only when such a row exists and the instance records
        //    which pack version it came from — otherwise no request is made.
        let has_pack_row = plan
            .stranded
            .iter()
            .any(|r| matches!(r.reason, crate::mods::migration::StrandedReason::PackOrigin));
        if let (true, Some(source), Some(project_id), Some(version_id)) = (
            has_pack_row,
            inst.mrpack_source,
            inst.mrpack_project_id.as_deref(),
            inst.mrpack_version_id.as_deref(),
        ) {
            let versions = match crate::mods::modpack::source::modpack_source_for(source)
                .get_versions(project_id)
                .await
            {
                Ok(v) => Some(v),
                // Reported to the user as `PackVerdict::Unavailable`, never as a
                // platform claim; the cause goes to the diagnostics log.
                Err(e) => {
                    crate::diag!(
                        "[mods] migration plan: pack versions for {project_id} failed: {e}"
                    );
                    None
                }
            };
            plan.pack = Some(crate::mods::migration::pack_verdict(
                versions.as_deref(),
                version_id,
                // Never the platform's opaque project id: the profile's own name
                // is the one the user knows.
                inst.mrpack_name.as_deref().unwrap_or(&inst.name),
                inst.mrpack_version.as_deref().unwrap_or_default(),
                &mc,
                loader.modrinth_slug(),
            ));
        } else if has_pack_row
            && crate::mods::modpack::friend::view::is_from_friend(&inst_root, &inst)
        {
            plan.pack = Some(crate::mods::migration::PackVerdict::FromFriend);
        }

        Ok(plan)
    })
    .await
}

/// Per-action progress closure for `mods_apply_mc_migration`, tagged with
/// `project_id` so the UI routes the bar to the right row — the same shape
/// `mods_update_one` / `mods_install_with_deps` already build inline, factored
/// out here because this command builds one per action instead of once per
/// command call.
fn migration_progress_fn(
    app: tauri::AppHandle,
    instance_id: String,
    project_id: String,
    count: std::sync::Arc<crate::mods::install::ProgressCount>,
) -> crate::mods::install::ProgressFn {
    Box::new(move |phase, done, total| {
        let (current, item_total) = count.snapshot();
        let payload = match phase {
            crate::mods::install::ModInstallPhase::Downloading => ModInstallProgress::Downloading {
                instance_id: instance_id.clone(),
                project_id: project_id.clone(),
                bytes_done: done as f64,
                bytes_total: total.map(|t| t as f64),
                current,
                total: item_total,
            },
            crate::mods::install::ModInstallPhase::Verifying => ModInstallProgress::Verifying {
                instance_id: instance_id.clone(),
                project_id: project_id.clone(),
                bytes_done: done as f64,
                current,
                total: item_total,
            },
            crate::mods::install::ModInstallPhase::Copying => ModInstallProgress::Copying {
                instance_id: instance_id.clone(),
                project_id: project_id.clone(),
                current,
                total: item_total,
            },
        };
        let _ = payload.emit(&app);
    })
}

/// Build one [`crate::tasks::TaskDetail`] row for an install-type migration
/// action. Mirrors [`mod_install_details`]'s outcome-mapping byte-for-byte
/// (`placement: None` → `Unchanged`, never a false `Installed`) — cannot
/// reuse that helper directly: it zips a whole `install_seq` against a whole
/// `installed_all` from one atomic batch, and migration actions apply one at
/// a time, each with its own independent target/outcome pair.
fn migration_task_detail(
    target: &ModVersion,
    inst: &crate::mods::install::Installed,
) -> crate::tasks::TaskDetail {
    let outcome = match inst.placement {
        Some(placement) => crate::tasks::DetailOutcome::Installed {
            fetched: inst.fetched,
            placement,
        },
        None => crate::tasks::DetailOutcome::Unchanged,
    };
    crate::tasks::TaskDetail {
        name: target.name.clone(),
        install_path: format!("mods/{}", inst.filename),
        origin: target.source.into(),
        host: crate::network::request::host_of(&target.primary_file.url),
        bytes: Some(target.primary_file.size),
        sha1: {
            let s = inst.sha1.trim();
            if s.is_empty() {
                None
            } else {
                Some(s.to_string())
            }
        },
        outcome,
    }
}

/// Apply a Minecraft-version-change mod migration the user has already
/// reviewed via `mods_plan_mc_migration` and settled into `selections`.
///
/// Never calls `mods_update_one`: that command resolves `target`'s required
/// dependencies afresh via `ModPlatform::resolve_deps`, and an apply must
/// install exactly what the reviewed plan showed — the plan resolved every
/// replacement's dependencies once, across all rows, and the user settled
/// each jar it touches (BiomesOPlenty mandatorily requires `terrablender` +
/// `glitchcore`; see the `mods::migration` module doc). This command drives
/// [`crate::mods::install::update_one`] with an EMPTY required-deps list —
/// the plan already resolved and pruned what each replacement needs — and
/// [`crate::mods::install::install_one`] directly, never `resolve_deps`
/// again.
///
/// Every action [`crate::mods::migration::resolve_migration_selections`]
/// produces runs independently, in sequence — never as one atomic batch —
/// so one row's failure is recorded in its own
/// [`crate::mods::migration::McMigrationRowOutcome::Failed`] and every other
/// row's already-applied change stands. Emits the same
/// `mod-install-progress` / `mod-installed` / `mod-uninstalled` /
/// `mod-toggle` / `mod-install-failed` events the single-mod commands already
/// emit. For the install-type rows only, persists ONE aggregate
/// `.lucerna/reports/<taskId>.json` via [`crate::reports::mint_and_record`] —
/// the same task registry [`mods_install_with_deps`] uses for its own
/// multi-file installs — rather than growing a private progress surface.
#[tauri::command]
#[specta::specta]
pub async fn mods_apply_mc_migration(
    app: tauri::AppHandle,
    instance_id: String,
    selections: crate::mods::migration::McMigrationSelections,
) -> crate::error::Result<crate::mods::migration::McMigrationReport> {
    use crate::mods::migration::{
        resolve_migration_selections, McMigrationReport, McMigrationRowOutcome, MigrationAction,
    };

    // The instance's maintenance claim for the whole apply, refused with
    // `InstanceBusy` while the game runs or is mid-launch (`is_running` alone
    // stays false for the whole spawn pipeline) or while another long
    // operation holds it. Rows run one by one with `.await`s between them, so
    // an entry-only check would still let a modpack update, a world migration,
    // a clone or a launch land between two rows and see — or rewrite — a
    // half-migrated mod set. Single-mod installs, toggles and removals take the
    // shared claim, so they are refused meanwhile too, and this apply is
    // refused while one of them is still in flight. Every early `?` releases
    // the claim through `Drop`.
    let claim = crate::instances::maintenance::claim_write(&instance_id)?;

    let inst_root = instance_root(&app, &instance_id)?;
    let dd = data_dir(&app)?;

    let actions = resolve_migration_selections(&selections);

    let mut outcomes: Vec<McMigrationRowOutcome> = Vec::with_capacity(actions.len());
    // Per-file provenance/outcome rows for the install-type actions only —
    // disable/remove have no "install" shape to report through `reports`
    // (mirrors `mods_disable` / `mods_uninstall`, which journal but never
    // mint a report either).
    let mut details: Vec<crate::tasks::TaskDetail> = Vec::new();
    // Journal writes for install-type rows are deferred until the report id
    // is minted below, so every one of them can carry `.with_report_id(...)`.
    let mut pending_journal: Vec<crate::journal::JournalEvent> = Vec::new();

    for action in actions {
        match action {
            MigrationAction::Replace { old_sha1, target } => {
                let previous = mod_identity(&inst_root, &old_sha1).await;
                let target_project_id = target.project_id.clone();
                let target_name = target.name.clone();
                let target_version = target.version_number.clone();
                let target_for_detail = target.clone();

                let count = std::sync::Arc::new(crate::mods::install::ProgressCount::default());
                let prog = migration_progress_fn(
                    app.clone(),
                    instance_id.clone(),
                    target_project_id.clone(),
                    count.clone(),
                );

                match crate::mods::install::update_one(
                    &dd,
                    &inst_root,
                    &old_sha1,
                    target,
                    Vec::new(),
                    &prog,
                    &count,
                )
                .await
                {
                    Ok(outcome) => {
                        let _ = ModUninstalled {
                            instance_id: instance_id.clone(),
                            sha1: outcome.removed_sha1.clone(),
                        }
                        .emit(&app);
                        let _ = ModInstalled {
                            instance_id: instance_id.clone(),
                            sha1: outcome.primary.sha1.clone(),
                            filename: outcome.primary.filename.clone(),
                            name: outcome.primary.name.clone(),
                        }
                        .emit(&app);
                        pending_journal.push(crate::journal::content_versioned(
                            crate::journal::ContentAction::ModUpdated,
                            outcome.primary.name.clone(),
                            previous.and_then(|(_, v)| v),
                            Some(target_version),
                        ));
                        details.push(migration_task_detail(&target_for_detail, &outcome.primary));
                        outcomes.push(McMigrationRowOutcome::Replaced {
                            old_sha1: outcome.removed_sha1,
                            name: outcome.primary.name,
                            new_sha1: outcome.primary.sha1,
                        });
                    }
                    Err(e) => {
                        let _ = ModInstallFailed {
                            instance_id: instance_id.clone(),
                            project_id: target_project_id,
                            error: e.clone(),
                        }
                        .emit(&app);
                        outcomes.push(McMigrationRowOutcome::Failed {
                            name: target_name,
                            error: e,
                        });
                    }
                }
            }
            MigrationAction::InstallNewDependency { target } => {
                let target_project_id = target.project_id.clone();
                let target_name = target.name.clone();
                let target_for_detail = target.clone();

                let count = std::sync::Arc::new(crate::mods::install::ProgressCount::default());
                // `install_one` never touches `count` itself (only
                // `update_one` / `install_batch` do, in their own item
                // loops) — stamp "1 of 1" up front so this action's ticks
                // read a sane current/total instead of 0/0.
                count.total.store(1, std::sync::atomic::Ordering::Relaxed);
                count.current.store(1, std::sync::atomic::Ordering::Relaxed);
                let prog = migration_progress_fn(
                    app.clone(),
                    instance_id.clone(),
                    target_project_id.clone(),
                    count.clone(),
                );

                match crate::mods::install::install_one(&dd, &inst_root, target, None, &prog).await
                {
                    Ok(inst) => {
                        let _ = ModInstalled {
                            instance_id: instance_id.clone(),
                            sha1: inst.sha1.clone(),
                            filename: inst.filename.clone(),
                            name: inst.name.clone(),
                        }
                        .emit(&app);
                        pending_journal.push(crate::journal::content(
                            crate::journal::ContentAction::ModInstalled,
                            inst.name.clone(),
                        ));
                        details.push(migration_task_detail(&target_for_detail, &inst));
                        outcomes.push(McMigrationRowOutcome::InstalledDependency {
                            name: inst.name,
                            sha1: inst.sha1,
                        });
                    }
                    Err(e) => {
                        let _ = ModInstallFailed {
                            instance_id: instance_id.clone(),
                            project_id: target_project_id,
                            error: e.clone(),
                        }
                        .emit(&app);
                        outcomes.push(McMigrationRowOutcome::Failed {
                            name: target_name,
                            error: e,
                        });
                    }
                }
            }
            MigrationAction::DisableStranded { sha1 } => {
                let identity = mod_identity(&inst_root, &sha1).await;
                let name = identity
                    .as_ref()
                    .map(|(n, _)| n.clone())
                    .unwrap_or_else(|| sha1.clone());
                match crate::mods::install::disable(&inst_root, &sha1).await {
                    Ok(()) => {
                        if let Some((n, v)) = identity {
                            crate::journal::record(
                                &inst_root,
                                crate::journal::content_versioned(
                                    crate::journal::ContentAction::ModDisabled,
                                    n,
                                    v,
                                    None,
                                ),
                            );
                        }
                        let _ = ModToggle {
                            instance_id: instance_id.clone(),
                            sha1: sha1.clone(),
                            enabled: false,
                        }
                        .emit(&app);
                        outcomes.push(McMigrationRowOutcome::Disabled { sha1, name });
                    }
                    Err(e) => outcomes.push(McMigrationRowOutcome::Failed { name, error: e }),
                }
            }
            MigrationAction::RemoveStranded { sha1 } => {
                let identity = mod_identity(&inst_root, &sha1).await;
                let name = identity
                    .as_ref()
                    .map(|(n, _)| n.clone())
                    .unwrap_or_else(|| sha1.clone());
                match crate::mods::install::uninstall(&inst_root, &sha1).await {
                    Ok(()) => {
                        if let Some((n, v)) = identity {
                            crate::journal::record(
                                &inst_root,
                                crate::journal::content_versioned(
                                    crate::journal::ContentAction::ModRemoved,
                                    n,
                                    v,
                                    None,
                                ),
                            );
                        }
                        let _ = ModUninstalled {
                            instance_id: instance_id.clone(),
                            sha1: sha1.clone(),
                        }
                        .emit(&app);
                        outcomes.push(McMigrationRowOutcome::Removed { sha1, name });
                    }
                    Err(e) => outcomes.push(McMigrationRowOutcome::Failed { name, error: e }),
                }
            }
        }
    }

    // Register with the operations/task registry — one aggregate report
    // covering every install-type row this apply touched — instead of
    // growing a private progress surface. Mirrors `mods_install_with_deps`.
    if !details.is_empty() {
        let task_id = crate::reports::mint_and_record(&inst_root, details);
        for event in pending_journal {
            crate::journal::record(&inst_root, event.with_report_id(task_id.clone()));
        }
    }

    // The report and its journal rows were the last write.
    drop(claim);
    Ok(McMigrationReport { outcomes })
}

/// Libraries that nothing would need once `removing` is gone, to offer for
/// removal with it. The registry's `requires` edges propose them; the jars
/// decide: a candidate whose removal together with `removing` (and the other
/// offers) would give a mod that stays enabled a pre-flight violation is
/// dropped (A14), however incomplete the edges are. An error — never an
/// unchecked offer — when the jars could not be read.
#[tauri::command]
#[specta::specta]
pub async fn mods_find_orphans(
    app: tauri::AppHandle,
    instance_id: String,
    removing: Vec<String>,
) -> crate::error::Result<Vec<crate::mods::platform::OrphanRef>> {
    let root = instance_root(&app, &instance_id)?;
    let mods = crate::mods::installed::list(&root).await?;
    let candidates = crate::mods::orphans::find_orphans(&mods, &removing);
    if candidates.is_empty() {
        return Ok(candidates);
    }
    let parsed = parsed_instance(&app, &instance_id).await?;
    let targets: std::collections::HashSet<String> = removing.into_iter().collect();
    let shas: Vec<String> = candidates.iter().map(|c| c.sha1.clone()).collect();
    let keep: std::collections::HashSet<String> =
        parsed.removable_with(&targets, &shas).into_iter().collect();
    Ok(candidates
        .into_iter()
        .filter(|c| keep.contains(&c.sha1))
        .collect())
}

/// Best-effort: read `primary`'s jar manifest and resolve required libraries
/// the platform metadata omitted. Returns `(needed_id, candidate,
/// selection_reason)` triples — the reason is the range-aware provenance the
/// install plan surfaces. Any error (no sha1, download failure, unreadable jar)
/// yields an empty vec so the install/plan proceeds exactly as before.
async fn manifest_extra_root_versions(
    dd: &std::path::Path,
    primary: &ModVersion,
    mc: &str,
    loader: LoaderKind,
) -> Vec<(String, ModVersion, crate::mods::platform::SelectionReason)> {
    let Some(sha) = primary
        .primary_file
        .sha1
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_ascii_lowercase())
    else {
        return Vec::new();
    };
    let nop: crate::mods::install::ProgressFn = Box::new(|_, _, _| {});
    let Ok(cached) = crate::mods::install::fetch_to_cache(
        dd,
        &primary.primary_file.url,
        &sha,
        primary.primary_file.size,
        "mods",
        &nop,
    )
    .await
    else {
        return Vec::new();
    };
    let Ok(bytes) = tokio::fs::read(&cached.path).await else {
        return Vec::new();
    };

    // Concrete clients; `CurseForgeClient::new()` resolves the keyring/embedded
    // key internally. Both route through `network::` — no raw HTTP added.
    let mr = crate::mods::modrinth::ModrinthClient::new();
    let cf = crate::mods::curseforge::CurseForgeClient::new();
    let mc_owned = mc.to_string();
    let (extras, unresolved) = crate::mods::dep_resolve::manifest_extra_roots(&bytes, |dep| {
        let mr = &mr;
        let cf = &cf;
        let mc = mc_owned.clone();
        async move {
            // Thread the manifest dep's declared range + family into selection;
            // an empty range string means "no constraint" → None.
            let range_owned = dep.range.trim().to_string();
            let range = if range_owned.is_empty() {
                None
            } else {
                Some((range_owned.as_str(), dep.family))
            };
            // Separate owned MC clones per lookup closure — each is captured by
            // its own `async move` future, so they cannot share one binding.
            let mr_mc = mc.clone();
            let cf_mc = mc;
            crate::mods::dep_resolve::resolve_missing_dep(
                &dep.dep_id,
                range,
                move |id| {
                    let mc = mr_mc.clone();
                    async move {
                        Ok(crate::mods::dep_resolve::modrinth_lookup(mr, &id, &mc, loader).await)
                    }
                },
                move |id| {
                    let mc = cf_mc.clone();
                    async move {
                        Ok(crate::mods::dep_resolve::curseforge_lookup(cf, &id, &mc, loader).await)
                    }
                },
            )
            .await
        }
    })
    .await;
    // Transparency: these bare loader/dep ids can't populate `InstallPlan.unresolvable`
    // (which holds `DepProjectRef`s) — the preflight panel is the user-facing backstop.
    // Leave a trace so the launcher log records what the resolver could not auto-resolve.
    if !unresolved.is_empty() {
        crate::diag!(
            "manifest_extra_roots: {} dep(s) could not be auto-resolved for '{}' ({}): {}",
            unresolved.len(),
            primary.name,
            primary.version_id,
            unresolved.join(", ")
        );
    }
    extras
        .into_iter()
        .map(|e| (e.needed_id, e.candidate, e.selection_reason))
        .collect()
}

/// Drop extra candidates already installed or already in the required set
/// (by source-specific ProjectKey or by lowercased jar filename). Pure/testable.
/// The `SelectionReason` rides through untouched — dedup keys off the candidate
/// only.
fn dedup_extra_candidates(
    extras: Vec<(String, ModVersion, crate::mods::platform::SelectionReason)>,
    installed: &std::collections::HashSet<ProjectKey>,
    installed_filenames: &std::collections::HashSet<String>,
    already_required: &[ModVersion],
) -> Vec<(String, ModVersion, crate::mods::platform::SelectionReason)> {
    let mut excl = installed.clone();
    for v in already_required {
        excl.insert(ProjectKey::of_version(v));
    }
    extras
        .into_iter()
        .filter(|(_id, c, _reason)| {
            let fresh = excl.insert(ProjectKey::of_version(c));
            fresh && !installed_filenames.contains(&c.primary_file.filename.to_ascii_lowercase())
        })
        .collect()
}

/// One question, asked in two places: which project provides this loader id?
///
/// Tries the requiring mod's declared platform dependencies first — for an
/// identified mod the platform states the dependency's project id outright, so
/// there is nothing to guess. Returns `None` when that is unavailable, and the
/// caller falls through to the slug/search path.
///
/// Shared by the panel's LABEL and its Install BUTTON on purpose: the panel
/// must never name a project the button would then refuse to install.
async fn resolve_dep_project(
    app: &tauri::AppHandle,
    requiring: &crate::mods::platform::InstalledMod,
    dep_id: &str,
    mc: &str,
    loader: LoaderKind,
) -> Option<crate::mods::dep_project::DepProject> {
    let cache_path = crate::paths::mods_cache_file(app).ok()?;
    let ttl = mod_metadata_ttl_days(app).ok()?;
    let mc_owned = mc.to_string();
    crate::mods::dep_project::resolve_via_requiring_mod(
        requiring,
        dep_id,
        |source, project_id, version_id| async move {
            // The instance's own facets, so this shares `version_cache` with
            // every other lookup for the same mod. The exact installed build is
            // preferred; when it is absent from that list — a stale jar the
            // instance no longer matches — the newest compatible build answers
            // instead. Both declare the same dependency IDS, which is all this
            // is read for; the version itself is never installed from here.
            let versions = cached_versions(source, &project_id, &mc_owned, loader)
                .await
                .ok()?;
            versions
                .iter()
                .find(|v| v.version_id == version_id)
                .or_else(|| versions.first())
                .cloned()
        },
        |source, ids| async move {
            let plat = platform_for(source);
            crate::mods::summary_cache::get_many(
                &cache_path,
                source,
                &ids,
                ttl,
                false,
                false,
                move |want: Vec<String>| async move {
                    let refs: Vec<&str> = want.iter().map(String::as_str).collect();
                    plat.summaries(&refs).await
                },
            )
            .await
        },
    )
    .await
}

/// One missing dependency to put a name to.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, specta::Type)]
pub struct DepNameQuery {
    /// SHA-1 of the mod that declared the dependency — the entry point to the
    /// platform metadata that names it.
    pub dependent_sha1: String,
    /// The bare loader mod-id, e.g. `forgeconfigapiport`.
    pub dep_id: String,
}

/// Which project a dependency id resolved to — enough to install it or open its
/// page without resolving the name again.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type)]
pub struct DepProjectKey {
    pub source: ModSource,
    pub project_id: String,
}

/// A dependency id, the mod that declared it, and what it resolved to.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, specta::Type)]
pub struct DepNameResolved {
    /// Part of the key: two mods can declare the same bare id and mean
    /// different projects (audit A-F3).
    pub dependent_sha1: String,
    pub dep_id: String,
    pub name: String,
    /// Always `Some` today — every resolution names its project — and kept an
    /// `Option` so a future name-only source needs no wire change.
    pub project: Option<DepProjectKey>,
}

/// Pure core of [`mods_resolve_dep_names`]: one resolution per
/// `(dependent_sha1, dep_id)`, never per bare `dep_id` — the old per-id dedup
/// handed every dependent whichever project the first one resolved to.
async fn dep_names_scoped<F, Fut>(
    queries: Vec<DepNameQuery>,
    installed: &[crate::mods::platform::InstalledMod],
    mut resolve: F,
) -> Vec<DepNameResolved>
where
    F: FnMut(crate::mods::platform::InstalledMod, String) -> Fut,
    Fut: std::future::Future<Output = Option<crate::mods::dep_project::DepProject>>,
{
    let mut seen: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
    let mut out: Vec<DepNameResolved> = Vec::new();
    for q in queries {
        if !seen.insert((q.dependent_sha1.clone(), q.dep_id.clone())) {
            continue; // the same pair asked twice
        }
        // A dependent the registry no longer lists has no metadata to ask.
        let Some(requiring) = installed.iter().find(|m| m.sha1 == q.dependent_sha1) else {
            continue;
        };
        if let Some(p) = resolve(requiring.clone(), q.dep_id.clone()).await {
            out.push(DepNameResolved {
                dependent_sha1: q.dependent_sha1,
                dep_id: q.dep_id,
                name: p.name,
                project: Some(DepProjectKey {
                    source: p.source,
                    project_id: p.project_id,
                }),
            });
        }
    }
    out
}

/// Human names for dependencies, keyed by `(dependent_sha1, dep_id)`, each with
/// the project it points at.
///
/// Best-effort per pair — anything unresolved is simply absent from the result
/// and the UI falls back to the id. Never invents a name: resolution goes
/// through the strict matcher, because unlike the install path there is no
/// downloaded jar here to check a guess against. Cache-first: the version
/// listings and project summaries it reads are cached, so the network is asked
/// only on a miss. The launch gate asks too, as it opens, and never waits for
/// the answer — nothing may sit between the user and Play: its rows show the id
/// until a name arrives.
#[tauri::command]
#[specta::specta]
pub async fn mods_resolve_dep_names(
    app: tauri::AppHandle,
    instance_id: String,
    queries: Vec<DepNameQuery>,
) -> crate::error::Result<Vec<DepNameResolved>> {
    let inst_root = instance_root(&app, &instance_id)?;
    let (mc_version, loader) = read_active_mc_and_loader(&app, &instance_id)?;
    let installed = crate::mods::installed::list(&inst_root).await?;
    let (app, mc) = (&app, mc_version.as_str());
    Ok(
        dep_names_scoped(queries, &installed, move |requiring, dep_id| async move {
            resolve_dep_project(app, &requiring, &dep_id, mc, loader).await
        })
        .await,
    )
}

/// One-click install of a missing required dependency identified only by its
/// loader mod-id (e.g. `balm`). Tries the requiring mod's declared platform
/// dependencies first (exact project id, no guessing), then falls back to the
/// historical path: Modrinth-slug-first + name-search — now also querying the
/// word-segmented form of a slammed id — then CF, the latter loader/MC-
/// decoupled. Either way the downloaded jar is verified to actually provide
/// that id before it is installed — with its own required closure, like a
/// Browse install — and the pulled-in projects are added to the requiring mod's
/// `requires`. No manifest range context on this bare-id path → `range = None`.
/// On any resolution/verification miss returns `OpenSearch` so the UI can offer
/// a pre-filled search instead of guessing. A resolved project the registry
/// already lists (enabled or not) is refused with `ModsAlreadyInstalled` before
/// its jar is downloaded.
#[tauri::command]
#[specta::specta]
pub async fn mods_install_missing_required(
    app: tauri::AppHandle,
    instance_id: String,
    dependent_sha1: String,
    dep_id: String,
) -> crate::error::Result<crate::mods::platform::InstallMissingOutcome> {
    use crate::mods::dep_resolve::{jar_provides, DepResolution};
    use crate::mods::platform::InstallMissingOutcome;

    // The shared maintenance claim, held from the installed-list read that
    // finds the requiring mod until the batch, its journal row and both rows'
    // edges land. Every `OpenSearch` return below releases it through `Drop`.
    let write = crate::instances::maintenance::claim_shared_write(&instance_id)?;
    let inst_root = instance_root(&app, &instance_id)?;
    let dd = data_dir(&app)?;
    let (mc_version, loader) = read_active_mc_and_loader(&app, &instance_id)?;

    // Step 1 — the requiring mod's declared platform dependencies. For an
    // identified mod the platform states the dependency's project id outright,
    // which beats guessing a slug from a slammed loader id. The measured case:
    // searching `forgeconfigapiport` returns nothing under this instance's
    // facets, while the requiring mod's own metadata names `ohNO6lps` directly.
    let installed_now = crate::mods::installed::list(&inst_root).await?;
    let via_deps = match installed_now.iter().find(|m| m.sha1 == dependent_sha1) {
        Some(requiring) => resolve_dep_project(&app, requiring, &dep_id, &mc_version, loader).await,
        None => None,
    };
    // The project title rides along with the candidate: this path already knows
    // the dependency's real name, and dropping it would make the toast for
    // "Install Forge Config API Port" read "Installed v20.6.1-1.20.6-Forge" —
    // the very defect this change exists to remove.
    let mut resolved_title: Option<String> = None;
    let from_declared: Option<(ModVersion, crate::mods::platform::SelectionReason)> = match via_deps
    {
        Some(p) => {
            let plat = platform_for(p.source);
            let picked = plat
                .versions(&p.project_id, Some(&mc_version), Some(loader))
                .await
                .ok()
                .and_then(|v| v.into_iter().next())
                // Newest compatible build: this path carries no author pin
                // and no declared range (a bare id has neither).
                .map(|v| (v, crate::mods::platform::SelectionReason::NewestNoPin));
            if picked.is_some() {
                resolved_title = Some(p.name);
            }
            picked
        }
        None => None,
    };

    // Step 2 — the historical path, when the requiring mod is unidentified or
    // its metadata does not name the dependency.
    let (candidate, needed_id, selection_reason) = match from_declared {
        Some((candidate, reason)) => (candidate, dep_id.clone(), reason),
        None => {
            // Concrete clients; `CurseForgeClient::new()` resolves the key internally.
            let mr = crate::mods::modrinth::ModrinthClient::new();
            let cf = crate::mods::curseforge::CurseForgeClient::new();
            let resolution = crate::mods::dep_resolve::resolve_missing_dep(
                &dep_id,
                None,
                |id| {
                    let mr = &mr;
                    let mc = mc_version.clone();
                    async move {
                        Ok(crate::mods::dep_resolve::modrinth_lookup(mr, &id, &mc, loader).await)
                    }
                },
                |id| {
                    let cf = &cf;
                    let mc = mc_version.clone();
                    async move {
                        Ok(crate::mods::dep_resolve::curseforge_lookup(cf, &id, &mc, loader).await)
                    }
                },
            )
            .await;
            let DepResolution::Resolved {
                candidate,
                needed_id,
                selection_reason,
            } = resolution
            else {
                return Ok(InstallMissingOutcome::OpenSearch { query: dep_id });
            };
            (candidate, needed_id, selection_reason)
        }
    };
    crate::diag!(
        "dep_resolve: {dep_id} -> {} ({selection_reason:?})",
        candidate.version_id
    );
    // The project is known only now; the registry is read again because the
    // resolution above took network time. Refused before the download.
    let installed = crate::mods::installed::list(&inst_root).await?;
    let aliases = crate::mods::cross_ids::load_alias_map(&inst_root, &installed).await;
    refuse_if_installed(
        &installed,
        &aliases,
        candidate.source,
        &candidate.project_id,
    )?;

    let nop: crate::mods::install::ProgressFn = Box::new(|_, _, _| {});
    let sha = match candidate.primary_file.sha1.as_deref() {
        Some(s) if !s.trim().is_empty() => s.to_ascii_lowercase(),
        _ => return Ok(InstallMissingOutcome::OpenSearch { query: dep_id }),
    };
    let cached = crate::mods::install::fetch_to_cache(
        &dd,
        &candidate.primary_file.url,
        &sha,
        candidate.primary_file.size,
        "mods",
        &nop,
    )
    .await?;
    let bytes = tokio::fs::read(&cached.path)
        .await
        .map_err(|e| crate::error::Error::io("<dep-candidate-cache>", e))?;
    if !jar_provides(&bytes, &needed_id) {
        crate::diag!(
            "dep_resolve: candidate for '{needed_id}' did not provide it; degrading to search"
        );
        return Ok(InstallMissingOutcome::OpenSearch { query: dep_id });
    }

    // The verified candidate installs WITH its own required closure through the
    // same atomic batch a Browse install uses (journal row and `mod-installed`
    // events included), and the dependent records what it pulled in (§5.6).
    let run = crate::network::throttle::with_interactive(install_with_closure(
        &app,
        &instance_id,
        &inst_root,
        &dd,
        &mc_version,
        loader,
        candidate,
        resolved_title,
        &[],
    ))
    .await?;
    let summary = finish_dependency_install(&instance_id, &inst_root, &dependent_sha1, run).await;
    drop(write);
    Ok(InstallMissingOutcome::Installed {
        name: summary.primary_name.clone(),
        summary,
    })
}

/// Build a full nested dependency graph for all platform-identified mods in
/// `instance_id`. Each enabled mod is a root; its required and optional
/// subtrees are walked recursively (cycle-guarded, memoized), and every node
/// says whether an enabled jar of it is `installed`, a switched-off one
/// `disabled`, and what the author `declared` — facts, never a verdict. An
/// installed mod whose installed version the platform could not describe says
/// so (`deps_unknown`) instead of showing no children.
///
/// Network-frugal by construction. The old approach queried each mod's newest
/// version and resolved every dependency one project at a time — ~1000+
/// individual requests on a large instance, a 429 rate-limit storm. Instead
/// this:
///   1. reads each enabled mod's *installed* version by id (the version object
///      carries its declared deps) from the session cache, batch-fetching only
///      the ids it misses ([`installed_version_meta`]), and
///   2. batch-fetches every referenced project's summary into the shared cache
///      for display names + loader-slug detection ([`graph_summaries`]),
/// then runs the recursion over that in-memory data ([`graph_from_meta`]): an
/// installed project contributes its version's deps; a non-installed project is
/// a leaf (no recursion, no network). Informational only — nothing in the
/// instance is written.
#[tauri::command]
#[specta::specta]
pub async fn mods_dependency_graph(
    app: tauri::AppHandle,
    instance_id: String,
) -> crate::error::Result<crate::mods::depgraph::DependencyGraph> {
    let root = instance_root(&app, &instance_id)?;
    // The instance loader scopes the graph: a declaring mod whose loader family
    // this instance cannot load is inert here, so its declared deps must not be
    // shown as required (the depgraph analogue of preflight's #154 scoping).
    let loader = crate::instances::read_instance(&app, &instance_id)?.loader;
    // One read of the registry, unfiltered (spec §5.1): the ENABLED rows are the
    // roots, the disabled ones only mark nodes (see `graph_from_meta`).
    let rows = crate::mods::installed::list(&root).await?;
    let roots = graph_roots(&rows);
    if roots.is_empty() {
        return Ok(crate::mods::depgraph::DependencyGraph { roots: Vec::new() });
    }
    let meta = installed_version_meta(
        &rows,
        &crate::mods::version_by_id_cache::SESSION,
        platform_for,
    )
    .await;
    let summaries = graph_summaries(&app, &roots, &meta).await?;
    // A dependency declared by the other platform's id of an installed mod is that mod
    // (spec 2026-10-08): shown under its own key, with the name the tree gives it.
    let canon = graph_canon(&root, &rows, &summaries).await;
    graph_from_meta(&rows, &roots, &meta, &summaries, &canon, loader).await
}

/// The graph's [`Canon`](crate::mods::depgraph::Canon): the instance's alias map over its rows,
/// and each row's display name by own key — the summary's, as the tree shows every node, else the
/// registry's.
async fn graph_canon(
    root: &std::path::Path,
    rows: &[InstalledMod],
    summaries: &std::collections::HashMap<(ModSource, String), ModSummary>,
) -> crate::mods::depgraph::Canon {
    let aliases = crate::mods::cross_ids::load_alias_map(root, rows).await;
    crate::mods::depgraph::Canon::of(aliases, rows, summaries)
}

/// The graph's roots: the ENABLED platform-identified mods (an anonymous local
/// jar has no source metadata and cannot be asked for its deps).
fn graph_roots(rows: &[InstalledMod]) -> Vec<crate::mods::depgraph::InstalledNode> {
    rows.iter()
        .filter(|m| m.enabled)
        .filter_map(|m| match (m.source, m.project_id.as_ref()) {
            (Some(source), Some(pid)) => Some(crate::mods::depgraph::InstalledNode {
                sha1: m.sha1.clone(),
                source,
                project_id: pid.clone(),
                name: m.name.clone(),
            }),
            _ => None,
        })
        .collect()
}

/// Per enabled platform project, keyed like the graph's nodes: what its
/// installed version declares, or why that is unknown.
type VersionMeta = std::collections::HashMap<
    (ModSource, String),
    Result<DepNodeMeta, crate::mods::depgraph::DepsUnknown>,
>;

/// Step 1 of [`mods_dependency_graph`]: what each ENABLED platform mod's
/// installed version declares — or why that is unknown, never an empty answer
/// in place of one it could not get (CLAUDE.md, fallback discipline: "could not
/// tell" is not "declares nothing").
///
/// A mod with no stored version id is [`Unidentified`]; the rest are answered
/// one source at a time ([`source_version_meta`]): from `cache` first, the ids
/// it misses in one platform batch.
///
/// [`Unidentified`]: crate::mods::depgraph::DepsUnknown::Unidentified
async fn installed_version_meta<P>(
    rows: &[InstalledMod],
    cache: &crate::mods::version_by_id_cache::VersionByIdCache,
    platform_of: P,
) -> VersionMeta
where
    P: Fn(ModSource) -> Box<dyn crate::mods::platform::ModPlatform>,
{
    use crate::mods::depgraph::DepsUnknown;
    use std::collections::HashMap;

    let mut meta = VersionMeta::new();
    // Per source: (project_id, version_id) of each enabled mod that names one.
    let mut wanted: HashMap<ModSource, Vec<(String, String)>> = HashMap::new();
    for m in rows.iter().filter(|m| m.enabled) {
        let (Some(source), Some(pid)) = (m.source, m.project_id.as_ref()) else {
            continue;
        };
        match &m.version_id {
            Some(vid) => wanted
                .entry(source)
                .or_default()
                .push((pid.clone(), vid.clone())),
            // An ambiguous hash match records the project but not the version:
            // nothing says what this jar declares.
            None => record_version_meta(
                &mut meta,
                (source, pid.clone()),
                Err(DepsUnknown::Unidentified),
            ),
        }
    }
    for (source, mods) in wanted {
        let answers = source_version_meta(source, &mods, cache, &platform_of).await;
        for ((pid, _), answer) in mods.into_iter().zip(answers) {
            record_version_meta(&mut meta, (source, pid), answer);
        }
    }
    meta
}

/// One source's share of [`installed_version_meta`]: an answer for each
/// `(project_id, version_id)` of `mods`, in their order. The versions come from
/// `cache` first; only the ids it misses are asked of the platform, in one
/// batch, and what the platform answers is kept. A failed batch leaves exactly
/// its own ids [`Unreachable`] (logged); an id the platform's answer does not
/// hold is [`Unidentified`].
///
/// [`Unreachable`]: crate::mods::depgraph::DepsUnknown::Unreachable
/// [`Unidentified`]: crate::mods::depgraph::DepsUnknown::Unidentified
async fn source_version_meta<P>(
    source: ModSource,
    mods: &[(String, String)],
    cache: &crate::mods::version_by_id_cache::VersionByIdCache,
    platform_of: &P,
) -> Vec<Result<DepNodeMeta, crate::mods::depgraph::DepsUnknown>>
where
    P: Fn(ModSource) -> Box<dyn crate::mods::platform::ModPlatform>,
{
    use crate::mods::depgraph::DepsUnknown;
    use std::collections::{HashMap, HashSet};

    let mut ids: Vec<String> = mods.iter().map(|(_, vid)| vid.clone()).collect();
    ids.sort();
    ids.dedup();
    let (mut versions, misses) = cache.lookup(source, &ids);
    let mut unreachable: HashSet<String> = HashSet::new();
    if !misses.is_empty() {
        let refs: Vec<&str> = misses.iter().map(String::as_str).collect();
        match platform_of(source).versions_by_ids(&refs).await {
            Ok(fetched) => {
                cache.remember(source, &fetched);
                versions.extend(fetched);
            }
            Err(e) => {
                // Only what the cache could not answer is unknown, and each of
                // those mods says so; why is diagnosable here (a missing
                // CurseForge key, a transient 429, offline).
                crate::diag!(
                    "[depgraph] versions_by_ids failed for {source:?} ({} ids): {e}",
                    misses.len()
                );
                unreachable.extend(misses);
            }
        }
    }
    let by_id: HashMap<&str, &ModVersion> = versions
        .iter()
        .map(|v| (v.version_id.as_str(), v))
        .collect();
    mods.iter()
        .map(|(_, vid)| match by_id.get(vid.as_str()) {
            Some(v) => Ok(DepNodeMeta {
                loaders: v.loaders.clone(),
                deps: v.deps.clone(),
            }),
            None if unreachable.contains(vid) => Err(DepsUnknown::Unreachable),
            None => Err(DepsUnknown::Unidentified),
        })
        .collect()
}

/// Record one mod's answer. Two enabled jars of one project share one graph
/// node: while what either declares is unknown, so is the project's — an
/// unknown answer is never overwritten.
fn record_version_meta(
    meta: &mut VersionMeta,
    key: (ModSource, String),
    answer: Result<DepNodeMeta, crate::mods::depgraph::DepsUnknown>,
) {
    if !matches!(meta.get(&key), Some(Err(_))) {
        meta.insert(key, answer);
    }
}

/// Step 2 of [`mods_dependency_graph`]: every project the graph names — the
/// roots and the children their known versions declare — batched per source
/// through the shared summary cache, for display names and the loader slugs /
/// loaders the scoping reads.
async fn graph_summaries(
    app: &tauri::AppHandle,
    roots: &[crate::mods::depgraph::InstalledNode],
    meta: &VersionMeta,
) -> crate::error::Result<std::collections::HashMap<(ModSource, String), ModSummary>> {
    use std::collections::{HashMap, HashSet};

    let ttl = mod_metadata_ttl_days(app)?;
    let cache_path = crate::paths::mods_cache_file(app)
        .map_err(|e| crate::error::Error::io("<mods_cache_file>", e))?;
    let mut ids_by_source: HashMap<ModSource, HashSet<String>> = HashMap::new();
    for n in roots {
        ids_by_source
            .entry(n.source)
            .or_default()
            .insert(n.project_id.clone());
    }
    for node in meta.values().filter_map(|answer| answer.as_ref().ok()) {
        for d in &node.deps {
            let (src, pid) = dep_ref_key(&d.project_ref);
            ids_by_source.entry(src).or_default().insert(pid);
        }
    }
    let mut summaries: HashMap<(ModSource, String), ModSummary> = HashMap::new();
    for (source, set) in ids_by_source {
        let ids: Vec<String> = set.into_iter().collect();
        let platform = platform_for(source);
        let got = crate::mods::summary_cache::get_many(
            &cache_path,
            source,
            &ids,
            ttl,
            // The graph SCOPES dependency children by these loaders, so an entry
            // that predates the field must be re-fetched rather than silently
            // read as "unknown" — otherwise the fix would not take effect on a
            // warm cache until the TTL expired (never, at ttl = 0).
            true,
            // The graph never reads `library`.
            false,
            move |q: Vec<String>| async move {
                let refs: Vec<&str> = q.iter().map(String::as_str).collect();
                platform.summaries(&refs).await
            },
        )
        .await;
        for s in got {
            summaries.insert((source, s.project_id.clone()), s);
        }
    }
    Ok(summaries)
}

/// Step 3 of [`mods_dependency_graph`]: the graph over in-memory data. `fetch`
/// is a synchronous lookup: an installed project answers its version's
/// required/optional children (loader-scoped, loader projects dropped via the
/// cached slug, named from the summaries, falling back to the project id) or
/// why they are unknown; a project that is not installed answers nothing and
/// is emitted as a leaf — no recursion, no network.
async fn graph_from_meta(
    rows: &[InstalledMod],
    roots: &[crate::mods::depgraph::InstalledNode],
    meta: &VersionMeta,
    summaries: &std::collections::HashMap<(ModSource, String), ModSummary>,
    canon: &crate::mods::depgraph::Canon,
    loader: LoaderKind,
) -> crate::error::Result<crate::mods::depgraph::DependencyGraph> {
    use crate::mods::depgraph::{build_graph, NodeAnswer, NodeDeps};
    use std::collections::HashSet;

    // The ENABLED rows are the roots and the "installed" set, matching the
    // pre-flight: the loader never reads a `.disabled` jar, so a disabled mod
    // neither declares dependencies nor satisfies anyone else's — otherwise the
    // two panels would contradict each other. The DISABLED rows only mark a node
    // `disabled`, so the tree can offer to switch the jar back on instead of
    // installing a duplicate beside it.
    let disabled_projects: Vec<(ModSource, String)> = rows
        .iter()
        .filter(|m| !m.enabled)
        .filter_map(|m| Some((m.source?, m.project_id.clone()?)))
        .collect();
    // Lowercased installed jar filenames — the cross-source recognition signal
    // (a dep installed from the other platform has a different ProjectKey but the
    // same jar). Declared dep links in this batch path carry no filename, so the
    // signal only fires once a child's expected filename can be threaded in; the
    // set is still passed so the mechanism is wired end-to-end.
    let installed_filenames: HashSet<String> = rows
        .iter()
        .filter(|m| m.enabled)
        .map(|m| m.filename.to_ascii_lowercase())
        .collect();
    let fetch = |source: ModSource, project_id: String| {
        let answer = match meta.get(&(source, project_id)) {
            Some(Ok(node)) => NodeAnswer::Deps(node_deps_scoped(node, loader, summaries)),
            Some(Err(why)) => NodeAnswer::Unknown(*why),
            // Not an enabled platform mod: a leaf by design.
            None => NodeAnswer::Deps(NodeDeps::default()),
        };
        std::future::ready(Ok::<NodeAnswer, crate::error::Error>(answer))
    };
    build_graph(
        roots,
        &disabled_projects,
        &installed_filenames,
        canon,
        fetch,
    )
    .await
}

/// Map a dependency reference to the `(source, project_id)` key used by the
/// installed set and the summary cache. CurseForge ids are numeric mod ids,
/// stringified to match the installed registry.
fn dep_ref_key(r: &DepProjectRef) -> (ModSource, String) {
    match r {
        DepProjectRef::Modrinth { project_id, .. } => (ModSource::Modrinth, project_id.clone()),
        DepProjectRef::Curseforge { mod_id, .. } => (ModSource::Curseforge, mod_id.to_string()),
    }
}

/// One installed mod's installed-version metadata needed to build its graph
/// children: the platform-declared `loaders` (for instance-loader scoping) and
/// the declared dependency links.
struct DepNodeMeta {
    loaders: Vec<crate::mods::platform::LoaderKind>,
    deps: Vec<ModDepLink>,
}

/// Project a declaring node's required/optional graph children from its platform
/// metadata, scoped to the instance loader. A node inert on this instance (its
/// declared loaders are family-disjoint from `loader`) yields no children — this
/// is what stops a Forge instance from showing an inert Fabric jar's `fabric-api`
/// requirement (the dependency-graph analogue of preflight's loader scoping,
/// PR #154). Synchronous, pure in-memory projection.
fn node_deps_scoped(
    node: &DepNodeMeta,
    loader: crate::mods::platform::LoaderKind,
    summaries: &std::collections::HashMap<(ModSource, String), ModSummary>,
) -> crate::mods::depgraph::NodeDeps {
    use crate::mods::depgraph::{DepChild, NodeDeps};
    if crate::mods::local::loaders_disjoint_from_instance(&node.loaders, loader) {
        return NodeDeps::default();
    }
    // Child scoping applies ONLY under a merged multi-loader release, whose
    // platform dependency list is provably a flat union across loader families.
    // See `local::spans_foreign_family` for why this bound is not optional.
    let ambiguous_union = crate::mods::local::spans_foreign_family(&node.loaders, loader);
    let mut required = Vec::new();
    let mut optional = Vec::new();
    for link in &node.deps {
        if matches!(link.kind, DepKind::Incompatible | DepKind::Embedded) {
            continue;
        }
        let (child_src, child_pid) = dep_ref_key(&link.project_ref);
        let summary = summaries.get(&(child_src, child_pid.clone()));
        // Loader projects (fabric/forge/…) are instance-managed and never
        // shown as a mod dependency — drop them by their cached slug.
        let is_loader = summary
            .and_then(|s| s.slug.as_deref())
            .map(|slug| LOADER_SLUGS.contains(&slug.to_ascii_lowercase().as_str()))
            .unwrap_or(false);
        if is_loader {
            continue;
        }
        // Loader-scope the child. Placed before the required/optional split so
        // an optional row is scoped too: it carries an "Add" button that would
        // otherwise install a jar this instance cannot load.
        if ambiguous_union {
            // Judged by the child PROJECT's loader union, uniformly — including
            // when the child is already installed.
            //
            // Applicability ("does this instance's edition of the declaring mod
            // require C at all?") is a property of C the project, not of the
            // copy of C currently in the mods folder. Whether that copy
            // satisfies the requirement is a separate question, answered
            // downstream by `depgraph::build_graph`.
            //
            // Judging applicability by the INSTALLED version's loaders conflates
            // the two and manufactures a silent false negative: a library that
            // genuinely ships both Fabric and NeoForge builds, left behind as
            // its stale Fabric jar after a loader switch, would look
            // family-disjoint and its row would vanish — exactly when the user
            // most needs to be told the dependency is unsatisfied.
            //
            // The project union still handles the inert-jar case the other way
            // round: a Fabric-only library sitting unloaded in a NeoForge
            // instance has a Fabric-only project union, so its row is dropped
            // and it never reads as satisfying anything.
            let child_loaders = summary.and_then(|s| s.loaders.as_deref()).unwrap_or(&[]);
            // Reused verbatim: its empty / Vanilla / Vanilla-instance clauses
            // are what make every unknown signal fail open. A hand-rolled
            // `!contains(loader)` inverts all of them at once.
            if crate::mods::local::loaders_disjoint_from_instance(child_loaders, loader) {
                continue;
            }
        }
        let name = summary
            .map(|s| s.name.clone())
            .unwrap_or_else(|| child_pid.clone());
        let child = DepChild {
            source: child_src,
            project_id: child_pid,
            name,
            // Declared dep links carry no resolved jar filename in this batch
            // path; only the ProjectKey signal applies here.
            filename: None,
        };
        match link.kind {
            DepKind::Required => required.push(child),
            DepKind::Optional => optional.push(child),
            _ => {}
        }
    }
    NodeDeps { required, optional }
}

// =========================================================================
// Dependency version pre-flight (Task 6)
// =========================================================================
//
// IPC types (ViolationKind, DepViolation, PreflightReport) and the testable
// core (dependency_preflight_for_root) all live in `crate::mods::preflight`
// so integration tests can reach them via the public `mods` module without
// needing the `commands` module to be public.

/// Offline dependency version pre-flight for an instance. Reads every enabled
/// mod jar's descriptor, builds a provider index, and checks that every
/// mandatory dependency is present and within the declared version range.
/// Network-free; pure local jar inspection. An empty `violations` list means
/// no detected problems.
#[tauri::command]
#[specta::specta]
pub async fn instance_dependency_preflight(
    app: tauri::AppHandle,
    instance_id: String,
) -> crate::error::Result<crate::mods::preflight::PreflightReport> {
    let input = preflight_input(&app, &instance_id).await?;
    crate::mods::preflight::dependency_preflight_for_root(
        &input.root,
        input.cache.as_deref(),
        input.inst.loader,
        &input.inst.mc_version,
        input.inst.loader_version.as_deref(),
    )
    .await
}

/// What every pre-flight read starts from: the instance root with its display
/// names repaired, the instance record and the jar-scan cache path.
struct PreflightInput {
    root: std::path::PathBuf,
    inst: crate::instances::schema::InstanceFile,
    cache: Option<std::path::PathBuf>,
}

/// The shared front half of `instance_dependency_preflight` and
/// [`parsed_instance`]. Offline: the name backfill is cache-only.
async fn preflight_input(
    app: &tauri::AppHandle,
    instance_id: &str,
) -> crate::error::Result<PreflightInput> {
    let root = instance_root(app, instance_id)?;
    // AA-1: every answer built from this names the requiring mod, so the repair
    // has to have run before it is built — not merely before the Installed list
    // renders. Best-effort; a failure never blocks pre-flight.
    if let Err(e) = backfill_display_names(app, &root).await {
        crate::diag!("[mods] display-name backfill failed: {e}");
    }
    // The MC version decides which descriptor the loader opens — Forge 1.12.2
    // reads the `@Mod` annotation, Forge 1.13+ reads `META-INF/mods.toml`.
    let inst = crate::instances::read_instance(app, instance_id)?;
    let cache = jar_scan_cache_path(app);
    Ok(PreflightInput { root, inst, cache })
}

/// Everything `instance_dependency_preflight` reads, parsed once — the shared
/// front half of the impact checks and the version-fix planner.
async fn parsed_instance(
    app: &tauri::AppHandle,
    instance_id: &str,
) -> crate::error::Result<crate::mods::preflight::ParsedInstance> {
    let input = preflight_input(app, instance_id).await?;
    crate::mods::preflight::parse_instance(
        &input.root,
        input.cache.as_deref(),
        input.inst.loader,
        &input.inst.mc_version,
        input.inst.loader_version.as_deref(),
    )
    .await
}

/// Which enabled mods lose something they need if `sha1s` leave the instance —
/// removed or disabled alike (spec §5.1, D3) — and, transitively, which lose
/// something once those are switched off too. `order` names the targets and
/// those dependents in one safe disable order: switched off one by one as
/// listed — all of them, or only the targets — a mod goes off before any of
/// them it needs. Offline and read-only: it feeds a dialog; the removal itself
/// is gated. An error — never an empty list — when an enabled target's jar
/// could not be read or the registry no longer lists a target.
#[tauri::command]
#[specta::specta]
pub async fn mods_removal_impact(
    app: tauri::AppHandle,
    instance_id: String,
    sha1s: Vec<String>,
) -> crate::error::Result<crate::mods::preflight::RemovalImpact> {
    let parsed = parsed_instance(&app, &instance_id).await?;
    let targets: std::collections::HashSet<String> = sha1s.into_iter().collect();
    parsed.removal_impact(&targets)
}

/// The disabled mods `sha1s` need switched on with them, transitively, when
/// they are enabled together (spec §5.1, D3). `order` names the targets and
/// those requirements in one safe enable order: switched on one by one as
/// listed — all of them, or only the targets — a mod comes on after any of them
/// it needs. Offline and read-only. An error — never an empty list — when a
/// target's jar could not be read or the registry no longer lists it.
#[tauri::command]
#[specta::specta]
pub async fn mods_enable_impact(
    app: tauri::AppHandle,
    instance_id: String,
    sha1s: Vec<String>,
) -> crate::error::Result<crate::mods::preflight::EnableImpact> {
    let parsed = parsed_instance(&app, &instance_id).await?;
    let targets: std::collections::HashSet<String> = sha1s.into_iter().collect();
    parsed.enable_impact(&targets)
}

/// Download one build into the shared, content-addressed cache — never into the
/// instance — and read it the way the pre-flight reads an installed jar.
/// `Ok(None)`: a zip that would not open. Guard first (`guard_version`), so a
/// build the install pipeline would refuse is refused with that guard's own error
/// before any network I/O.
async fn fetch_and_read_jar(
    dd: &std::path::Path,
    v: &ModVersion,
    era: crate::mods::local::DescriptorEra,
    progress: &crate::mods::install::ProgressFn,
) -> crate::error::Result<Option<crate::mods::preflight::LooseJar>> {
    let sha = crate::mods::install::guard_version(v)?;
    let cached = crate::mods::install::fetch_to_cache(
        dd,
        &v.primary_file.url,
        &sha,
        v.primary_file.size,
        "mods",
        progress,
    )
    .await?;
    let bytes = tokio::fs::read(&cached.path)
        .await
        .map_err(|e| crate::error::Error::io(&v.primary_file.filename, e))?;
    Ok(crate::mods::preflight::scan_loose_jar(bytes, era).await)
}

/// A candidate build for the version-fix planner, read by [`fetch_and_read_jar`].
/// A build the install pipeline would refuse never gets here — the planner
/// filters by the same guard — and is refused with that guard's own error if it
/// does.
async fn read_candidate_jar(
    dd: &std::path::Path,
    candidate: ModVersion,
    era: crate::mods::local::DescriptorEra,
) -> crate::error::Result<Option<crate::mods::preflight::LooseJar>> {
    let nop: crate::mods::install::ProgressFn = Box::new(|_, _, _| {});
    let jar = fetch_and_read_jar(dd, &candidate, era, &nop).await?;
    if jar.is_none() {
        // Verified bytes that are not a readable jar: the planner skips the
        // build (it cannot be judged, so it is never offered); logged so the
        // missing offer is explainable.
        crate::diag!(
            "[mods] version-fix candidate {} ({}) would not open as a jar",
            candidate.version_id,
            candidate.primary_file.filename
        );
    }
    Ok(jar)
}

/// Two-sided fix for a version conflict (spec §5.4). Network only here, on the
/// user's click: each side's build list and at most three candidate jars per
/// side, downloaded into the shared cache. Read-only for the instance; the
/// chosen fix is a gated update or install. Any fetch failure is an error —
/// CurseForge without a key stays the typed key error — never "no version".
#[tauri::command]
#[specta::specta]
pub async fn mods_plan_version_fix(
    app: tauri::AppHandle,
    instance_id: String,
    dependent_sha1: String,
    dep_id: String,
) -> crate::error::Result<crate::mods::version_fix::VersionFixPlan> {
    crate::network::throttle::with_interactive(async move {
        let parsed = parsed_instance(&app, &instance_id).await?;
        let dd = data_dir(&app)?;
        let (mc, loader, era) = (parsed.mc.clone(), parsed.loader, parsed.era);
        crate::mods::version_fix::plan_version_fix(
            &parsed,
            &dependent_sha1,
            &dep_id,
            |source, project_id| {
                let mc = mc.clone();
                async move {
                    platform_for(source)
                        .versions(&project_id, Some(&mc), Some(loader))
                        .await
                }
            },
            |candidate| {
                let dd = dd.clone();
                async move { read_candidate_jar(&dd, candidate, era).await }
            },
        )
        .await
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::deps::ProjectKey;
    use crate::mods::platform::{
        DepKind, DepProjectRef, LoaderKind, ModDepLink, ModFile, ModSource, ModSummary, ModVersion,
    };
    use std::collections::{HashMap, HashSet};

    /// Owns the summary map `node_deps_scoped` borrows, so a test can build one
    /// in a line. Default = nothing cached.
    #[derive(Default)]
    struct Fixture {
        summaries: HashMap<(ModSource, String), ModSummary>,
    }

    impl Fixture {
        fn ctx(&self) -> &HashMap<(ModSource, String), ModSummary> {
            &self.summaries
        }

        /// Cache a summary for `pid` declaring `loaders` at project level.
        fn with_summary(mut self, pid: &str, loaders: Option<Vec<LoaderKind>>) -> Self {
            self.summaries.insert(
                (ModSource::Modrinth, pid.into()),
                ModSummary {
                    source: ModSource::Modrinth,
                    project_id: pid.into(),
                    slug: Some(pid.into()),
                    name: pid.into(),
                    summary: String::new(),
                    icon_url: None,
                    downloads: 0.0,
                    author: String::new(),
                    updated_at: None,
                    loaders,
                    library: None,
                },
            );
            self
        }
    }

    fn mr_ref(pid: &str) -> DepProjectRef {
        DepProjectRef::Modrinth {
            project_id: pid.into(),
            version_id: None,
        }
    }

    /// A declaring node with one required Modrinth child.
    fn node_requiring(loaders: Vec<LoaderKind>, child: &str) -> DepNodeMeta {
        DepNodeMeta {
            loaders,
            deps: vec![ModDepLink {
                kind: DepKind::Required,
                project_ref: mr_ref(child),
            }],
        }
    }

    #[test]
    fn node_deps_scoped_suppresses_inert_fabric_node_on_forge() {
        // A Fabric-only declaring node whose only child is the (phantom) Fabric API.
        let node = DepNodeMeta {
            loaders: vec![LoaderKind::Fabric],
            deps: vec![ModDepLink {
                kind: DepKind::Required,
                project_ref: DepProjectRef::Modrinth {
                    project_id: "P7dR8mSH".into(),
                    version_id: None,
                },
            }],
        };
        let out = node_deps_scoped(&node, LoaderKind::Forge, Fixture::default().ctx());
        assert!(
            out.required.is_empty(),
            "inert Fabric node must yield no required deps on Forge"
        );
        assert!(out.optional.is_empty());
    }

    #[test]
    fn node_deps_scoped_keeps_deps_for_matching_loader() {
        let node = DepNodeMeta {
            loaders: vec![LoaderKind::Forge],
            deps: vec![ModDepLink {
                kind: DepKind::Required,
                project_ref: DepProjectRef::Modrinth {
                    project_id: "abc".into(),
                    version_id: None,
                },
            }],
        };
        let out = node_deps_scoped(&node, LoaderKind::Forge, Fixture::default().ctx());
        assert_eq!(out.required.len(), 1);
        assert_eq!(out.required[0].project_id, "abc");
    }

    #[test]
    fn node_deps_scoped_keeps_deps_when_loaders_unknown() {
        // Platform reported no loader tags → conservative: do not suppress.
        let node = DepNodeMeta {
            loaders: vec![],
            deps: vec![ModDepLink {
                kind: DepKind::Required,
                project_ref: DepProjectRef::Modrinth {
                    project_id: "abc".into(),
                    version_id: None,
                },
            }],
        };
        let out = node_deps_scoped(&node, LoaderKind::Forge, Fixture::default().ctx());
        assert_eq!(out.required.len(), 1, "unknown loaders must not suppress");
    }

    /// THE BUG. A Forgix-merged release is published as ONE version tagged for
    /// several loader families, so its platform dependency list is a flat union
    /// across them: Fabric API is real for the Fabric half only. The node itself
    /// must stay (it does load on NeoForge) while the foreign-family child goes,
    /// and the child that genuinely ships NeoForge builds must survive.
    #[test]
    fn node_deps_scoped_drops_foreign_family_child_of_merged_jar() {
        let node = DepNodeMeta {
            loaders: vec![LoaderKind::Fabric, LoaderKind::NeoForge, LoaderKind::Quilt],
            deps: vec![
                ModDepLink {
                    kind: DepKind::Required,
                    project_ref: mr_ref("P7dR8mSH"), // fabric-api
                },
                ModDepLink {
                    kind: DepKind::Optional,
                    project_ref: mr_ref("AANobbMI"), // sodium
                },
            ],
        };
        let fx = Fixture::default()
            .with_summary("P7dR8mSH", Some(vec![LoaderKind::Fabric]))
            .with_summary(
                "AANobbMI",
                Some(vec![
                    LoaderKind::Fabric,
                    LoaderKind::NeoForge,
                    LoaderKind::Quilt,
                ]),
            );
        let out = node_deps_scoped(&node, LoaderKind::NeoForge, fx.ctx());
        assert!(
            out.required.is_empty(),
            "Fabric API is not required on NeoForge — the toml declares only minecraft + neoforge"
        );
        assert_eq!(
            out.optional.len(),
            1,
            "Sodium ships NeoForge builds — the optional row must survive"
        );
    }

    /// A Fabric-only library gets no reprieve for being installed. Applicability
    /// is a property of the PROJECT, so an inert jar's row is dropped and it
    /// never reads as satisfying a NeoForge requirement.
    #[test]
    fn node_deps_scoped_drops_a_fabric_only_child_even_when_installed() {
        let node = node_requiring(vec![LoaderKind::Fabric, LoaderKind::NeoForge], "P7dR8mSH");
        let fx = Fixture::default().with_summary("P7dR8mSH", Some(vec![LoaderKind::Fabric]));
        let out = node_deps_scoped(&node, LoaderKind::NeoForge, fx.ctx());
        assert!(
            out.required.is_empty(),
            "an inert Fabric jar does not satisfy a NeoForge requirement"
        );
    }

    /// REGRESSION (rust-review HIGH): applicability must be judged by the child
    /// PROJECT's union, never by the loaders of the copy currently on disk.
    ///
    /// A library that genuinely ships both Fabric and NeoForge is still required
    /// on NeoForge even when the jar left in the folder is its stale Fabric
    /// build — which is exactly the moment the user needs the row. Scoping by
    /// the installed version's loaders would find `[Fabric]` disjoint from
    /// NeoForge and delete the row: a silent false negative, and the panel would
    /// no longer explain why the library must be updated.
    #[test]
    fn node_deps_scoped_keeps_a_child_whose_project_ships_the_instance_family() {
        let node = node_requiring(vec![LoaderKind::Fabric, LoaderKind::NeoForge], "libX");
        let fx = Fixture::default()
            .with_summary("libX", Some(vec![LoaderKind::Fabric, LoaderKind::NeoForge]));
        let out = node_deps_scoped(&node, LoaderKind::NeoForge, fx.ctx());
        assert_eq!(
            out.required.len(),
            1,
            "libX ships NeoForge builds — the requirement is real here"
        );
    }

    /// The ambiguity gate. A single-family release declares unambiguous
    /// dependencies, so the coarse project-level union is not evidence enough to
    /// remove one. Deleting the gate makes this fail — that is its purpose.
    #[test]
    fn node_deps_scoped_keeps_foreign_child_of_single_family_node() {
        let node = node_requiring(vec![LoaderKind::NeoForge], "lib");
        let fx = Fixture::default().with_summary("lib", Some(vec![LoaderKind::Fabric]));
        let out = node_deps_scoped(&node, LoaderKind::NeoForge, fx.ctx());
        assert_eq!(
            out.required.len(),
            1,
            "nothing is ambiguous here, so nothing may be adjudicated"
        );
    }

    /// Every unknown child signal fails open. These pin the three fail-open
    /// clauses inside `loaders_disjoint_from_instance`, which the child rule
    /// must reuse verbatim — a hand-rolled `!contains(loader)` inverts all of
    /// them at once and would blank the panel whenever summaries are missing.
    #[test]
    fn node_deps_scoped_fails_open_on_every_unknown_child_signal() {
        let merged = || node_requiring(vec![LoaderKind::Fabric, LoaderKind::NeoForge], "lib");
        let cases: Vec<(&str, Fixture)> = vec![
            ("absent from the summary map", Fixture::default()),
            (
                "source cannot report loaders",
                Fixture::default().with_summary("lib", None),
            ),
            (
                "reported, but nothing mappable (shader/datapack tags)",
                Fixture::default().with_summary("lib", Some(vec![])),
            ),
            (
                "Vanilla-tagged child is loader-agnostic",
                Fixture::default().with_summary("lib", Some(vec![LoaderKind::Vanilla])),
            ),
        ];
        for (label, fx) in cases {
            let out = node_deps_scoped(&merged(), LoaderKind::NeoForge, fx.ctx());
            assert_eq!(out.required.len(), 1, "must not suppress when {label}");
        }
    }

    /// Quilt runs Fabric mods, so a Fabric child is same-family there. A Vanilla
    /// instance has no family at all, so nothing is ever adjudicated on it.
    #[test]
    fn node_deps_scoped_respects_quilt_fabric_kinship_and_vanilla_instances() {
        let node = node_requiring(vec![LoaderKind::Fabric, LoaderKind::Forge], "lib");
        let fx = Fixture::default().with_summary("lib", Some(vec![LoaderKind::Fabric]));
        assert_eq!(
            node_deps_scoped(&node, LoaderKind::Quilt, fx.ctx())
                .required
                .len(),
            1,
            "Quilt loads Fabric mods"
        );
        assert_eq!(
            node_deps_scoped(&node, LoaderKind::Vanilla, fx.ctx())
                .required
                .len(),
            1,
            "a Vanilla instance has no loader family to compare against"
        );
    }

    /// Mirror the `mv` helper from `dep_resolve.rs` tests: a minimal Modrinth
    /// `ModVersion` whose `project_id` and jar filename derive from `slug`.
    fn mv(slug: &str) -> ModVersion {
        ModVersion {
            source: ModSource::Modrinth,
            project_id: slug.into(),
            version_id: format!("{slug}-v"),
            name: slug.into(),
            version_number: "1.0".into(),
            mc_versions: vec!["1.20.4".into()],
            loaders: vec![LoaderKind::NeoForge],
            primary_file: ModFile {
                filename: format!("{slug}.jar"),
                url: format!("https://cdn/{slug}.jar"),
                sha1: Some("aa".into()),
                size: 1.0,
                distribution_allowed: true,
                sha256: None,
            },
            deps: vec![],
            published_at: None,
        }
    }

    /// Pins the behaviour that matters for the per-file install report on the
    /// plain (non-modpack) install path: `mod_install_details` zips
    /// `install_seq` (provenance: source/url/name) against `installed_all`
    /// (outcome: placement/fetched/sha1) and must emit exactly one row per
    /// installed jar, with `origin` derived from the `ModVersion`'s source
    /// and an outcome that distinguishes a freshly-downloaded-and-linked jar
    /// from install_one's idempotent "already byte-identical" skip.
    #[test]
    fn mod_install_details_reports_one_row_per_jar_with_distinct_outcomes() {
        let primary = mv("primary");
        let dep = mv("dep");
        let install_seq = vec![primary.clone(), dep.clone()];
        let installed_all = vec![
            crate::mods::install::Installed {
                sha1: "aa".into(),
                filename: "primary.jar".into(),
                name: "primary".into(),
                placement: Some(crate::mods::store::Placement::Linked),
                fetched: crate::tasks::Fetched::Downloaded,
                source: ModSource::Modrinth,
            },
            crate::mods::install::Installed {
                sha1: "aa".into(),
                filename: "dep.jar".into(),
                name: "dep".into(),
                // `None` = install_one's idempotent-skip branch — the
                // destination already held a byte-identical jar and no
                // store call was made.
                placement: None,
                fetched: crate::tasks::Fetched::Cached,
                source: ModSource::Modrinth,
            },
        ];

        let details = mod_install_details(&install_seq, &installed_all);

        assert_eq!(details.len(), 2, "{details:?}");

        assert_eq!(details[0].name, "primary");
        assert_eq!(details[0].origin, crate::tasks::TaskOrigin::Modrinth);
        assert_eq!(details[0].host.as_deref(), Some("cdn"));
        assert_eq!(details[0].sha1.as_deref(), Some("aa"));
        assert_eq!(
            details[0].outcome,
            crate::tasks::DetailOutcome::Installed {
                fetched: crate::tasks::Fetched::Downloaded,
                placement: crate::mods::store::Placement::Linked,
            }
        );

        assert_eq!(details[1].name, "dep");
        assert_eq!(
            details[1].outcome,
            crate::tasks::DetailOutcome::Unchanged,
            "placement: None must map to Unchanged, not a false Installed"
        );
    }

    /// What `update_one` landed for `install_seq`, every jar freshly placed.
    fn landed_for(install_seq: &[ModVersion]) -> Vec<crate::mods::install::Installed> {
        install_seq
            .iter()
            .map(|v| crate::mods::install::Installed {
                sha1: "aa".into(),
                filename: v.primary_file.filename.clone(),
                name: format!("{} 1.0", v.project_id), // what update_one records: a version title
                placement: Some(crate::mods::store::Placement::Linked),
                fetched: crate::tasks::Fetched::Downloaded,
                source: ModSource::Modrinth,
            })
            .collect()
    }

    #[test]
    fn update_summary_names_what_the_update_installed() {
        let install_seq = vec![mv("sodium"), mv("fabric-api"), mv("indium")];
        let landed = landed_for(&install_seq);
        let titles = HashMap::from([(
            (ModSource::Modrinth, "fabric-api".to_string()),
            "Fabric API".to_string(),
        )]);
        let s = update_summary(&install_seq, &landed, &titles);
        assert_eq!(s.primary_name, "sodium");
        assert_eq!(
            s.installed_dependencies,
            ["Fabric API", "indium 1.0"],
            "the project title where known, else the recorded name"
        );
        assert_eq!(s.details.len(), 3, "one report row per landed jar");
    }

    /// An install summary names the mod, not its build: the platform's VERSION
    /// title is the answer only when no project title is known.
    #[test]
    fn an_install_summary_names_the_project_not_its_version_title() {
        let v = ModVersion {
            name: "fabric-api-0.92.2+1.20.1".into(),
            ..mv("fabric-api")
        };
        let titles = HashMap::from([(
            (ModSource::Modrinth, "fabric-api".to_string()),
            "Fabric API".to_string(),
        )]);
        assert_eq!(summary_name(&v, &titles), "Fabric API");
        assert_eq!(
            summary_name(&v, &HashMap::new()),
            "fabric-api-0.92.2+1.20.1",
            "the version title only as a last resort"
        );
    }

    /// An update resolves its target's required dependencies unpruned, so one
    /// already in place byte for byte comes back with `placement: None` —
    /// nothing was installed, and the summary must not say it was (the toast
    /// speaks exactly when this list is non-empty). Its report row stays, as
    /// `Unchanged`.
    #[test]
    fn update_summary_leaves_out_a_dependency_that_was_already_in_place() {
        let install_seq = vec![mv("sodium"), mv("fabric-api"), mv("indium")];
        let mut landed = landed_for(&install_seq);
        landed[1].placement = None;
        let s = update_summary(&install_seq, &landed, &HashMap::new());
        assert_eq!(s.installed_dependencies, ["indium 1.0"]);
        assert_eq!(s.details.len(), 3);
        assert_eq!(s.details[1].outcome, crate::tasks::DetailOutcome::Unchanged);
    }

    #[test]
    fn dedup_prunes_already_installed_and_required_extras() {
        let balm = mv("balm");
        let curios = mv("curios");

        // `balm` is already installed; a duplicate `curios` is in the input.
        let mut installed: HashSet<ProjectKey> = HashSet::new();
        installed.insert(ProjectKey::of_version(&balm));
        let installed_filenames: HashSet<String> = HashSet::new();
        let already_required: Vec<ModVersion> = Vec::new();

        let r = crate::mods::platform::SelectionReason::NewestNoPin;
        let extras = vec![
            ("balm".to_string(), balm.clone(), r),
            ("curios".to_string(), curios.clone(), r),
            ("curios".to_string(), curios.clone(), r),
        ];

        let kept =
            dedup_extra_candidates(extras, &installed, &installed_filenames, &already_required);

        // `balm` pruned (installed); `curios` kept exactly once (deduped).
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(kept[0].0, "curios");
        assert_eq!(kept[0].1.project_id, "curios");
    }

    #[test]
    fn dedup_prunes_candidate_already_in_required_set() {
        let balm = mv("balm");

        let installed: HashSet<ProjectKey> = HashSet::new();
        let installed_filenames: HashSet<String> = HashSet::new();
        // `balm` is already in the primary's required closure.
        let already_required = vec![balm.clone()];

        let kept = dedup_extra_candidates(
            vec![(
                "balm".to_string(),
                balm.clone(),
                crate::mods::platform::SelectionReason::NewestNoPin,
            )],
            &installed,
            &installed_filenames,
            &already_required,
        );
        assert!(kept.is_empty(), "{kept:?}");
    }

    #[test]
    fn dedup_prunes_candidate_matching_installed_filename() {
        let balm = mv("balm");

        let installed: HashSet<ProjectKey> = HashSet::new();
        // A copy of balm.jar is already on disk under a *different* source id.
        let mut installed_filenames: HashSet<String> = HashSet::new();
        installed_filenames.insert("balm.jar".to_string());
        let already_required: Vec<ModVersion> = Vec::new();

        let kept = dedup_extra_candidates(
            vec![(
                "balm".to_string(),
                balm,
                crate::mods::platform::SelectionReason::NewestNoPin,
            )],
            &installed,
            &installed_filenames,
            &already_required,
        );
        assert!(kept.is_empty(), "{kept:?}");
    }

    // =====================================================================
    // Plugin install kernel (Task 12) — wiremock-backed integration test.
    // =====================================================================

    /// Modrinth `/v2/project/{id}/version` body for a single build serving one
    /// jar. `sha1` is the REAL sha1 of `bytes` (formatted in by the caller) so
    /// the content-addressed cache accepts the download; `deps_json` is the raw
    /// `dependencies` array (`[]` or a `{project_id,...,dependency_type}` list).
    fn plugin_version_body(
        project_id: &str,
        version_id: &str,
        filename: &str,
        jar_url: &str,
        sha1: &str,
        size: usize,
        deps_json: &str,
    ) -> String {
        format!(
            r#"[{{
                "id":"{version_id}","project_id":"{project_id}","name":"{project_id} {version_id}",
                "version_number":"1.0.0","game_versions":["1.21.4"],
                "loaders":["paper","bukkit"],"date_published":"2026-06-01T00:00:00Z",
                "dependencies":{deps_json},
                "files":[{{"filename":"{filename}","url":"{jar_url}","primary":true,
                          "size":{size},"hashes":{{"sha1":"{sha1}","sha512":"bb"}}}}]
            }}]"#
        )
    }

    #[tokio::test]
    async fn install_plugin_downloads_primary_and_required_deps_once() {
        use sha1::{Digest, Sha1};
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let s = MockServer::start().await;
        let core = crate::servers_runtime::schema::ServerCore::Paper;

        // Two distinct jar payloads; fixture sha1 = REAL sha1 of the bytes.
        let chunky_bytes = b"chunky-plugin-jar-bytes".to_vec();
        let dep_bytes = b"dep-plugin-jar-bytes".to_vec();
        let chunky_sha1 = hex::encode(Sha1::digest(&chunky_bytes));
        let dep_sha1 = hex::encode(Sha1::digest(&dep_bytes));

        let chunky_url = format!("{}/cdn/chunky.jar", s.uri());
        let dep_url = format!("{}/cdn/dep.jar", s.uri());

        // "chunky" v1 requires project "dep"; "gone" is a required dep that
        // resolves to zero versions (→ unresolved).
        let chunky_deps = r#"[{"project_id":"dep","version_id":null,"dependency_type":"required"},
                              {"project_id":"gone","version_id":null,"dependency_type":"required"}]"#;
        Mock::given(method("GET"))
            .and(path("/v2/project/chunky/version"))
            .respond_with(
                ResponseTemplate::new(200).set_body_string(plugin_version_body(
                    "chunky",
                    "v1",
                    "Chunky-1.0.0.jar",
                    &chunky_url,
                    &chunky_sha1,
                    chunky_bytes.len(),
                    chunky_deps,
                )),
            )
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path("/v2/project/dep/version"))
            .respond_with(
                ResponseTemplate::new(200).set_body_string(plugin_version_body(
                    "dep",
                    "d1",
                    "Dep-1.0.0.jar",
                    &dep_url,
                    &dep_sha1,
                    dep_bytes.len(),
                    "[]",
                )),
            )
            .mount(&s)
            .await;
        // "gone" resolves to an empty version list.
        Mock::given(method("GET"))
            .and(path("/v2/project/gone/version"))
            .respond_with(ResponseTemplate::new(200).set_body_string("[]"))
            .mount(&s)
            .await;
        // CDN jar bytes.
        Mock::given(method("GET"))
            .and(path("/cdn/chunky.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(chunky_bytes.clone()))
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path("/cdn/dep.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(dep_bytes.clone()))
            .mount(&s)
            .await;

        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let data = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let platform = ModrinthClient::with_base(s.uri());

        let report = install_plugin_into_dir_with(
            &platform,
            data.path(),
            dest.path(),
            "chunky",
            "v1",
            "1.21.4",
            core,
        )
        .await
        .unwrap();

        // Both jars installed; the unresolvable required dep is named.
        let mut installed = report.installed.clone();
        installed.sort();
        assert_eq!(
            installed,
            vec!["Chunky-1.0.0.jar".to_string(), "Dep-1.0.0.jar".to_string()],
            "primary + resolvable dep must both install: {report:?}"
        );
        assert!(
            dest.path().join("Chunky-1.0.0.jar").exists(),
            "primary jar must exist on disk"
        );
        assert!(
            dest.path().join("Dep-1.0.0.jar").exists(),
            "dep jar must exist on disk"
        );
        assert_eq!(
            report.unresolved,
            vec!["gone".to_string()],
            "a required dep resolving to zero versions must be reported unresolved: {report:?}"
        );

        // Second run: both jars are already enabled in `dest` → nothing new
        // installs (dedup by enabled filename).
        let report2 = install_plugin_into_dir_with(
            &platform,
            data.path(),
            dest.path(),
            "chunky",
            "v1",
            "1.21.4",
            core,
        )
        .await
        .unwrap();
        assert!(
            report2.installed.is_empty(),
            "already-installed plugins must not re-download: {report2:?}"
        );
    }

    // =====================================================================
    // Plugin install kernel — sha256 + fail-closed paths, via a stub platform.
    // =====================================================================

    /// In-test `ModPlatform` stub: `plugin_versions` serves crafted lists keyed
    /// by project_id (unknown ids resolve to zero versions). The browse methods
    /// mirror `UnsupportedModPlatform` — the kernel under test never calls them.
    struct StubPluginPlatform {
        versions: std::collections::HashMap<String, Vec<ModVersion>>,
    }

    #[async_trait::async_trait]
    impl crate::mods::platform::ModPlatform for StubPluginPlatform {
        async fn search(&self, _q: &ModSearchQuery) -> Result<ModSearchPage, crate::error::Error> {
            Err(crate::error::Error::ModsPlatformUnsupported {
                platform: ModSource::Modrinth,
            })
        }

        async fn project(&self, _project_id: &str) -> Result<ModProject, crate::error::Error> {
            Err(crate::error::Error::ModsPlatformUnsupported {
                platform: ModSource::Modrinth,
            })
        }

        async fn versions(
            &self,
            _project_id: &str,
            _mc_version: Option<&str>,
            _loader: Option<LoaderKind>,
        ) -> Result<Vec<ModVersion>, crate::error::Error> {
            Err(crate::error::Error::ModsPlatformUnsupported {
                platform: ModSource::Modrinth,
            })
        }

        async fn resolve_deps(
            &self,
            _version: &ModVersion,
            _mc_version: &str,
            _loader: LoaderKind,
        ) -> Result<ResolvedDeps, crate::error::Error> {
            Err(crate::error::Error::ModsPlatformUnsupported {
                platform: ModSource::Modrinth,
            })
        }

        async fn plugin_versions(
            &self,
            project_id: &str,
            _mc_version: Option<&str>,
            _plugin_loaders: &[&str],
        ) -> Result<Vec<ModVersion>, crate::error::Error> {
            Ok(self.versions.get(project_id).cloned().unwrap_or_default())
        }
    }

    /// A plugin-shaped `ModVersion` (no loader tags) with explicit digests.
    fn plugin_v(
        project_id: &str,
        version_id: &str,
        filename: &str,
        url: &str,
        sha1: Option<String>,
        sha256: Option<String>,
        deps: Vec<ModDepLink>,
    ) -> ModVersion {
        ModVersion {
            source: ModSource::Modrinth,
            project_id: project_id.into(),
            version_id: version_id.into(),
            name: format!("{project_id}-{version_id}"),
            version_number: "1.0.0".into(),
            mc_versions: vec!["1.21.4".into()],
            loaders: vec![],
            primary_file: ModFile {
                filename: filename.into(),
                url: url.into(),
                sha1,
                size: 1.0,
                distribution_allowed: true,
                sha256,
            },
            deps,
            published_at: None,
        }
    }

    fn required_dep(project_id: &str) -> ModDepLink {
        ModDepLink {
            kind: DepKind::Required,
            project_ref: DepProjectRef::Modrinth {
                project_id: project_id.into(),
                version_id: None,
            },
        }
    }

    #[tokio::test]
    async fn install_plugin_sha256_only_file_verifies_and_lands() {
        use sha2::{Digest, Sha256};
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let s = MockServer::start().await;
        let bytes = b"hangar-hosted-plugin-bytes".to_vec();
        let sha256_hex = hex::encode(Sha256::digest(&bytes));
        Mock::given(method("GET"))
            .and(path("/cdn/hplug.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
            .mount(&s)
            .await;

        let mut versions = std::collections::HashMap::new();
        versions.insert(
            "hplug".to_string(),
            vec![plugin_v(
                "hplug",
                "hv1",
                "HPlug-1.0.jar",
                &format!("{}/cdn/hplug.jar", s.uri()),
                None, // Hangar-shaped: sha256 only
                Some(sha256_hex),
                vec![],
            )],
        );
        let stub = StubPluginPlatform { versions };

        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let data = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let report = install_plugin_into_dir_with(
            &stub,
            data.path(),
            dest.path(),
            "hplug",
            "hv1",
            "1.21.4",
            crate::servers_runtime::schema::ServerCore::Paper,
        )
        .await
        .unwrap();

        assert_eq!(report.installed, vec!["HPlug-1.0.jar".to_string()]);
        assert!(report.unresolved.is_empty(), "{report:?}");
        assert!(
            dest.path().join("HPlug-1.0.jar").exists(),
            "sha256-verified jar must land in dest"
        );
    }

    #[tokio::test]
    async fn install_plugin_sha256_mismatch_hard_fails_and_writes_nothing() {
        use sha2::{Digest, Sha256};
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let s = MockServer::start().await;
        let served = b"actual-served-bytes".to_vec();
        // A valid-format digest of DIFFERENT bytes — verification must fail.
        let wrong_sha256 = hex::encode(Sha256::digest(b"some-other-bytes"));
        Mock::given(method("GET"))
            .and(path("/cdn/tampered.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(served))
            .mount(&s)
            .await;

        let mut versions = std::collections::HashMap::new();
        versions.insert(
            "tampered".to_string(),
            vec![plugin_v(
                "tampered",
                "t1",
                "Tampered-1.0.jar",
                &format!("{}/cdn/tampered.jar", s.uri()),
                None,
                Some(wrong_sha256),
                vec![],
            )],
        );
        let stub = StubPluginPlatform { versions };

        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let data = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let r = install_plugin_into_dir_with(
            &stub,
            data.path(),
            dest.path(),
            "tampered",
            "t1",
            "1.21.4",
            crate::servers_runtime::schema::ServerCore::Paper,
        )
        .await;

        assert!(
            r.is_err(),
            "a hash-mismatched PRIMARY must hard-fail, got {r:?}"
        );
        // The atomic download must leave neither the jar nor a partial behind.
        let leftovers: Vec<_> = std::fs::read_dir(dest.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert!(
            leftovers.is_empty(),
            "no jar and no .part may remain after a mismatch: {leftovers:?}"
        );
    }

    #[tokio::test]
    async fn install_plugin_digestless_primary_hard_fails() {
        // No mock server: the fail-closed digest gate must fire before any I/O.
        let mut versions = std::collections::HashMap::new();
        versions.insert(
            "nakedjar".to_string(),
            vec![plugin_v(
                "nakedjar",
                "n1",
                "Naked-1.0.jar",
                "https://example.invalid/naked.jar",
                None,
                None, // no digest at all
                vec![],
            )],
        );
        let stub = StubPluginPlatform { versions };

        let data = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let r = install_plugin_into_dir_with(
            &stub,
            data.path(),
            dest.path(),
            "nakedjar",
            "n1",
            "1.21.4",
            crate::servers_runtime::schema::ServerCore::Paper,
        )
        .await;

        assert!(
            matches!(r, Err(crate::error::Error::ModsSha1Unavailable)),
            "digestless PRIMARY must hard-fail with ModsSha1Unavailable, got {r:?}"
        );
        assert_eq!(
            std::fs::read_dir(dest.path()).unwrap().count(),
            0,
            "nothing may be written for a digestless primary"
        );
    }

    #[tokio::test]
    async fn install_plugin_digestless_dep_unresolved_primary_installs() {
        use sha1::{Digest, Sha1};
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let s = MockServer::start().await;
        let bytes = b"primary-plugin-bytes".to_vec();
        let sha1_hex = hex::encode(Sha1::digest(&bytes));
        Mock::given(method("GET"))
            .and(path("/cdn/main.jar"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
            .mount(&s)
            .await;

        let mut versions = std::collections::HashMap::new();
        versions.insert(
            "mainplug".to_string(),
            vec![plugin_v(
                "mainplug",
                "m1",
                "Main-1.0.jar",
                &format!("{}/cdn/main.jar", s.uri()),
                Some(sha1_hex),
                None,
                vec![required_dep("digestless")],
            )],
        );
        versions.insert(
            "digestless".to_string(),
            vec![plugin_v(
                "digestless",
                "d1",
                "Digestless-1.0.jar",
                "https://example.invalid/digestless.jar",
                None,
                None, // dep with no verifiable digest → soft unresolved
                vec![],
            )],
        );
        let stub = StubPluginPlatform { versions };

        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let data = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let report = install_plugin_into_dir_with(
            &stub,
            data.path(),
            dest.path(),
            "mainplug",
            "m1",
            "1.21.4",
            crate::servers_runtime::schema::ServerCore::Paper,
        )
        .await
        .unwrap();

        assert_eq!(
            report.installed,
            vec!["Main-1.0.jar".to_string()],
            "primary must install despite the digestless dep: {report:?}"
        );
        assert_eq!(
            report.unresolved,
            vec!["digestless-d1".to_string()],
            "digestless DEP stays soft: named in unresolved: {report:?}"
        );
        assert!(dest.path().join("Main-1.0.jar").exists());
        assert!(
            !dest.path().join("Digestless-1.0.jar").exists(),
            "the digestless dep must never be written"
        );
    }

    fn named_dependent(sha1: &str) -> crate::mods::platform::InstalledMod {
        crate::mods::platform::InstalledMod {
            filename: format!("{sha1}.jar"),
            sha1: sha1.into(),
            source: Some(ModSource::Modrinth),
            project_id: Some(format!("P-{sha1}")),
            version_id: Some(format!("V-{sha1}")),
            name: sha1.to_uppercase(),
            version_number: None,
            installed_at: "2026-09-28T00:00:00Z".into(),
            enabled: true,
            enrich_attempted: false,
            requires: vec![],
        }
    }

    /// Spec 2026-10-09 same-mod-by-id D3/D5: a planned jar carrying an installed
    /// row's mod-id is left out alone — a `Skipped` report row naming that row —
    /// and, the ids being equal across Modrinth and CurseForge, teaches the alias.
    #[tokio::test]
    async fn a_planned_jar_with_an_installed_mod_id_is_skipped_and_teaches_the_alias() {
        use sha1::{Digest, Sha1};
        let td = tempfile::tempdir().unwrap();
        let dir = crate::mods::installed::mods_dir(td.path());
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let bytes = b"modrinth balm";
        tokio::fs::write(dir.join("balm.jar"), bytes).await.unwrap();
        let sha = hex::encode(Sha1::digest(bytes));
        crate::mods::installed::add(
            td.path(),
            crate::mods::platform::InstalledMod {
                filename: "balm.jar".into(),
                sha1: sha.clone(),
                project_id: Some("MBA".into()),
                name: "Balm".into(),
                ..named_dependent("x")
            },
        )
        .await
        .unwrap();
        let have = vec![InstalledIds {
            name: "Balm".into(),
            sha1: sha,
            source: Some(ModSource::Modrinth),
            project_id: Some("MBA".into()),
            ids: ["balm".to_string()].into(),
        }];
        let waystones = ModVersion {
            source: ModSource::Curseforge,
            ..mv("245755")
        };
        let balm = ModVersion {
            source: ModSource::Curseforge,
            ..mv("531761")
        };
        let ids = vec![
            Some(["waystones".to_string()].into()),
            Some(["balm".to_string()].into()),
        ];

        let dropped = drop_conflicting(td.path(), &[&waystones, &balm], &ids, &have).await;

        assert_eq!(dropped.at, [1].into_iter().collect());
        assert_eq!(dropped.learned, 1);
        assert_eq!(dropped.details.len(), 1);
        match &dropped.details[0].outcome {
            crate::tasks::DetailOutcome::Skipped { reason } => {
                assert!(
                    reason.contains("Balm") && reason.contains("balm"),
                    "{reason}"
                );
            }
            other => panic!("expected a skip, got {other:?}"),
        }
        let rows = crate::mods::installed::list(td.path()).await.unwrap();
        let map = crate::mods::cross_ids::load_alias_map(td.path(), &rows).await;
        assert_eq!(
            map.own_of(ModSource::Curseforge, "531761"),
            Some(&(ModSource::Modrinth, "MBA".to_string()))
        );
    }

    /// A dependency install never puts a second jar of an installed project
    /// beside it: enabled or switched off, the game stops on the duplicate mod
    /// id. The refusal names the row the user already has.
    #[test]
    fn a_dependency_already_installed_is_refused_by_its_installed_name() {
        let installed = vec![
            named_dependent("d1"),
            crate::mods::platform::InstalledMod {
                enabled: false,
                ..named_dependent("d2")
            },
        ];
        for (project_id, name) in [("P-d1", "D1"), ("P-d2", "D2")] {
            assert_eq!(
                refuse_if_installed(
                    &installed,
                    &crate::mods::cross_ids::AliasMap::default(),
                    ModSource::Modrinth,
                    project_id
                ),
                Err(crate::error::Error::ModsAlreadyInstalled { name: name.into() }),
                "{project_id}"
            );
        }
        assert_eq!(
            refuse_if_installed(
                &installed,
                &crate::mods::cross_ids::AliasMap::default(),
                ModSource::Modrinth,
                "P-other"
            ),
            Ok(()),
            "a project the registry does not list installs"
        );
    }

    /// Spec 2026-10-08: an addon asks for CurseForge's Parasites; Parasites is installed from
    /// Modrinth, enabled or switched off. Installing it would put a second jar of one mod id
    /// beside it: refused, by the name of the row the user has.
    #[test]
    fn a_dependency_installed_under_its_other_platforms_id_is_refused() {
        let installed = vec![
            named_dependent("d1"),
            crate::mods::platform::InstalledMod {
                enabled: false,
                ..named_dependent("d2")
            },
        ];
        let aliases = crate::mods::cross_ids::AliasMap::from_pairs(&[
            (
                (ModSource::Curseforge, "11".into()),
                (ModSource::Modrinth, "P-d1".into()),
            ),
            (
                (ModSource::Curseforge, "22".into()),
                (ModSource::Modrinth, "P-d2".into()),
            ),
        ]);
        for (cf_id, name) in [("11", "D1"), ("22", "D2")] {
            assert_eq!(
                refuse_if_installed(&installed, &aliases, ModSource::Curseforge, cf_id),
                Err(crate::error::Error::ModsAlreadyInstalled { name: name.into() }),
                "{cf_id}"
            );
        }
        assert_eq!(
            refuse_if_installed(&installed, &aliases, ModSource::Curseforge, "33"),
            Ok(())
        );
    }

    /// The end of a dependency install. Its jars are placed, journalled and
    /// announced by now, so the summary is the answer: the dependent records
    /// what it pulled in when it can, and an edge write that fails (it only
    /// feeds orphan detection) never turns the finished install into a failure.
    #[tokio::test]
    async fn a_finished_dependency_install_is_reported_done_even_if_its_edges_fail() {
        let run = || ClosureInstall {
            summary: crate::mods::platform::InstallSummary {
                primary_name: "Lib".into(),
                installed_dependencies: vec![],
                details: vec![],
            },
            registry_before: vec![named_dependent("d1")],
            installed_before: std::collections::HashSet::new(),
            installed: vec![mv("lib")],
        };

        let ok = tempfile::tempdir().unwrap();
        crate::mods::installed::add(ok.path(), named_dependent("d1"))
            .await
            .unwrap();
        let done = finish_dependency_install("inst", ok.path(), "d1", run()).await;
        assert_eq!(done.primary_name, "Lib");
        let rows = crate::mods::installed::read_or_empty(ok.path())
            .await
            .unwrap()
            .mods;
        assert_eq!(rows[0].requires, ["lib"], "the dependent records the edge");

        let broken = tempfile::tempdir().unwrap();
        // A folder where the registry file belongs: the edge write cannot land.
        std::fs::create_dir_all(crate::mods::installed::registry_path(broken.path())).unwrap();
        let done = finish_dependency_install("inst", broken.path(), "d1", run()).await;
        assert_eq!(
            done.primary_name, "Lib",
            "a finished install is reported done"
        );
    }

    /// The end of an update, like a dependency install's: the old jar is swapped
    /// for the new one, journalled and announced by now, so the summary is the
    /// answer. The new row records its `requires` edges when it can, and an edge
    /// write that fails (it only feeds orphan detection) never turns the finished
    /// update into a failure.
    #[tokio::test]
    async fn a_finished_update_is_reported_done_even_if_its_edges_fail() {
        let summary = || crate::mods::platform::InstallSummary {
            primary_name: "Target".into(),
            installed_dependencies: vec!["Lib".into()],
            details: vec![],
        };

        let ok = tempfile::tempdir().unwrap();
        crate::mods::installed::add(ok.path(), named_dependent("n1"))
            .await
            .unwrap();
        let done = finish_update("inst", ok.path(), "n1", vec!["lib".into()], summary()).await;
        assert_eq!(done.primary_name, "Target");
        assert_eq!(done.installed_dependencies, ["Lib"]);
        let rows = crate::mods::installed::read_or_empty(ok.path())
            .await
            .unwrap()
            .mods;
        assert_eq!(rows[0].requires, ["lib"], "the new row records its edges");

        let broken = tempfile::tempdir().unwrap();
        // A folder where the registry file belongs: the edge write cannot land.
        std::fs::create_dir_all(crate::mods::installed::registry_path(broken.path())).unwrap();
        let done = finish_update("inst", broken.path(), "n1", vec!["lib".into()], summary()).await;
        assert_eq!(
            done.primary_name, "Target",
            "a finished update is reported done"
        );
    }

    /// Audit A-F3: two dependents sharing a bare id each get THEIR project.
    #[tokio::test]
    async fn dep_names_are_resolved_per_dependent_not_per_bare_id() {
        let installed = vec![named_dependent("d1"), named_dependent("d2")];
        let q = |d: &str| DepNameQuery {
            dependent_sha1: d.into(),
            dep_id: "lib".into(),
        };
        let mut asked: Vec<String> = Vec::new();
        let got = dep_names_scoped(vec![q("d1"), q("d2"), q("d1")], &installed, |m, _| {
            asked.push(m.sha1.clone());
            let pid = if m.sha1 == "d1" { "LIB-A" } else { "LIB-B" };
            std::future::ready(Some(crate::mods::dep_project::DepProject {
                source: ModSource::Modrinth,
                project_id: pid.into(),
                name: format!("Lib {pid}"),
            }))
        })
        .await;
        assert_eq!(asked, ["d1", "d2"], "the repeated pair is asked once");
        let rows: Vec<(&str, &str, Option<&str>)> = got
            .iter()
            .map(|r| {
                let pid = r.project.as_ref().map(|p| p.project_id.as_str());
                (r.dependent_sha1.as_str(), r.name.as_str(), pid)
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("d1", "Lib LIB-A", Some("LIB-A")),
                ("d2", "Lib LIB-B", Some("LIB-B"))
            ]
        );
    }

    #[tokio::test]
    async fn an_unresolved_or_unknown_dependent_query_stays_absent() {
        let installed = vec![named_dependent("d1")];
        let q = |d: &str| DepNameQuery {
            dependent_sha1: d.into(),
            dep_id: "lib".into(),
        };
        let got = dep_names_scoped(vec![q("d1"), q("ghost")], &installed, |m, _| {
            assert_ne!(m.sha1, "ghost", "no row, nothing to ask about");
            std::future::ready(None)
        })
        .await;
        assert!(got.is_empty());
    }

    #[test]
    fn dep_name_resolved_wire_shape_names_the_dependent_and_the_project() {
        let r = DepNameResolved {
            dependent_sha1: "d1".into(),
            dep_id: "lib".into(),
            name: "Lib".into(),
            project: Some(DepProjectKey {
                source: ModSource::Curseforge,
                project_id: "123".into(),
            }),
        };
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            serde_json::json!({"dependent_sha1": "d1", "dep_id": "lib", "name": "Lib",
                               "project": {"source": "curseforge", "project_id": "123"}})
        );
    }

    // =====================================================================
    // Dependency graph: installed versions through the session cache.
    // =====================================================================

    use crate::mods::depgraph::{DependencyGraph, DepsUnknown};
    use crate::mods::version_by_id_cache::VersionByIdCache;

    fn stub_unsupported() -> crate::error::Error {
        crate::error::Error::ModsPlatformUnsupported {
            platform: ModSource::Modrinth,
        }
    }

    /// A platform whose one live method is `versions_by_ids`: it answers from
    /// `versions` (an id it does not know is omitted, as the real APIs do) or,
    /// `offline`, fails like an unreachable host. Every call's ids are recorded.
    #[derive(Clone, Default)]
    struct StubVersionsPlatform {
        versions: Vec<ModVersion>,
        offline: bool,
        asked: std::sync::Arc<std::sync::Mutex<Vec<Vec<String>>>>,
    }

    #[async_trait::async_trait]
    impl crate::mods::platform::ModPlatform for StubVersionsPlatform {
        async fn search(&self, _q: &ModSearchQuery) -> Result<ModSearchPage, crate::error::Error> {
            Err(stub_unsupported())
        }

        async fn project(&self, _project_id: &str) -> Result<ModProject, crate::error::Error> {
            Err(stub_unsupported())
        }

        async fn versions(
            &self,
            _project_id: &str,
            _mc_version: Option<&str>,
            _loader: Option<LoaderKind>,
        ) -> Result<Vec<ModVersion>, crate::error::Error> {
            Err(stub_unsupported())
        }

        async fn resolve_deps(
            &self,
            _version: &ModVersion,
            _mc_version: &str,
            _loader: LoaderKind,
        ) -> Result<ResolvedDeps, crate::error::Error> {
            Err(stub_unsupported())
        }

        async fn versions_by_ids(
            &self,
            version_ids: &[&str],
        ) -> Result<Vec<ModVersion>, crate::error::Error> {
            self.asked
                .lock()
                .unwrap()
                .push(version_ids.iter().map(|s| s.to_string()).collect());
            if self.offline {
                return Err(crate::error::Error::ModsNetwork {
                    url: "https://api.modrinth.com/v2/versions".into(),
                    failure: crate::error::NetworkFailure::Unreachable,
                    details: "offline".into(),
                });
            }
            Ok(self
                .versions
                .iter()
                .filter(|v| version_ids.contains(&v.version_id.as_str()))
                .cloned()
                .collect())
        }
    }

    /// An ENABLED registry row of platform project `pid`.
    fn graph_row(
        sha1: &str,
        source: ModSource,
        pid: &str,
        version_id: Option<&str>,
    ) -> InstalledMod {
        InstalledMod {
            filename: format!("{sha1}.jar"),
            sha1: sha1.into(),
            source: Some(source),
            project_id: Some(pid.into()),
            version_id: version_id.map(Into::into),
            name: pid.into(),
            version_number: None,
            installed_at: "2026-01-01T00:00:00Z".into(),
            enabled: true,
            enrich_attempted: false,
            requires: vec![],
        }
    }

    /// Version `vid` of Modrinth project `pid`, requiring each of `requires`.
    fn version_requiring(pid: &str, vid: &str, requires: &[&str]) -> ModVersion {
        ModVersion {
            version_id: vid.into(),
            deps: requires.iter().map(|r| required_dep(r)).collect(),
            ..mv(pid)
        }
    }

    /// Steps 1 and 3 of `mods_dependency_graph` (step 2 only names nodes).
    async fn graph_of(
        rows: &[InstalledMod],
        cache: &VersionByIdCache,
        platform_of: impl Fn(ModSource) -> StubVersionsPlatform,
    ) -> DependencyGraph {
        let meta = installed_version_meta(
            rows,
            cache,
            |source: ModSource| -> Box<dyn crate::mods::platform::ModPlatform> {
                Box::new(platform_of(source))
            },
        )
        .await;
        graph_from_meta(
            rows,
            &graph_roots(rows),
            &meta,
            &HashMap::new(),
            &crate::mods::depgraph::Canon::default(),
            LoaderKind::NeoForge,
        )
        .await
        .unwrap()
    }

    /// Offline, rate-limited, no CurseForge key: a source whose lookup fails
    /// leaves ITS mods' dependencies unknown — said per mod, never shown as
    /// "none" — while the other source's mods keep theirs.
    #[tokio::test]
    async fn a_source_whose_version_lookup_fails_leaves_its_mods_dependencies_unknown() {
        let rows = [
            graph_row("a", ModSource::Modrinth, "alpha", Some("alpha-v")),
            graph_row("b", ModSource::Curseforge, "123", Some("456")),
        ];
        let modrinth = StubVersionsPlatform {
            versions: vec![version_requiring("alpha", "alpha-v", &["lib"])],
            ..Default::default()
        };
        let curseforge = StubVersionsPlatform {
            offline: true,
            ..Default::default()
        };
        let g = graph_of(&rows, &VersionByIdCache::default(), |source| {
            if source == ModSource::Curseforge {
                curseforge.clone()
            } else {
                modrinth.clone()
            }
        })
        .await;

        let root = |sha1: &str| g.roots.iter().find(|r| r.sha1 == sha1).unwrap();
        assert_eq!(root("b").deps_unknown, Some(DepsUnknown::Unreachable));
        assert!(root("b").required.is_empty() && root("b").optional.is_empty());
        assert_eq!(root("a").deps_unknown, None);
        assert_eq!(
            root("a").required.len(),
            1,
            "the reachable source's mod keeps its dependency"
        );
    }

    /// Nothing names the version, so nothing says what it declares: a mod with
    /// no stored version id (an ambiguous hash match), or one whose id the
    /// platform's answer does not hold, is unidentified — not dependency-free.
    #[tokio::test]
    async fn a_mod_whose_version_nobody_names_has_unknown_dependencies() {
        let rows = [
            graph_row("c", ModSource::Modrinth, "gamma", None),
            graph_row("d", ModSource::Modrinth, "delta", Some("delta-gone")),
            graph_row("a", ModSource::Modrinth, "alpha", Some("alpha-v")),
        ];
        let platform = StubVersionsPlatform {
            versions: vec![version_requiring("alpha", "alpha-v", &[])],
            ..Default::default()
        };
        let g = graph_of(&rows, &VersionByIdCache::default(), |_| platform.clone()).await;

        let root = |sha1: &str| g.roots.iter().find(|r| r.sha1 == sha1).unwrap();
        assert_eq!(
            root("c").deps_unknown,
            Some(DepsUnknown::Unidentified),
            "no version id"
        );
        assert_eq!(
            root("d").deps_unknown,
            Some(DepsUnknown::Unidentified),
            "not in the platform's answer"
        );
        assert_eq!(
            root("a").deps_unknown,
            None,
            "a described version that declares nothing is a fact"
        );
    }

    /// Version objects by id do not change: after one good load a rebuild (a
    /// toggle burst) asks the platform nothing, and still knows everything while
    /// the platform is down. Only the ids the cache misses are asked, and only
    /// they go unknown when that fails.
    #[tokio::test]
    async fn a_rebuild_is_served_from_the_session_cache_while_the_platform_is_down() {
        let cache = VersionByIdCache::default();
        let alpha = [graph_row(
            "a",
            ModSource::Modrinth,
            "alpha",
            Some("alpha-v"),
        )];
        let online = StubVersionsPlatform {
            versions: vec![version_requiring("alpha", "alpha-v", &["lib"])],
            ..Default::default()
        };
        let first = graph_of(&alpha, &cache, |_| online.clone()).await;
        assert_eq!(first.roots[0].required.len(), 1);

        let offline = StubVersionsPlatform {
            offline: true,
            ..Default::default()
        };
        let again = graph_of(&alpha, &cache, |_| offline.clone()).await;
        assert_eq!(again.roots[0].deps_unknown, None);
        assert_eq!(again.roots[0].required.len(), 1, "served from the cache");
        assert!(
            offline.asked.lock().unwrap().is_empty(),
            "a full hit asks the platform nothing"
        );

        // A mod installed since is the one miss: only it is asked, only it is unknown.
        let with_epsilon = [
            alpha[0].clone(),
            graph_row("e", ModSource::Modrinth, "epsilon", Some("epsilon-v")),
        ];
        let later = graph_of(&with_epsilon, &cache, |_| offline.clone()).await;
        assert_eq!(
            *offline.asked.lock().unwrap(),
            [vec!["epsilon-v".to_string()]]
        );
        let root = |sha1: &str| later.roots.iter().find(|r| r.sha1 == sha1).unwrap();
        assert_eq!(root("a").deps_unknown, None);
        assert_eq!(root("a").required.len(), 1);
        assert_eq!(root("e").deps_unknown, Some(DepsUnknown::Unreachable));
    }
}
