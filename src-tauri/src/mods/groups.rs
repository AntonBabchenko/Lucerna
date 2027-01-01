//! Per-instance mod groups: the user's own sections of the installed list.
//!
//! File: `{instance}/lucerna/mod-groups.json`. One group per mod. A member
//! records every identity its jar had — bytes, platform project, loader mod ids —
//! so it survives an update, a version switch, a trash restore, a pack update and
//! a move to the other platform; `InstalledMod` stays untouched.
//!
//! Fallback direction: absent → no groups. Unreadable or unparseable → an ERROR,
//! never "no groups": a write over that answer would erase the user's groups.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use tokio::fs;

use crate::error::{Error, Result};
use crate::mods::platform::ModSource;

const FILE_NAME: &str = "mod-groups.json";
const MAX_NAME_CHARS: usize = 60;
/// A unique temp name per write — the `holds::save` shape.
static WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

/// What is known about one installed jar: everything a member can be found by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JarIdentity {
    /// The registry's own spelling — what the list compares with.
    pub sha1: String,
    pub source: Option<ModSource>,
    pub project_id: Option<String>,
    /// `same_mod::loader_ids`; empty when the jar could not be read.
    pub mod_ids: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ModSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub mod_ids: BTreeSet<String>,
    pub sha1: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub members: Vec<Member>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct OnDisk {
    groups: Vec<Group>,
}

/// Where `assign` puts the mods.
#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GroupTarget {
    None,
    Existing { id: String },
    New { name: String },
}

#[derive(Debug, Clone, Copy, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum MoveDirection {
    Up,
    Down,
}

/// Why a group name was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum GroupNameProblem {
    Empty,
    TooLong,
    ControlCharacter,
    Taken,
}

impl std::fmt::Display for GroupNameProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Empty => "it is empty",
            Self::TooLong => "it is too long",
            Self::ControlCharacter => "it has a control character",
            Self::Taken => "another group has it",
        })
    }
}

/// How well a member describes a jar; a smaller number is the better match.
fn match_rank(m: &Member, jar: &JarIdentity) -> Option<u8> {
    if m.sha1.eq_ignore_ascii_case(&jar.sha1) {
        return Some(0);
    }
    if m.source.is_some() && m.source == jar.source {
        if let (Some(a), Some(b)) = (&m.project_id, &jar.project_id) {
            // Two projects of one platform are two mods even when their jars share a
            // mod id (the parts of a legacy suite carry one `mcmod.info`).
            return (a == b).then_some(1);
        }
    }
    m.mod_ids
        .intersection(&jar.mod_ids)
        .next()
        .is_some()
        .then_some(2)
}

/// `(group, member)` each jar belongs to, in the order of `jars`.
///
/// A member speaks only for the jars closest to it. While its own jar is installed
/// that is this jar alone: a second copy of the project is in a group only when it
/// was put there. Once the jar is gone it is what replaced it, which is how an update
/// stays in its group. A jar several members speak for takes the closest, the first
/// one on a tie.
fn owners(groups: &[Group], jars: &[JarIdentity]) -> Vec<Option<(usize, usize)>> {
    let mut best: Vec<Option<(u8, usize, usize)>> = vec![None; jars.len()];
    for (g, group) in groups.iter().enumerate() {
        for (m, member) in group.members.iter().enumerate() {
            let ranks: Vec<(usize, u8)> = jars
                .iter()
                .enumerate()
                .filter_map(|(at, jar)| match_rank(member, jar).map(|rank| (at, rank)))
                .collect();
            let Some(nearest) = ranks.iter().map(|(_, rank)| *rank).min() else {
                continue;
            };
            for (at, _) in ranks.iter().filter(|(_, rank)| *rank == nearest) {
                let claim = (nearest, g, m);
                if best[*at].map_or(true, |b| claim < b) {
                    best[*at] = Some(claim);
                }
            }
        }
    }
    best.into_iter()
        .map(|b| b.map(|(_, g, m)| (g, m)))
        .collect()
}

/// The installed jars of each group, in the order of `jars`.
pub fn resolve(groups: &[Group], jars: &[JarIdentity]) -> Vec<Vec<String>> {
    let mut out = vec![Vec::new(); groups.len()];
    for (jar, owner) in jars.iter().zip(owners(groups, jars)) {
        if let Some((g, _)) = owner {
            out[g].push(jar.sha1.clone());
        }
    }
    out
}

