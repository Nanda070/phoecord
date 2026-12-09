//! What the Plugins page remembers about plugins on this PC, in `plugins-page.toml` of the data
//! folder: the favourites (Vencord's star) and the plugins that were there at the last visit,
//! which is how "Show New" knows what was added since.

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
