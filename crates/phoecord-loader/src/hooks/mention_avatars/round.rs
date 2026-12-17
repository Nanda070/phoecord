//! Style the GPUI image the inline media renderer just built, not the client's emoji
//! images in general. Keep the original text, hitbox and baseline. The CDN URL and
//! the client's own image cache are unchanged.

use crate::hook::{HookError, HookSet};
use crate::hooks::ProcessMemory;
use crate::hooks::element::{PIXELS, STYLE_HEIGHT, STYLE_WIDTH, set_length};
use crate::hooks::style::{self, Edges, Style};
use phoecord_plugins::mention_avatars::{Avatars, CDN, default_url};
use std::sync::atomic::{AtomicUsize, Ordering};

// The two SharedStrings in the inline media state are followed by its side and flag.
// The renderer reads the second string by address to construct its image source.
const SOURCE: usize = 24;
const MAX_URL: usize = 144;
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static STYLE_BOX: AtomicUsize = AtomicUsize::new(0);

type Render = unsafe extern "C-unwind" fn(usize, usize, usize, usize) -> usize;

/// # Safety
/// `at` and the `Img` style box are from this image's inline media locator and its
/// style layout was checked by `Scan::element_layout`.
pub(super) unsafe fn prepare(
    set: &mut HookSet,
    at: usize,
    style_box: usize,
) -> Result<(), HookError> {
    // SAFETY: the locator matched the renderer and its argument and return layout.
    let hook = unsafe { set.add(at as *const (), render as Render as *const ()) }?;
    STYLE_BOX.store(style_box, Ordering::Release);
    ORIGINAL.store(hook.original() as usize, Ordering::Release);
    Ok(())
}

fn ours(model: &Avatars, url: &str) -> bool {
    let Some(path) = url.strip_prefix(CDN) else {
        return false;
    };
    if path.starts_with("/embed/avatars/") {
        return (0..6).any(|n| default_url(n << 22) == url);
    }
    let Some((id, _)) = path
        .strip_prefix("/avatars/")
        .and_then(|s| s.split_once('/'))
    else {
        return false;
    };
    id.parse::<u64>()
        .ok()
        .and_then(|user| model.shown_url(user))
        .as_deref()
        == Some(url)
}

fn is_mention(model: &Avatars, state: usize) -> bool {
    let mem = ProcessMemory;
    let Some(at) = state.checked_add(SOURCE) else {
        return false;
    };
    let mut url = [0; 24];
    if !mem.read(at, &mut url) {
        return false;
    }
    // SAFETY: the copied SharedString is 24 readable bytes. The URL of an Arc<str>
    // starts after its reference counts. Only read that address via ProcessMemory.
    let Some((_, ptr, len)) =
        (unsafe { crate::hooks::element_rules::path::shared_text(url.as_ptr()) })
    else {
        return false;
    };
    if !(CDN.len() + 1..=MAX_URL).contains(&len) {
        return false;
    }
    let mut buf = [0; MAX_URL];
    mem.read(ptr, &mut buf[..len])
        && std::str::from_utf8(&buf[..len]).is_ok_and(|url| ours(model, url))
}

/// Phoenix normally draws the emoji at 18px on a 16px line. Inset the picture in
/// that same square so the gap scales at other font sizes, including in replies.
fn inset(side: f32) -> Option<(f32, Edges)> {
    if !(8.0..=64.0).contains(&side) {
        return None;
    }
    let gap = side / 9.0;
    Some((
        side - gap,
        Edges {
            top: gap / 2.,
            bottom: gap / 2.,
            left: gap / 3.,
            right: 2. * gap / 3.,
        },
    ))
}

/// # Safety
/// `out` is the inline renderer's completed `AnyElement`, before layout, on the UI thread.
unsafe fn style_avatar(out: usize, slot: usize) {
    let mem = ProcessMemory;
    let Some(data) = mem.word(out + 8).filter(|&p| p >= 0x10000) else {
        return;
    };
    let Some(style) = data
        .checked_add(slot)
        .and_then(|p| mem.word(p))
        .filter(|&p| p >= 0x10000 && p % 8 == 0)
    else {
        return;
    };
    let mut bytes = [0u8; style::REFINEMENT_LEN];
    if !mem.read(style, &mut bytes) || !style::looks_like_refinement(&bytes) {
        return;
    }
    let dims = &bytes[STYLE_WIDTH..STYLE_WIDTH + 8];
    if dims[..4] != PIXELS.to_le_bytes() || dims != &bytes[STYLE_HEIGHT..STYLE_HEIGHT + 8] {
        return;
    }
    let side = f32::from_le_bytes(dims[4..].try_into().unwrap_or_default());
    let Some((diameter, margin)) = inset(side) else {
        return;
    };
    let refine = Style {
        radius: Some(diameter / 2.),
        margin: Some(margin),
        ..Style::default()
    };
    // SAFETY: the newly built Img owns the checked style box; write only unset
    // corners and margins. Replace its two equal pixel dimensions only on success.
    unsafe {
        let ptr = style as *mut u8;
        if style::write(ptr, &refine) {
            set_length(ptr, STYLE_WIDTH, PIXELS, diameter);
            set_length(ptr, STYLE_HEIGHT, PIXELS, diameter);
        }
    }
}

