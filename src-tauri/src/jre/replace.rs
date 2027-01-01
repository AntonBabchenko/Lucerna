//! Putting a complete new build in the live folder's place.
//!
//! Two renames, with a way back from every point between them: after the first
//! one fails nothing has changed; after the second one fails the previous
//! build is renamed back; a power loss between them is repaired by [`recover`]
//! on the next run. Callers run both functions under `slots::swap_if_idle`, so
//! nothing starts from the folder meanwhile.

use crate::error::{Error, Result};
use crate::jre::layout::{installed_in, is_staging_of, old_dir};
use std::io;
use std::path::Path;

/// Why a swap did not happen. The live folder holds the previous build, except
/// where `Failed` says otherwise in its error.
#[derive(Debug)]
pub enum SwapError {
    /// The system refused to move the live folder: something runs from it.
    Busy,
    Failed(Error),
}

/// Put a half-finished swap right. Live folder usable → the previous build is
/// left over and goes. Live folder not usable and the previous build is → it
/// comes back.
pub fn recover(jres: &Path, component: &str) -> Result<()> {
    let old = old_dir(jres, component);
    match old.try_exists() {
        Ok(false) => return Ok(()),
        Ok(true) => {}
        Err(e) => return Err(Error::io(old.display().to_string(), e)),
    }
    let live = jres.join(component);
    if installed_in(&live)?.is_some() {
        remove_leftover(&old);
        return Ok(());
    }
    if installed_in(&old)?.is_none() {
        // Neither is whole; the caller installs anew, and an incomplete `.old-`
        // must not be in the way of the next swap.
        remove_leftover(&old);
        return Ok(());
    }
    crate::diag!(
        "jre: {component}: a replacement was interrupted, putting the previous build back"
    );
    if live
        .try_exists()
        .map_err(|e| Error::io(live.display().to_string(), e))?
    {
        std::fs::remove_dir_all(&live).map_err(|e| Error::io(live.display().to_string(), e))?;
    }
    rename_patiently(&old, &live).map_err(|e| Error::io(live.display().to_string(), e))
}

/// Move `staging` (complete, marker written) into the live folder's place.
pub fn swap(jres: &Path, component: &str, staging: &Path) -> std::result::Result<(), SwapError> {
    swap_with(&mut rename_patiently, jres, component, staging)
}

fn swap_with(
    rename: &mut dyn FnMut(&Path, &Path) -> io::Result<()>,
    jres: &Path,
    component: &str,
    staging: &Path,
) -> std::result::Result<(), SwapError> {
    let live = jres.join(component);
    let old = old_dir(jres, component);
    let failed =
        |path: &Path, e: io::Error| SwapError::Failed(Error::io(path.display().to_string(), e));

    let had_live = live.try_exists().map_err(|e| failed(&live, e))?;
    if had_live {
        match std::fs::remove_dir_all(&old) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(failed(&old, e)),
        }
        rename(&live, &old).map_err(|e| {
            if is_busy(&e) {
                SwapError::Busy
            } else {
                failed(&live, e)
            }
        })?;
    }
    if let Err(e) = rename(staging, &live) {
        if had_live {
            if let Err(back) = rename(&old, &live) {
                return Err(SwapError::Failed(Error::io(
                    live.display().to_string(),
                    format!(
                        "{e}; the previous build could not be put back from {} either: {back}",
                        old.display()
                    ),
                )));
            }
        }
        return Err(failed(staging, e));
    }
    if had_live {
        remove_leftover(&old);
    }
    Ok(())
}

/// Remove staging folders of this component other than `keep`.
pub fn sweep_staging(jres: &Path, component: &str, keep: Option<&Path>) {
    let entries = match std::fs::read_dir(jres) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return,
        Err(e) => {
            crate::diag!("jre: cannot list {}: {e}", jres.display());
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                crate::diag!("jre: cannot read an entry of {}: {e}", jres.display());
                continue;
            }
        };
        let ours = entry
            .file_name()
            .to_str()
            .is_some_and(|n| is_staging_of(n, component));
        let path = entry.path();
        if ours && Some(path.as_path()) != keep {
            remove_leftover(&path);
        }
    }
}

/// Best effort: a leftover costs disk space, and the next run tries again.
fn remove_leftover(dir: &Path) {
    if let Err(e) = std::fs::remove_dir_all(dir) {
        crate::diag!("jre: could not remove {}: {e}", dir.display());
    }
}

/// Windows: access denied, sharing violation, lock violation.
fn is_busy(e: &io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(5) | Some(32) | Some(33))
}

