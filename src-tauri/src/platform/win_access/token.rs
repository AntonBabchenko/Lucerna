//! The token a game with limited file access runs with.
//!
//! Windows checks such a process twice: as the user, and as one of the
//! restricting identities below. Both must be allowed. So a file the user may
//! read stays closed unless Everyone, Users or one of Lucerna's two identities
//! may read it too — and nothing in the user's profile is open to those.

use std::io;

use windows_sys::Win32::Foundation::{GENERIC_ALL, HANDLE};
use windows_sys::Win32::Security::Authorization::{
    SetEntriesInAclW, EXPLICIT_ACCESS_W, GRANT_ACCESS, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN,
};
use windows_sys::Win32::Security::{
    CreateRestrictedToken, GetTokenInformation, ImpersonateLoggedOnUser, RevertToSelf,
    SetTokenInformation, TokenDefaultDacl, TokenGroups, TokenIntegrityLevel, TokenLogonSid,
    TokenPrivileges, TokenRestrictedSids, TokenUser, ACL, DISABLE_MAX_PRIVILEGE, NO_INHERITANCE,
    SID_AND_ATTRIBUTES, TOKEN_ALL_ACCESS, TOKEN_DEFAULT_DACL, TOKEN_GROUPS,
    TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL, TOKEN_PRIVILEGES, TOKEN_USER,
};
use windows_sys::Win32::System::SystemServices::{SE_GROUP_INTEGRITY, SE_GROUP_USE_FOR_DENY_ONLY};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use super::{Owned, Sid};

const EVERYONE: &str = "S-1-1-0";
const USERS: &str = "S-1-5-32-545";
const RESTRICTED: &str = "S-1-5-12";
const ADMINISTRATORS: &str = "S-1-5-32-544";
const LOW: &str = "S-1-16-4096";

pub struct LimitedToken(Owned);

fn check(ok: i32) -> io::Result<()> {
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// One variable-sized answer of `GetTokenInformation`, in a buffer aligned
/// for every struct it may hold.
pub(super) fn query(token: HANDLE, what: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<u64>> {
    let mut len = 0u32;
    // SAFETY: the sizing call writes only `len`; the second call gets a buffer
    // of at least that many bytes.
    unsafe {
        GetTokenInformation(token, what, std::ptr::null_mut(), 0, &mut len);
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        check(GetTokenInformation(
            token,
            what,
            buf.as_mut_ptr().cast(),
            len,
            &mut len,
        ))?;
        Ok(buf)
    }
}

/// The identities of a `TOKEN_GROUPS` answer, with their attributes.
pub(super) fn groups(buf: &[u64]) -> Vec<(Sid, u32)> {
    // SAFETY: `buf` is a TOKEN_GROUPS answer of `query`: a count, then that
    // many entries whose SIDs point into the same buffer.
    unsafe {
        let g = buf.as_ptr().cast::<TOKEN_GROUPS>();
        let first = (&raw const (*g).Groups).cast::<SID_AND_ATTRIBUTES>();
        (0..(*g).GroupCount as usize)
            .map(|i| {
                let e = &*first.add(i);
                (Sid::copy_from(e.Sid), e.Attributes)
            })
            .collect()
    }
}

fn own_token() -> io::Result<Owned> {
    let mut raw: HANDLE = std::ptr::null_mut();
    // SAFETY: the pseudo-handle of this process and an out-pointer to a local.
    unsafe {
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ALL_ACCESS,
            &mut raw,
        ))?;
    }
    Owned::new(raw).ok_or_else(io::Error::last_os_error)
}

/// The user this process runs as.
pub fn current_user() -> io::Result<Sid> {
    user_of(own_token()?.raw())
}

