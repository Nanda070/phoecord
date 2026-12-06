//! PhoeCord's pages on Phoenix's native settings (tasks 2.3.3 and 2.3.24): an inline detour on
//! the user settings section render. While one of PhoeCord's pages is selected in the sidebar
//! ([`crate::hooks::settings_sidebar`]), the client shows its developer page
//! (`page = 16`, `byte [self+0x61f]` on 0.1.0.2208 and `[self+0x5bc]` on 0.1.0.2498,
//! `ken-static-2.3.3-2026-11-28.md`, 2.4.21), and the hook puts
//! PhoeCord's page in the output in its place: a new unstyled `div` holding an empty one and then
//! what [`draw_phoecord_page`] gives, through the shared [`Builders::append`]. The client's
//! element is left to the frame's arena, undrawn. With no selection the developer page is the
//! client's, untouched.
//!
//! It runs on every render of the section (each frame builds a new tree), synchronously right
//! after the original, so everything lives in the same per-frame arena.
//!
//! [`draw_phoecord_page`] gives one element, the page: what
//! [`crate::hooks::settings_host::Host::section`] lays out ([`crate::ui::section`]), drawn by
//! [`crate::hooks::section_draw`] with what [`Page`] holds.
//!
//! **Not run on Phoenix** (2.5.1): nothing of the page has been seen painted; that a click
//! redraws it rests on GPUI's own `window.refresh()` on mouse up, and that a page redraws after
//! one of Windows' dialogs closes on the window getting the focus back; whether the pane scrolls
//! a long page is not known.

use super::abi::Memory;
use super::detour::ProcessMemory;
use super::element::{Builders, Child, ElementError, holds_element};
use super::guard::{Breaker, LogFn};
use super::input;
use super::section_draw::{Draw, InputDraw};
use super::settings_host::Host;
use super::settings_sidebar::{PhoeCordPage, SELECTION, Selection};
use super::switch::Switches;
use crate::hook::{HookError, HookSet};
use crate::ui::section::SectionPage;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// Where the section's view keeps the client's page byte: `+0x61f` on 0.1.0.2208, `+0x5bc` on
/// 0.1.0.2498 (read from the render's own `cmp byte [r15+..], 0x19` and jump table on both; the
/// developer page, `page = 16`, is the one with the `set-devmode` row in both).
pub fn page_byte_for_build(file_version: Option<&str>) -> Option<usize> {
    match file_version? {
        "0.1.0.2208" => Some(0x61f),
        "0.1.0.2498" => Some(0x5bc),
        _ => None,
    }
}

/// The page byte of the client's state at `this`, read as the byte of the aligned word that holds
/// it.
fn page_of(mem: &dyn Memory, this: usize, byte_at: usize) -> Option<u8> {
    let word = mem.word(this.checked_add(byte_at & !7)?)?;
    Some(((word >> ((byte_at & 7) * 8)) & 0xff) as u8)
}

struct State {
    page_byte: usize,
    log: LogFn,
    breaker: Breaker,
    page: Page,
}

static STATE: OnceLock<State> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LOGGED: AtomicBool = AtomicBool::new(false);

/// What the hook draws with and for.
pub struct Page {
    /// The states of PhoeCord's text fields; used on the client's UI thread only.
    pub fields: Mutex<input::Fields>,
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
    page_byte: usize,
    page: Page,
    log: LogFn,
) -> Result<(), HookError> {
    let state = State {
        page_byte,
        log,
        breaker: Breaker::new("settings_page"),
        page,
    };
    if STATE.set(state).is_err() {
        return Err(HookError::Detour(
            "the settings page hook is already prepared".into(),
        ));
    }
    // SAFETY: forwarded from the caller's contract; `entry` calls the original with every
    // argument register and both stack arguments re-homed, then runs the hook.
    let hook = unsafe { set.add(render as *const (), entry as *const ()) }?;
    ORIGINAL.store(hook.original() as usize, Ordering::Release);
    Ok(())
}

