//! What a host instance remembers about the files it gave out:
//! `<instance>/lucerna/share.json` (spec §3).
//!
//! A clone does not copy it, so a clone starts a set of its own. A file that
//! cannot be read is an error, never a reason to start over: a new id would stop
//! every friend's updates without a word.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use tokio::fs;

use crate::error::Error;
use crate::instances::schema::LoaderKind;
use crate::mods::platform::ModSource;

const FILE_NAME: &str = "share.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HostState {
    pub share_id: String,
    pub revision: u32,
    /// What the last saved file held. `None` until one is saved.
    #[serde(default)]
    pub last: Option<LastShare>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LastShare {
    pub at_unix_ms: f64,
    pub version: String,
    pub mc_version: String,
    pub loader: LoaderKind,
    pub loader_version: Option<String>,
    pub mods: Vec<SharedMod>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedMod {
    pub sha1: String,
    pub name: String,
    pub source: Option<ModSource>,
    pub project_id: Option<String>,
}

fn path(instance_root: &Path) -> PathBuf {
    crate::mods::installed::registry_dir(instance_root).join(FILE_NAME)
}

/// One lock per instance, held over a read and the write that follows it.
static LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

async fn lock(instance_root: &Path) -> tokio::sync::OwnedMutexGuard<()> {
    let gate = {
        // A poisoned map is still a valid map: under this lock there is only an
        // entry lookup and an `Arc` clone.
        let mut locks = LOCKS.lock().unwrap_or_else(|p| p.into_inner());
        Arc::clone(locks.entry(instance_root.to_path_buf()).or_default())
    };
    gate.lock_owned().await
}

async fn write(instance_root: &Path, state: &HostState) -> Result<(), Error> {
    let path = path(instance_root);
    let io = |e: std::io::Error| Error::io(path.display().to_string(), e);
    fs::create_dir_all(crate::mods::installed::registry_dir(instance_root))
        .await
        .map_err(io)?;
    let json =
        serde_json::to_vec_pretty(state).map_err(|e| Error::io(path.display().to_string(), e))?;
    let tmp = path.with_extension(format!(
        "json.tmp-{}-{}",
        std::process::id(),
        WRITE_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let written = match fs::write(&tmp, &json).await {
        Ok(()) => fs::rename(&tmp, &path).await,
        Err(e) => Err(e),
    };
    if let Err(e) = written {
        if let Err(left) = fs::remove_file(&tmp).await {
            crate::diag!("[friend] {} was left behind: {left}", tmp.display());
        }
        return Err(io(e));
    }
    Ok(())
}

/// `None` only when the instance never saved a file.
pub async fn read(instance_root: &Path) -> Result<Option<HostState>, Error> {
    let path = path(instance_root);
    match fs::read(&path).await {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| Error::io(path.display().to_string(), e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::io(path.display().to_string(), e)),
    }
}

/// The id and number for the next file, on disk before this returns: two
/// different files never carry one number, even when saving fails later.
pub async fn next_revision(instance_root: &Path) -> Result<HostState, Error> {
    let _guard = lock(instance_root).await;
    let state = match read(instance_root).await? {
        Some(s) => HostState {
            revision: s.revision.saturating_add(1),
            ..s
        },
        None => HostState {
            share_id: crate::instances::ids::new_id(),
            revision: 1,
            last: None,
        },
    };
    write(instance_root, &state).await?;
    Ok(state)
}

pub async fn record_last(instance_root: &Path, last: LastShare) -> Result<(), Error> {
    let _guard = lock(instance_root).await;
    let Some(state) = read(instance_root).await? else {
        // Saving mints the record before the file is written.
        return Err(Error::io(
            path(instance_root).display().to_string(),
            "the record of this set is gone",
        ));
    };
    write(
        instance_root,
        &HostState {
            last: Some(last),
            ..state
        },
    )
    .await
}

/// The version a file shows: the day, then `day (2)` for the next one that day.
pub fn version_label(today: &str, last: Option<&str>) -> String {
    let Some(rest) = last.and_then(|l| l.strip_prefix(today)) else {
        return today.to_string();
    };
    let number = rest
        .strip_prefix(" (")
        .and_then(|r| r.strip_suffix(')'))
        .and_then(|n| n.parse::<u32>().ok())
        .unwrap_or(1);
    format!("{today} ({})", number.saturating_add(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn last() -> LastShare {
        LastShare {
            at_unix_ms: 5.0,
            version: "2027-01-01".into(),
            mc_version: "26.2".into(),
            loader: LoaderKind::Fabric,
            loader_version: Some("0.19.3".into()),
            mods: vec![],
        }
    }

    #[tokio::test]
    async fn the_id_stays_and_the_number_grows() {
        let td = tempfile::tempdir().unwrap();
        assert_eq!(read(td.path()).await.unwrap(), None);
        let a = next_revision(td.path()).await.unwrap();
        let b = next_revision(td.path()).await.unwrap();
        assert_eq!((a.revision, b.revision), (1, 2));
        assert_eq!(a.share_id, b.share_id);
        assert_eq!(a.share_id.len(), 36);
        assert_eq!(read(td.path()).await.unwrap(), Some(b));
    }

    #[tokio::test]
    async fn the_last_file_is_remembered_across_the_next_number() {
        let td = tempfile::tempdir().unwrap();
        next_revision(td.path()).await.unwrap();
        record_last(td.path(), last()).await.unwrap();
        let s = next_revision(td.path()).await.unwrap();
        assert_eq!((s.revision, s.last), (2, Some(last())));
    }

    #[tokio::test]
    async fn an_unreadable_record_is_an_error_and_stays_as_it_is() {
        let td = tempfile::tempdir().unwrap();
        let p = path(td.path());
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"{broken").unwrap();
        assert!(read(td.path()).await.is_err());
        assert!(next_revision(td.path()).await.is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"{broken");
    }

    #[test]
    fn a_second_file_on_one_day_is_numbered() {
        for (last, want) in [
            (None, "2027-01-02"),
            (Some("2027-01-01"), "2027-01-02"),
            (Some("2027-01-01 (4)"), "2027-01-02"),
            (Some("2027-01-02"), "2027-01-02 (2)"),
            (Some("2027-01-02 (2)"), "2027-01-02 (3)"),
        ] {
            assert_eq!(version_label("2027-01-02", last), want, "{last:?}");
        }
    }
}