fn user_of(token: HANDLE) -> io::Result<Sid> {
    let buf = query(token, TokenUser)?;
    // SAFETY: a TOKEN_USER answer whose SID points into `buf`.
    Ok(unsafe { Sid::copy_from((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid) })
}

fn restricting(me: &Owned, common: &Sid, instance: &Sid) -> io::Result<Vec<Sid>> {
    let logon = groups(&query(me.raw(), TokenLogonSid)?)
        .into_iter()
        .next()
        .ok_or_else(|| io::Error::other("this session has no logon identity"))?
        .0;
    Ok(vec![
        Sid::parse(EVERYONE)?,
        Sid::parse(USERS)?,
        Sid::parse(RESTRICTED)?,
        logon,
        common.clone(),
        instance.clone(),
    ])
}

impl LimitedToken {
    pub fn create(common: &Sid, instance: &Sid) -> io::Result<Self> {
        let me = own_token()?;
        let sids = restricting(&me, common, instance)?;
        let restrict: Vec<_> = sids
            .iter()
            .map(|s| SID_AND_ATTRIBUTES {
                Sid: s.as_psid(),
                Attributes: 0,
            })
            .collect();
        let admins = Sid::parse(ADMINISTRATORS)?;
        let deny = [SID_AND_ATTRIBUTES {
            Sid: admins.as_psid(),
            Attributes: 0,
        }];
        let mut raw: HANDLE = std::ptr::null_mut();
        // SAFETY: the arrays and the SIDs they point to outlive the call.
        unsafe {
            check(CreateRestrictedToken(
                me.raw(),
                DISABLE_MAX_PRIVILEGE,
                deny.len() as u32,
                deny.as_ptr(),
                0,
                std::ptr::null(),
                restrict.len() as u32,
                restrict.as_ptr(),
                &mut raw,
            ))?;
        }
        let token = Self(Owned::new(raw).ok_or_else(io::Error::last_os_error)?);
        token.open_own_objects(instance)?;
        token.lower()?;
        Ok(token)
    }

    /// What the game creates without naming an access list (events, sections,
    /// its own threads) must be reachable by the game itself, in both of
    /// Windows' checks. The user is named too: a launcher that runs as
    /// administrator gives such objects to Administrators, which the game is
    /// not, and the game would end before its first instruction.
    fn open_own_objects(&self, instance: &Sid) -> io::Result<()> {
        let current = query(self.0.raw(), TokenDefaultDacl)?;
        let user = user_of(self.0.raw())?;
        // SAFETY: a zeroed trustee is valid; `current` and the SIDs outlive the
        // calls; the merged list is freed once after it was copied in.
        unsafe {
            let grants = [instance, &user].map(|sid| {
                let mut grant: EXPLICIT_ACCESS_W = std::mem::zeroed();
                grant.grfAccessPermissions = GENERIC_ALL;
                grant.grfAccessMode = GRANT_ACCESS;
                grant.grfInheritance = NO_INHERITANCE;
                grant.Trustee.TrusteeForm = TRUSTEE_IS_SID;
                grant.Trustee.TrusteeType = TRUSTEE_IS_UNKNOWN;
                grant.Trustee.ptstrName = sid.as_psid().cast();
                grant
            });
            let old = (*current.as_ptr().cast::<TOKEN_DEFAULT_DACL>()).DefaultDacl;
            let mut merged: *mut ACL = std::ptr::null_mut();
            let code = SetEntriesInAclW(grants.len() as u32, grants.as_ptr(), old, &mut merged);
            if code != 0 {
                return Err(io::Error::from_raw_os_error(code as i32));
            }
            let value = TOKEN_DEFAULT_DACL {
                DefaultDacl: merged,
            };
            let set = check(SetTokenInformation(
                self.0.raw(),
                TokenDefaultDacl,
                (&raw const value).cast(),
                size_of_val(&value) as u32,
            ));
            windows_sys::Win32::Foundation::LocalFree(merged.cast());
            set
        }
    }

    fn lower(&self) -> io::Result<()> {
        let low = Sid::parse(LOW)?;
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: low.as_psid(),
                Attributes: SE_GROUP_INTEGRITY as u32,
            },
        };
        // SAFETY: the label and its SID outlive the call.
        check(unsafe {
            SetTokenInformation(
                self.0.raw(),
                TokenIntegrityLevel,
                (&raw const label).cast(),
                size_of_val(&label) as u32,
            )
        })
    }

    pub(crate) fn raw(&self) -> HANDLE {
        self.0.raw()
    }

    /// As `create` in a launcher that runs as administrator: what its
    /// processes create belongs to Administrators, and the user is not named.
    #[cfg(test)]
    pub(crate) fn create_as_administrator(common: &Sid, instance: &Sid) -> Self {
        let token = Self::create(common, instance).unwrap();
        token.set_default_list("D:(A;;GA;;;BA)(A;;GA;;;SY)");
        token.open_own_objects(instance).unwrap();
        token
    }

    #[cfg(test)]
    fn set_default_list(&self, sddl: &str) {
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        let sddl: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
        let mut sd = std::ptr::null_mut();
        let (mut present, mut defaulted) = (0, 0);
        let mut value = TOKEN_DEFAULT_DACL {
            DefaultDacl: std::ptr::null_mut(),
        };
        // SAFETY: out-pointers to locals; the list points into the descriptor,
        // which is freed after Windows copied the list.
        unsafe {
            check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                std::ptr::null_mut(),
            ))
            .unwrap();
            check(windows_sys::Win32::Security::GetSecurityDescriptorDacl(
                sd,
                &mut present,
                &mut value.DefaultDacl,
                &mut defaulted,
            ))
            .unwrap();
            check(SetTokenInformation(
                self.0.raw(),
                TokenDefaultDacl,
                (&raw const value).cast(),
                size_of_val(&value) as u32,
            ))
            .unwrap();
            windows_sys::Win32::Foundation::LocalFree(sd);
        }
    }

    /// Read the token back: is it limited the way it was asked to be?
    pub fn verify(&self, common: &Sid, instance: &Sid) -> Result<(), String> {
        verify_raw(self.0.raw(), common, instance)
    }

    /// Run `work` with this token's rights, on a thread of its own that ends
    /// with it: the caller's thread never carries them, not even after a panic.
    pub fn act_as<T: Send>(&self, work: impl FnOnce() -> T + Send) -> io::Result<T> {
        std::thread::scope(|s| {
            let done = s
                .spawn(|| {
                    // SAFETY: a live token; it applies to this thread only.
                    check(unsafe { ImpersonateLoggedOnUser(self.0.raw()) })?;
                    let out = work();
                    // SAFETY: undoes the call above on the same thread.
                    check(unsafe { RevertToSelf() })?;
                    Ok(out)
                })
                .join();
            match done {
                Ok(out) => out,
                Err(_) => Err(io::Error::other("the check with limited access stopped")),
            }
        })
    }
}

