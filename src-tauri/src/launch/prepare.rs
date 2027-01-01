//! What is brought up to date before a game starts: the version's files when
//! Mojang re-issued them, then Lucerna's Java.
//!
//! Nothing here stops a launch. Mojang gets [`CHECK_BUDGET`] to answer, a
//! download can be skipped ([`skip`]), and whatever fails leaves what was
//! installed, which the game then starts on.

use crate::error::{Error, Result};
use crate::java::notice::{self, JavaNotice};
use crate::jre::{JreOutcome, KeptReason, CHECK_BUDGET};
use crate::versions::refresh::Refreshed;
use serde::Serialize;
use specta::Type;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// How long a failed question to Mojang is not asked again: someone playing
/// without the network should not wait on every Play.
const FAILURE_KEPT_FOR: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum PrepareStep {
    GameFiles,
    Java,
}

/// Sent only when something is downloaded. `files_total` is 0 until the number
/// of files is known.
#[derive(Debug, Clone, Serialize, Type)]
pub struct PrepareProgress {
    pub step: PrepareStep,
    pub files_done: u32,
    pub files_total: u32,
    pub bytes_done: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Type)]
pub struct LaunchPreparation {
    /// To be said once the game has started.
    pub java: Option<JavaNotice>,
    /// The user chose not to wait.
    pub skipped: bool,
    /// Something newer exists and could not be fetched.
    pub incomplete: bool,
}

type SkipSignals = HashMap<String, Arc<tokio::sync::Notify>>;

fn skip_signals() -> MutexGuard<'static, SkipSignals> {
    static SIGNALS: OnceLock<Mutex<SkipSignals>> = OnceLock::new();
    SIGNALS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

/// Registered for one run: a press that comes late finds nothing to skip, and
/// cannot skip the next one.
struct SkipSignal {
    id: String,
    signal: Arc<tokio::sync::Notify>,
}

impl SkipSignal {
    fn register(id: &str) -> Self {
        let signal = Arc::new(tokio::sync::Notify::new());
        skip_signals().insert(id.to_string(), signal.clone());
        Self {
            id: id.to_string(),
            signal,
        }
    }
}

impl Drop for SkipSignal {
    fn drop(&mut self) {
        skip_signals().remove(&self.id);
    }
}

/// Stop waiting and start with what is installed.
pub fn skip(instance_id: &str) {
    if let Some(signal) = skip_signals().get(instance_id) {
        signal.notify_one();
    }
}

/// Run `work` until it is done or skipped.
async fn until_skipped(
    instance_id: &str,
    work: impl Future<Output = LaunchPreparation>,
) -> LaunchPreparation {
    let skip = SkipSignal::register(instance_id);
    tokio::select! {
        biased;
        () = skip.signal.notified() => {
            crate::diag!("launch: the update before the start was skipped");
            LaunchPreparation { skipped: true, ..Default::default() }
        }
        done = work => done,
    }
}

/// The last failure of one question, for [`FAILURE_KEPT_FOR`].
type LastFailure = Mutex<Option<(Instant, Error)>>;

/// Ask, for at most `budget`, unless asking failed a moment ago.
async fn ask<T>(
    last: &LastFailure,
    budget: Duration,
    url: &str,
    question: impl Future<Output = Result<T>>,
) -> Result<T> {
    if let Some((at, e)) = &*last.lock().unwrap_or_else(|p| p.into_inner()) {
        if at.elapsed() < FAILURE_KEPT_FOR {
            return Err(e.clone());
        }
    }
    let answer = tokio::time::timeout(budget, question)
        .await
        .unwrap_or_else(|_| Err(crate::network::failure::timed_out(url)));
    *last.lock().unwrap_or_else(|p| p.into_inner()) =
        answer.as_ref().err().map(|e| (Instant::now(), e.clone()));
    answer
}

/// Bring up to date what `instance_id` starts with.
pub async fn prepare(
    instance_id: &str,
    app: &tauri::AppHandle,
    on_progress: impl Fn(PrepareProgress) + Clone + Send + Sync + 'static,
) -> Result<LaunchPreparation> {
    // The instance counts as starting from here: nothing that refuses to work
    // under a starting game (a repair, a move of the data folder) begins now.
    let Some(_claim) = crate::launch::spawn::claim_preparation(instance_id) else {
        return Ok(LaunchPreparation::default());
    };
    if crate::verify::repair_in_progress()
        || crate::datapacks::guard::update_in_progress()
        || crate::instances::maintenance::maintenance_is_active(instance_id)
        || crate::forge::installer::processors::rebuild_in_progress()
    {
        // The launch that follows says why it cannot start.
        return Ok(LaunchPreparation::default());
    }
    let instance = crate::instances::read_instance(app, instance_id)?;
    let effective = crate::instances::status::effective_version_id(&instance)
        .ok_or(Error::NoVersionSelected)?;
    Ok(until_skipped(instance_id, work(&instance, &effective, app, on_progress)).await)
}

