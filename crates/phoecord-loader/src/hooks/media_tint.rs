//! MessageLogger's red over a deleted message's media (Vencord parity, asked for by Luna): the
//! pictures, GIFs, video posters, stickers and emoji a deleted message draws with the client's
//! image element get a translucent red layer over them, in both `deleteStyle`s, as its text is red
//! (or its row washed red). Vencord greys them (`filter: grayscale(1)`); PhoeCord has no filter on
//! a picture, so the owner chose a red layer, as over the row.
//!
//! Which elements are pictures is read from the client's own code, not guessed:
//! `into_any_element` of its image element (`element_image_into_any`, [`super::image`]) copies the
//! element into a `Drawable` on its stack ([`decode_copy`]: where the element's
//! `StyleRefinement` sits in that `Drawable`) and hands it to the function that moves it into the
//! frame's arena, which writes the `Drawable`'s vtable into the `AnyElement` ([`decode_vtable`]).
//! An element of the body (or of the row) whose vtable is that one is a picture ([`find`]).
//!
//! A picture found is wrapped where it is ([`tint`]): its slot (one its parent owns) gets a `div`
//! as big as the picture (its width and height copied from the picture's own style, which is
//! read through the guarded reader and must read as a `StyleRefinement`) holding the picture and,
//! after it, an absolutely placed `div` at every edge with the red as its background
//! ([`layer_style`]), so it is painted over the picture. The layer has no handler, so GPUI gives
//! it no hitbox: a click still opens the picture. A picture placed absolutely, or sized in a way
//! the wrapper cannot copy (a part of its parent other than all of it), is left as drawn.
//!
//! Static only (Stable 2.0.101321, 2026-12-14): whether the message's media are in the body's
//! element when its closure returns, or drawn later, is for the live look; the first tint and
//! the first body with no picture found are logged once each.

use super::abi::Memory;
use super::element::{
    ANY_ELEMENT_WORDS, Block, Builders, Child, ElementError, PIXELS, RELATIVE, STYLE_HEIGHT,
    STYLE_WIDTH,
};
use super::header_name::{self, Image};
use super::style::{self, Hsla, Length, Style};
use std::collections::HashSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// Vencord's red, `#F23F43`.
pub const RED: u32 = phoecord_plugins::message_logger::RED & 0x00FF_FFFF;
/// How much of the red is over the media: enough to read as deleted, the picture still seen.
pub const ALPHA: f32 = 0.3;
/// The corners of Discord's media, in pixels.
pub const CORNERS: f32 = 8.0;

/// `None` in an `Option<Length>` of a `StyleRefinement`, and `Some(Auto)`.
const NO_LENGTH: u32 = 0xffff_fffe;
const AUTO: u32 = u32::MAX;
/// The position byte of a `StyleRefinement`, and its value for `absolute`.
const POSITION: usize = 0x275;
const ABSOLUTE: u8 = 1;
/// The most pictures wrapped in one message.
pub const MOST: usize = 64;

/// The client's image element on this build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    /// The vtable of its `Drawable`, which the element's `AnyElement` carries.
    pub vtable: usize,
    /// Where the element's `StyleRefinement` is in the `Drawable` (the element's data).
    pub style_at: usize,
}

/// From the first bytes of the image element's `into_any_element` at `ip`: the element copied
/// (`lea rcx, [rsp + a]; mov r8d, 0x320; call memcpy`) into a `Drawable` that is then handed on
/// (`lea rdx, [rsp + b]; mov rcx, ..; call move`). The element's offset in the `Drawable`
/// (`a - b`) and the address of the function it is handed to.
pub fn decode_copy(code: &[u8], ip: usize) -> Option<(usize, usize)> {
    let copy = (0..code.len().saturating_sub(11)).find(|&i| {
        code[i..i + 4] == [0x48, 0x8D, 0x4C, 0x24]
            && code[i + 5..i + 11] == [0x41, 0xB8, 0x20, 0x03, 0x00, 0x00]
    })?;
    let a = usize::from(code[copy + 4]);
    let hand = (copy + 11..code.len().saturating_sub(13)).find(|&i| {
        code[i..i + 4] == [0x48, 0x8D, 0x54, 0x24] && code[i + 5] == 0x48 && code[i + 8] == 0xE8
    })?;
    let b = usize::from(code[hand + 4]);
    let rel = i32::from_le_bytes(code.get(hand + 9..hand + 13)?.try_into().ok()?);
    let callee = (ip + hand + 13).checked_add_signed(rel as isize)?;
    Some((a.checked_sub(b)?, callee))
}

