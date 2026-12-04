//! CallTimer: how long you have been in a voice call (Vencord: CallTimer).
//!
//! Ported from Vencord `src/plugins/callTimer/index.tsx` (GPL-3.0-or-later, Copyright (c) 2022
//! Vendicated and contributors; author Ven). Vencord puts a timer in the voice connection's
//! panel, in one of two formats (`format`: `30d 23:00:42` or `30d 23h 00m 42s`) and, with
//! `showInHoverCard`, under the name of every user in a voice channel.
//!
//! This plugin only knows since when you are connected ([`shared_call`]): it learns it from your
//! own `VOICE_STATE_UPDATE`, and from your state in a `GUILD_CREATE` when you were in a call
//! already. Moving to another channel starts the timer again, as Vencord's does. A UI hook in
//! the same process (Phoenix, task 2.3.16) draws the time on the account panel and asks for a
//! frame every second; it reads `format` from `config.toml` itself. There is no hover card:
//! the gateway does not say how long other users have been connected. Through the proxy nothing
//! reads the note.
//!
//! A timer that is not running when PhoeCord starts begins when it next learns of a connection;
//! being in a call at start is only noticed through a `GUILD_CREATE` that lists you.

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Val, Verdict};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

const PLUGIN_ID: &str = "call_timer";

/// Since when you are connected, and to which channel.
#[derive(Default)]
pub struct Call {
    connected: Mutex<Option<(u64, Instant)>>,
}

impl Call {
    fn lock(&self) -> MutexGuard<'_, Option<(u64, Instant)>> {
        self.connected
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// How long you have been connected; `None` when you are not.
    pub fn elapsed(&self) -> Option<Duration> {
        self.lock().map(|(_, since)| since.elapsed())
    }

    /// Notes a connection to `channel`: the timer keeps running in the same channel and starts
    /// again in another.
    fn join(&self, channel: u64) {
        let mut connected = self.lock();
        if connected.is_none_or(|(known, _)| known != channel) {
            *connected = Some((channel, Instant::now()));
        }
    }

    fn leave(&self) {
        *self.lock() = None;
    }
}