unsafe extern "C-unwind" fn render(out: usize, state: usize, window: usize, app: usize) -> usize {
    let mention = std::panic::catch_unwind(|| {
        super::install::model().is_some_and(|model| is_mention(model, state))
    })
    .unwrap_or(false);
    // SAFETY: `prepare` stored the trampoline before installation. Forward the original call.
    let result = unsafe {
        let original: Render = std::mem::transmute(ORIGINAL.load(Ordering::Acquire));
        original(out, state, window, app)
    };
    if mention && out == result {
        let _ = std::panic::catch_unwind(|| {
            // SAFETY: the renderer has just filled this slot with its Img element.
            unsafe { style_avatar(out, STYLE_BOX.load(Ordering::Acquire)) };
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_mentions_avatar_or_default_is_rounded() {
        let model = Avatars::default();
        model.learn(42, Some("abcdabcdabcdabcdabcdabcdabcdabcd"));
        let url = model.url(42);
        assert!(!ours(&model, &url));
        model.show(42);
        assert!(ours(&model, &url));
        assert!(ours(&model, &default_url(7)));
        assert!(!ours(&model, &format!("{CDN}/emojis/42.webp?size=32")));
        assert!(!ours(&model, &url.replace("size=32", "size=64")));
        assert!(!ours(&model, &format!("{CDN}/embed/avatars/7.png")));

        // The owned SharedString points at the two counted words, not the bytes after them.
        let mut counted = vec![0usize; 2 + url.len().div_ceil(8)];
        for (chunk, slot) in url.as_bytes().chunks(8).zip(&mut counted[2..]) {
            let mut bytes = [0; 8];
            bytes[..chunk.len()].copy_from_slice(chunk);
            *slot = usize::from_ne_bytes(bytes);
        }
        let mut state = [0, 0, 0, 0x19usize, counted.as_ptr() as usize, url.len()];
        assert!(is_mention(&model, state.as_ptr() as usize));
        state[5] = usize::MAX;
        assert!(!is_mention(&model, state.as_ptr() as usize));
    }

    #[test]
    fn an_eighteen_pixel_slot_keeps_its_advance_and_only_a_fresh_square_is_styled() {
        let (d, margin) = inset(18.).unwrap();
        assert_eq!(d, 16.);
        assert_eq!(d + margin.top + margin.bottom, 18.);
        assert_eq!(d + margin.left + margin.right, 18.);
        assert!(margin.right > margin.left);
        assert!(inset(f32::NAN).is_none());
        assert!(inset(0.).is_none());
        #[repr(align(8))]
        struct Slot([u8; style::REFINEMENT_LEN]);
        let mut slot = Slot([0; style::REFINEMENT_LEN]);
        let style = slot.0.as_mut_ptr();
        let img = [style as usize];
        let any = [1, img.as_ptr() as usize, 1, 0];
        let out = any.as_ptr() as usize;
        // SAFETY: the stand-in owns a full, aligned refinement and an image with the box at zero.
        unsafe {
            style::stand_in::unset(style);
            set_length(style, STYLE_WIDTH, PIXELS, 18.);
            set_length(style, STYLE_HEIGHT, PIXELS, 15.);
            let before = slot.0;
            style_avatar(out, 0);
            assert_eq!(slot.0, before);
            set_length(style, STYLE_HEIGHT, PIXELS, 18.);
            style_avatar(out, 0);
            let after = slot.0;
            style_avatar(out, 0);
            assert_eq!(slot.0, after, "must not inset twice");
        }
        for field in [STYLE_WIDTH, STYLE_HEIGHT] {
            assert_eq!(&slot.0[field + 4..field + 8], &16f32.to_ne_bytes());
        }
        for corner in [0x130, 0x138, 0x140, 0x148] {
            assert_eq!(&slot.0[corner + 4..corner + 8], &8f32.to_ne_bytes());
        }
    }
}
