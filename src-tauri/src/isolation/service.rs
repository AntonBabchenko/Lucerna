//! Limited file access as the rest of Lucerna uses it: turning it on and off,
//! the steps around a start, and tidying up. The rules are in `plan`, the
//! changes in `apply`; this only joins them with the instances on disk.

use std::path::{Path, PathBuf};

use serde::Serialize;
use specta::Type;
use tauri::AppHandle;

use super::plan::{AllowedFolder, Layout};
use super::problem::IsolationProblem;
use super::record::Record;
use crate::error::{Error, Result};
use crate::instances::schema::InstanceFile;
use crate::java::JavaUnusableReason;
use crate::paths;

/// What the Security section shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct FileAccessInfo {
    /// Only Windows has it. Elsewhere a stored choice can only be turned off.
    pub supported: bool,
    /// `None`: off.
    pub folders: Option<Vec<AllowedFolder>>,
    /// Embeddium looks the graphics card up in a way a limited game is refused,
    /// so its fix for an NVIDIA driver fault stays off.
    pub embeddium_misses_nvidia: bool,
}

/// The section after a change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct FileAccessSaved {
    pub info: FileAccessInfo,
    /// Paths where access entries could not be removed. Tried again at the next
    /// start of Lucerna.
    pub leftovers: Vec<String>,
}

fn record_path(app: &AppHandle) -> Result<PathBuf> {
    Ok(paths::default_app_data_dir(app)
        .map_err(|e| Error::io("<default_app_data_dir>", e))?
        .join(super::plan::RECORD_FILE))
}

pub fn info(app: &AppHandle, id: &str) -> Result<FileAccessInfo> {
    let instance = crate::instances::read_instance(app, id)?;
    let folders = instance.file_access.map(|f| f.folders);
    let mods = paths::mods_dir(app, id).map_err(|e| Error::io("<mods_dir>", e))?;
    Ok(FileAccessInfo {
        supported: cfg!(windows),
        embeddium_misses_nvidia: folders.is_some()
            && has_embeddium(&mods)
            && crate::platform::gpu::has_nvidia(),
        folders,
    })
}

/// By the file name: this decides about a hint, not about access.
fn has_embeddium(mods: &Path) -> bool {
    std::fs::read_dir(mods).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            name.starts_with("embeddium") && name.ends_with(".jar")
        })
    })
}

/// Why this Java must not be run by Lucerna itself: a limited game may have
/// replaced it, and the version check would run it with the user's rights.
/// Asked for every chosen Java, also of instances and servers without a limit.
pub fn java_refusal(app: &AppHandle, exe: &Path) -> Option<JavaUnusableReason> {
    let record = record_path(app)
        .map_err(|e| e.to_string())
        .and_then(|p| Record::read(&p));
    let refusal = java_refusal_in(record.as_ref().map_err(String::as_str), exe);
    if let (Some(why), Err(e)) = (&refusal, &record) {
        crate::diag!("file access: the record cannot be read ({e}): {why:?}");
    }
    refusal
}

fn java_refusal_in(
    record: std::result::Result<&Record, &str>,
    exe: &Path,
) -> Option<JavaUnusableReason> {
    let Ok(record) = record else {
        return Some(JavaUnusableReason::FileAccessUnknown);
    };
    // A link may lead there by another name. A path that does not resolve is
    // not run; the check itself says what is wrong with it.
    let real = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    (record.game_may_change(exe) || record.game_may_change(&real))
        .then_some(JavaUnusableReason::OpenToLimitedGame)
}

#[cfg(windows)]
mod on_windows {
    use super::*;
    use crate::isolation::apply::{self, Leftover};
    use crate::isolation::folders::{judge, Places};
    use crate::isolation::plan::{may_be_wanted, still_wanted, GrantKind};
    use crate::isolation::problem::FolderRefusal;
    use crate::isolation::record::Recorded;
    use crate::isolation::{proof, surroundings};
    use crate::platform::win_access::token::LimitedToken;
    use crate::platform::win_access::{procs, Sid};
    use std::sync::{Mutex, MutexGuard};

    /// Held from reading which instances are limited to the last entry changed
    /// for it: a list read before another change would undo that change.
    fn changing() -> MutexGuard<'static, ()> {
        static L: Mutex<()> = Mutex::new(());
        L.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn cannot(path: &Path, e: impl std::fmt::Display) -> Error {
        IsolationProblem::CannotApply {
            path: crate::isolation::plain(path),
            details: e.to_string(),
        }
        .into()
    }

