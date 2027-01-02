//! One-shot startup migration. Run from `lib.rs` setup hook before
//! any commands are exposed. Idempotent — exits early if `app.json`
//! already exists.
//!
//! Five scenarios:
//! 1. `app.json` present → noop.
//! 2. No legacy `instances/default/` → seed an empty "Default"
//!    instance with `mc_version=""` (fresh install), in a readable
//!    `instances/Default/` directory.
//! 3. Legacy `default/` + `versions/` has vanilla releases → keep the
//!    legacy `default/` directory (its readable name becomes the id),
//!    write `instance.json` with the newest-mtime release as `mc_version`.
//! 4. Legacy `default/` + `versions/` empty → migrate with `mc_version=""`.
//! 5. Legacy `default/` + `versions/` has only synthetic IDs (Fabric
//!    profiles etc.) → migrate with `mc_version=""` (synth IDs are
//!    not what the UI wants in this field; the user can re-pick).

use crate::error::{Error, Result};
use crate::instances::schema::{
    AppFile, GeneralSettings, InstanceFile, LoaderKind, OnboardingState,
};
use crate::instances::store::{replace_app_json, update_app_json, write_instance_json, Verdict};
use crate::paths::{app_dir, app_file, instance_json};
use std::path::Path;
use std::time::SystemTime;

/// Idempotent: noop if `app.json` already exists. Otherwise creates one
/// instance (migrating legacy `default/` if present, else seeding empty).
pub fn migrate_or_seed(app: &tauri::AppHandle) -> Result<()> {
    let app_root = app_dir(app).map_err(|e| Error::io("<app_dir>", e))?;
    let app_file_path = app_file(app).map_err(|e| Error::io("<app_file>", e))?;

    // Scenario 1.
    if app_file_path.exists() {
        // Even if app.json exists, repair `active_instance` if it points at
        // nothing on disk (also done lazily by `get_active_instance`). A file
        // that cannot be read or written is SAID, not skipped: every later
        // reader fails on it too, and the log is where that shows first.
        if let Err(e) = update_app_json(&app_file_path, |af| {
            let Some(active) = af.active_instance.clone() else {
                return Verdict::Unchanged;
            };
            let p = app_root
                .join("instances")
                .join(&active)
                .join("instance.json");
            if p.exists() {
                return Verdict::Unchanged;
            }
            af.active_instance = None;
            Verdict::Write
        }) {
            crate::diag!(
                "[migrate] cannot repair active_instance in {}: {e}",
                app_file_path.display()
            );
        }
        return Ok(());
    }

    let instances_dir = app_root.join("instances");
    let legacy_default = instances_dir.join("default");
    std::fs::create_dir_all(&instances_dir)
        .map_err(|e| Error::io(instances_dir.display().to_string(), e))?;

    let now_ms = unix_ms_f64();
    let mc_version = best_guess_mc_version(&app_root.join("versions")).unwrap_or_default();

    // The fresh-seed branch reserves a new directory that must be rolled back if
    // any write below fails (else the next launch reserves `Default-2` and leaks
    // an empty `Default/`). The legacy branch reuses an existing directory and
    // must NOT be cleaned up on failure — hence the guard is optional.
    let (id, cleanup) = if legacy_default.is_dir() {
        // Scenario 3/4/5 — keep the legacy `default/` directory as-is; its
        // readable name becomes the id (no UUID rename anymore).
        ("default".to_string(), None)
    } else {
        // Scenario 2 — fresh install. Reserve a readable "Default" directory
        // (atomic, so it never writes into a pre-existing user directory).
        let (id, dir) =
            crate::naming::reserve_unique_dir(&instances_dir, "Default", None, "instance")?;
        let cleanup = crate::naming::DirCleanup::new(&dir);
        std::fs::create_dir_all(dir.join(".minecraft"))
            .map_err(|e| Error::io(dir.display().to_string(), e))?;
        (id, Some(cleanup))
    };

    let inst = InstanceFile {
        id: id.clone(),
        uid: Some(crate::instances::ids::new_id()),
        name: "Default".into(),
        mc_version,
        loader: LoaderKind::Vanilla,
        loader_version: None,
        max_heap_mb: 2048,
        min_heap_mb: None,
        extra_jvm_args: String::new(),
        created_unix_ms: now_ms,
        mrpack_name: None,
        mrpack_version: None,
        mrpack_project_id: None,
        mrpack_source: None,
        mrpack_summary: None,
        mrpack_version_id: None,
        integrity: None,
        imported_from: None,
        created_from_server: None,
        handled_log_sig: None,
        java: None,
        file_access: None,
    };
    write_instance_json(
        &instance_json(app, &id).map_err(|e| Error::io("<instance_json>", e))?,
        &inst,
    )?;
    replace_app_json(
        &app_file_path,
        &AppFile {
            active_instance: Some(id),
            onboarding: OnboardingState::default(),
            general: GeneralSettings::default(),
            update_dismissed_version: None,
            changelog_seen_version: None,
        },
    )?;
    // Seed committed — disarm the rollback guard (if any) so the reserved
    // `Default/` directory is kept.
    if let Some(cleanup) = cleanup {
        cleanup.keep();
    }
    Ok(())
}

