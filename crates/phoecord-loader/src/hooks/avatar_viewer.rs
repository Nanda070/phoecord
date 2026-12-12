//! ViewIcons' copy and save of an avatar opened in the client's media viewer (P.1).
//!
//! Ported from Sunbird's `view-icons` plugin and its `avatar_viewer` runtime part
//! (github.com/sunbird-tools/sunbird, EUPL-1.2, reused under its GPL-3.0 compatibility clause;
//! author acasamit).
//!
//! The client builds the `ViewerStart` an avatar opens with copying and saving turned off and
//! the viewer's options hidden, where an attachment has them on. One function builds it
//! (`phoecord_sigs::locate::media_viewer`, structural: `fn(out: &mut ViewerStart, url, len,
//! animated, options) -> out`, the return slot first). The detour calls the original, and once
//! it has returned turns the flags the locator read around: the start's `hide_media_options`
//! off, the one item's `can_copy_image` and `can_save` on. The viewer's own menu and buttons
//! then offer what they do for an attachment, and saving goes through the client's own save
//! (the Downloads folder), as PhoeCord adds no path of its own.
//!
//! Off until `[plugins.view_icons] enabled = true`; read when the client starts, so a change
//! needs a client restart. Any miss (the locator, the hook) is a line in `loader.log` and
//! leaves the client's viewer as it is.

use phoecord_transport::config::Config;

/// The plugin whose switch turns this on.
pub const ID: &str = "view_icons";

/// Whether the user switched ViewIcons on.
pub fn wanted(cfg: &Config) -> bool {
    cfg.is_enabled(ID)
}

/// Where `ViewerStart` and its item keep what the hook changes, from the locator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// Where `ViewerStart` keeps the pointer to its items.
    pub items: isize,
    /// `ViewerStart::hide_media_options`.
    pub hide_options: isize,
    /// `ViewerItem::can_copy_image`.
    pub copy: isize,
    /// `ViewerItem::can_save`.
    pub save: isize,
}

/// Shows the viewer's options and lets the avatar be copied and saved.
///
/// # Safety
///
/// `start` must be a live `ViewerStart` laid out as `layout` says: a byte at `hide_options`,
/// and at `items` the pointer of the `Vec` holding its one item (null while it has none), which
/// has bytes at `copy` and `save`. All of it must be writable.
pub unsafe fn open_up(start: *mut u8, layout: Layout) {
    // SAFETY: the caller's contract. The flags are `bool`s, so 0 and 1 are valid values, and
    // the items pointer is read unaligned in case the field is not word aligned.
    unsafe {
        start.offset(layout.hide_options).write(0);
        let item = start
            .offset(layout.items)
            .cast::<*mut u8>()
            .read_unaligned();
        if !item.is_null() {
            item.offset(layout.copy).write(1);
            item.offset(layout.save).write(1);
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::prepare;

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::{Layout, open_up};
    use crate::hook::{HookError, HookSet};
    use std::sync::OnceLock;

    /// `build(out, url, len, animated, options) -> out`, Win64. The small arguments ride in
    /// whole registers or stack slots, so they pass through as words.
    type BuildFn = unsafe extern "C" fn(*mut u8, usize, usize, usize, usize) -> *mut u8;

    struct State {
        original: BuildFn,
        layout: Layout,
    }

    static STATE: OnceLock<State> = OnceLock::new();

    /// Prepares the detour over the avatar viewer's builder at `target`.
    ///
    /// # Safety
    /// `target` must be the builder the structural locator found in this image, and `layout`
    /// what it read for the `ViewerStart` it builds.
    pub unsafe fn prepare(
        set: &mut HookSet,
        target: usize,
        layout: Layout,
    ) -> Result<(), HookError> {
        // SAFETY: forwarded from the caller's contract; `build` has the signature and ABI of the
        // function it replaces.
        let hook = unsafe { set.add(target as *const (), build as BuildFn as *const ()) }?;
        // SAFETY: the trampoline runs the original with its signature.
        let original = unsafe { std::mem::transmute::<*const (), BuildFn>(hook.original()) };
        // A second `prepare` keeps the first state: the hook set holds one detour per target.
        let _ = STATE.set(State { original, layout });
        Ok(())
    }

    /// The detour: the original, then the flags turned around (see the module docs).
    unsafe extern "C" fn build(
        out: *mut u8,
        url: usize,
        len: usize,
        animated: usize,
        options: usize,
    ) -> *mut u8 {
        let Some(state) = STATE.get() else {
            // Not reachable: the detour is installed after the state is set. Without the
            // original there is nothing to call, so no start.
            return std::ptr::null_mut();
        };
        // SAFETY: the original with the client's own arguments.
        let returned = unsafe { (state.original)(out, url, len, animated, options) };
        if !returned.is_null() {
            // SAFETY: `returned` is the `ViewerStart` the builder just wrote into `out`, whose
            // one item it allocated, at the offsets the locator read from the builder's stores.
            unsafe { open_up(returned, state.layout) };
        }
        returned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: Layout = Layout {
        items: 0x10,
        hide_options: 0x31,
        copy: 0x21,
        save: 0x22,
    };

    /// A `ViewerStart` whose items pointer holds `item`, and every flag as the client builds an
    /// avatar's: options hidden, nothing copied or saved.
    fn start(item: *mut u8) -> Vec<u8> {
        let mut start = vec![0u8; 0x40];
        start[0x10..0x18].copy_from_slice(&(item as usize).to_ne_bytes());
        start[0x31] = 1;
        start
    }

    #[test]
    fn avatars_get_the_options_copy_and_save() {
        let mut item = vec![0u8; 0x30];
        item[0x20] = 1; // `can_zoom` stays
        let mut start = start(item.as_mut_ptr());
        // SAFETY: `start` and `item` are writable buffers laid out as `LAYOUT` says.
        unsafe { open_up(start.as_mut_ptr(), LAYOUT) };
        assert_eq!(start[0x31], 0, "the options are shown");
        assert_eq!(item[0x20], 1, "the byte before the flags is not touched");
        assert_eq!(item[0x21], 1, "copy is on");
        assert_eq!(item[0x22], 1, "save is on");
        assert_eq!(item[0x23], 0, "the byte after the flags is not touched");
    }

    #[test]
    fn no_item_still_shows_the_options_and_writes_nowhere_else() {
        let mut start = start(std::ptr::null_mut());
        let before = start.clone();
        // SAFETY: as above, with no item.
        unsafe { open_up(start.as_mut_ptr(), LAYOUT) };
        assert_eq!(start[0x31], 0);
        start[0x31] = 1;
        assert_eq!(start, before, "only the options flag changed");
    }

    #[test]
    fn off_by_default() {
        assert!(!wanted(&Config::default()));
    }

    #[test]
    fn on_when_the_plugin_is_enabled() {
        let mut cfg = Config::default();
        cfg.set_enabled(ID, true).unwrap();
        assert!(wanted(&cfg));
    }
}
