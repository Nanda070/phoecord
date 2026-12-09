//! SortFriendRequests: friend requests newest first (Vencord: SortFriendRequests).
//!
//! Ported from Vencord `src/plugins/sortFriendRequests/index.tsx` (GPL-3.0-or-later, Copyright (c)
//! 2023 Vendicated and contributors; author Megu). Vencord sorts the pending rows of the Friends
//! page (incoming and outgoing requests) by the date each request was made, newest first, and with
//! `showDates` shows that date on each row.
//!
//! Here (task P.68) Phoenix's Friends page is not located, so the plugin does two things: the
//! relationships the client is sent (`READY` and `GET /users/@me/relationships`) come with the
//! pending requests moved to the end, newest first (a client that lists them in the order it got
//! them shows Vencord's order), and a "Friend Requests" button under Home opens a window with the
//! incoming and outgoing requests, newest first, each with its date when `showDates` is on. Not
//! ported: the date on the client's own rows, and the order there if Phoenix sorts the rows itself
//! (the live run tells).

use phoecord_core::plugin::HostResponse;
use phoecord_core::{
    Event, EventKind, Host, Manifest, MenuEntry, MenuKind, Modal, ModalButton, ModalItem, Plugin,
    UiEvent, Val, Verdict,
};

use crate::state::{dispatch_data_mut, is_one_of};

const PLUGIN_ID: &str = "sort_friend_requests";
/// The button under Home.
const BUTTON: &str = "friend_requests";
/// The window.
const WINDOW: &str = "friend_requests";
/// Relationship types: an incoming and an outgoing friend request.
pub const INCOMING: i64 = 3;
pub const OUTGOING: i64 = 4;
/// The most requests a section of the window lists.
const MAX_ROWS: usize = 25;
const ROUTE: &str = "/users/@me/relationships";

fn kind(r: &Val) -> i64 {
    r.get("type").and_then(Val::as_i64).unwrap_or(0)
}

fn is_request(r: &Val) -> bool {
    matches!(kind(r), INCOMING | OUTGOING)
}

/// When the request was made, as Discord's ISO 8601 text (all in UTC, so they sort as text).
fn since(r: &Val) -> &str {
    r.str_at(&["since"]).unwrap_or("")
}

/// Vencord's `wrapSort`: the friend requests move after the other relationships, newest first;
/// the others keep their order. Whether anything moved.
pub fn sort(list: &mut Vec<Val>) -> bool {
    let before: Vec<Option<u64>> = list.iter().map(|r| r.id_at(&["id"])).collect();
    let (mut requests, others): (Vec<Val>, Vec<Val>) = list.drain(..).partition(is_request);
    requests.sort_by(|a, b| since(b).cmp(since(a)));
    list.extend(others);
    list.extend(requests);
    list.iter().map(|r| r.id_at(&["id"])).collect::<Vec<_>>() != before
}

/// A request's line in the window: the name, and the date with `dates`.
fn line(r: &Val, dates: bool) -> String {
    let name = r
        .str_at(&["user", "global_name"])
        .or_else(|| r.str_at(&["user", "username"]))
        .or_else(|| r.str_at(&["nickname"]))
        .map(str::to_string)
        .unwrap_or_else(|| r.id_at(&["id"]).map(|i| i.to_string()).unwrap_or_default());
    let user = r.str_at(&["user", "username"]).filter(|u| *u != name);
    let mut out = match user {
        Some(u) => format!("{name} (@{u})"),
        None => name,
    };
    let day = since(r).get(..10).unwrap_or("");
    if dates && !day.is_empty() {
        out = format!("{day}  {out}");
    }
    out
}

pub struct SortFriendRequests {
    manifest: Manifest,
}

impl SortFriendRequests {
    pub fn new() -> SortFriendRequests {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "SortFriendRequests",
            env!("CARGO_PKG_VERSION"),
            "Sorts friend requests by date of receipt",
        );
        m.authors = vec!["Megu".into()];
        m.vencord = Some("SortFriendRequests".into());
        m.menu = vec![MenuEntry::new(BUTTON, "friend-requests").in_menu(MenuKind::ServerList)];
        SortFriendRequests { manifest: m }
    }

    fn show(&self, host: &mut dyn Host) {
        let title = host.t("friend-requests", &[]);
        let mut list = match host.rest("GET", ROUTE, None) {
            Ok(HostResponse {
                status: 200..=299,
                body: Some(Val::List(list)),
                ..
            }) => list,
            _ => {
                let body = host.t("friend-requests-failed", &[]);
                host.notify(&title, &body);
                return;
            }
        };
        sort(&mut list);
        let dates = host
            .setting("showDates")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let mut window = Modal::new(WINDOW, title.clone());
        let mut plain = Vec::new();
        for (k, head) in [
            (INCOMING, "friend-requests-incoming"),
            (OUTGOING, "friend-requests-outgoing"),
        ] {
            let rows: Vec<&Val> = list.iter().filter(|r| kind(r) == k).collect();
            if rows.is_empty() {
                continue;
            }
            let n = rows.len().to_string();
            let heading = host.t(head, &[("count", &n)]);
            let mut text: Vec<String> =
                rows.iter().take(MAX_ROWS).map(|r| line(r, dates)).collect();
            if rows.len() > MAX_ROWS {
                let more = (rows.len() - MAX_ROWS).to_string();
                text.push(host.t("friend-requests-more", &[("count", &more)]));
            }
            plain.push(format!("{heading}\n{}", text.join("\n")));
            window = window
                .with(ModalItem::Muted(heading))
                .with(ModalItem::Text(text.join("\n")));
        }
        if plain.is_empty() {
            let body = host.t("friend-requests-none", &[]);
            host.notify(&title, &body);
            return;
        }
        let close = host.t("friend-requests-close", &[]);
        window = window.button(ModalButton::new("close", close));
        if host.open_modal(window).is_err() {
            host.notify(&title, &plain.join("\n\n"));
        }
    }
}

impl Default for SortFriendRequests {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for SortFriendRequests {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Dispatch { name } => is_one_of(name, &["READY"]),
            EventKind::RestResponse { method, route } => {
                *method == "GET" && route.split('?').next() == Some(ROUTE)
            }
            EventKind::Ui { name } => *name == "server_list_action",
            _ => false,
        }
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        let changed = match event {
            Event::Ui(UiEvent::ServerListAction { entry: BUTTON }) => {
                self.show(host);
                false
            }
            Event::Dispatch { payload, .. } => dispatch_data_mut(payload)
                .get_mut("relationships")
                .and_then(Val::as_list_mut)
                .is_some_and(sort),
            Event::RestResponse {
                status: 200..=299,
                body,
                ..
            } => body.as_list_mut().is_some_and(sort),
            _ => false,
        };
        if changed {
            Verdict::Changed
        } else {
            Verdict::Pass
        }
    }
}
