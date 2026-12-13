//! Where a rich-text editor keeps its selection (ComposerSelect, P.88): the fields of
//! `mana_gpui::components::rich_text::state::RichTextState` the editor's
//! `InputHandler::selected_text_range` reads.
//!
//! The handler's closure (Stable 2.0.101321: image+0x94f62d0, reached from the
//! `ElementInputHandler` vtable's first method through `App::update_entity`) converts both ends
//! of the selection from byte offsets to UTF-16 with one helper and then reads the "reversed"
//! flag:
//!
//! ```text
//! mov rdx, [rdi + START] ; mov rcx, rdi ; call to_utf16 ; nop ; mov rbx, rax
//! mov rdx, [rdi + END]   ; mov rcx, rdi ; call to_utf16 ; nop ; mov r14, rax
//! movzx edi, byte [rdi + REVERSED]
//! ```
//!
//! The offsets are read from those bytes; the two calls must reach the same helper and the end
//! must be the word after the start (a `Range<usize>`). The selection is in bytes of the text
//! the editor keeps at `state+0x38`/`+0x40` (the extend-selection actions clamp the moving end to
//! that length); the moving end (the caret) is `END` unless `REVERSED` is set.

use crate::Found;
use crate::image::Image;
use crate::pattern::Pattern;

/// The selection's fields in a `RichTextState`, as offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TextSelection {
    /// `Range<usize>` of byte offsets: its start, and its end at `start + 8`.
    pub start: usize,
    pub end: usize,
    /// A byte, 1 when the caret is at the start of the range.
    pub reversed: usize,
}

/// The closure's two conversions and the flag's load (see the module docs).
const READ: Pattern = Pattern::new(
    "48 8B 97 ?? ?? 00 00 48 89 F9 E8 ?? ?? ?? ?? 90 48 89 C3 \
     48 8B 97 ?? ?? 00 00 48 89 F9 E8 ?? ?? ?? ?? 90 49 89 C6 \
     0F B6 BF ?? ?? 00 00",
);
const START_DISP: usize = 3;
const FIRST_CALL: usize = 10;
const END_DISP: usize = 22;
const SECOND_CALL: usize = 29;
const REVERSED_DISP: usize = 41;
const READ_LEN: usize = 45;

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// The target of the `call rel32` at `at` of `bytes`, which start at `base`.
fn call_target(base: usize, bytes: &[u8], at: usize) -> Option<usize> {
    let rel = u32_at(bytes, at + 1) as i32;
    (base + at + 5).checked_add_signed(rel as isize)
}

/// The selection's offsets, from the one place in the code that reads them as above.
pub fn text_selection(image: &Image<'_>) -> Found<TextSelection> {
    let mut found = Vec::new();
    for at in image.scan(READ) {
        let Some(bytes) = image.read(at, READ_LEN) else {
            continue;
        };
        let start = u32_at(bytes, START_DISP) as usize;
        let end = u32_at(bytes, END_DISP) as usize;
        let reversed = u32_at(bytes, REVERSED_DISP) as usize;
        let same_helper = call_target(at, bytes, FIRST_CALL).is_some()
            && call_target(at, bytes, FIRST_CALL) == call_target(at, bytes, SECOND_CALL);
        if same_helper && end == start + 8 && reversed > end {
            found.push(TextSelection {
                start,
                end,
                reversed,
            });
        }
    }
    found.sort_unstable_by_key(|s| (s.start, s.reversed));
    found.dedup();
    match found.as_slice() {
        [one] => Ok(*one),
        [] => Err("the rich-text selection read was not found".to_owned()),
        many => Err(format!(
            "the rich-text selection read is ambiguous ({} layouts)",
            many.len()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{DataHits, Format, Segment};
    use std::borrow::Cow;

    const TEXT: usize = 0x1_4000_1000;

    /// The closure's bytes at `at` of a code segment, with the given offsets and call targets.
    fn read(code: &mut [u8], at: usize, (start, end, rev): (u32, u32, u32), calls: (usize, usize)) {
        let mut b = Vec::new();
        b.extend([0x48, 0x8B, 0x97]);
        b.extend(start.to_le_bytes());
        b.extend([0x48, 0x89, 0xF9, 0xE8]);
        let rel = |from: usize, to: usize| (to as i64 - from as i64) as i32;
        b.extend(rel(TEXT + at + FIRST_CALL + 5, calls.0).to_le_bytes());
        b.extend([0x90, 0x48, 0x89, 0xC3, 0x48, 0x8B, 0x97]);
        b.extend(end.to_le_bytes());
        b.extend([0x48, 0x89, 0xF9, 0xE8]);
        b.extend(rel(TEXT + at + SECOND_CALL + 5, calls.1).to_le_bytes());
        b.extend([0x90, 0x49, 0x89, 0xC6, 0x0F, 0xB6, 0xBF]);
        b.extend(rev.to_le_bytes());
        assert_eq!(b.len(), READ_LEN);
        code[at..at + READ_LEN].copy_from_slice(&b);
    }

    fn image(code: Vec<u8>) -> Image<'static> {
        Image {
            path: "mock.exe".into(),
            format: Format::Pe,
            build_id: None,
            segments: vec![Segment {
                addr: TEXT,
                bytes: Cow::Owned(code),
                executable: true,
                writable: false,
            }],
            eh_frame_hdr: None,
            arm_exidx: None,
            pdata: None,
            pointer_width: 8,
            function_starts: None,
            data_hits: DataHits::default(),
        }
    }

    #[test]
    fn the_offsets_come_from_the_handlers_read() {
        let mut code = vec![0xCC; 0x200];
        let helper = TEXT + 0x180;
        read(&mut code, 0x20, (0x1c0, 0x1c8, 0x5ba), (helper, helper));
        assert_eq!(
            text_selection(&image(code)),
            Ok(TextSelection {
                start: 0x1c0,
                end: 0x1c8,
                reversed: 0x5ba
            })
        );
    }

    #[test]
    fn a_read_of_another_shape_is_not_taken() {
        let helper = TEXT + 0x180;
        // Two helpers: not one conversion of both ends.
        let mut code = vec![0xCC; 0x200];
        read(
            &mut code,
            0x20,
            (0x1c0, 0x1c8, 0x5ba),
            (helper, helper + 0x10),
        );
        assert!(text_selection(&image(code)).is_err());
        // The end is not the word after the start.
        let mut code = vec![0xCC; 0x200];
        read(&mut code, 0x20, (0x1c0, 0x1d0, 0x5ba), (helper, helper));
        assert!(text_selection(&image(code)).is_err());
        // Two different layouts: ambiguous.
        let mut code = vec![0xCC; 0x200];
        read(&mut code, 0x20, (0x1c0, 0x1c8, 0x5ba), (helper, helper));
        read(&mut code, 0x100, (0x100, 0x108, 0x300), (helper, helper));
        let err = text_selection(&image(code)).unwrap_err();
        assert!(err.contains("ambiguous"), "{err}");
    }
}
