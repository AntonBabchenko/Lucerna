//! OS-divergent primitives, isolated behind one module so a later macOS
//! spec slots in by adding `cfg` arms here rather than across the codebase.
//!
//! Boundary: subprocess spawning stays in `process::` (the documented
//! chokepoint — Windows `taskkill` is a subprocess and lives there). This
//! module owns the NON-subprocess OS calls (chmod, POSIX signals, Win32
//! window detection, recycle-bin moves) plus the dispatch entry points the
//! launcher calls. Enforced by `tests/structural_platform_chokepoint.rs`
//! (and, for the recycle bin, `tests/structural_no_raw_spawn.rs`).

#[cfg(target_os = "linux")]
pub(crate) mod appimage;
pub mod encoding;
pub mod gpu;
pub mod java_registry;
pub mod opener;
pub mod os_version;
pub mod protocol;
pub mod recycle_bin;
#[cfg(target_os = "linux")]
pub(crate) mod webview_env;
#[cfg(windows)]
pub mod win_access;

pub use encoding::path_launchable;

use std::path::{Path, PathBuf};

/// Standard on-disk locations where third-party launchers keep their
/// per-instance folders. Best-effort: returned paths may not exist; the
/// manual folder picker is the fallback when a path is wrong.
///
/// Exactly one cfg arm compiles per target, each the function's tail
/// expression — same shape as `install_kind`, so no platform gets a
/// spurious `unreachable_code`/`unused allow` warning.
pub fn default_launcher_roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let mut roots = Vec::new();
        if let Ok(appdata) = std::env::var("APPDATA") {
            let base = PathBuf::from(&appdata);
            roots.push(base.join("PrismLauncher").join("instances"));
            roots.push(base.join("MultiMC").join("instances"));
            roots.push(base.join("PolyMC").join("instances"));
            roots.push(base.join("ATLauncher").join("instances"));
            // Modern Modrinth App location; the legacy theseus path is kept
            // as a fallback for installs that never migrated.
            roots.push(base.join("ModrinthApp").join("profiles"));
            roots.push(base.join("com.modrinth.theseus").join("profiles"));
            // XMCL fallback data root (used by XMCL only when its `root`
            // pointer file is unreadable); the primary data root is resolved
            // dynamically by the XMCL reader from `%APPDATA%\xmcl\root`.
            roots.push(base.join("xmcl").join("instances"));
            roots.push(base.join(".minecraft"));
        }
        if let Ok(home) = std::env::var("USERPROFILE") {
            let home = PathBuf::from(&home);
            roots.push(home.join("curseforge").join("minecraft").join("Instances"));
            // XMCL's setup-wizard default data root.
            roots.push(home.join(".minecraftx").join("instances"));
        }
        roots
    }
    #[cfg(target_os = "linux")]
    {
        let mut roots = Vec::new();
        if let Ok(home) = std::env::var("HOME") {
            let base = PathBuf::from(&home);
            roots.push(base.join(".local/share/PrismLauncher/instances"));
            roots.push(base.join(".local/share/multimc/instances"));
            roots.push(base.join(".local/share/PolyMC/instances"));
            roots.push(
                base.join(".var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher/instances"),
            );
            // XMCL: wizard-default data root + config-dir fallback root.
            roots.push(base.join(".minecraftx/instances"));
            roots.push(base.join(".config/xmcl/instances"));
            roots.push(base.join(".minecraft"));
        }
        roots
    }
    #[cfg(target_os = "macos")]
    {
        let mut roots = Vec::new();
        if let Ok(home) = std::env::var("HOME") {
            let base = PathBuf::from(&home);
            roots.push(base.join("Library/Application Support/PrismLauncher/instances"));
            roots.push(base.join("Library/Application Support/MultiMC/instances"));
            // XMCL: wizard-default data root + config-dir fallback root.
            roots.push(base.join(".minecraftx/instances"));
            roots.push(base.join("Library/Application Support/xmcl/instances"));
            roots.push(base.join("Library/Application Support/minecraft"));
        }
        roots
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        Vec::new()
    }
}

/// Per-OS candidates for XMCL's launcher-config dir — the one holding its
/// `root` pointer file (plain-text absolute path of the game data root),
/// `instances.json` and `resources.sqlite`. Best-effort: paths may not
/// exist; the XMCL import reader probes for the `root` file itself.
pub fn xmcl_config_dirs() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var("APPDATA")
            .map(|a| vec![PathBuf::from(a).join("xmcl")])
            .unwrap_or_default()
    }
    #[cfg(target_os = "linux")]
    {
        let mut out = Vec::new();
        if let Ok(cfg) = std::env::var("XDG_CONFIG_HOME") {
            out.push(PathBuf::from(cfg).join("xmcl"));
        }
        if let Ok(home) = std::env::var("HOME") {
            let base = PathBuf::from(&home);
            out.push(base.join(".config/xmcl"));
            out.push(base.join(".var/app/app.xmcl.voxelum/config/xmcl"));
        }
        out
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var("HOME")
            .map(|h| vec![PathBuf::from(h).join("Library/Application Support/xmcl")])
            .unwrap_or_default()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        Vec::new()
    }
}

