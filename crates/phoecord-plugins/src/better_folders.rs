//! BetterFolders: an open server folder shows its servers in a column of its own beside the server
//! list (Vencord: BetterFolders). Task 4.5.4.
//!
//! Adapted from Vencord `src/plugins/betterFolders/` (GPL-3.0-or-later, Copyright (c) 2023
//! Vendicated and contributors; authors juby, AutumnVN, Nuckyz): the settings with their names and
//! defaults, and when a folder is opened or closed by itself ([`Settings::toggles`]).
//!
//! Phoenix draws the list in native code: the loader draws the column
//! (`phoecord_loader::hooks::folder_column`, structural locators
//! `phoecord_sigs::locate::server_row` and `phoecord_sigs::locate::folder_switch`). This plugin is
//! the switch, its settings and the rules, and reacts to no traffic.
//!
//! Settings (`[plugins.better_folders]`, off by default), read when the client starts:
//!
//! - `sidebar` (on): the column. Off, only the rules below work.
//! - `closeAllFolders`, `closeAllHomeButton`, `closeOthers`, `closeServerFolder`, `forceOpen`
//!   (all off): when folders open and close by themselves.
//! - `keepIcons` (off): an open folder keeps its small server icons in the server list.
//! - `showFolderIcon` (1): whether the column shows the folder above its servers: 0 never, 1
//!   always, 2 with more than one folder open.
//!
//! Not ported: `sidebarAnim`, the column's slide. It opens at once.

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Val, Verdict};

pub const PLUGIN_ID: &str = "better_folders";

/// When the column shows a folder above its servers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FolderIcon {
    Never,
    #[default]
    Always,
    /// Only with more than one folder open.
    MoreThanOne,
}

impl FolderIcon {
    /// Whether it is shown with `open` folders open.
    pub fn shown(self, open: usize) -> bool {
        match self {
            FolderIcon::Never => false,
            FolderIcon::Always => true,
            FolderIcon::MoreThanOne => open > 1,
        }
    }
}

/// The plugin's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub sidebar: bool,
    pub close_all_folders: bool,
    pub close_all_home_button: bool,
    pub close_others: bool,
    pub close_server_folder: bool,
    pub force_open: bool,
    pub keep_icons: bool,
    pub show_folder_icon: FolderIcon,
}

impl Default for Settings {
    fn default() -> Self {
        Settings::read(|_| None)
    }
}

/// A folder of the server list, with the servers in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub id: u64,
    pub open: bool,
    pub servers: Vec<u64>,
}

/// What the rules go by: which folders were open and which server was on screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub open: Vec<u64>,
    /// `None` at home (direct messages, friends).
    pub server: Option<u64>,
}

impl Settings {
    /// The settings as `get` gives them by name, each missing or odd one its default.
    pub fn read(get: impl Fn(&str) -> Option<Val>) -> Settings {
        let on = |key: &str, default: bool| match get(key) {
            Some(Val::Bool(on)) => on,
            _ => default,
        };
        Settings {
            sidebar: on("sidebar", true),
            close_all_folders: on("closeAllFolders", false),
            close_all_home_button: on("closeAllHomeButton", false),
            close_others: on("closeOthers", false),
            close_server_folder: on("closeServerFolder", false),
            force_open: on("forceOpen", false),
            keep_icons: on("keepIcons", false),
            show_folder_icon: match get("showFolderIcon") {
                Some(Val::Int(0)) => FolderIcon::Never,
                Some(Val::Int(2)) => FolderIcon::MoreThanOne,
                _ => FolderIcon::Always,
            },
        }
    }

    /// Whether any setting opens or closes folders by itself.
    pub fn has_rules(&self) -> bool {
        self.close_all_folders
            || self.close_all_home_button
            || self.close_others
            || self.close_server_folder
            || self.force_open
    }

    /// The folders to open or close, now that `server` is on screen and `folders` are as they are,
    /// when the list was last seen as `before` (`None`: never, as when the client starts).
    pub fn toggles(
        &self,
        before: Option<&Seen>,
        server: Option<u64>,
        folders: &[Folder],
    ) -> Vec<u64> {
        let was: Vec<u64> = folders.iter().filter(|f| f.open).map(|f| f.id).collect();
        let mut open = was.clone();
        let mut opened = before.and_then(|before| {
            let new = |id: &&u64| !before.open.contains(id);
            was.iter().find(new).copied()
        });
        if server != before.and_then(|before| before.server) {
            let home = server.map(|server| folders.iter().find(|f| f.servers.contains(&server)));
            match home {
                Some(Some(folder)) if folder.open => {
                    if self.close_server_folder {
                        open.retain(|&id| id != folder.id);
                    }
                }
                Some(Some(folder)) => {
                    if self.force_open {
                        open.push(folder.id);
                        opened = Some(folder.id);
                    }
                }
                Some(None) if self.close_all_folders => open.clear(),
                None if self.close_all_folders || self.close_all_home_button => open.clear(),
                _ => {}
            }
        }
        if let Some(opened) = opened.filter(|id| self.close_others && open.contains(id)) {
            open.retain(|&id| id == opened);
        }
        folders
            .iter()
            .filter(|f| f.open != open.contains(&f.id))
            .map(|f| f.id)
            .collect()
    }
}

