//! Server export + SFTP upload. ALL SSH/SFTP client construction lives in this
//! module (enforced by `tests/structural_no_raw_sftp.rs`): a user-initiated
//! outbound channel to the user's OWN server, sanctioned per docs/PRINCIPLES.md.

use crate::error::{Error, Result};
use crate::servers_runtime::schema::UploadConfig;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use specta::Type;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use tauri::AppHandle;
use tauri_specta::Event;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

/// How the SFTP upload authenticates (#28). Stored in an S4-owned sidecar
/// (`upload-auth.json`) next to the server, NOT in `server.json` (whose
/// `UploadConfig` is owned by another stream). The secret itself — the password,
/// or the passphrase of an encrypted key — lives in the OS keyring, never here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type, Default)]
#[serde(rename_all = "snake_case")]
pub enum UploadAuthMethod {
    /// Password authentication (the default; back-compat for existing configs).
    #[default]
    Password,
    /// OpenSSH private-key authentication (for key-only hosts).
    Key,
}

/// Persisted SFTP auth method + optional private-key path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Default)]
pub struct UploadAuth {
    #[serde(default)]
    pub method: UploadAuthMethod,
    /// Absolute path to the OpenSSH private key (when `method == Key`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_key_path: Option<String>,
}

fn upload_auth_path(base: &Path, server_id: &str) -> PathBuf {
    crate::paths::server_paths(base, server_id)
        .root
        .join("upload-auth.json")
}

/// Read a server's SFTP auth method. Absent/invalid → password (back-compat).
pub fn read_upload_auth(base: &Path, server_id: &str) -> UploadAuth {
    std::fs::read_to_string(upload_auth_path(base, server_id))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Persist a server's SFTP auth method (creates the server root if needed).
pub fn write_upload_auth(base: &Path, server_id: &str, auth: &UploadAuth) -> Result<()> {
    let path = upload_auth_path(base, server_id);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Error::io(dir.display().to_string(), e))?;
    }
    let json = serde_json::to_string_pretty(auth)
        .map_err(|e| Error::io(path.display().to_string(), format!("auth: {e}")))?;
    std::fs::write(&path, json).map_err(|e| Error::io(path.display().to_string(), e))
}

/// Host-key fingerprint surfaced to the user on first connect (#24). `trusted`
/// is true iff this exact fingerprint is already the stored TOFU value.
#[derive(Debug, Clone, Serialize, Type)]
pub struct HostKeyPreview {
    /// SHA-256 hex fingerprint of the server's host key.
    pub fingerprint: String,
    /// Whether this fingerprint is already trusted (matches the stored one).
    pub trusted: bool,
}

/// Progress for an in-flight SFTP server upload, emitted once per file as it is
/// written. `files_done` counts files completed including the current one.
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct ServerUploadProgress {
    pub server_id: String,
    pub current_file: String,
    pub files_done: u32,
    pub files_total: u32,
    /// f64 not u64 — specta forbids BigInt-style exports. 2^53 bytes (8 PiB) is
    /// far beyond any plausible server-runtime upload size.
    pub bytes_done: f64,
    /// f64 not u64 — specta forbids BigInt-style exports (see `bytes_done`).
    pub bytes_total: f64,
}

/// Default number of files transferred in parallel when the setting is unset or
/// zero. Mirrors the schema default; the two are kept in sync deliberately.
const DEFAULT_UPLOAD_CONCURRENCY: u32 = 4;
/// Upper bound on parallel file transfers. More streams over one SFTP session
/// yield diminishing returns and risk tripping per-connection limits on the
/// host; 16 is a generous ceiling.
const MAX_UPLOAD_CONCURRENCY: u32 = 16;
/// Per-write chunk size for the streamed copy: constant memory per in-flight
/// file regardless of file size (#28).
const UPLOAD_CHUNK_BYTES: usize = 256 * 1024;

/// Flush the resume manifest to disk every N completed files (batched to avoid
/// an IO storm on many-small-file uploads).
const MANIFEST_FLUSH_EVERY: usize = 16;

/// Normalise a user-configured concurrency into a safe stream count. `0`
/// (unset / "auto") maps to the default; everything else is clamped to
/// `1..=MAX_UPLOAD_CONCURRENCY` so a stray huge value can't open an unbounded
/// number of in-flight transfers.
fn clamp_concurrency(configured: u32) -> u32 {
    if configured == 0 {
        DEFAULT_UPLOAD_CONCURRENCY
    } else {
        configured.clamp(1, MAX_UPLOAD_CONCURRENCY)
    }
}

/// Files never uploaded or zipped, regardless of directory: the one-shot
/// `installer.jar` and ephemeral lock files Minecraft/loaders leave behind
/// (`session.lock` guards an open world; `.lock` is used by some loaders).
/// Uploading these races a live world or imports a stale lock onto the host.
/// Centralised so SFTP upload (`upload_server`) and ZIP export (`export_zip`)
/// — both routed through `enumerate_upload_files`/`walk` — stay in sync.
const EXCLUDED_FILE_NAMES: &[&str] = &["installer.jar", "session.lock", ".lock"];

/// Directories never descended into, regardless of depth.
const EXCLUDED_DIR_NAMES: &[&str] = &["logs"];

/// True iff a file with this exact name must be excluded from the set.
pub(crate) fn is_excluded_file(name: &str) -> bool {
    EXCLUDED_FILE_NAMES.contains(&name)
}

/// True iff a directory with this exact name must be skipped (not descended).
fn is_excluded_dir(name: &str) -> bool {
    EXCLUDED_DIR_NAMES.contains(&name)
}

/// What to include in an upload. Defaults to "everything" (current behaviour).
/// Future-extensible (mods/config groups) without breaking the no-arg path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct UploadPolicy {
    /// Skip directories that contain a `level.dat` (a Minecraft world) and all
    /// their contents (region files, `DIM*` dimension siblings, datapacks).
    pub skip_worlds: bool,
}

/// Minecraft world roots under `runtime`: every directory (at any depth) that
/// **directly contains** a `level.dat` file — robust to the world dir name
/// (`world`, `world1`, `world_nether`, …). Detection keys on the directory
/// directly holding `level.dat`, not any ancestor: if `level.dat` is nested at
/// `world/data/level.dat`, the root is `world/data`, not `world`. `DIM*`
/// dimension folders live INSIDE these roots, so excluding the root tree
/// excludes them automatically; descent stops at the first matching dir.
pub(crate) fn world_dirs(runtime: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect_world_dirs(runtime, &mut out);
    out
}

fn collect_world_dirs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    let mut has_level_dat = false;
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            subdirs.push(path);
        } else if entry.file_name().eq_ignore_ascii_case("level.dat") {
            has_level_dat = true;
        }
    }
    if has_level_dat {
        // This dir is a world root; do not descend further into it (its
        // dimensions are part of the same world and excluded as a unit).
        out.push(dir.to_path_buf());
        return;
    }
    for sub in subdirs {
        collect_world_dirs(&sub, out);
    }
}

