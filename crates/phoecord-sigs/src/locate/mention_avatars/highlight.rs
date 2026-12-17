//! Linux InlineBox lays out its children, then collects rectangles per span. Its
//! first rectangle becomes both the background and the hitbox. A change to any
//! of these layouts must leave avatar rounding independent of the highlight.

pub use super::wrapper::{CHILDREN, Wrapper};
use super::{ChatImage, matches_arity};
use crate::index::{Func, Index, Op, Step, Value};
use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind, Register};

pub const PREPAINT_SLOT: usize = 5 * 8;
pub const PREPAINTED: u8 = 3;
pub const IMAGE_BOUNDS: usize = 40;
pub const LEFT: usize = 20;
pub const FRAGMENT: usize = 64;
pub const INLINE: usize = 16;
pub const LENGTH: usize = INLINE * FRAGMENT;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Highlight {
    /// GPUI's InlineBox element prepaint. One scope per box, including nested boxes.
    pub prepaint: usize,
    /// Collect the fragments for one span into a fresh SmallVec.
    pub collect: usize,
    /// Entry in both concrete Img vtables (body and preview), not a hook.
    pub image_prepaint: usize,
    /// Do not overlap an interactive emoji with a clickable user mention.
    pub wrapper: Wrapper,
}

// Called only on the System V ELF where the chat renderer matched.
pub(super) fn locate(ix: &Index<'_>, chat: ChatImage) -> Option<Highlight> {
    let inline = ix.source("inline_box.rs");
    let mut pairs = Vec::new();
    for layout in inline.iter() {
        let steps = layout.steps();
        for at in collectors(&steps) {
            if !reads_edges(ix, &steps) {
                continue;
            }
            let Ok(collect) = ix.func(at) else {
                continue;
            };
            if collect.callers().len() != 1
                || !matches_arity(ix, &collect, 2)
                || !fragment_layout(&collect.steps())
            {
                continue;
            }
            // The layout helper is called from InlineBox::prepaint and from a
            // different widget. Only the former consumes the child layout first.
            for method in layout.callers().and(&inline).iter() {
                let Ok(pre) = method
                    .callers()
                    .and(&ix.source("element.rs"))
                    .one("InlineBox prepaint")
                else {
                    continue;
                };
                if matches_arity(ix, &pre, 3) && prepaint(&pre, method.start) {
                    pairs.push((pre.start, at));
                }
            }
        }
    }
    let (prepaint, collect) = crate::one("InlineBox fragment collection", &pairs).ok()?;
    let image_prepaint = image_prepaint(ix, chat)?;
    Some(Highlight {
        prepaint,
        collect,
        image_prepaint,
        wrapper: super::wrapper::locate(ix, chat.render)?,
    })
}

fn prepaint(pre: &Func<'_>, method: usize) -> bool {
    // The element prepaints into a temporary, then moves the entire 0x3c0-byte
    // prepaint state into the element before setting the variant tag after it.
    let steps = pre.steps();
    let Some(call) = steps.iter().position(|s| s.op == Op::Call(method)) else {
        return false;
    };
    steps[call + 1..].windows(4).any(|w| {
        w[0].op
            == (Op::Imm {
                reg: 2,
                value: 0x3c0,
            })
            && matches!(
                w[3].op,
                Op::Store {
                    offset: 0x3c0,
                    size: 8,
                    ..
                }
            )
    })
}

fn collectors(steps: &[Step]) -> impl Iterator<Item = usize> + '_ {
    // The iterator passed in rsi consists of begin, end and span. Immediately
    // after collection the caller copies the SmallVec, including its last word.
    steps.windows(8).filter_map(|w| {
        let Op::Call(at) = w[6].op else { return None; };
        let Op::Offset {reg: 6, base: 4, offset} = w[5].op else { return None; };
        let iterator = w[..3].iter().enumerate().all(|(i, s)| {
            matches!(s.op, Op::Store {base: 4, offset: o, size: 8, ..} if o == offset + 8 * i as isize)
        });
        let empty = matches!(w[3].op, Op::Store {value: Value::Imm(0), base: 4, size: 8, ..});
        let copied = w[7].op == (Op::Imm {reg: 2, value: (LENGTH + 8) as u64});
        (iterator && empty && copied).then_some(at)
    })
}

