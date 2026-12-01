//! MessageLogger's hook on the message row (task 2.3.4), on the view-render wrap of 2.3.10: after
//! `RowView`'s render, the row of a deleted or edited message is marked through the shared
//! [`Builders::mark`]. The hook does not touch the message's text.
//!
//! A deleted message's element is struck through and dimmed, with "Deleted" after it. An edited
//! one gets "Edited". What the message said before ([`Accessory::earlier`], in the user's
//! language) is invisible until the pointer is over the row; it keeps its room meanwhile, as a
//! hover cannot change layout. Without the style functions ([`Builders::styling`]) nothing is
//! struck through and every line is always shown. While the hook is on, the `message_logger`
//! plugin leaves the message's text alone (`Marks::show_in_rows`).
//!
//! **BlurNSFW** (2.3.18) has one too, [`VeilHook`], added last: the whole row of a message the
//! `blur_nsfw` plugin names is veiled until hovered. Without the style functions the row stays
//! visible. Whether a server channel's row keeps its id at the offset below was not read.
//!
//! **Translate** (2.4.9) has a hook of its own on the same render, [`TranslationRowHook`]: for a
//! message the `translate` plugin keeps something for, [`translation::lines`] go under the row's
//! element as unstyled text, through [`Builders::append`]. Vencord's "Dismiss" is not drawn:
//! nothing can be clicked. A new translation shows when the client next draws the row.
//!
//! The id's offset is from the private recon note `re-2-3-10-render-abi-2026-11-29.md`, "Live
//! read" (build 0.1.0.2208). A row whose id does not look like a snowflake, or whose element
//! does not look like one, is left as the client drew it. Not run live (2.5.1); only the offset
//! was read live, for the note.

use crate::found::View;
use crate::hooks::abi::Memory;
use crate::hooks::element::{Builders, Child, Marking, intern};
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::ui::context_menu::plausible_snowflake;
use crate::ui::message_logger::{Accessory, MessageState};
use crate::ui::translation;
use phoecord_i18n::Localizer;
use phoecord_plugins::translate::MessageTranslation;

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
        history: mark.history.into_iter().map(|v| v.content).collect(),
    })
}

/// What the built-in `translate` keeps for a message.
pub fn translated(id: u64) -> Option<MessageTranslation> {
    phoecord_plugins::translate::shared_translations().get(id)
}

/// The translation accessory on [`View::MessageRow`]. `translations` is what goes under a
/// message.
pub struct TranslationRowHook<M, T> {
    memory: M,
    builders: Builders,
    strings: Localizer,
    translations: T,
}

impl<M, T> TranslationRowHook<M, T>
where
    M: Memory + Send + Sync + 'static,
    T: Fn(u64) -> Option<MessageTranslation> + Send + Sync + 'static,
{
    /// # Safety
    /// As [`MessageRowHook::new`].
    pub unsafe fn new(memory: M, builders: Builders, strings: Localizer, translations: T) -> Self {
        TranslationRowHook {
            memory,
            builders,
            strings,
            translations,
        }
    }
}

impl<M, T> ViewHook for TranslationRowHook<M, T>
where
    M: Memory + Send + Sync + 'static,
    T: Fn(u64) -> Option<MessageTranslation> + Send + Sync + 'static,
{
    fn after(&self, call: &RenderCall) {
        let Some(id) = row_message(&self.memory, call.state) else {
            return;
        };
        let Some(shown) = (self.translations)(id) else {
            return;
        };
        // A line the bounded string store has no room for is left out.
        let lines: Vec<Child> = translation::lines(&shown, &self.strings)
            .iter()
            .filter_map(|line| intern(line))
            .map(Child::Text)
            .collect();
        // SAFETY: what `new` requires of the builders and of when this runs. A refusal leaves
        // the row as it was.
        let _ = unsafe { self.builders.append(&self.memory, call.out, &lines) };
    }
}

/// Registers the translation accessory for every render of the message row. Add it after
/// [`add`], so the marks of a logged message stay inside the row.
///
/// # Safety
/// As [`add`].
pub unsafe fn add_translations<M, T>(
    hooks: &mut ViewHooks,
    memory: M,
    builders: Builders,
    strings: Localizer,
    translations: T,
) where
    M: Memory + Send + Sync + 'static,
    T: Fn(u64) -> Option<MessageTranslation> + Send + Sync + 'static,
{
    // SAFETY: forwarded from the caller's contract.
    let hook = unsafe { TranslationRowHook::new(memory, builders, strings, translations) };
    hooks.add(View::MessageRow, hook);
}

/// BlurNSFW (2.3.18) on [`View::MessageRow`]: the row of a message `hidden` names is veiled
/// until hovered ([`Builders::veil`]).
pub struct VeilHook<M, H> {
    memory: M,
    builders: Builders,
    hidden: H,
}

impl<M, H> ViewHook for VeilHook<M, H>
where
    M: Memory + Send + Sync + 'static,
    H: Fn(u64) -> bool + Send + Sync + 'static,
{
    fn after(&self, call: &RenderCall) {
        let Some(id) = row_message(&self.memory, call.state) else {
            return;
        };
        if (self.hidden)(id) {
            // SAFETY: what `add_veil` requires of the builders and of when this runs. A refusal
            // leaves the row as it was.
            let _ = unsafe { self.builders.veil(&self.memory, call.out) };
        }
    }
}

/// What the built-in `blur_nsfw` says to hide.
pub fn blurred(id: u64) -> bool {
    phoecord_plugins::blur_nsfw::shared_blurred().contains(id)
}

