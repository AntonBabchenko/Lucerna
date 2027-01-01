//! Which graphics API an instance asks Minecraft for: one line of the game's
//! own `options.txt`. Minecraft 26.2 added it (Video Settings → Graphics API),
//! and from 26.4 the value "default" tries Vulkan first. A crash repair may turn
//! it to OpenGL; nothing else here writes, and no line is ever added: a version
//! without the setting has no Vulkan to switch away from.

use std::path::Path;

use crate::error::{Error, Result};
use crate::logs::diagnose::patterns::{BACKEND_FORCED, ON_VULKAN, OPENGL_FAILED};
use crate::logs::files::{LogFileMeta, LogSource};
use crate::options_file::ParsedOptions;

const KEY: &str = "preferredGraphicsBackend";
/// As the game writes it, quotes included.
const OPENGL: &str = "\"opengl\"";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preference {
    /// No such line, or no `options.txt` yet: nothing to switch.
    NoSetting,
    OpenGl,
    /// Default or Vulkan, or a value this build does not know.
    Other,
}

pub fn of_text(text: &str) -> Preference {
    match ParsedOptions::parse(text).get(KEY) {
        None => Preference::NoSetting,
        Some(v) if v.trim().trim_matches('"') == "opengl" => Preference::OpenGl,
        Some(_) => Preference::Other,
    }
}

/// An absent file is `NoSetting`; one that cannot be read is an error, never an
/// answer.
pub fn read(mc_dir: &Path) -> Result<Preference> {
    let path = mc_dir.join("options.txt");
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(of_text(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Preference::NoSetting),
        Err(e) => Err(Error::io(path.display().to_string(), e)),
    }
}

/// How the crashed session chose its graphics, from the first lines it logged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Startup {
    /// On Vulkan, by choice: OpenGL was not tried and failed, nor overruled.
    OnVulkan,
    /// OpenGL could not start, or a launch argument makes the game ignore its
    /// own setting.
    SettingCannotHelp,
    /// Those lines were not found. They say nothing either way.
    Unknown,
}

fn startup_of(text: &str) -> Startup {
    if text.contains(OPENGL_FAILED) || text.contains(BACKEND_FORCED) {
        Startup::SettingCannotHelp
    } else if text.contains(ON_VULKAN) {
        Startup::OnVulkan
    } else {
        Startup::Unknown
    }
}

/// Mod loading may log a lot before the game opens its window.
const STARTUP_BYTES: u64 = 1024 * 1024;

/// How the session behind the log at `path` started. A crash report does not
/// say, so the launch log that was open when it was written is asked too. An
/// archived log only speaks for itself: it carries the time of the next session.
pub fn startup(files: &[LogFileMeta], path: &Path) -> Startup {
    let read = |p: &Path| match crate::logs::read::read_start(p, STARTUP_BYTES) {
        Ok(text) => startup_of(&text),
        Err(e) => {
            crate::diag!("diagnosis: cannot read how the session started: {e}");
            Startup::Unknown
        }
    };
    let own = read(path);
    if own != Startup::Unknown || path.extension().is_some_and(|e| e == "gz") {
        return own;
    }
    let Some(written) = files.iter().find(|f| Path::new(&f.path) == path) else {
        return Startup::Unknown;
    };
    files
        .iter()
        .filter(|f| f.source == LogSource::GameConsole)
        .filter_map(|f| Some((launched_ms(&f.name)?, f)))
        .filter(|(at, _)| *at <= written.modified_unix_ms)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(Startup::Unknown, |(_, f)| read(Path::new(&f.path)))
}

/// `launch-<unix-seconds>-<n>.log`: when that launch began.
fn launched_ms(name: &str) -> Option<f64> {
    let secs: u32 = name
        .strip_prefix("launch-")?
        .split('-')
        .next()?
        .parse()
        .ok()?;
    Some(f64::from(secs) * 1000.0)
}

/// What a crash under Vulkan may offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// The button: OpenGL is a change, and the game will listen.
    Switch,
    /// The explanation alone.
    AdviceOnly,
    /// The instance has asked for OpenGL since that session.
    Settled,
}

