//! From what a server said about a mod ([`Said`]) to what can be done in the
//! profile now. Pure. The log never changes, so a mod dealt with since is
//! settled and drops out; what the log left open stays open in the answer.

use std::collections::HashSet;

use serde::Serialize;
use specta::Type;

use crate::error::Result;
use crate::logs::diagnose::server_mods::{Named, Said};
use crate::mods::cited_resolve::WantedProject;
use crate::mods::mod_lookup::KnownJar;
use crate::mods::preflight::ParsedInstance;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct RefusedMod {
    /// The mod id or registry namespace the game printed.
    pub id: Option<String>,
    /// The display name the game printed.
    pub title: Option<String>,
    /// What to call it: the game's name, else the profile's, else the id.
    pub name: String,
    pub installed_version: Option<String>,
    /// `None`: the game did not print it.
    pub server_version: Option<String>,
    pub fix: ModFix,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ModFix {
    /// Not in the profile.
    Install,
    /// In the profile, switched off.
    Enable { sha1: String },
    /// Switched on here in a version the server does not take. `or_absent`: the
    /// game did not say whether the server has the mod at all, so switching it
    /// off is an answer too.
    OtherVersion {
        sha1: String,
        project: Option<WantedProject>,
        or_absent: bool,
        /// Enabled mods that need this one.
        needed_by: Vec<String>,
    },
    /// The server does not have it.
    Disable {
        sha1: String,
        needed_by: Vec<String>,
    },
}

/// The profile's jar a named mod is: by an id its descriptor declares or by its
/// whole name, switched on before switched off; else the switched-on jar that
/// carries it inside.
fn find<'a>(n: &Named, jars: &'a [KnownJar]) -> Option<&'a KnownJar> {
    let named = |j: &&KnownJar| j.is_named(n.id.as_deref(), n.title.as_deref());
    jars.iter()
        .filter(|j| j.enabled)
        .find(named)
        .or_else(|| jars.iter().find(named))
        .or_else(|| {
            let id = crate::mods::preflight::canon_id(n.id.as_deref()?);
            jars.iter().find(|j| j.enabled && j.carried.contains(&id))
        })
}

/// The jars that took no part in the refusal: put in, or switched on, after
/// `log_written`, when the log was last written. A time that does not parse is
/// not "later", so that mod stays listed.
pub fn changed_since(
    jars: &[KnownJar],
    history: &[crate::journal::JournalEntry],
    log_written: chrono::DateTime<chrono::Utc>,
) -> HashSet<String> {
    use crate::journal::{ContentAction, JournalEvent};
    let switched_on: HashSet<&str> = history
        .iter()
        .filter(|e| e.at_unix_ms > log_written.timestamp_millis() as f64)
        .filter_map(|e| match &e.event {
            JournalEvent::Content {
                action: ContentAction::ModEnabled,
                subject,
                ..
            } => Some(subject.as_str()),
            _ => None,
        })
        .collect();
    jars.iter()
        .filter(|j| {
            switched_on.contains(j.name.as_str())
                || chrono::DateTime::parse_from_rfc3339(&j.installed_at)
                    .is_ok_and(|at| at > log_written)
        })
        .map(|j| j.sha1.clone())
        .collect()
}

/// What is left to do about `named`, in the order the game gave. Empty:
/// everything is settled. `changed` is [`changed_since`]'s answer.
pub fn plan(
    named: &[Named],
    jars: &[KnownJar],
    parsed: &ParsedInstance,
    changed: &HashSet<String>,
) -> Result<Vec<RefusedMod>> {
    let mut out = Vec::new();
    for n in named {
        let jar = find(n, jars);
        let Some(fix) = fix_for(n, jar, parsed, changed)? else {
            continue;
        };
        out.push(RefusedMod {
            id: n.id.clone(),
            title: n.title.clone(),
            name: n
                .title
                .clone()
                .or_else(|| jar.map(|j| j.name.clone()))
                .or_else(|| n.id.clone())
                .unwrap_or_default(),
            installed_version: jar.and_then(KnownJar::version),
            server_version: n.server_version.clone(),
            fix,
        });
    }
    Ok(out)
}

