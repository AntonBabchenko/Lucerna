//! What the windows say (spec §7), worked out from what [`state`](super::state)
//! remembers and [`compare`](super::apply::compare) finds.

use std::path::Path;

use serde::Serialize;
use specta::Type;

use crate::instances::schema::{InstanceFile, LoaderKind};
use crate::mods::installed::{registry_path, PackOrigin};
use crate::mods::modpack::friend::apply::Comparison;
use crate::mods::modpack::friend::settings::SettingStep;
use crate::mods::modpack::friend::state::{LastShare, SharedMod};
use crate::mods::modpack::friend::travel::travels;
use crate::mods::modpack::schema::{ModpackSummary, ModpackVersionBump};
use crate::mods::platform::InstalledMod;

/// The card: what changed in the host's instance since the last file.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct FriendStatus {
    pub last: Option<LastSaved>,
    pub added: u32,
    pub removed: u32,
    pub updated: u32,
    /// Another Minecraft, loader or loader version.
    pub version_changed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct LastSaved {
    pub at_unix_ms: f64,
    pub version: String,
}

pub struct HostNow<'a> {
    pub mods: &'a [InstalledMod],
    pub mc_version: &'a str,
    pub loader: LoaderKind,
    pub loader_version: Option<&'a str>,
}

/// Settings are not counted: mods rewrite their configs at every launch.
pub fn status(last: Option<&LastShare>, now: &HostNow<'_>) -> FriendStatus {
    let mut out = FriendStatus {
        last: None,
        added: 0,
        removed: 0,
        updated: 0,
        version_changed: false,
    };
    let Some(last) = last else { return out };
    out.last = Some(LastSaved {
        at_unix_ms: last.at_unix_ms,
        version: last.version.clone(),
    });
    out.version_changed = last.mc_version != now.mc_version
        || last.loader != now.loader
        || last.loader_version.as_deref() != now.loader_version;

    // Same bytes first, so that a mod listed twice is not taken for an update.
    let mut then: Vec<&SharedMod> = last.mods.iter().collect();
    let mut rest: Vec<&InstalledMod> = Vec::new();
    for m in now.mods.iter().filter(|m| travels(m)) {
        match then
            .iter()
            .position(|s| s.sha1.eq_ignore_ascii_case(&m.sha1))
        {
            Some(at) => {
                then.swap_remove(at);
            }
            None => rest.push(m),
        }
    }
    for m in rest {
        let same = |s: &&SharedMod| {
            m.project_id.is_some() && s.project_id == m.project_id && s.source == m.source
        };
        match then.iter().position(same) {
            Some(at) => {
                then.swap_remove(at);
                out.updated += 1;
            }
            None => out.added += 1,
        }
    }
    out.removed = then.len() as u32;
    out
}

/// An instance made from an earlier file of the same set.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct FriendTarget {
    pub instance_id: String,
    pub name: String,
    pub revision: u32,
    /// When the file it was last brought to was saved.
    pub created_unix_ms: f64,
}

/// `None` when the instance is not from this set, or was detached from it:
/// detaching clears only `instance.json`.
pub fn target(
    inst: &InstanceFile,
    origin: Option<&PackOrigin>,
    share_id: &str,
) -> Option<FriendTarget> {
    inst.mrpack_name.as_ref()?;
    let share = origin?.share.as_ref()?;
    (share.share_id == share_id).then(|| FriendTarget {
        instance_id: inst.id.clone(),
        name: inst.name.clone(),
        revision: share.revision,
        created_unix_ms: share.created_unix_ms,
    })
}

/// By `instance.json` alone: attached to a pack that no catalogue is named for.
pub fn may_be_from_friend(inst: &InstanceFile) -> bool {
    inst.mrpack_name.is_some() && inst.mrpack_source.is_none()
}

/// Whether the instance was made from a friend's file. Reads the pack record only
/// for a pack no catalogue is named for, so a list of instances stays cheap.
pub fn is_from_friend(instance_root: &Path, inst: &InstanceFile) -> bool {
    #[derive(serde::Deserialize)]
    struct Record {
        #[serde(default)]
        pack_origin: Option<Origin>,
    }
    #[derive(serde::Deserialize)]
    struct Origin {
        #[serde(default)]
        share: Option<serde::de::IgnoredAny>,
    }
    if !may_be_from_friend(inst) {
        return false;
    }
    let path = registry_path(instance_root);
    let read = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Record>(&bytes).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(e) => Err(e.to_string()),
    };
    match read {
        Ok(record) => record.pack_origin.is_some_and(|o| o.share.is_some()),
        // Shown as a pack opened from a file, which offers no catalogue update
        // either.
        Err(e) => {
            crate::diag!("[friend] {} cannot be read: {e}", path.display());
            false
        }
    }
}

