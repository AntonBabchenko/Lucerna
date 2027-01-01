//! Which folders a user may open to a limited game. Opening the profile, a
//! system folder or the launcher's own data would undo the limit, so those are
//! refused with the reason.

use std::path::{Path, PathBuf};

use super::problem::FolderRefusal;

/// The places that stay closed.
#[derive(Debug, Clone)]
pub struct Places {
    pub profile: PathBuf,
    /// `AppData`, `Roaming`, `Local`, `LocalLow`: closed as such, a folder
    /// inside may be opened.
    pub app_data: Vec<PathBuf>,
    /// Windows, Program Files: closed with everything inside.
    pub system: Vec<PathBuf>,
    /// The data folder and Lucerna's folder in the profile: same.
    pub launcher: Vec<PathBuf>,
}

/// Lower-cased components without the `\\?\` prefix, for comparing.
fn key(path: &Path) -> Vec<String> {
    let text = path.to_string_lossy().replace('/', "\\");
    let text = text
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| text.strip_prefix(r"\\?\").map(str::to_string))
        .unwrap_or(text);
    text.to_lowercase()
        .split('\\')
        .filter(|p| !p.is_empty() && *p != ".")
        .map(str::to_string)
        .collect()
}

pub fn same(a: &Path, b: &Path) -> bool {
    key(a) == key(b)
}

/// Is `path` `base` or something in it?
pub fn within(path: &Path, base: &Path) -> bool {
    key(path).starts_with(&key(base))
}

/// Judge a folder by its real path (links resolved by the caller).
pub fn judge(path: &Path, places: &Places) -> Result<(), FolderRefusal> {
    use FolderRefusal::*;
    if !path.is_absolute() || key(path).iter().any(|c| c == "..") {
        return Err(NotAFolder);
    }
    if path.parent().is_none() || key(path).len() <= 1 {
        return Err(DriveRoot);
    }
    if same(path, &places.profile) {
        return Err(Profile);
    }
    if places.app_data.iter().any(|p| same(path, p)) {
        return Err(AppData);
    }
    if places.system.iter().any(|p| within(path, p)) {
        return Err(System);
    }
    if places.launcher.iter().any(|p| within(path, p)) {
        return Err(LauncherData);
    }
    let closed = std::iter::once(&places.profile)
        .chain(&places.app_data)
        .chain(&places.system)
        .chain(&places.launcher);
    if closed.into_iter().any(|p| within(p, path)) {
        return Err(ContainsProtected);
    }
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn places() -> Places {
        let p = |s: &str| PathBuf::from(s);
        Places {
            profile: p(r"C:\Users\Ann"),
            app_data: vec![
                p(r"C:\Users\Ann\AppData"),
                p(r"C:\Users\Ann\AppData\Roaming"),
                p(r"C:\Users\Ann\AppData\Local"),
                p(r"C:\Users\Ann\AppData\LocalLow"),
            ],
            system: vec![p(r"C:\Windows"), p(r"C:\Program Files")],
            launcher: vec![
                p(r"D:\Games\LucernaData"),
                p(r"C:\Users\Ann\AppData\Roaming\com.lucerna.app"),
            ],
        }
    }

    #[test]
    fn refusals() {
        use FolderRefusal::*;
        for (path, why) in [
            (r"D:\", DriveRoot),
            (r"\\?\D:\", DriveRoot),
            (r"relative\x", NotAFolder),
            (r"D:\a\..\b", NotAFolder),
            (r"c:\users\ANN", Profile),
            (r"\\?\C:\Users\Ann\", Profile),
            (r"C:\Users", ContainsProtected),
            (r"C:\Users\Ann\AppData", AppData),
            (r"C:/Users/Ann/appdata/roaming", AppData),
            (r"C:\Windows\System32", System),
            (r"C:\Program Files\Java", System),
            (r"D:\Games", ContainsProtected),
            (r"D:\Games\LucernaData", LauncherData),
            (
                r"D:\Games\LucernaData\instances\other\.minecraft",
                LauncherData,
            ),
            (
                r"C:\Users\Ann\AppData\Roaming\com.lucerna.app\x",
                LauncherData,
            ),
        ] {
            assert_eq!(judge(Path::new(path), &places()), Err(why), "{path}");
        }
    }

    #[test]
    fn allowed() {
        for path in [
            r"D:\Schematics",
            r"C:\Users\Ann\Documents\Schematics",
            r"C:\Users\Ann\AppData\Roaming\.minecraft\schematics",
            r"D:\Games\LucernaDataOld", // a longer name is not inside
            r"\\nas\share\maps",
        ] {
            assert_eq!(judge(Path::new(path), &places()), Ok(()), "{path}");
        }
    }
}
