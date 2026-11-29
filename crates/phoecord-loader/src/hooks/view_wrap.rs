//! The generic view-render wrap (task 2.3.10): run PhoeCord code around a Phoenix view's
//! `Render::render`, keyed by [`View`].
//!
//! A surface implements [`ViewHook`] and adds it to a [`ViewHooks`] registry:
//!
//! ```
//! use phoecord_loader::found::View;
//! use phoecord_loader::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
//!
//! struct MySurface;
//! impl ViewHook for MySurface {
//!     fn after(&self, call: &RenderCall) {
//!         // The client's render has run: `call.out` holds what it returned.
//!         let _ = call.out;
//!     }
//! }
//!
//! let mut hooks = ViewHooks::new();
//! hooks.add(View::MemberRow, MySurface);
//! assert_eq!(hooks.views(), [View::MemberRow]);
//! ```
//!
//! Every view's render takes the same four arguments (private recon notes, UI pass of
//! 2026-11-27): the output, the window, the view and the app context; [`RenderCall`] has them.
//!
//! **Appending a child** is the callback's job, in [`ViewHook::after`]: what a render writes into
//! `out` can differ per view type, and the wrap neither reads nor changes it. The notes do not
//! record it per view, so there is no shared append helper.

use crate::found::View;
use std::sync::Arc;

/// One call of a hooked render, as the client made it. The addresses are valid only until the
/// callback returns, on the client's UI thread; read them through
/// [`Memory`](crate::hooks::abi::Memory), which fails instead of faulting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderCall {
    /// The view being rendered.
    pub view: View,
    /// Where render returns its element. Not yet written in [`ViewHook::before`].
    pub out: usize,
    /// `&mut Window`.
    pub window: usize,
    /// The view itself: render's `&mut self`.
    pub state: usize,
    /// `&mut App`.
    pub cx: usize,
}

/// Code a surface runs around one view's render. Both run on the client's UI thread on every
/// redraw: be quick, and never block.
///
/// A panic in either is caught and logged, and turns off every callback of that view for the rest
/// of the run; the client's render runs and returns as without PhoeCord. A panic cannot undo what
/// the callback already wrote, and a bad memory write is not a panic: it crashes the client.
pub trait ViewHook: Send + Sync + 'static {
    /// Before the client's render.
    fn before(&self, _call: &RenderCall) {}
    /// After the client's render wrote [`RenderCall::out`].
    fn after(&self, _call: &RenderCall) {}
}

/// The callbacks of every surface, by view. Several surfaces may hook one view; their callbacks
/// run in the order they were added.
#[derive(Default)]
pub struct ViewHooks {
    list: Vec<(View, Arc<dyn ViewHook>)>,
}

impl ViewHooks {
    pub fn new() -> ViewHooks {
        ViewHooks::default()
    }

    /// Runs `hook` around every render of `view`.
    pub fn add(&mut self, view: View, hook: impl ViewHook) {
        self.list.push((view, Arc::new(hook)));
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The views with a callback, each once, in the order first added.
    pub fn views(&self) -> Vec<View> {
        let mut views = Vec::new();
        for (view, _) in &self.list {
            if !views.contains(view) {
                views.push(*view);
            }
        }
        views
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Nothing;
    impl ViewHook for Nothing {}

    #[test]
    fn the_registry_names_each_hooked_view_once() {
        let mut hooks = ViewHooks::new();
        assert!(hooks.is_empty());
        hooks.add(View::MemberRow, Nothing);
        hooks.add(View::Composer, Nothing);
        hooks.add(View::MemberRow, Nothing);
        assert!(!hooks.is_empty());
        assert_eq!(hooks.views(), [View::MemberRow, View::Composer]);
    }
}
