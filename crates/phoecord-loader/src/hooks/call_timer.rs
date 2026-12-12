//! The call timer (task 2.3.16; Vencord: CallTimer): after `PanelView`'s render, while you are in
//! a voice call, how long you have been in it ([`crate::ui::call_timer`]), pinned over the
//! panel's flow ([`Builders::compose`]), as a line above the account row, under the voice panel.
//!
//! The time is drawn as pieces of fixed strings ([`crate::ui::call_timer::pieces`]) in a flex row
//! ([`Builders::block`]), because a text element's string is never freed. Without the style
//! layout the pieces would stack, so then nothing is drawn.
//!
//! It moves once a second without a render per frame: each render asks for the next one only
//! when the previous request has come due ([`Frames::request_in`], to the next whole second),
//! and the frames in between cost only a small callback. Without the frame functions the time
//! only moves when the panel is drawn for some other reason.

use crate::hooks::abi::Memory;
use crate::hooks::account::PANEL_INSET;
use crate::hooks::element::{
    Block, Builders, Child, Composed, ElementError, Placement, holds_element,
};
use crate::hooks::frames::{Frames, has_come, now_ms};
use crate::hooks::guard::LogFn;
use crate::hooks::hover_card::{self, Card};
use crate::hooks::style::{Align, Direction, Hsla, Length, Style};
use crate::hooks::view_wrap::{RenderCall, ViewHook};
use crate::ui::call_timer::{Format, pieces};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::time::Duration;

/// The hover group of the card on a voice user's row.
pub const CARD_GROUP: &str = "phoecord-call-card";

/// The card sits inside the row, at its right edge.
const CARD_AT: Placement = Placement {
    top: 4.0,
    right: 8.0,
    from_bottom: false,
    from_left: false,
};

fn card_style() -> Style {
    Style {
        flex: Some(Direction::Row),
        align: Some(Align::Center),
        height: Some(Length::Px(20.0)),
        padding: Some(crate::hooks::style::Edges::xy(6.0, 0.0)),
        background: Some(Hsla::rgb(0x11_12_14, 1.0)),
        radius: Some(4.0),
        text_size: Some(12.0),
        text_color: Some(Hsla::rgb(0xdb_de_e1, 1.0)),
        ..Style::default()
    }
}

/// The hover card of a voice user (task P.25): over the row's element at `out`, while it is
/// hovered, how long that user has been in the channel. Called by
/// [`crate::hooks::voice_user_card`].
///
/// # Safety
/// As [`hover_card::show`].
pub unsafe fn user_card(
    builders: &Builders,
    mem: &dyn Memory,
    out: usize,
    elapsed: Duration,
    format: Format,
) -> Result<bool, ElementError> {
    let children: Vec<Child> = pieces(elapsed.as_secs(), format)
        .into_iter()
        .map(Child::Text)
        .collect();
    let card = Card {
        group: CARD_GROUP,
        style: card_style(),
        children: &children,
        at: CARD_AT,
    };
    // SAFETY: forwarded from the caller's contract.
    unsafe { hover_card::show(builders, mem, out, &card) }
}

/// How long you have been in a call; `None` when you are in none.
pub trait Elapsed: Send + Sync + 'static {
    fn elapsed(&self) -> Option<Duration>;
}

impl<F: Fn() -> Option<Duration> + Send + Sync + 'static> Elapsed for F {
    fn elapsed(&self) -> Option<Duration> {
        self()
    }
}

/// The surface.
pub struct CallTimerHook<M, E> {
    memory: M,
    builders: Builders,
    frames: Option<Frames>,
    elapsed: E,
    format: Format,
    log: LogFn,
    off: AtomicBool,
    unasked: AtomicBool,
    /// When the next frame is due ([`now_ms`]); 0 when none is pending.
    due: AtomicU32,
    /// What the panel's last render was logged as: 0 nothing yet, 1 no call, 2 the row.
    logged: AtomicU8,
}

impl<M: Memory + Send + Sync + 'static, E: Elapsed> CallTimerHook<M, E> {
    /// # Safety
    /// `builders` (with text, styling and layout) and `frames` must be the client's own
    /// functions, and the hook registered only on `PanelView`'s render in that client.
    pub unsafe fn new(
        memory: M,
        builders: Builders,
        frames: Option<Frames>,
        elapsed: E,
        format: Format,
        log: LogFn,
    ) -> CallTimerHook<M, E> {
        CallTimerHook {
            memory,
            builders,
            frames,
            elapsed,
            format,
            log,
            off: AtomicBool::new(false),
            unasked: AtomicBool::new(false),
            due: AtomicU32::new(0),
            logged: AtomicU8::new(0),
        }
    }

    /// Turns the surface off for the rest of the run, saying why the first time.
    fn turn_off(&self, why: &str) {
        if !self.off.swap(true, Ordering::AcqRel) {
            (self.log)(&format!("call timer: off ({why})"));
        }
    }
}