/// `rcx` = sret output, `rdx` = self, `r8`/`r9` kept. The render takes **two** stack arguments, at
/// `[entry_rsp + 0x28]` and `[entry_rsp + 0x30]` (`[rbp + 0x8e0]` and `[rbp + 0x8e8]`, the
/// `Context`, in its frame; live run beside Sunbird, 2026-12-01: passing only the first crashed
/// the client on a bad `Context`). Two pushes and `sub rsp, 0x48` put them at `[rsp + 0x80]` and
/// `[rsp + 0x88]`, and both are copied to `[rsp + 0x20]` and `[rsp + 0x28]`, where the original
/// finds them once `call` has pushed its return address. `r8`/`r9` wait at `[rsp + 0x38]`
/// and `[rsp + 0x40]` while [`on_enter`] runs, which logs the first entry (a crash after it is
/// the original's, or Sunbird's, not ours). The frame keeps the stack 16-byte aligned at calls.
#[unsafe(naked)]
unsafe extern "C" fn entry() {
    std::arch::naked_asm!(
        "push rsi",
        "push rdi",
        "sub rsp, 0x48",
        "mov rsi, rcx",
        "mov rdi, rdx",
        "mov [rsp + 0x38], r8",
        "mov [rsp + 0x40], r9",
        "call {enter}",
        "mov rcx, rsi",
        "mov rdx, rdi",
        "mov r8, [rsp + 0x38]",
        "mov r9, [rsp + 0x40]",
        "mov rax, [rsp + 0x80]",
        "mov [rsp + 0x20], rax",
        "mov rax, [rsp + 0x88]",
        "mov [rsp + 0x28], rax",
        "call qword ptr [rip + {original}]",
        "mov [rsp + 0x30], rax",
        "mov rcx, rsi",
        "mov rdx, rdi",
        "mov r8, [rsp + 0x80]",
        "mov r9, [rsp + 0x88]",
        "call {hook}",
        "mov rax, [rsp + 0x30]",
        "add rsp, 0x48",
        "pop rdi",
        "pop rsi",
        "ret",
        enter = sym on_enter,
        hook = sym on_entry,
        original = sym ORIGINAL,
    );
}

static ENTERED: AtomicBool = AtomicBool::new(false);
static RETURNED: AtomicBool = AtomicBool::new(false);

/// Before the original render: says so once, so a crash in the log's last lines shows which side
/// of the hook it is on.
extern "C" fn on_enter() {
    if let Some(state) = STATE.get()
        && !ENTERED.swap(true, Ordering::Relaxed)
    {
        (state.log)("settings render: entered (first call, before the original)");
    }
}

/// Called after the original render returns, with the same `sret`/`self` it was entered with,
/// the `&mut Window` (its first stack argument) and the `&mut Context` (its second, whose first
/// word is the `&mut App`).
extern "C" fn on_entry(sret: usize, this: usize, window: usize, cx: usize) {
    let Some(state) = STATE.get() else { return };
    if super::diag::render() == super::diag::Mode::Pass {
        return;
    }
    if !RETURNED.swap(true, Ordering::Relaxed) {
        (state.log)("settings render: the original returned (first call)");
    }
    state.breaker.guard(
        &state.log,
        || (),
        || after_render(state, sret, this, window, cx),
    );
}

fn after_render(state: &State, sret: usize, this: usize, window: usize, cx: usize) {
    let mem = ProcessMemory;
    let Some(client_page) = page_of(&mem, this, state.page_byte) else {
        return;
    };
    // SAFETY: forwarded from `prepare`'s contract. This is the client's UI thread, inside the
    // render that has just returned `sret`, so the frame's arena is open.
    let at = mem.word(cx).map(|app| input::Draw { app, window });
    let shown = unsafe { show(&state.page, &SELECTION, &mem, sret, this, client_page, at) };
    match shown {
        Ok(true) if !LOGGED.swap(true, Ordering::Relaxed) => {
            (state.log)("settings page: PhoeCord's page drawn");
        }
        Ok(_) => {}
        Err(e) => (state.log)(&format!("settings page: nothing drawn ({e:?})")),
    }
}