/// From the first bytes of the function at `ip` that moves the `Drawable` into the arena: the
/// vtable it writes as the `AnyElement`'s third word (`lea rax, [rip + vt]; mov [reg + 0x10],
/// rax`), when it writes exactly one.
pub fn decode_vtable(code: &[u8], ip: usize) -> Option<usize> {
    let mut found = None;
    for i in 0..code.len().saturating_sub(11) {
        if code[i..i + 3] == [0x48, 0x8D, 0x05]
            && code[i + 7..i + 9] == [0x48, 0x89]
            && matches!(code[i + 9], 0x40..=0x43 | 0x46 | 0x47)
            && code[i + 10] == 0x10
        {
            let rel = i32::from_le_bytes(code[i + 3..i + 7].try_into().ok()?);
            let vtable = (ip + i + 7).checked_add_signed(rel as isize)?;
            if found.replace(vtable).is_some() {
                return None;
            }
        }
    }
    found
}

/// The image element's [`Shape`], read from `into_any` (the image element's
/// `into_any_element`) in this process; `None` when the code is not of the shape above or the
/// vtable does not look like one of an element big enough to hold the style.
pub fn shape(mem: &dyn Memory, image: Image, into_any: usize) -> Option<Shape> {
    let mut code = [0u8; 0xA0];
    if !mem.read(into_any, &mut code) {
        return None;
    }
    let (style_at, callee) = decode_copy(&code, into_any)?;
    let mut code = vec![0u8; 0x200];
    if !mem.read(callee, &mut code) {
        return None;
    }
    let vtable = decode_vtable(&code, callee)?;
    if vtable < image.base || vtable - image.base >= image.len {
        return None;
    }
    let size = mem.word(vtable.checked_add(8)?)?;
    let align = mem.word(vtable.checked_add(16)?)?;
    (size >= style_at + style::REFINEMENT_LEN && size <= 0x4000 && align == 8)
        .then_some(Shape { vtable, style_at })
}

/// The layer over a picture: at every edge of its wrapper, the red as its background, rounded as
/// the media are.
pub fn layer_style() -> Style {
    Style {
        inset: Some([Some(0.0); 4]),
        background: Some(Hsla::rgb(RED, ALPHA)),
        radius: Some(CORNERS),
        ..Style::default()
    }
}

/// One `Option<Length>` of a picture's style as the wrapper takes it: `Ok(None)` unset,
/// `Err(())` one the wrapper cannot copy (a part of the parent other than all of it, a value that
/// is no length).
fn length(tag: u32, value: f32) -> Result<Option<Length>, ()> {
    match tag {
        NO_LENGTH => Ok(None),
        AUTO => Ok(Some(Length::Auto)),
        PIXELS if value.is_finite() && value >= 0.0 => Ok(Some(Length::Px(value))),
        RELATIVE if value == 1.0 => Ok(Some(Length::Fraction(1.0))),
        _ => Err(()),
    }
}

/// The wrapper's style for a picture whose style is `bytes`, or `None` when it is left alone.
pub fn wrapper_style(bytes: &[u8]) -> Option<Style> {
    if !style::looks_like_refinement(bytes) || *bytes.get(POSITION)? == ABSOLUTE {
        return None;
    }
    let read = |at: usize| -> Option<(u32, f32)> {
        let tag = u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?);
        let value = f32::from_le_bytes(bytes.get(at + 4..at + 8)?.try_into().ok()?);
        Some((tag, value))
    };
    let (wt, wv) = read(STYLE_WIDTH)?;
    let (ht, hv) = read(STYLE_HEIGHT)?;
    let width = length(wt, wv).ok()?;
    let height = length(ht, hv).ok()?;
    let fixed = matches!(width, Some(Length::Px(_))) || matches!(height, Some(Length::Px(_)));
    Some(Style {
        width,
        height,
        // A picture of a fixed size keeps it in a row that is short of room.
        shrink: fixed.then_some(0.0),
        ..Style::default()
    })
}

