//! The channel and server lists (task 2.3.19): the order PinDMs and BetterFolders give the DM
//! list and the rail, and PinDMs' pin on a DM row. What is reordered and why there is in
//! [`crate::ui::lists`]; the addresses are in the private recon note
//! `re-2-3-19-list-ids-2026-12-05.md` (live probe runs 4 to 12 on 0.1.0.2208).
//!
//! # The rail
//!
//! A detour on the `to_vec` the rail's sync makes of the shared rail items
//! ([`crate::hooks::found::RailItemsClone`], `(out, ptr, len)`): it calls the original with a
//! reordered byte copy of the items instead, so the rows are built in that order. The shared
//! items are never written. The sync is that function's only caller. Two limits, both seen live:
//! the order shows from the rail's next sync (the rows are built before the hooks are in, so at
//! start a click on a server or any change of the rail brings it), and dragging a server while
//! the rail is reordered may save the order as shown to the account, so BetterFolders is off by
//! default and its description says so.
//!
//! # The DM list
//!
//! A detour on the function that returns the DM list's channel ids
//! ([`crate::hooks::found::DmListIds`], `(state, cx) -> &[u64]`, returned in `rax:rdx`): it calls
//! the original and returns a reordered copy, kept alive in a [`DmCache`]. Every row reads its id
//! from that slice by index, so the rows follow it. A naked exit stub carries the 16-byte return,
//! which a Rust function cannot declare.
//!
//! # The pin
//!
//! On the view-render wrap of `DmRowView` ([`crate::found::View::DmRow`]): a pinned DM's row gets
//! a pin glyph pinned at its right. The row's channel id is at
//! [`crate::ui::lists::DM_ROW_CHANNEL`]; its element at [`DM_ELEMENT`].
//!
//! Each detour catches a panic and then leaves the client's own answer. **Not run on Phoenix
//! in this form** (the probe that found them reordered both lists live; 2.5.1).

use crate::found::View;
use crate::hooks::abi::Memory;
use crate::hooks::element::{Builders, Composed, Placement};
use crate::hooks::kit_draw::KitDraw;
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::ui::kit::{Node, Size, Tone};
use crate::ui::lists::{DM_ROW_CHANNEL, On, dm_mark};
use phoecord_plugins::pin_dms::Pins;
use std::sync::Arc;

/// Where the element sits in what `DmRowView`'s render leaves in `out`: `+0x40`, as for the
/// member row (`hooks::member_row::MEMBER_ELEMENT`, live) and the root view. All three renders
/// end in the same call (`0x6427030` on 0.1.0.2208, static) that builds `out`.
pub const DM_ELEMENT: usize = 0x40;

/// At the row's right, clear of the close button the client shows on hover.
const AT: Placement = Placement {
    top: 2.0,
    right: 28.0,
    from_bottom: false,
    from_left: false,
};

/// The DM row's channel id, if it reads.
pub fn dm_row_channel(mem: &dyn Memory, state: usize) -> Option<u64> {
    let at = state.checked_add(DM_ROW_CHANNEL)?;
    mem.word(at).map(|w| w as u64).filter(|&id| id != 0)
}

/// PinDMs' pin on a DM row.
pub struct DmPinHook<M> {
    memory: M,
    builders: Builders,
    pins: Arc<Pins>,
    on: On,
}

impl<M: Memory + Send + Sync + 'static> DmPinHook<M> {
    /// # Safety
    /// `builders` must be the client's own functions (or stand-ins with their effects), and the
    /// hook's `after` may run only right after `DmRowView`'s render, on the thread that drew it,
    /// with the [`RenderCall`] of that render.
    pub unsafe fn new(memory: M, builders: Builders, pins: Arc<Pins>, on: On) -> Self {
        DmPinHook {
            memory,
            builders,
            pins,
            on,
        }
    }
}

impl<M: Memory + Send + Sync + 'static> ViewHook for DmPinHook<M> {
    fn after(&self, call: &RenderCall) {
        let Some(channel) = dm_row_channel(&self.memory, call.state) else {
            return;
        };
        let Some(glyph) = dm_mark(channel, &self.pins.pinned(), self.on) else {
            return;
        };
        let kit = KitDraw {
            builders: &self.builders,
            // Nothing here is clickable; keep it clear of the routed ranges.
            key_base: 0,
        };
        // SAFETY: what `new` requires of the builders and of when this runs.
        let Some(pinned) = (unsafe { kit.draw(&Node::text(glyph, Tone::Text, Size::Caption)) })
        else {
            return;
        };
        let children = [pinned];
        let composed = Composed {
            pinned: Some((&children, AT)),
            ..Composed::default()
        };
        let Some(out) = call.out.checked_add(DM_ELEMENT) else {
            return;
        };
        // SAFETY: as above. A refusal leaves the row as the client drew it.
        let _ = unsafe { self.builders.compose(&self.memory, out, &composed) };
    }
}

