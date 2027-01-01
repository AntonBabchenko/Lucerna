use super::*;

use crate::error::Error;
use crate::mods::installed::{self, PackOrigin};
use crate::mods::modpack::friend::apply::{self as friend_apply, Compare, FriendApply};
use crate::mods::modpack::friend::connect::{self, ConnectBuild};
use crate::mods::modpack::friend::format::{self, Includes};
use crate::mods::modpack::friend::save::{self, FriendSaveOptions, FriendSaveOutcome, Now, Sites};
use crate::mods::modpack::friend::view::{self, FriendDiff, FriendStatus, FriendTarget, HostNow};
use crate::mods::modpack::friend::{state, travel};

// =========================================================================
// Playing with a friend: the host's file, and updating from it
// =========================================================================

const MODRINTH: &str = "https://api.modrinth.com";
const CURSEFORGE: &str = "https://api.curseforge.com";

/// What the card says: when the last file was saved and what changed since.
#[tauri::command]
#[specta::specta]
pub async fn friend_status(
    app: tauri::AppHandle,
    instance_id: String,
) -> Result<FriendStatus, Error> {
    let root = instance_root(&app, &instance_id)?;
    let inst = crate::instances::read_instance(&app, &instance_id)?;
    let host = state::read(&root).await?;
    let mods = installed::list(&root).await?;
    Ok(view::status(
        host.as_ref().and_then(|h| h.last.as_ref()),
        &HostNow {
            mods: &mods,
            mc_version: &inst.mc_version,
            loader: inst.loader,
            loader_version: inst.loader_version.as_deref(),
        },
    ))
}

/// What a file saved now would hold.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct FriendPreview {
    pub mods: u32,
    /// Mods no site gives out: their jars would lie in the file itself.
    pub inside: Vec<String>,
    pub has_resourcepacks: bool,
    pub has_shaderpacks: bool,
}

/// Asks the sites, so that `inside` is true; offline it is an error.
#[tauri::command]
#[specta::specta]
pub async fn friend_preview(
    app: tauri::AppHandle,
    instance_id: String,
) -> Result<FriendPreview, Error> {
    let root = instance_root(&app, &instance_id)?;
    let mc = root.join(".minecraft");
    let holds = |dir: &str| {
        crate::content_root::has_content(&mc.join(dir), crate::content_root::Expect::Dir)
    };
    let has_resourcepacks = holds("resourcepacks")?;
    let has_shaderpacks = holds("shaderpacks")?;
    let mods: Vec<_> = installed::list(&root)
        .await?
        .into_iter()
        .filter(travel::travels)
        .collect();
    let key = crate::mods::curseforge::keyring::resolve();
    let ways = travel::resolve(&mods, MODRINTH, CURSEFORGE, key.as_deref()).await?;
    Ok(FriendPreview {
        mods: mods.len() as u32,
        inside: mods
            .iter()
            .zip(&ways)
            .filter(|(_, way)| **way == travel::Travel::Inside)
            .map(|(m, _)| m.name.clone())
            .collect(),
        has_resourcepacks,
        has_shaderpacks,
    })
}

/// Save the file for a friend at `dest_path`. Under the shared claim, so that an
/// update cannot change the set while it is being read.
#[tauri::command]
#[specta::specta]
pub async fn friend_save(
    app: tauri::AppHandle,
    instance_id: String,
    options: FriendSaveOptions,
    dest_path: String,
    on_progress: Channel<crate::mods::modpack::export::ModpackExportProgress>,
) -> Result<FriendSaveOutcome, Error> {
    let claim = crate::instances::maintenance::claim_shared_write(&instance_id)?;
    let dest = std::path::Path::new(&dest_path);
    crate::pathsafe::validate_export_dest(&app, dest, None, &["mrpack"])?;
    let root = instance_root(&app, &instance_id)?;
    let inst = crate::instances::read_instance(&app, &instance_id)?;
    let mods = installed::list(&root).await?;
    let key = crate::mods::curseforge::keyring::resolve();
    let now = chrono::Local::now();
    let saved = save::save(
        &root,
        &inst,
        &mods,
        options,
        dest,
        Now {
            day: &now.format("%Y-%m-%d").to_string(),
            unix_ms: now.timestamp_millis() as f64,
        },
        Sites {
            modrinth: MODRINTH,
            curseforge: CURSEFORGE,
            curseforge_key: key.as_deref(),
        },
        &move |p| {
            let _ = on_progress.send(p);
        },
    )
    .await;
    drop(claim);
    saved
}

