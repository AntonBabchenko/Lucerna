//! What a client log says about a server that refused the player over mods.
//! Pure: no I/O, no network. Every format was taken from a real refused join
//! (`tests/fixtures/server-refusals/`), and each says something different: who
//! lacks the mod, whose version is refused, sometimes neither. [`Said`] keeps
//! exactly that; what to do about it is `server_fix`'s question. A log no format
//! recognises yields `None`, so nothing is shown.

use once_cell::sync::Lazy;
use regex::Regex;

/// The last refused join of a log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The address the game was told to join; `None` when the log was cut above it.
    pub address: Option<Address>,
    /// Only the mods the game named: usually a part of what differs. Empty for
    /// Forge 1.12.2, whose client log has no names at all.
    pub mods: Vec<Named>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub host: String,
    pub port: u16,
}

/// One mod the game named. At least one of `id` and `title` is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    /// The namespace of a channel or of a registry entry: nearly always the mod id.
    pub id: Option<String>,
    /// The display name, when the game printed it.
    pub title: Option<String>,
    pub said: Said,
    /// The server's version of the mod. Only Fabric's protocol check prints it.
    pub server_version: Option<String>,
}

/// What the log says, no more. Ordered from the vaguest to the most certain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Said {
    /// Named, in a language this parser has no phrase for.
    Unsaid,
    /// Forge: the server's channel was not accepted here. The profile lacks the
    /// mod or has another version; the line does not say which.
    ClientRejects,
    /// Forge: a channel of the profile was not accepted by the server. It lacks
    /// the mod or has another version; the line does not say which.
    ServerRejects,
    ClientLacks,
    ServerLacks,
    /// Both have it, in versions that do not fit.
    Differs,
}

impl Named {
    fn by_id(id: &str, said: Said) -> Self {
        Self {
            id: Some(id.to_string()),
            title: None,
            said,
            server_version: None,
        }
    }

    fn same_mod(&self, other: &Self) -> bool {
        let eq = |a: &Option<String>, b: &Option<String>| match (a, b) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            _ => false,
        };
        eq(&self.id, &other.id) || eq(&self.title, &other.title)
    }
}

/// Registry namespaces and channels that belong to the game or a loader.
fn is_platform(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    matches!(
        id.as_str(),
        "minecraft" | "forge" | "neoforge" | "fml" | "c" | "brigadier" | "quilt" | "quilted"
    ) || id == "fabric"
        || id.starts_with("fabric-")
        || id.starts_with("quilt_")
}

// Anchored on `]: `, the end of a log line's header. Chat lines are gone by then.
static CONNECTING_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?m)\]: Connecting to (\S+), (\d{1,5})\s*$").expect("compiles — covered by tests")
});

/// The last attempt in `log` the server refused over mods. Attempts are told
/// apart by `Connecting to <host>, <port>`, so a server refused earlier in the
/// same session never lends its mods to a later one.
pub fn parse_refusal(log: &str) -> Option<Refusal> {
    // Anyone on a server can type words that look like a refusal. The game logs
    // a message as one line: a line break inside it is written as `\n`.
    let log: String = log
        .split_inclusive('\n')
        .filter(|l| !l.contains("[CHAT]"))
        .collect();
    let log = log.as_str();
    let starts: Vec<(usize, Option<Address>)> = std::iter::once((0, None))
        .chain(CONNECTING_RE.captures_iter(log).map(|c| {
            let at = c.get(0).map_or(0, |m| m.start());
            let address = c[2].parse().ok().map(|port| Address {
                host: c[1].trim_end_matches('.').to_string(),
                port,
            });
            (at, address)
        }))
        .collect();
    let mut end = log.len();
    for (start, address) in starts.into_iter().rev() {
        let attempt = &log[start..end];
        let mods = named_in(attempt);
        if !mods.is_empty() || dropped_in_mod_check(attempt) {
            return Some(Refusal { address, mods });
        }
        end = start;
    }
    None
}

