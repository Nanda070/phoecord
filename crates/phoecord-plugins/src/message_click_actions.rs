//! MessageClickActions: hold Backspace and click a message to delete it, double-click to edit
//! or reply (Vencord: MessageClickActions).
//!
//! Ported from Vencord `src/plugins/messageClickActions/index.ts` (GPL-3.0-or-later, Copyright
//! (c) 2023 Vendicated and contributors; author Ven). Vencord watches Backspace, and on a click
//! on a message:
//!
//! - with Backspace held (`enableDeleteOnClick`): deletes the message when it is yours, when you
//!   may manage messages in the channel, or when it is an interaction of an app you installed
//!   for yourself; a message MessageLogger kept after it was deleted is removed from the log
//!   instead;
//! - otherwise on a double click (`requireModifier` asks for Shift or Ctrl as well; nothing in a
//!   server channel you cannot send in, nor on a logged-deleted message): your own sent message
//!   opens for editing (`enableDoubleClickToEdit`), another's gets a pending reply
//!   (`enableDoubleClickToReply`; not for system messages or ephemeral ones), pinging its author
//!   unless Shift is held (inverted by `requireModifier`) or NoReplyMention says otherwise.
//!
//! This module is the rule: [`decide`] says what a click does, and [`delete_route`] and
//! [`delete_logged`] are what a delete does. Settings are read with [`Settings::read`]. What
//! the click is made of (the click count, the modifiers and Backspace, from the client's own
//! input) is not reachable from a plugin yet, so the plugin handles no event itself; the
//! in-process UI hook that delivers a row's click calls [`decide`] (task 2.4.13 left that hook
//! to 2.5.1's live run, see `docs/PLUGINS.md`). Replies keep NoReplyMention's job on the wire:
//! the pending reply asks for a ping and that plugin turns it off where its rules say so.

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Verdict};

/// Vencord's `MessageTypeSets.REPLYABLE`: default (0), reply (19), chat input command (20),
/// context menu command (23) and the other types Discord lets you reply to.
const REPLYABLE: [i64; 4] = [0, 19, 20, 23];
/// Discord's message flag for a message only its recipient sees.
const EPHEMERAL: i64 = 1 << 6;

/// The plugin's four settings, named as Vencord's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub delete_on_click: bool,
    pub double_click_to_edit: bool,
    pub double_click_to_reply: bool,
    pub require_modifier: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            delete_on_click: true,
            double_click_to_edit: true,
            double_click_to_reply: true,
            require_modifier: false,
        }
    }
}

impl Settings {
    pub fn read(host: &dyn Host) -> Settings {
        let flag = |key: &str, default| {
            host.setting(key)
                .and_then(|v| v.as_bool())
                .unwrap_or(default)
        };
        let d = Settings::default();
        Settings {
            delete_on_click: flag("enableDeleteOnClick", d.delete_on_click),
            double_click_to_edit: flag("enableDoubleClickToEdit", d.double_click_to_edit),
            double_click_to_reply: flag("enableDoubleClickToReply", d.double_click_to_reply),
            require_modifier: flag("requireModifier", d.require_modifier),
        }
    }
}

/// One click on a message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Click {
    /// The click count (`event.detail`): 2 is a double click.
    pub count: u32,
    pub ctrl: bool,
    pub shift: bool,
    /// Backspace is held.
    pub backspace: bool,
}

/// What is known of the clicked message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Target {
    /// You wrote it.
    pub mine: bool,
    /// MessageLogger kept it after it was deleted.
    pub logged_deleted: bool,
    /// It is a sent message, not one still sending or failed.
    pub sent: bool,
    /// You are already editing it.
    pub editing: bool,
    /// Its `type`.
    pub kind: i64,
    /// Its `flags`.
    pub flags: i64,
    /// It is an interaction of an app you installed for yourself.
    pub own_user_app: bool,
}

/// What the channel lets you do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rights {
    /// A server channel (a DM has no permissions).
    pub in_guild: bool,
    pub send_messages: bool,
    pub manage_messages: bool,
}

/// What a click does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Nothing: the click is the client's.
    Nothing,
    /// Open the message for editing; the click is consumed.
    Edit,
    /// A pending reply, pinging the author or not.
    Reply { mention: bool },
    /// Delete the message; the click is consumed.
    Delete,
    /// Remove a logged-deleted message from the log; the click is consumed.
    RemoveLogged,
}