/// Where the time goes: a line in the panel's own flow, above the account row and so right under
/// the voice panel's buttons ([`Builders::compose`]'s `above`). It used to be pinned at fixed
/// pixels from the panel's bottom-left corner, which hit the "Voice Connected" line on one
/// screen and sat in an odd place over other text on another (Luna, 1.0.1, Phoenix Stable
/// 2.0.101321): the voice panel's height is not a constant. In flow, the line takes its own
/// room, so it can never lie over a text; the panel only grows by the line's height.
const ROW_HEIGHT: f32 = 20.0;

/// The row: the pieces side by side, small and quiet, only as wide as they are.
fn row_style() -> Style {
    Style {
        flex: Some(Direction::Row),
        align: Some(Align::Center),
        height: Some(Length::Px(ROW_HEIGHT)),
        padding: Some(crate::hooks::style::Edges::xy(PANEL_INSET + 4.0, 0.0)),
        text_size: Some(12.0),
        text_color: Some(Hsla::rgb(0xb5_ba_c1, 1.0)),
        ..Style::default()
    }
}

impl<M: Memory + Send + Sync + 'static, E: Elapsed> ViewHook for CallTimerHook<M, E> {
    fn after(&self, call: &RenderCall) {
        if self.off.load(Ordering::Acquire) {
            return;
        }
        let Some(elapsed) = self.elapsed.elapsed() else {
            self.note(1, "call timer: panel drawn, no call known");
            // The client does not draw the panel again when the news of a join arrives, so it
            // is asked to look once a second.
            self.ask_for_next_second(call, Duration::ZERO);
            return;
        };
        // Checked before anything is built: an element made for nothing would never be dropped.
        if !holds_element(&self.memory, call.out) {
            self.turn_off("the render's output is not an element");
            return;
        }
        let children: Vec<Child> = pieces(elapsed.as_secs(), self.format)
            .into_iter()
            .map(Child::Text)
            .collect();
        let block = Block {
            style: row_style(),
            children: &children,
            ..Block::default()
        };
        // SAFETY: `new`'s contract: the functions are the client's own, and this runs from the
        // wrap of `PanelView`'s render, right after it, on the UI thread. The row is used once,
        // right here.
        let drawn = unsafe {
            match self.builders.block(&block) {
                Ok(built) if built.styled => {
                    let above = [built.element];
                    self.builders.compose(
                        &self.memory,
                        call.out,
                        &Composed {
                            above: &above,
                            ..Composed::default()
                        },
                    )
                }
                Ok(_) => {
                    self.turn_off("the style layout is not in this client");
                    return;
                }
                Err(e) => Err(e),
            }
        };
        match drawn {
            Ok(true) => {}
            Ok(false) => {
                self.turn_off("the row cannot be pinned in this client");
                return;
            }
            Err(e) => {
                self.turn_off(&format!("nothing added: {e:?}"));
                return;
            }
        }
        self.note(2, "call timer: panel drawn with the call's row");
        self.ask_for_next_second(call, elapsed);
    }
}

