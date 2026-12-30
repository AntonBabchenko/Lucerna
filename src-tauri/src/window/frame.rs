//! The launcher's own window buttons instead of the system title bar (Windows).
//!
//! The page draws minimise, maximise and close, so a page that never comes up
//! would leave a window nobody can close by its corner. Every page load
//! therefore has to report that its buttons are on screen; one that does not
//! within `READY_BUDGET` gets the system frame back, and a late report takes it
//! off again.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// Whether the launcher draws its window buttons itself. Other systems keep
/// their own title bar.
pub const OWN_FRAME: bool = cfg!(windows);

/// Tells the page, before any of its own code runs, to draw the buttons
/// (`src/lib/window/own-frame.ts`).
pub const INIT_SCRIPT: &str = "window.__LUCERNA_OWN_FRAME__ = true;";

/// How long a page load may take to show its buttons.
const READY_BUDGET: Duration = Duration::from_secs(10);

#[derive(Debug, Default)]
struct Frame {
    /// Counts page loads, so the timer of an earlier one changes nothing.
    load: u64,
    /// This load's buttons are on screen.
    ready: bool,
    /// Buttons did not come in time, and none have come since.
    late: bool,
    /// The system frame is on, in place of buttons that did not come.
    system: bool,
    /// A switch is under way. It takes as long as the main thread is busy, so
    /// whoever makes it looks again afterwards, and nobody else starts one.
    switching: bool,
}

impl Frame {
    /// A page starts loading: its buttons are awaited. Returns its number.
    fn page_started(&mut self) -> u64 {
        self.load += 1;
        self.ready = false;
        self.load
    }

    /// The time of load `load` is up.
    fn time_is_up(&mut self, load: u64) {
        if load == self.load && !self.ready {
            self.late = true;
        }
    }

    /// The buttons are on screen.
    fn page_ready(&mut self) {
        self.ready = true;
        self.late = false;
    }

    /// The switch to make now, if one is due and nobody is making it.
    fn begin(&mut self) -> Option<bool> {
        let due = !self.switching && self.late != self.system;
        self.switching |= due;
        due.then_some(self.late)
    }

    /// The switch to `on` was made, or failed: then the frame is as it was.
    fn end(&mut self, on: bool, made: bool) {
        self.switching = false;
        if made {
            self.system = on;
        }
    }
}

/// Managed state. The lock is one read or write, never held across a window
/// call (those block on the main thread).
#[derive(Default)]
pub struct FrameState(Mutex<Frame>);

impl FrameState {
    fn lock(&self) -> MutexGuard<'_, Frame> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A page is to load: give it `READY_BUDGET`. Called before the window is built,
/// since a webview that never starts loading says nothing, and again whenever a
/// load starts (the first one, a reload).
pub fn await_buttons(app: &AppHandle) {
    if !OWN_FRAME {
        return;
    }
    let app = app.clone();
    let load = app.state::<FrameState>().lock().page_started();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(READY_BUDGET).await;
        app.state::<FrameState>().lock().time_is_up(load);
        settle(&app);
    });
}

/// The page's window buttons are on screen.
pub fn on_page_ready(app: &AppHandle) {
    app.state::<FrameState>().lock().page_ready();
    settle(app);
}

/// Bring the system frame in line with the page's buttons. A failed switch ends
/// it: the next page event tries again.
fn settle(app: &AppHandle) {
    // No window: it is closing, or was never built, and has no frame to change.
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let state = app.state::<FrameState>();
    loop {
        let Some(on) = state.lock().begin() else {
            return;
        };
        let word = if on { "on" } else { "off" };
        crate::diag!(
            "[window] turning the system title bar {word}: the page's window buttons are {}",
            if on { "missing" } else { "back" }
        );
        let made = window.set_decorations(on);
        state.lock().end(on, made.is_ok());
        if let Err(e) = made {
            crate::diag!("[window] could not turn the system title bar {word} ({e})");
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page that did not report in time, with the system frame on.
    fn rescued() -> Frame {
        let mut frame = Frame::default();
        let load = frame.page_started();
        frame.time_is_up(load);
        assert_eq!(frame.begin(), Some(true));
        frame.end(true, true);
        frame
    }

    #[test]
    fn a_page_that_reports_in_time_keeps_its_own_buttons() {
        let mut frame = Frame::default();
        let load = frame.page_started();
        frame.page_ready();
        assert_eq!(frame.begin(), None);
        frame.time_is_up(load);
        assert_eq!(frame.begin(), None);
    }

    #[test]
    fn a_silent_page_gets_the_system_frame_once() {
        assert_eq!(rescued().begin(), None);
    }

    #[test]
    fn a_late_report_takes_the_system_frame_off() {
        let mut frame = rescued();
        frame.page_ready();
        assert_eq!(frame.begin(), Some(false));
        frame.end(false, true);
        assert_eq!(frame.begin(), None);
    }

    #[test]
    fn a_report_during_the_switch_is_not_lost() {
        let mut frame = Frame::default();
        let load = frame.page_started();
        frame.time_is_up(load);
        assert_eq!(frame.begin(), Some(true));
        // The page reports while the system frame is still being turned on.
        frame.page_ready();
        assert_eq!(frame.begin(), None);
        frame.end(true, true);
        assert_eq!(frame.begin(), Some(false));
    }

    #[test]
    fn a_reload_has_to_report_again() {
        let mut frame = Frame::default();
        frame.page_started();
        frame.page_ready();
        let reload = frame.page_started();
        assert_eq!(frame.begin(), None);
        frame.time_is_up(reload);
        assert_eq!(frame.begin(), Some(true));
    }

    #[test]
    fn the_timer_of_an_earlier_load_changes_nothing() {
        let mut frame = Frame::default();
        let first = frame.page_started();
        frame.page_started();
        frame.time_is_up(first);
        assert_eq!(frame.begin(), None);
    }

    #[test]
    fn a_reload_keeps_the_system_frame_until_its_buttons_come() {
        let mut frame = rescued();
        frame.page_started();
        assert_eq!(frame.begin(), None);
        frame.page_ready();
        assert_eq!(frame.begin(), Some(false));
    }

    #[test]
    fn a_failed_switch_is_tried_again() {
        let mut frame = Frame::default();
        let load = frame.page_started();
        frame.time_is_up(load);
        assert_eq!(frame.begin(), Some(true));
        frame.end(true, false);
        assert_eq!(frame.begin(), Some(true));
    }
}
