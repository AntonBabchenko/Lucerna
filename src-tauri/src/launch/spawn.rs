//! Process spawn + per-instance run state + exit watcher.
//!
//! State design: running processes are tracked in a keyed
//! `ProcessRegistry<ClientRun>` (id → pid + run data), so multiple instances
//! can run at once. Each running `Child` is owned by its exit-watcher task,
//! which calls `.wait().await` on it. `stop(id)` cannot share that `&mut Child`
//! with the watcher, so it kills by PID instead, via
//! `crate::platform::kill_process_tree`. Removal is pid-matched (`remove_if_pid`)
//! so a stop()+relaunch's stale watcher never evicts the fresh entry.

use crate::accounts::Account;
use crate::error::{Error, Result};
use crate::instances::schema::InstanceFile;
use crate::jre::java_executable_path;
use crate::launch::argfile::{self, JvmArgsRoute, ProfileJvm};
use crate::launch::args::{build_argv, ArgvInput};
use crate::launch::natives::extract_natives;
use crate::launch::quick_play::QuickPlay;
use crate::paths::{
    assets_dir, instance_dir, instance_logs_dir, instance_natives_dir, libraries_dir,
    minecraft_dir, versions_dir,
};
use crate::process::registry::ProcessRegistry;
use crate::process::GameChild;
use crate::versions::version_json::{parse, VersionDetails};
use serde::Serialize;
use specta::Type;
use std::sync::{Mutex, OnceLock};
use tauri::AppHandle;
use tauri_specta::Event;

#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct ProcessSpawned {
    pub instance_id: String,
    pub version_id: String,
    pub pid: u32,
    /// A test launch of the mod search, in its temporary copy.
    pub trial: bool,
}

/// The settings sync after a game exited failed (spec 2026-10-15 §B3).
/// Emitted before `ProcessExited`; the page warns, and the instance's Shared
/// data section shows the reason until a later sync succeeds.
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct SettingsSyncExitFailed {
    pub instance_id: String,
    pub failure: crate::settings_sync::SyncFailure,
}

#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct ProcessExited {
    pub instance_id: String,
    pub version_id: String,
    /// Process exit code. `-1` when the process was terminated by a signal.
    pub code: i32,
    /// True when the exit was caused by the user pressing Stop.
    pub user_requested: bool,
    /// Absolute path to the launch log file for this run.
    pub log_path: String,
    /// A test launch of the mod search: nothing about the instance itself.
    pub trial: bool,
}

/// Per-running-instance data. `pid` lives in the registry entry; this carries
/// what the RAM guardrail and the account-conflict check need.
#[derive(Clone)]
struct ClientRun {
    max_heap_mb: u32,
    /// Account id this instance was launched with — lets `account_in_use`
    /// warn when the same account is about to be used by a second instance.
    account_id: String,
}

fn registry() -> &'static ProcessRegistry<ClientRun> {
    static REG: OnceLock<ProcessRegistry<ClientRun>> = OnceLock::new();
    REG.get_or_init(ProcessRegistry::new)
}

/// True iff `instance_id` currently has a running process.
pub fn is_running(instance_id: &str) -> bool {
    registry().is_running(instance_id)
}

/// The process that runs under `instance_id`, if any.
pub fn running_pid(instance_id: &str) -> Option<u32> {
    registry().pid_of(instance_id)
}

/// True iff `instance_id` is mid-launch — claimed by [`start`] but not yet
/// registered as running. The datapack write gate consults this alongside
/// [`is_running`]: a `level.dat` write racing the boot (which opens the world
/// and rewrites `level.dat` itself) is exactly as unsafe as one racing the
/// running game, and `is_running` stays false for the whole multi-second
/// spawn pipeline.
pub fn is_starting(instance_id: &str) -> bool {
    registry().is_starting(instance_id)
}

/// True iff ANY instance is running (tray + app-exit teardown).
pub fn is_any_running() -> bool {
    registry().is_any_running()
}

/// True iff ANY instance is mid-launch (see [`is_starting`]).
pub fn is_any_starting() -> bool {
    registry().is_any_starting()
}

/// True iff an instance other than `instance_id` runs or starts.
pub(crate) fn others_play(instance_id: &str) -> bool {
    registry().is_any_other_active(instance_id)
}

/// Count `instance_id` as starting while `launch::prepare` works on the files
/// it starts with. `None` when it already runs or starts.
pub(crate) fn claim_preparation(instance_id: &str) -> Option<impl Drop> {
    registry().claim_start(instance_id)
}

/// `(instance_id, pid, max_heap_mb)` for every running instance.
pub fn running_snapshot() -> Vec<(String, u32, u32)> {
    registry()
        .snapshot()
        .into_iter()
        .map(|(id, pid, run)| (id, pid, run.max_heap_mb))
        .collect()
}

/// The instance_id of a currently-running instance launched with `account_id`,
/// if any, excluding `exclude_instance_id` (the candidate about to launch — it
/// must never be reported as conflicting with itself). Used to warn about the
/// same account being used by two running instances (online-session conflict on
/// real servers).
///
/// If multiple running instances share the account, which one is named is
/// arbitrary (HashMap order); the conflict statement is true regardless.
pub fn account_in_use(account_id: &str, exclude_instance_id: &str) -> Option<String> {
    registry()
        .snapshot()
        .into_iter()
        .find(|(id, _, run)| id != exclude_instance_id && run.account_id == account_id)
        .map(|(id, _, _)| id)
}

