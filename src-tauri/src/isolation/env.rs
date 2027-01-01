//! What a limited game is told about its surroundings: environment variables,
//! the extra JVM arguments and the Java security settings.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::plan::Layout;

/// Variables passed on as they are. Everything else stays out: people keep
/// access tokens in variables.
const PASSED: &[&str] = &[
    "SYSTEMROOT",
    "WINDIR",
    "SYSTEMDRIVE",
    "COMSPEC",
    "PATH",
    "PATHEXT",
    "OS",
    "NUMBER_OF_PROCESSORS",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMFILES(ARM)",
    "PROGRAMW6432",
    "COMMONPROGRAMFILES",
    "COMMONPROGRAMFILES(X86)",
    "COMMONPROGRAMFILES(ARM)",
    "COMMONPROGRAMW6432",
    "PROGRAMDATA",
    "ALLUSERSPROFILE",
    "PUBLIC",
    "COMPUTERNAME",
    "USERNAME",
    "USERDOMAIN",
    "SESSIONNAME",
    "DRIVERDATA",
    "JDK_JAVA_OPTIONS",
];

fn passed(name: &OsStr) -> bool {
    let name = name.to_string_lossy().to_uppercase();
    PASSED.contains(&name.as_str()) || name.starts_with("PROCESSOR_")
}

/// The whole environment of the game: the passed variables, `added` by the
/// launcher, and the profile folders pointed into the instance.
pub fn environment(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    added: &[(String, String)],
    layout: &Layout,
) -> Vec<(OsString, OsString)> {
    let mut out: Vec<(OsString, OsString)> = vars.into_iter().filter(|(k, _)| passed(k)).collect();
    let home = layout.home();
    let own = [
        ("USERPROFILE", home.clone()),
        ("APPDATA", home.join("AppData").join("Roaming")),
        ("LOCALAPPDATA", home.join("AppData").join("Local")),
        ("TEMP", layout.tmp()),
        ("TMP", layout.tmp()),
    ];
    let added = added
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .chain(own.map(|(k, v)| (OsString::from(k), v.into_os_string())));
    for (k, v) in added {
        out.retain(|(have, _)| !have.eq_ignore_ascii_case(&k));
        out.push((k, v));
    }
    out
}

const SECURITY_PROPERTY: &str = "-Djava.security.properties=";

/// JVM arguments that go after the user's, so that these win.
pub fn jvm_arguments(layout: &Layout, security: Option<&Path>) -> Vec<String> {
    let mut out = vec![
        format!("-Duser.home={}", layout.home().display()),
        format!("-Djava.io.tmpdir={}", layout.tmp().display()),
    ];
    out.extend(security.map(|p| format!("{SECURITY_PROPERTY}{}", p.display())));
    out
}

/// Did the user name a security file of their own? Theirs stays.
pub fn user_set_security(jvm: &[String]) -> bool {
    jvm.iter().any(|a| a.starts_with(SECURITY_PROPERTY))
}

/// Security settings that make Java ask Windows for random numbers first. The
/// default provider looks for a key store in the closed profile, gives up and
/// gathers randomness itself for 9–10 seconds.
///
/// `java_security` is the Java's own file; its provider list is kept, only the
/// order changes. `None` when it names no Windows provider.
pub fn windows_random_first(java_security: &str) -> Option<String> {
    let mut providers: Vec<(u32, &str)> = java_security
        .lines()
        .filter_map(|line| {
            let (n, name) = line
                .trim_start()
                .strip_prefix("security.provider.")?
                .split_once('=')?;
            Some((n.trim().parse().ok()?, name.trim()))
        })
        .collect();
    providers.sort_by_key(|(n, _)| *n);
    let at = providers
        .iter()
        .position(|(_, n)| n.ends_with("SunMSCAPI"))?;
    let windows = providers.remove(at);
    providers.insert(0, windows);
    Some(
        providers
            .iter()
            .enumerate()
            .map(|(i, (_, name))| format!("security.provider.{}={name}\n", i + 1))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::super::plan::tests::layout;
    use super::*;

    fn env(vars: &[(&str, &str)], added: &[(&str, &str)]) -> Vec<(String, String)> {
        let l = layout(Path::new("/r"));
        let vars = vars.iter().map(|(k, v)| ((*k).into(), (*v).into()));
        let added: Vec<_> = added
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        environment(vars.collect::<Vec<_>>(), &added, &l)
            .into_iter()
            .map(|(k, v)| (k.into_string().unwrap(), v.into_string().unwrap()))
            .collect()
    }

    #[test]
    fn secrets_stay_out_and_windows_basics_pass() {
        let e = env(
            &[
                ("GITHUB_TOKEN", "x"),
                ("_JAVA_OPTIONS", "-javaagent:x"),
                ("Path", "C:\\Windows"),
                ("PROCESSOR_LEVEL", "6"),
            ],
            &[],
        );
        let names: Vec<_> = e.iter().map(|(k, _)| k.as_str()).collect();
        assert!(names.contains(&"Path") && names.contains(&"PROCESSOR_LEVEL"));
        assert!(!names.contains(&"GITHUB_TOKEN") && !names.contains(&"_JAVA_OPTIONS"));
    }

    #[test]
    fn profile_folders_point_into_the_instance_once() {
        let e = env(
            &[
                ("AppData", "C:\\Users\\Ann\\AppData\\Roaming"),
                ("Temp", "C:\\t"),
            ],
            &[("DRI_PRIME", "1")],
        );
        for name in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"] {
            let v: Vec<_> = e
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case(name))
                .collect();
            assert_eq!(v.len(), 1, "{name}");
            assert!(v[0].1.contains("isolated"), "{name}: {}", v[0].1);
        }
        assert!(e.contains(&("DRI_PRIME".into(), "1".into())));
    }

    #[test]
    fn random_numbers_come_from_windows_first() {
        // Java 17 and 25: names, one with an argument.
        let new = "# comment\n#security.provider.tbd=x\nsecurity.provider.1=SUN\n\
                   security.provider.2=SunPKCS11 ${java.home}/x\nsecurity.provider.3=SunMSCAPI\n\
                   securerandom.source=file:/dev/random\n";
        assert_eq!(
            windows_random_first(new).unwrap(),
            "security.provider.1=SunMSCAPI\nsecurity.provider.2=SUN\n\
             security.provider.3=SunPKCS11 ${java.home}/x\n"
        );
        // Java 8: class names, and ten providers that must not sort as text.
        let old: String = (1..=10)
            .map(|n| match n {
                10 => "security.provider.10=sun.security.mscapi.SunMSCAPI\r\n".to_string(),
                n => format!("security.provider.{n}=p{n}\r\n"),
            })
            .collect();
        let got = windows_random_first(&old).unwrap();
        assert!(got.starts_with(
            "security.provider.1=sun.security.mscapi.SunMSCAPI\nsecurity.provider.2=p1\n"
        ));
        assert!(got.ends_with("security.provider.10=p9\n"));
        assert_eq!(windows_random_first("security.provider.1=SUN\n"), None);
    }

    #[test]
    fn a_security_file_of_the_users_is_seen() {
        assert!(user_set_security(&["-Djava.security.properties=x".into()]));
        assert!(!user_set_security(&["-Djava.security.policy=x".into()]));
    }
}
