//! PhoeCord's section in Phoenix's settings sidebar (task 2.3.24): a "PhoeCord" heading with four
//! entries, from the static pass on Phoenix `0.1.0.2208` (private recon note
//! `settings-sidebar-2.3.24-2026-12-01.md`).
//!
//! The sidebar's render builds a list of items and hands it to one function. A detour on that
//! function's entry sees the finished list, and adds to its end a divider, a heading and four page
//! rows, built by the client's own row builder and pushed by the client's own `Vec` push. The
//! open page's row is not a plain item there: it comes boxed inside an item of its own, with its
//! sub-pages, and is read through that box.
//!
//! **Which page is open is PhoeCord's own state ([`Selection`]), not the client's.** The client's
//! page value is an enum of 30 variants whose every `match` is a jump table with no range check:
//! a value of PhoeCord's own in it would send the client into memory that is not code. So each of
//! PhoeCord's rows carries a copy of a client row's click, set to the developer page
//! ([`CARRIER`], which loads nothing): the client itself navigates there and redraws, and
//! [`crate::hooks::settings_page`] draws PhoeCord's page in place of it while the selection
//! stands.
//!
//! Every page row, the client's and PhoeCord's, gets a vtable of PhoeCord's that sets the
//! selection (to none for a client row) and then calls the client's own click with the same
//! arguments. Its drop glue, size and alignment are the client's, so the client frees the box as
//! before.
//!
//! **Not run on Phoenix** (2.5.1).

use super::abi::Memory;
use super::detour::ProcessMemory;
use super::element::{SharedString, Two, intern};
use super::guard::{Breaker, LogFn};
use super::settings_host::Host;
use crate::hook::{HookError, HookSet};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

/// The client page PhoeCord's pages are shown on: developer (`nav::settings::user`, value 16). It
/// has no sub-pages and loads nothing.
pub const CARRIER: u8 = 16;
/// How many pages the client has; its page value is below this.
const CLIENT_PAGES: u8 = 30;

/// One item of the sidebar's list.
pub const ITEM_LEN: usize = 0xa8;
/// In a page row: the click closure's box, then its vtable.
const ROW_BOX: usize = 0x50;
const ROW_VTABLE: usize = 0x58;
/// In a page row: the icon (`u16`) and whether it is shown as selected.
const ROW_ICON: usize = 0xa0;
const ROW_SELECTED: usize = 0xa2;
/// The click closure of a page row: a context (`0x30` bytes on 0.1.0.2208, `0x38` on 0.1.0.2498:
/// one more counted pointer), a weak handle to the view (`0x20`), then the page it goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureLayout {
    pub len: usize,
    /// Where the weak handle starts (the context's size).
    pub weak: usize,
    pub page: usize,
    /// The counted pointers of the context (their `Arc`s are the ones the context's clone
    /// function increments).
    pub counted: &'static [usize],
}

/// 0.1.0.2208 (`ken` 2.3.24): the context's counted pointers are at `+0x08` and `+0x20`.
pub const CAPTURES_2208: CaptureLayout = CaptureLayout {
    len: 0x58,
    weak: 0x30,
    page: 0x50,
    counted: &[0x08, 0x20],
};

/// 0.1.0.2498 (2.4.21), read from the row builder (`push 0x60` for the copy and its vtable's
/// size), the context clone (`0x1127946`: counted pointers at `+0x08`, `+0x20` and `+0x28`, plain
/// words at `+0x10`, `+0x18`, `+0x30`), the click call (`lea r14, [rcx+0x38]` for the weak handle,
/// `lea r13, [rcx+0x58]` for the page) of the page row's vtable.
pub const CAPTURES_2498: CaptureLayout = CaptureLayout {
    len: 0x60,
    weak: 0x38,
    page: 0x58,
    counted: &[0x08, 0x20, 0x28],
};

/// The captures' layout of the build `file_version` (`None` for a build nobody checked).
pub fn captures_for_build(file_version: Option<&str>) -> Option<CaptureLayout> {
    match file_version? {
        "0.1.0.2208" => Some(CAPTURES_2208),
        "0.1.0.2498" => Some(CAPTURES_2498),
        _ => None,
    }
}