pub struct BetterFolders {
    manifest: Manifest,
}

impl BetterFolders {
    pub fn new() -> BetterFolders {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "BetterFolders",
            env!("CARGO_PKG_VERSION"),
            "An open server folder in a column of its own beside the server list (Phoenix)",
        );
        m.layers = vec![phoecord_core::Layer::Ui];
        m.authors = vec!["juby".into(), "AutumnVN".into(), "Nuckyz".into()];
        m.vencord = Some("BetterFolders".into());
        BetterFolders { manifest: m }
    }
}

impl Default for BetterFolders {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for BetterFolders {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The loader draws the column; nothing in the traffic changes.
    fn wants(&self, _: &EventKind) -> bool {
        false
    }

    fn on_event(&self, _: &mut dyn Host, _: Event<'_>) -> Verdict {
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Folders 1 (servers 11, 12) and 2 (server 21), the ones in `open` open.
    fn folders(open: &[u64]) -> Vec<Folder> {
        [(1, vec![11, 12]), (2, vec![21])]
            .into_iter()
            .map(|(id, servers)| Folder {
                id,
                open: open.contains(&id),
                servers,
            })
            .collect()
    }

    fn seen(open: &[u64], server: Option<u64>) -> Seen {
        Seen {
            open: open.to_vec(),
            server,
        }
    }

    #[test]
    fn the_settings_are_vencords_with_its_defaults() {
        let plugin = BetterFolders::new();
        assert_eq!(plugin.manifest().id, PLUGIN_ID);
        assert!(!plugin.wants(&EventKind::Dispatch { name: "READY" }));
        let specs = crate::settings::specs(PLUGIN_ID);
        let default = |key: &str| {
            specs
                .iter()
                .find(|spec| spec.key == key)
                .map(|spec| spec.default.clone())
        };
        assert_eq!(specs.len(), 8);
        assert_eq!(Settings::read(default), Settings::default());
        let own = Settings::default();
        assert!(own.sidebar && !own.has_rules() && !own.keep_icons);
        assert_eq!(own.show_folder_icon, FolderIcon::Always);
    }

    #[test]
    fn the_folder_is_shown_never_always_or_with_more_than_one() {
        let of = |value| {
            Settings::read(|key| (key == "showFolderIcon").then_some(Val::Int(value)))
                .show_folder_icon
        };
        assert_eq!([1, 2].map(|open| of(0).shown(open)), [false, false]);
        assert_eq!([1, 2].map(|open| of(1).shown(open)), [true, true]);
        assert_eq!([1, 2].map(|open| of(2).shown(open)), [false, true]);
    }

    #[test]
    fn with_every_rule_off_nothing_opens_or_closes() {
        let s = Settings::default();
        let before = seen(&[1], Some(11));
        assert!(s.toggles(Some(&before), None, &folders(&[1, 2])).is_empty());
        assert!(s.toggles(None, Some(21), &folders(&[1])).is_empty());
    }

    #[test]
    fn opening_a_folder_closes_the_others() {
        let s = Settings {
            close_others: true,
            ..Settings::default()
        };
        let before = seen(&[1], None);
        assert_eq!(s.toggles(Some(&before), None, &folders(&[1, 2])), [1]);
        // Closing one leaves the rest, and what was open at the start stays.
        let before = seen(&[1, 2], None);
        assert!(s.toggles(Some(&before), None, &folders(&[2])).is_empty());
        assert!(s.toggles(None, None, &folders(&[1, 2])).is_empty());
    }

    #[test]
    fn a_server_opens_its_folder_and_only_that_one() {
        let mut s = Settings {
            force_open: true,
            ..Settings::default()
        };
        let before = seen(&[1], Some(11));
        assert_eq!(s.toggles(Some(&before), Some(21), &folders(&[1])), [2]);
        // Its folder closed by hand, with the server still on screen, stays closed.
        let before = seen(&[2], Some(21));
        assert!(s.toggles(Some(&before), Some(21), &folders(&[])).is_empty());
        s.close_others = true;
        let before = seen(&[1], Some(11));
        assert_eq!(s.toggles(Some(&before), Some(21), &folders(&[1])), [1, 2]);
    }

    #[test]
    fn a_server_closes_its_folder() {
        let s = Settings {
            close_server_folder: true,
            force_open: true,
            ..Settings::default()
        };
        let before = seen(&[1, 2], None);
        assert_eq!(s.toggles(Some(&before), Some(12), &folders(&[1, 2])), [1]);
        // As in Vencord: a closed one opens, and does not close again.
        assert_eq!(s.toggles(Some(&before), Some(12), &folders(&[2])), [1]);
    }

    #[test]
    fn a_loose_server_and_home_close_all() {
        let all = Settings {
            close_all_folders: true,
            ..Settings::default()
        };
        let home = Settings {
            close_all_home_button: true,
            ..Settings::default()
        };
        let before = seen(&[1, 2], Some(11));
        let to = |s: &Settings, server| s.toggles(Some(&before), server, &folders(&[1, 2]));
        assert_eq!(to(&all, Some(99)), [1, 2]);
        assert_eq!(to(&all, None), [1, 2]);
        assert!(to(&all, Some(21)).is_empty());
        assert!(to(&home, Some(99)).is_empty());
        assert_eq!(to(&home, None), [1, 2]);
    }
}