/// The note of the built-in plugin, which a UI hook in the same process reads.
pub fn shared_call() -> Arc<Call> {
    static SHARED: OnceLock<Arc<Call>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

pub struct CallTimer {
    manifest: Manifest,
    call: Arc<Call>,
}

impl CallTimer {
    pub fn new() -> CallTimer {
        CallTimer::with_call(Arc::default())
    }

    /// A plugin that writes its note to `call`.
    pub fn with_call(call: Arc<Call>) -> CallTimer {
        let mut manifest = Manifest::new(
            PLUGIN_ID,
            "CallTimer",
            env!("CARGO_PKG_VERSION"),
            "Show how long you have been in a voice call",
        );
        manifest.authors = vec!["Ven".into()];
        manifest.vencord = Some("CallTimer".into());
        CallTimer { manifest, call }
    }

    /// One voice state. `leaving` says that a state without a channel means you left: a state
    /// listed in a `GUILD_CREATE` only ever names channels.
    fn state(&self, host: &dyn Host, state: &Val, leaving: bool) {
        let Some(me) = host.self_id() else {
            return;
        };
        if state.id_at(&["user_id"]) != Some(me) {
            return;
        }
        match state.id_at(&["channel_id"]) {
            Some(channel) => self.call.join(channel),
            None if leaving => self.call.leave(),
            None => {}
        }
    }
}

impl Default for CallTimer {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for CallTimer {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        matches!(
            event,
            EventKind::Dispatch {
                name: "VOICE_STATE_UPDATE" | "GUILD_CREATE"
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
                "VOICE_STATE_UPDATE" => self.state(host, d, true),
                "GUILD_CREATE" => {
                    if let Some(states) = d.at(&["voice_states"]) {
                        states
                            .as_list()
                            .iter()
                            .for_each(|s| self.state(host, s, false));
                    }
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

    fn dispatch(p: &CallTimer, h: &mut Rec, name: &str, d: &str) {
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

    fn plugin() -> (CallTimer, Arc<Call>, Rec) {
        let call = Arc::new(Call::default());
        let host = Rec {
            self_id: Some(7),
            ..Rec::default()
        };
        (CallTimer::with_call(call.clone()), call, host)
    }

    #[test]
    fn joining_starts_the_timer_and_leaving_stops_it() {
        let (p, call, mut h) = plugin();
        assert!(call.elapsed().is_none());
        dispatch(
            &p,
            &mut h,
            "VOICE_STATE_UPDATE",
            r#"{"user_id":"7","channel_id":"20"}"#,
        );
        assert!(call.elapsed().is_some());
        dispatch(
            &p,
            &mut h,
            "VOICE_STATE_UPDATE",
            r#"{"user_id":"7","channel_id":null}"#,
        );
        assert!(call.elapsed().is_none());
    }

    #[test]
    fn other_users_do_nothing() {
        let (p, call, mut h) = plugin();
        dispatch(
            &p,
            &mut h,
            "VOICE_STATE_UPDATE",
            r#"{"user_id":"8","channel_id":"20"}"#,
        );
        assert!(call.elapsed().is_none());
        dispatch(
            &p,
            &mut h,
            "VOICE_STATE_UPDATE",
            r#"{"user_id":"7","channel_id":"20"}"#,
        );
        dispatch(
            &p,
            &mut h,
            "VOICE_STATE_UPDATE",
            r#"{"user_id":"8","channel_id":null}"#,
        );
        assert!(call.elapsed().is_some());
        // Nobody is anyone before the account is known.
        let (p, call, mut unknown) = plugin();
        unknown.self_id = None;
        dispatch(
            &p,
            &mut unknown,
            "VOICE_STATE_UPDATE",
            r#"{"user_id":"7","channel_id":"20"}"#,
        );
        assert!(call.elapsed().is_none());
    }

    #[test]
    fn the_same_channel_keeps_the_time_and_another_starts_again() {
        let (p, call, mut h) = plugin();
        dispatch(
            &p,
            &mut h,
            "VOICE_STATE_UPDATE",
            r#"{"user_id":"7","channel_id":"20"}"#,
        );
        // Pretend the call is old.
        let long_ago = Instant::now()
            .checked_sub(Duration::from_secs(600))
            .expect("a clock that has run for ten minutes");
        *call.lock() = Some((20, long_ago));
        // A mute or a deafen is a voice state update too.
        dispatch(
            &p,
            &mut h,
            "VOICE_STATE_UPDATE",
            r#"{"user_id":"7","channel_id":"20","self_mute":true}"#,
        );
        assert!(call.elapsed().unwrap() >= Duration::from_secs(600));
        dispatch(
            &p,
            &mut h,
            "VOICE_STATE_UPDATE",
            r#"{"user_id":"7","channel_id":"21"}"#,
        );
        assert!(call.elapsed().unwrap() < Duration::from_secs(60));
    }

    #[test]
    fn a_guild_create_can_tell_of_a_call_already_running_but_never_ends_one() {
        let (p, call, mut h) = plugin();
        dispatch(
            &p,
            &mut h,
            "GUILD_CREATE",
            r#"{"id":"1","voice_states":[{"user_id":"9","channel_id":"3"},{"user_id":"7","channel_id":"20"}]}"#,
        );
        assert!(call.elapsed().is_some());
        dispatch(
            &p,
            &mut h,
            "GUILD_CREATE",
            r#"{"id":"2","voice_states":[{"user_id":"7"}]}"#,
        );
        dispatch(&p, &mut h, "GUILD_CREATE", r#"{"id":"3"}"#);
        assert!(call.elapsed().is_some());
    }
}
