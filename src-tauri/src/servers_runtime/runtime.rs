//! Долгоживущий серверный процесс: состояние, консоль-стрим, команды, стоп.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use tauri::AppHandle;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use serde::Serialize;
use specta::Type;
use tauri_specta::Event;

use crate::error::{Error, Result};
use crate::servers_runtime::schema::ServerCore;

/// One line of server console output (stdout or stderr), streamed to the UI.
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct ServerLogLine {
    pub server_id: String,
    pub line: String,
}

/// Emitted when a server process starts.
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct ServerSpawned {
    pub server_id: String,
    pub pid: u32,
}

/// Emitted when a server process exits. `code` is -1 if signal-terminated.
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct ServerExited {
    pub server_id: String,
    pub code: i32,
}

/// Live handle for a running server. `stdin` is shared so `send_command` can
/// write to it asynchronously without holding the map lock across an await.
pub(crate) struct RunningServer {
    pub pid: u32,
    pub stdin: Arc<tokio::sync::Mutex<tokio::process::ChildStdin>>,
}

fn state() -> &'static Mutex<HashMap<String, RunningServer>> {
    static S: OnceLock<Mutex<HashMap<String, RunningServer>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Server ids whose `start()` is in flight but has not yet registered a running
/// process. Guards the TOCTOU window between the `is_running` check and the
/// `RunningServer` insert: without it, two concurrent starts both pass the gate
/// and spawn two JVMs into one world (the ERROR_LOCK_VIOLATION world-region
/// lock). Lock order is always `state()` first, then `starting()`.
fn starting() -> &'static Mutex<HashSet<String>> {
    static S: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashSet::new()))
}

/// RAII claim on an in-flight start. Held from the top of `start()` until after
/// the running entry is inserted (or any early-return error); `Drop` releases
/// the id from `starting()`.
struct StartClaim {
    id: String,
}

impl Drop for StartClaim {
    fn drop(&mut self) {
        starting()
            .lock()
            .expect("server starting set poisoned")
            .remove(&self.id);
    }
}

/// Atomically claim the start slot for `id`. Returns `None` if the server is
/// already running OR already starting, so the caller maps that to
/// `ServerAlreadyRunning`. Takes both locks in the fixed order state→starting.
fn claim_start(id: &str) -> Option<StartClaim> {
    let running = state().lock().expect("server state poisoned");
    if running.contains_key(id) {
        return None;
    }
    let mut starting_guard = starting().lock().expect("server starting set poisoned");
    if !starting_guard.insert(id.to_string()) {
        return None;
    }
    Some(StartClaim { id: id.to_string() })
}

/// True iff a server with this id currently has a running process.
pub fn is_running(id: &str) -> bool {
    state()
        .lock()
        .expect("server state poisoned")
        .contains_key(id)
}

/// True while `start` holds the start claim for this server but its process
/// is not yet in the live map — the window `is_running` cannot see, which
/// spans Java resolution and a possible JRE download.
///
/// Takes only `starting()`, so it cannot violate the module's
/// state-then-starting lock order.
pub fn is_starting(id: &str) -> bool {
    starting()
        .lock()
        .expect("server starting set poisoned")
        .contains(id)
}

/// True while ANY server's `start` holds its claim (see [`is_starting`]).
pub fn is_any_starting() -> bool {
    !starting()
        .lock()
        .expect("server starting set poisoned")
        .is_empty()
}

/// In-process subscribers to a server's console output, keyed by server id.
/// `spawn_pump` forwards every line here in addition to the `ServerLogLine`
/// UI event, so backend code can await a specific console response — e.g. the
/// backup flow waits for the save-confirmation line instead of sleeping a
/// guessed interval. Entries are dropped wherever the running entry is
/// removed (exit watcher, force-kill, kill-all) — see [`drop_line_watcher`].
fn line_watchers() -> &'static Mutex<HashMap<String, tokio::sync::broadcast::Sender<String>>> {
    static W: OnceLock<Mutex<HashMap<String, tokio::sync::broadcast::Sender<String>>>> =
        OnceLock::new();
    W.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Drop the console-line watcher channel for `id` so subscribers observe
/// `RecvError::Closed` promptly. MUST be called from every path that removes
/// the server's running entry — a missed call leaves a subscriber (e.g. a
/// backup awaiting the save confirmation) blocked until its own timeout.
fn drop_line_watcher(id: &str) {
    line_watchers()
        .lock()
        .expect("line watchers poisoned")
        .remove(id);
}

/// Subscribe to the raw console lines of server `id`. A slow subscriber may
/// observe `RecvError::Lagged` (bounded channel) — callers scanning for one
/// marker line should just keep receiving. For a server that is not running,
/// returns an already-closed receiver instead of resurrecting a map entry the
/// exit bookkeeping has already cleaned up. (A server exiting between the
/// check and the insert can still leak one entry until the same id next runs;
/// that window is a few instructions and the entry is reused on restart.)
pub fn subscribe_lines(id: &str) -> tokio::sync::broadcast::Receiver<String> {
    if !is_running(id) {
        let (tx, rx) = tokio::sync::broadcast::channel(1);
        drop(tx);
        return rx;
    }
    line_watchers()
        .lock()
        .expect("line watchers poisoned")
        .entry(id.to_string())
        .or_insert_with(|| tokio::sync::broadcast::channel(256).0)
        .subscribe()
}

/// PID of the running server, if any.
pub fn running_pid(id: &str) -> Option<u32> {
    state()
        .lock()
        .expect("server state poisoned")
        .get(id)
        .map(|r| r.pid)
}

/// Ids of every server whose `start` currently holds its claim — the
/// starting counterpart of [`running_ids_snapshot`], so a server mid-start is
/// named by the close dialog rather than missed.
pub fn starting_ids_snapshot() -> Vec<String> {
    starting()
        .lock()
        .expect("server starting set poisoned")
        .iter()
        .cloned()
        .collect()
}

/// Snapshot of (server_id, pid) for every currently-tracked running server.
/// Collected under the lock and returned owned so callers never hold the lock
/// across a kill (avoids the exit-watcher deadlock).
pub fn running_ids_snapshot() -> Vec<(String, u32)> {
    state()
        .lock()
        .expect("server state poisoned")
        .iter()
        .map(|(id, rs)| (id.clone(), rs.pid))
        .collect()
}

