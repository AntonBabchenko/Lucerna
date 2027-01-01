//! Is this the crash that is being searched for, or another one?
//!
//! Leaving mods out breaks games in new ways (a class that is no longer there,
//! a mixin without its target, a loader that refuses the set), and those share
//! their exception class and every loader frame with most real crashes. So a
//! signature holds what names the cause: the root exception, the first frame of
//! a MOD, the message. Doubt resolves to "different": a launch that is not
//! counted costs one launch, one counted wrongly names an innocent mod.
//! Spec 2027-01-01 §6.

use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};

/// The longest headline kept for the "already checked" list.
const HEADLINE_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrashKind {
    /// An exception.
    Java,
    /// The loader would not start this set of mods, and says which and why.
    Refusal,
    /// The Java process itself died (`hs_err_pid*.log`).
    Native,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub kind: CrashKind,
    /// The root exception's class.
    pub class: String,
    /// The first frame that belongs to a mod, or the native library.
    pub frame: Option<String>,
    pub message: String,
    /// Refusals: one line per mod the loader objects to.
    pub lines: Vec<String>,
}

/// What a crash says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Crash {
    /// `None`: nothing to compare with.
    pub signature: Option<Signature>,
    /// One line for the user.
    pub headline: Option<String>,
    /// Loader ids of mods the crash names outright.
    pub named: Vec<String>,
}

/// Reads a crash from what it left: the crash report, the JVM's own error file,
/// else the part of the game log that follows a fatal marker. An exception that
/// is only logged is never used: a healthy offline launch logs one.
pub fn read(report: Option<&str>, native: Option<&str>, log: &str) -> Crash {
    if let Some(text) = report {
        return from_report(text);
    }
    if let Some(text) = native {
        return from_native(text);
    }
    let Some(at) = FATAL_MARKERS.iter().filter_map(|m| log.find(m)).min() else {
        return Crash::default();
    };
    // From the start of the marker's line.
    let from = &log[log[..at].rfind('\n').map_or(0, |i| i + 1)..];
    if log[at..].starts_with(REPORT_HEAD) {
        from_report(from)
    } else if log[at..].starts_with(NATIVE_HEAD) {
        from_native(from)
    } else {
        from_trace(from, Vec::new())
    }
}

/// Same cause? `false` whenever the two cannot be compared.
pub fn same(a: &Signature, b: &Signature) -> bool {
    if a.kind != b.kind || a.class != b.class {
        return false;
    }
    if RUNS_OUT.contains(&a.class.as_str()) {
        return true;
    }
    if a.kind == CrashKind::Refusal {
        return a.lines.iter().any(|l| b.lines.contains(l));
    }
    let same_message = !a.message.is_empty() && a.message == b.message;
    match (&a.frame, &b.frame) {
        // One place can miss different things: the message says which.
        (Some(x), Some(y)) => x == y && (same_message || !LINKAGE.contains(&a.class.as_str())),
        (None, None) => same_message,
        _ => false,
    }
}

const REPORT_HEAD: &str = "---- Minecraft Crash Report ----";
const NATIVE_HEAD: &str = "A fatal error has been detected by the Java Runtime Environment";

/// What the game and the loaders print only when they stop.
const FATAL_MARKERS: &[&str] = &[
    REPORT_HEAD,
    NATIVE_HEAD,
    "Exception in thread \"main\"",
    "Exception in thread \"Render thread\"",
    "Exception in thread \"Client thread\"",
    // Fabric and Quilt.
    "Incompatible mods found!",
    "Incompatible mod set",
    "Minecraft has crashed!",
    // Forge.
    "Missing or unsupported mandatory dependencies",
];

/// Where these are thrown says nothing: they are about a total.
const RUNS_OUT: &[&str] = &["java.lang.OutOfMemoryError", "java.lang.StackOverflowError"];

/// Something is not there; the message names what.
const LINKAGE: &[&str] = &[
    "java.lang.ClassNotFoundException",
    "java.lang.NoClassDefFoundError",
    "java.lang.NoSuchMethodError",
    "java.lang.NoSuchMethodException",
    "java.lang.NoSuchFieldError",
    "java.lang.NoSuchFieldException",
    "java.lang.AbstractMethodError",
    "java.lang.IncompatibleClassChangeError",
];

