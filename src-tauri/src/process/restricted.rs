//! Starting the game with a limited token (`crate::isolation`).
//!
//! `std` and tokio cannot start a process with another token, so this is the
//! one place that calls `CreateProcessAsUserW`. It starts the same Java with
//! the same arguments as `process::spawn_minecraft`; only the token, the
//! environment and the list of handles the child gets differ.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows_sys::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE};
use windows_sys::Win32::System::Threading::{
    CreateProcessAsUserW, DeleteProcThreadAttributeList, GetCurrentProcess, GetExitCodeProcess,
    InitializeProcThreadAttributeList, UpdateProcThreadAttribute, WaitForSingleObject,
    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT, INFINITE,
    LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

use crate::platform::win_access::token::LimitedToken;
use crate::platform::win_access::Owned;

/// A game running with a limited token.
pub struct RestrictedChild {
    pid: u32,
    exit: Option<tokio::sync::oneshot::Receiver<Option<i32>>>,
}

impl RestrictedChild {
    pub fn id(&self) -> u32 {
        self.pid
    }

    /// The exit code, or `None` when Windows did not give one.
    pub async fn wait(&mut self) -> Option<i32> {
        self.exit.take()?.await.ok().flatten()
    }
}

fn check(ok: i32) -> io::Result<()> {
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Quote one argument the way `CommandLineToArgvW` and the C runtime undo it.
fn quote(arg: &OsStr, out: &mut Vec<u16>) -> io::Result<()> {
    let units: Vec<u16> = arg.encode_wide().collect();
    if units.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "an argument contains a NUL character",
        ));
    }
    let (quote, slash) = (u16::from(b'"'), u16::from(b'\\'));
    let plain = !units.is_empty()
        && !units
            .iter()
            .any(|c| [quote, u16::from(b' '), u16::from(b'\t')].contains(c));
    if plain {
        out.extend(units);
        return Ok(());
    }
    out.push(quote);
    let mut slashes = 0;
    for c in units {
        if c == slash {
            slashes += 1;
        } else {
            if c == quote {
                // Double the backslashes before a quote, and escape the quote.
                out.extend(std::iter::repeat_n(slash, slashes + 1));
            }
            slashes = 0;
        }
        out.push(c);
    }
    out.extend(std::iter::repeat_n(slash, slashes));
    out.push(quote);
    Ok(())
}

fn command_line(exe: &Path, argv: &[String]) -> io::Result<Vec<u16>> {
    let mut line = Vec::new();
    quote(exe.as_os_str(), &mut line)?;
    for arg in argv {
        line.push(u16::from(b' '));
        quote(OsStr::new(arg), &mut line)?;
    }
    line.push(0);
    Ok(line)
}

fn environment_block(env: &[(OsString, OsString)]) -> io::Result<Vec<u16>> {
    let mut sorted: Vec<_> = env.iter().collect();
    sorted.sort_by_key(|(k, _)| k.to_ascii_uppercase());
    let mut block = Vec::new();
    for (k, v) in sorted {
        let start = block.len();
        block.extend(k.encode_wide());
        block.push(u16::from(b'='));
        block.extend(v.encode_wide());
        if block[start..].contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "an environment variable contains a NUL character",
            ));
        }
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

/// A copy of `file`'s handle that a child may inherit.
fn inheritable(file: &File) -> io::Result<Owned> {
    let mut copy: HANDLE = std::ptr::null_mut();
    // SAFETY: a live file handle, this process on both sides, an out-pointer
    // to a local; the copy is owned at once.
    unsafe {
        let me = GetCurrentProcess();
        check(DuplicateHandle(
            me,
            file.as_raw_handle(),
            me,
            &mut copy,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        ))?;
    }
    Owned::new(copy).ok_or_else(io::Error::last_os_error)
}

/// The attribute list that names the only handles the child inherits.
struct HandleList {
    buf: Vec<u64>,
    // Windows keeps a pointer to this array until the process is created.
    _handles: Box<[HANDLE]>,
}

