//! PlainFolderIcon (task P.67): a collapsed server folder shows a folder picture instead of the
//! small icons of its first four servers.
//!
//! The client draws a collapsed folder's icons with one function, `grid(out, id, color, guilds:
//! *const Arc<Guild>, count, badge, slide: f32, usize, usize, [name: &str,] cx) -> out`
//! (`phoecord_sigs::locate::folder_icon`, structural, ported from Sunbird). It walks
//! `guilds[..count].iter().take(4)` and pushes one image layer per server onto a `BlobMask` of
//! its own, 19 px each at 4 or 25 px in the 48 px folder, with `BlobMask::layer`. Its `out` is
//! not that mask but the finished element it makes from it (with the badge), so the detour
//! cannot call the grid and push onto what it returns (the first version of this plugin did, and
//! crashed Discord 2.0.101321 at start: `out` is no mask).
//!
//! The detour of the grid only marks its thread as inside it. The detour of `layer` then takes
//! over the grid's own pushes: it drops the first server's layer (the client's `drop_in_place`
//! of its `ImageSource`) and pushes the client's folder picture ([`ICON`], an asset path
//! `ImageSource::from(&str)` reads), [`SIZE`] px in the middle, in its place; the other servers'
//! layers are dropped. A server without an icon of its own
//! takes a text fallback the grid pushes through no `layer`, so the detour of the grid's icon
//! resolver answers every server inside the grid with the picture's source. The folder's background, colour and mention badge are the grid's own.
//!
//! Not checked live: how the picture looks (an image layer draws the SVG in its own colours, not
//! the folder's) and the folder's look while it opens (`slide`). Off until
//! `[plugins.plain_folder_icon] enabled = true`. Read when the client starts: a change needs a
//! client restart.

use phoecord_transport::config::Config;

/// The plugin's table in `config.toml`.
pub const ID: &str = "plain_folder_icon";

/// The client's folder picture, an asset of the client (0.1.0.2498 holds it).
pub const ICON: &str = "icons/Folder.svg";

/// A collapsed folder's side in pixels: two 19 px icons with 4 px around and 2 px between them.
pub const FOLDER: u16 = 48;

/// The picture's side in pixels.
pub const SIZE: u16 = 24;

/// How many `u16` fields a layer has after its source (`phoecord_sigs::locate::folder_icon`).
pub const FIELDS: usize = 9;

/// Whether the user switched it on.
pub fn wanted(cfg: &Config) -> bool {
    cfg.is_enabled(ID)
}

/// The fields of the picture's layer: its kind (`image`, the kind the client gives its server
/// icons), four corner radii of 0, its offset and its size, centred in the folder.
pub fn fields(image: u16) -> [u16; FIELDS] {
    let at = (FOLDER - SIZE) / 2;
    [image, 0, 0, 0, 0, at, at, SIZE, SIZE]
}

/// Writes `fields` as little-endian `u16`s into `layer` from byte `at`. `false` (and nothing
/// written) when they do not fit.
pub fn write_fields(layer: &mut [u8], at: usize, fields: [u16; FIELDS]) -> bool {
    let Some(end) = at.checked_add(2 * FIELDS) else {
        return false;
    };
    let Some(slot) = layer.get_mut(at..end) else {
        return false;
    };
    for (pair, field) in slot.as_chunks_mut::<2>().0.iter_mut().zip(fields) {
        *pair = field.to_le_bytes();
    }
    true
}

/// What the detour needs to know of the grid and its layers, from the locator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// The `BlobMask`'s size, which the original writes and `layer` reads.
    pub mask_size: usize,
    /// The bytes of a layer `layer` reads.
    pub layer_size: usize,
    /// Where a layer's fields start (its kind).
    pub fields: usize,
    /// The kind of an image layer.
    pub image: u16,
    /// Whether the grid takes the badge's name as a `&str` before `cx` (Discord 2.0.x).
    pub takes_name: bool,
}

/// The largest mask the detour has room for (`phoecord_sigs::locate::folder_icon::MASK_SIZES`).
pub const MASK_MAX: usize = 0x1E0;
/// The largest layer the detour has room for (`phoecord_sigs::locate::folder_icon::LAYER_BYTES`).
pub const LAYER_MAX: usize = 0x40;
/// The size of the `ImageSource` that starts a layer.
pub const SOURCE_BYTES: usize = 0x20;

