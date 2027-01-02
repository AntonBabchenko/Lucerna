//! The whole chain on real folders: prepare, enable, prove, undo. Real access
//! lists in a temp folder, which lies in the user's profile like the default
//! data folder does.

use std::fs;
use std::io::ErrorKind::PermissionDenied;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use tempfile::TempDir;

use super::apply::{enable, ensure, reconcile, Ids};
use super::plan::{still_wanted, AllowedFolder, GrantKind, Layout};
use super::problem::IsolationProblem;
use super::proof::prove;
use super::record::Record;
use super::surroundings::{prepare, unlink_assets};
use crate::platform::win_access::acl::{self, Entry, Kind, Reach};
use crate::platform::win_access::token::LimitedToken;
use crate::platform::win_access::Sid;

/// One test at a time, and nothing stays behind: the parents of the temp folder
/// are real folders of whoever runs the tests, and all the tests share them.
struct Undo {
    record: PathBuf,
    _one: MutexGuard<'static, ()>,
}

impl Drop for Undo {
    fn drop(&mut self) {
        if let Err(e) = reconcile(&self.record, &|_| false) {
            eprintln!("nothing taken back: {e:?}");
        }
    }
}

struct World {
    // First: fields are dropped in this order.
    undo: Undo,
    dir: TempDir,
    l: Layout,
    java: PathBuf,
}

fn put(path: PathBuf, bytes: &str) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    path
}

fn world() -> World {
    static ONE: Mutex<()> = Mutex::new(());
    let one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = TempDir::new().unwrap();
    let l = super::plan::tests::layout(dir.path());
    fs::create_dir_all(&l.launcher_dir).unwrap();
    let root = &l.data_root;
    put(root.join("app.json"), "{}");
    put(root.join("account.json"), "session");
    put(root.join("servers/s/server.json"), "rcon");
    put(root.join("libraries/a/lib.jar"), "lib");
    put(root.join("assets/indexes/1.json"), "index");
    put(root.join("versions/1/1.jar"), "client");
    let java = put(root.join("jres/17/bin/javaw.exe"), "java");
    put(
        root.join("jres/17/conf/security/java.security"),
        "security.provider.1=SUN\nsecurity.provider.2=SunMSCAPI\n",
    );
    put(l.instance_dir.join("instance.json"), "{}");
    put(l.jvm_args(), "-x");
    put(l.minecraft().join("saves/w/level.dat"), "w");
    put(l.minecraft().join("options.txt"), "o");
    let stored = put(root.join("mods-store/ab"), "jar");
    fs::create_dir_all(l.mods()).unwrap();
    fs::hard_link(&stored, l.mods().join("a.jar")).unwrap();
    let undo = Undo {
        record: l.record(),
        _one: one,
    };
    World { undo, dir, l, java }
}

fn everyone(mask: u32, flags: u8) -> Entry {
    Entry {
        kind: Kind::Allow,
        sid: Sid::parse("S-1-1-0").unwrap(),
        mask,
        flags,
    }
}

impl World {
    fn reads(&self) -> Vec<PathBuf> {
        let root = &self.l.data_root;
        vec![
            self.java.clone(),
            root.join("libraries/a/lib.jar"),
            root.join("versions/1/1.jar"),
            self.l.jvm_args(),
            self.l.java_security(),
            self.l.assets().join("indexes/1.json"),
        ]
    }
    fn start(&self) -> Result<LimitedToken, IsolationProblem> {
        prepare(&self.l, &self.java, &[])?;
        ensure(&self.l, &self.reads())?;
        prove(&self.l, &self.java, &self.reads())
    }
    /// Every access list and label below the test folder, except what the
    /// feature makes for itself.
    fn lists(&self) -> Vec<(PathBuf, String, bool)> {
        fn one(p: &Path) -> (PathBuf, String, bool) {
            (
                p.to_path_buf(),
                acl::read_sddl(p).unwrap(),
                acl::is_low(p).unwrap(),
            )
        }
        fn go(dir: &Path, out: &mut Vec<(PathBuf, String, bool)>) {
            const OWN: [&str; 4] = [
                "isolated",
                "file-access.json",
                "file-access-check",
                "natives",
            ];
            for e in fs::read_dir(dir).unwrap() {
                let e = e.unwrap();
                let p = e.path();
                if OWN.iter().any(|n| p.ends_with(n)) {
                    continue;
                }
                out.push(one(&p));
                if e.file_type().unwrap().is_dir() {
                    go(&p, out);
                }
            }
        }
        let mut out = vec![one(self.dir.path())];
        go(self.dir.path(), &mut out);
        out.sort();
        out
    }
    fn off(&self) {
        let left = reconcile(&self.l.record(), &|e| still_wanted(e, &[])).unwrap();
        assert!(left.is_empty(), "{left:?}");
    }
}

