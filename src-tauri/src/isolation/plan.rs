//! Which folder gets which access: the whole policy, as data. Pure, so the
//! rules can be read and tested without Windows; `apply` turns each
//! [`GrantKind`] into entries.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use specta::Type;

/// A folder outside the instance the user opened to its mods.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct AllowedFolder {
    pub path: String,
    /// `false`: read only.
    #[serde(default)]
    pub write: bool,
}

/// An instance's choice, kept in its `instance.json`. Absent: no limit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct FileAccess {
    #[serde(default)]
    pub folders: Vec<AllowedFolder>,
}

/// The record's name in Lucerna's folder in the profile.
pub const RECORD_FILE: &str = "file-access.json";
/// Holds the file every start proves the game cannot read.
pub const CANARY_DIR: &str = "file-access-check";

/// In `mods/`: what Sinytra Connector made of the Fabric mods, ready to run.
pub const CONNECTOR_CACHE: &str = ".connector";

/// Where things are for one protected instance.
#[derive(Debug, Clone)]
pub struct Layout {
    pub data_root: PathBuf,
    /// Lucerna's own folder in the user's profile, wherever the data is.
    pub launcher_dir: PathBuf,
    pub instance_dir: PathBuf,
    /// The folder the game runs in: the instance's `.minecraft`, or the
    /// temporary copy of a test launch (`crate::bisect`).
    pub game_dir: PathBuf,
    pub uid: String,
    pub folders: Vec<AllowedFolder>,
}

