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

/// Where things are for one protected instance.
#[derive(Debug, Clone)]
pub struct Layout {
    pub data_root: PathBuf,
    /// Lucerna's own folder in the user's profile, wherever the data is.
    pub launcher_dir: PathBuf,
    pub instance_dir: PathBuf,
    pub uid: String,
    pub folders: Vec<AllowedFolder>,
}

impl Layout {
    pub fn minecraft(&self) -> PathBuf {
        self.instance_dir.join(".minecraft")
    }
    pub fn mods(&self) -> PathBuf {
        self.minecraft().join("mods")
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
        self.launcher_dir.join("file-access.json")
    }
    /// Holds the file every start proves the game cannot read. A folder of its
    /// own, so that no entry of ours reaches it: it stands for the profile.
    pub fn canary_dir(&self) -> PathBuf {
        self.launcher_dir.join("file-access-check")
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
            Self::Closed | Self::ReadFile | Self::FolderRead | Self::FolderWrite | Self::ListOnly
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
    protected
        .iter()
        .filter(|l| entry.uid.as_ref().is_none_or(|uid| *uid == l.uid))
        .any(|l| match entry.kind {
            // Parents of a custom Java go too: the next start opens them again.
            GrantKind::ListOnly => {
                within(&l.instance_dir, &entry.path)
                    || l.folders
                        .iter()
                        .any(|f| within(std::path::Path::new(&f.path), &entry.path))
            }
            kind => plan(l)
                .iter()
                .any(|g| g.kind == kind && same(&g.path, &entry.path)),
        })
}

/// A Java in a place a limited game may change must not run with the
/// launcher's rights (the version check does).
pub fn game_may_change(path: &std::path::Path, protected: &[Layout]) -> bool {
    protected.iter().flat_map(plan).any(|g| {
        matches!(g.kind, GrantKind::Writable | GrantKind::FolderWrite)
            && super::folders::within(path, &g.path)
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn layout(root: &std::path::Path) -> Layout {
        Layout {
            data_root: root.join("data"),
            launcher_dir: root.join("profile/com.lucerna.app"),
            instance_dir: root.join("data/instances/pack"),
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
        for e in [&mine, &shared, &parent] {
            assert!(!still_wanted(e, std::slice::from_ref(&moved)), "{e:?}");
        }
        // Another instance's entry on the same folder is not this one's.
        let other = recorded(l.minecraft(), GrantKind::Writable, Some("ffff"));
        assert!(!still_wanted(&other, &on));
    }

    #[test]
    fn java_inside_the_game_folder_is_seen() {
        let mut l = layout(std::path::Path::new("/r"));
        l.folders = vec![AllowedFolder {
            path: "/tools".into(),
            write: true,
        }];
        let on = [l.clone()];
        assert!(game_may_change(&l.minecraft().join("j/bin/java.exe"), &on));
        assert!(game_may_change("/tools/j/java.exe".as_ref(), &on));
        assert!(!game_may_change(&l.data_root.join("jres/x/java.exe"), &on));
        assert!(!game_may_change(&l.minecraft().join("j"), &[]));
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
