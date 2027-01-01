pub mod accounts;
mod atomic_file;
pub mod bisect;
pub mod cancel_registry;
pub mod cli;
pub mod close;
mod commands;
pub mod content_root;
pub mod data_root;
pub mod datapacks;
pub mod deeplink;
pub mod diag;
pub mod error;
pub mod file_identity;
pub mod forge;
pub mod gpu_pref;
pub mod graphics_backend;
pub mod instances;
pub mod isolation;
pub mod java;
pub mod journal;
pub mod jre;
pub mod l10n;
pub mod launch;
pub mod logs;
pub mod mods;
pub mod naming;
pub mod network;
pub(crate) mod options_file;
pub mod paths;
pub mod pathsafe;
pub mod platform;
pub mod playtime;
pub mod process;
pub mod reports;
pub mod screenshots;
pub mod servers;
pub mod servers_runtime;
pub mod settings_sync;
pub mod shortcuts;
pub mod tasks;
/// In-process test seams replacing the `LUCERNA_*` env-var test overrides
/// (see the module docs for the glibc `setenv`/`getenv` heap-corruption flake
/// they avoid). Public so the `tests/` integration binaries can call `scope`.
pub mod test_seam;
pub mod themes;
pub mod tray;
pub mod uninstall_cleanup;
pub mod update;
pub mod url_scheme_retire;
pub mod verify;
pub mod versions;
pub mod window;
pub mod worlds;
pub mod zip_entry;

/// General-purpose process-wide lock for the few tests that need exclusive
/// access to a global (e.g. the in-memory keyring backend's `TEST_KEY`).
///
/// Env-var test overrides no longer go through here — they migrated to the
/// in-process [`test_seam`] registry, so nothing mutates `environ` during the
/// parallel test run anymore. This delegates to `test_seam`'s scope lock so
/// that those non-env global-state tests and the seam scopes share ONE
/// serialization domain (a key set under this lock can't be cleared by a
/// concurrent seam-holding test, and vice versa).
#[cfg(test)]
pub(crate) fn test_env_lock() -> std::sync::MutexGuard<'static, ()> {
    crate::test_seam::serialization_lock()
}

use tauri_specta::{collect_commands, collect_events, Builder};

