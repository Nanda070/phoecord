//! The overlay's hook (task 2.3.21): after `DiscordApp`'s render, show what [`Overlay`] holds,
//! through the view-render wrap of 2.3.10.
//!
//! The loader registers the hook with [`WrapClient`] ([`register`]): when there is something to
//! show, it puts the root view's element and PhoeCord's under one new `div`
//! ([`Builders::append_empty_div`], the wrap the surfaces share).
//!
//! **Nothing shows yet.** PhoeCord's element is an empty `div` (**TODO(2.3.21)**: no text element
//! is located), and nothing gives the overlay anything: until the cards can be drawn,
//! `Host::notify` stays with desktop notifications, and the root view is left as the client made
//! it. Also open: a dismiss button that calls [`Overlay::dismiss`], where the child is laid out,
//! and how to ask for another render. Not run on Phoenix (2.5.1).

use crate::found::View;
use crate::hooks::abi::Memory;
use crate::hooks::element::Builders;
use crate::hooks::guard::LogFn;
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::ui::overlay::{Overlay, OverlayView};
use phoecord_i18n::Localizer;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

/// What the hook asks of the running client, on its UI thread during the root view's render.
pub trait OverlayClient: Send + Sync + 'static {
    /// Draws `view` on top of the element the client's render wrote into [`RenderCall::out`].
    fn draw(&self, call: &RenderCall, view: &OverlayView);
    /// Asks the client to render the root view again at `at`, when a toast leaves.
    fn render_at(&self, call: &RenderCall, at: Instant);
}

/// The [`ViewHook`] of [`View::App`].
pub struct OverlayHook<C> {
    overlay: Arc<Mutex<Overlay>>,
    tr: Localizer,
    client: C,
}

impl<C: OverlayClient> OverlayHook<C> {
    pub fn new(overlay: Arc<Mutex<Overlay>>, tr: Localizer, client: C) -> OverlayHook<C> {
        OverlayHook {
            overlay,
            tr,
            client,
        }
    }
}

impl<C: OverlayClient> ViewHook for OverlayHook<C> {
    fn after(&self, call: &RenderCall) {
        // The lock ends with this block: drawing never holds up a plugin that adds a toast.
        let (view, next) = {
            let mut overlay = self.overlay.lock().unwrap_or_else(PoisonError::into_inner);
            let view = overlay.view(Instant::now(), &self.tr);
            (view, overlay.next_change())
        };
        if !view.is_empty() {
            self.client.draw(call, &view);
        }
        if let Some(at) = next {
            self.client.render_at(call, at);
        }
    }
}

/// The running client: its builders put an element of PhoeCord's next to the root view's.
pub struct WrapClient<M> {
    builders: Builders,
    memory: M,
    log: LogFn,
    refused: AtomicBool,
}

impl<M: Memory + Send + Sync + 'static> WrapClient<M> {
    /// # Safety
    /// `builders` are the running client's, and every [`RenderCall`] this client is given comes
    /// from the view-render wrap, after the render, on the client's UI thread.
    pub unsafe fn new(builders: Builders, memory: M, log: LogFn) -> WrapClient<M> {
        WrapClient {
            builders,
            memory,
            log,
            refused: AtomicBool::new(false),
        }
    }
}

impl<M: Memory + Send + Sync + 'static> OverlayClient for WrapClient<M> {
    fn draw(&self, call: &RenderCall, _: &OverlayView) {
        // TODO(2.3.21): build the cards of the view. Until a text element is located, PhoeCord's
        // element is the empty `div` that the wrap adds.
        // SAFETY: the contract of `new`: `call` is the root view's render that just returned.
        let wrapped = unsafe { self.builders.append_empty_div(&self.memory, call.out) };
        if let Err(e) = wrapped
            && !self.refused.swap(true, Ordering::Relaxed)
        {
            (self.log)(&format!("overlay: the root view is left as it is ({e:?})"));
        }
    }

    fn render_at(&self, _: &RenderCall, _: Instant) {
        // TODO(2.3.21): how to ask the client for another render is not known.
    }
}

/// The loader's registration (`view_surfaces` in `entry.rs`): an empty overlay in the language
/// `lang`, over `client`.
pub fn register<M: Memory + Send + Sync + 'static>(
    hooks: &mut ViewHooks,
    lang: &str,
    client: WrapClient<M>,
) {
    add(hooks, Arc::default(), Localizer::new(lang), client);
}

