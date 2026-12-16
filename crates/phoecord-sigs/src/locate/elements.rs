//! Where Sunbird's element rules look: GPUI's container layout, the layout of a container's
//! children, and the window's stack of element IDs that names the element being laid out.
//!
//! Adapted from Sunbird's `crates/sigs/src/locate/elements.rs` (EUPL-1.2, reused under its
//! GPL-3.0 compatibility clause; commits 03b5318 "sigs: locate what element rules hook" and
//! 4a4764a "themes: record element ids"). Only the container layout and the ID stack are here,
//! what PhoeCord's element ID recorder reads; the style boxes and the node layout the rules
//! engine writes are not ported yet.

use crate::{
    Found,
    index::{
        Func, Index, Native, Op, Reg, Step, Value,
        flow::{self, Val},
    },
    layout,
    locate::{
        arg_offset, framed_steps, off_stack, one_decoded, regs_of, seeded_steps,
        selectable::holders, stack_arg, stack_arity,
    },
    only,
};

/// What [`element_layout`] finds. Addresses are absolute in the image the index was built on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ElementLayout {
    /// `Window::with_image_cache` around `Div::request_layout`'s body: `(window, _, closure)`,
    /// the closure's first word the `Div`; the window is followed from where the ID is pushed,
    /// the rest is not checked. The `Div`'s own element ID is on the window's stack by then and
    /// its style not yet read.
    pub div_layout: usize,
    /// `SmallVec<[LayoutId; 2]>::extend` over a `Div`'s children: `(out, &[first, end, window,
    /// app])`, one [`layout::ANY_ELEMENT`] each.
    pub children_layout: usize,
    /// `Option<ElementId>` in `Interactivity`, `0xFF` when `None`.
    pub element_id: usize,
    pub id_stack: IdStack,
    /// The tag, an `ElementId`'s first byte, and the name's place of its `Name(SharedString)`
    /// and `NamedInteger(SharedString, u64)`.
    pub names: [(u8, usize); 2],
}

/// What PhoeCord's element ID recorder reads: [`ElementLayout`] and where a `Div` keeps its
/// boxed `Interactivity` ([`crate::locate::gpui_layout::DivLayout::interactivity`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ElementIds {
    pub layout: ElementLayout,
    /// The `Div`'s pointer to its `Interactivity`, in which [`ElementLayout::element_id`] is.
    pub interactivity: usize,
}

/// Locates [`ElementIds`]: [`element_layout`] and the `Div` layout GPUI's builders give.
pub fn element_ids(ix: &Index<'_>) -> Found<ElementIds> {
    let layout = element_layout(ix)?;
    let gpui = crate::locate::gpui::gpui(ix)?;
    let div = crate::locate::gpui_layout::gpui_layouts(ix, &gpui)?.div;
    if div.interactivity + 8 > div.size || layout.element_id >= div.interactivity_size {
        return Err(format!(
            "the ElementId at {:#x} is outside an Interactivity of {:#x}",
            layout.element_id, div.interactivity_size
        ));
    }
    Ok(ElementIds {
        layout,
        interactivity: div.interactivity,
    })
}

/// `Window`'s `SmallVec<[ElementId; inline]>` of the IDs from the root down to the element being
/// laid out or painted.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct IdStack {
    /// The inline entries, or the heap pointer and length once spilled.
    pub data: usize,
    /// The length while inline, the capacity once spilled.
    pub capacity: usize,
    pub inline: usize,
    /// One `ElementId`.
    pub entry: usize,
}

/// The most single-caller functions looked through between `Div`'s layout and its children's,
/// of which builds 2498 and 2.0.100805 have five on macOS and 2498 six on Linux.
const CLOSURES: usize = 8;

/// The instructions [`takes_children`] reads, enough for an x86 prologue's pushes before the
/// iterator's loads.
const CHILDREN_HEAD: usize = 32;

/// The panic of GPUI's `Drawable::request_layout`, which lays out `Div` and `Stateful<Div>`
/// through the function [`element_layout`] finds. Each codegen unit has a copy, so it witnesses
/// the function rather than finds it.
const REQUEST_LAYOUT: &[u8] = b"must call request_layout only once";

