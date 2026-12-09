//! OnePingPerDM: one ping per DM until it is read (Vencord: OnePingPerDM).
//!
//! Ported from Vencord `src/plugins/onePingPerDM/index.ts` (GPL-3.0-or-later, Copyright (c) 2023
//! Vendicated and contributors; author ProffDea). In Vencord a message in a DM or group DM only
//! notifies (sound and desktop notification) when it is the oldest unread message of its channel:
//! once a DM has unread messages, the next ones are quiet until you read it. Settings:
//! `channelToAffect` (`both_dms`, `user_dm`, `group_dm`), `allowMentions` (a message that mentions
//! you still pings), `allowEveryone` (`@everyone` / `@here` in a group DM still pings).
//!
//! Here (task P.65) the client's notification code is not reachable, so the plugin works on the
//! gateway: it keeps which DMs have unread messages (from `READY`'s read states, then each
//! `MESSAGE_CREATE` from someone else, until the client acks the channel, a `MESSAGE_ACK` comes,
//! or you write in it), and
//! gives each further message of such a DM Discord's `SUPPRESS_NOTIFICATIONS` flag (`@silent`),
//! so the client neither plays the sound nor shows the notification for it. Only the client's
//! copy changes; nothing is sent to Discord. Unlike Vencord, the mobile push of a quiet message
//! is Discord's, not the client's, so it is not affected.

use crate::state::{dispatch_data, dispatch_data_mut, is_one_of};
use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Val, Verdict};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

const PLUGIN_ID: &str = "one_ping_per_dm";
/// Discord's message flag `SUPPRESS_NOTIFICATIONS` (`1 << 12`), as `@silent` sets it.
pub const SUPPRESS_NOTIFICATIONS: i64 = 1 << 12;
/// Discord's channel types.
const DM: i64 = 1;
const GROUP_DM: i64 = 3;

/// What the plugin keeps.
#[derive(Default)]
struct Track {
    /// DM and group DM channel ids with their type.
    types: HashMap<u64, i64>,
    /// DMs that have unread messages.
    unread: HashSet<u64>,
}

/// The channel's type from the message (`channel_type`, sent with `MESSAGE_CREATE`), else as kept.
fn channel_type(message: &Val, kept: &HashMap<u64, i64>, channel: u64) -> Option<i64> {
    message
        .get("channel_type")
        .and_then(Val::as_i64)
        .or_else(|| kept.get(&channel).copied())
}

/// Whether the setting `channelToAffect` covers this channel type.
fn affects(setting: &str, kind: i64) -> bool {
    match kind {
        DM => setting != "group_dm",
        GROUP_DM => setting != "user_dm",
        _ => false,
    }
}

/// Whether `message` mentions `me`.
fn mentions(message: &Val, me: Option<u64>) -> bool {
    let Some(me) = me else { return false };
    message
        .get("mentions")
        .map(Val::as_list)
        .unwrap_or(&[])
        .iter()
        .any(|m| m.id_at(&["id"]) == Some(me))
}

/// The channel a `POST /channels/{id}/messages/{id}/ack` reads (the client acks itself this way;
/// Discord's `MESSAGE_ACK` dispatch may only reach the other sessions).
pub fn acked_channel(method: &str, route: &str) -> Option<u64> {
    if method != "POST" {
        return None;
    }
    let route = route.split('?').next().unwrap_or(route);
    let parts: Vec<&str> = route.trim_matches('/').split('/').collect();
    match parts.as_slice() {
        ["channels", channel, "messages", _, "ack"] => channel.parse().ok(),
        _ => None,
    }
}

/// The read state entries of `READY`, whichever shape they come in.
fn read_states(ready: &Val) -> &[Val] {
    match ready.get("read_state") {
        Some(Val::List(list)) => list,
        Some(map) => map.get("entries").map(Val::as_list).unwrap_or(&[]),
        None => &[],
    }
}

pub struct OnePingPerDm {
    manifest: Manifest,
    track: Mutex<Track>,
}