fn fix_for(
    n: &Named,
    jar: Option<&KnownJar>,
    parsed: &ParsedInstance,
    changed: &HashSet<String>,
) -> Result<Option<ModFix>> {
    let Some(jar) = jar else {
        return Ok(match n.said {
            Said::ServerLacks | Said::ServerRejects => None,
            Said::ClientLacks | Said::ClientRejects | Said::Differs | Said::Unsaid => {
                Some(ModFix::Install)
            }
        });
    };
    if !jar.enabled {
        return Ok(match n.said {
            // `Unsaid`: whoever switched it off may have done so because the
            // server lacks it. Offering to switch it back on would be a guess.
            Said::ServerLacks | Said::ServerRejects | Said::Unsaid => None,
            Said::ClientLacks | Said::ClientRejects | Said::Differs => Some(ModFix::Enable {
                sha1: jar.sha1.clone(),
            }),
        });
    }
    let other_version = |or_absent| -> Result<Option<ModFix>> {
        Ok(Some(ModFix::OtherVersion {
            sha1: jar.sha1.clone(),
            project: jar
                .source
                .zip(jar.project_id.clone())
                .map(|(source, id)| WantedProject {
                    source,
                    project_id: id,
                }),
            or_absent,
            needed_by: if or_absent {
                needed_by(parsed, &jar.sha1)?
            } else {
                Vec::new()
            },
        }))
    };
    match n.said {
        Said::ServerLacks => Ok(Some(ModFix::Disable {
            sha1: jar.sha1.clone(),
            needed_by: needed_by(parsed, &jar.sha1)?,
        })),
        // The server's version is known, so only that one settles it.
        Said::Differs if n.server_version.is_some() => {
            if n.server_version == jar.version() {
                Ok(None)
            } else {
                other_version(false)
            }
        }
        _ if changed.contains(&jar.sha1) => Ok(None),
        // `ClientLacks`: the mod was here all along, so what the server has and
        // this one lacks came with another version of it.
        Said::ClientLacks | Said::Differs | Said::ClientRejects => other_version(false),
        Said::ServerRejects | Said::Unsaid => other_version(true),
    }
}