// The client prefixes each collected fragment with its span index. The
// hitbox loop reads the adjacent f32 left/right edges together, after
// selecting the normal or alternate Y and height from the same fragment.
fn reads_edges(ix: &Index<'_>, steps: &[Step]) -> bool {
    steps.windows(34).any(|w| {
        let offsets = [16, 60, 20, 64];
        if !w
            .iter()
            .zip(offsets)
            .all(|(s, field)| matches!(s.op, Op::Offset {base: 3, offset, ..} if offset == field))
        {
            return false;
        }
        w[4..].iter().any(|s| {
            let Some(bytes) = ix.image.read(s.at, s.len as usize) else {
                return false;
            };
            let op = Decoder::new(64, bytes, DecoderOptions::NONE).decode();
            op.mnemonic() == Mnemonic::Movq
                && op.op1_kind() == OpKind::Memory
                && op.memory_base() == Register::RBX
                && op.memory_index() == Register::None
                && op.memory_displacement64() == (8 + LEFT) as u64
        })
    })
}

fn fragment_layout(steps: &[Step]) -> bool {
    let Some(first) =
        steps.windows(4).find(|w| {
            w[..3].iter().enumerate().all(
                |(i, s)| matches!(s.op,Op::Load{base:6,offset,size:8,..} if offset==8*i as isize),
            ) && matches!(w[3].op,Op::Offset{base:7,offset,..} if offset==LENGTH as isize)
        })
    else {
        return false;
    };
    let Op::Load { reg: cursor, .. } = first[0].op else {
        return false;
    };
    steps.windows(2).any(|w| {
        matches!(w[0].op,Op::Load{base,offset:16,size:4,..} if base==cursor)
            && w[1].op
                == (Op::Offset {
                    reg: cursor,
                    base: cursor,
                    offset: FRAGMENT as isize,
                })
    }) && steps
        .iter()
        .any(|s| matches!(s.op,Op::Cmp{value,..} if value==INLINE as u64+1))
        && steps.iter().any(|s| {
            matches!(
                s.op,
                Op::Store {
                    offset: 60,
                    size: 4,
                    ..
                }
            )
        })
}

fn image_prepaint(ix: &Index<'_>, chat: ChatImage) -> Option<usize> {
    // Follow the chat renderer's Img::into_any_element to its arena vtable.
    let arena = ix.func(chat.render).ok()?.call(6).ok()?.call(0).ok()?;
    let methods = arena
        .loads()
        .into_iter()
        .filter_map(|v| {
            (ix.image.read_usize(v.checked_add(8)?)? == chat.size + 0x90
                && ix.image.read_usize(v + 16)? == 8)
                .then_some(())?;
            ix.image.read_usize(v + PREPAINT_SLOT)
        })
        .collect::<Vec<_>>();
    let entry = crate::one("Img prepaint slot", &methods).ok()?;
    let method = ix.func(entry).ok()?.call(0).ok()?;
    // GPUI sets Prepainted at the end of the Img, then saves its 4-float
    // bounds with one unaligned SIMD store at the checked displacement.
    let steps = method.steps();
    let tag = steps.iter().position(|s| {
        matches!(s.op, Op::Store {base: 3, offset, size: 1, value: Value::Imm(v)}
            if offset == chat.size as isize && v == u64::from(PREPAINTED))
    })?;
    let saved = steps[tag..].iter().take(16).any(|s| {
        let Some(bytes) = ix.image.read(s.at, s.len as usize) else {
            return false;
        };
        let ins = Decoder::new(64, bytes, DecoderOptions::NONE).decode();
        ins.mnemonic() == Mnemonic::Movups
            && ins.op0_kind() == OpKind::Memory
            && ins.memory_base() == Register::RBX
            && ins.memory_index() == Register::None
            && ins.memory_displacement64() == (chat.size + IMAGE_BOUNDS) as u64
    });
    saved.then_some(entry)
}
