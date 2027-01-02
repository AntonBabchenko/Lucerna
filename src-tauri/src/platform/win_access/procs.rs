//! Is a game with limited access still running? The launcher's own registry
//! forgets on a restart, and a mod may restart the game as a new process. The
//! token does not: every process the game starts carries the instance's
//! identity.

use std::io;

use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, HANDLE};
use windows_sys::Win32::Security::{TokenRestrictedSids, TOKEN_QUERY};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

use super::{token, Owned, Sid};

/// Does any process run with `sid` among its restricting identities?
///
/// `Err` means the list of processes could not be read: the caller must treat
/// that as "yes". A single process that cannot be opened belongs to another
/// user or to Windows, never to a game this user started.
pub fn any_process_with(sid: &Sid) -> io::Result<bool> {
    // SAFETY: plain calls; the snapshot handle is owned at once.
    let snapshot = Owned::new(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) })
        .ok_or_else(io::Error::last_os_error)?;
    // SAFETY: a zeroed entry with its size set, as the API asks.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: a live snapshot and an entry of the declared size.
    let mut more = unsafe { Process32FirstW(snapshot.raw(), &mut entry) };
    while more != 0 {
        if carries(entry.th32ProcessID, sid) {
            return Ok(true);
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.raw(), &mut entry) };
    }
    let end = io::Error::last_os_error();
    if end.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
        Ok(false)
    } else {
        Err(end)
    }
}

fn carries(pid: u32, sid: &Sid) -> bool {
    // SAFETY: plain calls with an out-pointer to a local; both handles are
    // owned at once.
    let token = unsafe {
        let Some(process) = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid))
        else {
            return false;
        };
        let mut raw: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(process.raw(), TOKEN_QUERY, &mut raw) == 0 {
            return false;
        }
        Owned::new(raw)
    };
    let Some(token) = token else { return false };
    match token::query(token.raw(), TokenRestrictedSids) {
        Ok(buf) => token::groups(&buf).iter().any(|(s, _)| s == sid),
        Err(_) => false, // no such list: an ordinary process
    }
}
