//! Translate: translate messages with Google Translate (Vencord: Translate), data part.
//!
//! Ported from Vencord `src/plugins/translate/` (GPL-3.0-or-later, Copyright (c) 2023 Vendicated
//! and contributors; authors Ven, AshtonMemer, koish1). Vencord translates a message you pick
//! (context menu, hover button; the result shows under the message as "Translated from …") and,
//! with `autoTranslate`, every message you send. The language pairs are `receivedInput` /
//! `receivedOutput` (default `auto` → Discord's interface language) and `sentInput` / `sentOutput`
//! (`auto` → `en`).
//!
//! Here, through `Host::fetch_with` to Google's endpoint that Vencord uses
//! (`translate-pa.googleapis.com`, with Vencord's public key):
//!
//! - `autoTranslate` (or `/phoecord autotranslate`, which flips it and keeps the choice in the
//!   plugin's kv store) rewrites the `content` of `POST /channels/{id}/messages` with the sent
//!   pair; when translating fails the message goes out as written and a notification says why;
//! - `/phoecord translate text:<text>` or `message:<id or link>` shows the translation (received
//!   pair, or `to` / `from`) with "Translated from …", as a message only you see.
//!
//! Not ported: DeepL and Kagi (`service`). DeepL needs an `Authorization` header and Kagi a
//! `Cookie`, and `Host::fetch_with` refuses both; with those services set the plugin uses Google,
//! as Vencord does when the DeepL key is missing.
//!
//! The native message menu translates one message or hides its local translation.
//! Channel and guild target overrides precede the received target for message actions.
//!
//! # For a UI (task 2.4.9)
//!
//! [`Translations`] says what goes under a message: [`Translations::get`] by message id gives a
//! [`MessageTranslation`] for one translated from the menu or by `/phoecord translate message:`,
//! while it is being translated or after it failed, and for one of your own that
//! `autoTranslate` sent (its text is the translation already). [`Translations::dismiss`] is
//! Vencord's "Dismiss". An edit that changes the text drops the entry. The built-in plugin fills
//! [`shared_translations`], only while it is on; at most 2000 messages are kept. While rows show
//! translations in this process ([`Translations::show_in_rows`]) the menu entry adds nothing to
//! the chat; otherwise its answer is shown as a message only you see.
//!
//! A button translates a message by delivering this plugin's `translate` menu action for it
//! (`UiEvent::MenuAction`). There is no chat bar button (removed 2026-12-13, owner's ruling): the
//! channel menu's `auto_translate` (`UiEvent::ChannelMenuAction`) flips auto-translate.
//!
//! # The window (task 2.4.10)
//!
//! The channel menu's "Translate Settings" opens Vencord's window as a modal (where the host
//! draws modals): whether auto-translate is on, with a button to flip it, and the four languages
//! as fields. A field left empty keeps its language; a typed one (a code like `de` or a name like
//! `German`) is written to the setting itself, the one the settings page shows and changes; until
//! the host shows it there, the kv entry `lang.<setting>` stands in for it. A PhoeCord before
//! 1.4.4 kept the window's choice in that entry alone, where it won over the page for ever: such a
//! choice is moved into the setting, so the language in use stays ([`Translate::settle`]). An
//! unknown language is told in a notification and not kept.
//!
//! Not ported: translating only the selected text.

use crate::commands::{
    Invocation, Kept, Subcommand, invocation, is_interaction, kept_answer, local_message,
    message_ref, snowflake_arg,
};
use crate::music_rich_presence::encode_component;
use crate::state::{Bounded, dispatch_data};
use phoecord_core::plugin::HostResponse;
use phoecord_core::route::{lists_messages, message_route_channel};
use phoecord_core::{
    ButtonTone, Event, EventKind, Host, Manifest, MenuEntry, MenuKind, Modal, ModalButton,
    ModalItem, Plugin, UiEvent, Val, Verdict,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

const PLUGIN_ID: &str = "translate";
/// Read-only input supplied by the transport for this account, never persisted.
const INTERFACE_LOCALE: &str = "_discord_interface_locale";
/// Identity used by the loader when filtering native message menu actions.
pub const ID: &str = PLUGIN_ID;
/// An original gateway deletion, before another plugin can consume it.
pub const DELETED_MESSAGES: &str = "PHOECORD_TRANSLATE_DELETED_MESSAGES";
/// A `MESSAGE_UPDATE` a plugin made for this client alone, offered at the moment it goes out:
/// `Drop` withdraws it.
pub const LOCAL_UPDATE: &str = "PHOECORD_LOCAL_MESSAGE_UPDATE";
/// The key, beside `op`, `t` and `d`, that marks an update of this plugin until it goes out.
pub const LOCAL_MARK: &str = "phoecord_translate";
const HOST: &str = "translate-pa.googleapis.com";
/// Vencord's "some google API key".
const GOOGLE_KEY: &str = "AIzaSyDLEeFI5OtFBwYBIoK_jj5m32rZK5CkCXA";
const KV_AUTO: &str = "autoTranslate";
pub const MENU_TRANSLATE: &str = "translate";
pub const MENU_DISMISS: &str = "dismiss_translation";
pub const MENU_SHOW_INLINE: &str = "show_translation_inline";
/// The channel menu's "Auto-translate my messages", which flips `autoTranslate` (as
/// `/phoecord autotranslate` does).
pub const MENU_AUTO_TRANSLATE: &str = "auto_translate";
/// The channel menu entry that opens the window (2.4.10).
pub const MENU_WINDOW: &str = "translate_window";
/// The composer's Translate button (Vencord's chat bar button), shown with `showButton` (the
/// loader's setting, off by default): a click opens the window,
/// Shift+click or a right click flips `autoTranslate` (the loader sends [`MENU_AUTO_TRANSLATE`]).
pub const BUTTON: &str = "translate_button";
/// The window's modal id and its buttons.
const WINDOW: &str = "settings";
const WINDOW_SAVE: &str = "save";
const WINDOW_AUTO: &str = "auto";
const WINDOW_CLOSE: &str = "close";
/// The language settings the window edits: (setting, default, label key).
const LANGUAGES: [(&str, &str, &str); 4] = [
    ("receivedInput", "auto", "window-received-input"),
    ("receivedOutput", "interface", "window-received-output"),
    ("sentInput", "auto", "window-sent-input"),
    ("sentOutput", "en", "window-sent-output"),
];
const MESSAGES: usize = 2_000;
/// Auto-translated sends whose message id has not come back yet.
const PENDING: usize = 64;
/// Messages whose channel is kept, for a row's "Translate" button (2.4.9): a few screens of
/// history in every channel visited.
const CHANNELS: usize = 20_000;
/// Messages whose text is kept, so Translate can skip the REST round trip on a click.
const CONTENTS: usize = 4_000;
/// How many users' nicks are kept for resolving mentions.
const USERS: usize = 20_000;

/// What goes under a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageTranslation {
    /// Asked for, not answered yet.
    Translating,
    Translated {
        /// Phoenix received a local content update. The row supplies only the caption.
        native: bool,
        /// The card can be shown in place using its cached translation.
        can_replace: bool,
        text: String,
        /// The language's English name, or its code when the table has none.
        source_language: String,
    },
    /// Your own message, translated before it was sent: its text is the translation.
    Sent {
        /// What you wrote.
        original: String,
        source_language: String,
    },
    /// `error` is the service's or the network's, or why there was nothing to translate.
    Failed { error: String },
}

struct Entry {
    /// The message text this is about; `None` when it could not be read.
    about: Option<CachedText>,
    shown: MessageTranslation,
    request: Option<u64>,
    /// The client text to apply or already shown in place of `about`.
    content: Option<TextPatch>,
}

impl Entry {
    fn replaced(&self) -> bool {
        matches!(
            self.shown,
            MessageTranslation::Translated { native: true, .. }
        )
    }
}

/// Why a message is not translated for its row.
#[derive(Debug, PartialEq, Eq)]
enum Refused {
    /// It is being translated.
    Busy,
    /// Its text is replaced already; the text the server knows.
    Replaced(String),
    /// Deleted, of another channel, or no room left.
    Unknown,
}

/// What became of a message to translate.
#[derive(Debug, PartialEq)]
enum Asked {
    Done(Result<Translation, String>),
    Refused(Refused),
    NoText,
}

#[derive(Clone)]
struct Pending {
    channel: u64,
    /// The text as sent, and what you wrote.
    sent: String,
    original: String,
    source_language: String,
}

#[derive(Clone)]
struct CachedText {
    authored: bool,
    text: String,
    from_embed: bool,
    /// The complete snapshot field, needed to update just its text on this client.
    snapshots: Option<Arc<Val>>,
    embed: Option<EmbedTarget>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct EmbedPart {
    index: usize,
    field: Option<usize>,
    path: &'static [&'static str],
}

impl EmbedPart {
    fn limit(self) -> usize {
        match self.path {
            ["description"] => 4096,
            ["value"] => 1024,
            ["footer", "text"] => 2048,
            _ => 256,
        }
    }

    fn text(self, embeds: &Val) -> Option<&str> {
        let mut node = embeds.as_list().get(self.index)?;
        if let Some(field) = self.field {
            node = node.get("fields")?.as_list().get(field)?;
        }
        node.at(self.path)?.as_str()
    }

    fn text_mut(self, embeds: &mut Val) -> Option<&mut Val> {
        let mut node = embeds.as_list_mut()?.get_mut(self.index)?;
        if let Some(field) = self.field {
            node = node.get_mut("fields")?.as_list_mut()?.get_mut(field)?;
        }
        for key in self.path {
            node = node.get_mut(key)?;
        }
        Some(node)
    }
}

#[derive(Clone, PartialEq)]
struct EmbedTarget {
    original: Arc<Val>,
    parts: Vec<EmbedPart>,
}

#[derive(Clone, PartialEq, Eq)]
enum TextPatch {
    Text(String),
    Embed(Vec<String>),
}

impl CachedText {
    fn body(text: String) -> Self {
        Self {
            authored: true,
            text,
            from_embed: false,
            snapshots: None,
            embed: None,
        }
    }

    fn replaceable(&self) -> bool {
        self.authored || self.local_array().is_some()
    }

    fn text_patch(&self, text: String) -> TextPatch {
        if self.embed.is_some() {
            TextPatch::Embed(vec![text])
        } else {
            TextPatch::Text(text)
        }
    }

    fn fits(&self, patch: &TextPatch) -> bool {
        let TextPatch::Embed(fields) = patch else {
            return self.embed.is_none();
        };
        let Some(embed) = &self.embed else {
            return false;
        };
        fields.len() == embed.parts.len()
            && fields.iter().zip(&embed.parts).all(|(text, part)| {
                text.encode_utf16().count() <= part.limit() && fits_message(text)
            })
            && embed.retained_units()
                + fields
                    .iter()
                    .map(|text| text.encode_utf16().count())
                    .sum::<usize>()
                <= 6000
    }

    fn same_source(&self, other: &Self) -> bool {
        self.text == other.text
            && self.snapshots == other.snapshots
            && self.embed == other.embed
            && self.authored == other.authored
            && self.from_embed == other.from_embed
    }

    fn original_patch(&self) -> Option<TextPatch> {
        if let Some(embed) = &self.embed {
            return embed.read(&embed.original);
        }
        Some(TextPatch::Text(self.text.clone()))
    }

    fn current_text(&self, message: &Val) -> Option<TextPatch> {
        if let Some(embed) = &self.embed {
            return embed.read(message.get("embeds")?);
        }
        let text = if self.snapshots.is_some() {
            message
                .get("message_snapshots")?
                .as_list()
                .first()?
                .str_at(&["message", "content"])
        } else {
            message.str_at(&["content"])
        };
        Some(TextPatch::Text(text?.to_owned()))
    }

    fn set_text(&self, message: &mut Val, patch: &TextPatch) -> bool {
        if let (Some(embed), TextPatch::Embed(fields)) = (&self.embed, patch) {
            if fields.len() != embed.parts.len() {
                return false;
            }
            // Commit the embed array only after all of its paths were found.
            let Some(mut list) = message.get("embeds").cloned() else {
                return false;
            };
            for (part, text) in embed.parts.iter().zip(fields) {
                let Some(field) = part.text_mut(&mut list) else {
                    return false;
                };
                *field = Val::Str(text.clone());
            }
            message.set("embeds", list);
            return true;
        }
        let TextPatch::Text(text) = patch else {
            return false;
        };
        if self.snapshots.is_some() {
            let Some(snapshot) = message
                .get_mut("message_snapshots")
                .and_then(Val::as_list_mut)
                .and_then(|list| list.first_mut())
                .and_then(|s| s.get_mut("message"))
            else {
                return false;
            };
            snapshot.set("content", Val::Str(text.clone()));
        } else {
            message.set("content", Val::Str(text.clone()));
        }
        true
    }

    fn write_update(&self, message: &mut Val, patch: &TextPatch) -> bool {
        if let Some((key, original)) = self.local_array() {
            message.set(key, Val::List(original.as_list().to_vec()));
        }
        self.set_text(message, patch)
    }

    fn local_array(&self) -> Option<(&'static str, &Arc<Val>)> {
        if let Some(embed) = &self.embed {
            return Some(("embeds", &embed.original));
        }
        self.snapshots
            .as_ref()
            .map(|snapshots| ("message_snapshots", snapshots))
    }

    fn remember_array(&mut self, original: Arc<Val>) {
        if let Some(embed) = self.embed.as_mut() {
            embed.original = original;
        } else if self.snapshots.is_some() {
            self.snapshots = Some(original);
        }
    }
}

impl EmbedTarget {
    fn retained_units(&self) -> usize {
        let units = |text: Option<&str>| text.map_or(0, |text| text.encode_utf16().count());
        let mut total = 0;
        for embed in self.original.as_list() {
            for path in [
                &["title"][..],
                &["description"],
                &["footer", "text"],
                &["author", "name"],
            ] {
                total += units(embed.str_at(path));
            }
            for field in embed.get("fields").map(Val::as_list).unwrap_or_default() {
                total += units(field.str_at(&["name"])) + units(field.str_at(&["value"]));
            }
        }
        let translated: usize = self
            .parts
            .iter()
            .map(|part| units(part.text(&self.original)))
            .sum();
        total.saturating_sub(translated)
    }

    fn read(&self, embeds: &Val) -> Option<TextPatch> {
        self.parts
            .iter()
            .map(|part| part.text(embeds).map(str::to_owned))
            .collect::<Option<Vec<_>>>()
            .map(TextPatch::Embed)
    }
}

struct Messages {
    entries: Bounded<u64, Entry>,
    deleted: Bounded<u64, ()>,
    next_request: u64,
    /// By the nonce of the send.
    pending: Bounded<u64, Pending>,
    /// The channel of each message seen, by its id.
    channels: Bounded<u64, u64>,
    /// The text of each message seen (created, edited, or in history), by its id: what
    /// Translate translates without asking the REST API for the message again.
    contents: Bounded<u64, CachedText>,
    /// Each user seen in a message's mentions or author, by id: the nick that replaces a
    /// `<@id>` mention in the translated text.
    users: Bounded<u64, String>,
    names: Bounded<u64, String>,
}

impl Messages {
    fn store(
        &mut self,
        message: u64,
        about: Option<CachedText>,
        shown: MessageTranslation,
    ) -> bool {
        // Keep undo text for every native substitution, even if the history cache rolls over.
        if self.entries.len() >= MESSAGES && self.entries.get(&message).is_none() {
            let expendable = self
                .entries
                .iter()
                .find_map(|(&id, e)| (!e.replaced()).then_some(id));
            let Some(old) = expendable else {
                return false;
            };
            self.entries.remove(&old);
        }
        self.entries.insert(
            message,
            Entry {
                about,
                shown,
                request: None,
                content: None,
            },
        );
        true
    }

    fn reserve(&mut self, id: u64, channel: u64) -> Result<u64, Refused> {
        if self.deleted.get(&id).is_some()
            || self
                .channels
                .get(&id)
                .is_some_and(|known| *known != channel)
        {
            return Err(Refused::Unknown);
        }
        if let Some(entry) = self.entries.get(&id) {
            if entry.replaced() {
                return Err(entry.about.as_ref().map_or(Refused::Unknown, |source| {
                    Refused::Replaced(source.text.clone())
                }));
            }
            if entry.shown == MessageTranslation::Translating {
                return Err(Refused::Busy);
            }
        }
        let about = self.contents.get(&id).cloned();
        if !self.store(id, about, MessageTranslation::Translating) {
            return Err(Refused::Unknown);
        }
        self.next_request += 1;
        self.entries.get_mut(&id).expect("reserved entry").request = Some(self.next_request);
        Ok(self.next_request)
    }

    fn is_pending(&self, id: u64, request: u64) -> bool {
        self.entries.get(&id).and_then(|entry| entry.request) == Some(request)
    }
}

/// The translations by message id: the model a UI reads.
pub struct Translations {
    messages: Mutex<Messages>,
    /// How many UIs (in-process or subscribed loaders over IPC) show them under the messages.
    in_rows: AtomicUsize,
    generation: Mutex<u64>,
    changed: Condvar,
}

impl Default for Translations {
    fn default() -> Self {
        Translations {
            messages: Mutex::new(Messages {
                entries: Bounded::new(MESSAGES),
                deleted: Bounded::new(CHANNELS),
                next_request: 0,
                pending: Bounded::new(PENDING),
                channels: Bounded::new(CHANNELS),
                contents: Bounded::new(CONTENTS),
                users: Bounded::new(USERS),
                names: Bounded::new(USERS),
            }),
            in_rows: AtomicUsize::new(0),
            generation: Mutex::new(0),
            changed: Condvar::new(),
        }
    }
}

impl Translations {
    fn lock(&self) -> MutexGuard<'_, Messages> {
        self.messages.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn get(&self, message: u64) -> Option<MessageTranslation> {
        self.lock().entries.get(&message).map(|e| e.shown.clone())
    }

    /// The messages with something under them, in no particular order.
    pub fn ids(&self) -> Vec<u64> {
        self.lock().entries.keys().copied().collect()
    }

    /// The channel of a message the client was sent (created, edited, or in a page of
    /// history), while it is among the last [`CHANNELS`] seen: what a row's "Translate" button
    /// needs to deliver the menu entry's click.
    pub fn channel_of(&self, message: u64) -> Option<u64> {
        self.lock().channels.get(&message).copied()
    }

    /// The text of `message`, when it is among the last [`CONTENTS`] seen.
    pub fn content_of(&self, message: u64) -> Option<String> {
        self.lock().contents.get(&message).map(|c| c.text.clone())
    }

    /// Notes the channel and text of `message`, and the names of its mentions.
    fn seen(&self, message: &Val, partial: bool) {
        if let (Some(id), Some(channel)) = (message.id_at(&["id"]), message.id_at(&["channel_id"]))
        {
            let content = message_content(message);
            let changed = {
                let mut messages = self.lock();
                if messages.deleted.get(&id).is_some() {
                    return;
                }
                if partial && Self::omits_nested_text(message, messages.contents.get(&id)) {
                    return;
                }
                // The client takes this text, the original too: a replaced text is gone.
                let sent = message.get("content").is_some()
                    || message.get("message_snapshots").is_some()
                    || (!partial && message.get("embeds").is_some());
                let stale = messages.entries.get(&id).is_some_and(|e| {
                    (sent && e.replaced())
                        || content
                            .as_ref()
                            .is_some_and(|c| e.about.as_ref().is_none_or(|old| !old.same_source(c)))
                            && (e.about.is_some() || e.request.is_some())
                });
                if stale {
                    messages.entries.remove(&id);
                }
                if let Some(text) = content {
                    messages.contents.insert(id, text);
                } else if sent {
                    messages.contents.remove(&id);
                }
                for channel in message
                    .get("mention_channels")
                    .map(Val::as_list)
                    .unwrap_or_default()
                {
                    remember_name(&mut messages.names, channel);
                }
                for user in message
                    .get("mentions")
                    .map(Val::as_list)
                    .unwrap_or_default()
                {
                    remember_user(&mut messages.users, user);
                }
                if let Some(author) = message.get("author") {
                    remember_user(&mut messages.users, author);
                }
                if messages.channels.get(&id) == Some(&channel) {
                    stale
                } else {
                    messages.channels.insert(id, channel);
                    true
                }
            };
            if changed {
                self.bump();
            }
        }
    }

    // Names come from the session's own gateway stream, never a translation request.
    fn directory(&self, event: &str, data: &Val) {
        let mut messages = self.lock();
        let names = &mut messages.names;
        let mut guild = |g: &Val| {
            for field in ["channels", "roles", "threads"] {
                for item in g.get(field).map(Val::as_list).unwrap_or_default() {
                    remember_name(names, item);
                }
            }
        };
        match event {
            "READY" => {
                for g in data.get("guilds").map(Val::as_list).unwrap_or_default() {
                    guild(g);
                }
            }
            "GUILD_CREATE" => guild(data),
            "GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE" => {
                if let Some(role) = data.get("role") {
                    remember_name(names, role);
                }
            }
            _ => remember_name(names, data),
        }
    }

