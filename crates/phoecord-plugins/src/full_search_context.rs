//! FullSearchContext: the whole message menu for message search results (Vencord:
//! FullSearchContext).
//!
//! Ported from Vencord `src/plugins/fullSearchContext/index.tsx` (GPL-3.0-or-later, Copyright (c)
//! 2023 Vendicated and contributors; authors Ven, Aria). Discord gives a search result a short
//! context menu; Vencord replaces it with the message menu the chat uses (reply, pin, copy text,
//! copy link, delete, copy the message's id...) and adds "Copy Author ID" to it.
//!
//! **The window** (task P.77). Phoenix's search results and their menu are drawn by the client
//! and not located, so the menu is a window of the plugin's: the plugin keeps the results of the
//! last message search Discord answered (`GET /guilds/{id}/messages/search`,
//! `GET /channels/{id}/messages/search`, up to [`MAX_RESULTS`]), and "Search Results" under Home
//! in the server list ([`MenuKind::ServerList`]) lists them on the left; the one picked shows its
//! author, time and text on the right, with the message menu's actions as lines: Copy Text, Copy
//! Message Link, Copy Message ID, Copy Author ID (Vencord's addition), Copy Channel ID, Pin or
//! Unpin Message, and Delete Message (a second click confirms). Copies go to the clipboard, else
//! to a notification; pins and deletes are Discord's calls, which refuse without the permission.
//!
//! Not ported: the menu on the client's own result (not located); the entries that need the
//! client (Reply, Forward, Add Reaction, Mark Unread, Edit, Speak) and other plugins' message
//! menu entries.

use crate::jump_to_top::message_link;
use crate::outside;
use phoecord_core::{
    ButtonTone, Event, EventKind, Host, Manifest, MenuEntry, MenuKind, Modal, ModalButton,
    ModalItem, Plugin, UiEvent, Val, Verdict,
};
use std::sync::{Mutex, MutexGuard};

const PLUGIN_ID: &str = "full_search_context";
/// The button under Home, and the window it opens.
const BUTTON: &str = "full_search_context";
const WINDOW: &str = "full_search_context";
const CLOSE: &str = "close";
/// The actions of the window's lines.
const PICK: &str = "pick:";
const COPY_TEXT: &str = "copy_text";
const COPY_LINK: &str = "copy_link";
const COPY_ID: &str = "copy_id";
const COPY_AUTHOR: &str = "copy_author_id";
const COPY_CHANNEL: &str = "copy_channel_id";
const PIN: &str = "pin";
const UNPIN: &str = "unpin";
const DELETE: &str = "delete";

/// The most results kept from a search (Discord's page is 25).
pub const MAX_RESULTS: usize = 25;
/// The longest text shown for a result on the left, in characters.
const SNIPPET: usize = 48;
/// The longest text shown for the picked result, in characters.
const FULL_TEXT: usize = 1800;

/// A message of the last search's results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub id: u64,
    pub channel: u64,
    pub guild: Option<u64>,
    pub author: u64,
    pub author_name: String,
    pub content: String,
    pub timestamp: String,
    pub pinned: bool,
    pub attachments: usize,
}

/// The guild of a search route (`None` for a DM's), if `route` is one.
pub fn search_of(method: &str, route: &str) -> Option<Option<u64>> {
    if method != "GET" {
        return None;
    }
    let path = route.split('?').next().unwrap_or(route);
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    match parts.as_slice() {
        ["guilds", id, "messages", "search"] => id.parse().ok().map(Some),
        ["channels", _, "messages", "search"] => Some(None),
        _ => None,
    }
}

/// The message of a result group: the one marked `hit`, else the first.
fn hit_of(group: &Val) -> Option<&Val> {
    let list = group.as_list();
    list.iter()
        .find(|m| m.get("hit").and_then(Val::as_bool) == Some(true))
        .or_else(|| list.first())
}

/// The results of a search answer, in its order.
pub fn hits_of(body: &Val, guild: Option<u64>) -> Vec<Hit> {
    body.get("messages")
        .map(Val::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(hit_of)
        .filter_map(|m| {
            let author_name = m
                .str_at(&["author", "global_name"])
                .or_else(|| m.str_at(&["author", "username"]))
                .unwrap_or_default()
                .to_string();
            Some(Hit {
                id: m.id_at(&["id"])?,
                channel: m.id_at(&["channel_id"])?,
                guild: m.id_at(&["guild_id"]).or(guild),
                author: m.id_at(&["author", "id"]).unwrap_or(0),
                author_name,
                content: m.str_at(&["content"]).unwrap_or_default().to_string(),
                timestamp: m.str_at(&["timestamp"]).unwrap_or_default().to_string(),
                pinned: m.get("pinned").and_then(Val::as_bool).unwrap_or(false),
                attachments: m.get("attachments").map_or(0, |a| a.as_list().len()),
            })
        })
        .take(MAX_RESULTS)
        .collect()
}

/// `text` cut to `max` characters on one line, with "…" when cut.
fn cut(text: &str, max: usize) -> String {
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        line
    } else {
        let mut s: String = line.chars().take(max).collect();
        s.push('…');
        s
    }
}