/// Files to upload under `runtime` per `policy`. Always excludes `logs/` and
/// `installer.jar` (via `walk`); when `policy.skip_worlds`, also excludes every
/// file under a world root (a dir containing `level.dat`).
pub(crate) fn enumerate_upload_files_with_policy(
    runtime: &Path,
    policy: &UploadPolicy,
) -> Result<Vec<(PathBuf, String)>> {
    let all = enumerate_upload_files(runtime)?;
    if !policy.skip_worlds {
        return Ok(all);
    }
    let worlds = world_dirs(runtime);
    Ok(all
        .into_iter()
        .filter(|(local, _rel)| !worlds.iter().any(|w| local.starts_with(w)))
        .collect())
}

/// Files to upload: recursively under `runtime`, EXCLUDING the `logs/` dir and
/// the one-shot `installer.jar`. Returns (local absolute path, remote relative
/// path with forward slashes).
pub(crate) fn enumerate_upload_files(runtime: &Path) -> Result<Vec<(PathBuf, String)>> {
    let mut out = Vec::new();
    walk(runtime, runtime, &mut out)?;
    Ok(out)
}

/// Sum of byte sizes of the enumerated upload set (missing/unreadable files
/// count as 0; the real `create`/`copy` later surfaces any true error).
pub(crate) fn upload_total_bytes(files: &[(PathBuf, String)]) -> u64 {
    files
        .iter()
        .map(|(local, _)| std::fs::metadata(local).map(|m| m.len()).unwrap_or(0))
        .sum()
}

/// True iff the upload cannot fit: `free` is known AND `total_bytes` exceeds it.
/// Unknown free space (`None`, e.g. no `statvfs` extension) never reports a
/// problem — we proceed and let the real write surface any true out-of-space.
pub(crate) fn upload_exceeds_free(total_bytes: u64, free_bytes: Option<u64>) -> bool {
    matches!(free_bytes, Some(free) if total_bytes > free)
}

/// Size preflight surfaced to the user before an upload (#K): how many bytes the
/// selected set is, and — if the server advertises `statvfs@openssh.com` — how
/// many bytes are free at the remote path. `free_bytes == None` means the server
/// did not report free space; the UI then shows only the total.
///
/// `total_bytes`/`free_bytes` are `f64` for the same specta-typescript reason
/// `created_unix_ms` is (`u64` has no TS representation). Byte counts as `f64`
/// are exact up to 2^53 bytes (≈9 PB), far beyond any realistic upload set or
/// remote disk, so no precision is lost on the wire. The `bool` is computed with
/// the `u64` helper (exact integer comparison), then the counts are cast to
/// `f64` only for the wire type — never branch on the `f64`.
#[derive(Debug, Clone, Serialize, Type)]
pub struct UploadPreflight {
    /// Total bytes of the selected (post-policy) upload set.
    pub total_bytes: f64,
    /// Free bytes at `remote_path`, or `None` when `statvfs` is unsupported.
    pub free_bytes: Option<f64>,
    /// Convenience: `free_bytes` is known AND `total_bytes` exceeds it.
    pub exceeds_free: bool,
}

/// The complete set of remote directories that must exist before any file in
/// `files` is created, in parent-before-child order and deduplicated. Root-level
/// files (no `/` in their relative path) contribute nothing. Returned paths are
/// forward-slash relative to the remote root (e.g. `"world"`, `"world/region"`).
///
/// Computed once up front so the parallel upload can pre-create every directory
/// sequentially before any concurrent `create` runs — avoiding the race where
/// two tasks `mkdir` the same parent at once (#28 parallel transfer).
pub(crate) fn required_remote_dirs(files: &[(PathBuf, String)]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (_local, rel) in files {
        let mut segments: Vec<&str> = rel.split('/').collect();
        segments.pop(); // drop the file name; keep only directory components
        let mut acc = String::new();
        for seg in segments {
            if seg.is_empty() {
                continue;
            }
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(seg);
            if seen.insert(acc.clone()) {
                out.push(acc.clone());
            }
        }
    }
    out
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, String)>) -> Result<()> {
    let rd = std::fs::read_dir(dir).map_err(|e| Error::io(dir.display().to_string(), e))?;
    for entry in rd.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let ft = entry
            .file_type()
            .map_err(|e| Error::io(path.display().to_string(), e))?;
        if ft.is_symlink() {
            continue; // don't follow symlinks (cycle/escape safety)
        }
        if ft.is_dir() {
            if is_excluded_dir(&name) {
                continue;
            }
            walk(root, &path, out)?;
        } else if !is_excluded_file(&name) {
            let rel = path
                .strip_prefix(root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            out.push((path, rel));
        }
    }
    Ok(())
}

/// SHA-256 hex fingerprint of a host public key's raw bytes.
pub(crate) fn host_key_fingerprint(public_key_bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(public_key_bytes))
}

/// Zip the server `runtime` directory (minus `logs/` and `installer.jar`) into
/// `dest`. Entry names are forward-slash relative paths, matching the set
/// produced by [`enumerate_upload_files`].
pub(crate) fn export_zip(runtime: &Path, dest: &Path) -> Result<()> {
    let file = std::fs::File::create(dest).map_err(|e| Error::io(dest.display().to_string(), e))?;
    let mut zw = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (local, rel) in enumerate_upload_files(runtime)? {
        zw.start_file(&rel, opts)
            .map_err(|e| Error::io(rel.clone(), format!("zip start: {e}")))?;
        let bytes = std::fs::read(&local).map_err(|e| Error::io(local.display().to_string(), e))?;
        zw.write_all(&bytes)
            .map_err(|e| Error::io(rel.clone(), format!("zip write: {e}")))?;
    }
    zw.finish()
        .map_err(|e| Error::io(dest.display().to_string(), format!("zip finish: {e}")))?;
    Ok(())
}

/// TOFU decision: accept iff first use (`known` is None) or the fingerprint
/// matches the stored one. A changed key is rejected (caller surfaces
/// `SftpHostKeyMismatch`; the user may explicitly re-trust).
pub(crate) fn host_key_decision(known: Option<&str>, current: &str) -> bool {
    match known {
        None => true,
        Some(k) => k == current,
    }
}

/// SSH client handler. Captures the server's host-key fingerprint at key
/// exchange so the caller can make the TOFU decision *after* the transport is
/// up but *before* any password is sent. `check_server_key` accepts the
/// transport unconditionally (returns `Ok(true)`) — the trust decision is the
/// caller's, not the transport's; rejecting here would tear the connection
/// down before we could surface a useful host-key-mismatch error.
struct CaptureHostKey {
    captured_fp: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}

impl russh::client::Handler for CaptureHostKey {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_key: &russh::keys::PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        // SSH wire-format encoding of the public key → stable SHA-256 hex
        // fingerprint. Always the KEY, never a certificate wrapped around it:
        // that is what every stored `known_host_fp` was computed from. (The
        // default client config asks for no host certificates.) `to_bytes` only
        // fails on an encoding bug, not on attacker input; treat a failure as
        // "no fingerprint" so the caller's TOFU check rejects rather than
        // silently trusting.
        let fp = server_key
            .public_key()
            .to_bytes()
            .ok()
            .map(|bytes| host_key_fingerprint(&bytes));
        if let Ok(mut slot) = self.captured_fp.lock() {
            *slot = fp;
        }
        Ok(true)
    }
}

