//! Bringing the cached version files up to date when Mojang re-issues them.
//!
//! A version's JSON is cached for good once installed, so a re-issue (on
//! 2026-12-28 Mojang replaced 282 of them: a new asset index, a changed
//! library) never reached an installed version. The sha1 Mojang's version list
//! gives for the JSON is kept beside it; when the list names another one the
//! new JSON is taken over, and with it every loader profile of that Minecraft
//! version, which is stored merged with its parent.
//!
//! Order: new libraries and assets, then loader profiles, then the JSON, then
//! the sidecar. Stopping anywhere leaves a version that starts, and the next
//! run does the rest.

use crate::error::{Error, Result};
use crate::versions::install::{
    current_arch, current_os, version_json_in, version_json_path, write_cache_atomic,
};
use crate::versions::manifest::VersionEntry;
use crate::versions::resolve::dedupe_by_maven_coord;
use crate::versions::version_json::{parse, Argument, Library, VersionDetails};
use std::io::ErrorKind::NotFound;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refreshed {
    /// Nothing to take over.
    Current,
    Updated,
    /// There is something, and now is not the time; asked again next time.
    Postponed,
}

/// Mojang's sha1 of the cached JSON, beside it.
fn sidecar_path(version_json: &Path) -> PathBuf {
    version_json.with_file_name(".upstream-sha1")
}

pub(crate) async fn write_sidecar(version_json: &Path, sha1: &str) -> Result<()> {
    write_cache_atomic(&sidecar_path(version_json), sha1).await
}

/// Download the JSON the version list names and check it is that one. Returns
/// it as it came: settings sync reads fields [`VersionDetails`] leaves out.
pub(crate) async fn fetch_upstream(entry: &VersionEntry) -> Result<(String, VersionDetails)> {
    use sha1::{Digest, Sha1};
    let body = crate::network::get_bytes(&entry.url, "versions").await?;
    if !entry.sha1.is_empty() {
        let got = hex::encode(Sha1::digest(&body));
        if !got.eq_ignore_ascii_case(&entry.sha1) {
            return Err(Error::HashMismatch {
                path: entry.url.clone(),
                expected: entry.sha1.clone(),
                got,
            });
        }
    }
    let unreadable = |e: String| Error::io(entry.url.clone(), format!("parse: {e}"));
    let text = String::from_utf8(body).map_err(|e| unreadable(e.to_string()))?;
    let details = parse(&text).map_err(|e| unreadable(e.to_string()))?;
    Ok((text, details))
}

/// Take over Mojang's current JSON of the installed version `mc`.
/// `others_play` tells whether another game runs or starts: it reads the same
/// files. An error changed nothing that is in use.
pub(crate) async fn refresh_version(
    mc: &str,
    list: &[VersionEntry],
    others_play: impl Fn() -> bool,
    app: &tauri::AppHandle,
    on_progress: impl Fn(u32, u32, u64) + Send + Sync + 'static,
) -> Result<Refreshed> {
    let path = version_json_path(app, mc)?;
    let Some(entry) = list.iter().find(|e| e.id == mc) else {
        crate::diag!("versions: {mc} is not in Mojang's list, left as it is");
        return Ok(Refreshed::Current);
    };
    if entry.sha1.is_empty() {
        crate::diag!("versions: Mojang's list has no sha1 for {mc}, left as it is");
        return Ok(Refreshed::Current);
    }
    let cached = match tokio::fs::read_to_string(&path).await {
        Ok(text) => text,
        // Not installed; an install fetches the current one.
        Err(e) if e.kind() == NotFound => return Ok(Refreshed::Current),
        Err(e) => return Err(Error::io(path.display().to_string(), e)),
    };
    if recorded_sha1(&path).await?.as_deref() == Some(entry.sha1.as_str()) {
        return Ok(Refreshed::Current);
    }
    let old = match parse(&cached) {
        Ok(old) => old,
        // `ensure_version_json` replaces a damaged one; there is nothing to
        // compare loader profiles with here.
        Err(e) => {
            crate::diag!("versions: {} is damaged: {e}", path.display());
            return Ok(Refreshed::Current);
        }
    };

    let (text, new) = tokio::time::timeout(crate::jre::CHECK_BUDGET, fetch_upstream(entry))
        .await
        .unwrap_or_else(|_| Err(crate::network::failure::timed_out(&entry.url)))?;
    if same(&old, &new) {
        write_sidecar(&path, &entry.sha1).await?;
        return Ok(Refreshed::Current);
    }
    if client_sha1(&old) != client_sha1(&new) {
        // Forge's tools patch this very jar; the version stays as installed.
        crate::diag!("versions: Mojang re-issued {mc} with another client jar, left as it is");
        write_sidecar(&path, &entry.sha1).await?;
        return Ok(Refreshed::Current);
    }
    if others_play() {
        return Ok(Refreshed::Postponed);
    }

    // The libraries report no numbers; this says that there is something to wait
    // for, which the user may choose not to.
    on_progress(0, 0, 0);
    crate::versions::libraries::ensure_libraries(&new.libraries, current_os(), current_arch(), app)
        .await?;
    if let Some(index) = &new.asset_index {
        crate::versions::assets::ensure_assets(index, None, app, on_progress).await?;
    }
    if others_play() {
        return Ok(Refreshed::Postponed);
    }

    let versions = crate::paths::versions_dir(app).map_err(|e| Error::io("<versions_dir>", e))?;
    commit(&versions, mc, &old, &new, &text, &entry.sha1).await?;
    crate::diag!("versions: {mc} taken over from Mojang's re-issue");
    Ok(Refreshed::Updated)
}