/// The most arguments a hook passes on: eight integer ones.
const PASSED: usize = 8;

/// Locates [`ElementLayout`].
///
/// The children's layout is the one `extend` that takes a four-word iterator
/// (`IterMut<AnyElement>`, window, app), steps by `AnyElement` and calls each element's
/// `request_layout` through its vtable, with an inline capacity of two. Each function above it
/// is generic over its caller and so has one caller, up to `Div::request_layout`, or
/// `with_image_cache` where that is inlined, as on macOS, so every caller lays out a `Div`. The
/// `Drawable::request_layout`s among them push the element's ID before it and pop it after, the
/// others leave that to theirs; one panics with [`REQUEST_LAYOUT`], which a newer build formats
/// in a cold function two calls away. The window is followed from the push down to
/// `with_image_cache`, the first function to take it first.
pub fn element_layout(ix: &Index<'_>) -> Found<ElementLayout> {
    let names = names(ix)?;
    let candidates = ix
        .heads(CHILDREN_HEAD, |head| takes_children(ix, head))
        .filter(|func| steps_by_children(ix, func));
    one_decoded("children layout", candidates.iter(), |children| {
        let mut chain = vec![*children];
        for _ in 0..CLOSURES {
            let Ok(caller) = chain[chain.len() - 1].callers().one("caller") else {
                break;
            };
            chain.push(caller);
        }
        let top = chain[chain.len() - 1];
        let pushes = top
            .callers()
            .iter()
            .filter_map(|caller| id_push(ix, caller, top.start).ok())
            .collect::<Vec<_>>();
        let (element_id, id_stack, window) = only(pushes, "element ID push")?;
        let panics = ix
            .literal(REQUEST_LAYOUT)
            .iter()
            .map(|func| func.start)
            .collect::<Vec<_>>();
        if !top
            .callers()
            .iter()
            .any(|caller| panics_within(ix, caller.start, &panics, 2))
        {
            return Err("no Drawable::request_layout calls the div layout".to_owned());
        }
        let div_layout = window_first(ix, &chain, window)?;
        passes_on(ix, &ix.func(div_layout)?)?;
        passes_on(ix, children)?;
        Ok(ElementLayout {
            div_layout,
            children_layout: children.start,
            element_id,
            id_stack,
            names,
        })
    })
}

/// Whether a hook that passes eight arguments on hands `func` all of its own: none read past
/// the eighth integer one, which arm64 and System V pass on the stack, or the eighth of any kind
/// on Win64, which gives every argument the next place. An x86 float on the stack is read by an
/// SSE instruction, which [`stack_arity`] leaves out.
fn passes_on(ix: &Index<'_>, func: &Func<'_>) -> Found<()> {
    let mut floats = None::<usize>;
    if matches!(ix.isa, crate::index::Isa::X86_64 { .. }) {
        flow::walk(ix.isa, &framed_steps(func), |_, step, vals| {
            let Some(code) = ix.image.read(step.at, usize::from(step.len)) else {
                return;
            };
            let insn = iced_x86::Decoder::new(64, code, iced_x86::DecoderOptions::NONE).decode();
            if step.op != Op::Other
                || !(0..insn.op_count()).any(|op| insn.op_kind(op) == iced_x86::OpKind::Memory)
                || insn.memory_index() != iced_x86::Register::None
            {
                return;
            }
            let base = insn.memory_base().full_register();
            let (Ok(base), Ok(offset)) = (
                Reg::try_from(base.number()),
                isize::try_from(insn.memory_displacement64().cast_signed()),
            ) else {
                return;
            };
            if insn.memory_base().full_register().is_gpr64()
                && let Some(Val::Stack(at)) = vals.get(usize::from(base)).copied()
            {
                floats = floats.max(stack_arg(ix, at + offset).map(|arg| arg + 1));
            }
        });
    }
    match stack_arity(ix, func).max(floats) {
        Some(arity) if arity > PASSED => Err(format!(
            "{func:?} takes {arity} arguments, more than a hook passes on"
        )),
        _ => Ok(()),
    }
}

