//! Global mod jar store. Content-addressed by SHA-1.
//!
//! Layout: `{data_dir}/mod-cache/<sha1>.jar`.
//!
//! # These bytes are SHARED — do not write them in place
//!
//! An entry here is normally **hardlinked** into every instance that uses that
//! mod (see [`crate::mods::store`]), so the file has several names and one set
//! of bytes. Opening any of those names for writing — `fs::copy` included,
//! since it truncates its destination — rewrites the mod for every instance at
//! once, and zeroes it before the first byte lands. Every write in this module
//! therefore goes to a temp name and is renamed into place, which replaces one
//! directory entry and leaves the other links alone.
//!
//! Deleting an entry is safe and does not reclaim shared bytes: the instances'
//! links keep the file alive. That also means "clear the cache" frees only
//! entries nothing links to.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use sha1::{Digest, Sha1};
use tokio::fs;
use tokio::io::AsyncWriteExt;

use crate::error::Error;

/// Process-lifetime memo of cache entries already SHA-verified this session,
/// keyed by path → (mtime, size). The cache is content-addressed and written
/// only through SHA-guarded paths, so while a file's (mtime, size) are
/// unchanged a re-verify would re-hash identical bytes. This mattered during
/// modpack installs: after the concurrent pre-warm, every per-file
/// `fetch_to_cache` re-read the whole jar just to confirm the hash — a full
/// second pass over the pack. A memo hit turns that into one `stat`.
static VERIFIED: LazyLock<Mutex<HashMap<PathBuf, (SystemTime, u64)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn cache_root(data_dir: &Path) -> PathBuf {
    data_dir.join("mod-cache")
}

pub fn is_sha1(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn cache_path_for(data_dir: &Path, sha1_lower: &str) -> PathBuf {
    cache_root(data_dir).join(format!("{sha1_lower}.jar"))
}

/// True if a cache entry exists and its SHA-1 matches `expected`. If
/// the entry exists but the hash mismatches (rare; concurrent write or
/// disk corruption), delete it and return false so the caller falls
/// back to the cold path. Entries verified once this session are trusted
/// by (mtime, size) — see [`VERIFIED`].
///
/// The name often comes from a pack's index, so it must be a SHA-1: a path
/// would lead the eviction to a file outside the cache.
pub async fn verify_or_evict(data_dir: &Path, expected_sha1: &str) -> Result<bool, Error> {
    if !is_sha1(expected_sha1) {
        return Err(Error::ModsSha1Unavailable);
    }
    let path = cache_path_for(data_dir, expected_sha1);
    let meta = match fs::metadata(&path).await {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(io_to_cache_err(e)),
    };
    let stamp = meta.modified().ok().map(|mtime| (mtime, meta.len()));
    if let Some(stamp) = stamp {
        let memo = VERIFIED.lock().unwrap_or_else(|p| p.into_inner());
        if memo.get(&path) == Some(&stamp) {
            return Ok(true);
        }
    }
    let bytes = fs::read(&path).await.map_err(io_to_cache_err)?;
    let got = hex::encode(Sha1::digest(&bytes));
    if got.eq_ignore_ascii_case(expected_sha1) {
        if let Some(stamp) = stamp {
            VERIFIED
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(path, stamp);
        }
        Ok(true)
    } else {
        VERIFIED
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&path);
        fs::remove_file(&path).await.map_err(io_to_cache_err)?;
        Ok(false)
    }
}

/// Atomically write `bytes` to the cache, keyed by SHA-1. Returns the
/// final path. Returns `ModsSha1Mismatch` if the computed hash of
/// `bytes` does not match `expected_sha1`.
pub async fn write_bytes(
    data_dir: &Path,
    expected_sha1: &str,
    bytes: &[u8],
) -> Result<PathBuf, Error> {
    let got = hex::encode(Sha1::digest(bytes));
    if !got.eq_ignore_ascii_case(expected_sha1) {
        return Err(Error::ModsSha1Mismatch {
            expected: expected_sha1.into(),
            got,
        });
    }
    fs::create_dir_all(cache_root(data_dir))
        .await
        .map_err(io_to_cache_err)?;
    let final_path = cache_path_for(data_dir, &got);
    let tmp = final_path.with_extension("jar.tmp");
    let mut f = fs::File::create(&tmp).await.map_err(io_to_cache_err)?;
    f.write_all(bytes).await.map_err(io_to_cache_err)?;
    f.flush().await.map_err(io_to_cache_err)?;
    drop(f);
    fs::rename(&tmp, &final_path)
        .await
        .map_err(io_to_cache_err)?;
    Ok(final_path)
}