/// The friend's window: what the newer file would change.
#[derive(Debug, Clone, Serialize, Type)]
pub struct FriendDiff {
    pub added: Vec<String>,
    pub updated: Vec<String>,
    pub removed: Vec<String>,
    /// The user's own files that make room; they go to the Recycle Bin.
    pub replaces_own: Vec<String>,
    /// Jars this update takes from the file itself: no site has checked them.
    pub inside: Vec<String>,
    pub settings_taken: u32,
    /// Settings that differ on both sides and stay unless the user says so.
    pub settings_conflicts: u32,
    pub version_bump: Option<ModpackVersionBump>,
    /// The file was saved before the one this instance is on.
    pub older: bool,
    /// This very file is already in place.
    pub same: bool,
    pub created_unix_ms: f64,
    /// Of the file that was read; the update refuses any other.
    pub sha256: String,
}

pub(crate) fn describe(
    found: &Comparison,
    summary: &ModpackSummary,
    origin: &PackOrigin,
    inst: &InstanceFile,
    sha256: String,
) -> FriendDiff {
    let names = |replaces: bool| -> Vec<String> {
        found
            .plan
            .place
            .iter()
            .filter(|p| p.replaces == replaces)
            .map(|p| found.incoming_name(p.incoming))
            .collect()
    };
    let count = |steps: &[SettingStep]| {
        found
            .settings
            .iter()
            .filter(|s| steps.contains(&s.step))
            .count() as u32
    };
    let version_bump = (summary.game_version != inst.mc_version
        || summary.loader != inst.loader
        || summary.loader_version != inst.loader_version)
        .then(|| ModpackVersionBump {
            old_game_version: inst.mc_version.clone(),
            new_game_version: summary.game_version.clone(),
            old_loader_version: inst.loader_version.clone(),
            new_loader_version: summary.loader_version.clone(),
        });
    let settings_taken = count(&[SettingStep::TakeNew]);
    let settings_conflicts = count(&[SettingStep::Conflict]);
    let here = origin.share.as_ref().map_or(0, |s| s.revision);
    let (revision, created_unix_ms) = summary
        .share
        .as_ref()
        .map_or((0, 0.0), |s| (s.revision, s.created_unix_ms));
    FriendDiff {
        added: names(false),
        updated: names(true),
        removed: found
            .plan
            .set_aside
            .iter()
            .filter(|s| s.dropped)
            .map(|s| found.disk_name(s.disk))
            .collect(),
        replaces_own: found
            .plan
            .set_aside
            .iter()
            .filter(|s| s.friends)
            .map(|s| found.disk_name(s.disk))
            .collect(),
        inside: found
            .plan
            .place
            .iter()
            .filter(|p| found.lies_inside(p.incoming))
            .map(|p| found.incoming_name(p.incoming))
            .collect(),
        settings_taken,
        settings_conflicts,
        same: revision == here
            && version_bump.is_none()
            && found.plan.place.is_empty()
            && found.plan.set_aside.is_empty()
            && settings_taken + settings_conflicts == 0,
        older: revision < here,
        version_bump,
        created_unix_ms,
        sha256,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::installed::ShareReceived;
    use crate::mods::platform::ModSource;

    fn row(sha1: &str, project: Option<&str>) -> InstalledMod {
        InstalledMod {
            filename: format!("{sha1}.jar"),
            sha1: sha1.into(),
            source: project.map(|_| ModSource::Modrinth),
            project_id: project.map(String::from),
            version_id: None,
            name: sha1.into(),
            version_number: None,
            installed_at: String::new(),
            enabled: true,
            enrich_attempted: false,
            requires: vec![],
        }
    }

    fn last(mods: &[InstalledMod]) -> LastShare {
        LastShare {
            at_unix_ms: 7.0,
            version: "2027.1.1".into(),
            mc_version: "1.20.1".into(),
            loader: LoaderKind::Fabric,
            loader_version: Some("0.16.5".into()),
            mods: mods
                .iter()
                .map(|m| SharedMod {
                    sha1: m.sha1.clone(),
                    name: m.name.clone(),
                    source: m.source,
                    project_id: m.project_id.clone(),
                })
                .collect(),
        }
    }

    fn now(mods: &[InstalledMod]) -> HostNow<'_> {
        HostNow {
            mods,
            mc_version: "1.20.1",
            loader: LoaderKind::Fabric,
            loader_version: Some("0.16.5"),
        }
    }

    #[test]
    fn what_changed_since_the_last_file() {
        let then = [row("a", Some("p-a")), row("b", Some("p-b")), row("c", None)];
        let mut off = row("d", Some("p-d"));
        off.enabled = false;
        let host_only = row("lan", Some(super::super::HOST_ONLY_PROJECTS[0]));
        // a: another build; b: gone; c: the same bytes, now known to a site;
        // d: switched off, so not sent; e: new; the host-only mod never counts.
        let today = [
            row("a2", Some("p-a")),
            row("C", Some("p-c")),
            off,
            row("e", None),
            host_only,
        ];
        let s = status(Some(&last(&then)), &now(&today));
        assert_eq!((s.added, s.removed, s.updated), (1, 1, 1));
        assert!(!s.version_changed);
        assert_eq!(
            s.last,
            Some(LastSaved {
                at_unix_ms: 7.0,
                version: "2027.1.1".into()
            })
        );
    }

    #[test]
    fn another_minecraft_or_loader_is_a_change_of_its_own() {
        let mods = [row("a", None)];
        let same = now(&mods);
        for changed in [
            HostNow {
                mc_version: "1.21",
                ..now(&mods)
            },
            HostNow {
                loader: LoaderKind::Quilt,
                ..now(&mods)
            },
            HostNow {
                loader_version: Some("0.16.9"),
                ..now(&mods)
            },
        ] {
            assert!(status(Some(&last(&mods)), &changed).version_changed);
        }
        assert!(!status(Some(&last(&mods)), &same).version_changed);
    }

    #[test]
    fn nothing_has_changed_before_the_first_file() {
        let mods = [row("a", None)];
        assert_eq!(
            status(None, &now(&mods)),
            FriendStatus {
                last: None,
                added: 0,
                removed: 0,
                updated: 0,
                version_changed: false
            }
        );
    }

    #[test]
    fn a_friends_instance_is_told_from_any_other_pack() {
        let dir = tempfile::TempDir::new().unwrap();
        let inst = |name: Option<&str>, source: Option<&str>| -> InstanceFile {
            serde_json::from_value(serde_json::json!({
                "id": "i", "name": "n", "mc_version": "1.20.1", "loader": "fabric",
                "loader_version": null, "max_heap_mb": 4096, "extra_jvm_args": "",
                "created_unix_ms": 0.0, "mrpack_name": name, "mrpack_source": source,
            }))
            .unwrap()
        };
        let record = |share: serde_json::Value| {
            let at = crate::mods::installed::registry_dir(dir.path());
            std::fs::create_dir_all(&at).unwrap();
            let json = serde_json::json!({ "mods": [], "pack_origin": {
                "project_id": null, "source": "modrinth", "project_name": "p",
                "version": "1", "files": [], "share": share,
            }});
            std::fs::write(at.join("installed-mods.json"), json.to_string()).unwrap();
        };
        let pack = inst(Some("p"), None);
        assert!(!is_from_friend(dir.path(), &pack), "no record at all");
        record(serde_json::Value::Null);
        assert!(
            !is_from_friend(dir.path(), &pack),
            "a pack opened from a file"
        );
        record(serde_json::json!({
            "share_id": "id", "revision": 1, "created_unix_ms": 1.0, "baseline": {}, "friend_owned": []
        }));
        assert!(is_from_friend(dir.path(), &pack));
        assert!(!is_from_friend(dir.path(), &inst(None, None)), "detached");
        assert!(!is_from_friend(
            dir.path(),
            &inst(Some("p"), Some("modrinth"))
        ));
    }

    #[test]
    fn only_an_attached_instance_of_this_set_is_offered() {
        let inst = |attached: bool| -> InstanceFile {
            serde_json::from_value(serde_json::json!({
                "id": "i", "name": "From Ann", "mc_version": "1.20.1", "loader": "fabric",
                "loader_version": null, "max_heap_mb": 4096, "extra_jvm_args": "",
                "created_unix_ms": 0.0,
                "mrpack_name": if attached { Some("Ann's") } else { None },
            }))
            .unwrap()
        };
        let mut origin: PackOrigin = serde_json::from_value(serde_json::json!({
            "project_id": null, "source": "modrinth", "project_name": "Ann's",
            "version": "2027.1.1", "files": []
        }))
        .unwrap();
        assert_eq!(target(&inst(true), Some(&origin), "id"), None);
        origin.share = Some(ShareReceived {
            share_id: "id".into(),
            revision: 3,
            created_unix_ms: 5.0,
            baseline: Default::default(),
            friend_owned: vec![],
        });
        assert_eq!(
            target(&inst(true), Some(&origin), "id"),
            Some(FriendTarget {
                instance_id: "i".into(),
                name: "From Ann".into(),
                revision: 3,
                created_unix_ms: 5.0,
            })
        );
        assert_eq!(target(&inst(false), Some(&origin), "id"), None);
        assert_eq!(target(&inst(true), Some(&origin), "other"), None);
        assert_eq!(target(&inst(true), None, "id"), None);
    }
}
