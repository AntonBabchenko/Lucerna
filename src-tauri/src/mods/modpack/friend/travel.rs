//! How each of the host's mods reaches the friend (spec §3): a Modrinth link, a
//! CurseForge link, or the jar itself inside the file.
//!
//! "The site does not have it" moves on to the next way. A site that could not be
//! asked stops the save: dozens of jars packed in because a site was down would
//! be a wrong answer nobody sees.

use std::collections::HashMap;

use serde::Deserialize;

use crate::error::Error;
use crate::mods::modpack::cf_api::{self, CfResolvedFile};
use crate::mods::platform::{InstalledMod, ModSource};

/// As the other Modrinth batch lookups ask.
const MODRINTH_BATCH: usize = crate::mods::platform::BATCH_CHUNK;

/// One file of a Modrinth version that holds the asked bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct ModrinthFile {
    pub url: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Travel {
    Index {
        url: String,
    },
    Curseforge {
        url: String,
        project_id: String,
        file_id: String,
    },
    Inside,
}

/// Whether this mod goes to the friend at all.
pub(crate) fn travels(m: &InstalledMod) -> bool {
    let host_only = if m.source == Some(ModSource::Modrinth) {
        m.project_id
            .as_deref()
            .is_some_and(|id| super::HOST_ONLY_PROJECTS.contains(&id))
    } else {
        let file = m.filename.to_ascii_lowercase();
        super::HOST_ONLY_FILES.iter().any(|id| file.starts_with(id))
    };
    m.enabled && !host_only
}

/// `modrinth` is keyed by lowercase sha1, `curseforge` by file id.
pub(crate) fn choose(
    m: &InstalledMod,
    modrinth: &HashMap<String, ModrinthFile>,
    curseforge: &HashMap<u64, CfResolvedFile>,
) -> Travel {
    if let Some(file) = modrinth.get(&m.sha1.to_ascii_lowercase()) {
        return Travel::Index {
            url: file.url.clone(),
        };
    }
    let Some((project_id, file_id)) = curseforge_ids(m) else {
        return Travel::Inside;
    };
    match curseforge.get(&file_id) {
        Some(CfResolvedFile {
            download_url: Some(url),
            sha1: Some(sha1),
        }) if sha1.eq_ignore_ascii_case(&m.sha1) => Travel::Curseforge {
            url: url.clone(),
            project_id: project_id.to_string(),
            file_id: file_id.to_string(),
        },
        _ => Travel::Inside,
    }
}

/// The way of every mod in `mods`, in order. One question to each site.
pub async fn resolve(
    mods: &[InstalledMod],
    modrinth_base: &str,
    curseforge_base: &str,
    curseforge_key: Option<&str>,
) -> Result<Vec<Travel>, Error> {
    let hashes: Vec<String> = mods.iter().map(|m| m.sha1.to_ascii_lowercase()).collect();
    let on_modrinth = modrinth_files(modrinth_base, &hashes).await?;
    let ids: Vec<u64> = mods
        .iter()
        .filter(|m| !on_modrinth.contains_key(&m.sha1.to_ascii_lowercase()))
        .filter_map(|m| curseforge_ids(m).map(|(_, id)| id))
        .collect();
    let on_curseforge = match cf_api::resolve_files(curseforge_base, curseforge_key, &ids).await {
        Ok(files) => files,
        // No key, a refused one, or none of these files: CurseForge cannot give
        // these mods to the friend either way, so their jars travel inside.
        Err(e @ (Error::ModsPlatformAuth { .. } | Error::ModsNotFound { .. })) => {
            crate::diag!("[friend] CurseForge links are not available ({e}); jars go inside");
            HashMap::new()
        }
        Err(e) => return Err(e),
    };
    Ok(mods
        .iter()
        .map(|m| choose(m, &on_modrinth, &on_curseforge))
        .collect())
}

