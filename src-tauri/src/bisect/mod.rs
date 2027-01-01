//! Find the mod that breaks the game: a guided search over launches of a
//! temporary copy of an instance. The instance itself is only read.
//! Spec 2027-01-01.
//!
//! This file is everything a search does to the disk, on plain paths. The
//! caller holds the instance's write claim during [`begin`], [`prepare`] and
//! [`finish`]; the launch itself is `launch::spawn`'s.

pub mod crash;
pub mod needs;
pub mod search;
pub mod session;
pub mod trial;
pub mod view;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::bisect::crash::Crash;
use crate::bisect::search::{SearchInput, Set, Step};
use crate::bisect::session::{
    Exit, Loaded, Pinned, Said, SearchedMod, Session, Symptom, Trial, THIS_LAUNCHER,
};
use crate::bisect::trial::{ModFile, Paths, Progress, Tally};
use crate::error::{Error, Result};
use crate::instances::schema::{InstanceFile, LoaderKind};
use crate::journal::{JournalEntry, JournalEvent, LaunchOutcome};
use crate::mods::platform::InstalledMod;
use crate::platform::ImageMatch;

/// Journal rows looked through for the last good launch and the last crash.
const JOURNAL_ROWS: usize = 500;
/// The end of a log that is read for a crash.
const LOG_TAIL_BYTES: u64 = 2 * 1024 * 1024;

/// Where a test launch runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrialRun {
    pub game_dir: PathBuf,
    pub logs_dir: PathBuf,
}

/// A test launch that is ready to start.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub run: TrialRun,
    pub pinned: Pinned,
    pub world: Option<String>,
}

/// What the start screen says before anything is copied.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub mods: usize,
    pub suspects: usize,
    pub launches: usize,
    pub tally: Tally,
    pub world_bytes: u64,
    /// Room the search needs at its largest.
    pub needed: u64,
    /// `None`: could not be told.
    pub free: Option<u64>,
}

/// What the instance tells about a search in it.
struct Gathered {
    on: Vec<InstalledMod>,
    files: Vec<ModFile>,
    listed: HashSet<String>,
    input: SearchInput,
    previous: Option<Crash>,
}

fn game_dir(root: &Path) -> PathBuf {
    root.join(".minecraft")
}

async fn gather(root: &Path, instance: &InstanceFile, cache: Option<&Path>) -> Result<Gathered> {
    let parsed = crate::mods::preflight::parse_instance(
        root,
        cache,
        instance.loader,
        &instance.mc_version,
        instance.loader_version.as_deref(),
    )
    .await?;
    let all = crate::mods::installed::list(root).await?;
    let listed = all.iter().map(|m| m.filename.clone()).collect();
    let on: Vec<InstalledMod> = all.into_iter().filter(|m| m.enabled).collect();
    let members: Vec<String> = on.iter().map(|m| m.sha1.clone()).collect();

    let (languages, journal, previous) = {
        let (root, loader) = (root.to_path_buf(), instance.loader);
        let jars: Vec<(String, String)> = on
            .iter()
            .map(|m| (m.sha1.clone(), m.filename.clone()))
            .collect();
        blocking(move || {
            let mods = crate::mods::installed::mods_dir(&root);
            let languages: HashMap<String, String> =
                if matches!(loader, LoaderKind::Forge | LoaderKind::NeoForge) {
                    jars.iter()
                        .filter_map(|(sha, file)| {
                            Some((sha.clone(), needs::language_of(&mods.join(file), loader)?))
                        })
                        .collect()
                } else {
                    HashMap::new()
                };
            // Both only order the search: without them it takes more launches.
            let journal = crate::journal::read(&root, JOURNAL_ROWS).unwrap_or_else(|e| {
                crate::diag!("[bisect] the journal could not be read: {e}");
                Vec::new()
            });
            let previous = last_crash(&game_dir(&root), &journal);
            Ok((languages, journal, previous))
        })
        .await?
    };

    let mut suspects: HashSet<String> = needs::changed_since_last_good(&journal, &on)
        .into_iter()
        .collect();
    if let Some(crash) = &previous {
        suspects.extend(needs::with_ids(&parsed, &members, &crash.named));
    }
    let input = needs::search_input(&parsed, &members, &languages, &suspects);
    let files = on
        .iter()
        .map(|m| ModFile {
            name: m.filename.clone(),
            shared: m.source.is_some(),
        })
        .collect();
    Ok(Gathered {
        on,
        files,
        listed,
        input,
        previous,
    })
}

