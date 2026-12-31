//! Theme file, format 1: parsing, validation and the canonical output.
//!
//! Everything a file may say is checked here, where it enters. A known name
//! with a bad value is an error that names it; an unknown name is reported and
//! ignored, so a file written for a later Lucerna still opens.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use specta::Type;

pub const FORMAT_VERSION: u64 = 1;
/// A full theme is about 2 KiB; anything near this is not one.
pub const MAX_BYTES: u64 = 64 * 1024;
const MAX_NAME_CHARS: usize = 60;

/// The public colour names. `src/lib/theme/tokens.ts` maps the same list onto
/// tokens; `tests/theme-tokens.test.ts` holds the two together.
pub const COLOR_NAMES: &[&str] = &[
    "page",
    "surface",
    "surfaceHover",
    "surfaceMuted",
    "controlTrack",
    "controlThumb",
    "text",
    "textSecondary",
    "textMuted",
    "border",
    "borderEmphasis",
    "borderStrong",
    "focusRing",
    "accent",
    "onAccent",
    "accentText",
    "accentSoft",
    "success",
    "onSuccess",
    "successText",
    "successSoft",
    "danger",
    "onDanger",
    "dangerText",
    "dangerSoft",
    "warningText",
    "warningSoft",
    "relation",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Corners {
    #[default]
    Rounded,
    Square,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Buttons {
    #[default]
    Flat,
    Raised,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum HeadingFont {
    #[default]
    System,
    Pixel,
}

/// Every default is what Classic looks like.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Shape {
    pub corners: Corners,
    pub buttons: Buttons,
    pub heading_font: HeadingFont,
}

/// Public colour name → lowercase `#rrggbb`.
pub type Colors = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Theme {
    pub name: String,
    pub author: Option<String>,
    /// `None`: the file says nothing about this mode, so it uses Classic's colours.
    pub light: Option<Colors>,
    pub dark: Option<Colors>,
    pub shape: Shape,
}

/// Why a file is not a usable theme.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ThemeProblem {
    TooLarge,
    NotATheme,
    /// Written for a later Lucerna.
    NewerFormat,
    BadName,
    BadAuthor,
    /// `name` is the key as the file spells it, mode included: `dark.accent`.
    BadColor {
        name: String,
        value: String,
    },
    BadShape {
        name: String,
        value: String,
    },
    /// Neither colours nor a shape.
    Empty,
    Unreadable {
        details: String,
    },
}

/// What a picked file holds, with the names Lucerna does not know.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct ThemeRead {
    pub theme: Theme,
    pub unknown: Vec<String>,
}

pub fn parse(bytes: &[u8]) -> Result<ThemeRead, ThemeProblem> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(ThemeProblem::TooLarge);
    }
    // Notepad's "UTF-8 with BOM" is an ordinary way to save a hand-made file.
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let Ok(Value::Object(root)) = serde_json::from_slice::<Value>(bytes) else {
        return Err(ThemeProblem::NotATheme);
    };
    match root.get("lucernaTheme").and_then(Value::as_u64) {
        None | Some(0) => return Err(ThemeProblem::NotATheme),
        Some(v) if v > FORMAT_VERSION => return Err(ThemeProblem::NewerFormat),
        Some(_) => {}
    }

    let mut unknown = Vec::new();
    for key in root.keys() {
        if !matches!(
            key.as_str(),
            "lucernaTheme" | "name" | "author" | "light" | "dark" | "shape"
        ) {
            unknown.push(key.clone());
        }
    }

    let name = match root.get("name") {
        Some(Value::String(s)) => clean_label(s).ok_or(ThemeProblem::BadName)?,
        _ => return Err(ThemeProblem::BadName),
    };
    let author = match root.get("author") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.trim().is_empty() => None,
        Some(Value::String(s)) => Some(clean_label(s).ok_or(ThemeProblem::BadAuthor)?),
        Some(_) => return Err(ThemeProblem::BadAuthor),
    };
    let light = mode(&root, "light", &mut unknown)?;
    let dark = mode(&root, "dark", &mut unknown)?;
    let (shape, has_shape) = shape(&root, &mut unknown)?;
    if light.is_none() && dark.is_none() && !has_shape {
        return Err(ThemeProblem::Empty);
    }
    Ok(ThemeRead {
        theme: Theme {
            name,
            author,
            light,
            dark,
            shape,
        },
        unknown,
    })
}

