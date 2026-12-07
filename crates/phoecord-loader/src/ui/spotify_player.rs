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

#[cfg(test)]
mod tests {
    use super::*;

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
