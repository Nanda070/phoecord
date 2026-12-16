//! The author's name in a message's header on Discord 2.0.x, where the header is a tree of the
//! client's UI nodes built while `MessageRow` renders, not a GPUI element the row hook can find
//! a name leaf in ([`super::header_name`]): IrcColors' colour (P.35), UserMessagesPronouns'
//! pronouns (P.10) and the header marks (UserVoiceShow's speaker, MessageLatency's clock).
//!
//! On Stable 2.0.101321 the row's element holds no name when its render returns: the header is
//! made of nodes (`DisplayName` under a `leyline::gpui_backend::Claimed` in the element ID dump of
//! 2026-12-16, next to the role icon and the time) that become elements only when the client lays
//! the row out. The row hook's element walk then found nothing ("a row with pronouns had no name
//! to put them after", live 2026-12-16), and IrcColors coloured nothing.
//!
//! So this is Sunbird's way (`runtime-desktop/src/headers.rs`, EUPL-1.2, reused under its GPL-3.0
//! compatibility clause; the locators are `phoecord_sigs::locate::header`, already ported):
//!
//! - the name's colour: the name producer takes it as its fourth argument, an `Option<Hsla>` by
//!   pointer ([`NameColor`]); a detour on the producer passes a pointer to IrcColors' colour
//!   instead, for the message the row is rendering;
//! - what goes after the name: each header row adds the name with one `child_node(row, name)`
//!   call (`call rel32`, one per display mode); that call is pointed at a detour which makes it,
//!   then appends PhoeCord's text nodes to the row it returns, with the client's own node
//!   functions, as the member list's marks are ([`super::member_nodes`], live since 2026-12-10).
//!
//! Nothing is wrapped, moved or written into an element: the client builds its nodes and lays
//! them out itself, so nothing here can hand GPUI an element it never prepaints (the
//! `must call prepaint before paint` crash of 2026-12-16, RUNBOOK §2a).
//!
//! Which message: the row hook ([`super::row_ui`]) says which one it renders ([`enter`] before
//! the client's render, [`leave`] after), as Sunbird's row detour does, on that thread. A header
//! built with no row rendering on the thread gets nothing, and is logged once.

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

/// The name calls or the producers are hooked: the row hook leaves the header to this module.
static ON: AtomicBool = AtomicBool::new(false);

/// The hooks are in ([`prepare`] succeeded and the set was installed).
pub fn set_on() {
    ON.store(true, Ordering::Release);
}

/// Whether the header is decorated here, not by the row hook's element walk.
pub fn on() -> bool {
    ON.load(Ordering::Acquire)
}

/// The longest text a node holds inline: what is appended is cut to it.
pub const INLINE: usize = 23;

/// Discord's muted text, `0xRRGGBBAA`: the pronouns' colour.
pub const MUTED: u32 = 0x949B_A4FF;

/// The 24 bytes of the client's node text (a `SmolStr` held inline: its length, then the bytes),
/// which owns nothing, so the client's drop of it frees nothing. Text longer than [`INLINE`]
/// bytes is cut at a character boundary.
pub fn inline_text(text: &str) -> [u8; 24] {
    let mut end = text.len().min(INLINE);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut raw = [0u8; 24];
    raw[0] = end as u8;
    raw[1..=end].copy_from_slice(&text.as_bytes()[..end]);
    raw
}

/// One text after the name, in `color` (`0xRRGGBBAA`) or the header's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    pub color: Option<u32>,
    /// UserMessagesPronouns' pronouns.
    pub pronouns: bool,
}

/// What one message's header gets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decor {
    /// IrcColors' colour for the name, `0xRRGGBB`.
    pub tint: Option<u32>,
    /// What goes after the name, in order.
    pub pieces: Vec<Piece>,
}

impl Decor {
    pub fn is_empty(&self) -> bool {
        self.tint.is_none() && self.pieces.is_empty()
    }
}