/// Connect to the SFTP target and capture the server's host-key fingerprint at
/// key exchange — BEFORE any password/key is sent. Shared by the host-key
/// preview (#24) and the upload, so both observe the key the same way.
async fn connect_capture(
    cfg: &UploadConfig,
) -> Result<(russh::client::Handle<CaptureHostKey>, String)> {
    let captured_fp = Arc::new(std::sync::Mutex::new(None));
    let handler = CaptureHostKey {
        captured_fp: captured_fp.clone(),
    };
    let config = Arc::new(russh::client::Config::default());
    let session = russh::client::connect(config, (cfg.host.as_str(), cfg.port), handler)
        .await
        .map_err(|e| Error::SftpConnectFailed {
            details: e.to_string(),
        })?;
    let seen_fp = captured_fp
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .ok_or_else(|| Error::SftpConnectFailed {
            details: "server presented no usable host key".to_string(),
        })?;
    Ok((session, seen_fp))
}

/// Connect and return the server's host-key fingerprint for the user to verify
/// against their provider on first connect (#24). No password or key is sent —
/// the session is dropped immediately after key exchange. `trusted` reflects
/// whether this fingerprint already matches the stored TOFU value.
pub async fn preview_host_key(cfg: &UploadConfig) -> Result<HostKeyPreview> {
    let (_session, fingerprint) = connect_capture(cfg).await?;
    let trusted = cfg.known_host_fp.as_deref() == Some(fingerprint.as_str());
    Ok(HostKeyPreview {
        fingerprint,
        trusted,
    })
}

/// Authenticate the SSH session by the configured method (#28). `secret` is the
/// password (password auth) or the key passphrase (key auth; empty = none).
async fn authenticate(
    session: &mut russh::client::Handle<CaptureHostKey>,
    cfg: &UploadConfig,
    auth: &UploadAuth,
    secret: &str,
) -> Result<()> {
    let ok = match auth.method {
        UploadAuthMethod::Password => session
            .authenticate_password(&cfg.user, secret)
            .await
            .map_err(|e| Error::SftpAuthFailed {
                details: e.to_string(),
            })?
            .success(),
        UploadAuthMethod::Key => {
            let key_path =
                auth.private_key_path
                    .as_deref()
                    .ok_or_else(|| Error::SftpAuthFailed {
                        details: "key auth selected but no private-key path is set".to_string(),
                    })?;
            let passphrase = (!secret.is_empty()).then_some(secret);
            let key = russh::keys::load_secret_key(key_path, passphrase).map_err(|e| {
                Error::SftpAuthFailed {
                    details: format!("load private key: {e}"),
                }
            })?;
            // For RSA keys, negotiate the best hash the server advertises
            // (modern servers reject the legacy SHA-1 `ssh-rsa`); ignored for
            // ed25519/ecdsa keys.
            let hash_alg = session
                .best_supported_rsa_hash()
                .await
                .ok()
                .flatten()
                .flatten();
            session
                .authenticate_publickey(
                    &cfg.user,
                    russh::keys::PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg),
                )
                .await
                .map_err(|e| Error::SftpAuthFailed {
                    details: e.to_string(),
                })?
                .success()
        }
    };
    if !ok {
        return Err(Error::SftpAuthFailed {
            details: "server rejected the credentials".to_string(),
        });
    }
    Ok(())
}

/// Open an SFTP session to `cfg` (connect → TOFU → auth → subsystem) and query
/// free space at `remote_path` via the `statvfs@openssh.com` extension. Returns
/// `Ok(None)` when the server does not advertise the extension. The session is
/// dropped on return. The TOFU ordering matches `upload_server`: the host key is
/// captured before any credential is sent; on an untrusted/changed key with
/// `accept_new_host_key == false` we bail with [`Error::SftpHostKeyMismatch`].
async fn remote_free_bytes(
    cfg: &UploadConfig,
    auth: &UploadAuth,
    secret: &str,
    accept_new_host_key: bool,
) -> Result<Option<u64>> {
    // --- connect + capture host-key fingerprint (BEFORE any credential) ---
    let (mut session, seen_fp) = connect_capture(cfg).await?;
    if !host_key_decision(cfg.known_host_fp.as_deref(), &seen_fp) && !accept_new_host_key {
        return Err(Error::SftpHostKeyMismatch {
            expected: cfg.known_host_fp.clone().unwrap_or_default(),
            got: seen_fp,
        });
    }
    // --- authenticate, then open the SFTP subsystem ---
    authenticate(&mut session, cfg, auth, secret).await?;
    let channel = session
        .channel_open_session()
        .await
        .map_err(|e| Error::SftpTransferFailed {
            details: e.to_string(),
        })?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| Error::SftpTransferFailed {
            details: e.to_string(),
        })?;
    let sftp = russh_sftp::client::SftpSession::new(channel.into_stream())
        .await
        .map_err(|e| Error::SftpTransferFailed {
            details: e.to_string(),
        })?;
    let remote_root = cfg.remote_path.trim_end_matches('/');
    // `fs_info` returns `Ok(None)` when the server does not advertise
    // `statvfs@openssh.com` v2 (russh-sftp 2.3.0 gates on `features.statvfs`).
    // `None` maps straight through → "free space unknown" in the UI.
    let info =
        sftp.fs_info(remote_root.to_string())
            .await
            .map_err(|e| Error::SftpTransferFailed {
                details: e.to_string(),
            })?;
    // free bytes = available blocks × fundamental block size (verified field
    // names in russh-sftp 2.3.0: `blocks_avail` is in units of `fragment_size`).
    Ok(info.map(|st| st.blocks_avail.saturating_mul(st.fragment_size)))
}

/// Compute the size preflight for a server's configured upload target with the
/// given selection policy. Reads the local set (cheap `metadata().len()` sum)
/// and best-effort queries remote free space; a free-space query failure is NOT
/// fatal (it degrades to "free unknown") so the user can still see the total. A
/// host-key mismatch IS surfaced (it is a security signal), not swallowed.
pub async fn upload_preflight(
    app: &AppHandle,
    server_id: &str,
    cfg: &UploadConfig,
    auth: &UploadAuth,
    secret: &str,
    accept_new_host_key: bool,
    skip_worlds: bool,
) -> Result<UploadPreflight> {
    let base = crate::paths::app_dir(app).map_err(|e| Error::io("<app_dir>", e))?;
    let runtime = crate::paths::server_paths(&base, server_id).runtime;
    let policy = UploadPolicy { skip_worlds };
    let files = enumerate_upload_files_with_policy(&runtime, &policy)?;
    let total = upload_total_bytes(&files);
    // Best-effort free space; a network/auth blip here must not block showing the
    // total. A host-key mismatch IS surfaced (security signal), so only swallow
    // non-mismatch errors.
    let free = match remote_free_bytes(cfg, auth, secret, accept_new_host_key).await {
        Ok(f) => f,
        Err(e @ Error::SftpHostKeyMismatch { .. }) => return Err(e),
        Err(_) => None,
    };
    Ok(UploadPreflight {
        total_bytes: total as f64,
        free_bytes: free.map(|b| b as f64),
        exceeds_free: upload_exceeds_free(total, free),
    })
}