/// Bring the recorded identities up to date with the jars they match now, so a
/// jar first known by its bytes alone is not lost once it has a project. Afterwards
/// every grouped jar has a member of its own: where one member spoke for several
/// jars, each further one gets a copy.
fn refresh(groups: &mut [Group], jars: &[JarIdentity]) {
    let mut taken: HashSet<(usize, usize)> = HashSet::new();
    for (jar, owner) in jars.iter().zip(owners(groups, jars)) {
        let Some((g, m)) = owner else {
            continue;
        };
        let at = if taken.insert((g, m)) {
            m
        } else {
            let copy = groups[g].members[m].clone();
            groups[g].members.push(copy);
            groups[g].members.len() - 1
        };
        let member = &mut groups[g].members[at];
        member.sha1 = jar.sha1.clone();
        // Never forget an identity because today's read has less to say.
        if jar.source.is_some() && jar.project_id.is_some() {
            member.source = jar.source;
            member.project_id = jar.project_id.clone();
        }
        if !jar.mod_ids.is_empty() {
            member.mod_ids = jar.mod_ids.clone();
        }
    }
}

fn checked_name(groups: &[Group], raw: &str, except: Option<&str>) -> Result<String> {
    let name = raw.trim();
    let refuse = |reason| {
        Err(Error::ModGroupNameInvalid {
            name: name.to_string(),
            reason,
        })
    };
    if name.is_empty() {
        return refuse(GroupNameProblem::Empty);
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return refuse(GroupNameProblem::TooLong);
    }
    if name.chars().any(char::is_control) {
        return refuse(GroupNameProblem::ControlCharacter);
    }
    let key = name.to_lowercase();
    if groups
        .iter()
        .any(|g| Some(g.id.as_str()) != except && g.name.to_lowercase() == key)
    {
        return refuse(GroupNameProblem::Taken);
    }
    Ok(name.to_string())
}

fn index_of(groups: &[Group], id: &str) -> Result<usize> {
    groups
        .iter()
        .position(|g| g.id == id)
        .ok_or(Error::ModGroupNotFound)
}

/// Put the jars `shas` into `target` and out of every other group. A jar that is
/// not installed is an error and changes nothing. `edit` has run `refresh` before it,
/// so every grouped jar has a member of its own.
pub fn assign(
    groups: &mut Vec<Group>,
    jars: &[JarIdentity],
    shas: &[String],
    target: GroupTarget,
) -> Result<()> {
    let picked = shas
        .iter()
        .map(|s| {
            jars.iter()
                .find(|j| j.sha1.eq_ignore_ascii_case(s))
                .ok_or(Error::ModGroupModGone)
        })
        .collect::<Result<Vec<_>>>()?;
    let to = match target {
        GroupTarget::None => None,
        GroupTarget::Existing { id } => Some(index_of(groups, &id)?),
        GroupTarget::New { name } => {
            let name = checked_name(groups, &name, None)?;
            groups.push(Group {
                id: uuid::Uuid::new_v4().to_string(),
                name,
                members: Vec::new(),
            });
            Some(groups.len() - 1)
        }
    };

    let moving: HashSet<String> = picked.iter().map(|j| j.sha1.to_ascii_lowercase()).collect();
    let staying: HashSet<String> = jars
        .iter()
        .map(|j| j.sha1.to_ascii_lowercase())
        .filter(|s| !moving.contains(s))
        .collect();
    // A member whose exact jar is another installed one belongs to that jar: a
    // disabled twin of the same project must not follow this move.
    for g in groups.iter_mut() {
        g.members.retain(|m| {
            staying.contains(&m.sha1.to_ascii_lowercase())
                || !picked.iter().any(|j| match_rank(m, j).is_some())
        });
    }
    if let Some(to) = to {
        groups[to]
            .members
            .extend(picked.into_iter().map(|j| Member {
                source: j.source,
                project_id: j.project_id.clone(),
                mod_ids: j.mod_ids.clone(),
                sha1: j.sha1.clone(),
            }));
    }
    Ok(())
}

pub fn rename(groups: &mut [Group], id: &str, name: &str) -> Result<()> {
    let at = index_of(groups, id)?;
    groups[at].name = checked_name(groups, name, Some(id))?;
    Ok(())
}

/// One place up or down; at the end of the list nothing moves.
pub fn shift(groups: &mut [Group], id: &str, direction: MoveDirection) -> Result<()> {
    let at = index_of(groups, id)?;
    match direction {
        MoveDirection::Up if at > 0 => groups.swap(at, at - 1),
        MoveDirection::Down if at + 1 < groups.len() => groups.swap(at, at + 1),
        MoveDirection::Up | MoveDirection::Down => {}
    }
    Ok(())
}

