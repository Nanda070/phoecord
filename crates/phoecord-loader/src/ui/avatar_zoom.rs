//! UnlockedAvatarZoom (P.56, Vencord: UnlockedAvatarZoom, by nakoyasha, GPL-3.0-or-later), the
//! pure parts: a higher maximum for the avatar crop window's zoom slider.
//!
//! Phoenix builds the slider with its generic range constructor (`xmm1` = min, `xmm2` = max,
//! `xmm3` = value), loading `1.0` and `2.0` from shared literals just before the call
//! ([`crate::found::AvatarCropZoom`]). The literal `2.0` is used by many other places, so it is
//! never changed: as for VolumeBooster ([`crate::ui::voice`]), the hook (`hooks::volume`) points
//! the `movss xmm2` at a value of PhoeCord's own.
//!
//! ```toml
//! [plugins.unlocked_avatar_zoom]
//! enabled = true
//! zoomMultiplier = 4   # 2 to 16: the slider's highest zoom
//! ```
//!
//! **Not checked live.** Found from probe v6's bytes (buslan, 2026-12-09, phoecord-recon
//! `re-2-3-18-viewer-2498-2026-12-08.md` §7); whether the crop clamps the zoom again further down
//! (the picture uploaded) is not established.

use phoecord_transport::config::Config;

/// The plugin's table in `config.toml`.
pub const ID: &str = "unlocked_avatar_zoom";
/// The setting Vencord calls the same.
pub const SETTING: &str = "zoomMultiplier";
/// The slider's own minimum and maximum on Phoenix 0.1.0.2498.
pub const NATIVE_MIN: f32 = 1.0;
pub const NATIVE_MAX: f32 = 2.0;
/// Vencord's default and range (`makeRange(2, 16)`).
pub const DEFAULT_ZOOM: f64 = 4.0;
pub const MAX_ZOOM: f64 = 16.0;

/// `movss xmm1, [rip+disp32]`: the minimum's load, right before the maximum's.
pub const MIN_LOAD: [u8; 4] = [0xF3, 0x0F, 0x10, 0x0D];
/// `movss xmm2, [rip+disp32]`: the maximum's load, the one patched.
pub const MAX_LOAD: [u8; 4] = [0xF3, 0x0F, 0x10, 0x15];

/// The highest zoom the user asked for: `None` unless the plugin is on and it would be above the
/// client's own.
pub fn max_zoom(cfg: &Config) -> Option<f32> {
    if !cfg.is_enabled(ID) {
        return None;
    }
    let zoom = cfg
        .plugins
        .get(ID)
        .and_then(|t| t.get(SETTING))
        .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)))
        .filter(|z| z.is_finite())
        .unwrap_or(DEFAULT_ZOOM)
        .clamp(f64::from(NATIVE_MAX), MAX_ZOOM) as f32;
    (zoom > NATIVE_MAX).then_some(zoom)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(zoom: Option<&str>, enabled: bool) -> Config {
        let mut text = format!("[plugins.unlocked_avatar_zoom]\nenabled = {enabled}\n");
        if let Some(z) = zoom {
            text.push_str(&format!("zoomMultiplier = {z}\n"));
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        std::fs::write(&file, text).unwrap();
        Config::load(&file).unwrap()
    }

    #[test]
    fn off_until_enabled_then_vencords_default() {
        assert_eq!(max_zoom(&Config::default()), None);
        assert_eq!(max_zoom(&config(Some("8"), false)), None);
        assert_eq!(max_zoom(&config(None, true)), Some(4.0));
    }

    #[test]
    fn the_zoom_is_bounded_like_vencords_slider() {
        assert_eq!(max_zoom(&config(Some("8"), true)), Some(8.0));
        assert_eq!(max_zoom(&config(Some("2.5"), true)), Some(2.5));
        assert_eq!(max_zoom(&config(Some("100"), true)), Some(16.0));
        // Nothing to lift.
        assert_eq!(max_zoom(&config(Some("2"), true)), None);
        assert_eq!(max_zoom(&config(Some("-3"), true)), None);
        // Not a number: the default.
        assert_eq!(max_zoom(&config(Some("\"far\""), true)), Some(4.0));
        assert_eq!(max_zoom(&config(Some("nan"), true)), Some(4.0));
    }
}
