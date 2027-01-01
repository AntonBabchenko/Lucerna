//! The entry that makes a `.mrpack` a friend's file, and the check of everything
//! such a file carries (spec §3, §4).

use std::collections::HashSet;
use std::io::{Cursor, Read};

use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::mods::modpack::path_safety::{is_safe_filename, is_safe_relative_path};

pub const ENTRY_NAME: &str = "lucerna-share.json";
pub const FORMAT_VERSION: u32 = 1;
/// The entry is read before the user confirms anything, so its size is bounded.
const MAX_ENTRY_BYTES: u64 = 4 * 1024 * 1024;
const CURSEFORGE_HOSTS: [&str; 2] = ["edge.forgecdn.net", "mediafilez.forgecdn.net"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FriendEntry {
    pub format_version: u32,
    /// Random, one per host instance: how a newer file finds the instance made
    /// from an older one.
    pub share_id: String,
    pub revision: u32,
    pub created_unix_ms: f64,
    pub includes: Includes,
    /// Mods only CurseForge has. They are not in the index: the `.mrpack` format
    /// does not allow its links, and other launchers would refuse the whole file.
    pub curseforge: Vec<CfItem>,
}

/// The optional kinds the host put in. A kind left out is not a kind removed.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Includes {
    pub resourcepacks: bool,
    pub shaderpacks: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CfItem {
    pub path: String,
    pub sha1: String,
    pub size: f64,
    pub url: String,
    pub project_id: String,
    pub file_id: String,
    pub name: String,
}

/// The entry, or `None` when this is not a friend's file. A defect is an error,
/// never `None`: read as a plain pack, the file would lose its CurseForge mods
/// without a word.
pub fn read(bytes: &[u8]) -> Result<Option<FriendEntry>, Error> {
    let mut zip =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| Error::ModpackInvalidArchive {
            details: e.to_string(),
        })?;
    let Some(index) = crate::zip_entry::indexed_names(&zip)
        .find(|(_, name)| name == ENTRY_NAME)
        .map(|(i, _)| i)
    else {
        return Ok(None);
    };
    let file = zip
        .by_index(index)
        .map_err(|e| invalid(ENTRY_NAME, e.to_string()))?;
    let mut json = Vec::new();
    file.take(MAX_ENTRY_BYTES + 1)
        .read_to_end(&mut json)
        .map_err(|e| invalid(ENTRY_NAME, e.to_string()))?;
    if json.len() as u64 > MAX_ENTRY_BYTES {
        return Err(invalid(ENTRY_NAME, "too large"));
    }

    // The version first: a newer shape must say "newer", not "broken".
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Version {
        format_version: u32,
    }
    let v: Version =
        serde_json::from_slice(&json).map_err(|e| invalid(ENTRY_NAME, e.to_string()))?;
    if v.format_version > FORMAT_VERSION {
        return Err(Error::FriendFileTooNew {
            version: v.format_version,
        });
    }
    serde_json::from_slice(&json)
        .map(Some)
        .map_err(|e| invalid(ENTRY_NAME, e.to_string()))
}

/// Everything the file carries, held to what a host writes.
pub fn validate(
    entry: &FriendEntry,
    index_paths: &[String],
    archive_names: &[String],
) -> Result<(), Error> {
    let mut seen: HashSet<String> = HashSet::new();
    // Compared without case: on Windows and macOS two spellings are one file.
    let mut once = |path: &str| {
        if seen.insert(path.to_lowercase()) {
            Ok(())
        } else {
            Err(invalid(path, "listed twice"))
        }
    };

    for path in index_paths {
        if !is_downloadable(path) {
            return Err(invalid(path, "a download cannot go there"));
        }
        once(path)?;
    }
    for item in &entry.curseforge {
        if !is_mod_path(&item.path) {
            return Err(invalid(&item.path, "a CurseForge mod goes into mods/"));
        }
        if !crate::mods::cache::is_sha1(&item.sha1) {
            return Err(invalid(&item.path, "its SHA-1 is not one"));
        }
        if !is_curseforge_link(&item.url) {
            return Err(invalid(&item.path, "its link does not lead to CurseForge"));
        }
        let id = item.file_id.parse::<u64>().ok();
        if id.is_none() || id != file_id_of_link(&item.url) {
            return Err(invalid(&item.path, "its link is for another file"));
        }
        once(&item.path)?;
    }
    for name in archive_names {
        let side = name.split('/').next().unwrap_or_default();
        if side.eq_ignore_ascii_case("client-overrides")
            || side.eq_ignore_ascii_case("server-overrides")
        {
            return Err(invalid(name, "a friend's file has no such folder"));
        }
        // Directory entries create nothing by themselves.
        let Some(rel) = name
            .strip_prefix("overrides/")
            .filter(|r| !r.ends_with('/'))
        else {
            continue;
        };
        if rel.is_empty() {
            continue;
        }
        if !is_shipped(rel) {
            return Err(invalid(name, "a friend's file never carries this"));
        }
        once(rel)?;
    }
    Ok(())
}

