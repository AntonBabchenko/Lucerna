//! Start conditions of the page's renderer (WebKitGTK) on Linux.
//!
//! With NVIDIA's own driver WebKitGTK dies at start on Wayland ("Error 71
//! (Protocol error) dispatching to Wayland display") or shows an empty window
//! on X11 (webkit.org bug 280210, tauri#9394, tauri#10702). Each has a known
//! switch, read once when the renderer starts, so it is set before anything
//! else happens:
//!
//! - Wayland: NVIDIA's explicit sync off. Costs no speed, and only NVIDIA's
//!   driver reads it, so a laptop that draws on its other card is unaffected.
//! - X11: WebKit's DMABUF renderer off. Slower, therefore only when the
//!   primary card, the one WebKit draws on, is NVIDIA's.
//!
//! A user who set any of these variables, to any value, has decided already.
//! The game never sees what is set here (`process::child_env`).

use std::path::Path;
use std::sync::OnceLock;

const NV_EXPLICIT_SYNC_OFF: &str = "__NV_DISABLE_EXPLICIT_SYNC";
const DMABUF_OFF: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";

/// Any of these in the environment means the user is steering it.
const STEERED_BY: &[&str] = &[
    NV_EXPLICIT_SYNC_OFF,
    DMABUF_OFF,
    "WEBKIT_DISABLE_COMPOSITING_MODE",
    "WEBKIT_DMABUF_RENDERER_FORCE_SHM",
];

static SET_BY_US: OnceLock<&'static [&'static str]> = OnceLock::new();

/// The variables this run set for its own window; not for other programs.
pub(crate) fn set_by_us() -> &'static [&'static str] {
    SET_BY_US.get().copied().unwrap_or_default()
}

/// Must be the first thing in `run()`: the environment may only be changed
/// while the process has a single thread.
pub(crate) fn prepare() {
    let steered = STEERED_BY
        .iter()
        .any(|name| std::env::var_os(name).is_some());
    let x11 = crate::window::geometry::x11_from_env(|key| std::env::var(key).ok());
    let names = switches(
        steered,
        nvidia_driver_loaded(Path::new("/sys/module/nvidia")),
        primary_is_nvidia(Path::new("/sys/class/drm")),
        x11,
    );
    for name in names {
        std::env::set_var(name, "1");
        // Not `diag!`: the log file is not open yet.
        eprintln!("[webview] NVIDIA driver: {name}=1 (set the variable yourself to override)");
    }
    // `prepare` runs once per process; a second call would change nothing.
    let _ = SET_BY_US.set(names);
}

fn switches(steered: bool, driver: bool, primary: bool, x11: bool) -> &'static [&'static str] {
    match (steered, driver, x11) {
        (true, _, _) | (_, false, _) => &[],
        (false, true, false) => &[NV_EXPLICIT_SYNC_OFF],
        (false, true, true) if primary => &[DMABUF_OFF],
        (false, true, true) => &[],
    }
}

/// NVIDIA's kernel module, open or closed flavour. `nouveau` has another name
/// and needs none of this.
fn nvidia_driver_loaded(module: &Path) -> bool {
    module.is_dir()
}

/// Whether the card the firmware chose for the screen is NVIDIA's. Anything
/// unreadable counts as "no": the renderer then starts as it always did.
fn primary_is_nvidia(drm: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(drm) else {
        return false;
    };
    // Absent is normal: each card has only some of these files. An unreadable
    // one is the "no" described above.
    let read = |path: &Path| std::fs::read_to_string(path).unwrap_or_default();
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        // "card0", not its connectors ("card0-DP-1").
        let is_card = name
            .to_str()
            .and_then(|n| n.strip_prefix("card"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let device = entry.path().join("device");
        is_card
            && read(&device.join("vendor")).trim() == "0x10de"
            && (read(&device.join("boot_vga")).trim() == "1"
                || read(&device.join("boot_display")).trim() == "1"
                || read(&entry.path().join("boot_display")).trim() == "1")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_session_gets_its_own_switch() {
        assert_eq!(switches(false, true, true, false), &[NV_EXPLICIT_SYNC_OFF]);
        assert_eq!(switches(false, true, true, true), &[DMABUF_OFF]);
    }

    #[test]
    fn a_laptop_drawing_on_its_other_card_keeps_the_fast_renderer() {
        assert!(switches(false, true, false, true).is_empty());
        assert_eq!(switches(false, true, false, false), &[NV_EXPLICIT_SYNC_OFF]);
    }

    #[test]
    fn without_nvidias_driver_or_with_the_users_own_choice_nothing_is_set() {
        for x11 in [true, false] {
            assert!(switches(false, false, true, x11).is_empty(), "nouveau");
            assert!(
                switches(true, true, true, x11).is_empty(),
                "the user decided"
            );
        }
    }

    fn card(drm: &Path, name: &str, vendor: &str, boot_vga: Option<&str>) {
        let device = drm.join(name).join("device");
        std::fs::create_dir_all(&device).unwrap();
        std::fs::write(device.join("vendor"), format!("{vendor}\n")).unwrap();
        if let Some(v) = boot_vga {
            std::fs::write(device.join("boot_vga"), format!("{v}\n")).unwrap();
        }
    }

    #[test]
    fn the_primary_card_decides() {
        let dir = tempfile::tempdir().unwrap();
        let hybrid = dir.path().join("hybrid");
        card(&hybrid, "card0", "0x8086", Some("1"));
        card(&hybrid, "card1", "0x10de", Some("0"));
        assert!(!primary_is_nvidia(&hybrid));

        let desktop = dir.path().join("desktop");
        card(&desktop, "card1", "0x10de", Some("1"));
        assert!(primary_is_nvidia(&desktop));

        // A connector is not a card.
        let connector = dir.path().join("connector");
        card(&connector, "card0-DP-1", "0x10de", Some("1"));
        assert!(!primary_is_nvidia(&connector));
    }

    #[test]
    fn what_cannot_be_read_is_not_nvidia() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!primary_is_nvidia(&dir.path().join("absent")));
        card(dir.path(), "card0", "0x10de", None);
        assert!(!primary_is_nvidia(dir.path()), "no boot mark at all");
    }
}