/// Scan `versions_dir` for subdirectories matching the vanilla release
/// format (`^\d+\.\d+(\.\d+)?$`). Return the newest by mtime, or `None`
/// when none match. Synthetic loader profiles (`fabric-loader-...`,
/// `quilt-loader-...`) are filtered out by the regex.
pub fn best_guess_mc_version(versions_dir: &Path) -> Option<String> {
    let entries = std::fs::read_dir(versions_dir).ok()?;
    let mut best: Option<(SystemTime, String)> = None;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_dir() {
            continue;
        }
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if !looks_like_release(name) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let Ok(mtime) = meta.modified() else { continue };
        match &best {
            Some((t, _)) if *t >= mtime => {}
            _ => best = Some((mtime, name.to_string())),
        }
    }
    best.map(|(_, name)| name)
}

fn looks_like_release(name: &str) -> bool {
    // `^\d+\.\d+(\.\d+)?$` without pulling in the `regex` crate.
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return false;
    }
    parts
        .iter()
        .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

fn unix_ms_f64() -> f64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tempfile::tempdir;

    fn touch(p: &PathBuf) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"").unwrap();
    }

    #[test]
    fn looks_like_release_accepts_two_and_three_part() {
        assert!(looks_like_release("1.20"));
        assert!(looks_like_release("1.20.4"));
        assert!(looks_like_release("1.21"));
    }

    #[test]
    fn looks_like_release_rejects_snapshots_and_synth_ids() {
        assert!(!looks_like_release(""));
        assert!(!looks_like_release("24w14a"));
        assert!(!looks_like_release("1.20.4-pre1"));
        assert!(!looks_like_release("fabric-loader-0.16.5-1.20.4"));
        assert!(!looks_like_release("1.20."));
        assert!(!looks_like_release(".1.20"));
    }

    #[test]
    fn best_guess_returns_none_for_missing_versions_dir() {
        let dir = tempdir().unwrap();
        assert_eq!(best_guess_mc_version(&dir.path().join("nope")), None);
    }

    #[test]
    fn best_guess_returns_none_for_empty_versions_dir() {
        let dir = tempdir().unwrap();
        let v = dir.path().join("versions");
        std::fs::create_dir_all(&v).unwrap();
        assert_eq!(best_guess_mc_version(&v), None);
    }

    #[test]
    fn best_guess_returns_none_for_only_synth_ids() {
        let dir = tempdir().unwrap();
        let v = dir.path().join("versions");
        touch(&v.join("fabric-loader-0.16.5-1.20.4/x.json"));
        touch(&v.join("quilt-loader-0.27.1-1.21/x.json"));
        assert_eq!(best_guess_mc_version(&v), None);
    }

    #[test]
    fn best_guess_picks_newest_release_by_mtime() {
        let dir = tempdir().unwrap();
        let v = dir.path().join("versions");
        std::fs::create_dir_all(v.join("1.19.4")).unwrap();
        // Sleep briefly so the second dir has a strictly newer mtime.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::create_dir_all(v.join("1.20.4")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::create_dir_all(v.join("1.21")).unwrap();
        // Add a synth ID newer than all releases — should be filtered out.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::create_dir_all(v.join("fabric-loader-0.16.5-1.21")).unwrap();

        let got = best_guess_mc_version(&v);
        assert_eq!(got, Some("1.21".to_string()));
    }
}