// ---------------------------------------------------------------------------
// User-initiated stop tracking
// ---------------------------------------------------------------------------
//
// `stop()` force-kills the process tree, which the OS reports as a non-zero
// exit code (Windows) or a signal-termination / `-1` (Unix) — indistinguishable
// from a crash at the exit-watcher. This set carries the "the user asked for
// this" intent from `stop()` through to the per-instance `ProcessExited` event.
// Keyed by instance id so one instance's Stop never mislabels another's exit.

fn stop_requested() -> &'static Mutex<std::collections::HashSet<String>> {
    static SET: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

/// Record that the user requested `instance_id` be stopped.
fn mark_stop_requested(instance_id: &str) {
    stop_requested()
        .lock()
        .expect("stop-requested set poisoned")
        .insert(instance_id.to_string());
}

/// Whether a stop was requested, without taking the request.
fn is_stop_requested(instance_id: &str) -> bool {
    stop_requested()
        .lock()
        .expect("stop-requested set poisoned")
        .contains(instance_id)
}

/// Read and clear the stop request for `instance_id` — true iff a stop was
/// requested since it was last cleared.
fn take_stop_requested(instance_id: &str) -> bool {
    stop_requested()
        .lock()
        .expect("stop-requested set poisoned")
        .remove(instance_id)
}

// ---------------------------------------------------------------------------
// Playtime session tracking
// ---------------------------------------------------------------------------

struct SessionStart {
    instance_root: std::path::PathBuf,
    started_unix_ms: i64,
}

fn sessions() -> &'static Mutex<std::collections::HashMap<String, SessionStart>> {
    static SESSIONS: OnceLock<Mutex<std::collections::HashMap<String, SessionStart>>> =
        OnceLock::new();
    SESSIONS.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

fn note_session_start(instance_id: &str, instance_root: std::path::PathBuf) {
    let start = chrono::Utc::now().timestamp_millis();
    sessions()
        .lock()
        .expect("playtime session mutex poisoned")
        .insert(
            instance_id.to_string(),
            SessionStart {
                instance_root,
                started_unix_ms: start,
            },
        );
}

/// Close the in-flight playtime session and return the instance root plus the
/// session length in seconds, so the caller can journal the launch attempt
/// without duplicating the session bookkeeping. `None` when no session was
/// open (a stale watcher, or a start that never registered).
fn note_session_end(instance_id: &str) -> Option<(std::path::PathBuf, u64)> {
    let start = sessions()
        .lock()
        .expect("playtime session mutex poisoned")
        .remove(instance_id)?;
    let end = chrono::Utc::now().timestamp_millis();
    let seconds = ((end - start.started_unix_ms).max(0) as u64) / 1000;
    if let Err(e) = crate::playtime::record_session_at(&start.instance_root, seconds) {
        crate::diag!(
            "playtime: failed to record session at {}: {e}",
            start.instance_root.display()
        );
    }
    Some((start.instance_root, seconds))
}

/// Wall-clock start time (unix ms) of the in-flight playtime session for
/// `instance_id`, if it is running. Lets the UI show live elapsed playtime.
pub fn session_started_ms(instance_id: &str) -> Option<i64> {
    sessions()
        .lock()
        .expect("playtime session mutex poisoned")
        .get(instance_id)
        .map(|s| s.started_unix_ms)
}

// ---------------------------------------------------------------------------
// Tray hide / restore
// ---------------------------------------------------------------------------

/// What the launcher window does when a game starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartWindowAction {
    Minimise,
    HideToTray,
}

/// Only the FIRST running game moves the window (no game was running before
/// this one); "keep" does nothing.
fn start_window_action(
    setting: crate::instances::schema::GameStartWindow,
    was_any_running_before: bool,
) -> Option<StartWindowAction> {
    use crate::instances::schema::GameStartWindow;
    if was_any_running_before {
        return None;
    }
    match setting {
        GameStartWindow::Keep => None,
        GameStartWindow::Minimise => Some(StartWindowAction::Minimise),
        GameStartWindow::HideToTray => Some(StartWindowAction::HideToTray),
    }
}

/// Schedule what "When a game starts" asks for (minimise, or hide to the
/// tray) for when the spawned MC process has actually opened its window. Not
/// synchronously on spawn: the JVM may take 5–15 seconds (Mojang splash, Forge
/// mod scan, etc.) to render anything — moving the launcher first leaves the
/// user staring at the desktop. (`wait_for_window_ready` is a no-op off
/// Windows, so there it happens at spawn.)
fn maybe_schedule_start_window_action(
    app: &tauri::AppHandle,
    instance_id: &str,
    pid: u32,
    was_any_running_before: bool,
) {
    let path = match crate::paths::app_file(app) {
        Ok(p) => p,
        Err(e) => {
            crate::diag!("window: game-start action skipped — no app.json path: {e}");
            return;
        }
    };
    let settings = match crate::instances::store::read_app_json(&path) {
        Ok(s) => s,
        Err(e) => {
            crate::diag!("window: game-start action skipped — settings unreadable: {e}");
            return;
        }
    };
    let Some(action) = start_window_action(settings.general.start_window(), was_any_running_before)
    else {
        return;
    };

    let instance_id = instance_id.to_string();
    let app_clone = app.clone();
    tokio::spawn(async move {
        crate::platform::wait_for_window_ready(pid).await;
        // If MC exited during the wait (crash, fast-quit, manual kill),
        // there's nothing to move the window *for* — the exit-watcher's
        // restore would undo it at once.
        if !is_running(&instance_id) {
            return;
        }
        let app_for_action = app_clone.clone();
        let res = app_clone.run_on_main_thread(move || {
            // Checked again HERE, in main-thread order: the exit watcher removes
            // the game before posting its restore, so a game that closed after the
            // check above is seen now — the window is not moved for a game that
            // is gone, with nothing left to bring it back.
            if !is_running(&instance_id) {
                return;
            }
            // An open close question must not be hidden or minimised along with
            // the window: the user would be left with no visible answer.
            if crate::close::ask_pending() {
                crate::diag!("window: not moving it — a close question is open");
                return;
            }
            match action {
                StartWindowAction::HideToTray => {
                    if let Err(e) = crate::tray::hide_to_tray(&app_for_action) {
                        crate::diag!("tray: hide failed: {e}");
                    }
                }
                StartWindowAction::Minimise => {
                    use tauri::Manager;
                    match app_for_action.get_webview_window("main") {
                        Some(window) => {
                            if let Err(e) = window.minimize() {
                                crate::diag!("window: minimise failed — left as it is: {e}");
                            }
                        }
                        None => crate::diag!("window: minimise skipped — no main window"),
                    }
                }
            }
        });
        if let Err(e) = res {
            crate::diag!("window: run_on_main_thread failed: {e}");
        }
    });
}

