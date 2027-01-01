//! The temporary copy the test launches run in.
//!
//! `base/` is taken from the instance once. `mc/`, the folder the game gets, is
//! built anew from `base/` before every launch, so no launch sees what an
//! earlier one wrote. The instance is only read, with one exception that is the
//! mod store's own: a platform mod is a hardlink, as it is in the instance.
//! Spec 2027-01-01 §3.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::content_root::{self, Expect, Resolved, RootKind};
use crate::error::{Error, Result};
use crate::instances::transfer::catalog;
use crate::mods::store::{self, LinkPolicy};

const NEW: &str = "bisect.new-";
const OLD: &str = "bisect.old-";
const OLD_GAME: &str = "mc.old-";

/// Kept free beside the copy: the game writes logs, caches and the system needs
/// some too.
pub const SPARE_BYTES: u64 = 512 * 1024 * 1024;

/// Top-level names that are never copied, as [`catalog::fold`] gives them:
/// worlds (one is copied apart, when chosen), what past runs left, and caches
/// the loaders rebuild. Everything else is copied: a folder nobody knows can be
/// part of the cause.
const LEFT_OUT: &[&str] = &[
    "saves",
    "backups",
    "logs",
    "crash-reports",
    "screenshots",
    "downloads",
    "server-resource-packs",
    ".fabric",
    ".quilt",
    ".mixin.out",
];

/// Called with the bytes copied since the last call.
pub type Progress<'a> = &'a (dyn Fn(u64) + Send + Sync);

#[derive(Debug, Clone)]
pub struct Paths {
    /// The instance's `lucerna/`.
    meta: PathBuf,
}

impl Paths {
    pub fn new(instance_root: &Path) -> Self {
        Self {
            meta: crate::mods::installed::registry_dir(instance_root),
        }
    }
    pub fn dir(&self) -> PathBuf {
        self.meta.join("bisect")
    }
    pub fn session(&self) -> PathBuf {
        self.dir().join("session.json")
    }
    pub fn base(&self) -> PathBuf {
        self.dir().join("base")
    }
    pub fn mc(&self) -> PathBuf {
        self.dir().join("mc")
    }
    pub fn logs(&self) -> PathBuf {
        self.dir().join("logs")
    }
    /// Where a copy is built before it becomes [`Self::dir`].
    pub fn building(&self) -> PathBuf {
        self.meta.join(format!("{NEW}{}", stamp()))
    }
}

/// A mod's file in `mods/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModFile {
    pub name: String,
    /// From a platform: the store may share one physical file.
    pub shared: bool,
}

/// What a copy takes, or took.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub files: u64,
    pub bytes: u64,
    /// Of these, the mods that are on: links in a launch folder.
    pub mod_bytes: u64,
    /// Links and devices inside the copied folders. They are not followed.
    pub skipped: u64,
    /// Files in `mods/` the game may load that Lucerna does not list: they are
    /// on in every launch.
    pub always_on: u64,
}

/// What copying `game_dir` would take. `on` are the mods that are switched on,
/// `listed` every file name of the mod registry.
pub fn measure(game_dir: &Path, on: &[ModFile], listed: &HashSet<String>) -> Result<Tally> {
    Ok(plan(game_dir, on, listed)?.tally)
}

/// Copies the instance's game folder into `to`, which must not exist.
pub async fn build_base(
    game_dir: &Path,
    to: &Path,
    on: &[ModFile],
    listed: &HashSet<String>,
    progress: Progress<'_>,
) -> Result<Tally> {
    let plan = {
        let (game_dir, on, listed) = (game_dir.to_path_buf(), on.to_vec(), listed.clone());
        blocking(move || self::plan(&game_dir, &on, &listed)).await?
    };
    carry_out(&plan, to, progress).await?;
    Ok(plan.tally)
}