/// Upload the server `runtime` directory to the configured SFTP target.
///
/// Security ordering is load-bearing: connect → capture host-key fingerprint →
/// TOFU decision → (only then) send the password → open SFTP → upload. On a
/// changed/unknown host key with `accept_new_host_key == false` we bail with
/// [`Error::SftpHostKeyMismatch`] **before** the password leaves the process.
///
/// A newly-trusted host key is persisted to `server.json` immediately (before
/// auth/transfer), so an interrupted or cancelled transfer doesn't re-prompt the
/// host-key dialog. `auth` selects password or key authentication; `secret` is
/// the password or key passphrase. The secret is never logged, emitted, or
/// stored by this function.
///
/// Files are streamed to the remote in fixed-size chunks rather than buffered in
/// memory, so a multi-GB world no longer risks OOM (#28). `cancel` is polled
/// before each file and between chunks; a flipped flag aborts with
/// [`Error::UploadCancelled`] (partially-written files are left on the host).
pub async fn upload_server(
    app: &AppHandle,
    server_id: &str,
    cfg: &UploadConfig,
    auth: &UploadAuth,
    secret: &str,
    accept_new_host_key: bool,
    skip_worlds: bool,
    cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    resume: bool,
) -> Result<()> {
    let base = crate::paths::app_dir(app).map_err(|e| Error::io("<app_dir>", e))?;
    let runtime = crate::paths::server_paths(&base, server_id).runtime;
    let policy = UploadPolicy { skip_worlds };
    let files = enumerate_upload_files_with_policy(&runtime, &policy)?;

    // --- resume manifest: load-or-seed before the transfer starts ---
    use crate::servers_runtime::upload_manifest as mani;
    let manifest_path = mani::manifest_path(&base, server_id);
    let target = mani::target_of(cfg);
    // Load an existing manifest only when resuming AND it is for the same target;
    // otherwise seed a fresh one (and drop any stale manifest for another target).
    let existing = if resume {
        mani::read_manifest(&manifest_path).filter(|m| m.target == target)
    } else {
        None
    };
    let manifest = existing
        .clone()
        .unwrap_or_else(|| mani::seed_manifest(target.clone(), &files));
    ManifestTracker::write_initial(&manifest_path, &manifest)?;
    let tracker = std::sync::Arc::new(tokio::sync::Mutex::new(ManifestTracker::new(
        manifest_path.clone(),
        manifest,
        MANIFEST_FLUSH_EVERY,
    )));

    // --- connect + capture host-key fingerprint ---
    let (mut session, seen_fp) = connect_capture(cfg).await?;

    // --- TOFU decision BEFORE sending any credential ---
    if !host_key_decision(cfg.known_host_fp.as_deref(), &seen_fp) && !accept_new_host_key {
        return Err(Error::SftpHostKeyMismatch {
            expected: cfg.known_host_fp.clone().unwrap_or_default(),
            got: seen_fp,
        });
    }
    let new_fp = if cfg.known_host_fp.as_deref() != Some(seen_fp.as_str()) {
        Some(seen_fp)
    } else {
        None
    };

    // Persist a newly-trusted host key NOW (before auth/transfer), so an
    // interrupted/cancelled transfer doesn't re-prompt the host-key dialog.
    if let Some(fp) = new_fp {
        let p = crate::paths::server_paths(&base, server_id);
        if let Ok(mut f2) = crate::servers_runtime::store::read_server_json(&p.json) {
            if let Some(u) = f2.upload.as_mut() {
                u.known_host_fp = Some(fp);
                let _ = crate::servers_runtime::store::write_server_json(&p.json, &f2);
            }
        }
    }

    // --- authenticate (password or key) ---
    authenticate(&mut session, cfg, auth, secret).await?;

    // --- open the SFTP subsystem ---
    let channel = session
        .channel_open_session()
        .await
        .map_err(|e| Error::SftpTransferFailed {
            details: e.to_string(),
        })?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| Error::SftpTransferFailed {
            details: e.to_string(),
        })?;
    // One shared SFTP session, wrapped in an `Arc` and cloned into each upload
    // task. `SftpSession` is NOT `Clone`; concurrency works by sharing the `Arc`.
    // Its methods take `&self` and the request layer multiplexes by id, so
    // concurrent `create`/`write` on one session interleave correctly.
    let sftp = Arc::new(
        russh_sftp::client::SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| Error::SftpTransferFailed {
                details: e.to_string(),
            })?,
    );

    // --- parallel, pipelined transfer over the one shared session ---
    let remote_root = cfg.remote_path.trim_end_matches('/').to_string();
    let total = files.len() as u32;
    let bytes_total = upload_total_bytes(&files);

    // Decide which files to (re)upload. For a fresh run, that's all of them; for
    // a resume, skip files the manifest marks done whose remote size still
    // matches (re-stat), and always re-upload the previously in-flight file.
    let to_upload: HashSet<String> = if let Some(prev) = existing.as_ref() {
        let mut remote_sizes: HashMap<String, u64> = HashMap::new();
        for f in prev.files.iter().filter(|f| f.done) {
            let remote = format!("{remote_root}/{}", f.rel);
            if let Ok(meta) = sftp.metadata(remote).await {
                if let Some(len) = meta.size {
                    remote_sizes.insert(f.rel.clone(), len);
                }
            }
        }
        mani::plan_resume(prev, &files, &remote_sizes)
            .into_iter()
            .collect()
    } else {
        files.iter().map(|(_, rel)| rel.clone()).collect()
    };

    // Pre-create every remote directory ONCE, sequentially, before any
    // concurrent `create` runs. This avoids the race where two tasks `mkdir`
    // the same parent at the same instant. Best-effort: an already-existing
    // dir reports failure on most servers (ignored); a dir we truly cannot
    // create surfaces later as a real error when a file `create` fails.
    for dir in required_remote_dirs(&files) {
        let _ = sftp.create_dir(format!("{remote_root}/{dir}")).await;
    }

    // Read the user's preferred stream count from app.json (default 4),
    // clamped to a safe range. Read BEFORE `clamp_concurrency` consumes it.
    let configured = crate::instances::store::read_app_json(
        &crate::paths::app_file(app).map_err(|e| Error::io("<app_file>", e))?,
    )
    .map(|f| f.general.sftp_upload_concurrency)
    .unwrap_or(DEFAULT_UPLOAD_CONCURRENCY);
    let concurrency = clamp_concurrency(configured) as usize;

    let files_done = Arc::new(AtomicU32::new(0));
    let bytes_done = Arc::new(AtomicU64::new(0));
    let semaphore = Arc::new(tokio::sync::Semaphore::new(concurrency));
    let mut tasks = tokio::task::JoinSet::new();

    // Coalescing progress emitter: a single ticker reads the shared atomics every
    // ~250ms and emits a ServerUploadProgress, so the bar advances smoothly even
    // while a few large files are mid-flight (preserves the Section-G smoothness
    // under parallelism — one tick reflects all in-flight streams at once). The
    // per-file-completion emit in each task still fires an immediate, accurate
    // frame with the finished file's name; this ticker only fills the gaps.
    // Stopped via `emit_stop` once the drain completes.
    const PROGRESS_TICK_MS: u64 = 250;
    let emit_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let emitter = {
        let app = app.clone();
        let server_id = server_id.to_string();
        let files_done = files_done.clone();
        let bytes_done = bytes_done.clone();
        let emit_stop = emit_stop.clone();
        tokio::spawn(async move {
            while !emit_stop.load(Ordering::SeqCst) {
                tokio::time::sleep(std::time::Duration::from_millis(PROGRESS_TICK_MS)).await;
                let _ = ServerUploadProgress {
                    server_id: server_id.clone(),
                    current_file: String::new(),
                    files_done: files_done.load(Ordering::SeqCst),
                    files_total: total,
                    bytes_done: bytes_done.load(Ordering::SeqCst) as f64,
                    bytes_total: bytes_total as f64,
                }
                .emit(&app);
            }
        })
    };

    for (local, rel) in files {
        // Stop dispatching new work the moment a cancel or an error is seen.
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        // Resume skip: already uploaded and verified — count its bytes + file so
        // the bar still reaches 100%, then move on without touching the remote.
        // Both atomics advance; the coalescing ticker emits the next frame.
        if !to_upload.contains(&rel) {
            files_done.fetch_add(1, Ordering::SeqCst);
            bytes_done.fetch_add(
                std::fs::metadata(&local).map(|m| m.len()).unwrap_or(0),
                Ordering::SeqCst,
            );
            continue;
        }
        // Record the file about to be written so a later interrupt knows to
        // re-upload it from scratch. Under parallelism multiple files are in
        // flight at once and `in_flight` is a single field (last-writer-wins);
        // that is acceptable because `mark_done` runs ONLY after `shutdown()`
        // succeeds, so any file unfinished at interrupt stays `done:false` and
        // `plan_resume` re-uploads it regardless of `in_flight`.
        tracker.lock().await.set_in_flight(Some(&rel));
        let permit =
            semaphore
                .clone()
                .acquire_owned()
                .await
                .map_err(|e| Error::SftpTransferFailed {
                    details: format!("upload scheduler closed: {e}"),
                })?;
        let sftp = sftp.clone();
        let cancel = cancel.clone();
        let files_done = files_done.clone();
        let bytes_done = bytes_done.clone();
        let app = app.clone();
        let server_id = server_id.to_string();
        let remote = format!("{remote_root}/{rel}");
        let tracker = tracker.clone();
        let rel_for_mark = rel.clone();
        tasks.spawn(async move {
            // Hold the permit for the lifetime of this transfer; dropped on return.
            let _permit = permit;
            copy_one_file(sftp, &local, remote, cancel, bytes_done.clone()).await?;
            // Mark done only AFTER the remote `close` (shutdown) inside
            // `copy_one_file` succeeded. The tokio Mutex guard is held only across
            // this cheap mark — never across the copy `.await` — so transfers
            // stay parallel.
            tracker.lock().await.mark_done(&rel_for_mark);
            // This file is complete: bump the file counter and emit a tick from
            // the atomics so the bar advances per completed file.
            let done = files_done.fetch_add(1, Ordering::SeqCst) + 1;
            let _ = ServerUploadProgress {
                server_id,
                current_file: rel,
                files_done: done,
                files_total: total,
                bytes_done: bytes_done.load(Ordering::SeqCst) as f64,
                bytes_total: bytes_total as f64,
            }
            .emit(&app);
            Ok::<(), Error>(())
        });
    }

    // Drain: first error wins. On any failure, flip the cancel flag (so
    // in-flight tasks bail at their next chunk boundary) and abort the rest.
    let mut first_err: Option<Error> = None;
    while let Some(joined) = tasks.join_next().await {
        match joined {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                    cancel.store(true, Ordering::SeqCst);
                    tasks.abort_all();
                }
            }
            Err(join_err) => {
                // A task panicked or was aborted. An abort after we've recorded
                // an error is expected; only surface an unexpected panic.
                if first_err.is_none() && !join_err.is_cancelled() {
                    first_err = Some(Error::SftpTransferFailed {
                        details: format!("upload task failed: {join_err}"),
                    });
                    cancel.store(true, Ordering::SeqCst);
                    tasks.abort_all();
                }
            }
        }
    }

    // Stop the coalescing emitter — the transfer phase is over.
    emit_stop.store(true, Ordering::SeqCst);
    emitter.abort();

    if let Some(e) = first_err {
        return Err(e); // PRESERVES the manifest — partial progress survives.
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(Error::UploadCancelled); // PRESERVES the manifest too.
    }

    // Emit a terminal progress frame from the atomics so the bar reaches 100%
    // even on a success path that spawned no upload task (e.g. a resume whose
    // remaining set was entirely skips). The 250ms coalescing ticker is already
    // stopped above, so without this the FE could miss the final
    // files_done == files_total frame and leave the bar stalled short of 100%.
    let _ = ServerUploadProgress {
        server_id: server_id.to_string(),
        current_file: String::new(),
        files_done: files_done.load(Ordering::SeqCst),
        files_total: total,
        bytes_done: bytes_done.load(Ordering::SeqCst) as f64,
        bytes_total: bytes_total as f64,
    }
    .emit(app);

    // Full success: the whole set transferred. Flush the tail, then invalidate
    // the manifest so the next upload starts fresh (no stale resume offer).
    tracker.lock().await.finish()?;
    mani::delete_manifest(&manifest_path);

    // Record this successful upload (timestamp + target) for the Hosting tab's
    // "Последняя заливка" line. Best-effort: a write failure must not fail an
    // upload that already finished, so errors are swallowed (the next upload
    // will set it again). Mirrors the early host-key persist block above; reuses
    // the `base` already resolved at the top of this function.
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0);
    let target = format!(
        "{}:{}{}",
        cfg.host,
        cfg.port,
        if cfg.remote_path.is_empty() {
            String::new()
        } else {
            format!("/{}", cfg.remote_path.trim_start_matches('/'))
        }
    );
    let p = crate::paths::server_paths(&base, server_id);
    if let Ok(mut f2) = crate::servers_runtime::store::read_server_json(&p.json) {
        if let Some(u) = f2.upload.as_mut() {
            u.last_upload = Some(crate::servers_runtime::schema::LastUpload {
                unix_ms: now_ms,
                target,
            });
            let _ = crate::servers_runtime::store::write_server_json(&p.json, &f2);
        }
    }

    Ok(())
}

