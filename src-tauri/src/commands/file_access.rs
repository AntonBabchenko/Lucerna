//! Limited file access of an instance: what the Security section shows and
//! changes. The work is in `isolation::service`.

use crate::error::{Error, Result};
use crate::isolation::service::{self, FileAccessInfo, FileAccessSaved};
use crate::isolation::AllowedFolder;

#[tauri::command]
#[specta::specta]
pub async fn file_access_info(app: tauri::AppHandle, id: String) -> Result<FileAccessInfo> {
    blocking(move || service::info(&app, &id)).await
}

/// Turn the limit on or off. On: seconds on a large instance, every file is
/// looked at.
#[tauri::command]
#[specta::specta]
pub async fn set_file_access(
    app: tauri::AppHandle,
    id: String,
    on: bool,
) -> Result<FileAccessSaved> {
    crate::data_root::reject_if_root_unusable(&app)?;
    let claim = crate::instances::maintenance::claim_write(&id)?;
    let saved = blocking(move || {
        if on {
            service::turn_on(&app, &id)
        } else {
            service::turn_off(&app, &id)
        }
    })
    .await;
    drop(claim);
    saved
}

/// Replace the list of folders outside the instance that its game may open.
#[tauri::command]
#[specta::specta]
pub async fn set_file_access_folders(
    app: tauri::AppHandle,
    id: String,
    folders: Vec<AllowedFolder>,
) -> Result<FileAccessSaved> {
    crate::data_root::reject_if_root_unusable(&app)?;
    let claim = crate::instances::maintenance::claim_write(&id)?;
    let saved = blocking(move || service::set_folders(&app, &id, folders)).await;
    drop(claim);
    saved
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| Error::io("<limited file access>", e))?
}
