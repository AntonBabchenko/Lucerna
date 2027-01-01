//! Access lists and integrity labels of files and folders.
//!
//! Two ways to write a list, and the difference matters. [`Reach::Tree`] goes
//! through `SetNamedSecurityInfoW`, which recalculates the inherited entries of
//! everything below. [`Reach::ThisOnly`] goes through `SetFileSecurityW`, which
//! touches the one object: the only acceptable way to write on a folder of the
//! user's profile, where "everything below" is all their files.

use std::io;
use std::path::Path;

use windows_sys::Win32::Foundation::{
    LocalFree, ERROR_HANDLE_EOF, ERROR_SUCCESS, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
    SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    GetSecurityDescriptorControl, GetSecurityDescriptorDacl, InitializeAcl,
    InitializeSecurityDescriptor, SetFileSecurityW, SetSecurityDescriptorControl,
    SetSecurityDescriptorDacl, ACL, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION,
    INHERITED_ACE, LABEL_SECURITY_INFORMATION, OBJECT_INHERIT_ACE,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SECURITY_DESCRIPTOR,
    SE_DACL_AUTO_INHERITED, SE_DACL_AUTO_INHERIT_REQ, SE_DACL_PROTECTED,
    UNPROTECTED_DACL_SECURITY_INFORMATION,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FindClose, FindFirstFileNameW, FindNextFileNameW, GetFileInformationByHandle,
    GetVolumeInformationW, GetVolumePathNameW, BY_HANDLE_FILE_INFORMATION,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, WRITE_OWNER,
};
use windows_sys::Win32::System::SystemServices::{
    ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE, FILE_PERSISTENT_ACLS,
    SYSTEM_MANDATORY_LABEL_ACE_TYPE, SYSTEM_MANDATORY_LABEL_NO_WRITE_UP,
};

use super::{take_wide, wide, wide_path, Owned, Sid};

/// Read and run files, list folders.
pub const READ: u32 = 0x0012_00A9;
/// What Explorer calls "Modify": read, write, delete; not "change permissions".
pub const MODIFY: u32 = 0x0013_01BF;
pub const FULL: u32 = 0x001F_01FF;
/// List a folder's names and read its attributes: nothing about its files.
pub const LIST: u32 = 0x0012_0081;
pub const DELETE: u32 = 0x0001_0000;
pub const DELETE_CHILD: u32 = 0x0000_0040;
/// Write data, append, write attributes, delete, delete child, change
/// permissions, take ownership.
pub const ANY_CHANGE: u32 = 0x000D_0156;

/// Inherited by files and folders below.
pub const ALL_BELOW: u8 = (OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE) as u8;
/// Only for files directly inside, not for the folder itself or deeper ones.
pub const FILES_INSIDE: u8 = 0x1 | 0x4 | 0x8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Allow,
    Deny,
}

/// One entry to add.
#[derive(Debug, Clone)]
pub struct Entry {
    pub kind: Kind,
    pub sid: Sid,
    pub mask: u32,
    /// `0` for this object only, or [`ALL_BELOW`] / [`FILES_INSIDE`].
    pub flags: u8,
}

impl Entry {
    fn ace(&self) -> Ace {
        let t = match self.kind {
            Kind::Allow => ACCESS_ALLOWED_ACE_TYPE,
            Kind::Deny => ACCESS_DENIED_ACE_TYPE,
        };
        Ace::new(t as u8, self.flags, self.mask, &self.sid)
    }
    fn full(user: &Sid) -> Self {
        Self {
            kind: Kind::Allow,
            sid: user.clone(),
            mask: FULL,
            flags: ALL_BELOW,
        }
    }
}

/// How far a write goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    ThisOnly,
    Tree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label {
    Low,
    Medium,
}

/// One raw entry: type, flags, size, mask, SID.
#[derive(Clone, PartialEq, Eq)]
struct Ace(Vec<u8>);

