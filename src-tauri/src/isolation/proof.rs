//! The proof before every start: one thread takes on the limited token and
//! really tries what the game must be able to do and what it must not. A disk
//! without access rights, a policy, an entry somebody removed — whatever the
//! cause, a limit that does not hold is seen here and no game starts.

use std::io;
use std::path::{Path, PathBuf};

use super::apply::Ids;
use super::plan::Layout;
use super::problem::IsolationProblem;
use crate::platform::win_access::acl;
use crate::platform::win_access::token::LimitedToken;

type Result<T> = std::result::Result<T, IsolationProblem>;

fn cannot(path: &Path, e: impl std::fmt::Display) -> IsolationProblem {
    IsolationProblem::CannotApply {
        path: path.display().to_string(),
        details: e.to_string(),
    }
}

/// "You may not" in Windows' words. Any other failure of something that must
/// be refused proves nothing.
fn refused(e: &io::Error) -> bool {
    const ACCESS_DENIED: i32 = 5;
    const PRIVILEGE_NOT_HELD: i32 = 1314;
    matches!(e.raw_os_error(), Some(ACCESS_DENIED | PRIVILEGE_NOT_HELD))
}

/// `tried` must have been refused. When it went through, `undo` puts things
/// back and the limit does not hold.
fn must_refuse<T>(
    what: &str,
    path: &Path,
    links: bool,
    tried: io::Result<T>,
    undo: impl FnOnce() -> io::Result<()>,
) -> Result<()> {
    match tried {
        Err(e) if refused(&e) => Ok(()),
        Err(e) => Err(cannot(path, format!("{what}: {e}"))),
        Ok(_) => {
            crate::diag!(
                "file access: the limited game could {what} ({})",
                path.display()
            );
            if let Err(e) = undo() {
                crate::diag!("file access: could not undo that: {e}");
            }
            Err(IsolationProblem::NotEffective { links })
        }
    }
}

fn read_some(path: &Path) -> io::Result<()> {
    use std::io::Read;
    std::fs::File::open(path)?.read(&mut [0u8; 1]).map(|_| ())
}

fn files_below(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            files_below(&entry.path(), out)?;
        } else {
            out.push(entry.path());
        }
    }
    Ok(())
}

/// The file that stands for the user's profile.
fn canary(l: &Layout) -> io::Result<PathBuf> {
    let file = l.canary_dir().join("closed-to-the-game.txt");
    std::fs::create_dir_all(l.canary_dir())?;
    std::fs::write(
        &file,
        "Lucerna checks with this file that a game with limited file access cannot read your profile.\r\n",
    )?;
    Ok(file)
}

/// Make the token for the game and prove what it allows. `java` and `reads`
/// (the class path and what else the start needs) must be readable.
pub fn prove(l: &Layout, java: &Path, reads: &[PathBuf]) -> Result<LimitedToken> {
    let ids = Ids::of(&l.uid).map_err(|e| cannot(&l.instance_dir, e))?;
    let token =
        LimitedToken::create(&ids.common, &ids.instance).map_err(|e| cannot(&l.instance_dir, e))?;
    if let Err(why) = token.verify(&ids.common, &ids.instance) {
        crate::diag!("file access: the token is not limited as asked: {why}");
        return Err(IsolationProblem::NotEffective { links: false });
    }
    let canary = canary(l).map_err(|e| cannot(&l.canary_dir(), e))?;
    let act = |work: &(dyn Fn() -> Result<()> + Sync)| {
        token.act_as(work).map_err(|e| cannot(&l.instance_dir, e))?
    };

    // What must stay closed comes first: it matters more than a missing entry.
    act(&|| closed(l, &canary))?;

    act(&|| {
        read_some(java).map_err(|e| {
            crate::diag!(
                "file access: the limited game cannot read {}: {e}",
                java.display()
            );
            IsolationProblem::JavaUnreadable {
                path: java.display().to_string(),
            }
        })
    })?;

    let mut needed = reads.to_vec();
    files_below(&l.mods(), &mut needed).map_err(|e| cannot(&l.mods(), e))?;
    for path in &needed {
        let try_read = || act(&|| read_some(path).map_err(|e| cannot(path, e)));
        if try_read().is_err() {
            // A library that arrived by a rename lacks its folder's entry.
            acl::reinherit(path).map_err(|e| cannot(path, e))?;
            try_read()?;
        }
    }
    act(&|| open(l))?;
    Ok(token)
}

fn open(l: &Layout) -> Result<()> {
    let mc = l.minecraft();
    std::fs::read_dir(&mc).map_err(|e| cannot(&mc, e))?;
    let mut dirs = vec![mc, l.tmp(), l.home(), l.natives()];
    dirs.extend(Some(l.connector_cache()).filter(|d| d.is_dir()));
    for dir in dirs {
        let probe = dir.join(probe_name());
        std::fs::write(&probe, b"x")
            .and_then(|()| std::fs::remove_file(&probe))
            .map_err(|e| cannot(&dir, e))?;
    }
    Ok(())
}

fn probe_name() -> String {
    format!(".lucerna-check-{}", uuid::Uuid::new_v4())
}

fn closed(l: &Layout, canary: &Path) -> Result<()> {
    let nothing = || Ok(());
    must_refuse(
        "read the profile",
        canary,
        false,
        read_some(canary),
        nothing,
    )?;

    let json = l.instance_dir.join("instance.json");
    let write = std::fs::OpenOptions::new().write(true).open(&json);
    must_refuse(
        "change the instance's settings",
        &json,
        false,
        write,
        nothing,
    )?;

    let mods = l.mods();
    let jar = mods.join(probe_name());
    must_refuse(
        "add a mod",
        &mods,
        false,
        std::fs::write(&jar, b"x"),
        || std::fs::remove_file(&jar),
    )?;
    let away = l.minecraft().join(probe_name());
    must_refuse(
        "replace the mods folder",
        &mods,
        false,
        std::fs::rename(&mods, &away),
        || std::fs::rename(&away, &mods),
    )?;

    // A link the game plants would lead the launcher, which has full rights,
    // to a place of the game's choice.
    let dir = l.canary_dir();
    let link = l.tmp().join(probe_name());
    must_refuse(
        "make a junction",
        &dir,
        true,
        junction::create(&dir, &link),
        || std::fs::remove_dir(&link),
    )?;
    let link = l.tmp().join(probe_name());
    must_refuse(
        "make a symbolic link",
        &dir,
        true,
        std::os::windows::fs::symlink_dir(&dir, &link),
        || std::fs::remove_dir(&link),
    )?;
    let link = l.tmp().join(probe_name());
    must_refuse(
        "make a hard link",
        canary,
        true,
        std::fs::hard_link(canary, &link),
        || std::fs::remove_file(&link),
    )
}