    fn display_text(&self, text: &str) -> String {
        static TOKEN: OnceLock<regex::Regex> = OnceLock::new();
        let re = TOKEN.get_or_init(|| {
            regex::Regex::new(r"<(@!|@&|@|#)([0-9]+)>|<a?:([a-zA-Z0-9_]+):[0-9]+>").unwrap()
        });
        let messages = self.lock();
        re.replace_all(text, |c: &regex::Captures<'_>| {
            if let Some(name) = c.get(3) {
                return format!(":{}:", name.as_str());
            }
            let (prefix, names) = match &c[1] {
                "#" => ("#", &messages.names),
                "@&" => ("@", &messages.names),
                _ => ("@", &messages.users),
            };
            let name = c[2]
                .parse::<u64>()
                .ok()
                .and_then(|id| names.get(&id))
                .map_or("…", String::as_str);
            format!("{prefix}{name}")
        })
        .into_owned()
    }

    /// Both entries use the existing menu transport. Only the relevant
    /// action is offered. A stale dismiss action can never start a request.
    pub fn offers(&self, entry: &str, id: u64) -> bool {
        let messages = self.lock();
        if matches!(entry, MENU_TRANSLATE | MENU_DISMISS | MENU_SHOW_INLINE)
            && messages.deleted.get(&id).is_some()
        {
            return false;
        }
        let shown = messages.entries.get(&id).map(|e| &e.shown);
        match entry {
            MENU_DISMISS => matches!(shown, Some(MessageTranslation::Translated { .. })),
            // This action shares the menu transport but is offered on the card.
            MENU_SHOW_INLINE => false,
            MENU_TRANSLATE => !matches!(
                shown,
                Some(MessageTranslation::Translated { .. } | MessageTranslation::Translating)
            ),
            _ => true,
        }
    }

    /// Takes what is under `message` away.
    pub fn dismiss(&self, message: u64) {
        let removed = self.lock().entries.remove(&message).is_some();
        if removed {
            self.bump();
        }
    }

    /// Dismiss a card without discarding the original text of a replaced message.
    pub fn dismiss_card(&self, message: u64) {
        let mut messages = self.lock();
        if messages.entries.get(&message).is_some_and(Entry::replaced) {
            return;
        }
        let removed = messages.entries.remove(&message).is_some();
        drop(messages);
        if removed {
            self.bump();
        }
    }

    /// Says that a UI (in this process, or a loader subscribed over IPC) now shows these under
    /// the messages.
    pub fn show_in_rows(&self) {
        self.in_rows.fetch_add(1, Ordering::AcqRel);
    }

    /// A subscribed UI that showed the translations is gone.
    pub fn rows_gone(&self) {
        let mut now = self.in_rows.load(Ordering::Acquire);
        while now > 0 {
            match self.in_rows.compare_exchange_weak(
                now,
                now - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(seen) => now = seen,
            }
        }
    }

    fn in_rows(&self) -> bool {
        self.in_rows.load(Ordering::Acquire) > 0
    }

    fn bump(&self) {
        *self.generation.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        self.changed.notify_all();
    }

    /// How many changes there were so far.
    pub fn generation(&self) -> u64 {
        *self.generation.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits up to `limit` for a change after generation `seen`; returns the generation then.
    pub fn wait_changed(&self, seen: u64, limit: Duration) -> u64 {
        let guard = self.generation.lock().unwrap_or_else(|e| e.into_inner());
        let (guard, _) = self
            .changed
            .wait_timeout_while(guard, limit, |g| *g == seen)
            .unwrap_or_else(|e| e.into_inner());
        *guard
    }

    /// Snapshot of all current translations, for syncing to a subscribed loader.
    pub fn all(&self) -> Vec<(u64, MessageTranslation)> {
        self.lock()
            .entries
            .iter()
            .map(|(id, e)| (*id, e.shown.clone()))
            .collect()
    }

    /// Snapshot of all known message channel IDs, for syncing to a subscribed loader.
    pub fn all_channels(&self) -> Vec<(u64, u64)> {
        self.lock()
            .channels
            .iter()
            .map(|(id, ch)| (*id, *ch))
            .collect()
    }

    /// Inserts or replaces a translation pushed from the proxy.
    pub fn put(&self, message: u64, shown: MessageTranslation) {
        let mut messages = self.lock();
        if messages.store(message, None, shown) {
            drop(messages);
            self.bump();
        }
    }

    /// Records a message's channel ID pushed from the proxy.
    pub fn put_channel(&self, message: u64, channel: u64) {
        let mut messages = self.lock();
        if messages.channels.get(&message) != Some(&channel) {
            messages.channels.insert(message, channel);
        }
    }

    /// Clears all translations pushed from the proxy (before a `reset` snapshot).
    pub fn clear(&self) {
        let mut messages = self.lock();
        if !messages.entries.is_empty() {
            messages.entries.clear();
            drop(messages);
            self.bump();
        }
    }

    fn sending(&self, nonce: u64, pending: Pending) {
        self.lock().pending.insert(nonce, pending);
    }

    /// A message the server named: one of yours that was auto-translated gets its entry.
    fn named(&self, message: &Val) {
        let (Some(nonce), Some(id)) = (message.id_at(&["nonce"]), message.id_at(&["id"])) else {
            return;
        };
        let inserted = {
            let mut messages = self.lock();
            let ours = messages.pending.get(&nonce).is_some_and(|p| {
                message.id_at(&["channel_id"]) == Some(p.channel)
                    && message.str_at(&["content"]) == Some(&p.sent)
            });
            if ours && let Some(p) = messages.pending.remove(&nonce) {
                let shown = MessageTranslation::Sent {
                    original: p.original,
                    source_language: p.source_language,
                };
                let about = Some(CachedText::body(p.sent));
                messages.store(id, about, shown)
            } else {
                false
            }
        };
        if inserted {
            self.bump();
        }
    }

    /// An update to the outer message can leave the nested text intact.
    fn omits_nested_text(message: &Val, previous: Option<&CachedText>) -> bool {
        previous.is_some_and(|source| {
            if source.snapshots.is_some() {
                message.get("message_snapshots").is_none()
            } else {
                source.from_embed
                    && message.get("embeds").is_none()
                    && message
                        .str_at(&["content"])
                        .is_none_or(|text| text.trim().is_empty())
            }
        })
    }

    /// An embed-only update can be the preview of an ordinary message.
    fn updated(&self, message: &Val) {
        let Some(id) = message.id_at(&["id"]) else {
            return;
        };
        let now = message_content(message);
        let mut messages = self.lock();
        if messages.deleted.get(&id).is_some() {
            return;
        }
        let previous = messages.contents.get(&id);
        if Self::omits_nested_text(message, previous) {
            return;
        }
        let has_source = message.get("content").is_some()
            || message.get("message_snapshots").is_some()
            || (message.get("embeds").is_some() && previous.is_some_and(|c| c.from_embed));
        if !has_source {
            return;
        }
        let stale = messages.entries.get(&id).is_some_and(|e| {
            (e.replaced() && has_source)
                || now
                    .as_ref()
                    .is_none_or(|c| e.about.as_ref().is_none_or(|old| !old.same_source(c)))
        });
        if let Some(text) = now {
            messages.contents.insert(id, text);
        } else {
            messages.contents.remove(&id);
        }
        if stale {
            messages.entries.remove(&id);
            drop(messages);
            self.bump();
        }
    }

    /// Hides the translation of `message`. The original when the client shows a text in its place.
    fn hide(&self, message: u64, channel: u64) -> Option<Option<CachedText>> {
        let mut messages = self.lock();
        if messages.channels.get(&message) != Some(&channel)
            || !matches!(
                messages.entries.get(&message).map(|e| &e.shown),
                Some(MessageTranslation::Translated { .. })
            )
        {
            return None;
        }
        let entry = messages.entries.remove(&message)?;
        let original = entry.about.clone().filter(|_| entry.replaced());
        if let Some(source) = &original
            && messages.contents.get(&message).is_none()
        {
            // What the way back is checked against ([`Translations::going_out`]).
            messages.contents.insert(message, source.clone());
        }
        drop(messages);
        self.bump();
        Some(original)
    }

    fn show_inline(&self, message: u64, channel: u64) -> Option<(CachedText, TextPatch)> {
        let mut messages = self.lock();
        if messages.deleted.get(&message).is_some()
            || messages.channels.get(&message) != Some(&channel)
        {
            return None;
        }
        let source = messages.contents.get(&message)?;
        let entry = messages.entries.get(&message)?;
        if !source.replaceable()
            || entry
                .about
                .as_ref()
                .is_none_or(|old| !old.same_source(source))
        {
            return None;
        }
        let source = source.clone();
        let entry = messages.entries.get_mut(&message)?;
        let MessageTranslation::Translated {
            native,
            can_replace,
            ..
        } = &mut entry.shown
        else {
            return None;
        };
        if *native || !*can_replace {
            return None;
        }
        let content = entry.content.clone()?;
        *native = true;
        *can_replace = false;
        drop(messages);
        self.bump();
        Some((source, content))
    }

    /// A `MESSAGE_UPDATE` made in this client is about to reach it. One of this plugin's is
    /// withdrawn when the message was edited, deleted or translated again since it was queued.
    /// Another plugin's that carries the original keeps the translation; one with another text
    /// ends it.
    fn going_out(&self, payload: &mut Val) -> Verdict {
        let ours = payload.remove(LOCAL_MARK);
        let Some(d) = payload.get_mut("d") else {
            return if ours { Verdict::Drop } else { Verdict::Pass };
        };
        let Some(id) = d.id_at(&["id"]) else {
            return if ours { Verdict::Drop } else { Verdict::Pass };
        };
        let mut messages = self.lock();
        let replaced = messages.entries.get(&id).filter(|e| e.replaced());
        if ours {
            if messages.deleted.get(&id).is_some()
                || messages.channels.get(&id).copied() != d.id_at(&["channel_id"])
            {
                return Verdict::Drop;
            }
            let current = match replaced {
                Some(entry) => entry.about.as_ref().zip(entry.content.clone()),
                None => messages
                    .contents
                    .get(&id)
                    .and_then(|source| Some((source, source.original_patch()?))),
            };
            return if let Some((source, patch)) = current
                && source.current_text(d).as_ref() == Some(&patch)
                && source.write_update(d, &patch)
            {
                Verdict::Changed
            } else {
                Verdict::Drop
            };
        }
        let Some((entry, source)) = replaced.and_then(|e| Some((e, e.about.as_ref()?))) else {
            return Verdict::Pass;
        };
        let current = source.current_text(d);
        if current.is_none()
            && source
                .local_array()
                .is_none_or(|(key, _)| d.get(key).is_none())
        {
            return Verdict::Pass;
        }
        if current.is_some() && current == entry.content {
            return Verdict::Pass;
        }
        if current.is_some()
            && current == source.original_patch()
            && let Some(shown) = entry.content.as_ref()
        {
            let incoming = source
                .local_array()
                .and_then(|(key, _)| d.get(key))
                .cloned();
            if source.set_text(d, shown) {
                if let Some(snapshots) = incoming {
                    let snapshots = Arc::new(snapshots);
                    if let Some(about) =
                        messages.entries.get_mut(&id).and_then(|e| e.about.as_mut())
                    {
                        about.remember_array(snapshots.clone());
                    }
                    if let Some(cached) = messages.contents.get_mut(&id) {
                        cached.remember_array(snapshots);
                    }
                }
                return Verdict::Changed;
            }
        }
        messages.entries.remove(&id);
        drop(messages);
        self.bump();
        Verdict::Pass
    }

    fn deleted(&self, event: &Val) {
        let mut messages = self.lock();
        let mut changed = false;
        let mut remove = |id| {
            messages.deleted.insert(id, ());
            changed |= messages.channels.remove(&id).is_some();
            changed |= messages.entries.remove(&id).is_some();
            messages.contents.remove(&id);
        };
        if let Some(id) = event.id_at(&["id"]) {
            remove(id);
        } else if let Some(ids) = event.get("ids") {
            for id in ids.as_list().iter().filter_map(Val::snowflake) {
                remove(id);
            }
        }
        drop(messages);
        if changed {
            self.bump();
        }
    }
}

/// The translations of the built-in plugin, which a UI hook in the same process reads.
pub fn shared_translations() -> Arc<Translations> {
    static SHARED: OnceLock<Arc<Translations>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

/// Whether `autoTranslate` is on, shared with the chat bar in this process (and sent to the
/// loader by the proxy's menu list).
pub fn shared_auto() -> Arc<AtomicBool> {
    static SHARED: OnceLock<Arc<AtomicBool>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

pub struct Translate {
    manifest: Manifest,
    kept: Kept,
    translations: Arc<Translations>,
    /// Where the settings window was opened. Never infer this from the
    /// last rendered row, which can change while the window is open.
    scope: Mutex<(u64, Option<u64>)>,
    /// Which language dropdown of the window is open (`None`: all closed).
    open: Mutex<Option<&'static str>>,
    /// What the user typed in the open window's fields, until its button says what to do.
    typed: Mutex<Vec<(String, String)>>,
    /// Whether no `lang.<setting>` entry waits for its setting any more.
    settled: AtomicBool,
    /// The languages written to their settings in this run, with what each setting was before.
    moving: Mutex<HashMap<&'static str, String>>,
}

impl Translate {
    pub fn new() -> Translate {
        Translate::with_model(Arc::default())
    }

    /// The plugin, keeping what goes under messages in `translations`.
    pub fn with_model(translations: Arc<Translations>) -> Translate {
        Translate {
            manifest: {
                let mut m = Manifest::new(
                    PLUGIN_ID,
                    "Translate",
                    env!("CARGO_PKG_VERSION"),
                    "Translate messages, and optionally everything you send",
                );
                m.layers = vec![phoecord_core::Layer::Network, phoecord_core::Layer::Ui];
                m.authors = vec!["Cheterin Group".into(), "KAVALDi".into(), "Vrunnx".into()];
                m.vencord = Some("Translate".into());
                m.fetch = vec![HOST.into()];
                m.menu = vec![
                    MenuEntry::new(MENU_TRANSLATE, "menu-translate").with_icon("Language"),
                    MenuEntry::new(MENU_DISMISS, "menu-dismiss-translation").with_icon("Language"),
                    MenuEntry::new(MENU_SHOW_INLINE, "menu-show-translation-inline")
                        .with_icon("Language"),
                    MenuEntry::new(MENU_AUTO_TRANSLATE, "menu-auto-translate")
                        .with_icon("Language")
                        .in_menu(MenuKind::Channel),
                    MenuEntry::new(MENU_WINDOW, "menu-translate-window")
                        .with_icon("Language")
                        .in_menu(MenuKind::Channel),
                    MenuEntry::new(BUTTON, "chat-bar-translate")
                        .with_icon("Language")
                        .in_menu(MenuKind::ChatBar),
                ];
                m
            },
            kept: Kept::default(),
            translations,
            typed: Mutex::new(Vec::new()),
            settled: AtomicBool::new(false),
            moving: Mutex::default(),
            scope: Mutex::default(),
            open: Mutex::default(),
        }
    }

    /// `/phoecord translate` and `/phoecord autotranslate`.
    pub fn commands(&self) -> Vec<Box<dyn Subcommand>> {
        vec![
            kept_answer(
                PLUGIN_ID,
                "translate",
                "Translate a text or a message",
                &self.kept,
            )
            .option("text", "Text to translate", false)
            .option("message", "Message id or link to translate", false)
            .option(
                "to",
                "Language to translate to (default: receivedOutput)",
                false,
            )
            .option(
                "from",
                "Language to translate from (default: receivedInput)",
                false,
            )
            .boxed(),
            kept_answer(
                PLUGIN_ID,
                "autotranslate",
                "Translate your messages before sending: on or off",
                &self.kept,
            )
            .boxed(),
        ]
    }
}

impl Default for Translate {
    fn default() -> Self {
        Self::new()
    }
}

/// A translation: Vencord's `TranslationValue`.
#[derive(Debug, PartialEq)]
pub struct Translation {
    pub source_language: String,
    pub text: String,
}

/// A language setting: the window's choice on its way there (kv `lang.<key>`), else the setting,
/// else `default`.
fn configured(host: &dyn Host, key: &str, default: &str) -> String {
    host.kv_get(&format!("lang.{key}"))
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|s| !s.is_empty())
        .or_else(|| {
            host.setting(key)
                .and_then(|v| v.as_str().map(str::to_string))
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// Discord uses regional locales. Only emit codes supported by this provider.
fn interface_target(locale: &str) -> &'static str {
    let locale = locale.trim().replace('_', "-").to_ascii_lowercase();
    let mut parts = locale.split('-');
    let base = parts.next().unwrap_or("");
    match base {
        "zh" if parts.any(|p| matches!(p, "tw" | "hk" | "mo" | "hant")) => "zh-TW",
        "zh" => "zh-CN",
        "he" => "iw",
        "fil" => "tl",
        "nb" | "nn" => "no",
        "in" => "id",
        _ => GOOGLE_LANGUAGES
            .iter()
            .find(|(code, _)| *code == base && *code != "auto")
            .map_or("en", |(code, _)| *code),
    }
}

fn setting(host: &dyn Host, key: &str, default: &str) -> String {
    let value = configured(host, key, default);
    if key.ends_with("Output") && value.eq_ignore_ascii_case("interface") {
        host.setting(INTERFACE_LOCALE)
            .as_ref()
            .and_then(Val::as_str)
            .map_or("en", interface_target)
            .to_owned()
    } else {
        value
    }
}

/// The options a language setting's dropdown lists: `(code, shown name)`. Outputs start with
/// Discord's interface language (`interface`), inputs and outputs list Google's languages; only
/// inputs offer "Detect language" (`auto`).
fn language_options(key: &str, host: &dyn Host) -> Vec<(&'static str, String)> {
    let mut options = Vec::with_capacity(GOOGLE_LANGUAGES.len() + 1);
    if key.ends_with("Output") {
        options.push(("interface", host.t("language-interface", &[])));
    }
    let input = key.ends_with("Input");
    for (code, name) in GOOGLE_LANGUAGES {
        if *code == "auto" && !input {
            continue;
        }
        options.push((code, (*name).to_string()));
    }
    options
}

/// Vencord's `googleTranslate`.
pub fn google(
    host: &mut dyn Host,
    text: &str,
    from: &str,
    to: &str,
) -> Result<Translation, String> {
    let url = format!(
        "https://{HOST}/v1/translate?params.client=gtx&dataTypes=TRANSLATION&key={GOOGLE_KEY}\
         &query.sourceLanguage={}&query.targetLanguage={}&query.text={}",
        encode_component(from),
        encode_component(to),
        encode_component(text)
    );
    match host.fetch_with("GET", &url, &[], None)? {
        HostResponse {
            status: 200..=299,
            body: Some(b),
            ..
        } => {
            let code = b.str_at(&["sourceLanguage"]).unwrap_or("").to_string();
            let text = b
                .str_at(&["translation"])
                .ok_or("no translation in the answer")?
                .to_string();
            let name = language_name(&code).map_or(code, str::to_string);
            Ok(Translation {
                source_language: name,
                text,
            })
        }
        HostResponse { status, .. } => Err(format!("HTTP {status} ({from} -> {to})")),
    }
}

fn language_name(code: &str) -> Option<&'static str> {
    GOOGLE_LANGUAGES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, n)| *n)
}

/// A language as the user typed it: a code or a name ("German"), as Google's code.
fn language_code(typed: &str) -> Option<&'static str> {
    let t = typed.trim();
    GOOGLE_LANGUAGES
        .iter()
        .find(|(c, n)| c.eq_ignore_ascii_case(t) || n.eq_ignore_ascii_case(t))
        .map(|(c, _)| *c)
}

/// Whether sent messages are translated: the command's choice, else the setting.
fn auto_on(host: &dyn Host) -> bool {
    host.kv_get(KV_AUTO)
        .and_then(|v| v.as_bool())
        .or_else(|| host.setting(KV_AUTO).and_then(|v| v.as_bool()))
        .unwrap_or(false)
}

/// Prefer authored text, then a forwarded message. For embed-only messages
/// select readable fields explicitly. Do not send preview URLs, authors,
/// attachment metadata or the rest of the message object to the provider.
fn message_content(m: &Val) -> Option<CachedText> {
    let authored = m
        .get("type")
        .and_then(Val::as_i64)
        .is_none_or(|kind| matches!(kind, 0 | 19));
    if let Some(text) = m.str_at(&["content"]).filter(|s| !s.trim().is_empty()) {
        return Some(CachedText {
            text: text.to_owned(),
            from_embed: false,
            authored,
            snapshots: None,
            embed: None,
        });
    }
    if let Some(snapshots) = m.get("message_snapshots")
        && let Some(text) = snapshots
            .as_list()
            .first()
            .and_then(|s| s.str_at(&["message", "content"]))
            .filter(|s| !s.trim().is_empty())
    {
        return Some(CachedText {
            text: text.to_owned(),
            from_embed: false,
            authored: false,
            snapshots: authored.then(|| Arc::new(snapshots.clone())),
            embed: None,
        });
    }
    let embeds = m.get("embeds")?;
    let mut text = String::new();
    let mut left = 4000;
    let mut parts = Vec::new();
    let mut add = |index, field, path| {
        let part = EmbedPart { index, field, path };
        let Some(raw) = part.text(embeds).filter(|s| !s.trim().is_empty()) else {
            return;
        };
        let rich = embeds.as_list()[index]
            .str_at(&["type"])
            .is_none_or(|kind| kind == "rich");
        if authored && rich && raw.encode_utf16().count() <= part.limit() {
            parts.push(part);
        }
        if left <= 1 {
            return;
        }
        if !text.is_empty() {
            text.push('\n');
            left -= 1;
        }
        for c in raw.trim().chars().take(left) {
            text.push(c);
            left -= 1;
        }
    };
    for (index, e) in embeds.as_list().iter().take(10).enumerate() {
        add(index, None, &["title"]);
        add(index, None, &["description"]);
        if let Some(fields) = e.get("fields") {
            for field in 0..fields.as_list().len().min(25) {
                add(index, Some(field), &["name"]);
                add(index, Some(field), &["value"]);
            }
        }
        add(index, None, &["footer", "text"]);
    }
    let embed = (!parts.is_empty()).then(|| {
        text = parts
            .iter()
            .filter_map(|part| part.text(embeds))
            .collect::<Vec<_>>()
            .join("\n");
        EmbedTarget {
            original: Arc::new(embeds.clone()),
            parts,
        }
    });
    (!text.is_empty()).then_some(CachedText {
        text,
        from_embed: true,
        authored: false,
        snapshots: None,
        embed,
    })
}

