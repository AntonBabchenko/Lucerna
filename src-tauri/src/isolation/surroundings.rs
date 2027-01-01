//! The folders and files a limited game finds instead of the user's own: a
//! home, a temp folder, an assets folder it may keep skins in, and Java's
//! security settings.

use std::io;
use std::os::windows::fs::FileTypeExt;
use std::path::{Path, PathBuf};

use super::env::{jvm_arguments, user_set_security, windows_random_first};
use super::plan::Layout;
use super::problem::IsolationProblem;

/// Shared parts of the assets folder, each a junction. `skins` is a folder of
/// the instance: Minecraft before 1.20.2 stores other players' skins there.
const SHARED_ASSETS: &[&str] = &["indexes", "objects", "log_configs", "virtual"];

fn cannot(path: &Path, e: impl std::fmt::Display) -> IsolationProblem {
    IsolationProblem::CannotApply {
        path: path.display().to_string(),
        details: e.to_string(),
    }
}

/// Make everything, and return the JVM arguments that point the game to it.
/// They go after `user_jvm`.
pub fn prepare(
    l: &Layout,
    java: &Path,
    user_jvm: &[String],
) -> Result<Vec<String>, IsolationProblem> {
    for dir in [
        l.home().join("AppData").join("Roaming"),
        l.home().join("AppData").join("Local"),
        l.tmp(),
        l.assets().join("skins"),
    ] {
        std::fs::create_dir_all(&dir).map_err(|e| cannot(&dir, e))?;
    }
    link_assets(l)?;
    let security = if user_set_security(user_jvm) {
        None
    } else {
        write_security(l, java)?
    };
    Ok(jvm_arguments(l, security.as_deref()))
}

/// Empty a folder a limited game could write, before the launcher fills it or
/// the next game finds it. The folder itself keeps its access entries.
pub fn empty(dir: &Path) -> Result<(), IsolationProblem> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(cannot(dir, e)),
    };
    for entry in entries {
        let entry = entry.map_err(|e| cannot(dir, e))?;
        let path = entry.path();
        entry
            .file_type()
            .and_then(|ft| {
                if ft.is_dir() {
                    std::fs::remove_dir_all(&path)
                } else if ft.is_symlink_dir() {
                    // The link, never what it leads to.
                    std::fs::remove_dir(&path)
                } else {
                    std::fs::remove_file(&path)
                }
            })
            .map_err(|e| cannot(&path, e))?;
    }
    Ok(())
}

/// The files of the class path and the module path in a launch's JVM
/// arguments, and the logging settings: what the game has to read at once.
pub fn files_named_in(args: &[String]) -> Vec<PathBuf> {
    const LISTS: &[&str] = &["-cp", "-classpath", "--class-path", "-p", "--module-path"];
    let lists = args
        .windows(2)
        .filter(|w| LISTS.contains(&w[0].as_str()))
        .flat_map(|w| std::env::split_paths(&w[1]).collect::<Vec<_>>());
    let logging = args
        .iter()
        .filter_map(|a| a.strip_prefix("-Dlog4j.configurationFile="))
        .map(PathBuf::from);
    // The JVM skips a class path entry that is not there, and so does this.
    lists.chain(logging).filter(|p| p.is_file()).collect()
}

fn link_assets(l: &Layout) -> Result<(), IsolationProblem> {
    for name in SHARED_ASSETS {
        let target = l.data_root.join("assets").join(name);
        let link = l.assets().join(name);
        link_one(&target, &link).map_err(|e| cannot(&link, e))?;
    }
    Ok(())
}

fn link_one(target: &Path, link: &Path) -> io::Result<()> {
    std::fs::create_dir_all(target)?;
    match std::fs::symlink_metadata(link) {
        Ok(_) => {
            let right =
                junction::get_target(link).is_ok_and(|now| super::folders::same(&now, target));
            if right {
                return Ok(());
            }
            // A junction to an older place, or an empty folder. A folder with
            // something in it stays and is the error.
            std::fs::remove_dir(link)?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    junction::create(target, link)
}

/// Remove the junctions: before the data folder moves (the move refuses a
/// folder with links in it), and when the limit is turned off.
pub fn unlink_assets(instance_dir: &Path) -> io::Result<()> {
    let assets = instance_dir.join("isolated").join("assets");
    for name in SHARED_ASSETS {
        let link = assets.join(name);
        match std::fs::symlink_metadata(&link) {
            Ok(m) if m.file_type().is_symlink() => std::fs::remove_dir(&link)?,
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// `None` when this Java has no Windows provider to put first: slower, not
/// less safe, so the game starts without the file.
fn write_security(l: &Layout, java: &Path) -> Result<Option<PathBuf>, IsolationProblem> {
    let Some(home) = java.parent().and_then(Path::parent) else {
        return Ok(None);
    };
    let text = ["conf/security", "lib/security", "jre/lib/security"]
        .iter()
        .find_map(|dir| std::fs::read(home.join(dir).join("java.security")).ok())
        .and_then(|bytes| windows_random_first(&String::from_utf8_lossy(&bytes)));
    let Some(text) = text else {
        crate::diag!(
            "file access: no Windows provider in java.security of {}",
            home.display()
        );
        return Ok(None);
    };
    let path = l.java_security();
    // Written in place: the game's access entry sits on the file.
    if std::fs::read(&path).ok().as_deref() != Some(text.as_bytes()) {
        std::fs::write(&path, text).map_err(|e| cannot(&path, e))?;
    }
    Ok(Some(path))
}
