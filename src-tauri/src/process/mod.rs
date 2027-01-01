//! Single chokepoint for spawning OS subprocesses. Every `Command` the
//! launcher constructs lives in this module, so the set of processes it
//! can run is enumerable from one place and documented in
//! `docs/PRINCIPLES.md` Appendix A. Enforced by the structural test
//! `tests/structural_no_raw_spawn.rs`.

#[cfg(target_os = "linux")]
mod child_env;
pub mod registry;
#[cfg(windows)]
pub mod restricted;

use crate::error::{Error, Result};
use std::path::{Path, PathBuf};

/// Every program started here is the user's or the system's, not a part of the
/// launcher, so it gets the environment of the user's session: see
/// `child_env`. Nothing to do outside Linux.
fn clean_env(cmd: &mut std::process::Command) {
    #[cfg(target_os = "linux")]
    child_env::clean(cmd);
    #[cfg(not(target_os = "linux"))]
    let _ = cmd;
}

/// Run a Java processor: `java -cp <classpath> <main_class> <args...>`,
/// wait for it, and map a spawn failure or non-zero exit to
/// `Error::ForgePatcherFailed`. Every Forge/NeoForge install processor that
/// runs on Java routes through here (`forge::patcher::run_processor`); see
/// `docs/PRINCIPLES.md` Appendix A.
pub async fn run_java_processor(
    java_bin: &Path,
    classpath: &[PathBuf],
    main_class: &str,
    args: &[String],
    processor_label: &str,
) -> Result<()> {
    let sep = if cfg!(windows) { ";" } else { ":" };
    let cp: String = classpath
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(sep);

    // The console `java.exe` beside a `javaw.exe` (same JRE): a launcher-level
    // failure then prints to stderr, which `output()` captures, instead of
    // opening a modal dialog that `output()` would wait on forever. No console
    // window either.
    let exe = crate::java::path::console_exe(java_bin);
    let mut cmd = tokio::process::Command::new(&exe);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    clean_env(cmd.as_std_mut());
    cmd.arg("-cp").arg(&cp);
    cmd.arg(main_class);
    cmd.args(args);

    crate::diag!(
        "process: spawning {} ({processor_label}) with {} classpath entries",
        exe.display(),
        classpath.len(),
    );

    let output = cmd.output().await.map_err(|e| Error::ForgePatcherFailed {
        processor: processor_label.to_string(),
        details: format!("spawn java: {e}"),
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(Error::ForgePatcherFailed {
            processor: processor_label.to_string(),
            details: format!(
                "java exit {}: stderr={} stdout={}",
                output.status,
                stderr.trim(),
                stdout.trim()
            ),
        });
    }
    Ok(())
}

/// Запустить Forge/NeoForge installer: `java -jar <installer> --installServer`
/// в `work_dir`, дождаться, смапить spawn-failure/non-zero в
/// `Error::ServerInstallerFailed`. Installer генерирует серверную раскладку
/// (`libraries/`, run-скрипты / `@args`) прямо в `work_dir`.
pub async fn install_server(
    java_bin: &Path,
    installer_jar: &Path,
    work_dir: &Path,
    loader_label: &str,
) -> Result<()> {
    let mut cmd = tokio::process::Command::new(java_bin);
    clean_env(cmd.as_std_mut());
    cmd.arg("-jar")
        .arg(installer_jar)
        .arg("--installServer")
        .current_dir(work_dir);

    crate::diag!(
        "process: install_server ({loader_label}) {} in {}",
        installer_jar.display(),
        work_dir.display()
    );

    let output = cmd
        .output()
        .await
        .map_err(|e| Error::ServerInstallerFailed {
            loader: loader_label.to_string(),
            details: format!("spawn java: {e}"),
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(Error::ServerInstallerFailed {
            loader: loader_label.to_string(),
            details: format!("installer exit {}: {}", output.status, stderr.trim()),
        });
    }
    Ok(())
}

/// How long a Java may take to say what it is. A cold JVM start on a slow disk
/// is a few seconds; anything past this is treated as no answer.
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
/// The most of a probe's output kept, per stream. A JVM's property dump is a
/// few KiB; an executable that floods is not a Java. Once its pipe is no
/// longer read it fails to write (or blocks and runs into the timeout); either
/// way the answer is a refusal.
const PROBE_OUTPUT_CAP: u64 = 256 * 1024;

async fn read_capped<R: tokio::io::AsyncRead + Unpin>(pipe: Option<R>) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let mut buf = Vec::new();
    if let Some(p) = pipe {
        p.take(PROBE_OUTPUT_CAP).read_to_end(&mut buf).await?;
    }
    Ok(buf)
}

/// Ask a Java what it is: `<console_exe> -XshowSettings:properties -version`.
/// Returns stderr followed by stdout, or why there is no answer. One-shot,
/// bounded by `PROBE_TIMEOUT`; the child is killed when the wait is abandoned
/// (`kill_on_drop`). Documented in `docs/PRINCIPLES.md` Appendix A. The caller
/// decides what the answer means (`java::verdict`).
pub async fn probe_java(console_exe: &Path) -> std::result::Result<String, String> {
    let mut cmd = tokio::process::Command::new(console_exe);
    clean_env(cmd.as_std_mut());
    cmd.args(["-XshowSettings:properties", "-version"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    // The console `java.exe` started from the GUI launcher would flash a
    // console window (see `spawn_server`).
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    crate::diag!("process: probing {}", console_exe.display());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("could not start it: {e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let run = async move {
        let (out, err) = tokio::join!(read_capped(stdout), read_capped(stderr));
        let status = child.wait().await.map_err(|e| format!("wait: {e}"))?;
        let mut text =
            String::from_utf8_lossy(&err.map_err(|e| format!("read: {e}"))?).into_owned();
        text.push('\n');
        text.push_str(&String::from_utf8_lossy(
            &out.map_err(|e| format!("read: {e}"))?,
        ));
        if !status.success() {
            let first = text
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .trim();
            return Err(format!("it exited with {status}: {first}"));
        }
        Ok(text)
    };
    match tokio::time::timeout(PROBE_TIMEOUT, run).await {
        Ok(answer) => answer,
        Err(_) => Err(format!("no answer within {} s", PROBE_TIMEOUT.as_secs())),
    }
}

/// Spawn the Minecraft client (`javaw`/`java`). Returns the `Child` so
/// the caller owns lifecycle and the exit watcher. stdout+stderr are
/// redirected to the launch-log file handles supplied by the caller;
/// stdin is closed. `extra_env` adds environment variables injected on
/// top of the inherited environment (e.g. GPU offload vars on Linux such
/// as `DRI_PRIME=1`); pass `&[]` on Windows/macOS where no override is
/// needed.
pub fn spawn_minecraft(
    java_path: &Path,
    argv: &[String],
    game_dir: &Path,
    extra_env: &[(String, String)],
    log_stdout: std::fs::File,
    log_stderr: std::fs::File,
) -> Result<tokio::process::Child> {
    let mut cmd = tokio::process::Command::new(java_path);
    // Before `extra_env`, which adds what this game should have.
    clean_env(cmd.as_std_mut());
    cmd.args(argv)
        .current_dir(game_dir)
        .envs(extra_env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log_stdout))
        .stderr(std::process::Stdio::from(log_stderr));
    // Put Minecraft in its own process group (pgid == child pid) so the
    // exit/stop path can signal the whole group and reap helper children,
    // not just the JVM. Unix-only; `process_group` is a no-op concept on
    // Windows (taskkill /T handles the tree there).
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.spawn().map_err(|e| Error::JavaSpawn {
        details: format!("spawn {}: {e}", java_path.display()),
    })
}

/// A started game, with or without limited file access.
pub enum GameChild {
    Plain(tokio::process::Child),
    #[cfg(windows)]
    Limited(restricted::RestrictedChild),
}

impl GameChild {
    pub fn id(&self) -> Option<u32> {
        match self {
            Self::Plain(child) => child.id(),
            #[cfg(windows)]
            Self::Limited(child) => Some(child.id()),
        }
    }

    /// The exit code, or `None` when the system gave none.
    pub async fn wait(&mut self) -> Option<i32> {
        match self {
            Self::Plain(child) => child.wait().await.ok().and_then(|st| st.code()),
            #[cfg(windows)]
            Self::Limited(child) => child.wait().await,
        }
    }
}

/// [`spawn_minecraft`] with a token that Windows refuses the user's files to
/// (`crate::isolation`). `env` is the whole environment.
#[cfg(windows)]
pub fn spawn_minecraft_limited(
    token: &crate::platform::win_access::token::LimitedToken,
    java_path: &Path,
    argv: &[String],
    game_dir: &Path,
    env: &[(std::ffi::OsString, std::ffi::OsString)],
    log_stdout: &std::fs::File,
    log_stderr: &std::fs::File,
) -> Result<restricted::RestrictedChild> {
    restricted::spawn(
        token, java_path, argv, game_dir, env, log_stdout, log_stderr,
    )
    .map_err(|e| Error::JavaSpawn {
        details: format!("spawn {} with limits: {e}", java_path.display()),
    })
}

/// Spawn a long-lived server JVM. stdin is PIPED (console command channel),
/// stdout+stderr are PIPED (the caller spawns reader tasks to tee them to a
/// log file and emit line events). Unlike `spawn_minecraft`, stdin is NOT
/// closed. Caller must use the CONSOLE java (`java`, not `javaw`) so stdout
/// is actually produced on Windows.
pub fn spawn_server(
    java_bin: &Path,
    argv: &[String],
    work_dir: &Path,
) -> Result<tokio::process::Child> {
    let mut cmd = tokio::process::Command::new(java_bin);
    clean_env(cmd.as_std_mut());
    cmd.args(argv)
        .current_dir(work_dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(unix)]
    cmd.process_group(0);
    // CREATE_NO_WINDOW: the server uses the CONSOLE `java.exe` (so stdout is
    // produced) with all three stdio handles redirected to pipes. Launched from
    // the GUI (windows-subsystem) launcher without this flag, java.exe allocates
    // a console at startup — both a stray flashing window AND a known trigger for
    // STATUS_DLL_INIT_FAILED (0xC0000142): the process dies during console/DLL
    // init before emitting any output. Suppressing the console removes that init
    // step; piped stdout still works.
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn().map_err(|e| Error::ServerSpawnFailed {
        details: format!("spawn {}: {e}", java_bin.display()),
    })
}

/// Build the command that runs the downloaded NSIS installer as a seamless
/// self-update. The Tauri NSIS template already parses these flags:
///   /UPDATE — in-place upgrade: skip the uninstall-old step, overwrite the
///             binary, and preserve shortcuts + autostart + app data.
///   /P      — passive: a progress bar, no wizard for the user to click through.
///   /R      — relaunch Lucerna after install. INERT without /P or /S, so it
///             must always ship alongside /P.
/// Pure (builds, does not spawn) so the flag set is unit-testable via
/// `Command::get_args()` without launching a process.
#[cfg(target_os = "windows")]
fn build_installer_command(installer: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(installer);
    cmd.args(["/P", "/R", "/UPDATE"]);
    cmd
}

/// Launch the downloaded NSIS installer with the update-contract flags and
/// return immediately. The caller exits the app right after so the installer
/// can replace the locked launcher binary; `/R` relaunches Lucerna on the new
/// version, and `/P` shows a passive progress bar (no wizard to click
/// through). SmartScreen may still warn on the unsigned binary. Windows-only —
/// other targets return a typed error so non-Windows builds still compile.
#[cfg(target_os = "windows")]
pub fn spawn_installer(installer: &Path) -> Result<()> {
    build_installer_command(installer)
        .spawn()
        .map(|_child| ())
        .map_err(|e| Error::UpdateInstallFailed {
            details: format!("spawn installer {}: {e}", installer.display()),
        })
}

#[cfg(not(target_os = "windows"))]
pub fn spawn_installer(installer: &Path) -> Result<()> {
    Err(Error::UpdateInstallFailed {
        details: format!("installer launch is Windows-only ({})", installer.display()),
    })
}

/// Relaunch the just-replaced AppImage at `appimage` AFTER this process exits.
/// Linux-only — in-app self-update on other Unix targets is not supported.
#[cfg(target_os = "linux")]
pub fn spawn_appimage_relaunch(appimage: &Path) -> Result<()> {
    spawn_relaunch(appimage, &[]).map_err(|e| Error::UpdateInstallFailed {
        details: format!("relaunch spawn {}: {e}", appimage.display()),
    })
}

/// Start `program` once this process has exited. A detached `sh` polls until our
/// PID disappears, then `exec`s it. Waiting matters: the single-instance guard
/// (tauri-plugin-single-instance) would otherwise make the new instance focus
/// the still-running old one and exit.
///
/// The child is detached (`process_group(0)`, stdio nulled) so it survives our
/// imminent exit, which reparents it to init.
#[cfg(target_os = "linux")]
pub fn spawn_relaunch(program: &Path, args: &[std::ffi::OsString]) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    relaunch_command(std::process::id(), program, args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        // Drop the Child: our process exits right after — wait() would never
        // run, and the shell reparents to init rather than becoming our zombie.
        .map(|_child| ())
}

/// Injection: `program` and `args` reach the script as positional parameters,
/// expanded as a quoted `"$@"`, so spaces or shell metacharacters cannot break
/// out. The only value in the script text is a PID, a decimal `u32`.
#[cfg(target_os = "linux")]
fn relaunch_command(
    pid: u32,
    program: &Path,
    args: &[std::ffi::OsString],
) -> std::process::Command {
    let script = format!("while kill -0 {pid} 2>/dev/null; do sleep 0.2; done; exec \"$@\"");
    let mut cmd = std::process::Command::new("sh");
    clean_env(&mut cmd);
    cmd.arg("-c").arg(script).arg("sh").arg(program).args(args);
    cmd
}

#[cfg(not(target_os = "linux"))]
pub fn spawn_appimage_relaunch(appimage: &Path) -> Result<()> {
    Err(Error::UpdateInstallFailed {
        details: format!("AppImage relaunch is Linux-only ({})", appimage.display()),
    })
}

/// Hand `target` (a folder or an `https://` address) to the desktop, from
/// inside an AppImage: `xdg-open`, then `gio open`, each with the session's
/// own environment. Everywhere else `platform::opener` leaves this to the
/// opener plugin, which cannot change the environment.
///
/// Waits a moment for the answer: both programs report a missing handler by
/// their exit code, and it is the only sign there is. One that is still running
/// after that is showing the target.
#[cfg(target_os = "linux")]
pub fn open_with_desktop(target: &std::ffi::OsStr) -> std::io::Result<()> {
    open_with(&[("xdg-open", &[]), ("gio", &["open"])], target)
}

#[cfg(target_os = "linux")]
fn open_with(openers: &[(&str, &[&str])], target: &std::ffi::OsStr) -> std::io::Result<()> {
    use std::process::Stdio;
    const ANSWER_WITHIN: std::time::Duration = std::time::Duration::from_secs(3);

    let mut failures = Vec::new();
    for (program, args) in openers {
        let mut cmd = std::process::Command::new(program);
        clean_env(&mut cmd);
        cmd.args(*args)
            .arg(target)
            // Ours is the AppImage's mount, which could not be unmounted while
            // a browser started from here keeps it as its own.
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(e) => {
                failures.push(format!("{program}: {e}"));
                continue;
            }
        };
        let started = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(status)) => {
                    failures.push(format!("{program}: {status}"));
                    break;
                }
                Ok(None) if started.elapsed() >= ANSWER_WITHIN => {
                    // Collect it when it ends, or it stays a zombie.
                    std::thread::spawn(move || child.wait());
                    return Ok(());
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
                Err(e) => {
                    failures.push(format!("{program}: {e}"));
                    break;
                }
            }
        }
    }
    Err(std::io::Error::other(failures.join("; ")))
}