/// Vencord's `onMessageClick`.
pub fn decide(s: &Settings, click: Click, target: Target, rights: Rights) -> Action {
    if !click.backspace {
        if click.count < 2 {
            return Action::Nothing;
        }
        if s.require_modifier && !click.ctrl && !click.shift {
            return Action::Nothing;
        }
        if rights.in_guild && !rights.send_messages {
            return Action::Nothing;
        }
        if target.logged_deleted {
            return Action::Nothing;
        }
        if target.mine {
            return if s.double_click_to_edit && !target.editing && target.sent {
                Action::Edit
            } else {
                Action::Nothing
            };
        }
        if !s.double_click_to_reply {
            return Action::Nothing;
        }
        if !REPLYABLE.contains(&target.kind) || target.flags & EPHEMERAL != 0 {
            return Action::Nothing;
        }
        let shift = click.shift && !s.require_modifier;
        return Action::Reply { mention: !shift };
    }
    if s.delete_on_click && (target.mine || rights.manage_messages || target.own_user_app) {
        return if target.logged_deleted {
            Action::RemoveLogged
        } else {
            Action::Delete
        };
    }
    Action::Nothing
}

/// The route that deletes a message (`MessageActions.deleteMessage`).
pub fn delete_route(channel: u64, message: u64) -> String {
    format!("/channels/{channel}/messages/{message}")
}

/// Deletes a message as the user, through the host's rate limiter. `Err` carries the host's or
/// Discord's refusal.
pub fn delete(host: &mut dyn Host, channel: u64, message: u64) -> Result<(), String> {
    let answer = host.rest("DELETE", &delete_route(channel, message), None)?;
    if (200..300).contains(&answer.status) {
        Ok(())
    } else {
        Err(format!("status {}", answer.status))
    }
}

/// Vencord's `FluxDispatcher.dispatch({ type: "MESSAGE_DELETE", mlDeleted: true })`: the local
/// event that drops a logged-deleted message from the screen and the log, as a gateway frame.
pub fn delete_logged(channel: u64, message: u64) -> phoecord_core::Val {
    phoecord_core::Val::from_json(serde_json::json!({
        "op": 0,
        "t": "MESSAGE_DELETE",
        "d": {
            "id": message.to_string(),
            "channel_id": channel.to_string(),
        },
    }))
}

pub struct MessageClickActions {
    manifest: Manifest,
}

impl MessageClickActions {
    pub fn new() -> MessageClickActions {
        let mut manifest = Manifest::new(
            "message_click_actions",
            "MessageClickActions",
            env!("CARGO_PKG_VERSION"),
            "Hold Backspace and click to delete, double click to edit/reply",
        );
        manifest.authors = vec!["Ven".into()];
        manifest.vencord = Some("MessageClickActions".into());
        MessageClickActions { manifest }
    }
}

impl Default for MessageClickActions {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for MessageClickActions {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Nothing on the wire: the click is the loader's.
    fn wants(&self, _event: &EventKind) -> bool {
        false
    }