/// The file Lucerna keeps. Going back through [`parse`] is also how a theme
/// that arrived over IPC is checked: what `theme_read` would refuse cannot be
/// stored.
pub fn canonical(theme: &Theme) -> Result<Vec<u8>, ThemeProblem> {
    let mut root = Map::new();
    root.insert("lucernaTheme".into(), FORMAT_VERSION.into());
    root.insert("name".into(), theme.name.clone().into());
    if let Some(author) = &theme.author {
        root.insert("author".into(), author.clone().into());
    }
    for (key, colors) in [("light", &theme.light), ("dark", &theme.dark)] {
        if let Some(colors) = colors {
            root.insert(key.into(), serde_json::json!({ "colors": colors }));
        }
    }
    root.insert(
        "shape".into(),
        serde_json::json!({
            "corners": theme.shape.corners,
            "buttons": theme.shape.buttons,
            "headingFont": theme.shape.heading_font,
        }),
    );
    let bytes =
        serde_json::to_vec_pretty(&Value::Object(root)).map_err(|e| ThemeProblem::Unreadable {
            details: e.to_string(),
        })?;
    parse(&bytes)?;
    Ok(bytes)
}

/// A name or an author: trimmed, 1 to 60 characters, and nothing that could
/// make it read differently from what it is (control and bidi characters).
fn clean_label(raw: &str) -> Option<String> {
    let s = raw.trim();
    let odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
    };
    if s.is_empty() || s.chars().count() > MAX_NAME_CHARS || s.chars().any(odd) {
        return None;
    }
    Some(s.to_string())
}

fn mode(
    root: &Map<String, Value>,
    key: &str,
    unknown: &mut Vec<String>,
) -> Result<Option<Colors>, ThemeProblem> {
    let bad = |name: String, v: &Value| ThemeProblem::BadColor {
        name,
        value: shown(v),
    };
    let section = match root.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(section)) => section,
        Some(other) => return Err(bad(key.to_string(), other)),
    };
    unknown.extend(
        section
            .keys()
            .filter(|k| *k != "colors")
            .map(|k| format!("{key}.{k}")),
    );
    let listed = match section.get("colors") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(listed)) => listed,
        Some(other) => return Err(bad(format!("{key}.colors"), other)),
    };
    let mut out = Colors::new();
    for (name, value) in listed {
        if !COLOR_NAMES.contains(&name.as_str()) {
            unknown.push(format!("{key}.{name}"));
            continue;
        }
        let hex = value
            .as_str()
            .and_then(hex_color)
            .ok_or_else(|| bad(format!("{key}.{name}"), value))?;
        out.insert(name.clone(), hex);
    }
    Ok((!out.is_empty()).then_some(out))
}

fn hex_color(s: &str) -> Option<String> {
    let digits = s.strip_prefix('#')?;
    (digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| s.to_ascii_lowercase())
}

/// The shape, and whether the file named any part of it.
fn shape(
    root: &Map<String, Value>,
    unknown: &mut Vec<String>,
) -> Result<(Shape, bool), ThemeProblem> {
    let section = match root.get("shape") {
        None | Some(Value::Null) => return Ok((Shape::default(), false)),
        Some(Value::Object(section)) => section,
        Some(other) => {
            return Err(ThemeProblem::BadShape {
                name: "shape".into(),
                value: shown(other),
            })
        }
    };
    let mut out = Shape::default();
    let mut any = false;
    for (name, value) in section {
        match name.as_str() {
            "corners" => out.corners = pick(name, value)?,
            "buttons" => out.buttons = pick(name, value)?,
            "headingFont" => out.heading_font = pick(name, value)?,
            _ => {
                unknown.push(format!("shape.{name}"));
                continue;
            }
        }
        any = true;
    }
    Ok((out, any))
}