/// [`ElementLayout::names`], off `ElementId`'s derived `Debug`, of which each codegen unit has a
/// copy. It jumps by the tag to a case that takes its fields' places in the `ElementId` and loads
/// the variant's name.
fn names(ix: &Index<'_>) -> Found<[(u8, usize); 2]> {
    let copies = ix.literal(b"NamedInteger");
    let found = copies.iter().filter_map(|func| debug_names(ix, func));
    only(found.collect(), "ElementId's Debug")
}

fn debug_names(ix: &Index<'_>, func: &Func<'_>) -> Option<[(u8, usize); 2]> {
    let (this, name, len, first) = (
        ix.isa.arg(0)?,
        ix.isa.arg(1)?,
        ix.isa.arg(2)?,
        ix.isa.arg(3)?,
    );
    let mut found = [None; 2];
    for (tag, start) in (0..).zip(cases(ix, func)?) {
        let Some(steps) = case_steps(ix, func, start) else {
            continue;
        };
        let (mut stored, mut args) = (Vec::new(), None);
        flow::walk(
            ix.isa,
            &seeded_steps(ix, steps, &[(this, 0)]),
            |_, step, regs| match step.op {
                Op::Store {
                    value: Value::Reg(value),
                    ..
                } => {
                    stored.extend(arg_offset(regs[usize::from(value)]));
                }
                Op::Call(_) | Op::Jump(_) | Op::Ret => args = Some(*regs),
                _ => {}
            },
        );
        let Some(regs) = args else {
            continue;
        };
        let (Val::Addr(at), Val::Imm(len)) = (regs[usize::from(name)], regs[usize::from(len)])
        else {
            continue;
        };
        // `debug_tuple_field2_finish` takes the first of two fields as it is, the last and an
        // only one through a reference on the stack.
        let (place, field) = match ix.image.read(at, usize::try_from(len).ok()?) {
            Some(b"Name") if stored.len() == 1 => (0, Some(stored[0])),
            Some(b"NamedInteger") => (1, arg_offset(regs[usize::from(first)])),
            _ => continue,
        };
        if let Some(at) = field.and_then(|at| usize::try_from(at).ok()) {
            found[place].get_or_insert((tag, at));
        }
    }
    let [name, named_integer] = found;
    Some([name?, named_integer?])
}

/// A case of `func` from `start` to the call it ends in, through jumps to a tail other cases
/// share. x86-64 2498's cases `push` the name's length for the tail to `pop`, which
/// [`crate::index::op`] pairs only when adjacent.
fn case_steps(ix: &Index<'_>, func: &Func<'_>, start: usize) -> Option<Vec<Step>> {
    const HOPS: usize = 4;
    let (mut steps, mut case) = (Vec::new(), *func);
    case.start = start;
    for _ in 0..HOPS {
        let mut part = case.flat_steps();
        let end = part
            .iter()
            .position(|step| matches!(step.op, Op::Call(_) | Op::Jump(_) | Op::Ret))?;
        part.truncate(end + 1);
        steps.extend(part);
        match steps.last()?.op {
            Op::Jump(tail) if (func.start..func.end).contains(&tail) => case.start = tail,
            _ => return Some(paired_pushes(ix, steps)),
        }
    }
    None
}

/// `steps` with each x86 `pop reg` after a `push imm` as `reg = imm`.
fn paired_pushes(ix: &Index<'_>, mut steps: Vec<Step>) -> Vec<Step> {
    use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind};
    let mut pushed = None;
    for step in &mut steps {
        let Native::X86(mnemonic @ (Mnemonic::Push | Mnemonic::Pop)) = step.native else {
            continue;
        };
        let Some(code) = ix.image.read(step.at, usize::from(step.len)) else {
            continue;
        };
        let insn = Decoder::new(64, code, DecoderOptions::NONE).decode();
        if mnemonic == Mnemonic::Push {
            pushed = matches!(
                insn.op0_kind(),
                OpKind::Immediate8to64 | OpKind::Immediate32to64
            )
            .then(|| insn.immediate(0));
        } else if let Some(value) = pushed.take()
            && insn.op0_register().full_register().is_gpr64()
            && let Ok(reg) = Reg::try_from(insn.op0_register().full_register().number())
        {
            step.op = Op::Imm { reg, value };
        }
    }
    steps
}

