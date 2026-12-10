//! The message context menu's hook sites (`hooks::context_menu`), from the menu builder
//! [`locate::menu::message_context_menu`] decodes: where the native "Copy Link" entry is appended
//! (PhoeCord's entries go right after it) and the call of the builder whose menu is drawn. Then the
//! user, channel and server menus' append helpers and anchors ([`target_menu_sites`]).

use crate::{
    Found,
    index::{Func, Index, Native, Op, Step, Value, flow::Val},
    locate,
};

/// The id Discord gives the message menu's "Copy Link" entry (`MenuItem::with_id`).
const COPY_LINK: &[u8] = b"copy-link";
/// How many steps past `with_id` the entry's push may come (its icon and colour setters first).
const PUSH_REACH: usize = 24;
/// How many steps past the builder's call its output may be handed on.
const HANDED_ON: usize = 12;

/// Where the message menu is hooked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MessageMenuSites {
    /// The instruction right after the push of "Copy Link" (a return address of the push).
    pub after_anchor: usize,
    /// The `call` of the builder whose output is kept as the menu.
    pub build_call: usize,
}

/// The message menu's sites.
///
/// - The anchor: the push that follows `with_id("copy-link")` in any function loading that id.
///   0.1.0.2498 builds the entry in the builder; 2.0.x in a closure reached through a pointer.
/// - The build call: the builder has two callers on 0.1.0.2498 and 2.0.x alike. One hands the
///   built `Vec` straight on to a conversion (`lea rdx, [out]; call`); the other keeps it, and
///   that one is the menu the client draws (the table's `message_menu_build_call` on 2498).
pub fn message_menu(ix: &Index<'_>) -> Found<MessageMenuSites> {
    let menu = locate::menu::message_context_menu(ix)?;
    Ok(MessageMenuSites {
        after_anchor: after_anchor(ix, &menu)?,
        build_call: build_call(ix, menu.build_fn)?,
    })
}

/// The return address of the push after `with_id("copy-link")`. Discord 2.0.101329 sends most
/// entries through one shared push tail, so this misses there and the loader tells the anchor by
/// its element id instead.
pub fn after_anchor(ix: &Index<'_>, menu: &locate::menu::MessageMenu) -> Found<usize> {
    let (Some(id_ptr), Some(id_len)) = (ix.isa.arg(2), ix.isa.arg(3)) else {
        return Err("ISA has no third and fourth argument registers".to_owned());
    };
    let ids = ix.text(COPY_LINK);
    let mut funcs = ids
        .iter()
        .flat_map(|&hit| ix.loaders(hit..hit + 1))
        .map(|func| func.start)
        .collect::<Vec<_>>();
    funcs.sort_unstable();
    funcs.dedup();
    let mut anchors = Vec::new();
    for start in funcs {
        let steps = ix.func(start)?.flat_steps();
        let regs = locate::regs_of(ix, &steps);
        for (at, step) in steps.iter().enumerate() {
            if !matches!(step.op, Op::Call(callee) if callee == menu.with_id) {
                continue;
            }
            let names_copy_link = matches!(regs[at][usize::from(id_ptr)], Val::Addr(a) if ids.contains(&a))
                && regs[at][usize::from(id_len)] == Val::Imm(COPY_LINK.len() as u64);
            if !names_copy_link {
                continue;
            }
            if let Some(push) = steps[at + 1..]
                .iter()
                .take(PUSH_REACH)
                .find(|next| matches!(next.op, Op::Call(callee) if callee == menu.vec_push))
            {
                anchors.push(push.at + usize::from(push.len));
            }
        }
    }
    anchors.sort_unstable();
    anchors.dedup();
    crate::one("the push after with_id(\"copy-link\")", &anchors)
}

pub fn build_call(ix: &Index<'_>, build: usize) -> Found<usize> {
    let (Some(out), Some(second)) = (ix.isa.arg(0), ix.isa.arg(1)) else {
        return Err("ISA has no argument registers".to_owned());
    };
    let mut sites = ix.call_sites(build);
    sites.sort_unstable();
    sites.dedup();
    let mut kept = Vec::new();
    for &site in &sites {
        let Some(func) = ix.function(site) else {
            continue;
        };
        let steps = func.flat_steps();
        let regs = locate::regs_of(ix, &steps);
        let Some(at) = steps.iter().position(|step| step.at == site) else {
            continue;
        };
        let built = regs[at][usize::from(out)];
        if matches!(built, Val::Unknown) {
            continue;
        }
        let handed_on = steps[at + 1..]
            .iter()
            .enumerate()
            .take(HANDED_ON)
            .any(|(off, step)| {
                matches!(step.op, Op::Call(_)) && regs[at + 1 + off][usize::from(second)] == built
            });
        if !handed_on {
            kept.push(site);
        }
    }
    crate::one(
        &format!(
            "call of the message menu builder that keeps its menu ({} calls)",
            sites.len()
        ),
        &kept,
    )
}
