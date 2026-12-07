//! SpotifyControls: the Spotify track you are listening to, as a player above the account panel
//! (Vencord: SpotifyControls).
//!
//! Vencord draws a player with the cover, the title, the artists, a progress bar and
//! previous / pause / next buttons. This plugin only knows *what is playing*: it reads your own
//! Spotify activity from the gateway (`PRESENCE_UPDATE` of your user, and the sessions of
//! `SESSIONS_REPLACE`) and keeps the track in a note ([`shared_player`]) that a UI hook in the
//! same process draws (Phoenix, [`phoecord_loader`'s `hooks::spotify_player`]). The progress is
//! computed from the activity's timestamps, so nothing is polled.
//!
//! **No buttons.** Controlling the player needs Spotify's own API with a bearer token, and
//! [`Host::fetch_with`] refuses an `Authorization` header (and a UI click has no way to reach a
//! plugin yet), so the buttons wait for a Plugin API change (the owner's call).
//!
//! Only this client's user counts: an activity in someone else's `PRESENCE_UPDATE` is ignored.
//! Through the proxy nothing reads the note.

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Val, Verdict};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

const PLUGIN_ID: &str = "spotify_controls";
/// How long after a track's end its card stays while no new activity came, in milliseconds
/// (the next track's presence arrives a moment late).
const GRACE_MS: u64 = 5_000;

/// What is playing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub title: String,
    /// The artists, `Artist A, Artist B`.
    pub artists: String,
    /// The album's name, when the activity names it.
    pub album: Option<String>,
    /// The cover, an `https` link on Spotify's image host; `None` without one.
    pub cover: Option<String>,
    /// Unix milliseconds.
    pub start_ms: u64,
    pub end_ms: u64,
}

impl Track {
    /// The track's length in whole seconds.
    pub fn length_secs(&self) -> u64 {
        self.end_ms.saturating_sub(self.start_ms) / 1000
    }

    /// How far into the track it is at `now_ms` (unix milliseconds), in whole seconds, never past
    /// its length.
    pub fn position_secs(&self, now_ms: u64) -> u64 {
        (now_ms.saturating_sub(self.start_ms) / 1000).min(self.length_secs())
    }
}

/// The track you are playing now.
#[derive(Default)]
pub struct Player {
    track: Mutex<Option<Track>>,
}

impl Player {
    fn lock(&self) -> MutexGuard<'_, Option<Track>> {
        self.track.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The track, unless it ended more than a few seconds before `now_ms`.
    pub fn now_playing(&self, now_ms: u64) -> Option<Track> {
        self.lock()
            .clone()
            .filter(|t| now_ms <= t.end_ms.saturating_add(GRACE_MS))
    }

    /// [`Player::now_playing`] at this moment.
    pub fn current(&self) -> Option<Track> {
        self.now_playing(unix_ms())
    }

    /// Forgets the track: nothing plays, or the plugin was switched off.
    pub fn stop(&self) {
        *self.lock() = None;
    }

    fn set(&self, track: Option<Track>) {
        *self.lock() = track;
    }
}

