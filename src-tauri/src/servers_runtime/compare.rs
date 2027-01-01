//! The mods of a profile against the mods of an own server: what the profile
//! lacks, has in another version, and has on top. Pure; both sides are read by
//! the same reader (`mods::mod_lookup`), so a mod is the same mod by its bytes,
//! by an id its jar declares or by its project, never by resemblance.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use specta::Type;

use crate::logs::diagnose::server_mods::Named;
use crate::mods::local::ModEnvironment;
use crate::mods::mod_lookup::KnownJar;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Type)]
pub struct ModDifference {
    pub missing: Vec<MissingMod>,
    pub different: Vec<DifferentMod>,
    pub extra: Vec<ExtraMod>,
    /// File names of jars that would not read and match nothing by bytes or by
    /// project: what they are is unknown, so they are in no list above.
    pub unread: Vec<String>,
}

/// On the server, not switched on here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct MissingMod {
    pub name: String,
    pub version: Option<String>,
    pub server_sha1: String,
    /// The profile's own switched-off copy: switched on instead of copied.
    pub switched_off: Option<String>,
    pub named: bool,
}

/// On both sides in different versions. When the versions cannot be told apart,
/// both are the file names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct DifferentMod {
    pub name: String,
    pub old_sha1: String,
    pub server_sha1: String,
    pub have: String,
    pub want: String,
    pub named: bool,
}

/// Switched on here, not on the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct ExtraMod {
    pub name: String,
    pub version: Option<String>,
    pub sha1: String,
    /// Enabled mods that need this one.
    pub needed_by: Vec<String>,
    pub named: bool,
}

/// How sure a pair is, the surest first.
fn pairing(a: &KnownJar, b: &KnownJar) -> Option<u8> {
    if a.sha1.eq_ignore_ascii_case(&b.sha1) {
        Some(0)
    } else if a.ids.keys().any(|id| b.ids.contains_key(id)) {
        Some(1)
    } else if a.project_id.is_some() && a.project_id == b.project_id && a.source == b.source {
        Some(2)
    } else {
        None
    }
}

/// `jar` comes inside an enabled jar of `side`, every id it declares.
fn carried_in(jar: &KnownJar, side: &[KnownJar]) -> bool {
    !jar.ids.is_empty()
        && jar
            .ids
            .keys()
            .all(|id| side.iter().any(|s| s.enabled && s.carried.contains(id)))
}

/// Compare. `server` holds the jars the server loads, `named` the mods the game
/// named when it was refused (none when nobody was). `needed_by` is filled by the
/// caller, who can read the profile's dependencies.
pub fn compare(profile: &[KnownJar], server: &[KnownJar], named: &[Named]) -> ModDifference {
    let is_named = |j: &KnownJar| {
        named
            .iter()
            .any(|n| j.is_named(n.id.as_deref(), n.title.as_deref()))
    };
    let mut out = ModDifference::default();
    let mut paired: HashSet<&str> = HashSet::new();
    for s in server.iter().filter(|s| s.enabled) {
        // A switched-on jar first: a switched-off one is not what the game loads.
        let pair = profile
            .iter()
            .filter_map(|p| pairing(p, s).map(|sure| ((!p.enabled, sure), p)))
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, p)| p);
        paired.extend(
            profile
                .iter()
                .filter(|p| pairing(p, s).is_some())
                .map(|p| p.sha1.as_str()),
        );
        let missing = |switched_off| MissingMod {
            name: s.name.clone(),
            version: s.version(),
            server_sha1: s.sha1.clone(),
            switched_off,
            named: is_named(s),
        };
        match pair {
            None if !s.readable => out.unread.push(s.filename.clone()),
            None if carried_in(s, profile) => {}
            None => out.missing.push(missing(None)),
            Some(p) => {
                let same_bytes = p.sha1.eq_ignore_ascii_case(&s.sha1);
                let named = is_named(p) || is_named(s);
                let same_version =
                    same_bytes || (!named && p.version().is_some() && p.version() == s.version());
                if same_version && p.enabled {
                    continue;
                }
                if same_version {
                    out.missing.push(missing(Some(p.sha1.clone())));
                    continue;
                }
                let (have, want) = match (p.version(), s.version()) {
                    (Some(have), Some(want)) if have != want => (have, want),
                    _ => (p.filename.clone(), s.filename.clone()),
                };
                out.different.push(DifferentMod {
                    name: p.name.clone(),
                    old_sha1: p.sha1.clone(),
                    server_sha1: s.sha1.clone(),
                    have,
                    want,
                    named,
                });
            }
        }
    }
    for p in profile
        .iter()
        .filter(|p| p.enabled && !paired.contains(p.sha1.as_str()))
    {
        if !p.readable {
            out.unread.push(p.filename.clone());
        } else if !carried_in(p, server) {
            out.extra.push(ExtraMod {
                name: p.name.clone(),
                version: p.version(),
                sha1: p.sha1.clone(),
                needed_by: Vec::new(),
                named: is_named(p),
            });
        }
    }
    let by_name = |a: &str, b: &str| a.to_lowercase().cmp(&b.to_lowercase());
    out.missing
        .sort_by(|a, b| b.named.cmp(&a.named).then(by_name(&a.name, &b.name)));
    out.different
        .sort_by(|a, b| b.named.cmp(&a.named).then(by_name(&a.name, &b.name)));
    out.extra
        .sort_by(|a, b| b.named.cmp(&a.named).then(by_name(&a.name, &b.name)));
    out
}