/// Registers the pin on [`View::DmRow`].
///
/// # Safety
/// As [`DmPinHook::new`].
pub unsafe fn add<M: Memory + Send + Sync + 'static>(
    hooks: &mut ViewHooks,
    memory: M,
    builders: Builders,
    pins: Arc<Pins>,
    on: On,
) {
    // SAFETY: forwarded from the caller's contract.
    let hook = unsafe { DmPinHook::new(memory, builders, pins, on) };
    hooks.add(View::DmRow, hook);
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::{prepare_dm_order, prepare_rail_order};

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use crate::hook::{HookError, HookSet};
    use crate::ui::lists::{DmCache, MAX_ENTRIES, On, RAIL_ITEM, dm_order, rail_order};
    use phoecord_plugins::pin_dms::shared_pins;
    use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
    use std::sync::{Mutex, PoisonError};

    /// Windows x64: the rail items' `to_vec`, `(out, ptr, len) -> out`.
    type CloneFn = unsafe extern "C-unwind" fn(usize, usize, usize) -> usize;

    /// The relocated originals, set before the hook set is installed.
    static RAIL_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    static DM_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    /// Which plugins were on at start ([`On`] as bits: 1 PinDMs, 2 BetterFolders).
    static ON: AtomicU8 = AtomicU8::new(0);
    static DM_CACHE: Mutex<Option<DmCache>> = Mutex::new(None);

    fn on() -> On {
        let bits = ON.load(Ordering::Relaxed);
        On {
            pin_dms: bits & 1 != 0,
            better_folders: bits & 2 != 0,
        }
    }

    fn remember(on: On) {
        let bits = u8::from(on.pin_dms) | (u8::from(on.better_folders) << 1);
        ON.fetch_or(bits, Ordering::Relaxed);
    }

    /// Prepares the rail's detour over the items' `to_vec` at `target`.
    ///
    /// # Safety
    /// `target` must be the entry of that `to_vec`, located by its signature, with enough
    /// relocatable bytes at its start.
    pub unsafe fn prepare_rail_order(
        set: &mut HookSet,
        target: usize,
        on: On,
    ) -> Result<(), HookError> {
        remember(on);
        // SAFETY: forwarded from the caller's contract; `rail_clone` has the signature and ABI of
        // the function it covers and passes `out` and a slice of the same items on.
        let hook = unsafe { set.add(target as *const (), rail_clone as CloneFn as *const ()) }?;
        RAIL_ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }

    /// Prepares the DM list's detour over the ids function at `target`.
    ///
    /// # Safety
    /// `target` must be the entry of that function, located by its signature, with enough
    /// relocatable bytes at its start.
    pub unsafe fn prepare_dm_order(
        set: &mut HookSet,
        target: usize,
        on: On,
    ) -> Result<(), HookError> {
        remember(on);
        // SAFETY: forwarded from the caller's contract; `dm_ids_exit` calls the original with the
        // registers it was entered with and returns its 16 bytes, maybe replaced.
        let hook = unsafe { set.add(target as *const (), dm_ids_exit as *const ()) }?;
        DM_ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }

    unsafe extern "C-unwind" fn rail_clone(out: usize, ptr: usize, len: usize) -> usize {
        let copy = if ptr != 0 && len <= MAX_ENTRIES {
            std::panic::catch_unwind(|| {
                // SAFETY: the client's slice of `len` rail items, alive for this call.
                let items =
                    unsafe { std::slice::from_raw_parts(ptr as *const u8, len * RAIL_ITEM) };
                rail_order(items, on())
            })
            .ok()
            .flatten()
        } else {
            None
        };
        let src = copy.as_ref().map_or(ptr, |c| c.as_ptr() as usize);
        // SAFETY: the trampoline stored before install. `src` is the client's items or a byte
        // copy of the same `len` items, which the clone reads only (bumping each server's `Arc`
        // and copying each folder) and which lives until this returns.
        unsafe {
            let original: CloneFn = std::mem::transmute(RAIL_ORIGINAL.load(Ordering::Acquire));
            original(out, src, len)
        }
    }

    /// Calls the original with the registers it was entered with, then lets [`on_dm_ids`]
    /// replace the returned `(rax, rdx)` pair.
    #[unsafe(naked)]
    unsafe extern "C" fn dm_ids_exit() {
        std::arch::naked_asm!(
            // Entry: rsp = 8 mod 16. 0x38 keeps the calls aligned, with 0x20 of shadow space
            // and the pair at +0x20.
            "sub rsp, 0x38",
            "call qword ptr [rip + {original}]",
            "mov qword ptr [rsp + 0x20], rax",
            "mov qword ptr [rsp + 0x28], rdx",
            "lea rcx, [rsp + 0x20]",
            "call {hook}",
            "mov rax, qword ptr [rsp + 0x20]",
            "mov rdx, qword ptr [rsp + 0x28]",
            "add rsp, 0x38",
            "ret",
            hook = sym on_dm_ids,
            original = sym DM_ORIGINAL,
        );
    }

    extern "C" fn on_dm_ids(pair: *mut [usize; 2]) {
        let _ = std::panic::catch_unwind(|| {
            // SAFETY: `pair` is the 16 bytes the naked exit saved on its own stack.
            let [ptr, len] = unsafe { *pair };
            if ptr == 0 || len == 0 || len > MAX_ENTRIES {
                return;
            }
            // SAFETY: the client's own slice of `len` ids, alive while this call returns.
            let ids = unsafe { std::slice::from_raw_parts(ptr as *const u64, len) };
            let pins = shared_pins();
            let on = on();
            let mut cache = DM_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
            let cache = cache.get_or_insert_with(DmCache::default);
            let pinned = pins.pinned();
            if let Some(out) = cache.answer(ids, pins.version(), |ids| dm_order(ids, &pinned, on)) {
                // SAFETY: as above. The copy has the same ids and lives in the cache.
                unsafe { *pair = [out.as_ptr() as usize, out.len()] };
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element::stand_in;
    use std::collections::HashMap;

    const STATE: usize = 0x4000;
    const ORIGINAL: [u64; 4] = [0x11, 0x22, 0x33, 0];
    const WORDS: usize = DM_ELEMENT / 8;
    const PINS: On = On {
        pin_dms: true,
        better_folders: false,
    };

    #[derive(Default)]
    struct Words(HashMap<usize, u64>);
    impl Memory for Words {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            buf.chunks_mut(8).enumerate().all(|(i, chunk)| {
                self.0.get(&(addr + i * 8)).is_some_and(|w| {
                    chunk.copy_from_slice(&w.to_le_bytes()[..chunk.len()]);
                    true
                })
            })
        }
    }

    /// Pins channel 30 through the plugin, as a click in the menu does.
    fn pins() -> Arc<Pins> {
        use phoecord_core::{Event, Plugin, UiEvent};
        let pins = Arc::new(Pins::default());
        let plugin = phoecord_plugins::pin_dms::PinDms::with_model(pins.clone());
        let mut host = Host;
        plugin.on_event(
            &mut host,
            Event::Ui(UiEvent::UserMenuAction {
                entry: "pin_dm",
                user_id: 1,
                guild_id: None,
                channel_id: Some(30),
            }),
        );
        assert_eq!(pins.pinned(), [30]);
        pins
    }

    /// The least host the plugin's click needs.
    struct Host;
    impl phoecord_core::Host for Host {
        fn setting(&self, _: &str) -> Option<phoecord_core::Val> {
            None
        }
        fn kv_get(&self, _: &str) -> Option<phoecord_core::Val> {
            None
        }
        fn kv_set(&mut self, _: &str, _: phoecord_core::Val) {}
        fn self_id(&self) -> Option<u64> {
            None
        }
        fn notify(&mut self, _: &str, _: &str) {}
        fn log(&mut self, _: &str) {}
        fn emit_send(&mut self, _: i64, _: phoecord_core::Val) {}
        fn guild_emojis(&self, _: u64) -> Vec<u64> {
            Vec::new()
        }
        fn channel_guild(&self, _: u64) -> Option<u64> {
            None
        }
    }

    fn run(on: On, channel: u64) -> ([u64; 4], Vec<String>) {
        let mut out = [0u64; WORDS + 4];
        out[WORDS..].copy_from_slice(&ORIGINAL);
        let at = (&raw mut out) as usize;
        let mut words = Words::default();
        words.0.insert(STATE + DM_ROW_CHANNEL, channel);
        for (i, w) in out.into_iter().enumerate() {
            words.0.insert(at + i * 8, w);
        }
        stand_in::take();
        // SAFETY: the stand-in builders over buffers of this test.
        let hook = unsafe { DmPinHook::new(words, stand_in::BUILDERS, pins(), on) };
        hook.after(&RenderCall {
            view: View::DmRow,
            out: at,
            state: STATE,
            window: 0,
            cx: 0,
        });
        assert_eq!(
            out[..WORDS],
            [0u64; WORDS],
            "the words before the element stay"
        );
        let glyphs = stand_in::take()
            .into_iter()
            .filter_map(|c| match c {
                stand_in::Call::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        (out[WORDS..].try_into().unwrap(), glyphs)
    }

    #[test]
    fn it_registers_on_the_dm_row_only() {
        let mut hooks = ViewHooks::new();
        // SAFETY: stand-in builders, nothing runs the hook.
        unsafe {
            add(
                &mut hooks,
                Words::default(),
                stand_in::BUILDERS,
                pins(),
                PINS,
            )
        };
        assert_eq!(hooks.views(), [View::DmRow]);
    }

    #[test]
    fn a_pinned_dm_gets_the_pin() {
        let (out, glyphs) = run(PINS, 30);
        assert_ne!(out, ORIGINAL, "the row was composed");
        assert_eq!(glyphs, ["📌"]);
    }

    #[test]
    fn other_dms_and_the_plugin_off_leave_the_row() {
        for (on, channel) in [(PINS, 31), (PINS, 0), (On::default(), 30)] {
            let (out, glyphs) = run(on, channel);
            assert_eq!(out, ORIGINAL);
            assert!(glyphs.is_empty());
        }
    }
}
