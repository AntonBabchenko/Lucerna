//! Where a runtime lives under `jres/`, and whether what is there can be used.
//!
//! `jres/<component>/` is the live folder. Its path never changes: the
//! graphics-card preference and the firewall rules are keyed by the
//! executable. Two siblings exist around a replacement, both dot-prefixed:
//! `.new-<component>-<12 hex of the manifest sha1>` holds the next build while
//! it is downloaded, and survives a cancel so that the next attempt continues;
//! `.old-<component>` is the previous build during a swap.

use crate::error::{Error, Result};
use crate::jre::install::Marker;
use std::io::ErrorKind::NotFound;
use std::path::{Path, PathBuf};

const STAGING_ID_LEN: usize = 12;

/// The Java home inside a component folder. Mojang's macOS runtimes are
/// bundles; everywhere else the folder is the home.
pub fn java_home_in(component_root: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        component_root.join("jre.bundle/Contents/Home")
    } else {
        component_root.to_path_buf()
    }
}

/// The executable a game is started with: `javaw.exe` on Windows (no console
/// window), `java` elsewhere.
pub fn java_exe_in(component_root: &Path) -> PathBuf {
    java_home_in(component_root)
        .join("bin")
        .join(if cfg!(windows) { "javaw.exe" } else { "java" })
}

/// Every executable a process may be running from this folder.
pub fn runnable_exes_in(component_root: &Path) -> Vec<PathBuf> {
    let bin = java_home_in(component_root).join("bin");
    if cfg!(windows) {
        vec![bin.join("javaw.exe"), bin.join("java.exe")]
    } else {
        vec![bin.join("java")]
    }
}

pub fn marker_in(component_root: &Path) -> PathBuf {
    component_root.join(".installed")
}

pub fn staging_dir(jres: &Path, component: &str, manifest_sha1: &str) -> PathBuf {
    let id: String = manifest_sha1.chars().take(STAGING_ID_LEN).collect();
    jres.join(format!(".new-{component}-{id}"))
}

/// Whether `name` is a staging folder of exactly this component:
/// `java-runtime-gamma` must not claim `java-runtime-gamma-snapshot`'s.
pub fn is_staging_of(name: &str, component: &str) -> bool {
    name.strip_prefix(".new-")
        .and_then(|rest| rest.strip_prefix(component))
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|id| id.len() == STAGING_ID_LEN && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn old_dir(jres: &Path, component: &str) -> PathBuf {
    jres.join(format!(".old-{component}"))
}

/// The build in `component_root`, when it is complete: the marker, written
/// last, parses, and the executable is there. `None` = not installed, or
/// broken. An error means it could not be told, which is neither.
pub fn installed_in(component_root: &Path) -> Result<Option<Marker>> {
    let marker = marker_in(component_root);
    let text = match std::fs::read_to_string(&marker) {
        Ok(text) => text,
        Err(e) if e.kind() == NotFound => return Ok(None),
        Err(e) => return Err(Error::io(marker.display().to_string(), e)),
    };
    let exe = java_exe_in(component_root);
    match exe.try_exists() {
        Ok(true) => Ok(Marker::parse(&text)),
        Ok(false) => Ok(None),
        Err(e) => Err(Error::io(exe.display().to_string(), e)),
    }
}

/// Whether `component` is installed, or is once an interrupted replacement is
/// put right (`replace::recover`).
pub fn known_in(jres: &Path, component: &str) -> Result<bool> {
    Ok(installed_in(&jres.join(component))?.is_some()
        || installed_in(&old_dir(jres, component))?.is_some())
}

#[cfg(test)]
pub(crate) mod fixture {
    use super::*;

    /// A complete runtime folder whose executable holds `version`.
    pub fn runtime(root: &Path, version: &str) {
        let exe = java_exe_in(root);
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, version).unwrap();
        std::fs::write(marker_in(root), format!("{version}\nsha-of-{version}")).unwrap();
    }

    /// The version a live folder holds, by its executable's content.
    pub fn version_of(root: &Path) -> Option<String> {
        std::fs::read_to_string(java_exe_in(root)).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_staging_folder_belongs_to_exactly_one_component() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let dir = staging_dir(Path::new("/j"), "java-runtime-gamma-snapshot", sha);
        let name = dir.file_name().unwrap().to_str().unwrap();
        assert!(is_staging_of(name, "java-runtime-gamma-snapshot"));
        assert!(!is_staging_of(name, "java-runtime-gamma"));
        assert!(!is_staging_of(
            ".new-java-runtime-gamma-",
            "java-runtime-gamma"
        ));
        assert!(!is_staging_of("java-runtime-gamma", "java-runtime-gamma"));
    }

    #[test]
    fn a_runtime_is_installed_only_with_its_marker_and_its_executable() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("c");
        assert!(installed_in(&root).unwrap().is_none());
        fixture::runtime(&root, "21.0.7");
        assert_eq!(installed_in(&root).unwrap().unwrap().version, "21.0.7");
        std::fs::remove_file(java_exe_in(&root)).unwrap();
        assert!(installed_in(&root).unwrap().is_none(), "no executable");
        fixture::runtime(&root, "21.0.7");
        std::fs::write(marker_in(&root), "torn").unwrap();
        assert!(installed_in(&root).unwrap().is_none(), "no whole marker");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_mac_runtime_is_a_bundle() {
        assert_eq!(
            java_exe_in(Path::new("/j/c")),
            Path::new("/j/c/jre.bundle/Contents/Home/bin/java")
        );
    }
}