/// Registers the veil for every render of the message row. Add it last, so that what the other
/// hooks put into the row is veiled with it.
///
/// # Safety
/// As [`add`].
pub unsafe fn add_veil<M, H>(hooks: &mut ViewHooks, memory: M, builders: Builders, hidden: H)
where
    M: Memory + Send + Sync + 'static,
    H: Fn(u64) -> bool + Send + Sync + 'static,
{
    hooks.add(
        View::MessageRow,
        VeilHook {
            memory,
            builders,
            hidden,
        },
    );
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
        // A line the bounded string store has no room for is left out.
        let text = |line: &str| intern(line).map(Child::Text);
        let label: Vec<Child> = text(&accessory.label(&self.strings)).into_iter().collect();
        let earlier: Vec<Child> = accessory
            .earlier(&self.strings)
            .iter()
            .filter_map(|line| text(line))
            .collect();
        let marking = Marking {
            struck: matches!(accessory, Accessory::Deleted { .. }),
            lines: &label,
            on_hover: &earlier,
        };
        // SAFETY: what `new` requires of the builders and of when this runs. A refusal (no
        // element at `out`, no text element) leaves the row as the client drew it.
        let _ = unsafe { self.builders.mark(&self.memory, call.out, &marking) };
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
    use crate::hooks::element::{HOVER_GROUP, VEIL_GROUP, VEILED_OPACITY, stand_in};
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

    /// The text of each `Call::Text`, in the order made.
    fn written(calls: &[stand_in::Call]) -> Vec<String> {
        calls
            .iter()
            .filter_map(|call| match call {
                stand_in::Call::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_deleted_messages_row_is_struck_through_and_labelled() {
        stand_in::take_looks();
        let (_, out) = run(|at| row(ID, at), deleted);
        assert_ne!(out, ORIGINAL);
        assert_eq!(written(&stand_in::take()), ["Deleted"]);
        let looks = stand_in::take_looks();
        assert_eq!(looks.iter().filter(|look| look.struck).count(), 1);
        assert!(looks.iter().all(|look| look.group_hover.is_none()));
    }

    #[test]
    fn an_edited_messages_row_shows_its_history_on_hover_only() {
        stand_in::take_looks();
        let (_, out) = run(|at| row(ID, at), edited);
        assert_ne!(out, ORIGINAL);
        assert_eq!(written(&stand_in::take()), ["Edited", "Was: before"]);
        let looks = stand_in::take_looks();
        assert!(looks.iter().all(|look| !look.struck));
        let [hidden, root] = &looks[..] else {
            panic!("two divs: {looks:?}");
        };
        assert_eq!(hidden.opacity, Some(0.0));
        assert!(hidden.group_hover.is_some());
        assert_eq!(root.group.as_deref(), Some(HOVER_GROUP));
    }

    /// As `run`, for the translation accessory in Russian.
    fn run_translation(
        translations: fn(u64) -> Option<MessageTranslation>,
    ) -> ([u64; 4], Vec<stand_in::Call>) {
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
            TranslationRowHook::new(
                row(ID, at),
                stand_in::BUILDERS,
                Localizer::new("ru"),
                translations,
            )
        };
        hook.after(&call);
        (out, stand_in::take())
    }

    #[test]
    fn a_translated_message_gets_its_translation_under_the_row() {
        let (out, calls) = run_translation(|id| {
            (id == ID).then(|| MessageTranslation::Translated {
                text: "Привет".into(),
                source_language: "German".into(),
            })
        });
        assert_ne!(out, ORIGINAL);
        assert_eq!(written(&calls), ["Привет", "Переведено с языка: German"]);
    }

    #[test]
    fn a_row_without_a_translation_is_left_alone() {
        let (out, calls) = run_translation(|_| None);
        assert_eq!(out, ORIGINAL);
        assert!(calls.is_empty());
    }

    /// Runs the veil over a row of `ID`, hiding the ids `hidden` names.
    fn run_veil(builders: Builders, hidden: fn(u64) -> bool) -> ([u64; 4], Vec<stand_in::Call>) {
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
        stand_in::take_looks();
        let mut hooks = ViewHooks::new();
        // SAFETY: the builders are the stand-ins; the registry is dropped without being run.
        unsafe { add_veil(&mut hooks, Words::default(), builders, hidden) };
        assert_eq!(hooks.views(), [View::MessageRow]);
        let hook = VeilHook {
            memory: row(ID, at),
            builders,
            hidden,
        };
        hook.after(&call);
        (out, stand_in::take())
    }

    #[test]
    fn a_hidden_messages_row_is_veiled_until_hovered() {
        let (out, _) = run_veil(stand_in::BUILDERS, |id| id == ID);
        assert_ne!(out, ORIGINAL);
        let looks = stand_in::take_looks();
        let group = looks.iter().find_map(|look| look.group.clone());
        assert_eq!(group.as_deref(), Some(VEIL_GROUP));
        let veiled: Vec<_> = looks.iter().filter(|look| look.opacity.is_some()).collect();
        let [veiled] = &veiled[..] else {
            panic!("one veiled div: {looks:?}");
        };
        assert_eq!(veiled.opacity, Some(VEILED_OPACITY));
        assert_eq!(
            veiled.group_hover,
            Some((VEIL_GROUP.to_string(), Some(1.0)))
        );
    }

    #[test]
    fn other_rows_and_a_client_without_styling_are_left_alone() {
        let (out, calls) = run_veil(stand_in::BUILDERS, |_| false);
        assert_eq!(out, ORIGINAL);
        assert!(calls.is_empty());
        let unstyled = Builders {
            styling: None,
            ..stand_in::BUILDERS
        };
        let (out, calls) = run_veil(unstyled, |_| true);
        assert_eq!(out, ORIGINAL);
        assert!(calls.is_empty());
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