/// Stream one local file to `remote` over the shared SFTP session in fixed-size
/// chunks: constant memory regardless of file size (#28). Cancellation is polled
/// before the file opens and between chunks; a flipped flag returns
/// [`Error::UploadCancelled`] (a partially-written file is left on the host).
/// `bytes_done` accumulates across all parallel transfers.
///
/// `sftp` is the `Arc`-shared session; `create`/`write`/`shutdown` work through
/// the `Arc` deref. The `SftpSession` itself is not cloned (it is not `Clone`).
async fn copy_one_file(
    sftp: std::sync::Arc<russh_sftp::client::SftpSession>,
    local: &Path,
    remote: String,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    bytes_done: std::sync::Arc<std::sync::atomic::AtomicU64>,
) -> Result<()> {
    if cancel.load(Ordering::SeqCst) {
        return Err(Error::UploadCancelled);
    }
    let mut local_file = tokio::fs::File::open(local)
        .await
        .map_err(|e| Error::io(local.display().to_string(), e))?;
    let mut remote_file =
        sftp.create(remote.clone())
            .await
            .map_err(|e| Error::SftpTransferFailed {
                details: format!("{remote}: {e}"),
            })?;

    let mut buf = vec![0u8; UPLOAD_CHUNK_BYTES];
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(Error::UploadCancelled);
        }
        let n = local_file
            .read(&mut buf)
            .await
            .map_err(|e| Error::io(local.display().to_string(), e))?;
        if n == 0 {
            break;
        }
        remote_file
            .write_all(&buf[..n])
            .await
            .map_err(|e| Error::SftpTransferFailed {
                details: format!("{remote}: {e}"),
            })?;
        bytes_done.fetch_add(n as u64, Ordering::SeqCst);
    }
    remote_file
        .shutdown()
        .await
        .map_err(|e| Error::SftpTransferFailed {
            details: format!("{remote}: {e}"),
        })?;
    Ok(())
}

