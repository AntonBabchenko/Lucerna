//! Writing, checking and removing the access entries of a protected instance.
//!
//! Order is part of the protection:
//! 1. files with several names become copies — a hard link has ONE access list,
//!    so an entry written through it would open the shared mod store, and two
//!    instances would overwrite each other's;
//! 2. `mods` is closed;
//! 3. the folder around it opens.
//!
//! Every change is in the record before it is made (see [`super::record`]).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use super::folders::{same, within};
use super::plan::{plan, Grant, GrantKind, Layout};
use super::problem::IsolationProblem;
use super::record::{Record, Recorded};
use super::sid;
use crate::platform::win_access::acl::{self, Entry, Kind, Label, Reach};
use crate::platform::win_access::token::{current_user, LimitedToken};
use crate::platform::win_access::Sid;

/// One writer of the record and the shared folders at a time: two protected
/// games may start together.
fn lock() -> MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    // The guarded state is on disk, so a panic elsewhere left nothing broken
    // in memory.
    L.lock().unwrap_or_else(|e| e.into_inner())
}

type Result<T> = std::result::Result<T, IsolationProblem>;

fn cannot(path: &Path, e: impl std::fmt::Display) -> IsolationProblem {
    IsolationProblem::CannotApply {
        path: path.display().to_string(),
        details: e.to_string(),
    }
}

/// The two identities of one instance.
pub struct Ids {
    pub common: Sid,
    pub instance: Sid,
}

impl Ids {
    pub fn of(uid: &str) -> io::Result<Self> {
        Ok(Self {
            common: Sid::parse(sid::COMMON)?,
            instance: Sid::parse(&sid::of_instance(uid))?,
        })
    }
}

/// What a [`GrantKind`] means as entries.
struct Rights {
    entries: Vec<Entry>,
    label: Option<Label>,
    reach: Reach,
}

fn rights(kind: GrantKind, ids: &Ids) -> Rights {
    let entry = |kind, sid: &Sid, mask, flags| Entry {
        kind,
        sid: sid.clone(),
        mask,
        flags,
    };
    let (c, i) = (&ids.common, &ids.instance);
    use Kind::{Allow, Deny};
    let (entries, label, reach) = match kind {
        GrantKind::DataRoot => (
            vec![
                entry(Deny, c, acl::FULL, acl::FILES_INSIDE),
                entry(Allow, c, acl::LIST, 0),
            ],
            None,
            Reach::ThisOnly,
        ),
        GrantKind::Closed => (
            vec![entry(Deny, c, acl::FULL, acl::ALL_BELOW)],
            None,
            Reach::Tree,
        ),
        GrantKind::SharedRead => (
            vec![entry(Allow, c, acl::READ, acl::ALL_BELOW)],
            None,
            Reach::Tree,
        ),
        GrantKind::ListOnly => (vec![entry(Allow, c, acl::LIST, 0)], None, Reach::ThisOnly),
        GrantKind::Mods => (
            vec![
                entry(Deny, c, acl::ANY_CHANGE, acl::ALL_BELOW),
                entry(Allow, c, acl::READ, acl::ALL_BELOW),
            ],
            Some(Label::Medium),
            Reach::Tree,
        ),
        GrantKind::Writable | GrantKind::LoaderCache => (
            vec![
                // The folder itself stays: a game that could move it away
                // could put another one, with other mods, in its place.
                entry(Deny, i, acl::DELETE | acl::DELETE_CHILD, 0),
                entry(Allow, i, acl::MODIFY, acl::ALL_BELOW),
            ],
            Some(Label::Low),
            Reach::Tree,
        ),
        GrantKind::ReadFile => (vec![entry(Allow, i, acl::READ, 0)], None, Reach::ThisOnly),
        GrantKind::FolderRead => (
            vec![entry(Allow, i, acl::READ, acl::ALL_BELOW)],
            None,
            Reach::Tree,
        ),
        GrantKind::FolderWrite => (
            vec![entry(Allow, i, acl::MODIFY, acl::ALL_BELOW)],
            Some(Label::Low),
            Reach::Tree,
        ),
    };
    Rights {
        entries,
        label,
        reach,
    }
}