fn verify_raw(token: HANDLE, common: &Sid, instance: &Sid) -> Result<(), String> {
    let io = |e: io::Error| e.to_string();
    let level = query(token, TokenIntegrityLevel).map_err(io)?;
    // SAFETY: a TOKEN_MANDATORY_LABEL answer whose SID points into `level`.
    let level =
        unsafe { Sid::copy_from((*level.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid) };
    if level != Sid::parse(LOW).map_err(io)? {
        return Err(format!("integrity is {level}"));
    }

    let want = restricting(&own_token().map_err(io)?, common, instance).map_err(io)?;
    let have: Vec<Sid> = groups(&query(token, TokenRestrictedSids).map_err(io)?)
        .into_iter()
        .map(|g| g.0)
        .collect();
    if !have.iter().all(|h| want.contains(h)) || !want.iter().all(|w| have.contains(w)) {
        return Err(format!("restricted by {have:?}"));
    }

    let admins = Sid::parse(ADMINISTRATORS).map_err(io)?;
    let member = groups(&query(token, TokenGroups).map_err(io)?)
        .into_iter()
        .any(|(s, a)| s == admins && a & SE_GROUP_USE_FOR_DENY_ONLY as u32 == 0);
    if member {
        return Err("it still has administrator rights".into());
    }

    let privileges = query(token, TokenPrivileges).map_err(io)?;
    // SAFETY: a TOKEN_PRIVILEGES answer starts with its count.
    let count = unsafe { (*privileges.as_ptr().cast::<TOKEN_PRIVILEGES>()).PrivilegeCount };
    // The one that stays is "bypass traverse checking", which every user has.
    if count > 1 {
        return Err(format!("it keeps {count} privileges"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::acl::{self, Entry, Kind, Label, Reach};
    use super::*;
    use std::fs;
    use std::io::ErrorKind::PermissionDenied;
    use std::path::Path;
    use tempfile::TempDir;

    fn common() -> Sid {
        Sid::parse("S-1-5-21-11-22-33-7001").unwrap()
    }
    fn instance() -> Sid {
        Sid::parse("S-1-5-21-11-22-33-7002").unwrap()
    }
    fn entry(kind: Kind, sid: Sid, mask: u32, flags: u8) -> Entry {
        Entry {
            kind,
            sid,
            mask,
            flags,
        }
    }
    fn everyone_full(path: &Path) {
        let sid = Sid::parse(EVERYONE).unwrap();
        acl::add(
            path,
            &[entry(Kind::Allow, sid, acl::FULL, acl::ALL_BELOW)],
            Reach::Tree,
        )
        .unwrap();
    }
    fn refused<T>(r: io::Result<T>) -> bool {
        matches!(r, Err(e) if e.kind() == PermissionDenied)
    }
    fn token() -> LimitedToken {
        LimitedToken::create(&common(), &instance()).unwrap()
    }

    // A temp folder is in the user's profile: nobody but the user may read it.
    #[test]
    fn a_profile_file_is_refused_until_granted() {
        let d = TempDir::new().unwrap();
        let f = d.path().join("secret");
        fs::write(&f, b"s").unwrap();
        let t = token();
        assert!(refused(t.act_as(|| fs::read(&f)).unwrap()));
        assert_eq!(fs::read(&f).unwrap(), b"s", "the user still reads it");
        acl::add(
            d.path(),
            &[entry(Kind::Allow, common(), acl::READ, acl::ALL_BELOW)],
            Reach::Tree,
        )
        .unwrap();
        assert_eq!(t.act_as(|| fs::read(&f)).unwrap().unwrap(), b"s");
        assert!(refused(t.act_as(|| fs::write(&f, b"x")).unwrap()));
    }

    /// The layout `isolation` writes: a writable tree with a closed `mods`.
    fn game(root: &Path) -> std::path::PathBuf {
        let mc = root.join(".minecraft");
        let mods = mc.join("mods");
        fs::create_dir_all(&mods).unwrap();
        fs::write(mods.join("a.jar"), b"a").unwrap();
        acl::cut_inheritance(&mods).unwrap();
        acl::add(
            &mods,
            &[
                entry(Kind::Deny, common(), acl::ANY_CHANGE, acl::ALL_BELOW),
                entry(Kind::Allow, common(), acl::READ, acl::ALL_BELOW),
            ],
            Reach::Tree,
        )
        .unwrap();
        acl::add(
            &mc,
            &[
                entry(Kind::Deny, instance(), acl::DELETE | acl::DELETE_CHILD, 0),
                entry(Kind::Allow, instance(), acl::MODIFY, acl::ALL_BELOW),
            ],
            Reach::Tree,
        )
        .unwrap();
        acl::set_label(&mc, Label::Low).unwrap();
        acl::set_label(&mods, Label::Medium).unwrap();
        mc
    }

    fn mods_hold(mc: &Path) {
        let mods = mc.join("mods");
        let away = mc.join("away");
        token()
            .act_as(|| {
                assert_eq!(fs::read(mods.join("a.jar")).unwrap(), b"a");
                assert!(refused(fs::write(mods.join("a.jar"), b"x")), "overwrite");
                assert!(refused(fs::write(mods.join("b.jar"), b"x")), "add");
                assert!(refused(fs::remove_file(mods.join("a.jar"))), "delete");
                assert!(
                    refused(fs::rename(mods.join("a.jar"), mc.join("a.jar"))),
                    "move out"
                );
                assert!(refused(fs::rename(&mods, &away)), "move the folder");
                assert!(fs::remove_dir_all(&mods).is_err(), "remove the folder");
            })
            .unwrap();
        assert_eq!(fs::read(mods.join("a.jar")).unwrap(), b"a");
    }

    #[test]
    fn the_game_folder_is_writable_and_mods_are_not() {
        let d = TempDir::new().unwrap();
        let mc = game(d.path());
        token()
            .act_as(|| {
                fs::create_dir(mc.join("config")).unwrap();
                fs::write(mc.join("config/a.toml"), b"1").unwrap();
                fs::write(mc.join("config/a.toml"), b"2").unwrap();
                fs::rename(mc.join("config/a.toml"), mc.join("b.toml")).unwrap();
                fs::remove_file(mc.join("b.toml")).unwrap();
                fs::remove_dir(mc.join("config")).unwrap();
            })
            .unwrap();
        mods_hold(&mc);
    }

    // A portable folder on a second disk often gives Everyone full control. The
    // second check then passes for everybody, and only denies and labels hold.
    #[test]
    fn full_control_for_everyone_does_not_open_mods() {
        let d = TempDir::new().unwrap();
        everyone_full(d.path());
        let mc = game(d.path());
        mods_hold(&mc);
        token()
            .act_as(|| {
                assert!(
                    refused(fs::rename(&mc, d.path().join("moved"))),
                    "the whole game folder stays where it is"
                );
            })
            .unwrap();
    }

    #[test]
    fn another_instance_cannot_be_written() {
        let d = TempDir::new().unwrap();
        let mc = game(d.path());
        let other = Sid::parse("S-1-5-21-11-22-33-7003").unwrap();
        let t = LimitedToken::create(&common(), &other).unwrap();
        t.act_as(|| assert!(refused(fs::write(mc.join("x"), b"x"))))
            .unwrap();
    }

    // `app.json` is saved as temp + rename, so the entry must come from the
    // folder, not sit on the file.
    #[test]
    fn a_deny_from_the_folder_survives_a_replaced_file() {
        let d = TempDir::new().unwrap();
        everyone_full(d.path());
        let sub = d.path().join("libraries");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("lib.jar"), b"l").unwrap();
        fs::write(d.path().join("app.json"), b"1").unwrap();
        acl::add(
            d.path(),
            &[entry(Kind::Deny, common(), acl::FULL, acl::FILES_INSIDE)],
            Reach::Tree,
        )
        .unwrap();
        let check = || {
            token()
                .act_as(|| {
                    assert!(refused(fs::read(d.path().join("app.json"))));
                    assert_eq!(fs::read(sub.join("lib.jar")).unwrap(), b"l");
                })
                .unwrap();
        };
        check();
        fs::write(d.path().join("t"), b"2").unwrap();
        fs::rename(d.path().join("t"), d.path().join("app.json")).unwrap();
        check();
    }

    #[test]
    fn verify_accepts_ours_and_rejects_a_plain_one() {
        token().verify(&common(), &instance()).unwrap();
        // Limited for another instance is not limited for this one.
        assert!(token().verify(&common(), &common()).is_err());
        let me = own_token().unwrap();
        assert!(verify_raw(me.raw(), &common(), &instance()).is_err());
    }

    #[test]
    fn the_caller_keeps_its_rights_even_after_a_panic() {
        let d = TempDir::new().unwrap();
        let f = d.path().join("f");
        fs::write(&f, b"x").unwrap();
        assert!(token().act_as(|| panic!("inside")).is_err());
        assert_eq!(fs::read(&f).unwrap(), b"x");
    }
}
