//! MessageLogger's hook on the message row (task 2.3.4), on the view-render wrap of 2.3.10: after
//! `RowView`'s render, the row of a deleted or edited message gets its element wrapped with
//! PhoeCord's lines after it, through the shared [`Builders`]. The hook does not touch the
//! message's text.
//!
//! The children are text elements: "Deleted", or "Edited" and what the message said before
//! ([`Accessory::lines`], in the user's language). Nothing is styled and nothing waits for a
//! hover: no style setter or hover handler is read, so how the lines lay out next to the
//! client's element is not known. The `message_logger` plugin still marks deletions and edits
//! in the message's text as well.
//!
//! The id's offset is from the private recon note `re-2-3-10-render-abi-2026-11-29.md`, "Live
//! read" (build 0.1.0.2208). A row whose id does not look like a snowflake, or whose element
//! does not look like one, is left as the client drew it. Not run live (2.5.1); only the offset
//! was read live, for the note.

use crate::found::View;
use crate::hooks::abi::Memory;
use crate::hooks::element::{Builders, Child, intern};
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::ui::context_menu::plausible_snowflake;
use crate::ui::message_logger::{Accessory, MessageState};
use phoecord_i18n::Localizer;

/// Where `RowView` (the view, [`RenderCall::state`]) keeps its message's id, a `u64`:
/// `re-2-3-10-render-abi-2026-11-29.md`, "Live read" (checked against "Copy Message ID" on
/// 0.1.0.2208). Not checked on server-channel rows.
pub const ROW_MESSAGE_ID: usize = 0x88;

/// The id of the message the row at `view` draws; `None` when it cannot be read or does not
/// look like a snowflake.
pub fn row_message(memory: &impl Memory, view: usize) -> Option<u64> {
    let id = memory.word(view.checked_add(ROW_MESSAGE_ID)?)? as u64;
    plausible_snowflake(id).then_some(id)
}

/// What the built-in `message_logger` shows about a message.
pub fn logged(id: u64) -> Option<MessageState> {
    let mark = phoecord_plugins::message_logger::shared_marks().get(id)?;
    Some(MessageState {
        deleted: mark.deleted,
        history: mark.history,
    })
}

/// The [`ViewHook`] of [`View::MessageRow`]. `states` is what is logged about a message.
pub struct MessageRowHook<M, S> {
    memory: M,
    builders: Builders,
    strings: Localizer,
    states: S,
}

impl<M, S> MessageRowHook<M, S>
where
    M: Memory + Send + Sync + 'static,
    S: Fn(u64) -> Option<MessageState> + Send + Sync + 'static,
{
    /// # Safety
    /// `builders` must be the client's own functions (or stand-ins with their effects), and the
    /// hook's `after` may run only right after `RowView`'s render, on the thread that drew it,
    /// with the [`RenderCall::out`] that render wrote.
    pub unsafe fn new(memory: M, builders: Builders, strings: Localizer, states: S) -> Self {
        MessageRowHook {
            memory,
            builders,
            strings,
            states,
        }
    }
}

impl<M, S> ViewHook for MessageRowHook<M, S>
where
    M: Memory + Send + Sync + 'static,
    S: Fn(u64) -> Option<MessageState> + Send + Sync + 'static,
{
    fn after(&self, call: &RenderCall) {
        let Some(id) = row_message(&self.memory, call.state) else {
            return;
        };
        let Some(accessory) = (self.states)(id).and_then(|state| Accessory::for_message(&state))
        else {
            return;
        };
        // A line the bounded string store has no room for is left out; with none left,
        // `append` does nothing.
        let children: Vec<Child> = accessory
            .lines(&self.strings)
            .iter()
            .filter_map(|line| intern(line))
            .map(Child::Text)
            .collect();
        // TODO(2.3.4, style): strike a deleted message's text through and set the lines apart
        // from it. GPUI's style setters are not read.
        // TODO(2.3.4, hover): show the earlier versions on hover only. No hover handler is read,
        // so they are always shown.
        // SAFETY: what `new` requires of the builders and of when this runs. A refusal (no
        // element at `out`, no text element) leaves the row as the client drew it.
        let _ = unsafe { self.builders.append(&self.memory, call.out, &children) };
    }
}