/// Forget the group. Its mods stay installed.
pub fn delete(groups: &mut Vec<Group>, id: &str) -> Result<()> {
    let at = index_of(groups, id)?;
    groups.remove(at);
    Ok(())
}

/// Serialises the read-modify-write of `edit`. One lock for every instance: an
/// edit is a click. Not `registry_lock` — that one is the two registries' own
/// (`tests/structural_registry_rmw_lock.rs`, rule 3).
fn groups_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

pub fn groups_path(instance_root: &Path) -> PathBuf {
    crate::mods::installed::registry_dir(instance_root).join(FILE_NAME)
}

fn unusable(instance_root: &Path, details: impl ToString) -> Error {
    Error::ModGroupsUnusable {
        path: groups_path(instance_root).display().to_string(),
        details: details.to_string(),
    }
}

pub async fn load(instance_root: &Path) -> Result<Vec<Group>> {
    let bytes = match fs::read(groups_path(instance_root)).await {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unusable(instance_root, e)),
    };
    serde_json::from_slice::<OnDisk>(&bytes)
        .map(|d| d.groups)
        .map_err(|e| unusable(instance_root, e))
}

/// Read, bring the recorded identities up to date with `jars`, change, write back,
/// and return what was written. `change` failing leaves the file as it was.
pub async fn edit(
    instance_root: &Path,
    jars: &[JarIdentity],
    change: impl FnOnce(&mut Vec<Group>) -> Result<()>,
) -> Result<Vec<Group>> {
    let _guard = groups_lock().lock().await;
    let mut groups = load(instance_root).await?;
    refresh(&mut groups, jars);
    change(&mut groups)?;
    let state = OnDisk { groups };
    save(instance_root, &state)
        .await
        .map_err(|e| unusable(instance_root, e))?;
    Ok(state.groups)
}