fn curseforge_ids(m: &InstalledMod) -> Option<(&str, u64)> {
    if m.source != Some(ModSource::Curseforge) {
        return None;
    }
    let project = m.project_id.as_deref().filter(|p| !p.is_empty())?;
    Some((project, m.version_id.as_deref()?.parse().ok()?))
}

/// For each hash Modrinth knows, its file with exactly these bytes. Not the
/// version's main file: a version can carry several, and the friend needs the
/// one the host plays with.
async fn modrinth_files(
    base: &str,
    hashes: &[String],
) -> Result<HashMap<String, ModrinthFile>, Error> {
    #[derive(Deserialize)]
    struct Version {
        files: Vec<File>,
    }
    #[derive(Deserialize)]
    struct File {
        url: String,
        hashes: Hashes,
    }
    #[derive(Deserialize)]
    struct Hashes {
        sha1: String,
    }

    let url = format!("{base}/v2/version_files");
    let mut out = HashMap::new();
    for chunk in hashes.chunks(MODRINTH_BATCH) {
        let body = serde_json::json!({ "hashes": chunk, "algorithm": "sha1" }).to_string();
        let resp = crate::network::request::post(
            &url,
            &[
                ("user-agent", "AntonBabchenko/Lucerna"),
                ("content-type", "application/json"),
            ],
            body.as_bytes(),
            "modpacks",
        )
        .await
        .map_err(|e| Error::mods_network(url.clone(), e))?;
        if !(200..300).contains(&resp.status) {
            return Err(Error::mods_http_status(url, resp.status));
        }
        let found: HashMap<String, Version> =
            serde_json::from_slice(&resp.body).map_err(|e| Error::ModsDecode {
                platform: "modrinth".into(),
                details: e.to_string(),
            })?;
        for (sha, version) in found {
            let sha = sha.to_ascii_lowercase();
            if let Some(f) = version
                .files
                .into_iter()
                .find(|f| f.hashes.sha1.eq_ignore_ascii_case(&sha))
            {
                out.insert(sha, ModrinthFile { url: f.url });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn sha(c: char) -> String {
        c.to_string().repeat(40)
    }

    fn jar(c: char, source: Option<ModSource>, ids: Option<(&str, &str)>) -> InstalledMod {
        InstalledMod {
            filename: format!("{c}.jar"),
            sha1: sha(c),
            source,
            project_id: ids.map(|i| i.0.into()),
            version_id: ids.map(|i| i.1.into()),
            name: format!("Mod {c}"),
            version_number: None,
            installed_at: "2027-01-01T00:00:00Z".into(),
            enabled: true,
            enrich_attempted: false,
            requires: vec![],
        }
    }

    fn cf(url: Option<&str>, sha1: Option<String>) -> HashMap<u64, CfResolvedFile> {
        HashMap::from([(
            5_101_066,
            CfResolvedFile {
                download_url: url.map(String::from),
                sha1,
            },
        )])
    }

    const LINK: &str = "https://edge.forgecdn.net/files/5101/66/a.jar";

    #[test]
    fn disabled_and_host_only_mods_stay_home() {
        assert!(travels(&jar('a', None, None)));
        assert!(!travels(&InstalledMod {
            enabled: false,
            ..jar('a', None, None)
        }));
        assert!(!travels(&jar(
            'a',
            Some(ModSource::Modrinth),
            Some(("RTWpcTBp", "v"))
        )));
        assert!(travels(&jar(
            'a',
            Some(ModSource::Modrinth),
            Some(("qANg5Jrr", "v"))
        )));
        // The same mod from another site, or added by hand.
        for source in [Some(ModSource::Curseforge), None] {
            let named = |filename: &str| InstalledMod {
                filename: filename.into(),
                ..jar('a', source, None)
            };
            assert!(!travels(&named("MCWiFiPnP-1.7.3-1.20.1-forge.jar")));
            assert!(travels(&named("e4mc-forge-5.0.jar")));
        }
    }

    #[test]
    fn modrinth_first_whatever_site_the_host_used() {
        let known = HashMap::from([(sha('a'), ModrinthFile { url: "u".into() })]);
        for m in [
            jar('a', None, None),
            jar('a', Some(ModSource::Curseforge), Some(("1", "5101066"))),
        ] {
            assert_eq!(
                choose(&m, &known, &cf(Some(LINK), Some(sha('a')))),
                Travel::Index { url: "u".into() }
            );
        }
    }

    #[test]
    fn a_modrinth_mod_with_other_bytes_goes_inside() {
        let m = jar('a', Some(ModSource::Modrinth), Some(("p", "v")));
        assert_eq!(choose(&m, &HashMap::new(), &HashMap::new()), Travel::Inside);
    }

    #[test]
    fn curseforge_needs_a_link_to_the_same_bytes() {
        let m = jar('a', Some(ModSource::Curseforge), Some(("1", "5101066")));
        let none = HashMap::new();
        assert_eq!(
            choose(&m, &none, &cf(Some(LINK), Some(sha('A')))),
            Travel::Curseforge {
                url: LINK.into(),
                project_id: "1".into(),
                file_id: "5101066".into(),
            }
        );
        for answer in [
            cf(None, Some(sha('a'))),
            cf(Some(LINK), Some(sha('b'))),
            cf(Some(LINK), None),
            HashMap::new(),
        ] {
            assert_eq!(choose(&m, &none, &answer), Travel::Inside);
        }
    }

    fn local_hosts() -> crate::test_seam::SeamScope {
        crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")])
    }

    async fn sites(modrinth: ResponseTemplate, curseforge: ResponseTemplate) -> MockServer {
        let s = crate::mods::modpack::friend::test_site().await;
        Mock::given(method("POST"))
            .and(path("/v2/version_files"))
            .respond_with(modrinth)
            .mount(&s)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/mods/files"))
            .respond_with(curseforge)
            .mount(&s)
            .await;
        s
    }

    fn ok(v: serde_json::Value) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(v)
    }

    #[tokio::test]
    async fn the_file_with_these_bytes_is_linked_not_the_main_one() {
        let _seam = local_hosts();
        let s = sites(
            ok(serde_json::json!({ sha('a'): { "files": [
                { "url": "main", "primary": true, "hashes": { "sha1": sha('f') } },
                { "url": "this", "primary": false, "hashes": { "sha1": sha('a') } } ] } })),
            ResponseTemplate::new(500),
        )
        .await;
        let got = resolve(&[jar('a', None, None)], &s.uri(), &s.uri(), Some("k"))
            .await
            .unwrap();
        assert_eq!(got, vec![Travel::Index { url: "this".into() }]);
    }

    #[tokio::test]
    async fn a_site_that_cannot_be_asked_stops_the_save() {
        let _seam = local_hosts();
        let m = [jar(
            'a',
            Some(ModSource::Curseforge),
            Some(("1", "5101066")),
        )];
        let s = sites(
            ResponseTemplate::new(503),
            ok(serde_json::json!({ "data": [] })),
        )
        .await;
        assert!(resolve(&m, &s.uri(), &s.uri(), Some("k")).await.is_err());
        let s = sites(ok(serde_json::json!({})), ResponseTemplate::new(503)).await;
        assert!(resolve(&m, &s.uri(), &s.uri(), Some("k")).await.is_err());
    }

    #[tokio::test]
    async fn no_key_or_a_refused_key_packs_the_jar() {
        let _seam = local_hosts();
        let m = [jar(
            'a',
            Some(ModSource::Curseforge),
            Some(("1", "5101066")),
        )];
        let s = sites(
            ok(serde_json::json!({})),
            ResponseTemplate::new(403).set_body_json(serde_json::json!({ "error": "forbidden" })),
        )
        .await;
        for key in [None, Some("k")] {
            assert_eq!(
                resolve(&m, &s.uri(), &s.uri(), key).await.unwrap(),
                vec![Travel::Inside]
            );
        }
    }
}
