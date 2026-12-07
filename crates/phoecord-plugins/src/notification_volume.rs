//! NotificationVolume: the app's own sounds (notification, call, UI) play quieter (ported
//! plugin, 2.4.27).
//!
//! `volume` (0 to 100 percent, default 50). Phoenix plays those sounds through one function that
//! takes the volume as an argument; the loader puts a shim over its entry that multiplies the
//! volume by this factor (`phoecord_loader::hooks::sound_volume`, found by
//! `phoecord_sigs::locate::sounds`). Voice, video and the media engine's sounds keep their level.
//! This plugin is the switch and reacts to no traffic; a change needs a client restart.
//!
//! `[plugins.notification_volume]`, off by default.

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Verdict};

const PLUGIN_ID: &str = "notification_volume";

pub struct NotificationVolume {
    manifest: Manifest,
}

impl NotificationVolume {
    pub fn new() -> NotificationVolume {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "NotificationVolume",
            env!("CARGO_PKG_VERSION"),
            "Play notification, call and other app sounds quieter (Phoenix)",
        );
        m.authors = vec!["Cheterin Group".into()];
        NotificationVolume { manifest: m }
    }
}

impl Default for NotificationVolume {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for NotificationVolume {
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
        let p = NotificationVolume::new();
        assert_eq!(p.manifest().id, PLUGIN_ID);
        assert!(!p.wants(&EventKind::Dispatch {
            name: "MESSAGE_CREATE"
        }));
    }
}