/// Terminate `pid` and its child processes via `taskkill`. Best-effort: a
/// failure (e.g. the PID is already gone) is ignored. Windows-only — this is
/// the subprocess used by `platform::kill_process_tree` on Windows; the Unix
/// signal path lives in `platform::` (no subprocess).
#[cfg(target_os = "windows")]
pub fn taskkill_tree(pid: u32) {
    // /F = force, /T = kill child processes too (MC spawns helpers).
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/T", "/PID", &pid.to_string()])
        .status();
}

/// Parse private (RFC1918) IPv4 addresses out of `ipconfig` output. `ipconfig`
/// labels are localized, so we extract IPv4 tokens and filter by range — not by
/// label. Drops loopback (127.) and link-local (169.254.). De-duped, order-
/// preserved. Pure (testable); the OS call lives in `local_ipv4_addresses`.
pub fn parse_lan_ipv4(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tok in text.split(|c: char| !(c.is_ascii_digit() || c == '.')) {
        let parts: Vec<&str> = tok.split('.').collect();
        if parts.len() != 4 {
            continue;
        }
        let octets: Option<Vec<u8>> = parts.iter().map(|p| p.parse::<u8>().ok()).collect();
        let Some(o) = octets else { continue };
        let is_private = o[0] == 10
            || (o[0] == 172 && (16..=31).contains(&o[1]))
            || (o[0] == 192 && o[1] == 168);
        let is_loopback = o[0] == 127;
        let is_link_local = o[0] == 169 && o[1] == 254;
        if is_private && !is_loopback && !is_link_local {
            let s = format!("{}.{}.{}.{}", o[0], o[1], o[2], o[3]);
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

/// Host's private LAN IPv4 addresses. Windows: parse `ipconfig` (via the
/// process chokepoint). Other OSes: empty (the launcher targets Windows).
#[cfg(target_os = "windows")]
pub fn local_ipv4_addresses() -> Vec<String> {
    let out = std::process::Command::new("ipconfig").output();
    match out {
        Ok(o) => parse_lan_ipv4(&String::from_utf8_lossy(&o.stdout)),
        Err(_) => Vec::new(),
    }
}

#[cfg(not(target_os = "windows"))]
pub fn local_ipv4_addresses() -> Vec<String> {
    Vec::new()
}

/// True iff `netsh ... show rule name="<name>"` output contains the (ASCII) rule
/// name — present only when the rule exists. Locale-robust: the localized
/// "no rules match" text never contains our name. Pure (testable).
pub fn show_rule_indicates_present(output: &str, rule_name: &str) -> bool {
    output.contains(rule_name)
}

/// Windows: does an inbound firewall rule named `rule_name` exist?
#[cfg(target_os = "windows")]
pub fn firewall_rule_present(rule_name: &str) -> bool {
    let out = std::process::Command::new("netsh")
        .args([
            "advfirewall",
            "firewall",
            "show",
            "rule",
            &format!("name={rule_name}"),
        ])
        .output();
    match out {
        Ok(o) => show_rule_indicates_present(&String::from_utf8_lossy(&o.stdout), rule_name),
        Err(_) => false,
    }
}

#[cfg(not(target_os = "windows"))]
pub fn firewall_rule_present(_rule_name: &str) -> bool {
    false
}

/// Windows: add an inbound TCP allow rule for `port`, ELEVATED via a UAC prompt
/// (`powershell Start-Process netsh … -Verb RunAs`). Best-effort: returns Ok once
/// the elevation request is launched (we can't observe the elevated result).
#[cfg(target_os = "windows")]
pub fn firewall_add_rule_elevated(rule_name: &str, port: u16) -> crate::error::Result<()> {
    // Build the netsh arg-list as a PowerShell array; Start-Process -Verb RunAs
    // triggers UAC. Quote the rule name (it contains spaces).
    let args = format!(
        "'advfirewall','firewall','add','rule','name=\"{rule_name}\"','dir=in','action=allow','protocol=TCP','localport={port}'"
    );
    let cmd = format!(
        "Start-Process -FilePath netsh -ArgumentList {args} -Verb RunAs -WindowStyle Hidden"
    );
    std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &cmd])
        .spawn()
        .map(|_| ())
        .map_err(|e| crate::error::Error::io("<firewall>", format!("elevation spawn: {e}")))
}

#[cfg(not(target_os = "windows"))]
pub fn firewall_add_rule_elevated(_rule_name: &str, _port: u16) -> crate::error::Result<()> {
    Err(crate::error::Error::io("<firewall>", "Windows-only"))
}

/// Windows: remove the inbound allow rule named `rule_name`, ELEVATED via a UAC
/// prompt. Best-effort (we can't observe the elevated result). Mirrors
/// `firewall_add_rule_elevated` so deleting a server can clean up the rule it
/// added instead of leaving a stale open-port rule behind.
#[cfg(target_os = "windows")]
pub fn firewall_remove_rule_elevated(rule_name: &str) -> crate::error::Result<()> {
    let args =
        format!("'advfirewall','firewall','delete','rule','name=\"{rule_name}\"','protocol=TCP'");
    let cmd = format!(
        "Start-Process -FilePath netsh -ArgumentList {args} -Verb RunAs -WindowStyle Hidden"
    );
    std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &cmd])
        .spawn()
        .map(|_| ())
        .map_err(|e| crate::error::Error::io("<firewall>", format!("elevation spawn: {e}")))
}