impl Layout {
    pub fn minecraft(&self) -> PathBuf {
        self.game_dir.clone()
    }
    pub fn mods(&self) -> PathBuf {
        self.minecraft().join("mods")
    }
    /// Where loaders keep mods they converted, ready to run.
    pub fn loader_caches(&self) -> [PathBuf; 3] {
        [
            self.minecraft().join(".fabric"),
            self.connector_cache(),
            // Connector 2.
            self.minecraft().join(".cache").join("connector"),
        ]
    }
    /// The Fabric mods Sinytra Connector 1 converted. It knows no other place.
    pub fn connector_cache(&self) -> PathBuf {
        self.mods().join(CONNECTOR_CACHE)
    }
    pub fn natives(&self) -> PathBuf {
        self.instance_dir.join("natives")
    }
    /// The game's own home, temp and skin folders.
    pub fn isolated(&self) -> PathBuf {
        self.instance_dir.join("isolated")
    }
    pub fn home(&self) -> PathBuf {
        self.isolated().join("home")
    }
    pub fn tmp(&self) -> PathBuf {
        self.isolated().join("tmp")
    }
    pub fn assets(&self) -> PathBuf {
        self.isolated().join("assets")
    }
    pub fn java_security(&self) -> PathBuf {
        self.isolated().join("java.security")
    }
    pub fn jvm_args(&self) -> PathBuf {
        self.instance_dir.join("jvm-args.txt")
    }
    pub fn record(&self) -> PathBuf {
        self.launcher_dir.join(RECORD_FILE)
    }
    /// Holds the file every start proves the game cannot read. A folder of its
    /// own, so that no entry of ours reaches it: it stands for the profile.
    pub fn canary_dir(&self) -> PathBuf {
        self.launcher_dir.join(CANARY_DIR)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantKind {
    /// The data folder itself: its names may be listed, the files directly in
    /// it (account, settings) are denied.
    DataRoot,
    /// Denied with everything in it.
    Closed,
    /// Shared game files: read.
    SharedRead,
    /// List the names in this one folder. Java asks for it on every parent of
    /// a path it resolves.
    ListOnly,
    /// The mods: read, and every change denied.
    Mods,
    /// The game folder: changeable, itself not removable.
    Writable,
    /// A loader's cache inside `mods`: as [`Self::Writable`], where it is there.
    LoaderCache,
    /// One file: read.
    ReadFile,
    /// The user's folder: read.
    FolderRead,
    /// The user's folder: changeable.
    FolderWrite,
}

impl GrantKind {
    /// Shared by all protected instances, kept until the last one is off.
    pub fn is_shared(self) -> bool {
        matches!(
            self,
            Self::DataRoot | Self::Closed | Self::SharedRead | Self::ListOnly
        )
    }
    /// The folder is made when it is not there yet.
    pub fn creates(self) -> bool {
        !matches!(
            self,
            Self::Closed
                | Self::LoaderCache
                | Self::ReadFile
                | Self::FolderRead
                | Self::FolderWrite
                | Self::ListOnly
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub path: PathBuf,
    pub kind: GrantKind,
}

/// Everything one protected instance needs, in the order it must be written:
/// what is closed first, `mods` before the folder around it. [`GrantKind::ListOnly`]
/// is not here: which parents need it depends on what Windows already allows.
pub fn plan(l: &Layout) -> Vec<Grant> {
    use GrantKind::*;
    let root = |name: &str| l.data_root.join(name);
    let mut out = vec![
        (l.data_root.clone(), DataRoot),
        (root("servers"), Closed),
        (root("webview"), Closed),
        (root("logs"), Closed),
        (root("libraries"), SharedRead),
        (root("assets"), SharedRead),
        (root("versions"), SharedRead),
        (root("jres"), SharedRead),
        (l.mods(), Mods),
        (l.connector_cache(), LoaderCache),
        (l.minecraft(), Writable),
        (l.natives(), Writable),
        (l.home(), Writable),
        (l.tmp(), Writable),
        (l.assets().join("skins"), Writable),
        (l.jvm_args(), ReadFile),
        (l.java_security(), ReadFile),
    ];
    out.extend(l.folders.iter().map(|f| {
        let kind = if f.write { FolderWrite } else { FolderRead };
        (PathBuf::from(&f.path), kind)
    }));
    out.into_iter()
        .map(|(path, kind)| Grant { path, kind })
        .collect()
}

/// Does a protected instance still need this recorded entry? `protected` are
/// all instances with the limit on, where they are now.
pub fn still_wanted(entry: &super::record::Recorded, protected: &[Layout]) -> bool {
    use super::folders::{same, within};
    // A test launch runs in a copy made for it. Whether it still does is not
    // known here, so its entries stay until the limit is turned off.
    let copy = |l: &Layout| l.instance_dir.join("lucerna").join("bisect").join("mc");
    protected
        .iter()
        .filter(|l| entry.uid.as_ref().is_none_or(|uid| *uid == l.uid))
        .any(|l| match entry.kind {
            // Parents of a custom Java go too: the next start opens them again.
            GrantKind::ListOnly => {
                within(&copy(l), &entry.path)
                    || l.folders
                        .iter()
                        .any(|f| within(std::path::Path::new(&f.path), &entry.path))
            }
            kind => {
                (entry.uid.is_some() && within(&entry.path, &copy(l)))
                    || plan(l)
                        .iter()
                        .any(|g| g.kind == kind && same(&g.path, &entry.path))
            }
        })
}

/// Instances whose file could not be read: nobody can say what they need.
/// `known`: the identities of all that could be read, limited or not.
pub fn may_be_wanted(entry: &super::record::Recorded, known: &[String]) -> bool {
    entry.uid.as_ref().is_none_or(|uid| !known.contains(uid))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn layout(root: &std::path::Path) -> Layout {
        Layout {
            data_root: root.join("data"),
            launcher_dir: root.join("profile/com.lucerna.app"),
            instance_dir: root.join("data/instances/pack"),
            game_dir: root.join("data/instances/pack/.minecraft"),
            uid: "3f0e".into(),
            folders: vec![],
        }
    }

    // `instance.json` holds the JVM arguments and the switch itself: a game
    // that could write it would be free at the next start.
    #[test]
    fn the_instance_folder_itself_is_never_opened() {
        let mut l = layout(std::path::Path::new("/r"));
        l.folders.push(AllowedFolder {
            path: "/x".into(),
            write: true,
        });
        let json = l.instance_dir.join("instance.json");
        for g in plan(&l) {
            assert!(
                g.kind == GrantKind::DataRoot || !json.starts_with(&g.path),
                "{g:?} covers instance.json"
            );
        }
    }

    #[test]
    fn mods_are_closed_before_the_folder_around_them_opens() {
        let l = layout(std::path::Path::new("/r"));
        let at = |p: &PathBuf| plan(&l).iter().position(|g| &g.path == p).unwrap();
        assert!(at(&l.mods()) < at(&l.minecraft()));
    }

    fn recorded(
        path: PathBuf,
        kind: GrantKind,
        uid: Option<&str>,
    ) -> super::super::record::Recorded {
        super::super::record::Recorded {
            path,
            kind,
            uid: uid.map(str::to_string),
            original: None,
            user_full: false,
        }
    }

    #[test]
    fn an_entry_goes_with_the_last_instance_that_needs_it() {
        let l = layout(std::path::Path::new("/r"));
        let on = [l.clone()];
        let mine = recorded(l.minecraft(), GrantKind::Writable, Some("3f0e"));
        let shared = recorded(l.data_root.join("libraries"), GrantKind::SharedRead, None);
        let parent = recorded("/r".into(), GrantKind::ListOnly, None);
        for e in [&mine, &shared, &parent] {
            assert!(still_wanted(e, &on), "{e:?}");
            assert!(!still_wanted(e, &[]), "{e:?}");
        }
        // The data folder moved, or the folder was renamed in Explorer.
        let mut moved = l.clone();
        moved.data_root = "/new".into();
        moved.instance_dir = "/new/instances/pack".into();
        moved.game_dir = "/new/instances/pack/.minecraft".into();
        for e in [&mine, &shared, &parent] {
            assert!(!still_wanted(e, std::slice::from_ref(&moved)), "{e:?}");
        }
        // Another instance's entry on the same folder is not this one's.
        let other = recorded(l.minecraft(), GrantKind::Writable, Some("ffff"));
        assert!(!still_wanted(&other, &on));
    }

    #[test]
    fn user_folders_are_read_only_unless_asked() {
        let mut l = layout(std::path::Path::new("/r"));
        let f: AllowedFolder = serde_json::from_str(r#"{"path":"/a"}"#).unwrap();
        l.folders = vec![
            f,
            AllowedFolder {
                path: "/b".into(),
                write: true,
            },
        ];
        let kinds: Vec<_> = plan(&l).into_iter().rev().take(2).map(|g| g.kind).collect();
        assert_eq!(kinds, [GrantKind::FolderWrite, GrantKind::FolderRead]);
    }
}
