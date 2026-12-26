//! What opens and closes a folder of the server list (BetterFolders), and where a server keeps
//! its id, besides [`super::rail`] and [`super::server_row`].

use crate::{
    Found,
    index::{Index, Op, Reg, Step, flow},
    locate::{
        rail::{folders as folder_drawer, open_server, through_thunk},
        server_row::{Folders, decode, folders, holding},
    },
    one,
};

/// The most bytes a folder's click takes.
const CLICK: usize = 0x100;
/// Where a server keeps its id: past its counts, within the struct.
const SERVER: std::ops::Range<u64> = 0x10..0x2000;

/// How a folder is opened and closed, and how a server is told by its id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FolderSwitch {
    /// `fn(&&u64, &mut Rail, window, &mut Context<Rail>)`, a click on the folder of that id (the
    /// first argument is the closure's captures, which refer to the id): keeps
    /// in the client's store that it is open when it was closed and the other way round, takes
    /// the set over into `Rail` and has the list drawn again.
    pub toggle: usize,
    /// Where what a folder's servers point at (an `Arc`'s allocation) keeps the server's id.
    pub server_id: isize,
}

/// Finds [`FolderSwitch`].
pub fn folder_switch(ix: &Index<'_>) -> Found<FolderSwitch> {
    let folders = folders(ix)?;
    Ok(FolderSwitch {
        toggle: toggle(ix, &folders)?,
        server_id: server_id(ix, open_server(ix)?.field + 8)?,
    })
}

/// The one small function that first asks `contains(&rail.open, &id)` with the id its captures
/// (the first argument) point at and the `Rail` of its second, and hands the answer on.
///
/// The key handler asks the same with an id on its own frame.
fn toggle(ix: &Index<'_>, folders: &Folders) -> Found<usize> {
    let clicks = ix
        .func(folders.contains)?
        .callers()
        .iter()
        .filter(|func| {
            func.size() <= CLICK && clicks(ix, &func.steps(), folders.open, folders.contains)
        })
        .map(|func| func.start)
        .collect::<Vec<_>>();
    one("a server folder's click", &clicks)
}

fn clicks(ix: &Index<'_>, steps: &[Step], open: isize, contains: usize) -> bool {
    let isa = ix.isa;
    let (Some(captures), Some(rail), Some(answer)) = (isa.arg(0), isa.arg(1), isa.arg(2)) else {
        return false;
    };
    let Some(ask) = steps.iter().position(flow::calls) else {
        return false;
    };
    if !matches!(steps[ask].op, Op::Call(target) if through_thunk(ix, target) == contains) {
        return false;
    }
    let (captured, rails) = (holding(isa, steps, captures), holding(isa, steps, rail));
    let mut ids = 0_u32;
    let (mut set, mut key) = (false, false);
    for (at, step) in steps[..ask].iter().enumerate() {
        let through = |masks: &[u32], base: Reg| masks[at] & 1 << base != 0;
        let id = match step.op {
            Op::Load {
                reg,
                base,
                offset: 0,
                size: 8,
            } if through(&captured, base) => Some(reg),
            Op::Move { dst, src } if ids & 1 << src != 0 => Some(dst),
            _ => None,
        };
        let of_rail = matches!(step.op, Op::Offset { reg, base, offset }
            if reg == captures && offset == open && through(&rails, base));
        ids &= !step.writes;
        ids |= id.map_or(0, |reg| 1 << reg);
        if step.writes & 1 << captures != 0 {
            set = of_rail;
        }
        // The set and the id go where the captures and the `Rail` came in.
        key = ids & 1 << rail != 0;
    }
    // Whether it is open now is what the store is told to turn round.
    let answered = isa.arg(0).is_some() && {
        let asked = holding_from(ix, &steps[ask + 1..]);
        steps[ask + 1..]
            .iter()
            .zip(asked)
            .any(|(step, held)| matches!(step.op, Op::Call(_)) && held & 1 << answer != 0)
    };
    set && key && answered
}

/// Which registers hold what the call right before `steps` returned, at each of them.
fn holding_from(ix: &Index<'_>, steps: &[Step]) -> Vec<u32> {
    use iced_x86::Mnemonic::{Mov, Movzx};
    let mut held = 1_u32 << RESULT;
    steps
        .iter()
        .map(|step| {
            let now = held;
            // A `bool` is moved in 32 or 8 bits, which is no `Op::Move`.
            let copied = decode(ix, step).filter(|insn| {
                matches!(insn.mnemonic(), Mov | Movzx)
                    && insn.op0_register().full_register().is_gpr64()
                    && insn.op1_register().full_register().is_gpr64()
            });
            let copied = copied.and_then(|insn| {
                let number =
                    |reg: iced_x86::Register| Reg::try_from(reg.full_register().number()).ok();
                let (dst, src) = (number(insn.op0_register())?, number(insn.op1_register())?);
                (held & 1 << src != 0).then_some(dst)
            });
            held &= !step.writes;
            if flow::calls(step) {
                held &= !ix.isa.caller_saved();
            }
            held |= copied.map_or(0, |dst| 1 << dst);
            now
        })
        .collect()
}

/// `rax`, in which a call returns.
const RESULT: Reg = 0;

