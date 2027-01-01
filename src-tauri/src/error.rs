//! Top-level error enum. Every fallible function in the launcher returns
//! `Result<T>` (alias for `std::result::Result<T, Error>`).
//!
//! `Error` derives `Serialize` + `specta::Type` so each variant crosses
//! the IPC boundary with its context intact — the UI gets typed errors,
//! not strings.

use serde::Serialize;
use specta::Type;
use thiserror::Error as ThisError;

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ModsAuthKind {
    Missing,
    Invalid,
}

/// Which step needed Lucerna's Java runtime when it could not be obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum JreStage {
    /// The game itself — a Java chosen on this computer can run it instead.
    GameRuntime,
    /// A Forge/NeoForge install processor. Those write the shared libraries
    /// cache and their output is not checksummed, so only Lucerna's runtime
    /// runs them.
    InstallerTools,
}

/// Why Lucerna's runtime could not be obtained. Typed so the UI can say it in
/// the user's language.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JreUnavailableReason {
    /// It is not on disk and fetching it failed. `cause` is that failure,
    /// typed, so the UI words it by its own rules (a network failure names the
    /// site and the reason) instead of showing its English `Display`.
    Download { cause: Box<Error> },
    /// Mojang publishes no runtime for this system.
    UnsupportedPlatform { os: String, arch: String },
    /// Mojang's runtime list has no such component for this system.
    UnknownComponent { id: String },
}

/// Why a file the user picked is not a usable datapack. A typed reason rather
/// than a message, so the UI can localise it — the launcher ships in English
/// and Russian and a hand-written English sentence inside a `clean` error would
/// reach a Russian user untranslated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum DatapackRejection {
    /// The picked file is not a `.zip` (and is not a folder).
    NotAZip,
    /// Valid pack, wrong kind: it has a top-level `assets/` tree.
    IsAResourcePack,
    /// No `pack.mcmeta`, or no `data/` tree.
    NotAPack,
}

// Carried by `Error::WorldMigrateInstanceRunning`. A typed role rather than a
// string for the same reason as `DatapackRejection`: the UI renders it through
// a translated word, never the enum name. `Deserialize` is derived because the
// migration IPC types in `worlds::migrate` reuse it.
/// Which side of a world migration an instance is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum MigrationRole {
    Source,
    Target,
}

// Carried by `Error::TransferInstanceBusy`; rendered through a translated word.
/// Which side of a mod-data copy an instance is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum TransferRole {
    Source,
    Target,
}

/// What the OS keyring was asked to do when it failed. Crosses the wire as
/// a bare token so the frontend picks a headline per op.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum KeyringOp {
    Read,
    Write,
    Delete,
}

/// Why a network exchange failed, typed so the UI can say it honestly: a site
/// that answered 503 is not "check your internet connection". Produced only by
/// `network::failure` (which writes the cause chain to the launcher log) and
/// `Error::http_status`; `Other` only by `network::failure`, because the UI
/// sends the user to Logs for it (`structural_network_failure_other.rs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NetworkFailure {
    /// Could not connect: name lookup, refused, no route.
    Unreachable,
    /// No answer in time, while connecting or reading.
    Timeout,
    /// The secure connection could not be set up.
    Tls,
    /// The connection dropped while the answer was being read.
    Interrupted,
    /// The site answered with a non-2xx status.
    HttpStatus { status: u16 },
    /// The site answered, but the body could not be read as what was asked for.
    BadResponse,
    /// Not recognised; the cause chain is in the launcher log.
    Other,
}

