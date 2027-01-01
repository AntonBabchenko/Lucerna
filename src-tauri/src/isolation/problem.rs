//! Why a game with limited file access was not started, or the limit not
//! turned on. Typed: the UI words every case itself.

use serde::Serialize;
use specta::Type;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IsolationProblem {
    /// Only Windows has this. An instance moved here from Windows still asks
    /// for it, and is not started without it.
    UnsupportedOs,
    /// exFAT, FAT32, some network drives: no access rights to set.
    DiskWithoutRights {
        path: String,
    },
    /// Rights could not be written or read here. `details` is the raw cause.
    CannotApply {
        path: String,
        details: String,
    },
    /// Everything was applied and the limited game could still do something it
    /// must not. `links`: it could plant a link, which Windows' Developer Mode
    /// allows.
    NotEffective {
        links: bool,
    },
    /// A linked folder of the instance leads to a place that is not allowed.
    LinkedFolder {
        folder: String,
        target: String,
    },
    /// The `mods` folder itself is a link. It cannot be kept closed: the game
    /// could replace the link.
    ModsLinked {
        target: String,
    },
    /// The limited game could not read the Java it should run on.
    JavaUnreadable {
        path: String,
    },
    /// A Java in a folder a limited game may change: running it with the
    /// launcher's rights would undo the limit.
    JavaInGameFolder {
        path: String,
    },
    /// The list of earlier changes cannot be read, so they could not be undone.
    RecordUnreadable {
        path: String,
        details: String,
    },
    FolderRefused {
        path: String,
        reason: FolderRefusal,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum FolderRefusal {
    NotAFolder,
    DriveRoot,
    Profile,
    AppData,
    System,
    LauncherData,
    ContainsProtected,
    AlreadyListed,
}
