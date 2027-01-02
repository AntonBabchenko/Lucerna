//! Finds a mod a server named (a mod id, a display name, or both) on Modrinth
//! and CurseForge. A mod id is not a platform slug, so the answer is tiered:
//!   Exact: the slug is the id, or the title is the name, with a version that fits.
//!   Fuzzy: related projects, the user picks.
//!   Unresolved: both platforms answered and have nothing usable.
//!   Unreachable: nothing found, and at least one platform could not be asked.

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::Error;
use crate::mods::platform::{
    drop_filename_loader_mismatches, ContentKind, LoaderKind, ModPlatform, ModSearchQuery, ModSort,
    ModSource, ModSummary, ModVersion, VersionRef,
};
use crate::mods::word_segment;

/// The mod to find. `id` or `title` is set, or `project` is.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
pub struct WantedMod {
    pub id: Option<String>,
    pub title: Option<String>,
    /// The version the server has, when it is known.
    pub version: Option<String>,
    /// Where an installed copy came from: then only its versions are asked for.
    pub project: Option<WantedProject>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct WantedProject {
    pub source: ModSource,
    pub project_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ResolvedCandidate {
    pub target: VersionRef,
    pub display: ModSummary,
    /// Human label, e.g. the version_number "0.5.3".
    pub version_label: String,
    /// The version is the one the server has. `false` also when it is not known:
    /// then the newest one that fits is offered, and the UI says which.
    pub is_server_version: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "tier", rename_all = "snake_case")]
pub enum ResolveTier {
    Exact { candidate: Box<ResolvedCandidate> },
    Fuzzy { candidates: Vec<ResolvedCandidate> },
    Unresolved,
    Unreachable,
}

/// The names a wanted mod goes by, normalized: a hyphenated slug equals a slammed
/// mod id (`farmers-delight`, `farmersdelight`).
fn names_of(w: &WantedMod) -> Vec<String> {
    [&w.id, &w.title]
        .into_iter()
        .flatten()
        .map(|s| normalize_id(s))
        .filter(|s| !s.is_empty())
        .collect()
}

/// The hit is the wanted mod: its slug is the id or the title, or its name is the
/// title. `project_id` is never compared: mod ids are not platform ids.
fn is_exact_match(w: &WantedMod, hit: &ModSummary) -> bool {
    let slug = hit.slug.as_deref().map(normalize_id);
    names_of(w).iter().any(|n| slug.as_ref() == Some(n))
        || w.title
            .as_deref()
            .map(normalize_id)
            .is_some_and(|t| !t.is_empty() && t == normalize_id(&hit.name))
}

/// The hit plausibly is the wanted mod: one name contains the other. Keeps search
/// noise out of the guesses: `evil-seagull` is never offered for
/// `sophisticatedbackpacks`.
fn is_related(w: &WantedMod, hit: &ModSummary) -> bool {
    let names = names_of(w);
    let relates = |s: &str| {
        let n = normalize_id(s);
        !n.is_empty() && names.iter().any(|t| n.contains(t) || t.contains(&n))
    };
    hit.slug.as_deref().is_some_and(relates) || relates(&hit.name)
}

/// `version_number` names `wanted`: equal to it, or carries it between
/// separators, as Modrinth's `neoforge-1.21.1-10.1.22` carries `10.1.22`. Never
/// inside a longer number (`10.1.22` is not in `10.1.221` nor in `3.10.1.22`),
/// and never for a build before the release (`10.1.22-beta`).
fn names_version(version_number: &str, wanted: &str) -> bool {
    let part_of_number = |c: char| c.is_ascii_digit() || c == '.';
    !wanted.is_empty()
        && version_number.match_indices(wanted).any(|(at, _)| {
            let before = version_number[..at].chars().next_back();
            let rest = &version_number[at + wanted.len()..];
            let after = rest.chars().next();
            let tail = rest
                .trim_start_matches(['-', '+', '_', '.'])
                .to_ascii_lowercase();
            !before.is_some_and(part_of_number)
                && !after.is_some_and(|c| part_of_number(c) || c.is_ascii_alphabetic())
                && !["alpha", "beta", "pre", "rc", "snapshot"]
                    .iter()
                    .any(|t| tail.starts_with(t))
        })
}

/// The server's version when the project has it, else the newest. `versions` are
/// the ones that fit the instance, newest first. The flag says which it is.
fn pick_version<'a>(
    versions: &'a [ModVersion],
    wanted: Option<&str>,
) -> Option<(&'a ModVersion, bool)> {
    wanted
        .and_then(|w| {
            versions.iter().find(|v| v.version_number == w).or_else(|| {
                versions
                    .iter()
                    .find(|v| names_version(&v.version_number, w))
            })
        })
        .map(|v| (v, true))
        .or_else(|| versions.first().map(|v| (v, false)))
}