/// What PhoeCord's page `which` holds: one element, the whole page.
///
/// # Safety
/// As [`Draw::page`]: on the client's UI thread inside a draw; each element is used once.
pub unsafe fn draw_phoecord_page(
    which: PhoeCordPage,
    page: &Page,
    mem: &dyn Memory,
    at: Option<input::Draw>,
) -> Vec<Child> {
    let nodes = page.host.section(match which {
        PhoeCordPage::Main => SectionPage::PhoeCord,
        PhoeCordPage::Plugins => SectionPage::Plugins,
        PhoeCordPage::Themes => SectionPage::Themes,
        PhoeCordPage::Backup => SectionPage::Backup,
    });
    let (children, typed) = {
        let mut presses = page.host.presses();
        let mut fields = page.fields.lock().unwrap_or_else(PoisonError::into_inner);
        let mut draw = Draw {
            builders: &page.builders,
            switches: &page.switches,
            presses: &mut presses,
            input: at
                .filter(|_| page.builders.inputs.is_some())
                .map(|at| InputDraw {
                    mem,
                    at,
                    fields: &mut fields,
                    typed: Vec::new(),
                }),
        };
        // SAFETY: forwarded from the caller's contract.
        let children: Vec<Child> = unsafe { draw.page(&nodes) }.into_iter().collect();
        let typed = draw.input.take().map(|i| i.typed).unwrap_or_default();
        (children, typed)
    };
    // What was typed acts after the draw, so a failure's notice is on the next frame.
    for (id, text) in typed {
        page.host.section_typed(&id, &text);
    }
    children
}

/// Puts PhoeCord's page at `out`, the output of the render of `view`, which shows the client page
/// `client_page`, if `selection` says one is open there. `Ok(false)` when none is: `out` is then
/// the client's, untouched, as it is on an error.
///
/// # Safety
/// As [`Builders::append`].
unsafe fn show(
    page: &Page,
    selection: &Selection,
    mem: &dyn Memory,
    out: usize,
    view: usize,
    client_page: u8,
    at: Option<input::Draw>,
) -> Result<bool, ElementError> {
    // Asked on every render: leaving the carrier page is what closes PhoeCord's.
    let Some(which) = selection.shown(view, client_page) else {
        return Ok(false);
    };
    // Checked before anything is built: an element made for nothing would never be dropped.
    if !holds_element(mem, out) {
        return Err(ElementError::NotAnElement);
    }
    if page.builders.text.is_none() {
        return Err(ElementError::NoText);
    }
    // SAFETY: forwarded from the caller's contract; the children are appended once, right here.
    unsafe {
        let children = draw_phoecord_page(which, page, mem, at);
        replace_with_empty_div(&page.builders, out);
        page.builders.append(mem, out, &children)?;
    }
    Ok(true)
}

/// A `core::panic::Location` for `div()`, with a NUL after the file's name as the compiler's own
/// strings have.
#[repr(C)]
struct Location {
    file: *const u8,
    file_len: usize,
    line: u32,
    column: u32,
}

// SAFETY: the one pointer is to a `'static` string, and nothing is ever written.
unsafe impl Sync for Location {}

const FILE: &str = "phoecord\0";

static LOCATION: Location = Location {
    file: FILE.as_ptr(),
    file_len: FILE.len() - 1,
    line: 1,
    column: 1,
};

/// Room for a `Div` handle, aligned like the client's temporaries.
#[repr(C, align(16))]
struct DivSlot([u8; 0x90]);