/// Where `func` jumps to for each value of its first argument's first byte, through a table: of
/// bytes from the table itself, or, where an entry is narrower, as on arm64, of instructions from
/// a case whose address is loaded too. Nothing says where the table ends, so what follows it can
/// add cases after the real ones.
fn cases(ix: &Index<'_>, func: &Func<'_>) -> Option<Vec<usize>> {
    let this = ix.isa.arg(0)?;
    let mut head = func.steps();
    head.truncate(head.iter().position(flow::jumps_away)?);
    let tag = head.iter().find_map(|step| match step.op {
        Op::Load {
            reg,
            base,
            offset: 0,
            size: 1,
        } if base == this => Some(reg),
        _ => None,
    })?;
    let (table, width) = head.iter().find_map(|step| match step.op {
        Op::LoadIndexed {
            base, index, size, ..
        } if index == tag => Some((base, usize::from(size))),
        _ => None,
    })?;
    // An `adrp`'s page comes before the address its `add` completes.
    let loaded = |in_table: bool| {
        head.iter().rev().find_map(|step| match step.op {
            Op::Addr { reg, target } if (reg == table) == in_table => Some(target),
            _ => None,
        })
    };
    let (table, near) = (loaded(true)?, loaded(false));
    let mut cases = Vec::new();
    loop {
        let case = match *ix.image.read(table + cases.len() * width, width)? {
            [ahead] => near? + 4 * usize::from(ahead),
            [low, high] => near? + 4 * usize::from(u16::from_le_bytes([low, high])),
            [a, b, c, d] => table.checked_add_signed(i32::from_le_bytes([a, b, c, d]) as isize)?,
            _ => return None,
        };
        if !(func.start..func.end).contains(&case) || cases.contains(&case) {
            return Some(cases);
        }
        cases.push(case);
    }
}

/// `with_image_cache(window, &Option<AnyImageCache>, closure)`: the outermost of `chain`,
/// innermost first, to take the window as its first argument, following it from the outermost,
/// which takes it as argument `window`. It tests the option behind its second argument, where
/// `with_optional_element_state`, of the same arity, tests the pointer it gets.
fn window_first(ix: &Index<'_>, chain: &[Func<'_>], mut window: usize) -> Found<usize> {
    for (inner, outer) in chain.iter().zip(&chain[1..]).rev() {
        if window == 0 {
            return if reads_option(ix, outer) {
                Ok(outer.start)
            } else {
                Err(format!(
                    "{:#x} takes the window first but reads no option",
                    outer.start
                ))
            };
        }
        let steps = outer.steps();
        let reg = ix.isa.arg(window).ok_or("the window comes on the stack")?;
        window = passed(ix, &steps, &holders(ix.isa, &steps, reg), inner.start)?;
    }
    Err("no function above the children's layout takes the window first".to_owned())
}

/// Whether `func`'s head reads what its second argument points to.
fn reads_option(ix: &Index<'_>, func: &Func<'_>) -> bool {
    const HEAD: usize = 24;
    let Some(arg) = ix.isa.arg(1) else {
        return false;
    };
    let steps = func.head(HEAD);
    let carriers = holders(ix.isa, &steps, arg);
    steps.iter().zip(carriers).any(|(step, set)| match step.op {
        Op::Load {
            base, offset: 0, ..
        }
        | Op::CmpMem {
            base, offset: 0, ..
        } => set & 1 << base != 0,
        _ => false,
    })
}

/// The one argument `callee` gets `held` as, per step the registers carrying it.
fn passed(ix: &Index<'_>, steps: &[Step], held: &[u32], callee: usize) -> Found<usize> {
    let gets = steps
        .iter()
        .zip(held)
        .filter(|(step, _)| step.op == Op::Call(callee))
        .flat_map(|(_, &set)| {
            (0..8).filter(move |&arg| ix.isa.arg(arg).is_some_and(|reg| set & 1 << reg != 0))
        })
        .collect();
    only(gets, &format!("the window {callee:#x} gets"))
}

