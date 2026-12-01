//! BlurNSFW: pictures and videos in NSFW channels stay hidden until hovered (Vencord:
//! BlurNSFW).
//!
//! Ported from Vencord `src/plugins/blurNsfw/index.ts` (GPL-3.0-or-later, Copyright (c) 2022
//! Vendicated and contributors; author Ven). Vencord blurs the image and video boxes of a
//! message in an NSFW channel until the pointer is over one, and leaves the channels listed in
//! `ignoredChannels` (by their own id or their parent's) alone.
//!
//! Here this plugin only says which messages those are ([`shared_blurred`]): it learns the NSFW
//! channels and threads from the gateway and notes the ids of their messages that carry a picture
//! or a video, from new and edited messages and from loaded history. A UI hook in the same
//! process (Phoenix, task 2.3.18) makes such a message's row nearly invisible until hovered; it
//! cannot blur, and it has no handle on a single picture, so the whole row is dimmed and there
//! is no `blurAmount`.
//!
//! A change of `ignoredChannels` applies to messages seen after it; turning the plugin off
//! leaves the rows already noted hidden until Phoenix restarts. Through the proxy nothing reads
//! the notes.

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Val, Verdict};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

const PLUGIN_ID: &str = "blur_nsfw";
/// The most message ids kept; the oldest go first.
const MAX_MESSAGES: usize = 20_000;
/// The channel types of threads, which are NSFW when their channel is.
const THREADS: [i64; 3] = [10, 11, 12];

#[derive(Default)]
struct Ids {
    set: HashSet<u64>,
    order: VecDeque<u64>,
}

/// The messages whose rows are to be hidden until hovered.
#[derive(Default)]
pub struct Blurred {
    ids: Mutex<Ids>,
}

impl Blurred {
    fn lock(&self) -> MutexGuard<'_, Ids> {
        self.ids.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn contains(&self, message: u64) -> bool {
        self.lock().set.contains(&message)
    }

    fn insert(&self, message: u64) {
        let mut ids = self.lock();
        if !ids.set.insert(message) {
            return;
        }
        ids.order.push_back(message);
        while ids.set.len() > MAX_MESSAGES {
            let Some(oldest) = ids.order.pop_front() else {
                break;
            };
            ids.set.remove(&oldest);
        }
    }

    fn remove(&self, message: u64) {
        let mut ids = self.lock();
        if ids.set.remove(&message) {
            ids.order.retain(|&known| known != message);
        }
    }
}

/// The notes of the built-in plugin, which a UI hook in the same process reads.
pub fn shared_blurred() -> Arc<Blurred> {
    static SHARED: OnceLock<Arc<Blurred>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

#[derive(Clone, Copy, Default)]
struct Channel {
    nsfw: bool,
    parent: Option<u64>,
    thread: bool,
}

pub struct BlurNsfw {
    manifest: Manifest,
    channels: Mutex<HashMap<u64, Channel>>,
    blurred: Arc<Blurred>,
}

impl BlurNsfw {
    pub fn new() -> BlurNsfw {
        BlurNsfw::with_store(Arc::default())
    }

    /// A plugin that writes its notes to `blurred`.
    pub fn with_store(blurred: Arc<Blurred>) -> BlurNsfw {
        let mut manifest = Manifest::new(
            PLUGIN_ID,
            "BlurNSFW",
            env!("CARGO_PKG_VERSION"),
            "Hide pictures in NSFW channels until hovered",
        );
        manifest.authors = vec!["Ven".into()];
        manifest.vencord = Some("BlurNSFW".into());
        BlurNsfw {
            manifest,
            channels: Mutex::default(),
            blurred,
        }
    }

    fn channels(&self) -> MutexGuard<'_, HashMap<u64, Channel>> {
        self.channels.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn learn(&self, channel: &Val) {
        let Some(id) = channel.id_at(&["id"]) else {
            return;
        };
        let kind = match channel.at(&["type"]) {
            Some(Val::Int(kind)) => *kind,
            _ => -1,
        };
        let known = Channel {
            nsfw: matches!(channel.at(&["nsfw"]), Some(Val::Bool(true))),
            parent: channel.id_at(&["parent_id"]),
            thread: THREADS.contains(&kind),
        };
        self.channels().insert(id, known);
    }

    fn learn_all(&self, of: &Val) {
        for key in ["channels", "threads"] {
            if let Some(list) = of.at(&[key]) {
                list.as_list().iter().for_each(|c| self.learn(c));
            }
        }
    }

    /// Whether `channel` is one whose pictures are hidden.
    fn hides(&self, host: &dyn Host, channel: u64) -> bool {
        let channels = self.channels();
        let Some(known) = channels.get(&channel) else {
            return false;
        };
        let nsfw = known.nsfw
            || (known.thread
                && known
                    .parent
                    .and_then(|p| channels.get(&p))
                    .is_some_and(|p| p.nsfw));
        if !nsfw {
            return false;
        }
        let ignored = host
            .setting("ignoredChannels")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        !ignored
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|id| id.parse::<u64>().ok())
            .any(|id| id == channel || Some(id) == known.parent)
    }

    /// Notes or forgets one message. `whole` says every field is there; an edit may carry only
    /// some, and then an absent field says nothing.
    fn see(&self, host: &dyn Host, message: &Val, whole: bool) {
        let (Some(id), Some(channel)) = (message.id_at(&["id"]), message.id_at(&["channel_id"]))
        else {
            return;
        };
        if has_media(message) {
            if self.hides(host, channel) {
                self.blurred.insert(id);
            }
        } else if whole
            || (message.at(&["attachments"]).is_some() && message.at(&["embeds"]).is_some())
        {
            self.blurred.remove(id);
        }
    }
}