    fn layout(
        data_root: &Path,
        launcher_dir: &Path,
        id: &str,
        uid: String,
        folders: Vec<AllowedFolder>,
    ) -> Layout {
        let instance_dir = data_root.join("instances").join(id);
        Layout {
            data_root: data_root.to_path_buf(),
            launcher_dir: launcher_dir.to_path_buf(),
            game_dir: instance_dir.join(".minecraft"),
            instance_dir,
            uid,
            folders,
        }
    }

    fn layout_of(
        app: &AppHandle,
        id: &str,
        uid: String,
        folders: Vec<AllowedFolder>,
    ) -> Result<Layout> {
        let data_root = paths::app_dir(app).map_err(|e| Error::io("<app_dir>", e))?;
        let launcher_dir =
            paths::default_app_data_dir(app).map_err(|e| Error::io("<default_app_data_dir>", e))?;
        Ok(layout(&data_root, &launcher_dir, id, uid, folders))
    }

    /// What the instances of the data folders need.
    #[derive(Default)]
    pub(super) struct Needs {
        /// Every instance with the limit on.
        pub limited: Vec<Layout>,
        /// The identities of all instances that could be read.
        pub known: Vec<String>,
        /// One could not be read. Counted as "not limited", its entries would
        /// be removed; what may be its own has to stay.
        pub unreadable: bool,
    }

    impl Needs {
        pub(super) fn wants(&self, entry: &Recorded) -> bool {
            still_wanted(entry, &self.limited)
                || (self.unreadable && may_be_wanted(entry, &self.known))
        }
    }