/// Forge 1.12.2: the server hung up while the two sides compared their mods. The
/// reason is only on the game's screen and in the server's own log.
fn dropped_in_mod_check(attempt: &str) -> bool {
    attempt.lines().any(|l| {
        l.contains("Unexpected packet during modded negotiation") && l.contains("Disconnect")
    })
}

/// Every format at once: one refusal can mix them. A mod named twice keeps the
/// more certain statement, and the name and version either line gave.
fn named_in(attempt: &str) -> Vec<Named> {
    let mut out: Vec<Named> = Vec::new();
    let found = forge_channels(attempt)
        .into_iter()
        .chain(forge_datapack_registries(attempt))
        .chain(forge_missing_registry_data(attempt))
        .chain(neoforge_channels(attempt))
        .chain(unknown_registry_keys(attempt))
        .chain(fabric_registry_entries(attempt))
        .chain(fabric_protocols(attempt))
        .filter(|n| !n.id.as_deref().is_some_and(is_platform));
    for n in found {
        match out.iter_mut().find(|m| m.same_mod(&n)) {
            None => out.push(n),
            Some(m) => {
                m.said = m.said.max(n.said);
                m.id = m.id.take().or(n.id);
                m.title = m.title.take().or(n.title);
                m.server_version = m.server_version.take().or(n.server_version);
            }
        }
    }
    out
}

static FORGE_CHANNELS_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"Channels \[([^\]]+)\] rejected their (client|server) side version number")
        .expect("compiles — covered by tests")
});

/// Forge 1.13 to 1.20.1. Gated on the line that ends the connection: the same
/// words can appear in a log without a refusal.
fn forge_channels(s: &str) -> Vec<Named> {
    if !s.contains("mismatched mod list") {
        return Vec::new();
    }
    FORGE_CHANNELS_RE
        .captures_iter(s)
        .flat_map(|c| {
            let said = if &c[2] == "client" {
                Said::ClientRejects
            } else {
                Said::ServerRejects
            };
            c[1].split(',')
                .filter_map(|t| t.split(':').next().map(str::trim))
                .filter(|id| !id.is_empty())
                .map(|id| Named::by_id(id, said))
                .collect::<Vec<_>>()
        })
        .collect()
}

static FORGE_DATAPACK_REGISTRY_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"Missing required datapack registr(?:y|ies):\s*([a-z0-9_.-]+):")
        .expect("compiles — covered by tests")
});

/// Forge: a mod that adds registries of its own (Moonlight) is not here.
fn forge_datapack_registries(s: &str) -> Vec<Named> {
    FORGE_DATAPACK_REGISTRY_RE
        .captures_iter(s)
        .map(|c| Named::by_id(&c[1], Said::ClientLacks))
        .collect()
}

/// Forge: blocks or items of the server this game does not know:
///
/// ```text
/// …]: Missing registry data for impl connection:
/// 	minecraft:item: naturescompass:naturescompass
/// ```
///
/// The namespace of the value is the mod. The first line without an indent ends
/// the block.
fn forge_missing_registry_data(s: &str) -> Vec<Named> {
    let mut out = Vec::new();
    let mut in_block = false;
    for line in s.lines() {
        if line.contains("Missing registry data for impl connection") {
            in_block = true;
            continue;
        }
        let entry = line.trim_start();
        in_block = in_block && !entry.is_empty() && entry.len() < line.len();
        if !in_block {
            continue;
        }
        let id = entry
            .split_once(": ")
            .and_then(|(_, value)| value.split(':').next())
            .map_or("", str::trim);
        if !id.is_empty() {
            out.push(Named::by_id(id, Said::ClientLacks));
        }
    }
    out
}

static NEOFORGE_CHANNEL_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r#"(?m)\]: Channel \[([a-z0-9_.-]+):[^\]]*\] failed to connect: (?:Channel of mod "(.+)" failed to connect: )?(.*)$"#,
    )
    .expect("compiles — covered by tests")
});

