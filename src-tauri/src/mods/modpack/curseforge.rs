//! Parser for CurseForge modpacks (zip with `manifest.json`).
//! Manifest format: https://docs.curseforge.com/?http#tocS_File

use std::io::{Cursor, Read};

use serde::Deserialize;

use crate::error::Error;
use crate::mods::curseforge::keyring;
use crate::mods::modpack::schema::*;
use crate::mods::platform::{LoaderKind, ModSource};

/// Upper bound on the `manifest.json` read. This runs during `modpack_inspect`
/// BEFORE the user confirms, so an unbounded read of an attacker-declared entry
/// would let a zip bomb allocate arbitrarily. A real CF manifest is a few KB
/// even for a large pack; 16 MiB is a generous ceiling.
const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Deserialize)]
struct CfManifest {
    minecraft: CfMinecraft,
    #[serde(rename = "manifestType")]
    manifest_type: String,
    #[serde(rename = "manifestVersion")]
    manifest_version: u32,
    name: String,
    version: String,
    files: Vec<CfManifestFile>,
}

#[derive(Debug, Deserialize)]
struct CfMinecraft {
    version: String,
    #[serde(rename = "modLoaders")]
    mod_loaders: Vec<CfModLoader>,
}

#[derive(Debug, Deserialize)]
struct CfModLoader {
    id: String,
    primary: bool,
}

#[derive(Debug, Deserialize)]
struct CfManifestFile {
    #[serde(rename = "fileID")]
    file_id: u64,
    required: bool,
}

#[derive(Debug, Deserialize)]
struct CfBulkResp {
    data: Vec<CfFile>,
}

#[derive(Debug, Deserialize)]
struct CfFile {
    id: u64,
    #[serde(rename = "modId")]
    mod_id: u64,
    #[serde(rename = "fileName")]
    file_name: String,
    #[serde(rename = "downloadUrl")]
    download_url: Option<String>,
    #[serde(rename = "fileLength")]
    file_length: u64,
    #[serde(rename = "displayName")]
    display_name: String,
    hashes: Vec<CfHash>,
}

#[derive(Debug, Deserialize)]
struct CfHash {
    value: String,
    algo: u32, // 1=SHA-1, 2=MD5 per CF docs
}

/// What a blocked or checksum-less CurseForge file's source published.
fn blocked_meta(
    detail: &CfFile,
    required: bool,
    info: Option<&ModInfo>,
) -> crate::mods::modpack::schema::ManualFileMeta {
    crate::mods::modpack::schema::ManualFileMeta {
        file_id: Some(detail.id.to_string()),
        md5: detail
            .hashes
            .iter()
            .find(|h| h.algo == 2)
            .map(|h| h.value.to_ascii_lowercase()),
        install_path: info
            .and_then(|i| i.class_id)
            .map(|c| format!("{}/{}", install_dir(Some(c)), detail.file_name)),
        required,
        download_url: info
            .and_then(|i| i.website_url.as_deref())
            .map(|w| format!("{}/download/{}", w.trim_end_matches('/'), detail.id)),
    }
}

