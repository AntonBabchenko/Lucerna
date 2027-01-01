//! What the search is told about the mods: what each one needs, which ones are
//! likely causes, which ones go first. Everything is read from the pre-flight's
//! own parse of the instance, plus two needs it does not model (the language a
//! Forge mod is written in, and Fabric mods run by Connector).
//! Spec 2027-01-01 §4.1.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use crate::bisect::search::SearchInput;
use crate::instances::schema::LoaderKind;
use crate::journal::{ContentAction, JournalEntry, JournalEvent, LaunchOutcome};
use crate::mods::local::{DeclaredDep, DescriptorEra, DescriptorSource};
use crate::mods::platform::InstalledMod;
use crate::mods::preflight::{
    active_deps_for, canon_id, effective_rank, own_ids, row_provides, row_satisfies,
    ParsedInstance, ParsedRow,
};

/// Sinytra Connector's loader id.
const CONNECTOR: &str = "connector";

/// Language providers that come with the loader.
const BUILT_IN_LANGUAGES: &[&str] = &["javafml", "lowcodefml", "minecraft", "mcp"];

/// What gives mods Mixin before 1.13. Mods that use it seldom declare it.
const LEGACY_MIXIN: &[&str] = &[
    "mixinbooter",
    "unimixins",
    "mixinbootstrap",
    "spongemixins",
    "gasstation",
    "gtnhmixins",
];

/// Largest `mods.toml` read for its `modLoader` line.
const MAX_DESCRIPTOR_BYTES: u64 = 8 * 1024 * 1024;

/// The search's view of `members` (registry digests, in registry order).
/// `languages`: by digest, the `modLoader` of a Forge-family jar.
pub fn search_input(
    instance: &ParsedInstance,
    members: &[String],
    languages: &HashMap<String, String>,
    suspects: &HashSet<String>,
) -> SearchInput {
    let rows: Vec<Option<&ParsedRow>> = members.iter().map(|sha| instance.row(sha)).collect();
    let requires = rows
        .iter()
        .enumerate()
        .map(|(m, row)| {
            let Some(row) = row else {
                return Vec::new();
            };
            let language = languages.get(&members[m]).map(String::as_str);
            let mut needs: Vec<Vec<usize>> = Vec::new();
            for need in needs_of(row, instance, language) {
                let by = |r: &ParsedRow| match &need {
                    Need::Declared(dep) => row_satisfies(r, dep, instance.loader, instance.era),
                    Need::Id(id) => row_provides(r, id),
                };
                if by(row) {
                    continue;
                }
                let providers: Vec<usize> = rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.is_some_and(by))
                    .map(|(i, _)| i)
                    .collect();
                // Nobody: the set the user has already breaks this rule.
                if !providers.is_empty() && !needs.contains(&providers) {
                    needs.push(providers);
                }
            }
            needs
        })
        .collect();
    let first = (0..members.len())
        .filter(|&m| instance.era == DescriptorEra::Legacy && rows[m].is_some_and(is_legacy_mixin))
        .collect();
    SearchInput {
        requires,
        first,
        suspects: (0..members.len())
            .filter(|&m| rows[m].is_none() || suspects.contains(&members[m]))
            .collect(),
    }
}

enum Need<'a> {
    Declared(&'a DeclaredDep),
    Id(&'a str),
}

fn needs_of<'a>(
    row: &'a ParsedRow,
    instance: &ParsedInstance,
    language: Option<&'a str>,
) -> Vec<Need<'a>> {
    let manifest = &row.parsed.manifest;
    let required = |loader: LoaderKind| {
        active_deps_for(manifest, loader, instance.era)
            .filter(|d| d.kind.is_required())
            .map(Need::Declared)
    };
    if runs_through_connector(row, instance) {
        return std::iter::once(Need::Id(CONNECTOR))
            .chain(required(LoaderKind::Fabric))
            .collect();
    }
    let language = language.filter(|l| !BUILT_IN_LANGUAGES.contains(l));
    required(instance.loader)
        .chain(language.map(Need::Id))
        .collect()
}

/// A jar this Forge-family loader opens no file of, with a Fabric one inside.
fn runs_through_connector(row: &ParsedRow, instance: &ParsedInstance) -> bool {
    let present = &row.parsed.manifest.sources_present;
    matches!(instance.loader, LoaderKind::Forge | LoaderKind::NeoForge)
        && present.contains(&DescriptorSource::FabricJson)
        && !present
            .iter()
            .any(|s| effective_rank(*s, present, instance.loader, instance.era).is_some())
}

