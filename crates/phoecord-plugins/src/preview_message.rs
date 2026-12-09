//! PreviewMessage: see a message before sending it (Vencord: PreviewMessage).
//!
//! Ported from Vencord `src/plugins/previewMessage/index.tsx` (GPL-3.0-or-later, Copyright (c)
//! 2022 Vendicated and contributors; author Aria). Vencord adds an eye button to the chat bar
//! while the input has text or uploads; a click shows the draft in the channel as a local message
//! from you, drawn as the client draws messages (markdown, emojis, mentions), that only you see
//! and that is never sent.
//!
//! Here (task P.41) Phoenix's draft is not readable by a plugin, so the chat bar button "Preview
//! Message" opens a window with a field: paste or type the message there, and "Preview" shows it
//! in the channel you last typed in or opened, as a local message from you (`EPHEMERAL`, only you
//! see it; nothing is sent to Discord). The window stays open to try again. Not ported: reading
//! the draft and its uploads directly, and the button hiding while the input is empty.

use crate::commands::local_message;
use crate::state::dispatch_data;
use phoecord_core::{
    Event, EventKind, Host, Manifest, MenuEntry, MenuKind, Modal, ModalButton, ModalItem, Plugin,
    UiEvent, Val, Verdict,
};
use std::sync::Mutex;

const PLUGIN_ID: &str = "preview_message";
/// The chat bar button.
const BUTTON: &str = "preview_message";
/// The window, its field and buttons.
const WINDOW: &str = "preview_message";
const FIELD: &str = "message";
const PREVIEW: &str = "preview";
const CLOSE: &str = "close";

/// The channel a client request is about, when it is one the user is writing in or looking at:
/// `POST /channels/{id}/typing` or `GET /channels/{id}/messages`.
pub fn channel_of(method: &str, route: &str) -> Option<u64> {
    let path = route.split('?').next().unwrap_or(route);
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    match (method, parts.as_slice()) {
        ("POST", ["channels", id, "typing"]) | ("GET", ["channels", id, "messages"]) => {
            id.parse().ok()
        }
        _ => None,
    }
}

#[derive(Default)]
struct State {
    /// The channel last typed in or opened.
    channel: Option<u64>,
    /// You, from `READY` (`user`), as the preview's author.
    me: Option<Val>,
    /// What the window's field held at the last button press.
    text: String,
}

pub struct PreviewMessage {
    manifest: Manifest,
    state: Mutex<State>,
}

impl PreviewMessage {
    pub fn new() -> PreviewMessage {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "PreviewMessage",
            env!("CARGO_PKG_VERSION"),
            "Lets you preview your message before sending it.",
        );
        m.authors = vec!["Aria".into()];
        m.vencord = Some("PreviewMessage".into());
        m.menu = vec![MenuEntry::new(BUTTON, "preview-message").in_menu(MenuKind::ChatBar)];
        PreviewMessage {
            manifest: m,
            state: Mutex::new(State::default()),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn open(&self, host: &mut dyn Host) {
        self.state().text.clear();
        let title = host.t("preview-message", &[]);
        let window = Modal::new(WINDOW, title.clone())
            .with(ModalItem::Muted(host.t("preview-message-hint", &[])))
            .field(FIELD, host.t("preview-message-field", &[]))
            .button(ModalButton::new(PREVIEW, host.t("preview-message", &[])).keep_open())
            .button(ModalButton::new(
                CLOSE,
                host.t("preview-message-close", &[]),
            ));
        if host.open_modal(window).is_err() {
            let body = host.t("preview-message-no-window", &[]);
            host.notify(&title, &body);
        }
    }

    /// Shows the field's text in the channel as a local message from you.
    fn preview(&self, host: &mut dyn Host) {
        let (channel, me, text) = {
            let s = self.state();
            (s.channel, s.me.clone(), s.text.clone())
        };
        let title = host.t("preview-message", &[]);
        if text.trim().is_empty() {
            let body = host.t("preview-message-empty", &[]);
            host.notify(&title, &body);
            return;
        }
        let Some(channel) = channel else {
            let body = host.t("preview-message-no-channel", &[]);
            host.notify(&title, &body);
            return;
        };
        let mut frame = local_message(channel, &text);
        if let Some(d) = frame.get_mut("d") {
            if let Some(me) = me {
                d.set("author", me);
            }
            if let Some(guild) = host.channel_guild(channel) {
                d.set("guild_id", Val::Str(guild.to_string()));
            }
        }
        host.emit_dispatch(frame);
    }
}

impl Default for PreviewMessage {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for PreviewMessage {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::RestRequest { method, route } => channel_of(method, route).is_some(),
            EventKind::Dispatch { name } => *name == "READY",
            EventKind::Ui { name } => matches!(
                *name,
                "chat_bar_action" | "modal_field" | "modal_action" | "modal_closed"
            ),
            _ => false,
        }
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        match event {
            Event::RestRequest { method, route, .. } => {
                if let Some(c) = channel_of(method, route) {
                    self.state().channel = Some(c);
                }
            }
            Event::Dispatch { payload, .. } => {
                if let Some(user) = dispatch_data(payload).get("user") {
                    self.state().me = Some(user.clone());
                }
            }
            Event::Ui(UiEvent::ChatBarAction { entry: BUTTON }) => self.open(host),
            Event::Ui(UiEvent::ModalField {
                modal: WINDOW,
                field: FIELD,
                value,
            }) => self.state().text = value.to_string(),
            Event::Ui(UiEvent::ModalAction {
                modal: WINDOW,
                action,
            }) => {
                if action == PREVIEW {
                    self.preview(host);
                }
                // A field left empty sends no `ModalField`: forget the last text.
                self.state().text.clear();
            }
            Event::Ui(UiEvent::ModalClosed { modal: WINDOW, .. }) => self.state().text.clear(),
            _ => {}
        }
        Verdict::Pass
    }
}
