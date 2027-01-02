//! The search for the mod that breaks the game (spec 2027-01-01 §8).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::ipc::Channel;

use crate::bisect::session::{Said, Symptom};
use crate::bisect::view::{self, BisectState, Live};
use crate::bisect::{session, trial};
use crate::error::Error;
use crate::instances::schema::InstanceFile;

/// What the start screen says before anything is copied.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct BisectPreview {
    pub mods: u32,
    pub suspects: u32,
    /// Launches it takes at least; an estimate.
    pub launches: u32,
    /// What the copy takes, the world included.
    pub copy_bytes: f64,
    pub needed_bytes: f64,
    /// `null`: could not be told.
    pub free_bytes: Option<f64>,
    /// Files in the mods folder Lucerna does not list: on in every launch.
    pub always_on: f64,
    /// Links inside the copied folders, which are not followed.
    pub skipped: f64,
}

/// Progress of a copy, in bytes.
#[derive(Debug, Clone, Copy, Serialize, specta::Type)]
pub struct BisectProgress {
    pub done: f64,
    pub total: f64,
}

/// A test launch ended: the state is worth reading again.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct BisectChanged {
    pub instance_id: String,
}

#[tauri::command]
#[specta::specta]
pub async fn bisect_state(
    app: tauri::AppHandle,
    instance_id: String,
) -> Result<BisectState, Error> {
    let (root, instance) = target(&app, &instance_id)?;
    state_of(root, instance, instance_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn bisect_preview(
    app: tauri::AppHandle,
    instance_id: String,
    world: Option<String>,
) -> Result<BisectPreview, Error> {
    let (root, instance) = target(&app, &instance_id)?;
    let cache = super::jar_scan_cache_path(&app);
    let p = crate::bisect::preview(&root, &instance, cache.as_deref(), world.as_deref()).await?;
    Ok(BisectPreview {
        mods: p.mods as u32,
        suspects: p.suspects as u32,
        launches: p.launches as u32,
        copy_bytes: (p.tally.bytes + p.world_bytes) as f64,
        needed_bytes: p.needed as f64,
        free_bytes: p.free.map(|b| b as f64),
        always_on: p.tally.always_on as f64,
        skipped: p.tally.skipped as f64,
    })
}

/// Copies the instance and starts a search. Holds the instance's write claim:
/// nothing may change what is being copied.
#[tauri::command]
#[specta::specta]
pub async fn bisect_begin(
    app: tauri::AppHandle,
    instance_id: String,
    symptom: Symptom,
    world: Option<String>,
    on_progress: Channel<BisectProgress>,
) -> Result<BisectState, Error> {
    crate::data_root::reject_if_root_unusable(&app)?;
    let claim = crate::instances::maintenance::claim_write(&instance_id)?;
    let (root, instance) = target(&app, &instance_id)?;
    let cache = super::jar_scan_cache_path(&app);
    let report = Reporter::new(on_progress);
    crate::bisect::begin(
        &root,
        &instance,
        cache.as_deref(),
        symptom,
        world,
        &|total| report.expect(total),
        &|n| report.add(n),
    )
    .await?;
    let state = state_of(root, instance, instance_id).await;
    drop(claim);
    state
}

/// Starts the game with the next set of mods, in the temporary copy.
#[tauri::command]
#[specta::specta]
pub async fn bisect_launch(
    app: tauri::AppHandle,
    instance_id: String,
    game_closed_confirmed: bool,
    on_progress: Channel<BisectProgress>,
) -> Result<(), Error> {
    let _launching = Launching::begin(&instance_id).ok_or(Error::InstanceBusy)?;
    let (root, _) = target(&app, &instance_id)?;
    // The checks of an ordinary launch, before the minutes a copy can take.
    let inputs = super::instances::launch_gates(&app, &instance_id, None).await?;
    let prepared = prepare_launch_folder(
        &instance_id,
        root.clone(),
        inputs.instance.clone(),
        game_closed_confirmed,
        Reporter::new(on_progress),
    )
    .await?;
    let started = start(&app, &instance_id, inputs, prepared).await;
    if started.is_err() {
        blocking(move || {
            crate::bisect::mark_not_started(&root);
            Ok(())
        })
        .await?;
    }
    started
}

/// Under the instance's write claim: its world and its mods are read.
async fn prepare_launch_folder(
    instance_id: &str,
    root: PathBuf,
    instance: InstanceFile,
    game_closed_confirmed: bool,
    report: Reporter,
) -> Result<crate::bisect::Prepared, Error> {
    let claim = crate::instances::maintenance::claim_write(instance_id)?;
    let prepared = crate::bisect::prepare(
        &root,
        &instance,
        game_closed_confirmed,
        |pid| crate::platform::process_image_probe(pid, "java"),
        &|total| report.expect(total),
        &|n| report.add(n),
    )
    .await;
    drop(claim);
    prepared
}

async fn start(
    app: &tauri::AppHandle,
    instance_id: &str,
    inputs: super::instances::LaunchInputs,
    prepared: crate::bisect::Prepared,
) -> Result<(), Error> {
    let mut instance = inputs.instance;
    prepared.pinned.apply_to(&mut instance);
    let quick_play = match prepared.world {
        Some(world) if super::instances::quick_play_supported(app, &inputs.effective_id)? => {
            Some(crate::launch::QuickPlay::Singleplayer { world })
        }
        _ => None,
    };
    let crate::launch::Started { java_notice, .. } = crate::launch::start(
        &instance,
        &inputs.effective_id,
        &inputs.account,
        app,
        quick_play.as_ref(),
        &crate::launch::LaunchOptions {
            skip_settings_sync: true,
            ..Default::default()
        },
        Some(&prepared.run),
    )
    .await?;
    super::instances::tell_java_notice(app, instance_id, java_notice);
    super::instances::tell_not_renewed(app, instance_id, &inputs.account, inputs.not_renewed);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn bisect_answer(
    app: tauri::AppHandle,
    instance_id: String,
    said: Said,
) -> Result<BisectState, Error> {
    change(&app, instance_id, move |root| {
        crate::bisect::answer(root, said)
    })
    .await
}

/// Takes the last answer back: its question is asked again.
#[tauri::command]
#[specta::specta]
pub async fn bisect_undo(app: tauri::AppHandle, instance_id: String) -> Result<BisectState, Error> {
    change(&app, instance_id, crate::bisect::undo).await
}

/// Goes on to find what the cause conflicts with.
#[tauri::command]
#[specta::specta]
pub async fn bisect_ask_partner(
    app: tauri::AppHandle,
    instance_id: String,
) -> Result<BisectState, Error> {
    change(&app, instance_id, crate::bisect::ask_partner).await
}

/// Ends the search and deletes the temporary copy. Returns the folder that
/// could not be removed; the next start of Lucerna tries again.
#[tauri::command]
#[specta::specta]
pub async fn bisect_finish(
    app: tauri::AppHandle,
    instance_id: String,
) -> Result<Option<String>, Error> {
    crate::data_root::reject_if_root_unusable(&app)?;
    let claim = crate::instances::maintenance::claim_write(&instance_id)?;
    let _launching = Launching::begin(&instance_id).ok_or(Error::InstanceBusy)?;
    let root = root(&app, &instance_id)?;
    let left = blocking(move || crate::bisect::finish(&root)).await;
    drop(claim);
    Ok(left?.map(|p| p.display().to_string()))
}

/// An answer changes only the record of the search, so the instance may be
/// played meanwhile; a test launch must not be under way.
async fn change(
    app: &tauri::AppHandle,
    instance_id: String,
    what: impl FnOnce(&std::path::Path) -> Result<(), Error> + Send + 'static,
) -> Result<BisectState, Error> {
    crate::data_root::reject_if_root_unusable(app)?;
    let _launching = Launching::begin(&instance_id).ok_or(Error::InstanceBusy)?;
    let (root, instance) = target(app, &instance_id)?;
    let live = live(&instance_id);
    blocking(move || {
        let path = trial::Paths::new(&root).session();
        if view::trial_runs(&session::load(&path), live) {
            return Err(Error::BisectGameRunning);
        }
        what(&root)?;
        let live = Live {
            launching: false,
            ..live
        };
        Ok(view::state(session::load(&path), &instance, live))
    })
    .await
}

async fn state_of(
    root: PathBuf,
    instance: InstanceFile,
    instance_id: String,
) -> Result<BisectState, Error> {
    blocking(move || {
        let live = live(&instance_id);
        let loaded = session::load(&trial::Paths::new(&root).session());
        Ok(view::state(loaded, &instance, live))
    })
    .await
}

fn live(instance_id: &str) -> Live {
    Live {
        launching: Launching::is_active(instance_id),
        pid: crate::launch::spawn::running_pid(instance_id),
    }
}

fn root(app: &tauri::AppHandle, instance_id: &str) -> Result<PathBuf, Error> {
    crate::paths::instance_dir(app, instance_id).map_err(|e| Error::io("<instance_dir>", e))
}

fn target(app: &tauri::AppHandle, instance_id: &str) -> Result<(PathBuf, InstanceFile), Error> {
    let root = root(app, instance_id)?;
    let instance = crate::instances::store::read_instance_json(&root.join("instance.json"))?;
    Ok((root, instance))
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| Error::io("<bisect>", e))?
}

static BUSY: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

fn busy() -> MutexGuard<'static, HashSet<String>> {
    BUSY.lock().unwrap_or_else(|p| p.into_inner())
}

/// Held from the start of a test launch until the game is registered, and by
/// every other change of the search: one at a time. In memory, so a launcher
/// that died cannot leave it set.
struct Launching(String);

impl Launching {
    fn begin(instance_id: &str) -> Option<Self> {
        busy()
            .insert(instance_id.to_string())
            .then(|| Self(instance_id.to_string()))
    }

    fn is_active(instance_id: &str) -> bool {
        busy().contains(instance_id)
    }
}

impl Drop for Launching {
    fn drop(&mut self) {
        busy().remove(&self.0);
    }
}

/// Adds up copied bytes and tells the window now and then.
struct Reporter {
    channel: Channel<BisectProgress>,
    state: Mutex<Reported>,
}

struct Reported {
    done: u64,
    total: u64,
    at: Option<Instant>,
}

impl Reporter {
    const EVERY: Duration = Duration::from_millis(100);

    fn new(channel: Channel<BisectProgress>) -> Self {
        Self {
            channel,
            state: Mutex::new(Reported {
                done: 0,
                total: 0,
                at: None,
            }),
        }
    }

    fn expect(&self, total: u64) {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).total = total;
        self.add(0);
    }

    fn add(&self, bytes: u64) {
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        s.done += bytes;
        if s.done < s.total && s.at.is_some_and(|at| at.elapsed() < Self::EVERY) {
            return;
        }
        s.at = Some(Instant::now());
        // A closed window is no error: the copy goes on.
        let _ = self.channel.send(BisectProgress {
            done: s.done as f64,
            total: s.total as f64,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_change_at_a_time_and_a_dropped_guard_frees_it() {
        let id = "bisect-guard-unit-test";
        let held = Launching::begin(id).expect("free");
        assert!(Launching::is_active(id));
        assert!(Launching::begin(id).is_none());
        drop(held);
        assert!(!Launching::is_active(id));
        assert!(Launching::begin(id).is_some());
    }
}
