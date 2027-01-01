//! A whole search on a real folder, with the game played by the test.

use super::*;
use crate::bisect::view::{self, BisectPhase, BisectState, EndView, Live};
use std::io::Write;

fn quiet(_: u64) {}

fn no_process(_: u32) -> ImageMatch {
    ImageMatch::No
}

fn instance() -> InstanceFile {
    session::tests::instance()
}

fn jar(path: &Path, id: &str, needs: &[&str]) {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    let depends: serde_json::Map<String, serde_json::Value> =
        needs.iter().map(|n| (n.to_string(), "*".into())).collect();
    let json = serde_json::json!({
        "schemaVersion": 1, "id": id, "version": "1.0.0", "name": id, "depends": depends
    });
    zip.write_all(json.to_string().as_bytes()).unwrap();
    zip.finish().unwrap();
}

struct Game {
    _td: tempfile::TempDir,
    root: PathBuf,
}

impl Game {
    /// `a`, `b` (needs `lib`), `c`, `lib`, and `off`, which is switched off.
    fn new() -> Self {
        let td = tempfile::tempdir().unwrap();
        let root = td.path().join("inst");
        let mods = root.join(".minecraft/mods");
        std::fs::create_dir_all(&mods).unwrap();
        for (id, needs) in [("a", &[][..]), ("b", &["lib"]), ("c", &[]), ("lib", &[])] {
            jar(&mods.join(format!("{id}.jar")), id, needs);
        }
        jar(&mods.join("off.jar.disabled"), "off", &[]);
        std::fs::create_dir_all(root.join(".minecraft/config")).unwrap();
        std::fs::write(root.join(".minecraft/config/x.toml"), "x").unwrap();
        std::fs::create_dir_all(root.join(".minecraft/saves/W")).unwrap();
        std::fs::write(root.join(".minecraft/saves/W/level.dat"), "level").unwrap();
        Self { _td: td, root }
    }

    async fn begin(&self, symptom: Symptom, world: Option<&str>) -> Result<()> {
        begin(
            &self.root,
            &instance(),
            None,
            symptom,
            world.map(str::to_string),
            &quiet,
            &quiet,
        )
        .await
    }

    async fn prepare(&self) -> Result<Prepared> {
        prepare(&self.root, &instance(), false, no_process, &quiet, &quiet).await
    }