impl Layout {
    /// Why the detour cannot draw with this layout, if it cannot: a buffer too small or fields
    /// past the layer.
    pub fn unfit(&self) -> Option<String> {
        if self.mask_size == 0 || self.mask_size > MASK_MAX {
            return Some(format!(
                "a mask of {:#x} bytes, not up to {MASK_MAX:#x}",
                self.mask_size
            ));
        }
        if self.layer_size > LAYER_MAX || self.fields < SOURCE_BYTES {
            return Some(format!(
                "a layer of {:#x} bytes with fields at {:#x}",
                self.layer_size, self.fields
            ));
        }
        if self.fields + 2 * FIELDS > self.layer_size {
            return Some(format!(
                "fields at {:#x} past a {:#x} byte layer",
                self.fields, self.layer_size
            ));
        }
        None
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::{Fns, prepare};

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::{ICON, LAYER_MAX, Layout, fields, write_fields};
    use crate::hook::{HookError, HookSet};
    use std::cell::Cell;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// `grid(out, id, color, guilds, count, badge, slide, usize, usize, cx) -> out`, Win64 (the
    /// slide takes its own stack slot).
    type GridFn = unsafe extern "C" fn(
        *mut u8,
        *const u8,
        *const u8,
        *const u8,
        usize,
        *const u8,
        f32,
        usize,
        usize,
        *mut u8,
    ) -> *mut u8;
    /// The same with the badge's name, `name: &str`, before `cx` (Discord 2.0.x).
    type GridNamedFn = unsafe extern "C" fn(
        *mut u8,
        *const u8,
        *const u8,
        *const u8,
        usize,
        *const u8,
        f32,
        usize,
        usize,
        *const u8,
        usize,
        *mut u8,
    ) -> *mut u8;
    /// `BlobMask::layer(out, self: &mut BlobMask, layer: &Layer) -> out`, moving `self` and the
    /// layer into `out`.
    type LayerFn = unsafe extern "C" fn(*mut u8, *mut u8, *const u8) -> *mut u8;
    /// The grid's resolver of a server's icon, `(out: &mut ImageSource, icon, size: f32, usize) ->
    /// out` (the float takes `xmm2`, as the client's own does).
    type IconFn = unsafe extern "C" fn(*mut u8, *const u8, f32, usize) -> *mut u8;
    /// `<ImageSource as From<&str>>::from(out, ptr, len) -> out`.
    type SourceFn = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;
    /// `drop_in_place::<ImageSource>(source)`.
    type DropFn = unsafe extern "C" fn(*mut u8);

    /// The client's functions the detours call, as addresses in this process.
    #[derive(Clone, Copy, Debug)]
    pub struct Fns {
        /// `BlobMask::layer`, which is detoured too.
        pub layer: usize,
        pub source: usize,
        pub drop_source: usize,
        /// The resolver of a server's icon, which is detoured too.
        pub icon_source: usize,
    }

    enum Original {
        Plain(GridFn),
        Named(GridNamedFn),
    }

    struct State {
        original: Original,
        layer: LayerFn,
        icon: IconFn,
        source: SourceFn,
        drop_source: DropFn,
        layout: Layout,
    }

    static STATE: OnceLock<State> = OnceLock::new();

    /// "Not inside the grid".
    const OUTSIDE: u32 = u32::MAX;

    thread_local! {
        /// How many layers the grid being drawn on this thread has pushed so far.
        static PUSHED: Cell<u32> = const { Cell::new(OUTSIDE) };
    }

    /// Which first lines were logged (see [`said`]).
    static SAID: [AtomicBool; 6] = [const { AtomicBool::new(false) }; 6];

    /// Logs `line` the first time for `which`: 0 the grid ran, 1 `layer` ran inside the grid, 2
    /// `layer` ran outside it, 3 the grid ended (with how many layers it pushed), 4 and 5 the icon resolver outside and inside the
    /// grid. The first live
    /// run (2.0.101321) showed the stock icons with no line to say which of these did not
    /// happen.
    fn said(which: usize, line: impl FnOnce() -> String) {
        if !SAID[which].swap(true, Ordering::AcqRel) {
            crate::log::Logger::from_env().log(&format!("plain_folder_icon: {}", line()));
        }
    }

    /// A buffer with the alignment the client's values have.
    #[repr(C, align(16))]
    struct Buf<const N: usize>([u8; N]);

    /// Prepares PlainFolderIcon's detours over the grid at `target` and `BlobMask::layer`.
    ///
    /// The grid returns a finished element, not the mask it builds inside, so the picture cannot
    /// be pushed onto its result. The detour of the grid only marks the thread as inside it; the
    /// detour of `layer` then drops each server's layer the grid pushes and pushes the picture
    /// instead of the first.
    ///
    /// # Safety
    /// `target` and `fns` must be the folder grid, `BlobMask::layer`, `ImageSource::from` and the
    /// drop of an `ImageSource` the structural locator found in this image, and `layout` what it
    /// read for them, checked for Win64 (ten arguments, or twelve with the name).
    pub unsafe fn prepare(
        set: &mut HookSet,
        target: usize,
        fns: Fns,
        layout: Layout,
    ) -> Result<(), HookError> {
        let detour = if layout.takes_name {
            grid_named as GridNamedFn as *const ()
        } else {
            grid as GridFn as *const ()
        };
        // SAFETY: forwarded from the caller's contract; the detour has the signature and ABI of
        // the function it replaces, picked by `takes_name`.
        let hook = unsafe { set.add(target as *const (), detour) }?;
        // SAFETY: as above, for `BlobMask::layer`.
        let layer_hook =
            unsafe { set.add(fns.layer as *const (), layer_detour as LayerFn as *const ()) }?;
        // SAFETY: as above, for the resolver of a server's icon.
        let icon_hook = unsafe {
            set.add(
                fns.icon_source as *const (),
                icon_detour as IconFn as *const (),
            )
        }?;
        // SAFETY: the trampolines run the originals with their signatures; `source` and
        // `drop_source` are the client's functions of these signatures (the caller's contract).
        let state = unsafe {
            State {
                original: if layout.takes_name {
                    Original::Named(std::mem::transmute::<*const (), GridNamedFn>(
                        hook.original(),
                    ))
                } else {
                    Original::Plain(std::mem::transmute::<*const (), GridFn>(hook.original()))
                },
                layer: std::mem::transmute::<*const (), LayerFn>(layer_hook.original()),
                icon: std::mem::transmute::<*const (), IconFn>(icon_hook.original()),
                source: std::mem::transmute::<usize, SourceFn>(fns.source),
                drop_source: std::mem::transmute::<usize, DropFn>(fns.drop_source),
                layout,
            }
        };
        // A second `prepare` keeps the first state: the hook set holds one detour per target.
        let _ = STATE.set(state);
        Ok(())
    }

    /// Runs the grid with the thread marked as inside it, and puts the mark back as it was.
    fn inside<R>(count: usize, slide: f32, run: impl FnOnce() -> R) -> R {
        said(0, || {
            format!("the grid ran ({count} servers, slide {slide})")
        });
        let before = PUSHED.replace(0);
        let result = run();
        let pushed = PUSHED.replace(before);
        said(3, || format!("the grid pushed {pushed} layers"));
        result
    }

    /// The detour where the grid takes ten arguments.
    #[allow(clippy::too_many_arguments)]
    unsafe extern "C" fn grid(
        out: *mut u8,
        id: *const u8,
        color: *const u8,
        guilds: *const u8,
        count: usize,
        badge: *const u8,
        slide: f32,
        a: usize,
        b: usize,
        cx: *mut u8,
    ) -> *mut u8 {
        let Some(state) = STATE.get() else {
            // Not reachable: the detour is installed after the state is set. Without the
            // original there is nothing to call, so the slot is handed back as it is.
            return out;
        };
        let Original::Plain(original) = state.original else {
            return out;
        };
        // SAFETY: the original with the client's own arguments.
        inside(count, slide, || unsafe {
            original(out, id, color, guilds, count, badge, slide, a, b, cx)
        })
    }

    /// The detour where the grid also takes the badge's name (Discord 2.0.x).
    #[allow(clippy::too_many_arguments)]
    unsafe extern "C" fn grid_named(
        out: *mut u8,
        id: *const u8,
        color: *const u8,
        guilds: *const u8,
        count: usize,
        badge: *const u8,
        slide: f32,
        a: usize,
        b: usize,
        name: *const u8,
        name_len: usize,
        cx: *mut u8,
    ) -> *mut u8 {
        let Some(state) = STATE.get() else {
            return out;
        };
        let Original::Named(original) = state.original else {
            return out;
        };
        // SAFETY: as in `grid`.
        inside(count, slide, || unsafe {
            original(
                out, id, color, guilds, count, badge, slide, a, b, name, name_len, cx,
            )
        })
    }

    /// The detour of the resolver of a server's icon. Outside the folder grid it is the client's
    /// own. Inside, every server gets the folder picture's source: a server without an icon
    /// would take the grid's text fallback, which pushes no `layer` (a test account's servers
    /// have none), and the grid then pushes a layer for it that `layer_detour` takes over.
    unsafe extern "C" fn icon_detour(
        out: *mut u8,
        icon: *const u8,
        size: f32,
        extra: usize,
    ) -> *mut u8 {
        let Some(state) = STATE.get() else {
            return out;
        };
        if PUSHED.get() == OUTSIDE {
            said(4, || "the icon resolver ran outside the grid".to_string());
            // SAFETY: the client's own call.
            return unsafe { (state.icon)(out, icon, size, extra) };
        }
        said(5, || "the icon resolver ran inside the grid".to_string());
        // SAFETY: `source` writes an `ImageSource` (0x20 bytes) into the slot the grid reads
        // its resolved icon from, for the asset path, a `&'static str`; the grid moves it into
        // a layer. The original's own source is not made, so there is nothing of it to drop (its
        // arguments are borrowed).
        unsafe { (state.source)(out, ICON.as_ptr(), ICON.len()) }
    }

    /// The detour of `BlobMask::layer`. Outside the folder grid it is the client's own. Inside,
    /// the grid pushes one layer per server: the first is dropped and the folder picture pushed
    /// in its place, and the others are dropped and not pushed (`self` moves into `out` as it
    /// is), so the mask holds the picture alone.
    unsafe extern "C" fn layer_detour(out: *mut u8, this: *mut u8, layer: *const u8) -> *mut u8 {
        let Some(state) = STATE.get() else {
            return out;
        };
        let pushed = PUSHED.get();
        if pushed == OUTSIDE {
            said(2, || "layer ran outside the grid".to_string());
            // SAFETY: the client's own call.
            return unsafe { (state.layer)(out, this, layer) };
        }
        said(1, || "layer ran inside the grid".to_string());
        PUSHED.set(pushed.saturating_add(1).min(OUTSIDE - 1));
        // SAFETY: `layer` is the layer the grid moves into this call, which owns it: the push it
        // would have made moves it into the mask, so dropping it here is the only release.
        unsafe { (state.drop_source)(layer.cast_mut()) };
        if pushed > 0 {
            // SAFETY: the original moves the mask's `mask_size` bytes from `this` to `out`.
            unsafe { std::ptr::copy_nonoverlapping(this, out, state.layout.mask_size) };
            return out;
        }
        let l = state.layout;
        let mut ours = Buf([0u8; LAYER_MAX]);
        if !write_fields(&mut ours.0[..l.layer_size], l.fields, fields(l.image)) {
            // Not reachable: `prepare`'s caller checked the layout (`Layout::unfit`).
            // SAFETY: as above.
            unsafe { std::ptr::copy_nonoverlapping(this, out, l.mask_size) };
            return out;
        }
        // SAFETY: `source` writes an `ImageSource` (0x20 bytes, the layer's start) for the
        // asset path, a `&'static str`; the original takes the layer, moved, into the mask.
        unsafe {
            (state.source)(ours.0.as_mut_ptr(), ICON.as_ptr(), ICON.len());
            (state.layer)(out, this, ours.0.as_ptr())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_is_centred_in_the_folder_as_an_image_layer() {
        assert_eq!(fields(1), [1, 0, 0, 0, 0, 12, 12, 24, 24]);
    }

    #[test]
    fn fields_are_written_little_endian_where_they_fit() {
        let mut layer = [0xAAu8; 0x38];
        assert!(write_fields(&mut layer, 0x20, fields(1)));
        assert_eq!(&layer[0x20..0x22], &[1, 0]);
        assert_eq!(&layer[0x2A..0x2E], &[12, 0, 12, 0]);
        assert_eq!(&layer[0x2E..0x32], &[24, 0, 24, 0]);
        assert_eq!(layer[0x1F], 0xAA);
        assert_eq!(layer[0x32], 0xAA);
        assert!(!write_fields(&mut layer, 0x30, fields(1)));
        assert!(!write_fields(&mut layer, usize::MAX, fields(1)));
    }

    #[test]
    fn only_layouts_with_room_are_taken() {
        let ok = Layout {
            mask_size: 0x1B8,
            layer_size: 0x38,
            fields: 0x20,
            image: 1,
            takes_name: false,
        };
        assert_eq!(ok.unfit(), None);
        assert!(
            Layout {
                mask_size: 0x200,
                ..ok
            }
            .unfit()
            .is_some()
        );
        assert!(
            Layout {
                layer_size: 0x48,
                ..ok
            }
            .unfit()
            .is_some()
        );
        assert!(Layout { fields: 0x2C, ..ok }.unfit().is_some());
        assert!(Layout { fields: 0x10, ..ok }.unfit().is_some());
    }

    #[test]
    fn off_by_default() {
        assert!(!wanted(&Config::default()));
    }
}
