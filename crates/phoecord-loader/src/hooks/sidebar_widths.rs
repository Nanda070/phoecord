//! What Discord sizes the two lists at its left with (`locate::channel::sidebar_widths`):
//! `width()`, the server and channel lists together, `rail()`, the server list, and `save()`,
//! which stores the first in Discord's settings.
//!
//! Two plugins answer for them, alone or together: CollapsibleUI hides either list ([`hide`]), and
//! BetterFolders puts a second column beside the server list ([`widen`]). What Discord saves stays
//! the user's own width.
//!
//! With the second column on screen only the callers around the server list are told it is twice
//! as wide, by the address the call returns to (`locate::server_row::rail_width`): the ones in it
//! size its entries with the same function.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Whether the detours are in: only then can a list be hidden or widened.
static IN: AtomicBool = AtomicBool::new(false);
/// Whether Discord is told that the server list is 0 wide.
static RAIL_GONE: AtomicBool = AtomicBool::new(false);
/// The channel column's width Discord is told (`f32` bits); NaN for its own.
static COLUMN: AtomicU32 = AtomicU32::new(f32::NAN.to_bits());
/// The width of both lists as Discord last had it, without what is hidden (`f32` bits).
static SHOWN: AtomicU32 = AtomicU32::new(0);
/// Whether the server list has a second column.
static WIDE: AtomicBool = AtomicBool::new(false);
/// Whether the server list's box was last made for two columns.
static BOXED_WIDE: AtomicBool = AtomicBool::new(false);

/// Whether the widths can be changed.
pub fn ready() -> bool {
    IN.load(Ordering::Acquire)
}

/// Whether the server list can be given a second column.
pub fn can_widen() -> bool {
    #[cfg(all(native_hooks, target_arch = "x86_64"))]
    return ready() && detours::knows_callers();
    #[cfg(not(all(native_hooks, target_arch = "x86_64")))]
    false
}

/// The width of both lists with nothing hidden.
pub fn shown() -> f32 {
    f32::from_bits(SHOWN.load(Ordering::Relaxed))
}

/// Hides the server list, and gives the channel list the width `column` when there is one.
pub fn hide(rail: bool, column: Option<f32>) {
    RAIL_GONE.store(rail, Ordering::Release);
    COLUMN.store(column.unwrap_or(f32::NAN).to_bits(), Ordering::Release);
}

/// Gives the server list a second column, or takes it away. Whether that changed anything: the
/// window then has to be drawn anew.
pub fn widen(wide: bool) -> bool {
    WIDE.swap(wide, Ordering::AcqRel) != wide
}

/// Whether the server list's box has the room of the second column in this frame.
pub fn boxed_wide() -> bool {
    BOXED_WIDE.load(Ordering::Acquire)
}

/// The server list's own width at 100% zoom, when Discord's function for it is hooked.
#[cfg(all(native_hooks, target_arch = "x86_64"))]
pub fn rail() -> Option<f32> {
    detours::own_rail()
}

#[cfg(all(native_hooks, target_arch = "x86_64"))]
pub use detours::{installed, prepare_configured};

#[cfg(all(native_hooks, target_arch = "x86_64"))]
mod detours {
    use super::{BOXED_WIDE, COLUMN, IN, RAIL_GONE, SHOWN, WIDE};
    use crate::hook::{HookError, HookSet};
    use crate::log::Logger;
    use crate::ui::collapsible_ui::{RAIL, Settings, sidebar_width};
    use phoecord_sigs::locate::channel::SidebarWidths;
    use phoecord_transport::config::Config;
    use std::cell::Cell;
    use std::sync::OnceLock;
    use std::sync::atomic::Ordering;

    /// `f32 width(&RootModel, &App)`.
    type WidthFn = unsafe extern "C-unwind" fn(usize, usize) -> f32;
    /// `save(&RootModel, &mut Context)`.
    type SaveFn = unsafe extern "C-unwind" fn(usize, usize);
    /// `f32 rail()`.
    type RailFn = unsafe extern "C-unwind" fn() -> f32;

    /// Discord's own functions.
    struct Originals {
        width: WidthFn,
        save: SaveFn,
        /// `None` with the list in a row, whose width is that plugin's to answer: 0 for what
        /// lies beside the list.
        rail: Option<RailFn>,
    }

    /// Where the calls for the server list's width return to that are made around it.
    struct Callers {
        /// The one that makes the list's box.
        boxes: usize,
        beside: Vec<usize>,
    }

    static ORIGINALS: OnceLock<Originals> = OnceLock::new();
    static CALLERS: OnceLock<Callers> = OnceLock::new();

    thread_local! {
        /// Whether Discord is saving the width to its settings on this thread.
        static SAVING: Cell<bool> = const { Cell::new(false) };
    }

    pub fn knows_callers() -> bool {
        CALLERS.get().is_some()
    }

    pub fn own_rail() -> Option<f32> {
        // SAFETY: Discord's own function, which takes nothing and reads its own constants.
        Some(unsafe { (ORIGINALS.get()?.rail?)() })
    }