#[test]
fn a_protected_instance_starts_and_turns_off_without_a_trace() {
    let w = world();
    // `prepare` makes the shared asset folders; that is not a trace.
    prepare(&w.l, &w.java, &[]).unwrap();
    let before = w.lists();
    enable(&w.l).unwrap();
    let token = w.start().unwrap();

    let root = &w.l.data_root;
    token
        .act_as(|| {
            let no = |p: PathBuf| {
                let e = fs::read(&p).expect_err(&p.display().to_string());
                assert_eq!(e.kind(), PermissionDenied, "{}", p.display());
            };
            no(root.join("account.json"));
            no(root.join("app.json"));
            no(root.join("servers/s/server.json"));
            no(w.l.record());
            fs::write(w.l.minecraft().join("options.txt"), b"2").unwrap();
            fs::write(w.l.minecraft().join("saves/w/level.dat"), b"2").unwrap();
            fs::write(w.l.assets().join("skins/ab"), b"2").unwrap();
            let index = w.l.assets().join("indexes/1.json");
            assert_eq!(fs::read(&index).unwrap(), b"index");
            assert!(fs::write(&index, b"x").is_err());
            assert!(fs::write(w.l.assets().join("objects/x"), b"x").is_err());
            fs::canonicalize(w.l.minecraft().join("options.txt")).unwrap();
        })
        .unwrap();
    // The mod is a copy now: the shared store has none of our entries.
    let jar = w.l.mods().join("a.jar");
    assert_eq!(acl::link_count(&jar).unwrap(), 1);
    assert!(!acl::is_low(&jar).unwrap());

    w.off();
    let after = w.lists();
    for (b, a) in before.iter().zip(&after) {
        assert_eq!(b, a);
    }
    assert_eq!(before.len(), after.len());
    assert!(Record::read(&w.l.record()).unwrap().entries.is_empty());
}

#[test]
fn a_second_start_writes_nothing_new() {
    let w = world();
    enable(&w.l).unwrap();
    w.start().unwrap();
    let (lists, record) = (w.lists(), fs::read(w.l.record()).unwrap());
    w.start().unwrap();
    assert_eq!(w.lists(), lists);
    assert_eq!(fs::read(w.l.record()).unwrap(), record);
}

// A portable copy on a second disk: Everyone may do everything.
#[test]
fn it_holds_where_everyone_has_full_control() {
    let w = world();
    let full = everyone(acl::FULL, acl::ALL_BELOW);
    acl::add(&w.l.data_root, &[full], Reach::Tree).unwrap();
    enable(&w.l).unwrap();
    let t = w.start().unwrap();
    t.act_as(|| {
        for p in ["account.json", "servers/s/server.json"] {
            assert!(fs::read(w.l.data_root.join(p)).is_err(), "{p}");
        }
        assert!(fs::write(w.l.data_root.join("libraries/a/lib.jar"), b"x").is_err());
    })
    .unwrap();
}