/// Builds `mc/` anew from `base/`: the mods `on`, everything that is not a mod
/// of `all`, and the world `world` read from `saves` of the instance.
/// `progress` adds up to the bytes of `base/` and of the world.
pub async fn rebuild(
    paths: &Paths,
    on: &HashSet<String>,
    all: &HashSet<String>,
    world: Option<(&Path, &str)>,
    progress: Progress<'_>,
) -> Result<()> {
    let plan = {
        let (paths, all) = (paths.clone(), all.clone());
        let world = world.map(|(saves, name)| (saves.to_path_buf(), name.to_string()));
        blocking(move || {
            set_old_game_aside(&paths)?;
            let mut plan = Plan::default();
            plan.tree(&paths.base(), Path::new(""))?;
            for item in &mut plan.items {
                let mut parts = item.rel.iter();
                item.link = parts.next() == Some(OsStr::new("mods"))
                    && parts
                        .next()
                        .and_then(OsStr::to_str)
                        .is_some_and(|n| all.contains(n))
                    && parts.next().is_none();
            }
            if let Some((saves, name)) = world {
                // A broken link is told apart from "no such world".
                content_root::has_content(&saves, Expect::Dir)?;
                let from = crate::worlds::world_dir_at(&saves, &name)?;
                plan.dir(Path::new("saves"));
                plan.tree(&from, &Path::new("saves").join(&name))?;
            }
            Ok(plan)
        })
        .await?
    };
    let plan = Plan {
        items: plan
            .items
            .into_iter()
            .filter(|i| {
                let off = i.link
                    && !i
                        .rel
                        .file_name()
                        .and_then(OsStr::to_str)
                        .is_some_and(|n| on.contains(n));
                if off {
                    progress(i.len);
                }
                !off
            })
            .collect(),
        ..plan
    };
    carry_out(&plan, &paths.mc(), progress).await
}

/// Removes the whole copy. `Some`: it is out of the way, but that folder could
/// not be removed; the next start tries again.
pub fn remove(paths: &Paths) -> Result<Option<PathBuf>> {
    let old = paths.meta.join(format!("{OLD}{}", stamp()));
    if !move_aside(&paths.dir(), &old)? {
        return Ok(None);
    }
    Ok(match std::fs::remove_dir_all(&old) {
        Ok(()) => None,
        Err(e) => {
            crate::diag!("[bisect] could not remove {}: {e}", old.display());
            Some(old)
        }
    })
}

/// Removes what interrupted builds and removals of earlier sessions left. Never
/// `bisect/` itself: that is a search to continue.
pub fn sweep(instance_root: &Path, session_start_ms: u64) {
    let meta = crate::mods::installed::registry_dir(instance_root);
    for (name, path) in children(&meta) {
        let made_at = name
            .strip_prefix(NEW)
            .or_else(|| name.strip_prefix(OLD))
            .and_then(|rest| rest.split('-').next())
            .and_then(|ms| ms.parse::<u64>().ok());
        if made_at.is_some_and(|ms| ms < session_start_ms) {
            if let Err(e) = std::fs::remove_dir_all(&path) {
                crate::diag!("[bisect] could not remove {}: {e}", path.display());
            }
        }
    }
}

/// One file to copy.
#[derive(Debug)]
struct Item {
    from: PathBuf,
    rel: PathBuf,
    len: u64,
    /// May share one physical file with its source.
    link: bool,
}

/// Everything a copy does, decided before anything is written: an unreadable
/// entry or a broken link fails here.
#[derive(Debug, Default)]
struct Plan {
    dirs: Vec<PathBuf>,
    items: Vec<Item>,
    tally: Tally,
}

impl Plan {
    fn dir(&mut self, rel: &Path) {
        self.dirs.push(rel.to_path_buf());
    }

    fn file(&mut self, from: PathBuf, rel: PathBuf, link: bool) -> Result<()> {
        let len = std::fs::metadata(&from).map_err(|e| io(&from, e))?.len();
        self.tally.files += 1;
        self.tally.bytes += len;
        self.items.push(Item {
            from,
            rel,
            len,
            link,
        });
        Ok(())
    }

    /// Everything below the folder `from`. Links in it are not followed.
    fn tree(&mut self, from: &Path, rel: &Path) -> Result<()> {
        self.tree_without(from, rel, &|_| false)
    }

