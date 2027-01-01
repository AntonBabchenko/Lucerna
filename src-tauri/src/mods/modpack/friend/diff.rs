//! Which jars and packs change when a newer file arrives (spec §5.1). Pure: the
//! caller lists what is on disk and says when two files are the same mod.
//!
//! An update brings the set to the host's. The friend's own mods stay, unless the
//! host now has the same mod: two copies would stop the game.

use std::collections::HashSet;

use crate::error::Error;
use crate::mods::installed::PackOriginFile;
use crate::mods::modpack::friend::format::Includes;
use crate::mods::platform::ModSource;

/// A mod's identity on a site. Blank ids are no identity.
pub type Identity = (ModSource, String);

/// A file the new set brings. `rel` is its path under `.minecraft/`, switched on.
#[derive(Debug, Clone)]
pub struct Incoming {
    pub rel: String,
    pub sha1: String,
    pub identity: Option<Identity>,
}

/// A file in `mods/`, `resourcepacks/` or `shaderpacks/`, in its spelling on disk.
#[derive(Debug, Clone)]
pub struct OnDisk {
    pub rel: String,
    pub sha1: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SetAside {
    /// Index into `disk`.
    pub disk: usize,
    /// Not put there by an earlier file: it goes to the Recycle Bin.
    pub friends: bool,
    /// The host dropped it: nothing of the new set stands in its place.
    pub dropped: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// Index into `incoming`.
    pub incoming: usize,
    /// The friend had this mod switched off.
    pub disabled: bool,
    pub replaces: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModPlan {
    pub set_aside: Vec<SetAside>,
    pub place: Vec<Place>,
    /// `(incoming, disk)`: already there with the same bytes.
    pub kept: Vec<(usize, usize)>,
    /// Hashes, in the new set, of mods the friend had before the host did.
    pub friend_owned: Vec<String>,
}

/// `recorded`: the files of the set as the last update left it. `friend_owned`:
/// that update's [`ModPlan::friend_owned`]. `same`: whether an incoming mod and a
/// jar on disk are one mod (never asked about packs).
pub fn plan(
    incoming: &[Incoming],
    disk: &[OnDisk],
    recorded: &[PackOriginFile],
    friend_owned: &[String],
    includes: Includes,
    same: &dyn Fn(usize, usize) -> bool,
) -> Result<ModPlan, Error> {
    let is_mod = |rel: &str| rel.starts_with("mods/");
    let recorded_sha: HashSet<&str> = recorded.iter().map(|r| r.sha1.as_str()).collect();
    // A file is the set's own when the last update put these bytes there.
    let from_set = |d: &OnDisk| {
        recorded_sha
            .iter()
            .any(|sha| sha.eq_ignore_ascii_case(&d.sha1))
            && !owned(friend_owned, &d.sha1)
    };

    let mut out = ModPlan::default();
    let mut taken: HashSet<usize> = HashSet::new();
    for (i, inc) in incoming.iter().enumerate() {
        let same_bytes = |d: &OnDisk| d.sha1.eq_ignore_ascii_case(&inc.sha1);
        // Every file on disk this one stands for: a mod by what it is, a pack by
        // its name.
        let pairs: Vec<usize> = disk
            .iter()
            .enumerate()
            .filter(|(k, d)| {
                !taken.contains(k)
                    && if is_mod(&inc.rel) {
                        is_mod(&d.rel) && (same_bytes(d) || same(i, *k))
                    } else {
                        switched_on(&d.rel).eq_ignore_ascii_case(&inc.rel)
                    }
            })
            .map(|(k, _)| k)
            .collect();
        taken.extend(&pairs);

        let on = pairs.is_empty() || pairs.iter().any(|k| disk[*k].enabled);
        let keep = pairs
            .iter()
            .copied()
            .find(|k| same_bytes(&disk[*k]) && disk[*k].enabled == on);
        for k in pairs.iter().copied().filter(|k| Some(*k) != keep) {
            out.set_aside.push(SetAside {
                disk: k,
                friends: !from_set(&disk[k]),
                dropped: false,
            });
        }
        match keep {
            Some(k) => out.kept.push((i, k)),
            None => out.place.push(Place {
                incoming: i,
                disabled: !on,
                replaces: !pairs.is_empty(),
            }),
        }

        // The friend had this mod before the host did. A build of their own put
        // in place of one of the set's does not count: the mod came with the set.
        let was_in_set = recorded.iter().any(|r| {
            !owned(friend_owned, &r.sha1)
                && (r.sha1.eq_ignore_ascii_case(&inc.sha1)
                    || inc.identity.as_ref().is_some_and(|(source, project)| {
                        r.source == *source && r.project_id == *project
                    }))
        });
        if is_mod(&inc.rel) && !was_in_set && pairs.iter().any(|k| !from_set(&disk[*k])) {
            out.friend_owned.push(inc.sha1.to_ascii_lowercase());
        }
    }

    // What the host dropped: only files that are still the set's, and only of a
    // kind this file speaks about.
    for (k, d) in disk.iter().enumerate() {
        let included = match d.rel.split('/').next() {
            Some("mods") => true,
            Some("resourcepacks") => includes.resourcepacks,
            Some("shaderpacks") => includes.shaderpacks,
            _ => false,
        };
        if included && !taken.contains(&k) && from_set(d) {
            out.set_aside.push(SetAside {
                disk: k,
                friends: false,
                dropped: true,
            });
        }
    }

    // A name that another, staying file holds. Both spellings of a mod are one
    // name: the launcher switches mods by that suffix.
    let leaving: HashSet<usize> = out.set_aside.iter().map(|s| s.disk).collect();
    for p in &out.place {
        let rel = &incoming[p.incoming].rel;
        let holder = disk
            .iter()
            .enumerate()
            .find(|(k, d)| !leaving.contains(k) && switched_on(&d.rel).eq_ignore_ascii_case(rel));
        if let Some((_, d)) = holder {
            return Err(Error::FriendNameTaken {
                filename: d.rel.rsplit('/').next().unwrap_or(&d.rel).to_string(),
            });
        }
    }
    Ok(out)
}

fn owned(friend_owned: &[String], sha1: &str) -> bool {
    friend_owned.iter().any(|s| s.eq_ignore_ascii_case(sha1))
}

fn switched_on(rel: &str) -> &str {
    rel.strip_suffix(".disabled").unwrap_or(rel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::modpack::schema::EnvSupport;

    fn inc(file: &str, sha: &str, project: &str) -> Incoming {
        Incoming {
            rel: format!("mods/{file}"),
            sha1: sha.into(),
            identity: (!project.is_empty()).then(|| (ModSource::Modrinth, project.into())),
        }
    }
    fn on(file: &str, sha: &str) -> OnDisk {
        OnDisk {
            rel: format!("mods/{file}"),
            sha1: sha.into(),
            enabled: !file.ends_with(".disabled"),
        }
    }
    fn rec(file: &str, sha: &str, project: &str) -> PackOriginFile {
        PackOriginFile {
            sha1: sha.into(),
            name: file.into(),
            filename: file.into(),
            install_path: format!("mods/{file}"),
            url: String::new(),
            size: 1.0,
            project_id: project.into(),
            version_id: String::new(),
            env_client: EnvSupport::Required,
            source: ModSource::Modrinth,
        }
    }
    const ALL: Includes = Includes {
        resourcepacks: true,
        shaderpacks: true,
    };
    /// What a test reads: names set aside (`!` = the friend's own), names placed
    /// (`-` = switched off), and the hashes the friend had first.
    fn show(
        i: &[Incoming],
        d: &[OnDisk],
        r: &[PackOriginFile],
        own: &[&str],
        same: &[(usize, usize)],
    ) -> (Vec<String>, Vec<String>, Vec<String>) {
        let own: Vec<String> = own.iter().map(|s| s.to_string()).collect();
        let p = plan(i, d, r, &own, ALL, &|a, b| same.contains(&(a, b))).unwrap();
        (
            p.set_aside
                .iter()
                .map(|s| format!("{}{}", if s.friends { "!" } else { "" }, d[s.disk].rel))
                .collect(),
            p.place
                .iter()
                .map(|x| format!("{}{}", if x.disabled { "-" } else { "" }, i[x.incoming].rel))
                .collect(),
            p.friend_owned,
        )
    }
    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn the_same_bytes_are_left_alone() {
        let got = show(
            &[inc("a.jar", "1", "A")],
            &[on("a.jar", "1")],
            &[rec("a.jar", "1", "A")],
            &[],
            &[],
        );
        assert_eq!(got, (s(&[]), s(&[]), s(&[])));
    }

    #[test]
    fn a_new_build_replaces_the_old_one() {
        let got = show(
            &[inc("a2.jar", "2", "A")],
            &[on("a1.jar", "1")],
            &[rec("a1.jar", "1", "A")],
            &[],
            &[(0, 0)],
        );
        assert_eq!(got, (s(&["mods/a1.jar"]), s(&["mods/a2.jar"]), s(&[])));
    }

    #[test]
    fn every_copy_of_a_mod_gives_way_to_one() {
        let got = show(
            &[inc("a3.jar", "3", "A")],
            &[on("a1.jar", "1"), on("own.jar", "2")],
            &[rec("a1.jar", "1", "A")],
            &[],
            &[(0, 0), (0, 1)],
        );
        assert_eq!(
            got,
            (
                s(&["mods/a1.jar", "!mods/own.jar"]),
                s(&["mods/a3.jar"]),
                s(&[])
            )
        );
    }

    #[test]
    fn a_second_copy_goes_even_when_the_hosts_bytes_are_there() {
        let got = show(
            &[inc("a1.jar", "1", "A")],
            &[on("a1.jar", "1"), on("own.jar", "2")],
            &[rec("a1.jar", "1", "A")],
            &[],
            &[(0, 0), (0, 1)],
        );
        assert_eq!(got, (s(&["!mods/own.jar"]), s(&[]), s(&[])));
    }

    #[test]
    fn a_deleted_mod_comes_back() {
        let got = show(
            &[inc("a.jar", "1", "A")],
            &[],
            &[rec("a.jar", "1", "A")],
            &[],
            &[],
        );
        assert_eq!(got.1, s(&["mods/a.jar"]));
    }

    #[test]
    fn a_dropped_mod_leaves_and_the_friends_own_stay() {
        let got = show(
            &[],
            &[on("a.jar", "1"), on("own.jar", "9")],
            &[rec("a.jar", "1", "A")],
            &[],
            &[],
        );
        assert_eq!(got.0, s(&["mods/a.jar"]));
    }

    #[test]
    fn a_jar_the_friend_put_in_its_place_stays_when_the_host_drops_the_mod() {
        let got = show(
            &[],
            &[on("a.jar", "7")],
            &[rec("a.jar", "1", "A")],
            &[],
            &[],
        );
        assert_eq!(got.0, s(&[]));
    }

    #[test]
    fn a_mod_the_friend_had_first_outlives_the_hosts() {
        // The host adds a mod the friend already has, with the same bytes.
        let one = show(
            &[inc("a.jar", "1", "A")],
            &[on("own.jar", "1")],
            &[],
            &[],
            &[],
        );
        assert_eq!(one, (s(&[]), s(&[]), s(&["1"])));
        // The host updates it.
        let two = show(
            &[inc("a2.jar", "2", "A")],
            &[on("own.jar", "1")],
            &[rec("own.jar", "1", "A")],
            &["1"],
            &[(0, 0)],
        );
        assert_eq!(two, (s(&["!mods/own.jar"]), s(&["mods/a2.jar"]), s(&["2"])));
        // The host drops it: the friend still has the mod.
        let three = show(
            &[],
            &[on("a2.jar", "2")],
            &[rec("a2.jar", "2", "A")],
            &["2"],
            &[],
        );
        assert_eq!(three, (s(&[]), s(&[]), s(&[])));
    }

    #[test]
    fn swapping_a_build_of_the_set_does_not_make_the_mod_the_friends() {
        let got = show(
            &[inc("a3.jar", "3", "A")],
            &[on("mine.jar", "7")],
            &[rec("a1.jar", "1", "A")],
            &[],
            &[(0, 0)],
        );
        assert_eq!(got, (s(&["!mods/mine.jar"]), s(&["mods/a3.jar"]), s(&[])));
    }

    #[test]
    fn switched_off_stays_off() {
        let got = show(
            &[inc("a2.jar", "2", "")],
            &[on("a1.jar.disabled", "1")],
            &[rec("a1.jar", "1", "A")],
            &[],
            &[(0, 0)],
        );
        assert_eq!(got.1, s(&["-mods/a2.jar"]));
        let same = show(
            &[inc("a.jar", "1", "A")],
            &[on("a.jar.disabled", "1")],
            &[rec("a.jar", "1", "A")],
            &[],
            &[],
        );
        assert_eq!((same.0, same.1), (s(&[]), s(&[])));
    }

    #[test]
    fn one_working_copy_keeps_the_mod_on() {
        let got = show(
            &[inc("a.jar", "1", "A")],
            &[on("a.jar.disabled", "1"), on("own.jar", "2")],
            &[rec("a.jar", "1", "A")],
            &[],
            &[(0, 0), (0, 1)],
        );
        assert_eq!(
            (got.0, got.1),
            (
                s(&["mods/a.jar.disabled", "!mods/own.jar"]),
                s(&["mods/a.jar"])
            )
        );
    }

    #[test]
    fn a_name_the_friends_other_mod_holds_is_refused() {
        for taken in ["a.jar", "A.jar", "a.jar.disabled"] {
            let got = plan(
                &[inc("a.jar", "1", "A")],
                &[on(taken, "9")],
                &[],
                &[],
                ALL,
                &|_, _| false,
            );
            assert_eq!(
                got.unwrap_err(),
                Error::FriendNameTaken {
                    filename: taken.into()
                }
            );
        }
    }

    #[test]
    fn a_name_freed_by_this_update_can_be_used() {
        let got = show(
            &[inc("a.jar", "2", "A")],
            &[on("a.jar", "1")],
            &[rec("a.jar", "1", "A")],
            &[],
            &[(0, 0)],
        );
        assert_eq!((got.0, got.1), (s(&["mods/a.jar"]), s(&["mods/a.jar"])));
    }

    #[test]
    fn packs_go_by_name_and_stay_when_the_host_left_the_kind_out() {
        let pack = |sha: &str| OnDisk {
            rel: "resourcepacks/p.zip".into(),
            sha1: sha.into(),
            enabled: true,
        };
        let old = PackOriginFile {
            install_path: "resourcepacks/p.zip".into(),
            ..rec("p.zip", "1", "")
        };
        let new = Incoming {
            rel: "resourcepacks/p.zip".into(),
            sha1: "2".into(),
            identity: None,
        };
        let got = show(&[new], &[pack("1")], std::slice::from_ref(&old), &[], &[]);
        assert_eq!(
            (got.0, got.1),
            (s(&["resourcepacks/p.zip"]), s(&["resourcepacks/p.zip"]))
        );
        let gone = |includes| {
            plan(
                &[],
                &[pack("1")],
                std::slice::from_ref(&old),
                &[],
                includes,
                &|_, _| false,
            )
            .unwrap()
            .set_aside
            .len()
        };
        assert_eq!((gone(ALL), gone(Includes::default())), (1, 0));
    }
}
