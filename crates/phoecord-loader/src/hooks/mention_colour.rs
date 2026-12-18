//! RoleColorEverywhere's `chatMentions` (task P.102): a user's @mention in a message is drawn in
//! the mentioned member's role colour, as Vencord's `chatMentions` setting does.
//!
//! Read on Stable 2.0.101652 (phoecord-recon `re-p102-mention-colour-2026-12-18.md`, static; the
//! hooks install there, the colour on screen is not checked yet). The client already draws a *role* mention in the role's colour,
//! from two fields of the styled run's 0x60-byte style: `u32` at `+0x28` (the mention variant: `0`
//! a colour without a gradient, `2` a plain mention) and the colour `u32` at `+0x3c`. A user
//! mention is pushed with variant `2`, so the run push detour ([`super::mention_avatars`], the one
//! detour of that function, shared with MentionAvatars) hands the original a copy of the style
//! with the variant `0` and the colour. The client then adapts the colour to the theme, tints the
//! pill and follows its own role colour setting.
//!
//! The colour is the names model's role colour of the member on the walk's server (the
//! gateway's data, as the other role-colour surfaces use). The server is the walk's resolver's:
//! the walk's first argument points to `{data, vtable}`, and the data holds a `u32` 1 and the
//! server id at `+8` when there is a server. A second detour on the walk remembers that argument
//! for the length of the call. The client's own colour method (vtable slot `+0x58`) is not
//! called: calling it from the detour crashed Stable 2.0.101989 live. Windows only: the layouts
//! were read on Windows.
//!
//! Left alone: a user without a coloured role, a DM, `@role`, `@everyone`, channel mentions (their
//! run's style is not variant `2` or their link is not a user's), the composer and reply previews
//! (they do not go through this walk), `chatMentions` off.

use std::cell::Cell;

/// The style's bytes.
pub const STYLE: usize = 0x60;
/// Where the style keeps the mention variant (`u32`) and the colour (`u32`).
pub const VARIANT_AT: usize = 0x28;
pub const COLOUR_AT: usize = 0x3c;
/// A plain mention, and a mention with a colour and no gradient.
pub const PLAIN: u32 = 2;
pub const COLOURED: u32 = 0;

/// A buffer with the alignment the client's styles have.
#[repr(C, align(16))]
pub struct StyleBuf(pub [u8; STYLE]);

/// A copy of `style` drawn in `rgb` (`0xRRGGBB`), when it is a plain mention's: the variant becomes
/// "coloured" and the colour is written. `None` for any other style or a colour of 0 (the client
/// reads 0 as "none").
pub fn recoloured(style: &[u8; STYLE], rgb: u32) -> Option<StyleBuf> {
    let word =
        |at: usize| u32::from_le_bytes([style[at], style[at + 1], style[at + 2], style[at + 3]]);
    if word(VARIANT_AT) != PLAIN || rgb & 0x00ff_ffff == 0 {
        return None;
    }
    let mut copy = StyleBuf(*style);
    copy.0[VARIANT_AT..VARIANT_AT + 4].copy_from_slice(&COLOURED.to_le_bytes());
    copy.0[COLOUR_AT..COLOUR_AT + 4].copy_from_slice(&(rgb & 0x00ff_ffff).to_le_bytes());
    Some(copy)
}

thread_local! {
    /// The resolver argument of the markup walk running on this thread (0: none).
    static CTX: Cell<usize> = const { Cell::new(0) };
}

/// The builds the walk's resolver argument and the style were read on (2.0.101989: only the
/// walk's data and the run push are used there, to be checked live).
pub const READ_ON: [&str; 2] = ["2.0.101652", "2.0.101989"];

/// Holds `ctx` as this thread's walk argument; the previous one comes back on drop (the walk
/// recurses, and unwinds are possible).
pub struct Walking(usize);

impl Walking {
    pub fn enter(ctx: usize) -> Walking {
        Walking(CTX.replace(ctx))
    }
}

impl Drop for Walking {
    fn drop(&mut self) {
        CTX.set(self.0);
    }
}