    fn tree_without(
        &mut self,
        from: &Path,
        rel: &Path,
        left_out: &dyn Fn(&Path) -> bool,
    ) -> Result<()> {
        if !rel.as_os_str().is_empty() {
            self.dir(rel);
        }
        for entry in std::fs::read_dir(from).map_err(|e| io(from, e))? {
            let entry = entry.map_err(|e| io(from, e))?;
            let rel = rel.join(entry.file_name());
            if left_out(&rel) {
                continue;
            }
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| io(&path, e))?;
            if kind.is_dir() {
                self.tree_without(&path, &rel, left_out)?;
            } else if kind.is_file() {
                self.file(path, rel, false)?;
            } else {
                self.tally.skipped += 1;
            }
        }
        Ok(())
    }
}

fn plan(game_dir: &Path, on: &[ModFile], listed: &HashSet<String>) -> Result<Plan> {
    let mut plan = Plan::default();
    let mod_data = mod_data_roots();
    let left_out = |rel: &Path| mod_data.contains(&folded(rel));
    for entry in std::fs::read_dir(game_dir).map_err(|e| io(game_dir, e))? {
        let entry = entry.map_err(|e| io(game_dir, e))?;
        let (path, rel) = (entry.path(), PathBuf::from(entry.file_name()));
        let name = folded(&rel);
        if name == "mods"
            || LEFT_OUT.contains(&name.as_str())
            || left_out(&rel)
            || is_crash_dump(&name)
        {
            continue;
        }
        // A folder kept elsewhere is part of the game folder; a link deeper in
        // is not followed.
        match content_root::inspect(&path).map_err(|e| io(&path, e))? {
            RootKind::Dir
            | RootKind::Linked {
                resolves_to: Resolved::Dir,
                ..
            } => plan.tree_without(&path, &rel, &left_out)?,
            RootKind::File
            | RootKind::Linked {
                resolves_to: Resolved::File,
                ..
            } => plan.file(path, rel, false)?,
            RootKind::Linked {
                target,
                resolves_to: Resolved::Missing,
            } => {
                return Err(content_root::link_target_missing(
                    &path,
                    &target,
                    Expect::Dir,
                ))
            }
            RootKind::Linked { .. } | RootKind::Other => plan.tally.skipped += 1,
            // Gone since the folder was listed.
            RootKind::Absent => {}
        }
    }
    mods_folder(&mut plan, &game_dir.join("mods"), on, listed)?;
    Ok(plan)
}

/// `mods/`: the mods that are on, and what the registry does not list.
fn mods_folder(
    plan: &mut Plan,
    mods: &Path,
    on: &[ModFile],
    listed: &HashSet<String>,
) -> Result<()> {
    if content_root::has_content(mods, Expect::Dir)? {
        let is_listed = |rel: &Path| {
            let mut parts = rel.iter().skip(1);
            let name = parts.next().and_then(OsStr::to_str).unwrap_or_default();
            parts.next().is_none()
                && listed.contains(name.strip_suffix(".disabled").unwrap_or(name))
        };
        let first = plan.items.len();
        plan.tree_without(mods, Path::new("mods"), &is_listed)?;
        plan.tally.always_on = plan.items[first..]
            .iter()
            .filter(|i| can_be_loaded(&i.rel))
            .count() as u64;
    }
    for m in on {
        let path = mods.join(&m.name);
        // A link is copied as the file it names: a hardlink to it would not be.
        let linked = match content_root::inspect(&path).map_err(|e| io(&path, e))? {
            RootKind::Linked {
                target,
                resolves_to: Resolved::Missing,
            } => {
                return Err(content_root::link_target_missing(
                    &path,
                    &target,
                    Expect::File,
                ))
            }
            kind => kind != RootKind::File,
        };
        let before = plan.tally.bytes;
        plan.file(path, Path::new("mods").join(&m.name), m.shared && !linked)?;
        plan.tally.mod_bytes += plan.tally.bytes - before;
    }
    Ok(())
}

/// Whether a loader may take this file for a mod. What lies in a hidden folder
/// is some mod's cache.
fn can_be_loaded(rel: &Path) -> bool {
    let name = folded(rel);
    [".jar", ".zip", ".litemod"]
        .iter()
        .any(|e| name.ends_with(e))
        && !name.contains("/.")
}

