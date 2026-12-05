//! BetterFolders: server folders kept apart from the loose servers (Vencord: BetterFolders).
//!
//! Adapted from Vencord `src/plugins/betterFolders/index.tsx` (GPL-3.0-or-later, Copyright (c)
//! 2022 Vendicated and contributors; authors juby, AutumnVN, Nuckyz). Vencord shows the servers
//! of open folders in a second sidebar of their own, beside the server list.
//!
//! Phoenix draws one rail and PhoeCord cannot add a second one, so the part kept is the folders
//! set apart: the loader (task 2.3.19) shows every folder at the top of the rail, above the loose
//! servers, each keeping its place among the folders, its servers and whether it is open
//! ([`order`]). The servers' own order and the account's saved order are not changed. Not
//! ported: the second sidebar, closing the other folders when one opens, and the rest of
//! Vencord's settings, which act on that sidebar. No settings.

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Verdict};

const PLUGIN_ID: &str = "better_folders";

/// What one rail entry is, as far as the order goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Folder,
    Server,
}

/// The rail's entries in their new order, as indexes into `entries`: folders first, each group
/// in the client's order. `None` when nothing moves.
pub fn order(entries: &[Entry]) -> Option<Vec<usize>> {
    let folders = (0..entries.len()).filter(|&i| entries[i] == Entry::Folder);
    let servers = (0..entries.len()).filter(|&i| entries[i] != Entry::Folder);
    let out: Vec<usize> = folders.chain(servers).collect();
    (out.iter().enumerate().any(|(i, &j)| i != j)).then_some(out)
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
            "Server folders at the top of the server list",
        );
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

    /// All of it is the loader's rail hook: no traffic.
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
    use Entry::{Folder as F, Server as S};

    #[test]
    fn folders_go_first_and_each_group_keeps_its_order() {
        assert_eq!(order(&[S, F, S, F]), Some(vec![1, 3, 0, 2]));
        assert_eq!(order(&[F, S, S]), None, "already first");
        assert_eq!(order(&[S, S]), None);
        assert_eq!(order(&[]), None);
    }

    #[test]
    fn it_wants_no_traffic() {
        let p = BetterFolders::new();
        assert!(!p.wants(&EventKind::Dispatch { name: "READY" }));
        assert_eq!(p.manifest().vencord.as_deref(), Some("BetterFolders"));
    }
}
