//! ImageZoom on the client's own media viewer (task 2.3.18): a callback on `Viewer`'s render
//! ([`View::MediaViewer`](crate::found::View::MediaViewer), through the view wrap) that reads the
//! viewer's zoom and pan (and the mouse, where that is known), asks
//! [`Session::step`](crate::ui::image_zoom::Session::step) what to change and writes the zoom
//! back, before the client's render, so the frame shows it.
//!
//! The offsets are per build ([`for_build`]); only 0.1.0.2498 has them, from a live probe of the
//! viewer (`phoecord-recon`, `re-2-3-18-viewer-2498-2026-12-08.md` §1, §6, §7). Two facts are not
//! checked yet, and each is one field of [`ViewerLayout`] to switch on when a probe confirms it:
//! - [`ViewerLayout::window_mouse`]: where the window keeps the mouse (`Window+0x3d58`, two `f32`
//!   in logical px, seen live but not yet read during this render). `None` reads no mouse;
//! - [`ViewerLayout::zoom_writable`]: whether a zoom written from outside is taken by the client
//!   (it might keep a copy, or animate towards a target). `false` writes nothing.
//!
//! With `zoom_writable` off the callback can change nothing, so the loader does not register it
//! ([`wanted`]). What [`crate::ui::image_zoom`] lists as not wired (the wheel, a held button, the
//! lens) stays so here: the callback passes no wheel turn and `held: false`, and a lens asked for
//! is not drawn.

use crate::hooks::guard::LogFn;
use crate::hooks::theme::MemoryWrite;
use crate::hooks::view_wrap::{RenderCall, ViewHook};
use crate::ui::image_zoom::{Decision, Point, Seen, Session, Settings};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Where one build keeps what the callback reads and writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewerLayout {
    /// `Viewer`'s zoom (`f32`, `1.0` fits the picture). Its neighbour `+0x4bc` holds `1.25`,
    /// likely the step; the drag's start and mouse (`+0x4ac`, `+0x4b4`, `NaN` until the first
    /// press) are not read.
    pub zoom: usize,
    /// `Viewer`'s pan (two `f32`, x then y, logical px).
    pub pan: usize,
    /// The mouse in `Window` (two `f32`, logical px), once confirmed during this render.
    pub window_mouse: Option<usize>,
    /// Whether a zoom written into the viewer is known to be taken.
    pub zoom_writable: bool,
}

/// 0.1.0.2498 (live probe, 2026-12-08).
pub const LAYOUT_2498: ViewerLayout = ViewerLayout {
    zoom: 0x4c0,
    pan: 0x490,
    // Probe v7: `Some(0x3d58)` once the mouse is confirmed there during the viewer's render.
    window_mouse: None,
    // Probe v7: `true` once a written zoom is confirmed to take.
    zoom_writable: false,
};

/// The layout of the build `file_version` (`None` for a build nobody read).
pub fn for_build(file_version: Option<&str>) -> Option<ViewerLayout> {
    match file_version? {
        "0.1.0.2498" => Some(LAYOUT_2498),
        _ => None,
    }
}

/// Whether the callback has anything to do on `layout`: today only writing the zoom changes
/// anything (the kept zoom of `saveZoomValues`; the wheel once it has a source).
pub fn wanted(layout: &ViewerLayout) -> bool {
    layout.zoom_writable
}

/// The callback on `Viewer`'s render.
pub struct ViewerZoom<M> {
    mem: M,
    layout: ViewerLayout,
    settings: Settings,
    session: Mutex<Session>,
    /// Cleared by the first refused write: the field is not where the layout says.
    writes: AtomicBool,
    log: LogFn,
}

impl<M: MemoryWrite> ViewerZoom<M> {
    pub fn new(mem: M, layout: ViewerLayout, settings: Settings, log: LogFn) -> ViewerZoom<M> {
        ViewerZoom {
            mem,
            layout,
            settings,
            session: Mutex::new(Session::new()),
            writes: AtomicBool::new(layout.zoom_writable),
            log,
        }
    }

    fn f32_at(&self, addr: usize) -> Option<f32> {
        let mut b = [0u8; 4];
        self.mem.read(addr, &mut b).then(|| f32::from_le_bytes(b))
    }

    fn pair_at(&self, addr: usize) -> Option<(f32, f32)> {
        Some((self.f32_at(addr)?, self.f32_at(addr.checked_add(4)?)?))
    }

