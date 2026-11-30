//! Theme engine (Phase 2, task 2.3.1), first part: the `theme.toml` format and live reload.
//!
//! A theme is a flat map of Phoenix palette tokens to colours, read from `theme.toml`:
//!
//! ```toml
//! name = "Midnight"
//!
//! [colors]
//! background-base-low = "#1e1f22"
//! text-default = "hsla(220, 13%, 91%, 1)"
//! text-link = "rgba(0, 168, 252, 1)"
//! ```
//!
//! A key must be one of the 749 real token names ([`tokens`]); any other key is skipped and
//! reported, like every bad entry, and the rest of the file still applies. Colours become [`Hsla`]
//! (hue, saturation, lightness, alpha, each `0.0..=1.0`), the colour type GPUI's palette uses
//! (`docs/research/gpui.md` §1).
//!
//! [`ThemeWatcher`] polls the file every [`POLL_INTERVAL`] and hands back the new theme when it
//! changed: "editing `theme.toml` changes the colours within 2 seconds".
//!
//! `themes/default.toml` is a true no-op: the client's own default values are not known yet (the
//! first live dump of 2.3.1's hook will show them), so it sets nothing rather than wrong colours.
//! `light.toml` and `high-contrast.toml` set real tokens.
//!
//! The anchor and the palette's own layout were found by `phoecord-recon` ("ManaTheme's colour
//! fields found", 2026-11-27): [`crate::locators::theme::find`] locates the accessor
//! (`App::global::<ManaTheme>()`); [`tokens`] has the 749 real token names, sorted in the order
//! the live palette indexes by (`u32 colours[749]`, `byte_offset = 4 * token_index`); and
//! [`crate::hooks::theme`] chases the accessor's return value to the live palette and writes a
//! loaded [`Theme`]'s colours into it by token name, from a detour on the accessor.

pub mod import;
mod parse;
pub mod tokens;

pub use parse::{ColorError, parse_color};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How often [`ThemeWatcher`] looks at the file.
pub const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// The user's theme file: `theme.toml` next to `config.toml`. The themes picker (2.3.22) chooses
/// what is in it; the hook installs only when it exists and sets a real token.
pub fn user_theme_path(config: &Path) -> PathBuf {
    config.with_file_name("theme.toml")
}

/// A colour as GPUI keeps it: hue, saturation, lightness and alpha, each `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsla {
    pub h: f32,
    pub s: f32,
    pub l: f32,
    pub a: f32,
}

impl Hsla {
    /// Packs this colour the way Phoenix's palette stores it (`phoecord-recon`, "ManaTheme's
    /// colour fields found", 2026-11-27): `0xRRGGBBAA` as a native `u32` — red in the top byte,
    /// alpha in the low byte.
    pub fn to_packed_rgba(self) -> u32 {
        let [r, g, b, a] = parse::hsla_to_rgb8(self);
        u32::from_be_bytes([r, g, b, a])
    }
}

/// A loaded theme.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Theme {
    /// `name`, or the file name without `.toml`.
    pub name: String,
    /// Phoenix palette token name → colour, sorted by name.
    pub colors: BTreeMap<String, Hsla>,
}

/// An entry of `theme.toml` that was skipped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The key under `[colors]`, or the top-level key.
    pub key: String,
    pub reason: String,
}

/// Why a theme file could not be read at all.
#[derive(Debug)]
pub enum ThemeError {
    Io(std::io::Error),
    /// Not TOML, or `colors` is not a table.
    Format(String),
}

impl std::fmt::Display for ThemeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ThemeError::Io(e) => write!(f, "cannot read the theme: {e}"),
            ThemeError::Format(e) => write!(f, "not a theme file: {e}"),
        }
    }
}

impl std::error::Error for ThemeError {}

/// Whether `key` can be a palette field name.
fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
}