#[test]
fn what_was_moved_in_by_a_rename_is_repaired_at_the_start() {
    let w = world();
    enable(&w.l).unwrap();
    let elsewhere = w.dir.path().join("elsewhere");
    put(elsewhere.join("world/level.dat"), "w");
    put(elsewhere.join("new.jar"), "jar");
    let moved = w.l.minecraft().join("saves/moved");
    fs::rename(elsewhere.join("world"), &moved).unwrap();
    fs::rename(elsewhere.join("new.jar"), w.l.mods().join("new.jar")).unwrap();
    let t = w.start().unwrap();
    t.act_as(|| {
        fs::write(moved.join("level.dat"), b"2").unwrap();
        fs::read(w.l.mods().join("new.jar")).unwrap();
        assert!(fs::write(w.l.mods().join("new.jar"), b"2").is_err());
    })
    .unwrap();
}

// Each of these takes one brick out after the folders were set up. The proof
// has to notice every one of them.
#[test]
fn the_proof_refuses_a_limit_that_does_not_hold() {
    fn profile_readable(w: &World) {
        fs::create_dir_all(w.l.canary_dir()).unwrap();
        let read = everyone(acl::READ, acl::ALL_BELOW);
        acl::add(&w.l.canary_dir(), &[read], Reach::Tree).unwrap();
    }
    fn mods_open(w: &World) {
        let mods = w.l.mods();
        let common = Sid::parse(super::sid::COMMON).unwrap();
        acl::remove(&mods, &[&common], Reach::Tree).unwrap();
        let full = everyone(acl::FULL, acl::ALL_BELOW);
        acl::add(&mods, &[full], Reach::Tree).unwrap();
        acl::set_label(&mods, acl::Label::Low).unwrap();
    }
    fn settings_open(w: &World) {
        let f = w.l.instance_dir.join("instance.json");
        acl::add(&f, &[everyone(acl::FULL, 0)], Reach::Tree).unwrap();
        acl::set_label(&f, acl::Label::Low).unwrap();
    }
    let breaks: [(&str, fn(&World)); 3] = [
        ("the profile is readable", profile_readable),
        ("mods are open", mods_open),
        ("instance.json is writable", settings_open),
    ];
    for (what, break_it) in breaks {
        let w = world();
        enable(&w.l).unwrap();
        w.start().unwrap();
        break_it(&w);
        let got = prove(&w.l, &w.java, &w.reads()).err();
        assert_eq!(
            got,
            Some(IsolationProblem::NotEffective { links: false }),
            "{what}"
        );
        // And what the try did was put back.
        assert!(w.l.mods().join("a.jar").exists());
        assert_eq!(fs::read_dir(w.l.mods()).unwrap().count(), 1, "{what}");
    }
}

#[test]
fn a_folder_of_the_users_opens_as_asked_and_closes_again() {
    let mut w = world();
    let (read, write) = (w.dir.path().join("maps"), w.dir.path().join("out"));
    put(read.join("m"), "m");
    put(write.join("o"), "o");
    let stored = w.l.data_root.join("mods-store/ab");
    // Shared with the mod store: opening it must not open the store.
    fs::hard_link(&stored, write.join("linked")).unwrap();
    // Linked among the user's own files: stays as it is.
    fs::hard_link(write.join("o"), write.join("o2")).unwrap();
    prepare(&w.l, &w.java, &[]).unwrap();
    let before = w.lists();
    w.l.folders = [(&read, false), (&write, true)]
        .map(|(p, write)| AllowedFolder {
            path: p.display().to_string(),
            write,
        })
        .to_vec();
    enable(&w.l).unwrap();
    let t = w.start().unwrap();
    t.act_as(|| {
        fs::read(read.join("m")).unwrap();
        assert!(fs::write(read.join("m"), b"x").is_err());
        fs::write(write.join("new"), b"x").unwrap();
        fs::write(write.join("linked"), b"changed").unwrap();
    })
    .unwrap();
    assert_eq!(fs::read(&stored).unwrap(), b"jar");
    assert_eq!(acl::link_count(&write.join("o")).unwrap(), 2);

    fs::remove_file(write.join("new")).unwrap();
    w.off();
    assert_eq!(w.lists(), before);
}

