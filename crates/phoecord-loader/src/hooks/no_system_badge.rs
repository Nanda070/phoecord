//! NoSystemBadge (task P.64): no unread badge on the taskbar button and no unread picture in the
//! tray (Vencord: NoSystemBadge, "Disables the taskbar and system tray unread count badge").
//!
//! Two detours, both found by `phoecord_sigs::locate::system_badge`, each two instructions before
//! the client's own code, so they keep every argument register, the stack and the return value
//! as they are:
//!
//! - on the client's wrapper of `ITaskbarList3::SetOverlayIcon(this, hwnd, icon, description)`:
//!   `icon` (`r8`) becomes null, which Windows reads as "no overlay", so each badge update the
//!   client makes clears the overlay instead;
//! - on the tray picture picker, `fn(out, state: u8, ...)`: the unread state (`dl`) becomes the
//!   plain one, so the tray keeps `tray.png` while the other states (connected, speaking, muted,
//!   deafened) stay. The two states come from the locator ([`Tray`]).
//!
//! Windows only. Off until `[plugins.no_system_badge] enabled = true`. Read when the client
//! starts: a change needs a client restart. Not checked live (2.5.1).

use phoecord_transport::config::Config;

/// The plugin's table in `config.toml`.
pub const ID: &str = "no_system_badge";

/// Whether the user switched it on.
pub fn wanted(cfg: &Config) -> bool {
    cfg.is_enabled(ID)
}

/// The tray picker's states, from `phoecord_sigs::locate::system_badge::TrayIcon`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tray {
    /// The picker's entry.
    pub picker: usize,
    /// The state that shows the unread picture.
    pub unread: u8,
    /// The state that shows the plain picture.
    pub plain: u8,
}

/// What the tray detour hands on for `state`: the plain state for the unread one, else `state`.
/// The detour does this in two instructions; this is its rule, for the tests.
pub const fn tray_state(state: u8, unread: u8, plain: u8) -> u8 {
    if state == unread { plain } else { state }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod detour {
    use super::Tray;
    use crate::hook::{HookError, HookSet};
    use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

    static OVERLAY_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    static TRAY_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    static TRAY_UNREAD: AtomicU8 = AtomicU8::new(u8::MAX);
    static TRAY_PLAIN: AtomicU8 = AtomicU8::new(u8::MAX);

    /// `SetOverlayIcon(this, hwnd, icon, description)` with `icon` null.
    #[unsafe(naked)]
    unsafe extern "C" fn overlay_entry() {
        std::arch::naked_asm!(
            "xor r8d, r8d",
            "jmp qword ptr [rip + {original}]",
            original = sym OVERLAY_ORIGINAL,
        );
    }

    /// The tray picker with its unread state (`dl`) made the plain one.
    #[unsafe(naked)]
    unsafe extern "C" fn tray_entry() {
        std::arch::naked_asm!(
            "cmp dl, byte ptr [rip + {unread}]",
            "jne 2f",
            "mov dl, byte ptr [rip + {plain}]",
            "2:",
            "jmp qword ptr [rip + {original}]",
            unread = sym TRAY_UNREAD,
            plain = sym TRAY_PLAIN,
            original = sym TRAY_ORIGINAL,
        );
    }

    /// Adds the detours of the parts found to `set`: the overlay wrapper at `overlay`, the tray
    /// picker per `tray`. Not installed until the set is.
    ///
    /// # Safety
    /// `overlay` must be the entry of the client's `ITaskbarList3::SetOverlayIcon` wrapper (Win64:
    /// `rcx` the interface, `rdx` the window, `r8` the icon, `r9` the description), and
    /// `tray.picker` the entry of its tray picture picker taking its state in `dl`, as the
    /// structural locator finds them in this image.
    pub unsafe fn prepare(
        set: &mut HookSet,
        overlay: Option<usize>,
        tray: Option<Tray>,
    ) -> Result<(), HookError> {
        if let Some(entry) = overlay {
            // SAFETY: forwarded from the caller's contract; the detour changes only `r8`, an
            // argument the wrapper reads as a handle, and jumps on with the rest as it came.
            let hook = unsafe { set.add(entry as *const (), overlay_entry as *const ()) }?;
            OVERLAY_ORIGINAL.store(hook.original() as usize, Ordering::Release);
        }
        if let Some(tray) = tray {
            TRAY_UNREAD.store(tray.unread, Ordering::Release);
            TRAY_PLAIN.store(tray.plain, Ordering::Release);
            // SAFETY: forwarded from the caller's contract; the detour changes only `dl`, the
            // state the picker indexes its table of names with, to another state of that table.
            let hook = unsafe { set.add(tray.picker as *const (), tray_entry as *const ()) }?;
            TRAY_ORIGINAL.store(hook.original() as usize, Ordering::Release);
        }
        Ok(())
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use detour::prepare;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_unread_state_turns_plain() {
        // Stable 2.0.101652: tray, unread, connected, speaking, muted, deafened.
        let (unread, plain) = (1, 0);
        assert_eq!(tray_state(unread, unread, plain), plain);
        for other in [0, 2, 3, 4, 5] {
            assert_eq!(tray_state(other, unread, plain), other);
        }
    }

    #[test]
    fn it_is_off_until_switched_on() {
        let mut cfg = Config::default();
        assert!(!wanted(&cfg));
        cfg.set_enabled(ID, true).unwrap();
        assert!(wanted(&cfg));
    }
}