/// Batched writer for the resume manifest. Marks files `done` after their
/// remote `close` succeeds and flushes to disk every `flush_every` marks (and
/// always on `finish`), to avoid an IO storm on many-small-file uploads.
pub(crate) struct ManifestTracker {
    path: PathBuf,
    manifest: crate::servers_runtime::upload_manifest::UploadManifest,
    flush_every: usize,
    pending: usize,
}

impl ManifestTracker {
    /// Persist the freshly-seeded manifest before the transfer starts.
    pub(crate) fn write_initial(
        path: &Path,
        manifest: &crate::servers_runtime::upload_manifest::UploadManifest,
    ) -> Result<()> {
        crate::servers_runtime::upload_manifest::write_manifest(path, manifest)
    }

    pub(crate) fn new(
        path: PathBuf,
        manifest: crate::servers_runtime::upload_manifest::UploadManifest,
        flush_every: usize,
    ) -> Self {
        Self {
            path,
            manifest,
            flush_every: flush_every.max(1),
            pending: 0,
        }
    }

    /// Record the file currently being written (re-uploaded from scratch on a
    /// later resume). Flushed lazily with the next batch.
    pub(crate) fn set_in_flight(&mut self, rel: Option<&str>) {
        self.manifest.in_flight = rel.map(|s| s.to_string());
    }

    /// Mark `rel` done; flush to disk once `flush_every` marks have accrued.
    pub(crate) fn mark_done(&mut self, rel: &str) {
        if let Some(f) = self.manifest.files.iter_mut().find(|f| f.rel == rel) {
            f.done = true;
        }
        self.pending += 1;
        if self.pending >= self.flush_every {
            self.flush();
        }
    }

    fn flush(&mut self) {
        let _ = crate::servers_runtime::upload_manifest::write_manifest(&self.path, &self.manifest);
        self.pending = 0;
    }

    /// Flush the tail and clear `in_flight` (the upload completed this file set
    /// cleanly up to here). Returns the IO result of the final write.
    pub(crate) fn finish(&mut self) -> Result<()> {
        self.manifest.in_flight = None;
        let r = crate::servers_runtime::upload_manifest::write_manifest(&self.path, &self.manifest);
        self.pending = 0;
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn manifest_tracker_marks_done_and_batches_flush() {
        use crate::servers_runtime::schema::UploadConfig;
        use crate::servers_runtime::upload_manifest::{read_manifest, seed_manifest, target_of};
        let d = tempdir().unwrap();
        let rt = d.path();
        std::fs::write(rt.join("a.jar"), b"1234567890").unwrap();
        std::fs::write(rt.join("b.txt"), b"abc").unwrap();
        let files = vec![
            (rt.join("a.jar"), "a.jar".to_string()),
            (rt.join("b.txt"), "b.txt".to_string()),
        ];
        let cfg = UploadConfig {
            host: "h".into(),
            port: 22,
            user: "u".into(),
            remote_path: "/p".into(),
            known_host_fp: None,
            last_upload: None,
        };
        let path = crate::servers_runtime::upload_manifest::manifest_path(d.path(), "srv-1");
        let m = seed_manifest(target_of(&cfg), &files);
        super::ManifestTracker::write_initial(&path, &m).unwrap();

        // flush_every = 2: first mark does NOT hit disk yet, second mark flushes.
        let mut tr = super::ManifestTracker::new(path.clone(), m, 2);
        tr.set_in_flight(Some("a.jar"));
        tr.mark_done("a.jar"); // pending = 1, no flush
        assert!(read_manifest(&path).unwrap().files.iter().all(|f| !f.done));
        tr.mark_done("b.txt"); // pending = 2 → flush
        let after = read_manifest(&path).unwrap();
        assert!(after.files.iter().all(|f| f.done));

        // finish() always flushes the tail + clears in_flight.
        tr.set_in_flight(Some("b.txt"));
        tr.mark_done("a.jar");
        tr.finish().unwrap();
        assert!(read_manifest(&path).unwrap().in_flight.is_none());
    }

    /// Compile-time guard: `ManifestTracker` must be `Send + Sync` so the Plan-4
    /// parallel branch can share it as `Arc<tokio::sync::Mutex<ManifestTracker>>`
    /// across `JoinSet` tasks. If a future field breaks this (e.g. an `Rc`), the
    /// compiler fails HERE instead of deep in the parallel rewrite.
    #[test]
    fn manifest_tracker_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<super::ManifestTracker>();
    }

    #[test]
    fn enumerate_excludes_logs_and_installer() {
        let d = tempdir().unwrap();
        let rt = d.path();
        std::fs::create_dir_all(rt.join("mods")).unwrap();
        std::fs::create_dir_all(rt.join("logs")).unwrap();
        std::fs::write(rt.join("server.jar"), b"j").unwrap();
        std::fs::write(rt.join("installer.jar"), b"i").unwrap();
        std::fs::write(rt.join("mods/a.jar"), b"a").unwrap();
        std::fs::write(rt.join("logs/server-latest.log"), b"l").unwrap();
        let mut got: Vec<String> = enumerate_upload_files(rt)
            .unwrap()
            .into_iter()
            .map(|(_local, rel)| rel)
            .collect();
        got.sort();
        assert_eq!(
            got,
            vec!["mods/a.jar".to_string(), "server.jar".to_string()]
        );
    }

    #[test]
    fn upload_fits_compares_total_against_free() {
        // free unknown → never warns (None means "no statvfs", proceed).
        assert!(!upload_exceeds_free(100, None));
        // total <= free → fits.
        assert!(!upload_exceeds_free(100, Some(100)));
        assert!(!upload_exceeds_free(50, Some(100)));
        // total > free → over capacity.
        assert!(upload_exceeds_free(101, Some(100)));
    }

    #[test]
    fn upload_total_bytes_sums_enumerated_files() {
        let d = tempdir().unwrap();
        let rt = d.path();
        std::fs::create_dir_all(rt.join("logs")).unwrap();
        std::fs::write(rt.join("a.jar"), b"1234567890").unwrap(); // 10
        std::fs::write(rt.join("b.txt"), b"abc").unwrap(); // 3
        std::fs::write(rt.join("installer.jar"), b"x").unwrap(); // excluded
        std::fs::write(rt.join("logs/s.log"), b"yyyy").unwrap(); // excluded
        let files = enumerate_upload_files(rt).unwrap();
        assert_eq!(upload_total_bytes(&files), 13);
    }