/// A friend's file, read once.
struct FriendFile {
    bytes: Vec<u8>,
    summary: ModpackSummary,
    includes: Includes,
    sha256: String,
}

async fn read_friend_file(path: &str) -> Result<FriendFile, Error> {
    use sha2::{Digest, Sha256};
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|e| Error::io(path, e))?;
    let summary = modpack::import::inspect(&bytes, CURSEFORGE).await?;
    let entry = format::read(&bytes)?.ok_or(Error::ModpackFormatUnknown)?;
    Ok(FriendFile {
        sha256: hex::encode(Sha256::digest(&bytes)),
        includes: entry.includes,
        summary,
        bytes,
    })
}

/// The pack record of an instance made from this very set.
async fn origin_of(root: &std::path::Path, file: &FriendFile) -> Result<PackOrigin, Error> {
    let share_id = file.summary.share.as_ref().map(|s| s.share_id.as_str());
    installed::get_pack_origin(root)
        .await?
        .filter(|o| o.share.as_ref().map(|s| s.share_id.as_str()) == share_id)
        .ok_or_else(|| Error::ModsNotFound {
            platform: "pack_origin".into(),
        })
}

#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct FriendTargets {
    /// Most recently brought up to date first.
    pub targets: Vec<FriendTarget>,
    /// Instances whose record could not be read: one of them may be a match.
    pub unreadable: Vec<String>,
}

/// The instances made from an earlier file of the same set as the one at `path`.
#[tauri::command]
#[specta::specta]
pub async fn friend_find_targets(
    app: tauri::AppHandle,
    path: String,
) -> Result<FriendTargets, Error> {
    let file = read_friend_file(&path).await?;
    let share_id = file.summary.share.map(|s| s.share_id).unwrap_or_default();
    let dir = crate::paths::instances_dir(&app).map_err(|e| Error::io("<instances_dir>", e))?;
    let mut out = FriendTargets {
        targets: Vec::new(),
        unreadable: Vec::new(),
    };
    for inst in crate::instances::scan::list_all(&dir) {
        let root = instance_root(&app, &inst.id)?;
        match installed::get_pack_origin(&root).await {
            Ok(origin) => out
                .targets
                .extend(view::target(&inst, origin.as_ref(), &share_id)),
            Err(e) => {
                crate::diag!("[friend] the record of {} cannot be read: {e}", inst.id);
                out.unreadable.push(inst.name);
            }
        }
    }
    out.targets
        .sort_by(|a, b| b.created_unix_ms.total_cmp(&a.created_unix_ms));
    Ok(out)
}

/// What the file at `path` would change in the instance. Writes nothing into it;
/// it may download new mods into the shared cache to tell what they are.
#[tauri::command]
#[specta::specta]
pub async fn friend_compute_update(
    app: tauri::AppHandle,
    instance_id: String,
    path: String,
) -> Result<FriendDiff, Error> {
    let root = instance_root(&app, &instance_id)?;
    let inst = crate::instances::read_instance(&app, &instance_id)?;
    let file = read_friend_file(&path).await?;
    let origin = origin_of(&root, &file).await?;
    let found = friend_apply::compare(
        &Compare {
            data_dir: &data_dir(&app)?,
            inst_root: &root,
            scan_cache: jar_scan_cache_path(&app).as_deref(),
            summary: &file.summary,
            includes: file.includes,
            archive: &file.bytes,
            old_origin: &origin,
        },
        &(Box::new(|_, _, _| {}) as crate::mods::install::ProgressFn),
    )
    .await?;
    Ok(view::describe(
        &found,
        &file.summary,
        &origin,
        &inst,
        file.sha256,
    ))
}