/// Where a server keeps its id: the folder drawer looks for the open one, whose id it loads from
/// `open` in `Rail`, among the servers of its tile, `cmp [server + id], open_id` right after the
/// server's pointer is loaded from their list.
fn server_id(ix: &Index<'_>, open: isize) -> Found<isize> {
    let rail = ix
        .isa
        .slot_arg(0)
        .ok_or("no register for the folder drawer's Rail")?;
    let steps = ix.func(folder_drawer(ix)?)?.flat_steps();
    let rails = holding(ix.isa, &steps, rail);
    let mut found = Vec::new();
    for (at, step) in steps.iter().enumerate() {
        let Op::Load {
            reg: id,
            base,
            offset,
            size: 8,
        } = step.op
        else {
            continue;
        };
        if offset == open && rails[at] & 1 << base != 0 {
            found.extend(compared(ix, &steps[at + 1..], id));
        }
    }
    found.sort_unstable();
    found.dedup();
    one("a server's id in the folder drawer", &found)
}

/// The fields of pointers just loaded that `steps` compare with register `id`, before it is
/// written again.
fn compared(ix: &Index<'_>, steps: &[Step], id: Reg) -> Vec<isize> {
    use iced_x86::{Mnemonic, OpKind};
    let kept = steps
        .iter()
        .position(|step| step.writes & 1 << id != 0)
        .unwrap_or(steps.len());
    let mut found = Vec::new();
    for pair in steps[..kept].windows(2) {
        let (Op::Load {
            reg: server,
            size: 8,
            ..
        }
        | Op::LoadIndexed {
            reg: server,
            size: 8,
            ..
        }) = pair[0].op
        else {
            continue;
        };
        let Some(insn) = decode(ix, &pair[1]).filter(|insn| insn.mnemonic() == Mnemonic::Cmp)
        else {
            continue;
        };
        let other = match (insn.op0_kind(), insn.op1_kind()) {
            (OpKind::Memory, OpKind::Register) => insn.op1_register(),
            (OpKind::Register, OpKind::Memory) => insn.op0_register(),
            _ => continue,
        };
        let is = |reg: iced_x86::Register, number: Reg| {
            reg.is_gpr64() && reg.number() == usize::from(number)
        };
        let field = insn.memory_displacement64();
        if is(other, id)
            && is(insn.memory_base(), server)
            && insn.memory_index() == iced_x86::Register::None
            && SERVER.contains(&field)
            && field % 8 == 0
        {
            found.extend(isize::try_from(field));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::Format;
    use crate::index::{
        Isa, op,
        test_image::{BASE, image},
    };

    fn check<T>(code: Vec<u8>, read: impl FnOnce(&Index<'_>, &[Step]) -> T) -> T {
        let isa = Isa::X86_64 { win64: true };
        let end = BASE + code.len();
        let image = image(Format::Pe, code);
        read(
            &Index::new(&image, isa),
            &op::decode(&image, isa, BASE, end),
        )
    }

    /// A click: `rbx = *captures`, `contains(rail + 0x8a8, rbx)`, the answer handed to a later
    /// call in `r8d`.
    fn click(key: [u8; 3], answer: [u8; 3]) -> Vec<u8> {
        let mut code = vec![
            0x48, 0x8B, 0x19, // mov rbx, [rcx]
            0x48, 0x8D, 0x8A, 0xA8, 0x08, 0, 0, // lea rcx, [rdx + 0x8a8]
        ];
        code.extend(key);
        // call contains, 0x40 bytes from the start
        code.extend([0xE8, 0x40 - 18, 0, 0, 0]);
        code.extend([0x89, 0xC5]); // mov ebp, eax
        code.extend([0x48, 0x8B, 0x13]); // mov rdx, [rbx]
        code.extend(answer);
        code.extend([0xE8, 0, 0, 0, 0, 0xC3]); // call; ret
        code.resize(0x40, 0xCC);
        code.push(0xC3); // contains: ret
        code
    }

    const KEY: [u8; 3] = [0x48, 0x89, 0xDA]; // mov rdx, rbx
    const ANSWER: [u8; 3] = [0x41, 0x89, 0xE8]; // mov r8d, ebp

    #[test]
    fn a_click_asks_for_the_captured_id_and_hands_the_answer_on() {
        let is =
            |code: Vec<u8>, open| check(code, |ix, steps| clicks(ix, steps, open, BASE + 0x40));
        assert!(is(click(KEY, ANSWER), 0x8a8));
        assert!(!is(click(KEY, ANSWER), 0x8b0), "another set");
        // mov rdx, rsi
        assert!(!is(click([0x48, 0x89, 0xF2], ANSWER), 0x8a8), "another id");
        // mov r8d, esi
        assert!(
            !is(click(KEY, [0x41, 0x89, 0xF0]), 0x8a8),
            "the answer is dropped"
        );
    }

    #[test]
    fn a_servers_id_is_what_the_open_one_is_compared_with() {
        let fields = |load: [u8; 4], compare: [u8; 7]| {
            let mut code = load.to_vec();
            code.extend(compare);
            code.push(0xC3);
            check(code, |ix, steps| compared(ix, steps, 12))
        };
        // mov r8, [r9 + rdx]; cmp [r8 + 0x108], r12
        let load = [0x4D, 0x8B, 0x04, 0x11];
        assert_eq!(fields(load, [0x4D, 0x39, 0xA0, 0x08, 0x01, 0, 0]), [0x108]);
        // Another pointer's field: cmp [r10 + 0x108], r12
        assert_eq!(
            fields(load, [0x4D, 0x39, 0xA2, 0x08, 0x01, 0, 0]),
            [0isize; 0]
        );
    }
}