    #[test]
    fn enumerate_missing_dir_errors_or_empty() {
        // A non-existent runtime dir: read_dir fails → Err (acceptable; caller
        // never calls this on a missing dir in practice).
        let d = tempdir().unwrap();
        let r = enumerate_upload_files(&d.path().join("nope"));
        assert!(r.is_err());
    }

    /// A stored `known_host_fp` must keep matching across `russh` upgrades, or
    /// every saved SFTP target reports a changed host key. The expected value
    /// comes from OpenSSH, not from this code: `ssh-keygen -lf k.pub -E sha256`
    /// (its base64 as hex), which hashes the same wire bytes.
    #[tokio::test]
    async fn captured_host_key_fingerprint_matches_openssh() {
        let key = russh::keys::ssh_key::PublicKey::from_openssh(
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIPCuDkV313AQ23k5l3SA4n8x2yKxSuHiOA71i2Q1U9iY",
        )
        .unwrap();
        let captured_fp = Arc::new(std::sync::Mutex::new(None));
        let mut handler = CaptureHostKey {
            captured_fp: captured_fp.clone(),
        };
        let accepted = russh::client::Handler::check_server_key(&mut handler, &key.into())
            .await
            .unwrap();
        assert!(accepted);
        assert_eq!(
            captured_fp.lock().unwrap().as_deref(),
            Some("7ba363190086aa72b59c9e994ae1a0f0466628b321ab3efa444015f983b7d461")
        );
    }

    #[test]
    fn fingerprint_is_stable_sha256_hex() {
        let key = b"ssh-ed25519 AAAArealkeybytes";
        let fp = host_key_fingerprint(key);
        assert_eq!(fp.len(), 64);
        assert_eq!(fp, host_key_fingerprint(key));
        assert_ne!(fp, host_key_fingerprint(b"different"));
    }
    #[test]
    fn host_key_decision_tofu() {
        assert!(host_key_decision(None, "abc")); // first use → accept
        assert!(host_key_decision(Some("abc"), "abc")); // same → accept
        assert!(!host_key_decision(Some("abc"), "xyz")); // changed → reject
    }

    #[test]
    fn upload_auth_defaults_to_password() {
        let a = UploadAuth::default();
        assert_eq!(a.method, UploadAuthMethod::Password);
        assert!(a.private_key_path.is_none());
    }

    #[test]
    fn upload_auth_absent_sidecar_reads_as_password() {
        let base = tempdir().unwrap();
        let a = read_upload_auth(base.path(), "srv-1");
        assert_eq!(a.method, UploadAuthMethod::Password);
    }

    #[test]
    fn upload_auth_sidecar_roundtrips() {
        let base = tempdir().unwrap();
        let auth = UploadAuth {
            method: UploadAuthMethod::Key,
            private_key_path: Some("/home/me/.ssh/id_ed25519".into()),
        };
        write_upload_auth(base.path(), "srv-1", &auth).unwrap();
        assert_eq!(read_upload_auth(base.path(), "srv-1"), auth);
    }

    #[test]
    fn upload_auth_method_serializes_snake_case() {
        let json = serde_json::to_string(&UploadAuthMethod::Key).unwrap();
        assert_eq!(json, "\"key\"");
    }

    /// Regular files still enumerate correctly and symlinks inside the runtime
    /// directory are not descended or included.
    ///
    /// On platforms that support symlink creation (all major OS) we create a
    /// real symlink and assert it is absent from the output. On any platform
    /// where symlink creation fails (e.g. Windows without the SeCreateSymbolicLink
    /// privilege) we fall back to asserting that the regular file still appears,
    /// confirming the core enumeration path is unaffected by the symlink-skip branch.
    #[test]
    fn enumerate_skips_symlinks() {
        let d = tempdir().unwrap();
        let rt = d.path();
        std::fs::write(rt.join("real.jar"), b"r").unwrap();

        // Attempt to create a symlink file; ignore if the OS/privilege denies it.
        #[cfg(unix)]
        let symlink_created =
            std::os::unix::fs::symlink(rt.join("real.jar"), rt.join("link.jar")).is_ok();
        #[cfg(windows)]
        let symlink_created =
            std::os::windows::fs::symlink_file(rt.join("real.jar"), rt.join("link.jar")).is_ok();
        #[cfg(not(any(unix, windows)))]
        let symlink_created = false;

        let got: Vec<String> = enumerate_upload_files(rt)
            .unwrap()
            .into_iter()
            .map(|(_local, rel)| rel)
            .collect();

        // The real file must always appear.
        assert!(
            got.iter().any(|r| r.ends_with("real.jar")),
            "real file missing from output"
        );

        // If the symlink was created, it must NOT appear in the output.
        if symlink_created {
            assert!(
                !got.iter().any(|r| r.ends_with("link.jar")),
                "symlink should not appear in upload enumeration"
            );
        }
    }

    #[test]
    fn export_zip_excludes_logs_and_installer() {
        let d = tempdir().unwrap();
        let rt = d.path().join("runtime");
        std::fs::create_dir_all(rt.join("logs")).unwrap();
        std::fs::write(rt.join("server.jar"), b"j").unwrap();
        std::fs::write(rt.join("installer.jar"), b"i").unwrap();
        std::fs::write(rt.join("logs/x.log"), b"l").unwrap();
        let dest = d.path().join("export.zip");
        export_zip(&rt, &dest).unwrap();
        let f = std::fs::File::open(&dest).unwrap();
        let mut z = zip::ZipArchive::new(f).unwrap();
        let names: Vec<String> = (0..z.len())
            .map(|i| crate::zip_entry::name(&z.by_index(i).unwrap()).into_owned())
            .collect();
        assert!(names.iter().any(|n| n.ends_with("server.jar")));
        assert!(!names.iter().any(|n| n.contains("logs/")));
        assert!(!names.iter().any(|n| n.ends_with("installer.jar")));
    }

    #[test]
    fn clamp_concurrency_maps_zero_to_default_and_clamps_range() {
        // Zero (unset / "auto") → default.
        assert_eq!(clamp_concurrency(0), DEFAULT_UPLOAD_CONCURRENCY);
        // In-range values pass through.
        assert_eq!(clamp_concurrency(1), 1);
        assert_eq!(clamp_concurrency(4), 4);
        assert_eq!(
            clamp_concurrency(MAX_UPLOAD_CONCURRENCY),
            MAX_UPLOAD_CONCURRENCY
        );
        // Above the ceiling → clamped down.
        assert_eq!(
            clamp_concurrency(MAX_UPLOAD_CONCURRENCY + 1),
            MAX_UPLOAD_CONCURRENCY
        );
        assert_eq!(clamp_concurrency(1000), MAX_UPLOAD_CONCURRENCY);
    }