/// `2026-12-12T21:13:36.123000+00:00` as `2026-12-12 21:13` (UTC).
fn when(timestamp: &str) -> String {
    match (timestamp.get(..10), timestamp.get(11..16)) {
        (Some(day), Some(time)) => format!("{day} {time} UTC"),
        _ => timestamp.to_string(),
    }
}

/// What the window shows.
struct Window {
    hits: Vec<Hit>,
    picked: usize,
    /// A delete asked for once: the next click deletes.
    confirm_delete: bool,
    note: Option<(String, bool)>,
}

pub struct FullSearchContext {
    manifest: Manifest,
    /// The last search's results.
    last: Mutex<Vec<Hit>>,
    window: Mutex<Option<Window>>,
}

impl FullSearchContext {
    pub fn new() -> FullSearchContext {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "FullSearchContext",
            env!("CARGO_PKG_VERSION"),
            "Makes the message context menu in message search results have all options you'd expect",
        );
        m.authors = vec!["Ven".into(), "Aria".into()];
        m.vencord = Some("FullSearchContext".into());
        m.menu = vec![MenuEntry::new(BUTTON, "fsc-button").in_menu(MenuKind::ServerList)];
        FullSearchContext {
            manifest: m,
            last: Mutex::new(Vec::new()),
            window: Mutex::new(None),
        }
    }

    fn last(&self) -> MutexGuard<'_, Vec<Hit>> {
        self.last.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn window(&self) -> MutexGuard<'_, Option<Window>> {
        self.window.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn open(&self, host: &mut dyn Host) {
        let hits = self.last().clone();
        if hits.is_empty() {
            let title = host.t("fsc-button", &[]);
            let body = host.t("fsc-no-search", &[]);
            host.notify(&title, &body);
            return;
        }
        self.show(
            host,
            Window {
                hits,
                picked: 0,
                confirm_delete: false,
                note: None,
            },
        );
    }

    fn show(&self, host: &mut dyn Host, w: Window) {
        let modal = render(host, &w);
        match host.open_modal(modal) {
            Ok(()) => *self.window() = Some(w),
            Err(e) => {
                host.log(&format!("full_search_context: no window ({e})"));
                let title = host.t("fsc-button", &[]);
                let body = host.t("fsc-no-window", &[]);
                host.notify(&title, &body);
                *self.window() = None;
            }
        }
    }

    fn act(&self, host: &mut dyn Host, action: &str) {
        let Some(mut w) = self.window().take() else {
            return;
        };
        if action == CLOSE {
            host.close_modal(WINDOW);
            return;
        }
        if let Some(i) = action.strip_prefix(PICK) {
            if let Ok(i) = i.parse::<usize>()
                && i < w.hits.len()
            {
                w.picked = i;
                w.confirm_delete = false;
                w.note = None;
            }
        } else if let Some(hit) = w.hits.get(w.picked).cloned() {
            if action != DELETE {
                w.confirm_delete = false;
            }
            w.note = run(host, &mut w, &hit, action);
        }
        self.show(host, w);
    }
}

impl Default for FullSearchContext {
    fn default() -> Self {
        Self::new()
    }
}

/// One of the menu's actions on `hit`; what it came to, as the window's note.
fn run(host: &mut dyn Host, w: &mut Window, hit: &Hit, action: &str) -> Option<(String, bool)> {
    let copied = |host: &mut dyn Host, text: &str| {
        let title = host.t("fsc-button", &[]);
        if outside::copy_or_tell(host, &title, text) {
            Some((host.t("fsc-copied", &[]), false))
        } else {
            Some((host.t("fsc-shown", &[]), false))
        }
    };
    match action {
        COPY_TEXT => copied(host, &hit.content),
        COPY_LINK => copied(host, &message_link(hit.guild, hit.channel, hit.id)),
        COPY_ID => copied(host, &hit.id.to_string()),
        COPY_AUTHOR => copied(host, &hit.author.to_string()),
        COPY_CHANNEL => copied(host, &hit.channel.to_string()),
        PIN | UNPIN => {
            let method = if action == PIN { "PUT" } else { "DELETE" };
            let route = format!("/channels/{}/pins/{}", hit.channel, hit.id);
            let pinned = action == PIN;
            let answer = host_call(host, method, &route);
            outcome(host, answer, |host| {
                set_pinned(w, hit.id, pinned);
                host.t(if pinned { "fsc-pinned" } else { "fsc-unpinned" }, &[])
            })
        }
        DELETE if !w.confirm_delete => {
            w.confirm_delete = true;
            Some((host.t("fsc-delete-confirm", &[]), true))
        }
        DELETE => {
            w.confirm_delete = false;
            let route = format!("/channels/{}/messages/{}", hit.channel, hit.id);
            let answer = host_call(host, "DELETE", &route);
            outcome(host, answer, |host| {
                w.hits.retain(|h| h.id != hit.id);
                w.picked = w.picked.min(w.hits.len().saturating_sub(1));
                host.t("fsc-deleted", &[])
            })
        }
        _ => None,
    }
}