/// How this particular run can replace itself with a newer build. Decided at
/// runtime, not just by compile target: a Linux build self-updates in-app only
/// when launched as an AppImage (one user-owned file we can swap in place); a
/// `.deb`/`.rpm` install lives in root-owned system paths managed by the
/// package manager, so it stays notify-only. macOS is notify-only for now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallKind {
    /// Windows: download the NSIS installer, run it, exit so it can replace
    /// the locked launcher binary.
    WindowsInstaller,
    /// Linux AppImage: download the new `.AppImage`, replace this file in
    /// place, relaunch. `path` is the running AppImage (`$APPIMAGE`).
    LinuxAppImage { path: PathBuf },
    /// No in-app install (`.deb`/`.rpm`, macOS, or a non-AppImage run). The
    /// UI links to the release page instead.
    NotifyOnly,
}

/// Determine this run's install mechanism. Pure aside from reading the AppImage
/// runtime's variables + a `stat` on Linux. Exactly one cfg arm compiles per target, each
/// the function's tail expression — no unreachable tail, so no platform gets a
/// spurious `unreachable_code`/`unused allow` warning.
pub fn install_kind() -> InstallKind {
    #[cfg(target_os = "windows")]
    {
        InstallKind::WindowsInstaller
    }
    #[cfg(target_os = "linux")]
    {
        match appimage::running_file() {
            Some(path) => InstallKind::LinuxAppImage { path },
            None => InstallKind::NotifyOnly,
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        InstallKind::NotifyOnly
    }
}

/// True iff this run can perform an in-app self-update (download + verify +
/// apply). Windows always; Linux only as an AppImage; otherwise notify-only.
pub fn supports_in_app_install() -> bool {
    !matches!(install_kind(), InstallKind::NotifyOnly)
}

/// The file to start when something outside has to start Lucerna again (a
/// desktop shortcut). Inside an AppImage that is the AppImage itself: our own
/// executable lies in a mount that is gone once we close.
pub fn launcher_program() -> std::io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(file) = appimage::running_file() {
        return Ok(file);
    }
    std::env::current_exe()
}

/// Start the launcher again and end this run, like Tauri's `restart`, which it
/// is outside Linux. Call it off the main thread, as Tauri asks too.
///
/// On Linux Tauri would hand the new run this run's environment: the new one
/// would take the NVIDIA switch we set (`webview_env`) for the user's own and
/// pass it on to the game, and an AppImage would keep the old mount in its
/// library path. Tauri also believes an `APPIMAGE` of another program.
pub fn restart(app: &tauri::AppHandle) -> ! {
    #[cfg(target_os = "linux")]
    {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        let started = launcher_program().and_then(|program| {
            // The path of a file a package update has replaced ends in
            // " (deleted)"; Tauri remembers the original one.
            if !program.is_file() {
                return Err(std::io::Error::other(format!("{program:?} is gone")));
            }
            crate::process::spawn_relaunch(&program, &args)
        });
        match started {
            Ok(()) => {
                app.exit(0);
                loop {
                    std::thread::sleep(std::time::Duration::MAX);
                }
            }
            Err(e) => crate::diag!("restart: {e}; restarting with the same environment"),
        }
    }
    app.restart()
}

/// Mark `path` executable. No-op on Windows (the `.exe`/`.dll` extensions
/// decide there); on Unix sets mode `0o755`. Propagates the IO error if the
/// metadata read or chmod fails — the caller turns it into a launch error.
#[cfg(unix)]
pub fn set_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path)?.permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms)
}

#[cfg(not(unix))]
pub fn set_executable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Let the owner write `path` when it is marked read-only; the other
/// permissions stay. Never for a file with a second name (a hardlink): the
/// mark belongs to the file, not to the name.
pub fn clear_read_only(path: &Path) -> std::io::Result<()> {
    let mut perms = std::fs::metadata(path)?.permissions();
    if !perms.readonly() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(perms.mode() | 0o200);
    }
    #[cfg(not(unix))]
    perms.set_readonly(false);
    std::fs::set_permissions(path, perms)
}

/// Test-only: set a Unix permission mode. Here because `PermissionsExt` is
/// confined to `platform::` (`structural_platform_chokepoint`).
#[cfg(all(test, unix))]
pub(crate) fn set_mode_for_test(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

/// Create ONE directory, exclusively (fails if `path` already exists; the
/// parent must exist), readable by its owner only. On Unix that is mode
/// `0o700` at creation — no window in which it is world-readable. On Windows
/// the per-user profile's ACLs already restrict it, so a plain exclusive
/// `create_dir` is the same guarantee.
#[cfg(unix)]
pub fn create_private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(not(unix))]
pub fn create_private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir(path)
}