fn satisfied(path: &Path, r: &Rights) -> io::Result<bool> {
    Ok(acl::holds(path, &r.entries)?
        && match r.label {
            None => true,
            Some(Label::Low) => acl::is_low(path)?,
            Some(Label::Medium) => !acl::is_low(path)?,
        })
}

fn is_link(path: &Path) -> io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(m) => Ok(m.file_type().is_symlink()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Call `f` for everything below `dir` down to `depth`, never through a link.
fn walk(dir: &Path, depth: usize, f: &mut dyn FnMut(&Path, bool) -> Result<bool>) -> Result<()> {
    let entries = std::fs::read_dir(dir).map_err(|e| cannot(dir, e))?;
    for entry in entries {
        let entry = entry.map_err(|e| cannot(dir, e))?;
        let (path, ft) = (entry.path(), entry.file_type());
        let ft = ft.map_err(|e| cannot(&path, e))?;
        if ft.is_symlink() {
            continue;
        }
        if f(&path, ft.is_dir())? && ft.is_dir() && depth > 1 {
            walk(&path, depth - 1, f)?;
        }
    }
    Ok(())
}

/// Give every multi-name file under `dir` a file of its own. `only_ours`: in a
/// user's folder, only those that share a file with Lucerna's data.
fn unshare(dir: &Path, only_ours: Option<&Path>) -> Result<()> {
    // Real paths on both sides: Windows names the links by theirs, and the data
    // folder may be given through a junction or by a short name.
    let real = |p: &Path| std::fs::canonicalize(p).map_err(|e| cannot(p, e));
    let only_ours = only_ours.map(real).transpose()?;
    walk(dir, usize::MAX, &mut |path, is_dir| {
        if is_dir {
            return Ok(true);
        }
        if acl::link_count(path).map_err(|e| cannot(path, e))? < 2 {
            return Ok(true);
        }
        if let Some(data) = &only_ours {
            let names = acl::names_of(&real(path)?).map_err(|e| cannot(path, e))?;
            if !names.iter().any(|n| within(n, data)) {
                return Ok(true);
            }
        }
        crate::mods::store::unshare_blocking(path).map_err(|e| cannot(&e.path, e.details()))?;
        Ok(true)
    })
}

/// The links among the instance's own folders must lead somewhere allowed.
fn check_links(l: &Layout) -> Result<()> {
    let target = |p: &Path| std::fs::canonicalize(p).map_err(|e| cannot(p, e));
    let mods = l.mods();
    if is_link(&mods).map_err(|e| cannot(&mods, e))? {
        return Err(IsolationProblem::ModsLinked {
            target: crate::isolation::plain(&target(&mods)?),
        });
    }
    let mc = l.minecraft();
    for entry in std::fs::read_dir(&mc).map_err(|e| cannot(&mc, e))? {
        let path = entry.map_err(|e| cannot(&mc, e))?.path();
        if !is_link(&path).map_err(|e| cannot(&path, e))? {
            continue;
        }
        let mut to = target(&path)?;
        // Folders can be allowed, files cannot: name the one it lies in.
        if to.is_file() {
            to.pop();
        }
        let open = within(&to, &target(&mc)?)
            || l.folders
                .iter()
                .any(|f| std::fs::canonicalize(&f.path).is_ok_and(|allowed| within(&to, &allowed)));
        if !open {
            return Err(IsolationProblem::LinkedFolder {
                folder: entry_name(&path),
                target: crate::isolation::plain(&to),
            });
        }
    }
    Ok(())
}

fn entry_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

struct Writer<'a> {
    layout: &'a Layout,
    ids: Ids,
    record: Record,
}

