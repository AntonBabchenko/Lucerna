//! Playing with a friend: one file with the host's mods, and updating the
//! instance made from it when a newer file arrives (spec
//! `2027-01-01-play-with-friend`).
//!
//! The file is an ordinary `.mrpack` with one extra entry ([`format`]), so it is
//! sent any way the two people like: Lucerna runs no server for it. Unlike a
//! catalogue pack it comes from a person, so what it may contain is held to
//! exactly what [`save`](self) writes.
//!
//! Pure rules ([`format`], [`travel`], [`diff`], [`settings`]) are kept apart
//! from what touches the disk ([`state`]).

pub mod apply;
pub mod connect;
pub mod diff;
pub mod format;
pub mod save;
pub mod settings;
pub mod state;
pub mod travel;
pub mod view;

use crate::error::Error;
use crate::mods::installed::ShareReceived;
use crate::mods::modpack::schema::FriendFileInfo;

/// LAN World Plug-n-Play: only the host needs it, so it never goes into the
/// file. e4mc stays in: on both sides it connects them directly.
pub const HOST_ONLY_PROJECTS: [&str; 1] = ["RTWpcTBp"];

/// The same mod from another site, or added by hand: by its file name, which
/// starts with its loader id.
pub(crate) const HOST_ONLY_FILES: [&str; 1] = ["mcwifipnp"];

/// The mods that connect two players keep invite codes, profiles and passwords
/// in their configs. Never written to a file for a friend, never taken from one.
pub(crate) fn is_connection_config(rel: &str) -> bool {
    let rel = rel.to_ascii_lowercase();
    rel.strip_prefix("config/").is_some_and(|name| {
        ["e4all", "e4mc", "mcwifipnp"]
            .iter()
            .any(|m| name.starts_with(m))
    })
}

/// What an instance just made from a friend's file remembers. Without the
/// settings (the user left them out) there is nothing to compare them with.
pub(crate) fn received(
    info: &FriendFileInfo,
    archive: &[u8],
    with_settings: bool,
) -> Result<ShareReceived, Error> {
    let baseline = if with_settings {
        settings::shipped(archive)?
            .into_iter()
            .map(|s| (s.rel, s.hash))
            .collect()
    } else {
        Default::default()
    };
    Ok(ShareReceived {
        share_id: info.share_id.clone(),
        revision: info.revision,
        created_unix_ms: info.created_unix_ms,
        baseline,
        friend_owned: Vec::new(),
    })
}

/// A site for a test, on a port of its own. `MockServer::start` hands ports on
/// from test to test, while the one `network` client keeps its connections: a
/// request down a finished test's connection hangs until the read timeout.
#[cfg(test)]
pub(crate) async fn test_site() -> wiremock::MockServer {
    wiremock::MockServer::builder().start().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configs_of_the_connecting_mods_are_told_apart() {
        for rel in [
            "config/e4all/profiles.json",
            "config/E4MC.toml",
            "config/mcwifipnp.json",
        ] {
            assert!(is_connection_config(rel), "{rel}");
        }
        for rel in ["config/jei/a.toml", "kubejs/e4all.js", "config/sub/e4mc"] {
            assert!(!is_connection_config(rel), "{rel}");
        }
    }
}