#[cfg(not(target_os = "windows"))]
pub fn firewall_remove_rule_elevated(_rule_name: &str) -> crate::error::Result<()> {
    Err(crate::error::Error::io("<firewall>", "Windows-only"))
}

/// Unit tests for the installer-invocation flag set. Windows-gated because
/// `build_installer_command` is Windows-only; the whole module is compiled
/// out on Linux/macOS, so the `OsStr` import raises no unused-import warning
/// there.
#[cfg(all(test, target_os = "windows"))]
mod installer_flag_tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn installer_command_uses_passive_relaunch_update_flags() {
        let cmd = build_installer_command(Path::new(r"C:\tmp\Lucerna_0.16.0_x64-setup.exe"));
        let args: Vec<&OsStr> = cmd.get_args().collect();
        assert_eq!(
            args,
            [OsStr::new("/P"), OsStr::new("/R"), OsStr::new("/UPDATE")],
            "installer must be invoked passive (/P) + relaunch (/R) + in-place update (/UPDATE)"
        );
    }

    #[test]
    fn installer_command_targets_the_given_installer() {
        let p = Path::new(r"C:\tmp\Lucerna_0.16.0_x64-setup.exe");
        let cmd = build_installer_command(p);
        assert_eq!(cmd.get_program(), p.as_os_str());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use tempfile::tempdir;

    #[tokio::test]
    async fn install_server_missing_java_errors() {
        let dir = tempdir().unwrap();
        let r = install_server(
            Path::new("nonexistent-java-xyz"),
            Path::new("installer.jar"),
            dir.path(),
            "forge",
        )
        .await;
        assert!(
            matches!(r, Err(Error::ServerInstallerFailed { .. })),
            "got: {r:?}"
        );
    }

    #[tokio::test]
    async fn run_java_processor_missing_binary_errors() {
        let r = run_java_processor(
            Path::new("nonexistent-java-binary-xyz"),
            &[],
            "Main",
            &[],
            "test-proc",
        )
        .await;
        match r {
            Err(Error::ForgePatcherFailed { processor, .. }) => {
                assert_eq!(processor, "test-proc");
            }
            other => panic!("expected ForgePatcherFailed, got {other:?}"),
        }
    }

    #[test]
    fn spawn_minecraft_missing_binary_errors() {
        let dir = tempdir().unwrap();
        let out = std::fs::File::create(dir.path().join("o.log")).unwrap();
        let err = std::fs::File::create(dir.path().join("e.log")).unwrap();
        let r = spawn_minecraft(
            Path::new("nonexistent-javaw-binary-xyz"),
            &[],
            dir.path(),
            &[], // extra_env
            out,
            err,
        );
        assert!(matches!(r, Err(Error::JavaSpawn { .. })), "got: {r:?}");
    }

    #[test]
    fn spawn_minecraft_accepts_extra_env() {
        let dir = tempdir().unwrap();
        let out = std::fs::File::create(dir.path().join("o.log")).unwrap();
        let err = std::fs::File::create(dir.path().join("e.log")).unwrap();
        let r = spawn_minecraft(
            Path::new("nonexistent-javaw-binary-xyz"),
            &[],
            dir.path(),
            &[("DRI_PRIME".to_string(), "1".to_string())],
            out,
            err,
        );
        assert!(matches!(r, Err(Error::JavaSpawn { .. })), "got: {r:?}");
    }

    #[test]
    fn spawn_installer_missing_binary_errors() {
        // On Windows the missing path fails to spawn; on non-Windows the
        // function is a typed "Windows-only" error. Either way: Err.
        let r = spawn_installer(Path::new("nonexistent-installer-xyz.exe"));
        assert!(
            matches!(r, Err(Error::UpdateInstallFailed { .. })),
            "got {r:?}"
        );
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn spawn_appimage_relaunch_is_linux_only_off_linux() {
        // The relaunch helper exists on every target so callers compile, but
        // only Linux spawns; elsewhere it is a typed error. (On Linux it spawns
        // a real detached `sh`, so that path is left to manual verification
        // rather than a side-effecting unit test.)
        let r = spawn_appimage_relaunch(Path::new("/x/Lucerna.AppImage"));
        assert!(
            matches!(r, Err(Error::UpdateInstallFailed { .. })),
            "got {r:?}"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_relaunch_waits_and_passes_awkward_words_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("My $Games 'x' \"y\".AppImage");
        let out = dir.path().join("out");
        std::fs::write(&program, "#!/bin/sh\nprintf '%s|' \"$@\" > \"$OUT\"\n").unwrap();
        crate::platform::set_executable(&program).unwrap();

        let mut old_run = std::process::Command::new("sleep")
            .arg("0.6")
            .spawn()
            .unwrap();
        let pid = old_run.id();
        let args = ["--launch".into(), "a b;$(id)".into()];
        let mut relaunch = relaunch_command(pid, &program, &args)
            .env("OUT", &out)
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(250));
        assert!(!out.exists(), "started while the old run was alive");
        old_run.wait().unwrap();
        assert!(relaunch.wait().unwrap().success());
        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            "--launch|a b;$(id)|"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_next_opener_is_tried_and_a_total_failure_is_said() {
        let target = std::ffi::OsStr::new("/");
        open_with(
            &[
                ("lucerna-no-such-opener", &[]),
                ("false", &[]),
                ("true", &[]),
            ],
            target,
        )
        .expect("the third one works");
        let err = open_with(&[("lucerna-no-such-opener", &[]), ("false", &[])], target)
            .expect_err("nothing opened it");
        let text = err.to_string();
        assert!(text.contains("lucerna-no-such-opener: "), "{text}");
        assert!(text.contains("false: exit status: 1"), "{text}");
    }

    #[test]
    fn spawn_server_missing_binary_errors() {
        let dir = tempdir().unwrap();
        let r = spawn_server(
            Path::new("nonexistent-java-xyz"),
            &["-version".to_string()],
            dir.path(),
        );
        assert!(
            matches!(r, Err(Error::ServerSpawnFailed { .. })),
            "got: {r:?}"
        );
    }

    #[test]
    fn parse_lan_ipv4_keeps_private_drops_loopback_and_linklocal() {
        // ipconfig output is localized, so we parse IPv4 tokens, not labels.
        let sample = "
Windows IP Configuration
   IPv4 Address. . . . . . . . . . . : 192.168.1.42
   Subnet Mask . . . . . . . . . . . : 255.255.255.0
Ethernet adapter Ethernet:
   IPv4 Address. . . . . . . . . . . : 10.0.0.5
   Autoconfiguration IPv4 Address. . : 169.254.13.7
   IPv4 Address. . . . . . . . . . . : 127.0.0.1
   Default Gateway . . . . . . . . . : 192.168.1.1
";
        let got = super::parse_lan_ipv4(sample);
        assert!(got.contains(&"192.168.1.42".to_string()));
        assert!(got.contains(&"10.0.0.5".to_string()));
        assert!(!got.iter().any(|a| a == "169.254.13.7"), "drop link-local");
        assert!(!got.iter().any(|a| a == "127.0.0.1"), "drop loopback");
        // Gateway is also private (192.168.1.1) — acceptable to include; the
        // important negatives are loopback + link-local. De-duped.
    }

    #[test]
    fn parse_lan_ipv4_dedupes_and_empty_on_none() {
        assert!(super::parse_lan_ipv4("no addresses here").is_empty());
        let dup = "10.1.2.3 ... 10.1.2.3";
        assert_eq!(super::parse_lan_ipv4(dup), vec!["10.1.2.3".to_string()]);
    }

    #[test]
    fn show_rule_present_detects_name_only_when_listed() {
        let name = "Lucerna Minecraft Server (TCP 25565)";
        assert!(super::show_rule_indicates_present(
            &format!("Rule Name:  {name}\nEnabled: Yes\n"),
            name
        ));
        // localized "no rules" text without our name → absent
        assert!(!super::show_rule_indicates_present(
            "No rules match the specified criteria.",
            name
        ));
        assert!(!super::show_rule_indicates_present(
            "Правила, соответствующие условиям, отсутствуют.",
            name
        ));
    }
}