impl Writer<'_> {
    fn save(&self) -> Result<()> {
        let path = self.layout.record();
        self.record.write(&path).map_err(|e| cannot(&path, e))
    }

    /// Put a line in the record, or return the one that is there.
    fn note(&mut self, g: &Grant) -> Result<usize> {
        let uid = (!g.kind.is_shared()).then_some(self.layout.uid.as_str());
        if let Some(at) = self.record.position(&g.path, g.kind, uid) {
            return Ok(at);
        }
        // A list that names us already is not the original: the record was lost.
        let original = match g.kind {
            GrantKind::Mods
                if !acl::names(&g.path, &self.ids.common).map_err(|e| cannot(&g.path, e))? =>
            {
                Some(acl::read_sddl(&g.path).map_err(|e| cannot(&g.path, e))?)
            }
            _ => None,
        };
        self.record.entries.push(Recorded {
            path: g.path.clone(),
            kind: g.kind,
            uid: uid.map(str::to_string),
            original,
            user_full: false,
        });
        self.save()?;
        Ok(self.record.entries.len() - 1)
    }

    fn grant(&mut self, g: &Grant) -> Result<()> {
        let fail = |e: io::Error| cannot(&g.path, e);
        if g.kind.creates() {
            std::fs::create_dir_all(&g.path).map_err(fail)?;
        }
        match std::fs::symlink_metadata(&g.path) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return match g.kind {
                    // A folder the user listed and that is gone is worth a word;
                    // the others are simply not there.
                    GrantKind::FolderRead | GrantKind::FolderWrite => Err(fail(e)),
                    _ => Ok(()),
                };
            }
            Err(e) => return Err(fail(e)),
        }
        let r = rights(g.kind, &self.ids);
        if satisfied(&g.path, &r).map_err(fail)? {
            self.note(g)?; // it may have been lost with an older record
            return Ok(());
        }
        let at = self.note(g)?;
        if r.label.is_some() && !acl::may_label(&g.path).map_err(fail)? {
            self.record.entries[at].user_full = true;
            self.save()?;
            acl::add_full(&g.path, &current_user().map_err(fail)?).map_err(fail)?;
        }
        if g.kind == GrantKind::FolderWrite {
            unshare(&g.path, Some(&self.layout.data_root))?;
        } else if g.path == self.layout.minecraft() {
            unshare(&g.path, None)?;
        }
        if g.kind == GrantKind::Mods {
            acl::cut_inheritance(&g.path).map_err(fail)?;
        }
        acl::add(&g.path, &r.entries, r.reach).map_err(fail)?;
        if g.kind == GrantKind::DataRoot {
            refresh_files(&g.path)?;
        }
        if let Some(label) = r.label {
            acl::set_label(&g.path, label).map_err(fail)?;
        }
        Ok(())
    }

    /// Java lists every parent of a path it resolves. Open the names, and only
    /// the names, of those parents the limited game cannot list yet.
    fn open_parents(&mut self, token: &LimitedToken, of: &[PathBuf]) -> Result<()> {
        let parents: std::collections::BTreeSet<PathBuf> = of
            .iter()
            .flat_map(|p| p.ancestors().skip(1))
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .collect();
        let tried = token
            .act_as(|| {
                let list = |p: PathBuf| {
                    let listed = std::fs::read_dir(&p).map(|_| ());
                    (p, listed)
                };
                parents.into_iter().map(list).collect::<Vec<_>>()
            })
            .map_err(|e| cannot(&self.layout.instance_dir, e))?;
        for (path, listed) in tried {
            match listed {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => self.grant(&Grant {
                    path,
                    kind: GrantKind::ListOnly,
                })?,
                Err(e) => return Err(cannot(&path, e)),
            }
        }
        Ok(())
    }
}

/// The files directly in the data folder take the folder's entries again. Not
/// through the folder: that would rewrite the whole data folder.
fn refresh_files(dir: &Path) -> Result<()> {
    walk(dir, 1, &mut |path, is_dir| {
        if !is_dir {
            acl::reinherit(path).map_err(|e| cannot(path, e))?;
        }
        Ok(false)
    })
}

/// Something moved in by a rename keeps the access of where it came from (a
/// world taken over from another instance). Repair what lies near the top.
fn repair_strays(l: &Layout, ids: &Ids, depth: usize) -> Result<()> {
    let mods = l.mods();
    walk(&l.minecraft(), depth, &mut |path, _| {
        if path == mods {
            return Ok(false);
        }
        let fail = |e: io::Error| cannot(path, e);
        if !acl::names(path, &ids.instance).map_err(fail)? {
            acl::reinherit(path).map_err(fail)?;
        }
        if !acl::is_low(path).map_err(fail)? {
            acl::clear_label(path).map_err(fail)?; // takes the folder's
        }
        Ok(true)
    })?;
    walk(&mods, 1, &mut |path, _| {
        if !acl::names(path, &ids.common).map_err(|e| cannot(path, e))? {
            acl::reinherit(path).map_err(|e| cannot(path, e))?;
        }
        Ok(false)
    })
}

