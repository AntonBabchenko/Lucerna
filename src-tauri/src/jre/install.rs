//! `ensure_jre`: the runtime a Minecraft version names, installed and current.
//!
//! `.installed` marker shape: two lines,
//! `<component-version>\n<sha1-of-component-manifest>`. Both must match
//! the live top-level manifest for a runtime to count as current.
//!
//! A working runtime is never given up for a better one. The next build is
//! downloaded beside it and takes its place in one step (`replace`), only while
//! nothing runs from it (`slots`, `platform::runtime_in_use`); when Mojang does
//! not answer, a download fails or the folder is in use, the installed one
//! stays and the caller is told ([`KeptJava`]).

use crate::error::{Error, Result};
use crate::jre::layout::{installed_in, java_exe_in, marker_in, runnable_exes_in, staging_dir};
use crate::jre::manifest::{
    fetch_component_manifest, fetch_top_level, mojang_platform_key, pick_component,
    ComponentManifest, ComponentRef, FileEntry, TopLevelManifest,
};
use crate::jre::replace::{self, SwapError};
use crate::jre::slots;
use crate::network::download_with_sha;
use crate::paths::jres_dir;
use crate::platform::RuntimeUse;
use futures_util::stream::{self, StreamExt, TryStreamExt};
use serde::Serialize;
use specta::Type;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const CONCURRENCY: usize = 8;

/// How long a caller that already has a working runtime waits for Mojang to
/// say whether there is a newer one.
pub(crate) const CHECK_BUDGET: Duration = Duration::from_secs(5);

/// Default component name when MC version JSON has no `javaVersion`
/// field. Mojang ships this for legacy MC.
pub const DEFAULT_LEGACY_COMPONENT: &str = "jre-legacy";

/// Where the `java(.exe)` binary lives once `ensure_jre` succeeds.
/// On Windows we return `javaw.exe` (no console window) — slice 6
/// owns the spawn, not us. Existence is NOT verified here; caller
/// resolves the path then spawns. If the path doesn't exist that's
/// surfaced as a spawn error, not a path error.
pub fn java_executable_path(component: &str, app: &tauri::AppHandle) -> Result<PathBuf> {
    let dir = jres_dir(app).map_err(|e| Error::io("<jres_dir>", e))?;
    Ok(java_exe_in(&dir.join(component)))
}

// ---------------------------------------------------------------- marker

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    pub version: String,
    pub manifest_sha1: String,
}

impl Marker {
    pub fn serialize(&self) -> String {
        format!("{}\n{}", self.version, self.manifest_sha1)
    }

    /// Parse a marker file's contents. Malformed input returns None
    /// (caller treats as cache-miss and re-installs). Permissive
    /// rather than strict: trailing newline / CRLF tolerated.
    pub fn parse(s: &str) -> Option<Self> {
        let mut lines = s.lines();
        let version = lines.next()?.trim().to_string();
        let manifest_sha1 = lines.next()?.trim().to_string();
        if version.is_empty() || manifest_sha1.is_empty() {
            return None;
        }
        Some(Marker {
            version,
            manifest_sha1,
        })
    }
}

pub(crate) fn marker_path(component: &str, app: &tauri::AppHandle) -> Result<PathBuf> {
    let dir = jres_dir(app).map_err(|e| Error::io("<jres_dir>", e))?;
    Ok(marker_in(&dir.join(component)))
}

// ---------------------------------------------------------------- ensure

/// Why an installed runtime was left as it is.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum KeptReason {
    /// Mojang did not say which build is current.
    CheckFailed { cause: Error },
    /// The newer build could not be downloaded or put in place.
    UpdateFailed { cause: Error },
    /// A game, a server or an installer runs from it.
    InUse,
}

/// A working runtime that could not be brought up to date.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct KeptJava {
    pub component: String,
    /// The build that stays, as Mojang names it (`21.0.7`).
    pub installed: String,
    /// The build it should have become; `None` when that is not known.
    pub available: Option<String>,
    pub reason: KeptReason,
}

#[derive(Debug, Clone, PartialEq)]
pub enum JreOutcome {
    /// Nothing to do.
    Current,
    /// A build was downloaded and put in place.
    Installed,
    /// The installed build stays.
    Kept(KeptJava),
}