/// `preference` is `None` when `options.txt` could not be read. Without proof
/// that the switch can help there is no button, and without proof that it
/// already did the explanation stays.
pub fn offer(preference: Option<Preference>, startup: Startup) -> Offer {
    match (preference, startup) {
        (Some(Preference::Other), Startup::OnVulkan) => Offer::Switch,
        (Some(Preference::OpenGl), Startup::OnVulkan) => Offer::Settled,
        _ => Offer::AdviceOnly,
    }
}

/// `text` with the game set to OpenGL, or `None` when there is nothing to change.
fn with_opengl(text: &str) -> Option<String> {
    if of_text(text) != Preference::Other {
        return None;
    }
    let mut doc = ParsedOptions::parse(text);
    doc.set_existing(KEY, OPENGL.to_string());
    Some(doc.render())
}

/// Set the instance to OpenGL through the guarded writer, which refuses while it
/// runs or is being written. The caller must not hold the instance's claim.
/// [`confirm_opengl`] tells whether it took.
pub fn switch_to_opengl(mc_dir: &Path, instance_id: &str) -> Result<()> {
    crate::l10n::options_txt::update_atomically(mc_dir, instance_id, with_opengl)?;
    Ok(())
}

/// Already OpenGL counts as done; anything else is an error, because the user
/// was offered a change that did not happen.
pub fn confirm_opengl(mc_dir: &Path) -> Result<()> {
    match read(mc_dir)? {
        Preference::OpenGl => Ok(()),
        Preference::NoSetting | Preference::Other => Err(Error::io(
            mc_dir.join("options.txt").display().to_string(),
            "the graphics setting is no longer in this file",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V26_4: &str =
        "version:5141\npreferredGraphicsBackend:\"default\"\nfov:0.0\nlastServer:a:1\n";

    fn dir_with(text: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("options.txt"), text).unwrap();
        dir
    }
    fn options(dir: &tempfile::TempDir) -> String {
        std::fs::read_to_string(dir.path().join("options.txt")).unwrap()
    }

    const VULKAN: &str = "[Render thread/INFO]: Using graphics backend Vulkan, using drivers: 1.4.341 NVIDIA 610.88\n";
    const FAILED: &str = "[Render thread/ERROR]: Failed to create backend OpenGL\n";
    /// IrisShaders/Iris#3357
    const FORCED: &str = "[Render thread/WARN]: Graphics backend forced to vulkan by launch argument, in-game preferred graphics backend setting is ignored\n";

    #[test]
    fn the_button_and_the_silence_both_need_proof() {
        use {Offer::*, Startup::*};
        for (preference, startup, want) in [
            (Some(Preference::Other), OnVulkan, Switch),
            (Some(Preference::Other), SettingCannotHelp, AdviceOnly),
            (Some(Preference::Other), Unknown, AdviceOnly),
            (Some(Preference::OpenGl), OnVulkan, Settled),
            // Asked for OpenGL, got Vulkan, crashed again: still a problem.
            (Some(Preference::OpenGl), SettingCannotHelp, AdviceOnly),
            (Some(Preference::OpenGl), Unknown, AdviceOnly),
            (Some(Preference::NoSetting), OnVulkan, AdviceOnly),
            (None, OnVulkan, AdviceOnly),
        ] {
            assert_eq!(
                offer(preference, startup),
                want,
                "{preference:?} {startup:?}"
            );
        }
    }

    /// A log in `dir`, last written at `secs`.
    fn log(dir: &Path, name: &str, source: LogSource, secs: u32, text: &str) -> LogFileMeta {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        LogFileMeta {
            path: path.to_string_lossy().into_owned(),
            name: name.into(),
            source,
            size_bytes: text.len() as f64,
            modified_unix_ms: f64::from(secs) * 1000.0,
        }
    }

    #[test]
    fn a_long_log_is_asked_how_it_began() {
        let dir = tempfile::tempdir().unwrap();
        let filler = "x".repeat(99) + "\n";
        for (head, want) in [
            (VULKAN.to_string(), Startup::OnVulkan),
            (format!("{FAILED}{VULKAN}"), Startup::SettingCannotHelp),
            (format!("{FORCED}{VULKAN}"), Startup::SettingCannotHelp),
        ] {
            let text = format!("{head}{}", filler.repeat(20_000));
            let f = log(dir.path(), "latest.log", LogSource::Game, 100, &text);
            assert_eq!(startup(std::slice::from_ref(&f), Path::new(&f.path)), want);
        }
    }

    #[test]
    fn a_crash_report_asks_the_launch_it_belongs_to() {
        let dir = tempfile::tempdir().unwrap();
        let launch = |secs: u32, text: &str| {
            let name = format!("launch-{secs}-0.log");
            log(dir.path(), &name, LogSource::GameConsole, secs + 50, text)
        };
        let crash = log(
            dir.path(),
            "crash-1.txt",
            LogSource::Crash,
            230,
            "GpuDeviceLossException",
        );
        let failed = format!("{FAILED}{VULKAN}");
        let files = [
            launch(300, VULKAN),
            crash,
            launch(200, &failed),
            launch(100, VULKAN),
        ];
        let path = Path::new(&files[1].path);
        assert_eq!(startup(&files, path), Startup::SettingCannotHelp);
        assert_eq!(startup(&files[..2], path), Startup::Unknown);
    }

    /// An archive is stamped when the next session starts, so no launch log can
    /// be matched to it by time.
    #[test]
    fn an_archived_log_only_speaks_for_itself() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let mut files = vec![log(
            dir.path(),
            "launch-100-0.log",
            LogSource::GameConsole,
            150,
            VULKAN,
        )];
        for (i, text) in [VULKAN, "GpuDeviceLossException"].into_iter().enumerate() {
            let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            gz.write_all(text.as_bytes()).unwrap();
            let f = log(
                dir.path(),
                &format!("2027-01-01-{i}.log.gz"),
                LogSource::Game,
                200,
                "",
            );
            std::fs::write(&f.path, gz.finish().unwrap()).unwrap();
            files.push(f);
        }
        assert_eq!(
            startup(&files, Path::new(&files[1].path)),
            Startup::OnVulkan
        );
        assert_eq!(startup(&files, Path::new(&files[2].path)), Startup::Unknown);
    }

    #[test]
    fn reads_what_the_game_wrote() {
        assert_eq!(of_text(V26_4), Preference::Other);
        for (value, want) in [
            ("\"vulkan\"", Preference::Other),
            ("\"opengl\"", Preference::OpenGl),
            ("opengl", Preference::OpenGl),
        ] {
            let text = V26_4.replace("\"default\"", value);
            assert_eq!(of_text(&text), want, "{value}");
        }
        assert_eq!(of_text("version:4440\nfov:0.0\n"), Preference::NoSetting);
    }

    #[test]
    fn switching_changes_that_line_and_no_other() {
        for text in [V26_4.to_string(), V26_4.replace('\n', "\r\n")] {
            let dir = dir_with(&text);
            switch_to_opengl(dir.path(), "gfx-switch").unwrap();
            confirm_opengl(dir.path()).unwrap();
            assert_eq!(options(&dir), text.replace("\"default\"", "\"opengl\""));
        }
    }

    /// The game reads the last line of a repeated key.
    #[test]
    fn a_repeated_key_ends_up_as_opengl() {
        let dir = dir_with(&format!("{V26_4}preferredGraphicsBackend:\"vulkan\"\n"));
        switch_to_opengl(dir.path(), "gfx-repeat").unwrap();
        assert_eq!(read(dir.path()).unwrap(), Preference::OpenGl);
    }

    #[test]
    fn a_version_without_the_setting_is_refused_and_left_alone() {
        let old = "version:4440\nfov:0.0\n";
        let dir = dir_with(old);
        switch_to_opengl(dir.path(), "gfx-old").unwrap();
        assert!(confirm_opengl(dir.path()).is_err());
        assert_eq!(options(&dir), old);
    }

    #[test]
    fn already_opengl_is_done_without_a_change() {
        let text = V26_4.replace("\"default\"", "\"opengl\"");
        let dir = dir_with(&text);
        switch_to_opengl(dir.path(), "gfx-same").unwrap();
        confirm_opengl(dir.path()).unwrap();
        assert_eq!(options(&dir), text);
    }

    #[test]
    fn a_missing_file_has_no_setting_and_an_unreadable_one_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()).unwrap(), Preference::NoSetting);
        std::fs::create_dir(dir.path().join("options.txt")).unwrap();
        assert!(read(dir.path()).is_err());
    }
}