impl Ace {
    fn new(ace_type: u8, flags: u8, mask: u32, sid: &Sid) -> Self {
        let sid = sid.bytes();
        let size = 8 + sid.len();
        let mut b = vec![ace_type, flags];
        b.extend((size as u16).to_le_bytes());
        b.extend(mask.to_le_bytes());
        b.extend(sid);
        Self(b)
    }
    fn inherited(&self) -> bool {
        u32::from(self.0[1]) & INHERITED_ACE != 0
    }
    /// Plain allow and deny entries carry the SID at byte 8. Object and
    /// callback entries are laid out differently and are never ours.
    fn is_for(&self, sid: &Sid) -> bool {
        let t = u32::from(self.0[0]);
        (t == ACCESS_ALLOWED_ACE_TYPE || t == ACCESS_DENIED_ACE_TYPE)
            && self.0.get(8..8 + sid.bytes().len()) == Some(sid.bytes())
    }
    /// Windows' canonical order: own denies, own allows, then inherited.
    fn rank(&self) -> u8 {
        match (self.inherited(), u32::from(self.0[0])) {
            (true, _) => 2,
            (false, ACCESS_DENIED_ACE_TYPE) => 0,
            (false, _) => 1,
        }
    }
}

struct Dacl {
    aces: Vec<Ace>,
    protected: bool,
}

/// A LocalAlloc'ed security descriptor.
struct Descriptor(PSECURITY_DESCRIPTOR);
impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by the Win32 call that filled it, freed once.
        unsafe { LocalFree(self.0) };
    }
}

fn check(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

fn check_bool(ok: i32) -> io::Result<()> {
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn descriptor(path: &Path, what: u32) -> io::Result<Descriptor> {
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: NUL-terminated path; only the descriptor pointer is requested.
    check(unsafe {
        GetNamedSecurityInfoW(
            wide_path(path).as_ptr(),
            SE_FILE_OBJECT,
            what,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut sd,
        )
    })?;
    Ok(Descriptor(sd))
}

fn parse_dacl(sd: &Descriptor) -> io::Result<Dacl> {
    let (mut present, mut defaulted) = (0, 0);
    let mut acl: *mut ACL = std::ptr::null_mut();
    let (mut control, mut revision) = (0u16, 0u32);
    // SAFETY: a valid descriptor and out-pointers to locals.
    unsafe {
        check_bool(GetSecurityDescriptorDacl(
            sd.0,
            &mut present,
            &mut acl,
            &mut defaulted,
        ))?;
        check_bool(GetSecurityDescriptorControl(
            sd.0,
            &mut control,
            &mut revision,
        ))?;
    }
    if present == 0 || acl.is_null() {
        // "No list" means "everyone may do everything", and writing one would
        // lock people out. Nothing of ours belongs on such an object.
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "it has no access list",
        ));
    }
    let mut aces = Vec::new();
    // SAFETY: `acl` points into the live descriptor; AceCount entries follow
    // the header, each starting with its own size.
    unsafe {
        let mut at = acl.cast::<u8>().add(size_of::<ACL>());
        for _ in 0..(*acl).AceCount {
            let size = usize::from(u16::from_le_bytes([*at.add(2), *at.add(3)]));
            aces.push(Ace(std::slice::from_raw_parts(at, size).to_vec()));
            at = at.add(size);
        }
    }
    Ok(Dacl {
        aces,
        protected: control & SE_DACL_PROTECTED != 0,
    })
}

fn read(path: &Path) -> io::Result<Dacl> {
    parse_dacl(&descriptor(path, DACL_SECURITY_INFORMATION)?)
}

/// An ACL in memory. `u32`s because Windows wants it DWORD-aligned.
fn build_acl(aces: &[Ace]) -> io::Result<Vec<u32>> {
    let size = size_of::<ACL>() + aces.iter().map(|a| a.0.len()).sum::<usize>();
    if size > usize::from(u16::MAX) {
        return Err(io::Error::other("the access list is full"));
    }
    let mut buf = vec![0u32; size.div_ceil(4)];
    let acl = buf.as_mut_ptr().cast::<ACL>();
    // SAFETY: the buffer holds the header plus every entry; each entry is
    // copied right behind the previous one and the count is set to match.
    unsafe {
        // ACL_REVISION_DS covers object entries a foreign list may hold.
        let revision = if aces.iter().any(|a| matches!(a.0[0], 5..=8)) {
            4
        } else {
            2
        };
        check_bool(InitializeAcl(acl, (buf.len() * 4) as u32, revision))?;
        let mut at = acl.cast::<u8>().add(size_of::<ACL>());
        for ace in aces {
            std::ptr::copy_nonoverlapping(ace.0.as_ptr(), at, ace.0.len());
            at = at.add(ace.0.len());
        }
        (*acl).AceCount = aces.len() as u16;
    }
    Ok(buf)
}