/// Whether `func` panics with one of `panics`, the functions that load its message, itself or
/// through the cold functions it calls, `depth` deep.
fn panics_within(ix: &Index<'_>, func: usize, panics: &[usize], depth: usize) -> bool {
    panics.contains(&func)
        || depth > 0
            && ix.func(func).is_ok_and(|func| {
                func.calls()
                    .into_iter()
                    .any(|callee| panics_within(ix, callee, panics, depth - 1))
            })
}

/// Opens by loading `[first, end]` and `[window, app]` from its second argument.
fn takes_children(ix: &Index<'_>, head: &[Step]) -> bool {
    ix.isa
        .arg(1)
        .is_some_and(|iter| pair(head, iter, 0).is_some() && pair(head, iter, 16).is_some())
}

/// Steps through the children one `AnyElement` at a time, loads each one's object and vtable,
/// from which it calls `request_layout`, and checks an inline capacity of two.
fn steps_by_children(ix: &Index<'_>, func: &Func<'_>) -> bool {
    let steps = func.steps();
    let Some([first, _]) = ix.isa.arg(1).and_then(|iter| pair(&steps, iter, 0)) else {
        return false;
    };
    let stride = isize::try_from(layout::ANY_ELEMENT).unwrap_or(isize::MAX);
    let steps_by = steps
        .iter()
        .filter(|step| {
            step.op
                == Op::Offset {
                    reg: first,
                    base: first,
                    offset: stride,
                }
        })
        .count();
    let loaded = steps
        .iter()
        .position(|step| {
            matches!(step.op, Op::Load { reg, offset: 0, .. } | Op::LoadPair { regs: [reg, _], offset: 0, .. } if reg == first)
        })
        .map_or(steps.len(), |at| at + 1);
    let rest = &steps[loaded..];
    let held = holders(ix.isa, rest, first);
    let vtables = (0..rest.len())
        .filter(|&at| {
            let near = &rest[at..rest.len().min(at + 2)];
            match near[0].op {
                Op::Load {
                    base, offset: 8, ..
                }
                | Op::LoadPair {
                    base, offset: 8, ..
                } => (base == first || held[at] & 1 << base != 0) && pair(near, base, 8).is_some(),
                _ => false,
            }
        })
        .count();
    let inline_two = steps
        .iter()
        .any(|step| matches!(step.op, Op::Cmp { value: 2, .. }));
    steps_by >= 2 && vtables >= 2 && inline_two
}

/// The registers two words at `offset` from `base` are loaded into: one `ldp`, or a load of each
/// while `base` still holds what it held first.
fn pair(steps: &[Step], base: Reg, offset: isize) -> Option<[Reg; 2]> {
    let live = steps
        .iter()
        .position(|step| step.writes & 1 << base != 0)
        .map_or(steps.len(), |at| at + 1);
    let steps = &steps[..live];
    let load = |at| {
        steps.iter().find_map(|step| match step.op {
            Op::Load {
                reg,
                base: from,
                offset,
                size: 8,
            } if from == base && offset == at => Some(reg),
            _ => None,
        })
    };
    steps
        .iter()
        .find_map(|step| match step.op {
            Op::LoadPair {
                regs,
                base: from,
                offset: at,
                size: 8,
            } if from == base && at == offset => Some(regs),
            _ => None,
        })
        .or_else(|| Some([load(offset)?, load(offset + 8)?]))
}