/// The file id a CurseForge CDN link spells as two folders: `/files/5101/66/x.jar`
/// is 5101066 (the second one loses its leading zeros).
pub(crate) fn file_id_of_link(url: &str) -> Option<u64> {
    let url = url::Url::parse(url).ok()?;
    let mut parts = url.path_segments()?;
    if parts.next() != Some("files") {
        return None;
    }
    let (high, low): (u64, u64) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    if low >= 1000 {
        return None;
    }
    high.checked_mul(1000)?.checked_add(low)
}

fn invalid(entry: &str, details: impl Into<String>) -> Error {
    Error::FriendFileInvalid {
        entry: entry.to_string(),
        details: details.into(),
    }
}

/// `mods/<name>.jar`, one level deep, spelled so: `Mods/x.jar` would land in
/// `mods/` on Windows without being listed.
fn is_mod_path(rel: &str) -> bool {
    rel.strip_prefix("mods/")
        .is_some_and(|name| is_safe_filename(name) && name.ends_with(".jar"))
}

/// Safe and spelled the one way a host spells it: `config/./a` and `config//a`
/// are `config/a` on disk, but would pass the checks made by name.
fn is_plain(rel: &str) -> bool {
    is_safe_relative_path(rel) && rel.split('/').all(|part| !part.is_empty() && part != ".")
}

/// What the index may name. Not a config: a download would replace the friend's
/// without asking (spec §5.2).
fn is_downloadable(rel: &str) -> bool {
    is_mod_path(rel)
        || (is_plain(rel)
            && ["resourcepacks/", "shaderpacks/"]
                .iter()
                .any(|d| rel.starts_with(d)))
}

fn is_shipped(rel: &str) -> bool {
    is_downloadable(rel)
        || (is_plain(rel)
            && ["config/", "defaultconfigs/", "kubejs/", "scripts/"]
                .iter()
                .any(|d| rel.starts_with(d)))
}