fn write(path: &Path, mut dacl: Dacl, reach: Reach) -> io::Result<()> {
    dacl.aces.sort_by_key(Ace::rank); // stable: keeps the order inside a rank
    let acl = build_acl(&dacl.aces)?;
    let target = wide_path(path);
    match reach {
        Reach::Tree => {
            let inherit = if dacl.protected {
                PROTECTED_DACL_SECURITY_INFORMATION
            } else {
                UNPROTECTED_DACL_SECURITY_INFORMATION
            };
            // SAFETY: NUL-terminated path, a valid ACL that outlives the call.
            check(unsafe {
                SetNamedSecurityInfoW(
                    target.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | inherit,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    acl.as_ptr().cast(),
                    std::ptr::null(),
                )
            })
        }
        Reach::ThisOnly => {
            // SAFETY: a zeroed descriptor is initialised first; the ACL and
            // the descriptor outlive the call.
            unsafe {
                let mut sd: SECURITY_DESCRIPTOR = std::mem::zeroed();
                let psd = (&raw mut sd).cast();
                check_bool(InitializeSecurityDescriptor(psd, 1))?;
                check_bool(SetSecurityDescriptorDacl(psd, 1, acl.as_ptr().cast(), 0))?;
                let mut bits = SE_DACL_AUTO_INHERITED | SE_DACL_AUTO_INHERIT_REQ;
                if dacl.protected {
                    bits |= SE_DACL_PROTECTED;
                }
                check_bool(SetSecurityDescriptorControl(psd, bits, bits))?;
                check_bool(SetFileSecurityW(
                    target.as_ptr(),
                    DACL_SECURITY_INFORMATION,
                    psd,
                ))
            }
        }
    }
}

/// The access list as text, for the record and for comparing.
pub fn read_sddl(path: &Path) -> io::Result<String> {
    let sd = descriptor(path, DACL_SECURITY_INFORMATION)?;
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: a valid descriptor in, a LocalAlloc'ed string out.
    unsafe {
        check_bool(ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd.0,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut text,
            std::ptr::null_mut(),
        ))?;
        Ok(take_wide(text))
    }
}

fn parse_sddl(sddl: &str) -> io::Result<Dacl> {
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: NUL-terminated text in, a LocalAlloc'ed descriptor out.
    check_bool(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(sddl).as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        )
    })?;
    parse_dacl(&Descriptor(sd))
}

/// Put back a list read with [`read_sddl`].
#[cfg(test)]
pub fn restore_sddl(path: &Path, sddl: &str, reach: Reach) -> io::Result<()> {
    write(path, parse_sddl(sddl)?, reach)
}

/// Add `entries`, replacing what the same identities had here. Entries of
/// everybody else stay.
pub fn add(path: &Path, entries: &[Entry], reach: Reach) -> io::Result<()> {
    let mut dacl = read(path)?;
    dacl.aces
        .retain(|a| a.inherited() || !entries.iter().any(|e| a.is_for(&e.sid)));
    dacl.aces.extend(entries.iter().map(Entry::ace));
    write(path, dacl, reach)
}

/// Remove the own entries of `sids` here (and so what was inherited from them).
pub fn remove(path: &Path, sids: &[&Sid], reach: Reach) -> io::Result<()> {
    let mut dacl = read(path)?;
    let before = dacl.aces.len();
    dacl.aces
        .retain(|a| a.inherited() || !sids.iter().any(|s| a.is_for(s)));
    if dacl.aces.len() == before {
        return Ok(());
    }
    write(path, dacl, reach)
}