/// The largest click closure of any build, for the buffer that holds one.
const CAPTURES_MAX: usize = 0x60;
/// The kinds of item PhoeCord makes. A page row's own kind is 0 or 1.
const HEADING: u32 = 2;
const DIVIDER: u32 = 7;
/// The open page's row comes boxed, with its sub-pages, in an item of this kind; the box's
/// address is where a row has its own.
const OPEN_ROW: u32 = 5;
const OPEN_ROW_BOX: usize = 0x50;
/// A list longer than this is not the sidebar's.
const MAX_ITEMS: usize = 512;

/// One of PhoeCord's pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhoeCordPage {
    Main,
    Plugins,
    Themes,
    Backup,
    Experiments,
    Sessions,
}

impl PhoeCordPage {
    /// In the sidebar's order.
    pub const ALL: [PhoeCordPage; 6] = [
        PhoeCordPage::Main,
        PhoeCordPage::Plugins,
        PhoeCordPage::Themes,
        PhoeCordPage::Backup,
        PhoeCordPage::Experiments,
        PhoeCordPage::Sessions,
    ];

    /// The plugin whose page this is: listed only while it is on.
    pub fn plugin(self) -> Option<&'static str> {
        match self {
            PhoeCordPage::Experiments => Some(crate::ui::plugin_pages::EXPERIMENTS),
            PhoeCordPage::Sessions => Some(crate::ui::plugin_pages::SESSIONS),
            _ => None,
        }
    }

    /// The i18n key of the page's name, in the sidebar and as the page's heading.
    pub fn title_key(self) -> &'static str {
        match self {
            PhoeCordPage::Main => "phoenix-sidebar-phoecord",
            PhoeCordPage::Plugins => "phoenix-sidebar-plugins",
            PhoeCordPage::Themes => "phoenix-sidebar-themes",
            PhoeCordPage::Backup => "phoenix-sidebar-backup",
            PhoeCordPage::Experiments => "phoenix-sidebar-experiments",
            PhoeCordPage::Sessions => "phoenix-sidebar-sessions",
        }
    }

    /// The row's element id.
    fn element_id(self) -> &'static str {
        match self {
            PhoeCordPage::Main => "phoecord-sidebar-main",
            PhoeCordPage::Plugins => "phoecord-sidebar-plugins",
            PhoeCordPage::Themes => "phoecord-sidebar-themes",
            PhoeCordPage::Backup => "phoecord-sidebar-backup",
            PhoeCordPage::Experiments => "phoecord-sidebar-experiments",
            PhoeCordPage::Sessions => "phoecord-sidebar-sessions",
        }
    }

    /// The client page whose row lends its icon: developer, developer options, appearance, data
    /// and privacy. No icon number is assumed.
    fn icon_of(self) -> u8 {
        match self {
            PhoeCordPage::Main => CARRIER,
            PhoeCordPage::Plugins => 23,
            PhoeCordPage::Themes => 11,
            PhoeCordPage::Backup => 2,
            PhoeCordPage::Experiments => CARRIER,
            PhoeCordPage::Sessions => 1,
        }
    }

    /// 1 to 6; 0 stands for no page of PhoeCord's.
    const fn number(self) -> u8 {
        self as u8 + 1
    }

    fn of_number(number: u8) -> Option<PhoeCordPage> {
        PhoeCordPage::ALL
            .into_iter()
            .find(|page| page.number() == number)
    }
}

/// Which of PhoeCord's pages is open, if any.
pub struct Selection {
    page: AtomicU8,
    /// The settings view that first drew the page; 0 until one has.
    owner: AtomicUsize,
}

impl Selection {
    pub const fn new() -> Selection {
        Selection {
            page: AtomicU8::new(0),
            owner: AtomicUsize::new(0),
        }
    }