/// Temp-then-rename, the `holds::save` shape.
async fn save(instance_root: &Path, state: &OnDisk) -> std::io::Result<()> {
    fs::create_dir_all(crate::mods::installed::registry_dir(instance_root)).await?;
    let final_path = groups_path(instance_root);
    let seq = WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = final_path.with_extension(format!("json.tmp.{}.{seq}", std::process::id()));
    let bytes = serde_json::to_vec_pretty(state).map_err(std::io::Error::other)?;
    fs::write(&tmp, &bytes).await?;
    fs::rename(&tmp, &final_path).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn jar(sha1: &str, project: Option<&str>, ids: &[&str]) -> JarIdentity {
        JarIdentity {
            sha1: sha1.into(),
            source: project.map(|_| ModSource::Modrinth),
            project_id: project.map(Into::into),
            mod_ids: ids.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn new(name: &str) -> GroupTarget {
        GroupTarget::New { name: name.into() }
    }

    fn put(groups: &mut Vec<Group>, jars: &[JarIdentity], shas: &[&str], target: GroupTarget) {
        let shas: Vec<String> = shas.iter().map(|s| s.to_string()).collect();
        // As `edit` does before every change.
        refresh(groups, jars);
        assign(groups, jars, &shas, target).unwrap();
    }

    fn names(groups: &[Group]) -> Vec<&str> {
        groups.iter().map(|g| g.name.as_str()).collect()
    }

    fn problem(r: Result<()>) -> GroupNameProblem {
        match r {
            Err(Error::ModGroupNameInvalid { reason, .. }) => reason,
            other => panic!("expected a refused name, got {other:?}"),
        }
    }

    #[test]
    fn a_jar_matches_by_bytes_then_project_then_mod_id() {
        let member = |sha1: &str, project: Option<&str>, ids: &[&str]| {
            let j = jar(sha1, project, ids);
            Member {
                source: j.source,
                project_id: j.project_id,
                mod_ids: j.mod_ids,
                sha1: j.sha1,
            }
        };
        let group = |name: &str, m: Member| Group {
            id: name.into(),
            name: name.into(),
            members: vec![m],
        };
        let groups = vec![
            group("by-id", member("x1", None, &["axiom"])),
            group("by-project", member("x2", Some("P"), &[])),
            group("by-bytes", member("AA", None, &[])),
        ];
        let found = |j: JarIdentity| owners(&groups, &[j])[0].map(|(g, _)| g);
        assert_eq!(found(jar("aa", Some("P"), &["axiom"])), Some(2));
        assert_eq!(found(jar("bb", Some("P"), &["axiom"])), Some(1));
        assert_eq!(found(jar("bb", Some("Q"), &["axiom"])), Some(0));
        assert_eq!(found(jar("bb", None, &[])), None);
    }

    #[test]
    fn a_mod_is_in_one_group_at_a_time() {
        let jars = [jar("a", Some("A"), &["a"]), jar("b", Some("B"), &["b"])];
        let mut g = Vec::new();
        put(&mut g, &jars, &["a", "b"], new("Building"));
        put(&mut g, &jars, &["b"], new("Video"));
        assert_eq!(resolve(&g, &jars), vec![vec!["a"], vec!["b"]]);
        put(&mut g, &jars, &["b"], GroupTarget::None);
        assert_eq!(resolve(&g, &jars), vec![vec!["a"], vec![]]);
        assert!(g[1].members.is_empty());
    }

    #[test]
    fn moving_a_jar_leaves_its_twin_where_it_was() {
        // The enabled and the switched-off copy of one project.
        let jars = [jar("a1", Some("A"), &["a"]), jar("a2", Some("A"), &["a"])];
        let mut g = Vec::new();
        put(&mut g, &jars, &["a1"], new("Building"));
        put(&mut g, &jars, &["a2"], new("Video"));
        assert_eq!(resolve(&g, &jars), vec![vec!["a1"], vec!["a2"]]);
    }

    #[test]
    fn a_twin_is_in_a_group_only_when_it_was_put_there() {
        let jars = [jar("a1", Some("A"), &["a"]), jar("a2", Some("A"), &["a"])];
        let mut g = Vec::new();
        put(&mut g, &jars, &["a1"], new("Building"));
        assert_eq!(resolve(&g, &jars), vec![vec!["a1"]]);
        put(&mut g, &jars, &["a1"], new("Video"));
        assert_eq!(resolve(&g, &jars), vec![vec![], vec!["a1"]]);
    }

    #[test]
    fn two_jars_that_replaced_one_are_both_in_its_group_and_leave_it_one_by_one() {
        let mut g = Vec::new();
        put(
            &mut g,
            &[jar("a0", Some("A"), &[])],
            &["a0"],
            new("Building"),
        );
        let jars = [jar("a1", Some("A"), &[]), jar("a2", Some("A"), &[])];
        assert_eq!(resolve(&g, &jars), vec![vec!["a1", "a2"]]);
        // Somebody else's edit must not drop one of them.
        put(&mut g, &jars, &[], new("Video"));
        assert_eq!(resolve(&g, &jars), vec![vec!["a1", "a2"], vec![]]);
        put(&mut g, &jars, &["a2"], GroupTarget::None);
        assert_eq!(resolve(&g, &jars), vec![vec!["a1"], vec![]]);
    }

    #[test]
    fn a_suite_that_shares_a_mod_id_does_not_follow_a_removed_part() {
        // Two projects of one platform are two mods, whatever their jars call themselves.
        let mut g = Vec::new();
        let core = jar("s1", Some("Core"), &["suite"]);
        put(
            &mut g,
            std::slice::from_ref(&core),
            &["s1"],
            new("Building"),
        );
        let addon = jar("s2", Some("Addon"), &["suite"]);
        assert_eq!(
            resolve(&g, std::slice::from_ref(&addon)),
            vec![Vec::<String>::new()]
        );
        assert_eq!(resolve(&g, &[addon, core]), vec![vec!["s1"]]);
    }

    #[test]
    fn a_mod_stays_in_its_group_through_an_update_a_manual_one_and_a_platform_move() {
        let mut g = Vec::new();
        put(
            &mut g,
            &[jar("v1", Some("A"), &["a"]), jar("m1", None, &["m"])],
            &["v1", "m1"],
            new("Building"),
        );
        let mut moved = jar("v3", Some("999"), &["a"]);
        moved.source = Some(ModSource::Curseforge);
        assert_eq!(
            resolve(&g, &[jar("v2", Some("A"), &[])]),
            vec![vec!["v2"]],
            "update"
        );
        assert_eq!(
            resolve(&g, &[jar("m2", None, &["m"])]),
            vec![vec!["m2"]],
            "manual update"
        );
        assert_eq!(resolve(&g, &[moved]), vec![vec!["v3"]], "platform move");
    }

    #[test]
    fn a_removed_mod_comes_back_to_its_group() {
        let mut g = Vec::new();
        let a = jar("a", Some("A"), &["a"]);
        put(&mut g, std::slice::from_ref(&a), &["a"], new("Building"));
        // Another edit while it is gone.
        put(&mut g, &[jar("b", Some("B"), &["b"])], &["b"], new("Video"));
        assert_eq!(resolve(&g, &[a]), vec![vec!["a"], vec![]]);
    }

    #[tokio::test]
    async fn any_edit_records_what_is_known_about_a_jar_by_now() {
        let td = TempDir::new().unwrap();
        let unknown = [jar("x", None, &[])];
        let g = edit(td.path(), &unknown, |g| {
            assign(g, &unknown, &["x".into()], new("Building"))
        })
        .await
        .unwrap();
        let g = edit(td.path(), &[jar("x", Some("X"), &["x"])], |groups| {
            rename(groups, &g[0].id, "Tools")
        })
        .await
        .unwrap();
        assert_eq!(resolve(&g, &[jar("x2", Some("X"), &[])]), vec![vec!["x2"]]);
        // A later read that knows less takes nothing away.
        let g = edit(td.path(), &unknown, |groups| {
            rename(groups, &g[0].id, "Building")
        })
        .await
        .unwrap();
        assert_eq!(resolve(&g, &[jar("x3", None, &["x"])]), vec![vec!["x3"]]);
    }

    #[test]
    fn a_name_is_trimmed_and_checked() {
        let mut g = Vec::new();
        put(&mut g, &[], &[], new("  Building "));
        put(&mut g, &[], &[], new("Видео"));
        assert_eq!(names(&g), ["Building", "Видео"]);
        let id = g[0].id.clone();
        let mut try_name = |n: &str| problem(rename(&mut g, &id, n));
        assert_eq!(try_name("   "), GroupNameProblem::Empty);
        assert_eq!(try_name(&"я".repeat(61)), GroupNameProblem::TooLong);
        assert_eq!(try_name("a\nb"), GroupNameProblem::ControlCharacter);
        assert_eq!(try_name("ВИДЕО"), GroupNameProblem::Taken);
        rename(&mut g, &id, "building").unwrap();
        assert_eq!(
            names(&g),
            ["building", "Видео"],
            "its own name is not taken"
        );
        rename(&mut g, &id, &"я".repeat(60)).unwrap();
    }

    #[test]
    fn a_group_moves_one_place_and_stops_at_the_ends() {
        let mut g = Vec::new();
        for n in ["a", "b", "c"] {
            put(&mut g, &[], &[], new(n));
        }
        let (a, c) = (g[0].id.clone(), g[2].id.clone());
        shift(&mut g, &a, MoveDirection::Up).unwrap();
        shift(&mut g, &c, MoveDirection::Down).unwrap();
        assert_eq!(names(&g), ["a", "b", "c"]);
        shift(&mut g, &a, MoveDirection::Down).unwrap();
        assert_eq!(names(&g), ["b", "a", "c"]);
        shift(&mut g, &c, MoveDirection::Up).unwrap();
        assert_eq!(names(&g), ["b", "c", "a"]);
        delete(&mut g, &c).unwrap();
        assert_eq!(names(&g), ["b", "a"]);
        assert!(matches!(delete(&mut g, &c), Err(Error::ModGroupNotFound)));
    }

    #[test]
    fn a_jar_that_is_gone_is_refused_and_nothing_changes() {
        let jars = [jar("a", Some("A"), &[])];
        let mut g = Vec::new();
        put(&mut g, &jars, &["a"], new("Building"));
        let before = g.clone();
        let r = assign(&mut g, &jars, &["a".into(), "gone".into()], new("Video"));
        assert!(matches!(r, Err(Error::ModGroupModGone)));
        assert_eq!(g, before);
    }

    #[tokio::test]
    async fn groups_round_trip_through_the_sidecar() {
        let td = TempDir::new().unwrap();
        assert_eq!(load(td.path()).await.unwrap(), vec![], "absent is empty");
        let jars = [jar("a", Some("A"), &["a"])];
        let written = edit(td.path(), &jars, |g| {
            assign(g, &jars, &["a".into()], new("Building"))
        })
        .await
        .unwrap();
        assert_eq!(load(td.path()).await.unwrap(), written);
        assert_eq!(
            groups_path(td.path()),
            td.path().join("lucerna").join("mod-groups.json")
        );
    }

    #[tokio::test]
    async fn a_damaged_file_is_an_error_and_is_never_written_over() {
        let td = TempDir::new().unwrap();
        let path = groups_path(td.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // `{}` parses as JSON, yet says nothing about the groups.
        for damaged in ["{ not json", "{}"] {
            std::fs::write(&path, damaged).unwrap();
            let r = edit(td.path(), &[], |g| assign(g, &[], &[], new("Building"))).await;
            assert!(matches!(r, Err(Error::ModGroupsUnusable { .. })), "{r:?}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged);
        }
    }
}