// Windows names the other links of a file by their real path. The data folder
// may be written another way: through a junction, or with a short name like the
// `RUNNER~1` of the temp folder on CI.
#[test]
fn a_file_of_the_store_is_known_when_the_data_folder_is_behind_a_link() {
    let mut w = world();
    let out = w.dir.path().join("out");
    let stored = w.l.data_root.join("mods-store/ab");
    fs::create_dir(&out).unwrap();
    fs::hard_link(&stored, out.join("linked")).unwrap();
    let door = w.dir.path().join("door");
    junction::create(&w.l.data_root, &door).unwrap();
    w.l.data_root = door;
    w.l.folders = vec![AllowedFolder {
        path: out.display().to_string(),
        write: true,
    }];
    enable(&w.l).unwrap();
    assert_eq!(acl::link_count(&out.join("linked")).unwrap(), 1);
}

#[test]
fn links_to_places_that_are_not_allowed_are_named() {
    let mut w = world();
    let packs = w.dir.path().join("packs");
    fs::create_dir(&packs).unwrap();
    junction::create(&packs, w.l.minecraft().join("resourcepacks")).unwrap();
    assert!(matches!(
        enable(&w.l),
        Err(IsolationProblem::LinkedFolder { folder, .. }) if folder == "resourcepacks"
    ));
    w.l.folders = vec![AllowedFolder {
        path: packs.display().to_string(),
        write: false,
    }];
    enable(&w.l).unwrap();
}

#[test]
fn a_linked_mods_folder_stops_it() {
    let w = world();
    fs::remove_file(w.l.mods().join("a.jar")).unwrap();
    fs::remove_dir(w.l.mods()).unwrap();
    junction::create(w.dir.path(), w.l.mods()).unwrap();
    assert!(matches!(
        enable(&w.l),
        Err(IsolationProblem::ModsLinked { .. })
    ));
}

// One path, one identity, another right: the old entry goes before the new one
// comes, or removing it would take both.
#[test]
fn a_folder_may_change_from_reading_to_writing_and_back() {
    let mut w = world();
    let folder = w.dir.path().join("for-both");
    put(folder.join("m"), "m");
    for write in [false, true, false] {
        w.l.folders = vec![AllowedFolder {
            path: folder.display().to_string(),
            write,
        }];
        let on = [w.l.clone()];
        let left = reconcile(&w.l.record(), &|e| still_wanted(e, &on)).unwrap();
        assert!(left.is_empty(), "{left:?}");
        enable(&w.l).unwrap();
        w.start()
            .unwrap()
            .act_as(|| {
                fs::read(folder.join("m")).unwrap();
                assert_eq!(fs::write(folder.join("m"), b"m").is_ok(), write);
            })
            .unwrap();
    }
}

// The search for a broken mod starts the game in a copy under the instance.
#[test]
fn a_test_launch_is_limited_to_its_copy() {
    let w = world();
    enable(&w.l).unwrap();
    let mut trial = World {
        l: w.l.clone(),
        java: w.java.clone(),
        undo: w.undo,
        dir: w.dir,
    };
    trial.l.game_dir = trial.l.instance_dir.join("lucerna/bisect/mc");
    let stored = trial.l.data_root.join("mods-store/ab");
    fs::create_dir_all(trial.l.mods()).unwrap();
    fs::hard_link(&stored, trial.l.mods().join("a.jar")).unwrap();
    let t = trial.start().unwrap();
    t.act_as(|| {
        fs::write(trial.l.minecraft().join("options.txt"), b"x").unwrap();
        fs::canonicalize(trial.l.minecraft().join("options.txt")).unwrap();
        assert!(fs::write(trial.l.mods().join("a.jar"), b"x").is_err());
    })
    .unwrap();
    // Another instance's limit goes off meanwhile: the test game keeps its access.
    let on = [w.l.clone()];
    assert!(reconcile(&w.l.record(), &|e| still_wanted(e, &on))
        .unwrap()
        .is_empty());
    t.act_as(|| fs::write(trial.l.minecraft().join("x"), b"x").unwrap())
        .unwrap();
    // Turned off for this instance: nothing is left on the copy.
    assert!(reconcile(&w.l.record(), &|_| false).unwrap().is_empty());
    assert!(Record::read(&w.l.record()).unwrap().entries.is_empty());
    assert!(!acl::names(
        &trial.l.minecraft(),
        &Ids::of(&trial.l.uid).unwrap().instance
    )
    .unwrap());
}

