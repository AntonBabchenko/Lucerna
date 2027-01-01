//! The mod groups of the installed list (`mods::groups`, `mods::group_facts`).
//! Offline. Every writer answers with the fresh view, so the list never has to
//! guess what an edit did.

use super::{instance_root, jar_scan_cache_path};
use crate::error::Result;
use crate::instances::maintenance;
use crate::mods::group_facts::{self, ModGroupsView};
use crate::mods::groups::{self, Group, GroupTarget, JarIdentity, MoveDirection};
use crate::mods::preflight::ParsedInstance;

async fn parsed(
    app: &tauri::AppHandle,
    instance_id: &str,
) -> Result<(std::path::PathBuf, ParsedInstance)> {
    let root = instance_root(app, instance_id)?;
    let inst = crate::instances::read_instance(app, instance_id)?;
    let parsed = crate::mods::preflight::parse_instance(
        &root,
        jar_scan_cache_path(app).as_deref(),
        inst.loader,
        &inst.mc_version,
        inst.loader_version.as_deref(),
    )
    .await?;
    Ok((root, parsed))
}

async fn edited(
    app: &tauri::AppHandle,
    instance_id: &str,
    change: impl FnOnce(&mut Vec<Group>, &[JarIdentity]) -> Result<()>,
) -> Result<ModGroupsView> {
    let (root, parsed) = parsed(app, instance_id).await?;
    let jars = group_facts::identities(&parsed);
    let groups = groups::edit(&root, &jars, |g| change(g, &jars)).await?;
    group_facts::view(&root, &parsed, groups).await
}

/// Whether the profile has groups of its own. Reads the sidecar only, no jar: it
/// decides if the list opens in sections when nothing is remembered.
#[tauri::command]
#[specta::specta]
pub async fn mods_groups_exist(app: tauri::AppHandle, instance_id: String) -> Result<bool> {
    let root = instance_root(&app, &instance_id)?;
    Ok(!groups::load(&root).await?.is_empty())
}

/// Everything the sections are built from. Opens every jar the scan cache does
/// not know yet.
#[tauri::command]
#[specta::specta]
pub async fn mods_groups_view(app: tauri::AppHandle, instance_id: String) -> Result<ModGroupsView> {
    let (root, parsed) = parsed(&app, &instance_id).await?;
    let groups = groups::load(&root).await?;
    group_facts::view(&root, &parsed, groups).await
}

/// Put mods into a group, a new one included, or out of any.
#[tauri::command]
#[specta::specta]
pub async fn mods_group_assign(
    app: tauri::AppHandle,
    instance_id: String,
    sha1s: Vec<String>,
    target: GroupTarget,
) -> Result<ModGroupsView> {
    let write = maintenance::claim_shared_write(&instance_id)?;
    let view = edited(&app, &instance_id, |g, jars| {
        groups::assign(g, jars, &sha1s, target)
    })
    .await?;
    drop(write);
    Ok(view)
}

#[tauri::command]
#[specta::specta]
pub async fn mods_group_rename(
    app: tauri::AppHandle,
    instance_id: String,
    id: String,
    name: String,
) -> Result<ModGroupsView> {
    let write = maintenance::claim_shared_write(&instance_id)?;
    let view = edited(&app, &instance_id, |g, _| groups::rename(g, &id, &name)).await?;
    drop(write);
    Ok(view)
}

/// One place up or down among the user's groups.
#[tauri::command]
#[specta::specta]
pub async fn mods_group_move(
    app: tauri::AppHandle,
    instance_id: String,
    id: String,
    direction: MoveDirection,
) -> Result<ModGroupsView> {
    let write = maintenance::claim_shared_write(&instance_id)?;
    let view = edited(&app, &instance_id, |g, _| groups::shift(g, &id, direction)).await?;
    drop(write);
    Ok(view)
}

/// Forget the group. Its mods stay installed and keep their state.
#[tauri::command]
#[specta::specta]
pub async fn mods_group_delete(
    app: tauri::AppHandle,
    instance_id: String,
    id: String,
) -> Result<ModGroupsView> {
    let write = maintenance::claim_shared_write(&instance_id)?;
    let view = edited(&app, &instance_id, |g, _| groups::delete(g, &id)).await?;
    drop(write);
    Ok(view)
}