/// Stop inheriting here. What was inherited becomes the folder's own, so the
/// user and the launcher keep the access they had.
pub fn cut_inheritance(path: &Path) -> io::Result<()> {
    let mut dacl = read(path)?;
    for ace in &mut dacl.aces {
        ace.0[1] &= !(INHERITED_ACE as u8);
    }
    dacl.protected = true;
    write(path, dacl, Reach::Tree)
}

/// Undo [`cut_inheritance`]. `before` is the list from before it: what was
/// inherited then is dropped and comes from the parent again. Entries anyone
/// else added or removed since stay that way. Safe to repeat.
pub fn restore_inheritance(path: &Path, before: &str) -> io::Result<()> {
    let before = parse_sddl(before)?;
    if before.protected {
        return Ok(()); // it did not inherit, and the cut changed nothing
    }
    let own = |aces: &[Ace], ace: &Ace| aces.iter().filter(|a| *a == ace).count();
    let mut dacl = read(path)?;
    for mut ace in before.aces.iter().filter(|a| a.inherited()).cloned() {
        ace.0[1] &= !(INHERITED_ACE as u8);
        // An entry of the folder's own may have said the same.
        if own(&dacl.aces, &ace) > own(&before.aces, &ace) {
            if let Some(at) = dacl.aces.iter().position(|a| *a == ace) {
                dacl.aces.remove(at);
            }
        }
    }
    dacl.protected = false;
    write(path, dacl, Reach::Tree)
}

/// Take the parent's entries again: for something moved in by a rename, which
/// keeps the list of the place it came from.
pub fn reinherit(path: &Path) -> io::Result<()> {
    let mut dacl = read(path)?;
    dacl.protected = false;
    write(path, dacl, Reach::Tree)
}

/// Are exactly `entries` what these identities have here as own entries?
pub fn holds(path: &Path, entries: &[Entry]) -> io::Result<bool> {
    let own: Vec<Ace> = read(path)?
        .aces
        .into_iter()
        .filter(|a| !a.inherited() && entries.iter().any(|e| a.is_for(&e.sid)))
        .collect();
    let want: Vec<Ace> = entries.iter().map(Entry::ace).collect();
    Ok(own.len() == want.len() && want.iter().all(|w| own.contains(w)))
}

/// Give `user` full control here and below, beside what they have. `false`:
/// they had it already.
pub fn add_full(path: &Path, user: &Sid) -> io::Result<bool> {
    let mut dacl = read(path)?;
    let full = Entry::full(user).ace();
    if dacl.aces.contains(&full) {
        return Ok(false);
    }
    dacl.aces.push(full);
    write(path, dacl, Reach::Tree)?;
    Ok(true)
}

/// Take back what [`add_full`] gave.
pub fn remove_full(path: &Path, user: &Sid) -> io::Result<()> {
    let mut dacl = read(path)?;
    let full = Entry::full(user).ace();
    dacl.aces.retain(|a| *a != full);
    write(path, dacl, Reach::Tree)
}

/// Does this object's list name `sid`, as its own or inherited?
pub fn names(path: &Path, sid: &Sid) -> io::Result<bool> {
    Ok(read(path)?.aces.iter().any(|a| a.is_for(sid)))
}

/// Set the integrity label, for this object and what is below.
pub fn set_label(path: &Path, label: Label) -> io::Result<()> {
    let sid = Sid::parse(match label {
        Label::Low => "S-1-16-4096",
        Label::Medium => "S-1-16-8192",
    })?;
    let ace = Ace::new(
        SYSTEM_MANDATORY_LABEL_ACE_TYPE as u8,
        if path.is_dir() { ALL_BELOW } else { 0 },
        SYSTEM_MANDATORY_LABEL_NO_WRITE_UP,
        &sid,
    );
    write_label(path, &[ace])
}

/// Remove the label: back to the default, Medium.
pub fn clear_label(path: &Path) -> io::Result<()> {
    write_label(path, &[])
}