/// The pieces after the name: the marks (`text`, `0xRRGGBB`) each after a space, then
/// "• pronouns" in the muted colour, as the GPUI header had them.
pub fn pieces<'a>(
    marks: impl IntoIterator<Item = (&'a str, u32)>,
    pronouns: Option<&str>,
) -> Vec<Piece> {
    let mut out: Vec<Piece> = marks
        .into_iter()
        .filter(|(text, _)| !text.trim().is_empty())
        .map(|(text, rgb)| Piece {
            text: format!(" {text}"),
            color: Some(((rgb & 0x00FF_FFFF) << 8) | 0xFF),
            pronouns: false,
        })
        .collect();
    if let Some(p) = pronouns.map(str::trim).filter(|p| !p.is_empty()) {
        out.push(Piece {
            text: format!(" • {p}"),
            color: Some(MUTED),
            pronouns: true,
        });
    }
    out
}

/// `Some(Hsla)` as the name producers take the name's colour: a `u32` tag (`1`), then the
/// colour as four `f32`s.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NameColor {
    pub tag: u32,
    pub hsla: [f32; 4],
}

impl NameColor {
    /// `0xRRGGBB`, opaque.
    pub fn rgb(rgb: u32) -> NameColor {
        let c = super::style::Hsla::rgb(rgb, 1.0);
        NameColor {
            tag: 1,
            hsla: [c.h, c.s, c.l, c.a],
        }
    }
}

/// What a row's render did to its header, once the render returned ([`leave`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Done {
    /// The message.
    pub id: u64,
    /// Pieces went after the name.
    pub appended: bool,
    /// The pronouns were among them.
    pub pronouns: bool,
    /// The name was given IrcColors' colour.
    pub tinted: bool,
}

/// The row rendering on this thread.
struct Frame {
    done: Done,
    /// Asked for at the first header call of the render.
    decor: Option<Decor>,
}

thread_local! {
    /// The rows rendering on this thread, innermost last.
    static FRAMES: RefCell<Vec<Frame>> = const { RefCell::new(Vec::new()) };
}

/// The row of message `id` starts rendering on this thread (`0`: a row whose message is not
/// known, which gets nothing).
pub fn enter(id: u64) {
    FRAMES.with(|f| {
        f.borrow_mut().push(Frame {
            done: Done {
                id,
                ..Done::default()
            },
            decor: None,
        })
    });
}

/// The row that [`enter`] started has rendered: what its header got (`None` without one).
pub fn leave() -> Option<Done> {
    FRAMES
        .with(|f| f.borrow_mut().pop())
        .map(|frame| frame.done)
}

/// The message the innermost row on this thread renders, if known.
pub fn rendering() -> Option<u64> {
    FRAMES.with(|f| {
        f.borrow()
            .last()
            .map(|frame| frame.done.id)
            .filter(|&id| id != 0)
    })
}

/// The innermost row's decor, asked of `decorate` once per render; `None` with no row rendering.
fn with_decor<R>(
    decorate: &dyn Fn(u64) -> Decor,
    f: impl FnOnce(&mut Done, &mut Decor) -> R,
) -> Option<R> {
    let id = rendering()?;
    // Asked outside the borrow: the plugins' models take their own locks.
    let fresh = FRAMES.with(|frames| {
        frames
            .borrow()
            .last()
            .is_some_and(|frame| frame.decor.is_none())
    });
    let asked = fresh.then(|| decorate(id));
    FRAMES.with(|frames| {
        let mut frames = frames.borrow_mut();
        let frame = frames.last_mut()?;
        if let Some(asked) = asked {
            frame.decor = Some(asked);
        }
        let Frame { done, decor } = frame;
        Some(f(done, decor.get_or_insert_with(Decor::default)))
    })
}

/// The colour the name producer is given in place of `color` for the row rendering on this
/// thread: IrcColors' colour (into `slot`, which outlives the call) or `color` as it was.
pub fn name_color(
    decorate: &dyn Fn(u64) -> Decor,
    color: *const NameColor,
    slot: &mut NameColor,
) -> *const NameColor {
    let tint = with_decor(decorate, |done, decor| {
        let tint = decor.tint?;
        done.tinted = true;
        Some(tint)
    })
    .flatten();
    match tint {
        Some(rgb) => {
            *slot = NameColor::rgb(rgb);
            slot
        }
        None => color,
    }
}

