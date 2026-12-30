//! `<app dir>/themes/<id>.json`, one file per imported theme. The id is the
//! file name without its extension, so a file dropped in by hand is a theme
//! like any other.

use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::Serialize;
use specta::Type;

use super::format::{self, Theme, ThemeProblem, ThemeRead};
use crate::error::{Error, Result};

/// One file in the folder: a theme, or why it is not one. A damaged file is
/// listed rather than dropped, so the user can see it and remove it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct ThemeEntry {
    pub id: String,
    pub theme: Option<Theme>,
    pub problem: Option<ThemeProblem>,
}

fn io_err(path: &Path, e: io::Error) -> Error {
    Error::io(path.display().to_string(), e)
}

/// Every `*.json` file by its id. The path is the one on disk: a file put in by
/// hand may be called `X.JSON`, which is not `X.json` everywhere. No folder yet means no themes; a folder
/// that cannot be read is an error, never "no themes".
fn files(dir: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(io_err(dir, e)),
    };
    let mut out: BTreeMap<String, PathBuf> = BTreeMap::new();
    for entry in entries {
        let path = entry.map_err(|e| io_err(dir, e))?.path();
        let is_json = path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("json"));
        if !is_json || path.is_dir() {
            continue;
        }
        // A name that is not Unicode cannot be an id the UI sends back.
        match path.file_stem().and_then(|s| s.to_str()) {
            // `X.json` beside `X.JSON`: one id, one file, always the same one.
            Some(stem) => {
                let kept = out.entry(stem.to_string()).or_insert_with(|| path.clone());
                if path > *kept {
                    *kept = path;
                }
            }
            None => crate::diag!("themes: skipped a file whose name is not Unicode: {path:?}"),
        }
    }
    Ok(out)
}

pub fn list(dir: &Path) -> Result<Vec<ThemeEntry>> {
    let mut out: Vec<ThemeEntry> = files(dir)?
        .into_iter()
        .map(|(id, path)| match read(&path) {
            Ok(r) => ThemeEntry {
                id,
                theme: Some(r.theme),
                problem: None,
            },
            Err(problem) => ThemeEntry {
                id,
                theme: None,
                problem: Some(problem),
            },
        })
        .collect();
    out.sort_by_key(|e| e.id.to_lowercase());
    Ok(out)
}