/// Leave out what belongs to one side by its own descriptor: a server-only mod
/// is not missing here, a client-only one is not extra. A mod the game named
/// stays: the refusal knows better.
pub fn drop_one_sided(diff: &mut ModDifference, sides: &HashMap<String, ModEnvironment>) {
    diff.missing
        .retain(|m| m.named || sides.get(&m.server_sha1) != Some(&ModEnvironment::Server));
    diff.extra
        .retain(|m| m.named || sides.get(&m.sha1) != Some(&ModEnvironment::Client));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logs::diagnose::server_mods::Said;
    use crate::mods::platform::ModSource;

    fn jar(id: &str, version: &str, sha1: &str) -> KnownJar {
        KnownJar {
            sha1: sha1.into(),
            filename: format!("{id}-{sha1}.jar"),
            name: id.to_uppercase(),
            title: None,
            enabled: true,
            source: None,
            project_id: None,
            version_number: None,
            installed_at: String::new(),
            ids: [(id.to_string(), Some(version.to_string()))].into(),
            carried: Default::default(),
            readable: true,
        }
    }

    fn off(mut j: KnownJar) -> KnownJar {
        j.enabled = false;
        j
    }

    fn unread(name: &str, sha1: &str) -> KnownJar {
        KnownJar {
            ids: Default::default(),
            readable: false,
            ..jar(name, "1", sha1)
        }
    }

    fn named(id: &str) -> Vec<Named> {
        vec![Named {
            id: Some(id.into()),
            title: None,
            said: Said::Differs,
            server_version: None,
        }]
    }

    /// `missing | different | extra | unread`, one word per row.
    fn brief(profile: &[KnownJar], server: &[KnownJar], n: &[Named]) -> String {
        let d = compare(profile, server, n);
        let part = |v: Vec<String>| v.join(",");
        [
            part(
                d.missing
                    .iter()
                    .map(|m| match &m.switched_off {
                        Some(sha) => format!("{}<-{sha}", m.name),
                        None => m.name.clone(),
                    })
                    .collect(),
            ),
            part(
                d.different
                    .iter()
                    .map(|m| format!("{}:{}->{}", m.name, m.have, m.want))
                    .collect(),
            ),
            part(d.extra.iter().map(|m| m.name.clone()).collect()),
            part(d.unread),
        ]
        .join("|")
    }

    #[test]
    fn three_lists() {
        assert_eq!(
            brief(
                &[
                    jar("a", "1", "a1"),
                    jar("b", "1", "b1"),
                    jar("mine", "1", "m1")
                ],
                &[
                    jar("a", "1", "a1"),
                    jar("b", "2", "b2"),
                    jar("new", "3", "n3")
                ],
                &[]
            ),
            "NEW|B:1->2|MINE|"
        );
    }

    #[test]
    fn the_same_version_in_other_bytes_is_equal_until_the_game_names_it() {
        let (p, s) = ([jar("a", "1", "a1")], [jar("a", "1", "a2")]);
        assert_eq!(brief(&p, &s, &[]), "|||");
        assert_eq!(brief(&p, &s, &named("a")), "|A:a-a1.jar->a-a2.jar||");
        assert_eq!(brief(&p, &[jar("a", "1", "a1")], &named("a")), "|||");
    }

    #[test]
    fn versions_nobody_declares_are_shown_as_file_names() {
        let mut p = jar("a", "1", "a1");
        p.ids = [("a".to_string(), None)].into();
        assert_eq!(
            brief(&[p], &[jar("a", "1", "a2")], &[]),
            "|A:a-a1.jar->a-a2.jar||"
        );
    }

    #[test]
    fn a_switched_off_copy_is_switched_on_or_replaced() {
        assert_eq!(
            brief(&[off(jar("a", "1", "a1"))], &[jar("a", "1", "a1")], &[]),
            "A<-a1|||"
        );
        assert_eq!(
            brief(&[off(jar("a", "1", "a1"))], &[jar("a", "2", "a2")], &[]),
            "|A:1->2||"
        );
        // The switched-on copy is the one the game loads.
        assert_eq!(
            brief(
                &[off(jar("a", "1", "a1")), jar("a", "2", "a2")],
                &[jar("a", "1", "a1")],
                &[]
            ),
            "|A:2->1||"
        );
    }

    #[test]
    fn what_comes_inside_another_jar_is_there() {
        let mut host = jar("host", "1", "h");
        host.carried = ["lib".to_string()].into();
        let (host, lib) = ([host], jar("lib", "1", "l"));
        assert_eq!(brief(&host, &[host[0].clone(), lib.clone()], &[]), "|||");
        assert_eq!(brief(&[host[0].clone(), lib.clone()], &host, &[]), "|||");
        // Not when the carrier is switched off.
        assert_eq!(brief(&[off(host[0].clone())], &[lib], &[]), "LIB|||");
    }

    #[test]
    fn one_project_is_one_mod_even_under_a_new_id() {
        let of = |mut j: KnownJar| {
            j.source = Some(ModSource::Modrinth);
            j.project_id = Some("P".into());
            j
        };
        assert_eq!(
            brief(
                &[of(jar("old_id", "1", "a1"))],
                &[of(jar("new_id", "2", "a2"))],
                &[]
            ),
            "|OLD_ID:1->2||"
        );
    }

    #[test]
    fn an_unreadable_jar_is_called_neither_missing_nor_extra() {
        assert_eq!(brief(&[], &[unread("x", "x1")], &[]), "|||x-x1.jar");
        assert_eq!(brief(&[unread("y", "y1")], &[], &[]), "|||y-y1.jar");
        assert_eq!(
            brief(&[unread("x", "x1")], &[unread("x", "x1")], &[]),
            "|||"
        );
    }

    #[test]
    fn a_mod_of_one_side_only_is_left_out_unless_named() {
        let sides = HashMap::from([
            ("s".to_string(), ModEnvironment::Server),
            ("c".to_string(), ModEnvironment::Client),
        ]);
        let run = |n: &[Named]| {
            let mut d = compare(&[jar("cl", "1", "c")], &[jar("sv", "1", "s")], n);
            drop_one_sided(&mut d, &sides);
            (d.missing.len(), d.extra.len())
        };
        assert_eq!(run(&[]), (0, 0));
        assert_eq!(run(&named("cl")), (0, 1));
        assert_eq!(run(&named("sv")), (1, 0));
    }

    #[test]
    fn named_mods_come_first() {
        let d = compare(&[jar("a", "1", "a"), jar("z", "1", "z")], &[], &named("z"));
        let names: Vec<_> = d.extra.iter().map(|e| (e.name.as_str(), e.named)).collect();
        assert_eq!(names, [("Z", true), ("A", false)]);
    }
}
