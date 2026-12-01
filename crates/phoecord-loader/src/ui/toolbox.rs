//! The PhoeCord toolbox in Phoenix's title bar (task 2.3.23; Vencord: VencordToolbox, which
//! Vendicated and contributors, GPL-3.0-or-later, draw as a button with a menu), as plain data.
//! The hook that draws it is [`crate::hooks::toolbox`].
//!
//! A switch named "PhoeCord"; while it is on, the switches of the listed plugins are under it.
//!
//! ```toml
//! [plugins.toolbox]
//! enabled = true
//! plugins = ["silent_typing", "no_track"]
//! top = 4      # pixels from the window's top
//! right = 160  # pixels from its right edge
//! ```

use super::account;
use super::settings_view::{Action, Item};
use phoecord_transport::config::Config;

/// The table in `config.toml`.
pub const ID: &str = "toolbox";
/// The name on the switch that opens the toolbox.
pub const TITLE: &str = "PhoeCord";
/// Where it sits without `top` and `right`: near the top, left of the window's own buttons.
pub const TOP: f32 = 4.0;
pub const RIGHT: f32 = 160.0;
/// The farthest from an edge the config can put it, in pixels.
const FARTHEST: f64 = 4000.0;

/// What the user asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Toolbox {
    pub plugins: Vec<String>,
    pub top: f32,
    pub right: f32,
}

/// The toolbox of `config`; `None` unless the table is enabled and lists a plugin.
pub fn wanted(config: &Config) -> Option<Toolbox> {
    if !config.is_enabled(ID) {
        return None;
    }
    let plugins = account::listed(config, ID);
    if plugins.is_empty() {
        return None;
    }
    let table = config.plugins.get(ID);
    let pixels = |key: &str, default: f32| {
        table
            .and_then(|t| t.get(key))
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
            .filter(|n| (0.0..=FARTHEST).contains(n))
            .map_or(default, |n| n as f32)
    };
    Some(Toolbox {
        plugins,
        top: pixels("top", TOP),
        right: pixels("right", RIGHT),
    })
}

/// What the toolbox shows: its own switch and, while it is `open`, the switches of `plugins`
/// taken from the settings page's `page`.
pub fn items(page: &[Item], plugins: &[String], open: bool) -> Vec<Item> {
    let mut out = vec![Item::Switch {
        label: TITLE.into(),
        on: open,
        action: Action::Toolbox,
    }];
    if open {
        out.extend(account::toggles(page, plugins));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(text: &str) -> Config {
        toml::from_str(text).unwrap()
    }

    #[test]
    fn it_is_wanted_only_when_enabled_with_a_plugin() {
        assert_eq!(wanted(&Config::default()), None);
        assert_eq!(
            wanted(&config("[plugins.toolbox]\nplugins = [\"a\"]")),
            None
        );
        assert_eq!(wanted(&config("[plugins.toolbox]\nenabled = true")), None);
        let got = wanted(&config(
            "[plugins.toolbox]\nenabled = true\nplugins = [\"a\", \"a\", \"b\"]",
        ))
        .unwrap();
        assert_eq!(got.plugins, ["a", "b"]);
        assert_eq!((got.top, got.right), (TOP, RIGHT));
    }

    #[test]
    fn the_place_is_the_configs_when_it_makes_sense() {
        let at = |extra: &str| {
            let text = format!("[plugins.toolbox]\nenabled = true\nplugins = [\"a\"]\n{extra}");
            let got = wanted(&config(&text)).unwrap();
            (got.top, got.right)
        };
        assert_eq!(at("top = 0\nright = 12.5"), (0.0, 12.5));
        assert_eq!(at("top = -1\nright = 100000"), (TOP, RIGHT));
        assert_eq!(at("top = \"1\"\nright = nan"), (TOP, RIGHT));
    }

    #[test]
    fn the_plugins_show_only_while_open() {
        let enable = |plugin: &str| Item::Switch {
            label: plugin.into(),
            on: true,
            action: Action::Enable {
                plugin: plugin.into(),
            },
        };
        let page = [enable("a"), enable("b")];
        let ids = ["b".to_string()];
        let closed = items(&page, &ids, false);
        assert_eq!(closed.len(), 1);
        assert!(matches!(
            &closed[0],
            Item::Switch { on: false, action: Action::Toolbox, label } if label == TITLE
        ));
        assert_eq!(items(&page, &ids, true)[1..], [enable("b")]);
    }
}
