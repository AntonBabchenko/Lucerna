//! Windows access control for a game started with limited file access
//! (`crate::isolation`): access lists and integrity labels on files
//! ([`acl`]), the limited token the game runs with ([`token`]) and the
//! question "does a process with that token still run" ([`procs`]).
//!
//! Every call that reads or changes an access list, a label or a token lives
//! here; the decisions (who gets what, in which order) live in `isolation`.
//! Enforced by `tests/structural_platform_chokepoint.rs`.

pub mod acl;
pub mod procs;
pub mod token;

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSidToSidW};
use windows_sys::Win32::Security::{EqualSid, GetLengthSid, PSID};

/// NUL-terminated UTF-16.
pub(crate) fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

/// A path for the Win32 security calls. Absolute paths get the `\\?\` prefix:
/// without it a file deep in a pack stops at MAX_PATH.
pub(crate) fn wide_path(path: &Path) -> Vec<u16> {
    let text: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .map(|c| {
            if c == u16::from(b'/') {
                u16::from(b'\\')
            } else {
                c
            }
        })
        .collect();
    let starts = |p: &str| text.starts_with(&p.encode_utf16().collect::<Vec<_>>());
    let mut out: Vec<u16> = Vec::with_capacity(text.len() + 9);
    if starts(r"\\?\") || starts(r"\\.\") || !path.is_absolute() {
        out.extend(&text);
    } else if starts(r"\\") {
        out.extend(r"\\?\UNC".encode_utf16());
        out.extend(&text[1..]);
    } else {
        out.extend(r"\\?\".encode_utf16());
        out.extend(&text);
    }
    out.push(0);
    out
}

/// A security identifier, as the bytes Windows compares.
#[derive(Clone)]
pub struct Sid(Vec<u32>);

impl Sid {
    /// From the `S-1-…` form.
    pub fn parse(text: &str) -> io::Result<Self> {
        let mut raw: PSID = std::ptr::null_mut();
        // SAFETY: `wide` is NUL-terminated and outlives the call; on success
        // Windows returns a LocalAlloc'ed SID, freed below.
        if unsafe { ConvertStringSidToSidW(wide(text).as_ptr(), &mut raw) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is the valid SID from the successful call above.
        let sid = unsafe { Self::copy_from(raw) };
        // SAFETY: allocated by ConvertStringSidToSidW, freed exactly once.
        unsafe { LocalFree(raw) };
        Ok(sid)
    }

    /// # Safety
    /// `raw` must point to a valid SID.
    pub(crate) unsafe fn copy_from(raw: PSID) -> Self {
        // SAFETY: the caller guarantees a valid SID, so its length is readable
        // and that many bytes may be copied. The buffer is u32s because a SID
        // is DWORD-aligned.
        unsafe {
            let len = GetLengthSid(raw) as usize;
            let mut buf = vec![0u32; len.div_ceil(4)];
            std::ptr::copy_nonoverlapping(raw.cast::<u8>(), buf.as_mut_ptr().cast(), len);
            Self(buf)
        }
    }

    pub(crate) fn as_psid(&self) -> PSID {
        self.0.as_ptr() as PSID
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        // SAFETY: the buffer holds a valid SID of GetLengthSid bytes, which
        // never exceeds the buffer it was copied into.
        unsafe {
            let len = GetLengthSid(self.as_psid()) as usize;
            std::slice::from_raw_parts(self.0.as_ptr().cast(), len)
        }
    }
}

impl PartialEq for Sid {
    fn eq(&self, other: &Self) -> bool {
        // SAFETY: both are valid SIDs for the lifetime of the borrow.
        unsafe { EqualSid(self.as_psid(), other.as_psid()) != 0 }
    }
}
impl Eq for Sid {}

impl std::fmt::Display for Sid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut text: *mut u16 = std::ptr::null_mut();
        // SAFETY: a valid SID in, a LocalAlloc'ed NUL-terminated string out.
        unsafe {
            if ConvertSidToStringSidW(self.as_psid(), &mut text) == 0 {
                return f.write_str("S-?");
            }
            let s = take_wide(text);
            f.write_str(&s)
        }
    }
}

impl std::fmt::Debug for Sid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

/// Copy and free a LocalAlloc'ed NUL-terminated string.
///
/// # Safety
/// `text` must be such a string, and is not used afterwards.
pub(crate) unsafe fn take_wide(text: *mut u16) -> String {
    // SAFETY: NUL-terminated per the contract, so the scan stays inside it.
    unsafe {
        let len = (0..).take_while(|i| *text.add(*i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        s
    }
}

/// An owned kernel handle, closed on drop.
pub(crate) struct Owned(HANDLE);

// SAFETY: a kernel handle is a process-wide number; using or closing it from
// another thread is allowed.
unsafe impl Send for Owned {}
// SAFETY: as above; the wrapper exposes no interior mutation.
unsafe impl Sync for Owned {}

impl Owned {
    /// `None` for the two "no handle" values.
    pub(crate) fn new(raw: HANDLE) -> Option<Self> {
        (!raw.is_null() && raw != INVALID_HANDLE_VALUE).then_some(Self(raw))
    }
    pub(crate) fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: owned by this value and closed exactly once.
        unsafe { CloseHandle(self.0) };
    }
}