async fn recorded_sha1(version_json: &Path) -> Result<Option<String>> {
    let path = sidecar_path(version_json);
    match tokio::fs::read_to_string(&path).await {
        Ok(text) => Ok(Some(text.trim().to_string())),
        Err(e) if e.kind() == NotFound => Ok(None),
        Err(e) => Err(Error::io(path.display().to_string(), e)),
    }
}

fn client_sha1(details: &VersionDetails) -> Option<&str> {
    details.downloads.as_ref().map(|d| d.client.sha1.as_str())
}

/// The switch: loader profiles, the JSON, the sidecar.
async fn commit(
    versions: &Path,
    mc: &str,
    old: &VersionDetails,
    new: &VersionDetails,
    new_text: &str,
    sha1: &str,
) -> Result<()> {
    for id in loader_profiles_of(versions, mc)? {
        let path = version_json_in(versions, &id);
        let text = match tokio::fs::read_to_string(&path).await {
            Ok(text) => text,
            Err(e) if e.kind() == NotFound => continue,
            Err(e) => return Err(Error::io(path.display().to_string(), e)),
        };
        let profile = match parse(&text) {
            Ok(profile) => profile,
            // Made anew from the current parent when it is next needed.
            Err(e) => {
                crate::diag!("versions: {} is damaged: {e}", path.display());
                continue;
            }
        };
        let rebased = rebase(&profile, old, new);
        if same(&rebased, &profile) {
            continue;
        }
        let text = serde_json::to_string(&rebased)
            .map_err(|e| Error::io(path.display().to_string(), format!("serialise: {e}")))?;
        write_cache_atomic(&path, &text).await?;
    }
    let path = version_json_in(versions, mc);
    write_cache_atomic(&path, new_text).await?;
    write_sidecar(&path, sha1).await
}

fn loader_profiles_of(versions: &Path, mc: &str) -> Result<Vec<String>> {
    let listing = |e| Error::io(versions.display().to_string(), e);
    let mut ids = Vec::new();
    for entry in std::fs::read_dir(versions).map_err(listing)? {
        if let Some(id) = entry.map_err(listing)?.file_name().to_str() {
            if crate::versions::loaders::parse_synth_id_with_mc(id, mc).is_some() {
                ids.push(id.to_string());
            }
        }
    }
    Ok(ids)
}