/// A picture found: its slot and the wrapper it gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Media {
    pub slot: usize,
    pub words: [usize; ANY_ELEMENT_WORDS],
    pub wrapper: Style,
}

/// The pictures in the element at `out`: elements whose vtable is the image element's, each in a
/// slot its parent owns, reached from `out` through such slots only. The second number is the
/// pictures left alone (their style unreadable, not shaped as one, or not copyable).
pub fn find(mem: &dyn Memory, image: Image, out: usize, shape: Shape) -> (Vec<Media>, usize) {
    let mut found = Vec::new();
    let mut skipped = 0;
    let Some(root) = header_name::element_at(mem, image, out) else {
        return (found, skipped);
    };
    let mut seen = HashSet::new();
    let mut stack = vec![(root, out, 0usize)];
    while let Some((node, slot, depth)) = stack.pop() {
        if seen.len() >= header_name::MAX_NODES
            || depth > header_name::MAX_DEPTH
            || !seen.insert(node.data)
        {
            continue;
        }
        if node.vtable == shape.vtable {
            // A picture holds no element of its own to look into.
            if depth == 0 || found.len() >= MOST {
                continue;
            }
            let mut bytes = vec![0u8; style::REFINEMENT_LEN];
            let wrapper = node
                .data
                .checked_add(shape.style_at)
                .filter(|&at| mem.read(at, &mut bytes))
                .and_then(|_| wrapper_style(&bytes));
            let mut words = [0usize; ANY_ELEMENT_WORDS];
            let read = words
                .iter_mut()
                .enumerate()
                .all(|(i, w)| mem.word(slot + 8 * i).map(|v| *w = v).is_some());
            match wrapper {
                Some(wrapper) if read => found.push(Media {
                    slot,
                    words,
                    wrapper,
                }),
                _ => skipped += 1,
            }
            continue;
        }
        let mut buf = vec![0u8; node.size.min(header_name::SCAN)];
        if !mem.read(node.data, &mut buf) {
            continue;
        }
        for (child_slot, child, owned, _) in header_name::children(mem, image, node, &buf)
            .into_iter()
            .rev()
        {
            if owned {
                stack.push((child, child_slot, depth + 1));
            }
        }
    }
    (found, skipped)
}

/// Wraps each of `media` in a `div` with the red layer over it. The number wrapped; `Ok(0)`
/// without the style functions (nothing is touched then).
///
/// # Safety
/// The builders are the client's own, the call is made on its UI thread during the draw that
/// made the element `media` were found in, just now, and nothing else has moved them since.
pub unsafe fn tint(
    builders: &Builders,
    mem: &dyn Memory,
    media: &[Media],
) -> Result<usize, ElementError> {
    if builders.styling.is_none() || !builders.layout {
        return Ok(0);
    }
    let mut done = 0;
    for m in media {
        // The slot still holds the picture as found.
        let still = (0..ANY_ELEMENT_WORDS).all(|i| mem.word(m.slot + 8 * i) == Some(m.words[i]));
        if !still || m.words[0] == 0 || m.words[3] != 0 {
            continue;
        }
        let layer = Block {
            style: layer_style(),
            ..Block::default()
        };
        // SAFETY: the caller's contract.
        let layer = unsafe { builders.block(&layer)? };
        if !layer.styled {
            continue;
        }
        let children = [Child::Ready(m.words), layer.element];
        let wrapper = Block {
            style: m.wrapper,
            children: &children,
            ..Block::default()
        };
        // SAFETY: the caller's contract; the picture is moved into the wrapper once, and the
        // layer drawn for it is used once.
        let built = unsafe { builders.block(&wrapper)? };
        let Child::Ready(words) = built.element else {
            return Err(ElementError::NotAnElement);
        };
        // SAFETY: the slot held the picture's `AnyElement` (checked above), in an element the
        // client made in this draw and owns; the picture now lives in the wrapper, so it is
        // written over without being dropped.
        unsafe { (m.slot as *mut [usize; ANY_ELEMENT_WORDS]).write(words) };
        done += 1;
    }
    Ok(done)
}

