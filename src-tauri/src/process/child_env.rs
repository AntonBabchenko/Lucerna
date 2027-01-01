//! What a program that is not ours must not inherit from the launcher.
//!
//! An AppImage points the dynamic linker, GTK, GIO and GStreamer at the
//! libraries it carries. Right for the launcher and WebKit's own processes,
//! wrong for anything else: the system's `gio`, handed our GLib, looks for its
//! helper where the build machine had it and opens nothing, and the game would
//! load our Wayland client library under the system's graphics driver. The
//! variables the launcher sets for its own window (`platform::webview_env`)
//! are not meant for the game either.
//!
//! The rule goes by value, not by a list of names: whatever lies in the mount
//! goes, so a variable a later AppImage tool adds is covered too. A list
//! (`PATH`, `XDG_DATA_DIRS`) keeps its other entries.

use std::ffi::{OsStr, OsString};
use std::path::Path;

/// Set by the AppImage runtime or its start script, with values that need not
/// name the mount. `GTK_THEME` is overwritten by the script, so the user's own
/// value is already lost and "unset" is the nearest to it.
const APPIMAGE_OWN: &[&str] = &["APPIMAGE", "APPDIR", "ARGV0", "OWD", "GTK_THEME"];

/// Make `cmd` start with the environment the user's session has.
pub(super) fn clean(cmd: &mut std::process::Command) {
    let mount = crate::platform::appimage::mount_dir();
    let own = crate::platform::webview_env::set_by_us();
    for (key, value) in changes(std::env::vars_os(), mount.as_deref(), own) {
        match value {
            Some(value) => cmd.env(key, value),
            None => cmd.env_remove(key),
        };
    }
}

/// The variables to change, each with its new value, `None` to remove it.
fn changes(
    vars: impl Iterator<Item = (OsString, OsString)>,
    mount: Option<&Path>,
    own: &[&str],
) -> Vec<(OsString, Option<OsString>)> {
    vars.filter_map(|(key, value)| {
        if own.iter().any(|name| key == *name) {
            return Some((key, None));
        }
        let mount = mount?;
        if APPIMAGE_OWN.iter().any(|name| key == *name) {
            return Some((key, None));
        }
        // The start script puts `$APPDIR/usr/share:/usr/share:` in front of the
        // session's value. Left there, `/usr/share` would win over the folders
        // the session names first, and stand for the whole default when it
        // names none.
        let added = (key == "XDG_DATA_DIRS").then_some(Path::new("/usr/share"));
        let left = without_mount(&value, mount, added)?;
        Some((key, left))
    })
    .collect()
}