impl<M: Memory + Send + Sync + 'static, E: Elapsed> CallTimerHook<M, E> {
    /// Logs `line` when the render changes from what was logged last.
    fn note(&self, what: u8, line: &str) {
        if self.logged.swap(what, Ordering::AcqRel) != what {
            (self.log)(line);
        }
    }

    /// Asks for this view to be rendered at the next whole second of the call, unless a request
    /// made earlier has not come due yet (renders for other reasons must not pile requests up).
    fn ask_for_next_second(&self, call: &RenderCall, elapsed: Duration) {
        let Some(frames) = &self.frames else {
            return;
        };
        let now = now_ms();
        let due = self.due.load(Ordering::Acquire);
        if due != 0 && !has_come(now, due) {
            return;
        }
        let wait = Duration::from_millis(1000 - u64::from(elapsed.subsec_millis()));
        // 0 means "none pending", so a deadline that lands on it is moved by a millisecond.
        let deadline = now.wrapping_add(wait.as_millis() as u32).max(1);
        // SAFETY: the window and context of the render that is running now.
        match unsafe { frames.request_in(&self.memory, call.window, call.cx, wait) } {
            Ok(()) => self.due.store(deadline, Ordering::Release),
            Err(e) => {
                if !self.unasked.swap(true, Ordering::AcqRel) {
                    (self.log)(&format!("call timer: no next frame ({e:?})"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::View;
    use crate::hooks::element::stand_in;
    use std::sync::{Arc, Mutex};

    struct Out(usize);

    impl Memory for Out {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let word = addr
                .checked_sub(self.0)
                .filter(|off| *off < 32 && off % 8 == 0)
                .map(|off| [0x11u64, 0x22, 0x33, 0][off / 8]);
            match word {
                Some(w) if buf.len() == 8 => {
                    buf.copy_from_slice(&w.to_le_bytes());
                    true
                }
                _ => false,
            }
        }
    }

    fn hook(
        out: usize,
        builders: Builders,
        secs: Option<u64>,
    ) -> (CallTimerHook<Out, impl Elapsed>, Arc<Mutex<Vec<String>>>) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let log: LogFn = Arc::new(move |line: &str| sink.lock().unwrap().push(line.into()));
        // SAFETY: the builders are the stand-ins; nothing is registered in a client.
        let hook = unsafe {
            CallTimerHook::new(
                Out(out),
                builders,
                None,
                move || secs.map(Duration::from_secs),
                Format::Stopwatch,
                log,
            )
        };
        (hook, lines)
    }

    fn call(out: usize) -> RenderCall {
        RenderCall {
            view: View::AccountPanel,
            out,
            state: 0x10,
            window: 0x20,
            cx: 0x40,
        }
    }

    fn texts() -> Vec<String> {
        stand_in::take()
            .into_iter()
            .filter_map(|c| match c {
                stand_in::Call::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn in_a_call_the_time_is_drawn_as_pieces() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (hook, lines) = hook(at, stand_in::BUILDERS, Some(3600 + 62));
        stand_in::take();
        stand_in::take_looks();
        hook.after(&call(at));
        assert_eq!(texts(), ["1", ":", "01", ":", "02"]);
        // In the panel's own flow: nothing is pinned at pixels, so nothing lies over a text.
        assert!(
            stand_in::take_looks()
                .iter()
                .all(|l| l.layout.position != crate::hooks::element::ABSOLUTE)
        );
        assert_ne!(out, [0x11, 0x22, 0x33, 0]);
        assert_eq!(
            *lines.lock().unwrap(),
            ["call timer: panel drawn with the call's row"]
        );
    }

    #[test]
    fn a_voice_users_card_shows_their_time_only_while_hovered() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        stand_in::take();
        stand_in::take_looks();
        // SAFETY: the stand-in builders over this test's buffer.
        let drawn = unsafe {
            user_card(
                &stand_in::BUILDERS,
                &Out(at),
                at,
                Duration::from_secs(65),
                Format::Stopwatch,
            )
        };
        assert_eq!(drawn, Ok(true));
        assert_eq!(texts(), ["01", ":", "05"]);
        assert!(
            stand_in::take_looks()
                .iter()
                .any(|l| l.group_hover == Some((CARD_GROUP.to_string(), Some(1.0))))
        );
    }

    #[test]
    fn outside_a_call_nothing_is_built() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (hook, lines) = hook(at, stand_in::BUILDERS, None);
        stand_in::take();
        hook.after(&call(at));
        hook.after(&call(at));
        assert!(stand_in::take().is_empty());
        assert_eq!(out, [0x11, 0x22, 0x33, 0]);
        assert_eq!(
            *lines.lock().unwrap(),
            ["call timer: panel drawn, no call known"]
        );
    }

    #[test]
    fn without_the_style_layout_the_pieces_would_stack_so_nothing_is_drawn() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let plain = Builders {
            layout: false,
            ..stand_in::BUILDERS
        };
        let (hook, lines) = hook(at, plain, Some(5));
        hook.after(&call(at));
        hook.after(&call(at));
        assert_eq!(out, [0x11, 0x22, 0x33, 0]);
        assert_eq!(lines.lock().unwrap().len(), 1);
    }

    #[test]
    fn an_output_that_is_no_element_turns_the_surface_off_before_building() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (hook, lines) = hook(at, stand_in::BUILDERS, Some(5));
        stand_in::take();
        hook.after(&call(0xdead_0000));
        hook.after(&call(at));
        assert!(stand_in::take().is_empty());
        assert_eq!(lines.lock().unwrap().len(), 1);
    }
}