fn write_label(path: &Path, aces: &[Ace]) -> io::Result<()> {
    let acl = build_acl(aces)?;
    // SAFETY: NUL-terminated path, a valid ACL that outlives the call.
    check(unsafe {
        SetNamedSecurityInfoW(
            wide_path(path).as_ptr(),
            SE_FILE_OBJECT,
            LABEL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
            acl.as_ptr().cast(),
        )
    })
}

/// Is this marked Low, so that a limited game may change it?
pub fn is_low(path: &Path) -> io::Result<bool> {
    let sd = descriptor(path, LABEL_SECURITY_INFORMATION)?;
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: a valid descriptor in, a LocalAlloc'ed string out.
    unsafe {
        check_bool(ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd.0,
            SDDL_REVISION_1,
            LABEL_SECURITY_INFORMATION,
            &mut text,
            std::ptr::null_mut(),
        ))?;
        // `S:(ML;OICI;NW;;;LW)`, or nothing when there is no label.
        Ok(take_wide(text).contains(";;;LW)"))
    }
}

fn open(path: &Path, access: u32) -> io::Result<Owned> {
    // SAFETY: NUL-terminated path; the returned handle is owned at once.
    let h = unsafe {
        CreateFileW(
            wide_path(path).as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    Owned::new(h).ok_or_else(io::Error::last_os_error)
}

/// May this user set a label here? Windows asks for "take ownership", which
/// "Modify" does not include.
pub fn may_label(path: &Path) -> io::Result<bool> {
    match open(path, WRITE_OWNER) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(false),
        Err(e) => Err(e),
    }
}

/// How many names this file has. More than one: a hard link.
pub fn link_count(path: &Path) -> io::Result<u32> {
    let h = open(path, FILE_READ_ATTRIBUTES)?;
    // SAFETY: a live handle and a zeroed plain struct to fill.
    unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        check_bool(GetFileInformationByHandle(h.raw(), &mut info))?;
        Ok(info.nNumberOfLinks)
    }
}

/// The other names of a hard-linked file, as full paths.
pub fn names_of(path: &Path) -> io::Result<Vec<std::path::PathBuf>> {
    use std::os::windows::ffi::OsStringExt;
    let drive = match path.components().next() {
        Some(std::path::Component::Prefix(p)) => std::path::PathBuf::from(p.as_os_str()),
        _ => return Err(io::Error::other("not an absolute path")),
    };
    let mut out = Vec::new();
    let mut buf = vec![0u16; 32_768];
    // SAFETY: the buffer and its length match in every call; the search handle
    // is closed with the call made for it, on every way out of the loop.
    unsafe {
        let mut len = buf.len() as u32;
        let find = FindFirstFileNameW(wide_path(path).as_ptr(), 0, &mut len, buf.as_mut_ptr());
        if find == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let end = loop {
            // `\dir\file`, relative to the volume; `len` counts the NUL.
            let name = std::ffi::OsString::from_wide(&buf[..(len as usize).saturating_sub(1)]);
            let mut full = drive.as_os_str().to_os_string();
            full.push(name);
            out.push(full.into());
            len = buf.len() as u32;
            if FindNextFileNameW(find, &mut len, buf.as_mut_ptr()) == 0 {
                break io::Error::last_os_error();
            }
        };
        FindClose(find);
        if end.raw_os_error() == Some(ERROR_HANDLE_EOF as i32) {
            Ok(out)
        } else {
            Err(end)
        }
    }
}