/// `None`: no entry lies in the mount, leave the variable alone.
/// `Some(None)`: nothing else was in it, remove it.
/// `added` goes too where it directly follows an entry of the mount.
fn without_mount(value: &OsStr, mount: &Path, added: Option<&Path>) -> Option<Option<OsString>> {
    let (mut found, mut after_mount) = (false, false);
    let mut outside = Vec::new();
    for entry in std::env::split_paths(value) {
        if entry.starts_with(mount) {
            (found, after_mount) = (true, true);
            continue;
        }
        if !(after_mount && added == Some(entry.as_path())) {
            outside.push(entry);
        }
        after_mount = false;
    }
    if !found {
        return None;
    }
    // An empty entry means "the current directory" in PATH and
    // LD_LIBRARY_PATH; here it is only what the script's `$NEW:$OLD` left of an
    // unset variable.
    let left: Vec<_> = outside
        .into_iter()
        .filter(|entry| !entry.as_os_str().is_empty())
        .collect();
    if left.is_empty() {
        return Some(None);
    }
    // Entries that came out of a split hold no separator, so joining them
    // cannot fail; removing the variable is the safe answer all the same.
    Some(std::env::join_paths(left).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOUNT: &str = "/tmp/.mount_LucerAb";

    fn run(
        vars: &[(&str, &str)],
        mount: Option<&str>,
        own: &[&str],
    ) -> Vec<(String, Option<String>)> {
        let text = |s: OsString| s.into_string().unwrap();
        changes(
            vars.iter()
                .map(|(k, v)| (OsString::from(k), OsString::from(v))),
            mount.map(Path::new),
            own,
        )
        .into_iter()
        .map(|(k, v)| (text(k), v.map(text)))
        .collect()
    }

    fn change(key: &str, value: Option<&str>) -> (String, Option<String>) {
        (key.to_string(), value.map(str::to_string))
    }

    #[test]
    fn a_list_keeps_what_the_system_put_there() {
        assert_eq!(
            run(
                &[
                    (
                        "PATH",
                        "/tmp/.mount_LucerAb/usr/bin:/usr/local/bin:/usr/bin"
                    ),
                    (
                        "XDG_DATA_DIRS",
                        "/tmp/.mount_LucerAb/usr/share:/usr/share:/usr/share:/var/lib/flatpak/exports/share"
                    ),
                ],
                Some(MOUNT),
                &[]
            ),
            vec![
                change("PATH", Some("/usr/local/bin:/usr/bin")),
                change(
                    "XDG_DATA_DIRS",
                    Some("/usr/share:/var/lib/flatpak/exports/share")
                ),
            ]
        );
    }

    #[test]
    fn a_variable_with_nothing_else_in_it_is_removed() {
        // The trailing ":" is the script's `$NEW:$OLD` with an unset $OLD.
        assert_eq!(
            run(
                &[
                    (
                        "LD_LIBRARY_PATH",
                        "/tmp/.mount_LucerAb/usr/lib/:/tmp/.mount_LucerAb/lib64/:"
                    ),
                    ("GIO_MODULE_DIR", "/tmp/.mount_LucerAb/usr/lib/gio/modules"),
                ],
                Some(MOUNT),
                &[]
            ),
            vec![
                change("LD_LIBRARY_PATH", None),
                change("GIO_MODULE_DIR", None)
            ]
        );
    }

    #[test]
    fn data_dirs_keep_the_sessions_own_order() {
        assert_eq!(
            run(
                &[(
                    "XDG_DATA_DIRS",
                    "/tmp/.mount_LucerAb/usr/share/:/tmp/.mount_LucerAb/usr/share:/usr/share:\
                     /usr/local/share:/usr/share"
                )],
                Some(MOUNT),
                &[]
            ),
            vec![change("XDG_DATA_DIRS", Some("/usr/local/share:/usr/share"))]
        );
    }

    #[test]
    fn data_dirs_that_were_not_set_are_not_set_again() {
        assert_eq!(
            run(
                &[(
                    "XDG_DATA_DIRS",
                    "/tmp/.mount_LucerAb/usr/share/:/usr/share:"
                )],
                Some(MOUNT),
                &[]
            ),
            vec![change("XDG_DATA_DIRS", None)]
        );
    }

    #[test]
    fn the_appimages_own_variables_go_even_without_the_mount_in_them() {
        assert_eq!(
            run(
                &[
                    ("APPIMAGE", "/home/u/Lucerna.AppImage"),
                    ("GTK_THEME", "Adwaita:dark")
                ],
                Some(MOUNT),
                &[]
            ),
            vec![change("APPIMAGE", None), change("GTK_THEME", None)]
        );
    }

    #[test]
    fn values_that_only_look_like_a_list_are_not_touched() {
        assert!(run(
            &[
                ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"),
                ("DISPLAY", ":0"),
                ("PATH", "/usr/bin:"),
                ("X", "/tmp/.mount_LucerAbc/other"),
            ],
            Some(MOUNT),
            &[]
        )
        .is_empty());
    }

    #[test]
    fn outside_an_appimage_only_our_own_variables_go() {
        assert_eq!(
            run(
                &[
                    ("APPIMAGE", "/home/u/Terminal.AppImage"),
                    ("GTK_THEME", "Adwaita:dark"),
                    ("__NV_DISABLE_EXPLICIT_SYNC", "1"),
                    ("WEBKIT_DISABLE_DMABUF_RENDERER", "1"),
                ],
                None,
                &["__NV_DISABLE_EXPLICIT_SYNC"]
            ),
            vec![change("__NV_DISABLE_EXPLICIT_SYNC", None)],
            "the other one is the user's own"
        );
    }
}