/// Construct the tauri-specta builder (command + event registry). Extracted
/// from `run()` so the command/event registration lives in one reusable place
/// and bindings export can be driven from a single source of truth (the
/// `#[cfg(debug_assertions)]` export in `run()` calls this).
pub fn specta_builder() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        .commands(collect_commands![
            commands::greet,
            commands::list_accounts,
            commands::get_active_account,
            commands::set_active_account,
            commands::remove_account,
            commands::add_offline_account,
            commands::begin_microsoft_signin,
            commands::refresh_microsoft_account,
            commands::account_skin,
            commands::get_cosmetics,
            commands::cape_texture,
            commands::set_active_cape,
            commands::clear_active_cape,
            commands::upload_skin,
            commands::reset_skin,
            commands::skin_library_list,
            commands::skin_library_save,
            commands::skin_library_update,
            commands::skin_library_delete,
            commands::themes_list,
            commands::theme_read,
            commands::theme_save,
            commands::theme_delete,
            commands::list_versions,
            commands::install_version,
            commands::install_instance,
            commands::prepare_launch,
            commands::skip_launch_preparation,
            commands::launch_instance,
            commands::instance_quick_play_support,
            commands::stop_instance,
            commands::list_log_files,
            commands::read_log_file,
            commands::latest_crash,
            commands::diagnose_log,
            commands::diagnose_latest,
            commands::annotate_log_file,
            commands::annotate_log_text,
            commands::build_repair_plan,
            commands::execute_repair,
            commands::read_server_refusal,
            commands::resolve_refused_mods,
            commands::server_compare_mods,
            commands::share_log_to_mclogs,
            commands::open_mods_folder,
            commands::open_addon_folder,
            commands::open_kept_folder,
            commands::mods_reveal_file,
            commands::list_worlds,
            commands::list_world_names,
            commands::backup_world,
            commands::list_backups,
            commands::restore_backup,
            commands::list_orphaned_backup_worlds,
            commands::list_stranded_worlds,
            commands::recover_stranded_world,
            commands::delete_backup,
            commands::delete_world,
            commands::open_saves_folder,
            commands::open_backups_folder,
            commands::world_import,
            commands::world_migration_plan,
            commands::world_migrate,
            commands::list_screenshots,
            commands::list_all_screenshots,
            commands::screenshot_thumbnail,
            commands::screenshot_preview,
            commands::delete_screenshot,
            commands::save_screenshot_copy,
            commands::reveal_screenshot,
            commands::open_screenshots_folder,
            commands::clipboard_read_text,
            commands::clipboard_write_text,
            commands::copy_screenshot_to_clipboard,
            commands::save_annotated_screenshot,
            commands::annotated_default_path,
            commands::list_saved_servers,
            commands::add_saved_server,
            commands::remove_saved_server,
            commands::ping_server,
            commands::open_log_folder,
            commands::delete_log_file,
            commands::clear_old_logs,
            commands::apply_log_retention,
            commands::instance_journal_read,
            commands::instance_journal_clear,
            commands::instance_report_read,
            commands::list_fabric_loaders,
            commands::list_quilt_loaders,
            commands::list_forge_loaders,
            commands::list_neoforge_loaders,
            // Multi-instance (v0.3.0):
            commands::list_instances,
            commands::get_active_instance,
            commands::set_active_instance,
            commands::create_instance,
            commands::delete_instance,
            commands::set_instance_name,
            commands::rename_instance_dir,
            commands::preview_instance_dir_name,
            commands::instance_path_status,
            commands::change_instance_mc,
            commands::set_instance_loader,
            commands::set_instance_memory,
            commands::set_instance_min_heap,
            commands::set_instance_jvm_args,
            commands::set_instance_java,
            commands::file_access_info,
            commands::set_file_access,
            commands::set_file_access_folders,
            commands::instance_java_requirement,
            commands::java_detect,
            commands::java_check,
            commands::java_required_majors,
            commands::set_java_default,
            commands::ensure_instance_jre,
            commands::instance_memory_bounds,
            commands::detach_instance_pack,
            commands::open_instance_folder,
            commands::verify_instance,
            commands::repair_instance,
            commands::set_instance_icon,
            commands::clear_instance_icon,
            commands::instance_icon,
            commands::pre_launch_check,
            commands::running_instances,
            commands::get_playtime,
            commands::window_set_compact,
            commands::window_set_expanded_floor,
            commands::window_buttons_ready,
            commands::tray_set_labels,
            commands::close_set_labels,
            commands::app_close_ask_shown,
            commands::app_confirm_close,
            commands::app_cancel_close,
            // Mod browser (v0.5.0 sub-feature 3):
            commands::mods_search,
            commands::mods_project,
            commands::mods_projects,
            commands::mods_versions,
            commands::mods_changelog,
            commands::mods_plugin_versions,
            commands::mods_filter_satisfying,
            commands::mods_resolve_deps,
            commands::optimise_resolve,
            commands::mods_resolve_install_plan,
            commands::mods_install_with_deps,
            commands::mods_list_installed,
            commands::mods_disable,
            commands::mods_enable,
            commands::mods_uninstall,
            commands::mods_uninstall_many,
            commands::mods_restore_uninstalled,
            commands::mods_check_updates,
            commands::mods_list_holds,
            commands::mods_set_hold,
            commands::mods_groups_exist,
            commands::mods_groups_view,
            commands::mods_group_assign,
            commands::mods_group_rename,
            commands::mods_group_move,
            commands::mods_group_delete,
            commands::mods_last_update_check,
            commands::asset_install,
            commands::assets_list,
            commands::asset_uninstall,
            commands::asset_install_local,
            commands::assets_check_updates,
            commands::asset_update_one,
            commands::check_instance_mod_compat,
            commands::scan_instance_mod_compat,
            commands::mods_plan_mc_migration,
            commands::mods_apply_mc_migration,
            commands::mods_pack_origin_summary,
            commands::mods_enrich_pack_mods,
            commands::mods_learn_cross_ids,
            commands::mods_cross_aliases,
            commands::mods_update_one,
            commands::mods_find_orphans,
            commands::mods_dependency_graph,
            commands::instance_dependency_preflight,
            commands::mods_install_missing_required,
            commands::mods_install_dependency,
            commands::mods_resolve_dep_names,
            commands::mods_removal_impact,
            commands::mods_enable_impact,
            commands::mods_plan_version_fix,
            commands::mods_inspect_local,
            commands::mods_install_local,
            commands::mods_get_curseforge_key_status,
            commands::mods_set_curseforge_key,
            commands::mods_clear_curseforge_key,
            commands::mods_cache_size_bytes,
            commands::mods_clear_cache,
            // Modpack import (v0.5.0 sub-feature 4):
            commands::modpack_inspect,
            commands::modpack_import,
            commands::modpack_search,
            commands::modpack_fetch_to_temp,
            commands::modpack_status,
            commands::modpack_resolve_missing_with,
            commands::manual_downloads_supply,
            commands::manual_downloads_scan,
            commands::manual_downloads_supply_unverified,
            commands::manual_downloads_replace,
            commands::manual_downloads_default_folder,
            commands::modpack_restore_file,
            commands::modpack_get_versions,
            commands::modpack_project,
            commands::modpack_source_caps,
            commands::modpack_update_status,
            commands::modpacks_check_updates,
            commands::modpack_compute_update,
            commands::modpack_apply_update,
            commands::modpack_reimport_overrides,
            // Modpack export (v0.6.0):
            commands::export_preview,
            commands::export_modpack,
            commands::friend_status,
            commands::friend_preview,
            commands::friend_save,
            commands::friend_find_targets,
            commands::friend_compute_update,
            commands::friend_apply_update,
            commands::friend_connect_build,
            // Launcher instance import (Phase 1):
            commands::launcher_import_discover,
            commands::launcher_import_inspect_folder,
            commands::launcher_import_check_mc_version,
            commands::launcher_import_run,
            commands::open_imported_source_folder,
            // Instance clone (Session 3):
            commands::clone_instance,
            commands::clone_instance_scan,
            // Settings sync in the Shared data section (spec 2026-10-15 Part B):
            commands::settings_sync_state,
            commands::settings_sync_set_kind,
            commands::settings_sync_stop,
            commands::settings_sync_repair,
            // Mod-data transfer between instances (feedback #4 item 7):
            commands::transfer_scan,
            commands::transfer_mod_data,
            // The search for the mod that breaks the game.
            commands::bisect_state,
            commands::bisect_preview,
            commands::bisect_begin,
            commands::bisect_launch,
            commands::bisect_answer,
            commands::bisect_undo,
            commands::bisect_ask_partner,
            commands::bisect_finish,
            commands::mod_data_scan,
            // Onboarding (v0.5.0 sub-feature 5):
            commands::app_settings_get,
            commands::app_settings_mark_tour_completed,
            commands::app_settings_patch_general,
            commands::gpu_capability,
            // Self-update:
            commands::update_check,
            commands::update_install,
            commands::update_dismiss,
            commands::update_clear_dismissed,
            commands::update_skipped_version,
            // Post-update "What's new":
            commands::app_version,
            commands::app_build_info,
            commands::changelog_mark_seen,
            commands::take_update_recovery_report,
            // Own server (Plan 1: vanilla create / list / delete):
            commands::server_create,
            commands::server_list,
            commands::server_delete,
            commands::server_rename,
            commands::server_update_runtime_config,
            commands::server_set_java,
            // Own server (Plan 2: process management):
            commands::server_start,
            commands::server_stop,
            commands::server_kill,
            commands::server_restart,
            commands::server_send_command,
            // Own server (Plan 3: properties read/write):
            commands::server_read_properties,
            commands::server_write_properties,
            // Own server (Plan 3: mod management + folder open):
            commands::server_list_mods,
            commands::server_list_mods_enriched,
            commands::server_enrich_mods,
            commands::server_enrich_plugins,
            commands::server_delete_mod,
            commands::server_open_folder,
            // Own server (Plan 4: diagnosis + repair):
            commands::server_diagnose,
            commands::server_remove_mods,
            commands::server_accept_eula,
            commands::server_stop_orphan,
            commands::server_change_port,
            // Own server (Plan 4 phase 2: class-B log fixes):
            commands::server_raise_heap,
            commands::server_lower_heap,
            commands::server_redownload_jar,
            commands::server_disable_mods,
            commands::server_install_missing_dep,
            commands::server_quarantine_client_mods,
            // Own server (Plan 5: SFTP upload + export):
            commands::server_set_upload_config,
            commands::server_upload,
            commands::server_upload_resume_state,
            commands::server_upload_preflight,
            commands::server_cancel_upload,
            commands::server_export_zip,
            // Own server (S4 #24/#28: host-key preview + SFTP auth method):
            commands::server_host_key_preview,
            commands::server_get_upload_auth,
            commands::server_set_upload_auth,
            // Own server (Plan 6: client instance from server):
            commands::server_create_client_instance,
            // Own server (Plan 7: import from zip/folder):
            commands::server_import_inspect,
            commands::server_import_commit,
            commands::server_import_cancel,
            // Own server (Plan 8: connectivity / friends-join):
            commands::server_connectivity,
            commands::server_public_address,
            // Own server (Plan 9: backups):
            commands::server_backup_create,
            commands::server_backup_list,
            commands::server_backup_restore,
            commands::server_backup_delete,
            commands::server_backup_policy_get,
            commands::server_backup_policy_set,
            // Own server (Plan 10: log retention):
            commands::server_list_logs,
            commands::server_read_log,
            commands::server_open_logs_folder,
            // Own server (Plan 11: firewall help):
            commands::server_firewall_status,
            commands::server_firewall_add_rule,
            // Own server (S4 #9: whitelist / ops editor):
            commands::server_whitelist_list,
            commands::server_whitelist_add,
            commands::server_whitelist_remove,
            commands::server_ops_list,
            commands::server_ops_add,
            commands::server_ops_remove,
            // Own server (S2: mod content management — browse-install, enable,
            // local install, datapacks):
            commands::server_install_mod,
            commands::server_check_mod_updates,
            commands::server_update_one,
            commands::server_enable_mod,
            commands::server_disable_mod,
            commands::server_install_local,
            commands::server_list_datapacks,
            commands::server_install_datapack,
            commands::server_remove_datapack,
            commands::server_set_datapack_enabled,
            commands::server_install_datapack_version,
            commands::server_check_datapack_updates,
            commands::server_update_datapack_one,
            commands::mc_version_supports_datapacks,
            // Own server (plugin management: Paper/Purpur runtime/plugins/):
            commands::server_list_plugins,
            commands::server_list_plugins_enriched,
            commands::server_install_plugin,
            commands::server_check_plugin_updates,
            commands::server_update_plugin_one,
            commands::server_install_plugin_local,
            commands::server_enable_plugin,
            commands::server_disable_plugin,
            commands::server_delete_plugin,
            commands::server_open_plugins_folder,
            commands::server_open_mods_folder,
            // Own server (core switch: Vanilla->Paper/Purpur, Paper<->Purpur):
            commands::server_switch_core,
            commands::server_core_versions,
            // Data-root location:
            commands::get_data_location,
            commands::data_root_size_bytes,
            commands::data_root_free_bytes,
            commands::open_data_folder,
            commands::set_data_location,
            commands::plan_data_location_change,
            commands::adopt_data_location,
            commands::plan_data_location_reset,
            commands::cancel_data_location_move,
            commands::retry_data_move_cleanup,
            commands::open_data_move_leftovers,
            // Desktop integration (inbound intents, shortcuts):
            commands::take_pending_intent,
            commands::modpack_resolve_url,
            commands::shortcut_supported,
            commands::shortcut_create,
            commands::shortcut_default_name,
            // Client-side datapacks (Batch G: IPC surface):
            commands::datapacks_list_library,
            commands::datapacks_install_from_file,
            commands::datapacks_remove_from_library,
            commands::datapacks_list_for_world,
            commands::datapacks_add_to_world,
            commands::datapacks_remove_from_world,
            commands::datapacks_world_entry_kind,
            commands::datapacks_set_enabled_in_world,
            // Client-side datapacks (slice 2: catalog + library screen backend):
            commands::instance_supports_datapacks,
            commands::mods_datapack_versions,
            commands::datapacks_install_from_version,
            commands::datapacks_check_updates,
            commands::datapacks_update_one,
            // Vanilla Tweaks builder. No update command: VT packs are ordinary
            // library / sidecar rows, so the datapack update surfaces above
            // already cover them.
            commands::vt_catalogue,
            commands::vt_install_to_instance,
            commands::vt_install_to_server,
            // In-game mod localization (translation coverage + override editor):
            commands::l10n_coverage,
            commands::l10n_namespace_keys,
            commands::l10n_search,
            commands::l10n_set_override,
            commands::l10n_apply,
            // In-game mod localization (AI pre-fill):
            commands::l10n_prefill_estimate,
            commands::l10n_prefill_start,
            commands::l10n_prefill_cancel,
            commands::l10n_prefill_set_key,
            commands::l10n_prefill_key_status,
            commands::l10n_prefill_provider_defaults,
            commands::l10n_prefill_test_key,
            commands::l10n_revert_machine,
            commands::l10n_apply_targets,
            commands::l10n_export,
            commands::l10n_inspect_bundle,
            commands::l10n_import_bundle,
            commands::l10n_overridden_namespaces,
            // UI error reporting + the crash screen's actions:
            commands::log_ui_error,
            commands::open_launcher_log_folder,
            commands::restart_blocked,
            commands::restart_launcher,
        ])
        .events(collect_events![
            network::DownloadProgress,
            versions::InstallProgress,
            verify::VerifyProgress,
            launch::ProcessSpawned,
            launch::ProcessExited,
            launch::SettingsSyncExitFailed,
            commands::ModInstallProgress,
            commands::ModInstalled,
            commands::ModUninstalled,
            commands::ModToggle,
            commands::ModsReconciled,
            commands::ModsCrossIdsLearned,
            commands::ModInstallFailed,
            commands::GpuPrefApplied,
            commands::SignInNotRenewed,
            commands::JavaNoticed,
            commands::BisectChanged,
            servers_runtime::runtime::ServerLogLine,
            servers_runtime::runtime::ServerSpawned,
            servers_runtime::runtime::ServerExited,
            servers_runtime::transfer::ServerUploadProgress,
            commands::DataMigrationProgress,
            commands::UpdateInstallPhase,
            tray::TrayQuitRefused,
            close::CloseConfirmNeeded,
        ])
}

