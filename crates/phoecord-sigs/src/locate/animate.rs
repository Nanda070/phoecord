//! What decides whether Phoenix animates an emoji, a GIF or a sticker (AlwaysAnimate, P.46).
//!
//! The account's settings (`PreloadedUserSettings.text_and_images`: `animate_emoji`,
//! `gif_auto_play`, `animate_stickers`) are read through one small getter each, shared by the
//! settings page and every view that draws one of them. Each getter reads the pending copy of
//! the settings, then the synced one, and answers the default when neither holds a value:
//!
//! ```text
//! cmp dword [rcx + pending], -1      ; no pending copy?
//! movzx eax, byte [rcx + pending_field]
//! ...
//! cmp dword [rcx + synced], -1       ; no synced copy?
//! movzx ecx, byte [rcx + synced_field]
//! ...
//! setne al                           ; anything but an explicit `false` animates
//! ret
//! ```
//!
//! The sticker one maps `animate_stickers` (0 always, 1 on interaction, 2 never) the same way and
//! answers 0 when unset. Made to answer "animate" (true, or 0 for stickers), the client animates
//! them as if the account said so, while the account's settings, the settings page's switches
//! and what the client saves stay as they are.
//!
//! Besides the settings, the views draw from one render context (the markup context: the three
//! values above, what changed since the last frame and the window's state), built by one
//! function for some 70 views. Its "the window is focused" byte comes from a one-byte read of a
//! per-window global, which the window activation observer writes through the only other
//! function loading that global ("Play GIFs when Discord is focused"). Made to answer true, the
//! views animate as in a focused window.
//!
//! Each patch is a function entry made to answer at once (`push imm8; pop rax; ret`, four bytes),
//! located from code flow on each build, not from one build's bytes: the settings page's rows
//! name their actions (`set-gif`, `set-anim-emoji`), and each row reads its setting's default
//! through a helper calling the getter. x86-64 only (Windows and Linux).

use crate::{
    Found,
    index::{Func, Index, Isa, Native, Op},
    locate::CodePatch,
};

/// The action id of the settings page's "Play GIFs when Discord is focused" row.
pub const GIF_ACTION: &[u8] = b"set-gif";
/// The action id of the settings page's "Play animated emoji" row.
pub const EMOJI_ACTION: &[u8] = b"set-anim-emoji";
/// The largest setting getter: 0x32 and 0x4b bytes on 2.0.101321.
const GETTER_MAX: usize = 0x60;
/// The largest default helper between a row and its getter: 0x52 bytes on 2.0.101321.
const HELPER_MAX: usize = 0x100;
/// How many calls before its action a row's default helper may be.
const ROW_CALLS: usize = 4;
/// The largest per-window flag read: 0x29 bytes on 2.0.101321.
const FLAG_MAX: usize = 0x40;

/// `push 1; pop rax; ret`: a `bool` getter that answers true, `rax` whole.
const ANSWER_TRUE: [u8; 4] = [0x6A, 0x01, 0x58, 0xC3];
/// `push 0; pop rax; ret`: the sticker getter answering 0, "always animate".
const ANSWER_ALWAYS: [u8; 4] = [0x6A, 0x00, 0x58, 0xC3];

/// The three setting getters, as addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Getters {
    /// `animate_emoji(&settings) -> bool`.
    pub emoji: usize,
    /// `gif_auto_play(&settings) -> bool`.
    pub gifs: usize,
    /// `animate_stickers(&settings) -> u8` (0 always, 1 on interaction, 2 never).
    pub stickers: usize,
}

/// What kind of setting getter a function is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Getter {
    /// Answers a `bool` (`setne`).
    Bool,
    /// Answers the sticker mode: compares the value with 1 and with 2.
    Stickers,
}