/// Does the disk keep access lists at all? exFAT and FAT32 do not.
pub fn disk_keeps_lists(path: &Path) -> io::Result<bool> {
    let mut volume = [0u16; 1024];
    let mut flags = 0u32;
    // SAFETY: buffers and lengths match; unused outputs are null.
    unsafe {
        check_bool(GetVolumePathNameW(
            wide_path(path).as_ptr(),
            volume.as_mut_ptr(),
            volume.len() as u32,
        ))?;
        check_bool(GetVolumeInformationW(
            volume.as_ptr(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut flags,
            std::ptr::null_mut(),
            0,
        ))?;
    }
    Ok(flags & FILE_PERSISTENT_ACLS != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn a() -> Sid {
        Sid::parse("S-1-5-21-11-22-33-7001").unwrap()
    }
    fn b() -> Sid {
        Sid::parse("S-1-5-21-11-22-33-7002").unwrap()
    }
    fn allow(sid: &Sid, mask: u32, flags: u8) -> Entry {
        Entry {
            kind: Kind::Allow,
            sid: sid.clone(),
            mask,
            flags,
        }
    }

    #[test]
    fn tree_entry_reaches_existing_and_new_files() {
        let d = TempDir::new().unwrap();
        let sub = d.path().join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("old"), b"x").unwrap();
        add(d.path(), &[allow(&a(), READ, ALL_BELOW)], Reach::Tree).unwrap();
        fs::write(sub.join("new"), b"x").unwrap();
        for p in [sub.join("old"), sub.join("new"), sub.clone()] {
            assert!(names(&p, &a()).unwrap(), "{}", p.display());
            assert!(!names(&p, &b()).unwrap());
        }
    }

    // The reason `Reach::ThisOnly` exists: on a profile folder the usual call
    // would rewrite the list of every file the user has.
    #[test]
    fn this_only_entry_leaves_everything_below_untouched() {
        let d = TempDir::new().unwrap();
        let from = d.path().join("from");
        let to = d.path().join("to");
        fs::create_dir(&from).unwrap();
        fs::create_dir(&to).unwrap();
        add(&from, &[allow(&b(), READ, ALL_BELOW)], Reach::Tree).unwrap();
        fs::write(from.join("f"), b"x").unwrap();
        // Moved by rename: it keeps an inherited entry `to` does not give.
        fs::rename(from.join("f"), to.join("f")).unwrap();
        let before = read_sddl(&to.join("f")).unwrap();
        assert!(names(&to.join("f"), &b()).unwrap(), "the setup holds");

        add(&to, &[allow(&a(), LIST, 0)], Reach::ThisOnly).unwrap();
        assert!(names(&to, &a()).unwrap());
        assert_eq!(read_sddl(&to.join("f")).unwrap(), before);
    }

    #[test]
    fn remove_restores_the_list() {
        for (reach, flags) in [(Reach::Tree, ALL_BELOW), (Reach::ThisOnly, 0)] {
            let d = TempDir::new().unwrap();
            fs::write(d.path().join("f"), b"x").unwrap();
            let before = (
                read_sddl(d.path()).unwrap(),
                read_sddl(&d.path().join("f")).unwrap(),
            );
            add(
                d.path(),
                &[allow(&a(), READ, flags), allow(&b(), MODIFY, flags)],
                reach,
            )
            .unwrap();
            assert_ne!(read_sddl(d.path()).unwrap(), before.0);
            remove(d.path(), &[&a(), &b()], reach).unwrap();
            assert_eq!(read_sddl(d.path()).unwrap(), before.0, "{reach:?}");
            assert_eq!(read_sddl(&d.path().join("f")).unwrap(), before.1);
        }
    }

    #[test]
    fn adding_twice_equals_once() {
        let d = TempDir::new().unwrap();
        let e = [allow(&a(), READ, ALL_BELOW)];
        add(d.path(), &e, Reach::Tree).unwrap();
        let once = read_sddl(d.path()).unwrap();
        add(d.path(), &e, Reach::Tree).unwrap();
        assert_eq!(read_sddl(d.path()).unwrap(), once);
    }

    #[test]
    fn cut_keeps_the_user_able_to_write_and_stops_the_parent() {
        let d = TempDir::new().unwrap();
        let mods = d.path().join("mods");
        fs::create_dir(&mods).unwrap();
        fs::write(mods.join("m.jar"), b"x").unwrap();
        let before = read_sddl(&mods).unwrap();
        cut_inheritance(&mods).unwrap();
        add(d.path(), &[allow(&a(), MODIFY, ALL_BELOW)], Reach::Tree).unwrap();
        assert!(!names(&mods, &a()).unwrap());
        assert!(!names(&mods.join("m.jar"), &a()).unwrap());
        fs::write(mods.join("n.jar"), b"x").unwrap();
        fs::remove_file(mods.join("m.jar")).unwrap();

        remove(d.path(), &[&a()], Reach::Tree).unwrap();
        restore_sddl(&mods, &before, Reach::Tree).unwrap();
        assert_eq!(read_sddl(&mods).unwrap(), before);
    }

    #[test]
    fn reinherit_repairs_what_was_renamed_in() {
        let d = TempDir::new().unwrap();
        let (out, inn) = (d.path().join("out"), d.path().join("in"));
        fs::create_dir(&out).unwrap();
        fs::create_dir(&inn).unwrap();
        add(&inn, &[allow(&a(), MODIFY, ALL_BELOW)], Reach::Tree).unwrap();
        fs::create_dir(out.join("world")).unwrap();
        fs::write(out.join("world/level.dat"), b"x").unwrap();
        fs::rename(out.join("world"), inn.join("world")).unwrap();
        assert!(!names(&inn.join("world/level.dat"), &a()).unwrap());
        reinherit(&inn.join("world")).unwrap();
        assert!(names(&inn.join("world/level.dat"), &a()).unwrap());
    }

    // A world moved in by rename carries no label: clearing what it has must
    // give it the one of the folder it is in now.
    #[test]
    fn clearing_a_label_takes_the_parents() {
        let d = TempDir::new().unwrap();
        let (out, inn) = (d.path().join("out"), d.path().join("in"));
        fs::create_dir(&inn).unwrap();
        fs::create_dir_all(out.join("world")).unwrap();
        fs::write(out.join("world/level.dat"), b"x").unwrap();
        set_label(&inn, Label::Low).unwrap();
        fs::rename(out.join("world"), inn.join("world")).unwrap();
        assert!(!is_low(&inn.join("world/level.dat")).unwrap());
        clear_label(&inn.join("world")).unwrap();
        assert!(is_low(&inn.join("world")).unwrap());
        assert!(is_low(&inn.join("world/level.dat")).unwrap());
    }

    #[test]
    fn full_control_is_given_and_taken_back() {
        let d = TempDir::new().unwrap();
        let before = read_sddl(d.path()).unwrap();
        assert!(add_full(d.path(), &a()).unwrap());
        assert!(!add_full(d.path(), &a()).unwrap());
        remove_full(d.path(), &a()).unwrap();
        assert_eq!(read_sddl(d.path()).unwrap(), before);
    }

    #[test]
    fn low_label_reaches_what_is_below_and_clears() {
        let d = TempDir::new().unwrap();
        let sub = d.path().join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("old"), b"x").unwrap();
        set_label(d.path(), Label::Low).unwrap();
        fs::write(sub.join("new"), b"x").unwrap();
        for f in ["old", "new"] {
            assert!(is_low(&sub.join(f)).unwrap(), "{f}");
        }
        clear_label(d.path()).unwrap();
        for f in ["old", "new"] {
            assert!(!is_low(&sub.join(f)).unwrap(), "{f}");
        }
    }

    #[test]
    fn counts_hard_links() {
        let d = TempDir::new().unwrap();
        let f = d.path().join("f");
        fs::write(&f, b"x").unwrap();
        assert_eq!(link_count(&f).unwrap(), 1);
        fs::hard_link(&f, d.path().join("g")).unwrap();
        assert_eq!(link_count(&f).unwrap(), 2);
        let mut names = names_of(&f).unwrap();
        names.sort();
        assert_eq!(names.len(), 2);
        assert!(names[1].ends_with("g"), "{names:?}");
        assert!(names.iter().all(|n| n.exists()), "{names:?}");
    }

    #[test]
    fn a_deep_path_past_max_path_works() {
        let d = TempDir::new().unwrap();
        let mut p = d.path().to_path_buf();
        for _ in 0..12 {
            p.push("a-folder-name-of-thirty-chars-x");
        }
        fs::create_dir_all(&p).unwrap();
        add(d.path(), &[allow(&a(), READ, ALL_BELOW)], Reach::Tree).unwrap();
        assert!(names(&p, &a()).unwrap());
    }

    #[test]
    fn the_temp_disk_keeps_lists() {
        assert!(disk_keeps_lists(&std::env::temp_dir()).unwrap());
    }
}