#[test]
fn an_entry_on_a_drive_that_is_away_is_not_forgotten() {
    let w = world();
    enable(&w.l).unwrap();
    let away = ('D'..='Z')
        .map(|c| PathBuf::from(format!("{c}:\\")))
        .find(|d| fs::metadata(d).is_err())
        .expect("a free drive letter");
    let mut r = Record::read(&w.l.record()).unwrap();
    r.entries[0].path = away.join("data");
    r.entries[1].path = w.l.data_root.join("deleted-by-the-user");
    r.write(&w.l.record()).unwrap();
    let left = reconcile(&w.l.record(), &|_| false).unwrap();
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].path, away.join("data"));
}

#[test]
fn emptying_keeps_the_folder_and_what_links_lead_to() {
    let w = world();
    let (dir, other) = (w.dir.path().join("tmp"), w.dir.path().join("other"));
    put(dir.join("sub/f"), "f");
    put(dir.join("g"), "g");
    put(other.join("keep"), "k");
    junction::create(&other, dir.join("link")).unwrap();
    super::surroundings::empty(&dir).unwrap();
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    assert!(other.join("keep").exists());
    super::surroundings::empty(&dir.join("absent")).unwrap();
}

#[test]
fn a_damaged_record_stops_everything() {
    let w = world();
    put(w.l.record(), "{");
    assert!(matches!(
        enable(&w.l),
        Err(IsolationProblem::RecordUnreadable { .. })
    ));
    assert!(reconcile(&w.l.record(), &|_| false).is_err());
    assert_eq!(fs::read(w.l.record()).unwrap(), b"{");
}

#[test]
fn what_cannot_be_removed_stays_in_the_record() {
    let w = world();
    enable(&w.l).unwrap();
    let mut r = Record::read(&w.l.record()).unwrap();
    // A name Windows refuses stands for a disk that answers with an error.
    let bad = w.l.data_root.join("bad|name");
    r.entries[0].path = bad.clone();
    r.write(&w.l.record()).unwrap();
    let left = reconcile(&w.l.record(), &|_| false).unwrap();
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].path, bad);
    let r = Record::read(&w.l.record()).unwrap();
    assert_eq!(r.entries.len(), 1);
    assert_eq!(r.entries[0].kind, GrantKind::DataRoot);
}

#[test]
fn the_asset_links_go_away_and_the_assets_stay() {
    let w = world();
    prepare(&w.l, &w.java, &[]).unwrap();
    unlink_assets(&w.l.instance_dir).unwrap();
    unlink_assets(&w.l.instance_dir).unwrap();
    assert!(!w.l.assets().join("indexes").exists());
    assert!(w.l.data_root.join("assets/indexes/1.json").exists());
    assert!(w.l.assets().join("skins").exists());
    // Pointing at an older data folder: made again.
    junction::create(w.dir.path(), w.l.assets().join("indexes")).unwrap();
    prepare(&w.l, &w.java, &[]).unwrap();
    assert!(w.l.assets().join("indexes/1.json").exists());
}

#[test]
fn a_folder_open_to_two_instances_stays_open_for_the_other_one() {
    let w = world();
    let shared = w.dir.path().join("for-both");
    put(shared.join("f"), "f");
    let mut first = w.l.clone();
    first.folders = vec![AllowedFolder {
        path: shared.display().to_string(),
        write: true,
    }];
    let mut second = first.clone();
    second.uid = "second".into();
    second.instance_dir = w.l.data_root.join("instances/second");
    second.game_dir = second.instance_dir.join(".minecraft");
    put(second.instance_dir.join("instance.json"), "{}");
    enable(&first).unwrap();
    enable(&second).unwrap();

    let on = [second.clone()];
    let left = reconcile(&first.record(), &|e| still_wanted(e, &on)).unwrap();
    assert!(left.is_empty(), "{left:?}");

    let token = |l: &Layout| {
        let ids = super::apply::Ids::of(&l.uid).unwrap();
        LimitedToken::create(&ids.common, &ids.instance).unwrap()
    };
    // No new start of the second in between: it may be running right now.
    token(&second)
        .act_as(|| fs::write(shared.join("f"), b"2").unwrap())
        .unwrap();
    token(&first)
        .act_as(|| assert!(fs::write(shared.join("f"), b"3").is_err()))
        .unwrap();
}