/// Have `component` installed and current on this platform.
///
/// Errors only when there is no working runtime to fall back on. Emits progress
/// only when something is downloaded: 0 of 0 while the download, or another
/// caller's download of the same runtime, is being waited for.
pub async fn ensure_jre(
    component: &str,
    app: &tauri::AppHandle,
    on_progress: impl Fn(u32, u32, u64) + Send + Sync + 'static,
) -> Result<JreOutcome> {
    ensure_jre_with(component, app, fetch_top_level(), on_progress).await
}

/// [`ensure_jre`] for a caller that already asked Mojang for the build list
/// (or already knows it cannot be had).
pub(crate) async fn ensure_jre_with(
    component: &str,
    app: &tauri::AppHandle,
    latest: impl Future<Output = Result<TopLevelManifest>>,
    on_progress: impl Fn(u32, u32, u64) + Send + Sync + 'static,
) -> Result<JreOutcome> {
    let jres = jres_dir(app).map_err(|e| Error::io("<jres_dir>", e))?;
    let platform_key = mojang_platform_key(current_os(), current_arch())?;
    let request = Request {
        jres: &jres,
        component,
        platform_key,
        budget: CHECK_BUDGET,
    };
    let fetch = {
        let app = app.clone();
        move |url: String, dest: PathBuf, sha1: String| {
            let app = app.clone();
            async move { download_with_sha(&app, &url, &dest, &sha1, "jre").await }
        }
    };
    let outcome = ensure_in(request, latest, fetch, on_progress).await?;
    match &outcome {
        JreOutcome::Current => {}
        JreOutcome::Installed => stamp_gpu_preference(component, app),
        JreOutcome::Kept(kept) => crate::diag!(
            "jre: {component} stays at {} (current: {}): {:?}",
            kept.installed,
            kept.available.as_deref().unwrap_or("unknown"),
            kept.reason
        ),
    }
    Ok(outcome)
}

struct Request<'a> {
    jres: &'a Path,
    component: &'a str,
    platform_key: &'a str,
    budget: Duration,
}

/// The whole of `ensure_jre` below the `AppHandle`. `fetch` downloads one file
/// (url, destination, sha1). It is a parameter so that the tests do not link
/// the code that reports to the window: a Windows test binary that holds it
/// does not start (docs/TESTING.md).
async fn ensure_in<F>(
    request: Request<'_>,
    latest: impl Future<Output = Result<TopLevelManifest>>,
    fetch: impl Fn(String, PathBuf, String) -> F,
    on_progress: impl Fn(u32, u32, u64) + Send + Sync + 'static,
) -> Result<JreOutcome>
where
    F: Future<Output = Result<()>>,
{
    let Request {
        jres,
        component,
        platform_key,
        budget,
    } = request;
    let lock = slots::update_lock(component);
    let _updating = match lock.try_lock() {
        Ok(updating) => updating,
        Err(_) => {
            // Another caller downloads this runtime. Said, so that a launch can
            // offer not to wait for it.
            on_progress(0, 0, 0);
            lock.lock().await
        }
    };

    {
        let (jres, component) = (jres.to_path_buf(), component.to_string());
        blocking(move || {
            // Leased: something started from the live folder, so it is whole.
            slots::swap_if_idle(&component, || replace::recover(&jres, &component))
                .unwrap_or(Ok(()))
        })
        .await??;
    }

    let live = jres.join(component);
    let installed = installed_in(&live)?;
    let kept = |installed: &Marker, available: Option<&ComponentRef>, reason| {
        Ok(JreOutcome::Kept(KeptJava {
            component: component.to_string(),
            installed: installed.version.clone(),
            available: available.map(|r| r.version.name.clone()),
            reason,
        }))
    };

    let found = match &installed {
        None => latest.await,
        Some(_) => match tokio::time::timeout(budget, latest).await {
            Ok(answer) => answer,
            Err(_) => Err(crate::network::failure::timed_out(
                crate::jre::manifest::TOP_LEVEL_URL,
            )),
        },
    }
    .and_then(|top| pick_component(&top, platform_key, component));
    let current = match (found, &installed) {
        (Ok(current), _) => current,
        (Err(cause), Some(here)) => return kept(here, None, KeptReason::CheckFailed { cause }),
        (Err(cause), None) => return Err(cause),
    };

    if installed.as_ref().is_some_and(|m| {
        m.version == current.version.name && m.manifest_sha1 == current.manifest.sha1
    }) {
        return Ok(JreOutcome::Current);
    }

    let failed = |cause: Error| match &installed {
        Some(here) => kept(here, Some(&current), KeptReason::UpdateFailed { cause }),
        None => Err(cause),
    };
    let in_use = || match &installed {
        Some(here) => kept(here, Some(&current), KeptReason::InUse),
        // Something runs from a folder that is not a whole runtime.
        None => Err(Error::InstanceBusy),
    };

    // Asked before the download, which would otherwise be for nothing.
    if slots::is_leased(component) || used_by_a_process(&live).await? {
        return in_use();
    }
    on_progress(0, 0, 0);
    let manifest = match fetch_component_manifest(&current).await {
        Ok(manifest) => manifest,
        Err(cause) => return failed(cause),
    };

    let staging = staging_dir(jres, component, &current.manifest.sha1);
    replace::sweep_staging(jres, component, Some(&staging));
    let marker = Marker {
        version: current.version.name.clone(),
        manifest_sha1: current.manifest.sha1.clone(),
    };
    let staged = async {
        download_files(&manifest, &staging, &live, fetch, on_progress).await?;
        // Marker last: only after every file landed.
        let path = marker_in(&staging);
        tokio::fs::write(&path, marker.serialize())
            .await
            .map_err(|e| Error::io(path.display().to_string(), e))
    }
    .await;
    if let Err(cause) = staged {
        return failed(cause);
    }

    // On a blocking thread of its own: dropping this future (a skipped
    // preparation) cannot stop it between the two renames.
    let swapped = {
        let (jres, component) = (jres.to_path_buf(), component.to_string());
        blocking(move || {
            slots::swap_if_idle(&component, || {
                match crate::platform::runtime_in_use(&live, &runnable_exes_in(&live)) {
                    RuntimeUse::Free => replace::swap(&jres, &component, &staging),
                    RuntimeUse::InUse => Err(SwapError::Busy),
                }
            })
            .unwrap_or(Err(SwapError::Busy))
        })
        .await?
    };
    match swapped {
        Ok(()) => Ok(JreOutcome::Installed),
        Err(SwapError::Busy) => in_use(),
        Err(SwapError::Failed(cause)) => failed(cause),
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| Error::io("<jre>", format!("join: {e}")))
}