    pub fn select(&self, page: Option<PhoeCordPage>) {
        self.page
            .store(page.map_or(0, PhoeCordPage::number), Ordering::Release);
        self.owner.store(0, Ordering::Release);
    }

    pub fn current(&self) -> Option<PhoeCordPage> {
        PhoeCordPage::of_number(self.page.load(Ordering::Acquire))
    }

    /// What the settings view `view`, showing the client page `client_page`, draws. The selection
    /// is dropped when the client has left [`CARRIER`] (a refused or later navigation), and when
    /// another view asks than the one that first drew it (settings closed and opened again).
    pub fn shown(&self, view: usize, client_page: u8) -> Option<PhoeCordPage> {
        let page = self.current()?;
        let ours = client_page == CARRIER
            && match self
                .owner
                .compare_exchange(0, view, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => true,
                Err(owner) => owner == view,
            };
        if !ours {
            self.select(None);
            return None;
        }
        Some(page)
    }
}

impl Default for Selection {
    fn default() -> Selection {
        Selection::new()
    }
}

/// The process's selection: set by the rows' clicks, read by both hooks.
pub static SELECTION: Selection = Selection::new();

/// The heading and the pages' names, in [`PhoeCordPage::ALL`]'s order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Labels {
    pub heading: &'static str,
    pub pages: [&'static str; 6],
}

impl Labels {
    /// `ui` gives a key's text. `None` when a string cannot be kept ([`intern`] is full).
    pub fn new(ui: &dyn Fn(&str) -> String) -> Option<Labels> {
        let mut pages = [""; 6];
        for (slot, page) in pages.iter_mut().zip(PhoeCordPage::ALL) {
            *slot = intern(&ui(page.title_key()))?;
        }
        Some(Labels {
            heading: intern(&ui("phoenix-sidebar-heading"))?,
            pages,
        })
    }

    pub fn page(&self, page: PhoeCordPage) -> &'static str {
        self.pages[page as usize]
    }
}

/// The client's page row builder: `(out, id: *String, label: *SharedString, icon, selected, flag,
/// captures)`. It drops the `String`, moves the label and copies the captures into a box of the
/// client's.
pub type RowFn = unsafe extern "C-unwind" fn(usize, usize, usize, usize, usize, usize, usize);

/// The client's functions the section is built with.
#[derive(Clone, Copy)]
pub struct Functions {
    pub row: RowFn,
    /// `Vec<Item>::push(list, item)`; the item is moved.
    pub push: Two,
    /// `(out, captures)`: a copy of the captures' first `0x30` bytes, with its own counts.
    pub clone_context: Two,
    /// `(out, weak)`: a copy of the weak handle, with its own count.
    pub clone_weak: Two,
}

/// Why the section was not added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarError {
    /// The list or a row cannot be read.
    Unreadable,
    /// What was given is not the sidebar's list.
    NotAList,
    /// The list holds no page row of the client's to copy a click from.
    NoPageRow,
    /// The page rows' vtable is not shaped as the click closure's.
    OtherVtable,
}

/// The client's side of the page rows: their vtable and PhoeCord's wrappers of it.
pub struct Sidebar {
    functions: Functions,
    /// The address a client page row carries.
    row_vtable: usize,
    wrappers: &'static [VTable; 7],
    captures: CaptureLayout,
}

impl Sidebar {
    /// `row_vtable` is the address of the client's vtable of a page row's click. It is read, and
    /// refused unless it is a closure of [`CaptureLayout::len`] bytes.
    ///
    /// # Safety
    /// The functions must be the client's own, and `row_vtable` the vtable its row builder gives
    /// a row.
    pub unsafe fn new(
        mem: &dyn Memory,
        functions: Functions,
        row_vtable: usize,
        captures: CaptureLayout,
    ) -> Result<Sidebar, SidebarError> {
        let mut words = [0usize; 6];
        for (i, word) in words.iter_mut().enumerate() {
            *word = read(mem, row_vtable + 8 * i)?;
        }
        let [drop_in_place, size, align, calls @ ..] = words;
        if drop_in_place == 0 || size != captures.len || align != 8 || calls.contains(&0) {
            return Err(SidebarError::OtherVtable);
        }
        Ok(Sidebar {
            functions,
            row_vtable,
            wrappers: wrappers(drop_in_place, calls, captures.len)?,
            captures,
        })
    }