    #[test]
    fn enumerate_excludes_session_lock_and_ephemeral_locks() {
        let d = tempdir().unwrap();
        let rt = d.path();
        std::fs::create_dir_all(rt.join("world")).unwrap();
        std::fs::write(rt.join("server.jar"), b"j").unwrap();
        std::fs::write(rt.join("session.lock"), b"s").unwrap();
        std::fs::write(rt.join(".lock"), b"l").unwrap();
        std::fs::write(rt.join("world/session.lock"), b"ws").unwrap();
        let mut got: Vec<String> = enumerate_upload_files(rt)
            .unwrap()
            .into_iter()
            .map(|(_local, rel)| rel)
            .collect();
        got.sort();
        assert_eq!(got, vec!["server.jar".to_string()]);
        assert!(!got.iter().any(|r| r.ends_with("session.lock")));
        assert!(!got.iter().any(|r| r.ends_with(".lock")));
    }

    #[test]
    fn is_excluded_file_matches_lock_files() {
        assert!(is_excluded_file("installer.jar"));
        assert!(is_excluded_file("session.lock"));
        assert!(is_excluded_file(".lock"));
        assert!(!is_excluded_file("server.jar"));
        assert!(!is_excluded_file("server.lock")); // only exact names are excluded
        assert!(!is_excluded_file("my.session.lock")); // only exact names
    }

    #[test]
    fn required_remote_dirs_parent_before_child_deduped() {
        // Mixed depths sharing parents; root-level files contribute nothing.
        let files = vec![
            (PathBuf::from("a"), "server.jar".to_string()), // root → no dir
            (PathBuf::from("b"), "world/level.dat".to_string()),
            (PathBuf::from("c"), "world/region/r.0.0.mca".to_string()),
            (PathBuf::from("d"), "mods/a.jar".to_string()),
        ];
        let dirs = required_remote_dirs(&files);
        // world before world/region (parent-before-child); each dir once.
        assert_eq!(dirs, vec!["world", "world/region", "mods"]);
    }

    #[test]
    fn required_remote_dirs_empty_when_all_root_level() {
        let files = vec![
            (PathBuf::from("a"), "server.jar".to_string()),
            (PathBuf::from("b"), "eula.txt".to_string()),
        ];
        assert!(required_remote_dirs(&files).is_empty());
    }

    #[test]
    fn world_dirs_finds_level_dat_roots_by_any_name() {
        let d = tempdir().unwrap();
        let rt = d.path();
        // A vanilla "world", a renamed "world1", and a non-world "config".
        std::fs::create_dir_all(rt.join("world/DIM-1")).unwrap();
        std::fs::write(rt.join("world/level.dat"), b"x").unwrap();
        std::fs::create_dir_all(rt.join("world1")).unwrap();
        std::fs::write(rt.join("world1/level.dat"), b"y").unwrap();
        std::fs::create_dir_all(rt.join("config")).unwrap();
        std::fs::write(rt.join("config/a.toml"), b"z").unwrap();

        let mut roots: Vec<String> = world_dirs(rt)
            .into_iter()
            .map(|p| {
                p.strip_prefix(rt)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        roots.sort();
        assert_eq!(roots, vec!["world".to_string(), "world1".to_string()]);
    }

    #[test]
    fn enumerate_skip_worlds_excludes_world_trees_keeps_the_rest() {
        let d = tempdir().unwrap();
        let rt = d.path();
        std::fs::create_dir_all(rt.join("world/DIM1")).unwrap();
        std::fs::write(rt.join("world/level.dat"), b"x").unwrap();
        std::fs::write(rt.join("world/DIM1/r.0.0.mca"), b"r").unwrap();
        std::fs::create_dir_all(rt.join("mods")).unwrap();
        std::fs::write(rt.join("mods/a.jar"), b"a").unwrap();
        std::fs::write(rt.join("server.jar"), b"j").unwrap();

        // Default policy (keep worlds): world files present.
        let kept: Vec<String> = enumerate_upload_files_with_policy(rt, &UploadPolicy::default())
            .unwrap()
            .into_iter()
            .map(|(_l, rel)| rel)
            .collect();
        assert!(kept.iter().any(|r| r == "world/level.dat"));
        assert!(kept.iter().any(|r| r == "world/DIM1/r.0.0.mca"));

        // skip_worlds: every file under a world root is gone; the rest stays.
        let mut skipped: Vec<String> =
            enumerate_upload_files_with_policy(rt, &UploadPolicy { skip_worlds: true })
                .unwrap()
                .into_iter()
                .map(|(_l, rel)| rel)
                .collect();
        skipped.sort();
        assert_eq!(
            skipped,
            vec!["mods/a.jar".to_string(), "server.jar".to_string()]
        );
        assert!(!skipped.iter().any(|r| r.starts_with("world/")));
    }

    #[test]
    fn enumerate_no_arg_wrapper_matches_keep_worlds_policy() {
        let d = tempdir().unwrap();
        let rt = d.path();
        std::fs::create_dir_all(rt.join("world")).unwrap();
        std::fs::write(rt.join("world/level.dat"), b"x").unwrap();
        std::fs::write(rt.join("server.jar"), b"j").unwrap();
        let a = enumerate_upload_files(rt).unwrap();
        let b = enumerate_upload_files_with_policy(rt, &UploadPolicy::default()).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn world_dirs_keys_on_dir_directly_containing_level_dat_not_an_ancestor() {
        // A `level.dat` nested under `world/data/` (NOT directly in `world/`)
        // marks `world/data` as the world root — detection keys on the directory
        // that DIRECTLY contains `level.dat`, never a parent. The unrelated
        // `config` tree (no level.dat anywhere) is not a world root.
        let d = tempdir().unwrap();
        let rt = d.path();
        std::fs::create_dir_all(rt.join("world/data")).unwrap();
        std::fs::write(rt.join("world/data/level.dat"), b"x").unwrap();
        std::fs::create_dir_all(rt.join("config")).unwrap();
        std::fs::write(rt.join("config/a.toml"), b"z").unwrap();

        let roots: Vec<String> = world_dirs(rt)
            .into_iter()
            .map(|p| {
                p.strip_prefix(rt)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        // Exactly the dir directly containing level.dat — `world/data`, NOT `world`.
        assert_eq!(roots, vec!["world/data".to_string()]);
    }

    #[test]
    fn export_zip_excludes_session_lock() {
        let d = tempdir().unwrap();
        let rt = d.path().join("runtime");
        std::fs::create_dir_all(rt.join("world")).unwrap();
        std::fs::write(rt.join("server.jar"), b"j").unwrap();
        std::fs::write(rt.join("session.lock"), b"s").unwrap();
        std::fs::write(rt.join(".lock"), b"l").unwrap();
        std::fs::write(rt.join("world/session.lock"), b"ws").unwrap();
        let dest = d.path().join("export.zip");
        export_zip(&rt, &dest).unwrap();
        let f = std::fs::File::open(&dest).unwrap();
        let mut z = zip::ZipArchive::new(f).unwrap();
        let names: Vec<String> = (0..z.len())
            .map(|i| crate::zip_entry::name(&z.by_index(i).unwrap()).into_owned())
            .collect();
        assert!(names.iter().any(|n| n.ends_with("server.jar")));
        assert!(!names.iter().any(|n| n.ends_with("session.lock")));
        assert!(!names.iter().any(|n| n.ends_with(".lock")));
    }
}