    fn on_event(&self, _host: &mut dyn Host, _event: Event<'_>) -> Verdict {
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Rec;
    use phoecord_core::Val;
    use phoecord_core::plugin::HostResponse;

    const OPEN: Rights = Rights {
        in_guild: true,
        send_messages: true,
        manage_messages: false,
    };
    const MINE: Target = Target {
        mine: true,
        sent: true,
        logged_deleted: false,
        editing: false,
        kind: 0,
        flags: 0,
        own_user_app: false,
    };
    const THEIRS: Target = Target {
        mine: false,
        sent: true,
        logged_deleted: false,
        editing: false,
        kind: 0,
        flags: 0,
        own_user_app: false,
    };
    const DOUBLE: Click = Click {
        count: 2,
        ctrl: false,
        shift: false,
        backspace: false,
    };

    #[test]
    fn a_double_click_edits_your_message_and_replies_to_others() {
        let s = Settings::default();
        assert_eq!(decide(&s, DOUBLE, MINE, OPEN), Action::Edit);
        assert_eq!(
            decide(&s, DOUBLE, THEIRS, OPEN),
            Action::Reply { mention: true }
        );
        let shift = Click {
            shift: true,
            ..DOUBLE
        };
        assert_eq!(
            decide(&s, shift, THEIRS, OPEN),
            Action::Reply { mention: false }
        );
        // One click is the client's.
        let single = Click { count: 1, ..DOUBLE };
        assert_eq!(decide(&s, single, MINE, OPEN), Action::Nothing);
    }

    #[test]
    fn the_double_click_rules_of_vencord_hold() {
        let s = Settings::default();
        let no_send = Rights {
            send_messages: false,
            ..OPEN
        };
        assert_eq!(decide(&s, DOUBLE, MINE, no_send), Action::Nothing);
        // A DM has no permissions to lack.
        let dm = Rights {
            in_guild: false,
            send_messages: false,
            manage_messages: false,
        };
        assert_eq!(decide(&s, DOUBLE, MINE, dm), Action::Edit);
        let editing = Target {
            editing: true,
            ..MINE
        };
        assert_eq!(decide(&s, DOUBLE, editing, OPEN), Action::Nothing);
        let sending = Target {
            sent: false,
            ..MINE
        };
        assert_eq!(decide(&s, DOUBLE, sending, OPEN), Action::Nothing);
        let gone = Target {
            logged_deleted: true,
            ..THEIRS
        };
        assert_eq!(decide(&s, DOUBLE, gone, OPEN), Action::Nothing);
        for (kind, flags) in [(7, 0), (0, EPHEMERAL)] {
            let target = Target {
                kind,
                flags,
                ..THEIRS
            };
            assert_eq!(decide(&s, DOUBLE, target, OPEN), Action::Nothing);
        }
        let reply = Target { kind: 19, ..THEIRS };
        assert!(matches!(
            decide(&s, DOUBLE, reply, OPEN),
            Action::Reply { .. }
        ));
    }

    #[test]
    fn the_settings_turn_each_action_off_and_a_modifier_can_be_required() {
        let off = |f: fn(&mut Settings)| {
            let mut s = Settings::default();
            f(&mut s);
            s
        };
        let s = off(|s| s.double_click_to_edit = false);
        assert_eq!(decide(&s, DOUBLE, MINE, OPEN), Action::Nothing);
        let s = off(|s| s.double_click_to_reply = false);
        assert_eq!(decide(&s, DOUBLE, THEIRS, OPEN), Action::Nothing);
        let s = off(|s| s.require_modifier = true);
        assert_eq!(decide(&s, DOUBLE, MINE, OPEN), Action::Nothing);
        let ctrl = Click {
            ctrl: true,
            ..DOUBLE
        };
        assert_eq!(decide(&s, ctrl, MINE, OPEN), Action::Edit);
        // With a modifier required, Shift no longer means "do not ping".
        let shift = Click {
            shift: true,
            ..DOUBLE
        };
        assert_eq!(
            decide(&s, shift, THEIRS, OPEN),
            Action::Reply { mention: true }
        );
    }

    #[test]
    fn backspace_and_a_click_deletes_what_you_may() {
        let s = Settings::default();
        let held = Click {
            count: 1,
            backspace: true,
            ..DOUBLE
        };
        assert_eq!(decide(&s, held, MINE, OPEN), Action::Delete);
        assert_eq!(decide(&s, held, THEIRS, OPEN), Action::Nothing);
        let moderator = Rights {
            manage_messages: true,
            ..OPEN
        };
        assert_eq!(decide(&s, held, THEIRS, moderator), Action::Delete);
        let app = Target {
            own_user_app: true,
            ..THEIRS
        };
        assert_eq!(decide(&s, held, app, OPEN), Action::Delete);
        let logged = Target {
            logged_deleted: true,
            ..MINE
        };
        assert_eq!(decide(&s, held, logged, OPEN), Action::RemoveLogged);
        let s = Settings {
            delete_on_click: false,
            ..s
        };
        assert_eq!(decide(&s, held, MINE, OPEN), Action::Nothing);
    }

    #[test]
    fn settings_default_to_vencords_and_are_read_by_name() {
        let h = Rec::default();
        assert_eq!(Settings::read(&h), Settings::default());
        let h = Rec::default()
            .with("enableDeleteOnClick", Val::Bool(false))
            .with("requireModifier", Val::Bool(true));
        let s = Settings::read(&h);
        assert!(!s.delete_on_click && s.require_modifier && s.double_click_to_edit);
    }

    #[test]
    fn a_delete_goes_to_the_messages_route_and_reports_a_refusal() {
        assert_eq!(delete_route(5, 9), "/channels/5/messages/9");
        let mut h = Rec::default();
        h.rest_answers.insert(
            "DELETE /channels/5/messages/9".into(),
            HostResponse::new(204),
        );
        assert_eq!(delete(&mut h, 5, 9), Ok(()));
        assert_eq!(h.rest_calls[0].0, "DELETE /channels/5/messages/9");
        assert!(delete(&mut h, 5, 10).is_err(), "unscripted answers are 404");
        let frame = delete_logged(5, 9);
        assert_eq!(frame.str_at(&["t"]), Some("MESSAGE_DELETE"));
        assert_eq!(frame.str_at(&["d", "id"]), Some("9"));
    }

    #[test]
    fn the_plugin_handles_no_wire_event() {
        let p = MessageClickActions::new();
        assert!(!p.wants(&EventKind::Dispatch {
            name: "MESSAGE_CREATE"
        }));
    }
}
