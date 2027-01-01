//! CVE-2026-114938 ("Java4Shell"): a flaw in HotSpot's AVX-512 Base64 code.
//!
//! Java 17, 21, 25 and 27 (and the releases between them) before the builds of
//! November 2026, on x86-64 processors with AVX-512 VBMI. Java 8, 11 and 16 do
//! not have the code; neither does ARM64. Switching the Base64 intrinsics off
//! closes it, so Lucerna starts an affected Java with [`JVM_ARGS`].
//!
//! Two answers, deliberately different: the arguments go to every build in the
//! range, whatever the processor, because they cost next to nothing; the
//! warning needs a processor that has the instructions.

use super::probe::Arch;
use serde::Serialize;
use specta::Type;

/// Switches the affected code off. Java 8 refuses to start on the second one,
/// which is why [`judge`] asks the version first. `UnlockDiagnosticVMOptions`
/// is for the releases where the option is a diagnostic one.
pub const JVM_ARGS: [&str; 2] = ["-XX:+UnlockDiagnosticVMOptions", "-XX:-UseBASE64Intrinsics"];

/// The oldest major with the affected code.
const FIRST_MAJOR: u32 = 17;

/// What a launch does about a Java, and what the user is told about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Type)]
pub struct Guard {
    /// Start it with [`JVM_ARGS`].
    pub flag: bool,
    /// Its version is in the affected range and this processor runs the code.
    /// "May": a distribution can ship the fix under an old version number.
    pub may_be_exposed: bool,
}

impl Guard {
    /// The arguments to start this Java with. They go FIRST: HotSpot takes the
    /// last of two conflicting options, so a user who sets the option themself
    /// is obeyed.
    pub fn args(&self) -> Vec<String> {
        if self.flag {
            JVM_ARGS.map(String::from).to_vec()
        } else {
            Vec::new()
        }
    }
}

/// Judge a Java. `version` is `java.version` / `JAVA_VERSION`; `None`, or text
/// that is no version, means it could not be read: then a known `major` from 17
/// up still gets the arguments (they are valid there), and nothing is claimed.
pub fn judge(
    version: Option<&str>,
    major: Option<u32>,
    arch: &Arch,
    hotspot: bool,
    cpu_vbmi: bool,
) -> Guard {
    if *arch != Arch::X64 || !hotspot {
        return Guard::default();
    }
    match version.and_then(in_range) {
        Some(affected) => Guard {
            flag: affected,
            may_be_exposed: affected && cpu_vbmi,
        },
        None => Guard {
            flag: major.is_some_and(|m| m >= FIRST_MAJOR),
            may_be_exposed: false,
        },
    }
}

/// Whether this processor has the instructions the affected code uses, and the
/// system lets programs use them.
pub fn cpu_has_vbmi() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx512vbmi")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// Whether `version` is in the affected range; `None` when it is no version.
fn in_range(version: &str) -> Option<bool> {
    let numbers = numbers(version)?;
    let before = |fixed: &[u32]| numbers.as_slice() < fixed;
    Some(match numbers[0] {
        17 => !before(&[17, 0, 6]) && before(&[17, 0, 21, 1]),
        21 => before(&[21, 0, 13, 1]),
        25 => before(&[25, 0, 5, 1]),
        27 => before(&[27, 0, 1, 1]),
        // Out of support when the fix came out: no fixed build exists.
        18..=20 | 22..=24 | 26 => true,
        _ => false,
    })
}

/// The dotted numbers a version begins with: `21.0.13.1-1` → 21, 0, 13, 1.
/// `None` when it does not begin with one.
fn numbers(version: &str) -> Option<Vec<u32>> {
    let v = version.trim().trim_matches('"');
    let end = v
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(v.len());
    let parsed: Vec<u32> = v[..end].split('.').map_while(|p| p.parse().ok()).collect();
    (!parsed.is_empty()).then_some(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_range_ends_at_the_fixed_builds() {
        for affected in [
            "17.0.6",
            "17.0.15",
            "17.0.21",
            "18",
            "18.0.2.1",
            "19.0.2",
            "20.0.1",
            "21",
            "21.0.7",
            "21.0.13",
            "22.0.2",
            "23.0.1",
            "24",
            "25",
            "25-ea",
            "25.0.1",
            "25.0.5",
            "26.0.1",
            "27",
            "27.0.1",
            "\"21.0.7\"",
            "21.0.7+6-LTS",
        ] {
            assert_eq!(in_range(affected), Some(true), "{affected}");
        }
        for safe in [
            "1.8.0_51",
            "1.8.0_503",
            "11.0.20.1",
            "16.0.1",
            "16.0.1.9.1",
            "17",
            "17.0.5",
            "17.0.21.1",
            "17.0.21.1-1",
            "17.0.22",
            "21.0.13.1",
            "21.0.14",
            "25.0.5.1",
            "27.0.1.1",
            "28",
        ] {
            assert_eq!(in_range(safe), Some(false), "{safe}");
        }
        for unknown in ["", "garbage", "\"\""] {
            assert_eq!(in_range(unknown), None, "{unknown}");
        }
    }

    #[test]
    fn an_affected_build_gets_the_arguments_and_the_warning() {
        let g = judge(Some("21.0.7"), Some(21), &Arch::X64, true, true);
        assert_eq!(
            g,
            Guard {
                flag: true,
                may_be_exposed: true
            }
        );
    }

    #[test]
    fn a_processor_without_the_instructions_gets_the_arguments_only() {
        let g = judge(Some("21.0.7"), Some(21), &Arch::X64, true, false);
        assert_eq!(
            g,
            Guard {
                flag: true,
                may_be_exposed: false
            }
        );
    }

    #[test]
    fn other_architectures_and_virtual_machines_are_left_alone() {
        for arch in [Arch::Aarch64, Arch::X86, Arch::Other("ppc64le".into())] {
            assert_eq!(
                judge(Some("21.0.7"), Some(21), &arch, true, true),
                Guard::default()
            );
        }
        // OpenJ9 has no such option and no such code.
        assert_eq!(
            judge(Some("21.0.7"), Some(21), &Arch::X64, false, true),
            Guard::default()
        );
    }

    #[test]
    fn java_8_never_gets_an_option_it_refuses_to_start_on() {
        for v in ["1.8.0_51", "1.8.0_503"] {
            assert_eq!(
                judge(Some(v), Some(8), &Arch::X64, true, true),
                Guard::default()
            );
        }
    }

    #[test]
    fn an_unreadable_version_is_switched_off_from_17_up_and_never_claimed() {
        let got = |major| judge(None, major, &Arch::X64, true, true);
        assert_eq!(
            got(Some(17)),
            Guard {
                flag: true,
                may_be_exposed: false
            }
        );
        assert_eq!(
            got(Some(28)),
            Guard {
                flag: true,
                may_be_exposed: false
            }
        );
        assert_eq!(got(Some(16)), Guard::default());
        assert_eq!(got(None), Guard::default());
    }
}