    /// Adds PhoeCord's section to the end of `list`, a `Vec` header `{cap, ptr, len}`, with
    /// `selected` shown as open. On an error the list is as it was and no client function has
    /// been called.
    ///
    /// # Safety
    /// `list` must be the sidebar's finished list, and the call made on the client's UI thread in
    /// that render, once for that list.
    pub unsafe fn extend(
        &self,
        mem: &dyn Memory,
        list: usize,
        labels: &Labels,
        pages: &[PhoeCordPage],
        selected: Option<PhoeCordPage>,
    ) -> Result<(), SidebarError> {
        // Everything is read and checked before anything is written or called.
        trace(|| format!("list {list:#x}: cap/ptr/len {}", words(list, 3)));
        let rows = self.page_rows(mem, list)?;
        trace(|| {
            format!(
                "{} client rows; row vtable {:#x}: {}; captures layout {:?}",
                rows.len(),
                self.row_vtable,
                words(self.row_vtable, 6),
                self.captures
            )
        });
        let donor = rows
            .iter()
            .find(|row| looks_like_captures(mem, row.captures, &self.captures))
            .ok_or(SidebarError::NoPageRow)?;
        let (captures, donor_icon) = (donor.captures, donor.icon);
        trace(|| format!("donor captures {captures:#x}: {}", words(captures, 12)));
        for row in &rows {
            let table = &self.wrappers[0];
            // SAFETY: the row is an item of the client's list, which is the client's to change
            // until the original runs; both fields are inside the item.
            unsafe {
                ((row.item + ROW_VTABLE) as *mut usize).write((&raw const *table) as usize);
                if selected.is_some() {
                    ((row.item + ROW_SELECTED) as *mut u8).write(0);
                }
            }
        }
        // The pushes below may move the list: no item address is used after this point.
        let mut divider = Item::of_kind(DIVIDER);
        let mut heading = Item::of_kind(HEADING);
        let name = SharedString::of(labels.heading);
        // SAFETY: the heading's text is at 8, inside the item and aligned for it.
        unsafe {
            heading
                .0
                .as_mut_ptr()
                .add(8)
                .cast::<SharedString>()
                .write(name)
        };
        for item in [&mut divider, &mut heading] {
            trace(|| {
                format!(
                    "push {:#x} (list {}) item {}",
                    self.functions.push as usize,
                    words(list, 3),
                    words(item.address(), 4)
                )
            });
            // SAFETY: forwarded from the caller's contract; each item is moved once.
            unsafe { (self.functions.push)(list, item.address()) };
            trace(|| format!("pushed: list {}", words(list, 3)));
        }
        for &page in pages {
            let icon = rows
                .iter()
                .find(|row| row.page == page.icon_of())
                .map_or(donor_icon, |row| row.icon);
            // SAFETY: forwarded from the caller's contract; `captures` is a box that passed
            // `looks_like_captures`, and its owner, the client's row, is still in the list.
            let mut item = unsafe {
                self.page_row(
                    captures,
                    page,
                    labels.page(page),
                    icon,
                    selected == Some(page),
                )
            };
            let table = &self.wrappers[usize::from(page.number())];
            // SAFETY: the vtable field of the row just built.
            unsafe {
                item.0
                    .as_mut_ptr()
                    .add(ROW_VTABLE)
                    .cast::<usize>()
                    .write((&raw const *table) as usize);
                trace(|| {
                    format!(
                        "push page {} item {}; vtable word {}",
                        page.number(),
                        words(item.address(), 4),
                        words(item.address() + ROW_VTABLE, 1)
                    )
                });
                (self.functions.push)(list, item.address());
            }
        }
        trace(|| "section added".to_owned());
        Ok(())
    }

