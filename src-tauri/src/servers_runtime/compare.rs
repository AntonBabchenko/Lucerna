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
    /// File names of jars that match nothing by bytes and say nothing of what they
    /// are: they would not read, or have no id and no project. In no list above.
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
    /// The server has this mod in another jar, which the profile has too or is
    /// offered: the game does not start with both.
    pub duplicate: bool,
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

/// Each jar of `server` with its jar of `profile`, the surest pairs first and no
/// jar in two of them. Of two that fit, the switched-on one: a switched-off jar is
/// not what the game loads.
fn pair_up<'a>(profile: &'a [KnownJar], server: &[&KnownJar]) -> Vec<Option<&'a KnownJar>> {
    let mut fits: Vec<((bool, u8), usize, usize)> = Vec::new();
    for (si, s) in server.iter().enumerate() {
        for (pi, p) in profile.iter().enumerate() {
            if let Some(sure) = pairing(p, s) {
                fits.push(((!p.enabled, sure), si, pi));
            }
        }
    }
    fits.sort_unstable();
    let mut pairs = vec![None; server.len()];
    let mut used = HashSet::new();
    for (_, si, pi) in fits {
        if pairs[si].is_none() && used.insert(pi) {
            pairs[si] = Some(&profile[pi]);
        }
    }
    pairs
}

/// What the jar is cannot be told, so neither can whether the other side has it.
fn is_unknown(jar: &KnownJar) -> bool {
    !jar.readable || (jar.ids.is_empty() && jar.project_id.is_none())
}

