//! What the Plugins page remembers about plugins on this PC, in `plugins-page.toml` of the data
//! folder: the favourites (Vencord's star) and the plugins that were there at the last visit,
//! which is how "Show New" knows what was added since, and what came with a recent release.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The file's name in the data folder.
pub const FILE: &str = "plugins-page.toml";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marks {
    pub favorites: BTreeSet<String>,
    /// The ids there were at the last visit; empty before the first one.
    pub seen: BTreeSet<String>,
    /// The chat bar buttons switched off ([`super::chat_buttons::id`]).
    pub hidden_buttons: BTreeSet<String>,
}

/// The PhoeCord version each plugin first shipped in, for the plugins added since 1.2.0. A
/// version above the running one is a plugin merged but not released yet. A plugin added to the
/// registry gets its line here; one that has none is "new" only by the visit rule of
/// [`Marks::visit`].
pub const SHIPPED: &[(&str, &str)] = &[
    ("greet_sticker_picker", "1.2.0"),
    ("irc_colors", "1.2.0"),
    ("mention_avatars", "1.2.0"),
    ("no_system_badge", "1.2.0"),
    ("sticker_paste", "1.3.6"),
    ("better_upload_button", "1.3.7"),
    ("ignore_calls", "1.3.7"),
    ("stream_codec_selector", "1.3.7"),
    ("super_reaction_tweaks", "1.3.9"),
];

/// The releases the "New" filter looks back over: the running one and the two before it.
const RECENT_RELEASES: usize = 3;

/// Every release from 1.2.0 on, oldest first; the running version need not be in it yet.
const RELEASES: &[&str] = &[
    "1.2.0", "1.3.0", "1.3.1", "1.3.2", "1.3.3", "1.3.4", "1.3.5", "1.3.6", "1.3.7",
];

fn parse(version: &str) -> Option<(u32, u32, u32)> {
    let mut parts = version.split('.').map(|p| p.parse::<u32>().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

/// The ids among `ids` that first shipped in one of the last [`RECENT_RELEASES`] releases up to
/// `current` (or in a release after it), by [`SHIPPED`]. Unlike [`Marks::visit`] this does not
/// depend on what was seen, so such a plugin stays "new" over any number of visits.
pub fn shipped_recently<'a>(
    ids: impl IntoIterator<Item = &'a str>,
    current: &str,
) -> BTreeSet<String> {
    let Some(current) = parse(current) else {
        return BTreeSet::new();
    };
    let mut releases: Vec<_> = RELEASES.iter().filter_map(|v| parse(v)).collect();
    releases.push(current);
    releases.sort();
    releases.dedup();
    let threshold = releases[releases.len().saturating_sub(RECENT_RELEASES)..][0];
    ids.into_iter()
        .filter(|id| {
            SHIPPED
                .iter()
                .find(|(shipped, _)| shipped == id)
                .and_then(|(_, v)| parse(v))
                .is_some_and(|v| v >= threshold)
        })
        .map(str::to_string)
        .collect()
}

pub fn path(data: &Path) -> PathBuf {
    data.join(FILE)
}

impl Marks {
    /// The marks in `path`; none for a file that is not there or does not read.
    pub fn load(path: &Path) -> Marks {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string(self).map_err(std::io::Error::other)?;
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(path, text)
    }

    /// A visit to the page that shows the plugins `ids`: those not seen before, which are then
    /// seen. The first visit has none, since every plugin would be.
    pub fn visit<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
        let now: BTreeSet<String> = ids.into_iter().map(str::to_string).collect();
        let new = if self.seen.is_empty() {
            BTreeSet::new()
        } else {
            now.difference(&self.seen).cloned().collect()
        };
        self.seen.extend(now);
        new
    }

    /// Makes `id` a favourite, or no longer one.
    pub fn toggle(&mut self, id: &str) {
        if !self.favorites.remove(id) {
            self.favorites.insert(id.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_is_what_the_last_visit_did_not_have() {
        let mut marks = Marks::default();
        assert!(marks.visit(["a", "b"]).is_empty(), "the first visit");
        assert!(marks.visit(["a", "b"]).is_empty());
        assert_eq!(
            marks.visit(["a", "b", "c"]).into_iter().collect::<Vec<_>>(),
            ["c"]
        );
        assert!(
            marks.visit(["a", "c"]).is_empty(),
            "removed, then nothing new"
        );
        assert!(marks.visit(["b"]).is_empty(), "back is not new");
    }

    #[test]
    fn recent_releases_stay_new_over_visits() {
        let ids = [
            "mention_avatars",
            "sticker_paste",
            "better_upload_button",
            "clear_urls",
        ];
        let new = |current| {
            shipped_recently(ids, current)
                .into_iter()
                .collect::<Vec<_>>()
        };
        // The three last releases and what is not out yet; 1.2.0 is too old.
        assert_eq!(new("1.3.6"), ["better_upload_button", "sticker_paste"]);
        assert_eq!(new("1.3.6"), new("1.3.6"), "the same on every visit");
        // 1.3.7 is out and not in RELEASES yet: it is the newest of the three.
        assert_eq!(new("1.3.7"), ["better_upload_button", "sticker_paste"]);
        assert_eq!(
            new("1.3.8"),
            ["better_upload_button", "sticker_paste"],
            "RELEASES has gaps"
        );
        assert!(new("garbage").is_empty());
    }

    #[test]
    fn old_seen_list_is_read_and_does_not_hide_a_recent_plugin() {
        let old: Marks =
            toml::from_str("seen = [\"sticker_paste\", \"clear_urls\"]\nfavorites = [\"x\"]")
                .unwrap();
        assert_eq!(old.seen.len(), 2);
        let mut marks = old;
        let mut new = marks.visit(["sticker_paste", "clear_urls"]);
        assert!(new.is_empty(), "the visit rule has nothing");
        new.extend(shipped_recently(["sticker_paste", "clear_urls"], "1.3.6"));
        assert_eq!(new.into_iter().collect::<Vec<_>>(), ["sticker_paste"]);
    }

    #[test]
    fn shipped_table_is_in_order_of_known_versions() {
        for (_, v) in SHIPPED {
            assert!(parse(v).is_some(), "{v}");
        }
    }

    #[test]
    fn favourites_toggle_and_survive_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = path(&dir.path().join("data"));
        assert_eq!(Marks::load(&path), Marks::default());
        let mut marks = Marks::default();
        marks.toggle("clear_urls");
        marks.toggle("no_track");
        marks.toggle("no_track");
        marks.save(&path).unwrap();
        let read = Marks::load(&path);
        assert_eq!(
            read.favorites.into_iter().collect::<Vec<_>>(),
            ["clear_urls"]
        );
    }
}