// Two things keep `mods` closed, the denied entry and the label. Each has to
// hold without the other: another program may reset one of them.
#[test]
fn mods_stay_closed_without_their_label() {
    let w = world();
    let full = everyone(acl::FULL, acl::ALL_BELOW);
    acl::add(&w.l.data_root, &[full], Reach::Tree).unwrap();
    enable(&w.l).unwrap();
    let t = w.start().unwrap();
    acl::set_label(&w.l.mods(), acl::Label::Low).unwrap();
    t.act_as(|| {
        assert!(fs::write(w.l.mods().join("a.jar"), b"x").is_err());
        assert!(fs::write(w.l.mods().join("b.jar"), b"x").is_err());
        assert!(fs::remove_file(w.l.mods().join("a.jar")).is_err());
    })
    .unwrap();
}

/// What a folder on a second drive usually gives: "Modify", not full control.
fn modify_only(w: &World) {
    let me = crate::platform::win_access::token::current_user().unwrap();
    // The label needs "take ownership", which an owner does not have as such.
    let list = format!("D:PAI(A;OICI;0x1301bf;;;{me})(A;OICI;FA;;;SY)");
    acl::restore_sddl(w.dir.path(), &list, Reach::Tree).unwrap();
    assert!(!acl::may_label(&w.l.minecraft()).unwrap());
}

#[test]
fn it_turns_off_without_a_trace_where_the_user_may_only_modify() {
    let w = world();
    modify_only(&w);
    prepare(&w.l, &w.java, &[]).unwrap();
    let before = w.lists();
    enable(&w.l).unwrap();
    w.start().unwrap();
    w.off();
    assert_eq!(before, w.lists());
}

#[test]
fn full_control_on_a_shared_folder_goes_with_the_last_instance() {
    let w = world();
    let shared = w.dir.path().join("for-both");
    put(shared.join("f"), "f");
    modify_only(&w);
    let before = acl::read_sddl(&shared).unwrap();
    let mut first = w.l.clone();
    first.folders = vec![AllowedFolder {
        path: shared.display().to_string(),
        write: true,
    }];
    let mut second = first.clone();
    second.uid = "second".into();
    second.instance_dir = w.l.data_root.join("instances/second");
    second.game_dir = second.instance_dir.join(".minecraft");
    put(second.instance_dir.join("instance.json"), "{}");
    enable(&first).unwrap();
    enable(&second).unwrap();
    for on in [vec![second.clone()], vec![]] {
        let left = reconcile(&first.record(), &|e| still_wanted(e, &on)).unwrap();
        assert!(left.is_empty(), "{left:?}");
    }
    assert_eq!(acl::read_sddl(&shared).unwrap(), before);
}

#[test]
fn what_the_user_changed_on_mods_since_survives_turning_off() {
    let w = world();
    enable(&w.l).unwrap();
    let guest = Entry {
        sid: Sid::parse("S-1-5-32-546").unwrap(),
        ..everyone(acl::READ, acl::ALL_BELOW)
    };
    acl::add(&w.l.mods(), std::slice::from_ref(&guest), Reach::Tree).unwrap();
    w.off();
    assert!(acl::holds(&w.l.mods(), &[guest]).unwrap());
    // And it inherits again, with nothing doubled.
    let list = acl::read_sddl(&w.l.mods()).unwrap();
    let saves = acl::read_sddl(&w.l.minecraft().join("saves")).unwrap();
    assert!(!list.starts_with("D:P"), "{list}");
    assert_eq!(list.matches('(').count(), saves.matches('(').count() + 1);
}