fn is_crash_dump(name: &str) -> bool {
    name.starts_with("hs_err_pid")
        || name.starts_with("replay_pid")
        || name.ends_with(".hprof")
        || name.ends_with(".mdmp")
}

/// Maps, replays and far-away terrain: large, and not part of any cause. The
/// rest of JourneyMap's folder is its settings.
fn mod_data_roots() -> HashSet<String> {
    catalog::ALL
        .iter()
        .flat_map(|item| item.clone_roots())
        .map(|root| match root.rel {
            "journeymap" => "journeymap/data".to_string(),
            rel => folded(Path::new(rel)),
        })
        .collect()
}

/// `rel` as Windows and macOS compare it, with `/` between its parts.
fn folded(rel: &Path) -> String {
    rel.iter()
        .map(|part| catalog::fold(&part.to_string_lossy()))
        .collect::<Vec<_>>()
        .join("/")
}

async fn carry_out(plan: &Plan, to: &Path, progress: Progress<'_>) -> Result<()> {
    for dir in std::iter::once(to.to_path_buf()).chain(plan.dirs.iter().map(|d| to.join(d))) {
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| io(&dir, e))?;
    }
    for item in &plan.items {
        let dest = to.join(&item.rel);
        let policy = if item.link {
            LinkPolicy::LinkIfPossible
        } else {
            LinkPolicy::ForceCopy
        };
        // Its error names the destination; the cause can be either end.
        let placed = store::materialize(&item.from, &dest, policy)
            .await
            .map_err(|e| Error::io(item.from.display().to_string(), e.details()))?;
        if placed == store::Placement::Copied {
            make_writable(&dest).await?;
        }
        progress(item.len);
    }
    Ok(())
}

/// A copy takes the read-only mark along; the game has to write its copy, and
/// the folder has to be removable.
async fn make_writable(path: &Path) -> Result<()> {
    let target = path.to_path_buf();
    tokio::task::spawn_blocking(move || crate::platform::clear_read_only(&target))
        .await
        .map_err(|e| Error::io(path.display().to_string(), e))?
        .map_err(|e| io(path, e))
}

/// Makes room for a new `mc/`. What is left of older ones is removed too.
fn set_old_game_aside(paths: &Paths) -> Result<()> {
    move_aside(
        &paths.mc(),
        &paths.dir().join(format!("{OLD_GAME}{}", stamp())),
    )?;
    for (name, path) in children(&paths.dir()) {
        if name.starts_with(OLD_GAME) {
            if let Err(e) = std::fs::remove_dir_all(&path) {
                crate::diag!("[bisect] could not remove {}: {e}", path.display());
            }
        }
    }
    Ok(())
}

/// Renames a folder out of the way. `false`: there was none. Windows refuses
/// while a program uses it, for a moment (a virus scanner) or for good.
fn move_aside(from: &Path, to: &Path) -> Result<bool> {
    const TRIES: u32 = 10;
    for attempt in 1.. {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(e) if !is_in_use(&e) => return Err(io(from, e)),
            Err(e) if attempt == TRIES => {
                crate::diag!("[bisect] {} is in use: {e}", from.display());
                return Err(Error::BisectProgramOpen);
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
    unreachable!("the loop above only ends by returning")
}

fn is_in_use(e: &std::io::Error) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    cfg!(windows)
        && (e.kind() == ErrorKind::PermissionDenied
            || e.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
}

/// The entries of a folder by name; none when it is not there.
fn children(dir: &Path) -> Vec<(String, PathBuf)> {
    match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .flatten()
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
            .collect(),
        Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            crate::diag!("[bisect] could not list {}: {e}", dir.display());
            Vec::new()
        }
    }
}