/// Put one staged file in its place in a limited instance. A rename keeps the
/// access of where the file came from, and a start repairs only what lies near
/// the top, so this is done here.
pub fn place(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)?;
    let settled = acl::reinherit(to).and_then(|()| acl::clear_label(to));
    settled.map_err(|e| match std::fs::rename(to, from) {
        Ok(()) => e,
        Err(back) => io::Error::new(
            e.kind(),
            format!("{e}; the file stays at {}: {back}", to.display()),
        ),
    })
}

/// Bring the instance's folders to the state the plan asks for. Cheap when
/// they are in it already. `reads` is what the game will read besides (Java,
/// the class path); the parents are opened for listing.
pub fn ensure(l: &Layout, reads: &[PathBuf]) -> Result<()> {
    let _one = lock();
    ensure_locked(l, reads, 2)
}

/// [`ensure`] for turning the limit on: every file is checked, not only what
/// lies near the top.
pub fn enable(l: &Layout) -> Result<()> {
    let _one = lock();
    ensure_locked(l, &[], usize::MAX)
}

fn ensure_locked(l: &Layout, reads: &[PathBuf], depth: usize) -> Result<()> {
    for dir in
        std::iter::once(l.data_root.clone()).chain(l.folders.iter().map(|f| PathBuf::from(&f.path)))
    {
        if !acl::disk_keeps_lists(&dir).map_err(|e| cannot(&dir, e))? {
            return Err(IsolationProblem::DiskWithoutRights {
                path: dir.display().to_string(),
            });
        }
    }
    let record_path = l.record();
    let record =
        Record::read(&record_path).map_err(|details| IsolationProblem::RecordUnreadable {
            path: record_path.display().to_string(),
            details,
        })?;
    let ids = Ids::of(&l.uid).map_err(|e| cannot(&l.instance_dir, e))?;
    let mc = l.minecraft();
    std::fs::create_dir_all(&mc).map_err(|e| cannot(&mc, e))?;
    check_links(l)?;
    std::fs::create_dir_all(l.mods()).map_err(|e| cannot(&l.mods(), e))?;
    // The game cannot make it in there.
    if has_connector(&l.mods())? {
        let cache = l.connector_cache();
        if is_link(&cache).map_err(|e| cannot(&cache, e))? {
            return Err(cannot(&cache, "it is a link"));
        }
        std::fs::create_dir_all(&cache).map_err(|e| cannot(&cache, e))?;
    }

    // Where Lucerna itself places links. The rest is walked once, when the
    // folder is opened.
    unshare(&l.mods(), None)?;
    for world in folders_in(&mc.join("saves"))? {
        let packs = world.join("datapacks");
        if packs.is_dir() {
            unshare(&packs, None)?;
        }
    }

    let mut w = Writer {
        layout: l,
        ids,
        record,
    };
    for g in plan(l) {
        w.grant(&g)?;
    }
    repair_strays(l, &w.ids, depth)?;

    let token = LimitedToken::create(&w.ids.common, &w.ids.instance)
        .map_err(|e| cannot(&l.instance_dir, e))?;
    let mut reads = reads.to_vec();
    reads.extend([mc, l.home(), l.assets().join("x"), l.data_root.join("x")]);
    reads.extend(l.folders.iter().map(|f| PathBuf::from(&f.path)));
    w.open_parents(&token, &reads)
}

/// By the file name: a mistake costs an empty folder.
fn has_connector(mods: &Path) -> Result<bool> {
    let entries = std::fs::read_dir(mods).map_err(|e| cannot(mods, e))?;
    for entry in entries {
        let name = entry.map_err(|e| cannot(mods, e))?.file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".jar") && crate::mods::local::looks_like_connector(&name, "") {
            return Ok(true);
        }
    }
    Ok(false)
}

fn folders_in(dir: &Path) -> Result<Vec<PathBuf>> {
    if is_link(dir).map_err(|e| cannot(dir, e))? {
        return Ok(vec![]); // the user's folder, handled with the list
    }
    match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .map(|e| e.map(|e| e.path()).map_err(|e| cannot(dir, e)))
            .collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(cannot(dir, e)),
    }
}