async fn used_by_a_process(live: &Path) -> Result<bool> {
    let live = live.to_path_buf();
    blocking(move || {
        crate::platform::runtime_in_use(&live, &runnable_exes_in(&live)) == RuntimeUse::InUse
    })
    .await
}

/// Stamp the just-installed runtime with the user's GPU preference and
/// notify once. Only when non-Auto (Auto = nothing changed) — and only
/// when the stamp actually landed: `GpuPrefApplied` is the UI's evidence
/// that the preference was applied to the new runtime, so a failed
/// registry sync (or an unresolvable java path) must log and stay silent
/// instead of announcing an application that never happened. Mirrors the
/// launch path's handling in `launch/spawn.rs`.
fn stamp_gpu_preference(component: &str, app: &tauri::AppHandle) {
    use tauri_specta::Event;
    let pref = crate::paths::app_file(app)
        .ok()
        .and_then(|p| crate::instances::store::read_app_json(&p).ok())
        .map(|f| f.general.gpu_preference)
        .unwrap_or_default();
    if pref != crate::instances::schema::GpuPreference::Auto {
        let synced = match (
            java_executable_path(component, app),
            crate::gpu_pref::record_path(app),
        ) {
            (Ok(exe), Ok(record)) => {
                match crate::gpu_pref::apply(&crate::platform::gpu::OsRegistry, &record, &exe, pref)
                {
                    Ok(crate::gpu_pref::Applied::Written)
                    | Ok(crate::gpu_pref::Applied::AlreadyOurs) => true,
                    Ok(crate::gpu_pref::Applied::Refused(why)) => {
                        crate::diag!("gpu: refused for {}: {why}", exe.display());
                        false
                    }
                    Err(e) => {
                        crate::diag!("gpu: apply failed for {}: {e}", exe.display());
                        false
                    }
                }
            }
            (Err(e), _) => {
                crate::diag!("gpu: no java path to stamp for {component}: {e}");
                false
            }
            (_, Err(e)) => {
                crate::diag!("gpu: cannot resolve the record path: {e}");
                false
            }
        };
        if synced {
            let gpu_name = match crate::platform::gpu::capability() {
                crate::platform::gpu::GpuCapability::Available { high, low, .. } => match pref {
                    crate::instances::schema::GpuPreference::HighPerformance => high,
                    crate::instances::schema::GpuPreference::PowerSaving => low,
                    crate::instances::schema::GpuPreference::Auto => None,
                },
                _ => None,
            };
            // Best-effort notification: a dropped event costs a toast, not state.
            let _ = crate::commands::GpuPrefApplied {
                preference: pref,
                gpu_name,
            }
            .emit(app);
        }
    }
}

