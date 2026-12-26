//! ChannelTabs' bar of bookmarks (4.5.1) as plain data: what `config.toml` says, and the buttons
//! [`crate::hooks::title_bar`] draws. The tabs themselves are Discord's own, in the title bar.
//!
//! The bar is a line of its own under the title bar: [`css`] moves the window's body down by its
//! height. It is drawn with the title bar, before the body, so Discord's windows and menus lie
//! over it.
//!
//! A button's click goes to the plugin as a title bar entry of its own
//! (`phoecord_plugins::channel_tabs::entry_of`); the plugin opens the channel. The first button
//! keeps the channel on screen, or takes it out: a filled star says it is a bookmark.

use crate::ui::kit::{Node, Press, Tone};
use phoecord_plugins::channel_tabs::{
    BAR, BOOKMARKS, Bookmark, MAX_BOOKMARKS, PLUGIN_ID, TOGGLE, bookmarks_of, entry_of,
};
use phoecord_transport::config::{Config, snake_of};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

/// The bar's element ID (element rules: `#phoecord-bookmark-bar`).
pub const ID: &str = "phoecord-bookmark-bar";
/// How tall Discord's title bar is at 100% zoom: the bar begins under it.
pub const TOP: f32 = 40.0;
/// How tall the bar is.
pub const HEIGHT: f32 = 32.0;
/// The room at its left and right.
pub const SIDE: f32 = 8.0;

/// The rules that make room for the bar and end it at the window's right edge.
pub fn css() -> String {
    format!("#app-body {{ margin-top: {HEIGHT}px; }}\n#{ID} {{ right: {SIDE}px; }}\n")
}

/// The longest name on a button, in characters: many bookmarks have to fit.
const LABEL: usize = 18;

/// The bar as the config has it: `None` while the plugin or the bar is off.
pub fn bar_of(config: &Config) -> Option<Vec<Bookmark>> {
    if !config.is_enabled(PLUGIN_ID) {
        return None;
    }
    let table = config.plugins.get(PLUGIN_ID);
    let get = |key: &str| table.and_then(|t| t.get(key).or_else(|| t.get(&snake_of(key))));
    if get(BAR).and_then(toml::Value::as_bool) == Some(false) {
        return None;
    }
    let kept = get(BOOKMARKS).and_then(toml::Value::as_array);
    let texts = kept.into_iter().flatten().filter_map(toml::Value::as_str);
    Some(bookmarks_of(texts))
}