pub async fn preview(
    root: &Path,
    instance: &InstanceFile,
    cache: Option<&Path>,
    world: Option<&str>,
) -> Result<Preview> {
    let found = gather(root, instance, cache).await?;
    let launches = match search::next(&found.input, &[], false) {
        Step::Launch(l) => l.left,
        Step::End(_) => 0,
    };
    let (mods, suspects) = (found.on.len(), found.input.suspects.len());
    let (root, world) = (root.to_path_buf(), world.map(str::to_string));
    blocking(move || {
        let game = game_dir(&root);
        let tally = trial::measure(&game, &found.files, &found.listed)?;
        let world = world_bytes(&game, world.as_deref())?;
        Ok(Preview {
            mods,
            suspects,
            launches,
            tally,
            world_bytes: world,
            needed: room_needed(&tally, world),
            free: crate::platform::free_disk_bytes_nearest(&root),
        })
    })
    .await
}

/// Copies the instance and writes the record of a new search. Nothing is left
/// of it when it fails. `expect` is told once how many bytes `progress` will
/// add up to.
pub async fn begin(
    root: &Path,
    instance: &InstanceFile,
    cache: Option<&Path>,
    symptom: Symptom,
    world: Option<String>,
    expect: Progress<'_>,
    progress: Progress<'_>,
) -> Result<()> {
    let paths = Paths::new(root);
    {
        let paths = paths.clone();
        blocking(move || match session::load(&paths.session()) {
            Loaded::Session(_) => Err(Error::BisectNothingToDo),
            Loaded::Unreadable => Err(Error::BisectUnreadable),
            // A folder without a record is no search.
            Loaded::None => trial::remove(&paths).map(|_| ()),
        })
        .await?;
    }
    let found = gather(root, instance, cache).await?;
    if found.on.is_empty() {
        return Err(Error::BisectNothingToDo);
    }
    let bytes = {
        let (root, world) = (root.to_path_buf(), world.clone());
        let (files, listed) = (found.files.clone(), found.listed.clone());
        blocking(move || {
            let game = game_dir(&root);
            let tally = trial::measure(&game, &files, &listed)?;
            let world = world_bytes(&game, world.as_deref())?;
            enough_room(
                room_needed(&tally, world),
                crate::platform::free_disk_bytes_nearest(&root),
            )?;
            Ok(tally.bytes)
        })
        .await?
    };
    expect(bytes);

    let building = paths.building();
    let built = build(
        root, &building, instance, symptom, world, found, progress, &paths,
    )
    .await;
    if built.is_err() {
        if let Err(e) = tokio::fs::remove_dir_all(&building).await {
            if e.kind() != std::io::ErrorKind::NotFound {
                // The next start sweeps it.
                crate::diag!("[bisect] could not remove {}: {e}", building.display());
            }
        }
    }
    built
}

#[allow(clippy::too_many_arguments)]
async fn build(
    root: &Path,
    building: &Path,
    instance: &InstanceFile,
    symptom: Symptom,
    world: Option<String>,
    found: Gathered,
    progress: Progress<'_>,
    paths: &Paths,
) -> Result<()> {
    let tally = trial::build_base(
        &game_dir(root),
        &building.join("base"),
        &found.files,
        &found.listed,
        progress,
    )
    .await?;
    let session = Session {
        version: session::VERSION,
        symptom,
        world,
        pinned: Pinned::of(instance),
        mods: found
            .on
            .iter()
            .map(|m| SearchedMod {
                sha1: m.sha1.clone(),
                filename: m.filename.clone(),
                name: m.name.clone(),
                version: m.version_number.clone(),
            })
            .collect(),
        requires: found.input.requires,
        first: found.input.first,
        suspects: found.input.suspects,
        base_bytes: tally.bytes,
        always_on: tally.always_on,
        skipped: tally.skipped,
        previous: found.previous.and_then(|c| c.signature),
        answers: Vec::new(),
        partner_asked: false,
        trial: Trial::Idle,
    };
    let (building, dir) = (building.to_path_buf(), paths.dir());
    blocking(move || {
        session::save(&building.join("session.json"), &session)?;
        std::fs::rename(&building, &dir).map_err(|e| Error::io(dir.display().to_string(), e))
    })
    .await
}

