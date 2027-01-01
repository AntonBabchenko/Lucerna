//! Limited file access: Minecraft runs with a token that Windows refuses the
//! user's files to, so a malicious mod cannot read browser passwords or other
//! programs' sessions. Windows only, off by default, per instance.
//!
//! - [`plan`]: which folder gets which access; [`folders`]: which folders a
//!   user may add; [`env`]: what the game is told. Pure.
//! - [`apply`]: writes, checks and removes access entries; [`record`]: the
//!   list of what was written.
//! - [`surroundings`]: the folders the game gets instead of the user's.
//! - [`proof`]: tries it before every start. Nothing starts on a maybe.
//! - [`service`]: joins all this with the instances on disk.
//!
//! What it does not do is part of the design and said in the UI: the Minecraft
//! session, the screen, the clipboard, the microphone, the network and files
//! every user may read stay open. See `docs/SECURITY.md`, Part H.

#[cfg(windows)]
pub mod apply;
pub mod env;
pub mod folders;
pub mod plan;
pub mod problem;
#[cfg(windows)]
pub mod proof;
pub mod record;
pub mod service;
pub mod sid;
#[cfg(windows)]
pub mod surroundings;

pub use plan::{AllowedFolder, FileAccess, Layout};
pub use problem::{FolderRefusal, IsolationProblem};

/// A path as people write it, without the `\\?\` prefix.
pub(crate) fn plain(path: &std::path::Path) -> String {
    let text = path.display().to_string();
    match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
    }
}

#[cfg(all(test, windows))]
mod live_tests;