/// Force-kill every tracked server process. Called synchronously from the
/// launcher's exit hook so server children are never orphaned (Bug A root).
/// Best-effort: the in-memory map is cleared so a repeat call is a no-op.
pub fn kill_all_running() {
    for (id, pid) in running_ids_snapshot() {
        crate::platform::kill_process_tree(pid);
        drop_line_watcher(&id);
    }
    state().lock().expect("server state poisoned").clear();
}

/// Force-kill the JVM recorded in `pid_file` when it is still alive AND still
/// ours (image match defeats PID recycling), then clear the file regardless (a
/// stale or recycled record is removed too). Returns true iff a live owned
/// process was killed. Shared by the exit sweep, `stop`, and `server_delete`.
pub fn kill_owned_pid(pid_file: &Path) -> bool {
    let Some(pid) = crate::servers_runtime::pid::read_pid(pid_file) else {
        return false;
    };
    let ours =
        crate::platform::process_alive(pid) && crate::platform::process_image_matches(pid, "java");
    if ours {
        crate::platform::kill_process_tree(pid);
    }
    // Clear unconditionally: a killed-ours pid is now dead, a stale file points
    // at nothing, and a recycled pid was never our server.
    crate::servers_runtime::pid::clear_pid(pid_file);
    ours
}

/// Sweep every server's persisted `runtime/server.pid` under `servers_root`,
/// killing any leftover JVM that is still alive and ours and clearing each PID
/// file. Complements `kill_all_running` (this session's in-memory children
/// only): a server adopted after a launcher restart lives only on disk, so
/// without this sweep it would be re-orphaned on exit (re-triggering the
/// world-lock bug). Best-effort; a missing root is a no-op.
pub fn kill_persisted_orphans(servers_root: &Path) {
    let Ok(entries) = std::fs::read_dir(servers_root) else {
        return;
    };
    for entry in entries.flatten() {
        kill_owned_pid(&entry.path().join("runtime").join("server.pid"));
    }
}

/// Decide the running/pid a `server_list` row should show, reconciling the
/// in-memory map against a persisted PID. Pure: liveness/identity are passed in
/// so it is testable without real processes. The in-memory entry (this launcher
/// session owns it) always wins; otherwise a recorded PID is adopted only when
/// it is alive AND still ours (defeats PID recycling).
pub fn reconcile_running(
    in_memory: Option<u32>,
    recorded_pid: Option<u32>,
    alive_and_ours: bool,
) -> (bool, Option<u32>) {
    if let Some(pid) = in_memory {
        return (true, Some(pid));
    }
    match recorded_pid {
        Some(pid) if alive_and_ours => (true, Some(pid)),
        _ => (false, None),
    }
}

/// Console JVM: on Windows `jre::java_executable_path` returns `javaw.exe`
/// (no console → no stdout). Servers stream stdout, so swap to `java.exe`.
/// Case-insensitive: a Java the user picked may be stored as `JAVAW.EXE`, and
/// left as is it would run the server with no stdout.
pub(crate) fn console_java_path(javaw: &Path) -> PathBuf {
    match javaw.file_name().and_then(|n| n.to_str()) {
        Some(n) if n.eq_ignore_ascii_case("javaw.exe") => javaw.with_file_name("java.exe"),
        _ => javaw.to_path_buf(),
    }
}

/// The Java a server starts on.
struct ServerJava {
    /// The console executable.
    exe: PathBuf,
    guard: crate::java::java4shell::Guard,
    notice: Option<crate::java::notice::JavaNotice>,
    /// Keeps Lucerna's runtime in place; held until the server has exited.
    in_use: Option<crate::jre::JreLease>,
}

/// The console Java a server starts on (spec 2026-10-11-custom-java §7.1):
/// its own choice, else Settings' row for its major, else Lucerna's runtime.
/// A chosen Java is normalised and probed and any refusal is the start's
/// error — never a switch to Lucerna's runtime. Lucerna's runtime is brought
/// up to date first; without the network an installed one starts as it is.
async fn server_java(
    file: &crate::servers_runtime::schema::ServerFile,
    json: &Path,
    app: &tauri::AppHandle,
) -> crate::error::Result<ServerJava> {
    use crate::java::{JavaChoice, JavaSource};
    let defaults =
        crate::java::defaults_for(file.java.as_ref(), || crate::java::settings_defaults(app))?;
    let own_custom = matches!(file.java, Some(JavaChoice::Custom { .. }));
    let mut component = file.java_component.clone();
    let mut major = file.java_major;
    if component.is_none() || (needs_major(file.java.as_ref(), &defaults) && major.is_none()) {
        match crate::servers_runtime::create::resolve_server_java_component(&file.mc_version).await
        {
            Ok(j) => {
                // A cache, written over a fresh read so a setting saved while
                // the lookup ran is kept; when the write fails the next start
                // looks it up again.
                if let Err(e) =
                    crate::servers_runtime::store::cache_java_runtime(json, &j.component, j.major)
                {
                    crate::diag!("servers: could not cache the Java component: {e}");
                }
                component = Some(j.component);
                major = Some(j.major);
            }
            // The server's own Java needs no lookup to start; only its
            // version check is lost, and the log says so.
            Err(e) if own_custom => crate::diag!(
                "servers: cannot learn the Java major ({e}); the chosen Java's architecture is still checked"
            ),
            Err(e) => return Err(e),
        }
    }
    match server_source(file.java.as_ref(), &defaults, major) {
        JavaSource::Managed => {
            let component = component.ok_or_else(|| {
                crate::error::Error::io("<server java>", "no Java component for this version")
            })?;
            let outcome = crate::jre::ensure_jre(&component, app, |_, _, _| {}).await?;
            let in_use = crate::jre::lease(&component);
            let java =
                crate::java::managed_java(crate::jre::java_executable_path(&component, app)?);
            let notice = match outcome {
                crate::jre::JreOutcome::Kept(kept) => {
                    crate::java::notice::for_kept(kept, &java.guard)
                }
                crate::jre::JreOutcome::Current | crate::jre::JreOutcome::Installed => None,
            };
            Ok(ServerJava {
                exe: console_java_path(&java.exe),
                guard: java.guard,
                notice,
                in_use: Some(in_use),
            })
        }
        JavaSource::Custom { path, origin } => {
            let refuse =
                |reason: crate::java::JavaUnusableReason| crate::error::Error::JavaUnusable {
                    path: path.to_string_lossy().into_owned(),
                    origin,
                    reason,
                };
            let exe = crate::java::path::normalize(&path.to_string_lossy()).map_err(refuse)?;
            let report = crate::java::check(app, &exe, major).await.map_err(refuse)?;
            crate::diag!(
                "servers: Java {} {} ({:?})",
                report.version,
                exe.display(),
                report.verdict
            );
            Ok(ServerJava {
                notice: crate::java::notice::for_custom(
                    &exe,
                    Some(&report.version),
                    &report.base64_guard,
                ),
                exe: console_java_path(&exe),
                guard: report.base64_guard,
                in_use: None,
            })
        }
    }
}

