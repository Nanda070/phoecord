//! The settings layer's open and close animation BetterSettings turns off (`disableFade`, P.76).
//!
//! `discord_desktop_workspace::nav::layer_host` draws Phoenix's full-window layers (the user,
//! server and channel settings among them) and animates each: a spring fades and scales the layer
//! in as it opens (`layer-appear`) and out as it closes, and a second one fades in a settings
//! view's sidebar (`standard-sidebar-view-fade`). The render reads a "no motion" byte of the
//! layer's state: when it is set the layer shows at once at full opacity and scale, and is taken
//! away at once when it closes. Three branch rewrites make the render act as if that byte were
//! set, and skip the sidebar fade, for every layer the host draws, as Vencord's patches do on the
//! web's `Layer` and `standardSidebarView`:
//!
//! - **open**: the `je` taken when the byte is clear, into the appear spring, gets a zero
//!   displacement, so it falls through to the "already shown" value either way;
//! - **close**: the `jne` taken when the byte is set, into the at-once removal, becomes a `jmp`;
//! - **sidebar**: the `je` taken when a layer has no sidebar fade becomes a `jmp`.
//!
//! The render is the one function loading the `standard-sidebar-view-fade` id; the byte is the
//! one compared with zero right before the call that opens the layer through the function loading
//! `layer-appear`. x86-64 only.

use crate::{
    Found,
    index::{Func, Index, Isa, Op, Step},
    locate::CodePatch,
    one,
};

/// The sidebar fade's animation id.
const SIDEBAR_FADE: &[u8] = b"standard-sidebar-view-fade";
/// The layer appear spring's animation id.
const LAYER_APPEAR: &[u8] = b"layer-appear";
/// How many steps before the sidebar fade id its gate's branch may come.
const GATE: usize = 4;
/// How many bytes past the open branch's target the call into the appear spring may come
/// (`lea`, `mov dl, 1`, two `mov`s on 2.0.101321).
const OPEN_BLOCK: usize = 0x20;

/// The three branch sites, as addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsFade {
    /// The layer host's render.
    pub render: usize,
    /// The `je` into the appear spring when a layer opens.
    pub open: usize,
    /// The `jne` into the at-once removal when a layer closes.
    pub close: usize,
    /// The `je` past the sidebar fade.
    pub sidebar: usize,
}

pub fn settings_fade(ix: &Index<'_>) -> Found<SettingsFade> {
    if !matches!(ix.isa, Isa::X86_64 { .. }) {
        return Err("x86-64 only".to_owned());
    }
    let ids = loads(ix, SIDEBAR_FADE);
    let id = one("standard-sidebar-view-fade id", &ids)?;
    let render = ix
        .function(id)
        .ok_or("the layer host render has no function bounds")?;
    let steps = render.steps();
    let sidebar = sidebar_gate(&steps, id)?;
    let appear = appear(ix, &render)?;
    let (flag, open) = open_branch(&steps, appear)?;
    let close = close_branch(&steps, flag, open)?;
    Ok(SettingsFade {
        render: render.start,
        open,
        close,
        sidebar,
    })
}

/// The patches that turn the animations off, in the order to write them: open, close, sidebar.
pub fn fade_patches(ix: &Index<'_>) -> Found<[CodePatch; 3]> {
    let found = settings_fade(ix)?;
    let read = |site: usize| {
        ix.image
            .read(site, 2)
            .ok_or_else(|| format!("{site:#x} is unmapped"))
    };
    let open = match read(found.open)? {
        // `je rel32`: its displacement made zero.
        [0x0F, 0x84] => CodePatch::at(ix, found.open + 2, &[0; 4])?,
        // `je rel8`.
        [0x74, _] => CodePatch::at(ix, found.open + 1, &[0])?,
        other => return Err(format!("the open branch {other:02x?} is no je")),
    };
    let close = match read(found.close)? {
        // `jne rel32` made `nop; jmp rel32`, the same displacement.
        [0x0F, 0x85] => CodePatch::at(ix, found.close, &[0x90, 0xE9])?,
        [0x75, _] => CodePatch::at(ix, found.close, &[0xEB])?,
        other => return Err(format!("the close branch {other:02x?} is no jne")),
    };
    let sidebar = match read(found.sidebar)? {
        [0x0F, 0x84] => CodePatch::at(ix, found.sidebar, &[0x90, 0xE9])?,
        [0x74, _] => CodePatch::at(ix, found.sidebar, &[0xEB])?,
        other => return Err(format!("the sidebar branch {other:02x?} is no je")),
    };
    for patch in [&open, &close, &sidebar] {
        // The writer takes a patch inside one cache line.
        if patch.site / 64 != (patch.site + patch.len - 1) / 64 {
            return Err(format!(
                "the patch at {:#x} crosses a cache line",
                patch.site
            ));
        }
    }
    Ok([open, close, sidebar])
}