/// `merged` is a loader profile merged with `old` (`resolve::merge_inherits`);
/// the same profile merged with `new`. Whatever the loader set itself stays.
/// Applying it twice changes nothing more.
fn rebase(merged: &VersionDetails, old: &VersionDetails, new: &VersionDetails) -> VersionDetails {
    let mut out = merged.clone();
    // A loader never sets these.
    out.asset_index = new.asset_index.clone();
    out.assets = new.assets.clone();
    out.downloads = new.downloads.clone();
    if same(&merged.java_version, &old.java_version) {
        out.java_version = new.java_version.clone();
    }
    if merged.minecraft_arguments == old.minecraft_arguments {
        out.minecraft_arguments = new.minecraft_arguments.clone();
    }
    let of_loader: Vec<Library> = merged
        .libraries
        .iter()
        .filter(|lib| {
            !old.libraries
                .iter()
                .chain(&new.libraries)
                .any(|l| same(l, *lib))
        })
        .cloned()
        .collect();
    out.libraries = dedupe_by_maven_coord(new.libraries.clone(), of_loader);
    if let (Some(args), Some(old), Some(new)) =
        (out.arguments.as_mut(), &old.arguments, &new.arguments)
    {
        args.jvm = rebase_arguments(&args.jvm, &old.jvm, &new.jvm, &merged.id);
        args.game = rebase_arguments(&args.game, &old.game, &new.game, &merged.id);
    }
    out
}

/// A merged list is the parent's arguments followed by the loader's.
fn rebase_arguments(
    merged: &[Argument],
    old: &[Argument],
    new: &[Argument],
    id: &str,
) -> Vec<Argument> {
    let begins_with = |prefix: &[Argument]| {
        merged.len() >= prefix.len() && merged.iter().zip(prefix).all(|(a, b)| same(a, b))
    };
    // Where one list begins with the other, the longer match is the one that
    // was merged in.
    let on_new = begins_with(new) && (new.len() >= old.len() || !begins_with(old));
    if on_new {
        return merged.to_vec();
    }
    if !begins_with(old) {
        crate::diag!("versions: {id} does not begin with its parent's arguments, kept");
        return merged.to_vec();
    }
    new.iter().chain(&merged[old.len()..]).cloned().collect()
}