/// Whether a start needs the server's Java major: its own Java is checked
/// against it, and a Settings row is picked by it. Pure.
fn needs_major(
    choice: Option<&crate::java::JavaChoice>,
    defaults: &[crate::java::JavaDefault],
) -> bool {
    match choice {
        Some(crate::java::JavaChoice::Custom { .. }) => true,
        Some(crate::java::JavaChoice::Bundled) => false,
        None => !defaults.is_empty(),
    }
}

/// Which Java a server starts on (pure): its own Java, whatever the major
/// (unknown offline, then only its architecture is checked); else Settings'
/// row for a known major; else Lucerna's runtime.
fn server_source(
    choice: Option<&crate::java::JavaChoice>,
    defaults: &[crate::java::JavaDefault],
    major: Option<u32>,
) -> crate::java::JavaSource {
    use crate::java::{JavaChoice, JavaOrigin, JavaSource, Owner};
    match (choice, major) {
        (Some(JavaChoice::Custom { path }), _) => JavaSource::Custom {
            path: PathBuf::from(path),
            origin: JavaOrigin::Server,
        },
        (choice, Some(m)) => crate::java::resolve(choice, Owner::Server, defaults, m),
        // `needs_major` looks the major up whenever a row could apply, and a
        // failed lookup refuses the start, so no row is skipped here.
        (_, None) => JavaSource::Managed,
    }
}

/// MC version JSON `java_version.component`, else Mojang's legacy default.
pub(crate) fn java_component_or_legacy(component: Option<&str>) -> String {
    component
        .unwrap_or(crate::jre::DEFAULT_LEGACY_COMPONENT)
        .to_string()
}

/// Build the JVM argv to launch an assembled server, per loader. Paths are
/// relative to `runtime/` (the spawn cwd). Forge/NeoForge start the install
/// `installed_loader` resolves — the rule import detection uses too: 1.17+
/// through the installer-generated `@argfile` under libraries/, pre-1.17
/// Forge through `-jar <its server jar>`. Quilt starts from its launch jar
/// (`quilt::launch_jar`), never from a vanilla `server.jar`, which would run
/// Minecraft without Quilt.
///
/// The user's `extra_jvm_args` blob is tokenized with the SAME sanitizer the
/// client launch uses (`crate::launch::args::sanitize_jvm_args`: drops
/// control-char tokens, caps total length) and spliced AFTER `-Xmx` and BEFORE
/// `-jar` / `@user_jvm_args.txt`, so a flag like `-XX:+UseG1GC` reaches the JVM
/// exactly as it does for a client instance. An empty/whitespace blob adds
/// nothing.
pub(crate) fn build_launch_argv(
    loader: ServerCore,
    runtime: &Path,
    heap_mb: u32,
    extra_jvm_args: &str,
) -> Result<Vec<String>> {
    let xmx = format!("-Xmx{heap_mb}m");
    let extra = crate::launch::args::sanitize_jvm_args(extra_jvm_args);
    match loader {
        ServerCore::Vanilla | ServerCore::Fabric | ServerCore::Paper | ServerCore::Purpur => {
            let mut argv = vec![xmx];
            argv.extend(extra);
            argv.extend(["-jar".into(), "server.jar".into(), "nogui".into()]);
            Ok(argv)
        }
        ServerCore::Quilt => {
            let jar = crate::servers_runtime::quilt::launch_jar(runtime)?;
            let mut argv = vec![xmx];
            argv.extend(extra);
            argv.extend(["-jar".into(), jar.into(), "nogui".into()]);
            Ok(argv)
        }
        ServerCore::Forge | ServerCore::NeoForge => {
            use crate::servers_runtime::installed_loader::{
                self, ArgsOs, ForgeInstall, LaunchEntry,
            };
            let flavor =
                installed_loader::forge_flavor(loader).ok_or_else(|| Error::ServerSpawnFailed {
                    details: format!("{loader:?} is not a Forge-family core"),
                })?;
            let mut argv = vec![xmx];
            argv.extend(extra);
            match installed_loader::resolve_forge_family(runtime, flavor, ArgsOs::current()) {
                ForgeInstall::Found(LaunchEntry::ArgsFile { rel, .. }) => {
                    argv.extend([
                        "@user_jvm_args.txt".into(),
                        format!("@{rel}"),
                        "nogui".into(),
                    ]);
                }
                ForgeInstall::Found(LaunchEntry::RootJar { file }) => {
                    let missing = installed_loader::root_jar_missing(runtime, &file);
                    if !missing.is_empty() {
                        return Err(Error::ServerSpawnFailed {
                            details: format!(
                                "{file} needs files that are missing: {}",
                                missing.join(", ")
                            ),
                        });
                    }
                    argv.extend(["-jar".into(), file, "nogui".into()]);
                }
                ForgeInstall::Ambiguous { candidates } => {
                    return Err(Error::ServerLoaderAmbiguous {
                        loader: installed_loader::flavor_name(flavor).into(),
                        candidates,
                    });
                }
                ForgeInstall::Absent => {
                    return Err(Error::ServerSpawnFailed {
                        details: "no installer args file under libraries/ and no Forge server \
                                  jar in the server folder could be found or read"
                            .into(),
                    });
                }
            }
            Ok(argv)
        }
    }
}

