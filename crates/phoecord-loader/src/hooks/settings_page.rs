//! PhoeCord's page on Phoenix's native settings (task 2.3.3): an inline detour on the user
//! settings section render. After the original has drawn the developer page (`page = 16`,
//! `byte [self+0x61f]`, `ken-static-2.3.3-2026-11-28.md`), the hook appends PhoeCord's page to
//! its output through the shared [`Builders::append`]: a new unstyled `div` holding the page's
//! own element, then a heading, the "install a package" switch and, for every plugin, its switch
//! and its texts ([`crate::ui::settings_view`]). The switches are the client's own switch row with
//! PhoeCord's click ([`crate::hooks::switch`]); what is behind them is
//! [`crate::hooks::settings_host`].
//!
//! It runs on every render of the page (each frame builds a new tree), synchronously right after
//! the original, so everything lives in the same per-frame arena.
//!
//! **TODO(2.3.3), all for the live run (2.5.1):** nothing here is styled or laid out (no note has
//! read GPUI's setters), so whether a long plugin list scrolls is not known; that a click redraws
//! the page rests on GPUI's own `window.refresh()` on mouse up. **Not run on Phoenix.**

use super::abi::Memory;
use super::detour::ProcessMemory;
use super::element::{Builders, holds_element};
use super::guard::{Breaker, LogFn};
use super::settings_host::Host;
use super::switch::Switches;
use crate::hook::{HookError, HookSet};
use crate::ui::settings_view;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

/// `page = 16` is the developer page (`ken-static-2.3.3-2026-11-28.md`).
const DEVELOPER_PAGE: u8 = 16;
/// The word holding the page byte (`+0x61f`) as its top byte.
const PAGE_WORD_OFFSET: usize = 0x618;

struct State {
    log: LogFn,
    breaker: Breaker,
    builders: Builders,
    switches: Switches,
    host: Arc<Host>,
}

static STATE: OnceLock<State> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LOGGED: AtomicBool = AtomicBool::new(false);

/// What the hook draws with and for.
pub struct Page {
    pub builders: Builders,
    pub switches: Switches,
    pub host: Arc<Host>,
}

/// # Safety
/// `render` must be the user settings section render of this running client
/// ([`crate::locators::settings_page::find`]), and `page`'s functions the client's own, with
/// text ([`Builders::with_text`]).
pub unsafe fn prepare(
    set: &mut HookSet,
    render: usize,
    page: Page,
    log: LogFn,
) -> Result<(), HookError> {
    let clicks = page.host.clone();
    let state = State {
        log,
        breaker: Breaker::new("settings_page"),
        builders: page.builders,
        switches: page.switches,
        host: page.host,
    };
    if STATE.set(state).is_err() {
        return Err(HookError::Detour(
            "the settings page hook is already prepared".into(),
        ));
    }
    crate::hooks::switch::set_handler(move |key, on| clicks.click(key, on));
    // SAFETY: forwarded from the caller's contract; `entry` calls the original with every
    // argument register and the one stack argument re-homed, then runs the hook.
    let hook = unsafe { set.add(render as *const (), entry as *const ()) }?;
    ORIGINAL.store(hook.original() as usize, Ordering::Release);
    Ok(())
}

/// `rcx` = sret output, `rdx` = self, `r8`/`r9` kept. The caller's stack argument 5 sits at
/// `[entry_rsp + 0x28]` (after the return address and the 32-byte home area); two pushes and
/// `sub rsp, 0x38` put it at `[rsp + 0x70]`, and it is copied to `[rsp + 0x20]`, where the
/// original finds it once `call` has pushed its return address. (The first cut read
/// `[entry_rsp + 0x20]`, the `r9` home slot, and passed that instead.)
#[unsafe(naked)]
unsafe extern "C" fn entry() {
    std::arch::naked_asm!(
        "push rsi",
        "push rdi",
        "sub rsp, 0x38",
        "mov rsi, rcx",
        "mov rdi, rdx",
        "mov rax, [rsp + 0x70]",
        "mov [rsp + 0x20], rax",
        "call qword ptr [rip + {original}]",
        "mov [rsp + 0x30], rax",
        "mov rcx, rsi",
        "mov rdx, rdi",
        "call {hook}",
        "mov rax, [rsp + 0x30]",
        "add rsp, 0x38",
        "pop rdi",
        "pop rsi",
        "ret",
        hook = sym on_entry,
        original = sym ORIGINAL,
    );
}

/// Called after the original render returns, with the same `sret`/`self` it was entered with.
extern "C" fn on_entry(sret: usize, this: usize) {
    let Some(state) = STATE.get() else { return };
    state
        .breaker
        .guard(&state.log, || (), || after_render(state, sret, this));
}

fn after_render(state: &State, sret: usize, this: usize) {
    let mem = ProcessMemory;
    let Some(page_word) = mem.word(this + PAGE_WORD_OFFSET) else {
        return;
    };
    if ((page_word >> 56) & 0xff) as u8 != DEVELOPER_PAGE {
        return;
    }
    // Checked before anything is built: an element made for nothing would never be dropped.
    if !holds_element(&mem, sret) {
        return;
    }
    let items = state.host.items();
    // SAFETY: forwarded from `prepare`'s contract. This is the client's UI thread, inside the
    // render that has just returned, so the frame's arena is open; the children are appended
    // once, right here.
    let appended = unsafe {
        let children = settings_view::children(&items, &state.switches, &mut state.host.actions());
        state.builders.append(&mem, sret, &children)
    };
    match appended {
        Ok(()) if !LOGGED.swap(true, Ordering::Relaxed) => {
            (state.log)("settings page: PhoeCord's page drawn after the developer page");
        }
        Ok(()) => {}
        Err(e) => (state.log)(&format!("settings page: nothing added ({e:?})")),
    }
}