    /// The client's page rows of `list`, in order.
    fn page_rows(&self, mem: &dyn Memory, list: usize) -> Result<Vec<ClientRow>, SidebarError> {
        let capacity = read(mem, list)?;
        let items = read(mem, list + 8)?;
        let len = read(mem, list + 16)?;
        if items == 0 || items % 8 != 0 || len == 0 || len > capacity || len > MAX_ITEMS {
            return Err(SidebarError::NotAList);
        }
        let mut rows = Vec::new();
        for index in 0..len {
            let item = items + index * ITEM_LEN;
            let item = match read(mem, item)? as u32 {
                // A page row's kind is 0 or 1.
                0 | 1 => item,
                OPEN_ROW => read(mem, item + OPEN_ROW_BOX)?,
                _ => continue,
            };
            // The vtable tells a page row from other rows, and from a box that holds none.
            if mem.word(item + ROW_VTABLE) != Some(self.row_vtable) {
                continue;
            }
            let captures = read(mem, item + ROW_BOX)?;
            let page = read(mem, captures + self.captures.page)? as u8;
            let icon = read(mem, item + ROW_ICON)? as u16;
            rows.push(ClientRow {
                item,
                captures,
                page,
                icon,
            });
        }
        Ok(rows)
    }

    /// A row of PhoeCord's, built by the client with a counted copy of `captures` that goes to
    /// [`CARRIER`]. Its vtable is still the client's.
    ///
    /// # Safety
    /// As [`Sidebar::extend`]; `captures` is a live page row's.
    unsafe fn page_row(
        &self,
        captures: usize,
        page: PhoeCordPage,
        label: &'static str,
        icon: u16,
        selected: bool,
    ) -> Item {
        let layout = self.captures;
        let mut copy = Captures([0; CAPTURES_MAX]);
        let to = copy.0.as_mut_ptr() as usize;
        let id = page.element_id();
        // No capacity: the client copies the text and frees nothing.
        let mut id = RustString {
            capacity: 0,
            text: id.as_ptr(),
            len: id.len(),
        };
        let mut label = SharedString::of(label);
        let mut item = Item([0; ITEM_LEN]);
        // SAFETY: forwarded from the caller's contract. Each destination is as large as what is
        // written and aligned to 8 or more. The copy's counts pass to the box the builder makes.
        unsafe {
            trace(|| {
                format!(
                    "clone_context {:#x} (to, {captures:#x})",
                    self.functions.clone_context as usize
                )
            });
            (self.functions.clone_context)(to, captures);
            trace(|| {
                format!(
                    "clone_weak {:#x}: weak {}",
                    self.functions.clone_weak as usize,
                    words(captures + layout.weak, 2)
                )
            });
            (self.functions.clone_weak)(to + layout.weak, captures + layout.weak);
            copy.0[layout.page] = CARRIER;
            trace(|| {
                format!(
                    "row {:#x}: copy {}",
                    self.functions.row as usize,
                    words(to, 12)
                )
            });
            (self.functions.row)(
                item.address(),
                (&raw mut id) as usize,
                (&raw mut label) as usize,
                usize::from(icon),
                usize::from(selected),
                0,
                copy.0.as_ptr() as usize,
            );
        }
        trace(|| format!("row built: item {}", words(item.address(), 22)));
        item
    }
}

/// A page row of the client's, as read from the list.
struct ClientRow {
    item: usize,
    captures: usize,
    page: u8,
    icon: u16,
}

/// Room for an item, aligned like the client's stack temporaries.
#[repr(C, align(16))]
struct Item([u8; ITEM_LEN]);

impl Item {
    /// An item of `kind` with every other byte zero.
    fn of_kind(kind: u32) -> Item {
        let mut item = Item([0; ITEM_LEN]);
        item.0[..4].copy_from_slice(&kind.to_ne_bytes());
        item
    }

    fn address(&mut self) -> usize {
        self.0.as_mut_ptr() as usize
    }
}

#[repr(C, align(16))]
struct Captures([u8; CAPTURES_MAX]);

/// A `String` as the row builder reads it.
#[repr(C)]
struct RustString {
    capacity: usize,
    text: *const u8,
    len: usize,
}