fn make_candidate(
    hit: &ModSummary,
    (version, is_server): (&ModVersion, bool),
) -> ResolvedCandidate {
    ResolvedCandidate {
        target: VersionRef {
            source: version.source,
            project_id: version.project_id.clone(),
            version_id: version.version_id.clone(),
        },
        display: hit.clone(),
        version_label: version.version_number.clone(),
        is_server_version: is_server,
    }
}

const MAX_FUZZY: usize = 5;

/// Normalize a mod identifier for loose matching: ascii-alphanumerics only,
/// lowercased. "Farmer's Delight" → "farmersdelight".
fn normalize_id(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Could a platform not be asked? A missing CurseForge key is a platform that is
/// not there, not a failed request.
fn failed(e: &Error) -> bool {
    !matches!(
        e,
        Error::ModsPlatformAuth {
            kind: crate::error::ModsAuthKind::Missing
        }
    )
}

/// Versions that fit the instance, newest first.
async fn fitting_versions(
    plat: &dyn ModPlatform,
    project_id: &str,
    mc_version: &str,
    loader: LoaderKind,
) -> Result<Vec<ModVersion>, Error> {
    plat.versions(project_id, Some(mc_version), Some(loader))
        .await
        .map(|v| drop_filename_loader_mismatches(v, Some(loader)))
}

/// Find one mod. A known project answers alone; else Modrinth is searched first
/// and CurseForge when Modrinth has nothing. Only versions that fit the instance
/// are ever offered.
pub async fn resolve(
    w: &WantedMod,
    mc_version: &str,
    loader: LoaderKind,
    modrinth: &dyn ModPlatform,
    curseforge: &dyn ModPlatform,
) -> ResolveTier {
    if let Some(p) = &w.project {
        let plat = match p.source {
            ModSource::Curseforge => curseforge,
            _ => modrinth,
        };
        return match in_project(w, p, mc_version, loader, plat).await {
            Ok(Some(c)) => ResolveTier::Exact {
                candidate: Box::new(c),
            },
            Ok(None) => ResolveTier::Unresolved,
            Err(e) => {
                crate::diag!("[server mods] {} was not asked: {e}", p.project_id);
                ResolveTier::Unreachable
            }
        };
    }
    let mut unreachable = false;
    for (plat, source) in [
        (modrinth, ModSource::Modrinth),
        (curseforge, ModSource::Curseforge),
    ] {
        match by_search(w, mc_version, loader, plat, source).await {
            ResolveTier::Unresolved => {}
            ResolveTier::Unreachable => unreachable = true,
            found => return found,
        }
    }
    if unreachable {
        ResolveTier::Unreachable
    } else {
        ResolveTier::Unresolved
    }
}

async fn in_project(
    w: &WantedMod,
    p: &WantedProject,
    mc_version: &str,
    loader: LoaderKind,
    plat: &dyn ModPlatform,
) -> Result<Option<ResolvedCandidate>, Error> {
    let versions = fitting_versions(plat, &p.project_id, mc_version, loader).await?;
    let Some(picked) = pick_version(&versions, w.version.as_deref()) else {
        return Ok(None);
    };
    let summary = plat.project(&p.project_id).await?.summary;
    Ok(Some(make_candidate(&summary, picked)))
}

async fn by_search(
    w: &WantedMod,
    mc_version: &str,
    loader: LoaderKind,
    plat: &dyn ModPlatform,
    source: ModSource,
) -> ResolveTier {
    // The platforms split a slug into words, so a slammed id (`farmersdelight`)
    // never finds `farmers-delight`: its words are searched for too.
    let mut queries: Vec<String> = Vec::new();
    let spaced = w.id.as_deref().and_then(word_segment::segment);
    for q in [w.title.clone(), w.id.clone(), spaced]
        .into_iter()
        .flatten()
    {
        if !queries.contains(&q) {
            queries.push(q);
        }
    }
    let mut unreachable = false;
    let mut hits: Vec<ModSummary> = Vec::new();
    for q in queries {
        match search_hits(&q, mc_version, loader, plat, source).await {
            Ok(found) => {
                for hit in found {
                    if !hits.iter().any(|h| h.project_id == hit.project_id) {
                        hits.push(hit);
                    }
                }
            }
            Err(e) if failed(&e) => {
                crate::diag!("[server mods] search for {q} on {source:?} failed: {e}");
                unreachable = true;
            }
            Err(_no_key) => return ResolveTier::Unresolved,
        }
        if hits.iter().any(|h| is_exact_match(w, h)) {
            break;
        }
    }

    let exact = hits.iter().find(|h| is_exact_match(w, h));
    let guesses = hits
        .iter()
        .filter(|h| Some(&h.project_id) != exact.map(|e| &e.project_id) && is_related(w, h))
        .take(MAX_FUZZY);
    let mut candidates = Vec::new();
    for hit in exact.into_iter().chain(guesses) {
        match fitting_versions(plat, &hit.project_id, mc_version, loader).await {
            Ok(versions) => {
                if let Some(picked) = pick_version(&versions, w.version.as_deref()) {
                    let candidate = make_candidate(hit, picked);
                    if exact.is_some_and(|e| e.project_id == hit.project_id) {
                        return ResolveTier::Exact {
                            candidate: Box::new(candidate),
                        };
                    }
                    candidates.push(candidate);
                }
            }
            Err(e) => {
                crate::diag!("[server mods] versions of {} failed: {e}", hit.project_id);
                // The mod itself was found and only its versions did not come:
                // offering lookalikes instead would be a wrong answer.
                if exact.is_some_and(|e| e.project_id == hit.project_id) {
                    return ResolveTier::Unreachable;
                }
                unreachable = true;
            }
        }
    }
    if !candidates.is_empty() {
        ResolveTier::Fuzzy { candidates }
    } else if unreachable {
        ResolveTier::Unreachable
    } else {
        ResolveTier::Unresolved
    }
}

/// One search, faceted by the instance's Minecraft version and loader.
async fn search_hits(
    query: &str,
    mc_version: &str,
    loader: LoaderKind,
    plat: &dyn ModPlatform,
    source: ModSource,
) -> Result<Vec<ModSummary>, Error> {
    let q = ModSearchQuery {
        server_only: false,
        source,
        kind: ContentKind::Mod,
        query: query.to_string(),
        mc_version: Some(mc_version.to_string()),
        loader: Some(loader),
        sort: ModSort::Relevance,
        page_size: MAX_FUZZY as u32,
        offset: 0,
        plugin_core: None,
    };
    plat.search(&q).await.map(|page| page.hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::platform::{LoaderKind, ModFile, ModSource};

    fn hit(slug: Option<&str>, pid: &str) -> ModSummary {
        ModSummary {
            source: ModSource::Modrinth,
            project_id: pid.into(),
            slug: slug.map(Into::into),
            name: "X".into(),
            summary: "".into(),
            icon_url: None,
            downloads: 1.0,
            author: "a".into(),
            updated_at: None,
            loaders: None,
            library: None,
        }
    }

    fn ver(num: &str) -> ModVersion {
        ModVersion {
            source: ModSource::Modrinth,
            project_id: "pid".into(),
            version_id: format!("v-{num}"),
            name: num.into(),
            version_number: num.into(),
            mc_versions: vec!["1.20.1".into()],
            loaders: vec![LoaderKind::Forge],
            primary_file: ModFile {
                filename: format!("x-{num}.jar"),
                url: "https://example/x.jar".into(),
                sha1: Some("aa".into()),
                size: 1.0,
                distribution_allowed: true,
                sha256: None,
            },
            deps: vec![],
            published_at: None,
        }
    }

    fn wanted(id: &str) -> WantedMod {
        WantedMod {
            id: Some(id.into()),
            ..Default::default()
        }
    }

    #[test]
    fn an_exact_match_ignores_case_and_punctuation_only() {
        assert!(is_exact_match(&wanted("JEI"), &hit(Some("jei"), "p")));
        assert!(is_exact_match(
            &wanted("farmersdelight"),
            &hit(Some("farmers-delight"), "p")
        ));
        assert!(!is_exact_match(
            &wanted("jei"),
            &hit(Some("just-enough-items"), "p")
        ));
        assert!(!is_exact_match(&wanted("jei"), &hit(None, "p")));
    }

    #[test]
    fn a_printed_title_matches_the_slug_or_the_name() {
        let w = WantedMod {
            title: Some("Traveler's Backpack".into()),
            ..Default::default()
        };
        assert!(is_exact_match(&w, &hit(Some("travelersbackpack"), "p")));
        let mut named = hit(Some("tb"), "p");
        named.name = "Traveler’s Backpack".into();
        assert!(is_exact_match(&w, &named));
    }

    #[test]
    fn unrelated_hits_are_not_guesses() {
        assert!(!is_related(
            &wanted("sophisticatedbackpacks"),
            &hit(Some("evil-seagull"), "p")
        ));
        assert!(is_related(
            &wanted("farmersdelight"),
            &hit(Some("farmersdelight-notreepunching-pot"), "p")
        ));
    }

    #[test]
    fn the_servers_version_is_found_inside_a_longer_label_but_not_inside_a_number() {
        assert!(names_version("neoforge-1.21.1-10.1.22", "10.1.22"));
        assert!(names_version("10.1.22+1.21.1", "10.1.22"));
        assert!(!names_version("10.1.221", "10.1.22"));
        assert!(!names_version("3.10.1.22", "10.1.22"));
        assert!(!names_version("10.1.22b", "10.1.22"));
        assert!(!names_version("10.1.22-beta.2", "10.1.22"));
        assert!(!names_version("1.0", ""));
    }

    #[test]
    fn pick_version_says_whether_it_is_the_servers() {
        let vs = vec![ver("0.5.3"), ver("fabric-0.4.0"), ver("0.4.0")];
        let pick = |w| pick_version(&vs, w).map(|(v, s)| (v.version_number.as_str(), s));
        assert_eq!(pick(Some("0.4.0")), Some(("0.4.0", true)));
        assert_eq!(pick(Some("9.9.9")), Some(("0.5.3", false)));
        assert_eq!(pick(None), Some(("0.5.3", false)));
        assert!(pick_version(&[], None).is_none());
    }

    // ── async wiremock tests ──────────────────────────────────────────────────

    #[tokio::test]
    async fn missing_mod_with_exact_slug_resolves_to_exact_tier() {
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);

        use crate::mods::modrinth::ModrinthClient;
        use wiremock::matchers::{method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let s = MockServer::start().await;

        // Mock search: returns one hit with slug "jei"
        Mock::given(method("GET"))
            .and(path("/v2/search"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"{
                    "hits": [{
                        "project_id": "u6dRKJwZ",
                        "slug": "jei",
                        "title": "JEI",
                        "description": "Just Enough Items",
                        "icon_url": null,
                        "downloads": 5000000,
                        "author": "mezz",
                        "date_modified": "2026-05-01T00:00:00Z"
                    }],
                    "total_hits": 1,
                    "offset": 0,
                    "limit": 5
                }"#,
            ))
            .mount(&s)
            .await;

        // Mock versions: returns one compatible 1.20.1/forge build
        Mock::given(method("GET"))
            .and(path("/v2/project/u6dRKJwZ/version"))
            .and(query_param("loaders", r#"["forge"]"#))
            .and(query_param("game_versions", r#"["1.20.1"]"#))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"[{
                    "id": "jei-forge-v1",
                    "project_id": "u6dRKJwZ",
                    "name": "JEI 15.3.0",
                    "version_number": "15.3.0",
                    "game_versions": ["1.20.1"],
                    "loaders": ["forge"],
                    "date_published": "2026-05-01T00:00:00Z",
                    "files": [{
                        "url": "https://cdn.modrinth.com/jei-forge-15.3.0.jar",
                        "filename": "jei-forge-1.20.1-15.3.0.jar",
                        "hashes": {"sha1": "deadbeef"},
                        "size": 2048,
                        "primary": true
                    }],
                    "dependencies": []
                }]"#,
            ))
            .mount(&s)
            .await;

        let mr = ModrinthClient::with_base(s.uri());
        let w = wanted("jei");

        let out = resolve(&w, "1.20.1", LoaderKind::Forge, &mr, &mr).await;
        match &out {
            ResolveTier::Exact { candidate } => {
                assert_eq!(candidate.target.project_id, "u6dRKJwZ");
                assert_eq!(candidate.target.version_id, "jei-forge-v1");
                assert_eq!(candidate.version_label, "15.3.0");
            }
            other => panic!("expected Exact, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_dependency_named_after_another_loader_still_resolves() {
        // RC1's blast radius, proven rather than asserted: the filename filter
        // sits inside `versions()`, so Forgified Fabric API could not be
        // resolved as a dependency on ANY NeoForge instance.
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);

        use crate::mods::modrinth::ModrinthClient;
        use wiremock::matchers::{method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let s = MockServer::start().await;

        Mock::given(method("GET"))
            .and(path("/v2/search"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"{
                    "hits": [{
                        "project_id": "Aqlf1Shp",
                        "slug": "forgified-fabric-api",
                        "title": "Forgified Fabric API",
                        "description": "Fabric API implemented on top of NeoForge",
                        "icon_url": null,
                        "downloads": 5000000,
                        "author": "Sinytra",
                        "date_modified": "2026-05-01T00:00:00Z"
                    }],
                    "total_hits": 1,
                    "offset": 0,
                    "limit": 5
                }"#,
            ))
            .mount(&s)
            .await;

        Mock::given(method("GET"))
            .and(path("/v2/project/Aqlf1Shp/version"))
            .and(query_param("loaders", r#"["neoforge"]"#))
            .and(query_param("game_versions", r#"["1.21.1"]"#))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"[{
                    "id": "7nHK7hMg",
                    "project_id": "Aqlf1Shp",
                    "name": "Forgified Fabric API 0.116.7+2.2.4+1.21.1",
                    "version_number": "0.116.7+2.2.4+1.21.1",
                    "game_versions": ["1.21.1"],
                    "loaders": ["neoforge"],
                    "date_published": "2026-05-01T00:00:00Z",
                    "files": [{
                        "url": "https://cdn.modrinth.com/forgified-fabric-api-0.116.7+2.2.4+1.21.1.jar",
                        "filename": "forgified-fabric-api-0.116.7+2.2.4+1.21.1.jar",
                        "hashes": {"sha1": "459b5f4c7297b2f7649d43137f3e5a069b69b707"},
                        "size": 2048,
                        "primary": true
                    }],
                    "dependencies": []
                }]"#,
            ))
            .mount(&s)
            .await;

        let mr = ModrinthClient::with_base(s.uri());
        let w = wanted("forgified-fabric-api");

        let out = resolve(&w, "1.21.1", LoaderKind::NeoForge, &mr, &mr).await;
        match &out {
            ResolveTier::Exact { candidate } => {
                assert_eq!(candidate.target.version_id, "7nHK7hMg");
            }
            other => panic!("expected Exact, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn unknown_mod_resolves_to_unresolved() {
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);

        use crate::mods::modrinth::ModrinthClient;
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let s = MockServer::start().await;

        // Both modrinth and curseforge handles point to the same mock server
        // which returns empty hits for any search.
        Mock::given(method("GET"))
            .and(path("/v2/search"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"{
                    "hits": [],
                    "total_hits": 0,
                    "offset": 0,
                    "limit": 5
                }"#,
            ))
            .mount(&s)
            .await;

        let mr = ModrinthClient::with_base(s.uri());
        let w = wanted("ghostmod");

        let out = resolve(&w, "1.20.1", LoaderKind::Forge, &mr, &mr).await;
        assert!(
            matches!(out, ResolveTier::Unresolved),
            "expected Unresolved, got {:?}",
            out
        );
    }

    #[tokio::test]
    async fn slammed_query_misses_but_segmented_query_resolves_exact() {
        // Real scenario: the slammed mod-id `farmersdelight` only turns up an
        // unrelated compat patch on Modrinth (the hyphenated real slug is
        // tokenized away), while the word-segmented query `farmers delight`
        // surfaces the real `farmers-delight`. Segmentation must promote the
        // real project to Exact rather than settling for the compat patch.
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);

        use crate::mods::modrinth::ModrinthClient;
        use wiremock::matchers::{method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let s = MockServer::start().await;

        // Slammed query → only a compat patch (related, but not the real slug).
        Mock::given(method("GET"))
            .and(path("/v2/search"))
            .and(query_param("query", "farmersdelight"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"{
                    "hits": [{
                        "project_id": "fd-compat",
                        "slug": "farmersdelight-compat-patch",
                        "title": "FD Compat Patch",
                        "description": "patch",
                        "icon_url": null,
                        "downloads": 100,
                        "author": "someone",
                        "date_modified": "2026-05-01T00:00:00Z"
                    }],
                    "total_hits": 1,
                    "offset": 0,
                    "limit": 5
                }"#,
            ))
            .mount(&s)
            .await;

        // Segmented query → the real mod, slug "farmers-delight".
        Mock::given(method("GET"))
            .and(path("/v2/search"))
            .and(query_param("query", "farmers delight"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"{
                    "hits": [{
                        "project_id": "fd-real",
                        "slug": "farmers-delight",
                        "title": "Farmer's Delight",
                        "description": "cooking and farming",
                        "icon_url": null,
                        "downloads": 9000000,
                        "author": "vectorwing",
                        "date_modified": "2026-05-01T00:00:00Z"
                    }],
                    "total_hits": 1,
                    "offset": 0,
                    "limit": 5
                }"#,
            ))
            .mount(&s)
            .await;

        // Versions for the real project: one compatible 1.20.1/forge build. The
        // compat patch's versions endpoint is intentionally unmocked — proving
        // we never fall back to it once the segmented query yields Exact.
        Mock::given(method("GET"))
            .and(path("/v2/project/fd-real/version"))
            .and(query_param("loaders", r#"["forge"]"#))
            .and(query_param("game_versions", r#"["1.20.1"]"#))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"[{
                    "id": "fd-forge-v1",
                    "project_id": "fd-real",
                    "name": "Farmer's Delight 1.2.4",
                    "version_number": "1.2.4",
                    "game_versions": ["1.20.1"],
                    "loaders": ["forge"],
                    "date_published": "2026-05-01T00:00:00Z",
                    "files": [{
                        "url": "https://cdn.modrinth.com/fd-forge-1.2.4.jar",
                        "filename": "FarmersDelight-1.20.1-1.2.4.jar",
                        "hashes": {"sha1": "deadbeef"},
                        "size": 2048,
                        "primary": true
                    }],
                    "dependencies": []
                }]"#,
            ))
            .mount(&s)
            .await;

        let mr = ModrinthClient::with_base(s.uri());
        let w = wanted("farmersdelight");

        let out = resolve(&w, "1.20.1", LoaderKind::Forge, &mr, &mr).await;
        match &out {
            ResolveTier::Exact { candidate } => {
                assert_eq!(candidate.target.project_id, "fd-real");
                assert_eq!(candidate.target.version_id, "fd-forge-v1");
                assert_eq!(candidate.version_label, "1.2.4");
            }
            other => panic!("expected Exact via segmentation, got {other:?}"),
        }
    }

    /// A platform that does not answer is not a platform without the mod.
    #[tokio::test]
    async fn a_failed_search_is_unreachable_not_unresolved() {
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        use crate::mods::modrinth::ModrinthClient;
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let down = MockServer::start().await;
        Mock::given(wiremock::matchers::any())
            .respond_with(ResponseTemplate::new(404))
            .mount(&down)
            .await;
        let empty = MockServer::start().await;
        Mock::given(wiremock::matchers::any())
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string(r#"{"hits":[],"total_hits":0,"offset":0,"limit":5}"#),
            )
            .mount(&empty)
            .await;
        let down = ModrinthClient::with_base(down.uri());
        let empty = ModrinthClient::with_base(empty.uri());
        let w = wanted("ghostmod");
        let at = |a, b| resolve(&w, "1.20.1", LoaderKind::Forge, a, b);
        assert!(matches!(at(&down, &empty).await, ResolveTier::Unreachable));
        assert!(matches!(at(&empty, &down).await, ResolveTier::Unreachable));
        assert!(matches!(at(&empty, &empty).await, ResolveTier::Unresolved));
    }
}