/// Reject a manifest-declared entry key (the relative dest path) that would
/// escape `comp_root` when joined — absolute, drive-letter, backslash, or any
/// `..`/`.`/root component. Same rooted/zip-slip guard used for modpack
/// overrides; a Mojang manifest key is always a plain relative path like
/// `bin/java`, so a rejection means the manifest is malformed or tampered.
fn is_safe_manifest_rel(rel: &str) -> bool {
    crate::mods::modpack::path_safety::is_safe_relative_path(rel)
}

/// `true` iff the symlink at `link_rel` pointing at `target` resolves (lexically,
/// resolving `..`) to a path that stays inside `comp_root`. Mojang link targets
/// are legitimately relative and may contain `..` (e.g. `../legal`), so `..` is
/// allowed — but only as far as it does not climb above the component root.
fn link_target_within_root(comp_root: &Path, link_rel: &str, target: &str) -> bool {
    // Absolute targets always escape a rooted install.
    if target.starts_with('/') || target.starts_with('\\') {
        return false;
    }
    if target.len() > 1 && target.as_bytes()[1] == b':' {
        return false; // Windows drive letter
    }
    // Resolve the link target relative to the link's parent directory, then
    // lexically normalize the whole path into a component stack (folding `.`
    // and popping on `..`). The result must remain a (non-strict) descendant
    // of the normalized comp_root.
    fn normalize(p: &Path) -> Option<Vec<std::ffi::OsString>> {
        let mut stack: Vec<std::ffi::OsString> = Vec::new();
        for c in p.components() {
            match c {
                Component::CurDir => {}
                Component::ParentDir => {
                    // Popping past the top means the path climbed above root.
                    stack.pop()?;
                }
                Component::Normal(seg) => stack.push(seg.to_os_string()),
                Component::Prefix(pref) => stack.push(pref.as_os_str().to_os_string()),
                Component::RootDir => stack.push(std::ffi::OsString::from("/")),
            }
        }
        Some(stack)
    }
    let link_path = comp_root.join(link_rel);
    let base = link_path.parent().unwrap_or(comp_root);
    let Some(resolved) = normalize(&base.join(target)) else {
        return false; // `..` climbed above the filesystem root
    };
    let Some(root) = normalize(comp_root) else {
        return false;
    };
    // resolved must start with every component of root (i.e. stay inside it).
    resolved.len() >= root.len() && resolved[..root.len()] == root[..]
}

