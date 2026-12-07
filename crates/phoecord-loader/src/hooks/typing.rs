//! TypingTweaks' typing line (task 2.3.15), on the view-render wrap of 2.3.10: after
//! `chat::typing::TypingIndicator`'s render, the client's "… is typing" is replaced with the line
//! the plugin builds: each typer's avatar and name in their role colour.
//!
//! Who types is read from the view itself (render's self, [`RenderCall::state`]): a `Vec` of
//! typers at [`TYPERS`] (capacity, pointer, length), each [`TYPER_SIZE`] bytes with the user id at
//! [`TYPER_USER`], and the server as an `Option<u64>` at [`GUILD`]. Read on 0.1.0.2208 from the
//! 2.3.15 probe's dumps of the view while one and then two people typed (private recon note
//! `re-2-3-15-chat-bar-2026-12-05.md`). On 0.1.0.2498 the three leading fields sit 0x230 further
//! (`view_layout`): read from the render's prologue, not live yet. Anything that does not read as that layout leaves the
//! client's line alone, and so does a typer the names model has never seen.
//!
//! Needs the style functions (to hide the client's line) and the text function; the avatars need
//! the image functions and are left out without them. Not run on Phoenix yet (live run 2).

use crate::found::View;
use crate::hooks::abi::Memory;
use crate::hooks::element::{Builders, Composed, holds_element};
use crate::hooks::kit_draw::KitDraw;
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::ui::context_menu::plausible_snowflake;
use crate::ui::kit::{Node, Size, Tone};
use phoecord_plugins::typing_tweaks::Part;
use std::sync::atomic::{AtomicU64, Ordering};

/// The channel the indicator is for, a `u64` (QuickReply's keys, [`shown_channel`]).
pub const CHANNEL: usize = 0x10;
/// `Option<u64>` of the channel's server: the tag (`1` = some) here, the id a word later.
pub const GUILD: usize = 0x18;
/// The typers' `Vec`: capacity, pointer, length.
pub const TYPERS: usize = 0x28;
/// One typer's size in that `Vec`.
pub const TYPER_SIZE: usize = 0x18;
/// Where a typer keeps its user id.
pub const TYPER_USER: usize = 0x10;
/// More than this many typers is not read: not the layout this hook knows.
const MOST: usize = 64;
/// Where the element may sit in what the render leaves in `out`: at its start, as most views,
/// or a few words in, as the member row.
const ELEMENT_AT: [usize; 2] = [0, 0x40];
/// The avatars' side, in px.
const AVATAR: f32 = 16.0;

/// Who types, read from the view at `view`: the server (`None` in a DM) and the typers' ids.
/// `None` when the words there are not that layout.
pub fn typers(memory: &impl Memory, view: usize) -> Option<(Option<u64>, Vec<u64>)> {
    let shift = crate::hooks::view_layout::current().typing_shift;
    let (guild_at, typers_at) = (GUILD + shift, TYPERS + shift);
    let guild = match memory.word(view.checked_add(guild_at)?)? {
        0 => None,
        1 => Some(memory.word(view + guild_at + 8)? as u64).filter(|&g| plausible_snowflake(g)),
        _ => return None,
    };
    let ptr = memory.word(view + typers_at + 8)?;
    let len = memory.word(view + typers_at + 16)?;
    let cap = memory.word(view + typers_at)?;
    if len > cap || len > MOST {
        return None;
    }
    let mut ids = Vec::with_capacity(len);
    for i in 0..len {
        let id = memory.word(ptr.checked_add(i * TYPER_SIZE + TYPER_USER)?)? as u64;
        if !plausible_snowflake(id) {
            return None;
        }
        ids.push(id);
    }
    Some((guild, ids))
}

/// The channel the typing indicator was last drawn for: the one Phoenix shows, as the indicator
/// sits under every channel's chat input. `0` until one is drawn.
static SHOWN: AtomicU64 = AtomicU64::new(0);

/// The channel Phoenix showed last; `None` before any. It is not cleared when a page without a
/// chat (settings, the friends list) opens.
pub fn shown_channel() -> Option<u64> {
    let id = SHOWN.load(Ordering::Relaxed);
    (id != 0).then_some(id)
}

/// The channel of the indicator at `view`; `None` when it does not look like a channel id.
pub fn channel_of(memory: &impl Memory, view: usize) -> Option<u64> {
    let shift = crate::hooks::view_layout::current().typing_shift;
    let id = memory.word(view.checked_add(CHANNEL + shift)?)? as u64;
    plausible_snowflake(id).then_some(id)
}

/// Keeps the channel of each drawn indicator for [`shown_channel`].
pub struct ChannelTracker<M>(pub M);

impl<M: Memory + Send + Sync + 'static> ViewHook for ChannelTracker<M> {
    fn before(&self, call: &RenderCall) {
        if let Some(id) = channel_of(&self.0, call.state) {
            SHOWN.store(id, Ordering::Relaxed);
        }
    }
}

/// Registers the tracker on [`View::Typing`].
pub fn track<M: Memory + Send + Sync + 'static>(hooks: &mut ViewHooks, memory: M) {
    hooks.add(View::Typing, ChannelTracker(memory));
}

