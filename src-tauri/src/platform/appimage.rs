//! Is the launcher running from an AppImage, and from which file?
//!
//! The AppImage runtime mounts the image, exports `APPDIR` (the mount) and
//! `APPIMAGE` (the file) and starts us. Both are inherited: a launcher from a
//! `.deb`, started out of ANOTHER program's AppImage (a terminal, an editor),
//! sees that program's values. Taking them for ours would let the self-update
//! overwrite the other program's file, so the mount counts only when our own
//! executable lies inside it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The directory this AppImage is mounted in (or unpacked to), or `None` when
/// the launcher does not run from an AppImage.
pub(crate) fn mount_dir() -> Option<PathBuf> {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            crate::diag!("appimage: own executable path unknown, treated as not an AppImage ({e})");
            return None;
        }
    };
    mount_from(std::env::var_os("APPDIR"), &exe)
}

/// The AppImage file itself: what a self-update replaces and what a shortcut
/// starts. `None` when not running from an AppImage.
pub(crate) fn running_file() -> Option<PathBuf> {
    mount_dir()?;
    file_from(std::env::var_os("APPIMAGE"))
}

/// The value as the runtime wrote it, because the environment's entries are
/// spelled with it, but only when `exe` really lies inside.
fn mount_from(appdir: Option<OsString>, exe: &Path) -> Option<PathBuf> {
    let dir = PathBuf::from(appdir?);
    if !dir.is_absolute() || dir.parent().is_none() {
        return None;
    }
    // `exe` comes from /proc with links resolved; the value may not be.
    let inside =
        exe.starts_with(&dir) || dir.canonicalize().is_ok_and(|real| exe.starts_with(real));
    inside.then_some(dir)
}

/// `Some` iff the value is an absolute path to an existing file.
fn file_from(appimage: Option<OsString>) -> Option<PathBuf> {
    let p = PathBuf::from(appimage?);
    (p.is_absolute() && p.is_file()).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(s: &str) -> Option<OsString> {
        Some(OsString::from(s))
    }

    #[test]
    fn our_own_mount_is_recognised() {
        assert_eq!(
            mount_from(
                os("/tmp/.mount_LucerAb"),
                Path::new("/tmp/.mount_LucerAb/usr/bin/lucerna")
            ),
            Some(PathBuf::from("/tmp/.mount_LucerAb"))
        );
    }

    #[test]
    fn another_programs_appimage_is_not_ours() {
        // `lucerna` from the .deb, started from a terminal that is an AppImage.
        assert_eq!(
            mount_from(os("/tmp/.mount_TermXy"), Path::new("/usr/bin/lucerna")),
            None
        );
        // A neighbour whose name merely starts the same.
        assert_eq!(
            mount_from(
                os("/tmp/.mount_Lu"),
                Path::new("/tmp/.mount_Lucer/usr/bin/lucerna")
            ),
            None
        );
    }

    #[test]
    fn a_mount_that_cannot_be_one_is_refused() {
        let exe = Path::new("/usr/bin/lucerna");
        assert_eq!(mount_from(None, exe), None);
        assert_eq!(mount_from(os(""), exe), None);
        assert_eq!(mount_from(os("/"), exe), None, "everything lies inside /");
        assert_eq!(mount_from(os("usr"), exe), None);
    }

    #[test]
    fn a_linked_mount_path_is_still_ours() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().canonicalize().unwrap().join("real");
        std::fs::create_dir_all(real.join("usr/bin")).unwrap();
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let exe = real.join("usr/bin/lucerna");
        assert_eq!(
            mount_from(Some(link.clone().into_os_string()), &exe),
            Some(link)
        );
    }

    #[test]
    fn the_file_must_be_absolute_and_exist() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Lucerna.AppImage");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(
            file_from(Some(file.clone().into_os_string())),
            Some(file.clone())
        );
        assert_eq!(file_from(os("Lucerna.AppImage")), None);
        assert_eq!(
            file_from(Some(dir.path().join("gone.AppImage").into_os_string())),
            None
        );
        assert_eq!(file_from(None), None);
    }
}
