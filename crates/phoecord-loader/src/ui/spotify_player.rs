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

/// The pieces of `secs` as a player writes a time, drawn side by side with no gap: `2:13`, or
/// `1:02:13` from an hour on (Vencord's). Each piece is one of the fixed strings of
/// [`crate::ui::call_timer`].
pub fn clock(secs: u64) -> Vec<&'static str> {
    use crate::ui::call_timer::{padded, plain};
    let (hours, minutes, seconds) = (secs / 3600, secs / 60 % 60, secs % 60);
    if hours > 0 {
        vec![plain(hours), ":", padded(minutes), ":", padded(seconds)]
    } else {
        vec![plain(minutes), ":", padded(seconds)]
    }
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
    fn a_time_is_short_and_compact() {
        assert_eq!(clock(133).concat(), "2:13");
        assert_eq!(clock(291).concat(), "4:51");
        assert_eq!(clock(5).concat(), "0:05");
        assert_eq!(clock(3725).concat(), "1:02:05");
    }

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