/// An instance folder got another name. The entries moved with the folder; the
/// record has to follow.
pub fn rebase(record_path: &Path, from: &Path, to: &Path) -> Result<()> {
    let _one = lock();
    let mut record =
        Record::read(record_path).map_err(|details| IsolationProblem::RecordUnreadable {
            path: record_path.display().to_string(),
            details,
        })?;
    let before = record.clone();
    record.rebase(from, to);
    if record == before {
        return Ok(());
    }
    record
        .write(record_path)
        .map_err(|e| cannot(record_path, e))
}

/// An entry that could not be removed. It stays in the record and is tried
/// again at the next start of Lucerna.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    pub path: PathBuf,
    pub details: String,
}

/// Remove every recorded entry `wanted` does not claim. One function for
/// turning off, deleting an instance, changing the folder list, a start of
/// Lucerna after any of these went wrong, and uninstalling.
pub fn reconcile(record_path: &Path, wanted: &dyn Fn(&Recorded) -> bool) -> Result<Vec<Leftover>> {
    let _one = lock();
    let mut record =
        Record::read(record_path).map_err(|details| IsolationProblem::RecordUnreadable {
            path: record_path.display().to_string(),
            details,
        })?;
    let mut leftovers = Vec::new();
    let (mut kept, gone): (Vec<_>, Vec<_>) = record.entries.drain(..).partition(wanted);
    let changed = !gone.is_empty();
    // Backwards: the folder around `mods` closes before `mods` inherits again.
    for entry in gone.into_iter().rev() {
        // Two instances may share a folder the user opened to both.
        let shared = kept
            .iter()
            .any(|k| k.kind == GrantKind::FolderWrite && same(&k.path, &entry.path));
        match undo(&entry, shared) {
            // The one who still uses the folder needs the label, and with it
            // the user's full control. It goes when that one goes.
            Ok(()) if shared && entry.user_full => {
                for k in &mut kept {
                    k.user_full |= k.kind == GrantKind::FolderWrite && same(&k.path, &entry.path);
                }
            }
            Ok(()) => {}
            Err(e) => {
                leftovers.push(Leftover {
                    path: entry.path.clone(),
                    details: e.to_string(),
                });
                kept.push(entry);
            }
        }
    }
    record.entries = kept;
    if changed {
        record
            .write(record_path)
            .map_err(|e| cannot(record_path, e))?;
    }
    Ok(leftovers)
}

fn undo(e: &Recorded, label_stays: bool) -> io::Result<()> {
    match std::fs::symlink_metadata(&e.path) {
        // None of these was a link when it was opened. Our entries are on the
        // folder that was here, wherever it is now, not on what the link names.
        Ok(m)
            if m.file_type().is_symlink()
                && matches!(
                    e.kind,
                    GrantKind::Mods
                        | GrantKind::LoaderCache
                        | GrantKind::FolderRead
                        | GrantKind::FolderWrite
                ) =>
        {
            return Err(io::Error::other("the folder was replaced by a link"));
        }
        Ok(_) => {}
        Err(gone) if gone.kind() == io::ErrorKind::NotFound => {
            // Gone with its drive is not gone: the entry is still on it.
            if let Some(drive) = e.path.ancestors().last() {
                std::fs::metadata(drive)?;
            }
            return Ok(());
        }
        Err(other) => return Err(other),
    }
    let ids = Ids::of(e.uid.as_deref().unwrap_or_default())?;
    let r = rights(e.kind, &ids);
    // The label first and the full control last: where the user has only
    // "Modify", that full control is what allows changing the label.
    if r.label.is_some() && !label_stays {
        acl::clear_label(&e.path)?;
    }
    if let Some(original) = &e.original {
        acl::restore_inheritance(&e.path, original)?;
    } else if e.kind == GrantKind::Mods {
        acl::reinherit(&e.path)?;
    }
    let ours: Vec<&Sid> = r.entries.iter().map(|e| &e.sid).collect();
    acl::remove(&e.path, &ours, r.reach)?;
    if label_stays {
        return Ok(());
    }
    if e.kind == GrantKind::DataRoot {
        refresh_files(&e.path).map_err(|p| io::Error::other(format!("{p:?}")))?;
    }
    if e.user_full {
        acl::remove_full(&e.path, &current_user()?)?;
    }
    Ok(())
}