pub async fn parse(bytes: &[u8], base_url: &str) -> Result<ModpackSummary, Error> {
    let mut zip =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| Error::ModpackInvalidArchive {
            details: e.to_string(),
        })?;

    let manifest_bytes = {
        let mut f = zip
            .by_name("manifest.json")
            .map_err(|_| Error::ModpackFormatUnknown)?;
        // Bound the read: the manifest entry's declared size is attacker
        // controlled and this runs pre-confirm. Read at most
        // MAX_MANIFEST_BYTES + 1 and reject a manifest that exceeds the cap.
        let mut buf = Vec::new();
        let read = f
            .by_ref()
            .take(MAX_MANIFEST_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| Error::ModpackInvalidArchive {
                details: e.to_string(),
            })? as u64;
        if read > MAX_MANIFEST_BYTES {
            return Err(Error::ModpackManifestInvalid {
                format: "curseforge".into(),
                details: format!("manifest.json exceeds {MAX_MANIFEST_BYTES} bytes"),
            });
        }
        buf
    };
    let m: CfManifest =
        serde_json::from_slice(&manifest_bytes).map_err(|e| Error::ModpackManifestInvalid {
            format: "curseforge".into(),
            details: e.to_string(),
        })?;

    if m.manifest_version != 1 {
        return Err(Error::ModpackUnsupportedManifestVersion {
            format: "curseforge".into(),
            version: m.manifest_version,
        });
    }
    if m.manifest_type != "minecraftModpack" {
        return Err(Error::ModpackManifestInvalid {
            format: "curseforge".into(),
            details: format!("manifestType={} unsupported", m.manifest_type),
        });
    }

    let primary = m.minecraft.mod_loaders.iter().find(|l| l.primary).ok_or(
        Error::ModpackManifestInvalid {
            format: "curseforge".into(),
            details: "no primary modLoader".into(),
        },
    )?;
    let (loader, loader_version) = parse_cf_loader_id(&primary.id)?;

    // Bulk-resolve every fileID. A pack whose mods are all bundled in
    // overrides/ — Lucerna's own CurseForge export of an instance with mods
    // from Modrinth or from disk — lists none: there is nothing to ask and no
    // key is needed (CurseForge answers 400 to an empty list).
    let (resolved, infos) = if m.files.is_empty() {
        (Vec::new(), Default::default())
    } else {
        let key = keyring::resolve().ok_or(Error::ModsPlatformAuth {
            kind: crate::error::ModsAuthKind::Missing,
        })?;
        let ids: Vec<u64> = m.files.iter().map(|f| f.file_id).collect();
        let resolved = fetch_files(base_url, &key, &ids).await?;
        let mod_ids: Vec<u64> = resolved.iter().map(|f| f.mod_id).collect();
        let infos = fetch_mod_infos(base_url, &key, &mod_ids)
            .await
            .unwrap_or_default();
        (resolved, infos)
    };

    let mut files = vec![];
    let mut unresolvable = vec![];

    for entry in &m.files {
        // A fileID omitted from the bulk response (deleted / hidden project,
        // or a stale manifest) must NOT abort the whole import. Degrade it to
        // the unresolvable path — the rest of the pack still installs and the
        // user gets a manual CurseForge route, matching the
        // DistributionDisabled handling below.
        let Some(detail) = resolved.iter().find(|f| f.id == entry.file_id) else {
            unresolvable.push(ModpackUnresolvable {
                reason: UnresolvableReason::DistributionDisabled,
                // No project metadata came back — the fileID is all we have.
                mod_name: format!("CurseForge file {}", entry.file_id),
                manual_action_url: "https://www.curseforge.com/minecraft".into(),
                filename: format!("file-{}.jar", entry.file_id),
                size: 0.0,
                sha1: None,
                project_id: None,
                meta: crate::mods::modpack::schema::ManualFileMeta {
                    required: entry.required,
                    ..Default::default()
                },
            });
            continue;
        };
        let env_client = if entry.required {
            EnvSupport::Required
        } else {
            EnvSupport::Optional
        };
        let url = match &detail.download_url {
            Some(u) => u.clone(),
            None => {
                unresolvable.push(ModpackUnresolvable {
                    reason: UnresolvableReason::DistributionDisabled,
                    mod_name: detail.display_name.clone(),
                    manual_action_url: format!(
                        "https://www.curseforge.com/projects/{}",
                        detail.mod_id
                    ),
                    filename: detail.file_name.clone(),
                    size: detail.file_length as f64,
                    sha1: detail
                        .hashes
                        .iter()
                        .find(|h| h.algo == 1)
                        .map(|h| h.value.to_ascii_lowercase()),
                    project_id: Some(detail.mod_id.to_string()),
                    meta: blocked_meta(detail, entry.required, infos.get(&detail.mod_id)),
                });
                continue;
            }
        };
        // A file with no SHA-1 cannot be integrity-verified; installing it
        // would be trust-on-first-use. Degrade to the unresolvable path with a
        // manual CurseForge route rather than aborting the whole import.
        let Some(sha1) = detail
            .hashes
            .iter()
            .find(|h| h.algo == 1)
            .map(|h| h.value.to_ascii_lowercase())
        else {
            unresolvable.push(ModpackUnresolvable {
                reason: UnresolvableReason::MissingChecksum,
                mod_name: detail.display_name.clone(),
                manual_action_url: format!("https://www.curseforge.com/projects/{}", detail.mod_id),
                filename: detail.file_name.clone(),
                size: detail.file_length as f64,
                sha1: None,
                project_id: Some(detail.mod_id.to_string()),
                meta: blocked_meta(detail, entry.required, infos.get(&detail.mod_id)),
            });
            continue;
        };
        files.push(ModpackFile {
            project_id: detail.mod_id.to_string(),
            version_id: detail.id.to_string(),
            name: detail.display_name.clone(),
            filename: detail.file_name.clone(),
            install_path: format!(
                "{}/{}",
                install_dir(infos.get(&detail.mod_id).and_then(|i| i.class_id)),
                detail.file_name
            ),
            sha1,
            md5: None,
            url,
            size: detail.file_length as f64,
            env_client,
            source: ModSource::Curseforge,
        });
    }

    let entries: Vec<String> = (0..zip.len())
        .filter_map(|i| {
            zip.by_index(i)
                .ok()
                .map(|f| crate::zip_entry::name(&f).into_owned())
        })
        .collect();
    let has_overrides = entries
        .iter()
        .any(|n| n.starts_with("overrides/") && n != "overrides/");
    let has_saves_in_overrides = entries.iter().any(|n| n.starts_with("overrides/saves/"));

    Ok(ModpackSummary {
        format: ModpackFormat::Curseforge,
        name: m.name,
        version: m.version,
        game_version: m.minecraft.version,
        loader,
        loader_version,
        files,
        unresolvable,
        has_overrides,
        has_client_overrides: false,
        has_saves_in_overrides,
        share: None,
    })
}