    /// What the viewer shows now, `None` when its fields cannot be read.
    pub fn read(&self, call: &RenderCall) -> Option<Seen> {
        let zoom = self.f32_at(call.state.checked_add(self.layout.zoom)?)?;
        let pan = self.pair_at(call.state.checked_add(self.layout.pan)?)?;
        let mouse = self
            .layout
            .window_mouse
            .and_then(|at| self.pair_at(call.window.checked_add(at)?))
            .map(|(x, y)| Point { x, y });
        Some(Seen {
            zoom,
            pan,
            mouse,
            // No event source yet (`ui::image_zoom`, "Not wired yet").
            wheel: None,
            held: false,
        })
    }

    /// Writes what `decision` changes, if writes are on. Returns whether it wrote.
    pub fn apply(&self, call: &RenderCall, decision: &Decision) -> bool {
        if !self.writes.load(Ordering::Acquire) {
            return false;
        }
        let mut wrote = false;
        let mut put = |at: usize, value: f32| {
            let ok = call
                .state
                .checked_add(at)
                .is_some_and(|addr| self.mem.write_u32(addr, value.to_bits()));
            if !ok && self.writes.swap(false, Ordering::AcqRel) {
                (self.log)(&format!(
                    "image zoom: writes off (the viewer's field at +{at:#x} refused a write)"
                ));
            }
            wrote |= ok;
            ok
        };
        if let Some(zoom) = decision.zoom
            && put(self.layout.zoom, zoom)
            && let Some((x, y)) = decision.pan
        {
            let _ = put(self.layout.pan, x) && put(self.layout.pan + 4, y);
        }
        wrote
    }
}

