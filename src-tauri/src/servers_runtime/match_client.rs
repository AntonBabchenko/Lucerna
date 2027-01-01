//! Bring a profile's mods in line with an own server: its jars copied into the
//! profile, the profile's other versions set aside, mods switched on and off.
//! One change: a failure at any step puts everything back.

use std::collections::HashSet;
use std::path::Path;

use serde::Deserialize;
use specta::Type;

use crate::error::{Error, Result};
use crate::journal::{content_versioned, ContentAction, JournalEvent};
use crate::mods::mod_lookup::{is_file_name, title};
use crate::mods::platform::InstalledMod;
use crate::mods::store::{self, StageError};
use crate::mods::{installed, txn};
use crate::servers_runtime::installed::ServerInstalledRecord;

/// What to do, by SHA-1 as the comparison showed it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Type)]
pub struct MatchChange {
    /// Jars of the server to copy in.
    pub add: Vec<String>,
    pub replace: Vec<MatchReplace>,
    /// Mods of the profile.
    pub enable: Vec<String>,
    pub disable: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
pub struct MatchReplace {
    pub old_sha1: String,
    pub server_sha1: String,
}

/// The mods are not the ones that were compared.
fn stale() -> Error {
    Error::ServerMatchStale
}

fn find<'a>(rows: &'a [InstalledMod], sha1: &str) -> Result<&'a InstalledMod> {
    rows.iter()
        .find(|m| m.sha1.eq_ignore_ascii_case(sha1))
        .ok_or_else(stale)
}

/// The row a copied jar gets: where it came from is what the server knows. The
/// recorded dependencies of the version it replaces stay when the mod is the same
/// project.
pub fn row_for(r: &ServerInstalledRecord, old: Option<&InstalledMod>) -> InstalledMod {
    let same_project = old.filter(|o| o.project_id.is_some() && o.project_id == r.project_id);
    InstalledMod {
        filename: r.filename.clone(),
        sha1: r.sha1.to_ascii_lowercase(),
        source: r.source,
        project_id: r.project_id.clone(),
        version_id: r.version_id.clone(),
        name: r
            .name
            .clone()
            .or_else(|| {
                old.filter(|o| !is_file_name(&o.name, &o.filename))
                    .map(|o| o.name.clone())
            })
            .unwrap_or_else(|| r.filename.trim_end_matches(".jar").to_string()),
        version_number: r.version_number.clone(),
        installed_at: chrono::Utc::now().to_rfc3339(),
        enabled: true,
        enrich_attempted: r.enrich_attempted,
        requires: same_project.map(|o| o.requires.clone()).unwrap_or_default(),
    }
}

/// Apply `change`. `server` is the name of the server, `server_mods` its `mods`
/// folder and `records` what is in it now. Returns the history rows to record.
pub async fn apply(
    instance_root: &Path,
    server: &str,
    server_mods: &Path,
    records: &[ServerInstalledRecord],
    change: &MatchChange,
) -> Result<Vec<JournalEvent>> {
    let lock = txn::lock(instance_root).await;
    let rows = installed::list(instance_root).await?;
    let (plan, steps) = plan(instance_root, server, server_mods, records, &rows, change).await?;
    let txn = txn::begin(lock, plan).await?;
    let outcome = carry_out(&txn, server_mods, steps).await;
    txn.finish(outcome).await
}

/// A jar to put into the profile's folder.
struct Step<'a> {
    from: Source<'a>,
    /// The name on disk, `.disabled` and all.
    to: String,
    row: InstalledMod,
    event: JournalEvent,
}

enum Source<'a> {
    Server(&'a ServerInstalledRecord),
    /// The profile's own jar, set aside under this entry: switching a mod on or off
    /// is a jar under another name, and as part of the transaction it is undone
    /// with the rest, after a crash too.
    SetAside(txn::StageEntry),
}