impl Default for BlurNsfw {
    fn default() -> Self {
        Self::new()
    }
}

/// A picture or a video: an attachment of such a type, or an embed that shows one.
fn has_media(message: &Val) -> bool {
    let list = |key| message.at(&[key]).map(Val::as_list).unwrap_or_default();
    let attached = list("attachments").iter().any(|a| {
        match a.str_at(&["content_type"]) {
            Some(kind) => kind.starts_with("image/") || kind.starts_with("video/"),
            // Without a type, a width says it is shown as a picture or a video.
            None => a.at(&["width"]).is_some(),
        }
    });
    attached
        || list("embeds").iter().any(|e| {
            ["image", "thumbnail", "video"]
                .iter()
                .any(|key| e.at(&[key]).is_some())
        })
}

/// `GET /channels/{id}/messages`: the history the client loads.
fn is_history(method: &str, route: &str) -> bool {
    let path = route.split('?').next().unwrap_or_default();
    let mut parts = path.trim_matches('/').split('/');
    method == "GET"
        && parts.next() == Some("channels")
        && parts.next().is_some()
        && parts.next() == Some("messages")
        && parts.next().is_none()
}

fn wants_dispatch(name: &str) -> bool {
    matches!(
        name,
        "READY"
            | "GUILD_CREATE"
            | "CHANNEL_CREATE"
            | "CHANNEL_UPDATE"
            | "THREAD_CREATE"
            | "THREAD_UPDATE"
            | "THREAD_LIST_SYNC"
            | "MESSAGE_CREATE"
            | "MESSAGE_UPDATE"
    )
}

