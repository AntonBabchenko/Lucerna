//! The mods of one side — a profile or an own server — with everything that tells
//! which mod a jar is: the ids its descriptor declares to the loader, the ids it
//! carries inside, its names. Never resemblance: a jar is a mod or it is not.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::mods::local::read_jar_meta;
use crate::mods::platform::{InstalledMod, ModSource};
use crate::mods::preflight::{canon_id, provided_version, LooseJar, ParsedInstance, ParsedRow};
use crate::mods::same_mod;

#[derive(Debug, Clone)]
pub struct KnownJar {
    pub sha1: String,
    pub filename: String,
    /// The registry's name: the project title for a mod from a platform.
    pub name: String,
    /// The display name its descriptor declares, when it was asked for.
    pub title: Option<String>,
    pub enabled: bool,
    pub source: Option<ModSource>,
    pub project_id: Option<String>,
    /// The platform's version label.
    pub version_number: Option<String>,
    pub installed_at: String,
    /// Canonical ids with the version the descriptor declares for each.
    pub ids: BTreeMap<String, Option<String>>,
    /// Canonical ids of the jars inside this one.
    pub carried: BTreeSet<String>,
    /// `false`: the jar would not read, so it has no ids rather than none.
    pub readable: bool,
}

/// Nobody gave this mod a name: the jar's file name stands for it.
pub fn is_file_name(name: &str, filename: &str) -> bool {
    name == filename
        .trim_end_matches(".disabled")
        .trim_end_matches(".jar")
}

impl KnownJar {
    pub fn named_by_file(&self) -> bool {
        is_file_name(&self.name, &self.filename)
    }

    /// The version to show: the jar's own, else the platform's label.
    pub fn version(&self) -> Option<String> {
        self.ids
            .values()
            .flatten()
            .next()
            .cloned()
            .or_else(|| self.version_number.clone())
    }

    /// Is this the mod `id` or `title` names? The title is compared whole.
    pub fn is_named(&self, id: Option<&str>, title: Option<&str>) -> bool {
        let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
        id.is_some_and(|id| self.ids.contains_key(&canon_id(id)))
            || title.is_some_and(|t| {
                same(&self.name, t) || self.title.as_deref().is_some_and(|own| same(own, t))
            })
    }
}

/// Every jar of `parsed`, switched off and unreadable ones included, in registry
/// order within each of the two.
pub fn known_jars(
    parsed: &ParsedInstance,
    installed: &[InstalledMod],
    titles: &HashMap<String, String>,
) -> Vec<KnownJar> {
    let by_sha: HashMap<&str, &InstalledMod> =
        installed.iter().map(|m| (m.sha1.as_str(), m)).collect();
    let jar = |m: &InstalledMod, row: Option<&ParsedRow>| KnownJar {
        sha1: m.sha1.clone(),
        filename: m.filename.clone(),
        name: m.name.clone(),
        title: titles.get(&m.sha1).cloned(),
        enabled: m.enabled,
        source: m.source,
        project_id: m.project_id.clone().filter(|p| !p.is_empty()),
        version_number: m.version_number.clone(),
        installed_at: m.installed_at.clone(),
        ids: row.map(|r| declared(r, parsed)).unwrap_or_default(),
        carried: row
            .map(|r| r.jij_provided.iter().map(|p| canon_id(&p.mod_id)).collect())
            .unwrap_or_default(),
        readable: row.is_some(),
    };
    parsed
        .rows
        .iter()
        .filter_map(|r| by_sha.get(r.parsed.sha1.as_str()).map(|m| jar(m, Some(r))))
        .chain(parsed.unreadable.iter().map(|m| jar(m, None)))
        .collect()
}

fn declared(row: &ParsedRow, parsed: &ParsedInstance) -> BTreeMap<String, Option<String>> {
    let loose = LooseJar {
        manifest: row.parsed.manifest.clone(),
        jij_provided: Vec::new(),
    };
    same_mod::loader_ids(&row.parsed.manifest, parsed.loader, parsed.era)
        .into_iter()
        .map(|id| {
            let version = provided_version(&loose, &id, parsed.loader, parsed.era)
                .filter(|v| !v.is_empty() && !v.contains("${"));
            (id, version)
        })
        .collect()
}

/// The display name each jar's descriptor declares, by SHA-1. Reads every jar, so
/// ask only when a mod was named by its title alone.
pub async fn titles(
    mods_dir: &std::path::Path,
    installed: &[InstalledMod],
) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for m in installed {
        if let Some(title) = title(mods_dir, &m.filename).await {
            out.insert(m.sha1.clone(), title);
        }
    }
    out
}

/// The display name the descriptor of one jar declares.
pub async fn title(mods_dir: &std::path::Path, filename: &str) -> Option<String> {
    let bytes = crate::mods::local::read_jar_for(mods_dir, filename).await?;
    match read_jar_meta(&bytes) {
        Ok(meta) => meta.display_name,
        // The jar then has no title, and a mod named by that title is
        // reported as not found here; the log says which jar.
        Err(e) => {
            crate::diag!("[server mods] no display name from {filename}: {e}");
            None
        }
    }
}
