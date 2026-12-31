use super::*;
use crate::error::Error;
use crate::themes::format::{Theme, ThemeRead};
use crate::themes::store::{self, ThemeEntry};

fn themes_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, Error> {
    crate::paths::themes_dir(app).map_err(|e| Error::io("<themes dir>", e))
}

/// File work off the async runtime; a panic in it is an error, not a crash.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|join| Err(Error::io("<themes>", join)))
}

/// Every imported theme, damaged files included.
#[tauri::command]
#[specta::specta]
pub async fn themes_list(app: tauri::AppHandle) -> Result<Vec<ThemeEntry>, Error> {
    let dir = themes_dir(&app)?;
    blocking(move || store::list(&dir)).await
}

/// Read the file the user picked. Writes nothing.
#[tauri::command]
#[specta::specta]
pub async fn theme_read(path: String) -> Result<ThemeRead, Error> {
    blocking(move || {
        store::read(std::path::Path::new(&path)).map_err(|problem| Error::ThemeInvalid { problem })
    })
    .await
}

/// Keep a theme, in place of the one `replace` names if given. Returns its id.
/// A new one never gets the id `avoid`: the saved choice may still name a theme
/// whose file is gone.
#[tauri::command]
#[specta::specta]
pub async fn theme_save(
    app: tauri::AppHandle,
    theme: Theme,
    replace: Option<String>,
    avoid: Option<String>,
) -> Result<String, Error> {
    crate::data_root::reject_if_root_unusable(&app)?;
    let dir = themes_dir(&app)?;
    blocking(move || store::save(&dir, &theme, replace.as_deref(), avoid.as_deref())).await
}

/// Move a theme's file to the recycle bin.
#[tauri::command]
#[specta::specta]
pub async fn theme_delete(app: tauri::AppHandle, id: String) -> Result<(), Error> {
    crate::data_root::reject_if_root_unusable(&app)?;
    let dir = themes_dir(&app)?;
    let path = blocking(move || store::locate(&dir, &id)).await?;
    let shown = path.display().to_string();
    crate::platform::recycle_bin::off_thread(path, crate::platform::recycle_bin::to_recycle_bin)
        .await
        .map_err(|e| Error::io(shown, e))
}
