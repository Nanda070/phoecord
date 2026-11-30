//! The live theme palette on the running Phoenix (task 2.3.1): [`write_theme`] chases
//! `App::global::<ManaTheme>()`'s return value (found by [`crate::locators::theme::find`]) to the
//! live palette and writes a loaded [`Theme`]'s colours into it by token name
//! ([`crate::theme::tokens`]).
//!
//! `phoecord-recon` ("ManaTheme's colour fields found", 2026-11-27) read the return value `P` as:
//!
//! ```text
//! tag   = *(u64*)(P + 0x10)
//! inner = *(u64*)(P + 0x18)
//! palette = tag == 0 ? inner
//!         : tag == 2 ? inner + 0x10   // an ArcInner<…>: strong, weak, then the data
//!         :            inner + 0x40   // tag 1
//! colour(token) = *(u32*)(palette + 4 * token_index)
//! ```
//!
//! checked against two independent read sites that agree on all three tags. The palette is
//! `u32 colours[749]`, `0xRRGGBBAA` packed per colour ([`super::super::theme::Hsla::to_packed_rgba`]
//! builds that value from a loaded theme's `Hsla`).
//!
//! **Not run on Phoenix (2.5.1).** The recon notes flag two things a live run has to confirm
//! before this writes anything for real: which tag is live at rest (1 and 2 are two ways the same
//! palette is held — this code handles both, but only a live dump says which is normal), and that
//! writing through the global's own copy (not a copy mid-animation in the `0x8bb8730` queue) is
//! actually safe. [`palette_address`] and [`write_theme`] are read/write-through-an-abstraction
//! and covered by tests on plain buffers; nothing here has run against the real client yet.

use crate::hooks::abi::Memory;
use crate::theme::{Theme, tokens};
use std::fmt;

/// Offset of the tag/discriminant inside the value `App::global::<ManaTheme>()` returns.
pub const TAG_OFFSET: usize = 0x10;
/// Offset of the inner pointer, next to the tag.
pub const INNER_OFFSET: usize = 0x18;

/// [`Memory`] plus the one write primitive this hook needs; nothing else in the loader writes
/// client memory from a plain offset today, so this stays local rather than growing `abi::Memory`
/// for every future writer.
pub trait MemoryWrite: Memory {
    /// Writes `value` at `addr`; `false` when the write was refused (e.g. the page is not
    /// writable, or the address is outside the image).
    fn write_u32(&self, addr: usize, value: u32) -> bool;
}

/// Why the palette could not be reached or written.
#[derive(Debug, PartialEq, Eq)]
pub enum ThemeHookError {
    /// A read at this address was refused.
    Unreadable(usize),
    /// The tag was neither 0, 1 nor 2 — the recon notes' three known shapes.
    UnknownTag(usize),
}

impl fmt::Display for ThemeHookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ThemeHookError::Unreadable(addr) => write!(f, "cannot read the palette at {addr:#x}"),
            ThemeHookError::UnknownTag(tag) => {
                write!(f, "unknown ManaTheme tag {tag} (expected 0, 1 or 2)")
            }
        }
    }
}

impl std::error::Error for ThemeHookError {}

/// The palette's offset from `inner`, for a given tag; the three shapes the recon notes confirm.
fn palette_offset_for_tag(tag: usize) -> Result<usize, ThemeHookError> {
    match tag {
        0 => Ok(0),
        2 => Ok(0x10),
        1 => Ok(0x40),
        other => Err(ThemeHookError::UnknownTag(other)),
    }
}

/// Chases `App::global::<ManaTheme>()`'s return value `global_ptr` to the live palette's address
/// (the first of its 749 `u32` colours).
pub fn palette_address(mem: &impl Memory, global_ptr: usize) -> Result<usize, ThemeHookError> {
    let tag = mem
        .word(global_ptr + TAG_OFFSET)
        .ok_or(ThemeHookError::Unreadable(global_ptr + TAG_OFFSET))?;
    let inner = mem
        .word(global_ptr + INNER_OFFSET)
        .ok_or(ThemeHookError::Unreadable(global_ptr + INNER_OFFSET))?;
    Ok(inner + palette_offset_for_tag(tag)?)
}