/// A game that was started.
pub struct Started {
    pub pid: u32,
    pub java_notice: Option<crate::java::notice::JavaNotice>,
}

/// Prove that the limits hold, then start the game with them. The proof comes
/// last, so nothing changes between it and the start. Blocking work: access
/// lists of a whole instance, and every mod read once.
#[cfg(windows)]
async fn spawn_limited(
    l: crate::isolation::Layout,
    named_files: Vec<std::path::PathBuf>,
    java: std::path::PathBuf,
    argv: Vec<String>,
    added_env: Vec<(String, String)>,
    (out, err): (std::fs::File, std::fs::File),
) -> Result<GameChild> {
    tokio::task::spawn_blocking(move || {
        let env = crate::isolation::env::environment(std::env::vars_os(), &added_env, &l);
        crate::diag!("launch: starting with limited file access");
        crate::isolation::service::start_proven(&l, &java, named_files, |token| {
            crate::process::spawn_minecraft_limited(
                token,
                &java,
                &argv,
                &l.minecraft(),
                &env,
                &out,
                &err,
            )
        })
        .map(GameChild::Limited)
    })
    .await
    .map_err(|e| Error::io("<limited file access>", e))?
}

/// Spawn Minecraft for `instance`. `effective_version_id` is what
/// `versions::install_version` was called with (e.g. `"1.20.4"` for
/// vanilla, `"fabric-loader-0.16.5-1.20.4"` for Fabric). Returns the
/// OS PID and what there is to say about a Java the user chose. Emits `ProcessSpawned` immediately and `ProcessExited` when
/// the child terminates.
///
/// With `trial` the game runs in the mod search's temporary copy: no playtime,
/// no journal row, no log cleanup, and its end is recorded in the search.
pub async fn start(
    instance: &InstanceFile,
    effective_version_id: &str,
    account: &Account,
    app: &AppHandle,
    quick_play: Option<&QuickPlay>,
    options: &crate::launch::LaunchOptions,
    trial: Option<&crate::bisect::TrialRun>,
) -> Result<Started> {
    // Reserve THIS instance's id across the whole spawn. `claim_start` returns
    // None if the id is already running OR already starting — closing the TOCTOU
    // window where two rapid `start()` calls could both spawn a Minecraft for
    // the same instance. The claim's `Drop` releases the reservation if any step
    // before `insert` fails (via `?` early-return); `claim.commit()` releases it
    // once the live process is registered and the exit-watcher owns teardown.
    let claim = registry()
        .claim_start(&instance.id)
        .ok_or_else(|| Error::AlreadyRunning {
            instance_id: instance.id.clone(),
        })?;
    // Re-check the datapack-update flag AFTER claiming. `launch_instance`
    // checks it at command entry, but the account refresh between that check
    // and here is a network round-trip — a whole update can start inside it.
    // The two sides pair Dekker-style: each sets its own flag first
    // (`claim_start` here, `DatapackUpdateGuard::acquire` there), then checks
    // the other's, so whichever interleaving occurs at least one side sees
    // the other and refuses. The claim's `Drop` releases the reservation on
    // this early return.
    if crate::datapacks::guard::update_in_progress() {
        return Err(Error::InstanceBusy);
    }
    // Same pairing with a world migration (`instances::maintenance`). The
    // migration claims BOTH instances' maintenance slots first and only then
    // checks `is_running || is_starting`; this side claimed `starting` first
    // (above) and only now checks the slot. Whichever interleaving occurs, at
    // least one side sees the other's claim and refuses — a launch cannot slip
    // in between the migration's claim and its running-check, nor the other
    // way round. `launch_instance` checks the slot at command entry too, but
    // the account refresh between there and here is the same network
    // round-trip a whole migration can begin inside. The claim's `Drop`
    // releases the `starting` reservation on this early return, so a refused
    // launch leaves nothing for the migration's own check to trip over.
    if crate::instances::maintenance::maintenance_is_active(&instance.id) {
        return Err(Error::InstanceBusy);
    }
    // The same two-sided check against a rebuild of installed Forge files
    // (`forge::installer::processors`), which rewrites shared libraries in place:
    // it marks itself, then checks for running and starting games.
    if crate::forge::installer::processors::rebuild_in_progress() {
        return Err(Error::InstanceBusy);
    }
    // And against a repair, which marks itself and then checks for games.
    if crate::verify::repair_in_progress() {
        return Err(Error::InstanceBusy);
    }
    // Fresh run: clear any stale stop request for THIS instance.
    let _ = take_stop_requested(&instance.id);

    let versions = versions_dir(app).map_err(|e| Error::io("<versions_dir>", e))?;
    let libraries = libraries_dir(app).map_err(|e| Error::io("<libraries_dir>", e))?;
    let assets = assets_dir(app).map_err(|e| Error::io("<assets_dir>", e))?;
    let game_dir = minecraft_dir(app, &instance.id).map_err(|e| Error::io("<minecraft_dir>", e))?;
    let natives_dir = instance_natives_dir(app, &instance.id)
        .map_err(|e| Error::io("<instance_natives_dir>", e))?;
    let logs_dir =
        instance_logs_dir(app, &instance.id).map_err(|e| Error::io("<instance_logs_dir>", e))?;
    let is_trial = trial.is_some();
    let (game_dir, logs_dir) = match trial {
        Some(t) => (t.game_dir.clone(), t.logs_dir.clone()),
        None => (game_dir, logs_dir),
    };

    // Limited file access: refused here where this system has none, and the
    // folders a limited game could write are emptied before they are filled.
    let limited = {
        let (app, id) = (app.clone(), instance.id.clone());
        let copy = trial.map(|t| t.game_dir.clone());
        tokio::task::spawn_blocking(move || {
            crate::isolation::service::begin(&app, &id, copy.as_deref())
        })
        .await
        .map_err(|e| Error::io("<limited file access>", e))??
    };
    // Its own assets folder: links to the shared one, but skins of its own.
    let assets = match &limited {
        Some(l) => l.assets(),
        None => assets,
    };

    // Settings sync (spec 2026-10-15 §B3), before natives: this instance
    // counts as starting, so no other writer can touch its files. A failure
    // stops the launch here, and the claim's `Drop` releases `starting`.
    let sync_root = instance_dir(app, &instance.id).map_err(|e| Error::io("<instance_dir>", e))?;
    let synced = if options.skip_settings_sync || is_trial {
        None
    } else {
        let data_root = crate::paths::app_dir(app).map_err(|e| Error::io("<app_dir>", e))?;
        let (inst, versions_at, mc, loader) = (
            sync_root.clone(),
            versions.clone(),
            instance.mc_version.clone(),
            instance.loader,
        );
        let confirmed = options.game_closed_confirmed;
        let facts = tokio::task::spawn_blocking(move || {
            crate::settings_sync::launch_sync(
                &data_root,
                &inst,
                &versions_at,
                &mc,
                loader,
                confirmed,
                &|pid| crate::platform::process_image_probe(pid, "java"),
            )
            .map(|facts| facts.map(|f| (data_root, f)))
        })
        .await
        .map_err(|e| Error::io("<settings sync>", e))??;
        facts
    };
    // The version JSON is parsed here: the version jar decision reads its JVM
    // arguments (spec 2026-10-16 §3.1).
    let version_json_path = versions
        .join(effective_version_id)
        .join(format!("{effective_version_id}.json"));
    let version_json_str = tokio::fs::read_to_string(&version_json_path)
        .await
        .map_err(|e| Error::io(version_json_path.display().to_string(), e))?;
    let details: VersionDetails = parse(&version_json_str).map_err(|e| {
        Error::io(
            version_json_path.display().to_string(),
            format!("parse: {e}"),
        )
    })?;

    // The vanilla client jar is `versions/<mc>/<mc>.jar`. A loader install's id
    // is not the MC id, and the instance knows its MC version: the mc-aware
    // parse is unambiguous, while a loader version may itself contain `-`.
    let mc = if crate::versions::loaders::parse_synth_id_with_mc(
        effective_version_id,
        &instance.mc_version,
    )
    .is_some()
    {
        instance.mc_version.clone()
    } else {
        effective_version_id.to_string()
    };
    // Every era ends its classpath with a version jar, as the official launcher
    // does. A profile whose ignore list names `${version_name}.jar` gets that
    // name; any other profile gets the vanilla jar itself.
    let version_jar_plan =
        crate::launch::classpath::plan_version_jar(&details, &versions, effective_version_id, &mc)?;

    let component = details
        .java_version
        .as_ref()
        .map(|jv| jv.component.as_str())
        .unwrap_or(crate::jre::DEFAULT_LEGACY_COMPONENT);
    // The Java the instance chose — or Settings' default for the major this
    // version needs — probed and judged; else Lucerna's runtime, which must be
    // on disk. A chosen Java that fails is the launch's error, never a silent
    // switch to the managed one (`java::launch_java`), and Settings that cannot
    // be read are a refusal, never "no default" (`java::defaults_for`).
    let required = crate::java::required_major(&details);
    let defaults = crate::java::defaults_for(instance.java.as_ref(), || {
        crate::java::settings_defaults(app)
    })?;
    let java_source = crate::java::resolve(
        instance.java.as_ref(),
        crate::java::Owner::Instance,
        &defaults,
        required,
    );
    let managed_java = java_executable_path(component, app)?;
    // From here until the game has exited nothing may replace the runtime it
    // runs on; the exit watcher drops this.
    let java_in_use =
        (java_source == crate::java::JavaSource::Managed).then(|| crate::jre::lease(component));
    if java_in_use.is_some() {
        let marker = crate::jre::marker_path(component, app)?;
        match crate::java::jre_presence(&marker, &managed_java) {
            crate::java::Presence::Present => {}
            crate::java::Presence::Missing => {
                return Err(Error::ManagedJavaMissing {
                    component: component.to_string(),
                })
            }
            crate::java::Presence::Unreadable(details) => {
                return Err(Error::io(managed_java.display().to_string(), details))
            }
        }
    }
    let java = crate::java::launch_java(
        &java_source,
        managed_java,
        Some(required),
        |exe, required| async move { crate::java::check(app, &exe, required).await },
    )
    .await?;
    let java_notice = match java_source {
        crate::java::JavaSource::Custom { .. } => {
            crate::java::notice::for_custom(&java.exe, java.version.as_deref(), &java.guard)
        }
        // Said by the preparation, which knows why it was not updated.
        crate::java::JavaSource::Managed => None,
    };
    let java_path = java.exe;

    let os = current_os();
    let arch = current_arch();

    let version_jar = crate::launch::version_jar::ensure(&version_jar_plan, &mc).await?;

    extract_natives(&details.libraries, &libraries, &natives_dir, os, arch).await?;

    tokio::fs::create_dir_all(&game_dir)
        .await
        .map_err(|e| Error::io(game_dir.display().to_string(), e))?;
    tokio::fs::create_dir_all(&logs_dir)
        .await
        .map_err(|e| Error::io(logs_dir.display().to_string(), e))?;

    let profile = build_argv(&ArgvInput {
        details: &details,
        account,
        java_path: java_path.clone(),
        libraries_dir: libraries,
        assets_dir: assets,
        natives_dir,
        game_dir: game_dir.clone(),
        version_jar,
        os,
        arch,
        quick_play,
    })?;

    // Prepend custom JVM args: `-Xmx<heap>m` plus the sanitised
    // `extra_jvm_args`. Both go in BEFORE the manifest's JVM args, so a
    // manifest-supplied flag can override the user's setting if it needs to
    // (spec decision). The heap is clamped into a launchable range and the
    // extra args are sanitised here, at the point of use, so a stale or
    // hostile instance file cannot produce a JVM that refuses to start or an
    // unbounded/control-char arg blob.
    let ram_mb = crate::platform::total_system_ram_mb();
    let heap_mb = crate::launch::args::clamp_heap_mb(instance.max_heap_mb, ram_mb);
    // Initial heap (-Xms, when set) + max heap (-Xmx). Built by a pure helper so
    // the clamp (Xms never exceeds Xmx, or the JVM refuses to start) is unit
    // tested. Both go BEFORE the manifest's JVM args so a manifest flag can
    // still override. Minecraft's own defaults for the version stand in front of
    // them all, so the guard, the player's memory and arguments win over those.
    // Lossy, not `env::var`: a value that is not Unicode is still read.
    let env = |name: &str| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned());
    let mut players = crate::launch::jvm_defaults::from_environment(env);
    players.extend(instance.extra_jvm_args.split_whitespace().map(String::from));
    let defaults = crate::launch::jvm_defaults::for_launch(
        &versions,
        &mc,
        &crate::launch::jvm_defaults::Host {
            os,
            arch,
            version: crate::platform::os_version::windows(),
            ram_mb,
        },
        (java.major, required),
        &players,
    )
    .await;
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut user_jvm = crate::launch::args::leading_jvm_args(
        defaults,
        &java.guard,
        instance.min_heap_mb,
        heap_mb,
        &instance.extra_jvm_args,
    );
    #[cfg(windows)]
    if let Some(l) = &limited {
        user_jvm.extend(crate::isolation::surroundings::prepare(
            l, &java_path, &user_jvm,
        )?);
    }
    if java.guard.flag {
        crate::diag!("java: starting with the Base64 intrinsics off (CVE-2026-114938)");
    }

    // GPU preference: best-effort, never blocks launch. "Automatic" touches
    // nothing. An app.json that cannot be read applies nothing and SAYS so —
    // it used to read as Auto silently.
    let gpu_pref = match crate::paths::app_file(app)
        .map_err(|e| e.to_string())
        .and_then(|p| crate::instances::store::read_app_json(&p).map_err(|e| e.to_string()))
    {
        Ok(af) => af.general.gpu_preference,
        Err(e) => {
            crate::diag!("gpu: cannot read the preference, applying nothing: {e}");
            crate::instances::schema::GpuPreference::Auto
        }
    };
    if gpu_pref != crate::instances::schema::GpuPreference::Auto
        && !crate::java::gpu_applies_to(&java_source)
    {
        crate::diag!(
            "gpu: per-executable preference not written for {}: it is not Lucerna's runtime, and that entry is shared with every program that runs it",
            java_path.display()
        );
    } else if gpu_pref != crate::instances::schema::GpuPreference::Auto {
        match crate::gpu_pref::record_path(app) {
            Ok(record) => match crate::gpu_pref::apply(
                &crate::platform::gpu::OsRegistry,
                &record,
                &java_path,
                gpu_pref,
            ) {
                Ok(crate::gpu_pref::Applied::Refused(why)) => {
                    crate::diag!("gpu: refused for {}: {why}", java_path.display())
                }
                Ok(_) => {}
                Err(e) => crate::diag!("gpu: apply failed for {}: {e}", java_path.display()),
            },
            Err(e) => crate::diag!("gpu: cannot resolve the record path: {e}"),
        }
    }
    // Linux: env vars on the child (empty elsewhere).
    let gpu_env = crate::platform::gpu::launch_env(gpu_pref);

    let log_path = logs_dir.join(unique_launch_log_name());
    let log_file = std::fs::File::create(&log_path)
        .map_err(|e| Error::io(log_path.display().to_string(), e))?;
    let log_file_err = log_file
        .try_clone()
        .map_err(|e| Error::io(log_path.display().to_string(), e))?;

    // resolved before spawn so no fallible `?` can fire after a live child exists (orphan-leak guard).
    // `instance_dir` resolves to `<app_data>/instances/<id>`, the instance root
    // expected by `crate::playtime::record_session_at`.
    let inst_root = instance_dir(app, &instance.id).map_err(|e| Error::io("<instance_dir>", e))?;

    // The profile's JVM arguments: in an argument file on Windows with Java 9+
    // (the classpath alone outgrows Windows' 32 767-character command line
    // under a long data folder path), else inline. Written last before the
    // spawn, so no earlier failure leaves one behind, and kept after the game
    // exits: a mod that restarts the game re-runs `@<file>` (spec 2026-11-04 §3).
    let jvm_args_file = crate::paths::instance_jvm_args_file(app, &instance.id)
        .map_err(|e| Error::io("<instance_jvm_args_file>", e))?;
    let java_words = java
        .major
        .map_or_else(|| "unknown".to_string(), |m| m.to_string());
    let jdk_java_options = env("JDK_JAVA_OPTIONS");
    let disabled = argfile::expansion_disabled(&user_jvm, jdk_java_options.as_deref());
    #[cfg(windows)]
    let named_files = crate::isolation::surroundings::files_named_in(&profile.jvm);
    let profile_jvm = match argfile::route_for(os, java.major, disabled) {
        JvmArgsRoute::CommandLine => {
            let why = if disabled {
                format!(
                    "{} is set in the JVM arguments or JDK_JAVA_OPTIONS",
                    argfile::DISABLE_ARGFILES
                )
            } else {
                format!("Java {java_words}")
            };
            crate::diag!("launch: profile JVM arguments on the command line ({why})");
            // A file from an earlier launch must not pass for this one's.
            argfile::remove(&jvm_args_file);
            ProfileJvm::Inline(profile.jvm)
        }
        JvmArgsRoute::ArgFile => {
            let bytes = argfile::write(&jvm_args_file, &profile.jvm)?;
            crate::diag!(
                "launch: profile JVM arguments in {} ({} arguments, {bytes} bytes, Java {java_words})",
                jvm_args_file.display(),
                profile.jvm.len()
            );
            ProfileJvm::File(jvm_args_file.clone())
        }
    };
    let argv = argfile::command_line(user_jvm, profile_jvm, profile.main_class, profile.game);

    let spawned = match limited {
        None => crate::process::spawn_minecraft(
            &java_path,
            &argv,
            &game_dir,
            &gpu_env,
            log_file,
            log_file_err,
        )
        .map(GameChild::Plain),
        #[cfg(windows)]
        Some(l) => {
            spawn_limited(
                l,
                named_files,
                java_path,
                argv,
                gpu_env,
                (log_file, log_file_err),
            )
            .await
        }
        #[cfg(not(windows))]
        Some(_) => Err(crate::isolation::IsolationProblem::UnsupportedOs.into()),
    };
    // A launch that did not start leaves no argument file behind.
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => {
            argfile::remove(&jvm_args_file);
            return Err(e);
        }
    };
    let Some(pid) = child.id() else {
        argfile::remove(&jvm_args_file);
        return Err(Error::JavaSpawn {
            details: "spawned but no PID available".into(),
        });
    };

    let version_id_owned = effective_version_id.to_string();
    let log_path_owned = log_path.clone();

    // Snapshot liveness BEFORE this instance is registered so the tray hide
    // fires only for the first running instance.
    let was_any_running_before = registry().is_any_running();

    registry().insert(
        &instance.id,
        pid,
        ClientRun {
            max_heap_mb: heap_mb,
            account_id: account.id.clone(),
        },
    );
    // Registry now holds the live process; the exit-watcher owns teardown.
    claim.commit();

    // The marker that tells a later launcher session this game may still run
    // (spec §B3, R4). Not fatal: the game is running; without it a launcher
    // crash leaves one question less answerable, which the log says.
    if synced.is_some() {
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        if let Err(e) = crate::settings_sync::marker::write(&sync_root, pid, started) {
            crate::diag!("settings sync: could not write the running-game marker ({e})");
        }
    }

    if is_trial {
        // Before the exit watcher exists: an end cannot be overwritten.
        crate::bisect::mark_running(&inst_root, pid);
    }
    let trial_root = is_trial.then(|| inst_root.clone());

    let _ = ProcessSpawned {
        instance_id: instance.id.clone(),
        version_id: version_id_owned.clone(),
        pid,
        trial: is_trial,
    }
    .emit(app);

    // Without a session there is no playtime and no journal row at the end.
    if !is_trial {
        note_session_start(&instance.id, inst_root);
    }
    maybe_schedule_start_window_action(app, &instance.id, pid, was_any_running_before);

    let instance_id_for_retention = instance.id.to_string();
    let instance_id_for_event = instance.id.to_string();
    let app_clone = app.clone();
    tokio::spawn(async move {
        let exit_code = child.wait().await.unwrap_or(-1);
        drop(java_in_use);
        // Settings sync after exit (spec §B3): before `remove_if_pid`, so the
        // instance still counts as running and nothing else can touch it, and
        // only while the registry still holds THIS pid (`kill_all_running`
        // removes it first; then the next launch captures instead).
        if let Some((data_root, facts)) = synced {
            if registry().pid_of(&instance_id_for_event) == Some(pid) {
                let inst = sync_root.clone();
                let done = tokio::task::spawn_blocking(move || {
                    let outcome = crate::settings_sync::after_exit(&data_root, &inst, &facts);
                    if let Err(e) = crate::settings_sync::marker::remove(&inst) {
                        crate::diag!(
                            "settings sync: could not remove the running-game marker ({e})"
                        );
                    }
                    outcome
                })
                .await;
                match done {
                    Ok(Ok(())) => {}
                    Ok(Err(failure)) => {
                        // The raw error was logged where it happened.
                        crate::diag!(
                            "settings sync after exit failed for {}: {:?}",
                            instance_id_for_event,
                            failure
                        );
                        if let Err(e) = (SettingsSyncExitFailed {
                            instance_id: instance_id_for_event.clone(),
                            failure,
                        })
                        .emit(&app_clone)
                        {
                            crate::diag!("settings sync: could not announce the failure ({e})");
                        }
                    }
                    Err(e) => crate::diag!("settings sync after exit did not finish ({e})"),
                }
            }
        }
        // A test launch: what it left is read while the instance still counts
        // as running, so nothing can rebuild its folder meanwhile.
        if let Some(root) = trial_root {
            if registry().pid_of(&instance_id_for_event) == Some(pid) {
                let stopped = is_stop_requested(&instance_id_for_event);
                let log = log_path_owned.clone();
                let done = tokio::task::spawn_blocking(move || {
                    crate::bisect::record_exit(&root, exit_code, stopped, &log);
                })
                .await;
                if let Err(e) = done {
                    crate::diag!("[bisect] the end of a test launch was not recorded ({e})");
                }
            }
        }
        // ABA-safe: only clear/announce if this map entry is still OUR pid. A
        // stop()+relaunch could have inserted a NEW pid under this id before
        // this stale watcher woke; `remove_if_pid` refuses to evict it.
        if !registry().remove_if_pid(&instance_id_for_event, pid) {
            return;
        }
        // Consume the stop request: did this exit come from the user pressing
        // Stop for THIS instance?
        let user_requested = take_stop_requested(&instance_id_for_event);
        let log_path_for_journal = log_path_owned.to_string_lossy().into_owned();
        let _ = ProcessExited {
            instance_id: instance_id_for_event.clone(),
            version_id: version_id_owned,
            code: exit_code,
            user_requested,
            log_path: log_path_for_journal.clone(),
            trial: is_trial,
        }
        .emit(&app_clone);
        if is_trial {
            if let Err(e) = (crate::commands::BisectChanged {
                instance_id: instance_id_for_event.clone(),
            })
            .emit(&app_clone)
            {
                crate::diag!("[bisect] could not announce the end of a test launch ({e})");
            }
        }
        // Record session end. Fires for both clean (code 0) and crash
        // (non-zero / -1) exits — the spec requires we always persist
        // the duration regardless of exit reason.
        //
        // The same close-out feeds the instance journal: one row per FINISHED
        // launch, classified by the same (user_requested, exit_code) pair the
        // `ProcessExited` event above carries, so the history can never
        // disagree with the exit toast the user just saw.
        if let Some((inst_root, seconds)) = note_session_end(&instance_id_for_event) {
            crate::journal::record(
                &inst_root,
                crate::journal::JournalEvent::Launch {
                    outcome: crate::journal::launch_outcome(user_requested, exit_code),
                    exit_code: Some(exit_code),
                    duration_seconds: seconds as f64,
                    log_path: Some(log_path_for_journal),
                },
            );
        }
        // Opt-in old-log cleanup. Runs after the session's logs have
        // settled (MC rotates latest.log at START, so the full set is
        // complete at exit). Non-fatal: a cleanup failure must never
        // block process teardown or tray restore.
        if !is_trial {
            if let Err(e) =
                crate::logs::retention::apply_from_settings(&app_clone, &instance_id_for_retention)
            {
                crate::diag!("log-retention: cleanup failed for {instance_id_for_retention}: {e}");
            }
        }
        // Bring the window back on ANY exit — from the tray, or un-minimised.
        // Idempotent: shows / un-minimises / focuses a window that never moved.
        //
        // MUST run on the main (GUI) thread, exactly like the hide path
        // above. `restore_from_tray` removes the icon via
        // `remove_tray_by_id` (which calls `TrayIcon::close()`), and on
        // Windows that teardown (`Shell_NotifyIcon`) is a GUI-thread
        // operation — it has to run on the thread that created the icon.
        // Off-thread, the icon was left painted in the tray and every
        // subsequent launch stacked another orphan.
        let app_for_restore = app_clone.clone();
        let res = app_clone.run_on_main_thread(move || {
            if let Err(e) = crate::tray::restore_from_tray(&app_for_restore) {
                crate::diag!("tray: restore failed: {e}");
            }
        });
        if let Err(e) = res {
            crate::diag!("tray: run_on_main_thread (restore) failed: {e}");
        }
    });

    Ok(Started { pid, java_notice })
}