/// Start an assembled server. Resolves the MC Java component, ensures the JRE,
/// builds per-loader argv, spawns with piped stdio, tees stdout+stderr to
/// `runtime/logs/server-latest.log` while emitting `ServerLogLine`, and
/// registers an exit watcher that emits `ServerExited` and clears state.
/// Returns the OS pid. Errors `ServerAlreadyRunning` if already up.
pub async fn start(app: &AppHandle, server_id: &str) -> Result<u32> {
    // Atomically claim the start slot (held until the running entry is inserted
    // below) so two concurrent starts can't both spawn a JVM into one world.
    let _claim = claim_start(server_id).ok_or_else(|| Error::ServerAlreadyRunning {
        id: server_id.to_string(),
    })?;

    // Dekker pairing with `datapacks::guard::UpdateGuard`: the update sets its
    // own flag BEFORE testing ours, and we test its flag AFTER claiming ours,
    // so no interleaving lets both sides through. Without this, a start that
    // began during a download would find `update_in_progress` false on the way
    // in and hand the JVM a world whose level.dat is mid-rewrite.
    if crate::servers_runtime::datapacks::guard::update_in_progress(server_id) {
        return Err(Error::ServerAlreadyRunning {
            id: server_id.to_string(),
        });
    }

    // The same pairing with `server_upload`, which claims its upload and only
    // then tests `is_running || is_starting`. `server_start` and
    // `server_restart` also test this before calling in — the cheap early
    // answer — but that test runs before the claim above, so on its own it
    // cannot see an upload that registers in between.
    if crate::servers_runtime::upload_control::upload_is_active(server_id) {
        return Err(Error::ServerUploadInProgress {
            id: server_id.to_string(),
        });
    }

    let base = crate::paths::app_dir(app).map_err(|e| Error::io("<app_dir>", e))?;
    let p = crate::paths::server_paths(&base, server_id);
    let file = crate::servers_runtime::store::read_server_json(&p.json)?;
    crate::servers_runtime::eula::require_accepted(file.eula_accepted)?;

    let java = server_java(&file, &p.json, app).await?;

    // First, so that the user's own arguments can still override it.
    let mut argv = java.guard.args();
    argv.extend(build_launch_argv(
        file.loader,
        &p.runtime,
        file.max_heap_mb,
        &file.extra_jvm_args,
    )?);

    std::fs::create_dir_all(&p.logs).map_err(|e| Error::io(p.logs.display().to_string(), e))?;
    // Preserve the previous session's log before truncating: rotate it to a
    // timestamped archive, then bound the archives with keep-N.
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let _ = crate::servers_runtime::serverlog::rotate_log(&p.logs, &stamp);
    // Honor the user's log-retention policy for server logs too (parity with
    // instance logs); default-on-error falls back to serverlog's safety floor.
    let retention = crate::paths::app_file(app)
        .ok()
        .and_then(|f| crate::instances::store::read_app_json(&f).ok())
        .map(|s| s.general.log_retention)
        .unwrap_or_default();
    crate::servers_runtime::serverlog::prune_logs(&p.logs, &retention);
    let log_path = p.logs.join("server-latest.log");
    let log_file = std::fs::File::create(&log_path)
        .map_err(|e| Error::io(log_path.display().to_string(), e))?;
    let log = Arc::new(Mutex::new(log_file));

    let mut child = crate::process::spawn_server(&java.exe, &argv, &p.runtime)?;
    let pid = child.id().ok_or_else(|| Error::ServerSpawnFailed {
        details: "spawned but no pid".into(),
    })?;
    let stdin = child.stdin.take().ok_or_else(|| Error::ServerSpawnFailed {
        details: "no stdin handle".into(),
    })?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    state().lock().expect("server state poisoned").insert(
        server_id.to_string(),
        RunningServer {
            pid,
            stdin: Arc::new(tokio::sync::Mutex::new(stdin)),
        },
    );
    // Persist the PID so server_list can reconcile after a launcher restart
    // (Bug A part 2) and the diagnoser can offer "stop the leftover process".
    let _ = crate::servers_runtime::pid::write_pid(&p.pid, pid);
    // A successful (re)start makes any prior exit code stale — clear it so a
    // running server can't show a leftover "Crashed" status (#18).
    crate::servers_runtime::exit_state::clear(&p.runtime);
    let _ = ServerSpawned {
        server_id: server_id.to_string(),
        pid,
    }
    .emit(app);

    if let Some(notice) = java.notice {
        let event = crate::commands::JavaNoticed {
            owner: crate::commands::JavaNoticeOwner::Server {
                id: server_id.to_string(),
            },
            notice,
        };
        if let Err(e) = event.emit(app) {
            crate::diag!("servers: could not announce the Java notice: {e}");
        }
    }

    if let Some(out) = stdout {
        spawn_pump(out, app.clone(), server_id.to_string(), log.clone());
    }
    if let Some(err) = stderr {
        spawn_pump(err, app.clone(), server_id.to_string(), log.clone());
    }

    let app_exit = app.clone();
    let id_exit = server_id.to_string();
    let pid_path = p.pid.clone();
    let runtime_path = p.runtime.clone();
    let watched_pid = pid;
    let java_in_use = java.in_use;
    tokio::spawn(async move {
        let code = child.wait().await.ok().and_then(|s| s.code()).unwrap_or(-1);
        drop(java_in_use);
        // Only clear/announce the exit if this map entry is still OUR process:
        // a force-kill in stop() may have already removed us, and a restart may
        // have inserted a new pid under the same id — never evict that (ABA).
        let was_current = {
            let mut map = state().lock().expect("server state poisoned");
            if map.get(&id_exit).map(|rs| rs.pid) == Some(watched_pid) {
                map.remove(&id_exit);
                true
            } else {
                false
            }
        };
        if was_current {
            crate::servers_runtime::pid::clear_pid(&pid_path);
            // Drop the console-line watcher channel — subscribers see Closed.
            drop_line_watcher(&id_exit);
            // Record the exit code so server_list can show "Crashed" vs "Stopped" (#18).
            crate::servers_runtime::exit_state::write(&runtime_path, code);
            let _ = ServerExited {
                server_id: id_exit,
                code,
            }
            .emit(&app_exit);
        }
    });

    Ok(pid)
}