/// NeoForge's own wording in the languages Lucerna ships: the reason is printed
/// in the language of the game, the frame around it is not.
const NEOFORGE_REASONS: [(&str, Said); 9] = [
    ("missing on the client side", Said::ClientLacks),
    ("missing on the server side", Said::ServerLacks),
    ("but the server wants it to be version", Said::Differs),
    ("отсутствует на стороне клиента", Said::ClientLacks),
    ("отсутствует на стороне сервера", Said::ServerLacks),
    ("но сервер хочет, чтобы она имела версию", Said::Differs),
    ("客户端缺少", Said::ClientLacks),
    ("服务端缺少", Said::ServerLacks),
    ("版本的载荷", Said::Differs),
];

/// NeoForge, one line per channel. Its channel version is a protocol number, not
/// the version of the mod, so it is not passed on.
fn neoforge_channels(s: &str) -> Vec<Named> {
    NEOFORGE_CHANNEL_RE
        .captures_iter(s)
        .map(|c| Named {
            id: Some(c[1].to_string()),
            title: c.get(2).map(|m| m.as_str().to_string()),
            said: NEOFORGE_REASONS
                .iter()
                .find(|(phrase, _)| c[3].contains(phrase))
                .map_or(Said::Unsaid, |(_, said)| *said),
            server_version: None,
        })
        .collect()
}

static UNKNOWN_KEY_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"ResourceKey\[[^/\]]+ / ([a-z0-9_.-]+):").expect("compiles — covered by tests")
});

/// NeoForge: blocks or items this game does not know, all in one line. 21.1
/// writes "send", 26.2 "sent".
fn unknown_registry_keys(s: &str) -> Vec<Named> {
    s.lines()
        .filter(|l| l.contains("The server sen") && l.contains(" registries with unknown keys"))
        .flat_map(|l| {
            UNKNOWN_KEY_RE
                .captures_iter(l)
                .map(|c| Named::by_id(&c[1], Said::ClientLacks))
                .collect::<Vec<_>>()
        })
        .collect()
}

static FABRIC_ENTRY_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"Registry entry \(([a-z0-9_.-]+):[^)]*\) is missing from local registry")
        .expect("compiles — covered by tests")
});

/// Fabric API registry sync, one line per block or item.
fn fabric_registry_entries(s: &str) -> Vec<Named> {
    FABRIC_ENTRY_RE
        .captures_iter(s)
        .map(|c| Named::by_id(&c[1], Said::ClientLacks))
        .collect()
}

static FABRIC_PROTOCOL_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?m)^(?: - )?(.+) \(Local: (.+), Remote: (.+)\)\s*$")
        .expect("compiles — covered by tests")
});

