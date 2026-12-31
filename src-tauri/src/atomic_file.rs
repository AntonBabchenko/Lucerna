//! Replace a file in one step. Shared by every store whose half-written file
//! would cost the user something: settings sync and imported themes.

use std::io;
use std::path::{Path, PathBuf};

/// Replace `target` with `bytes` in one step: a temp file of its own beside
/// it, flushed to disk, then a rename — a power cut leaves the old file or
/// the new one, never an empty one. The temp name is unique, so two writers
/// never share one. A temp left by a failed write or rename is removed; if
/// that removal fails too it is logged (the next write uses a new name).
///
/// The error names the path that failed, so a caller can report it.
pub(crate) fn replace(target: &Path, bytes: &[u8]) -> Result<(), (PathBuf, io::Error)> {
    let parent = target
        .parent()
        .ok_or_else(|| (target.to_path_buf(), io::Error::other("no parent folder")))?;
    std::fs::create_dir_all(parent).map_err(|e| (parent.to_path_buf(), e))?;
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = parent.join(format!(".{name}.{}.tmp", crate::instances::ids::new_id()));
    if let Err(e) = write_flushed(&tmp, bytes) {
        discard(&tmp);
        return Err((tmp, e));
    }
    if let Err(e) = std::fs::rename(&tmp, target) {
        discard(&tmp);
        return Err((target.to_path_buf(), e));
    }
    Ok(())
}

fn write_flushed(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Remove a temp file a failed write left; a failure is logged.
fn discard(tmp: &Path) {
    match std::fs::remove_file(tmp) {
        Ok(()) => {}
        Err(r) if r.kind() == io::ErrorKind::NotFound => {}
        Err(r) => crate::diag!(
            "atomic write: could not remove the temp file {} ({r})",
            tmp.display()
        ),
    }
}