fn host_call(host: &mut dyn Host, method: &str, route: &str) -> Result<u16, String> {
    host.rest(method, route, None).map(|r| r.status)
}

/// The note for a call's answer: `done`'s text when Discord took it.
fn outcome(
    host: &mut dyn Host,
    answer: Result<u16, String>,
    done: impl FnOnce(&mut dyn Host) -> String,
) -> Option<(String, bool)> {
    match answer {
        Ok(200..=299) => Some((done(host), false)),
        Ok(403) => Some((host.t("fsc-no-permission", &[]), true)),
        Ok(status) => Some((
            host.t("fsc-refused", &[("status", &status.to_string())]),
            true,
        )),
        Err(e) => Some((host.t("fsc-failed", &[("error", &e)]), true)),
    }
}

fn set_pinned(w: &mut Window, id: u64, pinned: bool) {
    for h in w.hits.iter_mut().filter(|h| h.id == id) {
        h.pinned = pinned;
    }
}

/// The window for `w`.
fn render(host: &dyn Host, w: &Window) -> Modal {
    let mut modal = Modal::new(
        WINDOW,
        host.t("fsc-title", &[("count", &w.hits.len().to_string())]),
    );
    for (i, h) in w.hits.iter().enumerate() {
        let text = if h.content.trim().is_empty() {
            host.t("fsc-no-text", &[])
        } else {
            cut(&h.content, SNIPPET)
        };
        modal = modal.with_side(ModalItem::Entry {
            action: format!("{PICK}{i}"),
            label: format!("{}: {text}", h.author_name),
            color: None,
            icon: None,
            selected: i == w.picked,
        });
    }
    let Some(hit) = w.hits.get(w.picked) else {
        return modal
            .text(host.t("fsc-empty", &[]))
            .button(ModalButton::new(CLOSE, host.t("fsc-close", &[])).tone(ButtonTone::Corner));
    };
    modal = modal.text(format!("{} · {}", hit.author_name, when(&hit.timestamp)));
    if !hit.content.trim().is_empty() {
        let full: String = hit.content.chars().take(FULL_TEXT).collect();
        modal = modal.with(ModalItem::Muted(full));
    }
    if hit.attachments > 0 {
        let n = hit.attachments.to_string();
        modal = modal.with(ModalItem::Muted(
            host.t("fsc-attachments", &[("count", &n)]),
        ));
    }
    match &w.note {
        Some((text, true)) => modal = modal.with(ModalItem::Alert(text.clone())),
        Some((text, false)) => modal = modal.text(text.clone()),
        None => {}
    }
    let pin = if hit.pinned {
        (UNPIN, "fsc-unpin")
    } else {
        (PIN, "fsc-pin")
    };
    let delete = if w.confirm_delete {
        "fsc-delete-really"
    } else {
        "fsc-delete"
    };
    let lines = [
        (COPY_TEXT, "fsc-copy-text", None),
        (COPY_LINK, "fsc-copy-link", None),
        (COPY_ID, "fsc-copy-id", None),
        (COPY_AUTHOR, "fsc-copy-author-id", None),
        (COPY_CHANNEL, "fsc-copy-channel-id", None),
        (pin.0, pin.1, None),
        (DELETE, delete, Some(0xF23F43)),
    ];
    for (action, key, color) in lines {
        modal = modal.with(ModalItem::Entry {
            action: action.to_string(),
            label: host.t(key, &[]),
            color,
            icon: None,
            selected: false,
        });
    }
    modal.button(ModalButton::new(CLOSE, host.t("fsc-close", &[])).tone(ButtonTone::Corner))
}

impl Plugin for FullSearchContext {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::RestResponse { method, route } => search_of(method, route).is_some(),
            EventKind::Ui { name } => matches!(
                *name,
                "server_list_action" | "modal_action" | "modal_closed"
            ),
            _ => false,
        }
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        match event {
            Event::RestResponse {
                method,
                route,
                status: 200,
                body,
            } => {
                if let Some(guild) = search_of(method, route) {
                    *self.last() = hits_of(body, guild);
                }
            }
            Event::Ui(UiEvent::ServerListAction { entry: BUTTON }) => self.open(host),
            Event::Ui(UiEvent::ModalAction {
                modal: WINDOW,
                action,
            }) => self.act(host, action),
            Event::Ui(UiEvent::ModalClosed { modal: WINDOW, .. }) => *self.window() = None,
            _ => {}
        }
        Verdict::Pass
    }
}