fn read(mem: &dyn Memory, at: usize) -> Result<usize, SidebarError> {
    mem.word(at).ok_or(SidebarError::Unreadable)
}

/// Whether the box at `at` looks like a page row's click: a context tag of 0 or 1, the three
/// counted pointers there, and a page the client has.
fn looks_like_captures(mem: &dyn Memory, at: usize, layout: &CaptureLayout) -> bool {
    let pointer = |offset: usize| {
        mem.word(at + offset)
            .is_some_and(|word| word != 0 && word % 8 == 0)
    };
    mem.word(at).is_some_and(|tag| tag <= 1)
        && layout.counted.iter().all(|offset| pointer(*offset))
        && pointer(layout.weak + 8)
        && mem
            .word(at + layout.page)
            .is_some_and(|page| (page as u8) < CLIENT_PAGES)
}

/// The client's three call slots, which the wrappers end in.
static CLIENT_CALLS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

/// A wrapper of one call slot: `PAGE` is the number of PhoeCord's page, 0 for a client row.
unsafe extern "C-unwind" fn forward<const PAGE: u8, const SLOT: usize>(
    data: usize,
    window: usize,
    app: usize,
    fourth: usize,
) -> usize {
    // Before the client's click, which draws again. Nothing here may unwind into the client.
    let _ = std::panic::catch_unwind(|| {
        let page = PhoeCordPage::of_number(PAGE);
        SELECTION.select(page);
        let plugin = page.and_then(PhoeCordPage::plugin);
        if crate::ui::plugin_pages::selected(plugin) {
            // The plugin answers from its own thread: watch the next frames for it.
            // SAFETY: a click runs on the client's UI thread, outside a draw.
            unsafe { crate::hooks::modal::watch_page(window) };
        }
    });
    let client = CLIENT_CALLS[SLOT].load(Ordering::Acquire);
    // SAFETY: a wrapper is only installed after `wrappers` stored the client's own function for
    // this slot, which takes what the wrapper was given.
    unsafe { std::mem::transmute::<usize, CallFn>(client)(data, window, app, fourth) }
}

fn calls<const PAGE: u8>() -> [usize; 3] {
    [
        forward::<PAGE, 0> as CallFn as usize,
        forward::<PAGE, 1> as CallFn as usize,
        forward::<PAGE, 2> as CallFn as usize,
    ]
}

/// PhoeCord's seven vtables, made once for the client's one: the client rows' first, then each
/// page's at its number.
fn wrappers(
    drop_in_place: usize,
    client: [usize; 3],
    size: usize,
) -> Result<&'static [VTable; 7], SidebarError> {
    static WRAPPERS: OnceLock<(usize, [usize; 3], usize, [VTable; 7])> = OnceLock::new();
    let (made_drop, made_for, made_size, tables) = WRAPPERS.get_or_init(|| {
        for (slot, call) in CLIENT_CALLS.iter().zip(client) {
            slot.store(call, Ordering::Release);
        }
        let table = |calls| VTable {
            drop_in_place,
            size,
            align: 8,
            calls,
        };
        let tables = [
            table(calls::<0>()),
            table(calls::<1>()),
            table(calls::<2>()),
            table(calls::<3>()),
            table(calls::<4>()),
            table(calls::<5>()),
            table(calls::<6>()),
        ];
        (drop_in_place, client, size, tables)
    });
    if (*made_drop, *made_for, *made_size) != (drop_in_place, client, size) {
        return Err(SidebarError::OtherVtable);
    }
    Ok(tables)
}

/// A `dyn Fn` vtable: drop glue, size, alignment, `call_once`, `call_mut`, `call`.
#[repr(C)]
struct VTable {
    drop_in_place: usize,
    size: usize,
    align: usize,
    calls: [usize; 3],
}

struct State {
    log: LogFn,
    breaker: Breaker,
    sidebar: Sidebar,
    host: Arc<Host>,
}

static STATE: OnceLock<State> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LOGGED: AtomicBool = AtomicBool::new(false);

