//! The JVM flags Mojang recommends for a version: `arguments.default-user-jvm`
//! of its JSON, present from 26.1 (compact object headers, pre-touched memory,
//! string deduplication, and ZGC where the system supports it).
//!
//! They stand in front of the player's own memory and arguments, so the
//! player's win: of two equal flags the JVM takes the last. A flag the player
//! sets is left out all the same, because most of what comes from the
//! environment is read before the command line. Two collectors would stop the
//! JVM, so a player who chose one gets none from here.
//! Heap sizes are never taken: memory is Lucerna's setting.
//! ZGC and pre-touched memory take far more of it (4.1 GB instead of 2.4 GB with
//! a 3.3 GB heap), so a computer with less than 16 GB keeps Java's own choice.
//!
//! Read from the VANILLA version JSON. The merged loader profile on disk does
//! not carry the section.

use std::path::Path;

use serde::Deserialize;

#[derive(Debug, Clone, Copy)]
pub struct Host<'a> {
    /// `windows`, `linux` or `macos`, as `versions::install::current_os`.
    pub os: &'a str,
    pub arch: &'a str,
    /// Major, minor, build. `None` when it could not be read.
    pub version: Option<[u32; 3]>,
    /// The memory the system can use. `None` when it could not be read.
    pub ram_mb: Option<u64>,
}

#[derive(Deserialize)]
struct VersionJson {
    #[serde(default)]
    arguments: Option<Arguments>,
}

