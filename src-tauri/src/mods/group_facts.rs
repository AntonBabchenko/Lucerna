//! What the sections of the installed list are built from: the user's groups and
//! two facts about each jar — is it the pack's, and does another mod need it.
//! Offline, and independent of a jar being switched on or off: switching a mod
//! never moves it to another section.

use std::collections::HashSet;
use std::path::Path;

use serde::Serialize;

use crate::error::Result;
use crate::mods::groups::{self, Group, JarIdentity};
use crate::mods::installed::{self, PackOrigin};
use crate::mods::manual_downloads::{evidence, state};
use crate::mods::pack_completion::{self, Listed};
use crate::mods::platform::InstalledMod;
use crate::mods::preflight::ParsedInstance;
use crate::mods::same_mod;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct ModGroupView {
    pub id: String,
    pub name: String,
    /// Its installed jars, in the registry's spelling.
    pub shas: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct ModGroupsView {
    pub groups: Vec<ModGroupView>,
    /// The instance came from a modpack.
    pub has_pack: bool,
    /// The jars that are the pack's, an updated one included.
    pub from_pack: Vec<String>,
    /// The jars another installed jar requires.
    pub needed: Vec<String>,
}

/// Every installed jar with what it can be recognised by later. A jar that would
/// not read has no mod ids, and still has its bytes and its project.
pub fn identities(parsed: &ParsedInstance) -> Vec<JarIdentity> {
    let readable = parsed.rows.iter().map(|r| JarIdentity {
        sha1: r.parsed.sha1.clone(),
        source: r.source,
        project_id: r.project_id.clone(),
        mod_ids: same_mod::loader_ids(&r.parsed.manifest, parsed.loader, parsed.era),
    });
    let unreadable = parsed.unreadable.iter().map(|m| JarIdentity {
        sha1: m.sha1.clone(),
        source: m.source,
        project_id: m.project_id.clone(),
        mod_ids: Default::default(),
    });
    readable.chain(unreadable).collect()
}

/// The jars of `installed` that belong to the pack: its exact file, another
/// version of one of its projects, a file supplied for one of its gaps, or a file
/// its own completer fetches (`fetched`).
fn from_pack(
    origin: &PackOrigin,
    installed: &[InstalledMod],
    supplied: &[String],
    fetched: &Listed,
) -> Vec<String> {
    let files = || {
        origin
            .files
            .iter()
            .filter(|f| f.install_path.starts_with("mods/"))
    };
    let shas: HashSet<String> = files()
        .map(|f| f.sha1.to_ascii_lowercase())
        .chain(supplied.iter().map(|s| s.to_ascii_lowercase()))
        .collect();
    let same_project = |m: &InstalledMod| {
        let Some(id) = m.project_id.as_deref().filter(|id| !id.is_empty()) else {
            return false;
        };
        files().any(|f| Some(f.source) == m.source && f.project_id == id)
            // A gap names its project without a platform — the rule of
            // `manual_downloads::state::different_version_rows`.
            || origin
                .missing_mods
                .iter()
                .any(|e| e.project_id.as_deref() == Some(id))
    };
    installed
        .iter()
        .filter(|m| {
            shas.contains(&m.sha1.to_ascii_lowercase())
                || same_project(m)
                || fetched.names(&m.filename)
        })
        .map(|m| m.sha1.clone())
        .collect()
}

/// The view over groups already read (or just written) and jars already parsed.
pub async fn view(
    root: &Path,
    parsed: &ParsedInstance,
    groups: Vec<Group>,
) -> Result<ModGroupsView> {
    let installed = installed::list(root).await?;
    let origin = installed::get_pack_origin(root).await?;
    let from_pack = match &origin {
        None => Vec::new(),
        Some(o) => {
            // Hashing what is on disk answers only for the gaps.
            let supplied = if o.missing_mods.is_empty() {
                Vec::new()
            } else {
                let on_disk = evidence::on_disk_shas(root, o, &installed).await;
                state::supplied_shas(o, &state::statuses(o, &installed, &on_disk), &on_disk)
            };
            let fetched = pack_completion::listed(root, "mods");
            if let Listed::Unreadable(why) = &fetched {
                crate::diag!("[mods] the pack's own download list is unreadable, its files show as added: {why}");
            }
            from_pack(o, &installed, &supplied, &fetched)
        }
    };
    let shas = groups::resolve(&groups, &identities(parsed));
    Ok(ModGroupsView {
        groups: groups
            .into_iter()
            .zip(shas)
            .map(|(g, shas)| ModGroupView {
                id: g.id,
                name: g.name,
                shas,
            })
            .collect(),
        has_pack: origin.is_some(),
        from_pack,
        needed: parsed.needed_by_others(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::installed::PackOriginFile;
    use crate::mods::modpack::schema::EnvSupport;
    use crate::mods::platform::ModSource;

    fn jar(filename: &str, sha1: &str, project: Option<&str>) -> InstalledMod {
        InstalledMod {
            filename: filename.into(),
            sha1: sha1.into(),
            source: project.map(|_| ModSource::Modrinth),
            project_id: project.map(Into::into),
            version_id: None,
            name: filename.into(),
            version_number: None,
            installed_at: "2027-01-01T00:00:00Z".into(),
            enabled: true,
            enrich_attempted: false,
            requires: vec![],
        }
    }

    fn file(sha1: &str, project: &str, install_path: &str) -> PackOriginFile {
        PackOriginFile {
            sha1: sha1.into(),
            name: sha1.into(),
            filename: sha1.into(),
            install_path: install_path.into(),
            url: String::new(),
            size: 1.0,
            project_id: project.into(),
            version_id: String::new(),
            env_client: EnvSupport::Required,
            source: ModSource::Modrinth,
        }
    }

    fn origin(files: Vec<PackOriginFile>) -> PackOrigin {
        PackOrigin {
            project_id: None,
            source: ModSource::Modrinth,
            project_name: "P".into(),
            version: "1".into(),
            files,
            missing_mods: vec![],
            skipped_overrides: vec![],
            resolved_missing: vec![],
            manual_supplied: vec![],
            inert_loader_jars: vec![],
            share: None,
        }
    }

    #[test]
    fn a_pack_mod_is_known_by_its_file_or_its_project() {
        let o = origin(vec![
            file("AA", "A", "mods/a.jar"),
            file("bb", "", "mods/b.jar"),
            file("cc", "C", "resourcepacks/c.zip"),
        ]);
        let installed = [
            jar("a.jar", "aa", None),
            jar("a-2.jar", "a2", Some("A")),
            jar("own.jar", "x", Some("X")),
            // No project on either side is not the same project.
            jar("manual.jar", "y", None),
            jar("empty.jar", "z", Some("")),
            // The pack's resource pack does not make a mod of that project its own.
            jar("c.jar", "c2", Some("C")),
        ];
        assert_eq!(
            from_pack(&o, &installed, &[], &Listed::Absent),
            ["aa", "a2"]
        );
    }

    #[test]
    fn a_project_on_the_other_platform_is_not_the_same_project() {
        let o = origin(vec![file("aa", "42", "mods/a.jar")]);
        let mut other = jar("b.jar", "b", Some("42"));
        other.source = Some(ModSource::Curseforge);
        assert!(from_pack(&o, &[other], &[], &Listed::Absent).is_empty());
    }

    #[test]
    fn what_fills_a_gap_of_the_pack_is_the_packs() {
        let mut o = origin(vec![]);
        o.missing_mods = vec![state::tests::entry(Some("9"), None, None)];
        let installed = [
            jar("other-version.jar", "a", Some("1")),
            jar("supplied.jar", "bb", None),
            jar("own.jar", "c", None),
        ];
        assert_eq!(
            from_pack(&o, &installed, &["BB".into()], &Listed::Absent),
            ["a", "bb"]
        );
    }

    #[test]
    fn what_the_packs_completer_fetched_is_the_packs() {
        let fetched = Listed::Patterns(vec!["balm-*.jar".into()]);
        let installed = [jar("Balm-7.jar", "a", None), jar("own.jar", "b", None)];
        assert_eq!(from_pack(&origin(vec![]), &installed, &[], &fetched), ["a"]);
    }
}