/// Create a symlink at `link` pointing to `target` (a path relative to the
/// link's directory, as written in Mojang JRE manifests). Idempotent:
/// removes any existing entry first so re-install over an installed JRE
/// works. Unix-only — Windows JRE manifests never carry `link` entries, so
/// off Unix this returns `Unsupported` to fail loudly if one ever appears.
#[cfg(unix)]
pub fn symlink(target: &str, link: &Path) -> std::io::Result<()> {
    // Remove a stale entry so re-install is idempotent. Only "not found" is
    // benign — surface anything else (e.g. a directory in the way) so the
    // failure is diagnosable rather than masked by a later EEXIST.
    if let Err(e) = std::fs::remove_file(link) {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(e);
        }
    }
    std::os::unix::fs::symlink(target, link)
}

#[cfg(not(unix))]
pub fn symlink(_target: &str, _link: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "symlink entries in a JRE manifest are not supported on this platform",
    ))
}

/// Convert an OS pid (`u32`) to a positive POSIX `pid_t`, or `None` if it
/// does not fit. This is the footgun guard: a zero or too-large pid would
/// otherwise wrap to `<= 0`, and POSIX `kill` treats those as group/broadcast
/// targets (`kill -1` = every process the caller can kill).
#[cfg(unix)]
fn positive_pid(pid: u32) -> Option<i32> {
    let p = i32::try_from(pid).ok()?;
    (p > 0).then_some(p)
}

/// The POSIX `kill` target for terminating Minecraft's process group. MC is
/// spawned with `process_group(0)`, so its pgid equals its pid; signalling
/// `-pid` reaps the JVM and any helper children it spawned. Returns `None`
/// for pids that don't fit a positive pid_t, and crucially excludes pid 1 —
/// `kill(-1, …)` is the POSIX "every process the caller can kill" broadcast,
/// never a real MC group.
#[cfg(unix)]
fn killpg_target(pid: u32) -> Option<i32> {
    positive_pid(pid).filter(|&p| p > 1).map(|p| -p)
}

/// Terminate the Minecraft process and its helper children. Best-effort —
/// failures are ignored because the launch exit-watcher fires `ProcessExited`
/// regardless of how the process died.
///
/// Windows kills the whole tree via the `process::` taskkill chokepoint (the
/// MC launcher spawns helper processes there). Unix signals Minecraft's
/// process group with `SIGTERM` — MC is spawned with `process_group(0)` so
/// its pgid equals its pid, and `-pgid` reaps the JVM together with any
/// helper children it spawned; the pgid is validated so a wrapped value can
/// never broadcast.
pub fn kill_process_tree(pid: u32) {
    #[cfg(target_os = "windows")]
    {
        crate::process::taskkill_tree(pid);
    }
    #[cfg(unix)]
    {
        if let Some(target) = killpg_target(pid) {
            // SAFETY: FFI to POSIX kill(2). `target` is a negative pgid derived
            // from a validated pid (> 1), so it addresses MC's process group,
            // not the -1 broadcast. SIGTERM is a libc constant; no memory is
            // shared. An error (ESRCH — group already gone) is ignored:
            // teardown is best-effort.
            unsafe {
                libc::kill(target, libc::SIGTERM);
            }
        }
    }
}

/// True iff a process with this PID currently exists. Reconciles the in-memory
/// running map against the persisted PID file after a launcher restart (Bug A
/// part 2). Pair with `process_image_matches` to defeat PID recycling.
pub fn process_alive(pid: u32) -> bool {
    if pid <= 1 || pid == u32::MAX {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: OpenProcess returns null on failure; we only close a non-null handle.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h.is_null() {
            return false;
        }
        unsafe { CloseHandle(h) };
        true
    }
    #[cfg(unix)]
    {
        // signal 0 probes existence without delivering a signal.
        // SAFETY: FFI to kill(2) with sig 0; no memory shared.
        unsafe { libc::kill(pid as i32, 0) == 0 }
    }
}

/// Does a PID's executable look like ours? Tri-state on purpose:
/// `process_image_matches` answers `false` both for "a different program" and
/// for "could not be queried" (always, on macOS), which is fine for offering a
/// fix and wrong for a safety gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageMatch {
    Yes,
    No,
    /// No image source on this platform, access denied, or the process
    /// exited mid-query. (Windows answers `No` for a PID no process has.)
    Unknown,
}