#[derive(Deserialize)]
struct Arguments {
    #[serde(default, rename = "default-user-jvm")]
    default_user_jvm: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Entry {
    Plain(String),
    Ruled {
        #[serde(default)]
        rules: Vec<Rule>,
        value: Value,
    },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Value {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
struct Rule {
    action: Action,
    #[serde(default)]
    os: Option<OsRule>,
    /// Conditions this build does not know.
    #[serde(flatten)]
    unknown: serde_json::Map<String, serde_json::Value>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Action {
    Allow,
    Disallow,
}

#[derive(Deserialize)]
struct OsRule {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arch: Option<String>,
    #[serde(default, rename = "versionRange")]
    version_range: Option<VersionRange>,
    #[serde(flatten)]
    unknown: serde_json::Map<String, serde_json::Value>,
}

/// `min` is inclusive, `max` exclusive: 26.1+ gives ZGC from 10.0.17134 and G1
/// below it.
#[derive(Deserialize)]
struct VersionRange {
    #[serde(default)]
    min: Option<String>,
    #[serde(default)]
    max: Option<String>,
}

/// The flags for this host. One group is one entry of the section; its flags
/// belong together. An entry whose rules cannot be decided here is left out.
pub fn groups(version_json: &str, host: &Host) -> Result<Vec<Vec<String>>, serde_json::Error> {
    let json: VersionJson = serde_json::from_str(version_json)?;
    let entries = json.arguments.map_or_else(Vec::new, |a| a.default_user_jvm);
    Ok(entries
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Plain(flag) => Some(vec![flag]),
            Entry::Ruled { rules, value } => {
                (allowed(&rules, host) == Some(true)).then(|| match value {
                    Value::One(flag) => vec![flag],
                    Value::Many(flags) => flags,
                })
            }
        })
        .collect())
}

/// Mojang's rules: the last one that matches decides, none matching means no.
/// `None` when one of them cannot be decided.
fn allowed(rules: &[Rule], host: &Host) -> Option<bool> {
    if rules.is_empty() {
        return Some(true);
    }
    let mut state = false;
    for rule in rules {
        if matches(rule, host)? {
            state = rule.action == Action::Allow;
        }
    }
    Some(state)
}

fn matches(rule: &Rule, host: &Host) -> Option<bool> {
    if !rule.unknown.is_empty() {
        return None;
    }
    let Some(os) = &rule.os else {
        return Some(true);
    };
    let host_name = if host.os == "macos" { "osx" } else { host.os };
    if os.name.as_deref().is_some_and(|name| name != host_name)
        || os.arch.as_deref().is_some_and(|arch| arch != host.arch)
    {
        return Some(false);
    }
    if !os.unknown.is_empty() {
        return None;
    }
    let Some(range) = &os.version_range else {
        return Some(true);
    };
    let have = host.version?;
    if let Some(min) = &range.min {
        if have.as_slice() < parse_version(min)?.as_slice() {
            return Some(false);
        }
    }
    if let Some(max) = &range.max {
        if have.as_slice() >= parse_version(max)?.as_slice() {
            return Some(false);
        }
    }
    Some(true)
}

fn parse_version(text: &str) -> Option<Vec<u32>> {
    text.split('.').map(|part| part.parse().ok()).collect()
}

/// What goes in front of the heap and the player's own arguments.
/// `players` holds every argument the player's side brings to the JVM.
pub fn select(groups: Vec<Vec<String>>, players: &[String]) -> Vec<String> {
    let player_chose = players.iter().any(|arg| may_choose_collector(arg));
    groups
        .into_iter()
        .filter(|group| !(player_chose && group.iter().any(|flag| names_collector(flag))))
        .flatten()
        .filter(|flag| !sets_heap_size(flag) && !player_sets(flag, players))
        .collect()
}

/// Whether the player's side sets the same option, to any value. An unlock
/// stays: it must stand in front of the flags that need it.
fn player_sets(flag: &str, players: &[String]) -> bool {
    xx_name(flag).is_some_and(|name| {
        !name.starts_with("Unlock") && players.iter().any(|arg| xx_name(arg) == Some(name))
    })
}

/// The option name of a `-XX:` flag: no sign, no value.
fn xx_name(flag: &str) -> Option<&str> {
    let body = flag.strip_prefix("-XX:")?;
    let body = body.strip_prefix(['+', '-']).unwrap_or(body);
    body.split('=').next()
}

fn names_collector(flag: &str) -> bool {
    matches!(
        xx_name(flag),
        Some(
            "UseZGC"
                | "UseG1GC"
                | "UseSerialGC"
                | "UseParallelGC"
                | "UseParallelOldGC"
                | "UseShenandoahGC"
                | "UseConcMarkSweepGC"
                | "UseParNewGC"
                | "UseEpsilonGC"
        )
    )
}

/// Names a collector, tunes G1 (so means to run it), picks the parallel one by
/// itself (`AggressiveHeap`), or reads more arguments from a file, where one may
/// be.
fn may_choose_collector(arg: &str) -> bool {
    names_collector(arg)
        || arg.starts_with('@')
        || xx_name(arg).is_some_and(|name| {
            name.starts_with("G1")
                || matches!(
                    name,
                    "AggressiveHeap" | "Flags" | "ReadVMOptionsFile" | "VMOptionsFile"
                )
        })
}

fn sets_heap_size(flag: &str) -> bool {
    ["-Xms", "-Xmx", "-Xmn"].iter().any(|p| flag.starts_with(p))
        || matches!(
            xx_name(flag),
            Some(
                "MaxHeapSize"
                    | "InitialHeapSize"
                    | "MinHeapSize"
                    | "SoftMaxHeapSize"
                    | "ErgoHeapSizeLimit"
                    | "MaxRAM"
                    | "MaxRAMPercentage"
                    | "MinRAMPercentage"
                    | "InitialRAMPercentage"
            )
        )
}

/// The defaults are written for the Java the version asks for. An older one
/// stops at a flag it does not know (`UseCompactObjectHeaders` before Java 24),
/// so an unknown major gets none.
pub fn fits_java(running: Option<u32>, required: u32) -> bool {
    running == Some(required)
}

/// Whether the computer was sold with 16 GB or more. The system sees less than
/// that, because integrated graphics keep a part, so the line is drawn at the
/// most a 12 GB computer can have. Unknown memory counts as too little.
fn enough_memory(ram_mb: Option<u64>) -> bool {
    ram_mb.is_some_and(|mb| mb > 12 * 1024)
}

/// What the launch of `mc` puts in front of the heap and the player's own
/// arguments. Any trouble means none, as before there were defaults, and the
/// log says why: a version file this cannot read still starts.
pub async fn for_launch(
    versions: &Path,
    mc: &str,
    host: &Host<'_>,
    java: (Option<u32>, u32),
    players: &[String],
) -> Vec<String> {
    let (running, required) = java;
    if !fits_java(running, required) {
        crate::diag!(
            "launch: no Minecraft JVM defaults: Java {running:?}, {mc} asks for {required}"
        );
        return Vec::new();
    }
    let path = versions.join(mc).join(format!("{mc}.json"));
    let read = match tokio::fs::read_to_string(&path).await {
        Ok(text) => groups(&text, host).map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    match read {
        Ok(groups) => {
            let flags = select(groups, players);
            if flags.is_empty() {
                return flags;
            }
            if !enough_memory(host.ram_mb) {
                crate::diag!(
                    "launch: no Minecraft JVM defaults for {mc}: they are for 16 GB of memory or more, this computer has {}",
                    host.ram_mb
                        .map_or_else(|| "an unknown amount".to_string(), |mb| format!("{mb} MB"))
                );
                return Vec::new();
            }
            crate::diag!(
                "launch: Minecraft JVM defaults for {mc}: {}",
                flags.join(" ")
            );
            flags
        }
        Err(e) => {
            crate::diag!("launch: no Minecraft JVM defaults: {}: {e}", path.display());
            Vec::new()
        }
    }
}

/// The arguments the JVM itself takes from the environment.
pub fn from_environment(get: impl Fn(&str) -> Option<String>) -> Vec<String> {
    ["JDK_JAVA_OPTIONS", "JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS"]
        .into_iter()
        .filter_map(get)
        .flat_map(|value| {
            value
                .split_whitespace()
                .map(|arg| arg.trim_matches(['"', '\'']).to_string())
                .collect::<Vec<_>>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const V26_3: &str = include_str!("testdata/default_user_jvm_26_3.json");
    const V26_4_1: &str = include_str!("testdata/default_user_jvm_26_4_1.json");
    const WIN11: Host = Host {
        os: "windows",
        arch: "x64",
        version: Some([10, 0, 26300]),
        ram_mb: Some(32_000),
    };

    fn flags(json: &str, host: &Host, players: &[&str]) -> Vec<String> {
        let players: Vec<String> = players.iter().map(|s| (*s).to_string()).collect();
        select(groups(json, host).unwrap(), &players)
    }
    fn windows(build: u32) -> Host<'static> {
        Host {
            version: Some([10, 0, build]),
            ..WIN11
        }
    }
    fn has(flags: &[String], flag: &str) -> bool {
        flags.iter().any(|f| f == flag)
    }

    #[test]
    fn windows_11_gets_zgc_and_the_common_flags_without_any_heap_size() {
        for json in [V26_3, V26_4_1] {
            assert_eq!(
                flags(json, &WIN11, &[]),
                [
                    "-XX:+UseCompactObjectHeaders",
                    "-XX:+AlwaysPreTouch",
                    "-XX:+UseStringDeduplication",
                    "-XX:+UseZGC"
                ]
            );
        }
    }

    #[test]
    fn the_windows_build_decides_between_zgc_and_g1_and_never_gives_both() {
        for (build, zgc) in [(17133, false), (17134, true), (17135, true)] {
            let got = flags(V26_4_1, &windows(build), &[]);
            assert_eq!(has(&got, "-XX:+UseZGC"), zgc, "{build}");
            assert_eq!(has(&got, "-XX:+UseG1GC"), !zgc, "{build}");
        }
    }

    #[test]
    fn an_unknown_windows_version_gets_no_collector() {
        let got = flags(
            V26_4_1,
            &Host {
                version: None,
                ..WIN11
            },
            &[],
        );
        assert!(has(&got, "-XX:+UseCompactObjectHeaders"));
        assert!(!got.iter().any(|f| names_collector(f)), "{got:?}");
    }

    #[test]
    fn linux_and_macos_get_zgc_without_a_version() {
        for os in ["linux", "macos"] {
            let host = Host {
                os,
                arch: "x64",
                version: None,
                ram_mb: None,
            };
            assert!(has(&flags(V26_4_1, &host, &[]), "-XX:+UseZGC"), "{os}");
        }
    }

    #[test]
    fn a_player_who_chose_a_collector_gets_none_from_here() {
        for arg in [
            "-XX:+UseG1GC",
            "-XX:-UseZGC",
            "-XX:+UseShenandoahGC",
            "-XX:G1HeapRegionSize=32M",
            "@my-flags.txt",
            "-XX:Flags=my.hotspotrc",
            "-XX:+ReadVMOptionsFile",
            // Chooses the parallel collector by itself.
            "-XX:+AggressiveHeap",
        ] {
            for host in [WIN11, windows(17133)] {
                let got = flags(V26_4_1, &host, &[arg]);
                assert!(!got.iter().any(|f| names_collector(f)), "{arg}: {got:?}");
                assert!(!has(&got, "-XX:+UnlockExperimentalVMOptions"), "{arg}");
                assert!(has(&got, "-XX:+AlwaysPreTouch"), "{arg}");
            }
        }
        for arg in ["-Dfoo=UseG1GC", "-XX:MaxGCPauseMillis=50", "-Xss4M"] {
            assert!(has(&flags(V26_4_1, &WIN11, &[arg]), "-XX:+UseZGC"), "{arg}");
        }
    }

    #[test]
    fn a_condition_this_build_does_not_know_leaves_its_entry_out() {
        let json = |rule: &str| {
            format!(
                r#"{{"arguments":{{"default-user-jvm":["-XX:+A",{{"rules":[{rule}],"value":"-XX:+B"}}]}}}}"#
            )
        };
        for (rule, both) in [
            (r#"{"action":"allow"}"#, true),
            (r#"{"action":"allow","os":{"name":"windows"}}"#, true),
            (r#"{"action":"allow","os":{"name":"linux"}}"#, false),
            (r#"{"action":"allow","memory":{"min":8}}"#, false),
            (
                r#"{"action":"allow","os":{"name":"windows","edition":"s"}}"#,
                false,
            ),
            (
                r#"{"action":"allow","os":{"versionRange":{"min":"ten"}}}"#,
                false,
            ),
            (
                r#"{"action":"allow"},{"action":"disallow","os":{"name":"windows"}}"#,
                false,
            ),
        ] {
            let want: &[&str] = if both {
                &["-XX:+A", "-XX:+B"]
            } else {
                &["-XX:+A"]
            };
            assert_eq!(flags(&json(rule), &WIN11, &[]), want, "{rule}");
        }
    }

    #[test]
    fn a_version_without_the_section_has_no_defaults_and_a_broken_one_is_an_error() {
        for json in [
            r#"{"arguments":{"jvm":[],"game":[]}}"#,
            r#"{"minecraftArguments":"x"}"#,
        ] {
            assert!(groups(json, &WIN11).unwrap().is_empty(), "{json}");
        }
        let broken = r#"{"arguments":{"default-user-jvm":{"value":1}}}"#;
        assert!(groups(broken, &WIN11).is_err());
    }

    #[test]
    fn a_collector_from_the_environment_counts_as_the_players() {
        let env = from_environment(|name| match name {
            "JAVA_TOOL_OPTIONS" => Some("-Dx=1 \"-XX:+UseG1GC\"".to_string()),
            _ => None,
        });
        assert_eq!(env, ["-Dx=1", "-XX:+UseG1GC"]);
        let got = select(groups(V26_4_1, &WIN11).unwrap(), &env);
        assert!(!has(&got, "-XX:+UseZGC"), "{got:?}");
    }

    /// The JVM reads two of the three variables before its command line, where
    /// a default would win over them.
    #[test]
    fn a_flag_the_player_sets_anywhere_is_not_given_again() {
        for (players, gone) in [
            ("-XX:-UseStringDeduplication", "-XX:+UseStringDeduplication"),
            ("-XX:+AlwaysPreTouch", "-XX:+AlwaysPreTouch"),
        ] {
            for name in ["JDK_JAVA_OPTIONS", "JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS"] {
                let env = from_environment(|n| (n == name).then(|| players.to_string()));
                let got = select(groups(V26_4_1, &WIN11).unwrap(), &env);
                assert!(!has(&got, gone), "{name} {players}: {got:?}");
                assert_eq!(got.len(), 3, "{name} {players}: {got:?}");
            }
        }
    }

    /// G1's tuning below needs the unlock in front of it, wherever the player
    /// repeats it.
    #[test]
    fn an_unlock_stays_with_the_flags_that_need_it() {
        let got = flags(
            V26_4_1,
            &windows(17133),
            &["-XX:+UnlockExperimentalVMOptions"],
        );
        let at = |flag: &str| got.iter().position(|f| f == flag).expect(flag);
        assert!(at("-XX:+UnlockExperimentalVMOptions") < at("-XX:G1NewSizePercent=20"));
    }

    #[tokio::test]
    async fn a_launch_reads_the_vanilla_file_and_goes_on_without_it() {
        let dir = tempfile::tempdir().unwrap();
        let launch = |mc: &'static str, java: (Option<u32>, u32)| {
            let versions = dir.path().to_path_buf();
            async move { for_launch(&versions, mc, &WIN11, java, &[]).await }
        };
        for (mc, text) in [("26.4.1", V26_4_1), ("broken", "{")] {
            std::fs::create_dir(dir.path().join(mc)).unwrap();
            std::fs::write(dir.path().join(mc).join(format!("{mc}.json")), text).unwrap();
        }
        assert!(has(&launch("26.4.1", (Some(25), 25)).await, "-XX:+UseZGC"));
        assert!(launch("26.4.1", (Some(21), 25)).await.is_empty());
        for mc in ["broken", "missing"] {
            assert!(launch(mc, (Some(25), 25)).await.is_empty(), "{mc}");
        }
    }

    /// Computers sold with 16 GB and up.
    /// The system sees less than was sold: the graphics take a part.
    #[tokio::test]
    async fn only_a_computer_with_16_gb_or_more_gets_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("26.4.1")).unwrap();
        std::fs::write(dir.path().join("26.4.1/26.4.1.json"), V26_4_1).unwrap();
        for (ram_mb, given) in [
            (Some(65_300), true),
            (Some(16_384), true),
            (Some(15_700), true),
            // 16 GB with 2 GB and with 3 GB kept for the graphics.
            (Some(14_200), true),
            (Some(13_200), true),
            // 12 GB, all of it and as the system usually sees it.
            (Some(12_288), false),
            (Some(11_900), false),
            (Some(8_000), false),
            (None, false),
        ] {
            let host = Host { ram_mb, ..WIN11 };
            let got = for_launch(dir.path(), "26.4.1", &host, (Some(25), 25), &[]).await;
            assert_eq!(!got.is_empty(), given, "{ram_mb:?}: {got:?}");
        }
    }

    #[test]
    fn the_defaults_wait_for_the_java_they_were_written_for() {
        assert!(fits_java(Some(25), 25));
        for other in [Some(8), Some(21), Some(26), None] {
            assert!(!fits_java(other, 25), "{other:?}");
        }
    }
}
