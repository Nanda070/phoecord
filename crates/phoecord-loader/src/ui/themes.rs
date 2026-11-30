//! The themes page inside PhoeCord's own settings tab (task 2.3.22): list, preview, switch,
//! import (2.3.1, 2.3.2).
//!
//! `docs/phase-2/README.md`'s scoping note (confirmed, 2026-11-27) stands: this page is
//! PhoeCord's own, drawn by the same native settings page [`super::settings`] already builds
//! (task 2.3.3) — it needs no Phoenix function of its own, only data. Like [`super::settings`]
//! and [`super::packages`], everything here is plain data; the native page only draws it.
//!
//! * [`page`]: every `*.toml` in a themes directory, each with a short colour preview and
//!   whether it is the active one. A file that fails to parse is left off the list rather than
//!   shown broken — `themes/default.toml` and friends are tested elsewhere
//!   ([`crate::theme`]) to never be one of those.
//! * [`select`]: makes a theme active by writing its exact contents to the file
//!   [`crate::theme::ThemeWatcher`] polls — "picked and applied" is then the watcher's own
//!   2-second reload, same as editing `theme.toml` by hand (2.3.1's own done-when). The watcher
//!   is not wired to anything yet (2.3.1: the inline detour on the palette accessor is still
//!   open), so a selection here does not yet reach a running Phoenix; this page's own done-when
//!   ("a theme is picked and applied without a restart on Phoenix") waits on that, not on
//!   anything in this module.
//! * [`import`]: a Vencord CSS theme ([`crate::theme::import`]) saved as a new file in the
//!   themes directory, so it then shows up in [`page`]. Mirrors `phoecord theme import`
//!   (`phoecord-cli`), as a tab action instead of a command.

use crate::theme::{Hsla, Theme, import};
use std::fmt;
use std::path::{Path, PathBuf};

/// How many of a theme's colours [`page`] previews.
pub const PREVIEW_COUNT: usize = 6;

/// One theme file, ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The file stem (`"default"` for `default.toml`); what [`select`] and an [`Action`] key by.
    pub id: String,
    /// The theme's own `name`.
    pub name: String,
    /// Up to [`PREVIEW_COUNT`] of the theme's colours, in field-name order.
    pub preview: Vec<(String, Hsla)>,
    /// Whether this is the id [`page`] was asked to mark active.
    pub active: bool,
}

/// Everything the themes page shows, in file-name order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub entries: Vec<Entry>,
}

/// Every `*.toml` in `dir` that parses as a [`Theme`], as [`Entry`]s; `active_id` marks the one
/// entry whose id matches (no match, including `None`, marks none as active). Files that are not
/// readable or do not parse are left out, not shown broken — same reasoning as a bad `config.toml`
/// setting elsewhere: do not draw something that cannot be trusted.
pub fn page(dir: &Path, active_id: Option<&str>) -> Page {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Page::default();
    };
    let mut paths: Vec<PathBuf> = read_dir
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("toml"))
        .collect();
    paths.sort();

    let mut entries = Vec::new();
    for path in paths {
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok((theme, _problems)) = Theme::load(&path) else {
            continue;
        };
        entries.push(Entry {
            active: active_id == Some(id),
            id: id.to_string(),
            name: theme.name,
            preview: theme.colors.into_iter().take(PREVIEW_COUNT).collect(),
        });
    }
    Page { entries }
}

/// Why a theme could not be picked or imported.
#[derive(Debug)]
pub enum ThemeError {
    /// `id` names no file in the themes directory.
    NotFound(String),
    Io(std::io::Error),
    /// [`import::import`] read not one colour PhoeCord knows.
    NothingImported,
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ThemeError::NotFound(id) => write!(f, "no theme named {id}"),
            ThemeError::Io(e) => write!(f, "cannot read or write the theme: {e}"),
            ThemeError::NothingImported => write!(f, "nothing in that file carries over"),
        }
    }
}

impl std::error::Error for ThemeError {}

impl From<std::io::Error> for ThemeError {
    fn from(e: std::io::Error) -> Self {
        ThemeError::Io(e)
    }
}

/// Makes the theme `id` (a file in `dir`) active, by copying its exact contents onto
/// `active_path` — the file [`crate::theme::ThemeWatcher`] polls. Picking a different theme
/// later just overwrites `active_path` again; nothing here remembers which id is active (the
/// caller's own [`page`] call does, from whatever it passes as `active_id`).
pub fn select(dir: &Path, id: &str, active_path: &Path) -> Result<(), ThemeError> {
    let path = dir.join(format!("{id}.toml"));
    if !path.is_file() {
        return Err(ThemeError::NotFound(id.to_string()));
    }
    let text = std::fs::read_to_string(&path)?;
    std::fs::write(active_path, text)?;
    Ok(())
}

