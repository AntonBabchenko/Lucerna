//! The Windows version as major, minor, build: what Mojang's launch rules
//! compare. Read from the registry, because the version API answers by the
//! program's own manifest. `None` on other systems, and when it cannot be read.

#[cfg(windows)]
pub fn windows() -> Option<[u32; 3]> {
    Some([
        win::dword("CurrentMajorVersionNumber")?,
        win::dword("CurrentMinorVersionNumber")?,
        win::text("CurrentBuildNumber")?.parse().ok()?,
    ])
}

#[cfg(not(windows))]
pub fn windows() -> Option<[u32; 3]> {
    None
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    };

    const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Reads at most `size` bytes of one value into `out`.
    fn get(name: &str, kind: u32, out: *mut core::ffi::c_void, mut size: u32) -> bool {
        let (key, value) = (wide(KEY), wide(name));
        // SAFETY: both strings are NUL-terminated and outlive the call; the
        // callers pass a live buffer of exactly `size` bytes.
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                value.as_ptr(),
                kind,
                std::ptr::null_mut(),
                out,
                &mut size,
            )
        };
        if rc != ERROR_SUCCESS {
            crate::diag!("windows version: cannot read {name}: error {rc}");
        }
        rc == ERROR_SUCCESS
    }

    pub fn dword(name: &str) -> Option<u32> {
        let mut out = 0u32;
        get(name, RRF_RT_REG_DWORD, (&raw mut out).cast(), 4).then_some(out)
    }

    pub fn text(name: &str) -> Option<String> {
        let mut buf = [0u16; 32];
        let size = std::mem::size_of_val(&buf) as u32;
        get(name, RRF_RT_REG_SZ, buf.as_mut_ptr().cast(), size).then(|| {
            let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..len])
        })
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn this_windows_names_its_version() {
        let [major, _, build] = super::windows().expect("a readable version");
        assert!(major >= 10 && build >= 10240, "{major} {build}");
    }
}
