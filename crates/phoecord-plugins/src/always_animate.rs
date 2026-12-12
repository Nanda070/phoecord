//! AlwaysAnimate: animate what can be animated (Vencord: AlwaysAnimate).
//!
//! Ported from Vencord `src/plugins/alwaysAnimate/index.ts` (GPL-3.0-or-later, Copyright (c) 2023
//! Vendicated and contributors; author FieryFlames). Vencord makes every `canAnimate` of the
//! client true, so animated avatars, server icons and banners move without a hover, and also
//! animates status emojis, the server banner of discovery, gradient role colours and nameplates.
//!
//! Here (task P.46) the work is the loader's, with this plugin on at start (a change needs a
//! client restart); nothing in the traffic changes and the account's settings are never written:
//!
//! - the picture URL hook (`hooks::cdn`) passes the avatar, user banner, group chat icon and
//!   server icon builders a copy of their options with animation allowed, and the server banner
//!   builder its `animated` argument set, so the client asks for the animated picture (`.gif`, or
//!   WebP with `animated=true`) of an animated hash wherever it draws one;
//! - four client patches (`hooks::tweaks`, located by `phoecord_sigs::locate::animate`): the
//!   getters of the account's `animate_emoji`, `gif_auto_play` and `animate_stickers` settings
//!   answer "animate" (true, and "always animate" for stickers), so animated emojis, GIFs and
//!   stickers move whatever the account says, while the settings page and what the client saves
//!   keep the account's values; and the views' reader of Game Mode's and reduced motion's
//!   overrides answers "no override", so Game Mode ("This is temporarily off while Game Mode is
//!   active") no longer turns them off; Game Mode's other effects stay.
//!
//! Each part turns off alone, logged, when its locator misses on a build. Not ported: status
//! emojis, gradient role colours, nameplates and profile effects (no hook on them yet), and what
//! animates only under the pointer when the client decides it in the element itself (not read).
//! Vencord's plugin has no settings, nor has this one.

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Verdict};

const PLUGIN_ID: &str = "always_animate";

pub struct AlwaysAnimate {
    manifest: Manifest,
}

impl AlwaysAnimate {
    pub fn new() -> AlwaysAnimate {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "AlwaysAnimate",
            env!("CARGO_PKG_VERSION"),
            "Animates anything that can be animated",
        );
        m.authors = vec!["FieryFlames".into()];
        m.vencord = Some("AlwaysAnimate".into());
        AlwaysAnimate { manifest: m }
    }
}

impl Default for AlwaysAnimate {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for AlwaysAnimate {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The loader's picture URL hook does the work; nothing in the traffic changes.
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
    fn it_reacts_to_nothing() {
        let p = AlwaysAnimate::new();
        assert_eq!(p.manifest().id, PLUGIN_ID);
        assert!(!p.wants(&EventKind::Dispatch { name: "READY" }));
    }
}