fn pick<T: serde::de::DeserializeOwned>(name: &str, value: &Value) -> Result<T, ThemeProblem> {
    serde_json::from_value(value.clone()).map_err(|_| ThemeProblem::BadShape {
        name: name.to_string(),
        value: shown(value),
    })
}

/// A refused value as the message quotes it: short, and one line.
fn shown(v: &Value) -> String {
    let s = match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let s: String = s.chars().filter(|c| !c.is_control()).collect();
    if s.chars().count() > 40 {
        s.chars().take(40).chain(['…']).collect()
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(json: &str) -> Result<ThemeRead, ThemeProblem> {
        parse(json.as_bytes())
    }

    /// `body` spliced after a valid head.
    fn with(body: &str) -> Result<ThemeRead, ThemeProblem> {
        read(&format!(r#"{{"lucernaTheme":1,"name":"T",{body}}}"#))
    }

    const ACCENT: &str = r##""dark":{"colors":{"accent":"#F2CF5B"}}"##;

    #[test]
    fn a_full_file_is_read() {
        let r = read(
            r##"{"lucernaTheme":1,"name":" Deep forest ","author":"someone",
                "dark":{"colors":{"page":"#111a18","accent":"#F2CF5B"}},
                "light":{"colors":{"page":"#f3f7f5"}},
                "shape":{"corners":"square","buttons":"raised","headingFont":"pixel"}}"##,
        )
        .unwrap();
        assert_eq!(r.theme.name, "Deep forest");
        assert_eq!(r.theme.author.as_deref(), Some("someone"));
        assert_eq!(r.theme.dark.unwrap()["accent"], "#f2cf5b");
        assert_eq!(r.theme.light.unwrap()["page"], "#f3f7f5");
        assert_eq!(
            r.theme.shape,
            Shape {
                corners: Corners::Square,
                buttons: Buttons::Raised,
                heading_font: HeadingFont::Pixel
            }
        );
        assert!(r.unknown.is_empty());
    }

    #[test]
    fn one_mode_or_only_a_shape_is_enough() {
        let r = with(ACCENT).unwrap();
        assert!(r.theme.light.is_none());
        assert_eq!(r.theme.shape, Shape::default());
        assert!(with(r#""shape":{"corners":"square"}"#).is_ok());
    }

    #[test]
    fn what_is_not_a_theme_is_refused() {
        for bad in ["", "not json", "[]", "{}", r#"{"name":"T"}"#] {
            assert_eq!(read(bad), Err(ThemeProblem::NotATheme), "{bad}");
        }
        for version in ["0", "-1", "1.5", "\"1\"", "null"] {
            let json = format!(r#"{{"lucernaTheme":{version},"name":"T",{ACCENT}}}"#);
            assert_eq!(read(&json), Err(ThemeProblem::NotATheme), "{version}");
        }
        assert_eq!(
            read(&format!(r#"{{"lucernaTheme":2,"name":"T",{ACCENT}}}"#)),
            Err(ThemeProblem::NewerFormat)
        );
        let big = vec![b' '; MAX_BYTES as usize + 1];
        assert_eq!(parse(&big), Err(ThemeProblem::TooLarge));
    }

    #[test]
    fn a_file_with_nothing_in_it_is_refused() {
        for body in [
            r#""author":"a""#,
            r#""dark":{}"#,
            r#""dark":{"colors":{}},"shape":{}"#,
            r##""dark":{"colors":{"unheardOf":"#000000"}}"##,
        ] {
            assert_eq!(with(body), Err(ThemeProblem::Empty), "{body}");
        }
    }

    #[test]
    fn names_are_short_and_cannot_disguise_themselves() {
        let named = |name: &str| {
            let name = serde_json::to_string(name).unwrap();
            read(&format!(r#"{{"lucernaTheme":1,"name":{name},{ACCENT}}}"#))
        };
        assert!(named(&"я".repeat(60)).is_ok(), "characters, not bytes");
        for bad in ["", "   ", "a\nb", "abc\u{202E}def", &"x".repeat(61)] {
            assert_eq!(named(bad), Err(ThemeProblem::BadName), "{bad:?}");
        }
        assert_eq!(
            with(&format!(r#""author":"{}",{ACCENT}"#, "x".repeat(61))),
            Err(ThemeProblem::BadAuthor)
        );
        assert_eq!(
            with(&format!(r#""author":"",{ACCENT}"#))
                .unwrap()
                .theme
                .author,
            None
        );
    }

    #[test]
    fn a_bad_colour_names_itself() {
        for bad in ["#fff", "red", "#12345g", "#11223344", "url(x)", "112233"] {
            let r = with(&format!(r#""dark":{{"colors":{{"accent":"{bad}"}}}}"#));
            assert_eq!(
                r,
                Err(ThemeProblem::BadColor {
                    name: "dark.accent".into(),
                    value: bad.into()
                })
            );
        }
        assert!(matches!(
            with(r#""light":{"colors":{"page":7}}"#),
            Err(ThemeProblem::BadColor { name, value }) if name == "light.page" && value == "7"
        ));
    }

    #[test]
    fn a_bad_shape_names_itself() {
        assert_eq!(
            with(r#""shape":{"corners":"spiky"}"#),
            Err(ThemeProblem::BadShape {
                name: "corners".into(),
                value: "spiky".into()
            })
        );
    }

    #[test]
    fn unknown_names_are_reported_and_ignored() {
        let r = with(
            r##""glow":1,"dark":{"font":"x","colors":{"accent":"#000000","halo":"nonsense"}},"shape":{"tilt":3}"##,
        )
        .unwrap();
        let mut unknown = r.unknown;
        unknown.sort();
        assert_eq!(unknown, ["dark.font", "dark.halo", "glow", "shape.tilt"]);
        assert_eq!(r.theme.dark.unwrap().len(), 1);
    }

    #[test]
    fn a_byte_order_mark_is_fine() {
        let json = format!(r#"{{"lucernaTheme":1,"name":"T",{ACCENT}}}"#);
        assert!(parse(&[b"\xEF\xBB\xBF", json.as_bytes()].concat()).is_ok());
    }

    #[test]
    fn the_example_in_the_guide_is_a_theme() {
        let r = parse(include_bytes!("../../../docs/themes/example.json")).unwrap();
        assert!(r.unknown.is_empty(), "{:?}", r.unknown);
        assert!(r.theme.light.is_some() && r.theme.dark.is_some());
        assert_ne!(r.theme.shape, Shape::default());
    }

    #[test]
    fn the_canonical_file_reads_back_as_the_same_theme() {
        let theme = with(&format!(
            r#""author":"a",{ACCENT},"shape":{{"buttons":"raised"}}"#
        ))
        .unwrap()
        .theme;
        let back = parse(&canonical(&theme).unwrap()).unwrap();
        assert_eq!(back.theme, theme);
        assert!(back.unknown.is_empty());
    }

    #[test]
    fn a_theme_from_the_ui_is_checked_like_a_file() {
        let mut theme = with(ACCENT).unwrap().theme;
        theme.name = String::new();
        assert_eq!(canonical(&theme), Err(ThemeProblem::BadName));
        theme.name = "T".into();
        theme.dark = Some([("accent".to_string(), "red".to_string())].into());
        assert!(matches!(
            canonical(&theme),
            Err(ThemeProblem::BadColor { .. })
        ));
    }
}