/// What kind of setting getter `func` is, if one: small, no calls, opening on
/// `cmp dword [first argument + _], -1` and ending in `ret`.
pub fn getter_kind(ix: &Index<'_>, func: &Func<'_>) -> Option<Getter> {
    if func.size() > GETTER_MAX {
        return None;
    }
    let arg = ix.isa.arg(0)?;
    let steps = func.steps();
    let opens = matches!(
        steps.first()?.op,
        Op::CmpMem { base, size: 4, value, .. } if base == arg && value as u32 == u32::MAX
    );
    if !opens || !matches!(steps.last()?.op, Op::Ret) {
        return None;
    }
    let inside = func.start..func.end;
    if steps.iter().any(|step| match step.op {
        Op::Call(_) => true,
        Op::Jump(target) => !inside.contains(&target),
        _ => false,
    }) {
        return None;
    }
    // `setne al; ret`: the answer is "not an explicit false".
    let setne = steps.len() >= 2
        && matches!(
            steps[steps.len() - 2].native,
            Native::X86(iced_x86::Mnemonic::Setne)
        );
    let compares = |v: u64| {
        steps
            .iter()
            .any(|step| matches!(step.op, Op::Cmp { value, .. } if value == v))
    };
    if setne {
        Some(Getter::Bool)
    } else if compares(1) && compares(2) {
        Some(Getter::Stickers)
    } else {
        None
    }
}

/// The getter of kind `kind` that `helper` calls, if it is a small function calling exactly one.
fn helper_getter(ix: &Index<'_>, helper: usize, kind: Getter) -> Option<usize> {
    let func = ix.func(helper).ok()?;
    if func.size() > HELPER_MAX {
        return None;
    }
    let mut getters = func
        .calls()
        .into_iter()
        .filter(|&callee| {
            ix.func(callee)
                .is_ok_and(|g| getter_kind(ix, &g) == Some(kind))
        })
        .collect::<Vec<_>>();
    getters.sort_unstable();
    getters.dedup();
    match getters[..] {
        [one] => Some(one),
        _ => None,
    }
}

/// Where `page` loads the action id `needle`.
fn action_site(ix: &Index<'_>, page: &Func<'_>, needle: &[u8]) -> Found<usize> {
    let bases = ix.literal_bases(needle);
    let sites = page
        .steps()
        .into_iter()
        .filter(|step| matches!(step.op, Op::Addr { target, .. } if bases.contains(&target)))
        .map(|step| step.at)
        .collect::<Vec<_>>();
    crate::only(
        sites,
        &format!("the load of {}", String::from_utf8_lossy(needle)),
    )
}

/// The bool getter a row of `page` reads its default from: the last of the [`ROW_CALLS`] calls
/// before the row's action at `site` (and past `after`) whose callee is a helper calling one.
fn row_getter(ix: &Index<'_>, page: &Func<'_>, site: usize, after: usize) -> Found<usize> {
    page.calls_at()
        .into_iter()
        .filter(|&(at, _)| after < at && at < site)
        .rev()
        .take(ROW_CALLS)
        .find_map(|(_, callee)| helper_getter(ix, callee, Getter::Bool))
        .ok_or_else(|| format!("no setting getter is read before the action at {site:#x}"))
}

/// The three setting getters, from the settings page's rows.
///
/// The page is the one function loading both [`GIF_ACTION`] and [`EMOJI_ACTION`]. Each row
/// reads its setting's default, when the account holds none, through a small helper calling the
/// setting's getter, a few calls before loading its action id; the emoji row comes after the GIF
/// row. The sticker row reads the sticker getter itself: the one sticker-shaped callee of the
/// page.
pub fn getters(ix: &Index<'_>) -> Found<Getters> {
    let Isa::X86_64 { .. } = ix.isa else {
        return Err("the animation settings are patched on x86-64 only".into());
    };
    let page = ix.literal(EMOJI_ACTION).one("the animated emoji row")?;
    let gif_site = action_site(ix, &page, GIF_ACTION)?;
    let emoji_site = action_site(ix, &page, EMOJI_ACTION)?;
    if gif_site > emoji_site {
        return Err("the GIF row comes after the emoji row".into());
    }
    let gifs = row_getter(ix, &page, gif_site, page.start)?;
    let emoji = row_getter(ix, &page, emoji_site, gif_site)?;
    if gifs == emoji {
        return Err(format!("the GIF and emoji rows read one getter {gifs:#x}"));
    }
    let mut stickers = page
        .calls()
        .into_iter()
        .filter(|&callee| {
            ix.func(callee)
                .is_ok_and(|g| getter_kind(ix, &g) == Some(Getter::Stickers))
        })
        .collect::<Vec<_>>();
    stickers.sort_unstable();
    stickers.dedup();
    let stickers = crate::one("the sticker setting getter", &stickers)?;
    Ok(Getters {
        emoji,
        gifs,
        stickers,
    })
}