/// Kill the running MC process for `instance_id` if any. Idempotent: returns
/// Ok(()) if that instance is not running. Uses platform-native kill-by-PID so
/// it doesn't have to share `&mut Child` with the exit-watcher task.
pub fn stop(instance_id: &str) -> Result<()> {
    let Some(pid) = registry().pid_of(instance_id) else {
        return Ok(());
    };
    // Mark before the kill so the exit-watcher (which wakes on `.wait()`
    // returning) sees the intent and labels the exit as user-requested.
    mark_stop_requested(instance_id);
    crate::platform::kill_process_tree(pid);
    Ok(())
}

/// Force-kill every tracked client process (called on app exit so no Minecraft
/// is orphaned). Best-effort; clears the registry.
pub fn kill_all_running() {
    for (id, pid, _heap) in running_snapshot() {
        mark_stop_requested(&id);
        crate::platform::kill_process_tree(pid);
        // record playtime ourselves: we remove the registry entry below, so the
        // exit-watcher's remove_if_pid will no-op and skip note_session_end.
        // Same reason the journal row is written here: without it, quitting the
        // launcher with the game running would drop that launch from history.
        // No exit code is observable on this path — we killed the process and
        // dropped the registry entry before anything could read a status.
        if let Some((inst_root, seconds)) = note_session_end(&id) {
            crate::journal::record(
                &inst_root,
                crate::journal::JournalEvent::Launch {
                    outcome: crate::journal::LaunchOutcome::Stopped,
                    exit_code: None,
                    duration_seconds: seconds as f64,
                    log_path: None,
                },
            );
        }
        registry().remove(&id);
    }
}