/// CurseForge `classId` → the `.minecraft` subdirectory the file
/// installs into. 12 = Resource Packs, 6552 = Shaders; everything else
/// (mods, unknown, or a failed class lookup) → `mods/`.
fn install_dir(class_id: Option<u32>) -> &'static str {
    match class_id {
        Some(12) => "resourcepacks",
        Some(6552) => "shaderpacks",
        _ => "mods",
    }
}

/// `POST /v1/mods/files` in batches of [`super::cf_api::CF_MAX_BULK_FILE_IDS`], the limit
/// the sibling clients already batch by, stitched in request order. The first failing batch
/// is the error: a partial list would quietly drop files from the pack.
async fn fetch_files(base_url: &str, key: &str, ids: &[u64]) -> Result<Vec<CfFile>, Error> {
    let url = format!("{base_url}/v1/mods/files");
    let mut out = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(super::cf_api::CF_MAX_BULK_FILE_IDS) {
        let body = serde_json::json!({ "fileIds": chunk });
        // `request::post` takes a raw byte body — serialise the JSON here and
        // set content-type explicitly (reqwest's `.json()` did both).
        // unreachable: serialising a `serde_json::Value` to bytes is infallible
        // (no non-string map keys, no IO). Per CLAUDE.md `.unwrap()` rule.
        let body_bytes = serde_json::to_vec(&body).unwrap();
        let resp = crate::network::request::post(
            &url,
            &[("x-api-key", key), ("content-type", "application/json")],
            &body_bytes,
            "modpacks",
        )
        .await
        .map_err(|e| Error::mods_network(url.clone(), e))?;
        if !(200..300).contains(&resp.status) {
            return Err(Error::mods_http_status(url, resp.status));
        }
        let bulk: CfBulkResp =
            serde_json::from_slice(&resp.body).map_err(|e| Error::ModsDecode {
                platform: "curseforge".into(),
                details: e.to_string(),
            })?;
        out.extend(bulk.data);
    }
    Ok(out)
}

/// What `POST /v1/mods` says about a project that the parser uses.
#[derive(Debug, Clone, Default)]
struct ModInfo {
    class_id: Option<u32>,
    website_url: Option<String>,
}

/// Best-effort bulk lookup of project class ids and web pages via `POST /v1/mods`.
/// A failure resolves to an empty map at the call site: every downloadable file
/// then defaults to `mods/` (the pre-fix behaviour) and every blocked file
/// records no place and no download page — never a guess (spec §3.1).
async fn fetch_mod_infos(
    base_url: &str,
    key: &str,
    mod_ids: &[u64],
) -> Result<std::collections::HashMap<u64, ModInfo>, Error> {
    if mod_ids.is_empty() {
        return Ok(Default::default());
    }
    #[derive(Deserialize)]
    struct ModsResp {
        data: Vec<ModRow>,
    }
    #[derive(Deserialize)]
    struct ModRow {
        id: u64,
        #[serde(rename = "classId")]
        class_id: Option<u32>,
        #[serde(default)]
        links: Option<Links>,
    }
    #[derive(Deserialize)]
    struct Links {
        #[serde(rename = "websiteUrl")]
        website_url: Option<String>,
    }
    let url = format!("{}/v1/mods", base_url);
    let body = serde_json::json!({ "modIds": mod_ids });
    // unreachable: serialising a `serde_json::Value` to bytes is infallible.
    let body_bytes = serde_json::to_vec(&body).unwrap();
    let resp = crate::network::request::post(
        &url,
        &[("x-api-key", key), ("content-type", "application/json")],
        &body_bytes,
        "modpacks",
    )
    .await
    .map_err(|e| Error::mods_network(url.clone(), e))?;
    if !(200..300).contains(&resp.status) {
        return Err(Error::mods_http_status(url, resp.status));
    }
    let parsed: ModsResp = serde_json::from_slice(&resp.body).map_err(|e| Error::ModsDecode {
        platform: "curseforge".into(),
        details: e.to_string(),
    })?;
    Ok(parsed
        .data
        .into_iter()
        .map(|m| {
            let website_url = m
                .links
                .and_then(|l| l.website_url)
                .filter(|u| u.starts_with("https://"));
            (
                m.id,
                ModInfo {
                    class_id: m.class_id,
                    website_url,
                },
            )
        })
        .collect())
}