#[test]
fn a_link_put_in_the_place_of_mods_leaves_its_target_alone() {
    let w = world();
    enable(&w.l).unwrap();
    let mine = w.dir.path().join("my-mods");
    fs::create_dir_all(&mine).unwrap();
    let own = everyone(acl::READ, acl::ALL_BELOW);
    acl::add(&mine, &[own], Reach::Tree).unwrap();
    let before = acl::read_sddl(&mine).unwrap();
    fs::rename(w.l.mods(), w.dir.path().join("old-mods")).unwrap();
    junction::create(&mine, w.l.mods()).unwrap();
    let left = reconcile(&w.l.record(), &|_| false).unwrap();
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].path, w.l.mods());
    assert_eq!(acl::read_sddl(&mine).unwrap(), before);
}

// The start looks for strays near the top only.
#[test]
fn a_file_placed_deep_in_the_game_folder_opens_for_the_game() {
    let w = world();
    enable(&w.l).unwrap();
    let staged = put(w.l.instance_dir.join("lucerna/transfer/1/stage/0"), "map");
    let deep = w.l.minecraft().join("xaero/minimap/server/world/0_0.zip");
    fs::create_dir_all(deep.parent().unwrap()).unwrap();
    super::apply::place(&staged, &deep).unwrap();
    w.start()
        .unwrap()
        .act_as(|| {
            assert_eq!(fs::read(&deep).unwrap(), b"map");
            fs::write(&deep, b"2").unwrap();
        })
        .unwrap();
}

// Only folders can be allowed.
#[test]
fn a_linked_file_names_the_folder_it_lies_in() {
    let w = world();
    let real = put(w.dir.path().join("cfg/servers.dat"), "s");
    let link = w.l.minecraft().join("servers.dat");
    // Needs Developer Mode or administrator rights.
    if std::os::windows::fs::symlink_file(&real, &link).is_err() {
        return;
    }
    match enable(&w.l) {
        Err(IsolationProblem::LinkedFolder { folder, target }) => {
            assert_eq!(folder, "servers.dat");
            assert!(target.ends_with("cfg"), "{target}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_uninstaller_keeps_the_record_only_while_something_is_left() {
    let w = world();
    enable(&w.l).unwrap();
    let mut r = Record::read(&w.l.record()).unwrap();
    let good = r.entries[0].path.clone();
    r.entries[0].path = w.l.data_root.join("bad|name");
    r.write(&w.l.record()).unwrap();
    super::service::remove_everything(&w.l.launcher_dir).unwrap_err();
    let mut r = Record::read(&w.l.record()).unwrap();
    assert_eq!(r.entries.len(), 1);
    r.entries[0].path = good;
    r.write(&w.l.record()).unwrap();
    super::service::remove_everything(&w.l.launcher_dir).unwrap();
    assert!(!w.l.record().exists());
    super::service::remove_everything(&w.l.launcher_dir).unwrap();
}

#[test]
fn connector_gets_its_cache_in_mods_and_nothing_else_there() {
    let w = world();
    let cache = w.l.connector_cache();
    enable(&w.l).unwrap();
    assert!(!cache.exists(), "only where Connector is");
    w.off();
    put(w.l.mods().join("Connector-1.0.0+1.20.1.jar"), "jar");
    prepare(&w.l, &w.java, &[]).unwrap();
    let before = w.lists();
    enable(&w.l).unwrap();
    w.start()
        .unwrap()
        .act_as(|| {
            let made = cache.join("made.jar");
            fs::write(&made, b"x").unwrap();
            assert!(fs::rename(&made, w.l.mods().join("evil.jar")).is_err());
            assert!(fs::write(w.l.mods().join("evil.jar"), b"x").is_err());
            assert!(fs::remove_file(w.l.mods().join("a.jar")).is_err());
            assert!(fs::rename(&cache, w.l.minecraft().join("c")).is_err());
            fs::remove_file(&made).unwrap();
        })
        .unwrap();
    w.off();
    fs::remove_dir(&cache).unwrap();
    assert_eq!(before, w.lists());
}