impl Theme {
    /// Read a theme from TOML text; `fallback_name` names it when the file has no `name`.
    pub fn from_toml(text: &str, fallback_name: &str) -> Result<(Theme, Vec<Problem>), ThemeError> {
        let table: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| ThemeError::Format(e.message().to_string()))?;
        let mut problems = Vec::new();
        let name = match table.get("name") {
            Some(toml::Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
            Some(_) => {
                problems.push(Problem {
                    key: "name".into(),
                    reason: "not a text".into(),
                });
                fallback_name.to_string()
            }
            None => fallback_name.to_string(),
        };
        for key in table.keys() {
            if key != "name" && key != "colors" {
                problems.push(Problem {
                    key: key.clone(),
                    reason: "unknown key (only `name` and `[colors]`)".into(),
                });
            }
        }
        let mut colors = BTreeMap::new();
        match table.get("colors") {
            None => {}
            Some(toml::Value::Table(entries)) => {
                for (key, value) in entries {
                    let problem = |reason: String| Problem {
                        key: key.clone(),
                        reason,
                    };
                    if !valid_key(key) {
                        problems.push(problem(
                            "not a field name (lower case, digits, `_`, `.`, `-`)".into(),
                        ));
                        continue;
                    }
                    if tokens::token_index(key).is_none() {
                        problems.push(problem(
                            "not a Phoenix palette token (skipped; see docs/plugins/themes.md)"
                                .into(),
                        ));
                        continue;
                    }
                    match value {
                        toml::Value::String(s) => match parse_color(s) {
                            Ok(c) => {
                                colors.insert(key.clone(), c);
                            }
                            Err(e) => problems.push(problem(e.to_string())),
                        },
                        _ => problems.push(problem("a colour is text, e.g. \"#1e1f22\"".into())),
                    }
                }
            }
            Some(_) => return Err(ThemeError::Format("`colors` must be a table".into())),
        }
        Ok((Theme { name, colors }, problems))
    }

    /// Read a theme file.
    pub fn load(path: &Path) -> Result<(Theme, Vec<Problem>), ThemeError> {
        let text = std::fs::read_to_string(path).map_err(ThemeError::Io)?;
        let fallback = path
            .file_stem()
            .map_or_else(|| "theme".into(), |s| s.to_string_lossy().into_owned());
        Theme::from_toml(&text, &fallback)
    }
}

/// Watches one theme file and reloads it when it changes.
pub struct ThemeWatcher {
    path: PathBuf,
    /// Modification time and length last seen; `None` before the first look or while missing.
    seen: Option<(SystemTime, u64)>,
}

/// What [`ThemeWatcher::poll`] found.
#[derive(Debug)]
pub enum Change {
    /// The file is new or changed: the theme, or why it could not be read.
    Loaded(Result<(Theme, Vec<Problem>), String>),
    /// The file was there and is gone: go back to the client's own colours.
    Removed,
}