/// `<unix ms>-<n>`: unique, and it tells the sweep which session made it.
fn stamp() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = crate::mods::trash::unix_ms(std::time::SystemTime::now());
    format!("{now}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn io(path: &Path, e: std::io::Error) -> Error {
    Error::io(path.display().to_string(), e)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| Error::io("<bisect>", e))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content_root::test_links::link_dir;
    use std::collections::BTreeMap;

    fn quiet() -> impl Fn(u64) + Send + Sync {
        |_| {}
    }

    fn put(root: &Path, rel: &str, bytes: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }

    fn read(root: &Path, rel: &str) -> Option<String> {
        std::fs::read_to_string(root.join(rel)).ok()
    }

    /// Every file below `root` with its bytes.
    fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
        fn go(dir: &Path, root: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                let rel = p
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if e.file_type().unwrap().is_dir() {
                    out.insert(format!("{rel}/"), Vec::new());
                    go(&p, root, out);
                } else {
                    out.insert(rel, std::fs::read(&p).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        go(root, root, &mut out);
        out
    }

    fn modfile(name: &str, shared: bool) -> ModFile {
        ModFile {
            name: name.into(),
            shared,
        }
    }

    struct Setup {
        _td: tempfile::TempDir,
        root: PathBuf,
        game: PathBuf,
        paths: Paths,
        on: Vec<ModFile>,
        listed: HashSet<String>,
    }

    fn setup() -> Setup {
        let td = tempfile::tempdir().unwrap();
        let root = td.path().join("inst");
        let game = root.join(".minecraft");
        for (rel, bytes) in [
            ("mods/a.jar", "A"),
            ("mods/b.jar", "B"),
            ("mods/off.jar.disabled", "OFF"),
            ("mods/1.12.2/extra.jar", "EXTRA"),
            ("mods/notes.txt", "n"),
            ("config/a.toml", "x=1"),
            ("config/deep/er/b.json", "{}"),
            ("kubejs/startup.js", "//"),
            ("resourcepacks/p.zip", "PACK"),
            ("options.txt", "lang:en_us"),
            ("saves/World/level.dat", "LEVEL"),
            ("saves/World/region/r.0.0.mca", "REGION"),
            ("saves/Other/level.dat", "OTHER"),
            ("logs/latest.log", "log"),
            ("crash-reports/crash-1.txt", "crash"),
            ("hs_err_pid1.log", "native"),
            ("XaeroWaypoints/w/1.txt", "map"),
            ("journeymap/data/mp/x", "map"),
            ("journeymap/config/j", "cfg"),
            (".fabric/cache", "c"),
        ] {
            put(&game, rel, bytes);
        }
        let paths = Paths::new(&root);
        std::fs::create_dir_all(paths.dir()).unwrap();
        Setup {
            _td: td,
            root,
            game,
            paths,
            on: vec![modfile("a.jar", true), modfile("b.jar", false)],
            listed: ["a.jar", "b.jar", "off.jar"].map(String::from).into(),
        }
    }

    fn names(names: &[&str]) -> HashSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    async fn base(s: &Setup) -> Tally {
        build_base(&s.game, &s.paths.base(), &s.on, &s.listed, &quiet())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn the_copy_has_what_can_matter_and_nothing_else() {
        let s = setup();
        let got = base(&s).await;
        let files: Vec<String> = tree(&s.paths.base())
            .into_keys()
            .filter(|k| !k.ends_with('/'))
            .collect();
        assert_eq!(
            files,
            [
                "config/a.toml",
                "config/deep/er/b.json",
                "journeymap/config/j",
                "kubejs/startup.js",
                "mods/1.12.2/extra.jar",
                "mods/a.jar",
                "mods/b.jar",
                "mods/notes.txt",
                "options.txt",
                "resourcepacks/p.zip",
            ]
        );
        assert_eq!(got.always_on, 1, "a text file is no mod");
        assert_eq!(got.skipped, 0);
    }

    #[tokio::test]
    async fn measuring_first_gives_the_numbers_of_the_copy() {
        let s = setup();
        let before = measure(&s.game, &s.on, &s.listed).unwrap();
        let after = base(&s).await;
        assert_eq!(before, after);
        assert!(before.bytes > 0);
    }

    #[tokio::test]
    async fn the_instance_does_not_change_whatever_the_game_does_to_the_copy() {
        let s = setup();
        let before = tree(&s.game);
        base(&s).await;
        let all = names(&["a.jar", "b.jar"]);
        let saves = s.game.join("saves");
        for _ in 0..2 {
            rebuild(&s.paths, &all, &all, Some((&saves, "World")), &quiet())
                .await
                .unwrap();
            // What the game writes is anything but the jars it has open.
            for rel in tree(&s.paths.mc()).into_keys() {
                if !rel.ends_with('/') && !rel.ends_with(".jar") {
                    std::fs::write(s.paths.mc().join(&rel), b"changed by the game").unwrap();
                }
            }
            std::fs::remove_file(s.paths.mc().join("mods/a.jar")).unwrap();
        }
        assert_eq!(remove(&s.paths).unwrap(), None);
        assert!(!s.paths.dir().exists());
        assert_eq!(tree(&s.game), before);
    }

    #[tokio::test]
    async fn every_launch_starts_from_the_same_files() {
        let s = setup();
        base(&s).await;
        let all = names(&["a.jar", "b.jar"]);
        rebuild(&s.paths, &all, &all, None, &quiet()).await.unwrap();
        let first = tree(&s.paths.mc());
        put(&s.paths.mc(), "config/a.toml", "x=broken");
        put(&s.paths.mc(), "config/new.toml", "new");
        rebuild(&s.paths, &all, &all, None, &quiet()).await.unwrap();
        assert_eq!(tree(&s.paths.mc()), first);
        // The one before is gone too.
        let left: Vec<_> = std::fs::read_dir(s.paths.dir())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().into_string().unwrap())
            .filter(|n| n.starts_with(OLD_GAME))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[tokio::test]
    async fn a_read_only_file_can_be_written_in_the_copy_and_stays_read_only_in_the_instance() {
        let s = setup();
        let real = s.game.join("options.txt");
        let mut p = std::fs::metadata(&real).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(&real, p).unwrap();
        base(&s).await;
        let none = HashSet::new();
        for _ in 0..2 {
            rebuild(&s.paths, &none, &none, None, &quiet())
                .await
                .unwrap();
            put(&s.paths.mc(), "options.txt", "changed");
        }
        assert!(std::fs::metadata(&real).unwrap().permissions().readonly());
        assert_eq!(remove(&s.paths).unwrap(), None);
    }

    #[tokio::test]
    async fn only_the_chosen_mods_are_on_and_unlisted_ones_always_are() {
        let s = setup();
        base(&s).await;
        rebuild(
            &s.paths,
            &names(&["b.jar"]),
            &names(&["a.jar", "b.jar"]),
            None,
            &quiet(),
        )
        .await
        .unwrap();
        let mc = s.paths.mc();
        assert_eq!(read(&mc, "mods/a.jar"), None);
        assert_eq!(read(&mc, "mods/b.jar").as_deref(), Some("B"));
        assert_eq!(read(&mc, "mods/1.12.2/extra.jar").as_deref(), Some("EXTRA"));
        assert!(!mc.join("saves").exists());
    }

    #[tokio::test]
    async fn the_chosen_world_is_taken_afresh_from_the_instance() {
        let s = setup();
        base(&s).await;
        let none = HashSet::new();
        let saves = s.game.join("saves");
        rebuild(&s.paths, &none, &none, Some((&saves, "World")), &quiet())
            .await
            .unwrap();
        put(&s.paths.mc(), "saves/World/level.dat", "ruined");
        put(&s.game, "saves/World/level.dat", "LEVEL 2");
        rebuild(&s.paths, &none, &none, Some((&saves, "World")), &quiet())
            .await
            .unwrap();
        assert_eq!(
            read(&s.paths.mc(), "saves/World/level.dat").as_deref(),
            Some("LEVEL 2")
        );
        assert!(!s.paths.mc().join("saves/Other").exists());
    }

    #[tokio::test]
    async fn a_world_that_is_gone_is_an_error() {
        let s = setup();
        base(&s).await;
        let none = HashSet::new();
        let saves = s.game.join("saves");
        let got = rebuild(&s.paths, &none, &none, Some((&saves, "Gone")), &quiet()).await;
        assert!(matches!(got, Err(Error::WorldNotFound { .. })), "{got:?}");
    }

    #[tokio::test]
    async fn linked_folders_are_copied_as_files_and_links_inside_are_counted() {
        let s = setup();
        let elsewhere = s.root.join("elsewhere");
        put(&elsewhere, "shared.toml", "s");
        std::fs::remove_dir_all(s.game.join("config")).unwrap();
        link_dir(&elsewhere, &s.game.join("config"));
        link_dir(&elsewhere, &s.game.join("kubejs").join("linked"));
        let got = base(&s).await;
        let copy = s.paths.base().join("config");
        assert!(!std::fs::symlink_metadata(&copy).unwrap().is_symlink());
        assert_eq!(read(&copy, "shared.toml").as_deref(), Some("s"));
        assert_eq!(got.skipped, 1);
        assert!(!s.paths.base().join("kubejs/linked").exists());
    }

    #[tokio::test]
    async fn a_link_to_a_missing_folder_is_an_error_not_an_empty_folder() {
        let s = setup();
        let gone = s.root.join("gone");
        std::fs::create_dir_all(&gone).unwrap();
        link_dir(&gone, &s.game.join("scripts"));
        std::fs::remove_dir(&gone).unwrap();
        assert!(matches!(
            measure(&s.game, &s.on, &s.listed),
            Err(Error::LinkTargetMissing { .. })
        ));
        let got = build_base(&s.game, &s.paths.base(), &s.on, &s.listed, &quiet()).await;
        assert!(matches!(got, Err(Error::LinkTargetMissing { .. })));
    }

    #[tokio::test]
    async fn a_mod_that_is_listed_but_gone_is_an_error() {
        let mut s = setup();
        s.on.push(modfile("gone.jar", true));
        assert!(
            build_base(&s.game, &s.paths.base(), &s.on, &s.listed, &quiet())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn progress_adds_up_to_the_bytes_copied() {
        let s = setup();
        let sum = AtomicU64::new(0);
        let got = build_base(&s.game, &s.paths.base(), &s.on, &s.listed, &|n| {
            sum.fetch_add(n, Ordering::Relaxed);
        })
        .await
        .unwrap();
        assert_eq!(sum.load(Ordering::Relaxed), got.bytes);
    }

    /// A program whose working folder is the last copy (a crash window, a game
    /// that restarted itself) keeps the folder from being renamed on Windows.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_program_still_in_the_last_copy_refuses_the_next_one() {
        let s = setup();
        base(&s).await;
        let none = HashSet::new();
        rebuild(&s.paths, &none, &none, None, &quiet())
            .await
            .unwrap();
        put(&s.paths.mc(), "keep.txt", "still here");
        use std::os::windows::fs::OpenOptionsExt;
        // No sharing at all, as a working folder is held.
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(s.paths.mc().join("keep.txt"))
            .unwrap();
        let got = rebuild(&s.paths, &none, &none, None, &quiet()).await;
        assert!(matches!(got, Err(Error::BisectProgramOpen)), "{got:?}");
        assert!(matches!(remove(&s.paths), Err(Error::BisectProgramOpen)));
        drop(held);
        assert_eq!(
            read(&s.paths.mc(), "keep.txt").as_deref(),
            Some("still here")
        );
        rebuild(&s.paths, &none, &none, None, &quiet())
            .await
            .unwrap();
    }

    #[test]
    fn the_sweep_takes_leftovers_of_earlier_sessions_only() {
        let s = setup();
        let meta = s.paths.dir().parent().unwrap().to_path_buf();
        for dir in ["bisect.new-100-0", "bisect.old-100-1", "bisect.new-900-0"] {
            put(&meta, &format!("{dir}/base/x"), "x");
        }
        put(&s.paths.dir(), "session.json", "{}");
        put(&meta, "installed-mods.json", "{}");
        sweep(&s.root, 500);
        let mut left: Vec<String> = std::fs::read_dir(&meta)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["bisect", "bisect.new-900-0", "installed-mods.json"]);
        // An instance that never searched.
        sweep(&s.root.join("nothing"), 500);
    }
}