// `PartialEq` because per-world report types carry an `Error` of their own
// (`datapacks::WorldMigration::Failed`) and are compared whole in tests.
#[derive(Debug, Clone, PartialEq, ThisError, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Error {
    /// `details` is the whole cause chain, for the log; the UI words `failure`
    /// and never renders `details`.
    #[error("Network error fetching {url}: {details}")]
    Network {
        url: String,
        failure: NetworkFailure,
        details: String,
    },

    #[error("Refused a request to a host that is not on the allowlist: {url}")]
    HostNotAllowed { url: String },

    /// A user-consented outbound channel was used while its Settings
    /// permission is off. `channel` is the stable channel id (e.g.
    /// `"server_ping"`) so the UI can name the setting to turn on.
    #[error("Consented channel '{channel}' is turned off in settings")]
    ConsentedChannelDisabled { channel: String },

    #[error("Update check failed: {details}")]
    UpdateCheckFailed { details: String },

    #[error("Update verification failed: {details}")]
    UpdateVerificationFailed { details: String },

    #[error("Update install failed: {details}")]
    UpdateInstallFailed { details: String },

    /// The update was refused because Lucerna would have to close while a
    /// game, a server or an operation is running — or it could not tell.
    /// Never "confirm and kill": the user closes what runs, then retries.
    #[error("Update refused: {block:?}")]
    UpdateBlocked {
        block: crate::data_root::blockers::RestartBlock,
    },

    /// The OS keyring could not do what was asked. `details` is the keyring
    /// crate's own text and DOES carry the wrapped platform error, so the
    /// frontend classes this opaque: a headline per `op`, the tail
    /// truncated, Logs as the way in. Absence is never this — the helpers in
    /// `accounts::keychain` turn `NoEntry` into `Ok(None)` before it can be.
    #[error("keyring {op:?} failed: {details}")]
    Keyring { op: KeyringOp, details: String },

    #[error("Hash mismatch for {path}: expected {expected}, got {got}")]
    HashMismatch {
        path: String,
        expected: String,
        got: String,
    },

    #[error("Java spawn failed: {details}")]
    JavaSpawn { details: String },

    /// A Java the user chose — for an instance, a server, or in Settings for
    /// a Java major — cannot run this game, or could not be checked. Never
    /// answered by launching Lucerna's own Java instead (CLAUDE.md, Fallback
    /// discipline). `origin` says which setting to fix; `reason` is typed so
    /// the UI can say it in the user's language.
    #[error("the chosen Java cannot be used: {path}")]
    JavaUnusable {
        path: String,
        origin: crate::java::JavaOrigin,
        reason: crate::java::JavaUnusableReason,
    },

    /// A game with limited file access was not started, or the limit could not
    /// be changed (`isolation`). Never answered by a start without the limit.
    #[error("limited file access: {problem:?}")]
    Isolation {
        problem: crate::isolation::IsolationProblem,
    },

    /// A launch whose Java defers to Settings could not read Settings, so it
    /// cannot tell which Java to use. A refusal, never "no default".
    #[error("could not read Lucerna's settings to choose a Java: {details}")]
    JavaSettingsUnreadable { details: String },

    /// Lucerna's runtime for this version is not on disk — the shared version
    /// was installed for an instance that uses its own Java. The UI offers to
    /// download it; launch never downloads it silently.
    #[error("Lucerna's Java runtime {component} is not installed")]
    ManagedJavaMissing { component: String },

    /// The vanilla client jar a launch derives its named version jar from
    /// (spec 2026-10-16 §3.2) is absent (`missing`) or does not match the
    /// checksum Mojang publishes for it. Repair re-downloads it.
    #[error("Minecraft {mc_version} client jar is missing or damaged")]
    ClientJarInvalid { mc_version: String, missing: bool },

    /// Lucerna's runtime for this version could not be obtained. `stage`
    /// says whether the game itself needs it (a Java on this computer can stand
    /// in) or a Forge/NeoForge install step does (it cannot).
    #[error("Lucerna's Java runtime {component} is unavailable")]
    JreUnavailable {
        component: String,
        major: u32,
        stage: JreStage,
        reason: JreUnavailableReason,
    },

    #[error("instance {instance_id} is already running")]
    AlreadyRunning { instance_id: String },

    #[error("Account not set — enter your name first")]
    AccountNotSet,

    #[error("an instance operation is already in progress or the game is running")]
    InstanceBusy,

    #[error("Invalid server address '{address}': {reason}")]
    QuickPlayAddressInvalid { address: String, reason: String },

    #[error("Microsoft sign-in cancelled")]
    AuthCancelled,

    #[error("Microsoft auth failed at {stage}: {details}")]
    AuthFailed { stage: String, details: String },

    /// Microsoft no longer accepts the account's saved sign-in: the token
    /// endpoint answered `invalid_grant` / `interaction_required`, or no refresh
    /// token is stored. Only signing in again renews it — unlike `AuthFailed`,
    /// which also covers Microsoft being down.
    #[error("Microsoft no longer accepts the saved sign-in; sign in again")]
    MicrosoftSignInExpired,

    #[error("This Microsoft account does not own Minecraft")]
    NoMinecraftProfile,

    #[error("Skin image is invalid: {details}")]
    CosmeticImageInvalid { details: String },

    #[error("Skin library: {details}")]
    SkinLibrary { details: String },

    /// A file is not a theme Lucerna can use; `problem` says why.
    #[error("Not a usable theme: {problem:?}")]
    ThemeInvalid {
        problem: crate::themes::format::ThemeProblem,
    },

    #[error("Theme {id} not found")]
    ThemeNotFound { id: String },

    #[error("Microsoft has not yet approved this launcher's app registration")]
    AuthPendingApproval,

    #[error("Version {id} not found in manifest")]
    UnknownVersion { id: String },

    #[error("{loader} does not support Minecraft {mc_version}")]
    LoaderUnavailable { loader: String, mc_version: String },

    #[error(
        "Lucerna does not install {loader} builds for Minecraft snapshots such as {mc_version}"
    )]
    LoaderBuildsNotOffered { loader: String, mc_version: String },

    #[error("Could not read the {loader} version list for Minecraft {mc_version}: it contains versions Lucerna does not recognise")]
    LoaderVersionsUnreadable { loader: String, mc_version: String },

    #[error("Unsupported platform: {os}/{arch}")]
    UnsupportedPlatform { os: String, arch: String },

    #[error("IO error at {path}: {details}")]
    Io { path: String, details: String },

    #[error("Cannot delete the last instance — at least one must remain")]
    LastInstance,

    #[error("Active instance has no Minecraft version selected — pick one first")]
    NoVersionSelected,

    #[error("Instance {id} not found")]
    InstanceNotFound { id: String },

    #[error("Instance {id} was not imported from another launcher")]
    ImportNoProvenance { id: String },

    #[error("The original source folder no longer exists: {path}")]
    ImportSourceMissing { path: String },

    #[error("Forge promotions info unavailable for {flavor}")]
    ForgePromotionsUnavailable { flavor: String },

    #[error("Forge maven-metadata.xml could not be parsed: {details}")]
    ForgeMavenMetadataParseFailed { details: String },

    #[error("No Forge build exists for Minecraft {mc} (tried {fv})")]
    ForgeNoBuildFor { mc: String, fv: String },

    #[error("Forge installer for {mc}-{fv} is corrupted: {details}")]
    ForgeInstallerCorrupted {
        mc: String,
        fv: String,
        details: String,
    },

    /// The site publishes no SHA-1 sidecar for this installer, so it cannot be
    /// verified and is refused (no trust on first use). Not
    /// `ForgeInstallerCorrupted`: nothing is known to be wrong with the file.
    #[error("Forge installer for {mc}-{fv} cannot be verified: no SHA-1 is published")]
    ForgeInstallerUnverifiable { mc: String, fv: String },

    #[error("This Forge version uses an unsupported processor: {coord}")]
    ForgeUnsupportedProcessor { coord: String },

    #[error("Forge installation failed during {processor}: {details}")]
    ForgePatcherFailed { processor: String, details: String },

    /// A Forge/NeoForge install processor produced an output whose SHA-1 is not
    /// the one `install_profile.json` declares (spec 2026-10-16 §5.1). The bad
    /// file has been deleted. `details` names the file and both checksums.
    #[error(
        "Forge installation step {processor} produced a file with the wrong checksum: {details}"
    )]
    ForgeProcessorOutputMismatch { processor: String, details: String },

    #[error("Mappings for Minecraft {mc} are unavailable")]
    ForgeMappingsMissing { mc: String },

    #[error("Instance name cannot be empty")]
    InstanceNameEmpty,

    #[error("Instance name is too long: {actual} characters (max {max})")]
    InstanceNameTooLong { max: u32, actual: u32 },

    /// The proposed folder name reduced to nothing once normalised to ASCII.
    #[error("That name leaves no usable folder name")]
    InstanceDirNameEmpty,

    /// Another directory already occupies that name.
    #[error("A folder named '{name}' already exists")]
    InstanceDirNameTaken { name: String },

    /// A Windows reserved device name (CON, PRN, LPT1, …).
    #[error("'{name}' is a name Windows reserves for devices")]
    InstanceDirNameReserved { name: String },

    /// The directory could not be renamed because something holds it open.
    ///
    /// On Windows this arrives as `ERROR_ACCESS_DENIED`, and the everyday cause
    /// is an Explorer window sitting in the folder or one of its descendants —
    /// a handle on any descendant blocks renaming the ancestor. Carries the
    /// SOURCE directory name: the lock is on the folder being moved, not on the
    /// destination, and reporting the destination sent the first user who hit
    /// this looking at a path that did not exist yet.
    #[error("folder '{name}' is open in another program")]
    InstanceDirLocked { name: String },

    /// The path cannot be expressed in the system ANSI code page, so the JVM
    /// would receive it with `?` substituted and die on `InvalidPathException`
    /// before Minecraft starts.
    ///
    /// `data_root` separates the two remedies: renaming the instance folder
    /// fixes one, and only relocating the data root fixes the other. The UI
    /// shows a different message and a different action for each.
    #[error("This path cannot be read by Java on this system")]
    PathNotLaunchable { data_root: bool },

    #[error("Offline account name '{name}' is not valid for Minecraft (reason: {reason:?})")]
    OfflineNameInvalid {
        name: String,
        reason: crate::accounts::offline_name::OfflineNameRejection,
    },

    #[error("Network error talking to {url}: {details}")]
    ModsNetwork {
        url: String,
        failure: NetworkFailure,
        details: String,
    },

    #[error("CurseForge appears unreachable (network or region block) at {url}")]
    ModsPlatformUnreachable { url: String },

    #[error("Mod platform auth: {kind:?}")]
    ModsPlatformAuth {
        // Rust field stays `kind` per spec; serialized as `kind_detail`
        // to avoid colliding with the enum's serde `tag = "kind"`.
        #[serde(rename = "kind_detail")]
        kind: ModsAuthKind,
    },

    #[error("Mod {project_id} on {platform}: distribution disabled by author")]
    ModsDistributionDisabled {
        // Rust field renamed from `source` to `platform` because thiserror v2
        // treats fields named `source` as `Error::source()`; on the wire and
        // in TS bindings we keep `source` via serde rename.
        #[serde(rename = "source")]
        platform: String,
        project_id: String,
    },

    #[error("Mod project not found on {platform}")]
    ModsNotFound {
        #[serde(rename = "source")]
        platform: String,
    },

    /// The build EXISTS on the platform, but the platform does not list it for
    /// this instance's Minecraft + loader. Deliberately not `ModsNotFound`:
    /// «absent from the platform» and «present, but not for this instance» are
    /// different facts (Fallback discipline, question 2), and only the first may
    /// say the mod is gone. Carries the build's own tags so the UI can name
    /// what differs and ask before installing it anyway — the fields are typed,
    /// never pre-formatted, so the sentence is built in the user's language.
    #[error(
        "This build targets Minecraft {version_mc:?} on {version_loaders:?}; the instance runs {instance_mc} on {instance_loader:?}"
    )]
    ModVersionNotForInstance {
        version_mc: Vec<String>,
        version_loaders: Vec<crate::instances::schema::LoaderKind>,
        instance_mc: String,
        instance_loader: crate::instances::schema::LoaderKind,
    },

    #[error("Mod source {platform:?} has no per-mod browser — it is a modpack-only source")]
    ModsPlatformUnsupported {
        // Rust field named `platform` (not `source`) to avoid thiserror v2
        // treating it as Error::source(); serialized as `source` on the wire
        // so the TS bindings stay consistent with sibling Mods* variants.
        #[serde(rename = "source")]
        platform: crate::mods::platform::ModSource,
    },

    #[error("Unexpected response from {platform}: {details}")]
    ModsDecode {
        #[serde(rename = "source")]
        platform: String,
        details: String,
    },

    #[error("This source does not expose a changelog API")]
    ChangelogUnsupported,

    #[error("Mod file has no SHA-1 published; refusing to install")]
    ModsSha1Unavailable,

    #[error("SHA-1 mismatch: expected {expected}, got {got}")]
    ModsSha1Mismatch { expected: String, got: String },

    #[error("Dependency {project_ref} could not be resolved for this MC + loader")]
    ModsDependencyUnresolvable { project_ref: String },

    #[error("The mods of the profile or of the server changed since they were compared")]
    ServerMatchStale,

    #[error("Cannot place {filename}: a different file with this name already exists")]
    ModsFilenameConflict {
        filename: String,
        existing_sha: String,
        incoming_sha: String,
    },

    /// The project is already in this instance, enabled or switched off: a
    /// second jar of one mod stops the game on the duplicate mod id, so the
    /// install is refused before its jar is downloaded. `name` is the installed
    /// row's display name.
    #[error("{name} is already installed")]
    ModsAlreadyInstalled { name: String },

    #[error(
        "Mod filename {filename} is unsafe (path separator or traversal); refusing to install"
    )]
    ModsUnsafeFilename { filename: String },

    #[error("Mod cache I/O error: {details}")]
    ModsCacheIo { details: String },

    #[error("Instance directory I/O error at {path}: {details}")]
    ModsInstancePath { path: String, details: String },

    /// A group name the user typed cannot be used (`mods::groups`).
    #[error("Invalid group name '{name}': {reason}")]
    ModGroupNameInvalid {
        name: String,
        reason: crate::mods::groups::GroupNameProblem,
    },

    #[error("The mod group no longer exists")]
    ModGroupNotFound,

    /// A mod picked for a group was removed or replaced meanwhile.
    #[error("The mod is no longer installed")]
    ModGroupModGone,

    /// `lucerna/mod-groups.json` could not be read, understood or written. Never
    /// answered as "no groups": the next write would erase them.
    #[error("The mod groups file {path} cannot be used: {details}")]
    ModGroupsUnusable { path: String, details: String },

    /// A content root (`mods/`, `saves/`, `options.txt`, a registry file, …)
    /// is a link — a symlink, or a junction on Windows — whose target is
    /// missing: an unplugged drive, a deleted or moved folder. Refused rather
    /// than read as empty, which would drop the instance's content. Both paths
    /// are shown as the user reads them (`content_root::display`); `is_file`
    /// when the root is a file (`options.txt`, a registry), not a folder.
    #[error("{path} links to {target}, which is missing")]
    LinkTargetMissing {
        path: String,
        target: String,
        is_file: bool,
    },

    /// The temporary copy of a mod search is still used by a program: the game
    /// of the last test, or a window it left behind.
    #[error("a program from the last test launch is still open")]
    BisectProgramOpen,

    /// The search for the mod that breaks the game is not where this step
    /// belongs: no search, its end, or a test launch still running.
    #[error("the mod search has no such step now")]
    BisectNothingToDo,
    /// The game of the last test launch is still running.
    #[error("the game of the last test launch is still running")]
    BisectGameRunning,
    /// Lucerna was restarted during a test launch and cannot tell whether that
    /// game is closed.
    #[error("the game of the last test launch may still be running")]
    BisectAskGameClosed,
    /// The instance has another Minecraft or loader than when the search began.
    #[error("the instance's Minecraft or loader changed since the search began")]
    BisectInstanceChanged,
    /// The record of the search cannot be read: damaged, or written by a later
    /// Lucerna.
    #[error("the record of the mod search cannot be read")]
    BisectUnreadable,
    /// Not enough room for the temporary copy.
    #[error("not enough disk space for the temporary copy")]
    BisectNoSpace { needed: f64, free: f64 },

    /// An entry of a resource-pack or shader folder is a link (a symlink, or a
    /// junction on Windows): the launcher neither deletes nor recycles through
    /// one — the user removes it in the file manager.
    #[error("{name} is a link, not a pack: remove it in the file manager")]
    AddonEntryIsLink { name: String },

    /// A modpack update stopped in phase 2 and was undone: nothing was changed.
    /// `file_name` is the file it stopped at — the old file it was setting aside
    /// or the new one it was placing; `None` when it stopped while writing the
    /// pack record (`pack_origin` or `instance.json`). Raised only after a CLEAN
    /// rollback; an undo that left files behind is
    /// `ContentUpdateRollbackIncomplete` instead. `cause` is the failure that
    /// stopped it, kept typed so the UI words it in the user's language.
    #[error("Modpack update rolled back at {file_name:?}: {cause}")]
    ModpackUpdateRolledBack {
        file_name: Option<String>,
        cause: Box<Error>,
    },

    /// An update failed and its undo could not put everything back. What could
    /// not go back is kept in `folder` (the transaction's `-kept` directory).
    /// `cause` is the failure that stopped the update, typed; `stuck` names each
    /// entry left behind and why, for the log.
    #[error("Update could not be fully undone; kept in {folder}: {cause}; could not be put back: {stuck:?}")]
    ContentUpdateRollbackIncomplete {
        folder: String,
        cause: Box<Error>,
        stuck: Vec<String>,
    },

    /// An earlier content transaction of this instance is still pending — its
    /// record could not be closed. Updates are refused until a restart finishes
    /// undoing it: acting on top of it could let that stale record later remove
    /// files a newer update placed.
    #[error("An earlier update is still pending in {folder}")]
    ContentUpdateUnfinished { folder: String },

    /// A file a friend sent carries something a host's Lucerna never writes, or its
    /// own entry is broken. Refused whole: read as a plain pack, it would lose
    /// mods without a word.
    #[error("The friend's file is invalid at {entry}: {details}")]
    FriendFileInvalid { entry: String, details: String },

    /// Made by a newer Lucerna, in a format this one does not know.
    #[error("The friend's file has format version {version}, which needs a newer Lucerna")]
    FriendFileTooNew { version: u32 },

    /// The file on disk is not the one the user was shown.
    #[error("The friend's file changed after it was opened")]
    FriendFileChanged,

    /// A file of the host's that a friend's Lucerna would refuse to take.
    #[error("{file} is larger than 200 MB and cannot go into a friend's file")]
    FriendFilePartTooBig { file: String },

    /// The same, for everything that would lie in the file together.
    #[error("The files for the friend come to more than 2 GB")]
    FriendFileTooBig,

    /// A folder of the instance leads out of it, so nothing is written there.
    #[error("The folder {folder} of the instance is a link to another place")]
    FriendFolderLinked { folder: String },

    /// The friend's own, different file holds a name the new set needs. Nothing
    /// was changed.
    #[error("{filename} in the instance is another file than the one the new set brings")]
    FriendNameTaken { filename: String },

    #[error("Modpack archive is invalid: {details}")]
    ModpackInvalidArchive { details: String },

    #[error("Not a supported Lucerna import link: {reason}")]
    ImportUrlInvalid { reason: String },

    // Field is `platform`, not `source`: thiserror reserves a field literally
    // named `source` for the error-cause chain.
    #[error("Import by link is not supported for {platform} yet")]
    ImportUrlUnsupportedSource { platform: String },

    #[error("Modpack format unknown — no modrinth.index.json or manifest.json found")]
    ModpackFormatUnknown,

    #[error("Modpack {format} manifest is invalid: {details}")]
    ModpackManifestInvalid { format: String, details: String },

    #[error("Modpack {format} manifest version {version} is not supported")]
    ModpackUnsupportedManifestVersion { format: String, version: u32 },

    #[error("Modpack {format} declares unsupported loader: {loader_id}")]
    ModpackUnsupportedLoader { format: String, loader_id: String },

    #[error("Modpack file {file_path} references host {host} which is not on the allowlist")]
    ModpackDownloadHostNotAllowed { host: String, file_path: String },

    #[error("Modpack file {mod_name} has no SHA-1 in the manifest")]
    ModpackSha1Unavailable { mod_name: String },

    #[error("Mod '{mod_name}' cannot be distributed by third parties — download manually from {project_url}")]
    ModpackModDistributionDisabled {
        mod_name: String,
        project_url: String,
    },

    #[error("Modpack overrides entry escapes the instance directory: {entry}")]
    ModpackOverridesPathEscape { entry: String },

    #[error("Modpack overrides entry {entry} is too large: {size} > cap {cap}")]
    ModpackOverridesTooLarge { entry: String, size: f64, cap: f64 },

    #[error("Modpack picker had no files selected")]
    ModpackNoFilesSelected,

    #[error("Modpack instance creation failed: {details}")]
    ModpackInstanceCreationFailed { details: String },

    /// A pack import failed after it had created the instance, and removing
    /// that unfinished instance failed too: `path` is the folder left on disk,
    /// `details` the import's own failure.
    #[error("Modpack import failed and its unfinished instance {name} could not be removed ({path}): {details}")]
    ModpackImportLeftover {
        name: String,
        path: String,
        details: String,
    },

    // Display intentionally omits `failed.len()`; the FE handler renders the
    // count from `.failed.length` (thiserror 2.0 disallows function-call
    // expressions in `#[error("...")]` format strings).
    #[error("Modpack import partially failed for instance {instance_id}")]
    ModpackPartialFailure {
        instance_id: String,
        failed: Vec<(String, String)>,
    },

    #[error("Mod '{mod_name}' was bundled inside the .mrpack archive and cannot be restored automatically — re-import the pack to recover it")]
    ModpackBundledNoUrl { mod_name: String },

    #[error("The CurseForge modpack '{pack_name}' cannot be downloaded by third-party launchers — its author disabled distribution. Open it on CurseForge and install the .zip manually.")]
    ModpackCfDistributionDisabled { pack_name: String },

    #[error("Modpack export failed: {details}")]
    ModpackExportFailed { details: String },

    #[error("Couldn't read the folder {path}: {details}")]
    ManualDownloadsFolderUnreadable { path: String, details: String },

    #[error("World '{folder_name}' not found in instance {instance_id}")]
    WorldNotFound {
        instance_id: String,
        folder_name: String,
    },

    #[error("World '{folder_name}' is currently in use — quit Minecraft and try again")]
    WorldInUse { folder_name: String },

    /// A client data-pack change (add, remove or switch, from a world's tab)
    /// was asked for in a `saves/` folder that has neither `level.dat` nor
    /// `level.dat_old`. Minecraft does not treat that folder as a world and
    /// loads no data packs from it. Returned before anything is written, which
    /// is what the copy promises; `level_dat::write_at`'s own backstop for a
    /// missing `level.dat` is a plain I/O error instead.
    #[error("world '{folder_name}' has no level.dat; not creating one")]
    WorldLevelDatMissing { folder_name: String },

    /// The world lost its `level.dat` but kept Minecraft's backup
    /// `level.dat_old`. The game offers to restore from it ("Attempt to
    /// Restore" on 1.20.6+). A `level.dat` written here first would parse
    /// cleanly and switch that recovery off, so no data-pack change is made.
    #[error("world '{folder_name}' has only level.dat_old; open it in Minecraft and restore it from the backup")]
    WorldLevelDatOnlyOld { folder_name: String },

    #[error("Invalid world or backup name '{name}': {reason}")]
    WorldPathInvalid { name: String, reason: String },

    #[error("Could not resolve a free name for '{folder_name}' after trying 998 suffixes")]
    WorldNameUnresolvable { folder_name: String },

    /// A restore failed AND the rollback could not put the world back. The world
    /// is intact in a dot-prefixed sibling directory that every listing filters
    /// out (`pathsafe::validate_segment` rejects a leading dot), so the launcher
    /// cannot see it and the user must be told where it is.
    ///
    /// `recovered_at` is that directory's NAME — a bare segment, never a full
    /// path. The variant is classified `clean`, meaning its copy is fully
    /// translated with these fields interpolated; a user's filesystem path
    /// pasted into a translated sentence is precisely what choosing a typed
    /// variant over `Io` was meant to avoid.
    ///
    /// The cause of the underlying failure is NOT carried here — it goes to the
    /// log, and the copy points there. Both causes are logged: the swap-in
    /// failure and the rollback failure.
    #[error("World '{world_folder}' could not be moved back after a failed restore; it is at {recovered_at}")]
    WorldRestoreStranded {
        world_folder: String,
        recovered_at: String,
    },

    /// Putting a stranded world back would overwrite a world that already holds
    /// its name. Refused: losing the live world to recover an older copy of it
    /// is a worse loss than the one being repaired.
    ///
    /// Typed rather than folded into `WorldPathInvalid`, whose `reason` is
    /// interpolated raw and would therefore reach a Russian user in English.
    #[error("A world named '{world_folder}' already exists")]
    WorldRecoverTargetOccupied { world_folder: String },

    #[error("Screenshot '{filename}' not found in instance {instance_id}")]
    ScreenshotNotFound {
        instance_id: String,
        filename: String,
    },

    #[error("Invalid screenshot filename '{name}': {reason}")]
    ScreenshotPathInvalid { name: String, reason: String },

    #[error("Backup '{filename}' not found for world '{world_folder}' in instance {instance_id}")]
    BackupNotFound {
        instance_id: String,
        world_folder: String,
        filename: String,
    },

    #[error("Backup '{filename}' is unreadable or corrupted: {details}")]
    BackupCorrupt { filename: String, details: String },

    #[error("The selected file or folder is not a Minecraft world (no level.dat found)")]
    WorldImportNotAWorld,

    #[error("Unsupported import source — choose a .zip file or a world folder")]
    WorldImportUnsupportedSource,

    #[error("World archive is invalid: {details}")]
    WorldImportInvalidArchive { details: String },

    #[error("World is too large to import: {size} > cap {cap}")]
    WorldImportTooLarge { size: f64, cap: f64 },

    /// A folder import failed mid-copy AND the rollback could not remove the
    /// partial copy. `list_worlds` treats any direct subdirectory of `saves/`
    /// as a world, so the leftover WILL appear in the world list looking like
    /// a normal world — the user must be told it is incomplete and where it is.
    ///
    /// `folder_name` is the directory's NAME — a bare segment, never a full
    /// path — for the same reason as `WorldRestoreStranded`: it reaches the
    /// user inside a fully translated sentence. The causes (the copy failure
    /// and the rollback failure) are `diag!`-logged at the point of failure;
    /// the copy points at Logs.
    #[error("World import left a partial copy that could not be removed; it is at {folder_name}")]
    WorldImportPartialLeft { folder_name: String },

    /// A world migration failed before its point of no return AND the
    /// rollback could not remove the hidden stage (`.tmp-migrate-…`) it had
    /// created in the target instance. Raise it ONLY when the stage is an
    /// incomplete copy and the source world is intact: the copy says exactly
    /// that. A failed rename-back on the move path leaves the user's only,
    /// complete copy in the stage: `only_copy` is then `true` and the copy
    /// tells them to put it back, never to delete it.
    ///
    /// `target_instance` is the target's display NAME, never its id: the
    /// sentence points at a folder inside a specific instance, and from the
    /// source's Worlds tab a bare "inside saves" would point at the user's
    /// original world. `folder_name` is the stage directory's NAME — a bare
    /// segment, never a full path. Both causes are `diag!`-logged where they
    /// happen; the copy points at Logs.
    ///
    /// `only_copy`: `true` when the stage holds the user's ONLY copy — a move
    /// whose rename into the stage succeeded and whose rename BACK failed. The
    /// two states need opposite instructions ("delete the incomplete copy" vs.
    /// "do not delete it — put it back"), so the UI renders two keys from one
    /// variant. Never `true` on the copy path: the source is intact there.
    #[error("World migration left a stage that could not be removed; it is at {folder_name} in instance {target_instance} (only copy: {only_copy})")]
    WorldMigratePartialLeft {
        folder_name: String,
        target_instance: String,
        only_copy: bool,
    },

    /// The source or the target of a world migration is running or starting.
    /// Distinct from `InstanceBusy`, whose copy names no instance: a migration
    /// involves two, and the user must be told which one to stop.
    /// `instance_name` is the display NAME; `role` says which side it is on
    /// and is rendered through a translated word, never the enum name.
    #[error("Instance {instance_name} is running; it is the {role:?} of this migration")]
    WorldMigrateInstanceRunning {
        instance_name: String,
        role: MigrationRole,
    },

    /// A settings sync point before a launch failed; the game did not start.
    /// `sync_kind` is `None` when the instance's sync settings themselves
    /// could not be read; `file` is `None` when the failure was not about a
    /// file. The launch dialog offers to launch without sync, or to stop
    /// syncing `sync_kind` here. The raw error is in the log.
    #[error("Settings sync failed: {file:?}, {reason:?}")]
    SettingsSyncFailed {
        sync_kind: Option<crate::settings_sync::Kind>,
        file: Option<crate::settings_sync::failure::SyncFile>,
        reason: crate::settings_sync::failure::FileReason,
    },

    /// A settings-sync file could not be read, parsed or written: which file
    /// and a reason class the UI says in plain words. `path` and `details`
    /// (the raw OS or parser text) are for the log, never shown.
    #[error("{path}: {details}")]
    SettingsSyncFile {
        file: crate::settings_sync::failure::SyncFile,
        file_kind: Option<crate::settings_sync::Kind>,
        reason: crate::settings_sync::failure::FileReason,
        path: String,
        details: String,
    },

    /// A game started before Lucerna restarted still runs in this instance:
    /// syncing now could overwrite what it is about to save.
    #[error("A game started before Lucerna restarted is still running in this instance")]
    SettingsSyncGameRunning,

    /// Could not tell whether a game started before Lucerna restarted still
    /// runs; the launch asks the user and retries with their answer.
    #[error("Could not tell whether a game started before Lucerna restarted is still running")]
    SettingsSyncAskGameClosed,

    /// A mod-data copy needs both instances idle (`instances::transfer`).
    /// `instance_name` is the display NAME; `role` says which side it is on.
    #[error("Instance {instance_name} is busy; it is the {role:?} of this copy")]
    TransferInstanceBusy {
        instance_name: String,
        role: TransferRole,
    },

    /// A selection a copy does not offer: an unknown or managed folder name, or
    /// the same instance on both sides.
    #[error("Not something a copy can take: {name}")]
    TransferInvalidSelection { name: String },

    /// Something in the source or the target makes this copy unsafe.
    #[error("This copy cannot be done: {refusal:?}")]
    TransferRefused {
        refusal: crate::instances::transfer::Refusal,
    },

    /// The copy failed and was undone cleanly; `cause` is why, typed.
    #[error("Copy failed and nothing changed: {cause}")]
    TransferFailed { cause: Box<Error> },

    /// The copy failed and its undo could not put everything back.
    #[error("Copy could not be fully undone; kept in {folder}: {cause}; could not be put back: {stuck:?}")]
    TransferRollbackIncomplete {
        folder: String,
        cause: Box<Error>,
        stuck: Vec<String>,
    },

    #[error("Playtime I/O error: {details}")]
    PlaytimeIo { details: String },

    #[error("Tray I/O error: {details}")]
    TrayIo { details: String },

    #[error("Window I/O error: {details}")]
    WindowIo { details: String },

    #[error("mclo.gs upload failed: {details}")]
    McLogsUpload { details: String },

    #[error("Could not read {launcher} instance: {details}")]
    ImportInstanceUnreadable { launcher: String, details: String },

    #[error("Unsupported loader '{loader}' in imported instance")]
    ImportUnsupportedLoader { loader: String },

    #[error("Import source folder not recognized: {path}")]
    ImportSourceUnrecognized { path: String },

    #[error("servers.dat could not be parsed: {reason}")]
    ServersDatParse { reason: String },

    #[error("Invalid server name '{name}': {reason}")]
    SavedServerNameInvalid { name: String, reason: String },

    #[error("The saved server list changed — refresh and try again")]
    SavedServerListChanged,

    /// A curated `server.properties` field failed validation.
    #[error("invalid server property {key}={value}: {reason}")]
    ServerInvalidProperty {
        key: String,
        value: String,
        reason: String,
    },

    /// Attempt to build/start a server without an accepted EULA.
    #[error("Minecraft EULA not accepted for this server")]
    ServerEulaNotAccepted,

    /// Could not resolve the server jar source (no server download in the
    /// manifest, or a loader/version without a server build).
    #[error("server jar unavailable for {loader} {mc_version}: {reason}")]
    ServerJarUnavailable {
        loader: String,
        mc_version: String,
        reason: String,
    },

    /// installServer (Forge/NeoForge) failed or did not start.
    #[error("server installer failed for {loader}: {details}")]
    ServerInstallerFailed { loader: String, details: String },

    /// The server process failed to spawn.
    #[error("server process spawn failed: {details}")]
    ServerSpawnFailed { details: String },

    /// Several installs of the server's loader, and nothing (a run script,
    /// a single launchable candidate) names the one the server runs.
    /// `candidates` are paths relative to the server folder.
    #[error("cannot tell which {loader} install the server runs: {candidates:?}")]
    ServerLoaderAmbiguous {
        loader: String,
        candidates: Vec<String>,
    },

    /// The server is already running.
    #[error("server already running: {id}")]
    ServerAlreadyRunning { id: String },

    /// The operation requires that no hosting upload is in flight, but one is.
    #[error("server upload in progress: {id}")]
    ServerUploadInProgress { id: String },

    /// The operation requires that no maintenance is rewriting the server's
    /// `runtime/` (backup restore or import commit), but one is in flight.
    #[error("server maintenance in progress: {id}")]
    ServerMaintenanceInProgress { id: String },

    /// The reverse of `ServerMaintenanceInProgress`: a restore or import was
    /// asked for, but a per-item content writer (a mod or plugin install or
    /// update, a datapack write, a hash-enrichment pass) is still writing into
    /// this server's `runtime/`.
    ///
    /// Distinct from `ServerMaintenanceInProgress` on purpose: telling the user
    /// "a restore is already running" when what is actually running is their
    /// own add-on install would be a false statement, and the two have
    /// different waits and different things to look at.
    #[error("server content write in progress: {id}")]
    ServerContentBusy { id: String },

    /// The other reverse of `ServerMaintenanceInProgress`: a restore was asked
    /// for, but a long reader of this server's `runtime/` — an upload, an
    /// export, a backup, or another copy of the tree — is still in flight, and
    /// replacing the tree under it would tear the copy it is making.
    ///
    /// Distinct from `ServerContentBusy` for the reason that one is distinct
    /// from `ServerMaintenanceInProgress`: "add-ons are still being installed"
    /// is not what an upload is, and the user has a different thing to wait for.
    #[error("server tree read in progress: {id}")]
    ServerTreeBusy { id: String },

    /// The hosting upload was cancelled by the user.
    #[error("upload cancelled")]
    UploadCancelled,

    /// The operation requires a running server, but it is not running.
    #[error("server not running: {id}")]
    ServerNotRunning { id: String },

    /// The server name failed validation (empty / duplicate / too long).
    #[error("invalid server name: {reason}")]
    ServerNameInvalid { reason: String },

    /// The mod can't be removed/disabled — another mod that remains on the
    /// server depends on it (protects a working install from breakage).
    #[error("cannot remove {filename}: required by {required_by}")]
    ServerModRequiredByOther {
        filename: String,
        required_by: String,
    },

    /// A server mod/plugin file operation was rejected by validation (unsafe
    /// name, path escape, not a `.jar`, …) — a policy refusal, not a
    /// filesystem failure, so it must not masquerade as `Io`.
    #[error("server file '{filename}' rejected: {reason}")]
    ServerFileInvalid { filename: String, reason: String },

    /// The operation is not available for this server core (e.g. installing
    /// mods on a plugin core, or an unsupported core switch).
    #[error("not supported for this server core: {reason}")]
    ServerCoreUnsupported { reason: String },

    /// A lookup keyed on the installed mod/plugin list missed — the list
    /// changed since the UI fetched it. Refresh and retry.
    #[error("installed server content changed — refresh and try again")]
    ServerContentStale,

    /// A datapack toggle was asked for on a server whose world does not exist
    /// yet (neither `level.dat` nor `level.dat_old`). Enabled/disabled state
    /// lives in `level.dat`, and Minecraft writes its own when it generates
    /// the world. A stub written here would not be replaced: with `level.dat`
    /// present the server treats the world as existing, generation never
    /// runs, and 1.21.1 / 26.2 refuse to start (`Unknown data version: 0`).
    #[error("this server's world has not been created yet — start the server once")]
    ServerWorldNotCreated,

    /// The server world lost its `level.dat` but kept `level.dat_old`. The
    /// next server start reads the backup and restores `level.dat` from it;
    /// a file written here first would switch that recovery off.
    #[error("this server's world has only level.dat_old — start the server once")]
    ServerWorldOnlyOld,

    #[error("Import source is not a .zip file or a folder")]
    ServerImportUnsupportedSource,

    #[error("Server import archive is invalid: {details}")]
    ServerImportInvalidArchive { details: String },

    #[error("Server import is too large: {size} bytes (cap {cap})")]
    ServerImportTooLarge { size: f64, cap: f64 },

    #[error("This doesn't look like a Minecraft server")]
    ServerImportNotAServer,

    #[error("Server import session expired or was already used: {token}")]
    ServerImportStagingExpired { token: String },

    /// Something new — a server (create or import) or a profile imported from
    /// another launcher — was given no Minecraft version (`versions::check`).
    #[error("No Minecraft version was given")]
    McVersionRequired,

    /// Something new was given a Minecraft version Mojang's manifest does not
    /// list, so it could never be installed (a server could never resolve its
    /// Java runtime, a profile never start).
    #[error("Minecraft {mc_version} is not in Mojang's version list")]
    McVersionUnlisted { mc_version: String },

    /// Mojang's version list could not be loaded while a new Minecraft version
    /// was being checked; it is refused rather than saved unchecked (an
    /// imported profile's version that is installed here is accepted instead).
    #[error("Could not load Mojang's version list to check the Minecraft version")]
    McVersionUnchecked,

    /// A saved server has no Minecraft version recorded (it was imported
    /// before the import required one).
    #[error("This server has no Minecraft version recorded")]
    ServerSavedMcVersionMissing,

    /// A saved server records a Minecraft version Mojang's manifest does not
    /// list.
    #[error("This server records Minecraft {mc_version}, which is not in Mojang's version list")]
    ServerSavedMcVersionUnknown { mc_version: String },

    /// Server SFTP upload is not configured (no `UploadConfig`).
    #[error("server upload not configured")]
    UploadNotConfigured,

    /// Could not establish the SSH/SFTP connection to the user's server.
    #[error("SFTP connect failed: {details}")]
    SftpConnectFailed { details: String },

    /// Password authentication against the SFTP server failed.
    #[error("SFTP authentication failed: {details}")]
    SftpAuthFailed { details: String },

    /// The host-key fingerprint changed from the previously trusted one (TOFU).
    #[error("SFTP host key changed (possible MITM) — expected {expected}, got {got}")]
    SftpHostKeyMismatch { expected: String, got: String },

    /// A failure during SFTP file transfer (directory creation / write).
    #[error("SFTP transfer failed: {details}")]
    SftpTransferFailed { details: String },

    /// A data-root change was refused because a game or server is running,
    /// a long operation holds a claim, or that could not be checked.
    #[error("stop running games and servers before moving the data folder")]
    DataLocationBusy,

    /// The chosen target folder is invalid (relative / nested / non-empty / same).
    #[error("invalid data location: {reason}")]
    DataLocationInvalid { reason: String },

    /// The move did not happen: the launcher still runs from, and will restart
    /// into, the ORIGINAL folder. `partial_copy_left` names a target the
    /// cleanup could not remove; `restore_incomplete` is true when a rollback
    /// step itself failed (the `reason` then says what is left in which state).
    #[error("data location migration failed: {reason}")]
    DataLocationMigrationFailed {
        reason: String,
        partial_copy_left: Option<String>,
        restore_incomplete: bool,
    },

    /// A data-creating or launching command was invoked while the data folder
    /// is being moved (`restart_required: false`) or after it was moved and the
    /// launcher has not restarted yet (`true`). This process still runs from a
    /// root that is being, or has been, emptied.
    #[error("the data folder is being moved; wait for it to finish or restart Lucerna")]
    DataRelocationInProgress { restart_required: bool },

    /// A data-creating or launching command was invoked while the configured
    /// data root is unavailable and the launcher is running from the temporary
    /// default fallback. Writing now would land in the wrong root.
    #[error(
        "your data folder is unavailable; reconnect it and restart before creating or launching"
    )]
    DataLocationUnavailable,

    /// The data folder could not be opened or measured: it is not there, not a
    /// folder, no longer the data folder (an unmounted mount point), or could
    /// not be checked. The page says which.
    #[error("the data folder cannot be used: {path}")]
    DataRootUnreachable {
        path: String,
        problem: crate::data_root::FolderProblem,
    },

    /// A world's `level.dat` could not be read or rewritten. `reason` is a raw
    /// NBT/gzip library message — Opaque on the TS side.
    #[error("level.dat could not be parsed: {reason}")]
    LevelDatParse { reason: String },

    /// A file the user picked to install as a datapack failed content
    /// validation (wrong extension, or the zip classifies as something other
    /// than a datapack). `reason` is typed, not a message — see
    /// `DatapackRejection`'s doc comment for why.
    #[error("{filename} is not a usable datapack")]
    DatapackInvalid {
        filename: String,
        reason: DatapackRejection,
    },

    /// A datapack exceeded the buffering cap. Classification and hashing both
    /// hold the whole pack in memory, so an unbounded pack on the catalog's
    /// automated download path is a stall, not a slow click. Sizes are `f64`
    /// to match the rest of the datapack surface (specta has no u64).
    #[error("{filename} is {size_bytes} bytes, over the {limit_bytes} byte limit")]
    DatapackTooLarge {
        filename: String,
        size_bytes: f64,
        limit_bytes: f64,
    },

    /// An install whose (normalised) name differs from an existing pack only in
    /// letter case, where that pack is a LEGACY `X.ZIP` file from before
    /// installs normalised the extension (§0.5 A21): a library row, or the old
    /// file of a server's same-name update. Installing over it would leave two
    /// spellings of one pack, or on NTFS/APFS replace the legacy file under a
    /// name nobody recorded; a reinstall can also drop its provenance. The user
    /// removes the legacy pack first.
    #[error("'{legacy}' is already installed and differs from '{filename}' only in letter case; remove it first")]
    DatapackLegacyCaseName { filename: String, legacy: String },

    /// A datapack WRITER was asked to act on an instance whose Minecraft has no
    /// data-pack system (it arrived in 1.13): the game would read none of what
    /// was written. Removals are never refused — cleanup works on any version
    /// (spec 2026-09-24 §4 U2, A10).
    #[error("data packs need Minecraft 1.13 or newer; this instance runs {mc_version}")]
    DatapacksUnsupportedVersion { mc_version: String },

    /// Vanilla Tweaks publishes per Minecraft family, and the family derived
    /// from this version does not exist upstream — usually a Minecraft
    /// release VT has not caught up with. Deliberately not answered by
    /// falling back to an older family: that would promise a compatibility
    /// nobody checked.
    #[error("Vanilla Tweaks has no packs for Minecraft {mc_version}")]
    VanillaTweaksUnavailable { mc_version: String },

    /// Vanilla Tweaks refused to build the selection, or answered something
    /// we could not read. Carries the server's own message rather than one of
    /// ours: we do not know its failure modes, and inventing wording would
    /// hide theirs.
    #[error("Vanilla Tweaks could not build that selection: {message}")]
    VanillaTweaksBuildFailed { message: String },

    /// The produced bundle exceeded the whole-bundle cap. Distinct from
    /// `DatapackTooLarge`, which bounds one pack: a build is one zip holding
    /// one zip per selected pack, so the per-pack limit cannot bound it.
    #[error(
        "the Vanilla Tweaks download is {size_bytes} bytes, over the {limit_bytes} byte limit"
    )]
    VanillaTweaksBundleTooLarge { size_bytes: f64, limit_bytes: f64 },

    /// A translation the user typed failed Minecraft's `%s`/`%N$s` format
    /// grammar and was refused before it ever reached the override store.
    /// `reason` is typed, not a message — mirrors `DatapackInvalid`'s reason
    /// field, for the same "the UI localises it" argument documented on
    /// `l10n::validate::FormatError`.
    #[error("Translation for '{key}' is not valid: {reason:?}")]
    L10nTranslationInvalid {
        key: String,
        reason: crate::l10n::validate::FormatError,
    },

    /// `l10n_apply` could not determine the instance's resource-pack format:
    /// its client jar is missing, unreadable, or its `version.json` is a
    /// shape `l10n::pack_format` does not recognise. Most commonly because
    /// the instance has never been launched, so
    /// `versions/<mc_version>/<mc_version>.jar` does not exist yet.
    #[error("Could not determine the resource-pack format for Minecraft {mc_version}")]
    L10nFormatUnknown { mc_version: String },

    /// `l10n_apply` refused a Minecraft version below resource format 4
    /// (1.12.2 and older): FML/Forge on these versions loads a mod's own
    /// lang file AFTER the resource pack stack, so an applied override would
    /// silently have no effect (MinecraftForge #4907, closed stale, never
    /// fixed — see `l10n::pack_format`'s module doc).
    #[error("Minecraft {mc_version} is too old to apply a translation override pack")]
    L10nFormatTooOld { mc_version: String },

    /// The `namespace` parameter of `l10n_set_override` failed
    /// `l10n::scan::is_traversal_unsafe` — refused at the IPC boundary,
    /// before it can ever reach `NamespaceStore` or be persisted into the
    /// on-disk override store. Necessary because `store::store_path`'s
    /// percent-encoding only sanitises the FILE NAME the store lands at,
    /// never the `namespace` value persisted INSIDE the JSON body; without
    /// this check a value like `"../../evil"` would be silently written to
    /// disk and only dropped later, when a pack is actually built
    /// (`pack::build`'s own defence-in-depth guard, which just drops that
    /// one namespace rather than refusing the write in the first place).
    #[error("Invalid namespace '{namespace}': contains a path-traversal segment")]
    L10nNamespaceInvalid { namespace: String },

    /// Same defect as [`Error::L10nNamespaceInvalid`], for the `lang`
    /// parameter of `l10n_set_override`. Kept as a separate variant — rather
    /// than a shared `field` marker — so the UI copy can name "target
    /// language" without embedding a raw Rust field name; mirrors how
    /// `WorldPathInvalid`/`ScreenshotPathInvalid` stay two variants sharing
    /// one validator instead of a generic `PathInvalid { field, .. }`. Worth
    /// catching separately from a bad namespace: unlike a bad namespace
    /// (which `pack::build` merely drops), a bad `lang` refuses the WHOLE
    /// pack build for every namespace, because `lang` doubles as `code`,
    /// composed into every entry name in the archive.
    #[error("Invalid target language '{lang}': contains a path-traversal segment")]
    L10nLangInvalid { lang: String },

    /// The selected AI provider has no API key stored.
    #[error("No API key stored for AI provider {provider}")]
    L10nPrefillKeyMissing { provider: String },

    /// The provider answered, but not with a usable result. `status` is the
    /// HTTP status, or 0 when the failure was in the body rather than the
    /// transport. `details` is truncated — a provider error body can echo the
    /// API key back.
    #[error("AI provider {provider} failed ({status}): {details}")]
    L10nPrefillProvider {
        provider: String,
        status: u16,
        details: String,
    },

    /// A pre-fill run is already in flight for this instance.
    #[error("A translation pre-fill is already running for this instance")]
    L10nPrefillBusy,

    /// A share bundle failed whole-file validation — not a zip, no
    /// `lucerna-l10n.json`, a schema from a newer Lucerna, a filesystem-hostile
    /// language code, or over the size caps. `error` is typed rather than a
    /// message for the same reason `L10nTranslationInvalid`'s is: the UI
    /// localises it, and it drives different copy per case (a plain resource
    /// pack gets "install it as one instead", a future schema gets "update the
    /// launcher").
    #[error("Not a valid Lucerna translations file: {error:?}")]
    L10nShareBundleInvalid {
        error: crate::l10n::share::BundleError,
    },

    /// Share import (and, later, deleting stored translations) refused because
    /// an AI pre-fill run is writing the same global store files right now.
    /// `store::save` rewrites a whole file, so the two would be
    /// last-writer-wins and could silently destroy entries the user already
    /// paid a model for.
    #[error("A translation pre-fill is running; try again when it finishes")]
    L10nSharePrefillActive,

    /// The export destination's filename would be deleted by a later Apply:
    /// every apply sweeps `resourcepacks/` of files starting with
    /// `options_txt::PACK_PREFIX`. Refused outright rather than writing a
    /// bundle that destroys itself the next time the recipient applies.
    #[error("Export filename must not start with the reserved prefix")]
    L10nShareDestReserved,

    /// Nothing to export: no selected namespace holds an override for this
    /// language.
    #[error("Nothing to export for this selection")]
    L10nShareNothingToExport,
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<crate::isolation::IsolationProblem> for Error {
    fn from(problem: crate::isolation::IsolationProblem) -> Self {
        Self::Isolation { problem }
    }
}