fn label(name: &str) -> String {
    if name.chars().count() <= LABEL {
        return name.to_owned();
    }
    let cut: String = name.chars().take(LABEL - 1).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// The bar's buttons with `shown` on screen; the clicks are `first` for the star and the places
/// after it for the bookmarks.
pub fn nodes(bar: &[Bookmark], shown: Option<u64>, first: usize) -> Vec<Node> {
    let is_shown = |b: &Bookmark| Some(b.channel) == shown;
    let star = if bar.iter().any(is_shown) {
        "\u{2605}"
    } else {
        "\u{2606}"
    };
    let button = |text: String, tone, key: usize| {
        Node::button(
            text,
            tone,
            Press {
                id: format!("bookmark-{key}"),
                key: first + key,
            },
        )
    };
    let tone = |b| {
        if is_shown(b) {
            Tone::Accent
        } else {
            Tone::Text
        }
    };
    std::iter::once(button(star.into(), Tone::Text, 0))
        .chain(
            bar.iter()
                .enumerate()
                .map(|(i, b)| button(label(&b.name), tone(b), i + 1)),
        )
        .collect()
}

/// The title bar entry of the button `key` places after the star.
pub fn entry(key: usize) -> Option<String> {
    match key {
        0 => Some(TOGGLE.to_owned()),
        1..=MAX_BOOKMARKS => Some(entry_of(key - 1)),
        _ => None,
    }
}

/// When the file was written, and the bar it had.
type Kept = (Option<SystemTime>, Option<Vec<Bookmark>>);

/// Follows a `config.toml`; without one there is no bar.
#[derive(Default)]
pub struct Follower {
    path: Option<PathBuf>,
    kept: Mutex<Kept>,
}

impl Follower {
    pub fn of(path: PathBuf) -> Follower {
        Follower {
            path: Some(path),
            kept: Mutex::default(),
        }
    }

    /// Whether the plugin is on in the file now, with or without its bar.
    pub fn tabs(&self) -> bool {
        let config = self.path.as_ref().and_then(|p| Config::load(p).ok());
        config.is_some_and(|c| c.is_enabled(PLUGIN_ID))
    }

    /// The bar now; the file is read only after it was written. A file that does not read keeps
    /// the last bar.
    pub fn look(&self) -> Option<Vec<Bookmark>> {
        let path = self.path.as_ref()?;
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let stamp = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if stamp != kept.0
            && let Ok(config) = Config::load(path)
        {
            *kept = (stamp, bar_of(&config));
        }
        kept.1.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(text: &str) -> Config {
        toml::from_str(text).unwrap()
    }

    #[test]
    fn the_bar_is_there_while_the_plugin_and_its_setting_are_on() {
        assert_eq!(bar_of(&config("")), None);
        let on = "[plugins.channel_tabs]\nenabled = true\n";
        assert_eq!(bar_of(&config(on)), Some(Vec::new()));
        assert_eq!(bar_of(&config(&format!("{on}bookmarkBar = false"))), None);
        let kept = bar_of(&config(&format!(
            "{on}bookmarks = [\"1/2/general\", \"no\", \"@me/3/Ann\"]"
        )));
        let names: Vec<String> = kept.unwrap().into_iter().map(|b| b.name).collect();
        assert_eq!(names, ["general", "Ann"]);
    }

    #[test]
    fn the_rules_are_read_whole() {
        use crate::theme::elements::Elements;
        let read = Elements::parse(&[css()], &std::collections::BTreeMap::new());
        assert!(read.problems.is_empty(), "{:?}", read.problems);
        assert_eq!(read.dark.rules.len(), 2);
    }

    #[test]
    fn a_written_file_changes_the_bar_and_a_broken_one_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let write = |text: &str, secs: u64| {
            std::fs::write(&path, text).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs))
                .unwrap();
        };
        assert_eq!(Follower::default().look(), None);
        let bar = Follower::of(path.clone());
        assert_eq!(bar.look(), None);
        let on = "[plugins.channel_tabs]\nenabled = true\nbookmarks = [\"1/2/a\"]\n";
        write(on, 1_000);
        assert_eq!(bar.look(), Some(bookmarks_of(["1/2/a"])));
        write("[plugins", 2_000);
        assert_eq!(bar.look(), Some(bookmarks_of(["1/2/a"])));
        write(&on.replace("1/2/a", "1/3/b"), 3_000);
        assert_eq!(bar.look(), Some(bookmarks_of(["1/3/b"])));
    }

    #[test]
    fn the_star_and_the_bookmark_say_what_is_on_screen() {
        let bar = bookmarks_of(["1/2/general", "@me/3/a very long name of a channel"]);
        let texts = |shown| -> Vec<String> {
            nodes(&bar, shown, 0)
                .iter()
                .flat_map(Node::texts)
                .map(str::to_owned)
                .collect()
        };
        assert_eq!(texts(None)[0], "\u{2606}");
        assert_eq!(texts(Some(9))[0], "\u{2606}");
        assert_eq!(texts(Some(3))[0], "\u{2605}");
        assert_eq!(texts(None)[1], "general");
        assert!(texts(None)[2].chars().count() <= LABEL);
        assert!(texts(None)[2].ends_with('\u{2026}'));
    }

    #[test]
    fn each_button_has_a_key_and_an_entry_of_its_own() {
        let bar = bookmarks_of(["1/2/a", "1/3/b"]);
        let nodes = nodes(&bar, None, 40);
        let keys: Vec<usize> = nodes
            .iter()
            .flat_map(Node::presses)
            .map(|p| p.key)
            .collect();
        assert_eq!(keys, [40, 41, 42]);
        assert_eq!(entry(0).as_deref(), Some(TOGGLE));
        assert_eq!(entry(1), Some(entry_of(0)));
        assert_eq!(entry(MAX_BOOKMARKS), Some(entry_of(MAX_BOOKMARKS - 1)));
        assert_eq!(entry(MAX_BOOKMARKS + 1), None);
    }
}