/// Now, in unix milliseconds.
pub fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The note of the built-in plugin, which a UI hook in the same process reads.
pub fn shared_player() -> Arc<Player> {
    static SHARED: OnceLock<Arc<Player>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

/// The cover's link: Spotify's activities name it `spotify:<hash>`.
fn cover_url(large_image: &str) -> Option<String> {
    let hash = large_image.strip_prefix("spotify:")?;
    (!hash.is_empty() && hash.chars().all(|c| c.is_ascii_alphanumeric()))
        .then(|| format!("https://i.scdn.co/image/{hash}"))
}

/// A number the gateway sends as an integer or a string.
fn number(v: &Val) -> Option<u64> {
    v.as_i64()
        .and_then(|n| u64::try_from(n).ok())
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

/// The track of a Spotify activity; `None` for any other activity or one without a title or
/// timestamps.
fn track_of(activity: &Val) -> Option<Track> {
    let spotify = activity.at(&["type"]).and_then(Val::as_i64) == Some(2)
        && activity.at(&["name"]).and_then(Val::as_str) == Some("Spotify");
    if !spotify {
        return None;
    }
    let text = |key: &str| {
        activity
            .at(&[key])
            .and_then(Val::as_str)
            .filter(|s| !s.is_empty())
    };
    let start_ms = number(activity.at(&["timestamps", "start"])?)?;
    let end_ms = number(activity.at(&["timestamps", "end"])?)?;
    (end_ms > start_ms).then_some(())?;
    Some(Track {
        title: text("details")?.to_string(),
        artists: text("state").unwrap_or_default().replace("; ", ", "),
        album: activity
            .at(&["assets", "large_text"])
            .and_then(Val::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        cover: activity
            .at(&["assets", "large_image"])
            .and_then(Val::as_str)
            .and_then(cover_url),
        start_ms,
        end_ms,
    })
}

/// The first Spotify track among `activities`.
fn track_in(activities: Option<&Val>) -> Option<Track> {
    activities?.as_list().iter().find_map(track_of)
}

pub struct SpotifyControls {
    manifest: Manifest,
    player: Arc<Player>,
}

impl SpotifyControls {
    pub fn new() -> SpotifyControls {
        SpotifyControls::with_player(Arc::default())
    }

    /// A plugin that writes its note to `player`.
    pub fn with_player(player: Arc<Player>) -> SpotifyControls {
        let mut manifest = Manifest::new(
            PLUGIN_ID,
            "SpotifyControls",
            env!("CARGO_PKG_VERSION"),
            "Show the Spotify track you are playing above the account panel",
        );
        manifest.authors = vec!["Ven".into(), "adryd".into()];
        manifest.vencord = Some("SpotifyControls".into());
        SpotifyControls { manifest, player }
    }
}

impl Default for SpotifyControls {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for SpotifyControls {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        matches!(
            event,
            EventKind::Dispatch {
                name: "PRESENCE_UPDATE" | "SESSIONS_REPLACE"
            }
        )
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        if let Event::Dispatch { name, payload, .. } = event
            && let Some(d) = payload.get("d")
        {
            match name {
                "PRESENCE_UPDATE" => {
                    if host.self_id().is_some() && d.id_at(&["user", "id"]) == host.self_id() {
                        self.player.set(track_in(d.at(&["activities"])));
                    }
                }
                // Your own sessions: the Spotify one is where the activity is.
                "SESSIONS_REPLACE" => {
                    let track = d
                        .as_list()
                        .iter()
                        .find_map(|session| track_in(session.at(&["activities"])));
                    self.player.set(track);
                }
                _ => {}
            }
        }
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Rec, j};

    const SPOTIFY: &str = r#"{"type":2,"name":"Spotify","details":"Song","state":"A; B",
        "timestamps":{"start":1000000,"end":1200000},
        "assets":{"large_image":"spotify:ab67616d","large_text":"Album"}}"#;

    fn dispatch(p: &SpotifyControls, h: &mut Rec, name: &str, d: &str) {
        let mut payload = j(&format!(r#"{{"op":0,"t":"{name}","d":{d}}}"#));
        assert!(p.wants(&EventKind::Dispatch { name }));
        p.on_event(
            h,
            Event::Dispatch {
                name,
                payload: &mut payload,
                extra: &mut Vec::new(),
            },
        );
    }

    fn plugin() -> (SpotifyControls, Arc<Player>, Rec) {
        let player = Arc::new(Player::default());
        let host = Rec {
            self_id: Some(7),
            ..Rec::default()
        };
        (SpotifyControls::with_player(player.clone()), player, host)
    }

    #[test]
    fn your_presence_sets_the_track() {
        let (p, player, mut h) = plugin();
        dispatch(
            &p,
            &mut h,
            "PRESENCE_UPDATE",
            &format!(r#"{{"user":{{"id":"7"}},"activities":[{SPOTIFY}]}}"#),
        );
        let t = player.now_playing(1_050_000).unwrap();
        assert_eq!(t.title, "Song");
        assert_eq!(t.artists, "A, B");
        assert_eq!(t.album.as_deref(), Some("Album"));
        assert_eq!(t.cover.as_deref(), Some("https://i.scdn.co/image/ab67616d"));
        assert_eq!((t.length_secs(), t.position_secs(1_050_000)), (200, 50));
    }

    #[test]
    fn someone_elses_presence_does_nothing() {
        let (p, player, mut h) = plugin();
        dispatch(
            &p,
            &mut h,
            "PRESENCE_UPDATE",
            &format!(r#"{{"user":{{"id":"8"}},"activities":[{SPOTIFY}]}}"#),
        );
        assert!(player.now_playing(1_050_000).is_none());
    }

    #[test]
    fn no_activity_clears_the_track() {
        let (p, player, mut h) = plugin();
        dispatch(
            &p,
            &mut h,
            "SESSIONS_REPLACE",
            &format!(r#"[{{"activities":[{SPOTIFY}]}}]"#),
        );
        assert!(player.now_playing(1_050_000).is_some());
        dispatch(
            &p,
            &mut h,
            "PRESENCE_UPDATE",
            r#"{"user":{"id":"7"},"activities":[]}"#,
        );
        assert!(player.now_playing(1_050_000).is_none());
    }

    #[test]
    fn a_track_that_ended_long_ago_is_not_shown() {
        let (p, player, mut h) = plugin();
        dispatch(
            &p,
            &mut h,
            "SESSIONS_REPLACE",
            &format!(r#"[{{"activities":[{SPOTIFY}]}}]"#),
        );
        assert!(player.now_playing(1_200_000 + GRACE_MS).is_some());
        assert!(player.now_playing(1_200_000 + GRACE_MS + 1).is_none());
    }

    #[test]
    fn other_activities_and_broken_ones_are_not_tracks() {
        assert!(track_of(&j(r#"{"type":0,"name":"Game"}"#)).is_none());
        let no_times = r#"{"type":2,"name":"Spotify","details":"S"}"#;
        assert!(track_of(&j(no_times)).is_none());
        let backwards = r#"{"type":2,"name":"Spotify","details":"S",
            "timestamps":{"start":5,"end":5}}"#;
        assert!(track_of(&j(backwards)).is_none());
    }

    #[test]
    fn a_cover_is_only_ever_spotifys_own_image_host() {
        assert!(cover_url("spotify:ab12").is_some());
        assert!(cover_url("spotify:../x").is_none());
        assert!(cover_url("mp:external/abc").is_none());
    }
}