/// # Safety
/// `list_function` must be the entry of the function the sidebar's render hands its finished list
/// to, in `r9`, of this running client ([`crate::found::SettingsSidebar`]), and `sidebar` made
/// from the same client.
pub unsafe fn prepare(
    set: &mut HookSet,
    list_function: usize,
    sidebar: Sidebar,
    host: Arc<Host>,
    log: LogFn,
) -> Result<(), HookError> {
    let state = State {
        log,
        breaker: Breaker::new("settings_sidebar"),
        sidebar,
        host,
    };
    if STATE.set(state).is_err() {
        return Err(HookError::Detour(
            "the settings sidebar hook is already prepared".into(),
        ));
    }
    // SAFETY: forwarded from the caller's contract; `entry` restores every argument register
    // and jumps to the original with the stack as it was.
    let hook = unsafe { set.add(list_function as *const (), entry as *const ()) }?;
    ORIGINAL.store(hook.original() as usize, Ordering::Release);
    Ok(())
}

/// The list is the fourth argument. Four pushes and `sub rsp, 0x28` leave the stack aligned for
/// the call; the original is then jumped to, so its stack arguments are where it looks for them.
#[unsafe(naked)]
unsafe extern "C" fn entry() {
    std::arch::naked_asm!(
        "push rcx",
        "push rdx",
        "push r8",
        "push r9",
        "sub rsp, 0x28",
        "mov rcx, r9",
        "call {hook}",
        "add rsp, 0x28",
        "pop r9",
        "pop r8",
        "pop rdx",
        "pop rcx",
        "jmp qword ptr [rip + {original}]",
        hook = sym on_entry,
        original = sym ORIGINAL,
    );
}

static ENTERED: AtomicBool = AtomicBool::new(false);

/// The log of the live trace (`PHOECORD_DIAG_TRACE` set): every call and pointer the section
/// uses is written just before it is used, so a crash leaves the last thing tried.
static TRACE: OnceLock<LogFn> = OnceLock::new();

fn trace(line: impl FnOnce() -> String) {
    if let Some(log) = TRACE.get() {
        log(&format!("settings trace: {}", line()));
    }
}

fn words(at: usize, count: usize) -> String {
    (0..count)
        .map(|i| match ProcessMemory.word(at + i * 8) {
            Some(w) => format!("{w:#x}"),
            None => "??".to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Called with the sidebar's finished list, before the original takes it.
extern "C" fn on_entry(list: usize) {
    let Some(state) = STATE.get() else { return };
    if std::env::var_os("PHOECORD_DIAG_TRACE").is_some() {
        let _ = TRACE.set(state.log.clone());
    }
    if !ENTERED.swap(true, Ordering::Relaxed) {
        (state.log)("settings sidebar: list hook entered (first call, before the original)");
    }
    if super::diag::sidebar() == super::diag::Mode::Pass {
        return;
    }
    state
        .breaker
        .guard(&state.log, || (), || add_section(state, list));
}

fn add_section(state: &State, list: usize) {
    let Some(labels) = state.host.sidebar_labels() else {
        return;
    };
    let pages = state.host.sidebar_pages();
    // SAFETY: forwarded from `prepare`'s contract. This is the client's UI thread, inside the
    // sidebar's render, and the list has not been given to the original yet.
    let added = unsafe {
        state
            .sidebar
            .extend(&ProcessMemory, list, &labels, &pages, SELECTION.current())
    };
    if !LOGGED.swap(true, Ordering::Relaxed) {
        (state.log)(&match added {
            Ok(()) => "settings sidebar: PhoeCord's section added".to_string(),
            Err(e) => format!("settings sidebar: nothing added ({e:?})"),
        });
    }
}

/// A click closure's call, as Windows x64 passes it: the box, the window, the app (and a fourth
/// register passed through).
type CallFn = unsafe extern "C-unwind" fn(usize, usize, usize, usize) -> usize;

#[cfg(test)]
mod stand_in;
#[cfg(test)]
mod tests;