/// Builds the game folder of the next test launch and notes that it starts.
/// `probe` tells what a process is, for a test launch an earlier Lucerna left.
pub async fn prepare(
    root: &Path,
    instance: &InstanceFile,
    game_closed_confirmed: bool,
    probe: fn(u32) -> ImageMatch,
    expect: Progress<'_>,
    progress: Progress<'_>,
) -> Result<Prepared> {
    let paths = Paths::new(root);
    let (mut session, launch) = {
        let (paths, instance) = (paths.clone(), instance.clone());
        blocking(move || {
            let mut s = read(&paths)?;
            if !s.pinned.same_game(&instance) {
                return Err(Error::BisectInstanceChanged);
            }
            left_running(&s.trial, game_closed_confirmed, probe)?;
            let launch = s.next_launch()?;
            Ok((s, launch))
        })
        .await?
    };
    let all: HashSet<String> = session.mods.iter().map(|m| m.filename.clone()).collect();
    let on = names(&session, &launch.on);
    let saves = game_dir(root).join("saves");
    let world = session.world.clone();
    expect(prepare_bytes(root, session.base_bytes, world.clone()).await?);
    trial::rebuild(
        &paths,
        &on,
        &all,
        world.as_deref().map(|w| (saves.as_path(), w)),
        progress,
    )
    .await?;
    let run = TrialRun {
        game_dir: paths.mc(),
        logs_dir: paths.logs(),
    };
    let pinned = session.pinned.clone();
    let logs = run.logs_dir.clone();
    blocking(move || {
        // Only the last launch is read.
        if let Err(e) = std::fs::remove_dir_all(&logs) {
            if e.kind() != std::io::ErrorKind::NotFound {
                crate::diag!("[bisect] could not remove {}: {e}", logs.display());
            }
        }
        std::fs::create_dir_all(&logs).map_err(|e| Error::io(logs.display().to_string(), e))?;
        session.starting(&launch);
        session::save(&paths.session(), &session)
    })
    .await?;
    Ok(Prepared { run, pinned, world })
}

/// What a rebuild goes through: the pristine copy and the world as it is now.
async fn prepare_bytes(root: &Path, base: u64, world: Option<String>) -> Result<u64> {
    let game = game_dir(root);
    blocking(move || Ok(base + world_bytes(&game, world.as_deref())?)).await
}

fn names(session: &Session, set: &Set) -> HashSet<String> {
    set.iter()
        .map(|&m| session.mods[m].filename.clone())
        .collect()
}

/// Refuses while a test launch an earlier Lucerna started may still run. One of
/// this Lucerna is over: the caller's write claim says nothing runs.
fn left_running(
    trial: &Trial,
    game_closed_confirmed: bool,
    probe: fn(u32) -> ImageMatch,
) -> Result<()> {
    let seen = match trial {
        Trial::Running { launcher, .. } | Trial::Starting { launcher, .. }
            if *launcher == *THIS_LAUNCHER =>
        {
            return Ok(())
        }
        Trial::Running { pid, .. } => probe(*pid),
        Trial::Starting { .. } => ImageMatch::Unknown,
        Trial::Idle | Trial::Exited { .. } => return Ok(()),
    };
    match seen {
        ImageMatch::No => Ok(()),
        ImageMatch::Yes => Err(Error::BisectGameRunning),
        ImageMatch::Unknown if game_closed_confirmed => Ok(()),
        ImageMatch::Unknown => Err(Error::BisectAskGameClosed),
    }
}

/// The game of a test launch runs. A record that cannot be written is logged:
/// the launch goes on, and its end is recorded all the same.
pub fn mark_running(root: &Path, pid: u32) {
    log_failure(
        "note the running game",
        update(root, |s| {
            s.running(pid);
            Ok(())
        }),
    );
}

/// It did not start.
pub fn mark_not_started(root: &Path) {
    log_failure(
        "take the launch back",
        update(root, |s| {
            s.not_started();
            Ok(())
        }),
    );
}

/// A test launch is over: what it left is read before anything can rebuild its
/// folder.
pub fn record_exit(root: &Path, code: i32, stopped: bool, log: &Path) {
    let exit = Exit {
        crash: crash_of(&Paths::new(root).mc(), code, stopped, log),
    };
    log_failure(
        "record how the game ended",
        update(root, |s| {
            s.exited(exit);
            Ok(())
        }),
    );
}

pub fn answer(root: &Path, said: Said) -> Result<()> {
    update(root, |s| s.answer(said))
}

pub fn undo(root: &Path) -> Result<()> {
    update(root, Session::undo)
}

pub fn ask_partner(root: &Path) -> Result<()> {
    update(root, Session::ask_partner)
}

/// Ends the search. `Some`: a folder that could not be removed.
pub fn finish(root: &Path) -> Result<Option<PathBuf>> {
    let _one_at_a_time = lock();
    trial::remove(&Paths::new(root))
}