/// Equal in everything Lucerna reads. The structs hold maps, so their text is
/// not comparable; a value that cannot be serialised equals nothing.
fn same<T: serde::Serialize>(a: &T, b: &T) -> bool {
    match (serde_json::to_value(a), serde_json::to_value(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::versions::resolve::merge_inherits;

    fn version(index_sha: &str, libs: &[&str], jvm: &[&str]) -> VersionDetails {
        let libs: Vec<_> = libs
            .iter()
            .map(|n| serde_json::json!({ "name": n }))
            .collect();
        parse(
            &serde_json::json!({
                "id": "1.20.1",
                "type": "release",
                "mainClass": "net.minecraft.client.main.Main",
                "javaVersion": { "component": "java-runtime-gamma", "majorVersion": 17 },
                "assetIndex": { "id": "5", "url": "https://x/5.json", "sha1": index_sha, "size": 1 },
                "assets": "5",
                "libraries": libs,
                "downloads": { "client": { "url": "https://x/c.jar", "sha1": "cc", "size": 1 } },
                "arguments": { "jvm": jvm, "game": ["--demo"] }
            })
            .to_string(),
        )
        .unwrap()
    }

    fn loader(libs: &[&str]) -> VersionDetails {
        let libs: Vec<_> = libs
            .iter()
            .map(|n| serde_json::json!({ "name": n, "url": "https://maven/" }))
            .collect();
        parse(
            &serde_json::json!({
                "id": "fabric-loader-0.16.5-1.20.1",
                "inheritsFrom": "1.20.1",
                "mainClass": "net.fabricmc.Knot",
                "libraries": libs,
                "arguments": { "jvm": ["-DFabric"], "game": [] }
            })
            .to_string(),
        )
        .unwrap()
    }

    fn names(v: &VersionDetails) -> Vec<&str> {
        v.libraries.iter().map(|l| l.name.as_str()).collect()
    }

    #[test]
    fn a_rebased_profile_is_what_a_fresh_install_would_make() {
        let old = version("aa", &["g:freetype:1", "org.ow2.asm:asm:9.3"], &["-A"]);
        let new = version(
            "bb",
            &["g:freetype:2", "org.ow2.asm:asm:9.4", "g:added:1"],
            &["-A", "-B"],
        );
        let child = loader(&["org.ow2.asm:asm:9.6", "net.fabricmc:loader:0.16.5"]);
        let installed = merge_inherits(child.clone(), old.clone());
        let fresh = merge_inherits(child, new.clone());

        let rebased = rebase(&installed, &old, &new);
        assert!(same(&rebased, &fresh), "{rebased:#?}\n{fresh:#?}");
        assert!(
            names(&rebased).contains(&"org.ow2.asm:asm:9.6"),
            "the loader's own version of a library stays"
        );
        assert!(
            same(&rebase(&rebased, &old, &new), &rebased),
            "a second run after an interrupted one changes nothing"
        );
    }

    #[test]
    fn arguments_mojang_removed_go_and_the_loaders_stay() {
        let old = version("aa", &[], &["-A", "-B"]);
        let new = version("aa", &[], &["-A"]);
        let child = loader(&[]);
        let installed = merge_inherits(child.clone(), old.clone());
        let rebased = rebase(&installed, &old, &new);
        assert!(same(&rebased, &merge_inherits(child, new.clone())));
        assert!(same(&rebase(&rebased, &old, &new), &rebased));
    }

    #[test]
    fn a_profile_with_arguments_of_its_own_making_keeps_them() {
        let old = version("aa", &[], &["-A"]);
        let new = version("bb", &[], &["-B"]);
        let mut odd = merge_inherits(loader(&[]), old.clone());
        odd.arguments.as_mut().unwrap().jvm.remove(0);
        let rebased = rebase(&odd, &old, &new);
        assert!(same(&rebased.arguments, &odd.arguments));
        assert_eq!(rebased.asset_index.unwrap().sha1, "bb");
    }

    #[tokio::test]
    async fn the_switch_rewrites_this_versions_profiles_and_records_the_sha1_last() {
        let t = tempfile::tempdir().unwrap();
        let versions = t.path();
        let old = version("aa", &["g:freetype:1"], &["-A"]);
        let new = version("bb", &["g:freetype:2"], &["-A"]);
        let put = |id: &str, v: &VersionDetails| {
            let p = version_json_in(versions, id);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, serde_json::to_string(v).unwrap()).unwrap();
        };
        let fabric = "fabric-loader-0.16.5-1.20.1";
        let other = "fabric-loader-0.16.5-1.20.4";
        put("1.20.1", &old);
        put(fabric, &merge_inherits(loader(&[]), old.clone()));
        put(other, &merge_inherits(loader(&[]), old.clone()));

        commit(
            versions,
            "1.20.1",
            &old,
            &new,
            r#"{"type":"release"}"#,
            "s1",
        )
        .await
        .unwrap();

        let index = |id: &str| {
            let text = std::fs::read_to_string(version_json_in(versions, id)).unwrap();
            parse(&text).unwrap().asset_index.unwrap().sha1
        };
        assert_eq!(index(fabric), "bb");
        assert_eq!(index(other), "aa", "another Minecraft's profile");
        let json = version_json_in(versions, "1.20.1");
        assert_eq!(
            std::fs::read_to_string(&json).unwrap(),
            r#"{"type":"release"}"#,
            "Mojang's text as it came"
        );
        assert_eq!(recorded_sha1(&json).await.unwrap().as_deref(), Some("s1"));
    }

    #[tokio::test]
    async fn a_json_that_is_not_the_one_listed_is_refused() {
        use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        let body = serde_json::to_string(&version("aa", &[], &[])).unwrap();
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string(body.clone()))
            .mount(&server)
            .await;
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let sha = {
            use sha1::{Digest, Sha1};
            hex::encode(Sha1::digest(body.as_bytes()))
        };
        let entry = |sha1: &str| VersionEntry {
            id: "1.20.1".into(),
            version_type: crate::versions::manifest::VersionType::Release,
            release_date: String::new(),
            url: format!("{}/v.json", server.uri()),
            sha1: sha1.into(),
        };
        assert_eq!(fetch_upstream(&entry(&sha)).await.unwrap().0, body);
        assert!(matches!(
            fetch_upstream(&entry("00")).await,
            Err(Error::HashMismatch { .. })
        ));
    }
}