/// Everything is looked up, and every name checked, before anything moves.
async fn plan<'a>(
    instance_root: &Path,
    server: &str,
    server_mods: &Path,
    records: &'a [ServerInstalledRecord],
    rows: &[InstalledMod],
    change: &MatchChange,
) -> Result<(txn::Plan, Vec<Step<'a>>)> {
    let mut stage: Vec<txn::StageEntry> = Vec::new();
    let mut steps: Vec<Step<'a>> = Vec::new();
    let mut switches: Vec<(&InstalledMod, bool)> = Vec::new();
    let pairs = change
        .replace
        .iter()
        .map(|r| (r.server_sha1.as_str(), Some(r.old_sha1.as_str())))
        .chain(change.add.iter().map(|sha1| (sha1.as_str(), None)));
    for (server_sha1, old_sha1) in pairs {
        let record = records
            .iter()
            .find(|r| r.sha1.eq_ignore_ascii_case(server_sha1))
            .ok_or_else(stale)?;
        let old = old_sha1.map(|sha1| find(rows, sha1)).transpose()?;
        stage.extend(old.map(set_aside));
        match rows
            .iter()
            .find(|m| m.sha1.eq_ignore_ascii_case(server_sha1))
        {
            None => {
                let mut row = row_for(record, old);
                if is_file_name(&row.name, &row.filename) {
                    if let Some(title) = title(server_mods, &record.filename).await {
                        row.name = title;
                    }
                }
                steps.push(Step {
                    from: Source::Server(record),
                    to: record.filename.clone(),
                    event: content_versioned(
                        match old {
                            Some(_) => ContentAction::ModUpdated,
                            None => ContentAction::ModInstalled,
                        },
                        row.name.clone(),
                        old.and_then(|o| o.version_number.clone()),
                        row.version_number.clone(),
                    ),
                    row,
                });
            }
            // The profile keeps the server's very jar switched off next to the
            // version that leaves.
            Some(own) if !own.enabled && old.is_some() => switches.push((own, true)),
            // Put in since the comparison.
            Some(_) => return Err(stale()),
        }
    }
    for (sha1s, on) in [(&change.enable, true), (&change.disable, false)] {
        for sha1 in sha1s {
            let row = find(rows, sha1)?;
            if row.enabled != on {
                switches.push((row, on));
            }
        }
    }
    for (own, on) in switches {
        let entry = set_aside(own);
        stage.push(entry.clone());
        let row = InstalledMod {
            enabled: on,
            ..own.clone()
        };
        steps.push(Step {
            from: Source::SetAside(entry),
            to: installed::on_disk_name(&row),
            event: content_versioned(
                if on {
                    ContentAction::ModEnabled
                } else {
                    ContentAction::ModDisabled
                },
                row.name.clone(),
                row.version_number.clone(),
                None,
            ),
            row,
        });
    }

    let mut staged: HashSet<String> = HashSet::new();
    for s in &stage {
        // One mod was asked to go twice: not what the comparison offers.
        if !staged.insert(s.rel.to_ascii_lowercase()) {
            return Err(stale());
        }
        // Two jars under one name, one switched off: set aside, neither could go
        // back while the other is there.
        let other = match s.rel.strip_suffix(".disabled") {
            Some(plain) => plain.to_string(),
            None => format!("{}.disabled", s.rel),
        };
        let path = txn::content_path(instance_root, &other);
        let taken = tokio::fs::try_exists(&path)
            .await
            .map_err(|e| Error::io(path.display().to_string(), e))?;
        if taken {
            return Err(conflict(&other, &s.sha1, rows));
        }
    }
    let mut create = Vec::with_capacity(steps.len());
    let mut names: HashSet<String> = HashSet::new();
    for step in &steps {
        let entry = txn::plan_create(
            instance_root,
            rows,
            format!("mods/{}", step.row.filename),
            step.row.sha1.clone(),
            step.row.project_id.clone(),
            &staged,
        )
        .await?;
        if entry.pre_existing || entry.disabled_twin || !names.insert(entry.rel.to_lowercase()) {
            return Err(conflict(&entry.rel, &entry.sha1, rows));
        }
        create.push(entry);
    }
    let plan = txn::Plan {
        kind: txn::TxnKind::ServerMatch {
            server: server.to_string(),
        },
        stage,
        create,
        prior_pack_origin: None,
        prior_instance: None,
        set_aside: txn::SetAsideDisposal::Delete,
    };
    Ok((plan, steps))
}

fn set_aside(row: &InstalledMod) -> txn::StageEntry {
    txn::StageEntry {
        rel: format!("mods/{}", installed::on_disk_name(row)),
        sha1: row.sha1.to_ascii_lowercase(),
        row: Some(row.clone()),
    }
}