fn read(paths: &Paths) -> Result<Session> {
    match session::load(&paths.session()) {
        Loaded::Session(s) => Ok(*s),
        Loaded::Unreadable => Err(Error::BisectUnreadable),
        Loaded::None => Err(Error::BisectNothingToDo),
    }
}

/// Records are small and seldom written: one lock for all of them.
fn lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

fn update(root: &Path, change: impl FnOnce(&mut Session) -> Result<()>) -> Result<()> {
    let _one_at_a_time = lock();
    let paths = Paths::new(root);
    let mut session = read(&paths)?;
    change(&mut session)?;
    session::save(&paths.session(), &session)
}

fn log_failure(what: &str, done: Result<()>) {
    if let Err(e) = done {
        crate::diag!("[bisect] could not {what}: {e}");
    }
}

fn world_bytes(game: &Path, world: Option<&str>) -> Result<u64> {
    let Some(world) = world else { return Ok(0) };
    let dir = crate::worlds::world_dir_at(&game.join("saves"), world)?;
    Ok(crate::worlds::fs::dir_size_and_mtime(&dir)?.0)
}

/// The pristine copy, the folder of one launch (its mods are links), the world,
/// and something for the game to write.
fn room_needed(tally: &Tally, world: u64) -> u64 {
    2 * tally.bytes - tally.mod_bytes + world + trial::SPARE_BYTES
}

/// Free space that could not be told does not stop the search: a full disk
/// fails the copy, and that is undone.
fn enough_room(needed: u64, free: Option<u64>) -> Result<()> {
    match free {
        Some(free) if free < needed => Err(Error::BisectNoSpace {
            needed: needed as f64,
            free: free as f64,
        }),
        _ => Ok(()),
    }
}

/// How a launch in `game` ended: `Some` when it crashed.
fn crash_of(game: &Path, code: i32, stopped: bool, log: &Path) -> Option<Crash> {
    let report = newest(&game.join("crash-reports"), |n| n.ends_with(".txt"), None);
    let native = newest(game, is_native_dump, None);
    if report.is_none() && native.is_none() && (stopped || code == 0) {
        return None;
    }
    Some(read_crash(report, native, Some(log)))
}

/// The newest crash of the instance itself, by its journal.
fn last_crash(game: &Path, journal: &[JournalEntry]) -> Option<Crash> {
    journal.iter().find_map(|e| {
        let JournalEvent::Launch {
            outcome: LaunchOutcome::Crashed,
            duration_seconds,
            log_path,
            ..
        } = &e.event
        else {
            return None;
        };
        // The row is written right after the game ends.
        let ended = UNIX_EPOCH + Duration::from_millis(e.at_unix_ms as u64);
        let started = ended - Duration::from_secs_f64(duration_seconds.max(0.0) + 10.0);
        let window = Some((started, ended + Duration::from_secs(10)));
        let report = newest(&game.join("crash-reports"), |n| n.ends_with(".txt"), window);
        let native = newest(game, is_native_dump, window);
        Some(read_crash(
            report,
            native,
            log_path.as_deref().map(Path::new),
        ))
    })
}

fn is_native_dump(name: &str) -> bool {
    name.starts_with("hs_err_pid") && name.ends_with(".log")
}

fn read_crash(report: Option<PathBuf>, native: Option<PathBuf>, log: Option<&Path>) -> Crash {
    let text = |path: &Path| match crate::logs::read::read_with_cap(path, LOG_TAIL_BYTES) {
        Ok(text) => Some(text),
        Err(e) => {
            crate::diag!("[bisect] could not read {}: {e}", path.display());
            None
        }
    };
    let report = report.and_then(|p| text(&p));
    let native = native.and_then(|p| text(&p));
    let log = log.and_then(text).unwrap_or_default();
    crash::read(report.as_deref(), native.as_deref(), &log)
}

/// The newest file of `dir` whose name `fits`, written in the time `window`.
fn newest(
    dir: &Path,
    fits: impl Fn(&str) -> bool,
    window: Option<(SystemTime, SystemTime)>,
) -> Option<PathBuf> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                crate::diag!("[bisect] could not list {}: {e}", dir.display());
            }
            return None;
        }
    };
    entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(&fits))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .filter(|(at, _)| window.is_none_or(|(from, to)| (from..=to).contains(at)))
        .max_by_key(|(at, _)| *at)
        .map(|(_, path)| path)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| Error::io("<bisect>", e))?
}

#[cfg(test)]
mod tests;