impl OnePingPerDm {
    pub fn new() -> OnePingPerDm {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "OnePingPerDM",
            env!("CARGO_PKG_VERSION"),
            "If unread messages are sent by a user in DMs multiple times, you'll only receive one audio ping. Read the messages to reset the limit",
        );
        m.authors = vec!["ProffDea".into()];
        m.vencord = Some("OnePingPerDM".into());
        OnePingPerDm {
            manifest: m,
            track: Mutex::new(Track::default()),
        }
    }

    fn track(&self) -> std::sync::MutexGuard<'_, Track> {
        self.track.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `READY`: the DMs, and which of them already have unread messages.
    fn ready(&self, d: &Val) {
        let mut t = self.track();
        *t = Track::default();
        let mut last: HashMap<u64, u64> = HashMap::new();
        for c in d.get("private_channels").map(Val::as_list).unwrap_or(&[]) {
            let (Some(id), Some(kind)) = (c.id_at(&["id"]), c.get("type").and_then(Val::as_i64))
            else {
                continue;
            };
            t.types.insert(id, kind);
            if let Some(m) = c.id_at(&["last_message_id"]) {
                last.insert(id, m);
            }
        }
        for r in read_states(d) {
            if let (Some(id), Some(read)) = (r.id_at(&["id"]), r.id_at(&["last_message_id"]))
                && last.get(&id).is_some_and(|&newest| newest > read)
            {
                t.unread.insert(id);
            }
        }
    }

    /// A new message: whether it is made quiet.
    fn message(&self, host: &dyn Host, message: &mut Val) -> bool {
        let Some(channel) = message.id_at(&["channel_id"]) else {
            return false;
        };
        if message.get("guild_id").is_some() {
            return false;
        }
        let me = host.self_id();
        let mut t = self.track();
        let Some(kind) = channel_type(message, &t.types, channel) else {
            return false;
        };
        if kind != DM && kind != GROUP_DM {
            return false;
        }
        t.types.insert(channel, kind);
        if me.is_some() && message.id_at(&["author", "id"]) == me {
            // Sending a message reads the channel.
            t.unread.remove(&channel);
            return false;
        }
        let first = t.unread.insert(channel);
        drop(t);
        if first {
            return false;
        }
        let setting = host
            .setting("channelToAffect")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "both_dms".into());
        let on = |key: &str| host.setting(key).and_then(|v| v.as_bool()).unwrap_or(false);
        if !affects(&setting, kind)
            || (on("allowMentions") && mentions(message, me))
            || (on("allowEveryone")
                && message.get("mention_everyone").and_then(Val::as_bool) == Some(true))
        {
            return false;
        }
        let flags = message.get("flags").and_then(Val::as_i64).unwrap_or(0);
        if flags & SUPPRESS_NOTIFICATIONS != 0 {
            return false;
        }
        message.set("flags", Val::Int(flags | SUPPRESS_NOTIFICATIONS));
        true
    }
}

impl Default for OnePingPerDm {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for OnePingPerDm {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Dispatch { name } => is_one_of(
                name,
                &[
                    "READY",
                    "MESSAGE_CREATE",
                    "MESSAGE_ACK",
                    "CHANNEL_CREATE",
                    "CHANNEL_DELETE",
                ],
            ),
            EventKind::RestRequest { method, route } => acked_channel(method, route).is_some(),
            _ => false,
        }
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        let (name, payload) = match event {
            Event::Dispatch { name, payload, .. } => (name, payload),
            Event::RestRequest { method, route, .. } => {
                if let Some(c) = acked_channel(method, route) {
                    self.track().unread.remove(&c);
                }
                return Verdict::Pass;
            }
            _ => return Verdict::Pass,
        };
        match name {
            "READY" => self.ready(dispatch_data(payload)),
            "MESSAGE_CREATE" => {
                if self.message(host, dispatch_data_mut(payload)) {
                    return Verdict::Changed;
                }
            }
            "MESSAGE_ACK" => {
                if let Some(c) = dispatch_data(payload).id_at(&["channel_id"]) {
                    self.track().unread.remove(&c);
                }
            }
            "CHANNEL_CREATE" => {
                let d = dispatch_data(payload);
                if let (Some(id), Some(kind)) =
                    (d.id_at(&["id"]), d.get("type").and_then(Val::as_i64))
                    && (kind == DM || kind == GROUP_DM)
                {
                    self.track().types.insert(id, kind);
                }
            }
            "CHANNEL_DELETE" => {
                if let Some(id) = dispatch_data(payload).id_at(&["id"]) {
                    let mut t = self.track();
                    t.types.remove(&id);
                    t.unread.remove(&id);
                }
            }
            _ => {}
        }
        Verdict::Pass
    }
}