/// The pieces to append after the name now: the innermost row's, the first time its header adds
/// the name (a second name call in the same render, another header, gets none). Empty with no row
/// rendering.
pub fn take_pieces(decorate: &dyn Fn(u64) -> Decor) -> Vec<Piece> {
    with_decor(decorate, |done, decor| {
        if done.appended || decor.pieces.is_empty() {
            return Vec::new();
        }
        done.appended = true;
        done.pronouns = decor.pieces.iter().any(|p| p.pronouns);
        std::mem::take(&mut decor.pieces)
    })
    .unwrap_or_default()
}

/// `child_node(node, child) -> node`.
pub type ChildNodeFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
/// `node_new() -> node`.
pub type NodeNewFn = unsafe extern "C" fn() -> *mut c_void;
/// `text_color(node, rgba) -> node`.
pub type TextColorFn = unsafe extern "C" fn(*mut c_void, u32) -> *mut c_void;
/// `push_text(node, &SmolStr) -> node`, moving the 24 bytes in.
pub type PushTextFn = unsafe extern "C" fn(*mut c_void, *const [u8; 24]) -> *mut c_void;

/// The client's node functions the pieces are drawn with.
#[derive(Clone, Copy, Debug)]
pub struct NodeFns {
    pub child_node: ChildNodeFn,
    pub node_new: NodeNewFn,
    pub text_color: TextColorFn,
    pub push_text: PushTextFn,
}

