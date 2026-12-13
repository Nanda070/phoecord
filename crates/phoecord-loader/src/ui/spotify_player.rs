//! SpotifyControls' card (task 2.3.17) as plain data: the table in `config.toml` and how wide the
//! progress bar is drawn. The hook that draws it is [`crate::hooks::spotify_player`].
//!
//! ```toml
//! [plugins.spotify_controls]
//! enabled = true
//! ```

use phoecord_transport::config::Config;

/// The table in `config.toml`.
pub const ID: &str = "spotify_controls";

/// Whether the card is wanted: the table is enabled.
pub fn wanted(config: &Config) -> bool {
    config.is_enabled(ID)
}

/// How many pixels of a bar `full` pixels wide are filled `position` seconds into a track of
/// `length` seconds. An empty track fills nothing; a position past the end fills all of it.
pub fn filled(position: u64, length: u64, full: f32) -> f32 {
    if length == 0 {
        return 0.0;
    }
    (position.min(length) as f32 / length as f32) * full
}

/// `text` cut to fit `width` pixels at `size` pixels a letter, ending in `…` when it was cut
/// (GPUI's text has no ellipsis of its own here, and a long title would otherwise wrap and push
/// the card's rows). Counted in letters at an average width, so a wide script may still run a
/// little over: the line's block clips that.
pub fn ellipsize(text: &str, width: f32, size: f32) -> String {
    let fits = ((width / (size * 0.56)).floor() as usize).max(1);
    if text.chars().count() <= fits {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(fits.saturating_sub(1)).collect();
    let kept = cut.trim_end().len();
    cut.truncate(kept);
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_line_is_cut_with_an_ellipsis_and_a_short_one_is_left() {
        assert_eq!(ellipsize("short", 280.0, 14.0), "short");
        let cut = ellipsize(
            "ERROR: Soul Not Found (FNAF: Secret of the Mimic)",
            200.0,
            14.0,
        );
        assert!(cut.ends_with('…'), "{cut}");
        assert!(cut.chars().count() <= 25, "{cut}");
        assert_eq!(ellipsize("ééééé", 1.0, 14.0), "…");
    }

    #[test]
    fn the_bar_fills_with_the_position() {
        assert_eq!(filled(0, 200, 100.0), 0.0);
        assert_eq!(filled(50, 200, 100.0), 25.0);
        assert_eq!(filled(200, 200, 100.0), 100.0);
    }

    #[test]
    fn a_position_past_the_end_or_an_empty_track_stays_inside_the_bar() {
        assert_eq!(filled(900, 200, 100.0), 100.0);
        assert_eq!(filled(5, 0, 100.0), 0.0);
    }

    #[test]
    fn it_is_wanted_only_when_enabled() {
        assert!(!wanted(&Config::default()));
    }
}