/// The line as kit nodes; avatars only when `images`.
pub fn row(parts: &[Part], images: bool) -> Node {
    let mut children = Vec::with_capacity(parts.len() * 2);
    for part in parts {
        match part {
            Part::Person {
                name,
                color,
                avatar,
            } => {
                if let (true, Some(url)) = (images, avatar) {
                    children.push(Node::row(
                        0.0,
                        vec![Node::image(url.clone(), AVATAR, AVATAR)],
                    ));
                    children.push(Node::text(" ", Tone::Muted, Size::Small));
                }
                let tone = color.map_or(Tone::Text, Tone::Rgb);
                children.push(Node::text(name.clone(), tone, Size::Small));
            }
            Part::Text(text) => children.push(Node::text(text.clone(), Tone::Muted, Size::Small)),
        }
    }
    Node::row(0.0, children)
}

/// The typing-line surface.
pub struct TypingHook<M, L> {
    memory: M,
    builders: Builders,
    images: bool,
    line: L,
}

impl<M, L> TypingHook<M, L>
where
    M: Memory + Send + Sync + 'static,
    L: Fn(Option<u64>, &[u64]) -> Option<Vec<Part>> + Send + Sync + 'static,
{
    /// `images`: the builders carry the image functions.
    ///
    /// # Safety
    /// `builders` must be the client's own functions (or stand-ins with their effects), and the
    /// hook's `after` may run only right after `TypingIndicator`'s render, on the thread that drew
    /// it, with the [`RenderCall`] of that render.
    pub unsafe fn new(memory: M, builders: Builders, images: bool, line: L) -> Self {
        TypingHook {
            memory,
            builders,
            images,
            line,
        }
    }
}

impl<M, L> ViewHook for TypingHook<M, L>
where
    M: Memory + Send + Sync + 'static,
    L: Fn(Option<u64>, &[u64]) -> Option<Vec<Part>> + Send + Sync + 'static,
{
    fn after(&self, call: &RenderCall) {
        let Some((guild, ids)) = typers(&self.memory, call.state) else {
            return;
        };
        let Some(parts) = (self.line)(guild, &ids) else {
            return;
        };
        let Some(out) = ELEMENT_AT
            .iter()
            .filter_map(|at| call.out.checked_add(*at))
            .find(|&at| holds_element(&self.memory, at))
        else {
            return;
        };
        let kit = KitDraw {
            builders: &self.builders,
            // Nothing in the line is clickable.
            key_base: 0,
        };
        // SAFETY: what `new` requires of the builders and of when this runs.
        let Some(drawn) = (unsafe { kit.draw(&row(&parts, self.images)) }) else {
            return;
        };
        let below = [drawn];
        let composed = Composed {
            hide: true,
            below: &below,
            ..Composed::default()
        };
        // SAFETY: as above. A refusal leaves the client's line.
        let _ = unsafe { self.builders.compose(&self.memory, out, &composed) };
    }
}

/// What the built-in `typing_tweaks` makes of `typers`.
pub fn plugin_line(guild: Option<u64>, typers: &[u64]) -> Option<Vec<Part>> {
    let names = phoecord_plugins::names::shared_names();
    phoecord_plugins::typing_tweaks::shared_typing().line(&names, guild, typers)
}