/// Registers the hook for every render of the root view.
pub fn add<C: OverlayClient>(
    hooks: &mut ViewHooks,
    overlay: Arc<Mutex<Overlay>>,
    tr: Localizer,
    client: C,
) {
    hooks.add(View::App, OverlayHook::new(overlay, tr, client));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element::stand_in::{BUILDERS, assert_wrapped, take};
    use crate::ui::overlay::TOAST_LIFETIME;

    /// A stand-in client that writes down what it was asked to do.
    #[derive(Clone, Default)]
    struct Window {
        drawn: Arc<Mutex<Vec<(usize, OverlayView)>>>,
        wakes: Arc<Mutex<Vec<Instant>>>,
        /// Set to check that the overlay is free while the client works.
        overlay: Option<Arc<Mutex<Overlay>>>,
    }

    impl Window {
        fn check_free(&self) {
            if let Some(overlay) = &self.overlay {
                assert!(overlay.try_lock().is_ok(), "the overlay is locked");
            }
        }
    }

    impl OverlayClient for Window {
        fn draw(&self, call: &RenderCall, view: &OverlayView) {
            self.check_free();
            self.drawn.lock().unwrap().push((call.out, view.clone()));
        }

        fn render_at(&self, _: &RenderCall, at: Instant) {
            self.check_free();
            self.wakes.lock().unwrap().push(at);
        }
    }

    fn call() -> RenderCall {
        RenderCall {
            view: View::App,
            out: 0x10,
            window: 0x20,
            state: 0x30,
            cx: 0x40,
        }
    }

    fn setup() -> (Arc<Mutex<Overlay>>, Window, OverlayHook<Window>) {
        let overlay = Arc::new(Mutex::new(Overlay::default()));
        let window = Window {
            overlay: Some(overlay.clone()),
            ..Window::default()
        };
        let hook = OverlayHook::new(overlay.clone(), Localizer::new("en"), window.clone());
        (overlay, window, hook)
    }

    #[test]
    fn it_registers_on_the_root_view_only() {
        let (overlay, window, _) = setup();
        let mut hooks = ViewHooks::new();
        add(&mut hooks, overlay, Localizer::new("en"), window);
        assert_eq!(hooks.views(), [View::App]);
    }

    /// The log lines, and a `LogFn` that adds to them.
    fn journal() -> (Arc<Mutex<Vec<String>>>, LogFn) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let into = lines.clone();
        let log: LogFn = Arc::new(move |line: &str| into.lock().unwrap().push(line.into()));
        (lines, log)
    }

    /// Reads the test's own memory.
    struct Direct;

    impl Memory for Direct {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            // SAFETY: the tests pass addresses of their own live buffers.
            unsafe {
                std::ptr::copy_nonoverlapping(addr as *const u8, buf.as_mut_ptr(), buf.len());
            }
            true
        }
    }

    /// The hook over the real wrap, with stand-ins for the client's builders.
    struct Wrapping {
        overlay: Arc<Mutex<Overlay>>,
        lines: Arc<Mutex<Vec<String>>>,
        hook: OverlayHook<WrapClient<Direct>>,
    }

    fn wrapping() -> Wrapping {
        let overlay = Arc::new(Mutex::new(Overlay::default()));
        let (lines, log) = journal();
        // SAFETY: the builders are stand-ins and every `out` below is a live buffer.
        let client = unsafe { WrapClient::new(BUILDERS, Direct, log) };
        let hook = OverlayHook::new(overlay.clone(), Localizer::new("en"), client);
        Wrapping {
            overlay,
            lines,
            hook,
        }
    }

    /// A render of the root view that left `out`.
    fn call_on(out: &mut [u64; 4]) -> RenderCall {
        RenderCall {
            out: std::ptr::from_mut(out) as usize,
            ..call()
        }
    }

    #[test]
    fn the_loaders_registration_is_on_the_root_view() {
        let mut hooks = ViewHooks::new();
        // SAFETY: nothing is rendered; the builders are stand-ins.
        let client = unsafe { WrapClient::new(BUILDERS, Direct, journal().1) };
        register(&mut hooks, "ru", client);
        assert_eq!(hooks.views(), [View::App]);
    }

    #[test]
    fn with_something_to_show_the_root_element_is_wrapped() {
        let w = wrapping();
        let original = [0x10, 0x20, 0x30, 0];
        let mut out = original;
        let call = call_on(&mut out);
        take();
        w.hook.after(&call);
        assert!(take().is_empty(), "an empty overlay changes nothing");

        w.overlay.lock().unwrap().toast("Quest done", "");
        w.hook.after(&call);
        assert_wrapped(&take(), call.out, original);
        assert!(w.lines.lock().unwrap().is_empty());
    }

    #[test]
    fn an_output_that_is_not_an_element_is_logged_once() {
        let w = wrapping();
        w.overlay.lock().unwrap().set_features_off(1);
        let mut out = [0u64; 4];
        let call = call_on(&mut out);
        take();
        w.hook.after(&call);
        w.hook.after(&call);
        assert_eq!(out, [0; 4]);
        assert!(take().is_empty(), "no client function is called");
        assert_eq!(w.lines.lock().unwrap().len(), 1);
    }

    #[test]
    fn an_empty_overlay_leaves_the_client_alone() {
        let (_, window, hook) = setup();
        hook.before(&call());
        hook.after(&call());
        assert!(window.drawn.lock().unwrap().is_empty());
        assert!(window.wakes.lock().unwrap().is_empty());
    }

    #[test]
    fn cards_are_drawn_after_the_render_and_the_next_one_is_asked_for() {
        let (overlay, window, hook) = setup();
        overlay.lock().unwrap().toast("Quest done", "");
        hook.before(&call());
        assert!(
            window.drawn.lock().unwrap().is_empty(),
            "nothing in `out` yet"
        );
        let earliest = Instant::now() + TOAST_LIFETIME;
        hook.after(&call());
        let latest = Instant::now() + TOAST_LIFETIME;
        let drawn = window.drawn.lock().unwrap();
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].0, 0x10);
        assert_eq!(drawn[0].1.cards[0].title, "Quest done");
        let wakes = window.wakes.lock().unwrap();
        assert_eq!(wakes.len(), 1);
        assert!(earliest <= wakes[0] && wakes[0] <= latest);
    }

    #[test]
    fn a_notice_alone_is_drawn_and_asks_for_no_later_render() {
        let (overlay, window, hook) = setup();
        overlay.lock().unwrap().set_features_off(1);
        hook.after(&call());
        assert_eq!(window.drawn.lock().unwrap().len(), 1);
        assert!(window.wakes.lock().unwrap().is_empty());
    }
}