/// Names of the enabled mods that stop working without `sha1`.
pub fn needed_by(parsed: &ParsedInstance, sha1: &str) -> Result<Vec<String>> {
    Ok(parsed
        .removal_impact(&HashSet::from([sha1.to_string()]))?
        .dependents
        .into_iter()
        .map(|d| d.name)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::local::{
        DeclaredDep, DepSide, DependencyKind, DescriptorSource, ManifestDeps, ProvidedMod,
    };
    use crate::mods::mod_lookup::known_jars;
    use crate::mods::platform::{InstalledMod, LoaderKind, ModSource};
    use crate::mods::preflight::{ParsedMod, ParsedRow};
    use crate::mods::version_range::RangeFamily;
    use std::collections::HashMap;

    const BEFORE: &str = "2027-01-01T10:00:00Z";
    const LOG: &str = "2027-01-01T11:00:00Z";
    const AFTER: &str = "2027-01-01T12:00:00Z";

    fn provided(id: &str, version: &str) -> ProvidedMod {
        ProvidedMod {
            mod_id: id.into(),
            version: Some(version.into()),
            source: DescriptorSource::ModsToml,
        }
    }

    struct Jar(ParsedRow, InstalledMod);

    fn jar(id: &str, version: &str) -> Jar {
        let sha1 = format!("sha-{id}");
        let name = format!("The {id}");
        Jar(
            ParsedRow {
                parsed: ParsedMod {
                    sha1: sha1.clone(),
                    name: name.clone(),
                    manifest: ManifestDeps {
                        provided: vec![provided(id, version)],
                        sources_present: vec![DescriptorSource::ModsToml],
                        ..Default::default()
                    },
                },
                jij_provided: vec![],
                enabled: true,
                source: Some(ModSource::Modrinth),
                project_id: Some(format!("P{id}")),
                version_id: None,
                version_number: None,
            },
            InstalledMod {
                filename: format!("{id}.jar"),
                sha1,
                source: Some(ModSource::Modrinth),
                project_id: Some(format!("P{id}")),
                version_id: None,
                name,
                version_number: None,
                installed_at: BEFORE.into(),
                enabled: true,
                enrich_attempted: false,
                requires: vec![],
            },
        )
    }

    impl Jar {
        fn off(mut self) -> Self {
            self.0.enabled = false;
            self.1.enabled = false;
            self
        }
        fn put_in(mut self, at: &str) -> Self {
            self.1.installed_at = at.into();
            self
        }
        fn carrying(mut self, id: &str) -> Self {
            self.0.jij_provided.push(provided(id, "1"));
            self
        }
        fn needing(mut self, id: &str) -> Self {
            self.0.parsed.manifest.deps.push(DeclaredDep {
                dep_id: id.into(),
                range: "[0,)".into(),
                kind: DependencyKind::Required,
                side: DepSide::Both,
                family: RangeFamily::Maven,
                source: DescriptorSource::ModsToml,
            });
            self
        }
    }

    fn named(id: &str, said: Said) -> Named {
        Named {
            id: Some(id.into()),
            title: None,
            said,
            server_version: None,
        }
    }

    fn fix(n: Named, jars: Vec<Jar>) -> Option<ModFix> {
        let (rows, installed): (Vec<_>, Vec<_>) = jars.into_iter().map(|j| (j.0, j.1)).unzip();
        let parsed = ParsedInstance {
            rows,
            unreadable: vec![],
            loader: LoaderKind::Forge,
            era: crate::mods::local::descriptor_era("1.20.1"),
            mc: "1.20.1".into(),
            loader_version: None,
        };
        let known = known_jars(&parsed, &installed, &HashMap::new());
        let log = chrono::DateTime::parse_from_rfc3339(LOG).unwrap().to_utc();
        plan(&[n], &known, &parsed, &changed_since(&known, &[], log))
            .unwrap()
            .pop()
            .map(|m| m.fix)
    }

    fn short(f: Option<ModFix>) -> &'static str {
        match f {
            None => "settled",
            Some(ModFix::Install) => "install",
            Some(ModFix::Enable { .. }) => "enable",
            Some(ModFix::Disable { .. }) => "disable",
            Some(ModFix::OtherVersion {
                or_absent: false, ..
            }) => "version",
            Some(ModFix::OtherVersion {
                or_absent: true, ..
            }) => "version or disable",
        }
    }

    /// The table of the design, section 4.
    #[test]
    fn every_statement_against_every_state() {
        use Said::*;
        for (said, absent, off, on, on_since) in [
            (ClientLacks, "install", "enable", "version", "settled"),
            (ServerLacks, "settled", "settled", "disable", "disable"),
            (Differs, "install", "enable", "version", "settled"),
            (ClientRejects, "install", "enable", "version", "settled"),
            (
                ServerRejects,
                "settled",
                "settled",
                "version or disable",
                "settled",
            ),
            (
                Unsaid,
                "install",
                "settled",
                "version or disable",
                "settled",
            ),
        ] {
            let at = |jars| short(fix(named("lootr", said), jars));
            assert_eq!(at(vec![jar("other", "1")]), absent, "{said:?}, absent");
            assert_eq!(at(vec![jar("lootr", "1").off()]), off, "{said:?}, off");
            assert_eq!(at(vec![jar("lootr", "1")]), on, "{said:?}, on");
            assert_eq!(
                at(vec![jar("lootr", "1").put_in(AFTER)]),
                on_since,
                "{said:?}, put in since"
            );
        }
    }

    #[test]
    fn a_version_equal_to_the_servers_is_settled() {
        let n = |v: &str| Named {
            server_version: Some(v.into()),
            ..named("lootr", Said::Differs)
        };
        assert_eq!(short(fix(n("1.2"), vec![jar("lootr", "1.2")])), "settled");
        assert_eq!(short(fix(n("1.3"), vec![jar("lootr", "1.2")])), "version");
        // Another wrong version put in since settles nothing.
        assert_eq!(
            short(fix(n("1.3"), vec![jar("lootr", "1.4").put_in(AFTER)])),
            "version"
        );
    }

    #[test]
    fn a_mod_is_found_by_id_or_whole_name_never_by_resemblance() {
        let lookalike = || vec![jar("lootrplus", "1"), jar("loot", "1")];
        assert_eq!(
            short(fix(named("lootr", Said::ClientLacks), lookalike())),
            "install"
        );
        // `-` and `_` are one id to the loaders.
        assert_eq!(
            short(fix(
                named("toms-storage", Said::ServerLacks),
                vec![jar("toms_storage", "1")]
            )),
            "disable"
        );
        let by_title = Named {
            id: None,
            title: Some("the LOOTR".into()),
            ..named("x", Said::ServerLacks)
        };
        assert_eq!(short(fix(by_title, vec![jar("lootr", "1")])), "disable");
    }

    #[test]
    fn a_mod_carried_inside_another_is_here() {
        let host = || vec![jar("host", "1").carrying("lib")];
        assert_eq!(
            short(fix(
                named("lib", Said::ClientLacks),
                vec![jar("host", "1").carrying("lib").put_in(AFTER)]
            )),
            "settled"
        );
        match fix(named("lib", Said::ServerLacks), host()) {
            Some(ModFix::Disable { sha1, .. }) => assert_eq!(sha1, "sha-host"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn switching_off_says_who_needs_it() {
        match fix(
            named("lib", Said::ServerLacks),
            vec![jar("lib", "1"), jar("user", "1").needing("lib")],
        ) {
            Some(ModFix::Disable { needed_by, .. }) => assert_eq!(needed_by, ["The user"]),
            other => panic!("{other:?}"),
        }
    }

    /// Switching on leaves `installed_at` alone; the history knows.
    #[test]
    fn a_mod_switched_on_since_has_changed() {
        use crate::journal::{content_versioned, ContentAction, JournalEntry};
        let j = jar("lootr", "1");
        let parsed = ParsedInstance {
            rows: vec![j.0],
            unreadable: vec![],
            loader: LoaderKind::Forge,
            era: crate::mods::local::descriptor_era("1.20.1"),
            mc: "1.20.1".into(),
            loader_version: None,
        };
        let known = known_jars(&parsed, &[j.1], &HashMap::new());
        let at = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().to_utc();
        let history = |when: &str| {
            [JournalEntry {
                at_unix_ms: at(when).timestamp_millis() as f64,
                event: content_versioned(ContentAction::ModEnabled, "The lootr", None, None),
            }]
        };
        assert!(changed_since(&known, &history(BEFORE), at(LOG)).is_empty());
        assert_eq!(changed_since(&known, &history(AFTER), at(LOG)).len(), 1);
    }
}
