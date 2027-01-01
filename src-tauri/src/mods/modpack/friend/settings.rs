//! Mod settings and scripts when a newer file arrives (spec §5.2): what the
//! friend has, what the last file brought, what the new one brings.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use sha1::{Digest, Sha1};

use crate::error::Error;
use crate::mods::modpack::friend::is_connection_config;
use crate::mods::modpack::overrides;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingStep {
    Nothing,
    TakeNew,
    KeepFriends,
    /// Both sides differ from the last file. It does not mean that somebody
    /// edited it: mods rewrite their own configs.
    Conflict,
}

/// What a settings file says, for comparing. Java stamps the current date into a
/// `.properties` file on every save, as a comment, so comments there do not count.
pub fn content_hash(rel: &str, bytes: &[u8]) -> String {
    if !rel.to_ascii_lowercase().ends_with(".properties") {
        return hex::encode(Sha1::digest(bytes));
    }
    let mut hasher = Sha1::new();
    for line in bytes.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.first() == Some(&b'#') {
            continue;
        }
        hasher.update(line);
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

/// `base`: the last file's hash for this path; `disk`: what is there now.
pub fn step(base: Option<&str>, disk: Option<&str>, new: &str) -> SettingStep {
    match disk {
        None => SettingStep::TakeNew,
        Some(disk) if disk == new => SettingStep::Nothing,
        Some(disk) if base == Some(disk) => SettingStep::TakeNew,
        Some(_) if base == Some(new) => SettingStep::KeepFriends,
        Some(_) => SettingStep::Conflict,
    }
}

/// The baseline after an update: the new file's hashes, also for settings the
/// friend kept (so an unchanged file is no conflict next time), over the old
/// ones, so a config that is dropped and later comes back can still be updated.
pub fn next_baseline(
    old: &BTreeMap<String, String>,
    shipped: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut next = old.clone();
    next.extend(shipped.iter().map(|(k, v)| (k.clone(), v.clone())));
    next
}

/// A settings file, script or folder pack that lies in the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shipped {
    /// Index of the archive entry, to read it again when it is written.
    pub index: usize,
    pub rel: String,
    /// [`content_hash`].
    pub hash: String,
}

/// The bytes of one archive entry; `None` for a folder and for a file over the
/// per-file cap, which an import leaves out too. The declared size is a claim,
/// so the cap is held against what is read.
pub(crate) fn read_entry(
    zip: &mut zip::ZipArchive<Cursor<&[u8]>>,
    index: usize,
) -> Result<Option<Vec<u8>>, Error> {
    let broken = |details: String| Error::ModpackInvalidArchive { details };
    let entry = zip.by_index(index).map_err(|e| broken(e.to_string()))?;
    if entry.is_dir() || entry.size() > overrides::PER_FILE_CAP {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    entry
        .take(overrides::PER_FILE_CAP + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| broken(e.to_string()))?;
    Ok((bytes.len() as u64 <= overrides::PER_FILE_CAP).then_some(bytes))
}

/// A host refuses to save such a file, so it was made by something else.
pub(crate) fn too_much(rel: &str) -> Error {
    Error::FriendFileInvalid {
        entry: rel.to_string(),
        details: "more than 2 GB lies in the file".into(),
    }
}

/// Every file of a friend's archive that the pack record does not list one by
/// one: exactly what `overrides::extract` writes besides jars and zipped packs.
pub fn shipped(archive: &[u8]) -> Result<Vec<Shipped>, Error> {
    shipped_within(archive, overrides::AGGREGATE_CAP)
}

/// `cap`: how much these files may come to, unpacked.
pub(crate) fn shipped_within(archive: &[u8], cap: u64) -> Result<Vec<Shipped>, Error> {
    let mut zip = overrides::open_archive(archive)?;
    let mut out = Vec::new();
    let mut total = 0_u64;
    for (index, rel) in overrides::work_list(&mut zip)? {
        if overrides::is_tracked_bundled_path(&rel) || is_connection_config(&rel) {
            continue;
        }
        let Some(bytes) = read_entry(&mut zip, index)? else {
            continue;
        };
        total = total.saturating_add(bytes.len() as u64);
        if total > cap {
            return Err(too_much(&rel));
        }
        let hash = content_hash(&rel, &bytes);
        out.push(Shipped { index, rel, hash });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_shipped_besides_jars_and_zipped_packs() {
        use std::io::Write;
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in [
            ("modrinth.index.json", "{}"),
            ("overrides/mods/own.jar", "own"),
            ("overrides/resourcepacks/r.zip", "r"),
            ("overrides/config/a.toml", "a"),
            ("overrides/config/e4mc.toml", "secret"),
            ("overrides/resourcepacks/Folder/pack.mcmeta", "p"),
        ] {
            w.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(body.as_bytes()).unwrap();
        }
        let bytes = w.finish().unwrap().into_inner();
        let got = shipped(&bytes).unwrap();
        assert_eq!(
            got,
            vec![
                Shipped {
                    index: 3,
                    rel: "config/a.toml".into(),
                    hash: content_hash("config/a.toml", b"a"),
                },
                Shipped {
                    index: 5,
                    rel: "resourcepacks/Folder/pack.mcmeta".into(),
                    hash: content_hash("resourcepacks/Folder/pack.mcmeta", b"p"),
                },
            ]
        );
    }

    #[test]
    fn every_row_of_the_table() {
        use SettingStep::*;
        for (base, disk, new, want) in [
            (Some("a"), Some("b"), "b", Nothing),
            (Some("a"), None, "b", TakeNew),
            (None, None, "b", TakeNew),
            (Some("a"), Some("a"), "b", TakeNew),
            (Some("a"), Some("c"), "a", KeepFriends),
            (Some("a"), Some("c"), "b", Conflict),
            (None, Some("c"), "b", Conflict),
        ] {
            assert_eq!(step(base, disk, new), want, "{base:?} {disk:?} {new}");
        }
    }

    #[test]
    fn the_date_in_a_properties_file_does_not_count() {
        assert_eq!(
            content_hash("config/iris.properties", b"#Thu Jan 1\na=1\n"),
            content_hash("config/iris.properties", b"#Fri Jan 2\r\na=1\r\n")
        );
        assert_ne!(
            content_hash("config/iris.properties", b"a=1\n"),
            content_hash("config/iris.properties", b"a=2\n")
        );
        assert_ne!(
            content_hash("config/a.toml", b"#x\na=1\n"),
            content_hash("config/a.toml", b"#y\na=1\n")
        );
    }

    #[test]
    fn a_dropped_config_keeps_its_baseline() {
        let m = |v: &[(&str, &str)]| -> BTreeMap<String, String> {
            v.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect()
        };
        assert_eq!(
            next_baseline(&m(&[("a", "1"), ("b", "1")]), &m(&[("b", "2")])),
            m(&[("a", "1"), ("b", "2")])
        );
    }
}