/// Best-effort check that PID's executable image path contains `needle`
/// (case-insensitive), e.g. "java". Guards against PID recycling: a recycled
/// PID belonging to an unrelated program must not be treated as our server.
/// Platforms without a process-image source return `false` — the orphan fix
/// simply won't be offered there.
pub fn process_image_matches(pid: u32, needle: &str) -> bool {
    let needle = needle.to_ascii_lowercase();
    #[cfg(target_os = "windows")]
    {
        match query_image_path_windows(pid) {
            ImageQuery::Path(p) => p.to_ascii_lowercase().contains(&needle),
            ImageQuery::NoSuchProcess | ImageQuery::CannotTell => false,
        }
    }
    #[cfg(target_os = "linux")]
    {
        match std::fs::read_link(format!("/proc/{pid}/exe")) {
            Ok(p) => p.to_string_lossy().to_ascii_lowercase().contains(&needle),
            Err(_) => false,
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = (pid, needle);
        false
    }
}

/// Tri-state sibling of [`process_image_matches`]: is `pid`'s executable image
/// one whose path contains `needle` (case-insensitive)?
pub fn process_image_probe(pid: u32, needle: &str) -> ImageMatch {
    let needle = needle.to_ascii_lowercase();
    let verdict = |image: &str| {
        if image.to_ascii_lowercase().contains(&needle) {
            ImageMatch::Yes
        } else {
            ImageMatch::No
        }
    };
    #[cfg(target_os = "windows")]
    {
        match query_image_path_windows(pid) {
            ImageQuery::Path(path) => verdict(&path),
            // No process has this PID: whatever it was, it is not ours now.
            ImageQuery::NoSuchProcess => ImageMatch::No,
            ImageQuery::CannotTell => ImageMatch::Unknown,
        }
    }
    #[cfg(target_os = "linux")]
    {
        match std::fs::read_link(format!("/proc/{pid}/exe")) {
            Ok(path) => verdict(&path.to_string_lossy()),
            Err(_) => ImageMatch::Unknown,
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = (pid, verdict);
        ImageMatch::Unknown
    }
}

/// Whether a process runs from one of Lucerna's Java runtimes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeUse {
    /// None was found. On Windows a rename of the folder is still the last
    /// word: the system refuses it while a process runs from there.
    Free,
    /// One does, or it could not be ruled out.
    InUse,
}

/// Does any process run from `root`? `exes` are the executables it could be
/// running. Sees every process of this user, so also a game that outlived the
/// launcher that started it. Blocking.
pub fn runtime_in_use(root: &Path, exes: &[std::path::PathBuf]) -> RuntimeUse {
    #[cfg(target_os = "windows")]
    {
        let _ = root;
        // Windows maps a running executable and refuses to open it for
        // writing (ERROR_SHARING_VIOLATION). Nothing is written.
        let running = exes.iter().any(|exe| {
            matches!(
                std::fs::OpenOptions::new().write(true).open(exe),
                Err(e) if e.raw_os_error() == Some(32)
            )
        });
        if running {
            RuntimeUse::InUse
        } else {
            RuntimeUse::Free
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = exes;
        // Process images are reported by their real path; a data folder behind
        // a link would otherwise never match.
        let root = match std::fs::canonicalize(root) {
            Ok(root) => root,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return RuntimeUse::Free,
            Err(e) => {
                crate::diag!("platform: cannot resolve {}: {e}", root.display());
                return RuntimeUse::InUse;
            }
        };
        match own_process_images() {
            Ok(images) if images.iter().any(|i| i.starts_with(&root)) => RuntimeUse::InUse,
            Ok(_) => RuntimeUse::Free,
            Err(e) => {
                crate::diag!("platform: cannot list the running programs: {e}");
                RuntimeUse::InUse
            }
        }
    }
}

/// The executables of the running processes.
///
/// A process may refuse to have its executable read, and on a desktop some of
/// this user's own always do (`ssh-agent`, `(sd-pam)`: they are marked not
/// dumpable). That says nothing about Java, which never marks itself so; such a
/// process is taken by the program its command line names, which stays readable.
#[cfg(target_os = "linux")]
fn own_process_images() -> std::io::Result<Vec<std::path::PathBuf>> {
    let mut images = Vec::new();
    for entry in std::fs::read_dir("/proc")? {
        let entry = entry?;
        let name = entry.file_name();
        if !name
            .to_str()
            .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        match std::fs::read_link(entry.path().join("exe")) {
            Ok(path) => images.push(path),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                images.extend(program_named_by(&entry.path().join("cmdline")));
            }
            // Ended meanwhile, or a zombie: it has no image any more.
            Err(_) => continue,
        }
    }
    Ok(images)
}

/// The first argument of a `/proc/<pid>/cmdline`, if it has one.
#[cfg(target_os = "linux")]
fn program_named_by(cmdline: &Path) -> Option<std::path::PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let bytes = std::fs::read(cmdline).ok()?;
    let program = bytes.split(|b| *b == 0).next().filter(|p| !p.is_empty())?;
    Some(std::path::PathBuf::from(std::ffi::OsStr::from_bytes(
        program,
    )))
}