impl Plugin for BlurNsfw {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Dispatch { name } => wants_dispatch(name),
            EventKind::RestResponse { method, route } => is_history(method, route),
            _ => false,
        }
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        match event {
            Event::RestResponse {
                method,
                route,
                body,
                ..
            } if is_history(method, route) => {
                for message in body.as_list() {
                    self.see(host, message, true);
                }
            }
            Event::Dispatch { name, payload, .. } => {
                let Some(d) = payload.get("d") else {
                    return Verdict::Pass;
                };
                match name {
                    "READY" => {
                        if let Some(guilds) = d.at(&["guilds"]) {
                            guilds.as_list().iter().for_each(|g| self.learn_all(g));
                        }
                    }
                    "GUILD_CREATE" | "THREAD_LIST_SYNC" => self.learn_all(d),
                    "CHANNEL_CREATE" | "CHANNEL_UPDATE" | "THREAD_CREATE" | "THREAD_UPDATE" => {
                        self.learn(d)
                    }
                    "MESSAGE_CREATE" => self.see(host, d, true),
                    "MESSAGE_UPDATE" => self.see(host, d, false),
                    _ => {}
                }
            }
            _ => {}
        }
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Rec, j};

    const PICTURE: &str = r#"[{"content_type":"image/png","url":"u"}]"#;

    fn plugin() -> (BlurNsfw, Arc<Blurred>) {
        let store = Arc::new(Blurred::default());
        (BlurNsfw::with_store(store.clone()), store)
    }

    fn dispatch(p: &BlurNsfw, h: &mut Rec, name: &str, d: &str) {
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

    fn message(p: &BlurNsfw, h: &mut Rec, id: u64, channel: u64, attachments: &str) {
        let d = format!(
            r#"{{"id":"{id}","channel_id":"{channel}","attachments":{attachments},"embeds":[]}}"#
        );
        dispatch(p, h, "MESSAGE_CREATE", &d);
    }

    /// Channel 1 is NSFW, channel 2 is not, thread 3 hangs under 1 and 4 under 2; all in
    /// category 9.
    fn ready(p: &BlurNsfw, h: &mut Rec) {
        dispatch(
            p,
            h,
            "READY",
            r#"{"guilds":[{"channels":[
                {"id":"1","type":0,"nsfw":true,"parent_id":"9"},
                {"id":"2","type":0,"parent_id":"9"}],
                "threads":[{"id":"3","type":11,"parent_id":"1"},{"id":"4","type":11,"parent_id":"2"}]}]}"#,
        );
    }

    #[test]
    fn only_pictures_in_nsfw_channels_and_their_threads_are_noted() {
        let (p, store) = plugin();
        let mut h = Rec::default();
        ready(&p, &mut h);
        message(&p, &mut h, 10, 1, PICTURE);
        message(&p, &mut h, 11, 2, PICTURE);
        message(&p, &mut h, 12, 3, PICTURE);
        message(&p, &mut h, 13, 4, PICTURE);
        message(&p, &mut h, 14, 1, "[]");
        message(&p, &mut h, 15, 1, r#"[{"content_type":"text/plain"}]"#);
        message(&p, &mut h, 16, 1, r#"[{"width":10}]"#);
        message(&p, &mut h, 17, 7, PICTURE);
        let noted: Vec<u64> = (10..18).filter(|id| store.contains(*id)).collect();
        assert_eq!(noted, [10, 12, 16]);
    }

    #[test]
    fn ignored_channels_and_parents_are_left_alone() {
        for ignored in ["1", "5, 9", "5 1"] {
            let (p, store) = plugin();
            let mut h = Rec::default().with("ignoredChannels", Val::Str(ignored.into()));
            ready(&p, &mut h);
            message(&p, &mut h, 10, 1, PICTURE);
            assert!(!store.contains(10), "{ignored}");
        }
    }

    #[test]
    fn an_edit_adds_an_embeds_picture_and_a_full_edit_can_take_it_away() {
        let (p, store) = plugin();
        let mut h = Rec::default();
        ready(&p, &mut h);
        message(&p, &mut h, 10, 1, "[]");
        dispatch(
            &p,
            &mut h,
            "MESSAGE_UPDATE",
            r#"{"id":"10","channel_id":"1","embeds":[{"thumbnail":{"url":"u"}}]}"#,
        );
        assert!(store.contains(10));
        // A part of the message says nothing about the rest.
        dispatch(
            &p,
            &mut h,
            "MESSAGE_UPDATE",
            r#"{"id":"10","channel_id":"1","content":"x"}"#,
        );
        assert!(store.contains(10));
        dispatch(
            &p,
            &mut h,
            "MESSAGE_UPDATE",
            r#"{"id":"10","channel_id":"1","attachments":[],"embeds":[]}"#,
        );
        assert!(!store.contains(10));
    }

    #[test]
    fn a_channel_that_changes_counts_from_then_on_and_history_is_read() {
        let (p, store) = plugin();
        let mut h = Rec::default();
        ready(&p, &mut h);
        dispatch(
            &p,
            &mut h,
            "CHANNEL_UPDATE",
            r#"{"id":"2","type":0,"nsfw":true}"#,
        );
        let route = "/channels/2/messages?limit=50";
        assert!(p.wants(&EventKind::RestResponse {
            method: "GET",
            route
        }));
        assert!(!is_history("POST", route));
        assert!(!is_history("GET", "/channels/2/messages/5"));
        let mut body = j(&format!(
            r#"[{{"id":"20","channel_id":"2","attachments":{PICTURE}}}]"#
        ));
        p.on_event(
            &mut h,
            Event::RestResponse {
                method: "GET",
                route,
                status: 200,
                body: &mut body,
            },
        );
        assert!(store.contains(20));
    }

    #[test]
    fn the_notes_are_bounded() {
        let store = Blurred::default();
        for id in 0..MAX_MESSAGES as u64 + 3 {
            store.insert(id);
        }
        assert!(!store.contains(2));
        assert!(store.contains(3));
        store.remove(3);
        assert!(!store.contains(3));
        assert_eq!(store.lock().order.len(), MAX_MESSAGES - 1);
    }
}