/// By id or by name: these are often coremods without a readable id.
fn is_legacy_mixin(row: &ParsedRow) -> bool {
    let name = canon_id(&row.parsed.name).replace([' ', '_'], "");
    own_ids(row)
        .iter()
        .map(|id| id.replace('_', ""))
        .chain([name])
        .any(|id| LEGACY_MIXIN.iter().any(|m| id.contains(m)))
}

/// Mods among `mods` that were installed, updated or switched on after the
/// last launch that ended normally, as digests. Empty when no such launch is on
/// record: then nothing says what is new. `journal` is newest first.
pub fn changed_since_last_good(journal: &[JournalEntry], mods: &[InstalledMod]) -> Vec<String> {
    let good = journal.iter().position(|e| {
        matches!(
            e.event,
            JournalEvent::Launch {
                outcome: LaunchOutcome::Ok,
                ..
            }
        )
    });
    let Some(good) = good else {
        return Vec::new();
    };
    let since = journal[good].at_unix_ms;
    let switched_on: HashSet<&str> = journal[..good]
        .iter()
        .filter_map(|e| match &e.event {
            JournalEvent::Content {
                action: ContentAction::ModEnabled | ContentAction::ModRestored,
                subject,
                ..
            } => Some(subject.as_str()),
            _ => None,
        })
        .collect();
    mods.iter()
        .filter(|m| {
            let installed = chrono::DateTime::parse_from_rfc3339(&m.installed_at)
                .is_ok_and(|at| at.timestamp_millis() as f64 > since);
            installed || switched_on.contains(m.name.as_str())
        })
        .map(|m| m.sha1.clone())
        .collect()
}

/// The digests of `members` whose own loader id is one of `ids`. Embedded
/// libraries do not count: a crash in one is not its host's.
pub fn with_ids(instance: &ParsedInstance, members: &[String], ids: &[String]) -> Vec<String> {
    let ids: HashSet<String> = ids.iter().map(|id| canon_id(id)).collect();
    members
        .iter()
        .filter(|sha| {
            instance
                .row(sha)
                .is_some_and(|r| own_ids(r).iter().any(|id| ids.contains(id)))
        })
        .cloned()
        .collect()
}

