//! SuperReactionTweaks (P.45): the reaction picker opens with Super Reaction on.
//!
//! The hook point is the function each render of the picker's Super Reaction toggle builds its
//! model with (`phoecord_sigs::locate::reactions::burst_toggle`). After it runs for a picker not
//! seen before, and only for a user the model says has Nitro, the picker's toggle byte is turned
//! on, in the picker and in the model. The picker is told apart by its own id, so a toggle the
//! user switches off stays off.
//!
//! `[plugins.super_reaction_tweaks]`, read once when the loader starts.

use std::collections::HashSet;

/// The plugin's table in `config.toml`.
pub const ID: &str = "super_reaction_tweaks";

/// Where the picker and the toggle's model keep what the hook reads and writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offsets {
    /// The picker's toggle byte.
    pub on: usize,
    /// The picker's id, a `u64`.
    pub id: usize,
    /// The model's copy of the toggle byte; the next byte says the user has Nitro.
    pub shown: usize,
}

/// Turns the toggle on for a picker met for the first time.
///
/// # Safety
/// `model` is a toggle model the client just built from `picker`, and `at` are its offsets.
pub unsafe fn turn_on(model: *mut u8, picker: *mut u8, at: Offsets, seen: &mut HashSet<u64>) {
    if model.is_null() || picker.is_null() {
        return;
    }
    // SAFETY: the caller's contract.
    let nitro = unsafe { model.add(at.shown + 1).read() };
    // SAFETY: the caller's contract; the id needs no alignment here.
    let id = unsafe { picker.add(at.id).cast::<u64>().read_unaligned() };
    if nitro != 1 || !seen.insert(id) {
        return;
    }
    // SAFETY: the caller's contract; both are live `bool`s.
    unsafe {
        picker.add(at.on).write(1);
        model.add(at.shown).write(1);
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::prepare;

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::Offsets;
    use crate::hook::{HookError, HookSet};
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{LazyLock, Mutex, OnceLock};

    /// `fn(model, picker, cx) -> model`.
    type ModelFn = unsafe extern "C" fn(*mut u8, *mut u8, usize) -> *mut u8;

    static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    static OFFSETS: OnceLock<Offsets> = OnceLock::new();
    /// The pickers already met.
    static SEEN: LazyLock<Mutex<HashSet<u64>>> = LazyLock::new(Mutex::default);

    extern "C" fn model(out: *mut u8, picker: *mut u8, cx: usize) -> *mut u8 {
        // SAFETY: stored by `prepare` before the hook was installed; the original is run with
        // Phoenix's own arguments.
        let built = unsafe {
            let original: ModelFn = std::mem::transmute(ORIGINAL.load(Ordering::Acquire));
            original(out, picker, cx)
        };
        let _ = std::panic::catch_unwind(|| {
            if let (Some(&at), Ok(mut seen)) = (OFFSETS.get(), SEEN.lock()) {
                // SAFETY: the original just built `out` from `picker`.
                unsafe { super::turn_on(out, picker, at, &mut seen) };
            }
        });
        built
    }

    /// Prepares the detour over the toggle model at `target`.
    ///
    /// # Safety
    /// `target` must be the entry of the toggle model and `at` its offsets, both from the
    /// structural locator, with enough relocatable bytes at its start.
    pub unsafe fn prepare(set: &mut HookSet, target: usize, at: Offsets) -> Result<(), HookError> {
        let _ = OFFSETS.set(at);
        // SAFETY: forwarded from the caller's contract; `model` takes and passes on every
        // argument.
        let hook = unsafe { set.add(target as *const (), model as ModelFn as *const ()) }?;
        ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: Offsets = Offsets {
        on: 8,
        id: 0,
        shown: 1,
    };

    fn run(picker: &mut [u8; 16], nitro: u8, seen: &mut HashSet<u64>) -> [u8; 4] {
        let mut model = [0, picker[AT.on], nitro, 0];
        // SAFETY: both buffers hold the offsets of `AT`.
        unsafe { turn_on(model.as_mut_ptr(), picker.as_mut_ptr(), AT, seen) };
        model
    }

    #[test]
    fn a_new_picker_opens_with_super_reaction_on() {
        let (mut picker, mut seen) = ([0; 16], HashSet::new());
        assert_eq!(run(&mut picker, 1, &mut seen), [0, 1, 1, 0]);
        assert_eq!(picker[AT.on], 1);
    }

    #[test]
    fn a_toggle_switched_off_stays_off() {
        let (mut picker, mut seen) = ([0; 16], HashSet::new());
        run(&mut picker, 1, &mut seen);
        picker[AT.on] = 0;
        assert_eq!(run(&mut picker, 1, &mut seen), [0, 0, 1, 0]);
        assert_eq!(picker[AT.on], 0);
    }

    #[test]
    fn without_nitro_nothing_changes() {
        let (mut picker, mut seen) = ([0; 16], HashSet::new());
        assert_eq!(run(&mut picker, 0, &mut seen), [0, 0, 0, 0]);
        assert_eq!(picker[AT.on], 0);
        assert!(seen.is_empty());
    }
}