#[cfg(target_os = "macos")]
fn own_process_images() -> std::io::Result<Vec<std::path::PathBuf>> {
    use std::os::unix::ffi::OsStrExt;
    const PATH_MAX: usize = 4096;
    // SAFETY: a null buffer of size 0 asks for the count only.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return Err(std::io::Error::last_os_error());
    }
    // Room for processes that start between the two calls.
    let mut pids = vec![0 as libc::pid_t; count as usize + 64];
    let bytes = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
    // SAFETY: `pids` is a writable buffer of exactly `bytes` bytes.
    let filled = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    if filled <= 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut images = Vec::new();
    for pid in pids.into_iter().take(filled as usize).filter(|p| *p > 0) {
        let mut buf = [0u8; PATH_MAX];
        // SAFETY: `buf` is writable for the length passed with it.
        let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), PATH_MAX as u32) };
        // A process that ended, or the system's own, has no path to give.
        if len > 0 {
            images.push(std::path::PathBuf::from(std::ffi::OsStr::from_bytes(
                &buf[..len as usize],
            )));
        }
    }
    Ok(images)
}

/// No source of process images here: nothing can be ruled out.
#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn own_process_images() -> std::io::Result<Vec<std::path::PathBuf>> {
    Err(std::io::ErrorKind::Unsupported.into())
}

#[cfg(target_os = "windows")]
enum ImageQuery {
    Path(String),
    /// `OpenProcess` failed with `ERROR_INVALID_PARAMETER`: no process has
    /// this PID.
    NoSuchProcess,
    /// Access denied, the process exiting mid-query, or anything else.
    CannotTell,
}

/// Why `OpenProcess` returned no handle. Only an explicit "no such process"
/// (`ERROR_INVALID_PARAMETER` for a PID no process has) says the PID is not
/// ours; access denied means the process EXISTS and could be ours, and any
/// other code is could-not-tell — the data-move blockers and the settings-sync
/// marker read `Unknown` as "maybe running".
#[cfg(target_os = "windows")]
fn classify_open_failure(code: u32) -> ImageQuery {
    use windows_sys::Win32::Foundation::ERROR_INVALID_PARAMETER;
    if code == ERROR_INVALID_PARAMETER {
        ImageQuery::NoSuchProcess
    } else {
        ImageQuery::CannotTell
    }
}

#[cfg(target_os = "windows")]
fn query_image_path_windows(pid: u32) -> ImageQuery {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, MAX_PATH};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: standard OpenProcess/Query/Close handshake; buffer sized to MAX_PATH,
    // len passed by &mut, handle closed on every path.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            // Read at once: the next API call may overwrite it.
            return classify_open_failure(GetLastError());
        }
        let mut buf = [0u16; MAX_PATH as usize];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return ImageQuery::CannotTell;
        }
        ImageQuery::Path(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Total physical RAM in MB, or `None` when it can't be read. Used to
/// bound the OOM heap suggestion (never propose more than half of RAM).
/// Three cfg-gated impls; no new crate dependency.
pub fn total_system_ram_mb() -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        // SAFETY: MEMORYSTATUSEX is a plain-old-data struct; we zero it,
        // set dwLength as the API requires, and pass a valid pointer.
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        if ok == 0 {
            return None;
        }
        return Some(status.ullTotalPhys / (1024 * 1024));
    }
    #[cfg(target_os = "linux")]
    {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                // "MemTotal:       16384256 kB"
                let kb: u64 = rest.trim().trim_end_matches("kB").trim().parse().ok()?;
                return Some(kb / 1024);
            }
        }
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        // sysctl hw.memsize → total bytes via the libc sysctlbyname FFI.
        // `libc` is already a `cfg(unix)` dependency (used above by
        // kill_process_tree), and macOS is unix, so it resolves here.
        let mut size: u64 = 0;
        let mut len = std::mem::size_of::<u64>();
        let name = c"hw.memsize";
        // SAFETY: standard sysctlbyname usage; name is a valid C string,
        // out buffer + len are correctly sized for a u64.
        let rc = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                &mut size as *mut u64 as *mut libc::c_void,
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc != 0 {
            return None;
        }
        return Some(size / (1024 * 1024));
    }
    #[allow(unreachable_code)]
    None
}

/// Free disk space (MB) available to the caller on the filesystem holding
/// `path`, or `None` when it can't be read (locked-down host, missing path).
/// Used only for the *advisory* low-disk server diagnosis — never an auto-fix.
/// Three cfg-gated impls; no new crate dependency.
pub fn free_disk_mb(path: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        // GetDiskFreeSpaceExW wants a directory path; pass the dir itself, or
        // its parent when `path` is a not-yet-created file. NUL-terminated UTF-16.
        let dir = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        let wide: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut free_to_caller: u64 = 0;
        // SAFETY: standard Win32 call. `wide` is NUL-terminated; we pass a valid
        // out-pointer for the one figure we need and null for the two we don't.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free_to_caller,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return None;
        }
        return Some(free_to_caller / (1024 * 1024));
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let dir = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        let c_path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
        // SAFETY: statvfs writes into a zeroed POD struct; c_path is a valid,
        // NUL-terminated C string. rc != 0 means the path could not be statted.
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
        if rc != 0 {
            return None;
        }
        // bavail = blocks available to a non-privileged process; frsize = fragment size.
        let bytes = (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64);
        return Some(bytes / (1024 * 1024));
    }
    #[allow(unreachable_code)]
    None
}