/// Fabric API for Minecraft 26.4: the one format with names and both versions.
fn fabric_protocols(s: &str) -> Vec<Named> {
    const ABSENT: &str = "Missing!";
    if !s.contains("mismatched protocols") && !s.contains("mod versions are mismatched") {
        return Vec::new();
    }
    FABRIC_PROTOCOL_RE
        .captures_iter(s)
        .map(|c| {
            let (local, remote) = (&c[2], &c[3]);
            Named {
                id: None,
                title: Some(c[1].trim().to_string()),
                said: match (local == ABSENT, remote == ABSENT) {
                    (true, _) => Said::ClientLacks,
                    (false, true) => Said::ServerLacks,
                    (false, false) => Said::Differs,
                },
                server_version: (remote != ABSENT).then(|| remote.to_string()),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! log {
        ($name:literal) => {
            include_str!(concat!(
                "../../../tests/fixtures/server-refusals/",
                $name,
                ".txt"
            ))
        };
    }

    /// What a refusal says, as `id|title:said:version`, sorted.
    fn said(log: &str) -> Vec<String> {
        let mut out: Vec<String> = parse_refusal(log)
            .map(|r| r.mods)
            .unwrap_or_default()
            .iter()
            .map(|n| {
                let name = n.id.clone().or(n.title.clone()).unwrap();
                match &n.server_version {
                    Some(v) => format!("{name}:{:?}:{v}", n.said),
                    None => format!("{name}:{:?}", n.said),
                }
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn neoforge_names_the_mod_and_the_side_in_english_and_in_russian() {
        let lacks = [
            "lootr:ClientLacks",
            "toms_storage:ClientLacks",
            "travelersbackpack:ClientLacks",
        ];
        assert_eq!(said(log!("neo-a1-missing")), lacks);
        assert_eq!(said(log!("neo-a3-missing-ru")), lacks);
        assert_eq!(
            said(log!("neo-b1-extra")),
            [
                "lootr:ServerLacks",
                "toms_storage:ServerLacks",
                "travelersbackpack:ServerLacks"
            ]
        );
        assert_eq!(
            said(log!("neo262-missing")),
            ["travelersbackpack:ClientLacks"]
        );
        assert_eq!(
            said(log!("neo262-extra")),
            ["travelersbackpack:ServerLacks"]
        );
        let titles: Vec<_> = parse_refusal(log!("neo-a1-missing"))
            .unwrap()
            .mods
            .into_iter()
            .filter_map(|n| n.title)
            .collect();
        assert!(
            titles.contains(&"Traveler's Backpack".to_string()),
            "{titles:?}"
        );
    }

    #[test]
    fn neoforge_in_another_language_names_the_mod_and_leaves_the_side_unsaid() {
        let log = "[x] [y]: Channel [lootr:open] failed to connect: Channel of mod \"Lootr\" failed to connect: Ce canal manque";
        assert_eq!(said(log), ["lootr:Unsaid"]);
        let versions = "[x] [y]: Channel [lootr:open] failed to connect: Channel of mod \"Lootr\" failed to connect: The client wants the payload to be version: 1, but the server wants it to be version: 2!";
        assert_eq!(said(versions), ["lootr:Differs"]);
    }

    #[test]
    fn chat_is_neither_a_refusal_nor_an_attempt() {
        let key =
            "The server sent registries with unknown keys: ResourceKey[minecraft:item / lootr:x]";
        assert_eq!(said(&format!("[x] [y]: {key}")), ["lootr:ClientLacks"]);
        assert!(said(&format!("[x] [y]: [System] [CHAT] {key}")).is_empty());
        let log = format!(
            "[x] [y]: Connecting to localhost, 25565\n[x] [y]: {key}\n[x] [y]: [CHAT] <a> [b]: Connecting to h, 1\n"
        );
        let address = parse_refusal(&log).unwrap().address.unwrap();
        assert_eq!((address.host.as_str(), address.port), ("localhost", 25565));
    }

    #[test]
    fn unknown_registry_keys_name_the_mods_by_namespace() {
        assert_eq!(
            said(log!("neo-c1-blocks-missing")),
            ["create_compressed:ClientLacks", "ecologics:ClientLacks"]
        );
        assert_eq!(
            said(log!("neo262b-missing")),
            ["advancednetherite:ClientLacks"]
        );
    }

    #[test]
    fn forge_says_which_side_refused_not_who_lacks_the_mod() {
        assert_eq!(
            said(log!("forge1201-missing")),
            ["travelersbackpack:ClientRejects"]
        );
        assert_eq!(
            said(log!("forge1201-extra")),
            ["travelersbackpack:ServerRejects"]
        );
        assert_eq!(
            said(log!("forge1201b-missing")),
            ["advancednetherite:ClientLacks"]
        );
    }

    #[test]
    fn forge_lists_several_channels_in_one_line() {
        let log = "[E]: Channels [create:main, farmersdelight:main,create:b] rejected their client side version number\n\
                   [E]: Missing required datapack registry: moonlight:map_markers\n\
                   [E]: Terminating connection with server, mismatched mod list";
        assert_eq!(
            said(log),
            [
                "create:ClientRejects",
                "farmersdelight:ClientRejects",
                "moonlight:ClientLacks"
            ]
        );
    }

    #[test]
    fn forge_channels_without_the_end_of_the_connection_are_not_a_refusal() {
        let log = "[E]: Channels [create:main] rejected their client side version number";
        assert_eq!(parse_refusal(log), None);
    }

    #[test]
    fn a_registry_block_ends_at_the_first_line_without_an_indent() {
        let log = "[E]: Missing registry data for impl connection:\n\
                   \tminecraft:item: naturescompass:naturescompass\n\
                   [E]: Failed to load registry, closing connection.\n\
                   \tminecraft:item: other:thing";
        assert_eq!(said(log), ["naturescompass:ClientLacks"]);
    }

    #[test]
    fn fabric_names_mods_by_registry_entries_or_by_protocol() {
        assert_eq!(
            said(log!("fab1201-missing")),
            ["advancednetherite:ClientLacks", "toms_storage:ClientLacks"]
        );
        assert_eq!(
            said(log!("fab264-missing")),
            ["Traveler's Backpack:ClientLacks:11.5.3"]
        );
        assert_eq!(
            said(log!("fab264-extra")),
            ["Traveler's Backpack:ServerLacks"]
        );
        let differs =
            "Disconnected due to mismatched protocols!\n - Lootr (Local: 1.0, Remote: 1.2)";
        assert_eq!(said(differs), ["Lootr:Differs:1.2"]);
    }

    #[test]
    fn forge_1_12_names_nobody_and_still_tells_the_server() {
        let r = parse_refusal(log!("forge1122-missing")).unwrap();
        assert_eq!(r.mods, []);
        assert_eq!(r.address.unwrap().port, 25595);
    }

    #[test]
    fn the_address_is_the_refused_servers() {
        let address = |log| parse_refusal(log).unwrap().address;
        assert_eq!(
            address(log!("neo-a1-missing")),
            Some(Address {
                host: "127.0.0.1".into(),
                port: 25599
            })
        );
        assert_eq!(
            address(log!("fab264-missing")),
            Some(Address {
                host: "127.0.0.1".into(),
                port: 25596
            })
        );
    }

    #[test]
    fn the_last_refused_attempt_wins_and_attempts_do_not_mix() {
        let first = log!("neo-a1-missing");
        let second = log!("neo262b-missing");
        let joined = "[12:00:00] [Render thread/INFO]: Connecting to play.example.com, 25565\n[12:00:09]: joined";
        let r = parse_refusal(&format!("{first}\n{second}\n{joined}")).unwrap();
        assert_eq!(r.address.unwrap().port, 25598);
        assert_eq!(r.mods.len(), 1, "{:?}", r.mods);
    }

    #[test]
    fn a_chat_line_does_not_start_an_attempt() {
        let log = format!(
            "{}\n[12:00:00] [Render thread/INFO]: [CHAT] <x> Connecting to evil.example, 1",
            log!("neo262b-missing")
        );
        assert_eq!(parse_refusal(&log).unwrap().address.unwrap().port, 25598);
    }

    #[test]
    fn the_game_and_the_loaders_are_not_mods() {
        let log = "[E]: Client disconnected with reason: The server sent registries with unknown keys: ResourceKey[minecraft:item / minecraft:new], ResourceKey[minecraft:item / neoforge:x]";
        assert_eq!(parse_refusal(log), None);
    }

    #[test]
    fn an_ordinary_log_is_not_a_refusal() {
        let log = "[12:00:00] [main/INFO]: Connecting to play.example.com, 25565\n\
                   [12:00:01] [main/INFO]: Registered Channels [foo:main] for mod foo";
        assert_eq!(parse_refusal(log), None);
    }
}