/// A file-stem-safe id for an imported theme's name: lower case, `_`, digits and `-` kept,
/// everything else turned into `-`; never empty (falls back to `"theme"`).
fn slug(name: &str) -> String {
    let s: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let s = s.trim_matches('-');
    if s.is_empty() {
        "theme".to_string()
    } else {
        s.to_string()
    }
}

/// Reads `css` as a Vencord theme ([`import::import`]) and saves it as a new file in `dir`,
/// named after `name` ([`slug`]); an id already in use gets `-2`, `-3`, … appended so an import
/// never overwrites an existing theme. Returns the saved id and what did not carry over
/// (unsupported variables, then ones with a value PhoeCord could not read as a colour).
pub fn import(
    dir: &Path,
    css: &str,
    name: &str,
) -> Result<(String, Vec<String>, Vec<String>), ThemeError> {
    let imported = import::import(css);
    if imported.colors.is_empty() {
        return Err(ThemeError::NothingImported);
    }
    std::fs::create_dir_all(dir)?;
    let base = slug(name);
    let mut id = base.clone();
    let mut n = 2;
    while dir.join(format!("{id}.toml")).exists() {
        id = format!("{base}-{n}");
        n += 1;
    }
    std::fs::write(dir.join(format!("{id}.toml")), imported.to_toml(name))?;
    Ok((id, imported.unsupported, imported.bad))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_theme(dir: &Path, filename: &str, toml: &str) {
        std::fs::write(dir.join(filename), toml).unwrap();
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("phoecord-themes-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn page_lists_every_valid_theme_sorted_by_file_name_and_marks_the_active_one() {
        let dir = temp_dir("list");
        write_theme(
            &dir,
            "default.toml",
            "name = \"Discord (default)\"\n[colors]\nbackground = \"#313338\"\n",
        );
        write_theme(
            &dir,
            "light.toml",
            "name = \"Discord Light\"\n[colors]\nbackground = \"#ffffff\"\n",
        );
        write_theme(&dir, "broken.toml", "not toml [[[");
        write_theme(&dir, "readme.txt", "not a theme at all");

        let page = page(&dir, Some("light"));
        let ids: Vec<&str> = page.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["default", "light"],
            "broken.toml and readme.txt are left out"
        );

        let light = page.entries.iter().find(|e| e.id == "light").unwrap();
        assert!(light.active);
        assert_eq!(light.name, "Discord Light");
        assert_eq!(light.preview.len(), 1);

        let default = page.entries.iter().find(|e| e.id == "default").unwrap();
        assert!(!default.active);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn page_on_a_missing_directory_is_an_empty_page_not_an_error() {
        let dir = temp_dir("missing").join("does-not-exist");
        assert_eq!(page(&dir, None), Page::default());
    }

    #[test]
    fn select_copies_the_chosen_theme_onto_the_active_path() {
        let dir = temp_dir("select");
        let text = "name = \"Midnight\"\n[colors]\nbackground = \"#000000\"\n";
        write_theme(&dir, "midnight.toml", text);
        let active_path = dir.join("theme.toml");

        select(&dir, "midnight", &active_path).unwrap();
        assert_eq!(std::fs::read_to_string(&active_path).unwrap(), text);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn selecting_an_unknown_id_is_reported_not_silently_skipped() {
        let dir = temp_dir("select-missing");
        let active_path = dir.join("theme.toml");
        assert!(matches!(
            select(&dir, "no-such-theme", &active_path),
            Err(ThemeError::NotFound(id)) if id == "no-such-theme"
        ));
        assert!(!active_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_saves_a_new_theme_file_and_reports_what_did_not_carry_over() {
        let dir = temp_dir("import");
        let css = ":root {\n  --background-primary: #202225;\n  --some-other-color: #abcdef;\n}\n";
        let (id, unsupported, bad) = import(&dir, css, "My Theme").unwrap();
        assert_eq!(id, "my-theme");
        assert!(bad.is_empty());
        assert_eq!(unsupported, vec!["--some-other-color".to_string()]);

        let saved = std::fs::read_to_string(dir.join("my-theme.toml")).unwrap();
        assert!(saved.contains("My Theme"));
        assert!(saved.contains("#202225"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn importing_twice_under_the_same_name_keeps_both_files() {
        let dir = temp_dir("import-twice");
        let css = ":root { --background-primary: #111111; }\n";
        let (first, _, _) = import(&dir, css, "Dup").unwrap();
        let (second, _, _) = import(&dir, css, "Dup").unwrap();
        assert_eq!(first, "dup");
        assert_eq!(second, "dup-2");
        assert!(dir.join("dup.toml").exists());
        assert!(dir.join("dup-2.toml").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn importing_nothing_usable_is_an_error_and_writes_no_file() {
        let dir = temp_dir("import-empty");
        let css = ":root { --not-mapped: 5px; }\n";
        assert!(matches!(
            import(&dir, css, "Empty"),
            Err(ThemeError::NothingImported)
        ));
        assert!(!dir.join("empty.toml").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