    pub(super) fn add_needs(
        needs: &mut Needs,
        data_root: &Path,
        launcher_dir: &Path,
    ) -> Result<()> {
        let dir = data_root.join("instances");
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(Error::io(dir.display().to_string(), e)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| Error::io(dir.display().to_string(), e))?;
            let json = entry.path().join("instance.json");
            match std::fs::symlink_metadata(&json) {
                Ok(_) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    continue; // not an instance
                }
                Err(e) => {
                    crate::diag!("file access: {}: {e}", json.display());
                    needs.unreadable = true;
                    continue;
                }
            }
            let file = match crate::instances::store::read_instance_json(&json) {
                Ok(file) => file,
                Err(e) => {
                    crate::diag!("file access: {} cannot be read: {e}", json.display());
                    needs.unreadable = true;
                    continue;
                }
            };
            // Without a uid nothing was ever opened for it.
            let Some(uid) = file.uid else { continue };
            needs.known.push(uid.clone());
            if let Some(access) = file.file_access {
                let folders = access.folders;
                needs
                    .limited
                    .push(layout(data_root, launcher_dir, &file.id, uid, folders));
            }
        }
        Ok(())
    }

    /// Remove what no limited instance needs. The caller holds [`changing`].
    fn tidy(app: &AppHandle) -> Result<Vec<Leftover>> {
        let data_root = paths::app_dir(app).map_err(|e| Error::io("<app_dir>", e))?;
        let launcher_dir =
            paths::default_app_data_dir(app).map_err(|e| Error::io("<default_app_data_dir>", e))?;
        let record = record_path(app)?;
        // The record is one for all copies of Lucerna this user has, and a
        // portable one has a data folder of its own. Every data folder that was
        // ever opened is in the record.
        let mut roots = vec![data_root];
        let recorded = Record::read(&record).map_err(|details| {
            Error::from(IsolationProblem::RecordUnreadable {
                path: record.display().to_string(),
                details,
            })
        })?;
        for e in recorded.entries {
            let new = !roots
                .iter()
                .any(|r| crate::isolation::folders::same(r, &e.path));
            if e.kind == GrantKind::DataRoot && new {
                roots.push(e.path);
            }
        }
        let mut needs = Needs::default();
        for root in &roots {
            add_needs(&mut needs, root, &launcher_dir)?;
        }
        // A running game may need the names above its own Java.
        let running = any_running();
        let left = apply::reconcile(&record, &|e| {
            needs.wants(e) || (running && e.kind == GrantKind::ListOnly)
        })?;
        for l in &left {
            crate::diag!(
                "file access: an entry on {} could not be removed: {}",
                l.path.display(),
                l.details
            );
        }
        Ok(left)
    }

    /// [`tidy`] where the thing the user asked for is already done: what it
    /// could not do waits for the next start of Lucerna.
    fn tidy_or_later(app: &AppHandle, after: &str) {
        if let Err(e) = tidy(app) {
            crate::diag!("file access: tidying up after {after} waits for the next start: {e}");
        }
    }

    fn runs_as(identity: &str) -> bool {
        let found = Sid::parse(identity)
            .and_then(|sid| procs::any_process_with(&sid).map(|yes| (sid, yes)));
        match found {
            Ok((_, yes)) => yes,
            Err(e) => {
                crate::diag!("file access: cannot tell which games run: {e}");
                true
            }
        }
    }

    /// Does a limited game still run, also one started before Lucerna was?
    pub fn any_running() -> bool {
        runs_as(crate::isolation::sid::COMMON)
    }

    /// Refuse while this instance's limited game runs, also one Lucerna's own
    /// list does not know: it was restarted, or a mod restarted the game.
    pub fn refuse_if_running(app: &AppHandle, id: &str) -> Result<()> {
        let instance = match crate::instances::read_instance(app, id) {
            Ok(instance) => instance,
            // Its folder is gone or its file is broken, and both may be
            // deleted. Only a limited game that runs could be this one's.
            Err(e) if any_running() => return Err(e),
            Err(_) => return Ok(()),
        };
        match (&instance.file_access, &instance.uid) {
            (Some(_), Some(uid)) if runs_as(&crate::isolation::sid::of_instance(uid)) => {
                Err(Error::InstanceBusy)
            }
            _ => Ok(()),
        }
    }

    /// First step of a start, once the instance is claimed. Reads the choice
    /// again: the copy the launch was given is older than the claim. `None`:
    /// no limit. `game_dir`: a test launch runs in a copy.
    pub fn begin(app: &AppHandle, id: &str, game_dir: Option<&Path>) -> Result<Option<Layout>> {
        let instance = crate::instances::read_instance(app, id)?;
        let Some(access) = instance.file_access else {
            return Ok(None);
        };
        // The list was judged when it was made. Since then a folder may have
        // become a link, or Lucerna may have been moved into it.
        let places = places(app)?;
        for f in &access.folders {
            // One that is gone is named by the next step.
            if let Ok(real) = std::fs::canonicalize(&f.path) {
                judge(&real, &places).map_err(|reason| IsolationProblem::FolderRefused {
                    path: f.path.clone(),
                    reason,
                })?;
            }
        }
        let uid = crate::instances::ensure_uid(app, id)?;
        if runs_as(&crate::isolation::sid::of_instance(&uid)) {
            return Err(Error::AlreadyRunning {
                instance_id: id.to_string(),
            });
        }
        let mut l = layout_of(app, id, uid, access.folders)?;
        if let Some(dir) = game_dir {
            l.game_dir = dir.to_path_buf();
        }
        // The game may write to both. The launcher fills the first and the next
        // game trusts it.
        surroundings::empty(&l.natives())?;
        surroundings::empty(&l.tmp())?;
        Ok(Some(l))
    }

    /// Last step: bring the folders into order, prove that the limits hold and
    /// start the process. Nothing tidies up in between: a game that does not
    /// run yet is not seen as running.
    pub fn start_proven<T>(
        l: &Layout,
        java: &Path,
        jvm_files: Vec<PathBuf>,
        start: impl FnOnce(&LimitedToken) -> Result<T>,
    ) -> Result<T> {
        let _one = changing();
        start(&ready(l, java, jvm_files)?)
    }

    fn ready(l: &Layout, java: &Path, jvm_files: Vec<PathBuf>) -> Result<LimitedToken> {
        let mut reads = jvm_files;
        reads.push(java.to_path_buf());
        for own in [l.jvm_args(), l.java_security()] {
            if own.is_file() {
                reads.push(own);
            }
        }
        // Read to draw the texts and play the sounds, found by name at run time.
        if let Ok(entries) = std::fs::read_dir(l.assets().join("indexes")) {
            reads.extend(entries.flatten().map(|e| e.path()).take(1));
        }
        apply::ensure(l, &reads)?;
        Ok(proof::prove(l, java, &reads)?)
    }

    pub fn turn_on(app: &AppHandle, id: &str) -> Result<FileAccessSaved> {
        let _one = changing();
        if crate::instances::read_instance(app, id)?
            .file_access
            .is_some()
        {
            return saved(app, id, vec![]);
        }
        let uid = crate::instances::ensure_uid(app, id)?;
        let l = layout_of(app, id, uid, vec![])?;
        // The entries first: a choice that is saved is one that was applied.
        let done = apply::enable(&l)
            .map_err(Error::from)
            .and_then(|()| crate::instances::set_file_access(app, id, Some(vec![])));
        if let Err(e) = done {
            tidy_or_later(app, "a limit that could not be turned on");
            return Err(e);
        }
        saved(app, id, vec![])
    }

    pub fn turn_off(app: &AppHandle, id: &str) -> Result<FileAccessSaved> {
        let _one = changing();
        refuse_if_running(app, id)?;
        crate::instances::set_file_access(app, id, None)?;
        // Off from here on. What is left over is named, not an error.
        let mut leftovers: Vec<String> = match tidy(app) {
            Ok(left) => left
                .iter()
                .map(|l| crate::isolation::plain(&l.path))
                .collect(),
            Err(e) => {
                crate::diag!("file access: entries of {id} were not removed: {e}");
                vec![crate::isolation::plain(&record_path(app)?)]
            }
        };
        let l = layout_of(app, id, String::new(), vec![])?;
        let mut left = |path: PathBuf, done: std::io::Result<()>| match done {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                crate::diag!("file access: cannot clear {}: {e}", path.display());
                leftovers.push(crate::isolation::plain(&path));
            }
            _ => {}
        };
        // Ready-to-run files a mod could have left for the game that has no
        // limits any more. All are made anew.
        let emptied =
            surroundings::empty(&l.natives()).map_err(|p| std::io::Error::other(format!("{p:?}")));
        left(l.natives(), emptied);
        for loader_cache in [l.minecraft().join(".fabric"), l.connector_cache()] {
            let removed = std::fs::remove_dir_all(&loader_cache);
            left(loader_cache, removed);
        }
        left(l.assets(), surroundings::unlink_assets(&l.instance_dir));
        saved(app, id, leftovers)
    }

    pub fn set_folders(
        app: &AppHandle,
        id: &str,
        folders: Vec<AllowedFolder>,
    ) -> Result<FileAccessSaved> {
        let _one = changing();
        refuse_if_running(app, id)?;
        let instance = crate::instances::read_instance(app, id)?;
        let Some(before) = instance.file_access.map(|f| f.folders) else {
            // The section was open while the limit was turned off elsewhere.
            return saved(app, id, vec![]);
        };
        let after = checked(app, &before, folders)?;
        let uid = crate::instances::ensure_uid(app, id)?;
        let adds = after.iter().any(|f| !before.contains(f));
        crate::instances::set_file_access(app, id, Some(after.clone()))?;
        // The old entries go first: one that changes from "read" to "change"
        // has the same path and the same identity.
        let result = tidy(app).and_then(|left| {
            if adds {
                apply::enable(&layout_of(app, id, uid, after)?)?;
            }
            Ok(left)
        });
        match result {
            Ok(left) => {
                let left = left.iter().map(|l| crate::isolation::plain(&l.path));
                saved(app, id, left.collect())
            }
            Err(e) => {
                // Back to the list as it was. Its entries are written again by
                // the next start, which refuses if it cannot.
                crate::instances::set_file_access(app, id, Some(before))?;
                tidy_or_later(app, "a folder that could not be opened");
                Err(e)
            }
        }
    }

    /// Real paths, judged. A folder that was in the list already is not judged
    /// again, so that one that is gone does not block removing another.
    fn checked(
        app: &AppHandle,
        before: &[AllowedFolder],
        folders: Vec<AllowedFolder>,
    ) -> Result<Vec<AllowedFolder>> {
        let refused = |path: &str, reason| -> Error {
            IsolationProblem::FolderRefused {
                path: path.to_string(),
                reason,
            }
            .into()
        };
        let places = places(app)?;
        let mut out: Vec<AllowedFolder> = vec![];
        for f in folders {
            let path = if before.iter().any(|b| b.path == f.path) {
                f.path
            } else {
                let real = std::fs::canonicalize(&f.path)
                    .ok()
                    .filter(|p| p.is_dir())
                    .ok_or_else(|| refused(&f.path, FolderRefusal::NotAFolder))?;
                judge(&real, &places).map_err(|why| refused(&f.path, why))?;
                crate::isolation::plain(&real)
            };
            if out
                .iter()
                .any(|o| crate::isolation::folders::same(o.path.as_ref(), path.as_ref()))
            {
                return Err(refused(&path, FolderRefusal::AlreadyListed));
            }
            out.push(AllowedFolder {
                path,
                write: f.write,
            });
        }
        Ok(out)
    }

    fn places(app: &AppHandle) -> Result<Places> {
        use tauri::Manager;
        // Compared with real paths, so these are made real too.
        let real = |p: PathBuf| std::fs::canonicalize(&p).unwrap_or(p);
        let known = |what: &str, p: tauri::Result<PathBuf>| {
            p.map(real).map_err(|e| Error::io(format!("<{what}>"), e))
        };
        let profile = known("home_dir", app.path().home_dir())?;
        let app_data = profile.join("AppData");
        let mut system: Vec<PathBuf> = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .chain(&["ProgramW6432"])
            .filter_map(std::env::var_os)
            .map(|p| real(p.into()))
            .collect();
        if system.is_empty() {
            system.push(r"C:\Windows".into());
        }
        Ok(Places {
            app_data: vec![
                app_data.join("LocalLow"),
                known("data_dir", app.path().data_dir())?,
                known("local_data_dir", app.path().local_data_dir())?,
                app_data,
            ],
            system,
            launcher: vec![
                known("app_dir", paths::app_dir(app))?,
                known("default_app_data_dir", paths::default_app_data_dir(app))?,
                program_dir()?,
            ],
            profile,
        })
    }

    /// Where `Lucerna.exe` is: a mod that could replace it, or put a library
    /// beside it, would run without limits at the next start.
    fn program_dir() -> Result<PathBuf> {
        let exe = std::env::current_exe()
            .and_then(std::fs::canonicalize)
            .map_err(|e| Error::io("<current_exe>", e))?;
        Ok(exe.parent().map_or_else(|| exe.clone(), Path::to_path_buf))
    }

    fn saved(app: &AppHandle, id: &str, leftovers: Vec<String>) -> Result<FileAccessSaved> {
        Ok(FileAccessSaved {
            info: info(app, id)?,
            leftovers,
        })
    }

    /// An instance is gone, with the entries inside it. Those on folders the
    /// user opened to it are not.
    pub fn after_delete(app: &AppHandle) {
        let _one = changing();
        tidy_or_later(app, "a deleted instance");
    }

    pub fn after_rename(app: &AppHandle, from: &Path, to: &Path) {
        let _one = changing();
        let done = record_path(app)
            .and_then(|record| apply::rebase(&record, from, to).map_err(Error::from));
        if let Err(e) = done {
            // The next start of the game writes the lines again.
            crate::diag!(
                "file access: the record still names {}: {e}",
                from.display()
            );
        }
    }

    /// Entries an earlier session could not remove, or had no time to. Blocking.
    pub fn tidy_at_start(app: &AppHandle) {
        let _one = changing();
        if any_running() {
            crate::diag!("file access: a limited game still runs; tidying up waits");
            return;
        }
        tidy_or_later(app, "earlier changes");
    }

    /// Before the data folder is scanned for links and copied. The next start
    /// of a game makes its links again.
    pub fn unlink_all(data_root: &Path) -> Result<()> {
        let dir = data_root.join("instances");
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(Error::io(dir.display().to_string(), e)),
        };
        for entry in entries {
            let path = entry
                .map_err(|e| Error::io(dir.display().to_string(), e))?
                .path();
            surroundings::unlink_assets(&path).map_err(|e| cannot(&path, e))?;
        }
        Ok(())
    }

    /// Everything Lucerna ever added, for the uninstaller. The record goes with
    /// the last entry, and stays as long as one is left.
    pub fn remove_everything(default_dir: &Path) -> std::result::Result<(), String> {
        let record = default_dir.join(crate::isolation::plan::RECORD_FILE);
        let left = apply::reconcile(&record, &|_| false).map_err(|p| format!("{p:?}"))?;
        if left.is_empty() {
            return match std::fs::remove_file(&record) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err(format!("{}: {e}", record.display()))
                }
                _ => Ok(()),
            };
        }
        let named: Vec<String> = left
            .iter()
            .map(|l| format!("{}: {}", l.path.display(), l.details))
            .collect();
        Err(named.join("; "))
    }
}

