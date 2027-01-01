//! Bring a profile's mods in line with an own server: its jars copied into the
//! profile, the profile's other versions set aside, mods switched on and off.
//! One change: a failure at any step puts everything back.

use std::collections::HashSet;
use std::path::Path;

use serde::Deserialize;
use specta::Type;

use crate::error::{Error, Result};
use crate::journal::{content_versioned, ContentAction, JournalEvent};
use crate::mods::platform::InstalledMod;
use crate::mods::store::{self, StageError};
use crate::mods::{install, installed, txn};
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
            .or_else(|| old.map(|o| o.name.clone()))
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

    // Everything is looked up before anything moves.
    let mut incoming: Vec<(&ServerInstalledRecord, Option<&InstalledMod>)> = Vec::new();
    let mut leaving: Vec<&InstalledMod> = Vec::new();
    let mut flips: Vec<(&InstalledMod, bool)> = Vec::new();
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
        let old = old_sha1.map(|sha1| find(&rows, sha1)).transpose()?;
        leaving.extend(old);
        match rows
            .iter()
            .find(|m| m.sha1.eq_ignore_ascii_case(server_sha1))
        {
            None => incoming.push((record, old)),
            // The profile keeps the server's very jar switched off next to the
            // version that leaves.
            Some(own) if !own.enabled && old.is_some() => flips.push((own, true)),
            // Put in since the comparison.
            Some(_) => return Err(stale()),
        }
    }
    for (sha1s, on) in [(&change.enable, true), (&change.disable, false)] {
        for sha1 in sha1s {
            let row = find(&rows, sha1)?;
            if row.enabled != on {
                flips.push((row, on));
            }
        }
    }

    let mut set_aside: HashSet<&str> = HashSet::new();
    let stage: Vec<txn::StageEntry> = leaving
        .into_iter()
        .filter(|old| set_aside.insert(old.sha1.as_str()))
        .map(|old| txn::StageEntry {
            rel: format!("mods/{}", installed::on_disk_name(old)),
            sha1: old.sha1.to_ascii_lowercase(),
            row: Some(old.clone()),
        })
        .collect();
    let staged: HashSet<String> = stage.iter().map(|s| s.rel.to_ascii_lowercase()).collect();
    let mut create = Vec::with_capacity(incoming.len());
    for (record, _) in &incoming {
        let entry = txn::plan_create(
            instance_root,
            &rows,
            format!("mods/{}", record.filename),
            record.sha1.clone(),
            record.project_id.clone(),
            &staged,
        )
        .await?;
        if entry.pre_existing || entry.disabled_twin {
            return Err(Error::ModsFilenameConflict {
                filename: record.filename.clone(),
                existing_sha: rows
                    .iter()
                    .find(|m| m.filename.eq_ignore_ascii_case(&record.filename))
                    .map(|m| m.sha1.clone())
                    .unwrap_or_default(),
                incoming_sha: record.sha1.clone(),
            });
        }
        create.push(entry);
    }

    let txn = txn::begin(
        lock,
        txn::Plan {
            kind: txn::TxnKind::ServerMatch {
                server: server.to_string(),
            },
            stage,
            create,
            prior_pack_origin: None,
            prior_instance: None,
            set_aside: txn::SetAsideDisposal::Delete,
        },
    )
    .await?;
    let mut flipped: Vec<(&InstalledMod, bool)> = Vec::new();
    let outcome: Result<Vec<JournalEvent>> = async {
        for entry in &txn.plan().stage {
            txn.stage(entry).await?;
        }
        let mut history = Vec::new();
        for (record, old) in &incoming {
            let dest = installed::mods_dir(instance_root).join(&record.filename);
            store::place_copy_verified(&server_mods.join(&record.filename), &dest, &record.sha1)
                .await
                .map_err(|e| match e {
                    StageError::Changed => stale(),
                    StageError::Io(e) => Error::io(record.filename.clone(), e.details()),
                })?;
            let row = row_for(record, *old);
            history.push(content_versioned(
                match old {
                    Some(_) => ContentAction::ModUpdated,
                    None => ContentAction::ModInstalled,
                },
                row.name.clone(),
                old.and_then(|o| o.version_number.clone()),
                row.version_number.clone(),
            ));
            installed::add(instance_root, row).await?;
        }
        for (row, on) in &flips {
            flip(instance_root, &row.sha1, *on).await?;
            flipped.push((*row, *on));
            history.push(content_versioned(
                if *on {
                    ContentAction::ModEnabled
                } else {
                    ContentAction::ModDisabled
                },
                row.name.clone(),
                row.version_number.clone(),
                None,
            ));
        }
        Ok(history)
    }
    .await;
    if outcome.is_err() {
        for (row, on) in flipped.iter().rev() {
            // The change already failed and its error is what the user sees; a
            // switch that will not go back loses nothing and is named in the log.
            if let Err(e) = flip(instance_root, &row.sha1, !on).await {
                crate::diag!(
                    "[server match] {} stays switched {}: {e}",
                    row.filename,
                    if *on { "on" } else { "off" }
                );
            }
        }
    }
    txn.finish(outcome).await
}

async fn flip(instance_root: &Path, sha1: &str, on: bool) -> Result<()> {
    if on {
        install::enable(instance_root, sha1).await
    } else {
        install::disable(instance_root, sha1).await
    }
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
    async fn a_switch_that_fails_undoes_the_copies_and_the_earlier_switch() {
        let mut w = World::new();
        let new = w.on_server("new.jar", "new");
        let first = w.in_profile("first.jar", "first", true).await;
        let second = w.in_profile("second.jar", "second", true).await;
        let before = w.state().await;
        // A folder stands where the second jar would be renamed to.
        let blocker = installed::mods_dir(&w.root()).join("second.jar.disabled");
        std::fs::create_dir_all(blocker.join("x")).unwrap();
        let result = w
            .apply(MatchChange {
                add: vec![new],
                replace: vec![],
                enable: vec![],
                disable: vec![first, second],
            })
            .await;
        assert!(result.is_err());
        std::fs::remove_dir_all(&blocker).unwrap();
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