async fn work(
    instance: &crate::instances::schema::InstanceFile,
    effective: &str,
    app: &tauri::AppHandle,
    on_progress: impl Fn(PrepareProgress) + Clone + Send + Sync + 'static,
) -> LaunchPreparation {
    static VERSIONS: LastFailure = Mutex::new(None);
    static RUNTIMES: LastFailure = Mutex::new(None);
    let mc = instance.mc_version.as_str();
    // Both at once, so that a slow network costs one budget.
    let (versions, runtimes) = tokio::join!(
        ask(
            &VERSIONS,
            CHECK_BUDGET,
            crate::versions::manifest::MANIFEST_URL,
            crate::versions::manifest::list_manifest(),
        ),
        ask(
            &RUNTIMES,
            CHECK_BUDGET,
            crate::jre::manifest::TOP_LEVEL_URL,
            crate::jre::manifest::fetch_top_level(),
        ),
    );

    let report = |step| {
        let on_progress = on_progress.clone();
        move |files_done, files_total, bytes: u64| {
            on_progress(PrepareProgress {
                step,
                files_done,
                files_total,
                bytes_done: bytes as f64,
            })
        }
    };

    let refreshed = match &versions {
        Ok(list) => {
            let others_play = || crate::launch::spawn::others_play(&instance.id);
            crate::versions::refresh::refresh_version(
                mc,
                list,
                others_play,
                app,
                report(PrepareStep::GameFiles),
            )
            .await
        }
        Err(e) => Err(e.clone()),
    };
    let files_missed = versions.is_ok() && refreshed.is_err();
    match refreshed {
        Ok(Refreshed::Current | Refreshed::Updated) => {}
        Ok(Refreshed::Postponed) => {
            crate::diag!("launch: the new files of {mc} wait until no other game runs")
        }
        Err(e) => crate::diag!("launch: {mc} starts on the files it has: {e}"),
    }

    let java = match managed_component(instance, effective, app).await {
        Ok(None) => None,
        Ok(Some(component)) => {
            let kept = crate::jre::ensure_jre_with(
                &component,
                app,
                std::future::ready(runtimes),
                report(PrepareStep::Java),
            )
            .await;
            match kept {
                Ok(JreOutcome::Kept(kept)) => {
                    match crate::jre::java_executable_path(&component, app) {
                        Ok(exe) => notice::for_kept(kept, &crate::java::managed_java(exe).guard),
                        Err(e) => {
                            crate::diag!("launch: cannot tell which Java {component} is: {e}");
                            None
                        }
                    }
                }
                Ok(JreOutcome::Current | JreOutcome::Installed) => None,
                Err(e) => {
                    crate::diag!("launch: could not look after {component}: {e}");
                    None
                }
            }
        }
        Err(e) => {
            crate::diag!("launch: cannot tell which Java this instance needs: {e}");
            None
        }
    };
    let java_missed = matches!(
        &java,
        Some(JavaNotice::Kept { java, .. }) if matches!(java.reason, KeptReason::UpdateFailed { .. })
    );
    LaunchPreparation {
        java,
        skipped: false,
        incomplete: files_missed || java_missed,
    }
}

/// The runtime of Lucerna's this instance starts on. `None` when it uses
/// another Java, or the runtime is not installed: then the launch says so and
/// offers the ways out.
async fn managed_component(
    instance: &crate::instances::schema::InstanceFile,
    effective: &str,
    app: &tauri::AppHandle,
) -> Result<Option<String>> {
    let path = crate::versions::install::version_json_path(app, effective)?;
    let text = tokio::fs::read_to_string(&path)
        .await
        .map_err(|e| Error::io(path.display().to_string(), e))?;
    let details = crate::versions::version_json::parse(&text)
        .map_err(|e| Error::io(path.display().to_string(), format!("parse: {e}")))?;
    let defaults = crate::java::defaults_for(instance.java.as_ref(), || {
        crate::java::settings_defaults(app)
    })?;
    let source = crate::java::resolve(
        instance.java.as_ref(),
        crate::java::Owner::Instance,
        &defaults,
        crate::java::required_major(&details),
    );
    if source != crate::java::JavaSource::Managed {
        return Ok(None);
    }
    let component = details
        .java_version
        .map(|jv| jv.component)
        .unwrap_or_else(|| crate::jre::DEFAULT_LEGACY_COMPONENT.to_string());
    let jres = crate::paths::jres_dir(app).map_err(|e| Error::io("<jres_dir>", e))?;
    Ok(crate::jre::layout::known_in(&jres, &component)?.then_some(component))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[tokio::test]
    async fn a_skip_ends_this_run_and_not_the_next() {
        let id = "prepare-test-skip";
        skip(id); // nothing runs yet: must not count against the run below
        let running = tokio::spawn(until_skipped(id, std::future::pending()));
        while !skip_signals().contains_key(id) {
            tokio::task::yield_now().await;
        }
        skip(id);
        assert!(running.await.unwrap().skipped);
        skip(id);
        let next = until_skipped(id, async {
            tokio::task::yield_now().await;
            LaunchPreparation::default()
        })
        .await;
        assert!(!next.skipped);
    }

    #[tokio::test]
    async fn a_question_that_failed_is_not_asked_again_at_once() {
        let last: LastFailure = Mutex::new(None);
        let asked = AtomicU32::new(0);
        let question = |answer: Result<u32>| {
            let asked = &asked;
            async move {
                asked.fetch_add(1, Ordering::Relaxed);
                answer
            }
        };
        let budget = Duration::from_secs(5);
        let e = Error::io("x", "offline");
        assert!(ask(&last, budget, "u", question(Err(e))).await.is_err());
        assert!(ask(&last, budget, "u", question(Ok(1))).await.is_err());
        assert_eq!(asked.load(Ordering::Relaxed), 1);

        let long_ago = Instant::now().checked_sub(FAILURE_KEPT_FOR).unwrap();
        last.lock().unwrap().as_mut().unwrap().0 = long_ago;
        assert_eq!(ask(&last, budget, "u", question(Ok(1))).await.unwrap(), 1);
        assert!(last.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn a_slow_answer_is_a_timeout() {
        let last: LastFailure = Mutex::new(None);
        let r: Result<()> = ask(
            &last,
            Duration::from_millis(10),
            "https://piston-meta.mojang.com/x",
            std::future::pending(),
        )
        .await;
        assert!(
            matches!(
                r,
                Err(Error::Network {
                    failure: crate::error::NetworkFailure::Timeout,
                    ..
                })
            ),
            "{r:?}"
        );
    }
}