/// Other systems have nothing to apply. A limit stored in a data folder that
/// came from Windows stops the start: running without it is not what the user
/// chose.
#[cfg(not(windows))]
mod elsewhere {
    use super::*;

    pub fn any_running() -> bool {
        false
    }
    pub fn refuse_if_running(_: &AppHandle, _: &str) -> Result<()> {
        Ok(())
    }
    pub fn begin(app: &AppHandle, id: &str, _: Option<&Path>) -> Result<Option<Layout>> {
        match crate::instances::read_instance(app, id)?.file_access {
            Some(_) => Err(IsolationProblem::UnsupportedOs.into()),
            None => Ok(None),
        }
    }
    pub fn turn_on(_: &AppHandle, _: &str) -> Result<FileAccessSaved> {
        Err(IsolationProblem::UnsupportedOs.into())
    }
    pub fn turn_off(app: &AppHandle, id: &str) -> Result<FileAccessSaved> {
        crate::instances::set_file_access(app, id, None)?;
        Ok(FileAccessSaved {
            info: info(app, id)?,
            leftovers: vec![],
        })
    }
    pub fn set_folders(_: &AppHandle, _: &str, _: Vec<AllowedFolder>) -> Result<FileAccessSaved> {
        Err(IsolationProblem::UnsupportedOs.into())
    }
    pub fn after_delete(_: &AppHandle) {}
    pub fn after_rename(_: &AppHandle, _: &Path, _: &Path) {}
    pub fn tidy_at_start(_: &AppHandle) {}
    pub fn unlink_all(_: &Path) -> Result<()> {
        Ok(())
    }
}

