//! The text of a Linux `.desktop` entry, by the freedesktop Desktop Entry
//! Specification. Its command line has rules of its own, different from both a
//! shell's and Windows': see [`exec_arg`].

/// A complete entry that runs `program` with `args`.
pub(super) fn launcher_entry(name: &str, program: &str, args: &[String], icon: &str) -> String {
    // GLib looks for the program before it turns "%%" back into "%", finds none
    // and drops the whole entry. Given `env` it finds that. `env` in turn would
    // take a path with "=" for a variable.
    let env = (program.contains('%') && !program.contains('=')).then_some("/usr/bin/env");
    let command = env
        .into_iter()
        .chain(std::iter::once(program))
        .chain(args.iter().map(String::as_str))
        .map(exec_arg)
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={}\n\
         Exec={}\n\
         Icon={}\n\
         Terminal=false\n\
         Categories=Game;\n",
        value(name),
        value(&command),
        value(icon),
    )
}

/// One word of `Exec=`. A word with a reserved character is put in double
/// quotes, and inside them `"`, `` ` ``, `$` and `\` take a backslash. `%`
/// starts a field code (`%f`, `%u`), so a literal one is doubled.
fn exec_arg(arg: &str) -> String {
    let arg = arg.replace('%', "%%");
    if !arg.is_empty() && !arg.contains(is_reserved) {
        return arg;
    }
    let mut out = String::from('"');
    for c in arg.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

fn is_reserved(c: char) -> bool {
    c.is_whitespace() || "\"'\\><~|&;$*?#()`".contains(c)
}

/// A value of type `string`: read with its own escapes before anything else
/// looks at it, so a backslash `exec_arg` wrote is doubled here. A line break
/// would otherwise start a new key.
fn value(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exec_of(program: &str, args: &[&str]) -> String {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        let entry = launcher_entry("n", program, &args, "lucerna");
        let line = entry.lines().find(|l| l.starts_with("Exec=")).unwrap();
        line["Exec=".len()..].to_string()
    }

    #[test]
    fn a_plain_command_stays_as_it_is() {
        assert_eq!(
            exec_of("/usr/bin/lucerna", &["--launch", "97baf048-f58c"]),
            "/usr/bin/lucerna --launch 97baf048-f58c"
        );
    }

    #[test]
    fn a_program_in_a_folder_with_a_space_is_one_word() {
        assert_eq!(
            exec_of("/home/u/My Games/Lucerna.AppImage", &["--launch", "x"]),
            "\"/home/u/My Games/Lucerna.AppImage\" --launch x"
        );
        assert_eq!(
            exec_of("/opt/l", &["--world", "New World"]),
            "/opt/l --world \"New World\""
        );
    }

    #[test]
    fn a_percent_sign_is_not_a_field_code() {
        assert_eq!(
            exec_of("/opt/l", &["--world", "100%"]),
            "/opt/l --world 100%%"
        );
    }

    #[test]
    fn a_program_whose_path_has_a_percent_sign_goes_through_env() {
        assert_eq!(
            exec_of("/home/u/100%/L.AppImage", &["--launch", "x"]),
            "/usr/bin/env /home/u/100%%/L.AppImage --launch x"
        );
        assert_eq!(exec_of("/a=b%/l", &[]), "/a=b%%/l");
    }

    #[test]
    fn characters_special_inside_quotes_are_escaped_twice() {
        // The word is "a\"b\$c\\d"; as a string value every backslash doubles.
        assert_eq!(
            exec_of("/opt/l", &[r#"a"b$c\d"#]),
            r#"/opt/l "a\\"b\\$c\\\\d""#
        );
    }

    #[test]
    fn a_name_cannot_add_a_line_to_the_entry() {
        let entry = launcher_entry("a\nExec=/bin/sh\\x", "/opt/l", &[], "i");
        assert!(entry.contains("Name=a\\nExec=/bin/sh\\\\x\n"), "{entry}");
        assert_eq!(entry.lines().filter(|l| l.starts_with("Exec=")).count(), 1);
    }
}