/// The walk argument of this thread's running walk, 0 outside one.
pub fn current() -> usize {
    CTX.get()
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use imp::{WalkFn, guild, set_walk, walk_detour};

#[cfg(all(windows, target_arch = "x86_64"))]
mod imp {
    use super::{Walking, current};
    use crate::hooks::ProcessMemory;
    use crate::hooks::abi::Memory;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// `walk(ctx, nodes, count, style, builder, flag, ..)`: twelve words are passed on (four in
    /// registers, the rest from the stack), as the member list header detour does, so that no
    /// stack argument the walk reads is lost; the extra words are the caller's own frame.
    pub type WalkFn = unsafe extern "C-unwind" fn(
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
    ) -> usize;

    static WALK: AtomicUsize = AtomicUsize::new(0);

    /// Stores the walk's trampoline; call right after adding the walk's detour.
    pub fn set_walk(original: usize) {
        WALK.store(original, Ordering::Release);
    }

    /// The detour of the markup walk: remembers its resolver for the length of the call.
    ///
    /// # Safety
    /// Only as the detour of the walk, with [`set_walk`] holding its trampoline: the arguments
    /// are the client's own and go to the original unchanged.
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C-unwind" fn walk_detour(
        ctx: usize,
        nodes: usize,
        count: usize,
        style: usize,
        builder: usize,
        flag: usize,
        a7: usize,
        a8: usize,
        a9: usize,
        a10: usize,
        a11: usize,
        a12: usize,
    ) -> usize {
        let _walking = Walking::enter(ctx);
        // SAFETY: the trampoline of the walk, stored before the detour was enabled, with the
        // client's own arguments.
        unsafe {
            let original: WalkFn = std::mem::transmute(WALK.load(Ordering::Acquire));
            original(
                ctx, nodes, count, style, builder, flag, a7, a8, a9, a10, a11, a12,
            )
        }
    }

    /// The server of the walk now running on this thread: the resolver's data holds a `u32` 1
    /// when there is a server and its id at `+8`. `None` outside a walk or in a DM.
    pub fn guild() -> Option<u64> {
        let ctx = current();
        if ctx == 0 {
            return None;
        }
        let data = ProcessMemory.word(ctx)?;
        if data == 0 || ProcessMemory.word(data)? as u32 != 1 {
            return None;
        }
        Some(ProcessMemory.word(data + 8)? as u64).filter(|&g| g != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain() -> [u8; STYLE] {
        let mut s = [0xabu8; STYLE];
        s[VARIANT_AT..VARIANT_AT + 4].copy_from_slice(&PLAIN.to_le_bytes());
        s
    }

    #[test]
    fn a_plain_mention_takes_the_colour() {
        let style = plain();
        let out = recoloured(&style, 0x12_34_56).unwrap().0;
        assert_eq!(&out[VARIANT_AT..VARIANT_AT + 4], &0u32.to_le_bytes());
        assert_eq!(&out[COLOUR_AT..COLOUR_AT + 4], &0x123456u32.to_le_bytes());
        // Nothing else changed.
        for (i, (a, b)) in style.iter().zip(out.iter()).enumerate() {
            if !(VARIANT_AT..VARIANT_AT + 4).contains(&i)
                && !(COLOUR_AT..COLOUR_AT + 4).contains(&i)
            {
                assert_eq!(a, b, "byte {i:#x}");
            }
        }
    }

    #[test]
    fn other_styles_and_no_colour_are_left_alone() {
        let mut role = plain();
        role[VARIANT_AT] = 0;
        assert!(recoloured(&role, 0x123456).is_none());
        assert!(recoloured(&plain(), 0).is_none());
    }

    #[test]
    fn a_walk_remembers_and_restores_its_resolver() {
        assert_eq!(current(), 0);
        let outer = Walking::enter(5);
        {
            let _inner = Walking::enter(7);
            assert_eq!(current(), 7);
        }
        assert_eq!(current(), 5);
        drop(outer);
        assert_eq!(current(), 0);
    }
}