/// Spawn a task that reads `r` line-by-line, appends each line to `log`, and
/// emits a `ServerLogLine`. Works for both ChildStdout and ChildStderr.
fn spawn_pump<R>(r: R, app: AppHandle, id: String, log: Arc<Mutex<std::fs::File>>)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let ended = pump_lines(r, |line| {
            if let Ok(mut f) = log.lock() {
                let _ = writeln!(f, "{line}");
            }
            // Forward to in-process watchers (`subscribe_lines`). Send without
            // receivers is a cheap no-op error; the per-line lock is uncontended.
            if let Some(tx) = line_watchers()
                .lock()
                .expect("line watchers poisoned")
                .get(&id)
            {
                let _ = tx.send(line.clone());
            }
            let _ = ServerLogLine {
                server_id: id.clone(),
                line,
            }
            .emit(&app);
        })
        .await;
        // The end of the stream is the process closing it; anything else means
        // the console, the log file and every line watcher go quiet from here.
        if let Err(e) = ended {
            crate::diag!("servers: stopped reading the console of {id}: {e}");
        }
    });
}

/// Read `r` until it ends, handing each line to `on_line` as text. A line ends
/// at `\n`, and a `\r` before it is dropped too (as `Lines` does). Each line is
/// decoded on its own ([`crate::platform::encoding::decode_console_line`]): a
/// JVM's own messages come in the system code page while log4j writes UTF-8,
/// and a line that is not UTF-8 must not end the reading — `Lines::next_line`
/// answers `InvalidData` there, which once stopped the console for the rest of
/// the session. Returns at the end of the stream, or with the read error that
/// ended it.
async fn pump_lines<R, F>(r: R, mut on_line: F) -> std::io::Result<()>
where
    R: tokio::io::AsyncRead + Unpin,
    F: FnMut(String),
{
    let mut reader = BufReader::new(r);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if reader.read_until(b'\n', &mut buf).await? == 0 {
            return Ok(());
        }
        if buf.last() == Some(&b'\n') {
            buf.pop();
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
        }
        on_line(crate::platform::encoding::decode_console_line(&buf));
    }
}

/// Write `line` + newline to the running server's stdin (a console command,
/// e.g. `say hi`, `op Steve`, `stop`). The stdin handle is cloned out from
/// under the (std) map lock, the lock is released, THEN the async write
/// happens under the per-server tokio Mutex — never awaiting while holding
/// the map lock.
pub async fn send_command(server_id: &str, line: &str) -> Result<()> {
    let stdin = {
        let guard = state().lock().expect("server state poisoned");
        let rs = guard
            .get(server_id)
            .ok_or_else(|| Error::ServerNotRunning {
                id: server_id.to_string(),
            })?;
        rs.stdin.clone()
    };
    let payload = format!("{}\n", line.trim_end());
    let mut s = stdin.lock().await;
    s.write_all(payload.as_bytes())
        .await
        .map_err(|e| Error::ServerSpawnFailed {
            details: format!("stdin write: {e}"),
        })?;
    s.flush().await.map_err(|e| Error::ServerSpawnFailed {
        details: format!("stdin flush: {e}"),
    })?;
    Ok(())
}

/// Graceful-stop window before the force-kill fallback: 60s (300 × 200ms). A
/// large modded world can take far longer than the old 10s to flush its chunks
/// on shutdown, and force-killing mid-save can corrupt region files.
const GRACEFUL_STOP_POLLS: usize = 300;
const GRACEFUL_STOP_INTERVAL_MS: u64 = 200;

/// Graceful stop: send `stop` to the console, wait up to `GRACEFUL_STOP_POLLS *
/// GRACEFUL_STOP_INTERVAL_MS` for the exit watcher to clear state, then
/// force-kill the process tree as a fallback. When the server is not tracked
/// in-memory it may be a process adopted from before a launcher restart — there
/// is no stdin to talk to it, so fall back to force-killing its persisted PID
/// (alive-and-ours), which also frees the world lock the leftover JVM holds.
pub async fn stop(app: &AppHandle, server_id: &str) -> Result<()> {
    if !is_running(server_id) {
        return stop_persisted(app, server_id);
    }
    let _ = send_command(server_id, "stop").await;
    for _ in 0..GRACEFUL_STOP_POLLS {
        if !is_running(server_id) {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(GRACEFUL_STOP_INTERVAL_MS)).await;
    }
    // Timed out: force-kill as a fallback. The graceful `stop` didn't take (a
    // still-loading or hung server never processed it), so escalate exactly like
    // the explicit `kill()` — same bookkeeping, same -1 stop sentinel.
    force_kill_tracked(app, server_id);
    Ok(())
}

/// Force-stop NOW, skipping the graceful `stop` handshake: terminate the process
/// immediately instead of waiting out `GRACEFUL_STOP_POLLS`. Mirrors `stop()`'s
/// dispatch — a tracked server goes through [`force_kill_tracked`]; an untracked
/// (adopted) one through [`stop_persisted`]. Records the `-1` stop sentinel, so a
/// force-stopped server reads as "Stopped", not "Crashed". Safe to call while a
/// graceful `stop()` is mid-wait: it removes the map entry, so that loop's next
/// poll sees the server gone and returns `Ok` (no double force-kill).
pub fn kill(app: &AppHandle, server_id: &str) -> Result<()> {
    if !is_running(server_id) {
        return stop_persisted(app, server_id);
    }
    force_kill_tracked(app, server_id);
    Ok(())
}

/// Force-kill a tracked-and-running server's process tree and perform the exit
/// bookkeeping the pid-matched exit watcher would otherwise do (it no-ops once
/// the map entry is gone): clear the in-memory entry + persisted PID, record the
/// force-kill sentinel exit (`-1`), and emit `ServerExited`. Shared by `stop()`'s
/// graceful-timeout fallback and `kill()`. No-op if the server isn't tracked.
fn force_kill_tracked(app: &AppHandle, server_id: &str) {
    let Some(pid) = running_pid(server_id) else {
        return;
    };
    crate::platform::kill_process_tree(pid);
    state()
        .lock()
        .expect("server state poisoned")
        .remove(server_id);
    // The exit watcher no-ops once the map entry is gone (was_current=false),
    // so its watcher cleanup must happen here too — a subscriber mid-await
    // (backup waiting for the save confirmation) must see Closed, not hang.
    drop_line_watcher(server_id);
    if let Ok(base) = crate::paths::app_dir(app) {
        let p = crate::paths::server_paths(&base, server_id);
        crate::servers_runtime::pid::clear_pid(&p.pid);
        crate::servers_runtime::exit_state::write(&p.runtime, -1);
    }
    let _ = ServerExited {
        server_id: server_id.to_string(),
        code: -1,
    }
    .emit(app);
}