/// Registers the hook for every render of the message row.
///
/// # Safety
/// As [`MessageRowHook::new`]; the registry must run it on `RowView`'s render.
pub unsafe fn add<M, S>(
    hooks: &mut ViewHooks,
    memory: M,
    builders: Builders,
    strings: Localizer,
    states: S,
) where
    M: Memory + Send + Sync + 'static,
    S: Fn(u64) -> Option<MessageState> + Send + Sync + 'static,
{
    // SAFETY: forwarded from the caller's contract.
    let hook = unsafe { MessageRowHook::new(memory, builders, strings, states) };
    hooks.add(View::MessageRow, hook);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element::{CHILDREN, stand_in};
    use std::collections::HashMap;

    const STATE: usize = 0x5000;
    /// A snowflake of late 2026.
    const ID: u64 = 1_576_002_719_922_262_037;
    const ORIGINAL: [u64; 4] = [0x11, 0x22, 0x33, 0];

    /// Stand-in client memory: words at addresses, everything else unreadable.
    #[derive(Default)]
    struct Words(HashMap<usize, u64>);

    impl Memory for Words {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            buf.chunks_mut(8).enumerate().all(|(i, chunk)| {
                self.0.get(&(addr + i * 8)).is_some_and(|word| {
                    chunk.copy_from_slice(&word.to_le_bytes()[..chunk.len()]);
                    true
                })
            })
        }
    }

    /// The memory of a row of message `id` whose render left `ORIGINAL` at `out`.
    fn row(id: u64, out: usize) -> Words {
        let mut words = Words::default();
        words.0.insert(STATE + ROW_MESSAGE_ID, id);
        for (i, word) in ORIGINAL.into_iter().enumerate() {
            words.0.insert(out + i * 8, word);
        }
        words
    }

    fn deleted(id: u64) -> Option<MessageState> {
        (id == ID).then(|| MessageState {
            deleted: true,
            history: Vec::new(),
        })
    }

    fn edited(id: u64) -> Option<MessageState> {
        (id == ID).then(|| MessageState {
            deleted: false,
            history: vec!["before".into()],
        })
    }

    /// Runs the hook after a render that left `ORIGINAL`, over the memory `memory` makes for
    /// that output. Returns the output's address and what it holds afterwards.
    fn run(
        memory: impl FnOnce(usize) -> Words,
        states: fn(u64) -> Option<MessageState>,
    ) -> (usize, [u64; 4]) {
        let mut out = ORIGINAL;
        let at = (&raw mut out) as usize;
        let call = RenderCall {
            view: View::MessageRow,
            out: at,
            window: 0,
            state: STATE,
            cx: 0,
        };
        stand_in::take();
        // SAFETY: the builders are the stand-ins and `call.out` is four writable words.
        let hook = unsafe {
            MessageRowHook::new(memory(at), stand_in::BUILDERS, Localizer::new("en"), states)
        };
        hook.after(&call);
        (at, out)
    }

    #[test]
    fn it_registers_on_the_message_row_only() {
        let mut hooks = ViewHooks::new();
        // SAFETY: the builders are the stand-ins, and nothing runs the hook.
        unsafe {
            add(
                &mut hooks,
                Words::default(),
                stand_in::BUILDERS,
                Localizer::new("en"),
                deleted,
            )
        };
        assert_eq!(hooks.views(), [View::MessageRow]);
    }

    #[test]
    fn the_rows_message_id_is_read_only_when_it_looks_like_one() {
        assert_eq!(row_message(&row(ID, 0x9000), STATE), Some(ID));
        assert_eq!(row_message(&row(7, 0x9000), STATE), None);
        assert_eq!(row_message(&Words::default(), STATE), None);
    }

    #[test]
    fn a_marked_messages_row_gets_its_lines_as_text_after_the_clients_element() {
        use stand_in::Call;
        type States = fn(u64) -> Option<MessageState>;
        let cases: [(States, &[&str]); 2] = [
            (deleted, &["Deleted"]),
            (edited, &["Edited", "Was: before"]),
        ];
        for (states, lines) in cases {
            let (at, out) = run(|at| row(ID, at), states);
            let calls = stand_in::take();
            let (texts, rest) = calls.split_at(lines.len());
            let written: Vec<&str> = texts
                .iter()
                .map(|call| match call {
                    Call::Text { text, .. } => text.as_str(),
                    other => panic!("not a text: {other:?}"),
                })
                .collect();
            assert_eq!(written, lines);
            let [
                Call::Div { out: root, .. },
                pushes @ ..,
                Call::IntoAny { out: put, div },
            ] = rest
            else {
                panic!("unexpected calls: {rest:?}");
            };
            assert_eq!((put, div), (&at, root));
            assert_eq!(pushes.len(), 1 + lines.len());
            assert_eq!(
                pushes[0],
                Call::Push {
                    children: root + CHILDREN,
                    child: ORIGINAL
                }
            );
            assert_ne!(out, ORIGINAL);
        }
    }

    #[test]
    fn a_row_without_a_marked_message_is_left_alone() {
        let cases: [fn(usize) -> Words; 3] = [
            |at| row(ID + 1, at), // nothing logged about it
            |at| row(7, at),      // no snowflake where the id is
            |_| Words::default(), // nothing readable
        ];
        for memory in cases {
            let (_, out) = run(memory, deleted);
            assert_eq!(out, ORIGINAL);
            assert!(stand_in::take().is_empty(), "no client function is called");
        }
    }
}