/// Frames of Java, the loaders, Mixin, the game and the libraries it ships.
const NOT_A_MOD: &[&str] = &[
    "java.",
    "javax.",
    "jdk.",
    "sun.",
    "com.sun.",
    "net.minecraft.",
    "com.mojang.",
    "net.fabricmc.loader.",
    "org.quiltmc.loader.",
    "net.minecraftforge.",
    "net.neoforged.",
    "cpw.mods.",
    "org.spongepowered.asm.",
    "com.llamalad7.mixinextras.",
    "org.lwjgl.",
    "org.joml.",
    "org.objectweb.asm.",
    "org.slf4j.",
    "kotlin.",
    "kotlinx.",
    "scala.",
    "io.netty.",
    "it.unimi.",
    "com.google.",
    "org.apache.",
];

/// Module names in frames that are not mods.
const NOT_A_MOD_ID: &[&str] = &["minecraft", "forge", "neoforge", "mcp", "fml"];

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a constant pattern compiles")
}

static HEADER: Lazy<Regex> = Lazy::new(|| {
    regex(r#"^(?:Exception in thread "[^"]*" |Caused by: )?((?:[\w$]+\.)+[\w$]+)(?:: ?(.*))?$"#)
});
/// The part Mixin generates in a handler's name: `handler$zza000$<mod>$<method>`.
/// It depends on which other mixins are applied.
static GENERATED: Lazy<Regex> = Lazy::new(|| regex(r"\$[a-z]{3}\d{3}\$"));
static HANDLER_MOD: Lazy<Regex> = Lazy::new(|| regex(r"\$[a-z]{3}\d{3}\$([a-z][a-z0-9_\-]*)\$"));
static LAMBDA: Lazy<Regex> = Lazy::new(|| regex(r"\$\$Lambda[^.]*"));
static MODULE: Lazy<Regex> = Lazy::new(|| regex(r"^TRANSFORMER/([^@/]+)@"));
static MIXIN_MOD: Lazy<Regex> = Lazy::new(|| regex(r"from mod ([a-z0-9_\-]+)"));
static ENTRYPOINT_MOD: Lazy<Regex> = Lazy::new(|| regex(r"provided by '([^']+)'"));
static MOD_SECTION: Lazy<Regex> =
    Lazy::new(|| regex(r"(?m)^-- (?:MOD|Mod loading issue for:?) (\S+) --\s*$"));
static REFUSED: Lazy<Regex> = Lazy::new(|| regex(r"^\s+- (.+)$"));
static FORGE_MISSING: Lazy<Regex> = Lazy::new(|| regex(r"^\s*(Mod ID: '.+)$"));
static REQUESTED_BY: Lazy<Regex> = Lazy::new(|| regex(r"Requested by: '([^']+)'"));
static COLOUR: Lazy<Regex> = Lazy::new(|| regex("[\u{a7}\u{fffd}]."));
static WINDOWS_PATH: Lazy<Regex> =
    Lazy::new(|| regex(r#"[A-Za-z]:[\\/](?:[^\\/:*?"<>|\n]+[\\/])*"#));
static UNIX_PATH: Lazy<Regex> = Lazy::new(|| regex(r#"(^|[\s'"(=])/(?:[^/\s'"]+/)+"#));
static NUMBER: Lazy<Regex> = Lazy::new(|| regex(r"0x[0-9a-fA-F]+|@[0-9a-f]{5,}\b|\b\d+\b"));
static OFFSET: Lazy<Regex> = Lazy::new(|| regex(r"\+0x[0-9a-fA-F]+"));

#[derive(Debug, Default)]
struct Exception {
    class: String,
    message: Vec<String>,
    /// As printed, without `at` and the source file.
    frames: Vec<String>,
}

fn from_report(text: &str) -> Crash {
    let (head, details) = match text.find("A detailed walkthrough of the error") {
        Some(i) => text.split_at(i),
        None => (text, ""),
    };
    // Forge and NeoForge wrap what went wrong in one exception of their own and
    // list the mods below it.
    let mut lines = Vec::new();
    let sections: Vec<_> = MOD_SECTION.captures_iter(details).collect();
    for (i, c) in sections.iter().enumerate() {
        let from = c.get(0).map_or(0, |m| m.end());
        let to = sections
            .get(i + 1)
            .and_then(|n| n.get(0))
            .map_or(details.len(), |m| m.start());
        lines.push((c[1].to_string(), failure_of(&details[from..to])));
    }
    let description = head
        .lines()
        .find_map(|l| l.strip_prefix("Description: "))
        .map(str::to_string);
    let trace_from = head
        .find("Description:")
        .and_then(|i| head[i..].find('\n').map(|n| i + n + 1))
        .unwrap_or(0);
    let mut crash = from_trace(&head[trace_from..], lines);
    crash.headline = crash.headline.or(description);
    crash
}

/// What a mod's section says went wrong, as one line.
fn failure_of(section: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut taking = false;
    for line in section.lines() {
        let text = line.trim();
        if let Some(said) = text
            .strip_prefix("Failure message:")
            .or_else(|| text.strip_prefix("Exception message:"))
        {
            taking = true;
            if !said.contains("MISSING EXCEPTION MESSAGE") {
                out.push(said.trim().to_string());
            }
        } else if taking && line.starts_with("\t\t") && !text.starts_with("at ") {
            out.push(text.to_string());
        } else {
            taking = false;
        }
    }
    out.join(" ")
}

fn from_trace(text: &str, sections: Vec<(String, String)>) -> Crash {
    let trace = parse_trace(text);
    let mut named: Vec<String> = Vec::new();
    let mut name = |id: &str| {
        let id = id.to_ascii_lowercase();
        if !named.contains(&id) && !NOT_A_MOD_ID.contains(&id.as_str()) {
            named.push(id);
        }
    };
    for (id, _) in &sections {
        name(id);
    }
    for e in &trace {
        for f in &e.frames {
            if let Some(c) = MODULE.captures(f) {
                name(&c[1]);
            }
            if let Some(c) = HANDLER_MOD.captures(f) {
                name(&c[1]);
            }
        }
        for m in &e.message {
            for re in [&MIXIN_MOD, &ENTRYPOINT_MOD] {
                re.captures_iter(m).for_each(|c| name(&c[1]));
            }
            crate::logs::diagnose::repair::extract_conflict_mods(m)
                .iter()
                .for_each(|id| name(id));
        }
    }

    let mut lines: Vec<String> = sections
        .into_iter()
        .map(|(id, failure)| format!("{id}: {failure}"))
        .collect();
    if lines.is_empty() {
        lines = refused_lines(text, trace.first());
    }
    for c in lines.iter().filter_map(|l| REQUESTED_BY.captures(l)) {
        name(&c[1]);
    }
    let headline = lines.first().map(|l| cut(l));
    let lines: Vec<String> = lines.iter().map(|l| normal_message(l)).collect();
    let Some(root) = trace.last() else {
        if lines.is_empty() {
            return Crash::default();
        }
        return Crash {
            headline,
            signature: Some(Signature {
                kind: CrashKind::Refusal,
                class: String::new(),
                frame: None,
                message: String::new(),
                lines,
            }),
            named,
        };
    };
    if !lines.is_empty() {
        return Crash {
            headline,
            signature: Some(Signature {
                kind: CrashKind::Refusal,
                class: root.class.clone(),
                frame: None,
                message: String::new(),
                lines,
            }),
            named,
        };
    }
    let first_line = root
        .message
        .first()
        .map(String::as_str)
        .unwrap_or("")
        .trim();
    let simple = root.class.rsplit('.').next().unwrap_or(&root.class);
    let headline = if first_line.is_empty() {
        simple.to_string()
    } else {
        format!("{simple}: {first_line}")
    };
    Crash {
        headline: Some(cut(&headline)),
        signature: Some(Signature {
            kind: CrashKind::Java,
            class: root.class.clone(),
            // The cause's own frames may all be Java's: "... 12 more" stands for
            // the ones it shares with the exception around it.
            frame: trace
                .iter()
                .rev()
                .find_map(|e| e.frames.iter().find_map(|f| mod_frame(f))),
            message: normal_message(&root.message.join(" ")),
            lines: Vec::new(),
        }),
        named,
    }
}

/// The mods a loader refuses, one line each. Fabric lists its own suggestions
/// ("Install …") first; they are about the solution, not the cause.
fn refused_lines(text: &str, first: Option<&Exception>) -> Vec<String> {
    let listed: Vec<&str> = first
        .map(|e| e.message.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let details = listed
        .iter()
        .position(|l| l.starts_with("More details:") || l.starts_with("Unmet dependency listing:"))
        .map_or(0, |i| i + 1);
    let fabric: Vec<String> = listed[details..]
        .iter()
        .filter_map(|l| REFUSED.captures(l))
        .map(|c| c[1].trim().to_string())
        .collect();
    if !fabric.is_empty() {
        return fabric;
    }
    text.lines()
        .filter_map(|l| FORGE_MISSING.captures(l))
        .map(|c| c[1].trim().to_string())
        .collect()
}

/// The first exception in `text` and its causes, outermost first.
fn parse_trace(text: &str) -> Vec<Exception> {
    let mut out: Vec<Exception> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end();
        let starts = out.is_empty() || line.starts_with("Caused by: ");
        if starts {
            if let Some(c) = HEADER.captures(line) {
                out.push(Exception {
                    class: c[1].to_string(),
                    message: c
                        .get(2)
                        .map(|m| m.as_str().to_string())
                        .into_iter()
                        .collect(),
                    frames: Vec::new(),
                });
            }
            continue;
        }
        let Some(current) = out.last_mut() else {
            continue;
        };
        if let Some(at) = line.strip_prefix("\tat ") {
            let at = at.split('(').next().unwrap_or(at);
            current.frames.push(at.to_string());
        } else if current.frames.is_empty() {
            if line.is_empty() {
                break;
            }
            current.message.push(line.to_string());
        } else if !line.starts_with('\t') {
            // Deeper lines are suppressed exceptions and "... n more".
            break;
        }
    }
    out
}

/// `frame` as `class.method` without what differs between two runs, when it
/// belongs to a mod.
fn mod_frame(frame: &str) -> Option<String> {
    let frame = LAMBDA.replace(frame, "$$$$Lambda");
    // `knot//x.Y.z`, `TRANSFORMER/foo@1.0/x.Y.z`, `java.base/x.Y.z`.
    let plain = frame.rsplit('/').next().unwrap_or(&frame);
    // A mixin runs inside the class it was applied to, which is the game's.
    let handler = GENERATED.is_match(plain);
    if !handler && is_not_a_mod(plain) {
        return None;
    }
    Some(GENERATED.replace_all(plain, "$$").into_owned())
}

fn is_not_a_mod(frame: &str) -> bool {
    NOT_A_MOD.iter().any(|p| frame.starts_with(p))
        // The game before 1.14 has obfuscated classes without a package.
        || frame.matches('.').count() < 2
}

fn from_native(text: &str) -> Crash {
    let frame = text
        .lines()
        .skip_while(|l| !l.contains("Problematic frame:"))
        .nth(1)
        .map(|l| {
            let bare = OFFSET.replace_all(l.trim_start_matches('#').trim(), "");
            bare.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .filter(|f| !f.is_empty());
    let Some(frame) = frame else {
        return Crash::default();
    };
    Crash {
        headline: Some(cut(&frame)),
        signature: Some(Signature {
            kind: CrashKind::Native,
            class: String::new(),
            frame: Some(frame),
            message: String::new(),
            lines: Vec::new(),
        }),
        named: Vec::new(),
    }
}

/// A message without numbers, addresses, colour codes and the folder it is in.
/// File names stay: they can be the cause.
fn normal_message(message: &str) -> String {
    let m = COLOUR.replace_all(message, "");
    let m = WINDOWS_PATH.replace_all(&m, "<path>/");
    let m = UNIX_PATH.replace_all(&m, "$1<path>/");
    let m = NUMBER.replace_all(&m, "#");
    m.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cut(line: &str) -> String {
    let line = COLOUR.replace_all(line, "");
    match line.char_indices().nth(HEADLINE_CHARS) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line.into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(body: &str) -> Signature {
        read(Some(&format!("---- Minecraft Crash Report ----\n// Hey\n\nTime: now\nDescription: Initializing game\n\n{body}\n\nA detailed walkthrough of the error, its code path and all known details is as follows:\n")), None, "")
            .signature
            .expect("a signature")
    }

    const VANILLA: &str = "\tat net.minecraft.client.main.Main.main(Main.java:5)\n";

    #[test]
    fn the_root_cause_and_its_first_mod_frame_are_taken() {
        let s = report(
            "java.lang.RuntimeException: Could not execute entrypoint stage 'main' due to errors, provided by 'foo'!\n\
             \tat net.fabricmc.loader.impl.FabricLoaderImpl.lambda$invokeEntrypoints$2(FabricLoaderImpl.java:403)\n\
             \tat knot//net.minecraft.class_310.<init>(class_310.java:1)\n\
             Caused by: java.lang.NullPointerException: Cannot invoke \"String.length()\" because \"x\" is null\n\
             \tat java.base/java.util.Objects.requireNonNull(Objects.java:1)\n\
             \tat knot//com.example.foo.Foo.onInitialize(Foo.java:17)\n\
             \tat net.fabricmc.loader.impl.FabricLoaderImpl.invokeEntrypoints(FabricLoaderImpl.java:399)\n\
             \t... 3 more\n",
        );
        assert_eq!(s.kind, CrashKind::Java);
        assert_eq!(s.class, "java.lang.NullPointerException");
        assert_eq!(s.frame.as_deref(), Some("com.example.foo.Foo.onInitialize"));
    }

    #[test]
    fn a_frame_hidden_in_the_outer_exception_is_still_found() {
        let s = report(
            "java.lang.RuntimeException: wrapped\n\
             \tat TRANSFORMER/foo@1.0/com.example.foo.Foo.run(Foo.java:17)\n\
             Caused by: java.io.EOFException\n\
             \tat java.base/java.io.DataInputStream.readByte(DataInputStream.java:1)\n\
             \t... 3 more\n",
        );
        assert_eq!(s.class, "java.io.EOFException");
        assert_eq!(s.frame.as_deref(), Some("com.example.foo.Foo.run"));
    }

    #[test]
    fn a_library_many_mods_use_is_not_the_mod() {
        let null_in = |who: &str| {
            report(&format!(
                "java.lang.NullPointerException: Parameter specified as non-null is null: method {who}\n\
                 \tat knot//kotlin.jvm.internal.Intrinsics.checkNotNullParameter(Intrinsics.java:130)\n\
                 \tat knot//{who}(Main.kt:5)\n{VANILLA}"
            ))
        };
        let a = null_in("com.example.one.One.start");
        assert_eq!(a.frame.as_deref(), Some("com.example.one.One.start"));
        assert!(!same(&a, &null_in("com.example.two.Two.start")));
    }

    fn mixin_frame(generated: &str) -> Signature {
        report(&format!(
            "java.lang.IllegalStateException: no\n\
             \tat TRANSFORMER/minecraft@1.21.1/net.minecraft.client.Minecraft.handler${generated}$foo$onInit(Minecraft.java:5{generated})\n{VANILLA}"
        ))
    }

    #[test]
    fn a_mixin_handler_is_a_mod_frame_and_its_generated_part_is_dropped() {
        let a = mixin_frame("zza000");
        assert_eq!(
            a.frame.as_deref(),
            Some("net.minecraft.client.Minecraft.handler$foo$onInit")
        );
        // The generated part depends on which other mods are on.
        assert!(same(&a, &mixin_frame("bcd001")));
    }

    #[test]
    fn the_same_crash_with_fewer_mods_is_the_same() {
        let full = report(
            "java.lang.IllegalStateException: Registry is frozen (id 412)\n\
             \tat TRANSFORMER/foo@1.2.0/com.example.foo.Foo.init(Foo.java:17)\n\
             \tat TRANSFORMER/bar@3.0/com.example.bar.Hook.call(Hook.java:9)\n",
        );
        let fewer = report(
            "java.lang.IllegalStateException: Registry is frozen (id 97)\n\
             \tat TRANSFORMER/foo@1.2.0/com.example.foo.Foo.init(Foo.java:17)\n",
        );
        assert!(same(&full, &fewer));
    }

    fn missing(class: &str) -> Signature {
        report(&format!(
            "java.lang.NoClassDefFoundError: {class}\n\tat java.base/java.lang.Class.forName0(Native Method)\n{VANILLA}"
        ))
    }

    #[test]
    fn two_missing_classes_are_two_crashes() {
        assert!(same(&missing("com/a/Api"), &missing("com/a/Api")));
        assert!(!same(&missing("com/a/Api"), &missing("com/b/Api")));
        // Intermediary names differ by a number only.
        assert!(!same(
            &missing("net/minecraft/class_310"),
            &missing("net/minecraft/class_311")
        ));
    }

    #[test]
    fn two_missing_classes_met_by_one_mod_are_two_crashes() {
        let at = |class: &str| {
            report(&format!(
                "java.lang.NoClassDefFoundError: {class}\n\tat com.example.foo.Foo.compat(Foo.java:3)\n"
            ))
        };
        assert!(!same(&at("com/a/Api"), &at("com/b/Api")));
    }

    #[test]
    fn two_mixin_failures_are_two_crashes() {
        let mixin = |config: &str| {
            report(&format!(
                "java.lang.RuntimeException: Mixin transformation of net.minecraft.class_310 failed\n\
                 \tat net.fabricmc.loader.impl.launch.knot.KnotClassDelegate.getPostMixinClassByteArray(KnotClassDelegate.java:427)\n\
                 Caused by: org.spongepowered.asm.mixin.injection.throwables.InvalidInjectionException: Critical injection failure: @Inject annotation on onInit could not find any targets matching 'init' in net.minecraft.class_310. Using refmap {config}.refmap.json [PARSE Injectors -> Prepare -> {config}.mixins.json:MixinGame from mod {config}]\n\
                 \tat org.spongepowered.asm.mixin.injection.selectors.TargetSelectors.find(TargetSelectors.java:1)\n"
            ))
        };
        assert!(same(&mixin("foo"), &mixin("foo")));
        assert!(!same(&mixin("foo"), &mixin("bar")));
    }

    const FABRIC_REFUSAL: &str = "[12:00:00] [main/ERROR]: Incompatible mods found!\n\
        net.fabricmc.loader.impl.FormattedException: Some of your mods are incompatible with the game or each other!\n\
        A potential solution has been determined, this may resolve your problem:\n\
        \t - Install fabric-api, any version.\n\
        More details:\n\
        \t - Mod 'Foo' (foo) 1.0 requires any version of fabric-api, which is missing!\n\
        \tat net.fabricmc.loader.impl.FormattedException.ofLocalized(FormattedException.java:63)\n";

    #[test]
    fn a_fabric_refusal_is_read_from_the_log_and_compared_by_its_lines() {
        let a = read(None, None, FABRIC_REFUSAL);
        let s = a.signature.expect("a signature");
        assert_eq!(s.kind, CrashKind::Refusal);
        assert_eq!(
            s.lines,
            ["Mod 'Foo' (foo) #.# requires any version of fabric-api, which is missing!"]
        );
        assert_eq!(a.named, ["foo"]);
        assert_eq!(
            a.headline.as_deref(),
            Some("Mod 'Foo' (foo) 1.0 requires any version of fabric-api, which is missing!")
        );

        let more = FABRIC_REFUSAL.replace(
            "More details:\n",
            "More details:\n\t - Mod 'Bar' (bar) 2.0 requires version 3 or later of foo, which is missing!\n",
        );
        assert!(same(&s, &read(None, None, &more).signature.unwrap()));
        let other = FABRIC_REFUSAL.replace("'Foo' (foo)", "'Baz' (baz)");
        assert!(!same(&s, &read(None, None, &other).signature.unwrap()));
    }

    fn forge_refusal(id: &str, needs: &str) -> Crash {
        read(
            Some(&format!(
                "---- Minecraft Crash Report ----\n\
                 Time: 2026-09-30 00:05:17\n\
                 Description: Mod loading error has occurred\n\n\
                 java.lang.Exception: Mod Loading has failed\n\
                 \tat TRANSFORMER/forge@50.2.0/net.minecraftforge.logging.CrashReportExtender.dumpModLoadingCrashReport(CrashReportExtender.java:48) ~[forge-1.20.6-50.2.0-universal.jar:?]\n\n\n\
                 A detailed walkthrough of the error, its code path and all known details is as follows:\n\
                 ---------------------------------------------------------------------------------------\n\n\
                 -- Head --\n\
                 Thread: Render thread\n\
                 -- MOD {id} --\n\
                 Details:\n\
                 \tMod File: /C:/Games/mods/{id}.jar\n\
                 \tFailure message: Mod {id} requires {needs} 20.6.0 or above\n\
                 \t\tCurrently, {needs} is not installed\n\
                 \tMod Version: 0.25.8\n\
                 \tException message: MISSING EXCEPTION MESSAGE\n\
                 Stacktrace:\n"
            )),
            None,
            "",
        )
    }

    #[test]
    fn a_forge_loading_error_is_compared_by_the_mods_it_lists() {
        let a = forge_refusal("parties", "configport");
        let s = a.signature.clone().unwrap();
        assert_eq!(s.kind, CrashKind::Refusal);
        assert_eq!(a.named, ["parties"]);
        assert!(s.lines[0].contains("requires configport"), "{:?}", s.lines);
        // The user reads the version; the comparison ignores it.
        assert!(a.headline.as_deref().unwrap().contains("20.6.0"));
        assert!(!s.lines[0].contains("20.6.0"));
        assert!(same(
            &s,
            &forge_refusal("parties", "configport").signature.unwrap()
        ));
        assert!(!same(
            &s,
            &forge_refusal("claims", "configport").signature.unwrap()
        ));
    }

    #[test]
    fn a_forge_refusal_is_read_from_the_log_when_there_is_no_report() {
        let log = "[12:00:00] [main/ERROR]: Missing or unsupported mandatory dependencies:\n\
            \tMod ID: 'sodium', Requested by: 'sodium_extra', Expected range: '[0.8.12,)', Actual version: '[MISSING]'\n\
            Exception in thread \"main\" java.lang.IllegalStateException: later\n";
        let c = read(None, None, log);
        assert_eq!(c.signature.unwrap().kind, CrashKind::Refusal);
        assert_eq!(c.named, ["sodium_extra"]);
    }

    #[test]
    fn a_neoforge_loading_issue_is_read_too() {
        let text = "---- Minecraft Crash Report ----\n\
            Description: Mod loading failures have occurred; consult the issue messages for more details\n\n\
            net.neoforged.neoforge.logging.CrashReportExtender$ModLoadingCrashException: Mod loading has failed\n\n\n\
            A detailed walkthrough of the error, its code path and all known details is as follows:\n\
            -- Mod loading issue for: foo --\n\
            Details:\n\
            \tCaused by 0: java.lang.IllegalStateException: boom\n\
            \t\tat TRANSFORMER/foo@1.0/com.example.foo.Foo.<init>(Foo.java:3)\n\
            \tMod file: /C:/x/foo.jar\n\
            \tFailure message: Foo (foo) has failed to load correctly\n\
            \t\tjava.lang.IllegalStateException: boom\n\
            \tMod version: 1.0\n";
        let c = read(Some(text), None, "");
        let s = c.signature.unwrap();
        assert_eq!(s.kind, CrashKind::Refusal);
        assert_eq!(c.named, ["foo"]);
        assert!(s.lines[0].contains("failed to load correctly"));
    }

    #[test]
    fn a_crash_in_the_main_thread_is_read_from_the_log() {
        let log = "[12:00:00] [Render thread/ERROR]: Failed to verify authentication\n\
            com.mojang.authlib.exceptions.InvalidCredentialsException: Status: 401\n\
            \tat com.mojang.authlib.Foo.bar(Foo.java:1)\n\
            Exception in thread \"main\" java.lang.RuntimeException: java.lang.IllegalStateException: [DRIPPY] overlay class missing!\n\
            \tat MC-BOOTSTRAP/cpw.mods.modlauncher@11.0.5/cpw.mods.modlauncher.Launcher.run(Launcher.java:103)\n\
            Caused by: java.lang.ClassNotFoundException: de.example.drippy.CustomLoadingOverlay\n\
            \tat java.base/java.lang.Class.forName(Class.java:513)\n\
            \tat LAYER SERVICE/drippy.early._3._1/de.example.drippy.EarlyWindow.update(EarlyWindow.java:308)\n\
            \t... 12 more\n";
        let s = read(None, None, log).signature.unwrap();
        assert_eq!(s.class, "java.lang.ClassNotFoundException");
        assert_eq!(
            s.frame.as_deref(),
            Some("de.example.drippy.EarlyWindow.update")
        );
        assert_eq!(s.message, "de.example.drippy.CustomLoadingOverlay");
    }

    #[test]
    fn a_report_printed_to_the_log_is_read_like_the_file() {
        let body = "---- Minecraft Crash Report ----\nDescription: x\n\njava.lang.IllegalStateException: no\n\tat com.example.Foo.a(Foo.java:1)\n\nA detailed walkthrough\n";
        let from_log = read(None, None, &format!("[12:00:00] [main/INFO]: hi\n{body}"));
        assert_eq!(from_log.signature, read(Some(body), None, "").signature);
        assert!(from_log.signature.is_some());
    }

    #[test]
    fn an_exception_that_is_only_logged_is_not_a_crash() {
        let log = "[12:00:00] [Render thread/ERROR]: Failed to verify authentication\n\
            com.mojang.authlib.exceptions.InvalidCredentialsException: Status: 401\n\
            \tat com.mojang.authlib.Foo.bar(Foo.java:1)\n";
        assert_eq!(read(None, None, log), Crash::default());
    }

    fn native(frame: &str) -> Crash {
        read(
            None,
            Some(&format!(
                "#\n# A fatal error has been detected by the Java Runtime Environment:\n#\n\
                 #  EXCEPTION_ACCESS_VIOLATION (0xc0000005) at pc=0x00007ffb1c5b1b3c, pid=1, tid=2\n#\n\
                 # Problematic frame:\n# C  [{frame}]\n#\n"
            )),
            "",
        )
    }

    #[test]
    fn native_crashes_are_compared_by_the_library() {
        let a = native("nvoglv64.dll+0x8a1b3c").signature.unwrap();
        assert_eq!(a.kind, CrashKind::Native);
        assert!(same(
            &a,
            &native("nvoglv64.dll+0x111111").signature.unwrap()
        ));
        assert!(!same(&a, &native("OpenAL.dll+0x8a1b3c").signature.unwrap()));
        assert_eq!(native("x.dll+0x1").headline.as_deref(), Some("C [x.dll]"));
    }

    #[test]
    fn running_out_of_memory_is_one_crash_wherever_it_happens() {
        let at = |m: &str| {
            report(&format!(
                "java.lang.OutOfMemoryError: Java heap space\n\tat com.example.{m}.run(X.java:1)\n"
            ))
        };
        assert!(same(&at("a"), &at("b")));
    }

    #[test]
    fn nothing_to_compare_is_never_the_same() {
        assert_eq!(read(None, None, "Process exited"), Crash::default());
        let bare = report("java.lang.IllegalStateException\n\tat net.minecraft.client.main.Main.main(Main.java:5)\n");
        assert!(!same(&bare, &bare));
        assert!(!same(&bare, &missing("com/a/Api")));
    }

    #[test]
    fn one_side_without_a_mod_frame_is_a_different_crash() {
        let with =
            report("java.lang.IllegalStateException: no\n\tat com.example.Foo.a(Foo.java:1)\n");
        let without = report(&format!("java.lang.IllegalStateException: no\n{VANILLA}"));
        assert!(!same(&with, &without));
    }

    #[test]
    fn where_the_game_folder_is_does_not_matter() {
        let at = |dir: &str| {
            report(&format!(
                "java.nio.file.NoSuchFileException: {dir}config\\foo bar.toml\n{VANILLA}"
            ))
        };
        assert!(same(
            &at("C:\\Users\\Jo Smith\\Lucerna\\.minecraft\\"),
            &at("C:\\Users\\Jo Smith\\Lucerna\\lucerna\\bisect\\mc\\")
        ));
        let unix = |dir: &str| {
            report(&format!(
                "java.nio.file.NoSuchFileException: {dir}config/foo.toml\n{VANILLA}"
            ))
        };
        assert!(same(
            &unix("/home/jo/.minecraft/"),
            &unix("/home/jo/lucerna/bisect/mc/")
        ));
        assert!(!same(
            &unix("/a/"),
            &report(&format!(
                "java.nio.file.NoSuchFileException: /a/config/bar.toml\n{VANILLA}"
            ))
        ));
    }

    #[test]
    fn mods_are_named_only_by_marks_that_cannot_be_someone_else() {
        let c = read(
            Some(&format!(
                "Description: x\n\njava.lang.IllegalStateException: no\n\
                 \tat TRANSFORMER/foo@1.0/com.example.foo.Foo.a(Foo.java:1)\n\
                 \tat TRANSFORMER/minecraft@1.21.1/net.minecraft.client.Minecraft.handler$zza000$bar$onInit(Minecraft.java:5)\n\
                 \tat TRANSFORMER/neoforge@21.1/net.neoforged.Foo.b(Foo.java:1)\n\
                 \tat com.example.quux.Quux.a(Quux.java:1)\n{VANILLA}"
            )),
            None,
            "",
        );
        assert_eq!(c.named, ["foo", "bar"]);
    }

    #[test]
    fn a_suppressed_exception_is_not_the_cause() {
        let s = report(
            "java.lang.IllegalStateException: real\n\
             \tat com.example.Foo.a(Foo.java:1)\n\
             \tSuppressed: java.io.IOException: close\n\
             \t\tat com.example.Other.close(Other.java:1)\n\
             \tCaused by: java.io.EOFException: inner\n\
             \t\tat com.example.Other.x(Other.java:1)\n",
        );
        assert_eq!(s.class, "java.lang.IllegalStateException");
    }
}