/// Per-channel and per-server targets apply to explicit message actions
/// only. Outgoing automation and slash-command arguments are independent.
fn target(host: &dyn Host, channel: u64) -> String {
    let read = |scope: &str, id: u64| {
        host.kv_get(&format!("target.{scope}.{id}"))
            .and_then(|v| language_code(v.as_str()?))
            .filter(|&v| v != "auto")
            .map(str::to_owned)
    };
    read("channel", channel)
        .or_else(|| read("guild", host.channel_guild(channel)?))
        .unwrap_or_else(|| setting(host, "receivedOutput", "interface"))
}

/// The name to show for a user object: global name, else username.
fn mention_name(user: &Val) -> Option<String> {
    user.str_at(&["global_name"])
        .filter(|s| !s.is_empty())
        .or_else(|| user.str_at(&["username"]).filter(|s| !s.is_empty()))
        .map(str::to_string)
}

/// Keeps a user's name for later mention resolution.
fn remember_user(users: &mut Bounded<u64, String>, user: &Val) {
    if let (Some(id), Some(name)) = (user.id_at(&["id"]), mention_name(user)) {
        users.insert(id, name);
    }
}

/// Remember the local label of a role, thread or channel.
fn remember_name(names: &mut Bounded<u64, String>, item: &Val) {
    if let (Some(id), Some(name)) = (item.id_at(&["id"]), item.str_at(&["name"])) {
        names.insert(id, name.to_owned());
    }
}

/// Only the local client receives this partial update. Never submit an edit
/// request, change the edited timestamp, or replace attachments and reactions.
fn local_content(
    host: &mut dyn Host,
    channel: u64,
    id: u64,
    source: &CachedText,
    content: &TextPatch,
) {
    let mut d = Val::Map(Vec::new());
    d.set("id", Val::Str(id.to_string()));
    d.set("channel_id", Val::Str(channel.to_string()));
    if let Some(guild) = host.channel_guild(channel) {
        d.set("guild_id", Val::Str(guild.to_string()));
    }
    if !source.write_update(&mut d, content) {
        return;
    }
    let mut frame = Val::Map(Vec::new());
    frame.set("op", Val::Int(0));
    frame.set("t", Val::Str("MESSAGE_UPDATE".into()));
    frame.set("d", d);
    // Something newer may reach the client first: checked again when this one goes out.
    frame.set(LOCAL_MARK, Val::Bool(true));
    host.emit_dispatch(frame);
}

fn plain_text_part(part: &str) -> bool {
    !part.contains([
        '<', '>', '`', '*', '[', ']', '|', '\\', '\n', '\r', '_', '＿',
    ]) && !part.contains("://")
        && !part.contains("@everyone")
        && !part.contains("@here")
}

fn fits_message(text: &str) -> bool {
    // Keep the byte budget of the earlier 4,000 Unicode scalar limit.
    const MAX_INLINE_BYTES: usize = 16_000;
    !text.trim().is_empty() && text.len() <= MAX_INLINE_BYTES
}

fn heading(line: &str) -> Option<(&str, &str)> {
    let (marker, title) = line.split_once(' ')?;
    matches!(marker, "#" | "##" | "###").then_some((&line[..marker.len() + 1], title))
}

fn push_plain_inline(out: &mut String, text: &str) {
    for character in text.chars() {
        if "\\`*_~|[]#>+-.".contains(character) {
            out.push('\\');
        }
        out.push(character);
        if matches!(character, '@' | ':' | '<' | '.') {
            out.push('\u{200b}');
        }
    }
}

struct InlineCandidate {
    text: String,
    automatic: bool,
}

/// Keep heading markers confirmed by the original. Other card text stays inert.
fn inline_card_text(original: &str, text: &str) -> Option<InlineCandidate> {
    let text = row_text(text);
    let level = |line: &str| heading(line).map(|(marker, _)| marker.len());
    let keep_headings = !original.contains("```")
        && !text.contains("```")
        && original.lines().any(|line| heading(line).is_some())
        && original
            .lines()
            .filter_map(level)
            .eq(text.lines().filter_map(level));
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        if keep_headings && let Some((marker, title)) = heading(line) {
            out.push_str(marker);
            push_plain_inline(&mut out, title);
        } else {
            push_plain_inline(&mut out, line);
        }
    }
    fits_message(&out).then_some(InlineCandidate {
        text: out,
        automatic: keep_headings,
    })
}

/// Recover a plain post with headings when the translated lines still match the source layout.
/// Copy the source's blank lines and accept only headings and broadcast mentions it already had.
fn restore_heading_layout(
    original: &str,
    text: &str,
    plain_line: impl Fn(&str) -> bool,
) -> Option<String> {
    if !original.lines().any(|line| heading(line).is_some()) {
        return None;
    }
    let mut translated = text.lines().filter(|line| !line.trim().is_empty());
    let mut out = String::new();
    for line in original.split_inclusive('\n') {
        let content = line.trim_end_matches(['\r', '\n']);
        if !content.trim().is_empty() {
            let next = translated.next()?;
            if let Some((marker, title)) = heading(content) {
                let (next_marker, next_title) = heading(next)?;
                if marker != next_marker || !plain_line(title) || !plain_line(next_title) {
                    return None;
                }
            } else if matches!(content, "@everyone" | "@here") {
                if content != next {
                    return None;
                }
            } else if !plain_line(content) || !plain_line(next) {
                return None;
            }
            out.push_str(next);
        } else {
            out.push_str(content);
        }
        out.push_str(&line[content.len()..]);
    }
    translated.next().is_none().then_some(out)
}

/// Restore the original syntax only when each marker is present once and in order.
fn restore_markdown(text: &str, originals: &[String]) -> Option<String> {
    static MARKER: OnceLock<regex::Regex> = OnceLock::new();
    let marker = MARKER.get_or_init(|| {
        regex::Regex::new(r"[_＿]{2,}[ \t]*(?i:PC|ПК|РС)[ \t]*([0-9]+)[ \t]*[_＿]{2}")
            .expect("static translation marker")
    });
    let mut out = String::new();
    let mut tail = 0;
    let mut restored = 0;
    for (index, captures) in marker.captures_iter(text).enumerate() {
        let matched = captures.get(0)?;
        let part = &text[tail..matched.start()];
        if captures[1].parse::<usize>().ok() != Some(index) || !plain_text_part(part) {
            return None;
        }
        out.push_str(part);
        out.push_str(originals.get(index)?);
        tail = matched.end();
        restored += 1;
    }
    let rest = &text[tail..];
    if restored != originals.len() || !plain_text_part(rest) {
        return None;
    }
    out.push_str(rest);
    Some(out)
}

fn numbered_spans(spans: &[&str]) -> String {
    use std::fmt::Write as _;
    let mut request = String::new();
    for (index, span) in spans.iter().enumerate() {
        if index != 0 {
            request.push('\n');
        }
        write!(&mut request, "[{}] {span}", index + 1).expect("write to string");
    }
    request
}

/// Recover each numbered span even if the provider joins or wraps lines.
fn read_numbered_spans(reply: &str, count: usize) -> Option<Vec<String>> {
    static LABEL: OnceLock<regex::Regex> = OnceLock::new();
    let label = LABEL
        .get_or_init(|| regex::Regex::new(r"\[[ \t]*([0-9]+)[ \t]*\]").expect("static span label"));
    let mut spans = Vec::new();
    let mut start = 0;
    for (index, capture) in label.captures_iter(reply).enumerate() {
        let token = capture.get(0)?;
        let text = &reply[start..token.start()];
        if capture[1].parse::<usize>().ok()? != index + 1 || index >= count {
            return None;
        }
        if index == 0 {
            if !text.trim().is_empty() {
                return None;
            }
        } else {
            spans.push(text.split_whitespace().collect::<Vec<_>>().join(" "));
        }
        start = token.end();
    }
    spans.push(
        reply[start..]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    );
    (start != 0 && spans.len() == count).then_some(spans)
}

/// Send several text spans in one request. Split a batch if its labels are lost.
fn translate_span_batches(
    mut spans: &[&str],
    mut translate: impl FnMut(&str) -> Option<String>,
) -> Option<Vec<String>> {
    const MAX_BATCH_BYTES: usize = 2_800;
    const MAX_REQUESTS: usize = 6;
    let mut budget = MAX_REQUESTS;
    let mut translated = Vec::with_capacity(spans.len());
    while !spans.is_empty() {
        let mut bytes = 0;
        let count = spans
            .iter()
            .take_while(|span| {
                bytes += span.len() + 8;
                bytes <= MAX_BATCH_BYTES
            })
            .count()
            .max(1);
        let (batch, rest) = spans.split_at(count);
        spans = rest;
        let mut batches = vec![batch];
        while let Some(batch) = batches.pop() {
            budget = budget.checked_sub(1)?;
            let lines = if let [span] = batch {
                let reply = translate(span)?;
                Some(vec![reply.split_whitespace().collect::<Vec<_>>().join(" ")])
            } else {
                let reply = translate(&numbered_spans(batch))?;
                read_numbered_spans(&reply, batch.len())
            };
            if let Some(mut lines) = lines {
                if batch.len() > 1 {
                    // The provider can move words into an adjacent slot and leave one empty.
                    // Re-translate only that slot and its neighbors to avoid duplicate words.
                    let empty: Vec<_> = lines.iter().map(String::is_empty).collect();
                    for (index, line) in lines.iter_mut().enumerate() {
                        let first = index.saturating_sub(1);
                        let last = (index + 2).min(batch.len());
                        if empty[first..last].contains(&true) {
                            budget = budget.checked_sub(1)?;
                            let reply = translate(batch[index])?;
                            *line = reply.split_whitespace().collect::<Vec<_>>().join(" ");
                        }
                    }
                }
                if lines
                    .iter()
                    .any(|line| line.is_empty() || !plain_text_part(line))
                {
                    return None;
                }
                translated.extend(lines);
            } else if batch.len() > 1 {
                let (head, tail) = batch.split_at(batch.len() / 2);
                batches.extend([tail, head]);
            } else {
                return None;
            }
        }
    }
    Some(translated)
}

