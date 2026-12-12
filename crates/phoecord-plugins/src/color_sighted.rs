//! ColorSighted: the status marks are all round (Vencord: ColorSighted).
//!
//! Ported from Vencord `src/plugins/colorSighted/index.ts` (GPL-3.0-or-later, Copyright (c)
//! 2023 Vendicated and contributors; author lewisakura). Vencord swaps the web client's idle,
//! do-not-disturb, streaming and offline avatar masks for the online one (and keeps the colours),
//! so the status marks lose the colourblind-friendly shapes "just like 2015-2017 Discord".
//!
//! On Phoenix the avatar's status mark (`mana_gpui::components::avatar_status`) takes its shape
//! from one geometry function keyed by the status. The loader makes that function see every
//! status as online, found by the structural locators (`phoecord_sigs::locate::color_sighted`,
//! `phoecord_loader::hooks::tweaks`); the colours are chosen elsewhere and stay. It reaches every
//! place the client draws a mark with that component, which includes the member list, the
//! DM list, friends, the account panel and the Accessibility page's preview. This plugin is the
//! switch and reacts to no traffic.
//!
//! No settings (`[plugins.color_sighted]`, off by default), as in Vencord. Read when the client
//! starts: turning it on or off needs a client restart.
//!
//! Left out: Vencord's second patch (the mobile mark, always "online"); the phone shape of a
//! mobile status does not come from that function on Phoenix and is left as the client draws it.
//! Not checked live on a build after 2.0.101321 (task 2.5.1).

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Verdict};

const PLUGIN_ID: &str = "color_sighted";

pub struct ColorSighted {
    manifest: Manifest,
}

impl ColorSighted {
    pub fn new() -> ColorSighted {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "ColorSighted",
            env!("CARGO_PKG_VERSION"),
            "Removes the colourblind-friendly shapes from status marks (Phoenix)",
        );
        m.authors = vec!["lewisakura".into()];
        m.vencord = Some("ColorSighted".into());
        ColorSighted { manifest: m }
    }
}

impl Default for ColorSighted {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for ColorSighted {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The loader patches the client; nothing in the traffic changes.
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

    #[test]
    fn it_is_a_switch_only() {
        let p = ColorSighted::new();
        assert_eq!(p.manifest().id, PLUGIN_ID);
        assert_eq!(p.manifest().vencord.as_deref(), Some("ColorSighted"));
        assert!(!p.wants(&EventKind::Dispatch { name: "READY" }));
        assert!(!p.wants(&EventKind::Send { op: 2 }));
    }
}
