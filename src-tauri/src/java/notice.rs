//! What the user is told about the Java a game or an own server started on.
//! Never a reason not to start.

use crate::jre::{KeptJava, KeptReason};
use serde::Serialize;
use specta::Type;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JavaNotice {
    /// A Java the user chose may be open to CVE-2026-114938 on this computer.
    /// Lucerna switches the affected part off; only the user can update it.
    Custom { path: String, version: String },
    /// Lucerna's runtime could not be brought up to date.
    Kept {
        java: KeptJava,
        may_be_exposed: bool,
    },
}

/// For a Java the user chose.
pub fn for_custom(
    exe: &Path,
    version: Option<&str>,
    guard: &super::java4shell::Guard,
) -> Option<JavaNotice> {
    guard.may_be_exposed.then(|| JavaNotice::Custom {
        path: exe.to_string_lossy().into_owned(),
        version: version.unwrap_or_default().to_string(),
    })
}

/// For Lucerna's runtime that stayed as it was. Silent when Mojang could not be
/// asked and nothing is known to be wrong: playing offline is ordinary.
pub fn for_kept(java: KeptJava, guard: &super::java4shell::Guard) -> Option<JavaNotice> {
    let may_be_exposed = guard.may_be_exposed;
    if matches!(java.reason, KeptReason::CheckFailed { .. }) && !may_be_exposed {
        return None;
    }
    Some(JavaNotice::Kept {
        java,
        may_be_exposed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::java4shell::Guard;

    fn kept(reason: KeptReason) -> KeptJava {
        KeptJava {
            component: "java-runtime-delta".into(),
            installed: "21.0.7".into(),
            available: None,
            reason,
        }
    }

    fn guard(may_be_exposed: bool) -> Guard {
        Guard {
            flag: true,
            may_be_exposed,
        }
    }

    #[test]
    fn playing_offline_is_mentioned_only_when_the_java_may_be_exposed() {
        let failed = || KeptReason::CheckFailed {
            cause: crate::error::Error::io("x", "offline"),
        };
        assert_eq!(for_kept(kept(failed()), &guard(false)), None);
        assert!(for_kept(kept(failed()), &guard(true)).is_some());
    }

    #[test]
    fn a_known_newer_build_is_always_mentioned() {
        for exposed in [false, true] {
            assert!(for_kept(kept(KeptReason::InUse), &guard(exposed)).is_some());
        }
    }

    #[test]
    fn a_chosen_java_is_mentioned_only_when_it_may_be_exposed() {
        let exe = Path::new("/opt/jdk/bin/java");
        assert_eq!(for_custom(exe, Some("21.0.4"), &guard(false)), None);
        assert!(for_custom(exe, Some("21.0.4"), &guard(true)).is_some());
    }
}