/// Free space, in bytes, on the volume that will hold `path`: walks up to the
/// nearest existing directory first (`free_disk_mb` only tries the immediate
/// parent, and a move target's parent may not exist yet either). `None` =
/// could not tell. Whole-MiB granularity; an ESTIMATE for a warning, never a gate.
pub fn free_disk_bytes_nearest(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|p| p.is_dir())?;
    free_disk_mb(existing).map(|mb| mb.saturating_mul(1024 * 1024))
}

/// Free space, in bytes, available to the caller on the filesystem holding the
/// directory `dir` ITSELF. No walk to a parent or an ancestor: an unplugged
/// drive's folder must not be answered with the system disk's figure (that is
/// what `free_disk_mb` / `free_disk_bytes_nearest` do, for a move TARGET that may
/// not exist yet). `Err` keeps NotFound apart from every other failure.
pub fn free_disk_bytes_at(dir: &Path) -> std::io::Result<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        // A UNC root (\\server\share) must end with a separator for
        // GetDiskFreeSpaceExW; any directory accepts one, so always add it.
        let mut wide: Vec<u16> = dir.as_os_str().encode_wide().collect();
        if wide
            .last()
            .is_some_and(|&c| c != u16::from(b'\\') && c != u16::from(b'/'))
        {
            wide.push(u16::from(b'\\'));
        }
        wide.push(0);
        let mut free_to_caller: u64 = 0;
        // SAFETY: standard Win32 call. `wide` is NUL-terminated; one valid
        // out-pointer for the figure we need, null for the two we don't.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free_to_caller,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        return Ok(free_to_caller);
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c_path = std::ffi::CString::new(dir.as_os_str().as_bytes())
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        // SAFETY: statvfs writes into a zeroed POD struct; c_path is a valid,
        // NUL-terminated C string. rc != 0 means the path could not be statted.
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // bavail = blocks available to a non-privileged process; frsize = fragment size.
        return Ok((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64));
    }
    #[allow(unreachable_code)]
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "free space is not measured on this platform",
    ))
}

/// Block until the spawned process has created its top-level window (input
/// message queue ready), or a 30-second cap elapses. Used to delay the
/// game-start window action (minimise / hide to tray) until Minecraft is on screen.
///
/// Windows uses Win32 `WaitForInputIdle`. Other platforms are a deliberate
/// immediate-return no-op for now — Linux/macOS window detection (X11
/// `_NET_CLIENT_LIST`, NSWorkspace, and the Wayland gap) is a later spec; the
/// launcher hides immediately on spawn there, as it did pre-2026-05-26.
#[cfg(windows)]
pub async fn wait_for_window_ready(pid: u32) {
    let _ = tokio::task::spawn_blocking(move || {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, WaitForInputIdle, PROCESS_QUERY_INFORMATION,
        };
        // SYNCHRONIZE access right (0x00100000) — required by
        // WaitForInputIdle per MSDN. Not re-exported from
        // Win32::System::Threading in windows-sys, so spelled out as
        // a literal to avoid pulling the Win32_Security feature for
        // a single constant.
        const SYNCHRONIZE: u32 = 0x0010_0000;
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_INFORMATION | SYNCHRONIZE, 0, pid);
            if handle.is_null() {
                crate::diag!("tray: OpenProcess failed for pid {pid} — hiding immediately");
                return;
            }
            // 0 = input idle reached, 0x102 = WAIT_TIMEOUT — both
            // fall through to hide. 0xFFFFFFFF = WAIT_FAILED.
            let result = WaitForInputIdle(handle, 30_000);
            if result == 0xFFFFFFFF {
                crate::diag!("tray: WaitForInputIdle failed for pid {pid}");
            }
            CloseHandle(handle);
        }
    })
    .await;
}

#[cfg(not(windows))]
pub async fn wait_for_window_ready(_pid: u32) {}

#[cfg(all(test, windows))]
mod xmcl_root_tests {
    use super::{default_launcher_roots, xmcl_config_dirs};

    #[test]
    fn includes_xmcl_fallback_and_minecraftx_roots() {
        let roots = default_launcher_roots();
        assert!(
            roots.iter().any(|p| p.ends_with("xmcl/instances")),
            "missing %APPDATA%/xmcl/instances; got: {roots:?}"
        );
        assert!(
            roots.iter().any(|p| p.ends_with(".minecraftx/instances")),
            "missing %USERPROFILE%/.minecraftx/instances; got: {roots:?}"
        );
    }

    #[test]
    fn xmcl_config_dir_sits_under_appdata() {
        let dirs = xmcl_config_dirs();
        assert!(
            dirs.iter().any(|p| p.ends_with("xmcl")),
            "missing %APPDATA%/xmcl; got: {dirs:?}"
        );
    }
}