/// Registers the surface on [`View::Typing`].
///
/// # Safety
/// As [`TypingHook::new`].
pub unsafe fn add<M, L>(hooks: &mut ViewHooks, memory: M, builders: Builders, images: bool, line: L)
where
    M: Memory + Send + Sync + 'static,
    L: Fn(Option<u64>, &[u64]) -> Option<Vec<Part>> + Send + Sync + 'static,
{
    // SAFETY: forwarded from the caller's contract.
    let hook = unsafe { TypingHook::new(memory, builders, images, line) };
    hooks.add(View::Typing, hook);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element::stand_in;
    use std::collections::HashMap;

    const STATE: usize = 0x4000;
    const LIST: usize = 0x9000;
    const G: u64 = 1_324_239_354_154_975_252;
    const ANN: u64 = 168_290_535_847_493_632;
    const BOB: u64 = 336_081_411_050_045_440;

    #[derive(Default)]
    struct Words(HashMap<usize, u64>);
    impl Memory for Words {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            buf.chunks_mut(8).enumerate().all(|(i, chunk)| {
                self.0.get(&(addr + i * 8)).is_some_and(|w| {
                    chunk.copy_from_slice(&w.to_le_bytes()[..chunk.len()]);
                    true
                })
            })
        }
    }

    fn view(guild: Option<u64>, ids: &[u64]) -> Words {
        let mut w = Words::default();
        match guild {
            Some(g) => {
                w.0.insert(STATE + GUILD, 1);
                w.0.insert(STATE + GUILD + 8, g);
            }
            None => {
                w.0.insert(STATE + GUILD, 0);
            }
        }
        w.0.insert(STATE + TYPERS, ids.len() as u64);
        w.0.insert(
            STATE + TYPERS + 8,
            if ids.is_empty() { 8 } else { LIST as u64 },
        );
        w.0.insert(STATE + TYPERS + 16, ids.len() as u64);
        for (i, id) in ids.iter().enumerate() {
            w.0.insert(LIST + i * TYPER_SIZE + TYPER_USER, *id);
        }
        w
    }

    #[test]
    fn the_typers_are_read_from_the_view() {
        assert_eq!(
            typers(&view(Some(G), &[ANN, BOB]), STATE),
            Some((Some(G), vec![ANN, BOB]))
        );
        assert_eq!(typers(&view(None, &[ANN]), STATE), Some((None, vec![ANN])));
        assert_eq!(typers(&view(Some(G), &[]), STATE), Some((Some(G), vec![])));
    }

    #[test]
    fn words_that_are_not_the_layout_are_refused() {
        let mut bad_tag = view(Some(G), &[ANN]);
        bad_tag.0.insert(STATE + GUILD, 7);
        assert_eq!(typers(&bad_tag, STATE), None);
        let mut long = view(Some(G), &[ANN]);
        long.0.insert(STATE + TYPERS + 16, 2);
        assert_eq!(typers(&long, STATE), None, "length over capacity");
        let mut small = view(Some(G), &[ANN]);
        small.0.insert(LIST + TYPER_USER, 42);
        assert_eq!(typers(&small, STATE), None, "not a user id");
        assert_eq!(typers(&Words::default(), STATE), None);
    }

    fn person(name: &str, color: Option<u32>) -> Part {
        Part::Person {
            name: name.into(),
            color,
            avatar: Some("https://cdn.discordapp.com/embed/avatars/1.png".into()),
        }
    }

    fn texts(calls: &[stand_in::Call]) -> Vec<String> {
        calls
            .iter()
            .filter_map(|c| match c {
                stand_in::Call::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn run(
        words: Words,
        line: fn(Option<u64>, &[u64]) -> Option<Vec<Part>>,
    ) -> ([u64; 4], Vec<stand_in::Call>) {
        const ORIGINAL: [u64; 4] = [0x11, 0x22, 0x33, 0];
        let mut out = ORIGINAL;
        let at = (&raw mut out) as usize;
        let mut words = words;
        for (i, w) in out.into_iter().enumerate() {
            words.0.insert(at + i * 8, w);
        }
        stand_in::take();
        // SAFETY: the stand-in builders over buffers of this test.
        let hook = unsafe { TypingHook::new(words, stand_in::BUILDERS, false, line) };
        hook.after(&RenderCall {
            view: View::Typing,
            out: at,
            state: STATE,
            window: 0,
            cx: 0,
        });
        (out, stand_in::take())
    }

    fn two(guild: Option<u64>, ids: &[u64]) -> Option<Vec<Part>> {
        (guild == Some(G) && ids == [ANN, BOB]).then(|| {
            vec![
                person("Annie", Some(0xFF0000)),
                Part::Text(" and ".into()),
                person("Bob", None),
                Part::Text(" are typing…".into()),
            ]
        })
    }

    #[test]
    fn the_clients_line_is_replaced_with_the_plugins() {
        let (out, calls) = run(view(Some(G), &[ANN, BOB]), two);
        assert_ne!(out, [0x11, 0x22, 0x33, 0], "the line was composed");
        assert_eq!(texts(&calls), ["Annie", " and ", "Bob", " are typing…"]);
    }

    #[test]
    fn no_line_from_the_plugin_leaves_the_client_alone() {
        let (out, calls) = run(view(Some(G), &[ANN]), two);
        assert_eq!(out, [0x11, 0x22, 0x33, 0]);
        assert!(calls.is_empty());
    }

    #[test]
    fn avatars_are_drawn_only_with_the_image_functions() {
        let parts = [person("Annie", None)];
        let with = row(&parts, true);
        let without = row(&parts, false);
        assert_eq!(without.texts(), ["Annie"]);
        assert_eq!(with.texts(), [" ", "Annie"]);
    }

    #[test]
    fn the_tracker_keeps_the_channel_drawn_last() {
        let mut w = view(Some(G), &[]);
        w.0.insert(STATE + CHANNEL, 1_324_239_354_708_754_475);
        assert_eq!(channel_of(&w, STATE), Some(1_324_239_354_708_754_475));
        ChannelTracker(w).before(&RenderCall {
            view: View::Typing,
            out: 0,
            state: STATE,
            window: 0,
            cx: 0,
        });
        assert_eq!(shown_channel(), Some(1_324_239_354_708_754_475));
        assert_eq!(channel_of(&Words::default(), STATE), None);
        let mut hooks = ViewHooks::new();
        track(&mut hooks, Words::default());
        assert_eq!(hooks.views(), [View::Typing]);
    }

    #[test]
    fn it_registers_on_the_typing_indicator_only() {
        let mut hooks = ViewHooks::new();
        // SAFETY: stand-in builders, nothing runs the hook.
        unsafe { add(&mut hooks, Words::default(), stand_in::BUILDERS, false, two) };
        assert_eq!(hooks.views(), [View::Typing]);
    }
}