static SHAPE: OnceLock<Option<Shape>> = OnceLock::new();
static SAID_SHAPE: AtomicBool = AtomicBool::new(false);
static SAID_TINTED: AtomicBool = AtomicBool::new(false);
static SAID_NONE: AtomicBool = AtomicBool::new(false);
static SAID_SKIPPED: AtomicBool = AtomicBool::new(false);
static SAID_FAILED: AtomicBool = AtomicBool::new(false);

fn once(flag: &AtomicBool) -> bool {
    !flag.swap(true, Ordering::Relaxed)
}

/// Puts the red over the pictures in the element at `out` (`place` names it in the log), once
/// the image element's [`Shape`] is read from `builders`' image functions (once per process).
/// The number of pictures put under the red.
///
/// # Safety
/// As [`tint`]: `out` holds the element the client has just made on this thread, in this draw.
pub unsafe fn tint_in(
    builders: &Builders,
    mem: &dyn Memory,
    image: Image,
    out: usize,
    place: &str,
    log: &dyn Fn(&str),
) -> usize {
    let shape = *SHAPE.get_or_init(|| {
        let into_any = builders.images.map(|images| images.into_any as usize)?;
        shape(mem, image, into_any)
    });
    let Some(shape) = shape else {
        if once(&SAID_SHAPE) {
            log(
                "message logger: media: the client's image element was not read on this build; a deleted message's media keep their look",
            );
        }
        return 0;
    };
    let (media, skipped) = find(mem, image, out, shape);
    if skipped > 0 && once(&SAID_SKIPPED) {
        log(&format!(
            "message logger: media: {skipped} picture(s) in a deleted message's {place} left as drawn (placed absolutely, sized as a part of their parent, or their style not read as one)"
        ));
    }
    if media.is_empty() {
        if skipped == 0 && once(&SAID_NONE) {
            log(&format!(
                "message logger: media: no picture in a deleted message's {place} (image element vt+{:#x}, style +{:#x})",
                shape.vtable.wrapping_sub(image.base),
                shape.style_at
            ));
        }
        return 0;
    }
    // SAFETY: the caller's contract; `media` were found in `out` just now.
    match unsafe { tint(builders, mem, &media) } {
        Ok(done) => {
            if done > 0 && once(&SAID_TINTED) {
                log(&format!(
                    "message logger: media: {done} picture(s) of a deleted message under red ({place}; image element vt+{:#x}, style +{:#x})",
                    shape.vtable.wrapping_sub(image.base),
                    shape.style_at
                ));
            }
            done
        }
        Err(e) => {
            if once(&SAID_FAILED) {
                log(&format!("message logger: media: not tinted ({e:?})"));
            }
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first bytes of the image element's `into_any_element` on Stable 2.0.101321
    /// (`0x1499ccf20`).
    const STABLE_INTO_ANY: [u8; 0x8e] = [
        0x56, 0x48, 0x81, 0xec, 0xa0, 0x06, 0x00, 0x00, 0x48, 0x89, 0xce, 0x48, 0x8d, 0x4c, 0x24,
        0x30, 0x41, 0xb8, 0x20, 0x03, 0x00, 0x00, 0xe8, 0x15, 0x8e, 0x80, 0x07, 0xc7, 0x84, 0x24,
        0x80, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x48, 0xc7, 0x84, 0x24, 0x50, 0x03, 0x00,
        0x00, 0x02, 0x00, 0x00, 0x00, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x84, 0x24, 0x88, 0x06, 0x00,
        0x00, 0x48, 0xc7, 0x44, 0x24, 0x20, 0x00, 0x00, 0x00, 0x00, 0xc6, 0x84, 0x24, 0x98, 0x06,
        0x00, 0x00, 0x00, 0x48, 0xc7, 0x84, 0x24, 0xd0, 0x05, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00,
        0x48, 0x8d, 0x05, 0xa9, 0x25, 0x8c, 0x0b, 0x48, 0x89, 0x84, 0x24, 0x70, 0x06, 0x00, 0x00,
        0x48, 0xc7, 0x84, 0x24, 0x78, 0x06, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x48, 0x8d, 0x54,
        0x24, 0x20, 0x48, 0x89, 0xf1, 0xe8, 0xee, 0x9a, 0xca, 0xff, 0x48, 0x89, 0xf0, 0x48, 0x81,
        0xc4, 0xa0, 0x06, 0x00, 0x00, 0x5e, 0xc3,
    ];

    /// The arena move's vtable store on Stable 2.0.101321 (`0x149676b91`), in its function.
    const STABLE_STORE: [u8; 0x24] = [
        0x80, 0x78, 0x10, 0x00, 0x0f, 0x84, 0xac, 0x00, 0x00, 0x00, 0x48, 0x89, 0x06, 0x48, 0x89,
        0x4e, 0x08, 0x48, 0x8d, 0x05, 0xef, 0x03, 0xc0, 0x0b, 0x48, 0x89, 0x46, 0x10, 0x48, 0xc7,
        0x46, 0x18, 0x00, 0x00, 0x00, 0x00,
    ];

    #[test]
    fn stables_image_element_is_read_from_its_into_any() {
        let ip = 0x1_499c_cf20;
        assert_eq!(
            decode_copy(&STABLE_INTO_ANY, ip),
            Some((0x10, 0x1_4967_6a90))
        );
        assert_eq!(
            decode_vtable(&STABLE_STORE, 0x1_4967_6b91),
            Some(0x1_5527_6f98)
        );
        // Another size copied is not the image element's.
        let mut other = STABLE_INTO_ANY;
        other[18] = 0x21;
        assert_eq!(decode_copy(&other, ip), None);
        // Two vtable stores: which one is the element's is not known.
        let mut twice = STABLE_STORE.to_vec();
        twice.extend_from_slice(&STABLE_STORE);
        assert_eq!(decode_vtable(&twice, 0x1_4967_6b91), None);
    }

    /// A zeroed `StyleRefinement` with its lengths unset, as `StyleRefinement::default` leaves
    /// them for the fields read here.
    fn refinement() -> Vec<u8> {
        let mut bytes = vec![0u8; style::REFINEMENT_LEN];
        for at in [STYLE_WIDTH, STYLE_HEIGHT] {
            bytes[at..at + 4].copy_from_slice(&NO_LENGTH.to_le_bytes());
        }
        bytes[POSITION] = 2;
        bytes
    }

    fn set(bytes: &mut [u8], at: usize, tag: u32, value: f32) {
        bytes[at..at + 4].copy_from_slice(&tag.to_le_bytes());
        bytes[at + 4..at + 8].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn the_wrapper_takes_the_pictures_size_or_leaves_it_alone() {
        let mut bytes = refinement();
        assert!(style::looks_like_refinement(&bytes));
        let unset = wrapper_style(&bytes).unwrap();
        assert_eq!(
            (unset.width, unset.height, unset.shrink),
            (None, None, None)
        );
        set(&mut bytes, STYLE_WIDTH, PIXELS, 320.0);
        set(&mut bytes, STYLE_HEIGHT, PIXELS, 180.0);
        let px = wrapper_style(&bytes).unwrap();
        assert_eq!(px.width, Some(Length::Px(320.0)));
        assert_eq!(px.height, Some(Length::Px(180.0)));
        assert_eq!(px.shrink, Some(0.0));
        set(&mut bytes, STYLE_HEIGHT, RELATIVE, 1.0);
        assert_eq!(
            wrapper_style(&bytes).unwrap().height,
            Some(Length::Fraction(1.0))
        );
        // Half of the parent would be half of the wrapper: left alone.
        set(&mut bytes, STYLE_HEIGHT, RELATIVE, 0.5);
        assert_eq!(wrapper_style(&bytes), None);
        set(&mut bytes, STYLE_HEIGHT, PIXELS, f32::NAN);
        assert_eq!(wrapper_style(&bytes), None);
        // Placed absolutely: left alone.
        let mut absolute = refinement();
        absolute[POSITION] = ABSOLUTE;
        assert_eq!(wrapper_style(&absolute), None);
        // Not a style.
        assert_eq!(wrapper_style(&[b'a'; style::REFINEMENT_LEN]), None);
    }

    /// Stand-in memory: bytes at addresses.
    #[derive(Default)]
    struct Bytes(std::cell::RefCell<std::collections::HashMap<usize, u8>>);

    impl Bytes {
        fn put(&self, at: usize, bytes: &[u8]) {
            let mut map = self.0.borrow_mut();
            for (i, b) in bytes.iter().enumerate() {
                map.insert(at + i, *b);
            }
        }
        fn word(&self, at: usize, w: usize) {
            self.put(at, &(w as u64).to_le_bytes());
        }
    }

    impl Memory for Bytes {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let map = self.0.borrow();
            buf.iter_mut().enumerate().all(|(i, b)| {
                map.get(&(addr + i)).is_some_and(|v| {
                    *b = *v;
                    true
                })
            })
        }
    }

    const IMAGE: Image = Image {
        base: 0x1_4000_0000,
        len: 0x1000_0000,
    };
    const BOX: usize = 0x1_4100_0000;
    const PIC: usize = 0x1_4100_1000;
    const SHAPE: Shape = Shape {
        vtable: PIC,
        style_at: 0x10,
    };

    fn vtable(mem: &Bytes, at: usize, size: usize) {
        mem.word(at, at + 0x800);
        mem.word(at + 8, size);
        mem.word(at + 16, 8);
    }

    /// A picture's data at `data`, its style sized `width` x `height` (as `(tag, value)`).
    fn picture(mem: &Bytes, data: usize, width: (u32, f32), height: (u32, f32)) {
        let mut style = refinement();
        set(&mut style, STYLE_WIDTH, width.0, width.1);
        set(&mut style, STYLE_HEIGHT, height.0, height.1);
        mem.put(data, &[0u8; 0x10]);
        mem.put(data + 0x10, &style);
    }

    #[test]
    fn only_owned_pictures_of_a_copyable_size_are_wrapped() {
        let mem = Bytes::default();
        vtable(&mem, BOX, 0x80);
        vtable(&mem, PIC, 0x400);
        // The parent's data is real: the wrapper is written into its slot.
        let mut parent = [0usize; 16];
        let (good, half, stray) = (0x60_0000, 0x61_0000, 0x62_0000);
        picture(&mem, good, (PIXELS, 320.0), (PIXELS, 180.0));
        picture(&mem, half, (RELATIVE, 0.5), (NO_LENGTH, 0.0));
        picture(&mem, stray, (PIXELS, 10.0), (PIXELS, 10.0));
        parent[..4].copy_from_slice(&[1, good, PIC, 0]);
        parent[4..8].copy_from_slice(&[1, half, PIC, 0]);
        // A word pointing at a picture's slot elsewhere: not the parent's own.
        let elsewhere = 0x70_0000;
        for (i, w) in [1, stray, PIC, 0].into_iter().enumerate() {
            mem.word(elsewhere + 8 * i, w);
        }
        parent[10] = elsewhere;
        let at = parent.as_mut_ptr() as usize;
        for (i, w) in parent.iter().enumerate() {
            mem.word(at + 8 * i, *w);
        }
        let out = 0x50_0000;
        for (i, w) in [1, at, BOX, 0].into_iter().enumerate() {
            mem.word(out + 8 * i, w);
        }
        let (media, skipped) = find(&mem, IMAGE, out, SHAPE);
        assert_eq!(skipped, 1, "the half-sized one");
        assert_eq!(media.len(), 1);
        assert_eq!(media[0].slot, at);
        assert_eq!(media[0].wrapper.width, Some(Length::Px(320.0)));
        crate::hooks::element::stand_in::take();
        // SAFETY: the stand-in builders; the slot is `parent`'s own memory.
        let done = unsafe { tint(&crate::hooks::element::stand_in::BUILDERS, &mem, &media) };
        assert_eq!(done, Ok(1));
        assert_ne!(parent[..4], [1, good, PIC, 0], "the picture is wrapped");
        assert_eq!(parent[4..8], [1, half, PIC, 0]);
        // Without the style functions nothing is touched.
        let mut unstyled = crate::hooks::element::stand_in::BUILDERS;
        unstyled.styling = None;
        // SAFETY: as above.
        assert_eq!(unsafe { tint(&unstyled, &mem, &media) }, Ok(0));
        crate::hooks::element::stand_in::take();
    }

    #[test]
    fn the_layer_covers_its_wrapper_in_translucent_red() {
        let s = layer_style();
        assert_eq!(s.inset, Some([Some(0.0); 4]));
        assert_eq!(s.radius, Some(CORNERS));
        assert_eq!(s.background, Some(Hsla::rgb(0xF2_3F43, ALPHA)));
    }
}