fn current_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

fn current_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x64"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x86"
    }
}

/// Collision-safe launch-log filename. The stamp is `launch-<unix-seconds>`
/// (Slice 7's logs viewer sorts by mtime, so seconds granularity is fine for
/// ordering), but a crash-loop relaunch within the same wall-clock second
/// would otherwise reuse the exact filename and truncate the previous run's
/// log — destroying the crash evidence we need to diagnose the loop. A
/// per-process monotonic counter disambiguates same-second relaunches.
fn unique_launch_log_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("launch-{secs}-{n}.log")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_os_is_known() {
        assert!(["windows", "macos", "linux"].contains(&current_os()));
    }

    #[test]
    fn current_arch_is_known() {
        assert!(["x64", "aarch64", "x86"].contains(&current_arch()));
    }

    #[test]
    fn unique_launch_log_name_is_filename_safe_and_distinct() {
        let a = unique_launch_log_name();
        let b = unique_launch_log_name();
        assert!(!a.is_empty());
        assert!(a.ends_with(".log"));
        // Two calls in the same second must not collide (counter suffix).
        assert_ne!(a, b, "same-second relaunches must get distinct names");
        for ch in a.chars() {
            assert!(
                ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'),
                "stamp char {ch:?} not filename-safe",
            );
        }
    }

    // `is_running()` / `stop()` share process-wide state; behavioural
    // tests live in the manual e2e step. Pure helpers above are the
    // unit-test surface here.

    // The stop-requested set is keyed by instance id; this test owns a unique
    // id start-to-finish so it never races another test's key.
    #[test]
    fn stop_requested_mark_take_round_trip() {
        let id = "inst-stop-unit-test";
        assert!(!take_stop_requested(id), "unmarked reads false");
        mark_stop_requested(id);
        assert!(take_stop_requested(id), "marked reads true");
        assert!(!take_stop_requested(id), "take consumes the flag");
    }

    #[test]
    fn only_the_first_game_moves_the_window_and_keep_moves_nothing() {
        use crate::instances::schema::GameStartWindow::{HideToTray, Keep, Minimise};
        assert_eq!(start_window_action(Keep, false), None);
        assert_eq!(
            start_window_action(Minimise, false),
            Some(StartWindowAction::Minimise)
        );
        assert_eq!(
            start_window_action(HideToTray, false),
            Some(StartWindowAction::HideToTray)
        );
        assert_eq!(start_window_action(Minimise, true), None);
        assert_eq!(start_window_action(HideToTray, true), None);
    }

    // These two touch the process-wide registry/sessions singletons; each owns
    // a unique instance id and cleans up its own entry so it never interferes
    // with another test's view of global run state.

    #[test]
    fn account_in_use_finds_matching_running_instance() {
        let id = "inst-account-in-use-unit-test";
        let other = "inst-account-in-use-unit-test-OTHER";
        let account_id = "account-in-use-unit-test-xyz";
        assert_eq!(
            account_in_use(account_id, other),
            None,
            "no entry initially"
        );
        registry().insert(
            id,
            424_242,
            ClientRun {
                max_heap_mb: 2048,
                account_id: account_id.to_string(),
            },
        );
        // Excluding a DIFFERENT instance still reports the match.
        assert_eq!(account_in_use(account_id, other).as_deref(), Some(id));
        // Excluding the matching instance's OWN id must not report a self-conflict.
        assert_eq!(
            account_in_use(account_id, id),
            None,
            "an instance never conflicts with itself"
        );
        assert_eq!(
            account_in_use("some-other-account-unit-test", other),
            None,
            "a different account is not reported in use"
        );
        registry().remove(id);
        assert_eq!(
            account_in_use(account_id, other),
            None,
            "removal clears the entry"
        );
    }

    #[test]
    fn session_started_ms_reports_running_session_start() {
        let id = "inst-session-started-unit-test";
        assert_eq!(session_started_ms(id), None, "no session initially");
        note_session_start(
            id,
            std::path::PathBuf::from("/nonexistent/session-unit-test"),
        );
        let ms = session_started_ms(id).expect("running session has a start ms");
        assert!(ms > 0, "start ms is a real unix timestamp");
        // Remove directly (not via note_session_end) to avoid the bogus-root
        // playtime write; we only need to clear the global map entry.
        sessions()
            .lock()
            .expect("playtime session mutex poisoned")
            .remove(id);
        assert_eq!(session_started_ms(id), None, "removal clears the session");
    }
}