/// `rename`, tried for half a second while the system says "in use": a virus
/// scanner reads files that were just written. Callers are on a blocking
/// thread.
fn rename_patiently(from: &Path, to: &Path) -> io::Result<()> {
    const TRIES: u32 = 5;
    let mut tried = 1;
    loop {
        match std::fs::rename(from, to) {
            Err(e) if is_busy(&e) && tried < TRIES => {
                tried += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            done => return done,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jre::layout::{
        fixture::{runtime, version_of},
        staging_dir,
    };
    use std::path::PathBuf;

    const C: &str = "java-runtime-delta";
    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    struct Dirs {
        _t: tempfile::TempDir,
        jres: PathBuf,
        live: PathBuf,
        old: PathBuf,
        staging: PathBuf,
    }

    fn dirs() -> Dirs {
        let t = tempfile::tempdir().unwrap();
        let jres = t.path().join("jres");
        std::fs::create_dir_all(&jres).unwrap();
        Dirs {
            live: jres.join(C),
            old: old_dir(&jres, C),
            staging: staging_dir(&jres, C, SHA),
            jres,
            _t: t,
        }
    }

    #[test]
    fn a_swap_puts_the_new_build_in_place_and_leaves_nothing_behind() {
        let d = dirs();
        runtime(&d.live, "21.0.7");
        runtime(&d.staging, "21.0.13.1");
        swap(&d.jres, C, &d.staging).unwrap();
        assert_eq!(version_of(&d.live).as_deref(), Some("21.0.13.1"));
        assert!(!d.old.exists() && !d.staging.exists());
    }

    #[test]
    fn the_first_install_has_nothing_to_move_aside() {
        let d = dirs();
        runtime(&d.staging, "21.0.13.1");
        swap(&d.jres, C, &d.staging).unwrap();
        assert_eq!(version_of(&d.live).as_deref(), Some("21.0.13.1"));
    }

    #[test]
    fn a_failed_second_rename_puts_the_previous_build_back() {
        let d = dirs();
        runtime(&d.live, "21.0.7");
        runtime(&d.staging, "21.0.13.1");
        let staging = d.staging.clone();
        let mut rename = |from: &Path, to: &Path| {
            if from == staging {
                return Err(io::Error::other("disk"));
            }
            std::fs::rename(from, to)
        };
        let e = swap_with(&mut rename, &d.jres, C, &d.staging).unwrap_err();
        assert!(matches!(e, SwapError::Failed(_)), "{e:?}");
        assert_eq!(version_of(&d.live).as_deref(), Some("21.0.7"));
        assert!(d.staging.exists(), "the download is kept for the next try");
    }

    #[test]
    fn a_failed_way_back_names_both_folders_and_recover_finishes_it() {
        let d = dirs();
        runtime(&d.live, "21.0.7");
        runtime(&d.staging, "21.0.13.1");
        let live = d.live.clone();
        let mut rename = |from: &Path, to: &Path| {
            if to == live {
                return Err(io::Error::other("disk"));
            }
            std::fs::rename(from, to)
        };
        let SwapError::Failed(e) = swap_with(&mut rename, &d.jres, C, &d.staging).unwrap_err()
        else {
            panic!("not busy");
        };
        let text = e.to_string();
        assert!(text.contains(C) && text.contains(".old-"), "{text}");
        assert!(!d.live.exists());
        recover(&d.jres, C).unwrap();
        assert_eq!(version_of(&d.live).as_deref(), Some("21.0.7"));
        assert!(!d.old.exists());
    }

    #[test]
    fn recover_keeps_a_usable_live_build_and_drops_the_old_one() {
        let d = dirs();
        runtime(&d.live, "21.0.13.1");
        runtime(&d.old, "21.0.7");
        recover(&d.jres, C).unwrap();
        assert_eq!(version_of(&d.live).as_deref(), Some("21.0.13.1"));
        assert!(!d.old.exists());
    }

    #[test]
    fn recover_prefers_a_whole_old_build_to_a_broken_live_one() {
        let d = dirs();
        std::fs::create_dir_all(d.live.join("bin")).unwrap();
        runtime(&d.old, "21.0.7");
        recover(&d.jres, C).unwrap();
        assert_eq!(version_of(&d.live).as_deref(), Some("21.0.7"));
    }

    #[test]
    fn sweeping_keeps_this_download_and_other_components() {
        let d = dirs();
        let stale = staging_dir(&d.jres, C, "ffffffffffffffff");
        let other = staging_dir(&d.jres, "java-runtime-delta-snapshot", "ffffffffffffffff");
        for p in [&d.staging, &stale, &other] {
            std::fs::create_dir_all(p).unwrap();
        }
        sweep_staging(&d.jres, C, Some(&d.staging));
        assert!(d.staging.exists() && other.exists() && !stale.exists());
    }

    #[test]
    #[cfg(windows)]
    fn a_folder_in_use_is_refused_and_untouched() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = dirs();
        runtime(&d.live, "21.0.7");
        runtime(&d.staging, "21.0.13.1");
        // What a running executable looks like to a rename of its folder.
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(crate::jre::layout::java_exe_in(&d.live))
            .unwrap();
        assert!(matches!(swap(&d.jres, C, &d.staging), Err(SwapError::Busy)));
        assert_eq!(version_of(&d.live).as_deref(), Some("21.0.7"));
        drop(held);
        swap(&d.jres, C, &d.staging).unwrap();
        assert_eq!(version_of(&d.live).as_deref(), Some("21.0.13.1"));
    }
}