/// The name `rel` is another jar's.
fn conflict(rel: &str, incoming_sha: &str, rows: &[InstalledMod]) -> Error {
    let filename = rel.trim_start_matches("mods/").to_string();
    Error::ModsFilenameConflict {
        existing_sha: rows
            .iter()
            .find(|m| {
                m.filename
                    .eq_ignore_ascii_case(filename.trim_end_matches(".disabled"))
            })
            .map(|m| m.sha1.clone())
            .unwrap_or_default(),
        filename,
        incoming_sha: incoming_sha.to_string(),
    }
}

async fn carry_out(
    txn: &txn::Txn,
    server_mods: &Path,
    steps: Vec<Step<'_>>,
) -> Result<Vec<JournalEvent>> {
    for entry in &txn.plan().stage {
        txn.stage(entry).await?;
    }
    let mods_dir = installed::mods_dir(txn.instance_root());
    let mut history = Vec::with_capacity(steps.len());
    for step in steps {
        let source = match &step.from {
            Source::Server(record) => server_mods.join(&record.filename),
            Source::SetAside(entry) => txn.held_path(entry),
        };
        store::place_copy_verified(&source, &mods_dir.join(&step.to), &step.row.sha1)
            .await
            .map_err(|e| match e {
                StageError::Changed => stale(),
                StageError::Io(e) => Error::io(step.to.clone(), e.details()),
            })?;
        installed::add(txn.instance_root(), step.row).await?;
        history.push(step.event);
    }
    Ok(history)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha1::{Digest, Sha1};

    struct World {
        dir: tempfile::TempDir,
        records: Vec<ServerInstalledRecord>,
    }

    fn sha(bytes: &str) -> String {
        hex::encode(Sha1::digest(bytes.as_bytes()))
    }

    impl World {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(dir.path().join("server")).unwrap();
            std::fs::create_dir_all(installed::mods_dir(&dir.path().join("inst"))).unwrap();
            Self {
                dir,
                records: Vec::new(),
            }
        }
        fn root(&self) -> std::path::PathBuf {
            self.dir.path().join("inst")
        }
        fn on_server(&mut self, filename: &str, bytes: &str) -> String {
            std::fs::write(self.dir.path().join("server").join(filename), bytes).unwrap();
            self.records.push(ServerInstalledRecord {
                filename: filename.into(),
                sha1: sha(bytes),
                source: None,
                project_id: Some("P".into()),
                version_id: None,
                name: Some(bytes.into()),
                version_number: Some(bytes.into()),
                enrich_attempted: true,
            });
            sha(bytes)
        }
        async fn in_profile(&self, filename: &str, bytes: &str, enabled: bool) -> String {
            let mut row = row_for(
                &ServerInstalledRecord {
                    filename: filename.into(),
                    sha1: sha(bytes),
                    source: None,
                    project_id: Some("P".into()),
                    version_id: None,
                    name: Some(bytes.into()),
                    version_number: Some(bytes.into()),
                    enrich_attempted: true,
                },
                None,
            );
            row.enabled = enabled;
            row.requires = vec!["dep".into()];
            let path = installed::mods_dir(&self.root()).join(installed::on_disk_name(&row));
            std::fs::write(path, bytes).unwrap();
            installed::add(&self.root(), row).await.unwrap();
            sha(bytes)
        }
        async fn apply(&self, change: MatchChange) -> Result<Vec<JournalEvent>> {
            let server = self.dir.path().join("server");
            super::apply(&self.root(), "Dacha", &server, &self.records, &change).await
        }
        /// The profile's folder, `file=contents`, and its rows, `file:on`.
        async fn state(&self) -> (Vec<String>, Vec<String>) {
            let mut files: Vec<String> = std::fs::read_dir(installed::mods_dir(&self.root()))
                .unwrap()
                .map(|e| e.unwrap())
                .map(|e| {
                    format!(
                        "{}={}",
                        e.file_name().to_string_lossy(),
                        std::fs::read_to_string(e.path()).unwrap()
                    )
                })
                .collect();
            files.sort();
            let mut rows: Vec<String> = installed::list(&self.root())
                .await
                .unwrap()
                .iter()
                .map(|m| format!("{}:{}", m.filename, m.enabled))
                .collect();
            rows.sort();
            (files, rows)
        }
    }

    /// A jar the server knows only by its file name.
    fn nameless_on_server(w: &mut World, filename: &str, title: &str) -> String {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file(
            "META-INF/neoforge.mods.toml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        write!(zip, "[[mods]]\nmodId=\"m\"\ndisplayName=\"{title}\"\n").unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        std::fs::write(w.dir.path().join("server").join(filename), &bytes).unwrap();
        let sha1 = hex::encode(Sha1::digest(&bytes));
        w.records.push(ServerInstalledRecord {
            filename: filename.into(),
            sha1: sha1.clone(),
            source: None,
            project_id: None,
            version_id: None,
            name: None,
            version_number: None,
            enrich_attempted: true,
        });
        sha1
    }

    #[tokio::test]
    async fn a_copied_mod_gets_its_own_name_and_a_replaced_one_keeps_a_given_name() {
        let mut w = World::new();
        let new = nameless_on_server(&mut w, "pack-1.jar", "Backpack");
        let lootr = nameless_on_server(&mut w, "lootr-2.jar", "Lootr");
        let toms = nameless_on_server(&mut w, "toms-2.jar", "Tom's (jar)");
        let old_lootr = w.in_profile("lootr-1.jar", "lootr-1", true).await;
        let old_toms = w.in_profile("toms-1.jar", "Tom's", true).await;
        let replace =
            [(old_lootr, lootr), (old_toms, toms)].map(|(old_sha1, server_sha1)| MatchReplace {
                old_sha1,
                server_sha1,
            });
        w.apply(MatchChange {
            add: vec![new],
            replace: replace.into(),
            enable: vec![],
            disable: vec![],
        })
        .await
        .unwrap();
        let mut names: Vec<String> = installed::list(&w.root())
            .await
            .unwrap()
            .into_iter()
            .map(|m| m.name)
            .collect();
        names.sort();
        assert_eq!(names, ["Backpack", "Lootr", "Tom's"]);
    }

    #[tokio::test]
    async fn copies_replaces_and_switches_in_one_go() {
        let mut w = World::new();
        let new = w.on_server("new.jar", "new");
        // The same file name on both sides: the old one must be out of the way.
        let v2 = w.on_server("lib.jar", "lib 2");
        let v1 = w.in_profile("lib.jar", "lib 1", true).await;
        let sleeping = w.in_profile("sleeping.jar", "sleeping", false).await;
        let extra = w.in_profile("extra.jar", "extra", true).await;
        let history = w
            .apply(MatchChange {
                add: vec![new],
                replace: vec![MatchReplace {
                    old_sha1: v1,
                    server_sha1: v2.clone(),
                }],
                enable: vec![sleeping],
                disable: vec![extra],
            })
            .await
            .unwrap();
        assert_eq!(history.len(), 4);
        let (files, rows) = w.state().await;
        assert_eq!(
            files,
            [
                "extra.jar.disabled=extra",
                "lib.jar=lib 2",
                "new.jar=new",
                "sleeping.jar=sleeping"
            ]
        );
        assert_eq!(
            rows,
            [
                "extra.jar:false",
                "lib.jar:true",
                "new.jar:true",
                "sleeping.jar:true"
            ]
        );
        let lib = installed::list(&w.root()).await.unwrap();
        let lib = lib.iter().find(|m| m.sha1 == v2).unwrap();
        assert_eq!(
            lib.requires,
            ["dep"],
            "the same project keeps what it needs"
        );
        // The server keeps its own file, not a link to it.
        std::fs::write(w.dir.path().join("server/new.jar"), "changed").unwrap();
        assert!(w.state().await.0.contains(&"new.jar=new".to_string()));
    }

    #[tokio::test]
    async fn a_server_jar_changed_since_puts_everything_back() {
        let mut w = World::new();
        let good = w.on_server("good.jar", "good");
        let v2 = w.on_server("lib.jar", "lib 2");
        let v1 = w.in_profile("lib.jar", "lib 1", false).await;
        let extra = w.in_profile("extra.jar", "extra", true).await;
        let before = w.state().await;
        std::fs::write(w.dir.path().join("server/good.jar"), "other").unwrap();
        let err = w
            .apply(MatchChange {
                add: vec![good],
                replace: vec![MatchReplace {
                    old_sha1: v1,
                    server_sha1: v2,
                }],
                enable: vec![],
                disable: vec![extra],
            })
            .await
            .unwrap_err();
        assert!(matches!(err, Error::ServerMatchStale), "{err:?}");
        assert_eq!(w.state().await, before);
    }

    #[tokio::test]
    async fn a_jar_under_the_name_a_switch_needs_refuses_it_before_anything_moves() {
        let mut w = World::new();
        let new = w.on_server("new.jar", "new");
        let first = w.in_profile("first.jar", "first", true).await;
        let second = w.in_profile("second.jar", "second", true).await;
        let third = w.in_profile("third.jar", "third", false).await;
        let mods = installed::mods_dir(&w.root());
        // Jars nobody has a record of.
        std::fs::write(mods.join("second.jar.disabled"), "other 2").unwrap();
        std::fs::write(mods.join("third.jar"), "other 3").unwrap();
        let before = w.state().await;
        for (enable, disable) in [(vec![], vec![first, second]), (vec![third], vec![])] {
            let err = w
                .apply(MatchChange {
                    add: vec![new.clone()],
                    replace: vec![],
                    enable,
                    disable,
                })
                .await
                .unwrap_err();
            assert!(matches!(err, Error::ModsFilenameConflict { .. }), "{err:?}");
            assert_eq!(w.state().await, before);
        }
    }

    #[tokio::test]
    async fn a_crash_after_everything_moved_is_undone_with_the_switches() {
        let mut w = World::new();
        let new = w.on_server("new.jar", "new");
        let v1 = w.on_server("lib-1.jar", "lib 1");
        w.in_profile("lib-1.jar", "lib 1", false).await;
        let v2 = w.in_profile("lib-2.jar", "lib 2", true).await;
        let extra = w.in_profile("extra.jar", "extra", true).await;
        let asleep = w.in_profile("asleep.jar", "asleep", false).await;
        let before = w.state().await;
        let change = MatchChange {
            add: vec![new],
            replace: vec![MatchReplace {
                old_sha1: v2,
                server_sha1: v1,
            }],
            enable: vec![asleep],
            disable: vec![extra],
        };
        {
            let root = w.root();
            let lock = txn::lock(&root).await;
            let rows = installed::list(&root).await.unwrap();
            let (plan, steps) = super::plan(
                &root,
                "Dacha",
                &w.dir.path().join("server"),
                &w.records,
                &rows,
                &change,
            )
            .await
            .unwrap();
            let txn = txn::begin(lock, plan).await.unwrap();
            carry_out(&txn, &w.dir.path().join("server"), steps)
                .await
                .unwrap();
            assert_ne!(w.state().await, before);
            // The process dies here: nothing is committed or rolled back.
        }
        let recovered = txn::recover_pending(&w.root(), u64::MAX).await;
        assert_eq!(recovered.len(), 1);
        assert_eq!(w.state().await, before);
    }

    #[tokio::test]
    async fn the_servers_version_kept_switched_off_takes_the_place_of_the_other() {
        let mut w = World::new();
        let v1 = w.on_server("lib-1.jar", "lib 1");
        w.in_profile("lib-1.jar", "lib 1", false).await;
        let v2 = w.in_profile("lib-2.jar", "lib 2", true).await;
        w.apply(MatchChange {
            replace: vec![MatchReplace {
                old_sha1: v2,
                server_sha1: v1,
            }],
            ..Default::default()
        })
        .await
        .unwrap();
        let (files, rows) = w.state().await;
        assert_eq!(files, ["lib-1.jar=lib 1"]);
        assert_eq!(rows, ["lib-1.jar:true"]);
    }

    #[tokio::test]
    async fn what_is_no_longer_there_refuses_the_change_before_anything_moves() {
        let mut w = World::new();
        let new = w.on_server("new.jar", "new");
        let mine = w.in_profile("mine.jar", "mine", true).await;
        let before = w.state().await;
        for change in [
            MatchChange {
                add: vec![new.clone(), "gone".into()],
                ..Default::default()
            },
            MatchChange {
                add: vec![new.clone()],
                disable: vec![mine.clone(), "gone".into()],
                ..Default::default()
            },
        ] {
            let err = w.apply(change).await.unwrap_err();
            assert!(matches!(err, Error::ServerMatchStale), "{err:?}");
            assert_eq!(w.state().await, before);
        }
    }

    #[tokio::test]
    async fn another_file_under_the_same_name_is_never_overwritten() {
        let mut w = World::new();
        let new = w.on_server("same.jar", "new");
        w.in_profile("same.jar", "mine", true).await;
        let before = w.state().await;
        let err = w
            .apply(MatchChange {
                add: vec![new],
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert!(matches!(err, Error::ModsFilenameConflict { .. }), "{err:?}");
        assert_eq!(w.state().await, before);
    }
}
