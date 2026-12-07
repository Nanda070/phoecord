//! FontChanger: Discord's own fonts swapped for installed ones (ported plugin, 2.4.27).
//!
//! `mainFont` replaces `gg sans` and `ABC Ginto`, `monoFont` replaces `gg sans mono`: the name of
//! an installed font family, empty for Discord's own. The loader detours GPUI's
//! `TextSystem::resolve_font` and rewrites the family before its caches
//! (`phoecord_loader::hooks::font`, found by `phoecord_sigs::locate::resolve_font`); a family the
//! system cannot find falls back to its UI font. This plugin is the switch and reacts to no
//! traffic; a change needs a client restart.
//!
//! `[plugins.font_changer]`, off by default.

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Verdict};

const PLUGIN_ID: &str = "font_changer";

pub struct FontChanger {
    manifest: Manifest,
}

impl FontChanger {
    pub fn new() -> FontChanger {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "FontChanger",
            env!("CARGO_PKG_VERSION"),
            "Swap Discord's fonts for installed ones (Phoenix)",
        );
        m.authors = vec!["Cheterin Group".into()];
        FontChanger { manifest: m }
    }
}

impl Default for FontChanger {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for FontChanger {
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
        let p = FontChanger::new();
        assert_eq!(p.manifest().id, PLUGIN_ID);
        assert!(!p.wants(&EventKind::Dispatch {
            name: "MESSAGE_CREATE"
        }));
    }
}