pub async fn size_bytes(data_dir: &Path) -> Result<u64, Error> {
    let root = cache_root(data_dir);
    if !fs::try_exists(&root).await.map_err(io_to_cache_err)? {
        return Ok(0);
    }
    let mut total = 0u64;
    let mut rd = fs::read_dir(&root).await.map_err(io_to_cache_err)?;
    while let Some(entry) = rd.next_entry().await.map_err(io_to_cache_err)? {
        let m = entry.metadata().await.map_err(io_to_cache_err)?;
        if m.is_file() {
            total = total.saturating_add(m.len());
        }
    }
    Ok(total)
}

pub async fn clear(data_dir: &Path) -> Result<u64, Error> {
    // Files are about to disappear — drop the session verify memo wholesale.
    VERIFIED.lock().unwrap_or_else(|p| p.into_inner()).clear();
    let root = cache_root(data_dir);
    if !fs::try_exists(&root).await.map_err(io_to_cache_err)? {
        return Ok(0);
    }
    let before = size_bytes(data_dir).await?;
    let mut rd = fs::read_dir(&root).await.map_err(io_to_cache_err)?;
    while let Some(entry) = rd.next_entry().await.map_err(io_to_cache_err)? {
        if entry.metadata().await.map_err(io_to_cache_err)?.is_file() {
            fs::remove_file(entry.path())
                .await
                .map_err(io_to_cache_err)?;
        }
    }
    Ok(before)
}

fn io_to_cache_err(e: std::io::Error) -> Error {
    Error::ModsCacheIo {
        details: e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn hash_of(s: &[u8]) -> String {
        hex::encode(Sha1::digest(s))
    }

    #[tokio::test]
    async fn write_and_verify_round_trip() {
        let td = TempDir::new().unwrap();
        let payload = b"hello world";
        let sha = hash_of(payload);
        let path = write_bytes(td.path(), &sha, payload).await.unwrap();
        assert!(path.exists());
        assert_eq!(path, cache_path_for(td.path(), &sha));
        assert!(verify_or_evict(td.path(), &sha).await.unwrap());
    }

    #[tokio::test]
    async fn write_with_wrong_hash_rejects() {
        let td = TempDir::new().unwrap();
        let err = write_bytes(td.path(), "0000000000000000000000000000000000000000", b"hi")
            .await
            .unwrap_err();
        matches!(err, Error::ModsSha1Mismatch { .. });
    }

    #[tokio::test]
    async fn verify_evicts_corrupt_entry() {
        let td = TempDir::new().unwrap();
        let sha = hash_of(b"original");
        write_bytes(td.path(), &sha, b"original").await.unwrap();
        fs::write(cache_path_for(td.path(), &sha), b"corrupted")
            .await
            .unwrap();
        assert!(!verify_or_evict(td.path(), &sha).await.unwrap());
        assert!(!cache_path_for(td.path(), &sha).exists());
    }

    /// The name comes from a pack's index. One that is a path must not lead the
    /// eviction to somebody's file.
    #[tokio::test]
    async fn a_name_that_is_no_sha1_reaches_no_file() {
        let td = TempDir::new().unwrap();
        let data = td.path().join("data");
        std::fs::create_dir_all(cache_root(&data)).unwrap();
        let own = td.path().join("own.jar");
        std::fs::write(&own, b"mine").unwrap();
        let absolute = td.path().join("own").display().to_string();
        for name in ["../../own", absolute.as_str(), "", "abc123"] {
            assert!(
                matches!(
                    verify_or_evict(&data, name).await,
                    Err(Error::ModsSha1Unavailable)
                ),
                "{name}"
            );
        }
        assert!(own.exists());
    }

    #[tokio::test]
    async fn size_and_clear() {
        let td = TempDir::new().unwrap();
        let s1 = hash_of(b"a");
        let s2 = hash_of(b"bb");
        write_bytes(td.path(), &s1, b"a").await.unwrap();
        write_bytes(td.path(), &s2, b"bb").await.unwrap();
        assert_eq!(size_bytes(td.path()).await.unwrap(), 3);
        let freed = clear(td.path()).await.unwrap();
        assert_eq!(freed, 3);
        assert_eq!(size_bytes(td.path()).await.unwrap(), 0);
    }
}