#[cfg(not(windows))]
pub use elsewhere::*;
#[cfg(windows)]
pub use on_windows::*;

/// Is either of these instances limited? Then a world is copied, not moved: a
/// moved file keeps the access it had.
pub fn either_limited(a: &InstanceFile, b: &InstanceFile) -> bool {
    a.file_access.is_some() || b.file_access.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::isolation::plan::GrantKind;
    use crate::isolation::record::Recorded;

    #[test]
    fn a_java_the_game_may_change_is_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let mc = dir.path().join(".minecraft");
        std::fs::create_dir_all(&mc).unwrap();
        let (inside, outside) = (mc.join("java.exe"), dir.path().join("java.exe"));
        std::fs::write(&inside, "").unwrap();
        std::fs::write(&outside, "").unwrap();
        let mut record = Record::default();
        record.entries.push(Recorded {
            path: mc,
            kind: GrantKind::Writable,
            uid: Some("u".into()),
            original: None,
            user_full: false,
        });
        assert_eq!(
            java_refusal_in(Ok(&record), &inside),
            Some(JavaUnusableReason::OpenToLimitedGame)
        );
        assert_eq!(java_refusal_in(Ok(&record), &outside), None);
        assert_eq!(
            java_refusal_in(Err("broken"), &outside),
            Some(JavaUnusableReason::FileAccessUnknown)
        );
    }

    // Another name of the same place, on either side.
    #[cfg(windows)]
    #[test]
    fn a_link_does_not_hide_that_the_game_may_change_a_java() {
        let dir = tempfile::tempdir().unwrap();
        let (mc, link) = (dir.path().join(".minecraft"), dir.path().join("link"));
        std::fs::create_dir_all(&mc).unwrap();
        std::fs::write(mc.join("java.exe"), "").unwrap();
        junction::create(&mc, &link).unwrap();
        for (opened, asked) in [(&mc, &link), (&link, &mc)] {
            let mut record = Record::default();
            record.entries.push(Recorded {
                path: opened.clone(),
                kind: GrantKind::Writable,
                uid: Some("u".into()),
                original: None,
                user_full: false,
            });
            assert_eq!(
                java_refusal_in(Ok(&record), &asked.join("java.exe")),
                Some(JavaUnusableReason::OpenToLimitedGame),
                "opened {opened:?}, asked {asked:?}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn an_instance_that_cannot_be_read_is_not_counted_as_unlimited() {
        let dir = tempfile::tempdir().unwrap();
        let instances = dir.path().join("instances");
        std::fs::create_dir_all(instances.join("no-instance")).unwrap();
        std::fs::write(instances.join("stray.txt"), "").unwrap();
        let needs = || {
            let mut n = on_windows::Needs {
                known: vec!["off".into()],
                ..Default::default()
            };
            on_windows::add_needs(&mut n, dir.path(), dir.path()).unwrap();
            n
        };
        let entry = |uid: Option<&str>| Recorded {
            path: dir.path().join("x"),
            kind: GrantKind::SharedRead,
            uid: uid.map(str::to_string),
            original: None,
            user_full: false,
        };
        let wanted = |uid| needs().wants(&entry(uid));
        assert!(!wanted(None) && !wanted(Some("off")) && !wanted(Some("?")));
        std::fs::create_dir_all(instances.join("broken")).unwrap();
        std::fs::write(instances.join("broken/instance.json"), "{").unwrap();
        // What is shared, or may be its own, stays. Another instance's goes.
        assert!(wanted(None) && wanted(Some("?")));
        assert!(!wanted(Some("off")));
    }
}