    fn mods_on(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.root.join("lucerna/bisect/mc/mods"))
            .map(|d| {
                d.flatten()
                    .map(|e| e.file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// One launch: the game crashes when `breaks` says so for what is on.
    async fn play(&self, breaks: impl Fn(&[String]) -> bool) {
        let p = self.prepare().await.unwrap();
        mark_running(&self.root, 7);
        let log = p.run.logs_dir.join("launch.log");
        std::fs::write(&log, "log").unwrap();
        let crashed = breaks(&self.mods_on());
        if crashed {
            let dir = p.run.game_dir.join("crash-reports");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("crash-1.txt"),
                "---- Minecraft Crash Report ----\nTime: now\nDescription: Oops\n\n\
                 java.lang.IllegalStateException: broken\n\
                 \tat com.example.broken.Main.onInitialize(Main.java:9)\n\n\
                 A detailed walkthrough of the error\n",
            )
            .unwrap();
        }
        record_exit(&self.root, i32::from(crashed), false, &log);
        if !crashed {
            answer(&self.root, Said::NoProblem).unwrap();
        }
    }

    fn session(&self) -> Session {
        read(&Paths::new(&self.root)).unwrap()
    }

    fn phase(&self) -> BisectPhase {
        let loaded = session::load(&Paths::new(&self.root).session());
        match view::state(loaded, &instance(), Live::default()) {
            BisectState::Search { search } => search.phase,
            other => panic!("{other:?}"),
        }
    }

    fn content(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn go(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                if e.path().is_dir() {
                    go(&e.path(), out);
                } else {
                    out.push((e.path(), std::fs::read(e.path()).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        go(&self.root.join(".minecraft"), &mut out);
        out.sort();
        out
    }
}

#[tokio::test]
async fn a_whole_search_names_the_mod_and_leaves_the_instance_alone() {
    let g = Game::new();
    let before = g.content();
    g.begin(Symptom::Crash, None).await.unwrap();
    for _ in 0..10 {
        if matches!(g.phase(), BisectPhase::End { .. }) {
            break;
        }
        // `b` breaks the game, and is never on without `lib`.
        g.play(|on| {
            let has = |n: &str| on.iter().any(|m| m == n);
            assert!(!has("b.jar") || has("lib.jar"), "{on:?}");
            assert!(!has("off.jar") && !has("off.jar.disabled"), "{on:?}");
            has("b.jar")
        })
        .await;
    }
    let BisectPhase::End {
        end: EndView::Found { culprits, .. },
    } = g.phase()
    else {
        panic!("{:?}", g.phase());
    };
    assert_eq!(culprits.len(), 1);
    assert_eq!(culprits[0].mods.len(), 1);
    assert_eq!(culprits[0].mods[0].filename, "b.jar");
    assert_eq!(finish(&g.root).unwrap(), None);
    assert!(!g.root.join("lucerna/bisect").exists());
    assert_eq!(g.content(), before);
}

#[tokio::test]
async fn a_search_goes_on_after_lucerna_was_closed_during_a_launch() {
    let g = Game::new();
    g.begin(Symptom::Crash, None).await.unwrap();
    g.play(|_| true).await;
    g.prepare().await.unwrap();
    mark_running(&g.root, 7);
    // As an earlier Lucerna would have left it.
    update(&g.root, |s| {
        if let Trial::Running { launcher, .. } = &mut s.trial {
            *launcher = "another".into();
        }
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        g.phase(),
        BisectPhase::Ready {
            interrupted: true,
            ..
        }
    ));
    let again = |confirmed, probe| {
        let root = g.root.clone();
        async move { prepare(&root, &instance(), confirmed, probe, &quiet, &quiet).await }
    };
    assert!(matches!(
        again(true, |_| ImageMatch::Yes).await,
        Err(Error::BisectGameRunning)
    ));
    assert!(matches!(
        again(false, |_| ImageMatch::Unknown).await,
        Err(Error::BisectAskGameClosed)
    ));
    again(true, |_| ImageMatch::Unknown).await.unwrap();
    assert_eq!(g.session().answers.len(), 1);
}

#[tokio::test]
async fn a_launch_this_lucerna_started_needs_no_question() {
    let g = Game::new();
    g.begin(Symptom::Crash, None).await.unwrap();
    g.prepare().await.unwrap();
    mark_running(&g.root, 7);
    prepare(
        &g.root,
        &instance(),
        false,
        |_| ImageMatch::Yes,
        &quiet,
        &quiet,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn another_loader_refuses_the_next_launch() {
    let g = Game::new();
    g.begin(Symptom::Crash, None).await.unwrap();
    let mut other = instance();
    other.mc_version = "1.21.4".into();
    assert!(matches!(
        prepare(&g.root, &other, false, no_process, &quiet, &quiet).await,
        Err(Error::BisectInstanceChanged)
    ));
}

#[tokio::test]
async fn a_search_is_not_begun_over_another() {
    let g = Game::new();
    g.begin(Symptom::Crash, None).await.unwrap();
    assert!(matches!(
        g.begin(Symptom::Crash, None).await,
        Err(Error::BisectNothingToDo)
    ));
    std::fs::write(g.root.join("lucerna/bisect/session.json"), "{").unwrap();
    assert!(matches!(
        g.begin(Symptom::Crash, None).await,
        Err(Error::BisectUnreadable)
    ));
    assert!(matches!(g.prepare().await, Err(Error::BisectUnreadable)));
    // Ending it is still possible.
    assert_eq!(finish(&g.root).unwrap(), None);
    g.begin(Symptom::Crash, None).await.unwrap();
}

#[tokio::test]
async fn a_search_that_could_not_begin_leaves_nothing() {
    let g = Game::new();
    let gone = g.root.join("gone");
    std::fs::create_dir_all(&gone).unwrap();
    crate::content_root::test_links::link_dir(&gone, &g.root.join(".minecraft/scripts"));
    std::fs::remove_dir(&gone).unwrap();
    assert!(matches!(
        g.begin(Symptom::Crash, None).await,
        Err(Error::LinkTargetMissing { .. })
    ));
    let left: Vec<String> = std::fs::read_dir(g.root.join("lucerna"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().into_string().unwrap())
        .filter(|n| n.starts_with("bisect"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[tokio::test]
async fn the_chosen_world_is_in_the_launch_folder() {
    let g = Game::new();
    assert!(g.begin(Symptom::Crash, Some("Nope")).await.is_err());
    g.begin(Symptom::Crash, Some("W")).await.unwrap();
    let p = g.prepare().await.unwrap();
    assert_eq!(p.world.as_deref(), Some("W"));
    assert!(p.run.game_dir.join("saves/W/level.dat").exists());
    finish(&g.root).unwrap();
}

#[tokio::test]
async fn progress_reaches_exactly_what_was_announced() {
    let g = Game::new();
    let (total, done) = (
        std::sync::atomic::AtomicU64::new(0),
        std::sync::atomic::AtomicU64::new(0),
    );
    let order = std::sync::atomic::Ordering::Relaxed;
    let expect = |n| {
        total.store(n, order);
        done.store(0, order);
    };
    let add = |n| {
        done.fetch_add(n, order);
    };
    begin(
        &g.root,
        &instance(),
        None,
        Symptom::Crash,
        Some("W".into()),
        &expect,
        &add,
    )
    .await
    .unwrap();
    assert!(total.load(order) > 0);
    assert_eq!(done.load(order), total.load(order));
    for crashes in [true, false] {
        prepare(&g.root, &instance(), false, no_process, &expect, &add)
            .await
            .unwrap();
        assert_eq!(total.load(order), g.session().base_bytes + 5);
        assert_eq!(done.load(order), total.load(order));
        let dir = g.root.join("lucerna/bisect/logs");
        record_exit(&g.root, i32::from(crashes), false, &dir.join("no.log"));
        answer(
            &g.root,
            if crashes {
                Said::Problem
            } else {
                Said::NoProblem
            },
        )
        .unwrap();
    }
}

#[tokio::test]
async fn a_start_that_failed_is_offered_again() {
    let g = Game::new();
    g.begin(Symptom::Crash, None).await.unwrap();
    g.prepare().await.unwrap();
    mark_not_started(&g.root);
    assert!(matches!(
        g.phase(),
        BisectPhase::Ready {
            interrupted: false,
            ..
        }
    ));
}

#[tokio::test]
async fn what_changed_since_the_last_good_launch_is_looked_at_first() {
    let g = Game::new();
    crate::journal::append(
        &g.root,
        JournalEvent::Launch {
            outcome: LaunchOutcome::Ok,
            exit_code: Some(0),
            duration_seconds: 5.0,
            log_path: None,
        },
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    jar(&g.root.join(".minecraft/mods/new.jar"), "new", &[]);
    let p = preview(&g.root, &instance(), None, None).await.unwrap();
    assert_eq!(p.mods, 5);
    assert!(p.needed > trial::SPARE_BYTES);
    g.begin(Symptom::Crash, None).await.unwrap();
    let s = g.session();
    let suspects: Vec<&str> = s
        .suspects
        .iter()
        .map(|&m| s.mods[m].filename.as_str())
        .collect();
    // Every jar of this folder was registered just now, after that launch.
    assert!(suspects.contains(&"new.jar"), "{suspects:?}");
}

#[test]
fn a_crash_is_a_report_a_dump_or_a_bad_exit_code() {
    let td = tempfile::tempdir().unwrap();
    let game = td.path();
    let log = game.join("launch.log");
    std::fs::write(&log, "x").unwrap();
    assert!(crash_of(game, 0, false, &log).is_none());
    assert!(
        crash_of(game, 1, true, &log).is_none(),
        "stopped by the user"
    );
    assert!(crash_of(game, 1, false, &log).is_some());
    assert!(
        crash_of(game, -1, false, &log).is_some(),
        "killed by a signal"
    );
    std::fs::write(
        game.join("hs_err_pid7.log"),
        "# Problematic frame:\n# C  [nvoglv64.dll+0x1]\n",
    )
    .unwrap();
    let dump = crash_of(game, 0, true, &log).unwrap();
    assert!(dump.signature.is_some());
}

#[test]
fn the_last_crash_of_the_instance_is_found_by_its_journal() {
    let td = tempfile::tempdir().unwrap();
    let game = td.path();
    std::fs::create_dir_all(game.join("crash-reports")).unwrap();
    let report = game.join("crash-reports/crash-1.txt");
    std::fs::write(
        &report,
        "---- Minecraft Crash Report ----\n\njava.lang.IllegalStateException: broken\n\
         \tat com.example.broken.Main.run(Main.java:9)\n\nA detailed walkthrough\n",
    )
    .unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as f64;
    let row = |at, outcome| JournalEntry {
        at_unix_ms: at,
        event: JournalEvent::Launch {
            outcome,
            exit_code: None,
            duration_seconds: 20.0,
            log_path: None,
        },
    };
    let crashed = |at| row(at, LaunchOutcome::Crashed);
    assert!(last_crash(game, &[crashed(now)])
        .unwrap()
        .signature
        .is_some());
    // A report of another day is not that crash's.
    let day = 86_400_000.0;
    assert!(last_crash(game, &[crashed(now - day)])
        .unwrap()
        .signature
        .is_none());
    assert!(last_crash(game, &[row(now, LaunchOutcome::Ok)]).is_none());
}

#[test]
fn room_is_refused_only_when_it_is_known_to_be_too_little() {
    assert!(enough_room(10, None).is_ok());
    assert!(enough_room(10, Some(10)).is_ok());
    assert!(matches!(
        enough_room(10, Some(9)),
        Err(Error::BisectNoSpace { .. })
    ));
    let tally = Tally {
        bytes: 100,
        mod_bytes: 60,
        ..Tally::default()
    };
    assert_eq!(room_needed(&tally, 7), 147 + trial::SPARE_BYTES);
}

#[test]
fn nothing_to_do_without_a_search() {
    let td = tempfile::tempdir().unwrap();
    for done in [
        answer(td.path(), Said::Problem),
        undo(td.path()),
        ask_partner(td.path()),
    ] {
        assert!(matches!(done, Err(Error::BisectNothingToDo)));
    }
    assert_eq!(finish(td.path()).unwrap(), None);
    // A late end of a launch whose search was deleted is only logged.
    record_exit(td.path(), 1, false, &td.path().join("no.log"));
}
