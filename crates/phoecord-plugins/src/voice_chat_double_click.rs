//! VoiceChatDoubleClick: a voice channel in the sidebar joins on a double click, not a single
//! one (Vencord: VoiceChatDoubleClick; the hook point is Sunbird's `double-click-voice-channel`,
//! github.com/sunbird-tools/sunbird, EUPL-1.2).
//!
//! Ported from Vencord `src/plugins/vcDoubleClick/index.ts` (GPL-3.0-or-later, Copyright (c)
//! 2022 Vendicated and contributors; authors Ven and D3SOX), whose idea is: two clicks on the
//! same channel within 500 ms join, one does not; and from Sunbird's plugin of the same name
//! (author BitokuSH, EUPL-1.2), which has the settings and the hook point. Vencord's own
//! exception (a click on the voice channel you are already in runs at once) is not kept: the
//! loader does not know your channel, and a join of the channel you are in does nothing. The
//! loader puts a detour over the function a sidebar voice channel click reaches
//! (`phoecord_loader::hooks::voice_join`, found by `phoecord_sigs::locate::voice_join`, Windows
//! x64): the first click on a channel is dropped, a second click on the same channel inside
//! `windowMs` joins. The decision is made in the loader on the click itself, so there is nothing
//! for the engine or the proxy to decide; this plugin is the switch and the settings, and
//! reacts to no traffic. A change needs a client restart. Vencord's invite change (an invite to
//! a voice channel does not auto-join) is not ported.
//!
//! `[plugins.voice_chat_double_click]`, off by default: `windowMs` (1 to 5000, default 500) and
//! `showHint` (a toast on an ignored single click, default off).

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Verdict};

const PLUGIN_ID: &str = "voice_chat_double_click";

pub struct VoiceChatDoubleClick {
    manifest: Manifest,
}

impl VoiceChatDoubleClick {
    pub fn new() -> VoiceChatDoubleClick {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "VoiceChatDoubleClick",
            env!("CARGO_PKG_VERSION"),
            "Join a voice channel with a double click instead of a single one (Phoenix)",
        );
        m.authors = vec!["Vendicated".into(), "D3SOX".into(), "BitokuSH".into()];
        m.vencord = Some("VoiceChatDoubleClick".into());
        VoiceChatDoubleClick { manifest: m }
    }
}

impl Default for VoiceChatDoubleClick {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for VoiceChatDoubleClick {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The loader decides on the click; nothing in the traffic changes.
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
        let p = VoiceChatDoubleClick::new();
        assert_eq!(p.manifest().id, PLUGIN_ID);
        assert_eq!(
            p.manifest().vencord.as_deref(),
            Some("VoiceChatDoubleClick")
        );
        assert!(!p.wants(&EventKind::Dispatch {
            name: "VOICE_STATE_UPDATE"
        }));
    }
}
