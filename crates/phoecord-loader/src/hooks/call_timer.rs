//! The call timer on the account panel (task 2.3.16; Vencord: CallTimer): after `PanelView`'s
//! render, while you are in a voice call, a row with how long you have been in it
//! ([`crate::ui::call_timer`]), and a request for one more frame
//! ([`crate::hooks::frames::Frames`]) so that it moves once a second.
//!
//! The time is drawn as pieces of fixed strings ([`crate::ui::call_timer::pieces`]) in a flex row
//! ([`Builders::block`]), because a text element's string is never freed. Without the style
//! layout the pieces would stack, so then nothing is drawn; without the frame functions the time
//! only moves when the panel is drawn for some other reason. **Not run on Phoenix** (2.5.1): where
//! the row lands under the panel, and that the frames keep coming while the call lasts and stop
//! when it ends.

use crate::hooks::abi::Memory;
use crate::hooks::element::{Block, Builders, Child, holds_element};
use crate::hooks::frames::Frames;
use crate::hooks::guard::LogFn;
use crate::hooks::style::{Direction, Edges, Hsla, Style};
use crate::hooks::view_wrap::{RenderCall, ViewHook};
use crate::ui::call_timer::{Format, pieces};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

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
        }
    }

    /// Turns the surface off for the rest of the run, saying why the first time.
    fn turn_off(&self, why: &str) {
        if !self.off.swap(true, Ordering::AcqRel) {
            (self.log)(&format!("call timer: off ({why})"));
        }
    }
}

/// The row: the pieces side by side, small and quiet.
fn row_style() -> Style {
    Style {
        flex: Some(Direction::Row),
        padding: Some(Edges::xy(8.0, 2.0)),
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
                    self.builders
                        .append(&self.memory, call.out, &[built.element])
                }
                Ok(_) => {
                    self.turn_off("the style layout is not in this client");
                    return;
                }
                Err(e) => Err(e),
            }
        };
        if let Err(e) = drawn {
            self.turn_off(&format!("nothing added: {e:?}"));
            return;
        }
        if let Some(frames) = &self.frames {
            // SAFETY: the window and context of the render that is running now.
            if let Err(e) = unsafe { frames.request(&self.memory, call.window, call.cx) }
                && !self.unasked.swap(true, Ordering::AcqRel)
            {
                (self.log)(&format!("call timer: no next frame ({e:?})"));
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
    fn in_a_call_the_time_goes_under_the_panel_as_pieces() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (hook, lines) = hook(at, stand_in::BUILDERS, Some(3600 + 62));
        stand_in::take();
        hook.after(&call(at));
        assert_eq!(texts(), ["1", ":", "01", ":", "02"]);
        assert_ne!(out, [0x11, 0x22, 0x33, 0]);
        assert!(lines.lock().unwrap().is_empty());
    }

    #[test]
    fn outside_a_call_nothing_is_built() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (hook, lines) = hook(at, stand_in::BUILDERS, None);
        stand_in::take();
        hook.after(&call(at));
        assert!(stand_in::take().is_empty());
        assert_eq!(out, [0x11, 0x22, 0x33, 0]);
        assert!(lines.lock().unwrap().is_empty());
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
