//! `file-access.json`: every access entry Lucerna added and has not removed
//! yet. Written BEFORE the change it describes, so a crash in between leaves a
//! line too many, never an entry nobody knows about. Removal works from this
//! list, not from today's paths: a moved data folder or an instance deleted in
//! Explorer leaves entries only the record still names.
//!
//! It lies in Lucerna's folder in the user's profile, which no limited game
//! can open.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::plan::GrantKind;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recorded {
    pub path: PathBuf,
    pub kind: GrantKind,
    /// The instance it was made for; `None` when all protected ones share it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<String>,
    /// The access list before the change, where inheritance was cut: it says
    /// which entries came from the parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
    /// The user was given full control here so that the label could be set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub user_full: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    v: u32,
    pub entries: Vec<Recorded>,
}

impl Default for Record {
    fn default() -> Self {
        Self {
            v: 1,
            entries: vec![],
        }
    }
}

impl Record {
    /// An absent file is an empty record. Anything that cannot be read, or was
    /// written by a later version, is an error: never "nothing was changed".
    pub fn read(path: &Path) -> Result<Self, String> {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.to_string()),
        };
        let record: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if record.v != 1 {
            return Err(format!("version {} is not known", record.v));
        }
        Ok(record)
    }

    pub fn write(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        crate::atomic_file::replace(path, &bytes).map_err(|(_, e)| e.to_string())
    }

    /// May a limited game change this file? A Java in such a place must not run
    /// with the launcher's rights, and the version check does run it.
    pub fn game_may_change(&self, path: &Path) -> bool {
        self.entries.iter().any(|e| {
            matches!(
                e.kind,
                GrantKind::Writable | GrantKind::LoaderCache | GrantKind::FolderWrite
            ) && (super::folders::within(path, &e.path)
                    // The data folder may be reached through a link too.
                    || std::fs::canonicalize(&e.path)
                        .is_ok_and(|real| super::folders::within(path, &real)))
        })
    }

    /// An instance folder got another name; the entries moved with it.
    pub fn rebase(&mut self, from: &Path, to: &Path) {
        for e in &mut self.entries {
            if let Ok(rest) = e.path.strip_prefix(from) {
                e.path = to.join(rest);
            }
        }
    }

    pub fn position(&self, path: &Path, kind: GrantKind, uid: Option<&str>) -> Option<usize> {
        self.entries.iter().position(|e| {
            e.kind == kind && e.uid.as_deref() == uid && super::folders::same(&e.path, path)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_is_empty_and_damaged_is_an_error() {
        let d = tempfile::TempDir::new().unwrap();
        let f = d.path().join("file-access.json");
        assert_eq!(Record::read(&f).unwrap(), Record::default());
        for bad in ["", "{", r#"{"v":2,"entries":[]}"#, "[]"] {
            std::fs::write(&f, bad).unwrap();
            assert!(Record::read(&f).is_err(), "{bad:?}");
        }
    }

    fn with(path: &str, kind: GrantKind) -> Record {
        let mut r = Record::default();
        r.entries.push(Recorded {
            path: path.into(),
            kind,
            uid: Some("u".into()),
            original: None,
            user_full: false,
        });
        r
    }

    #[test]
    fn java_where_a_limited_game_may_write_is_seen() {
        let r = with("/i/.minecraft", GrantKind::Writable);
        assert!(r.game_may_change("/i/.minecraft/j/bin/java.exe".as_ref()));
        assert!(!r.game_may_change("/i/natives/java.exe".as_ref()));
        let r = with("/tools", GrantKind::FolderRead);
        assert!(!r.game_may_change("/tools/java.exe".as_ref()));
    }

    #[test]
    fn a_renamed_instance_keeps_its_entries() {
        let mut r = with("/is/old/.minecraft", GrantKind::Writable);
        r.entries
            .extend(with("/is/older", GrantKind::Writable).entries);
        r.rebase("/is/old".as_ref(), "/is/new".as_ref());
        assert_eq!(r.entries[0].path, Path::new("/is/new/.minecraft"));
        assert_eq!(r.entries[1].path, Path::new("/is/older"));
    }

    #[test]
    fn survives_a_round_trip() {
        let d = tempfile::TempDir::new().unwrap();
        let f = d.path().join("sub/file-access.json");
        let mut r = Record::default();
        r.entries.push(Recorded {
            path: "C:\\a".into(),
            kind: GrantKind::Mods,
            uid: Some("u".into()),
            original: Some("D:AI".into()),
            user_full: true,
        });
        r.write(&f).unwrap();
        assert_eq!(Record::read(&f).unwrap(), r);
    }
}