/// `jar` comes inside an enabled jar of `side`, every id it declares.
fn carried_in<'a>(jar: &KnownJar, side: impl Iterator<Item = &'a KnownJar> + Clone) -> bool {
    !jar.ids.is_empty()
        && jar
            .ids
            .keys()
            .all(|id| side.clone().any(|s| s.enabled && s.carried.contains(id)))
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
    let mut seen = HashSet::new();
    let server: Vec<&KnownJar> = server
        .iter()
        .filter(|s| s.enabled && seen.insert(s.sha1.to_ascii_lowercase()))
        .collect();
    let pairs = pair_up(profile, &server);
    let paired: HashSet<&str> = pairs.iter().flatten().map(|p| p.sha1.as_str()).collect();
    for (s, pair) in server.iter().zip(pairs) {
        let missing = |switched_off| MissingMod {
            name: s.name.clone(),
            version: s.version(),
            server_sha1: s.sha1.clone(),
            switched_off,
            named: is_named(s),
        };
        match pair {
            None if is_unknown(s) => out.unread.push(s.filename.clone()),
            None if carried_in(s, profile.iter()) => {}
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
        let duplicate = server
            .iter()
            .any(|s| s.ids.keys().any(|id| p.ids.contains_key(id)));
        if is_unknown(p) {
            out.unread.push(p.filename.clone());
        } else if duplicate || !carried_in(p, server.iter().copied()) {
            out.extra.push(ExtraMod {
                name: p.name.clone(),
                version: p.version(),
                sha1: p.sha1.clone(),
                needed_by: Vec::new(),
                named: is_named(p),
                duplicate,
            });
        }
    }
    sort(&mut out);
    out
}

fn sort(diff: &mut ModDifference) {
    let by_name = |a: &str, b: &str| a.to_lowercase().cmp(&b.to_lowercase());
    diff.missing
        .sort_by(|a, b| b.named.cmp(&a.named).then(by_name(&a.name, &b.name)));
    diff.different
        .sort_by(|a, b| b.named.cmp(&a.named).then(by_name(&a.name, &b.name)));
    diff.extra
        .sort_by(|a, b| b.named.cmp(&a.named).then(by_name(&a.name, &b.name)));
}

/// Put `titles` (by SHA-1, from the jars' own descriptors) in the place of names
/// that are only file names.
pub fn give_titles(diff: &mut ModDifference, titles: &HashMap<String, String>) {
    let give = |name: &mut String, sha1: &str| {
        if let Some(title) = titles.get(sha1) {
            name.clone_from(title);
        }
    };
    for m in &mut diff.missing {
        give(&mut m.name, &m.server_sha1);
    }
    for m in &mut diff.different {
        give(&mut m.name, &m.server_sha1);
        give(&mut m.name, &m.old_sha1);
    }
    for m in &mut diff.extra {
        give(&mut m.name, &m.sha1);
    }
    sort(diff);
}

/// Leave out what belongs to one side by its own descriptor: a server-only mod
/// is not missing here, a client-only one is not extra. A mod the game named
/// stays: the refusal knows better.
pub fn drop_one_sided(diff: &mut ModDifference, sides: &HashMap<String, ModEnvironment>) {
    diff.missing
        .retain(|m| m.named || sides.get(&m.server_sha1) != Some(&ModEnvironment::Server));
    diff.extra
        .retain(|m| m.named || m.duplicate || sides.get(&m.sha1) != Some(&ModEnvironment::Client));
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
    fn a_second_jar_of_a_mod_the_server_has_is_listed_as_a_duplicate() {
        let extra = |p: &[KnownJar], s: &[KnownJar]| -> Vec<(String, bool)> {
            compare(p, s, &[])
                .extra
                .iter()
                .map(|e| (e.sha1.clone(), e.duplicate))
                .collect()
        };
        let p = [jar("a", "0", "a0"), jar("a", "1", "a1")];
        assert_eq!(
            extra(&p, &[jar("a", "1", "a1")]),
            [("a0".to_string(), true)]
        );
        // One of the two is replaced, the other still has to go.
        assert_eq!(brief(&p, &[jar("a", "2", "a2")], &[]), "|A:0->2|A|");
        // A switched-off one harms nobody.
        assert!(extra(&[off(p[0].clone()), p[1].clone()], &[jar("a", "1", "a1")]).is_empty());
        assert_eq!(extra(&p[..1], &[]), [("a0".to_string(), false)]);
    }

    #[test]
    fn one_jar_is_never_paired_with_two() {
        let mut both = jar("a", "1", "ab");
        both.ids.insert("b".into(), Some("1".into()));
        let apart = [jar("a", "2", "a2"), jar("b", "2", "b2")];
        assert_eq!(brief(&[both.clone()], &apart, &[]), "B|A:1->2||");
        assert_eq!(brief(&apart, &[both], &[]), "|A:2->1|B|");
        // Two files of one project are two mods.
        let of = |mut j: KnownJar| {
            j.source = Some(ModSource::Modrinth);
            j.project_id = Some("P".into());
            j
        };
        let (main, addon) = (of(jar("main", "1", "m")), of(jar("addon", "1", "n")));
        assert_eq!(
            brief(&[addon.clone(), main.clone()], &[main.clone()], &[]),
            "||ADDON|"
        );
        assert_eq!(brief(&[main.clone()], &[addon, main], &[]), "ADDON|||");
    }

    #[test]
    fn a_jar_that_says_nothing_of_itself_is_called_neither_missing_nor_extra() {
        let nameless = |sha: &str| KnownJar {
            ids: Default::default(),
            ..jar("lib", "1", sha)
        };
        assert_eq!(
            brief(&[nameless("l1")], &[nameless("l2")], &[]),
            "|||lib-l2.jar,lib-l1.jar"
        );
        assert_eq!(brief(&[nameless("l1")], &[nameless("l1")], &[]), "|||");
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
    fn a_name_taken_from_the_file_is_told_from_a_given_one() {
        let named = |name: &str, filename: &str| KnownJar {
            name: name.into(),
            filename: filename.into(),
            ..jar("a", "1", "a1")
        };
        assert!(named("lootr-1.2", "lootr-1.2.jar").named_by_file());
        assert!(named("lootr-1.2", "lootr-1.2.jar.disabled").named_by_file());
        assert!(!named("Lootr", "lootr-1.2.jar").named_by_file());
    }

    #[test]
    fn a_title_replaces_a_file_name_and_the_list_is_in_order_again() {
        let p = [
            jar("b", "1", "b1"),
            jar("x", "1", "x1"),
            jar("y", "1", "y1"),
        ];
        let s = [
            jar("b", "2", "b2"),
            jar("c", "1", "c1"),
            jar("d", "1", "d1"),
        ];
        let mut d = compare(&p, &s, &[]);
        let titles = [("b2", "Pair"), ("c1", "Zoo"), ("x1", "Zebra")]
            .map(|(sha, t)| (sha.to_string(), t.to_string()));
        give_titles(&mut d, &titles.into());
        let names = |v: Vec<&String>| v.into_iter().cloned().collect::<Vec<_>>().join(",");
        assert_eq!(names(d.missing.iter().map(|m| &m.name).collect()), "D,Zoo");
        assert_eq!(names(d.different.iter().map(|m| &m.name).collect()), "Pair");
        assert_eq!(names(d.extra.iter().map(|m| &m.name).collect()), "Y,Zebra");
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