#[cfg(all(test, windows))]
mod modrinth_root_tests {
    use super::default_launcher_roots;

    #[test]
    fn includes_modern_modrinth_app_profiles_root() {
        let roots = default_launcher_roots();
        // `PathBuf::ends_with` matches whole path components, so this pins the
        // exact `ModrinthApp/profiles` tail rather than loose substrings.
        assert!(
            roots.iter().any(|p| p.ends_with("ModrinthApp/profiles")),
            "missing %APPDATA%/ModrinthApp/profiles; got: {roots:?}"
        );
    }
}

#[cfg(test)]
mod free_space_tests {
    use super::free_disk_bytes_at;

    #[test]
    fn an_existing_folder_has_its_drive_s_free_space() {
        let dir = tempfile::tempdir().expect("tempdir");
        let free = free_disk_bytes_at(dir.path()).expect("free space of a real folder");
        assert!(free > 0, "a writable temp drive has free space");
    }

    #[test]
    fn a_missing_folder_is_an_error_not_its_parent_s_figure() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(free_disk_bytes_at(&dir.path().join("unplugged")).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_alive_true_for_self_false_for_impossible() {
        let me = std::process::id();
        assert!(process_alive(me), "current process must be alive");
        assert!(!process_alive(0), "pid 0 is never a user process");
        assert!(!process_alive(u32::MAX), "u32::MAX cannot be a live pid");
    }

    #[test]
    fn a_folder_is_in_use_while_a_program_runs_from_it() {
        let me = std::env::current_exe().unwrap();
        let dir = me.parent().unwrap();
        assert_eq!(
            runtime_in_use(dir, std::slice::from_ref(&me)),
            RuntimeUse::InUse
        );
        let idle = tempfile::tempdir().unwrap();
        assert_eq!(runtime_in_use(idle.path(), &[]), RuntimeUse::Free);
    }

    /// Every Linux desktop has processes of the user whose executable the user
    /// may not read. One of them must not make each runtime look busy.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_that_hides_its_executable_does_not_make_every_folder_busy() {
        // SAFETY: the child calls async-signal-safe functions only, and never
        // returns into the test.
        let child = unsafe { libc::fork() };
        assert!(child >= 0, "fork: {}", std::io::Error::last_os_error());
        if child == 0 {
            unsafe {
                libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
                loop {
                    libc::pause();
                }
            }
        }
        // Until it hides; root may read it all the same, and then this proves
        // nothing but does no harm.
        let exe = format!("/proc/{child}/exe");
        for _ in 0..100 {
            if std::fs::read_link(&exe).is_err() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let idle = tempfile::tempdir().unwrap();
        let answer = runtime_in_use(idle.path(), &[]);
        // SAFETY: `child` is this test's own child, not yet waited for.
        unsafe {
            libc::kill(child, libc::SIGKILL);
            libc::waitpid(child, std::ptr::null_mut(), 0);
        }
        assert_eq!(answer, RuntimeUse::Free);
    }

    #[test]
    fn kill_process_tree_unknown_pid_does_not_panic() {
        // Regression sentinel for the POSIX broadcast footgun. u32::MAX must
        // not reach a signal (rejected by positive_pid). pid 0 and pid 1 must
        // not broadcast: on unix killpg_target excludes them (kill(-1,…) would
        // hit every process the user can kill); on Windows taskkill harmlessly
        // fails on these. Each must be a safe no-op, never a panic.
        kill_process_tree(u32::MAX);
        kill_process_tree(0);
        kill_process_tree(1);
    }

    #[cfg(unix)]
    #[test]
    fn killpg_target_addresses_group_and_excludes_broadcast() {
        assert_eq!(killpg_target(1234), Some(-1234));
        assert_eq!(killpg_target(0), None);
        assert_eq!(killpg_target(1), None, "pid 1 → -1 would broadcast");
        assert_eq!(killpg_target(u32::MAX), None);
    }

    #[cfg(unix)]
    #[test]
    fn positive_pid_guards_the_footgun() {
        assert_eq!(positive_pid(1234), Some(1234));
        assert_eq!(positive_pid(0), None, "0 would target the caller's group");
        assert_eq!(positive_pid(u32::MAX), None, "wraps past i32::MAX → reject");
    }

    #[cfg(unix)]
    #[test]
    fn set_executable_sets_owner_exec_bit_on_unix() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("java");
        std::fs::write(&f, b"#!/bin/sh\n").unwrap();
        // Start non-executable.
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();

        set_executable(&f).expect("set_executable ok");

        let mode = std::fs::metadata(&f).unwrap().permissions().mode();
        assert_ne!(mode & 0o111, 0, "expected an executable bit, got {mode:o}");
    }