/// The render context's "the window is focused" read (see the module doc), as an address.
///
/// The context builder is the one function calling two of the functions that read all three
/// settings (the snapshot of the values, and what changed since the last frame). Of its callees,
/// the focus read is the small one loading a global that exactly one other function loads, and
/// that function, the observer's write, calls it.
pub fn focus_read(ix: &Index<'_>, getters: &Getters) -> Found<usize> {
    let callers = |at: usize| -> Found<Vec<usize>> {
        let mut out = ix
            .func(at)?
            .callers()
            .iter()
            .map(|f| f.start)
            .collect::<Vec<_>>();
        out.sort_unstable();
        out.dedup();
        Ok(out)
    };
    let gifs = callers(getters.gifs)?;
    let stickers = callers(getters.stickers)?;
    let readers = callers(getters.emoji)?
        .into_iter()
        .filter(|at| gifs.contains(at) && stickers.contains(at))
        .collect::<Vec<_>>();
    let mut builders = readers
        .iter()
        .map(|&at| callers(at))
        .collect::<Found<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    builders.sort_unstable();
    let mut twice = builders
        .windows(2)
        .filter(|pair| pair[0] == pair[1])
        .map(|pair| pair[0])
        .collect::<Vec<_>>();
    twice.dedup();
    let builder = ix.func(crate::one("the render context builder", &twice)?)?;
    let mut reads = Vec::new();
    for callee in builder.calls() {
        let Ok(func) = ix.func(callee) else { continue };
        if func.size() > FLAG_MAX {
            continue;
        }
        for global in loaded_globals(&func) {
            let loaders = ix
                .loaders(global..global + 1)
                .iter()
                .map(|f| f.start)
                .filter(|&start| start != func.start)
                .collect::<Vec<_>>();
            let [writer] = loaders[..] else { continue };
            if ix
                .func(writer)
                .is_ok_and(|w| w.calls().contains(&func.start))
            {
                reads.push(func.start);
            }
        }
    }
    reads.sort_unstable();
    reads.dedup();
    crate::one("the window focus read", &reads)
}

/// The addresses `func` takes with `lea` (or loads from), in order.
fn loaded_globals(func: &Func<'_>) -> Vec<usize> {
    func.steps()
        .into_iter()
        .filter_map(|step| match step.op {
            Op::Addr { target, .. } | Op::Global { target, .. } => Some(target),
            _ => None,
        })
        .collect()
}

/// The patch making `func` answer at once with `answer`, refused when a branch of it lands in the
/// bytes it replaces.
fn entry_patch(ix: &Index<'_>, func: usize, answer: &[u8; 4]) -> Found<CodePatch> {
    let steps = ix.func(func)?.steps();
    let inside = steps.iter().any(|step| match step.op {
        Op::Branch(target) | Op::Jump(target) => (func + 1..func + answer.len()).contains(&target),
        _ => false,
    });
    if inside {
        return Err(format!(
            "a branch of {func:#x} lands in its first {} bytes",
            answer.len()
        ));
    }
    CodePatch::at(ix, func, answer)
}

/// The `animate_emoji` getter answering true.
pub fn emoji_patch(ix: &Index<'_>) -> Found<CodePatch> {
    entry_patch(ix, getters(ix)?.emoji, &ANSWER_TRUE)
}

/// The `gif_auto_play` getter answering true.
pub fn gif_patch(ix: &Index<'_>) -> Found<CodePatch> {
    entry_patch(ix, getters(ix)?.gifs, &ANSWER_TRUE)
}

/// The `animate_stickers` getter answering 0, "always animate".
pub fn sticker_patch(ix: &Index<'_>) -> Found<CodePatch> {
    entry_patch(ix, getters(ix)?.stickers, &ANSWER_ALWAYS)
}

/// The render context's focus read answering true.
pub fn focus_patch(ix: &Index<'_>) -> Found<CodePatch> {
    let getters = getters(ix)?;
    entry_patch(ix, focus_read(ix, &getters)?, &ANSWER_TRUE)
}