/// In `Drawable::request_layout`, which calls `layout` with the window it takes: the
/// `Option<ElementId>` it tests for `None` before pushing it, the window's ID stack it pops
/// after, and the argument `layout` takes the window as.
fn id_push(ix: &Index<'_>, caller: &Func<'_>, layout: usize) -> Found<(usize, IdStack, usize)> {
    let isa = ix.isa;
    let window = isa.arg(1).ok_or("no argument registers")?;
    let steps = caller.steps();
    let holds_window = holders(ix.isa, &steps, window);
    let window_arg = passed(ix, &steps, &holds_window, layout)?;
    let window_base = |at: usize, base: u8| holds_window[at] & 1 << base != 0;
    let regs = regs_of(ix, &steps);
    let element_id = only(
        steps
            .windows(2)
            .zip(&regs)
            .filter_map(|(pair, regs)| {
                let off_stack = |base| off_stack(ix, regs, base);
                match (pair[0].op, pair[1].op) {
                    (
                        Op::Load {
                            reg,
                            base,
                            offset,
                            size: 1,
                        },
                        Op::Cmp {
                            reg: tested,
                            value: 0xFF,
                        },
                    ) if reg == tested && off_stack(base) => usize::try_from(offset).ok(),
                    (
                        Op::CmpMem {
                            base,
                            offset,
                            size: 1,
                            value: 0xFF,
                        },
                        _,
                    ) if off_stack(base) => usize::try_from(offset).ok(),
                    _ => None,
                }
            })
            .collect(),
        "ElementId None test",
    )?;
    let mut stacks = Vec::new();
    flow::walk(isa, &steps, |at, step, _| {
        let Op::Load {
            reg,
            base,
            offset,
            size: 8,
        } = step.op
        else {
            return;
        };
        let near = steps.get(at + 1..at + 5).unwrap_or_default();
        let inline = near.iter().find_map(|next| match next.op {
            Op::Cmp { reg: tested, value } if tested == reg => Some(value),
            _ => None,
        });
        if let (true, Some(inline)) = (window_base(at, base), inline) {
            for (next, step) in near.iter().zip(at + 1..) {
                let length = match next.op {
                    Op::Imm { value, .. } => Some(value),
                    Op::Offset { base, offset, .. } if window_base(step, base) => {
                        u64::try_from(offset).ok()
                    }
                    _ => None,
                };
                // The test may read `capacity < inline + 1` (`cmp 0x21; jb` on x86-64 2498);
                // `id_stack` keeps the reading whose entries have an `ElementId`'s size.
                for inline in [inline, inline.saturating_sub(1)] {
                    stacks.extend(length.and_then(|length| id_stack(offset, inline, length)));
                }
            }
        }
    });
    let id_stack = only(stacks, "window ID stack")?;
    Ok((element_id, id_stack, window_arg))
}

/// A `SmallVec` whose capacity word, read at `capacity`, is compared with `inline`, and whose
/// heap length is at `length`, if its inline entries between the two are of a size an
/// `ElementId` can have.
fn id_stack(capacity: isize, inline: u64, length: u64) -> Option<IdStack> {
    let capacity = usize::try_from(capacity).ok()?;
    let inline = usize::try_from(inline).ok().filter(|&n| n > 1)?;
    let data = usize::try_from(length).ok()?.checked_sub(8)?;
    let bytes = capacity.checked_sub(data)?;
    let entry = bytes / inline;
    (bytes % inline == 0 && (24..=64).contains(&entry) && entry % 8 == 0).then_some(IdStack {
        data,
        capacity,
        inline,
        entry,
    })
}

#[cfg(test)]
mod tests {
    use super::{IdStack, id_stack};

    #[test]
    fn an_id_stack_is_read_with_the_inline_count_its_entries_fit() {
        // x86-64 2498 compares the capacity with 0x21 for 0x20 inline entries.
        let stack = IdStack {
            data: 0x3708,
            capacity: 0x3C08,
            inline: 0x20,
            entry: 0x28,
        };
        assert_eq!(id_stack(0x3C08, 0x20, 0x3710), Some(stack));
        assert_eq!(id_stack(0x3C08, 0x21, 0x3710), None);
    }

    #[test]
    fn an_entry_of_no_element_id_size_is_no_stack() {
        // 0x500 bytes over 0x20 entries is 0x28 each; over 0x21 it does not divide.
        assert!(id_stack(0x3C08, 0x20, 0x3710).is_some());
        // Entries of 16 bytes are too small for an `ElementId`.
        assert_eq!(id_stack(0x3908, 0x20, 0x3710), None);
        // An inline count of one is no `SmallVec` of IDs.
        assert_eq!(id_stack(0x3730, 1, 0x3710), None);
    }
}