impl HandleList {
    fn new(handles: &[HANDLE]) -> io::Result<Self> {
        let handles: Box<[HANDLE]> = handles.into();
        let mut size = 0usize;
        // SAFETY: the sizing call writes only `size`; the buffer then has that
        // many bytes, and `handles` lives as long as the list.
        unsafe {
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
            let mut buf = vec![0u64; size.div_ceil(8)];
            let list: LPPROC_THREAD_ATTRIBUTE_LIST = buf.as_mut_ptr().cast();
            check(InitializeProcThreadAttributeList(list, 1, 0, &mut size))?;
            let this = Self {
                buf,
                _handles: handles,
            };
            check(UpdateProcThreadAttribute(
                this.raw(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                this._handles.as_ptr().cast(),
                size_of_val(&*this._handles),
                std::ptr::null_mut(),
                std::ptr::null(),
            ))?;
            Ok(this)
        }
    }
    fn raw(&self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.buf.as_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST
    }
}

impl Drop for HandleList {
    fn drop(&mut self) {
        // SAFETY: an initialised list, deleted once.
        unsafe { DeleteProcThreadAttributeList(self.raw()) };
    }
}

/// Start `exe` with `token`. `env` is the whole environment: nothing is added.
pub(super) fn spawn(
    token: &LimitedToken,
    exe: &Path,
    argv: &[String],
    dir: &Path,
    env: &[(OsString, OsString)],
    out: &File,
    err: &File,
) -> io::Result<RestrictedChild> {
    let nul = File::open("NUL")?;
    let (stdin, stdout, stderr) = (inheritable(&nul)?, inheritable(out)?, inheritable(err)?);
    let list = HandleList::new(&[stdin.raw(), stdout.raw(), stderr.raw()])?;
    let mut line = command_line(exe, argv)?;
    let block = environment_block(env)?;
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() };
    let (exe_w, dir_w) = (wide(exe), wide(dir));

    // SAFETY: both structs are valid when zeroed; every buffer, the handle
    // list and the token outlive the call, and `line` is writable as the API
    // requires. Both returned handles are owned at once.
    let (process, _thread, pid) = unsafe {
        let mut si: STARTUPINFOEXW = std::mem::zeroed();
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = stdin.raw();
        si.StartupInfo.hStdOutput = stdout.raw();
        si.StartupInfo.hStdError = stderr.raw();
        si.lpAttributeList = list.raw();
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        check(CreateProcessAsUserW(
            token.raw(),
            exe_w.as_ptr(),
            line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            // No console: `javaw` never has one, a chosen `java.exe` would.
            CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW,
            block.as_ptr().cast(),
            dir_w.as_ptr(),
            (&raw const si).cast(),
            &mut pi,
        ))?;
        (
            Owned::new(pi.hProcess),
            Owned::new(pi.hThread),
            pi.dwProcessId,
        )
    };
    let process = process.ok_or_else(|| io::Error::other("no process handle"))?;