/// The code sites loading `text`, whether or not the pool ends it with a NUL.
fn loads(ix: &Index<'_>, text: &[u8]) -> Vec<usize> {
    let mut sites = ix
        .text(text)
        .into_iter()
        .flat_map(|hit| ix.loads_of(hit..hit + 1))
        .map(|(site, _)| site)
        .collect::<Vec<_>>();
    sites.sort_unstable();
    sites.dedup();
    sites
}

/// The branch right before the sidebar fade id that jumps past its block, after the gate's call.
fn sidebar_gate(steps: &[Step], id: usize) -> Found<usize> {
    let at = steps
        .iter()
        .position(|step| step.at == id)
        .ok_or("the sidebar fade id is not decoded")?;
    let window = &steps[at.saturating_sub(GATE)..at];
    let branch = window
        .iter()
        .rposition(|step| matches!(step.op, Op::Branch(target) if target > id))
        .ok_or("no branch skips the sidebar fade")?;
    if !window[..branch]
        .iter()
        .any(|step| matches!(step.op, Op::Call(_)))
    {
        return Err("the sidebar fade's branch follows no gate call".to_owned());
    }
    Ok(window[branch].at)
}

/// The render's callee that loads the `layer-appear` id, called twice (open and close).
fn appear(ix: &Index<'_>, render: &Func<'_>) -> Found<usize> {
    let loaders = loads(ix, LAYER_APPEAR)
        .into_iter()
        .filter_map(|site| ix.function(site).map(|func| func.start))
        .collect::<Vec<_>>();
    let mut called = render
        .calls()
        .into_iter()
        .filter(|target| loaders.contains(target))
        .collect::<Vec<_>>();
    called.sort_unstable();
    called.dedup();
    let appear = one("layer appear spring", &called)?;
    let sites = render
        .calls_at()
        .into_iter()
        .filter(|&(_, target)| target == appear)
        .count();
    if sites != 2 {
        return Err(format!("the layer appear spring is called {sites} times"));
    }
    Ok(appear)
}

/// The "no motion" byte (`base`, `offset`) and the `je` on it that goes into the appear spring's
/// opening call.
fn open_branch(steps: &[Step], appear: usize) -> Found<((u8, isize), usize)> {
    let calls = steps
        .iter()
        .filter(|step| step.op == Op::Call(appear))
        .map(|step| step.at)
        .collect::<Vec<_>>();
    let mut found = Vec::new();
    for (at, pair) in steps.windows(2).enumerate() {
        let Op::CmpMem {
            base,
            offset,
            size: 1,
            value: 0,
        } = pair[0].op
        else {
            continue;
        };
        let Op::Branch(target) = pair[1].op else {
            continue;
        };
        if calls
            .iter()
            .any(|&call| (target..target + OPEN_BLOCK).contains(&call))
        {
            found.push(((base, offset), steps[at + 1].at));
        }
    }
    one("layer open branch", &found)
}

/// The other `cmp byte [flag], 0` followed by a branch: the close test.
fn close_branch(steps: &[Step], flag: (u8, isize), open: usize) -> Found<usize> {
    let found = steps
        .windows(2)
        .filter_map(|pair| match (pair[0].op, pair[1].op) {
            (
                Op::CmpMem {
                    base,
                    offset,
                    size: 1,
                    value: 0,
                },
                Op::Branch(_),
            ) if (base, offset) == flag && pair[1].at != open => Some(pair[1].at),
            _ => None,
        })
        .collect::<Vec<_>>();
    one("layer close branch", &found)
}