/// Read a theme file wherever it is: one of ours, or the one the user picked.
pub fn read(path: &Path) -> std::result::Result<ThemeRead, ThemeProblem> {
    let unreadable = |e: io::Error| ThemeProblem::Unreadable {
        details: e.to_string(),
    };
    let file = std::fs::File::open(path).map_err(unreadable)?;
    // One byte past the limit is enough to know it is too large.
    let mut bytes = Vec::new();
    file.take(format::MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    format::parse(&bytes)
}

/// The file of a listed theme. Matching against the listing is what keeps an
/// id from the UI inside the folder: `../app` is never listed.
fn listed(dir: &Path, id: &str) -> Result<PathBuf> {
    files(dir)?
        .remove(id)
        .ok_or_else(|| Error::ThemeNotFound { id: id.to_string() })
}

/// Add a theme, or put it in place of the one `replace` names. Returns its id.
/// A new theme never gets the id `avoid`.
pub fn save(
    dir: &Path,
    theme: &Theme,
    replace: Option<&str>,
    avoid: Option<&str>,
) -> Result<String> {
    let bytes = format::canonical(theme).map_err(|problem| Error::ThemeInvalid { problem })?;
    let (id, path) = match replace {
        Some(id) => (id.to_string(), listed(dir, id)?),
        None => {
            let taken: HashSet<String> = files(dir)?
                .keys()
                .map(String::as_str)
                .chain(avoid)
                .map(str::to_lowercase)
                .collect();
            let base = crate::naming::derive_base(&theme.name, None, "theme");
            let id = crate::naming::free_name(&base, &taken).ok_or_else(|| {
                Error::io(
                    dir.display().to_string(),
                    "no free file name for this theme",
                )
            })?;
            let path = dir.join(format!("{id}.json"));
            (id, path)
        }
    };
    crate::atomic_file::replace(&path, &bytes).map_err(|(p, e)| io_err(&p, e))?;
    Ok(id)
}

/// Where the theme to delete is; the command moves it to the recycle bin.
pub fn locate(dir: &Path, id: &str) -> Result<PathBuf> {
    listed(dir, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(name: &str) -> Theme {
        Theme {
            name: name.into(),
            author: None,
            light: None,
            dark: Some([("accent".to_string(), "#112233".to_string())].into()),
            shape: Default::default(),
        }
    }

    #[test]
    fn no_folder_is_no_themes_and_an_unreadable_one_is_an_error() {
        let td = tempfile::tempdir().unwrap();
        assert!(list(&td.path().join("themes")).unwrap().is_empty());
        let file = td.path().join("a-file");
        std::fs::write(&file, b"x").unwrap();
        assert!(list(&file).is_err());
    }

    #[test]
    fn a_saved_theme_is_listed_and_a_damaged_file_says_why() {
        let td = tempfile::tempdir().unwrap();
        let dir = td.path().join("themes");
        let id = save(&dir, &theme("Deep forest"), None, None).unwrap();
        assert_eq!(id, "Deep-forest");
        std::fs::write(dir.join("Broken one.json"), b"{").unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        let all = list(&dir).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].id, "Broken one");
        assert_eq!(all[0].problem, Some(ThemeProblem::NotATheme));
        assert_eq!(all[1].theme, Some(theme("Deep forest")));
    }

    #[test]
    fn a_name_in_another_script_still_gives_a_readable_file() {
        let td = tempfile::tempdir().unwrap();
        let id = save(td.path(), &theme("Лесной фонарь"), None, None).unwrap();
        assert!(id.is_ascii() && id != "theme", "{id}");
    }

    #[test]
    fn the_same_name_twice_keeps_both_and_replace_keeps_the_id() {
        let td = tempfile::tempdir().unwrap();
        assert_eq!(
            save(td.path(), &theme("Forest"), None, None).unwrap(),
            "Forest"
        );
        assert_eq!(
            save(td.path(), &theme("forest"), None, None).unwrap(),
            "forest-2"
        );
        let mut newer = theme("Forest");
        newer.author = Some("me".into());
        assert_eq!(
            save(td.path(), &newer, Some("Forest"), None).unwrap(),
            "Forest"
        );
        let all = list(td.path()).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].theme, Some(newer));
    }

    #[test]
    fn a_new_theme_does_not_get_the_id_a_missing_choice_names() {
        let td = tempfile::tempdir().unwrap();
        let id = save(td.path(), &theme("Forest"), None, Some("forest")).unwrap();
        assert_eq!(id, "Forest-2");
    }

    #[test]
    fn a_file_with_an_upper_case_extension_is_a_theme_like_any_other() {
        let td = tempfile::tempdir().unwrap();
        std::fs::write(td.path().join("Mine.JSON"), b"{").unwrap();
        assert_eq!(list(td.path()).unwrap()[0].id, "Mine");
        assert_eq!(
            locate(td.path(), "Mine").unwrap(),
            td.path().join("Mine.JSON")
        );
        save(td.path(), &theme("New"), Some("Mine"), None).unwrap();
        let all = list(td.path()).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].theme, Some(theme("New")));
    }

    #[test]
    fn an_id_that_is_not_listed_reaches_nothing() {
        let td = tempfile::tempdir().unwrap();
        let dir = td.path().join("themes");
        std::fs::write(td.path().join("app.json"), b"{}").unwrap();
        save(&dir, &theme("A theme"), None, None).unwrap();
        for id in ["../app", "nope", "", "."] {
            assert!(locate(&dir, id).is_err(), "{id}");
            assert!(save(&dir, &theme("x"), Some(id), None).is_err(), "{id}");
        }
        assert_eq!(std::fs::read(td.path().join("app.json")).unwrap(), b"{}");
        // A file dropped in by hand has an id no slug would produce.
        std::fs::write(dir.join("My Theme (1).json"), b"{").unwrap();
        assert!(locate(&dir, "My Theme (1)").is_ok());
    }

    #[test]
    fn an_invalid_theme_is_never_written() {
        let td = tempfile::tempdir().unwrap();
        let mut bad = theme("Bad");
        bad.dark = Some([("accent".to_string(), "url(x)".to_string())].into());
        assert!(matches!(
            save(td.path(), &bad, None, None),
            Err(Error::ThemeInvalid { .. })
        ));
        assert!(list(td.path()).unwrap().is_empty());
    }
}