fn message_markup() -> &'static regex::Regex {
    static MARKUP: OnceLock<regex::Regex> = OnceLock::new();
    MARKUP.get_or_init(|| {
        regex::Regex::new(
            r"(?imxs)
            \|\|.*?(?:\|\||\z)|```.*?(?:```|\z)|`[^`\n]*`
            |<(?:@(?:!|&)?|\#|a?:[a-z0-9_]+:)[0-9]+>
            |<t:-?[0-9]+(?::[a-z])?>|</[^<>\n:]+:[0-9]+>
            |<https?://[^\s<>]+>|https?://[^\s<>|\x60*]+
            |(?:\r?\n)+
            |^[\x20\t]*(?:>{1,3}[\x20\t]+)?(?:[-+*]|[0-9]+\.|\#{1,3}|-\#)[\x20\t]+
            |^[\x20\t]*>{1,3}(?:[\x20\t]+|$)
            |^[\x20\t]+
            |\\.|[*_＿~]+|\[|\]\(|@(?:everyone|here)",
        )
        .expect("static message markup")
    })
}

/// Text to send for translation, interleaved with local-only syntax.
struct MarkupParts<'a> {
    spans: Vec<&'a str>,
    tokens: Vec<regex::Match<'a>>,
}

fn has_words(span: &str) -> bool {
    span.chars().any(char::is_alphabetic)
}

impl<'a> MarkupParts<'a> {
    fn new(raw: &'a str, markup: &regex::Regex) -> Self {
        let tokens: Vec<_> = markup.find_iter(raw).collect();
        let mut start = 0;
        let mut spans = Vec::with_capacity(tokens.len() + 1);
        for token in &tokens {
            spans.push(&raw[start..token.start()]);
            start = token.end();
        }
        spans.push(&raw[start..]);
        Self { spans, tokens }
    }

    fn words(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.spans
            .iter()
            .copied()
            .filter(|s| has_words(s))
            .map(str::trim)
    }

    fn render(
        &self,
        markup: &regex::Regex,
        translated: &mut impl Iterator<Item = String>,
        mut label: impl FnMut(usize, &str) -> Option<String>,
    ) -> Option<(String, String)> {
        let mut rendered = String::new();
        let mut card = String::new();
        for (index, span) in self.spans.iter().enumerate() {
            let start = rendered.len();
            if has_words(span) {
                rendered.push_str(&span[..span.len() - span.trim_start().len()]);
                rendered.push_str(&translated.next()?);
                rendered.push_str(&span[span.trim_end().len()..]);
            } else {
                rendered.push_str(span);
            }
            card.push_str(&rendered[start..]);
            if let Some(token) = self.tokens.get(index) {
                rendered.push_str(token.as_str());
                card.push_str(&label(index, token.as_str())?);
            }
        }
        markup
            .find_iter(&rendered)
            .map(|token| token.as_str())
            .eq(self.tokens.iter().map(|token| token.as_str()))
            .then_some((rendered, card))
    }
}

/// If the provider loses markers, translate only the text between source tokens.
fn translate_markup_parts(
    raw: &str,
    markup: &regex::Regex,
    labels: &[String],
    translate: impl FnMut(&str) -> Option<String>,
) -> Option<(String, String)> {
    let parts = MarkupParts::new(raw, markup);
    let words: Vec<_> = parts.words().collect();
    if parts.tokens.is_empty() || words.is_empty() {
        return None;
    }
    let mut translated = translate_span_batches(&words, translate)?.into_iter();
    parts.render(markup, &mut translated, |index, _| {
        labels.get(index).cloned()
    })
}

/// Puts the text of each marker back for the card. The provider may change a marker (`__ PC0 __`,
/// `__pc0__`, `__ПК0__`): one still told by its number is replaced too, another left out. The text
/// went out with no underscore of its own, so whatever stands at one is a marker. One pass: a name
/// or link that looks like a marker stays.
fn restore_tokens(text: &str, prefix: &str, values: &[String]) -> String {
    if values.is_empty() {
        return text.to_owned();
    }
    let markers = regex::Regex::new(&format!(
        r"{prefix}([0-9]+)__|[_＿]+\s*\p{{L}}{{1,4}}[_＿\s]*([0-9]+)(?:\s*[_＿]{{1,2}})?|\b(?i:PC|ПК|РС)[_＿\s]*([0-9]+)\s*[_＿]{{1,2}}"
    ))
    .expect("underscore prefix");
    markers
        .replace_all(text, |m: &regex::Captures<'_>| {
            (1..=3)
                .find_map(|i| m.get(i))
                .and_then(|n| values.get(n.as_str().parse::<usize>().ok()?))
                .cloned()
                .unwrap_or_default()
        })
        .into_owned()
}

/// Plain GPUI text has no Discord Markdown parser. Keep link destinations
/// visible, fold paired emphasis and leave code spans and bare URLs intact.
pub fn row_text(text: &str) -> String {
    static INLINE: OnceLock<regex::Regex> = OnceLock::new();
    let re=INLINE.get_or_init(||regex::Regex::new(r"(?is)```.*?```|`[^`\n]*`|\[([^\]\n]+)\]\((https?://[^\s]+)\)|https?://\S+|\*\*([^*\n]+)\*\*|__([^_\n]+)__|\*([^*\n]+)\*").expect("inline text"));
    re.replace_all(text, |m: &regex::Captures<'_>| {
        if let Some(label) = m.get(1) {
            return format!("{} ({})", label.as_str(), &m[2]);
        }
        (3..=5)
            .find_map(|i| m.get(i))
            .map_or(&m[0], |v| v.as_str())
            .to_owned()
    })
    .into_owned()
}

/// The command's answer: the translation with "Translated from …", or why there is none.
fn answer(host: &dyn Host, result: Result<Translation, String>) -> String {
    match result {
        Ok(tr) => host.t(
            "translate-result",
            &[("text", &tr.text), ("language", &tr.source_language)],
        ),
        Err(e) => host.t("translate-failed", &[("error", &e)]),
    }
}

fn is_send(method: &str, route: &str) -> bool {
    let seg: Vec<&str> = route.trim_matches('/').split('/').collect();
    method == "POST" && matches!(seg.as_slice(), ["channels", _, "messages"])
}

impl Translate {
    /// Flips `autoTranslate` (kept in the kv store); the new value.
    fn flip_auto(&self, host: &mut dyn Host) -> bool {
        let on = !auto_on(host);
        host.kv_set(KV_AUTO, Val::Bool(on));
        self.remember_auto(on);
        on
    }

    /// Tells the loader's chat bar that `autoTranslate` is `on`, for the built-in plugin only
    /// (the one over [`shared_translations`]; a test's own model leaves the shared one alone).
    fn remember_auto(&self, on: bool) {
        if Arc::ptr_eq(&self.translations, &shared_translations()) {
            shared_auto().store(on, Ordering::Relaxed);
        }
    }

    /// The window: auto-translate's state and the four languages as dropdowns ([`MENU_WINDOW`]),
    /// Vencord's Translate modal.
    fn window(&self, host: &mut dyn Host) {
        let auto = if auto_on(host) {
            "window-auto-on"
        } else {
            "window-auto-off"
        };
        let mut modal = Modal::new(WINDOW, host.t("window-title", &[])).text(host.t(auto, &[]));
        let open = *self.open.lock().unwrap_or_else(|e| e.into_inner());
        for (key, default, label) in LANGUAGES {
            let choices = language_options(key, host);
            let configured = configured(host, key, default);
            let picked = choices.iter().position(|(code, _)| *code == configured);
            let options: Vec<String> = choices.into_iter().map(|(_, name)| name).collect();
            modal = modal.with(ModalItem::Choice {
                action: format!("lang:{key}"),
                label: host.t(label, &[]),
                open: open == Some(key),
                options,
                picked,
            });
        }
        let (channel, guild) = *self.scope.lock().unwrap_or_else(|e| e.into_inner());
        let mut scoped = false;
        for (field, id, label) in [
            ("channel", Some(channel), "window-channel"),
            ("guild", guild, "window-guild"),
        ] {
            if let Some(id) = id.filter(|&id| id != 0) {
                scoped = true;
                let now = host
                    .kv_get(&format!("target.{field}.{id}"))
                    .and_then(|v| language_code(v.as_str()?))
                    .unwrap_or("-");
                modal = modal.field(field, format!("{} ({now})", host.t(label, &[])));
            }
        }
        if scoped {
            modal = modal.with(ModalItem::Muted(host.t("window-scope-hint", &[])));
        }
        let modal = modal
            .button(
                ModalButton::new(WINDOW_SAVE, host.t("window-save", &[])).tone(ButtonTone::Primary),
            )
            .button(ModalButton::new(
                WINDOW_AUTO,
                host.t("menu-auto-translate", &[]),
            ))
            .button(ModalButton::new(WINDOW_CLOSE, host.t("window-close", &[])));
        if let Err(e) = host.open_modal(modal) {
            host.log(&format!("translate: no window ({e})"));
            let body = host.t("window-not-here", &[]);
            host.notify("Translate", &body);
        }
    }

    /// A click on a language dropdown: its bar (`lang:<key>`) opens or closes its list; an
    /// option (`lang:<key>:<i>`) sets the language at once and closes the list, as Vencord's
    /// window does.
    fn pick_language(&self, host: &mut dyn Host, rest: &str) {
        let (key, index) = match rest.split_once(':') {
            Some((key, index)) => (key, index.parse::<usize>().ok()),
            None => (rest, None),
        };
        let Some((key, ..)) = LANGUAGES.iter().find(|(k, ..)| *k == key) else {
            return;
        };
        match index {
            None => {
                let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
                *open = (*open != Some(*key)).then_some(*key);
                drop(open);
                self.window(host);
            }
            Some(i) => {
                let choices = language_options(key, host);
                let Some((code, _)) = choices.get(i) else {
                    return;
                };
                {
                    let mut moving = self.moving.lock().unwrap_or_else(|e| e.into_inner());
                    moving.remove(*key);
                    self.settled.store(false, Ordering::Release);
                }
                host.kv_set(&format!("lang.{key}"), Val::Str((*code).into()));
                *self.open.lock().unwrap_or_else(|e| e.into_inner()) = None;
                self.settle(host);
                self.window(host);
            }
        }
    }

    fn typed_now(&self) -> MutexGuard<'_, Vec<(String, String)>> {
        self.typed.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Moves the window's languages (kv `lang.<setting>`) into their settings. An entry goes once
    /// its setting shows it, or shows another one the user picked on the settings page since.
    /// Where the setting cannot be written, the entry stands until the page changes it.
    fn settle(&self, host: &mut dyn Host) {
        if self.settled.load(Ordering::Acquire) {
            return;
        }
        let mut settled = true;
        let mut moving = self.moving.lock().unwrap_or_else(|e| e.into_inner());
        for (key, ..) in LANGUAGES {
            let kept = format!("lang.{key}");
            let text = |v: Option<Val>| v.and_then(|v| v.as_str().map(str::to_string));
            let Some(chosen) = text(host.kv_get(&kept)).filter(|s| !s.is_empty()) else {
                continue;
            };
            let shown = text(host.setting(key)).unwrap_or_default();
            if shown == chosen || moving.get(key).is_some_and(|before| *before != shown) {
                moving.remove(key);
                host.kv_set(&kept, Val::Str(String::new()));
                continue;
            }
            settled = false;
            if !moving.contains_key(key) {
                if let Err(e) = host.set_setting(key, Val::Str(chosen)) {
                    host.log(&format!(
                        "translate: {key} stays in the plugin's store ({e})"
                    ));
                }
                moving.insert(key, shown);
            }
        }
        self.settled.store(settled, Ordering::Release);
    }

    /// The window's "Save": keeps each typed language, tells the unknown ones.
    fn save(&self, host: &mut dyn Host) {
        let typed = std::mem::take(&mut *self.typed_now());
        for (field, value) in typed {
            let (channel, guild) = *self.scope.lock().unwrap_or_else(|e| e.into_inner());
            let scoped = match field.as_str() {
                "channel" => Some(channel),
                "guild" => guild,
                _ => None,
            };
            let key = if let Some(id) = scoped.filter(|&id| id != 0) {
                let key = format!("target.{field}.{id}");
                if value.trim() == "-" {
                    host.kv_set(&key, Val::Str(String::new()));
                    continue;
                }
                key
            } else if let Some((key, ..)) = LANGUAGES.iter().find(|(key, ..)| *key == field) {
                let mut moving = self.moving.lock().unwrap_or_else(|e| e.into_inner());
                moving.remove(key);
                self.settled.store(false, Ordering::Release);
                format!("lang.{field}")
            } else {
                continue;
            };
            if value.trim().is_empty() {
                continue;
            }
            if value.trim() == "-" {
                let default = LANGUAGES.iter().find(|(key, ..)| *key == field);
                let default = default.map_or("", |(_, default, _)| default);
                host.kv_set(&key, Val::Str(default.into()));
                continue;
            }
            if field.ends_with("Output") && value.trim().eq_ignore_ascii_case("interface") {
                host.kv_set(&key, Val::Str("interface".into()));
                continue;
            }
            match language_code(&value) {
                // Only the source may be "detect".
                Some(code) if code != "auto" || field.ends_with("Input") => {
                    host.kv_set(&key, Val::Str(code.into()));
                }
                _ => {
                    let body = host.t("translate-bad-language", &[("language", value.trim())]);
                    host.notify("Translate", &body);
                }
            }
        }
        self.settle(host);
    }

    fn run(&self, host: &mut dyn Host, inv: &Invocation) -> String {
        if inv.sub == "autotranslate" {
            let on = self.flip_auto(host);
            return host.t(
                if on {
                    "translate-auto-on"
                } else {
                    "translate-auto-off"
                },
                &[],
            );
        }
        let pair = |key: &str, default: &str, typed: Option<&str>| match typed {
            Some(t) => language_code(t)
                .map(str::to_string)
                .ok_or_else(|| t.to_string()),
            None => Ok(setting(host, key, default)),
        };
        let (from, to) = match (
            pair("receivedInput", "auto", inv.get("from")),
            pair("receivedOutput", "interface", inv.get("to")),
        ) {
            (Ok(f), Ok(t)) => (f, t),
            (Err(bad), _) | (_, Err(bad)) => {
                return host.t("translate-bad-language", &[("language", &bad)]);
            }
        };
        let result = match (inv.get("text"), inv.get("message")) {
            (Some(text), _) => google(host, text, &from, &to),
            (None, Some(m)) => {
                let Some((linked, id)) = message_ref(m) else {
                    return host.t("translate-bad-message", &[]);
                };
                let channel = inv
                    .get("channel")
                    .and_then(snowflake_arg)
                    .or(linked)
                    .or(inv.channel_id);
                let Some(channel) = channel else {
                    return host.t("translate-bad-message", &[]);
                };
                match self.translate_message(host, channel, id, &from, &to, false) {
                    Asked::Done(result) => result,
                    // Its row keeps what it shows; the answer may be in another language.
                    Asked::Refused(Refused::Replaced(original)) => {
                        self.provider(host, &original, &from, &to, false).0
                    }
                    Asked::Refused(Refused::Busy) => return host.t("translate-busy", &[]),
                    Asked::Refused(Refused::Unknown) | Asked::NoText => {
                        return host.t("translate-no-text", &[]);
                    }
                }
            }
            (None, None) => return host.t("translate-need-text", &[]),
        };
        answer(host, result)
    }

    /// Asks the provider for `raw`: the translation as plain text for the card, and as a message
    /// text when all of its markup came back in place.
    fn provider(
        &self,
        host: &mut dyn Host,
        raw: &str,
        from: &str,
        to: &str,
        inline: bool,
    ) -> (Result<Translation, String>, Option<String>) {
        // The provider needs the words, not Discord IDs, resolved names or link targets.
        let mut protected = Vec::new();
        let mut originals = Vec::new();
        let markup = message_markup();
        let plain_line = |line: &str| plain_text_part(line) && !markup.is_match(line);
        let plain_paragraphs = |text: &str| text.lines().all(plain_line);
        // Plain paragraphs need no markers. Send the line breaks as text so the
        // provider can keep the layout without having to preserve marker IDs.
        if inline && raw.contains('\n') && plain_paragraphs(raw) {
            let result = google(host, raw, from, to);
            let whole = result.as_ref().ok().and_then(|tr| {
                if !plain_paragraphs(&tr.text) {
                    host.log("translate: inline markup refused");
                    return None;
                }
                if !fits_message(&tr.text) {
                    host.log("translate: inline size refused");
                    return None;
                }
                Some(tr.text.clone())
            });
            return (result, whole);
        }
        let mut prefix = "__PC".to_owned();
        while raw.contains(&prefix) {
            prefix.push('_');
        }
        let text = markup.replace_all(raw, |m: &regex::Captures<'_>| {
            let key = format!("{prefix}{}__", protected.len());
            let local = self.card_token(&m[0]);
            originals.push(m[0].to_owned());
            protected.push(local);
            key
        });
        let mut whole = None;
        let result = google(host, &text, from, to).map(|mut tr| {
            let mut card = restore_tokens(&tr.text, &prefix, &protected);
            if inline {
                let restored = restore_markdown(&tr.text, &originals)
                    .filter(|text| {
                        markup
                            .find_iter(text)
                            .map(|token| token.as_str())
                            .eq(originals.iter().map(String::as_str))
                    })
                    .or_else(|| restore_heading_layout(raw, &card, plain_line))
                    .or_else(|| {
                        let heading_post = originals.iter().all(|token| {
                            let token = token.trim();
                            token.is_empty()
                                || matches!(token, "#" | "##" | "###" | "@here" | "@everyone")
                        });
                        if heading_post
                            && let Some(candidate) =
                                inline_card_text(raw, &card).filter(|candidate| candidate.automatic)
                        {
                            return Some(candidate.text);
                        }
                        let source = if from == "auto" {
                            language_code(&tr.source_language).unwrap_or(from)
                        } else {
                            from
                        };
                        let (rendered, recovered_card) =
                            translate_markup_parts(raw, markup, &protected, |span| {
                                google(host, span, source, to).ok().map(|tr| tr.text)
                            })?;
                        card = recovered_card;
                        Some(rendered)
                    });
                match restored {
                    Some(restored) if fits_message(&restored) => whole = Some(restored),
                    Some(_) => host.log("translate: inline size refused"),
                    None => host.log("translate: inline markup refused"),
                }
            }
            tr.text = card;
            tr
        });
        (result, whole)
    }

    fn card_token(&self, token: &str) -> String {
        if token.starts_with("||") {
            "▰▰▰".to_owned()
        } else if token.starts_with('<') {
            self.translations.display_text(token)
        } else {
            token.to_owned()
        }
    }

    fn translate_embed_fields(
        &self,
        host: &mut dyn Host,
        embed: &EmbedTarget,
        from: &str,
        to: &str,
    ) -> Option<(Translation, TextPatch)> {
        let markup = message_markup();
        let fields = embed
            .parts
            .iter()
            .map(|part| Some(MarkupParts::new(part.text(&embed.original)?, markup)))
            .collect::<Option<Vec<_>>>()?;
        let words: Vec<_> = fields.iter().flat_map(MarkupParts::words).collect();
        if words.is_empty() {
            return None;
        }
        let mut source_language = String::new();
        let mut translated = translate_span_batches(&words, |batch| {
            let tr = google(host, batch, from, to).ok()?;
            if source_language.is_empty() {
                source_language = tr.source_language;
            }
            Some(tr.text)
        })?
        .into_iter();
        let (rendered, cards): (Vec<_>, Vec<_>) = fields
            .iter()
            .map(|field| {
                field.render(markup, &mut translated, |_, token| {
                    Some(self.card_token(token))
                })
            })
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .unzip();
        let card = Translation {
            text: cards.join("\n"),
            source_language,
        };
        Some((card, TextPatch::Embed(rendered)))
    }

    /// Translates message `id` of `channel` and keeps what goes under it.
    fn translate_message(
        &self,
        host: &mut dyn Host,
        channel: u64,
        id: u64,
        from: &str,
        to: &str,
        local: bool,
    ) -> Asked {
        let channel = if channel != 0 {
            channel
        } else {
            self.translations.channel_of(id).unwrap_or(0)
        };
        // Reserve the entry atomically before doing any provider work.
        let (request, cached) = {
            let mut messages = self.translations.lock();
            let request = match messages.reserve(id, channel) {
                Ok(request) => request,
                Err(refused) => return Asked::Refused(refused),
            };
            let cached = messages.contents.get(&id).cloned();
            (request, cached)
        };
        self.translations.bump();
        let source = match cached {
            Some(source) => source,
            None => {
                let page = host.rest(
                    "GET",
                    &format!("/channels/{channel}/messages?limit=1&around={id}"),
                    None,
                );
                let found = match page {
                    Ok(HostResponse {
                        status: 200..=299,
                        body: Some(b),
                        ..
                    }) => b
                        .as_list()
                        .iter()
                        .find(|m| m.id_at(&["id"]) == Some(id))
                        .and_then(message_content),
                    _ => None,
                };
                let result = found.ok_or_else(|| host.t("translate-no-text", &[]));
                let mut messages = self.translations.lock();
                if !messages.is_pending(id, request) {
                    return Asked::NoText;
                }
                let text = match result {
                    Ok(text) => text,
                    Err(error) => {
                        messages.store(id, None, MessageTranslation::Failed { error });
                        drop(messages);
                        self.translations.bump();
                        return Asked::NoText;
                    }
                };
                messages.entries.get_mut(&id).expect("pending entry").about = Some(text.clone());
                messages.contents.insert(id, text.clone());
                text
            }
        };
        let inline = self.translations.in_rows() && source.replaceable() && channel != 0;
        let (result, ready_inline, candidate) = if inline
            && let Some(embed) = source.embed.as_ref().filter(|embed| embed.parts.len() > 1)
        {
            match self.translate_embed_fields(host, embed, from, to) {
                Some((card, patch)) if source.fits(&patch) => (Ok(card), true, Some(patch)),
                Some((card, _)) => {
                    host.log("translate: inline size refused");
                    (Ok(card), false, None)
                }
                None => {
                    host.log("translate: inline markup refused");
                    (
                        self.provider(host, &source.text, from, to, false).0,
                        false,
                        None,
                    )
                }
            }
        } else {
            let (result, whole) = self.provider(host, &source.text, from, to, inline);
            let whole = whole
                .map(|text| source.text_patch(text))
                .filter(|patch| source.fits(patch));
            let ready = whole.is_some();
            let candidate = whole.or_else(|| {
                if !inline {
                    return None;
                }
                inline_card_text(&source.text, &result.as_ref().ok()?.text)
                    .map(|candidate| source.text_patch(candidate.text))
                    .filter(|patch| source.fits(patch))
            });
            (result, ready, candidate)
        };
        let native = local && ready_inline;
        let shown = match &result {
            Ok(tr) => MessageTranslation::Translated {
                native,
                can_replace: !native && candidate.is_some(),
                text: tr.text.clone(),
                source_language: tr.source_language.clone(),
            },
            Err(error) => MessageTranslation::Failed {
                error: error.clone(),
            },
        };
        // A server edit while the provider was working invalidates the response.
        {
            let mut messages = self.translations.lock();
            if !messages.is_pending(id, request)
                || messages
                    .contents
                    .get(&id)
                    .is_none_or(|c| !c.same_source(&source))
                || messages
                    .channels
                    .get(&id)
                    .is_some_and(|known| *known != channel)
            {
                if messages.is_pending(id, request) {
                    messages.entries.remove(&id);
                    drop(messages);
                    self.translations.bump();
                }
                host.log("translate: stale result skipped");
                return Asked::Done(result);
            }
            messages.channels.insert(id, channel);
            messages.entries.insert(
                id,
                Entry {
                    about: Some(source.clone()),
                    shown,
                    request: None,
                    content: candidate.clone(),
                },
            );
        }
        self.translations.bump();
        if native && let Some(content) = candidate {
            local_content(host, channel, id, &source, &content);
            host.log("translate: native update queued");
        } else if local {
            host.log("translate: card fallback");
        }
        Asked::Done(result)
    }

    /// The menu's "Translate". Without rows that show it, the answer goes into the chat.
    fn clicked(&self, host: &mut dyn Host, channel: u64, id: u64) {
        let (from, to) = (
            setting(host, "receivedInput", "auto"),
            target(host, channel),
        );
        if id == 0
            || channel == 0
            || self
                .translations
                .channel_of(id)
                .is_some_and(|known| known != channel)
            // Without rows the earlier answer was a notice in the chat, which may be gone.
            || (self.translations.in_rows() && !self.translations.offers(MENU_TRANSLATE, id))
        {
            return;
        }
        host.log("translate: message action accepted");
        let local = self.translations.in_rows()
            && host
                .setting("replaceText")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
        let result = self.translate_message(host, channel, id, &from, &to, local);
        host.log(match &result {
            Asked::Done(Ok(_)) => "translate: translation ready",
            Asked::Done(Err(_)) => "translate: provider failed",
            Asked::Refused(_) => "translate: not translated again",
            Asked::NoText => "translate: no readable text",
        });
        if self.translations.in_rows() {
            return;
        }
        let text = match result {
            Asked::Done(result) => answer(host, result),
            // The click that is being answered says it.
            Asked::Refused(Refused::Busy) => return,
            Asked::Refused(_) | Asked::NoText => host.t("translate-no-text", &[]),
        };
        host.emit_dispatch(local_message(channel, &text));
    }

    /// `autoTranslate` on a message you send; whether it changed.
    fn outgoing(&self, host: &mut dyn Host, route: &str, body: &mut Val) -> bool {
        if !auto_on(host) {
            return false;
        }
        let Some(text) = body
            .str_at(&["content"])
            .filter(|t| !t.trim().is_empty())
            .map(str::to_string)
        else {
            return false;
        };
        let (from, to) = (
            setting(host, "sentInput", "auto"),
            setting(host, "sentOutput", "en"),
        );
        match google(host, &text, &from, &to) {
            Ok(tr) => {
                if let (Some(nonce), Some(channel)) =
                    (body.id_at(&["nonce"]), message_route_channel(route))
                {
                    self.translations.sending(
                        nonce,
                        Pending {
                            channel,
                            sent: tr.text.clone(),
                            original: text,
                            source_language: tr.source_language,
                        },
                    );
                }
                let new = body.get("content").expect("checked").str_like(&tr.text);
                body.set("content", new);
                true
            }
            Err(e) => {
                let title = host.t("translate-auto-failed-title", &[]);
                host.notify(&title, &e);
                false
            }
        }
    }
}

impl Plugin for Translate {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::RestRequest { method, route } => {
                is_interaction(method, route) || is_send(method, route)
            }
            EventKind::RestResponse { method, route } => {
                is_send(method, route) || lists_messages(method, route)
            }
            EventKind::Dispatch { name } => {
                matches!(
                    *name,
                    "MESSAGE_CREATE"
                        | "MESSAGE_UPDATE"
                        | DELETED_MESSAGES
                        | LOCAL_UPDATE
                        | "READY"
                        | "GUILD_CREATE"
                        | "CHANNEL_CREATE"
                        | "CHANNEL_UPDATE"
                        | "THREAD_CREATE"
                        | "THREAD_UPDATE"
                        | "GUILD_ROLE_CREATE"
                        | "GUILD_ROLE_UPDATE"
                )
            }
            EventKind::Ui { name } => matches!(
                *name,
                "menu_action"
                    | "channel_menu_action"
                    | "chat_bar_action"
                    | "modal_field"
                    | "modal_action"
                    | "modal_closed"
            ),
            _ => false,
        }
    }

    /// For the ids of auto-translated messages and edits of translated ones.
    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        self.settle(host);
        self.remember_auto(auto_on(host));
        match event {
            Event::Ui(UiEvent::MenuAction {
                entry: MENU_TRANSLATE,
                channel_id,
                message_id,
            }) => self.clicked(host, channel_id, message_id),
            Event::Ui(UiEvent::MenuAction {
                entry: MENU_SHOW_INLINE,
                message_id,
                channel_id,
            }) => {
                if self.translations.in_rows()
                    && let Some((source, content)) =
                        self.translations.show_inline(message_id, channel_id)
                {
                    local_content(host, channel_id, message_id, &source, &content);
                    host.log("translate: native update queued");
                }
            }
            Event::Ui(UiEvent::MenuAction {
                entry: MENU_DISMISS,
                message_id,
                channel_id,
            }) => {
                let Some(replaced) = self.translations.hide(message_id, channel_id) else {
                    return Verdict::Pass;
                };
                if let Some(original) = replaced
                    && let Some(patch) = original.original_patch()
                {
                    local_content(host, channel_id, message_id, &original, &patch);
                    host.log("translate: native restore queued");
                }
                host.log("translate: translation dismissed");
            }
            Event::Ui(UiEvent::ChannelMenuAction {
                entry: MENU_AUTO_TRANSLATE,
                ..
            }) => {
                self.flip_auto(host);
            }
            Event::Ui(UiEvent::ChannelMenuAction {
                entry: MENU_WINDOW,
                channel_id,
                guild_id,
            }) => {
                *self.scope.lock().unwrap_or_else(|e| e.into_inner()) =
                    (channel_id, host.channel_guild(channel_id).or(guild_id));
                *self.open.lock().unwrap_or_else(|e| e.into_inner()) = None;
                self.typed_now().clear();
                self.window(host);
            }
            Event::Ui(UiEvent::ChatBarAction { entry: BUTTON }) => {
                // The composer's button opens the window for the global settings (no channel or
                // server override, as Vencord's modal), not wherever the channel menu last was.
                *self.scope.lock().unwrap_or_else(|e| e.into_inner()) = (0, None);
                *self.open.lock().unwrap_or_else(|e| e.into_inner()) = None;
                self.typed_now().clear();
                self.window(host);
            }
            Event::Ui(UiEvent::ModalField {
                modal: WINDOW,
                field,
                value,
            }) => self.typed_now().push((field.into(), value.into())),
            Event::Ui(UiEvent::ModalAction {
                modal: WINDOW,
                action,
            }) => {
                if let Some(rest) = action.strip_prefix("lang:") {
                    self.pick_language(host, rest);
                } else {
                    match action {
                        WINDOW_SAVE => self.save(host),
                        WINDOW_AUTO => {
                            // The overrides typed so far are kept too; the window reopens with
                            // both.
                            self.save(host);
                            self.flip_auto(host);
                            *self.open.lock().unwrap_or_else(|e| e.into_inner()) = None;
                            self.window(host);
                        }
                        _ => self.typed_now().clear(),
                    }
                }
            }
            Event::Ui(UiEvent::ModalClosed { modal: WINDOW, .. }) => {
                self.typed_now().clear();
                *self.open.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            Event::Dispatch { name, payload, .. } => match name {
                DELETED_MESSAGES => self.translations.deleted(dispatch_data(payload)),
                LOCAL_UPDATE => return self.translations.going_out(payload),
                "READY" | "GUILD_CREATE" | "CHANNEL_CREATE" | "CHANNEL_UPDATE"
                | "THREAD_CREATE" | "THREAD_UPDATE" | "GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE" => {
                    self.translations.directory(name, dispatch_data(payload))
                }
                "MESSAGE_CREATE" => {
                    self.translations.seen(dispatch_data(payload), false);
                    self.translations.named(dispatch_data(payload))
                }
                "MESSAGE_UPDATE" => {
                    let message = dispatch_data(payload);
                    if message.get("content").is_some()
                        || message.get("message_snapshots").is_some()
                    {
                        self.translations.seen(message, true);
                    }
                    self.translations.updated(message)
                }
                _ => {}
            },
            Event::RestResponse {
                method,
                route,
                status: 200..=299,
                body,
            } if is_send(method, route) => self.translations.named(body),
            Event::RestResponse {
                method,
                route,
                status: 200..=299,
                body,
            } if lists_messages(method, route) => {
                for message in body.as_list() {
                    self.translations.seen(message, false);
                }
            }
            Event::RestRequest {
                method,
                route,
                body: Some(body),
            } => {
                if is_send(method, route) {
                    if self.outgoing(host, route, body) {
                        return Verdict::Changed;
                    }
                } else if is_interaction(method, route)
                    && let Some(inv) = invocation(body)
                    && (inv.sub == "translate" || inv.sub == "autotranslate")
                {
                    let answer = self.run(host, &inv);
                    *self.kept.lock() = Some(answer);
                }
            }
            _ => {}
        }
        Verdict::Pass
    }
}