fn is_curseforge_link(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.port().is_none()
            && u.username().is_empty()
            && u.host_str().is_some_and(|h| CURSEFORGE_HOSTS.contains(&h))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (n, b) in files {
            w.start_file(*n, zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(b).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn entry() -> FriendEntry {
        FriendEntry {
            format_version: 1,
            share_id: "id".into(),
            revision: 1,
            created_unix_ms: 0.0,
            includes: Includes::default(),
            curseforge: vec![],
        }
    }

    fn with_item(path: &str, sha1: &str, url: &str, file_id: &str) -> FriendEntry {
        FriendEntry {
            curseforge: vec![CfItem {
                path: path.into(),
                sha1: sha1.into(),
                size: 1.0,
                url: url.into(),
                project_id: "238222".into(),
                file_id: file_id.into(),
                name: "JEI".into(),
            }],
            ..entry()
        }
    }

    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const LINK: &str = "https://edge.forgecdn.net/files/5101/66/x.jar";

    #[test]
    fn a_pack_without_the_entry_is_not_a_friends_file() {
        assert_eq!(read(&zip(&[("modrinth.index.json", b"{}")])).unwrap(), None);
    }

    #[test]
    fn an_entry_reads_back() {
        let e = with_item("mods/x.jar", SHA, LINK, "5101066");
        let json = serde_json::to_vec(&e).unwrap();
        assert_eq!(read(&zip(&[(ENTRY_NAME, &json)])).unwrap(), Some(e));
    }

    #[test]
    fn a_broken_entry_is_an_error_not_a_plain_pack() {
        for bad in [&b"{"[..], b"{}", br#"{"formatVersion":1}"#] {
            assert!(
                matches!(
                    read(&zip(&[(ENTRY_NAME, bad)])),
                    Err(Error::FriendFileInvalid { .. })
                ),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
    }

    #[test]
    fn a_newer_format_asks_for_a_newer_lucerna() {
        assert_eq!(
            read(&zip(&[(ENTRY_NAME, br#"{"formatVersion":2}"#)])).unwrap_err(),
            Error::FriendFileTooNew { version: 2 }
        );
    }

    #[test]
    fn an_oversized_entry_is_refused() {
        let big = vec![b' '; MAX_ENTRY_BYTES as usize + 1];
        assert!(matches!(
            read(&zip(&[(ENTRY_NAME, &big)])),
            Err(Error::FriendFileInvalid { .. })
        ));
    }

    #[test]
    fn what_a_host_writes_passes() {
        let names: Vec<String> = [
            "modrinth.index.json",
            ENTRY_NAME,
            "overrides/",
            "overrides/mods/a.jar",
            "overrides/config/sub/a.toml",
            "overrides/defaultconfigs/a.toml",
            "overrides/kubejs/startup_scripts/a.js",
            "overrides/scripts/a.zs",
            "overrides/resourcepacks/Folder/pack.mcmeta",
            "overrides/shaderpacks/a.zip",
        ]
        .map(String::from)
        .to_vec();
        validate(
            &with_item("mods/x.jar", SHA, LINK, "5101066"),
            &["mods/b.jar".into(), "resourcepacks/r.zip".into()],
            &names,
        )
        .unwrap();
    }

    #[test]
    fn refuses_what_a_host_never_writes() {
        for name in [
            "overrides/Mods/x.jar",
            "overrides/mods/sub/x.jar",
            "overrides/mods/x.txt",
            "overrides/mods/x.jar.disabled",
            "overrides/options.txt",
            "overrides/servers.dat",
            "overrides/saves/W/level.dat",
            "overrides/config/../mods/x.jar",
            "overrides/config\\a.toml",
            // Spelled past the check for the connecting mods' configs.
            "overrides/config/./e4all/profiles.json",
            "overrides/config//e4all/profiles.json",
            "client-overrides/config/a.toml",
            "server-overrides/config/a.toml",
        ] {
            assert!(
                matches!(
                    validate(&entry(), &[], &[name.into()]),
                    Err(Error::FriendFileInvalid { .. })
                ),
                "{name}"
            );
        }
    }

    #[test]
    fn a_downloaded_file_cannot_land_on_a_config() {
        for path in ["config/a.toml", "options.txt", "kubejs/a.js", "../x.jar"] {
            assert!(validate(&entry(), &[path.into()], &[]).is_err(), "{path}");
        }
    }

    #[test]
    fn one_path_twice_is_refused_whatever_its_case() {
        assert!(validate(
            &entry(),
            &["mods/A.jar".into()],
            &["overrides/mods/a.jar".into()]
        )
        .is_err());
        assert!(validate(
            &with_item("mods/x.jar", SHA, LINK, "5101066"),
            &["mods/X.jar".into()],
            &[]
        )
        .is_err());
    }

    #[test]
    fn a_curseforge_item_must_match_its_link() {
        for (path, sha, url, id) in [
            ("config/x.jar", SHA, LINK, "5101066"),
            ("mods/x.jar", "zz", LINK, "5101066"),
            ("mods/x.jar", SHA, LINK, "5101067"),
            (
                "mods/x.jar",
                SHA,
                "http://edge.forgecdn.net/files/5101/66/x.jar",
                "5101066",
            ),
            (
                "mods/x.jar",
                SHA,
                "https://edge.forgecdn.net.evil.com/files/5101/66/x.jar",
                "5101066",
            ),
            (
                "mods/x.jar",
                SHA,
                "https://edge.forgecdn.net@evil.com/files/5101/66/x.jar",
                "5101066",
            ),
        ] {
            assert!(
                validate(&with_item(path, sha, url, id), &[], &[]).is_err(),
                "{path} {url} {id}"
            );
        }
    }

    #[test]
    fn a_links_two_folders_are_one_number() {
        assert_eq!(file_id_of_link(LINK), Some(5_101_066));
        assert_eq!(
            file_id_of_link("https://edge.forgecdn.net/files/5101/366/x.jar"),
            Some(5_101_366)
        );
        for bad in [
            "https://edge.forgecdn.net/other/x.jar",
            "https://edge.forgecdn.net/files/5101/1000/x.jar",
            "nonsense",
        ] {
            assert_eq!(file_id_of_link(bad), None, "{bad}");
        }
    }
}