// Convenience constructors for the most common conversions. Inline `?`
// at the call site is otherwise tedious because the variants want
// context strings.

impl Error {
    /// A non-2xx answer from a buffered fetch or a download. Logging stays with
    /// the caller: `network::request` logs the notable statuses, a download
    /// logs every one. A transport failure, an unreadable answer or anything
    /// unrecognised is built by `network::failure` instead, which logs it.
    pub fn http_status(url: impl Into<String>, status: u16) -> Self {
        Self::Network {
            url: url.into(),
            failure: NetworkFailure::HttpStatus { status },
            details: format!("HTTP {status}"),
        }
    }

    /// The mod-platform twin of [`Error::http_status`].
    pub fn mods_http_status(url: impl Into<String>, status: u16) -> Self {
        Self::ModsNetwork {
            url: url.into(),
            failure: NetworkFailure::HttpStatus { status },
            details: format!("HTTP {status}"),
        }
    }

    /// Lift a failure from `network::` into a mod-platform one, keeping its
    /// typed cause and its LEAF `details` (re-Displaying the parent would embed
    /// the URL a second time and the English `#[error(..)]` text). Any other
    /// error passes through unchanged: a refused host or a disabled channel is
    /// not "couldn't reach the mod service", and wrapping it would say so.
    pub fn mods_network(url: impl Into<String>, cause: Error) -> Self {
        match cause {
            Error::Network {
                failure, details, ..
            } => Self::ModsNetwork {
                url: url.into(),
                failure,
                details,
            },
            other => other,
        }
    }