    /// The plugins of this module that `config` switches on.
    fn wanted(config: &Config) -> Vec<&'static str> {
        [
            phoecord_plugins::collapsible_ui::PLUGIN_ID,
            phoecord_plugins::better_folders::PLUGIN_ID,
        ]
        .into_iter()
        .filter(|id| config.is_enabled(id) && !crate::hooks::skip::skipped(id))
        .collect()
    }

    /// Prepares the detours in `set` when `config` switches a plugin on that needs them; logs why
    /// not. Returns what to log once the set is installed.
    ///
    /// # Safety
    /// `base` must be the load address of the image the structural locators ran on.
    pub unsafe fn prepare_configured(
        log: &Logger,
        set: &mut HookSet,
        base: usize,
        config: &Config,
    ) -> Option<String> {
        let wanted = wanted(config);
        if wanted.is_empty() {
            return None;
        }
        let plugins = wanted.join(", ");
        let targets = crate::structural::current().map(|s| &s.targets);
        let found = match targets.map(|t| &t.sidebar_widths) {
            Some(Ok(found)) => Ok(*found),
            Some(Err(e)) => Err(e.clone()),
            None => Err("no structural locators on this build".to_owned()),
        };
        let before = set.len();
        let row = Settings::of(config).row;
        // SAFETY: the unique matches of their locators in this image, with the shapes read there.
        let put =
            found.and_then(|at| unsafe { put(set, base, at, row) }.map_err(|e| e.to_string()));
        match put {
            Ok(originals) => {
                let _ = ORIGINALS.set(originals);
                if let Some(Ok(list)) = targets.map(|t| &t.server_row).filter(|_| !row) {
                    let _ = CALLERS.set(Callers {
                        boxes: base + list.width.boxes,
                        beside: list.width.beside.iter().map(|at| base + at).collect(),
                    });
                }
                Some(format!(
                    "{plugins}: the server and channel lists' widths are hooked"
                ))
            }
            Err(e) => {
                let _ = set.roll_back(before);
                log.log(&format!(
                    "{plugins}: the server and channel lists' widths cannot be changed ({e})"
                ));
                None
            }
        }
    }

    /// Says that the detours [`prepare_configured`] prepared are installed.
    pub fn installed() {
        IN.store(ORIGINALS.get().is_some(), Ordering::Release);
    }

    /// # Safety
    /// As [`prepare_configured`], with `at` found in that image.
    unsafe fn put(
        set: &mut HookSet,
        base: usize,
        at: SidebarWidths,
        row: bool,
    ) -> Result<Originals, HookError> {
        // SAFETY: forwarded; the detours have the functions' own shapes.
        unsafe {
            let width = set
                .add(
                    (base + at.width) as *const (),
                    width as WidthFn as *const (),
                )?
                .original();
            let save = set
                .add((base + at.save) as *const (), save as SaveFn as *const ())?
                .original();
            let rail = if row {
                None
            } else {
                let rail = set
                    .add((base + at.rail) as *const (), rail as *const ())?
                    .original();
                Some(std::mem::transmute::<*const (), RailFn>(rail))
            };
            Ok(Originals {
                width: std::mem::transmute::<*const (), WidthFn>(width),
                save: std::mem::transmute::<*const (), SaveFn>(save),
                rail,
            })
        }
    }

    unsafe extern "C-unwind" fn width(root: usize, app: usize) -> f32 {
        let Some(originals) = ORIGINALS.get() else {
            // Discord's own least width: not reached, the detour is in only after the originals.
            return 264.0;
        };
        // SAFETY: Discord's own call, handed on.
        let own = unsafe { (originals.width)(root, app) };
        if SAVING.get() {
            return own;
        }
        // SAFETY: takes nothing and reads Discord's own constants.
        let rail = originals.rail.map_or(0.0, |rail| unsafe { rail() });
        let second = if WIDE.load(Ordering::Acquire) {
            rail
        } else {
            0.0
        };
        SHOWN.store((own + second).to_bits(), Ordering::Relaxed);
        let column = f32::from_bits(COLUMN.load(Ordering::Acquire));
        sidebar_width(
            own,
            rail,
            second,
            RAIL_GONE.load(Ordering::Acquire),
            (!column.is_nan()).then_some(column),
        )
    }

    unsafe extern "C-unwind" fn save(root: usize, cx: usize) {
        /// Puts the flag back when Discord's function unwinds, too.
        struct Saving;
        impl Drop for Saving {
            fn drop(&mut self) {
                SAVING.set(false);
            }
        }
        let Some(originals) = ORIGINALS.get() else {
            return;
        };
        SAVING.set(true);
        let _saving = Saving;
        // SAFETY: Discord's own call, handed on.
        unsafe { (originals.save)(root, cx) };
    }

    /// The server list's width, `f32 rail()`: a stub that hands [`rail_for`] the address the call
    /// returns to.
    #[unsafe(naked)]
    unsafe extern "C" fn rail() {
        #[cfg(windows)]
        core::arch::naked_asm!("mov rcx, [rsp]", "jmp {body}", body = sym rail_for);
        #[cfg(not(windows))]
        core::arch::naked_asm!("mov rdi, [rsp]", "jmp {body}", body = sym rail_for);
    }

    unsafe extern "C-unwind" fn rail_for(returns: usize) -> f32 {
        let own = match ORIGINALS.get().and_then(|originals| originals.rail) {
            // SAFETY: Discord's own call, handed on.
            Some(rail) => unsafe { rail() },
            None => RAIL,
        };
        let Some(callers) = CALLERS.get() else {
            return told(own, false, false);
        };
        let wide = WIDE.load(Ordering::Acquire);
        let boxes = returns == callers.boxes;
        if boxes {
            BOXED_WIDE.store(wide, Ordering::Release);
        }
        told(own, wide, boxes || callers.beside.contains(&returns))
    }

    /// What a caller, one around the server list or not, is told the list's width is.
    fn told(own: f32, wide: bool, around: bool) -> f32 {
        if RAIL_GONE.load(Ordering::Acquire) {
            0.0
        } else if wide && around {
            2.0 * own
        } else {
            own
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_the_callers_around_the_list_are_told_of_the_second_column() {
            assert_eq!(told(72.0, false, true), 72.0);
            assert_eq!(told(72.0, true, true), 144.0);
            assert_eq!(told(72.0, true, false), 72.0);
        }
    }
}