/// Fill `comp_root` with the files of `manifest`. A file `comp_root` already
/// has (an earlier, cancelled download) is kept, one `reuse` has (the build
/// being replaced) is copied, both by their sha1; the rest is downloaded.
async fn download_files<F>(
    manifest: &ComponentManifest,
    comp_root: &std::path::Path,
    reuse: &std::path::Path,
    fetch: impl Fn(String, PathBuf, String) -> F,
    on_progress: impl Fn(u32, u32, u64) + Send + Sync + 'static,
) -> Result<()>
where
    F: Future<Output = Result<()>>,
{
    // First pass: count files + make all directories. Sequential.
    // Collect file entries by value to drop the &manifest borrow before
    // we move on_progress (an FnOnce-friendly value) into the stream.
    let mut file_entries: Vec<(String, bool, super::manifest::FileDownload)> = Vec::new();
    let mut dir_paths: Vec<std::path::PathBuf> = Vec::new();
    let mut link_entries: Vec<(String, String)> = Vec::new();
    for (rel, entry) in &manifest.files {
        // Reject a manifest key that would escape comp_root when joined (the
        // same rooted/zip-slip guard used for modpack overrides). A well-formed
        // Mojang manifest never trips this; a tampered one is refused.
        if !is_safe_manifest_rel(rel) {
            return Err(Error::io(
                comp_root.join(rel).display().to_string(),
                "unsafe JRE manifest path (escapes component root)",
            ));
        }
        let dest = comp_root.join(rel);
        match entry {
            FileEntry::Directory {} => dir_paths.push(dest),
            FileEntry::Link { target } => {
                // A symlink target may be relative with `..` (Mojang uses
                // `../legal`), but must not resolve outside comp_root.
                if !link_target_within_root(comp_root, rel, target) {
                    return Err(Error::io(
                        dest.display().to_string(),
                        format!("unsafe JRE symlink target '{target}' (escapes component root)"),
                    ));
                }
                link_entries.push((rel.clone(), target.clone()));
            }
            FileEntry::File {
                executable,
                downloads,
            } => {
                file_entries.push((rel.clone(), *executable, downloads.raw.clone()));
            }
        }
    }
    for d in dir_paths {
        tokio::fs::create_dir_all(&d)
            .await
            .map_err(|e| Error::io(d.display().to_string(), e))?;
    }

    // Symlinks (Unix JRE manifests only). Created after directories so the
    // parent exists; the target may not exist yet (dangling links are fine
    // until the target file lands). On Windows `platform::symlink` errors —
    // but Windows manifests never carry link entries, so this stays empty.
    for (rel, target) in link_entries {
        let dest = comp_root.join(&rel);
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| Error::io(parent.display().to_string(), e))?;
        }
        crate::platform::symlink(&target, &dest)
            .map_err(|e| Error::io(dest.display().to_string(), e))?;
    }

    let total = file_entries.len() as u32;
    let progress = Arc::new(on_progress);
    let done = Arc::new(AtomicU32::new(0));
    let bytes = Arc::new(AtomicU64::new(0));

    let fetch = &fetch;
    let comp_root_owned = comp_root.to_path_buf();
    let reuse_owned = reuse.to_path_buf();
    // Honour the per-file `executable` flag from the Mojang JRE manifest.
    // On Windows `set_executable` is a no-op (extensions decide); on Unix it
    // chmods 0o755 so `bin/java` is runnable. Applied on both the freshly
    // downloaded and the SHA-matched-skip paths (idempotent).
    stream::iter(file_entries.into_iter())
        .map(|(rel, executable, raw)| {
            let comp_root = comp_root_owned.clone();
            let reuse = reuse_owned.clone();
            let progress = Arc::clone(&progress);
            let done = Arc::clone(&done);
            let bytes = Arc::clone(&bytes);
            async move {
                let dest = comp_root.join(&rel);
                let transferred: u64 = if file_matches_sha(&dest, &raw.sha1).await
                    || copied_from(&reuse.join(&rel), &dest, &raw.sha1).await
                {
                    0
                } else {
                    fetch(raw.url, dest.clone(), raw.sha1).await?;
                    raw.size
                };
                if executable {
                    crate::platform::set_executable(&dest)
                        .map_err(|e| Error::io(dest.display().to_string(), e))?;
                }
                let d = done.fetch_add(1, Ordering::Relaxed) + 1;
                let b = bytes.fetch_add(transferred, Ordering::Relaxed) + transferred;
                progress(d, total, b);
                Ok::<(), Error>(())
            }
        })
        .buffer_unordered(CONCURRENCY)
        // Short-circuit on the first error: stop consuming and drop the
        // remaining in-flight downloads rather than running them all to
        // completion before surfacing the failure.
        .try_collect::<Vec<()>>()
        .await?;
    Ok(())
}

/// Copy `from` to `to` when it has the wanted bytes, and check the copy. A
/// copy that fails only costs the download that follows.
async fn copied_from(from: &Path, to: &Path, sha1: &str) -> bool {
    if !file_matches_sha(from, sha1).await {
        return false;
    }
    if let Some(parent) = to.parent() {
        if let Err(e) = tokio::fs::create_dir_all(parent).await {
            crate::diag!("jre: cannot create {}: {e}", parent.display());
            return false;
        }
    }
    match tokio::fs::copy(from, to).await {
        Ok(_) => file_matches_sha(to, sha1).await,
        Err(e) => {
            crate::diag!("jre: cannot copy {}: {e}", from.display());
            false
        }
    }
}