    pub fn io(path: impl Into<String>, cause: impl std::fmt::Display) -> Self {
        Self::Io {
            path: path.into(),
            details: cause.to_string(),
        }
    }

    /// A move failure that left nothing behind and needed no rollback.
    pub fn data_move_failed(reason: impl Into<String>) -> Self {
        Self::DataLocationMigrationFailed {
            reason: reason.into(),
            partial_copy_left: None,
            restore_incomplete: false,
        }
    }

    /// Validation refusal for a server mod/plugin file operation. Use this —
    /// not `Error::io` with a placeholder path — so the UI gets a typed,
    /// cleanly-rendered error instead of a fake filesystem failure.
    pub fn server_file_invalid(filename: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::ServerFileInvalid {
            filename: filename.into(),
            reason: reason.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_status_carries_the_status_typed() {
        let e = Error::http_status("https://example.com/x", 503);
        match &e {
            Error::Network { url, failure, .. } => {
                assert_eq!(url, "https://example.com/x");
                assert_eq!(*failure, NetworkFailure::HttpStatus { status: 503 });
            }
            other => panic!("expected Network, got {other:?}"),
        }
        let msg = format!("{e}");
        assert!(msg.contains("https://example.com/x"), "{msg}");
        assert!(msg.contains("HTTP 503"), "{msg}");
    }

    #[test]
    fn network_failure_serializes_nested_under_its_own_kind() {
        let json = serde_json::to_string(&Error::http_status("https://x.test/a", 503)).unwrap();
        assert!(json.contains(r#""kind":"network""#), "got: {json}");
        assert!(
            json.contains(r#""failure":{"kind":"http_status","status":503}"#),
            "got: {json}"
        );
        let json = serde_json::to_string(&Error::Network {
            url: "https://x.test/a".into(),
            failure: NetworkFailure::Tls,
            details: "d".into(),
        })
        .unwrap();
        assert!(json.contains(r#""failure":{"kind":"tls"}"#), "got: {json}");
    }

    #[test]
    fn mods_network_lifts_a_network_failure_with_its_cause() {
        // The mods layer wraps a lower-level network error. It keeps the typed
        // cause and ONLY the leaf transport detail: re-Displaying the parent
        // would re-embed the URL and leak the English `#[error(..)]` text.
        let url = "https://api.modrinth.com/v2/search?query=x";
        let leaf = "error sending request for url (https://api.modrinth.com/v2/search?query=x)";
        let inner = Error::Network {
            url: url.into(),
            failure: NetworkFailure::Tls,
            details: leaf.into(),
        };
        let e = Error::mods_network(url, inner);
        match &e {
            Error::ModsNetwork {
                url: u,
                failure,
                details,
            } => {
                assert_eq!(u, url);
                assert_eq!(*failure, NetworkFailure::Tls);
                assert_eq!(details, leaf);
                let rendered = format!("{e}");
                assert!(
                    !rendered.contains("Network error fetching"),
                    "double-wrapped: {rendered}"
                );
            }
            other => panic!("expected ModsNetwork, got {other:?}"),
        }
    }

    #[test]
    fn mods_network_passes_a_non_network_error_through() {
        // A refused host is not "couldn't reach the mod service": it keeps its
        // own kind, and with it its own honest message.
        let refused = Error::HostNotAllowed {
            url: "https://evil.test/x".into(),
        };
        assert_eq!(Error::mods_network("https://x", refused.clone()), refused);
    }

    #[test]
    fn mods_http_status_carries_the_status_typed() {
        match Error::mods_http_status("https://api.modrinth.com/v2/x", 429) {
            Error::ModsNetwork {
                failure, details, ..
            } => {
                assert_eq!(failure, NetworkFailure::HttpStatus { status: 429 });
                assert_eq!(details, "HTTP 429");
            }
            other => panic!("expected ModsNetwork, got {other:?}"),
        }
    }

    #[test]
    fn hash_mismatch_serializes_with_tag() {
        let e = Error::HashMismatch {
            path: "/tmp/x".into(),
            expected: "aaa".into(),
            got: "bbb".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        // tag: "kind" + snake_case rename → "hash_mismatch"
        assert!(json.contains(r#""kind":"hash_mismatch""#), "got: {json}");
        assert!(json.contains(r#""expected":"aaa""#));
    }

    #[test]
    fn servers_dat_parse_serializes_with_tag() {
        let e = Error::ServersDatParse {
            reason: "bad tag".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"servers_dat_parse""#),
            "got: {json}"
        );
        assert!(json.contains(r#""reason":"bad tag""#), "got: {json}");
    }

    #[test]
    fn saved_server_name_invalid_serializes_with_tag() {
        let e = Error::SavedServerNameInvalid {
            name: "x".into(),
            reason: "empty name".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"saved_server_name_invalid""#),
            "got: {json}"
        );
    }

    #[test]
    fn saved_server_list_changed_serializes_as_unit() {
        let e = Error::SavedServerListChanged;
        let json = serde_json::to_string(&e).unwrap();
        assert_eq!(json, r#"{"kind":"saved_server_list_changed"}"#);
    }

    #[test]
    fn loader_unavailable_serializes_with_tag() {
        let e = Error::LoaderUnavailable {
            loader: "fabric".into(),
            mc_version: "1.6.4".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"loader_unavailable""#),
            "got: {json}"
        );
        assert!(json.contains(r#""loader":"fabric""#), "got: {json}");
        assert!(json.contains(r#""mc_version":"1.6.4""#), "got: {json}");
    }

    #[test]
    fn loader_list_gap_errors_serialize_with_tags() {
        let e = Error::LoaderBuildsNotOffered {
            loader: "neoforge".into(),
            mc_version: "26.1-snapshot-1".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"loader_builds_not_offered""#),
            "got: {json}"
        );
        assert!(json.contains(r#""loader":"neoforge""#), "got: {json}");
        assert!(
            json.contains(r#""mc_version":"26.1-snapshot-1""#),
            "got: {json}"
        );

        let e = Error::LoaderVersionsUnreadable {
            loader: "neoforge".into(),
            mc_version: "26.4".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"loader_versions_unreadable""#),
            "got: {json}"
        );
        assert!(json.contains(r#""loader":"neoforge""#), "got: {json}");
        assert!(json.contains(r#""mc_version":"26.4""#), "got: {json}");
    }

    #[test]
    fn last_instance_serializes_with_tag() {
        let e = Error::LastInstance;
        let json = serde_json::to_string(&e).unwrap();
        assert!(json.contains(r#""kind":"last_instance""#), "got: {json}");
    }

    #[test]
    fn no_version_selected_serializes_with_tag() {
        let e = Error::NoVersionSelected;
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"no_version_selected""#),
            "got: {json}"
        );
    }

    #[test]
    fn instance_not_found_carries_id() {
        let e = Error::InstanceNotFound {
            id: "3f4a-bbbb".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"instance_not_found""#),
            "got: {json}"
        );
        assert!(json.contains(r#""id":"3f4a-bbbb""#), "got: {json}");
    }

    #[test]
    fn forge_promotions_unavailable_serializes_with_tag() {
        let e = Error::ForgePromotionsUnavailable {
            flavor: "forge".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"forge_promotions_unavailable""#),
            "got: {json}"
        );
        assert!(json.contains(r#""flavor":"forge""#), "got: {json}");
    }

    #[test]
    fn forge_maven_metadata_parse_failed_carries_details() {
        let e = Error::ForgeMavenMetadataParseFailed {
            details: "unexpected EOF".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"forge_maven_metadata_parse_failed""#),
            "got: {json}"
        );
        assert!(
            json.contains(r#""details":"unexpected EOF""#),
            "got: {json}"
        );
    }

    #[test]
    fn forge_installer_corrupted_carries_context() {
        let e = Error::ForgeInstallerCorrupted {
            mc: "1.20.4".into(),
            fv: "49.0.49".into(),
            details: "missing install_profile.json".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"forge_installer_corrupted""#),
            "got: {json}"
        );
        assert!(json.contains(r#""mc":"1.20.4""#), "got: {json}");
        assert!(json.contains(r#""fv":"49.0.49""#), "got: {json}");
    }

    #[test]
    fn forge_unsupported_processor_carries_coord() {
        let e = Error::ForgeUnsupportedProcessor {
            coord: "net.example:tool:1.0".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"forge_unsupported_processor""#),
            "got: {json}"
        );
        assert!(
            json.contains(r#""coord":"net.example:tool:1.0""#),
            "got: {json}"
        );
    }

    #[test]
    fn client_jar_invalid_says_which_jar_and_whether_it_is_missing() {
        let e = Error::ClientJarInvalid {
            mc_version: "1.20.1".into(),
            missing: true,
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"client_jar_invalid""#),
            "got: {json}"
        );
        assert!(json.contains(r#""mc_version":"1.20.1""#), "got: {json}");
        assert!(json.contains(r#""missing":true"#), "got: {json}");
    }

    #[test]
    fn forge_processor_output_mismatch_carries_processor_and_details() {
        let e = Error::ForgeProcessorOutputMismatch {
            processor: "net.minecraftforge:jarsplitter:1.1.4".into(),
            details: "x.jar: expected aa, got bb".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"forge_processor_output_mismatch""#),
            "got: {json}"
        );
        assert!(
            json.contains(r#""details":"x.jar: expected aa, got bb""#),
            "got: {json}"
        );
    }

    #[test]
    fn forge_patcher_failed_carries_processor_name() {
        let e = Error::ForgePatcherFailed {
            processor: "BinaryPatcher".into(),
            details: "lzma decode error".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"forge_patcher_failed""#),
            "got: {json}"
        );
        assert!(
            json.contains(r#""processor":"BinaryPatcher""#),
            "got: {json}"
        );
    }

    #[test]
    fn forge_mappings_missing_carries_mc() {
        let e = Error::ForgeMappingsMissing {
            mc: "1.20.4".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"forge_mappings_missing""#),
            "got: {json}"
        );
        assert!(json.contains(r#""mc":"1.20.4""#), "got: {json}");
    }

    #[test]
    fn instance_name_empty_serializes_with_tag() {
        let e = Error::InstanceNameEmpty;
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"instance_name_empty""#),
            "got: {json}"
        );
    }

    #[test]
    fn dir_locked_serializes_with_tag_and_name() {
        let e = Error::InstanceDirLocked {
            name: "My-Pack".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"instance_dir_locked""#),
            "got: {json}"
        );
        assert!(json.contains(r#""name":"My-Pack""#), "got: {json}");
    }

    #[test]
    fn dir_name_taken_serializes_with_tag_and_name() {
        let e = Error::InstanceDirNameTaken {
            name: "Pack".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"instance_dir_name_taken""#),
            "got: {json}"
        );
        assert!(json.contains(r#""name":"Pack""#), "got: {json}");
    }

    #[test]
    fn path_not_launchable_carries_the_data_root_flag() {
        let json = serde_json::to_string(&Error::PathNotLaunchable { data_root: true }).unwrap();
        assert!(
            json.contains(r#""kind":"path_not_launchable""#),
            "got: {json}"
        );
        assert!(json.contains(r#""data_root":true"#), "got: {json}");
    }

    #[test]
    fn instance_name_too_long_carries_max_and_actual() {
        let e = Error::InstanceNameTooLong {
            max: 32,
            actual: 50,
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"instance_name_too_long""#),
            "got: {json}"
        );
        assert!(json.contains(r#""max":32"#), "got: {json}");
        assert!(json.contains(r#""actual":50"#), "got: {json}");
    }

    #[test]
    fn offline_name_invalid_serializes_with_tag_and_reason() {
        let e = Error::OfflineNameInvalid {
            name: "Игрок".into(),
            reason: crate::accounts::offline_name::OfflineNameRejection::InvalidChars,
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"offline_name_invalid""#),
            "got: {json}"
        );
        assert!(json.contains(r#""reason":"invalid_chars""#), "got: {json}");
        assert!(json.contains(r#""name":"Игрок""#), "got: {json}");
    }

    #[test]
    fn mods_network_serializes_with_tag() {
        let e = Error::ModsNetwork {
            url: "https://api.modrinth.com/v2/search".into(),
            failure: NetworkFailure::Timeout,
            details: "timeout".into(),
        };
        let j = serde_json::to_string(&e).unwrap();
        assert!(j.contains(r#""kind":"mods_network""#), "got: {j}");
        assert!(j.contains(r#""url":"https://api.modrinth.com/v2/search""#));
    }

    #[test]
    fn mods_platform_unreachable_serializes_with_tag() {
        let e = Error::ModsPlatformUnreachable {
            url: "https://api.curseforge.com/v1/mods/search".into(),
        };
        let j = serde_json::to_string(&e).unwrap();
        assert!(
            j.contains(r#""kind":"mods_platform_unreachable""#),
            "got: {j}"
        );
        assert!(j.contains(r#""url":"https://api.curseforge.com/v1/mods/search""#));
    }

    #[test]
    fn keyring_serialises_its_op() {
        let e = Error::Keyring {
            op: KeyringOp::Write,
            details: "x".into(),
        };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"kind":"keyring","op":"write","details":"x"}"#
        );
    }

    #[test]
    fn update_blocked_serializes_its_block() {
        // The frontend picks the sentence from `block`: it must cross the wire
        // as the same bare token `restart_blocked` answers with.
        let e = Error::UpdateBlocked {
            block: crate::data_root::blockers::RestartBlock::Running,
        };
        let j = serde_json::to_string(&e).unwrap();
        assert!(j.contains(r#""kind":"update_blocked""#), "got: {j}");
        assert!(j.contains(r#""block":"running""#), "got: {j}");
    }

    #[test]
    fn mods_platform_auth_carries_kind() {
        let e = Error::ModsPlatformAuth {
            kind: ModsAuthKind::Missing,
        };
        let j = serde_json::to_string(&e).unwrap();
        assert!(j.contains(r#""kind":"mods_platform_auth""#), "got: {j}");
        assert!(j.contains(r#""kind_detail":"missing""#), "got: {j}");
    }

    #[test]
    fn mod_version_not_for_instance_carries_both_sides_typed() {
        // (pin) The wire format the frontend's confirmation is built from.
        // Loaders cross as the snake_case `LoaderKind` tags, never as display
        // names — the UI owns capitalisation and language.
        let e = Error::ModVersionNotForInstance {
            version_mc: vec!["1.20.1".into(), "1.20.2".into()],
            version_loaders: vec![crate::instances::schema::LoaderKind::Fabric],
            instance_mc: "1.21.1".into(),
            instance_loader: crate::instances::schema::LoaderKind::NeoForge,
        };
        let j = serde_json::to_string(&e).unwrap();
        assert!(
            j.contains(r#""kind":"mod_version_not_for_instance""#),
            "got: {j}"
        );
        assert!(
            j.contains(r#""version_mc":["1.20.1","1.20.2"]"#),
            "got: {j}"
        );
        assert!(j.contains(r#""version_loaders":["fabric"]"#), "got: {j}");
        assert!(j.contains(r#""instance_mc":"1.21.1""#), "got: {j}");
        assert!(j.contains(r#""instance_loader":"neoforge""#), "got: {j}");
    }

    #[test]
    fn mods_sha1_mismatch_carries_expected_and_got() {
        let e = Error::ModsSha1Mismatch {
            expected: "aaa".into(),
            got: "bbb".into(),
        };
        let j = serde_json::to_string(&e).unwrap();
        assert!(j.contains(r#""kind":"mods_sha1_mismatch""#));
        assert!(j.contains(r#""expected":"aaa""#));
        assert!(j.contains(r#""got":"bbb""#));
    }

    #[test]
    fn mods_filename_conflict_carries_both_hashes() {
        let e = Error::ModsFilenameConflict {
            filename: "jei.jar".into(),
            existing_sha: "111".into(),
            incoming_sha: "222".into(),
        };
        let j = serde_json::to_string(&e).unwrap();
        assert!(j.contains(r#""kind":"mods_filename_conflict""#));
        assert!(j.contains(r#""filename":"jei.jar""#));
    }

    #[test]
    fn mods_already_installed_names_the_installed_mod() {
        let e = Error::ModsAlreadyInstalled {
            name: "Fabric API".into(),
        };
        let j = serde_json::to_string(&e).unwrap();
        assert_eq!(
            j,
            r#"{"kind":"mods_already_installed","name":"Fabric API"}"#
        );
    }

    #[test]
    fn modpack_invalid_archive_serializes() {
        let e = Error::ModpackInvalidArchive {
            details: "not zip".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"modpack_invalid_archive""#),
            "got: {json}"
        );
        assert!(json.contains(r#""details":"not zip""#), "got: {json}");
    }

    /// The cause crosses the IPC boundary typed, nested — not as its English
    /// `Display` text — so the UI words it in the user's language.
    #[test]
    fn modpack_update_rolled_back_carries_its_cause_typed() {
        let e = Error::ModpackUpdateRolledBack {
            file_name: None,
            cause: Box::new(Error::ModsFilenameConflict {
                filename: "c.jar".into(),
                existing_sha: "e".into(),
                incoming_sha: "i".into(),
            }),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"modpack_update_rolled_back""#),
            "got: {json}"
        );
        assert!(json.contains(r#""file_name":null"#), "got: {json}");
        assert!(
            json.contains(r#""cause":{"kind":"mods_filename_conflict","filename":"c.jar","#),
            "got: {json}"
        );
    }

    #[test]
    fn content_update_rollback_incomplete_carries_its_cause_and_what_stayed() {
        let e = Error::ContentUpdateRollbackIncomplete {
            folder: "f-kept".into(),
            cause: Box::new(Error::InstanceBusy),
            stuck: vec!["mods/a.jar (name taken)".into()],
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"content_update_rollback_incomplete""#),
            "got: {json}"
        );
        assert!(json.contains(r#""folder":"f-kept""#), "got: {json}");
        assert!(
            json.contains(r#""cause":{"kind":"instance_busy"}"#),
            "got: {json}"
        );
        assert!(
            json.contains(r#""stuck":["mods/a.jar (name taken)"]"#),
            "got: {json}"
        );
    }

    #[test]
    fn content_update_unfinished_serializes() {
        let e = Error::ContentUpdateUnfinished { folder: "f".into() };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"content_update_unfinished""#),
            "got: {json}"
        );
    }

    #[test]
    fn modpack_format_unknown_serializes_as_unit() {
        let e = Error::ModpackFormatUnknown;
        let json = serde_json::to_string(&e).unwrap();
        assert_eq!(json, r#"{"kind":"modpack_format_unknown"}"#);
    }

    #[test]
    fn modpack_partial_failure_serializes_with_list() {
        let e = Error::ModpackPartialFailure {
            instance_id: "abc".into(),
            failed: vec![("mods/foo.jar".into(), "404 from cdn".into())],
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"modpack_partial_failure""#),
            "got: {json}"
        );
        assert!(json.contains(r#""instance_id":"abc""#), "got: {json}");
        assert!(
            json.contains(r#""failed":[["mods/foo.jar","404 from cdn"]]"#),
            "got: {json}"
        );
    }

    #[test]
    fn host_not_allowed_serializes_with_tag_and_url() {
        let e = Error::HostNotAllowed {
            url: "http://evil.example/x".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(json.contains(r#""kind":"host_not_allowed""#), "got: {json}");
        assert!(
            json.contains(r#""url":"http://evil.example/x""#),
            "got: {json}"
        );
    }

    #[test]
    fn world_import_not_a_world_serializes_as_unit() {
        let e = Error::WorldImportNotAWorld;
        let json = serde_json::to_string(&e).unwrap();
        assert_eq!(json, r#"{"kind":"world_import_not_a_world"}"#);
    }

    #[test]
    fn world_import_unsupported_source_serializes_as_unit() {
        let e = Error::WorldImportUnsupportedSource;
        let json = serde_json::to_string(&e).unwrap();
        assert_eq!(json, r#"{"kind":"world_import_unsupported_source"}"#);
    }

    #[test]
    fn world_import_invalid_archive_carries_details() {
        let e = Error::WorldImportInvalidArchive {
            details: "unsafe path: ../x".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"world_import_invalid_archive""#),
            "got: {json}"
        );
        assert!(
            json.contains(r#""details":"unsafe path: ../x""#),
            "got: {json}"
        );
    }

    #[test]
    fn world_import_too_large_carries_size_and_cap() {
        let e = Error::WorldImportTooLarge {
            size: 3.0,
            cap: 2.0,
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"world_import_too_large""#),
            "got: {json}"
        );
        assert!(json.contains(r#""size":3"#), "got: {json}");
        assert!(json.contains(r#""cap":2"#), "got: {json}");
    }

    #[test]
    fn data_location_busy_serializes_as_unit() {
        let e = Error::DataLocationBusy;
        let json = serde_json::to_string(&e).unwrap();
        assert_eq!(json, r#"{"kind":"data_location_busy"}"#);
    }

    #[test]
    fn data_location_invalid_carries_reason() {
        let e = Error::DataLocationInvalid {
            reason: "NotEmpty".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"data_location_invalid""#),
            "got: {json}"
        );
        assert!(json.contains(r#""reason":"NotEmpty""#), "got: {json}");
    }

    #[test]
    fn data_location_migration_failed_carries_reason_and_the_two_recovery_facts() {
        let e = Error::DataLocationMigrationFailed {
            reason: "copy interrupted".into(),
            partial_copy_left: Some("D:\\Games\\LucernaData".into()),
            restore_incomplete: true,
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"data_location_migration_failed""#),
            "got: {json}"
        );
        assert!(
            json.contains(r#""reason":"copy interrupted""#),
            "got: {json}"
        );
        assert!(
            json.contains(r#""partial_copy_left":"D:\\Games\\LucernaData""#),
            "got: {json}"
        );
        assert!(json.contains(r#""restore_incomplete":true"#), "got: {json}");
    }

    #[test]
    fn data_move_failed_constructor_means_nothing_was_left_behind() {
        let e = Error::data_move_failed("verify mismatch");
        let json = serde_json::to_string(&e).unwrap();
        assert!(json.contains(r#""partial_copy_left":null"#), "got: {json}");
        assert!(
            json.contains(r#""restore_incomplete":false"#),
            "got: {json}"
        );
    }

    #[test]
    fn data_relocation_in_progress_says_whether_a_restart_is_required() {
        let e = Error::DataRelocationInProgress {
            restart_required: true,
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains(r#""kind":"data_relocation_in_progress""#),
            "got: {json}"
        );
        assert!(json.contains(r#""restart_required":true"#), "got: {json}");
    }

    #[test]
    fn data_root_unreachable_names_the_path_and_the_problem() {
        let e = Error::DataRootUnreachable {
            path: "/media/usb/Lucerna".into(),
            problem: crate::data_root::FolderProblem::Missing,
        };
        let json = serde_json::to_string(&e).expect("serialize");
        assert_eq!(
            json,
            r#"{"kind":"data_root_unreachable","path":"/media/usb/Lucerna","problem":{"kind":"missing"}}"#
        );
    }

    #[test]
    fn data_location_unavailable_serializes_as_unit() {
        let e = Error::DataLocationUnavailable;
        let json = serde_json::to_string(&e).unwrap();
        assert_eq!(json, r#"{"kind":"data_location_unavailable"}"#);
    }

    #[test]
    fn level_dat_parse_serializes_with_its_kind_and_reason() {
        let e = Error::LevelDatParse {
            reason: "invalid tag id 99".into(),
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "level_dat_parse");
        assert_eq!(v["reason"], "invalid tag id 99");
    }

    #[test]
    fn datapack_invalid_serializes_with_tag_filename_and_typed_reason() {
        let e = Error::DatapackInvalid {
            filename: "Faithful.zip".into(),
            reason: DatapackRejection::IsAResourcePack,
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "datapack_invalid");
        assert_eq!(v["filename"], "Faithful.zip");
        // The reason is a typed enum tag, not a hand-written English sentence —
        // that's the whole point (see `DatapackRejection`'s doc comment).
        assert_eq!(v["reason"], "is_a_resource_pack");
    }

    #[test]
    fn l10n_translation_invalid_serializes_with_tag_key_and_nested_reason() {
        let e = Error::L10nTranslationInvalid {
            key: "item.create.wrench".into(),
            reason: crate::l10n::validate::FormatError::UnsupportedSpecifier { specifier: 'd' },
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "l10n_translation_invalid");
        assert_eq!(v["key"], "item.create.wrench");
        // `FormatError` is itself internally tagged with `kind`; nested under
        // `reason` this cannot collide with the outer `Error`'s own `kind`.
        assert_eq!(v["reason"]["kind"], "unsupported_specifier");
        assert_eq!(v["reason"]["specifier"], "d");
    }

    #[test]
    fn l10n_format_unknown_carries_mc_version() {
        let e = Error::L10nFormatUnknown {
            mc_version: "1.20.1".into(),
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "l10n_format_unknown");
        assert_eq!(v["mc_version"], "1.20.1");
    }

    #[test]
    fn l10n_format_too_old_carries_mc_version() {
        let e = Error::L10nFormatTooOld {
            mc_version: "1.12.2".into(),
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "l10n_format_too_old");
        assert_eq!(v["mc_version"], "1.12.2");
    }

    #[test]
    fn l10n_namespace_invalid_serializes_with_tag_and_namespace() {
        let e = Error::L10nNamespaceInvalid {
            namespace: "../../evil".into(),
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "l10n_namespace_invalid");
        assert_eq!(v["namespace"], "../../evil");
    }

    #[test]
    fn l10n_lang_invalid_serializes_with_tag_and_lang() {
        let e = Error::L10nLangInvalid {
            lang: "../../evil".into(),
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "l10n_lang_invalid");
        assert_eq!(v["lang"], "../../evil");
    }

    #[test]
    fn world_restore_stranded_serializes_with_its_tag_and_fields() {
        let e = Error::WorldRestoreStranded {
            world_folder: "My World".into(),
            recovered_at: ".tmp-restoring-My World-0".into(),
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "world_restore_stranded");
        assert_eq!(v["world_folder"], "My World");
        // A bare segment, never a path: this string is interpolated into a fully
        // translated sentence, and a filesystem path inside one is what the
        // typed variant exists to avoid.
        assert_eq!(v["recovered_at"], ".tmp-restoring-My World-0");
    }

    #[test]
    fn world_import_partial_left_serializes_with_its_tag_and_field() {
        let e = Error::WorldImportPartialLeft {
            folder_name: "World (2)".into(),
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "world_import_partial_left");
        assert_eq!(v["folder_name"], "World (2)");
    }

    #[test]
    fn world_migrate_partial_left_serializes_with_its_tag_and_fields() {
        let e = Error::WorldMigratePartialLeft {
            folder_name: ".tmp-migrate-Base-1".into(),
            target_instance: "Survival 1.21".into(),
            only_copy: false,
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "world_migrate_partial_left");
        assert_eq!(v["folder_name"], ".tmp-migrate-Base-1");
        assert_eq!(v["only_copy"], false);
        // The display NAME, so the sentence can point at a specific instance.
        assert_eq!(v["target_instance"], "Survival 1.21");
    }

    #[test]
    fn transfer_instance_busy_names_the_instance_and_its_role() {
        let e = Error::TransferInstanceBusy {
            instance_name: "Old pack".into(),
            role: TransferRole::Source,
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "transfer_instance_busy");
        assert_eq!(v["instance_name"], "Old pack");
        assert_eq!(v["role"], "source");
    }

    #[test]
    fn transfer_refused_carries_a_tagged_refusal() {
        let e = Error::TransferRefused {
            refusal: crate::instances::transfer::Refusal::PrefixClash {
                rel: "schematics".into(),
            },
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "transfer_refused");
        assert_eq!(v["refusal"]["kind"], "prefix_clash");
        assert_eq!(v["refusal"]["rel"], "schematics");
    }

    #[test]
    fn world_migrate_instance_running_serializes_role_as_snake_case_tag() {
        let e = Error::WorldMigrateInstanceRunning {
            instance_name: "Creative Lab".into(),
            role: MigrationRole::Target,
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "world_migrate_instance_running");
        assert_eq!(v["instance_name"], "Creative Lab");
        // `format-error.ts` switches on exactly this string to pick the
        // translated role word; the enum name must never cross the boundary.
        assert_eq!(v["role"], "target");
        assert_eq!(
            Error::WorldMigrateInstanceRunning {
                instance_name: "Creative Lab".into(),
                role: MigrationRole::Source,
            }
            .to_string(),
            "Instance Creative Lab is running; it is the Source of this migration"
        );
    }
}