fn parse_cf_loader_id(id: &str) -> Result<(LoaderKind, Option<String>), Error> {
    if let Some(rest) = id.strip_prefix("forge-") {
        return Ok((LoaderKind::Forge, Some(rest.to_string())));
    }
    if let Some(rest) = id.strip_prefix("neoforge-") {
        return Ok((LoaderKind::NeoForge, Some(rest.to_string())));
    }
    if let Some(rest) = id.strip_prefix("fabric-") {
        return Ok((LoaderKind::Fabric, Some(rest.to_string())));
    }
    if let Some(rest) = id.strip_prefix("quilt-") {
        return Ok((LoaderKind::Quilt, Some(rest.to_string())));
    }
    Err(Error::ModpackUnsupportedLoader {
        format: "curseforge".into(),
        loader_id: id.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    use zip::write::SimpleFileOptions;

    // The CurseForge API key and LUCERNA_EXTRA_ALLOWED_HOSTS env var are
    // both process-global. Use the crate-wide env-lock so these tests don't
    // race with wiremock tests in other modules.
    fn test_lock() -> std::sync::MutexGuard<'static, ()> {
        crate::test_env_lock()
    }

    fn make_cf_zip(manifest: &str) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut w = zip::ZipWriter::new(Cursor::new(&mut buf));
            w.start_file("manifest.json", SimpleFileOptions::default())
                .unwrap();
            w.write_all(manifest.as_bytes()).unwrap();
            w.finish().unwrap();
        }
        buf
    }

    fn sample_manifest() -> String {
        r#"{
            "minecraft": {
                "version": "1.20.1",
                "modLoaders": [{ "id": "forge-47.2.0", "primary": true }]
            },
            "manifestType": "minecraftModpack",
            "manifestVersion": 1,
            "name": "Test Pack",
            "version": "1.0.0",
            "files": [
                { "projectID": 238222, "fileID": 4499899, "required": true },
                { "projectID": 222880, "fileID": 4567890, "required": false }
            ]
        }"#
        .into()
    }

    fn install_test_key() {
        keyring::set("test-key").expect("the in-memory test keyring accepts a key");
    }
    fn clear_test_key() {
        keyring::clear().expect("the in-memory test keyring clears");
    }

    #[tokio::test]
    async fn parses_minimal_cf_pack() {
        // Acquire the seam scope FIRST: it holds the shared test
        // serialization lock for the whole body, so the in-memory CF key set by
        // install_test_key() can't be cleared by a concurrent keyring test.
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_test_key();
        let s = MockServer::start().await;
        let resp = serde_json::json!({
            "data": [
                {
                    "id": 4499899, "modId": 238222, "fileName": "jei-1.20.1.jar",
                    "displayName": "JEI 1.20.1", "fileLength": 999,
                    "downloadUrl": "https://edge.forgecdn.net/files/4/4/jei.jar",
                    "hashes": [{ "value": "abc", "algo": 1 }]
                },
                {
                    "id": 4567890, "modId": 222880, "fileName": "mod-b.jar",
                    "displayName": "Mod B", "fileLength": 500,
                    "downloadUrl": "https://edge.forgecdn.net/files/4/5/mod-b.jar",
                    "hashes": [{ "value": "def", "algo": 1 }]
                }
            ]
        });
        Mock::given(method("POST"))
            .and(path("/v1/mods/files"))
            .respond_with(ResponseTemplate::new(200).set_body_json(resp))
            .mount(&s)
            .await;

        let zip = make_cf_zip(&sample_manifest());
        let r = parse(&zip, &s.uri()).await.unwrap();
        clear_test_key();
        assert_eq!(r.format, ModpackFormat::Curseforge);
        assert_eq!(r.loader, LoaderKind::Forge);
        assert_eq!(r.loader_version.as_deref(), Some("47.2.0"));
        assert_eq!(r.files.len(), 2);
        assert_eq!(r.files[0].env_client, EnvSupport::Required);
        assert_eq!(r.files[1].env_client, EnvSupport::Optional);
        assert_eq!(r.files[0].install_path, "mods/jei-1.20.1.jar");
    }

    #[tokio::test]
    async fn distribution_disabled_lands_in_unresolvable() {
        // Acquire the seam scope FIRST: it holds the shared test
        // serialization lock for the whole body, so the in-memory CF key set by
        // install_test_key() can't be cleared by a concurrent keyring test.
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_test_key();
        let s = MockServer::start().await;
        let resp = serde_json::json!({
            "data": [
                {
                    "id": 4499899, "modId": 238222, "fileName": "jei.jar",
                    "displayName": "JEI", "fileLength": 999, "downloadUrl": null,
                    "hashes": [{ "value": "abc", "algo": 1 }]
                },
                {
                    "id": 4567890, "modId": 222880, "fileName": "mod-b.jar",
                    "displayName": "Mod B", "fileLength": 500,
                    "downloadUrl": "https://edge.forgecdn.net/files/4/5/mod-b.jar",
                    "hashes": [{ "value": "def", "algo": 1 }]
                }
            ]
        });
        Mock::given(method("POST"))
            .and(path("/v1/mods/files"))
            .respond_with(ResponseTemplate::new(200).set_body_json(resp))
            .mount(&s)
            .await;

        let zip = make_cf_zip(&sample_manifest());
        let r = parse(&zip, &s.uri()).await.unwrap();
        clear_test_key();
        assert_eq!(r.files.len(), 1);
        assert_eq!(r.unresolvable.len(), 1);
        let u = &r.unresolvable[0];
        assert!(matches!(u.reason, UnresolvableReason::DistributionDisabled));
        assert!(u.manual_action_url.contains("238222"));
        assert_eq!(u.filename, "jei.jar");
        assert_eq!(u.size, 999.0);
        assert_eq!(u.sha1.as_deref(), Some("abc"));
        assert_eq!(u.project_id.as_deref(), Some("238222"));
        assert_eq!(
            u.meta.install_path, None,
            "the class lookup failed: place unknown"
        );
        assert_eq!(u.meta.download_url, None);
        assert_eq!(u.meta.file_id.as_deref(), Some("4499899"));
    }

    #[tokio::test]
    async fn a_blocked_file_records_its_id_md5_place_and_download_page() {
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_test_key();
        let s = MockServer::start().await;
        let files = serde_json::json!({ "data": [
            { "id": 4499899, "modId": 238222, "fileName": "complementary.zip",
              "displayName": "Complementary", "fileLength": 999, "downloadUrl": null,
              "hashes": [{ "value": "ABC", "algo": 1 }, { "value": "MD5A", "algo": 2 }] },
            { "id": 4567890, "modId": 222880, "fileName": "mod-b.jar",
              "displayName": "Mod B", "fileLength": 500, "downloadUrl": null,
              "hashes": [{ "value": "MD5B", "algo": 2 }] }
        ]});
        let mods = serde_json::json!({ "data": [
            { "id": 238222, "classId": 6552,
              "links": { "websiteUrl": "https://www.curseforge.com/minecraft/shaders/complementary" } }
        ]});
        Mock::given(method("POST"))
            .and(path("/v1/mods/files"))
            .respond_with(ResponseTemplate::new(200).set_body_json(files))
            .mount(&s)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/mods"))
            .respond_with(ResponseTemplate::new(200).set_body_json(mods))
            .mount(&s)
            .await;

        let r = parse(&make_cf_zip(&sample_manifest()), &s.uri())
            .await
            .unwrap();
        clear_test_key();
        assert_eq!(r.unresolvable.len(), 2);
        let shader = &r.unresolvable[0];
        assert_eq!(shader.meta.file_id.as_deref(), Some("4499899"));
        assert_eq!(shader.meta.md5.as_deref(), Some("md5a"));
        assert_eq!(
            shader.meta.install_path.as_deref(),
            Some("shaderpacks/complementary.zip")
        );
        assert!(shader.meta.required);
        assert_eq!(
            shader.meta.download_url.as_deref(),
            Some("https://www.curseforge.com/minecraft/shaders/complementary/download/4499899")
        );
        let b = &r.unresolvable[1];
        assert_eq!(b.sha1, None);
        assert_eq!(b.meta.md5.as_deref(), Some("md5b"));
        assert!(!b.meta.required, "the manifest lists it required: false");
        assert_eq!(
            b.meta.install_path, None,
            "no class answer — never a guessed mods/"
        );
        assert_eq!(b.meta.download_url, None);
    }

    #[tokio::test]
    async fn distribution_disabled_without_sha1_records_none() {
        // Acquire the seam scope FIRST: it holds the shared test
        // serialization lock for the whole body, so the in-memory CF key set by
        // install_test_key() can't be cleared by a concurrent keyring test.
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_test_key();
        let s = MockServer::start().await;
        let resp = serde_json::json!({
            "data": [
                { "id": 4499899, "modId": 238222, "fileName": "jei.jar",
                  "displayName": "JEI", "fileLength": 10, "downloadUrl": null,
                  "hashes": [{ "value": "deadbeef", "algo": 2 }] },
                { "id": 4567890, "modId": 222880, "fileName": "mod-b.jar",
                  "displayName": "Mod B", "fileLength": 500,
                  "downloadUrl": "https://edge.forgecdn.net/files/4/5/mod-b.jar",
                  "hashes": [{ "value": "def", "algo": 1 }] }
            ]
        });
        Mock::given(method("POST"))
            .and(path("/v1/mods/files"))
            .respond_with(ResponseTemplate::new(200).set_body_json(resp))
            .mount(&s)
            .await;
        let zip = make_cf_zip(&sample_manifest());
        let r = parse(&zip, &s.uri()).await.unwrap();
        clear_test_key();
        assert_eq!(r.unresolvable.len(), 1);
        assert_eq!(r.unresolvable[0].sha1, None);
    }

    #[tokio::test]
    async fn rejects_manifest_version_other_than_1() {
        let _g = test_lock();
        install_test_key();
        let zip = make_cf_zip(
            &sample_manifest().replace("\"manifestVersion\": 1", "\"manifestVersion\": 2"),
        );
        let r = parse(&zip, "http://unused").await;
        clear_test_key();
        assert!(matches!(
            r,
            Err(Error::ModpackUnsupportedManifestVersion { version: 2, .. })
        ));
    }

    #[tokio::test]
    async fn rejects_unknown_loader_id() {
        let _g = test_lock();
        install_test_key();
        let zip = make_cf_zip(&sample_manifest().replace("forge-47.2.0", "junk-1.0"));
        let r = parse(&zip, "http://unused").await;
        clear_test_key();
        assert!(matches!(r, Err(Error::ModpackUnsupportedLoader { .. })));
    }

    #[tokio::test]
    async fn resource_pack_file_routes_to_resourcepacks_dir() {
        // Acquire the seam scope FIRST: it holds the shared test
        // serialization lock for the whole body, so the in-memory CF key set by
        // install_test_key() can't be cleared by a concurrent keyring test.
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_test_key();
        let s = MockServer::start().await;
        let files = serde_json::json!({
            "data": [
                { "id": 4499899, "modId": 238222, "fileName": "jei-1.20.1.jar",
                  "displayName": "JEI", "fileLength": 999,
                  "downloadUrl": "https://edge.forgecdn.net/files/4/4/jei.jar",
                  "hashes": [{ "value": "abc", "algo": 1 }] },
                { "id": 4567890, "modId": 222880, "fileName": "FancyTextures.zip",
                  "displayName": "Fancy Textures", "fileLength": 500,
                  "downloadUrl": "https://edge.forgecdn.net/files/4/5/ft.zip",
                  "hashes": [{ "value": "def", "algo": 1 }] }
            ]
        });
        let mods = serde_json::json!({
            "data": [
                { "id": 238222, "classId": 6 },
                { "id": 222880, "classId": 12 }
            ]
        });
        Mock::given(method("POST"))
            .and(path("/v1/mods/files"))
            .respond_with(ResponseTemplate::new(200).set_body_json(files))
            .mount(&s)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/mods"))
            .respond_with(ResponseTemplate::new(200).set_body_json(mods))
            .mount(&s)
            .await;
        let zip = make_cf_zip(&sample_manifest());
        let r = parse(&zip, &s.uri()).await.unwrap();
        clear_test_key();
        let jei = r
            .files
            .iter()
            .find(|f| f.filename == "jei-1.20.1.jar")
            .unwrap();
        let tex = r
            .files
            .iter()
            .find(|f| f.filename == "FancyTextures.zip")
            .unwrap();
        assert_eq!(jei.install_path, "mods/jei-1.20.1.jar");
        assert_eq!(tex.install_path, "resourcepacks/FancyTextures.zip");
    }

    #[tokio::test]
    async fn missing_sha1_degrades_to_unresolvable() {
        // A file whose only hash is MD5 (no SHA-1) must NOT abort the whole
        // import — it degrades into the unresolvable path (MissingChecksum)
        // while the SHA-1-carrying file installs normally.
        //
        // Acquire the seam scope FIRST: it holds the shared test
        // serialization lock for the whole body, so the in-memory CF key set by
        // install_test_key() can't be cleared by a concurrent keyring test.
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_test_key();
        let s = MockServer::start().await;
        let resp = serde_json::json!({
            "data": [{
                "id": 4499899, "modId": 238222, "fileName": "x.jar",
                "displayName": "X", "fileLength": 1,
                "downloadUrl": "https://edge.forgecdn.net/files/x.jar",
                "hashes": [{ "value": "deadbeef", "algo": 2 }]
            },{
                "id": 4567890, "modId": 222880, "fileName": "y.jar",
                "displayName": "Y", "fileLength": 1,
                "downloadUrl": "https://edge.forgecdn.net/files/y.jar",
                "hashes": [{ "value": "feedface", "algo": 1 }]
            }]
        });
        Mock::given(method("POST"))
            .and(path("/v1/mods/files"))
            .respond_with(ResponseTemplate::new(200).set_body_json(resp))
            .mount(&s)
            .await;

        let zip = make_cf_zip(&sample_manifest());
        let r = parse(&zip, &s.uri()).await.unwrap();
        clear_test_key();
        // The SHA-1-carrying file installs; the MD5-only file is unresolvable.
        assert_eq!(r.files.len(), 1);
        assert_eq!(r.files[0].filename, "y.jar");
        assert_eq!(r.unresolvable.len(), 1);
        let u = &r.unresolvable[0];
        assert!(matches!(u.reason, UnresolvableReason::MissingChecksum));
        assert_eq!(u.filename, "x.jar");
        assert_eq!(u.project_id.as_deref(), Some("238222"));
        assert!(u.manual_action_url.contains("238222"));
    }

    #[tokio::test]
    async fn omitted_file_id_degrades_to_unresolvable() {
        // A fileID absent from the bulk response (deleted / hidden project)
        // must degrade to the unresolvable path, not abort the whole import.
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_test_key();
        let s = MockServer::start().await;
        // Only the second manifest file (4567890) is returned; 4499899 is
        // omitted entirely.
        let resp = serde_json::json!({
            "data": [{
                "id": 4567890, "modId": 222880, "fileName": "mod-b.jar",
                "displayName": "Mod B", "fileLength": 500,
                "downloadUrl": "https://edge.forgecdn.net/files/4/5/mod-b.jar",
                "hashes": [{ "value": "def", "algo": 1 }]
            }]
        });
        Mock::given(method("POST"))
            .and(path("/v1/mods/files"))
            .respond_with(ResponseTemplate::new(200).set_body_json(resp))
            .mount(&s)
            .await;

        let zip = make_cf_zip(&sample_manifest());
        let r = parse(&zip, &s.uri()).await.unwrap();
        clear_test_key();
        // The resolved file installs; the omitted one is unresolvable.
        assert_eq!(r.files.len(), 1);
        assert_eq!(r.files[0].filename, "mod-b.jar");
        assert_eq!(r.unresolvable.len(), 1);
        let u = &r.unresolvable[0];
        assert!(u.mod_name.contains("4499899"));
    }

    fn manifest_with_files(n: u64) -> String {
        let files: Vec<serde_json::Value> = (0..n)
            .map(|i| serde_json::json!({ "projectID": 100_000 + i, "fileID": 1_000_000 + i, "required": true }))
            .collect();
        serde_json::json!({
            "minecraft": { "version": "1.20.1", "modLoaders": [{ "id": "fabric-0.19.3", "primary": true }] },
            "manifestType": "minecraftModpack",
            "manifestVersion": 1,
            "name": "Batch Pack",
            "version": "1.0.0",
            "files": files,
            "overrides": "overrides"
        })
        .to_string()
    }

    /// Answers each bulk POST with a file for every id it was sent — or a 503
    /// when the batch holds `fail_on`.
    struct EchoFiles {
        fail_on: Option<u64>,
    }
    impl wiremock::Respond for EchoFiles {
        fn respond(&self, req: &wiremock::Request) -> ResponseTemplate {
            let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            let ids: Vec<u64> = body["fileIds"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap())
                .collect();
            if self.fail_on.is_some_and(|f| ids.contains(&f)) {
                return ResponseTemplate::new(503);
            }
            let data: Vec<serde_json::Value> = ids
                .iter()
                .map(|id| {
                    serde_json::json!({
                        "id": id, "modId": id - 900_000, "fileName": format!("m{id}.jar"),
                        "displayName": format!("M{id}"), "fileLength": 1,
                        "downloadUrl": format!("https://edge.forgecdn.net/files/{id}.jar"),
                        "hashes": [{ "value": "ab", "algo": 1 }]
                    })
                })
                .collect();
            ResponseTemplate::new(200).set_body_json(serde_json::json!({ "data": data }))
        }
    }

    // Lucerna's own CurseForge export of an instance whose mods all come from
    // Modrinth or from disk bundles every jar in overrides/ and lists no files.
    // Asking CurseForge about an empty list got HTTP 400 and failed the import
    // (v0.28 regression pass, F5); there is nothing to ask, and no key needed.
    #[tokio::test]
    async fn a_pack_with_no_file_entries_asks_curseforge_nothing() {
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        clear_test_key();
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(400))
            .expect(0)
            .mount(&s)
            .await;
        let zip = make_cf_zip(&manifest_with_files(0));
        let r = parse(&zip, &s.uri()).await.unwrap();
        assert!(r.files.is_empty());
        assert!(r.unresolvable.is_empty());
        assert_eq!(r.loader, LoaderKind::Fabric);
    }

    // Round trip through the export's own pieces: an instance whose mods came
    // from Modrinth, exported as a CurseForge zip in lightweight mode, lists
    // no files and bundles the jars; importing that archive must preview and
    // pass the selection rule. Shipped broken in v0.27.0 and earlier.
    #[tokio::test]
    async fn lucernas_own_curseforge_export_imports() {
        use crate::mods::modpack::export::assembly::{write_archive, ZipEntry, ZipSource};
        use crate::mods::modpack::export::classify::classify;
        use crate::mods::modpack::export::manifest::build_cf_manifest;
        use crate::mods::modpack::export::types::{ExportMetadata, ExportMode};
        use crate::mods::platform::{InstalledMod, ModSource};

        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        clear_test_key();
        let mods = vec![InstalledMod {
            filename: "sodium.jar".into(),
            sha1: "aa".into(),
            source: Some(ModSource::Modrinth),
            project_id: Some("AANobbMI".into()),
            version_id: Some("OihdIimA".into()),
            name: "Sodium".into(),
            version_number: None,
            installed_at: "2026-10-18T00:00:00Z".into(),
            enabled: true,
            enrich_attempted: false,
            requires: Vec::new(),
        }];
        let (referenced, bundled) =
            classify(ModpackFormat::Curseforge, ExportMode::Lightweight, &mods);
        assert!(referenced.is_empty());
        assert_eq!(bundled.len(), 1);
        let meta = ExportMetadata {
            name: "smoke".into(),
            version: "1.0.0".into(),
            author: String::new(),
            summary: String::new(),
        };
        let manifest =
            build_cf_manifest(&meta, "1.20.1", LoaderKind::Fabric, Some("0.19.3"), &[]).unwrap();
        let td = tempfile::tempdir().unwrap();
        let dest = td.path().join("smoke-cf.zip");
        write_archive(
            &dest,
            &[
                ZipEntry {
                    archive_path: "manifest.json".into(),
                    source: ZipSource::Bytes(manifest.into_bytes()),
                },
                ZipEntry {
                    archive_path: "overrides/mods/sodium.jar".into(),
                    source: ZipSource::Bytes(b"jar".to_vec()),
                },
            ],
        )
        .unwrap();

        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(400))
            .expect(0)
            .mount(&s)
            .await;
        let summary = parse(&std::fs::read(&dest).unwrap(), &s.uri())
            .await
            .unwrap();
        assert!(summary.files.is_empty());
        assert!(summary.has_overrides);
        assert!(
            crate::mods::modpack::import::selection_refusal(&summary, 0).is_none(),
            "a pack with nothing to pick must not be refused for an empty pick"
        );
    }

    // The sibling clients (cf_api, mods/curseforge) batch the bulk POST by
    // CF_MAX_BULK_FILE_IDS; this one now does too.
    #[tokio::test]
    async fn more_than_a_batch_of_entries_is_resolved_in_batches() {
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_test_key();
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/mods/files"))
            .respond_with(EchoFiles { fail_on: None })
            .mount(&s)
            .await;
        let zip = make_cf_zip(&manifest_with_files(150));
        let r = parse(&zip, &s.uri()).await.unwrap();
        clear_test_key();
        let posts: Vec<usize> = s
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|q| q.url.path() == "/v1/mods/files")
            .map(|q| {
                let b: serde_json::Value = serde_json::from_slice(&q.body).unwrap();
                b["fileIds"].as_array().unwrap().len()
            })
            .collect();
        assert_eq!(posts, vec![100, 50]);
        assert_eq!(r.files.len(), 150);
        assert!(r.unresolvable.is_empty());
    }

    #[tokio::test]
    async fn a_failed_batch_fails_the_parse() {
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        install_test_key();
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/mods/files"))
            .respond_with(EchoFiles {
                fail_on: Some(1_000_120),
            })
            .mount(&s)
            .await;
        let zip = make_cf_zip(&manifest_with_files(150));
        let err = parse(&zip, &s.uri()).await.unwrap_err();
        clear_test_key();
        match err {
            Error::ModsNetwork { failure, .. } => {
                assert_eq!(
                    failure,
                    crate::error::NetworkFailure::HttpStatus { status: 503 }
                );
            }
            other => panic!("expected the 503, got {other:?}"),
        }
        // The first batch went through; the second one is the failure.
        let posts = s
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|q| q.url.path() == "/v1/mods/files")
            .count();
        assert_eq!(posts, 2);
    }
}