async fn file_matches_sha(path: &std::path::Path, expected_sha_hex: &str) -> bool {
    let Ok(bytes) = tokio::fs::read(path).await else {
        return false;
    };
    use sha1::{Digest, Sha1};
    let got = hex::encode(Sha1::digest(&bytes));
    got == expected_sha_hex
}

fn current_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

fn current_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x64"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x86"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_round_trip() {
        let m = Marker {
            version: "21.0.3".into(),
            manifest_sha1: "abc123".into(),
        };
        let s = m.serialize();
        let parsed = Marker::parse(&s).unwrap();
        assert_eq!(parsed, m);
    }

    #[test]
    fn marker_parse_tolerates_crlf_and_trailing_newline() {
        let s = "21.0.3\r\nabc123\r\n";
        let parsed = Marker::parse(s).unwrap();
        assert_eq!(parsed.version, "21.0.3");
        assert_eq!(parsed.manifest_sha1, "abc123");
    }

    #[test]
    fn marker_parse_rejects_single_line() {
        assert!(Marker::parse("21.0.3\n").is_none());
        assert!(Marker::parse("21.0.3").is_none());
    }

    #[test]
    fn marker_parse_rejects_empty_fields() {
        assert!(Marker::parse("\nabc123\n").is_none());
        assert!(Marker::parse("21.0.3\n\n").is_none());
        assert!(Marker::parse("").is_none());
    }

    #[test]
    fn ensure_jre_module_paths_resolve() {
        // We can't construct a real AppHandle in unit tests, so we
        // verify path construction logic via a parallel pure helper.
        let comp_root = std::path::PathBuf::from("C:/fake/jres/java-runtime-gamma");
        let dest = comp_root.join("bin/java.exe");
        assert_eq!(
            dest,
            std::path::PathBuf::from("C:/fake/jres/java-runtime-gamma/bin/java.exe")
        );
    }

    #[test]
    fn current_os_returns_known_value() {
        let os = current_os();
        assert!(["windows", "macos", "linux"].contains(&os));
    }

    #[test]
    fn current_arch_returns_known_value() {
        let arch = current_arch();
        assert!(["x64", "aarch64", "x86"].contains(&arch));
    }

    #[test]
    fn manifest_rel_rejects_escaping_paths() {
        assert!(is_safe_manifest_rel("bin/java"));
        assert!(is_safe_manifest_rel("lib/server/libjvm.so"));
        assert!(!is_safe_manifest_rel("../escape"));
        assert!(!is_safe_manifest_rel("bin/../../etc/passwd"));
        assert!(!is_safe_manifest_rel("/abs/path"));
        assert!(!is_safe_manifest_rel("C:/win"));
        assert!(!is_safe_manifest_rel("bin\\java.exe"));
        assert!(!is_safe_manifest_rel(""));
    }

    #[test]
    fn link_target_allows_relative_within_root() {
        let root = Path::new("/jres/java-runtime-gamma");
        // Mojang's real shape: legal/link -> ../legal (stays inside root).
        assert!(link_target_within_root(root, "legal/link", "../legal"));
        // A sibling file under the same root.
        assert!(link_target_within_root(root, "bin/java", "javaw"));
        assert!(link_target_within_root(
            root,
            "jre.bundle/Contents/Home/bin/java",
            "../lib/jli/libjli.dylib"
        ));
    }

    #[test]
    fn link_target_rejects_escaping_root() {
        let root = Path::new("/jres/java-runtime-gamma");
        // Climbs above the component root.
        assert!(!link_target_within_root(
            root,
            "bin/java",
            "../../etc/passwd"
        ));
        assert!(!link_target_within_root(
            root,
            "legal/link",
            "../../../secret"
        ));
        // Absolute targets are always rejected.
        assert!(!link_target_within_root(root, "bin/java", "/etc/passwd"));
        assert!(!link_target_within_root(root, "bin/java", "C:/windows"));
    }

    // ---- ensure_in: an installed runtime against Mojang's answer ------------

    use crate::jre::layout::fixture::{runtime, version_of};
    use crate::jre::layout::java_exe_in as exe_in;
    use wiremock::matchers::{method, path as url_path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const PLATFORM: &str = "windows-x64";

    fn sha1_hex(bytes: &str) -> String {
        use sha1::{Digest, Sha1};
        hex::encode(Sha1::digest(bytes.as_bytes()))
    }

    /// Mojang with one component at `version`, its executable holding that
    /// text. `exe_status`: how it answers for the executable.
    struct Mojang {
        server: MockServer,
        latest: TopLevelManifest,
        _seam: crate::test_seam::SeamScope,
    }

    async fn mojang(component: &str, version: &str, exe_status: u16) -> Mojang {
        let server = MockServer::start().await;
        let seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let exe = exe_in(Path::new("c"));
        let rel = exe
            .strip_prefix("c")
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let files = serde_json::json!({ "files": { rel: {
            "type": "file",
            "executable": true,
            "downloads": { "raw": {
                "sha1": sha1_hex(version),
                "size": version.len(),
                "url": format!("{}/exe", server.uri()),
            } }
        } } });
        Mock::given(method("GET"))
            .and(url_path("/files.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(files))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(url_path("/exe"))
            .respond_with(ResponseTemplate::new(exe_status).set_body_string(version))
            .mount(&server)
            .await;
        let latest = serde_json::from_value(serde_json::json!({ PLATFORM: { component: [{
            "availability": { "group": 1, "progress": 100 },
            "manifest": {
                "url": format!("{}/files.json", server.uri()),
                "sha1": sha1_hex(&format!("manifest of {version}")),
                "size": 1,
            },
            "version": { "name": version, "released": "2026-11-30" }
        }] } }))
        .unwrap();
        Mojang {
            server,
            latest,
            _seam: seam,
        }
    }

    async fn ensure(
        jres: &Path,
        component: &str,
        latest: impl Future<Output = Result<TopLevelManifest>>,
    ) -> Result<JreOutcome> {
        let request = Request {
            jres,
            component,
            platform_key: PLATFORM,
            budget: Duration::from_millis(200),
        };
        let fetch = |url: String, dest: PathBuf, sha1: String| async move {
            crate::network::download::download_no_emit(&url, &dest, &sha1, "jre").await
        };
        ensure_in(request, latest, fetch, |_, _, _| {}).await
    }

    fn leftovers(jres: &Path) -> Vec<String> {
        std::fs::read_dir(jres)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with('.'))
            .collect()
    }

    #[tokio::test]
    async fn an_old_runtime_is_replaced_by_the_current_build() {
        let t = tempfile::tempdir().unwrap();
        let c = "ensure-test-update";
        let live = t.path().join(c);
        runtime(&live, "21.0.7");
        let m = mojang(c, "21.0.13.1", 200).await;
        let done = ensure(t.path(), c, async { Ok(m.latest.clone()) })
            .await
            .unwrap();
        assert_eq!(done, JreOutcome::Installed);
        assert_eq!(version_of(&live).as_deref(), Some("21.0.13.1"));
        assert!(leftovers(t.path()).is_empty());
        let again = ensure(t.path(), c, async { Ok(m.latest.clone()) }).await;
        assert_eq!(again.unwrap(), JreOutcome::Current);
        // The file list and the executable, once each.
        assert_eq!(m.server.received_requests().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn without_an_answer_the_installed_runtime_stays() {
        let t = tempfile::tempdir().unwrap();
        let c = "ensure-test-offline";
        let live = t.path().join(c);
        runtime(&live, "21.0.7");
        let refused = ensure(t.path(), c, async { Err(Error::io("x", "offline")) }).await;
        let silent = ensure(t.path(), c, std::future::pending()).await;
        for answer in [refused, silent] {
            let JreOutcome::Kept(kept) = answer.unwrap() else {
                panic!("must keep what is installed");
            };
            assert_eq!(kept.installed, "21.0.7");
            assert!(matches!(kept.reason, KeptReason::CheckFailed { .. }));
        }
        assert_eq!(version_of(&live).as_deref(), Some("21.0.7"));
    }

    #[tokio::test]
    async fn without_a_runtime_a_failed_answer_is_the_error() {
        let t = tempfile::tempdir().unwrap();
        let e = ensure(t.path(), "ensure-test-none", async {
            Err(Error::io("x", "offline"))
        })
        .await;
        assert!(e.is_err());
    }

    #[tokio::test]
    async fn a_failed_download_leaves_the_installed_runtime() {
        let t = tempfile::tempdir().unwrap();
        let c = "ensure-test-broken-download";
        let live = t.path().join(c);
        runtime(&live, "21.0.7");
        let m = mojang(c, "21.0.13.1", 404).await;
        let JreOutcome::Kept(kept) = ensure(t.path(), c, async { Ok(m.latest.clone()) })
            .await
            .unwrap()
        else {
            panic!("must keep what is installed");
        };
        assert_eq!(kept.available.as_deref(), Some("21.0.13.1"));
        assert!(matches!(kept.reason, KeptReason::UpdateFailed { .. }));
        assert_eq!(version_of(&live).as_deref(), Some("21.0.7"));
    }

    #[tokio::test]
    async fn a_runtime_something_runs_from_is_left_alone_without_a_download() {
        let t = tempfile::tempdir().unwrap();
        let c = "ensure-test-leased";
        let live = t.path().join(c);
        runtime(&live, "21.0.7");
        let m = mojang(c, "21.0.13.1", 200).await;
        let running = slots::lease(c);
        let JreOutcome::Kept(kept) = ensure(t.path(), c, async { Ok(m.latest.clone()) })
            .await
            .unwrap()
        else {
            panic!("must keep what runs");
        };
        assert_eq!(kept.reason, KeptReason::InUse);
        assert!(leftovers(t.path()).is_empty());
        drop(running);
        let after = ensure(t.path(), c, async { Ok(m.latest.clone()) }).await;
        assert_eq!(after.unwrap(), JreOutcome::Installed);
    }

    #[tokio::test]
    async fn a_runtime_without_its_executable_is_installed_again() {
        let t = tempfile::tempdir().unwrap();
        let c = "ensure-test-no-exe";
        let live = t.path().join(c);
        let m = mojang(c, "21.0.13.1", 200).await;
        let first = ensure(t.path(), c, async { Ok(m.latest.clone()) }).await;
        assert_eq!(first.unwrap(), JreOutcome::Installed);
        std::fs::remove_file(exe_in(&live)).unwrap();
        let second = ensure(t.path(), c, async { Ok(m.latest.clone()) }).await;
        assert_eq!(second.unwrap(), JreOutcome::Installed);
        assert_eq!(version_of(&live).as_deref(), Some("21.0.13.1"));
    }

    #[tokio::test]
    async fn a_dropped_update_leaves_the_runtime_and_keeps_what_was_downloaded() {
        let t = tempfile::tempdir().unwrap();
        let c = "ensure-test-dropped";
        let live = t.path().join(c);
        runtime(&live, "21.0.7");
        let m = mojang(c, "21.0.13.1", 200).await;
        // A second file that never arrives holds the download open.
        m.server.reset().await;
        let rel = exe_in(Path::new("c"));
        let rel = rel
            .strip_prefix("c")
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let file = |text: &str, at: &str| {
            serde_json::json!({ "type": "file", "executable": false, "downloads": { "raw": {
                "sha1": sha1_hex(text), "size": 1, "url": format!("{}{at}", m.server.uri()) } } })
        };
        let files = serde_json::json!({ "files": {
            rel: file("21.0.13.1", "/exe"), "lib/modules": file("never", "/slow") } });
        for (at, answer) in [
            (
                "/files.json",
                ResponseTemplate::new(200).set_body_json(files),
            ),
            (
                "/exe",
                ResponseTemplate::new(200).set_body_string("21.0.13.1"),
            ),
            (
                "/slow",
                ResponseTemplate::new(200)
                    .set_body_string("never")
                    .set_delay(Duration::from_secs(30)),
            ),
        ] {
            Mock::given(method("GET"))
                .and(url_path(at))
                .respond_with(answer)
                .mount(&m.server)
                .await;
        }
        let staging = staging_dir(t.path(), c, &sha1_hex("manifest of 21.0.13.1"));
        {
            let update = ensure(t.path(), c, async { Ok(m.latest.clone()) });
            tokio::pin!(update);
            while version_of(&staging).as_deref() != Some("21.0.13.1") {
                tokio::select! {
                    done = &mut update => panic!("finished early: {done:?}"),
                    () = tokio::time::sleep(Duration::from_millis(20)) => {}
                }
            }
        }
        assert_eq!(version_of(&live).as_deref(), Some("21.0.7"));
        assert!(installed_in(&staging).unwrap().is_none(), "not complete");
        assert_eq!(leftovers(t.path()).len(), 1, "kept for the next try");
    }
}