impl<M: MemoryWrite + Send + Sync + 'static> ViewHook for ViewerZoom<M> {
    fn before(&self, call: &RenderCall) {
        let Some(seen) = self.read(call) else {
            return;
        };
        let decision = self.session.lock().unwrap_or_else(|e| e.into_inner()).step(
            &self.settings,
            call.state,
            &seen,
        );
        // `decision.lens` is not drawn: no element of PhoeCord's own over the viewer yet.
        self.apply(call, &decision);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::View;
    use crate::hooks::abi::Memory;
    use std::collections::HashMap;
    use std::sync::Arc;

    /// A stand-in address space: four-byte words by address; a missing word is unreadable, and
    /// a word in `read_only` refuses writes.
    #[derive(Default)]
    struct Words {
        words: Mutex<HashMap<usize, u32>>,
        read_only: Vec<usize>,
    }

    impl Words {
        fn put(&self, addr: usize, value: f32) {
            self.words.lock().unwrap().insert(addr, value.to_bits());
        }
        fn get(&self, addr: usize) -> f32 {
            f32::from_bits(self.words.lock().unwrap()[&addr])
        }
    }

    impl Memory for Words {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let words = self.words.lock().unwrap();
            buf.chunks_mut(4).enumerate().all(|(i, chunk)| {
                words
                    .get(&(addr + i * 4))
                    .map(|w| chunk.copy_from_slice(&w.to_le_bytes()[..chunk.len()]))
                    .is_some()
            })
        }
    }

    impl MemoryWrite for &'static Words {
        fn write_u32(&self, addr: usize, value: u32) -> bool {
            if self.read_only.contains(&addr) {
                return false;
            }
            self.words.lock().unwrap().insert(addr, value);
            true
        }
    }

    impl Memory for &'static Words {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            (**self).read(addr, buf)
        }
    }

    const STATE: usize = 0x10_000;
    const WINDOW: usize = 0x20_000;

    fn call() -> RenderCall {
        RenderCall {
            view: View::MediaViewer,
            out: 0,
            state: STATE,
            window: WINDOW,
            cx: 0,
        }
    }

    /// A viewer at `zoom` and `pan`, the mouse at (400, 300).
    fn viewer(zoom: f32, pan: (f32, f32), read_only: Vec<usize>) -> &'static Words {
        let words = Box::leak(Box::new(Words {
            read_only,
            ..Words::default()
        }));
        words.put(STATE + 0x4c0, zoom);
        words.put(STATE + 0x490, pan.0);
        words.put(STATE + 0x494, pan.1);
        words.put(WINDOW + 0x3d58, 400.0);
        words.put(WINDOW + 0x3d5c, 300.0);
        words
    }

    type Journal = Arc<Mutex<Vec<String>>>;

    fn logger(journal: &Journal) -> LogFn {
        let journal = journal.clone();
        Arc::new(move |line: &str| journal.lock().unwrap().push(line.into()))
    }

    fn hook(
        mem: &'static Words,
        layout: ViewerLayout,
        journal: &Journal,
    ) -> ViewerZoom<&'static Words> {
        ViewerZoom::new(mem, layout, Settings::default(), logger(journal))
    }

    const CONFIRMED: ViewerLayout = ViewerLayout {
        window_mouse: Some(0x3d58),
        zoom_writable: true,
        ..LAYOUT_2498
    };

    #[test]
    fn only_2498_has_a_layout_and_it_is_off_until_the_probe() {
        assert_eq!(for_build(Some("0.1.0.2498")), Some(LAYOUT_2498));
        assert_eq!(for_build(Some("0.1.0.2208")), None);
        assert_eq!(for_build(None), None);
        assert!(!wanted(&LAYOUT_2498), "probe v7 switches it on");
        assert!(wanted(&CONFIRMED));
    }

    #[test]
    fn the_viewer_and_the_mouse_are_read_at_the_layouts_offsets() {
        let journal = Journal::default();
        let mem = viewer(2.5, (10.0, -4.0), Vec::new());
        let seen = hook(mem, CONFIRMED, &journal).read(&call()).unwrap();
        assert_eq!((seen.zoom, seen.pan), (2.5, (10.0, -4.0)));
        assert_eq!(seen.mouse, Some(Point { x: 400.0, y: 300.0 }));
        assert_eq!((seen.wheel, seen.held), (None, false), "not wired");
        // Unconfirmed: no mouse read.
        let seen = hook(mem, LAYOUT_2498, &journal).read(&call()).unwrap();
        assert_eq!(seen.mouse, None);
        // An unreadable field: nothing.
        let empty = Box::leak(Box::default());
        assert_eq!(hook(empty, CONFIRMED, &journal).read(&call()), None);
    }

    #[test]
    fn a_kept_zoom_is_written_before_the_render_only_where_writes_are_confirmed() {
        let journal = Journal::default();
        let mem = viewer(1.0, (0.0, 0.0), Vec::new());
        let zoom = hook(mem, CONFIRMED, &journal);
        // The client's button zooms; a new opening (another viewer) at fit gets it back.
        zoom.before(&call());
        mem.put(STATE + 0x4c0, 2.5);
        zoom.before(&call());
        let other = RenderCall {
            state: STATE + 0x1000,
            ..call()
        };
        mem.put(other.state + 0x4c0, 1.0);
        mem.put(other.state + 0x490, 0.0);
        mem.put(other.state + 0x494, 0.0);
        zoom.before(&other);
        assert_eq!(mem.get(other.state + 0x4c0), 2.5);

        // The same with writes unconfirmed: read, decided, never written.
        let mem = viewer(1.0, (0.0, 0.0), Vec::new());
        let zoom = hook(mem, LAYOUT_2498, &journal);
        let decision = Decision {
            zoom: Some(3.0),
            ..Decision::default()
        };
        assert!(!zoom.apply(&call(), &decision));
        assert_eq!(mem.get(STATE + 0x4c0), 1.0);
        assert!(journal.lock().unwrap().is_empty());
    }

    #[test]
    fn the_pan_goes_with_a_zoom_back_to_fit_and_a_refused_write_turns_writes_off() {
        let journal = Journal::default();
        let mem = viewer(2.0, (30.0, 12.0), Vec::new());
        let zoom = hook(mem, CONFIRMED, &journal);
        let fit = Decision {
            zoom: Some(1.0),
            pan: Some((0.0, 0.0)),
            ..Decision::default()
        };
        assert!(zoom.apply(&call(), &fit));
        assert_eq!(
            (
                mem.get(STATE + 0x4c0),
                mem.get(STATE + 0x490),
                mem.get(STATE + 0x494)
            ),
            (1.0, 0.0, 0.0)
        );

        let mem = viewer(2.0, (30.0, 12.0), vec![STATE + 0x4c0]);
        let zoom = hook(mem, CONFIRMED, &journal);
        assert!(!zoom.apply(&call(), &fit));
        assert_eq!(mem.get(STATE + 0x490), 30.0, "no pan without the zoom");
        let lines = journal.lock().unwrap().clone();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("+0x4c0"), "{lines:?}");
        // Off for the rest of the run, and logged once.
        assert!(!zoom.apply(&call(), &fit));
        assert_eq!(journal.lock().unwrap().len(), 1);
    }
}