/// Writes an unstyled, empty `div` over the element at `out`.
///
/// # Safety
/// As [`Builders::append`], and `out` holds an `AnyElement`.
unsafe fn replace_with_empty_div(builders: &Builders, out: usize) {
    let mut div = DivSlot([0; 0x90]);
    let slot = (&raw mut div) as usize;
    // SAFETY: forwarded from the caller's contract. The slot is as large as the handle and
    // aligned; the `Div` is consumed once. The element written over stays in the frame's arena,
    // which drops it with the rest.
    unsafe {
        (builders.div)(slot, (&raw const LOCATION) as usize);
        (builders.into_any)(out, slot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element::stand_in::{self as elements, Call};
    use crate::hooks::section_draw::SWITCH_KEYS;
    use crate::hooks::settings_host::Plugins;
    use crate::hooks::settings_sidebar::CARRIER;
    use crate::hooks::switch::stand_in::SWITCHES;
    use crate::ui::section::{Node, Press, presses};
    use phoecord_transport::config::Paths;

    /// A view as a block of bytes at address `0x4000`.
    struct Bytes(Vec<u8>);
    impl Memory for Bytes {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            addr.checked_sub(0x4000)
                .and_then(|at| self.0.get(at..at + buf.len()))
                .map(|bytes| buf.copy_from_slice(bytes))
                .is_some()
        }
    }

    #[test]
    fn the_page_byte_is_read_where_each_build_keeps_it() {
        for (build, at) in [("0.1.0.2208", 0x61f), ("0.1.0.2498", 0x5bc)] {
            assert_eq!(page_byte_for_build(Some(build)), Some(at));
            let mut view = vec![0xEE; 0x700];
            // The neighbours of the page byte must not leak into it.
            view[at - 1] = 0x77;
            view[at] = CARRIER;
            view[at + 1] = 0x66;
            assert_eq!(page_of(&Bytes(view), 0x4000, at), Some(CARRIER), "{build}");
        }
        assert_eq!(page_byte_for_build(Some("0.1.0.1")), None);
        assert_eq!(page_byte_for_build(None), None);
        assert_eq!(
            page_of(&Bytes(vec![0; 0x10]), 0x4000, 0x5bc),
            None,
            "unreadable"
        );
    }

    const ORIGINAL: [usize; 4] = [0x11, 0x22, 0x33, 0];
    /// What the stand-in `into_any` makes of any `Div`.
    const A_DIV: [u64; 4] = [0xA0, 0xD1, 0xA2, 0];

    fn page() -> Page {
        let dir = std::env::temp_dir().join("phoecord-test-no-such-settings");
        let paths = Paths {
            config: dir.join("config.toml"),
            data: dir,
        };
        let log: LogFn = Arc::new(|_| {});
        Page {
            fields: Mutex::default(),
            builders: elements::BUILDERS,
            switches: SWITCHES,
            host: Host::new(Plugins::Proxy("no-such-pipe".into()), paths, log),
        }
    }

    /// Renders a view at `0xA` showing `client_page`; what the output holds after, and the calls.
    fn render(selection: &Selection, client_page: u8) -> ([usize; 4], Vec<Call>) {
        let mut out = ORIGINAL;
        elements::take();
        // SAFETY: the builders are the stand-ins and `out` is four writable words.
        let shown = unsafe {
            show(
                &page(),
                selection,
                &ProcessMemory,
                (&raw mut out) as usize,
                0xA,
                client_page,
                None,
            )
        };
        assert_eq!(shown.err(), None);
        (out, elements::take())
    }

    #[test]
    fn a_selected_page_is_drawn_in_place_of_the_clients() {
        for which in PhoeCordPage::ALL {
            let selection = Selection::new();
            selection.select(Some(which));
            let (out, calls) = render(&selection, CARRIER);
            assert_ne!(out, ORIGINAL);
            let name = page().host.sidebar_labels().unwrap().page(which);
            let texts: Vec<&str> = calls
                .iter()
                .filter_map(|c| match c {
                    Call::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert!(texts.contains(&name), "{name} in {texts:?}");
            let pushed: Vec<[u64; 4]> = calls
                .iter()
                .filter_map(|c| match c {
                    Call::Push { child, .. } => Some(*child),
                    _ => None,
                })
                .collect();
            // The last two pushes are the root's: the empty div, then PhoeCord's page.
            let root = &pushed[pushed.len() - 2..];
            assert_eq!(root[0], A_DIV, "an empty div, not the client's element");
            assert!(
                !pushed.iter().any(|c| *c == ORIGINAL.map(|w| w as u64)),
                "the client's element is not drawn"
            );
        }
    }

    /// A host over a folder of its own, on the proxy transport with no proxy there.
    fn host_in(dir: &std::path::Path) -> Arc<Host> {
        let paths = Paths {
            config: dir.join("config.toml"),
            data: dir.join("data"),
        };
        Host::new(
            Plugins::Proxy("no-such-pipe".into()),
            paths,
            Arc::new(|_| {}),
        )
    }

    fn says(nodes: &[Node], text: &str) -> bool {
        format!("{nodes:?}").contains(text)
    }

    /// The key `press` was drawn with, clicked.
    fn click(host: &Arc<Host>, press: &Press) {
        let key = host.presses().key(press);
        host.section_press(key, true);
    }

    #[test]
    fn a_click_writes_the_config_and_the_next_draw_shows_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("config.toml"),
            "language = \"en\"
",
        )
        .unwrap();
        let host = host_in(dir.path());
        let before = host.section(SectionPage::PhoeCord);
        assert!(says(&before, "Quick actions"));
        let russian = Press::Language(Some("ru".into()));
        assert!(presses(&before).contains(&&russian));
        click(&host, &russian);
        let text = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
        assert!(text.contains("language = \"ru\""), "{text}");
        let after = host.section(SectionPage::PhoeCord);
        assert!(says(&after, "Быстрые действия"), "drawn again, in Russian");
    }

    #[test]
    fn a_switch_of_the_pages_reaches_them_through_the_shared_switch_handler() {
        let dir = tempfile::tempdir().unwrap();
        let host = host_in(dir.path());
        host.section(SectionPage::PhoeCord);
        let key = host.presses().key(&Press::FullReady);
        host.click(SWITCH_KEYS + key, false);
        let text = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
        assert!(text.contains("full_ready = false"), "{text}");
    }

    #[test]
    fn a_theme_card_applies_the_theme() {
        let dir = tempfile::tempdir().unwrap();
        let host = host_in(dir.path());
        let page = host.section(SectionPage::Themes);
        let light = Press::Theme("light".into());
        assert!(presses(&page).contains(&&light), "{page:?}");
        click(&host, &light);
        assert!(dir.path().join("theme.toml").is_file());
        let after = host.section(SectionPage::Themes);
        assert!(!presses(&after).contains(&&light), "it is the active one");
    }

    #[test]
    fn a_failed_click_is_said_on_the_page() {
        let dir = tempfile::tempdir().unwrap();
        let host = host_in(dir.path());
        host.section(SectionPage::Themes);
        click(&host, &Press::Theme("no-such-theme".into()));
        let after = host.section(SectionPage::Themes);
        assert!(presses(&after).contains(&&Press::Dismiss));
        click(&host, &Press::Dismiss);
        let closed = host.section(SectionPage::Themes);
        assert!(!presses(&closed).contains(&&Press::Dismiss));
    }

    #[test]
    fn without_a_selection_or_on_another_page_the_clients_page_stays() {
        let selection = Selection::new();
        let (out, calls) = render(&selection, CARRIER);
        assert_eq!(
            (out, calls.len()),
            (ORIGINAL, 0),
            "the developer page is the client's"
        );

        selection.select(Some(PhoeCordPage::Plugins));
        let (out, calls) = render(&selection, 1);
        assert_eq!((out, calls.len()), (ORIGINAL, 0));
        assert_eq!(selection.current(), None);
    }

    #[test]
    fn what_is_not_an_element_is_not_replaced() {
        let selection = Selection::new();
        selection.select(Some(PhoeCordPage::Main));
        let mut out: [usize; 4] = [0x11, 0, 0x33, 0];
        elements::take();
        // SAFETY: as in `render`.
        let shown = unsafe {
            show(
                &page(),
                &selection,
                &ProcessMemory,
                (&raw mut out) as usize,
                0xA,
                CARRIER,
                None,
            )
        };
        assert_eq!(shown, Err(ElementError::NotAnElement));
        assert_eq!(out, [0x11, 0, 0x33, 0]);
        assert!(elements::take().is_empty());
    }
}