/// Dev-only: handle `--export-bindings [--check]` passed to the launcher.
///
/// Regenerates `src/lib/ipc/bindings.ts` from the same `specta_builder()` the
/// app uses, without launching the app — the no-dev-server regen path. Returns
/// `Some(exit_code)` when the flag is present (the caller should exit), or
/// `None` to continue launching normally.
///
/// This lives on the launcher binary rather than a second `[[bin]]`: a second
/// binary in this package makes `tauri build` try to copy a binary the bundler
/// can't find and aborts the bundle on every platform (it copies every declared
/// package binary), and only this binary carries the Windows application
/// manifest the exporter needs to start (a `tests/`/`examples/` binary does not
/// and fails with STATUS_ENTRYPOINT_NOT_FOUND).
#[cfg(debug_assertions)]
fn maybe_export_bindings_from_args(builder: &Builder<tauri::Wry>) -> Option<i32> {
    use specta_typescript::Typescript;

    if !std::env::args().any(|a| a == "--export-bindings") {
        return None;
    }
    let target = "../src/lib/ipc/bindings.ts";

    if std::env::args().any(|a| a == "--check") {
        let tmp = std::env::temp_dir().join("lucerna-bindings-freshness-check.ts");
        if let Err(e) = builder.export(Typescript::default(), &tmp) {
            crate::diag!("Failed to export bindings for --check: {e}");
            return Some(1);
        }
        let fresh = std::fs::read_to_string(&tmp).ok();
        let committed = std::fs::read_to_string(target).ok();
        if fresh.is_some() && fresh == committed {
            println!("bindings.ts is up to date.");
            return Some(0);
        }
        crate::diag!(
            "bindings.ts is STALE — a Rust command/type changed without regenerating.\n\
             Run: cargo run --manifest-path src-tauri/Cargo.toml -- --export-bindings"
        );
        return Some(1);
    }

    match builder.export(Typescript::default(), target) {
        Ok(()) => {
            println!("Regenerated {target}");
            Some(0)
        }
        Err(e) => {
            crate::diag!("Failed to regenerate bindings: {e}");
            Some(1)
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // First of all: it changes the environment, which is only sound while there
    // is one thread, and WebKit reads it when it starts.
    #[cfg(target_os = "linux")]
    platform::webview_env::prepare();

    let context = tauri::generate_context!();

    // Headless uninstall cleanup: `lucerna.exe --uninstall-cleanup [--list]`,
    // invoked by the NSIS uninstaller hook (installer/hooks.nsh) while the
    // binary still exists on disk. Must run before any Tauri/webview/plugin
    // init — no window, no single-instance guard, no data-root migration.
    #[cfg(windows)]
    if let Some(code) = uninstall_cleanup::maybe_run_from_args(&context.config().identifier) {
        std::process::exit(code);
    }

    let builder = specta_builder();

    // Dev-only no-app bindings regen: `cargo run -- --export-bindings [--check]`
    // exports the bindings and exits before the app launches.
    #[cfg(debug_assertions)]
    if let Some(code) = maybe_export_bindings_from_args(&builder) {
        std::process::exit(code);
    }

    // Cold start: a `lucerna://` URL dispatched by the OS, or a desktop
    // shortcut's `--launch`, arrives as argv of THIS process. Park it in the
    // PendingIntent slot below; the frontend drains it on mount
    // (`commands::take_pending_intent`). Parsed AFTER the two headless flags
    // above so neither can be mistaken for an intent.
    let startup_intent = cli::parse(std::env::args());

    #[cfg(debug_assertions)]
    builder
        .export(
            specta_typescript::Typescript::default(),
            "../src/lib/ipc/bindings.ts",
        )
        // Dev-only: if the bindings file cannot be written, the dev tree is
        // unwritable and there's no graceful path forward — crash loudly.
        .expect("Failed to export TypeScript bindings");

    tauri::Builder::default()
        // Single-instance guard MUST be the first plugin (Tauri requirement):
        // when a second copy of Lucerna is launched, this callback runs in the
        // already-running process and the new one exits. We surface the existing
        // window via the tray-restore path, which shows + unminimizes + focuses
        // it (and clears the tray icon if the launcher was hidden to tray during
        // a Minecraft session).
        //
        // The second launch's argv is then forwarded: a desktop shortcut's
        // `--launch` or an OS-dispatched `lucerna://` URL lands in the SAME
        // PendingIntent slot a cold start uses, and `intent-pending` nudges the
        // frontend to drain it. Trust model: argv may launch, a URL may only
        // open the import confirmation UI (see `cli`).
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            use tauri::{Emitter, Manager};
            if let Err(e) = crate::tray::restore_from_tray(app) {
                crate::diag!("[single-instance] failed to restore window: {e}");
            }
            if let Some(intent) = crate::cli::parse(argv) {
                app.state::<crate::cli::PendingIntent>().set(intent);
                if let Err(e) = app.emit("intent-pending", ()) {
                    crate::diag!("[single-instance] failed to emit intent-pending: {e}");
                }
            }
        }))
        .plugin(platform::opener::plugin())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .invoke_handler(builder.invoke_handler())
        .manage(window::WindowSizeState::default())
        .manage(window::frame::FrameState::default())
        .manage({
            let slot = cli::PendingIntent::default();
            if let Some(intent) = startup_intent {
                slot.set(intent);
            }
            slot
        })
        .on_window_event(|window, event| match event {
            // Closing the last window ends the process, and the exit hook below
            // force-kills every tracked game and server. So the close passes a
            // gate: a data move copying → no; one waiting for restart → yes;
            // otherwise ask what closing would lose (`close`). The window's
            // place is saved first: a close the user then cancels only costs
            // one extra save.
            tauri::WindowEvent::CloseRequested { api, .. } => {
                crate::window::persist::flush(tauri::Manager::app_handle(window));
                crate::close::on_close_requested(window, api);
            }
            // Remembered for the next start (#532).
            tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) => {
                crate::window::persist::on_geometry_event(window);
            }
            _ => {}
        })
        .setup(move |app| {
            // Resolve the effective data root before anything else touches app_dir.
            let default_root = crate::paths::default_app_data_dir(app.handle())
                .unwrap_or_else(|_| std::path::PathBuf::from("."));
            // One function decides the root — shared with the data-root move,
            // which asks it where the NEXT start will land before it deletes
            // anything (`data_root::startup`).
            let mut resolved = crate::data_root::startup::resolve_at_startup(
                &crate::data_root::startup::StartupInputs {
                    default_root: default_root.clone(),
                    redirect_file: crate::paths::redirect_file(app.handle()).ok(),
                    exe_dir: std::env::current_exe()
                        .ok()
                        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf)),
                    portable_allowed: crate::data_root::startup::portable_allowed(),
                },
            );
            // Lines produced before the log exists. `diag!` only reaches
            // stderr until `diag::init` runs, and the Windows GUI build
            // discards stderr — they are emitted right after init instead.
            let mut early_lines: Vec<String> = Vec::new();
            if resolved.must_create {
                if let Err(e) = std::fs::create_dir_all(&resolved.root) {
                    early_lines.push(format!(
                        "[setup] cannot create portable data root {}: {e} — using OS default",
                        resolved.root.display()
                    ));
                    resolved = crate::data_root::Resolved {
                        root: default_root.clone(),
                        configured: None,
                        fallback: None,
                        must_create: false,
                    };
                }
            }
            // Human-readable trail of WHICH branch picked the root — the
            // launcher log is the only evidence when a user reports "my
            // instances disappeared after an update". Emitted after
            // diag::init below so it lands in lucerna.log.
            let resolution_note = format!(
                "[data-root] root={} ({})",
                resolved.root.display(),
                if resolved.fell_back() {
                    "the configured data folder cannot be used — recovery session"
                } else if resolved.configured.is_some() {
                    "configured redirect"
                } else if resolved.must_create {
                    "fresh portable root next to the exe"
                } else if resolved.root != default_root {
                    "adopted portable root next to the exe"
                } else {
                    "OS default"
                }
            );
            // The reason, not just the fact: "reconnect the drive" and "fix the
            // folder permissions" are different answers.
            if let Some(reason) = &resolved.fallback {
                early_lines.push(format!(
                    "[data-root] recovery session because {}",
                    reason.describe()
                ));
            }
            let recovery_parent = crate::paths::recovery_parent(app.handle());
            let data_root = if resolved.fell_back() {
                // A recovery session never runs on the default folder: whatever
                // it wrote there — a seeded `app.json` first of all — would
                // later make "Reset to default" refuse. When the dir cannot be
                // created the session KEEPS the path: writes fail loudly rather
                // than fall through to the default folder.
                let (recovery, lines) =
                    crate::data_root::recovery::create(&recovery_parent, std::process::id());
                early_lines.extend(lines);
                crate::data_root::DataRoot {
                    launcher_dir: default_root.clone(),
                    session_root: Some(crate::data_root::recovery::session_path(
                        &recovery_parent,
                        std::process::id(),
                    )),
                    recovery,
                    resolved,
                }
            } else {
                crate::data_root::DataRoot::normal(resolved)
            };
            let seed_allowed = crate::data_root::should_seed(&data_root.resolved);
            {
                use tauri::Manager;
                app.manage(data_root);
            }

            // Open the launcher's own diagnostic log (lucerna.log) first, so
            // subsequent `diag!` lines in setup are captured. Best-effort.
            diag::init(app.handle());
            crate::diag!("{resolution_note}");
            for line in early_lines {
                crate::diag!("{line}");
            }

            // The main window is created here rather than in tauri.conf.json
            // (the config's `windows` array is empty) so that in release
            // builds its WebView2 profile can live under the resolved data
            // root — keeping browser cache out of %LOCALAPPDATA% and inside
            // the install/data folder. Dev builds keep the default profile
            // location (a dev webview must not mix with a real install's).
            //
            // It opens where and how it was closed (#532): built hidden at the
            // saved size, then placed and shown by `window::persist` — tauri's
            // builder takes only a logical position, which is ambiguous across
            // monitors with different scales.
            {
                use tauri::Manager;
                let startup = crate::window::persist::startup_placement(app.handle());
                let placement = startup.placement;
                app.state::<crate::window::WindowSizeState>()
                    .set_placement(&placement);
                crate::window::persist::init(app.handle(), &startup);
                let min = placement.builder_min_size();
                let mut main_window =
                    tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::default())
                        .title("Lucerna")
                        .inner_size(placement.size.width, placement.size.height)
                        .min_inner_size(min.width, min.height)
                        .visible(false);
                // The page draws the window buttons itself (`window::frame`).
                if crate::window::frame::OWN_FRAME {
                    crate::window::frame::await_buttons(app.handle());
                    main_window = main_window
                        .decorations(false)
                        .initialization_script(crate::window::frame::INIT_SCRIPT)
                        .on_page_load(|window, payload| {
                            if payload.event() == tauri::webview::PageLoadEvent::Started {
                                crate::window::frame::await_buttons(window.app_handle());
                            }
                        });
                }
                #[cfg(all(windows, not(debug_assertions)))]
                {
                    main_window = main_window.data_directory(
                        app.state::<crate::data_root::DataRoot>()
                            .launcher_dir
                            .join("webview"),
                    );
                }
                let window = main_window.build()?;
                crate::window::persist::place_and_show(&window, &placement)?;
            }

            // Windows: the taskbar / title-bar icon is a single HICON that the
            // shell rescales per context. Tauri's default window icon is built
            // from the largest configured frame, so at a 24px (100% DPI) taskbar
            // slot our pixel-art lantern ends up downscaled from 256 and looks
            // blurry. Set a crisp native-size (24px) icon so it renders 1:1.
            #[cfg(windows)]
            {
                use tauri::Manager;
                if let Some(win) = app.get_webview_window("main") {
                    const ICON_RGBA: &[u8] = include_bytes!("../icons/window-icon.rgba");
                    if let Err(e) = win.set_icon(tauri::image::Image::new(ICON_RGBA, 24, 24)) {
                        crate::diag!("[setup] set window icon failed: {e}");
                    }
                }
            }

            // An unfinished data-folder move may have left this root's
            // `app.json` renamed to `app.json.moved` (a rollback that could
            // neither rename nor copy it back). Put it back BEFORE the seed
            // below writes a fresh one over the user's settings.
            //
            // Neither runs in a recovery session: it has no root of the user's
            // to heal or seed, and a seed written into the default folder is
            // what later makes "Reset to default" refuse.
            if seed_allowed {
                if let Ok(root) = crate::paths::app_dir(app.handle()) {
                    if let Some(line) = crate::data_root::relocate::restore_hidden_app_json(&root) {
                        crate::diag!("{line}");
                    }
                }

                // One-shot instance migration. Non-fatal on error — the UI has
                // an empty-state fallback that lets the user manually recover
                // by creating an instance through the Manage modal.
                if let Err(e) = instances::migrate::migrate_or_seed(app.handle()) {
                    crate::diag!("[setup] instances::migrate_or_seed failed: {e}");
                }
            } else {
                crate::diag!("[setup] recovery session: nothing is seeded or healed");
            }
            builder.mount_events(app);

            // Retire the `lucerna://` scheme registration. Versions 0.21.0–0.24.x
            // had an opt-in toggle for it; the toggle is gone, so anyone who had
            // turned it on would be left with a registry key and no off switch.
            // Remove a key that is provably ours and settle the consent flag —
            // see `url_scheme_retire`. For everyone else this is one registry
            // read and no write. Without the exe path `state` cannot tell "ours"
            // from "someone else's", so a failure to resolve either input skips
            // the run (the restrictive answer) and says so.
            match (
                crate::paths::app_file(app.handle()),
                std::env::current_exe(),
            ) {
                (Ok(app_json), Ok(exe)) => {
                    let report = crate::url_scheme_retire::retire_url_scheme(
                        &app_json,
                        crate::platform::protocol::state(&exe),
                        crate::platform::protocol::unregister,
                    );
                    crate::url_scheme_retire::log_report(&report);
                }
                (Err(e), _) => {
                    crate::diag!("[setup] lucerna:// retirement skipped: app_file: {e}")
                }
                (_, Err(e)) => {
                    crate::diag!("[setup] lucerna:// retirement skipped: current_exe: {e}")
                }
            }

            // Re-arm per-server auto-backup schedulers. The interval task only
            // lives for the launcher session it was set in, so without this an
            // enabled backup policy silently stops producing snapshots after a
            // restart until the user re-saves settings. Best-effort; spawns its
            // own tasks internally.
            crate::commands::rearm_backup_schedulers(app.handle());

            // Empty every instance's mod trash of entries from EARLIER sessions:
            // an uninstall stays undoable for the session that offered it, never
            // past a restart (D2). Own task, no delay — unlike the webview sweep
            // below it waits for nothing but the trash lock, which it takes like
            // every other trash writer. The cutoff is this session's start, so an
            // uninstall made while it runs keeps its undo window.
            // `paths::instances_dir` is the throwaway root in a recovery session,
            // so the unreachable data folder is never touched.
            let session_start = std::time::SystemTime::now();
            match crate::paths::instances_dir(app.handle()) {
                Ok(dir) => {
                    tauri::async_runtime::spawn(async move {
                        let lines =
                            crate::mods::trash::purge_earlier_sessions(dir, session_start).await;
                        for line in lines {
                            crate::diag!("{line}");
                        }
                    });
                }
                Err(e) => crate::diag!("[setup] mod trash purge skipped: instances_dir: {e}"),
            }

            // Clear modpack archives staged for an import or an update that
            // never consumed them: a dialog closed, a preview that failed, a
            // launcher closed midway. Only files a day old go, so one that
            // another Lucerna process still holds stays: a build with its own
            // identifier, or the user's other session, shares the folder (see
            // `mods::modpack::source::stage`). Own thread, no delay. The folder
            // is in the OS temp dir, not the data root, so a recovery session
            // clears it too.
            match crate::mods::modpack::source::stage::staging_dir(app.handle()) {
                Ok(dir) => {
                    std::thread::spawn(move || {
                        let now = std::time::SystemTime::now();
                        for line in crate::mods::modpack::source::stage::sweep_stale(&dir, now) {
                            crate::diag!("{line}");
                        }
                    });
                }
                Err(e) => crate::diag!("[setup] modpack staging sweep skipped: {e}"),
            }

            // Take back access entries nobody needs any more: of an instance
            // deleted in Explorer, of a data folder that moved, of a change
            // that was cut short. Not in a recovery session: its root has no
            // instances, and every entry would look unneeded.
            if seed_allowed {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    crate::isolation::service::tidy_at_start(&handle);
                });
            }

            // Undo the content updates an earlier session left unfinished (a
            // crash or a kill mid-update). The instances are claimed HERE,
            // synchronously — `setup` completes before the webview's first IPC,
            // so neither Play nor any writer can act on a half-updated profile;
            // the undo runs on the async runtime and the frontend reads its
            // outcome through `take_update_recovery_report`. Not in a recovery
            // session: its root is a throwaway with nothing of the user's.
            let recovery_dir = match crate::paths::instances_dir(app.handle()) {
                Ok(dir) => Some(dir),
                Err(e) => {
                    crate::diag!("[setup] update recovery: instances_dir: {e}");
                    None
                }
            };
            crate::commands::start_update_recovery(
                app.handle(),
                recovery_dir,
                seed_allowed,
                session_start,
            );

            // Remove `webview/` profiles that an earlier data-root move left in
            // its old root (they were in use by that process). Delayed: the
            // previous process's WebView2 children may still be exiting. Off
            // the startup path; failures are retried on the next start.
            //
            // The same thread sweeps stale recovery-session dirs — on EVERY
            // start, because the start after a killed recovery session is
            // usually a normal one.
            {
                use tauri::Manager;
                let state = app.state::<crate::data_root::DataRoot>();
                // In a recovery session the profile IN USE is
                // `<default>/webview`, which a pending note may well name —
                // and with a throwaway root the sweep's own-profile guard would
                // not recognise it. The note is kept for the next normal start.
                let sweep_webviews = !state.resolved.fell_back();
                let own_profile_dir = state.launcher_dir.clone();
                let own_session_dir = state.session_root.clone();
                let default_dir = default_root.clone();
                let recovery_parent = recovery_parent.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(10));
                    if sweep_webviews {
                        for line in crate::data_root::cleanup_note::sweep(
                            &default_dir,
                            &own_profile_dir,
                            &|dir| std::fs::remove_dir_all(dir),
                        ) {
                            crate::diag!("{line}");
                        }
                    }
                    for line in crate::data_root::recovery::sweep(
                        &recovery_parent,
                        own_session_dir.as_deref(),
                        &crate::data_root::recovery::remove_no_follow,
                    ) {
                        crate::diag!("{line}");
                    }
                });
            }

            // Idle refresh task: scan accounts and refresh any Microsoft account
            // whose access token is within 5 minutes of expiry. Mirrors Mojang
            // reference launcher's silent-renew behaviour. Failures are logged to
            // stderr but don't surface to the UI — the next interactive sign-in
            // will prompt the user if the refresh chain is unrecoverable.
            //
            // The scan runs immediately on startup and then every 60s (sleep is at
            // the END of the loop). A launcher that was closed overnight would
            // otherwise spend the first 60s serving an expired token to `Play`,
            // making multiplayer joins fail with "Invalid session" until the first
            // pass eventually fired. `launch_instance` also refreshes just-in-time
            // before building argv, but a proactive startup pass keeps every other
            // token-consuming path (skins, profile) fresh too.
            // Warm the CurseForge key cache off the main thread: the session's
            // first CurseForge request then finds the answer ready instead of
            // paying the keyring round trip (or an unlock prompt) on a runtime
            // worker. A request that beats this thread does that one read
            // itself, once, behind the cache lock and the keychain gate.
            std::thread::spawn(crate::mods::curseforge::keyring::warm);

            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs_f64())
                        .unwrap_or(0.0);
                    match crate::accounts::list_accounts(&app_handle) {
                        Ok(accounts) => {
                            for a in accounts {
                                if a.kind != crate::accounts::store::AccountKind::Microsoft {
                                    continue;
                                }
                                let Some(exp) = a.expires_at else {
                                    continue;
                                };
                                if exp <= now + 300.0 {
                                    if let Err(e) =
                                        crate::accounts::microsoft::refresh(&app_handle, &a.id)
                                            .await
                                    {
                                        crate::diag!(
                                            "microsoft refresh: failed for account {}: {e}",
                                            a.id
                                        );
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            crate::diag!("microsoft refresh: list_accounts failed: {e}");
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                }
            });

            Ok(())
        })
        .build(context)
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            // macOS: a click on the Dock icon with no visible window (minimised
            // or hidden to the tray when a game started) must bring the launcher
            // back. tao answers AppKit with has_visible_windows, so without this
            // the Dock icon does nothing for a minimised or hidden window.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen {
                has_visible_windows: false,
                ..
            } = event
            {
                crate::tray::restore_or_log(app_handle, "dock reopen");
            }
            // Bug A root fix: never orphan server children. On launcher exit,
            // synchronously force-kill every tracked server process, then sweep
            // persisted PID files so a server adopted after a restart (alive on
            // disk but not in this session's map) is killed too, not left to
            // hold its world lock.
            if let tauri::RunEvent::ExitRequested { .. } = event {
                // The window's place, while the window still exists (`app.exit`
                // after a confirmed close, quit from the tray, an update restart).
                crate::window::persist::flush(app_handle);
                crate::servers_runtime::runtime::kill_all_running();
                // Same for client Minecraft processes: never orphan a running
                // game when the launcher exits.
                crate::launch::spawn::kill_all_running();
                if let Ok(dir) = crate::paths::servers_dir(app_handle) {
                    crate::servers_runtime::runtime::kill_persisted_orphans(&dir);
                }
            }
            // A recovery session's throwaway root goes with the process. Only a
            // dir this process actually created can be named here (the type
            // guarantees it); a leftover is swept by the next start. `Exit`
            // is delivered on window close, `app.exit()` and an OFF-main-thread
            // `app.restart()` — every command that restarts is async.
            if let tauri::RunEvent::Exit = event {
                use tauri::Manager;
                if let Some(state) = app_handle.try_state::<crate::data_root::DataRoot>() {
                    if let Some(dir) = &state.recovery {
                        let line = crate::data_root::recovery::remove_at_exit(
                            dir,
                            &crate::data_root::recovery::remove_no_follow,
                        );
                        crate::diag!("{line}");
                    }
                }
            }
        });
}
