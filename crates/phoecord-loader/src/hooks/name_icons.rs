//! The marks after a name in the member list (task 2.3.13), on the view-render wrap of 2.3.10:
//! after `MemberRowView`'s render, the icons [`crate::ui::name::style`] gives for the row's user
//! (ForceOwnerCrown's crown) are pinned over the row.
//!
//! The row gives the user ([`member_user`], `+0x80`) and its element ([`MEMBER_ELEMENT`],
//! `+0x40`), both from 2.4.9's member row, which pins PlatformIndicators' pills the same way
//! (seen live on 0.1.0.2208, `phoecord-recon` #9). It does not give the server: that is the
//! member list the client last asked for ([`Names::member_list_guild`]).
//!
//! Pinned at the row's bottom-right, clear of the pills at its top-right, so the row's layout does
//! not move. The icons are text glyphs. Not run on Phoenix (2.5.1).

use crate::found::View;
use crate::hooks::abi::Memory;
use crate::hooks::element::{Builders, Composed, Placement};
use crate::hooks::kit_draw::KitDraw;
use crate::hooks::member_row::{MEMBER_ELEMENT, member_user};
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::ui::kit::{Axis, Node, Size, Tone};
use crate::ui::name::{Icon, On, style};
use phoecord_plugins::names::{Names, Place};
use std::sync::Arc;

/// At the row's bottom-right: the pills are at its top-right.
const AT: Placement = Placement {
    top: 2.0,
    right: 8.0,
    from_bottom: true,
    from_left: false,
};

/// The icons as a row of glyphs.
pub fn icons(icons: &[Icon]) -> Node {
    let glyphs = icons
        .iter()
        .map(|i| Node::text(i.glyph(), Tone::Text, Size::Caption))
        .collect();
    Node::stack(Axis::Row, 2.0, glyphs)
}

/// The member-list surface for the name plugins.
pub struct NameIconsHook<M> {
    memory: M,
    builders: Builders,
    names: Arc<Names>,
    on: On,
}

impl<M: Memory + Send + Sync + 'static> NameIconsHook<M> {
    /// # Safety
    /// `builders` must be the client's own functions (or stand-ins with their effects), and the
    /// hook's `after` may run only right after `MemberRowView`'s render, on the thread that drew
    /// it, with the [`RenderCall`] of that render.
    pub unsafe fn new(memory: M, builders: Builders, names: Arc<Names>, on: On) -> Self {
        NameIconsHook {
            memory,
            builders,
            names,
            on,
        }
    }
}

impl<M: Memory + Send + Sync + 'static> ViewHook for NameIconsHook<M> {
    fn after(&self, call: &RenderCall) {
        let Some(user) = member_user(&self.memory, call.state) else {
            return;
        };
        let guild = self.names.member_list_guild();
        let marks = style(&self.names, self.on, Place::MemberList, guild, user).icons;
        if marks.is_empty() {
            return;
        }
        let kit = KitDraw {
            builders: &self.builders,
            // Nothing here is clickable; keep it clear of the routed ranges.
            key_base: 0,
        };
        // SAFETY: what `new` requires of the builders and of when this runs.
        let Some(pinned) = (unsafe { kit.draw(&icons(&marks)) }) else {
            return;
        };
        let children = [pinned];
        let composed = Composed {
            pinned: Some((&children, AT)),
            ..Composed::default()
        };
        let Some(out) = call
            .out
            .checked_add(crate::hooks::view_layout::current().member_element)
        else {
            return;
        };
        // SAFETY: as above. A refusal leaves the row as the client drew it.
        let _ = unsafe { self.builders.compose(&self.memory, out, &composed) };
    }
}

/// Registers the surface on [`View::MemberRow`].
///
/// # Safety
/// As [`NameIconsHook::new`].
pub unsafe fn add<M: Memory + Send + Sync + 'static>(
    hooks: &mut ViewHooks,
    memory: M,
    builders: Builders,
    names: Arc<Names>,
    on: On,
) {
    // SAFETY: forwarded from the caller's contract.
    let hook = unsafe { NameIconsHook::new(memory, builders, names, on) };
    hooks.add(View::MemberRow, hook);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element::stand_in;
    use crate::hooks::member_row::MEMBER_USER_ID;
    use phoecord_core::Val;
    use std::collections::HashMap;

    const STATE: usize = 0x4000;
    const G: u64 = 100_000_000_000_000_001;
    const OWNER: u64 = 1_315_719_335_662_190_733;
    const OTHER: u64 = 1_315_719_335_662_190_734;
    const ORIGINAL: [u64; 4] = [0x11, 0x22, 0x33, 0];
    const WORDS: usize = MEMBER_ELEMENT / 8;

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

    fn names(list: bool) -> Arc<Names> {
        let names = Names::default();
        let json = format!(r#"{{"id":"{G}","owner_id":"{OWNER}","roles":[]}}"#);
        names.observe(
            "GUILD_CREATE",
            &Val::from_json(serde_json::from_str(&json).unwrap()),
        );
        if list {
            let json = format!(r#"{{"op":14,"d":{{"guild_id":"{G}"}}}}"#);
            names.observe_send(14, &Val::from_json(serde_json::from_str(&json).unwrap()));
        }
        Arc::new(names)
    }

    const CROWN: On = On {
        show_me_your_name: false,
        force_owner_crown: true,
    };

    fn run(names: Arc<Names>, on: On, user: u64) -> ([u64; 4], Vec<String>) {
        let mut out = [0u64; WORDS + 4];
        out[WORDS..].copy_from_slice(&ORIGINAL);
        let at = (&raw mut out) as usize;
        let mut words = Words::default();
        words.0.insert(STATE + MEMBER_USER_ID, user);
        for (i, w) in out.into_iter().enumerate() {
            words.0.insert(at + i * 8, w);
        }
        stand_in::take();
        // SAFETY: the stand-in builders over buffers of this test.
        let hook = unsafe { NameIconsHook::new(words, stand_in::BUILDERS, names, on) };
        hook.after(&RenderCall {
            view: View::MemberRow,
            out: at,
            state: STATE,
            window: 0,
            cx: 0,
        });
        assert_eq!(
            out[..WORDS],
            [0u64; WORDS],
            "the words before the element stay"
        );
        let glyphs = stand_in::take()
            .into_iter()
            .filter_map(|c| match c {
                stand_in::Call::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        (out[WORDS..].try_into().unwrap(), glyphs)
    }

    #[test]
    fn it_registers_on_the_member_row_only() {
        let mut hooks = ViewHooks::new();
        // SAFETY: stand-in builders, nothing runs the hook.
        unsafe {
            add(
                &mut hooks,
                Words::default(),
                stand_in::BUILDERS,
                names(true),
                CROWN,
            )
        };
        assert_eq!(hooks.views(), [View::MemberRow]);
    }

    #[test]
    fn the_owner_of_the_listed_server_gets_the_crown() {
        let (out, glyphs) = run(names(true), CROWN, OWNER);
        assert_ne!(out, ORIGINAL, "the row was composed");
        assert_eq!(glyphs, ["👑"]);
    }

    #[test]
    fn others_an_unknown_list_and_the_plugin_off_leave_the_row() {
        for (names, on, user) in [
            (names(true), CROWN, OTHER),
            (names(false), CROWN, OWNER),
            (names(true), On::default(), OWNER),
        ] {
            let (out, glyphs) = run(names, on, user);
            assert_eq!(out, ORIGINAL);
            assert!(glyphs.is_empty());
        }
    }
}