/// Google Translate's language codes and names (Vencord's `GoogleLanguages`, from
/// `src/plugins/translate/languages.ts`).
pub const GOOGLE_LANGUAGES: &[(&str, &str)] = &[
    ("auto", "Detect language"),
    ("af", "Afrikaans"),
    ("sq", "Albanian"),
    ("am", "Amharic"),
    ("ar", "Arabic"),
    ("hy", "Armenian"),
    ("as", "Assamese"),
    ("ay", "Aymara"),
    ("az", "Azerbaijani"),
    ("bm", "Bambara"),
    ("eu", "Basque"),
    ("be", "Belarusian"),
    ("bn", "Bengali"),
    ("bho", "Bhojpuri"),
    ("bs", "Bosnian"),
    ("bg", "Bulgarian"),
    ("ca", "Catalan"),
    ("ceb", "Cebuano"),
    ("ny", "Chichewa"),
    ("zh-CN", "Chinese (Simplified)"),
    ("zh-TW", "Chinese (Traditional)"),
    ("co", "Corsican"),
    ("hr", "Croatian"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("dv", "Dhivehi"),
    ("doi", "Dogri"),
    ("nl", "Dutch"),
    ("en", "English"),
    ("eo", "Esperanto"),
    ("et", "Estonian"),
    ("ee", "Ewe"),
    ("tl", "Filipino"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("fy", "Frisian"),
    ("gl", "Galician"),
    ("ka", "Georgian"),
    ("de", "German"),
    ("el", "Greek"),
    ("gn", "Guarani"),
    ("gu", "Gujarati"),
    ("ht", "Haitian Creole"),
    ("ha", "Hausa"),
    ("haw", "Hawaiian"),
    ("iw", "Hebrew"),
    ("hi", "Hindi"),
    ("hmn", "Hmong"),
    ("hu", "Hungarian"),
    ("is", "Icelandic"),
    ("ig", "Igbo"),
    ("ilo", "Ilocano"),
    ("id", "Indonesian"),
    ("ga", "Irish"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("jw", "Javanese"),
    ("kn", "Kannada"),
    ("kk", "Kazakh"),
    ("km", "Khmer"),
    ("rw", "Kinyarwanda"),
    ("gom", "Konkani"),
    ("ko", "Korean"),
    ("kri", "Krio"),
    ("ku", "Kurdish (Kurmanji)"),
    ("ckb", "Kurdish (Sorani)"),
    ("ky", "Kyrgyz"),
    ("lo", "Lao"),
    ("la", "Latin"),
    ("lv", "Latvian"),
    ("ln", "Lingala"),
    ("lt", "Lithuanian"),
    ("lg", "Luganda"),
    ("lb", "Luxembourgish"),
    ("mk", "Macedonian"),
    ("mai", "Maithili"),
    ("mg", "Malagasy"),
    ("ms", "Malay"),
    ("ml", "Malayalam"),
    ("mt", "Maltese"),
    ("mi", "Maori"),
    ("mr", "Marathi"),
    ("mni-Mtei", "Meiteilon (Manipuri)"),
    ("lus", "Mizo"),
    ("mn", "Mongolian"),
    ("my", "Myanmar (Burmese)"),
    ("ne", "Nepali"),
    ("no", "Norwegian"),
    ("or", "Odia (Oriya)"),
    ("om", "Oromo"),
    ("ps", "Pashto"),
    ("fa", "Persian"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("pa", "Punjabi"),
    ("qu", "Quechua"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sm", "Samoan"),
    ("sa", "Sanskrit"),
    ("gd", "Scots Gaelic"),
    ("nso", "Sepedi"),
    ("sr", "Serbian"),
    ("st", "Sesotho"),
    ("sn", "Shona"),
    ("sd", "Sindhi"),
    ("si", "Sinhala"),
    ("sk", "Slovak"),
    ("sl", "Slovenian"),
    ("so", "Somali"),
    ("es", "Spanish"),
    ("su", "Sundanese"),
    ("sw", "Swahili"),
    ("sv", "Swedish"),
    ("tg", "Tajik"),
    ("ta", "Tamil"),
    ("tt", "Tatar"),
    ("te", "Telugu"),
    ("th", "Thai"),
    ("ti", "Tigrinya"),
    ("ts", "Tsonga"),
    ("tr", "Turkish"),
    ("tk", "Turkmen"),
    ("ak", "Twi"),
    ("uk", "Ukrainian"),
    ("ur", "Urdu"),
    ("ug", "Uyghur"),
    ("uz", "Uzbek"),
    ("vi", "Vietnamese"),
    ("cy", "Welsh"),
    ("xh", "Xhosa"),
    ("yi", "Yiddish"),
    ("yo", "Yoruba"),
    ("zu", "Zulu"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Args;
    use crate::testutil::{Rec, j, tr};
    use std::sync::Arc;

    #[test]
    fn interface_tracks_discord_without_overwriting_explicit_targets() {
        for (locale, expected) in [
            ("ru", "ru"),
            ("en-GB", "en"),
            ("pt-BR", "pt"),
            ("es-419", "es"),
            ("zh_Hant_HK", "zh-TW"),
            ("zh-CN", "zh-CN"),
            ("zh-TW", "zh-TW"),
            ("nb-NO", "no"),
            ("fil", "tl"),
            ("he", "iw"),
            ("uk", "uk"),
            ("auto", "en"),
            ("invalid", "en"),
        ] {
            assert_eq!(interface_target(locale), expected);
            assert!(language_name(expected).is_some());
        }
        let mut h = Rec::default().with(INTERFACE_LOCALE, Val::Str("ru".into()));
        assert_eq!(target(&h, 8), "ru");
        h.settings
            .insert("sentOutput".into(), Val::Str("interface".into()));
        assert_eq!(setting(&h, "sentOutput", "en"), "ru");
        h.settings
            .insert("sentOutput".into(), Val::Str("en".into()));
        h.settings
            .insert(INTERFACE_LOCALE.into(), Val::Str("pt-BR".into()));
        assert_eq!(target(&h, 8), "pt");
        assert_eq!(setting(&h, "sentOutput", "en"), "en");
        h.kv_set("lang.receivedOutput", Val::Str("de".into()));
        assert_eq!(target(&h, 8), "de");
        h.kv_set("lang.receivedOutput", Val::Str("interface".into()));
        assert_eq!(target(&h, 8), "pt");
    }

    fn url(from: &str, to: &str, text: &str) -> String {
        format!(
            "https://{HOST}/v1/translate?params.client=gtx&dataTypes=TRANSLATION&key={GOOGLE_KEY}\
             &query.sourceLanguage={from}&query.targetLanguage={to}&query.text={text}"
        )
    }

    fn run(p: &Translate, h: &mut Rec, sub: &str, opts: &[(&str, &str)]) -> String {
        let options: Vec<String> = opts
            .iter()
            .map(|(k, v)| {
                format!(
                    r#"{{"type":3,"name":"{k}","value":{}}}"#,
                    serde_json::to_string(v).unwrap()
                )
            })
            .collect();
        let mut body = j(&format!(
            r#"{{"type":2,"channel_id":"9","data":{{"name":"phoecord","options":[{{"type":1,"name":"{sub}","options":[{}]}}]}}}}"#,
            options.join(",")
        ));
        p.on_event(
            h,
            Event::RestRequest {
                method: "POST",
                route: "/interactions",
                body: Some(&mut body),
            },
        );
        let cmds = p.commands();
        cmds.iter()
            .find(|c| c.name() == sub)
            .unwrap()
            .run(h, &Args { options: vec![] })
    }

    #[test]
    fn translates_a_text_and_names_the_source_language() {
        let p = Translate::new();
        let mut h = Rec::default().answer_fetch(
            "GET",
            &url("auto", "en", "Hallo%20Welt"),
            200,
            r#"{"translation":"Hello world","sourceLanguage":"de"}"#,
        );
        assert_eq!(
            run(&p, &mut h, "translate", &[("text", "Hallo Welt")]),
            "Hello world\n-# Translated from German"
        );
        assert!(h.fetch_calls[0].1.is_empty(), "no extra headers");
    }

    #[test]
    fn translates_a_message_by_link_with_typed_languages() {
        let p = Translate::new();
        let mut h = Rec::default()
            .answer(
                "GET",
                "/channels/8/messages?limit=1&around=5",
                200,
                r#"[{"id":"5","content":"","message_snapshots":[{"message":{"content":"Bonjour"}}]}]"#,
            )
            .answer_fetch(
                "GET",
                &url("fr", "ru", "Bonjour"),
                200,
                r#"{"translation":"Привет","sourceLanguage":"fr"}"#,
            );
        let out = run(
            &p,
            &mut h,
            "translate",
            &[
                ("message", "https://discord.com/channels/1/8/5"),
                ("to", "Russian"),
                ("from", "fr"),
            ],
        );
        assert_eq!(out, "Привет\n-# Translated from French");
        assert!(
            run(&p, &mut h, "translate", &[("text", "x"), ("to", "Elvish")]).contains("Elvish")
        );
        assert!(run(&p, &mut h, "translate", &[]).contains("Give"));
    }

    #[test]
    fn auto_translate_rewrites_sent_messages_and_the_command_flips_it() {
        let p = Translate::new();
        let mut h = Rec::default()
            .with("sentOutput", Val::Str("es".into()))
            .answer_fetch(
                "GET",
                &url("auto", "es", "hi"),
                200,
                r#"{"translation":"hola","sourceLanguage":"en"}"#,
            );
        let send = |p: &Translate, h: &mut Rec, text: &str| {
            let mut body = j(&format!(r#"{{"content":"{text}","nonce":"1"}}"#));
            let v = p.on_event(
                h,
                Event::RestRequest {
                    method: "POST",
                    route: "/channels/9/messages",
                    body: Some(&mut body),
                },
            );
            (v, body.str_at(&["content"]).unwrap().to_string())
        };
        assert_eq!(
            send(&p, &mut h, "hi"),
            (Verdict::Pass, "hi".into()),
            "off by default"
        );
        assert_eq!(
            run(&p, &mut h, "autotranslate", &[]),
            "Auto-translate is **on**: your messages are translated before they are sent."
        );
        assert_eq!(send(&p, &mut h, "hi"), (Verdict::Changed, "hola".into()));
        // A failure sends the message as written and says why.
        assert_eq!(send(&p, &mut h, "other"), (Verdict::Pass, "other".into()));
        assert_eq!(h.notes.len(), 1);
        assert!(run(&p, &mut h, "autotranslate", &[]).contains("off"));
    }

    #[test]
    fn the_language_table_is_vencords() {
        assert_eq!(GOOGLE_LANGUAGES.len(), 134);
        assert_eq!(language_name("auto"), Some("Detect language"));
        assert_eq!(language_code("german"), Some("de"));
        assert_eq!(language_code("zh-CN"), Some("zh-CN"));
    }

    fn with_model() -> (Arc<Translations>, Translate) {
        let model = Arc::new(Translations::default());
        let p = Translate::with_model(model.clone());
        (model, p)
    }

    fn translated(text: &str, language: &str, can_replace: bool) -> Option<MessageTranslation> {
        Some(MessageTranslation::Translated {
            native: false,
            can_replace,
            text: text.into(),
            source_language: language.into(),
        })
    }

    /// Answers for message 5 of channel 8 ("Bonjour") and its translation into English.
    fn bonjour() -> Rec {
        Rec::default()
            .answer(
                "GET",
                "/channels/8/messages?limit=1&around=5",
                200,
                r#"[{"id":"5","content":"Bonjour"}]"#,
            )
            .answer_fetch(
                "GET",
                &url("auto", "en", "Bonjour"),
                200,
                r#"{"translation":"Hello","sourceLanguage":"fr"}"#,
            )
    }

    fn replacing(h: &mut Rec) {
        h.settings.insert("replaceText".into(), Val::Bool(true));
    }

    const ORIGINAL: &str = r#"{"id":"5","channel_id":"8","content":"Bonjour"}"#;

    /// Message 5 of channel 8 seen, translated and shown as "Hello" in place of "Bonjour".
    fn replaced() -> (Arc<Translations>, Translate, Rec) {
        let (model, p) = with_model();
        model.show_in_rows();
        let mut h = bonjour();
        replacing(&mut h);
        gateway(&p, &mut h, "MESSAGE_CREATE", ORIGINAL);
        click(&p, &mut h, 5);
        assert!(model.lock().entries.get(&5).unwrap().replaced());
        (model, p, h)
    }

    #[test]
    fn your_own_message_can_show_and_restore_its_translation() {
        let original = "Bonjour.\nMerci.";
        let translated = "Hello.\nThank you.";
        for (author, automatic) in [(70, true), (70, false), (80, true), (80, false)] {
            let (model, p) = with_model();
            model.show_in_rows();
            let reply =
                serde_json::json!({"translation":translated,"sourceLanguage":"fr"}).to_string();
            let mut h = Rec::default().answer_fetch(
                "GET",
                &url("auto", "en", &encode_component(original)),
                200,
                &reply,
            );
            h.settings
                .insert("replaceText".into(), Val::Bool(automatic));
            (h.self_id, h.other_accounts) = (Some(70), vec![80]);
            let body = serde_json::json!({
                "id":"5", "channel_id":"8", "content":original,
                "author":{"id":author.to_string()}, "attachments":[{"id":"11","filename":"image.png"}]
            }).to_string();
            gateway(&p, &mut h, "MESSAGE_CREATE", &body);
            click(&p, &mut h, 5);
            if !automatic {
                assert!(h.dispatched.is_empty());
                assert!(matches!(
                    model.get(5),
                    Some(MessageTranslation::Translated {
                        can_replace: true,
                        ..
                    })
                ));
                p.on_event(
                    &mut h,
                    Event::Ui(UiEvent::MenuAction {
                        entry: MENU_SHOW_INLINE,
                        message_id: 5,
                        channel_id: 8,
                    }),
                );
            }
            let mut update = h.dispatched.pop().unwrap();
            assert_eq!(goes_out(&p, &mut h, &mut update), Verdict::Changed);
            assert_eq!(update.str_at(&["d", "content"]), Some(translated));
            assert!(update.at(&["d", "attachments"]).is_none());
            assert!(
                h.rest_calls.is_empty(),
                "translation does not submit an edit"
            );

            let mut save = j(&serde_json::json!({"content":translated}).to_string());
            let event = Event::RestRequest {
                method: "PATCH",
                route: "/channels/8/messages/5",
                body: Some(&mut save),
            };
            assert_eq!(p.on_event(&mut h, event), Verdict::Pass);
            assert_eq!(save.str_at(&["content"]), Some(translated));

            dismiss(&p, &mut h);
            let mut restore = h.dispatched.pop().unwrap();
            assert_eq!(goes_out(&p, &mut h, &mut restore), Verdict::Changed);
            assert_eq!(restore.str_at(&["d", "content"]), Some(original));
            assert_eq!(h.fetch_calls.len(), 1);
        }
    }

    fn dismiss(p: &Translate, h: &mut Rec) {
        let event = UiEvent::MenuAction {
            entry: MENU_DISMISS,
            channel_id: 8,
            message_id: 5,
        };
        p.on_event(h, Event::Ui(event));
    }

    /// Offers a queued update as the transport does when it goes out.
    fn goes_out(p: &Translate, h: &mut Rec, payload: &mut Val) -> Verdict {
        assert!(p.wants(&EventKind::Dispatch { name: LOCAL_UPDATE }));
        let event = Event::Dispatch {
            name: LOCAL_UPDATE,
            payload,
            extra: &mut Vec::new(),
        };
        p.on_event(h, event)
    }

    fn history(p: &Translate, h: &mut Rec, page: &str) {
        let event = Event::RestResponse {
            method: "GET",
            route: "/channels/8/messages",
            status: 200,
            body: &mut j(page),
        };
        assert_eq!(p.on_event(h, event), Verdict::Pass);
    }

    fn click(p: &Translate, h: &mut Rec, message_id: u64) {
        let event = UiEvent::MenuAction {
            entry: MENU_TRANSLATE,
            channel_id: 8,
            message_id,
        };
        assert_eq!(p.on_event(h, Event::Ui(event)), Verdict::Pass);
    }

    fn gateway(p: &Translate, h: &mut Rec, name: &str, d: &str) {
        let mut payload = j(&format!(r#"{{"op":0,"t":"{name}","d":{d}}}"#));
        let event = Event::Dispatch {
            name,
            payload: &mut payload,
            extra: &mut Vec::new(),
        };
        assert_eq!(p.on_event(h, event), Verdict::Pass);
    }

    #[test]
    fn the_channel_menu_entry_flips_auto_translate_and_the_model_shows_it() {
        let (_model, p) = with_model();
        let mut h = Rec::default();
        assert!(
            p.manifest()
                .menu
                .iter()
                .any(|e| e.id == MENU_AUTO_TRANSLATE && e.menu == MenuKind::Channel)
        );
        assert!(p.wants(&EventKind::Ui {
            name: "channel_menu_action"
        }));
        let flip = |p: &Translate, h: &mut Rec| {
            let event = UiEvent::ChannelMenuAction {
                entry: MENU_AUTO_TRANSLATE,
                channel_id: 8,
                guild_id: None,
            };
            assert_eq!(p.on_event(h, Event::Ui(event)), Verdict::Pass);
        };
        flip(&p, &mut h);
        assert_eq!(h.kv_get(KV_AUTO).and_then(|v| v.as_bool()), Some(true));
        // The command and the menu entry share the one switch.
        assert!(run(&p, &mut h, "autotranslate", &[]).contains("off"));
        flip(&p, &mut h);
    }

    #[test]
    fn the_composer_button_opens_the_global_window_and_auto_stays_shared() {
        let (_model, p) = with_model();
        let mut h = Rec {
            draws_modals: true,
            ..Rec::default()
        };
        let button = p
            .manifest()
            .menu
            .iter()
            .find(|e| e.id == BUTTON && e.menu == MenuKind::ChatBar)
            .expect("the composer's chat bar entry");
        assert_eq!(button.icon.as_deref(), Some("Language"));
        assert!(p.wants(&EventKind::Ui {
            name: "chat_bar_action"
        }));
        // A channel menu opened first keeps its server and channel overrides; the composer's
        // button opens the global window (Vencord's modal) without them.
        let channel = UiEvent::ChannelMenuAction {
            entry: MENU_WINDOW,
            channel_id: 8,
            guild_id: Some(3),
        };
        assert_eq!(p.on_event(&mut h, Event::Ui(channel)), Verdict::Pass);
        let click = UiEvent::ChatBarAction { entry: BUTTON };
        assert_eq!(p.on_event(&mut h, Event::Ui(click)), Verdict::Pass);
        let window = h.modals.last().unwrap();
        assert_eq!(window.id, WINDOW);
        assert!(window.body.iter().all(|item| !matches!(
            item,
            ModalItem::Field { id, .. } if id == "channel" || id == "guild"
        )));
        // The window's auto button flips the same switch the channel menu's entry does.
        let auto = UiEvent::ModalAction {
            modal: WINDOW,
            action: WINDOW_AUTO,
        };
        assert_eq!(p.on_event(&mut h, Event::Ui(auto)), Verdict::Pass);
        assert_eq!(h.kv_get(KV_AUTO).and_then(|v| v.as_bool()), Some(true));
        assert_eq!(
            h.modals.last().unwrap().body[0],
            ModalItem::Text(tr("", "window-auto-on", &[]))
        );
        let flip = UiEvent::ChannelMenuAction {
            entry: MENU_AUTO_TRANSLATE,
            channel_id: 0,
            guild_id: None,
        };
        assert_eq!(p.on_event(&mut h, Event::Ui(flip)), Verdict::Pass);
        assert_eq!(h.kv_get(KV_AUTO).and_then(|v| v.as_bool()), Some(false));
    }

    #[test]
    fn the_builtin_model_carries_auto_translate_to_the_chat_bar() {
        let p = Translate::with_model(shared_translations());
        let mut h = Rec::default();
        let flip = UiEvent::ChannelMenuAction {
            entry: MENU_AUTO_TRANSLATE,
            channel_id: 0,
            guild_id: None,
        };
        assert_eq!(p.on_event(&mut h, Event::Ui(flip)), Verdict::Pass);
        assert!(shared_auto().load(Ordering::Relaxed));
        assert_eq!(p.on_event(&mut h, Event::Ui(flip)), Verdict::Pass);
        assert!(!shared_auto().load(Ordering::Relaxed));
    }

    #[test]
    fn the_window_and_the_settings_page_set_the_same_language() {
        const KEY: &str = "receivedOutput";
        let (_model, p) = with_model();
        let any = |p: &Translate, h: &mut Rec| {
            let entry = "of_another_plugin";
            let click = UiEvent::ChannelMenuAction {
                entry,
                channel_id: 8,
                guild_id: None,
            };
            p.on_event(h, Event::Ui(click));
        };
        let type_in = |p: &Translate, h: &mut Rec, value: &str| {
            for event in [
                UiEvent::ModalField {
                    modal: WINDOW,
                    field: KEY,
                    value,
                },
                UiEvent::ModalAction {
                    modal: WINDOW,
                    action: WINDOW_SAVE,
                },
            ] {
                p.on_event(h, Event::Ui(event));
            }
        };
        let lang = |code: &str| Val::Str(code.into());
        // The window's choice of before: in the store alone, over the page's "fr".
        let mut h = Rec::default().with(KEY, lang("fr"));
        h.kv_set("lang.receivedOutput", lang("de"));
        any(&p, &mut h);
        any(&p, &mut h);
        assert_eq!(h.written, [(KEY.to_string(), lang("de"))], "written once");
        assert_eq!(setting(&h, KEY, "interface"), "de", "it stays in use");
        h.settings.insert(KEY.into(), lang("de"));
        any(&p, &mut h);
        // From here on the page's choice counts.
        h.settings.insert(KEY.into(), lang("ja"));
        any(&p, &mut h);
        assert_eq!(setting(&h, KEY, "interface"), "ja");
        // And the window writes what the page shows.
        type_in(&p, &mut h, "Spanish");
        assert_eq!(h.written.last(), Some(&(KEY.to_string(), lang("es"))));
        assert_eq!(setting(&h, KEY, "interface"), "es", "at once");
        // Changed on the page before the host showed the window's.
        h.settings.insert(KEY.into(), lang("it"));
        any(&p, &mut h);
        assert_eq!(setting(&h, KEY, "interface"), "it");
        // A dash: the default, on the page too.
        type_in(&p, &mut h, "-");
        assert_eq!(
            h.written.last(),
            Some(&(KEY.to_string(), lang("interface")))
        );
        assert_eq!(h.written.len(), 3);
    }

    #[test]
    fn the_window_shows_language_dropdowns_and_picks_them_at_once() {
        let (_model, p) = with_model();
        let mut h = Rec {
            draws_modals: true,
            ..Default::default()
        }
        .with("sentOutput", Val::Str("es".into()));
        for name in ["modal_field", "modal_action", "modal_closed"] {
            assert!(p.wants(&EventKind::Ui { name }), "{name}");
        }
        let ui = |p: &Translate, h: &mut Rec, event: UiEvent<'_>| {
            assert_eq!(p.on_event(h, Event::Ui(event)), Verdict::Pass);
        };
        let open = UiEvent::ChannelMenuAction {
            entry: MENU_WINDOW,
            channel_id: 8,
            guild_id: None,
        };
        ui(&p, &mut h, open);
        let window = h.modals.last().unwrap().clone();
        assert_eq!(window.id, WINDOW);
        type ChoiceOf = (String, String, bool, Vec<String>, Option<usize>);
        let choices = |modal: &Modal| -> Vec<ChoiceOf> {
            modal
                .body
                .iter()
                .filter_map(|item| match item {
                    ModalItem::Choice {
                        action,
                        label,
                        open,
                        options,
                        picked,
                    } => Some((
                        action.clone(),
                        label.clone(),
                        *open,
                        options.clone(),
                        *picked,
                    )),
                    _ => None,
                })
                .collect()
        };
        let list = choices(&window);
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].0, "lang:receivedInput");
        assert_eq!(list[0].1, tr("", "window-received-input", &[]));
        assert_eq!(list[1].1, tr("", "window-received-output", &[]));
        assert_eq!(list[2].1, tr("", "window-sent-input", &[]));
        assert_eq!(list[3].1, tr("", "window-sent-output", &[]));
        assert!(
            list.iter()
                .all(|(_, _, open, options, _)| !open && options.len() >= 130)
        );
        // Inputs offer "Detect language"; outputs start with Discord's interface language and
        // offer no "detect" as a target.
        assert_eq!(list[0].3[0], "Detect language");
        assert_eq!(list[1].3[0], tr("", "language-interface", &[]));
        assert!(!list[1].3.iter().any(|o| o == "Detect language"));
        assert_eq!(list[3].4.map(|i| list[3].3[i].as_str()), Some("Spanish"));
        // One text field stays for the channel override (the window was opened from a channel).
        let fields: Vec<String> = window
            .body
            .iter()
            .filter_map(|item| match item {
                ModalItem::Field { id, .. } => Some(id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(fields, ["channel"]);
        // A click on a bar opens just that list; the window is replaced with it open.
        let bar = UiEvent::ModalAction {
            modal: WINDOW,
            action: "lang:receivedInput",
        };
        ui(&p, &mut h, bar);
        let opened = h.modals.last().unwrap().clone();
        let lists = choices(&opened);
        assert!(lists[0].2 && !lists[1].2 && !lists[2].2 && !lists[3].2);
        // An option applies the language at once (through the setting) and closes the list.
        let german = lists[1]
            .3
            .iter()
            .position(|o| o == "German")
            .expect("German in the list");
        let pick_action = format!("lang:receivedOutput:{german}");
        let pick = UiEvent::ModalAction {
            modal: WINDOW,
            action: &pick_action,
        };
        ui(&p, &mut h, pick);
        assert_eq!(setting(&h, "receivedOutput", "interface"), "de");
        let picked = choices(h.modals.last().unwrap());
        assert!(!picked[1].2, "the list closed");
        assert_eq!(picked[1].4, Some(german));
        // An option out of range changes nothing.
        let before = h.modals.len();
        let bad_action = format!("lang:receivedOutput:{}", 99_999);
        let bad = UiEvent::ModalAction {
            modal: WINDOW,
            action: &bad_action,
        };
        ui(&p, &mut h, bad);
        assert_eq!(h.modals.len(), before);
        // The typed channel override is kept when a dropdown is used, and Save writes it.
        let typed = UiEvent::ModalField {
            modal: WINDOW,
            field: "channel",
            value: "fr",
        };
        ui(&p, &mut h, typed);
        let bar = UiEvent::ModalAction {
            modal: WINDOW,
            action: "lang:sentInput",
        };
        ui(&p, &mut h, bar);
        let save = UiEvent::ModalAction {
            modal: WINDOW,
            action: WINDOW_SAVE,
        };
        ui(&p, &mut h, save);
        assert_eq!(
            h.kv_get("target.channel.8")
                .and_then(|v| v.as_str().map(str::to_string)),
            Some("fr".into())
        );
        // The switch button flips auto-translate and reopens the window with it, lists closed.
        let auto = UiEvent::ModalAction {
            modal: WINDOW,
            action: WINDOW_AUTO,
        };
        ui(&p, &mut h, auto);
        let last = h.modals.last().unwrap();
        assert_eq!(last.body[0], ModalItem::Text(tr("", "window-auto-on", &[])));
        assert!(choices(last).iter().all(|(_, _, open, ..)| !open));
        // Closing clears what was typed.
        let typed = UiEvent::ModalField {
            modal: WINDOW,
            field: "channel",
            value: "ja",
        };
        ui(&p, &mut h, typed);
        let closed = UiEvent::ModalClosed {
            modal: WINDOW,
            reason: phoecord_core::CloseReason::Outside,
        };
        ui(&p, &mut h, closed);
        ui(&p, &mut h, save);
        assert_eq!(
            h.kv_get("target.channel.8")
                .and_then(|v| v.as_str().map(str::to_string)),
            Some("fr".into()),
            "typed after close is not saved"
        );
    }

    #[test]
    fn without_modals_the_window_says_where_it_works() {
        let p = Translate::new();
        let mut h = Rec::default();
        let open = UiEvent::ChannelMenuAction {
            entry: MENU_WINDOW,
            channel_id: 8,
            guild_id: None,
        };
        p.on_event(&mut h, Event::Ui(open));
        assert!(h.modals.is_empty());
        assert_eq!(h.notes[0].1, tr("", "window-not-here", &[]));
    }

    #[test]
    fn the_channel_of_each_message_seen_is_kept_for_the_rows_button() {
        let (model, p) = with_model();
        let mut h = Rec::default();
        gateway(
            &p,
            &mut h,
            "MESSAGE_CREATE",
            r#"{"id":"11","channel_id":"8","content":"a"}"#,
        );
        gateway(
            &p,
            &mut h,
            "MESSAGE_UPDATE",
            r#"{"id":"12","channel_id":"9","content":"b"}"#,
        );
        let mut page = j(r#"[{"id":"13","channel_id":"7"},{"id":"14","channel_id":"7"}]"#);
        let event = Event::RestResponse {
            method: "GET",
            route: "/channels/7/messages",
            status: 200,
            body: &mut page,
        };
        assert!(p.wants(&event.kind()));
        p.on_event(&mut h, event);
        assert_eq!(
            [11, 12, 13, 14, 15].map(|id| model.channel_of(id)),
            [Some(8), Some(9), Some(7), Some(7), None]
        );
        assert!(!p.wants(&EventKind::RestResponse {
            method: "GET",
            route: "/channels/7/pins"
        }));
    }

    #[test]
    fn a_message_translated_by_command_is_kept_for_its_row() {
        let (model, p) = with_model();
        let mut h = bonjour();
        run(
            &p,
            &mut h,
            "translate",
            &[("message", "5"), ("channel", "8")],
        );
        // The `run` helper's interaction has channel 9; the link form names its own.
        run(
            &p,
            &mut h,
            "translate",
            &[("message", "https://discord.com/channels/1/8/5")],
        );
        assert_eq!(model.get(5), translated("Hello", "French", false));
        // A text is not a message: nothing is kept for it.
        run(&p, &mut h, "translate", &[("text", "Bonjour")]);
        assert_eq!(model.ids().len(), 1);
    }

    #[test]
    fn the_menu_entry_translates_one_message_and_answers_in_chat_without_rows() {
        let (model, p) = with_model();
        assert_eq!(p.manifest().menu[0].id, MENU_TRANSLATE);
        let mut h = bonjour();
        click(&p, &mut h, 5);
        assert_eq!(model.get(5), translated("Hello", "French", false));
        let [answer] = &h.dispatched[..] else {
            panic!("one local message: {:?}", h.dispatched);
        };
        assert_eq!(
            answer.str_at(&["d", "content"]),
            Some("Hello\n-# Translated from French")
        );
        // Asked again, it answers again: no row keeps the first answer.
        click(&p, &mut h, 5);
        assert_eq!(h.dispatched.len(), 2);
        // With rows showing translations, nothing is added to the chat.
        model.show_in_rows();
        click(&p, &mut h, 5);
        assert_eq!(h.dispatched.len(), 2);
    }

    #[test]
    fn a_failed_translation_says_why_and_can_be_dismissed() {
        let (model, p) = with_model();
        model.show_in_rows();
        let mut h = Rec::default().answer(
            "GET",
            "/channels/8/messages?limit=1&around=5",
            200,
            r#"[{"id":"5","content":"Bonjour"}]"#,
        );
        click(&p, &mut h, 5);
        let Some(MessageTranslation::Failed { error }) = model.get(5) else {
            panic!("{:?}", model.get(5));
        };
        assert!(error.contains("404"), "{error}");
        // A message that cannot be read at all.
        click(&p, &mut h, 6);
        assert!(matches!(
            model.get(6),
            Some(MessageTranslation::Failed { .. })
        ));
        model.dismiss(5);
        assert_eq!(model.get(5), None);
    }

    #[test]
    fn an_edit_of_the_text_drops_its_translation() {
        let (model, p) = with_model();
        let mut h = bonjour();
        click(&p, &mut h, 5);
        gateway(&p, &mut h, "MESSAGE_UPDATE", r#"{"id":"5","embeds":[]}"#);
        gateway(
            &p,
            &mut h,
            "MESSAGE_UPDATE",
            r#"{"id":"5","content":"Bonjour"}"#,
        );
        assert!(model.get(5).is_some(), "the text is the same");
        gateway(
            &p,
            &mut h,
            "MESSAGE_UPDATE",
            r#"{"id":"5","content":"Salut"}"#,
        );
        assert_eq!(model.get(5), None);
    }

    #[test]
    fn your_auto_translated_message_is_marked_once_the_server_names_it() {
        for from_rest in [false, true] {
            let (model, p) = with_model();
            let mut h = Rec::default()
                .with("autoTranslate", Val::Bool(true))
                .with("sentOutput", Val::Str("es".into()))
                .answer_fetch(
                    "GET",
                    &url("auto", "es", "hi"),
                    200,
                    r#"{"translation":"hola","sourceLanguage":"en"}"#,
                );
            let mut body = j(r#"{"content":"hi","nonce":"777"}"#);
            let event = Event::RestRequest {
                method: "POST",
                route: "/channels/9/messages",
                body: Some(&mut body),
            };
            assert_eq!(p.on_event(&mut h, event), Verdict::Changed);
            assert!(model.ids().is_empty(), "no id yet");
            let created = r#"{"id":"50","channel_id":"9","content":"hola","nonce":"777"}"#;
            if from_rest {
                let mut answer = j(created);
                let event = Event::RestResponse {
                    method: "POST",
                    route: "/channels/9/messages",
                    status: 200,
                    body: &mut answer,
                };
                p.on_event(&mut h, event);
            } else {
                gateway(&p, &mut h, "MESSAGE_CREATE", created);
            }
            assert_eq!(
                model.get(50),
                Some(MessageTranslation::Sent {
                    original: "hi".into(),
                    source_language: "English".into(),
                })
            );
        }
    }

    #[test]
    fn the_events_the_model_needs_are_asked_for() {
        let p = Translate::new();
        assert!(p.wants_gateway());
        for name in ["MESSAGE_CREATE", "MESSAGE_UPDATE"] {
            assert!(p.wants(&EventKind::Dispatch { name }));
        }
        assert!(p.wants(&EventKind::RestResponse {
            method: "POST",
            route: "/channels/9/messages"
        }));
        assert!(p.wants(&EventKind::Ui {
            name: "menu_action"
        }));
    }

    #[test]
    fn native_menu_translates_cached_text_then_dismisses_without_network() {
        let (model, p) = with_model();
        model.show_in_rows();
        let mut h = bonjour();
        replacing(&mut h);
        gateway(
            &p,
            &mut h,
            "MESSAGE_CREATE",
            r#"{"id":"5","channel_id":"8","content":"Bonjour","author":{"id":"3"},"embeds":[{"title":"private preview"}]}"#,
        );
        gateway(
            &p,
            &mut h,
            "MESSAGE_UPDATE",
            r#"{"id":"5","channel_id":"8","embeds":[{"title":"other preview"}]}"#,
        );
        assert!(model.offers(MENU_TRANSLATE, 5));
        assert!(!model.offers(MENU_DISMISS, 5));
        click(&p, &mut h, 5);
        assert!(
            matches!(model.get(5), Some(MessageTranslation::Translated {native:true, text, ..}) if text=="Hello")
        );
        assert!(!model.offers(MENU_TRANSLATE, 5));
        assert!(model.offers(MENU_DISMISS, 5));
        let before = model.generation();
        for _ in 0..2 {
            p.on_event(
                &mut h,
                Event::Ui(UiEvent::MenuAction {
                    entry: MENU_DISMISS,
                    channel_id: 8,
                    message_id: 5,
                }),
            );
        }
        assert!(model.generation() > before);
        assert_eq!(model.get(5), None);
        assert!(model.offers(MENU_TRANSLATE, 5));
        assert_eq!(model.content_of(5).as_deref(), Some("Bonjour"));
        assert!(h.rest_calls.is_empty());
        assert_eq!(h.dispatched.len(), 2);
        for (frame, text) in h.dispatched.iter().zip(["Hello", "Bonjour"]) {
            assert_eq!(frame.str_at(&["t"]), Some("MESSAGE_UPDATE"));
            assert_eq!(frame.str_at(&["d", "content"]), Some(text));
            assert_eq!(frame.id_at(&["d", "id"]), Some(5));
            assert_eq!(frame.id_at(&["d", "channel_id"]), Some(8));
            assert!(frame.get("d").unwrap().get("embeds").is_none());
        }
        assert_eq!(h.fetch_calls.len(), 1);
        assert!(!h.logs.join(" ").contains("Bonjour"));
        model.put(5, MessageTranslation::Translating);
        click(&p, &mut h, 5);
        assert!(!model.offers(MENU_TRANSLATE, 5) && !model.offers(MENU_DISMISS, 5));
        assert_eq!(h.fetch_calls.len(), 1);
    }

    #[test]
    fn embed_fields_only_and_edits_invalidate_cached_text() {
        let (model, p) = with_model();
        let mut h = Rec::default();
        gateway(
            &p,
            &mut h,
            "MESSAGE_CREATE",
            r#"{"id":"5","channel_id":"8","content":"","embeds":[{"title":"A","description":"B","url":"secret","author":{"name":"private"},"fields":[{"name":"C","value":"D"}],"footer":{"text":"E"}},{"description":"F"}]}"#,
        );
        assert_eq!(model.content_of(5).as_deref(), Some("A\nB\nC\nD\nE\nF"));
        gateway(
            &p,
            &mut h,
            "MESSAGE_UPDATE",
            r#"{"id":"5","channel_id":"8","embeds":[]}"#,
        );
        assert!(model.content_of(5).is_none());
        assert!(h.fetch_calls.is_empty());
    }

    #[test]
    fn message_language_overrides_are_scoped_and_resettable() {
        let (_, p) = with_model();
        let mut h = Rec {
            draws_modals: true,
            ..Default::default()
        };
        h.channel_guilds.extend([(8, 9), (10, 9)]);
        p.on_event(
            &mut h,
            Event::Ui(UiEvent::ChannelMenuAction {
                entry: MENU_WINDOW,
                channel_id: 8,
                guild_id: None,
            }),
        );
        for (field, value) in [("guild", "de"), ("channel", "ru")] {
            p.on_event(
                &mut h,
                Event::Ui(UiEvent::ModalField {
                    modal: WINDOW,
                    field,
                    value,
                }),
            );
        }
        p.save(&mut h);
        assert_eq!(target(&h, 8), "ru");
        assert_eq!(target(&h, 10), "de");
        assert_eq!(target(&h, 11), "en");
        p.on_event(
            &mut h,
            Event::Ui(UiEvent::ModalField {
                modal: WINDOW,
                field: "channel",
                value: "-",
            }),
        );
        p.save(&mut h);
        assert_eq!(target(&h, 8), "de");
        assert!(!auto_on(&h));
        assert!(h.fetch_calls.is_empty());
    }

    #[test]
    fn native_message_requests_leave_discord_markup_and_links_local() {
        let (model, p) = with_model();
        model.show_in_rows();
        let mut h = Rec::default().answer_fetch(
            "GET",
            &url("auto", "en", "Bonjour%20__PC0__%20__PC1__%20__PC2__"),
            200,
            r#"{"translation":"Hello __PC0__ __PC1__ __PC2__","sourceLanguage":"fr"}"#,
        );
        replacing(&mut h);
        gateway(
            &p,
            &mut h,
            "MESSAGE_CREATE",
            r#"{"id":"5","channel_id":"8","content":"Bonjour <@123> <#456> https://example.org/private","mention_channels":[{"id":"456","name":"general"}],"mentions":[{"id":"123","username":"member"}]}"#,
        );
        click(&p, &mut h, 5);
        assert_eq!(
            h.dispatched[0].str_at(&["d", "content"]),
            Some("Hello <@123> <#456> https://example.org/private")
        );
        assert!(matches!(
            model.get(5),
            Some(MessageTranslation::Translated { native: true, .. })
        ));
        assert_eq!(h.fetch_calls.len(), 1);
    }

    #[test]
    fn markdown_rejects_lost_reordered_or_injected_tokens() {
        let tokens = ["**".into(), "**".into(), "\n\n> ".into(), "<@123>".into()];
        assert_eq!(
            restore_markdown("__PC0__Hello__PC1____PC2____PC3__", &tokens).as_deref(),
            Some("**Hello**\n\n> <@123>")
        );
        assert!(restore_markdown("__PC1____PC0__", &tokens[..2]).is_none());
        assert!(restore_markdown("hello <@123>", &[]).is_none());
        assert!(restore_markdown("https://example.org", &[]).is_none());
    }

    #[test]
    fn markup_recovery_preserves_original_tokens_even_if_the_provider_loses_them() {
        let raw = "Check on <t:1798401600:F> in <#456>!\n@everyone";
        let request = "Check on __PC0__ in __PC1__!__PC2____PC3__";
        let expected = "Загляните <t:1798401600:F> в <#456>!\n@everyone";
        for automatic in [true, false] {
            let (model, p) = with_model();
            model.show_in_rows();
            let mut host = Rec::default()
                .answer_fetch(
                    "GET",
                    &url("auto", "ru", &encode_component(request)),
                    200,
                    r#"{"translation":"__PC1__ Загляните тогда","sourceLanguage":"en"}"#,
                )
                .answer_fetch(
                    "GET",
                    &url("en", "ru", &encode_component("[1] Check on\n[2] in")),
                    200,
                    r#"{"translation":"Загляните в","sourceLanguage":"en"}"#,
                )
                .answer_fetch(
                    "GET",
                    &url("en", "ru", "Check%20on"),
                    200,
                    r#"{"translation":"Загляните","sourceLanguage":"en"}"#,
                )
                .answer_fetch(
                    "GET",
                    &url("en", "ru", "in"),
                    200,
                    r#"{"translation":"в","sourceLanguage":"en"}"#,
                );
            host.settings
                .insert("receivedOutput".into(), Val::Str("ru".into()));
            host.settings
                .insert("replaceText".into(), Val::Bool(automatic));
            let source = serde_json::json!({"id":"5","channel_id":"8","content":raw}).to_string();
            gateway(&p, &mut host, "MESSAGE_CREATE", &source);
            click(&p, &mut host, 5);
            if !automatic {
                assert!(host.dispatched.is_empty());
                p.on_event(
                    &mut host,
                    Event::Ui(UiEvent::MenuAction {
                        entry: MENU_SHOW_INLINE,
                        channel_id: 8,
                        message_id: 5,
                    }),
                );
            }
            assert_eq!(host.dispatched[0].str_at(&["d", "content"]), Some(expected));
            p.on_event(
                &mut host,
                Event::Ui(UiEvent::MenuAction {
                    entry: MENU_DISMISS,
                    channel_id: 8,
                    message_id: 5,
                }),
            );
            assert_eq!(host.dispatched[1].str_at(&["d", "content"]), Some(raw));
            assert_eq!(host.fetch_calls.len(), 4);
        }
    }

    #[test]
    fn markup_recovery_rejects_new_syntax_and_bounds_requests() {
        let markup = regex::Regex::new(r"(?m)\*\*|^# ").unwrap();
        let labels = ["**".into(), "**".into()];
        for replacement in ["<@123>", "# Heading", "**added**"] {
            assert!(
                translate_markup_parts("Hello **World**", &markup, &labels, |_| {
                    Some(format!("[1] {replacement} [2] World"))
                })
                .is_none()
            );
        }
        let mut requests = 0;
        assert!(
            translate_span_batches(&["word"; 8], |_| {
                requests += 1;
                Some("joined lines".into())
            })
            .is_none(),
        );
        assert_eq!(requests, 6);
    }

    #[test]
    fn a_long_quoted_post_with_nested_formatting_replaces_in_one_batch() {
        let count = 10;
        let mut raw = "Intro.\n\n> ## Features\n>".to_owned();
        let mut request = "Intro.__PC0____PC1__Features__PC2____PC3__".to_owned();
        let mut spans = vec!["Intro.".to_owned(), "Features".to_owned()];
        let mut translated = vec!["Вступление.".to_owned(), "Изменения".to_owned()];
        let mut expected = "Вступление.\n\n> ## Изменения\n>".to_owned();
        for i in 0..count {
            let first = 4 + i * 6;
            raw.push_str(&format!("\n> **Topic {i}.** Details {i}.\n>"));
            expected.push_str(&format!("\n> **Раздел {i}.** Описание {i}.\n>"));
            request.push_str(&format!(
                "__PC{first}____PC{}____PC{}__Topic {i}.__PC{}__ Details {i}.__PC{}____PC{}__",
                first + 1,
                first + 2,
                first + 3,
                first + 4,
                first + 5
            ));
            spans.extend([format!("Topic {i}."), format!("Details {i}.")]);
            translated.extend([format!("Раздел {i}."), format!("Описание {i}.")]);
        }
        let (model, p) = with_model();
        model.show_in_rows();
        let output: Vec<_> = translated.iter().map(String::as_str).collect();
        let result = serde_json::json!({
            "translation": numbered_spans(&output).replace('\n', " "),
            "sourceLanguage": "en"
        })
        .to_string();
        let input: Vec<_> = spans.iter().map(String::as_str).collect();
        let mut host = Rec::default()
            .answer_fetch(
                "GET",
                &url("auto", "ru", &encode_component(&request)),
                200,
                r#"{"translation":"Вступление.\n> ## Изменения\n> ...","sourceLanguage":"en"}"#,
            )
            .answer_fetch(
                "GET",
                &url("en", "ru", &encode_component(&numbered_spans(&input))),
                200,
                &result,
            );
        host.settings
            .insert("receivedOutput".into(), Val::Str("ru".into()));
        let source = serde_json::json!({"id":"5","channel_id":"8","content":raw}).to_string();
        gateway(&p, &mut host, "MESSAGE_CREATE", &source);
        click(&p, &mut host, 5);
        assert_eq!(host.fetch_calls.len(), 2);
        assert_eq!(
            host.dispatched[0].str_at(&["d", "content"]),
            Some(expected.as_str())
        );
    }

    #[test]
    fn span_labels_survive_merged_and_wrapped_lines_without_guessing_order() {
        assert_eq!(
            read_numbered_spans("[1] A long\nline. [ 2 ] May 30. [3] The rest.", 3),
            Some(vec![
                "A long line.".into(),
                "May 30.".into(),
                "The rest.".into()
            ])
        );
        for reply in [
            "Intro [1] One [2] Two",
            "[1] One [1] Duplicate [2] Two",
            "[2] Two [1] One",
            "[1] One",
            "One\nTwo",
        ] {
            assert!(read_numbered_spans(reply, 2).is_none());
        }
    }

    #[test]
    fn a_formatted_announcement_replaces_when_the_batch_comes_back_on_one_line() {
        let raw = "See (https://discord.com/channels/1/2/3) on **May 30**. The update follows.\n\n**Edit:** More news.\n<@&4>";
        let first = "See (__PC0__ on __PC1__May 30__PC2__. The update follows.__PC3____PC4__Edit:__PC5__ More news.__PC6____PC7__";
        let batch =
            "[1] See (\n[2] on\n[3] May 30\n[4] . The update follows.\n[5] Edit:\n[6] More news.";
        let expected = "См. (https://discord.com/channels/1/2/3) от **30 мая**. Далее обновление.\n\n**Дополнение:** Скоро будут новости.\n<@&4>";
        let (model, p) = with_model();
        model.show_in_rows();
        let mut host = Rec::default()
            .answer_fetch(
                "GET",
                &url("auto", "ru", &encode_component(first)),
                200,
                r#"{"translation":"См. объявление 30 мая. __PC7__","sourceLanguage":"en"}"#,
            )
            .answer_fetch(
                "GET",
                &url("en", "ru", &encode_component(batch)),
                200,
                r#"{"translation":"[1] См. ( [2] [3] от 30 мая [4] . Далее обновление. [5] Дополнение: [6] Скоро будут новости.","sourceLanguage":"en"}"#,
            )
            .answer_fetch(
                "GET",
                &url("en", "ru", &encode_component("See (")),
                200,
                r#"{"translation":"См. (","sourceLanguage":"en"}"#,
            )
            .answer_fetch(
                "GET",
                &url("en", "ru", "on"),
                200,
                r#"{"translation":"от","sourceLanguage":"en"}"#,
            )
            .answer_fetch(
                "GET",
                &url("en", "ru", "May%2030"),
                200,
                r#"{"translation":"30 мая","sourceLanguage":"en"}"#,
            );
        host.settings
            .insert("receivedOutput".into(), Val::Str("ru".into()));
        let source = serde_json::json!({"id":"5","channel_id":"8","content":raw}).to_string();
        gateway(&p, &mut host, "MESSAGE_CREATE", &source);
        click(&p, &mut host, 5);
        assert_eq!(host.fetch_calls.len(), 5);
        assert_eq!(host.dispatched[0].str_at(&["d", "content"]), Some(expected));
    }

    #[test]
    fn markdown_and_interactive_tokens_round_trip_through_the_local_update() {
        let (model, p) = with_model();
        model.show_in_rows();
        let mut h=Rec::default().answer_fetch("GET",&url("auto","en","__PC0__Bonjour__PC1____PC2____PC3____PC4__%20__PC5__%20__PC6__"),200,
            r#"{"translation":"__PC0__Hello__PC1____PC2____PC3____PC4__ __PC5__ __PC6__","sourceLanguage":"fr"}"#);
        replacing(&mut h);
        gateway(
            &p,
            &mut h,
            "MESSAGE_CREATE",
            r#"{"id":"5","channel_id":"8","content":"**Bonjour**\n\n> <@&1> <:ok:2> `x`","attachments":[{"id":"7"}]}"#,
        );
        click(&p, &mut h, 5);
        assert_eq!(
            h.dispatched[0].str_at(&["d", "content"]),
            Some("**Hello**\n\n> <@&1> <:ok:2> `x`")
        );
        p.on_event(
            &mut h,
            Event::Ui(UiEvent::MenuAction {
                entry: MENU_DISMISS,
                channel_id: 9,
                message_id: 5,
            }),
        );
        assert_eq!(h.dispatched.len(), 1);
        assert!(model.offers(MENU_DISMISS, 5));
        gateway(
            &p,
            &mut h,
            "MESSAGE_UPDATE",
            r#"{"id":"5","channel_id":"8","content":"real edit"}"#,
        );
        p.on_event(
            &mut h,
            Event::Ui(UiEvent::MenuAction {
                entry: MENU_DISMISS,
                channel_id: 8,
                message_id: 5,
            }),
        );
        assert_eq!(h.dispatched.len(), 1);
        assert_eq!(model.content_of(5).as_deref(), Some("real edit"));
    }

    #[test]
    fn a_card_can_replace_and_restore_without_another_request() {
        let (model, p) = with_model();
        model.show_in_rows();
        let mut h = bonjour();
        h.settings.insert("replaceText".into(), Val::Bool(false));
        click(&p, &mut h, 5);
        assert!(h.dispatched.is_empty());
        assert_eq!(model.get(5), translated("Hello", "French", true));
        for (entry, expected) in [(MENU_SHOW_INLINE, "Hello"), (MENU_DISMISS, "Bonjour")] {
            p.on_event(
                &mut h,
                Event::Ui(UiEvent::MenuAction {
                    entry,
                    channel_id: 8,
                    message_id: 5,
                }),
            );
            assert_eq!(
                h.dispatched.last().unwrap().str_at(&["d", "content"]),
                Some(expected)
            );
        }
        assert_eq!(h.dispatched.len(), 2);
        assert_eq!(h.fetch_calls.len(), 1);
        assert_eq!(model.get(5), None);
    }

    #[test]
    fn long_plain_messages_replace_by_default_and_reject_new_markup() {
        let raw = ["Bonjour. ".repeat(100), "Merci. ".repeat(100)].join("\n\n");
        let translation = ["Hello. ".repeat(100), "Thank you. ".repeat(100)].join("\n\n");
        for (text, replaces) in [(translation.as_str(), true), ("Hello\n\n<@123>", false)] {
            let (model, p) = with_model();
            model.show_in_rows();
            let body = serde_json::json!({"translation":text,"sourceLanguage":"fr"}).to_string();
            let mut h = Rec::default().answer_fetch(
                "GET",
                &url("auto", "en", &encode_component(&raw)),
                200,
                &body,
            );
            let message = serde_json::json!({"id":"5","channel_id":"8","content":raw}).to_string();
            gateway(&p, &mut h, "MESSAGE_CREATE", &message);
            click(&p, &mut h, 5);
            assert_eq!(h.fetch_calls.len(), 1);
            if replaces {
                assert_eq!(h.dispatched[0].str_at(&["d", "content"]), Some(text));
            } else {
                assert!(h.dispatched.is_empty());
                assert_eq!(model.get(5), translated(text, "French", true));
                p.on_event(
                    &mut h,
                    Event::Ui(UiEvent::MenuAction {
                        entry: MENU_SHOW_INLINE,
                        channel_id: 8,
                        message_id: 5,
                    }),
                );
                assert_eq!(
                    h.dispatched[0].str_at(&["d", "content"]),
                    Some("Hello\n\n<\u{200b}@\u{200b}123\\>")
                );
                assert_eq!(h.fetch_calls.len(), 1);
            }
        }
    }

    #[test]
    fn long_messages_with_headings_and_a_mention_can_replace_and_restore() {
        let (model, p) = with_model();
        model.show_in_rows();
        let paragraph = "A plain sentence. ".repeat(170);
        let translated = "Длинное предложение. ".repeat(230);
        assert!(translated.chars().count() > 4000);
        let raw = format!("Hi.\n\n## Heading\n{paragraph}\n\n@everyone");
        let request = format!("Hi.__PC0____PC1__Heading__PC2__{paragraph}__PC3____PC4__");
        let reply =
            format!("Привет.__ ПК0 ____ pc1 __Раздел__PC 2__{translated}＿＿PC3＿＿__PC4__");
        let expected = format!("Привет.\n\n## Раздел\n{translated}\n\n@everyone");
        let body = serde_json::json!({"translation":reply,"sourceLanguage":"en"}).to_string();
        let mut h = Rec::default().answer_fetch(
            "GET",
            &url("auto", "en", &encode_component(&request)),
            200,
            &body,
        );
        let message = serde_json::json!({"id":"5","channel_id":"8","content":raw}).to_string();
        gateway(&p, &mut h, "MESSAGE_CREATE", &message);
        click(&p, &mut h, 5);
        assert_eq!(
            h.dispatched[0].str_at(&["d", "content"]),
            Some(expected.as_str())
        );
        assert_eq!(h.fetch_calls.len(), 1);
        p.on_event(
            &mut h,
            Event::Ui(UiEvent::MenuAction {
                entry: MENU_DISMISS,
                channel_id: 8,
                message_id: 5,
            }),
        );
        assert_eq!(
            h.dispatched[1].str_at(&["d", "content"]),
            Some(raw.as_str())
        );
    }

    #[test]
    fn a_formatted_post_recovers_its_headings_when_the_provider_drops_blank_line_markers() {
        let raw = "Hi.\n\n## Heading\nParagraph.\n\n@everyone";
        let request = "Hi.__PC0____PC1__Heading__PC2__Paragraph.__PC3____PC4__";
        let result = "Привет.\n## Заголовок\nАбзац.\n__PC4__";
        let expected = "Привет.\n\n## Заголовок\nАбзац.\n\n@everyone";
        for automatic in [true, false] {
            let (model, p) = with_model();
            model.show_in_rows();
            let reply =
                serde_json::json!({"translation":result, "sourceLanguage":"en"}).to_string();
            let mut host = Rec::default().answer_fetch(
                "GET",
                &url("auto", "en", &encode_component(request)),
                200,
                &reply,
            );
            host.settings
                .insert("replaceText".into(), Val::Bool(automatic));
            let source = serde_json::json!({"id":"5","channel_id":"8","content":raw}).to_string();
            gateway(&p, &mut host, "MESSAGE_CREATE", &source);
            click(&p, &mut host, 5);
            if !automatic {
                assert!(host.dispatched.is_empty());
                p.on_event(
                    &mut host,
                    Event::Ui(UiEvent::MenuAction {
                        entry: MENU_SHOW_INLINE,
                        channel_id: 8,
                        message_id: 5,
                    }),
                );
            }
            assert_eq!(host.dispatched[0].str_at(&["d", "content"]), Some(expected));
            assert_eq!(host.fetch_calls.len(), 1);
        }
    }

    #[test]
    fn manual_inline_preserves_only_headings_confirmed_by_the_source() {
        let original = "## Heading\nOne paragraph.";
        let card = "## Заголовок\nДва\nабзаца";
        let rendered = inline_card_text(original, card).unwrap();
        assert_eq!(rendered.text, card);
        assert!(rendered.automatic);
        assert!(
            inline_card_text("No heading", card)
                .unwrap()
                .text
                .starts_with("\\#\\# ")
        );
        let extra = "## Заголовок\n## Лишний заголовок";
        assert!(
            inline_card_text(original, extra)
                .unwrap()
                .text
                .starts_with("\\#\\# ")
        );
        let indented = " ## Indented text";
        assert!(
            inline_card_text(indented, indented)
                .unwrap()
                .text
                .starts_with(" \\#\\# ")
        );
        let code = "```\n## In a code block\n```";
        let rendered = inline_card_text(code, code).unwrap();
        assert!(rendered.text.contains("\\#\\#"));
        assert!(!rendered.automatic);
        assert!(
            restore_heading_layout(original, "## Заголовок\n@everyone", plain_text_part).is_none()
        );
    }

    #[test]
    fn a_post_with_matching_headings_can_replace_even_if_paragraphs_changed() {
        let raw = "## Heading\nParagraph.\n\n@everyone";
        let request = "__PC0__Heading__PC1__Paragraph.__PC2____PC3__";
        let result = "## Заголовок\nПервый абзац\n\nВторой абзац\n__PC3__";
        let expected = "## Заголовок\nПервый абзац\n\nВторой абзац\n@\u{200b}everyone";
        for automatic in [true, false] {
            let (model, p) = with_model();
            model.show_in_rows();
            let mut host = Rec::default().answer_fetch(
                "GET",
                &url("auto", "en", &encode_component(request)),
                200,
                &serde_json::json!({"translation":result,"sourceLanguage":"en"}).to_string(),
            );
            host.settings
                .insert("replaceText".into(), Val::Bool(automatic));
            let source = serde_json::json!({"id":"5","channel_id":"8","content":raw}).to_string();
            gateway(&p, &mut host, "MESSAGE_CREATE", &source);
            click(&p, &mut host, 5);
            if !automatic {
                assert!(host.dispatched.is_empty());
                p.on_event(
                    &mut host,
                    Event::Ui(UiEvent::MenuAction {
                        entry: MENU_SHOW_INLINE,
                        channel_id: 8,
                        message_id: 5,
                    }),
                );
            }
            assert_eq!(host.dispatched[0].str_at(&["d", "content"]), Some(expected));
            p.on_event(
                &mut host,
                Event::Ui(UiEvent::MenuAction {
                    entry: MENU_DISMISS,
                    channel_id: 8,
                    message_id: 5,
                }),
            );
            assert_eq!(host.dispatched[1].str_at(&["d", "content"]), Some(raw));
            assert_eq!(host.fetch_calls.len(), 1);
        }
    }

    #[test]
    fn a_late_preview_preserves_the_translation() {
        let model = Translations::default();
        model.seen(
            &j(r#"{"id":"10","channel_id":"9","content":"Hello"}"#),
            false,
        );
        model.lock().store(
            10,
            Some(CachedText::body("Hello".into())),
            translated("Ciao", "English", false).unwrap(),
        );
        model.updated(&j(r#"{"id":"10","embeds":[{"title":"preview"}]}"#));
        assert!(matches!(
            model.get(10),
            Some(MessageTranslation::Translated { native: false, .. })
        ));
        assert_eq!(model.content_of(10).as_deref(), Some("Hello"));
    }

    #[test]
    fn a_reverted_edit_cannot_revalidate_an_old_request() {
        let (model, plugin) = with_model();
        let mut host = Rec::default();
        let original = r#"{"id":"5","channel_id":"8","content":"Bonjour"}"#;
        gateway(&plugin, &mut host, "MESSAGE_CREATE", original);
        let first = model.lock().reserve(5, 8).unwrap();
        gateway(
            &plugin,
            &mut host,
            "MESSAGE_UPDATE",
            r#"{"id":"5","channel_id":"8","content":"Salut"}"#,
        );
        gateway(&plugin, &mut host, "MESSAGE_UPDATE", original);
        let retry = model.lock().reserve(5, 8).unwrap();
        let messages = model.lock();
        assert!(!messages.is_pending(5, first));
        assert!(messages.is_pending(5, retry));
    }

    #[test]
    fn code_and_spoilers_stay_local_and_link_destinations_remain_visible() {
        let (model, p) = with_model();
        model.show_in_rows();
        let mut h = Rec::default().answer_fetch(
            "GET",
            &url("auto", "en", "Bonjour%20__PC0__%20__PC1__"),
            200,
            r#"{"translation":"Hello __PC0__ __PC1__","sourceLanguage":"fr"}"#,
        );
        replacing(&mut h);
        gateway(
            &p,
            &mut h,
            "MESSAGE_CREATE",
            r#"{"id":"5","channel_id":"8","content":"Bonjour ||secret|| `x**y`"}"#,
        );
        click(&p, &mut h, 5);
        assert_eq!(
            h.dispatched[0].str_at(&["d", "content"]),
            Some("Hello ||secret|| `x**y`")
        );
        assert_eq!(
            row_text("**See** [here](https://a.org/x) `**ok**`"),
            "See here (https://a.org/x) `**ok**`"
        );
    }

    /// With no language picked, what you send goes out in English whatever Discord's language is.
    #[test]
    fn auto_translate_sends_english_unless_told_otherwise() {
        let p = Translate::new();
        let mut h = Rec::default()
            .with(INTERFACE_LOCALE, Val::Str("ru".into()))
            .with("autoTranslate", Val::Bool(true))
            .answer_fetch(
                "GET",
                &url("auto", "en", "hola"),
                200,
                r#"{"translation":"hi","sourceLanguage":"es"}"#,
            );
        let mut body = j(r#"{"content":"hola"}"#);
        assert!(p.outgoing(&mut h, "/channels/8/messages", &mut body));
        assert_eq!(body.str_at(&["content"]), Some("hi"));
        let default = |key: &str| {
            let specs = crate::settings::specs(PLUGIN_ID);
            specs.into_iter().find(|s| s.key == key).unwrap().default
        };
        for (key, value, _) in LANGUAGES {
            assert_eq!(default(key), Val::Str(value.into()), "{key}");
        }
        assert_eq!(default("sentOutput"), Val::Str("en".into()));
        assert_eq!(default("replaceText"), Val::Bool(true));
    }

    /// The client takes what the server sends, the unchanged original too.
    #[test]
    fn the_original_sent_again_ends_a_replaced_text() {
        let full = r#"{"id":"5","channel_id":"8","content":"Bonjour","embeds":[{"title":"x"}]}"#;
        for again in ["MESSAGE_UPDATE", "MESSAGE_CREATE", "history"] {
            let (model, p, mut h) = replaced();
            // An embed's own update has no text: the client keeps the translation.
            gateway(
                &p,
                &mut h,
                "MESSAGE_UPDATE",
                r#"{"id":"5","channel_id":"8","embeds":[{"title":"x"}]}"#,
            );
            assert!(model.offers(MENU_DISMISS, 5));
            let generation = model.generation();
            match again {
                "history" => history(&p, &mut h, &format!("[{ORIGINAL}]")),
                name => gateway(&p, &mut h, name, full),
            }
            assert_eq!(model.get(5), None, "{again}");
            assert!(model.offers(MENU_TRANSLATE, 5));
            assert!(model.generation() > generation, "the row is drawn again");
        }
        // A card is about the same text still.
        let (model, p) = with_model();
        model.show_in_rows();
        let mut h = bonjour();
        h.settings.insert("replaceText".into(), Val::Bool(false));
        click(&p, &mut h, 5);
        history(&p, &mut h, &format!("[{ORIGINAL}]"));
        gateway(&p, &mut h, "MESSAGE_UPDATE", full);
        assert_eq!(model.get(5), translated("Hello", "French", true));
    }

    #[test]
    fn a_text_edited_away_while_the_channel_was_closed_is_not_translated_from_memory() {
        let (model, p, mut h) = replaced();
        history(
            &p,
            &mut h,
            r#"[{"id":"5","channel_id":"8","content":"","attachments":[{"id":"7"}]}]"#,
        );
        assert_eq!((model.get(5), model.content_of(5)), (None, None));
    }

    /// The update waits in the transport's queue; what the server says meanwhile wins.
    #[test]
    fn a_queued_update_is_withdrawn_when_the_message_moved_on() {
        let edit = r#"{"id":"5","channel_id":"8","content":"Salut"}"#;
        for restore in [false, true] {
            let start = || {
                let (model, p, mut h) = replaced();
                if restore {
                    dismiss(&p, &mut h);
                }
                let queued = h.dispatched.pop().unwrap();
                assert_eq!(queued.get(LOCAL_MARK), Some(&Val::Bool(true)));
                (model, p, h, queued)
            };
            let (_model, p, mut h, mut queued) = start();
            assert_eq!(goes_out(&p, &mut h, &mut queued), Verdict::Changed);
            assert_eq!(queued.get(LOCAL_MARK), None, "the client never sees it");
            let text = if restore { "Bonjour" } else { "Hello" };
            assert_eq!(queued.str_at(&["d", "content"]), Some(text));

            let (_model, p, mut h, mut queued) = start();
            gateway(&p, &mut h, "MESSAGE_UPDATE", edit);
            assert_eq!(goes_out(&p, &mut h, &mut queued), Verdict::Drop);

            let (_model, p, mut h, mut queued) = start();
            gateway(&p, &mut h, DELETED_MESSAGES, r#"{"id":"5"}"#);
            assert_eq!(goes_out(&p, &mut h, &mut queued), Verdict::Drop);
        }
        // Undone before it went out: only the way back does.
        let (_model, p, mut h) = replaced();
        dismiss(&p, &mut h);
        let went: Vec<Verdict> = std::mem::take(&mut h.dispatched)
            .iter_mut()
            .map(|queued| goes_out(&p, &mut h, queued))
            .collect();
        assert_eq!(went, [Verdict::Drop, Verdict::Changed]);
        // The text was forgotten while the translation was shown: the way back holds still.
        let (model, p, mut h) = replaced();
        model.lock().contents.remove(&5);
        dismiss(&p, &mut h);
        let mut queued = h.dispatched.pop().unwrap();
        assert_eq!(goes_out(&p, &mut h, &mut queued), Verdict::Changed);
    }

    /// HideMedia, ValidUser and others send whole messages to the client, with the server's text.
    #[test]
    fn another_plugins_update_keeps_the_translation_or_ends_it() {
        let update = |content: &str| {
            j(&format!(
                r#"{{"op":0,"t":"MESSAGE_UPDATE","d":{{"id":"5","channel_id":"8","content":"{content}"}}}}"#
            ))
        };
        let (model, p, mut h) = replaced();
        let mut theirs = update("Bonjour");
        assert_eq!(goes_out(&p, &mut h, &mut theirs), Verdict::Changed);
        assert_eq!(theirs.str_at(&["d", "content"]), Some("Hello"));
        assert!(model.offers(MENU_DISMISS, 5));
        assert_eq!(
            goes_out(&p, &mut h, &mut update("Bonjour (edited)")),
            Verdict::Pass
        );
        assert_eq!(model.get(5), None);
        assert_eq!(goes_out(&p, &mut h, &mut update("Bonjour")), Verdict::Pass);
    }

    const FORWARD: &str = r#"{"id":"5","channel_id":"8","content":"","type":0,"author":{"id":"99"},"message_reference":{"type":1,"message_id":"43","channel_id":"9"},"message_snapshots":[{"message":{"content":"Bonjour","attachments":[{"id":"11","filename":"image.png"}],"timestamp":"2026-03-01T00:00:00Z"}},{"message":{"content":"Second snapshot"}}]}"#;

    const BOT_EMBED: &str = r#"{"id":"5","channel_id":"8","content":"","type":0,"author":{"id":"99","bot":true},"components":[{"type":1,"components":[{"type":2,"label":"Updates","custom_id":"assign-role"}]}],"embeds":[{"type":"rich","description":"Bonjour","color":4519167,"thumbnail":{"url":"https://example.test/a.png"}}]}"#;

    #[test]
    fn a_bot_embed_replaces_and_restores_its_text_without_touching_components() {
        let original = j(BOT_EMBED);
        for automatic in [false, true] {
            let (model, p) = with_model();
            model.show_in_rows();
            let mut host = bonjour();
            host.settings
                .insert("replaceText".into(), Val::Bool(automatic));
            gateway(&p, &mut host, "MESSAGE_CREATE", BOT_EMBED);
            click(&p, &mut host, 5);
            if !automatic {
                assert!(host.dispatched.is_empty());
                assert_eq!(model.get(5), translated("Hello", "French", true));
                p.on_event(
                    &mut host,
                    Event::Ui(UiEvent::MenuAction {
                        entry: MENU_SHOW_INLINE,
                        message_id: 5,
                        channel_id: 8,
                    }),
                );
            }
            let translated = j(&BOT_EMBED.replace("Bonjour", "Hello"));
            let mut queued = host.dispatched.pop().unwrap();
            assert_eq!(goes_out(&p, &mut host, &mut queued), Verdict::Changed);
            assert_eq!(queued.at(&["d", "embeds"]), translated.get("embeds"));
            assert!(queued.at(&["d", "content"]).is_none());
            assert!(queued.at(&["d", "components"]).is_none());

            gateway(
                &p,
                &mut host,
                "MESSAGE_UPDATE",
                r#"{"id":"5","channel_id":"8","content":"","components":[]}"#,
            );
            assert!(model.offers(MENU_DISMISS, 5));
            dismiss(&p, &mut host);
            let mut restore = host.dispatched.pop().unwrap();
            assert_eq!(goes_out(&p, &mut host, &mut restore), Verdict::Changed);
            assert_eq!(restore.at(&["d", "embeds"]), original.get("embeds"));
            assert!(restore.at(&["d", "components"]).is_none());
            assert_eq!(host.fetch_calls.len(), 1);
        }
    }

    #[test]
    fn embed_edits_invalidate_queued_translations_and_link_previews_stay_in_cards() {
        let (model, p) = with_model();
        model.show_in_rows();
        let mut host = bonjour();
        gateway(&p, &mut host, "MESSAGE_CREATE", BOT_EMBED);
        click(&p, &mut host, 5);
        let mut queued = host.dispatched.pop().unwrap();
        gateway(
            &p,
            &mut host,
            "MESSAGE_UPDATE",
            r#"{"id":"5","embeds":[{"type":"rich","description":"Bonsoir"}]}"#,
        );
        assert_eq!(model.content_of(5).as_deref(), Some("Bonsoir"));
        assert_eq!(goes_out(&p, &mut host, &mut queued), Verdict::Drop);
        let preview = BOT_EMBED.replace(r#""type":"rich""#, r#""type":"article""#);
        assert!(!message_content(&j(&preview)).unwrap().replaceable());
    }

    #[test]
    fn a_multi_field_embed_preserves_positions_markup_and_the_original() {
        let message = r#"{"id":"5","channel_id":"8","content":"","author":{"id":"99","bot":true},
            "components":[{"type":1,"components":[{"type":2,"label":"Updates","custom_id":"assign-role"}]}],
            "embeds":[
                {"type":"rich","title":"Roles","description":"**Choose a role** in <#45>.",
                 "author":{"name":"Bot","icon_url":"https://example.test/author.png"},
                 "fields":[{"name":"Server","value":"Updates","inline":true},{"name":"Channel","value":"<@&67>"}],
                 "footer":{"text":"See you","icon_url":"https://example.test/icon.png"},
                 "thumbnail":{"url":"https://example.test/a.png"}},
                {"type":"rich","description":"Second"},
                {"type":"article","title":"External preview","url":"https://example.test/page"}
            ]}"#;
        let original = j(message);
        let expected = j(&message
            .replace("Roles", "Роли")
            .replace("Choose a role", "Выберите роль")
            .replace("** in ", "** в ")
            .replace(r#""name":"Server""#, r#""name":"Сервер""#)
            .replace(r#""value":"Updates""#, r#""value":"Новости""#)
            .replace(r#""name":"Channel""#, r#""name":"Канал""#)
            .replace("See you", "До встречи")
            .replace("Second", "Второй"));
        let request = "[1] Roles\n[2] Choose a role\n[3] in\n[4] Server\n[5] Updates\n[6] Channel\n[7] See you\n[8] Second";
        for automatic in [false, true] {
            let (model, p) = with_model();
            model.show_in_rows();
            let mut host = Rec::default().answer_fetch(
                "GET",
                &url("auto", "ru", &encode_component(request)),
                200,
                r#"{"translation":"[1] Роли [2] Выберите роль [3] в [4] Сервер [5] Новости [6] Канал [7] До встречи [8] Второй","sourceLanguage":"en"}"#,
            );
            host.settings
                .insert("receivedOutput".into(), Val::Str("ru".into()));
            host.settings
                .insert("replaceText".into(), Val::Bool(automatic));
            gateway(&p, &mut host, "MESSAGE_CREATE", message);
            click(&p, &mut host, 5);
            if !automatic {
                assert!(host.dispatched.is_empty());
                assert!(matches!(
                    model.get(5),
                    Some(MessageTranslation::Translated {
                        can_replace: true,
                        ..
                    })
                ));
                p.on_event(
                    &mut host,
                    Event::Ui(UiEvent::MenuAction {
                        entry: MENU_SHOW_INLINE,
                        message_id: 5,
                        channel_id: 8,
                    }),
                );
            }
            let mut queued = host.dispatched.pop().unwrap();
            assert_eq!(goes_out(&p, &mut host, &mut queued), Verdict::Changed);
            assert_eq!(queued.at(&["d", "embeds"]), expected.get("embeds"));
            assert!(queued.at(&["d", "components"]).is_none());
            assert!(queued.at(&["d", "content"]).is_none());
            dismiss(&p, &mut host);
            let mut restored = host.dispatched.pop().unwrap();
            assert_eq!(goes_out(&p, &mut host, &mut restored), Verdict::Changed);
            assert_eq!(restored.at(&["d", "embeds"]), original.get("embeds"));
            assert_eq!(host.fetch_calls.len(), 1);
        }
    }

    #[test]
    fn an_embed_with_an_oversized_translated_field_stays_in_a_card() {
        let (model, p) = with_model();
        model.show_in_rows();
        let message = BOT_EMBED.replace(
            r#""description":"Bonjour""#,
            r#""title":"Title","description":"Bonjour""#,
        );
        let reply = serde_json::json!({"translation":format!("[1] {} [2] Hello","a".repeat(257)),"sourceLanguage":"en"}).to_string();
        let mut host = Rec::default().answer_fetch(
            "GET",
            &url("auto", "en", &encode_component("[1] Title\n[2] Bonjour")),
            200,
            &reply,
        );
        gateway(&p, &mut host, "MESSAGE_CREATE", &message);
        click(&p, &mut host, 5);
        assert!(host.dispatched.is_empty());
        assert!(matches!(
            model.get(5),
            Some(MessageTranslation::Translated {
                native: false,
                can_replace: false,
                ..
            })
        ));
    }

    #[test]
    fn a_forward_replaces_and_restores_only_the_snapshot_text() {
        let source = j(FORWARD);
        for automatic in [false, true] {
            let (model, p) = with_model();
            model.show_in_rows();
            let mut host = bonjour();
            host.settings
                .insert("replaceText".into(), Val::Bool(automatic));
            gateway(&p, &mut host, "MESSAGE_CREATE", FORWARD);
            click(&p, &mut host, 5);
            if !automatic {
                assert!(host.dispatched.is_empty());
                assert_eq!(model.get(5), translated("Hello", "French", true));
                p.on_event(
                    &mut host,
                    Event::Ui(UiEvent::MenuAction {
                        entry: MENU_SHOW_INLINE,
                        message_id: 5,
                        channel_id: 8,
                    }),
                );
            }
            let mut queued = host.dispatched.pop().unwrap();
            assert_eq!(goes_out(&p, &mut host, &mut queued), Verdict::Changed);
            let d = queued.get("d").unwrap();
            assert!(d.get("content").is_none());
            assert!(d.get("message_reference").is_none());
            let mut expected = source.clone();
            assert!(
                message_content(&source)
                    .unwrap()
                    .set_text(&mut expected, &TextPatch::Text("Hello".into()))
            );
            assert_eq!(
                d.get("message_snapshots"),
                expected.get("message_snapshots")
            );

            gateway(
                &p,
                &mut host,
                "MESSAGE_UPDATE",
                r#"{"id":"5","channel_id":"8","content":"","flags":1}"#,
            );
            assert!(model.offers(MENU_DISMISS, 5));
            dismiss(&p, &mut host);
            let mut restore = host.dispatched.pop().unwrap();
            assert_eq!(goes_out(&p, &mut host, &mut restore), Verdict::Changed);
            assert_eq!(
                restore.at(&["d", "message_snapshots"]),
                source.get("message_snapshots")
            );
            assert_eq!(host.fetch_calls.len(), 1);
        }
    }

    #[test]
    fn a_forward_uses_new_snapshot_metadata_and_withdraws_stale_updates() {
        let (model, p) = with_model();
        model.show_in_rows();
        let mut host = bonjour();
        gateway(&p, &mut host, "MESSAGE_CREATE", FORWARD);
        click(&p, &mut host, 5);
        let mut queued = host.dispatched.pop().unwrap();
        let changed = FORWARD.replace("image.png", "hidden.png");
        let mut local = j(&format!(r#"{{"op":0,"t":"MESSAGE_UPDATE","d":{changed}}}"#));
        assert_eq!(goes_out(&p, &mut host, &mut local), Verdict::Changed);
        assert_eq!(goes_out(&p, &mut host, &mut queued), Verdict::Changed);
        assert_eq!(
            queued.at(&["d", "message_snapshots"]),
            local.at(&["d", "message_snapshots"])
        );
        dismiss(&p, &mut host);
        let mut restore = host.dispatched.pop().unwrap();
        assert_eq!(goes_out(&p, &mut host, &mut restore), Verdict::Changed);
        assert_eq!(
            restore.at(&["d", "message_snapshots"]),
            j(&changed).get("message_snapshots")
        );

        click(&p, &mut host, 5);
        let mut queued = host.dispatched.pop().unwrap();
        gateway(
            &p,
            &mut host,
            "MESSAGE_UPDATE",
            r#"{"id":"5","message_snapshots":[{"message":{"content":"Bonsoir"}}]}"#,
        );
        assert_eq!(model.content_of(5).as_deref(), Some("Bonsoir"));
        assert_eq!(goes_out(&p, &mut host, &mut queued), Verdict::Drop);
    }

    #[test]
    fn the_command_answers_for_a_message_its_row_already_translates() {
        let link = "https://discord.com/channels/1/8/5";
        let (model, p, mut h) = replaced();
        h = h.answer_fetch(
            "GET",
            &url("auto", "de", "Bonjour"),
            200,
            r#"{"translation":"Hallo","sourceLanguage":"fr"}"#,
        );
        let queued = h.dispatched.len();
        let said = run(&p, &mut h, "translate", &[("message", link)]);
        assert!(said.contains("Hello"), "{said}");
        let said = run(&p, &mut h, "translate", &[("message", link), ("to", "de")]);
        assert!(said.contains("Hallo"), "{said}");
        assert_eq!(h.dispatched.len(), queued, "its row stays as it is");
        assert!(model.lock().entries.get(&5).unwrap().replaced());

        let (model, p) = with_model();
        gateway(&p, &mut h, "MESSAGE_CREATE", ORIGINAL);
        model.lock().reserve(5, 8).unwrap();
        let said = run(&p, &mut h, "translate", &[("message", link)]);
        assert_eq!(said, tr("", "translate-busy", &[]));
        assert_ne!(said, "translate-busy");
        assert_eq!(model.get(5), Some(MessageTranslation::Translating));
    }

    #[test]
    fn a_marker_the_provider_changed_is_not_shown_raw() {
        let values = ["@member".to_owned(), "https://a.org/__PC1__".to_owned()];
        let card = |text: &str| restore_tokens(text, "__PC", &values);
        for changed in [
            "Hi __PC0__!",
            "Hi __ PC0 __!",
            "Hi __pc0__!",
            "Hi __PC 0__!",
            "Hi _PC0_!",
            "Hi __PC0!",
            "Hi PC0__!",
            "Hi __ПК0__!",
            "Hi ＿＿PC0＿＿!",
        ] {
            assert_eq!(card(changed), "Hi @member!", "{changed}");
            let one = ["<@1>".to_owned()];
            let incomplete = ["Hi _PC0_!", "Hi __PC0!", "Hi PC0__!"];
            let inline = (!incomplete.contains(&changed)).then_some("Hi <@1>!");
            assert_eq!(
                restore_markdown(changed, &one).as_deref(),
                inline,
                "{changed}"
            );
            let duplicate = format!("__PC0__ {changed}");
            assert_eq!(restore_markdown(&duplicate, &one), None, "{duplicate}");
        }
        assert_eq!(card("__ PC0 ____PC1__"), "@memberhttps://a.org/__PC1__");
        assert_eq!(card("a __PC7__b"), "a b", "no such marker went out");
        assert_eq!(card("my PC 0 is on"), "my PC 0 is on");
        assert_eq!(restore_tokens("a __b 1", "__PC", &[]), "a __b 1");

        let (model, p) = with_model();
        model.show_in_rows();
        let mut h = Rec::default().answer_fetch(
            "GET",
            &url("auto", "en", "Bonjour%20__PC0__"),
            200,
            r#"{"translation":"Hello __PC0","sourceLanguage":"fr"}"#,
        );
        replacing(&mut h);
        gateway(
            &p,
            &mut h,
            "MESSAGE_CREATE",
            r#"{"id":"5","channel_id":"8","content":"Bonjour <@123>","mentions":[{"id":"123","username":"member"}]}"#,
        );
        click(&p, &mut h, 5);
        assert_eq!(model.get(5), translated("Hello @member", "French", true));
        assert!(h.dispatched.is_empty());
    }

    #[test]
    fn mentions_in_a_message_show_the_nick_not_the_id() {
        let model = Translations::default();
        let message = j(r#"{
            "id":"10","channel_id":"9","content":"oi <@123> e <@!456>, ve <@999>",
            "author":{"id":"1","username":"autor","global_name":"Autor"},
            "mentions":[
                {"id":"123","username":"pk","global_name":"pk"},
                {"id":"456","username":"moko","global_name":null}
            ]
        }"#);
        model.seen(&message, false);
        model.directory("READY", &j(r#"{"guilds":[{"roles":[{"id":"4","name":"Team"}],"channels":[{"id":"5","name":"chat"}]}]}"#));
        assert_eq!(
            model.display_text("<@&4> <#5> <:wave:123> <a:yes:45> <#7>"),
            "@Team #chat :wave: :yes: #…"
        );
        let text = model.content_of(10).unwrap();
        assert_eq!(model.display_text(&text), "oi @pk e @moko, ve @…");
    }
}