impl ThemeWatcher {
    pub fn new(path: impl Into<PathBuf>) -> ThemeWatcher {
        ThemeWatcher {
            path: path.into(),
            seen: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Look at the file once (call every [`POLL_INTERVAL`]); `None` when nothing changed.
    pub fn poll(&mut self) -> Option<Change> {
        let stamp = std::fs::metadata(&self.path)
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        match (stamp, self.seen) {
            (None, None) => None,
            (None, Some(_)) => {
                self.seen = None;
                Some(Change::Removed)
            }
            (Some(now), Some(before)) if now == before => None,
            (Some(now), _) => {
                self.seen = Some(now);
                Some(Change::Loaded(
                    Theme::load(&self.path).map_err(|e| e.to_string()),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hsla(h: f32, s: f32, l: f32, a: f32) -> Hsla {
        Hsla { h, s, l, a }
    }

    #[test]
    fn reads_a_theme_and_reports_bad_entries() {
        let (theme, problems) = Theme::from_toml(
            r##"
            name = "Midnight"
            extra = 1
            [colors]
            background-base-low = "#000000"
            text-default = "hsla(0, 0%, 100%, 0.5)"
            text-link = "#fff"
            Border = "#123456"
            border = "pink"
            border-normal = "pink"
            text-muted = 5
            "##,
            "file",
        )
        .unwrap();
        assert_eq!(theme.name, "Midnight");
        assert_eq!(theme.colors.len(), 3);
        assert_eq!(
            theme.colors["background-base-low"],
            hsla(0.0, 0.0, 0.0, 1.0)
        );
        assert_eq!(theme.colors["text-default"], hsla(0.0, 0.0, 1.0, 0.5));
        assert_eq!(theme.colors["text-link"], hsla(0.0, 0.0, 1.0, 1.0));
        let keys: Vec<&str> = problems.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(
            keys,
            vec!["extra", "Border", "border", "border-normal", "text-muted"]
        );
    }

    #[test]
    fn a_name_that_is_not_a_phoenix_token_is_skipped_and_reported() {
        let (theme, problems) =
            Theme::from_toml("[colors]\nbackground = \"#000\"\nwhite = \"#fff\"\n", "t").unwrap();
        assert_eq!(theme.colors.keys().collect::<Vec<_>>(), ["white"]);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].key, "background");
        assert!(problems[0].reason.contains("not a Phoenix palette token"));
    }

    /// The shipped `themes/default.toml` (task 2.3.1) is a real no-op: it loads with no problem
    /// and sets nothing, until the client's own defaults are read (2.5.1).
    #[test]
    fn the_shipped_default_theme_is_a_no_op() {
        let text = include_str!("../../../../themes/default.toml");
        let (theme, problems) = Theme::from_toml(text, "default").unwrap();
        assert_eq!(theme.name, "Discord (default)");
        assert!(problems.is_empty(), "{problems:?}");
        assert!(theme.colors.is_empty(), "{:?}", theme.colors);
    }

    /// The two other built-in themes (2.3.2) load with every key a real Phoenix token.
    #[test]
    fn the_shipped_light_and_high_contrast_themes_use_real_tokens() {
        for (text, name) in [
            (
                include_str!("../../../../themes/light.toml"),
                "Discord Light",
            ),
            (
                include_str!("../../../../themes/high-contrast.toml"),
                "High Contrast",
            ),
        ] {
            let (theme, problems) = Theme::from_toml(text, "x").unwrap();
            assert_eq!(theme.name, name);
            assert!(problems.is_empty(), "{name}: {problems:?}");
            assert!(theme.colors.len() >= 10, "{name}");
            for key in theme.colors.keys() {
                assert!(tokens::token_index(key).is_some(), "{name}: {key}");
            }
        }
    }

    #[test]
    fn the_user_theme_sits_next_to_the_config() {
        assert_eq!(
            user_theme_path(Path::new("cfg/phoecord/config.toml")),
            Path::new("cfg/phoecord/theme.toml")
        );
    }

    #[test]
    fn a_file_without_a_name_or_colors_still_loads() {
        let (theme, problems) = Theme::from_toml("", "plain").unwrap();
        assert_eq!(theme.name, "plain");
        assert!(theme.colors.is_empty() && problems.is_empty());
        assert!(Theme::from_toml("colors = 5", "x").is_err());
        assert!(Theme::from_toml("not toml [", "x").is_err());
    }

    #[test]
    fn the_watcher_reports_new_changed_and_removed_files() {
        let dir = std::env::temp_dir().join(format!("phoecord-theme-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("theme.toml");
        let _ = std::fs::remove_file(&path);
        let mut w = ThemeWatcher::new(&path);
        assert!(w.poll().is_none(), "missing from the start: nothing to do");

        std::fs::write(&path, "[colors]\nwhite = \"#000\"\n").unwrap();
        match w.poll() {
            Some(Change::Loaded(Ok((t, _)))) => assert_eq!(t.name, "theme"),
            other => panic!("{other:?}"),
        }
        assert!(w.poll().is_none(), "unchanged");

        // A different length is seen even within the file system's time resolution.
        std::fs::write(&path, "name = \"B\"\n[colors]\nwhite = \"#ffffff\"\n").unwrap();
        match w.poll() {
            Some(Change::Loaded(Ok((t, _)))) => assert_eq!(t.name, "B"),
            other => panic!("{other:?}"),
        }
        std::fs::write(&path, "colors = 7 # broken while typing\n").unwrap();
        assert!(matches!(w.poll(), Some(Change::Loaded(Err(_)))));

        std::fs::remove_file(&path).unwrap();
        assert!(matches!(w.poll(), Some(Change::Removed)));
        assert!(w.poll().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