/// Stop a server that is NOT tracked in this session's map by force-killing its
/// persisted PID when it is still alive and still ours, then clearing the PID
/// file. Returns `ServerNotRunning` when there is no live owned process (a stale
/// PID file is cleared as a side effect).
fn stop_persisted(app: &AppHandle, server_id: &str) -> Result<()> {
    let base = crate::paths::app_dir(app).map_err(|e| Error::io("<app_dir>", e))?;
    let p = crate::paths::server_paths(&base, server_id);
    if kill_owned_pid(&p.pid) {
        Ok(())
    } else {
        Err(Error::ServerNotRunning {
            id: server_id.to_string(),
        })
    }
}

/// Read `server-port` from `runtime/server.properties` if present/parseable.
pub fn read_port(runtime: &Path) -> Option<u16> {
    let raw = std::fs::read_to_string(runtime.join("server.properties")).ok()?;
    crate::servers_runtime::properties::ServerProperties::parse(&raw)
        .get("server-port")
        .and_then(|v| v.parse().ok())
}

/// Where the server binds, from `server-ip` in `runtime/server.properties`
/// (read as [`preflight::bind_addr_from`] does). No file yet means the server
/// has not generated it; it will write an empty `server-ip`, which binds every
/// interface. A file that exists but cannot be read leaves the address unknown.
///
/// [`preflight::bind_addr_from`]: crate::servers_runtime::preflight::bind_addr_from
pub fn read_bind_addr(runtime: &Path) -> crate::servers_runtime::preflight::BindAddr {
    use crate::servers_runtime::preflight::{bind_addr_from, BindAddr};
    match std::fs::read_to_string(runtime.join("server.properties")) {
        Ok(raw) => bind_addr_from(
            crate::servers_runtime::properties::ServerProperties::parse(&raw).get("server-ip"),
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BindAddr::AllInterfaces,
        Err(_unreadable) => BindAddr::Unknown,
    }
}

/// Restart = graceful stop (if running) then start.
pub async fn restart(app: &AppHandle, server_id: &str) -> Result<u32> {
    if is_running(server_id) {
        stop(app, server_id).await?;
    }
    start(app, server_id).await
}

/// True iff `name` is a single safe path component (no separators, no `..`,
/// no drive/root prefix) to join under `mods/`/`plugins/`. Delegates to the
/// shared [`crate::pathsafe::is_safe_filename`] gate (which documents the
/// cross-OS `\`/`:` screening rationale) so the client and server screens
/// can't drift.
pub(crate) fn is_safe_mod_name(name: &str) -> bool {
    crate::pathsafe::is_safe_filename(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn reconcile_prefers_in_memory_then_adopts_live_recorded() {
        // In-memory entry (this session owns it) always wins.
        assert_eq!(
            reconcile_running(Some(10), Some(99), false),
            (true, Some(10))
        );
        // No in-memory entry: adopt a recorded PID only if alive AND ours.
        assert_eq!(reconcile_running(None, Some(99), true), (true, Some(99)));
        assert_eq!(reconcile_running(None, Some(99), false), (false, None));
        assert_eq!(reconcile_running(None, None, false), (false, None));
    }

    #[test]
    fn claim_start_is_exclusive_and_releases_on_drop() {
        let id = "srv-claim-unit-test";
        let c = claim_start(id).expect("first claim succeeds");
        assert!(
            claim_start(id).is_none(),
            "a second concurrent claim must be rejected"
        );
        drop(c);
        let c2 = claim_start(id).expect("claim succeeds again after release");
        drop(c2);
    }

    #[test]
    fn kill_persisted_orphans_clears_dead_and_stale_pid_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("servers");
        // u32::MAX is treated as not-alive by process_alive, so this exercises
        // the stale-file cleanup path deterministically (no real process).
        let pid_file = root.join("srv-x/runtime/server.pid");
        crate::servers_runtime::pid::write_pid(&pid_file, u32::MAX).unwrap();
        assert!(pid_file.exists());
        kill_persisted_orphans(&root);
        assert!(
            !pid_file.exists(),
            "a dead/stale pid file should be cleared"
        );
        // A missing servers root is a no-op (must not panic).
        kill_persisted_orphans(&dir.path().join("does-not-exist"));
    }

    #[tokio::test]
    async fn pump_lines_keeps_reading_after_a_line_that_is_not_utf8() {
        // A JVM's own message in CP1251 (`Не удается`) between log4j's UTF-8
        // lines, CRLF and LF endings, an empty line, and a last line with no
        // newline. `Lines::next_line` stopped at the second line for good.
        let stream: &[u8] = b"first\r\n\xcd\xe5 \xf3\xe4\xe0\xe5\xf2\xf1\xff\n\nthird\nlast";
        let mut got = Vec::new();
        pump_lines(stream, |line| got.push(line)).await.unwrap();
        assert_eq!(got.len(), 5, "{got:?}");
        assert_eq!(got[0], "first");
        assert!(
            !got[1].is_empty() && !got[1].contains(['\r', '\n']),
            "{got:?}"
        );
        assert_eq!(got[2], "");
        assert_eq!(got[3], "third");
        assert_eq!(got[4], "last");
    }

    #[tokio::test]
    async fn pump_lines_ends_quietly_on_an_empty_stream() {
        let mut got = Vec::new();
        pump_lines(&b""[..], |line| got.push(line)).await.unwrap();
        assert!(got.is_empty());
    }

    #[tokio::test]
    async fn send_command_errors_when_not_running() {
        let r = send_command("nope-xyz", "say hi").await;
        assert!(
            matches!(r, Err(Error::ServerNotRunning { .. })),
            "got: {r:?}"
        );
    }

    #[test]
    fn is_running_false_for_unknown() {
        assert!(!is_running("nope-xyz"));
        assert_eq!(running_pid("nope-xyz"), None);
    }

    #[test]
    fn launch_argv_vanilla_uses_jar_nogui() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("server.jar"), b"x").unwrap();
        let argv = build_launch_argv(ServerCore::Vanilla, dir.path(), 2048, "").unwrap();
        assert_eq!(argv, vec!["-Xmx2048m", "-jar", "server.jar", "nogui"]);
    }

    #[test]
    fn paper_and_purpur_launch_like_vanilla() {
        for core in [ServerCore::Paper, ServerCore::Purpur] {
            let argv = build_launch_argv(core, std::path::Path::new("."), 2048, "").unwrap();
            assert_eq!(argv, vec!["-Xmx2048m", "-jar", "server.jar", "nogui"]);
        }
    }

    #[test]
    fn launch_argv_vanilla_splices_extra_jvm_args_after_xmx_before_jar() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("server.jar"), b"x").unwrap();
        let argv = build_launch_argv(
            ServerCore::Vanilla,
            dir.path(),
            2048,
            "-XX:+UseG1GC -Xss512k",
        )
        .unwrap();
        assert_eq!(
            argv,
            vec![
                "-Xmx2048m",
                "-XX:+UseG1GC",
                "-Xss512k",
                "-jar",
                "server.jar",
                "nogui"
            ]
        );
    }

    #[test]
    fn launch_argv_forge_splices_extra_jvm_args_after_xmx_before_argfile() {
        let dir = tempfile::tempdir().unwrap();
        let af = dir.path().join("libraries/net/neoforged/neoforge/20.4.237");
        std::fs::create_dir_all(&af).unwrap();
        std::fs::write(af.join("win_args.txt"), b"@stuff\n").unwrap();
        std::fs::write(af.join("unix_args.txt"), b"@stuff\n").unwrap();
        let argv =
            build_launch_argv(ServerCore::NeoForge, dir.path(), 3072, "-XX:+UseG1GC").unwrap();
        assert_eq!(argv.first().map(String::as_str), Some("-Xmx3072m"));
        // The extra flag comes right after -Xmx and before the argfile refs.
        assert_eq!(argv.get(1).map(String::as_str), Some("-XX:+UseG1GC"));
        assert_eq!(argv.get(2).map(String::as_str), Some("@user_jvm_args.txt"));
    }
    #[test]
    fn launch_argv_forge_uses_args_files() {
        let dir = tempfile::tempdir().unwrap();
        let af = dir.path().join("libraries/net/neoforged/neoforge/20.4.237");
        std::fs::create_dir_all(&af).unwrap();
        std::fs::write(dir.path().join("user_jvm_args.txt"), b"# jvm\n").unwrap();
        std::fs::write(af.join("win_args.txt"), b"@stuff\n").unwrap();
        std::fs::write(af.join("unix_args.txt"), b"@stuff\n").unwrap();
        let argv = build_launch_argv(ServerCore::NeoForge, dir.path(), 3072, "").unwrap();
        assert_eq!(argv.first().map(String::as_str), Some("-Xmx3072m"));
        assert!(
            argv.iter().any(|a| a == "@user_jvm_args.txt"),
            "argv={argv:?}"
        );
        assert!(
            argv.iter()
                .any(|a| a.contains("args.txt") && a.starts_with('@') && a != "@user_jvm_args.txt"),
            "argv={argv:?}"
        );
        assert_eq!(argv.last().map(String::as_str), Some("nogui"));
    }
    /// A pre-1.17 Forge server as the 1.12.2 installer writes it.
    fn legacy_forge_1_12_2(root: &Path) {
        use crate::servers_runtime::installed_loader::test_jars::{jar, manifest};
        let mf = manifest(&[
            (
                "Main-Class",
                "net.minecraftforge.fml.relauncher.ServerLaunchWrapper",
            ),
            (
                "Class-Path",
                "libraries/net/minecraft/launchwrapper/1.12/launchwrapper-1.12.jar minecraft_server.1.12.2.jar",
            ),
        ]);
        jar(
            &root.join("forge-1.12.2-14.23.5.2860.jar"),
            &[("META-INF/MANIFEST.MF", mf.as_str())],
        );
        for f in [
            "minecraft_server.1.12.2.jar",
            "libraries/net/minecraft/launchwrapper/1.12/launchwrapper-1.12.jar",
        ] {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        }
    }

    #[test]
    fn launch_argv_legacy_forge_runs_its_root_jar() {
        let dir = tempfile::tempdir().unwrap();
        legacy_forge_1_12_2(dir.path());
        let argv = build_launch_argv(ServerCore::Forge, dir.path(), 1024, "-XX:+UseG1GC").unwrap();
        assert_eq!(
            argv,
            vec![
                "-Xmx1024m",
                "-XX:+UseG1GC",
                "-jar",
                "forge-1.12.2-14.23.5.2860.jar",
                "nogui"
            ]
        );
    }

    #[test]
    fn launch_argv_legacy_forge_names_the_files_it_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        legacy_forge_1_12_2(dir.path());
        std::fs::remove_file(dir.path().join("minecraft_server.1.12.2.jar")).unwrap();
        match build_launch_argv(ServerCore::Forge, dir.path(), 1024, "") {
            Err(crate::error::Error::ServerSpawnFailed { details }) => {
                assert!(details.contains("minecraft_server.1.12.2.jar"), "{details}");
            }
            other => panic!("expected ServerSpawnFailed, got {other:?}"),
        }
    }

    #[test]
    fn launch_argv_forge_refuses_several_installs_nothing_names() {
        let dir = tempfile::tempdir().unwrap();
        for v in ["1.20.1-47.2.0", "1.20.1-47.3.0"] {
            let af = dir
                .path()
                .join("libraries/net/minecraftforge/forge")
                .join(v);
            std::fs::create_dir_all(&af).unwrap();
            std::fs::write(af.join("win_args.txt"), b"@stuff\n").unwrap();
            std::fs::write(af.join("unix_args.txt"), b"@stuff\n").unwrap();
        }
        match build_launch_argv(ServerCore::Forge, dir.path(), 1024, "") {
            Err(crate::error::Error::ServerLoaderAmbiguous { loader, candidates }) => {
                assert_eq!(loader, "Forge");
                assert_eq!(candidates.len(), 2, "{candidates:?}");
            }
            other => panic!("expected ServerLoaderAmbiguous, got {other:?}"),
        }
    }

    #[test]
    fn quilt_launches_its_launch_jar() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("quilt-server-launch.jar"), b"x").unwrap();
        // In Quilt's layout server.jar is the vanilla game jar, never the entry point.
        std::fs::write(dir.path().join("server.jar"), b"x").unwrap();
        let argv = build_launch_argv(ServerCore::Quilt, dir.path(), 2048, "").unwrap();
        assert_eq!(
            argv,
            vec!["-Xmx2048m", "-jar", "quilt-server-launch.jar", "nogui"]
        );
    }

    #[test]
    fn quilt_without_a_launcher_refuses_to_start() {
        let dir = tempfile::tempdir().unwrap();
        let r = build_launch_argv(ServerCore::Quilt, dir.path(), 2048, "");
        assert!(matches!(
            r,
            Err(crate::error::Error::ServerSpawnFailed { .. })
        ));
    }

    #[test]
    fn launch_argv_forge_errors_without_args_file() {
        let dir = tempfile::tempdir().unwrap();
        let r = build_launch_argv(ServerCore::Forge, dir.path(), 1024, "");
        assert!(matches!(
            r,
            Err(crate::error::Error::ServerSpawnFailed { .. })
        ));
    }

    #[test]
    fn console_java_swaps_javaw_to_java_on_windows() {
        assert_eq!(
            console_java_path(Path::new("/x/bin/javaw.exe")),
            Path::new("/x/bin/java.exe")
        );
        assert_eq!(
            console_java_path(Path::new("/x/bin/java")),
            Path::new("/x/bin/java")
        );
    }

    fn row(major: u32, path: &str) -> crate::java::JavaDefault {
        crate::java::JavaDefault {
            major,
            path: path.into(),
        }
    }

    #[test]
    fn a_servers_own_java_wins_without_knowing_the_major() {
        use crate::java::{JavaChoice, JavaOrigin, JavaSource};
        let own = JavaChoice::Custom {
            path: "/j17/bin/java".into(),
        };
        assert_eq!(
            server_source(Some(&own), &[row(17, "/other/bin/java")], None),
            JavaSource::Custom {
                path: PathBuf::from("/j17/bin/java"),
                origin: JavaOrigin::Server,
            }
        );
        assert!(needs_major(Some(&own), &[]));
    }

    #[test]
    fn a_server_with_no_choice_follows_the_settings_row_for_its_major() {
        use crate::java::{JavaOrigin, JavaSource};
        let rows = [row(8, "/j8/bin/java"), row(21, "/j21/bin/java")];
        assert!(needs_major(None, &rows));
        assert_eq!(
            server_source(None, &rows, Some(21)),
            JavaSource::Custom {
                path: PathBuf::from("/j21/bin/java"),
                origin: JavaOrigin::Default { major: 21 },
            }
        );
        assert_eq!(server_source(None, &rows, Some(17)), JavaSource::Managed);
    }

    #[test]
    fn a_server_pinned_to_lucernas_java_ignores_settings() {
        use crate::java::{JavaChoice, JavaSource};
        let rows = [row(21, "/j21/bin/java")];
        assert!(!needs_major(Some(&JavaChoice::Bundled), &rows));
        assert_eq!(
            server_source(Some(&JavaChoice::Bundled), &rows, Some(21)),
            JavaSource::Managed
        );
        assert!(!needs_major(None, &[]));
    }

    #[test]
    fn console_java_swap_ignores_the_case_a_picked_path_was_stored_in() {
        assert_eq!(
            console_java_path(Path::new("/x/bin/JAVAW.EXE")),
            Path::new("/x/bin/java.exe")
        );
    }

    #[test]
    fn java_component_defaults_to_legacy_when_absent() {
        assert_eq!(java_component_or_legacy(None), "jre-legacy");
        assert_eq!(
            java_component_or_legacy(Some("java-runtime-delta")),
            "java-runtime-delta"
        );
    }

    #[test]
    fn is_safe_mod_name_rejects_traversal() {
        assert!(is_safe_mod_name("cool-mod.jar"));
        assert!(is_safe_mod_name("a.jar.disabled"));
        assert!(!is_safe_mod_name("../evil.jar"));
        assert!(!is_safe_mod_name("a/b.jar"));
        assert!(!is_safe_mod_name("a\\b.jar"));
        assert!(!is_safe_mod_name(".."));
        assert!(!is_safe_mod_name(""));
        // Windows drive-relative names: Path::join would discard the base dir
        assert!(!is_safe_mod_name("C:evil.jar"));
        assert!(!is_safe_mod_name("D:payload.jar"));
        assert!(!is_safe_mod_name("/abs.jar"));
    }

    #[test]
    fn read_port_parses_server_properties() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("server.properties"), "server-port=25570\n").unwrap();
        assert_eq!(read_port(dir.path()), Some(25570));
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(read_port(empty.path()), None);
    }

    #[test]
    fn read_bind_addr_reads_server_ip() {
        use crate::servers_runtime::preflight::BindAddr;
        let dir = tempfile::tempdir().unwrap();
        let props = dir.path().join("server.properties");
        std::fs::write(&props, "server-ip=\nserver-port=25565\n").unwrap();
        assert_eq!(read_bind_addr(dir.path()), BindAddr::AllInterfaces);
        std::fs::write(&props, "server-ip=127.0.0.1\n").unwrap();
        assert_eq!(
            read_bind_addr(dir.path()),
            BindAddr::Ip(std::net::Ipv4Addr::LOCALHOST.into())
        );
        // Not generated yet: the server will write an empty server-ip.
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(read_bind_addr(empty.path()), BindAddr::AllInterfaces);
        // Exists but unreadable as text (a directory here): unknown, not "all".
        let unreadable = tempfile::tempdir().unwrap();
        std::fs::create_dir(unreadable.path().join("server.properties")).unwrap();
        assert_eq!(read_bind_addr(unreadable.path()), BindAddr::Unknown);
    }
}