    let (tell, exit) = tokio::sync::oneshot::channel();
    // A thread of its own, not a tokio blocking task: it waits as long as the
    // game runs, and the launcher must be able to close meanwhile.
    std::thread::spawn(move || {
        let mut code = 0u32;
        // SAFETY: the handle is owned by this closure until it returns.
        let known = unsafe {
            WaitForSingleObject(process.raw(), INFINITE);
            GetExitCodeProcess(process.raw(), &mut code) != 0
        };
        // Nobody listening means the launcher is closing.
        let _ = tell.send(known.then_some(code as i32));
    });
    Ok(RestrictedChild {
        pid,
        exit: Some(exit),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::win_access::acl::{self, Entry, Kind, Reach};
    use crate::platform::win_access::{procs, Sid};
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn sids(n: u32) -> (Sid, Sid) {
        (
            Sid::parse("S-1-5-21-11-22-33-7001").unwrap(),
            Sid::parse(&format!("S-1-5-21-11-22-33-{n}")).unwrap(),
        )
    }
    fn system(exe: &str) -> PathBuf {
        PathBuf::from(std::env::var_os("SYSTEMROOT").unwrap())
            .join("System32")
            .join(exe)
    }
    fn env(extra: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        let root = std::env::var_os("SYSTEMROOT").unwrap();
        let mut v = vec![("SYSTEMROOT".into(), root)];
        v.extend(extra.iter().map(|(k, x)| ((*k).into(), (*x).into())));
        v
    }

    /// A console program does not start without a desktop it may use. The one
    /// of a signed-in user admits limited processes, a service's does not: open
    /// that one to the identities of these tests.
    fn let_limited_children_onto_the_desktop() {
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        use windows_sys::Win32::Security::{
            SetUserObjectSecurity, DACL_SECURITY_INFORMATION, LABEL_SECURITY_INFORMATION,
            PSECURITY_DESCRIPTOR,
        };
        use windows_sys::Win32::System::StationsAndDesktops::{
            CloseDesktop, CloseWindowStation, GetProcessWindowStation, GetThreadDesktop,
            GetUserObjectInformationW, OpenDesktopW, OpenWindowStationW, UOI_FLAGS, UOI_NAME,
            USEROBJECTFLAGS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        const WSF_VISIBLE: u32 = 1;
        // READ_CONTROL, WRITE_DAC and WRITE_OWNER: what replacing a list and a
        // label takes.
        const CHANGE: u32 = 0x0002_0000 | 0x0004_0000 | 0x0008_0000;

        fn name_of(object: HANDLE) -> Vec<u16> {
            let mut name = vec![0u16; 256];
            let mut need = 0;
            // SAFETY: a live handle, and a buffer with its size in bytes.
            check(unsafe {
                GetUserObjectInformationW(
                    object,
                    UOI_NAME,
                    name.as_mut_ptr().cast(),
                    512,
                    &mut need,
                )
            })
            .unwrap();
            name
        }

        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let me = crate::platform::win_access::token::current_user().unwrap();
            let (common, _) = sids(0);
            let rules: Vec<u16> = format!(
                "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{me})(A;;GA;;;{common})S:(ML;;NW;;;LW)\0"
            )
            .encode_utf16()
            .collect();
            // SAFETY: the two borrowed handles belong to this process and
            // thread; the opened ones are closed once; every buffer outlives
            // its call; the descriptor is freed after its last use.
            unsafe {
                let station = GetProcessWindowStation();
                let mut flags: USEROBJECTFLAGS = std::mem::zeroed();
                let (size, mut need) = (size_of::<USEROBJECTFLAGS>() as u32, 0);
                check(GetUserObjectInformationW(
                    station,
                    UOI_FLAGS,
                    (&raw mut flags).cast(),
                    size,
                    &mut need,
                ))
                .unwrap();
                if flags.dwFlags & WSF_VISIBLE != 0 {
                    return;
                }
                let desktop = name_of(GetThreadDesktop(GetCurrentThreadId()));
                let station = OpenWindowStationW(name_of(station).as_ptr(), 0, CHANGE);
                assert!(!station.is_null(), "{}", io::Error::last_os_error());
                let desktop = OpenDesktopW(desktop.as_ptr(), 0, 0, CHANGE);
                assert!(!desktop.is_null(), "{}", io::Error::last_os_error());

                let mut list: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
                check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    rules.as_ptr(),
                    SDDL_REVISION_1,
                    &mut list,
                    std::ptr::null_mut(),
                ))
                .unwrap();
                let parts = DACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION;
                for object in [station, desktop] {
                    check(SetUserObjectSecurity(object, &parts, list)).unwrap();
                }
                windows_sys::Win32::Foundation::LocalFree(list);
                CloseDesktop(desktop);
                CloseWindowStation(station);
            }
        });
    }

    struct Run {
        _dir: TempDir,
        log: PathBuf,
        work: PathBuf,
        token: LimitedToken,
        instance: Sid,
    }
    fn setup(n: u32) -> Run {
        let_limited_children_onto_the_desktop();
        let dir = TempDir::new().unwrap();
        let work = dir.path().join("игра folder");
        std::fs::create_dir(&work).unwrap();
        let (common, instance) = sids(n);
        acl::add(
            dir.path(),
            &[Entry {
                kind: Kind::Allow,
                sid: instance.clone(),
                mask: acl::READ,
                flags: acl::ALL_BELOW,
            }],
            Reach::Tree,
        )
        .unwrap();
        Run {
            log: dir.path().join("log"),
            work,
            token: LimitedToken::create(&common, &instance).unwrap(),
            instance,
            _dir: dir,
        }
    }
    impl Run {
        fn start(&self, exe: &str, argv: &[&str], e: &[(&str, &str)]) -> RestrictedChild {
            let log = File::create(&self.log).unwrap();
            let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
            spawn(
                &self.token,
                &system(exe),
                &argv,
                &self.work,
                &env(e),
                &log,
                &log,
            )
            .unwrap()
        }
        fn output(&self) -> String {
            String::from_utf8_lossy(&std::fs::read(&self.log).unwrap()).into_owned()
        }
    }

    #[tokio::test]
    async fn output_exit_code_and_environment_arrive() {
        let r = setup(7101);
        let mut c = r.start(
            "cmd.exe",
            &["/d", "/c", "echo", "%ONLY%-%USERNAME%", "&", "exit", "7"],
            &[("ONLY", "given")],
        );
        assert!(c.id() > 0);
        assert_eq!(c.wait().await, Some(7));
        // USERNAME was not in the list, so the child does not have it.
        assert!(r.output().contains("given-%USERNAME%"), "{}", r.output());
    }

    #[tokio::test]
    async fn a_game_starts_when_the_launcher_runs_as_administrator() {
        let mut r = setup(7104);
        r.token = LimitedToken::create_as_administrator(&sids(7104).0, &r.instance);
        let mut c = r.start("cmd.exe", &["/d", "/c", "exit", "7"], &[]);
        assert_eq!(c.wait().await, Some(7));
    }

    #[tokio::test]
    async fn the_child_is_limited() {
        let r = setup(7102);
        let secret = TempDir::new().unwrap();
        let f = secret.path().join("s.txt");
        std::fs::write(&f, b"passwords").unwrap();
        let mut c = r.start("findstr.exe", &["pass", f.to_str().unwrap()], &[]);
        assert_ne!(c.wait().await, Some(0));
        assert!(!r.output().contains("passwords"));
        // The same command finds it where the instance may read.
        let g = r.work.join("s.txt");
        std::fs::write(&g, b"passwords").unwrap();
        let mut c = r.start("findstr.exe", &["pass", g.to_str().unwrap()], &[]);
        assert_eq!(c.wait().await, Some(0), "{}", r.output());
    }

    #[tokio::test]
    async fn the_running_game_is_found_by_its_identity() {
        let r = setup(7103);
        assert!(!procs::any_process_with(&r.instance).unwrap());
        // ping waits about a second per try; it is started, not reached.
        let mut c = r.start("ping.exe", &["-n", "3", "127.0.0.1"], &[]);
        assert!(procs::any_process_with(&r.instance).unwrap());
        assert!(!procs::any_process_with(&sids(7199).1).unwrap());
        c.wait().await;
        assert!(!procs::any_process_with(&r.instance).unwrap());
    }

    #[test]
    fn arguments_survive_windows_quoting() {
        use windows_sys::Win32::UI::Shell::CommandLineToArgvW;
        let argv: Vec<String> = [
            "plain",
            "",
            "two words",
            r"C:\dir with space\",
            r#"say "hi""#,
            r#"back\"slash"#,
            r"tail\\",
            "кириллица",
            "-Dx=a\tb",
        ]
        .map(String::from)
        .to_vec();
        let line = command_line(Path::new(r"C:\My Java\javaw.exe"), &argv).unwrap();
        // SAFETY: a NUL-terminated line in; `count` NUL-terminated strings out,
        // read before the test ends.
        let back: Vec<String> = unsafe {
            let mut n = 0;
            let p = CommandLineToArgvW(line.as_ptr(), &mut n);
            (0..n as usize)
                .map(|i| {
                    let s = *p.add(i);
                    let len = (0..).take_while(|k| *s.add(*k) != 0).count();
                    String::from_utf16_lossy(std::slice::from_raw_parts(s, len))
                })
                .collect()
        };
        assert_eq!(back[0], r"C:\My Java\javaw.exe");
        assert_eq!(back[1..], argv[..]);
    }

    #[test]
    fn a_nul_in_an_argument_is_refused() {
        assert!(command_line(Path::new("x"), &["a\0b".into()]).is_err());
        assert!(environment_block(&[("A".into(), "b\0c".into())]).is_err());
    }
}