    #[cfg(not(unix))]
    #[test]
    fn set_executable_is_noop_ok_on_non_unix() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("javaw.exe");
        std::fs::write(&f, b"x").unwrap();
        set_executable(&f).expect("no-op returns Ok on non-unix");
    }

    #[cfg(unix)]
    #[test]
    fn symlink_creates_link_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("real.txt");
        std::fs::write(&target, b"hi").unwrap();
        let link = dir.path().join("alias.txt");

        symlink("real.txt", &link).expect("first symlink ok");
        assert_eq!(
            std::fs::read_link(&link).unwrap(),
            std::path::PathBuf::from("real.txt")
        );

        // Re-creating over an existing link must succeed (re-install case).
        symlink("real.txt", &link).expect("second symlink idempotent");
        assert_eq!(std::fs::read(&link).unwrap(), b"hi");
    }

    #[cfg(not(unix))]
    #[test]
    fn symlink_is_unsupported_off_unix() {
        let dir = tempfile::tempdir().unwrap();
        let err = symlink("target", &dir.path().join("alias")).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
    }

    #[test]
    fn total_system_ram_is_plausible_on_this_host() {
        // On any real CI/dev host this returns Some(>= 512 MB). We only
        // assert the lower bound + that the call doesn't panic; the exact
        // value is host-dependent.
        if let Some(mb) = super::total_system_ram_mb() {
            assert!(mb >= 512, "implausibly small RAM reading: {mb} MB");
        }
        // None is tolerated (unsupported/locked-down host) — callers treat
        // it as "unknown" and fall back to a conservative fixed bump.
    }

    #[test]
    fn free_disk_mb_is_plausible_for_temp_dir() {
        // On any real CI/dev host the temp dir's filesystem has >0 free MB.
        let dir = tempfile::tempdir().unwrap();
        let mb = super::free_disk_mb(dir.path());
        // None is tolerated (locked-down/unsupported host); when Some, it must be
        // a sane positive figure, not a wrapped/garbage value.
        if let Some(free) = mb {
            assert!(free > 0, "temp filesystem reports 0 free MB: {free}");
            assert!(
                free < 1_000_000_000,
                "implausibly large free reading: {free} MB"
            );
        }
    }

    #[test]
    fn free_disk_mb_none_for_nonexistent_path() {
        let p = std::path::Path::new("/this/path/does/not/exist/lucerna-zzz");
        assert_eq!(
            super::free_disk_mb(p),
            None,
            "nonexistent path must read None"
        );
    }

    #[cfg(not(windows))]
    #[tokio::test]
    async fn wait_for_window_ready_is_immediate_noop_off_windows() {
        // Off Windows there is no window-detect yet (deliberate fallback);
        // it must return promptly rather than block the hide-to-tray task.
        wait_for_window_ready(123_456).await;
    }

    #[test]
    fn image_probe_of_this_very_process_is_never_a_confident_no_for_its_own_name() {
        let exe = std::env::current_exe().unwrap();
        let stem = exe.file_stem().unwrap().to_string_lossy().to_string();
        let got = super::process_image_probe(std::process::id(), &stem);
        assert_ne!(
            got,
            super::ImageMatch::No,
            "our own image must match or be unknown"
        );
    }

    /// Both sides of the Windows classification: only "no such process" may
    /// read as not ours; access denied (the process exists) and anything else
    /// stay could-not-tell, which the data-move blockers count as running.
    #[cfg(target_os = "windows")]
    #[test]
    fn only_no_such_process_is_not_ours_access_denied_cannot_tell() {
        {
            use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER};
            assert!(matches!(
                super::classify_open_failure(ERROR_INVALID_PARAMETER),
                super::ImageQuery::NoSuchProcess
            ));
            assert!(matches!(
                super::classify_open_failure(ERROR_ACCESS_DENIED),
                super::ImageQuery::CannotTell
            ));
            assert!(matches!(
                super::classify_open_failure(0),
                super::ImageQuery::CannotTell
            ));
        }
    }

    /// u32::MAX - 7 is not a live PID on any supported OS. Windows says so
    /// (`ERROR_INVALID_PARAMETER`), so the PID is not ours; Linux reads
    /// `/proc/<pid>/exe` and cannot tell a missing process from a denied one;
    /// macOS has no image source.
    #[test]
    fn image_probe_of_a_dead_pid() {
        let want = if cfg!(target_os = "windows") {
            super::ImageMatch::No
        } else {
            super::ImageMatch::Unknown
        };
        assert_eq!(super::process_image_probe(u32::MAX - 7, "java"), want);
    }

    #[test]
    fn free_disk_bytes_nearest_walks_up_to_an_existing_directory() {
        let dir = tempfile::tempdir().unwrap();
        let deep = dir.path().join("not").join("yet").join("there");
        let here = super::free_disk_bytes_nearest(dir.path()).expect("temp dir has a volume");
        let there = super::free_disk_bytes_nearest(&deep).expect("walks up to the temp dir");
        assert!(here > 0 && there > 0);
    }
}