/// Appends `pieces` to `row` as text nodes; returns the row's handle (null when the client gave
/// none back, which ends the appending).
///
/// # Safety
/// `fns` must be the client's node functions (or stand-ins with their contract), `row` a live
/// node handle, and the call on the thread building the header, while it builds it.
pub unsafe fn append(fns: &NodeFns, mut row: *mut c_void, pieces: &[Piece]) -> *mut c_void {
    for piece in pieces {
        let text = inline_text(&piece.text);
        // SAFETY: the caller's contract; each call takes a live handle and returns one, and
        // `push_text` moves 24 bytes of an inline text that owns nothing.
        unsafe {
            let mut node = (fns.node_new)();
            if node.is_null() {
                break;
            }
            if let Some(rgba) = piece.color {
                node = (fns.text_color)(node, rgba);
                if node.is_null() {
                    break;
                }
            }
            node = (fns.push_text)(node, &raw const text);
            if node.is_null() {
                break;
            }
            let next = (fns.child_node)(row, node);
            if next.is_null() {
                return next;
            }
            row = next;
        }
    }
    row
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::{Decorate, Found, prepare};

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::{ChildNodeFn, Decor, NameColor, NodeFns, append, name_color, take_pieces};
    use crate::hook::{HookError, HookSet};
    use crate::hooks::guard::{Breaker, LogFn};
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

    /// What a message's header gets, from its id.
    pub type Decorate = Box<dyn Fn(u64) -> Decor + Send + Sync>;

    /// The located functions, as absolute addresses.
    #[derive(Clone, Debug)]
    pub struct Found {
        /// The `call rel32`s of `child_node` adding the name.
        pub sites: Vec<usize>,
        pub child_node: usize,
        /// `node_new`, `text_color`, `push_text`; `None`: no pieces, only the colour.
        pub text: Option<[usize; 3]>,
        /// The name producers taking the colour.
        pub producers: Vec<usize>,
    }

    /// The most name calls and producers hooked (Sunbird's `MAX_HEADER_BUILDERS`).
    const SITES: usize = 3;

    /// The producer up to its colour, then the rest of its registers and the stack words its
    /// callers pass, all forwarded untouched: four registers and ten stack words on Windows x64.
    type ProducerFn = unsafe extern "C" fn(
        usize,
        usize,
        usize,
        *const NameColor,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
    ) -> *mut c_void;

    struct State {
        child_node: ChildNodeFn,
        fns: Option<NodeFns>,
        decorate: Decorate,
        log: LogFn,
        breaker: Breaker,
    }

    static STATE: OnceLock<State> = OnceLock::new();
    static PRODUCERS: [AtomicUsize; SITES] = [const { AtomicUsize::new(0) }; SITES];
    static LOGGED: AtomicU32 = AtomicU32::new(0);
    const LOG_APPENDED: u32 = 1;
    const LOG_TINTED: u32 = 2;
    const LOG_NO_ROW: u32 = 4;

    fn once(state: &State, bit: u32, line: impl FnOnce() -> String) {
        if LOGGED.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
            (state.log)(&line());
        }
    }

    /// Prepares the producers' detours in `set` (the caller installs the set) and points every
    /// name call at [`name_detour`]: (name calls pointed, producers prepared).
    ///
    /// # Safety
    /// Every address must be from `phoecord_sigs::table::views::header_nodes` on this image: the
    /// `call rel32`s of `child_node`, the client's node functions with the signatures above, and
    /// the name producers whose fourth argument is the name's colour by pointer.
    pub unsafe fn prepare(
        set: &mut HookSet,
        found: &Found,
        decorate: Decorate,
        log: LogFn,
    ) -> Result<(usize, usize), HookError> {
        if found.sites.len() > SITES || found.producers.len() > SITES {
            return Err(HookError::Detour(format!(
                "{} name calls, {} producers: more than the hook has detours for",
                found.sites.len(),
                found.producers.len()
            )));
        }
        // SAFETY: the caller's contract for each address and signature.
        let state = unsafe {
            State {
                child_node: std::mem::transmute::<usize, ChildNodeFn>(found.child_node),
                fns: found.text.map(|[node_new, text_color, push_text]| NodeFns {
                    child_node: std::mem::transmute::<usize, ChildNodeFn>(found.child_node),
                    node_new: std::mem::transmute::<usize, super::NodeNewFn>(node_new),
                    text_color: std::mem::transmute::<usize, super::TextColorFn>(text_color),
                    push_text: std::mem::transmute::<usize, super::PushTextFn>(push_text),
                }),
                decorate,
                log,
                breaker: Breaker::new("header_nodes"),
            }
        };
        if STATE.set(state).is_err() {
            return Err(HookError::Detour("header nodes already prepared".into()));
        }
        // The producers first: a call pointed elsewhere cannot be taken back here.
        let detours: [usize; SITES] = [
            producer_detour::<0> as *const () as usize,
            producer_detour::<1> as *const () as usize,
            producer_detour::<2> as *const () as usize,
        ];
        let mut producers = 0;
        for ((&producer, detour), original) in found.producers.iter().zip(detours).zip(&PRODUCERS) {
            // SAFETY: the caller's contract: a name producer; the detour forwards every argument
            // register and the stack words its callers pass.
            let hook = unsafe { set.add(producer as *const (), detour as *const ()) }?;
            original.store(hook.original() as usize, Ordering::Release);
            producers += 1;
        }
        let mut pointed = 0;
        if found.text.is_some() {
            for &site in &found.sites {
                // SAFETY: a `call rel32` of the two-argument `child_node` (caller's contract);
                // the detour calls `child_node` itself with both arguments.
                let old = unsafe {
                    crate::hooks::context_menu::redirect_call(
                        site,
                        name_detour as *const () as usize,
                    )
                }?;
                if old != found.child_node {
                    return Err(HookError::Detour(format!(
                        "{site:#x} called {old:#x}, not child_node"
                    )));
                }
                pointed += 1;
            }
        }
        Ok((pointed, producers))
    }

    /// Adds the name to the header row, then the pieces of the message the row renders.
    unsafe extern "C" fn name_detour(row: *mut c_void, name: *mut c_void) -> *mut c_void {
        let Some(state) = STATE.get() else {
            return row;
        };
        // SAFETY: forwards `child_node`'s own arguments.
        let row = unsafe { (state.child_node)(row, name) };
        let Some(fns) = state.fns else {
            return row;
        };
        if row.is_null() {
            return row;
        }
        state.breaker.guard(
            &state.log,
            || row,
            || {
                if super::rendering().is_none() {
                    once(state, LOG_NO_ROW, || {
                        "message header: a name was added with no message row rendering on its thread; nothing goes after it (send this line)".to_owned()
                    });
                    return row;
                }
                let pieces = take_pieces(&*state.decorate);
                if pieces.is_empty() {
                    return row;
                }
                once(state, LOG_APPENDED, || {
                    format!(
                        "message header: first marks after the author's name ({} piece(s), pronouns {})",
                        pieces.len(),
                        pieces.iter().any(|p| p.pronouns)
                    )
                });
                // SAFETY: the client's node functions, on the thread building the header while
                // it builds it; `row` is the handle `child_node` just gave back.
                unsafe { append(&fns, row, &pieces) }
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    unsafe extern "C" fn producer_detour<const P: usize>(
        a0: usize,
        a1: usize,
        a2: usize,
        color: *const NameColor,
        a4: usize,
        a5: usize,
        s0: usize,
        s1: usize,
        s2: usize,
        s3: usize,
        s4: usize,
        s5: usize,
        s6: usize,
        s7: usize,
    ) -> *mut c_void {
        // SAFETY: stored before the hook was enabled, so it is the trampoline.
        let original: ProducerFn =
            unsafe { std::mem::transmute(PRODUCERS[P].load(Ordering::Acquire)) };
        let Some(state) = STATE.get() else {
            // SAFETY: the producer's own arguments, unchanged.
            return unsafe { original(a0, a1, a2, color, a4, a5, s0, s1, s2, s3, s4, s5, s6, s7) };
        };
        // Lives until the producer returns: it reads the colour during the call.
        let mut slot = NameColor {
            tag: 0,
            hsla: [0.0; 4],
        };
        let given = state.breaker.guard(
            &state.log,
            || color,
            || name_color(&*state.decorate, color, &mut slot),
        );
        if !std::ptr::eq(given, color) {
            once(state, LOG_TINTED, || {
                "message header: the author's name coloured (IrcColors)".to_owned()
            });
        }
        // SAFETY: the producer's own arguments, the colour swapped for one of the same layout
        // that outlives the call.
        unsafe { original(a0, a1, a2, given, a4, a5, s0, s1, s2, s3, s4, s5, s6, s7) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn node_text_is_inline_and_cut_at_a_character() {
        let t = inline_text(" • he/him");
        assert_eq!(usize::from(t[0]), " • he/him".len());
        assert_eq!(&t[1..=" • he/him".len()], " • he/him".as_bytes());
        let long = inline_text(&"👑".repeat(6));
        assert_eq!(long[0], 20);
        assert!(std::str::from_utf8(&long[1..21]).is_ok());
    }

    #[test]
    fn marks_go_first_then_the_pronouns_muted() {
        let p = pieces([("🔊", 0x23A55A), ("", 0x123456)], Some(" he/him "));
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].text, " 🔊");
        assert_eq!(p[0].color, Some(0x23A5_5AFF));
        assert!(!p[0].pronouns);
        assert_eq!(p[1].text, " • he/him");
        assert_eq!(p[1].color, Some(MUTED));
        assert!(p[1].pronouns);
        assert!(pieces([], Some("  ")).is_empty());
    }

    #[test]
    fn the_name_colour_is_an_option_hsla_with_its_tag() {
        assert_eq!(std::mem::size_of::<NameColor>(), 20);
        let red = NameColor::rgb(0xFF0000);
        assert_eq!(red.tag, 1);
        assert_eq!(red.hsla, [0.0, 1.0, 0.5, 1.0]);
    }

    fn decor(id: u64) -> Decor {
        match id {
            7 => Decor {
                tint: Some(0x00FF00),
                pieces: pieces([("⏱", 0xFFFFFF)], Some("she/her")),
            },
            8 => Decor {
                tint: Some(0x0000FF),
                pieces: Vec::new(),
            },
            _ => Decor::default(),
        }
    }

    /// A row with no known message, or none rendering, gets nothing; the colour stays the
    /// client's.
    #[test]
    fn nothing_without_a_row_rendering() {
        let client = NameColor::rgb(0x123456);
        let mut slot = NameColor::rgb(0);
        assert!(std::ptr::eq(
            name_color(&decor, &client, &mut slot),
            &client
        ));
        assert!(take_pieces(&decor).is_empty());
        enter(0);
        assert!(std::ptr::eq(
            name_color(&decor, &client, &mut slot),
            &client
        ));
        assert!(take_pieces(&decor).is_empty());
        assert_eq!(leave(), Some(Done::default()));
        assert_eq!(leave(), None);
    }

    /// One render: the colour is swapped, the pieces are given once (a second name call in the
    /// same render gets none), and the row hook learns both after the render.
    #[test]
    fn a_render_colours_the_name_and_appends_once() {
        let asked = RefCell::new(0);
        let decorate = |id| {
            *asked.borrow_mut() += 1;
            decor(id)
        };
        let client = NameColor::rgb(0x123456);
        let mut slot = NameColor::rgb(0);
        enter(7);
        let given = name_color(&decorate, &client, &mut slot);
        assert!(std::ptr::eq(given, &slot));
        assert_eq!(slot, NameColor::rgb(0x00FF00));
        let first = take_pieces(&decorate);
        assert_eq!(first.len(), 2);
        assert!(take_pieces(&decorate).is_empty());
        // The plugins were asked once for the whole render.
        assert_eq!(*asked.borrow(), 1);
        assert_eq!(
            leave(),
            Some(Done {
                id: 7,
                appended: true,
                pronouns: true,
                tinted: true
            })
        );
    }

    /// A row rendered inside another (a reply's preview) has its own frame; the outer one
    /// continues after it.
    #[test]
    fn rows_nest() {
        enter(7);
        enter(8);
        let client = NameColor::rgb(0x123456);
        let mut slot = NameColor::rgb(0);
        name_color(&decor, &client, &mut slot);
        assert_eq!(slot, NameColor::rgb(0x0000FF));
        assert!(take_pieces(&decor).is_empty());
        assert_eq!(
            leave().map(|d| (d.id, d.tinted, d.appended)),
            Some((8, true, false))
        );
        assert_eq!(rendering(), Some(7));
        assert_eq!(take_pieces(&decor).len(), 2);
        assert_eq!(leave().map(|d| d.id), Some(7));
    }

    thread_local! {
        /// What the stand-in node functions were asked: (call, node, text or colour).
        static CALLS: RefCell<Vec<(&'static str, usize, String)>> = const { RefCell::new(Vec::new()) };
        static NEXT: std::cell::Cell<usize> = const { std::cell::Cell::new(0x100) };
    }

    fn note(call: &'static str, node: usize, what: String) {
        CALLS.with(|c| c.borrow_mut().push((call, node, what)));
    }

    unsafe extern "C" fn child_node(row: *mut c_void, child: *mut c_void) -> *mut c_void {
        note("child", row as usize, format!("{:#x}", child as usize));
        // The builder hands the row back as a new handle.
        (row as usize + 1) as *mut c_void
    }
    unsafe extern "C" fn node_new() -> *mut c_void {
        let n = NEXT.with(|n| {
            let v = n.get();
            n.set(v + 0x100);
            v
        });
        note("new", n, String::new());
        n as *mut c_void
    }
    unsafe extern "C" fn text_color(node: *mut c_void, rgba: u32) -> *mut c_void {
        note("color", node as usize, format!("{rgba:08x}"));
        node
    }
    unsafe extern "C" fn push_text(node: *mut c_void, text: *const [u8; 24]) -> *mut c_void {
        // SAFETY: the 24 bytes `append` passes.
        let raw = unsafe { *text };
        let len = usize::from(raw[0]);
        note(
            "text",
            node as usize,
            String::from_utf8_lossy(&raw[1..=len]).into_owned(),
        );
        node
    }

    /// The pieces go after the name as the client's own text nodes, each added to the handle
    /// the last add gave back.
    #[test]
    fn pieces_are_appended_as_the_clients_text_nodes() {
        CALLS.with(|c| c.borrow_mut().clear());
        let fns = NodeFns {
            child_node,
            node_new,
            text_color,
            push_text,
        };
        let p = pieces([("⏱", 0xFFFFFF)], Some("she/her"));
        // SAFETY: stand-ins with the client's contract.
        let row = unsafe { append(&fns, 0x10 as *mut c_void, &p) };
        assert_eq!(row as usize, 0x12);
        let calls = CALLS.with(|c| c.borrow().clone());
        let seen: Vec<(&str, usize, &str)> =
            calls.iter().map(|(c, n, w)| (*c, *n, w.as_str())).collect();
        let first = seen[0].1;
        let second = seen[4].1;
        assert_eq!(
            seen,
            vec![
                ("new", first, ""),
                ("color", first, "ffffffff"),
                ("text", first, " ⏱"),
                ("child", 0x10, &format!("{first:#x}")[..]),
                ("new", second, ""),
                ("color", second, "949ba4ff"),
                ("text", second, " • she/her"),
                ("child", 0x11, &format!("{second:#x}")[..]),
            ]
        );
    }
}