/// The `modLoader` the jar at `path` names, when this loader reads it.
/// `None`: none, or the jar cannot be read — then the search simply lacks that
/// one need, and a launch without it is recognised as a different crash.
pub fn language_of(path: &Path, loader: LoaderKind) -> Option<String> {
    let names: &[&str] = match loader {
        LoaderKind::Forge => &["META-INF/mods.toml"],
        // Its own file first, as the loader reads them.
        LoaderKind::NeoForge => &["META-INF/neoforge.mods.toml", "META-INF/mods.toml"],
        _ => return None,
    };
    let file = std::fs::File::open(path).ok()?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file)).ok()?;
    for name in names {
        let Ok(entry) = zip.by_name(name) else {
            continue;
        };
        let mut bytes = Vec::new();
        entry
            .take(MAX_DESCRIPTOR_BYTES)
            .read_to_end(&mut bytes)
            .ok()?;
        let parsed: toml::Table = toml::from_str(&String::from_utf8_lossy(&bytes)).ok()?;
        return parsed
            .get("modLoader")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_ascii_lowercase());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::local::{DepSide, DependencyKind, ManifestDeps, ProvidedMod};
    use crate::mods::preflight::ParsedMod;
    use crate::mods::version_range::RangeFamily;

    fn dep(id: &str, range: &str, source: DescriptorSource) -> DeclaredDep {
        DeclaredDep {
            dep_id: id.into(),
            range: range.into(),
            kind: DependencyKind::Required,
            side: DepSide::Both,
            family: if source == DescriptorSource::FabricJson {
                RangeFamily::FabricPredicate
            } else {
                RangeFamily::Maven
            },
            source,
        }
    }

    fn mod_row(
        id: &str,
        version: &str,
        source: DescriptorSource,
        deps: Vec<DeclaredDep>,
    ) -> ParsedRow {
        ParsedRow {
            parsed: ParsedMod {
                sha1: format!("sha-{id}"),
                name: id.to_string(),
                manifest: ManifestDeps {
                    provided: vec![ProvidedMod {
                        mod_id: id.into(),
                        version: Some(version.into()),
                        source,
                    }],
                    deps,
                    sources_present: vec![source],
                    platform: Vec::new(),
                },
            },
            jij_provided: Vec::new(),
            enabled: true,
            source: None,
            project_id: None,
            version_id: None,
            version_number: None,
        }
    }

    const F: DescriptorSource = DescriptorSource::FabricJson;
    const T: DescriptorSource = DescriptorSource::ModsToml;

    fn instance(loader: LoaderKind, mc: &str, rows: Vec<ParsedRow>) -> ParsedInstance {
        ParsedInstance {
            rows,
            unreadable: Vec::new(),
            loader,
            era: crate::mods::local::descriptor_era(mc),
            mc: mc.into(),
            loader_version: None,
        }
    }

    fn input(i: &ParsedInstance) -> SearchInput {
        let members: Vec<String> = i.rows.iter().map(|r| r.parsed.sha1.clone()).collect();
        search_input(i, &members, &HashMap::new(), &HashSet::new())
    }

    #[test]
    fn a_requirement_lists_every_mod_that_satisfies_it() {
        let mut host = mod_row("host", "1.0", F, vec![]);
        host.jij_provided.push(ProvidedMod {
            mod_id: "lib".into(),
            version: Some("2.1.0".into()),
            source: F,
        });
        let i = instance(
            LoaderKind::Fabric,
            "1.21.1",
            vec![
                mod_row("user", "1.0", F, vec![dep("lib", ">=2.0.0", F)]),
                mod_row("lib", "2.0.0", F, vec![]),
                host,
            ],
        );
        assert_eq!(input(&i).requires, vec![vec![vec![1, 2]], vec![], vec![]]);
    }

    #[test]
    fn a_provider_of_the_wrong_version_is_no_provider() {
        let i = instance(
            LoaderKind::Fabric,
            "1.21.1",
            vec![
                mod_row("user", "1.0", F, vec![dep("lib", ">=3.0.0", F)]),
                mod_row("lib", "2.0.0", F, vec![]),
            ],
        );
        // Nobody satisfies it: the set the user has already breaks this rule.
        assert!(input(&i).requires[0].is_empty());
    }

    #[test]
    fn what_a_mod_brings_itself_is_no_need() {
        let mut user = mod_row("user", "1.0", F, vec![dep("lib", "*", F)]);
        user.jij_provided.push(ProvidedMod {
            mod_id: "lib".into(),
            version: None,
            source: F,
        });
        let i = instance(
            LoaderKind::Fabric,
            "1.21.1",
            vec![user, mod_row("lib", "2.0.0", F, vec![])],
        );
        assert!(input(&i).requires[0].is_empty());
    }

    #[test]
    fn optional_declarations_and_other_loaders_files_are_no_needs() {
        let mut optional = dep("lib", "*", F);
        optional.kind = DependencyKind::Optional;
        let i = instance(
            LoaderKind::Fabric,
            "1.21.1",
            vec![
                mod_row("user", "1.0", F, vec![optional, dep("lib", "*", T)]),
                mod_row("lib", "2.0.0", F, vec![]),
            ],
        );
        assert!(input(&i).requires[0].is_empty());
    }

    #[test]
    fn a_kotlin_mod_needs_the_language_it_is_written_in() {
        let i = instance(
            LoaderKind::NeoForge,
            "1.20.1",
            vec![
                mod_row("user", "1.0", T, vec![]),
                mod_row("kotlinforforge", "4.0", T, vec![]),
            ],
        );
        let members = vec!["sha-user".to_string(), "sha-kotlinforforge".to_string()];
        let languages = HashMap::from([
            ("sha-user".to_string(), "kotlinforforge".to_string()),
            ("sha-kotlinforforge".to_string(), "javafml".to_string()),
        ]);
        let got = search_input(&i, &members, &languages, &HashSet::new());
        assert_eq!(got.requires, vec![vec![vec![1]], vec![]]);
    }

    #[test]
    fn a_fabric_mod_on_forge_needs_connector_and_what_its_own_file_asks() {
        let i = instance(
            LoaderKind::NeoForge,
            "1.21.1",
            vec![
                mod_row("fabricmod", "1.0", F, vec![dep("fabric-api", "*", F)]),
                mod_row("connector", "2.0", DescriptorSource::NeoForgeToml, vec![]),
                mod_row(
                    "forgified_fabric_api",
                    "1.0",
                    DescriptorSource::NeoForgeToml,
                    vec![],
                ),
            ],
        );
        assert_eq!(input(&i).requires[0], vec![vec![1], vec![2]]);
    }

    #[test]
    fn a_fabric_file_beside_a_forge_one_asks_nothing_on_forge() {
        let mut both = mod_row("both", "1.0", T, vec![dep("fabric-api", "*", F)]);
        both.parsed.manifest.sources_present.push(F);
        let i = instance(
            LoaderKind::Forge,
            "1.20.1",
            vec![both, mod_row("fabric_api", "1.0", T, vec![])],
        );
        assert!(input(&i).requires[0].is_empty());
    }

    #[test]
    fn an_unreadable_jar_needs_nothing_and_is_a_suspect() {
        let mut i = instance(
            LoaderKind::Fabric,
            "1.21.1",
            vec![mod_row("a", "1.0", F, vec![])],
        );
        i.unreadable
            .push(installed("broken", "2027-01-01T00:00:00Z"));
        let members = vec!["sha-a".to_string(), "sha-broken".to_string()];
        let got = search_input(&i, &members, &HashMap::new(), &HashSet::new());
        assert_eq!(got.requires, vec![Vec::<Vec<usize>>::new(), vec![]]);
        assert_eq!(got.suspects, vec![1]);
    }

    #[test]
    fn mixin_for_old_versions_goes_first() {
        let m = DescriptorSource::McmodInfo;
        let rows = vec![
            mod_row("a", "1", m, vec![]),
            mod_row("mixinbooter", "8", m, vec![]),
        ];
        assert_eq!(
            input(&instance(LoaderKind::Forge, "1.12.2", rows.clone())).first,
            vec![1]
        );
        assert!(input(&instance(LoaderKind::Forge, "1.20.1", rows))
            .first
            .is_empty());
    }

    fn installed(id: &str, at: &str) -> InstalledMod {
        InstalledMod {
            filename: format!("{id}.jar"),
            sha1: format!("sha-{id}"),
            source: None,
            project_id: None,
            version_id: None,
            name: id.into(),
            version_number: None,
            installed_at: at.into(),
            enabled: true,
            enrich_attempted: false,
            requires: Vec::new(),
        }
    }

    fn launch(at: &str, outcome: LaunchOutcome) -> JournalEntry {
        JournalEntry {
            at_unix_ms: ms(at),
            event: JournalEvent::Launch {
                outcome,
                exit_code: None,
                duration_seconds: 1.0,
                log_path: None,
            },
        }
    }

    fn ms(at: &str) -> f64 {
        chrono::DateTime::parse_from_rfc3339(at)
            .unwrap()
            .timestamp_millis() as f64
    }

    #[test]
    fn what_changed_since_the_last_good_launch_is_suspect() {
        let mods = [
            installed("old", "2026-12-01T00:00:00Z"),
            installed("new", "2026-12-20T00:00:00Z"),
            installed("switched", "2026-12-01T00:00:00Z"),
        ];
        // Newest first, as the journal reads.
        let journal = [
            launch("2026-12-22T00:00:00Z", LaunchOutcome::Crashed),
            JournalEntry {
                at_unix_ms: ms("2026-12-21T00:00:00Z"),
                event: JournalEvent::Content {
                    action: ContentAction::ModEnabled,
                    subject: "switched".into(),
                    from_version: None,
                    to_version: None,
                    affected: None,
                    report_id: None,
                },
            },
            launch("2026-12-10T00:00:00Z", LaunchOutcome::Ok),
        ];
        assert_eq!(
            changed_since_last_good(&journal, &mods),
            ["sha-new", "sha-switched"]
        );
        // Without a good launch everything would be "new".
        assert!(changed_since_last_good(&journal[..2], &mods).is_empty());
    }

    #[test]
    fn a_named_mod_is_found_by_its_own_id() {
        let mut host = mod_row("host", "1.0", F, vec![]);
        host.jij_provided.push(ProvidedMod {
            mod_id: "lib".into(),
            version: None,
            source: F,
        });
        let i = instance(
            LoaderKind::Fabric,
            "1.21.1",
            vec![host, mod_row("my-mod", "1.0", F, vec![])],
        );
        let members = vec!["sha-host".to_string(), "sha-my-mod".to_string()];
        assert_eq!(
            with_ids(&i, &members, &["my_mod".into(), "lib".into()]),
            ["sha-my-mod"]
        );
    }

    #[test]
    fn the_language_is_read_from_the_file_this_loader_opens() {
        use std::io::Write;
        let td = tempfile::tempdir().unwrap();
        let path = td.path().join("m.jar");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, lang) in [
            ("META-INF/mods.toml", "kotlinforforge"),
            ("META-INF/neoforge.mods.toml", "javafml"),
        ] {
            zip.start_file(name, options).unwrap();
            writeln!(zip, "modLoader = \"{lang}\"\nloaderVersion = \"[1,)\"").unwrap();
        }
        zip.finish().unwrap();
        assert_eq!(
            language_of(&path, LoaderKind::Forge).as_deref(),
            Some("kotlinforforge")
        );
        assert_eq!(
            language_of(&path, LoaderKind::NeoForge).as_deref(),
            Some("javafml")
        );
        assert_eq!(language_of(&path, LoaderKind::Fabric), None);
        assert_eq!(
            language_of(&td.path().join("no.jar"), LoaderKind::Forge),
            None
        );
    }
}
