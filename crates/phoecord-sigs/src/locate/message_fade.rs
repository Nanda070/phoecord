//! The message arrival and deletion fades NoAnimations turns off.
//!
//! `features_ui::message_arrival::MessageArrival` animates new rows in and `chat::row_motion`
//! fades deleted rows out. Both call Mana's instant-motion check (`fn(&App) -> bool`) first and
//! skip their spring when it returns true (as in an unfocused window). Making only those two
//! call sites answer true skips the message fades without touching the renders themselves or the
//! check's other callers.

use crate::{
    Found,
    index::{Func, Index, Isa, Op},
    locate::CodePatch,
};

/// Upper bound on the instant-motion check's size (22 bytes on Linux x86-64, 30 bytes on
/// Windows x86-64).
const MOST: usize = 0x30;

/// `mov al, 1` and `jmp +1`: four bytes over the call's opcode and the first three of its
/// displacement, the jump skipping the displacement's last byte.
const TRUE_X86: [u8; 4] = [0xB0, 0x01, 0xEB, 0x01];

/// The two call sites to Mana's instant-motion check (`fn(&App) -> bool`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MessageFade {
    /// Call site in `MessageArrival::render`.
    pub arrival: usize,
    /// Call site in `chat::row_motion`'s deleted row render.
    pub deletion: usize,
}

pub fn message_fade(ix: &Index<'_>) -> Found<MessageFade> {
    if ix.isa == Isa::Aarch64 {
        return Err("arm64 not supported yet".to_owned());
    }
    let arrival = ix
        .source("features_ui/message_arrival.rs")
        .one("MessageArrival::render")?;
    let instant = crate::only(
        arrival
            .calls()
            .into_iter()
            .filter(|&target| is_instant_check(ix, target))
            .collect(),
        "message arrival's instant motion check",
    )?;
    let deletion = ix
        .source("chat/row_motion.rs")
        .filter(|func| func.calls().contains(&instant))
        .one("deleted message row render")?;
    Ok(MessageFade {
        arrival: call_site(ix, &arrival, instant, "message arrival")?,
        deletion: call_site(ix, &deletion, instant, "deleted message row")?,
    })
}

/// The patches that make both call sites answer true, in the order to write them.
pub fn fade_patches(ix: &Index<'_>) -> Found<[CodePatch; 2]> {
    let found = message_fade(ix)?;
    for site in [found.arrival, found.deletion] {
        // The writer takes a patch inside one cache line.
        if site / 64 != (site + TRUE_X86.len() - 1) / 64 {
            return Err(format!("the call at {site:#x} crosses a cache line"));
        }
    }
    Ok([
        CodePatch::at(ix, found.arrival, &TRUE_X86)?,
        CodePatch::at(ix, found.deletion, &TRUE_X86)?,
    ])
}

/// The one hookable call to `target` in `func` whose boolean result is branched on right after.
fn call_site(ix: &Index<'_>, func: &Func<'_>, target: usize, what: &str) -> Found<usize> {
    let steps = func.steps();
    let sites = steps
        .iter()
        .enumerate()
        .filter_map(|(at, step)| {
            (step.op == Op::Call(target)
                && super::rows::hookable(ix, step)
                && steps[at + 1..]
                    .iter()
                    .take(4)
                    .any(|next| matches!(next.op, Op::Branch(_))))
            .then_some(step.at)
        })
        .collect();
    crate::only(sites, &format!("{what} instant motion call"))
}

/// Matches a small function that makes one call and returns a byte loaded from its return
/// value. Rejecting memory comparisons and tests excludes Reduced Motion's check, which reads a
/// flag from the window first.
fn is_instant_check(ix: &Index<'_>, start: usize) -> bool {
    let Some(func) = ix.function(start) else {
        return false;
    };
    if func.start != start || func.size() > MOST {
        return false;
    }
    let steps = func.steps();
    let mut call = None;
    for (at, step) in steps.iter().enumerate() {
        match step.op {
            Op::Call(_) if call.is_none() => call = Some(at),
            Op::CmpMem { .. } | Op::TestMem { .. } | Op::Call(_) => return false,
            _ => {}
        }
    }
    let Some(call) = call else {
        return false;
    };
    let ret = ix.isa.ret();
    steps[call + 1..].iter().any(|step| {
        matches!(
            step.op,
            Op::Load { reg, base, size: 1, .. } if reg == ret && base == ret
        )
    })
}