/// Writes every colour `theme` sets that matches a real Phoenix token ([`tokens::token_index`]);
/// a theme field with no matching token is skipped, not an error (most themes will set only a
/// few of the 749). Returns how many colours were actually written.
pub fn write_theme(
    mem: &impl MemoryWrite,
    global_ptr: usize,
    theme: &Theme,
) -> Result<usize, ThemeHookError> {
    let palette = palette_address(mem, global_ptr)?;
    let mut written = 0;
    for (name, color) in &theme.colors {
        if let Some(index) = tokens::token_index(name) {
            let addr = palette + 4 * index;
            if mem.write_u32(addr, color.to_packed_rgba()) {
                written += 1;
            }
        }
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use std::cell::RefCell;

    /// A plain byte buffer standing in for the client's memory, like [`crate::hooks::abi`]'s own
    /// tests do — every test here runs on every OS, no real pointer involved.
    struct FakeMemory(RefCell<Vec<u8>>);

    impl FakeMemory {
        fn new(len: usize) -> FakeMemory {
            FakeMemory(RefCell::new(vec![0u8; len]))
        }

        fn put_word(&self, addr: usize, value: u64) {
            self.0.borrow_mut()[addr..addr + 8].copy_from_slice(&value.to_le_bytes());
        }

        fn get_u32(&self, addr: usize) -> u32 {
            u32::from_le_bytes(self.0.borrow()[addr..addr + 4].try_into().unwrap())
        }
    }

    impl Memory for FakeMemory {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let buf_ref = self.0.borrow();
            match buf_ref.get(addr..addr + buf.len()) {
                Some(slice) => {
                    buf.copy_from_slice(slice);
                    true
                }
                None => false,
            }
        }
    }

    impl MemoryWrite for FakeMemory {
        fn write_u32(&self, addr: usize, value: u32) -> bool {
            let mut buf = self.0.borrow_mut();
            match buf.get_mut(addr..addr + 4) {
                Some(slice) => {
                    slice.copy_from_slice(&value.to_le_bytes());
                    true
                }
                None => false,
            }
        }
    }

    /// Lays out `global_ptr -> (tag, inner)` and `inner + offset(tag) ->` a palette-sized region
    /// of zeroed `u32`s, big enough for every real token index.
    fn memory_with_tag(tag: u64) -> (FakeMemory, usize, usize) {
        let global_ptr = 0x100;
        let inner = 0x1000;
        let palette_region = inner + 0x100; // room for every tag's own offset before this
        let total = palette_region + tokens::TOKEN_COUNT * 4 + 0x100;
        let mem = FakeMemory::new(total);
        mem.put_word(global_ptr + TAG_OFFSET, tag);
        mem.put_word(global_ptr + INNER_OFFSET, inner as u64);
        (mem, global_ptr, inner)
    }

    #[test]
    fn palette_address_follows_all_three_known_tags() {
        for (tag, expected_extra_offset) in [(0u64, 0usize), (2, 0x10), (1, 0x40)] {
            let (mem, global_ptr, inner) = memory_with_tag(tag);
            let addr = palette_address(&mem, global_ptr).unwrap();
            assert_eq!(addr, inner + expected_extra_offset, "tag {tag}");
        }
    }

    #[test]
    fn an_unknown_tag_is_reported_not_guessed() {
        let (mem, global_ptr, _inner) = memory_with_tag(3);
        assert_eq!(
            palette_address(&mem, global_ptr),
            Err(ThemeHookError::UnknownTag(3))
        );
    }

    #[test]
    fn an_unreadable_global_pointer_is_reported() {
        let mem = FakeMemory::new(0x10); // too small to hold the tag/inner words
        assert!(matches!(
            palette_address(&mem, 0x100),
            Err(ThemeHookError::Unreadable(_))
        ));
    }

    #[test]
    fn write_theme_writes_only_the_tokens_the_theme_sets_and_skips_unknown_ones() {
        let (mem, global_ptr, inner) = memory_with_tag(0);
        let (theme, problems) = Theme::from_toml(
            r##"
            [colors]
            "background-brand" = "#ff0000ff"
            "text-link" = "#00a8fcff"
            "not-a-real-phoenix-token" = "#123456ff"
            "##,
            "t",
        )
        .unwrap();
        assert!(problems.is_empty());
        let written = write_theme(&mem, global_ptr, &theme).unwrap();
        assert_eq!(written, 2, "the one unknown token is skipped, not an error");

        let brand_index = tokens::token_index("background-brand").unwrap();
        let link_index = tokens::token_index("text-link").unwrap();
        assert_eq!(mem.get_u32(inner + 4 * brand_index), 0xff0000ff);
        assert_eq!(mem.get_u32(inner + 4 * link_index), 0x00a8fcff);
    }

    #[test]
    fn write_theme_through_tag_2_writes_the_arc_inner_data_offset() {
        let (mem, global_ptr, inner) = memory_with_tag(2);
        let (theme, _) = Theme::from_toml(
            r##"[colors]
white = "#ffffffff""##,
            "t",
        )
        .unwrap();
        let written = write_theme(&mem, global_ptr, &theme).unwrap();
        assert_eq!(written, 1);
        let white_index = tokens::token_index("white").unwrap();
        assert_eq!(mem.get_u32(inner + 0x10 + 4 * white_index), 0xffffffff);
    }

    #[test]
    fn an_empty_theme_writes_nothing_and_is_not_an_error() {
        let (mem, global_ptr, _inner) = memory_with_tag(0);
        let theme = Theme::default();
        assert_eq!(write_theme(&mem, global_ptr, &theme), Ok(0));
    }
}