#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct FriendUpdateOutcome {
    pub instance: crate::instances::schema::InstanceWithStatus,
    pub inert_loader_jars: Vec<crate::mods::modpack::schema::InertLoaderJar>,
    pub details: Vec<crate::tasks::TaskDetail>,
    /// The folder with the user's own replaced files, when the Recycle Bin did
    /// not take them.
    pub left_in: Option<String>,
}

/// Bring the instance to the file at `path`, all or nothing. `expected_sha256` is
/// the one `friend_compute_update` returned: another file is refused, because the
/// user agreed to what that one changes. Runs under the exclusive maintenance
/// claim from the first read to the journal row, like `modpack_apply_update`.
#[tauri::command]
#[specta::specta]
#[allow(clippy::too_many_arguments)]
pub async fn friend_apply_update(
    app: tauri::AppHandle,
    instance_id: String,
    path: String,
    expected_sha256: String,
    backup_worlds: bool,
    take_sender_settings: bool,
    on_progress: Channel<ModpackProgress>,
    on_install_progress: Channel<crate::mods::install::ProgressTick>,
) -> Result<FriendUpdateOutcome, Error> {
    let claim = crate::instances::maintenance::claim_write(&instance_id)?;
    let root = instance_root(&app, &instance_id)?;
    let inst = crate::instances::read_instance(&app, &instance_id)?;
    let dd = data_dir(&app)?;
    let file = read_friend_file(&path).await?;
    if file.sha256 != expected_sha256 {
        return Err(Error::FriendFileChanged);
    }
    let origin = origin_of(&root, &file).await?;
    let scan_cache = jar_scan_cache_path(&app);
    let compare = Compare {
        data_dir: &dd,
        inst_root: &root,
        scan_cache: scan_cache.as_deref(),
        summary: &file.summary,
        includes: file.includes,
        archive: &file.bytes,
        old_origin: &origin,
    };
    let install_progress = install_progress_to(&on_install_progress);
    let found = friend_apply::compare(&compare, &install_progress).await?;
    let changes = view::describe(&found, &file.summary, &origin, &inst, String::new());
    download_all(
        &dd,
        &found.downloads(&file.summary),
        &on_progress,
        &install_progress,
    )
    .await?;
    if backup_worlds {
        back_up_all_worlds(&app, &instance_id, &on_progress).await?;
    }

    let _ = on_progress.send(ModpackProgress::ApplyingChanges);
    let applied = friend_apply::apply(
        FriendApply {
            compare,
            take_sender_settings,
            recycle: std::sync::Arc::new(crate::platform::recycle_bin::to_recycle_bin),
        },
        &install_progress,
    )
    .await;
    let applied = match applied {
        Ok(applied) => applied,
        Err(e) => {
            // The views that read the instance mid-swap read it again.
            let _ = crate::commands::ModsReconciled {
                instance_id: instance_id.clone(),
            }
            .emit(&app);
            return Err(e);
        }
    };
    let instance = crate::instances::read_with_status(&app, &instance_id)?;
    let report = crate::reports::mint_and_record(&root, applied.details.clone());
    crate::journal::record(
        &root,
        crate::journal::JournalEvent::Content {
            action: crate::journal::ContentAction::ModpackUpdated,
            subject: origin.project_name.clone(),
            from_version: Some(origin.version.clone()),
            to_version: Some(file.summary.version.clone()),
            affected: Some(
                (changes.added.len() + changes.updated.len() + changes.removed.len()) as f64,
            ),
            report_id: Some(report),
        },
    );
    drop(claim);
    let _ = on_progress.send(ModpackProgress::Done);
    Ok(FriendUpdateOutcome {
        instance,
        inert_loader_jars: applied.inert_loader_jars,
        details: applied.details,
        left_in: applied.left_in,
    })
}

/// The build of a connecting mod for this instance's Minecraft and loader.
/// `None`: Modrinth answered and has none.
#[tauri::command]
#[specta::specta]
pub async fn friend_connect_build(
    app: tauri::AppHandle,
    instance_id: String,
    project_id: String,
) -> Result<Option<ConnectBuild>, Error> {
    let inst = crate::instances::read_instance(&app, &instance_id)?;
    connect::build_for(MODRINTH, &project_id, &inst.mc_version, inst.loader).await
}
