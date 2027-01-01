//! Showing a folder or an address in the user's own programs.
//!
//! The opener plugin does it everywhere but inside an AppImage. There the
//! program it starts inherits the variables that point at the AppImage's
//! libraries: on Fedora the system's `gio`, given our GLib, finds no helper,
//! opens nothing, and the plugin reports success. The Microsoft sign-in page is
//! opened this way, so sign-in was impossible. Inside an AppImage the target
//! therefore goes to `process::open_with_desktop`.
//!
//! [`OpenerExt`] has the plugin's own names, so a call site only chooses which
//! `OpenerExt` it imports; `tests/structural_no_raw_spawn.rs` lists the call
//! sites and refuses the plugin's trait anywhere but here. Calls from the page
//! arrive through the plugin, which [`plugin`] wraps.
//!
//! `reveal_item_in_dir` is not special: on Linux it asks the file manager over
//! D-Bus and starts nothing.

use std::path::Path;
use tauri::{AppHandle, Runtime};
use tauri_plugin_opener::Error;

pub trait OpenerExt<R: Runtime> {
    fn opener(&self) -> Opener<'_, R>;
}

impl<R: Runtime> OpenerExt<R> for AppHandle<R> {
    fn opener(&self) -> Opener<'_, R> {
        Opener { app: self }
    }
}

pub struct Opener<'a, R: Runtime> {
    app: &'a AppHandle<R>,
}

impl<R: Runtime> Opener<'_, R> {
    fn system(&self) -> &tauri_plugin_opener::Opener<R> {
        tauri_plugin_opener::OpenerExt::opener(self.app)
    }

    /// `with` exists only to match the plugin; `None` is the default program.
    pub fn open_path(&self, path: impl Into<String>, with: Option<&str>) -> Result<(), Error> {
        let path = path.into();
        #[cfg(target_os = "linux")]
        if with.is_none() && super::appimage::mount_dir().is_some() {
            return Ok(crate::process::open_with_desktop(path.as_ref())?);
        }
        self.system().open_path(path, with)
    }

    /// See [`Self::open_path`].
    pub fn open_url(&self, url: impl Into<String>, with: Option<&str>) -> Result<(), Error> {
        let url = url.into();
        #[cfg(target_os = "linux")]
        if with.is_none() && super::appimage::mount_dir().is_some() {
            return Ok(crate::process::open_with_desktop(url.as_ref())?);
        }
        self.system().open_url(url, with)
    }

    pub fn reveal_item_in_dir(&self, path: impl AsRef<Path>) -> Result<(), Error> {
        self.system().reveal_item_in_dir(path)
    }
}

/// The opener plugin, answering the page's `openUrl` itself inside an AppImage.
pub fn plugin<R: Runtime>() -> impl tauri::plugin::Plugin<R> + 'static {
    let system = tauri_plugin_opener::init::<R>();
    #[cfg(target_os = "linux")]
    return from_page::InAppImage(Box::new(system));
    #[cfg(not(target_os = "linux"))]
    system
}

#[cfg(target_os = "linux")]
mod from_page {
    use tauri::ipc::{Invoke, InvokeBody};
    use tauri::plugin::Plugin;
    use tauri::{AppHandle, RunEvent, Runtime, Webview, Window};

    /// Every method is passed on, so the page sees the plugin it expects. A
    /// method the trait gains later must be added here.
    pub(super) struct InAppImage<R: Runtime>(pub(super) Box<dyn Plugin<R>>);

    impl<R: Runtime> Plugin<R> for InAppImage<R> {
        fn name(&self) -> &'static str {
            self.0.name()
        }

        fn initialize(
            &mut self,
            app: &AppHandle<R>,
            config: serde_json::Value,
        ) -> Result<(), Box<dyn std::error::Error>> {
            self.0.initialize(app, config)
        }

        // The plugin gives its script through `initialization_script_2`, whose type
        // Tauri does not export. The trait turns this one into the same thing: a
        // script for the main frame.
        fn initialization_script(&self) -> Option<String> {
            self.0.initialization_script_2().map(|s| s.script)
        }

        fn window_created(&mut self, window: Window<R>) {
            self.0.window_created(window);
        }

        fn webview_created(&mut self, webview: Webview<R>) {
            self.0.webview_created(webview);
        }

        fn on_navigation(&mut self, webview: &Webview<R>, url: &tauri::Url) -> bool {
            self.0.on_navigation(webview, url)
        }

        fn on_page_load(
            &mut self,
            webview: &Webview<R>,
            payload: &tauri::webview::PageLoadPayload<'_>,
        ) {
            self.0.on_page_load(webview, payload);
        }

        fn on_event(&mut self, app: &AppHandle<R>, event: &RunEvent) {
            self.0.on_event(app, event);
        }

        fn extend_api(&mut self, invoke: Invoke<R>) -> bool {
            let url = https_url(invoke.message.command(), invoke.message.payload());
            let Some(url) = url.filter(|_| crate::platform::appimage::mount_dir().is_some()) else {
                return self.0.extend_api(invoke);
            };
            // Off this thread: the answer may take a few seconds.
            std::thread::spawn(
                move || match crate::process::open_with_desktop(url.as_ref()) {
                    Ok(()) => invoke.resolver.resolve(()),
                    Err(e) => invoke.resolver.reject(e.to_string()),
                },
            );
            true
        }
    }

    /// The address of an `open_url` call we may answer: `https://` with the
    /// default program. Everything else stays with the plugin and its own
    /// permission rules.
    fn https_url(command: &str, body: &InvokeBody) -> Option<String> {
        let InvokeBody::Json(args) = body else {
            return None;
        };
        let default_program = args.get("with").is_none_or(serde_json::Value::is_null);
        let url = args.get("url")?.as_str()?;
        (command == "open_url" && default_program && url.starts_with("https://"))
            .then(|| url.to_string())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use serde_json::json;

        #[test]
        fn only_a_plain_https_address_is_answered_here() {
            let ask = |command: &str, args| https_url(command, &InvokeBody::Json(args));
            assert_eq!(
                ask("open_url", json!({"url": "https://example.com/a?b=c"})).as_deref(),
                Some("https://example.com/a?b=c")
            );
            assert!(ask("open_url", json!({"url": "https://e.com", "with": null})).is_some());
            assert!(ask(
                "open_url",
                json!({"url": "https://e.com", "with": "firefox"})
            )
            .is_none());
            for url in [
                "http://e.com",
                "file:///etc/passwd",
                "mailto:a@b.c",
                "--help",
                "",
            ] {
                assert!(ask("open_url", json!({ "url": url })).is_none(), "{url}");
            }
            assert!(ask("open_path", json!({"url": "https://e.com"})).is_none());
            assert!(ask("open_url", json!({})).is_none());
        }
    }
}
