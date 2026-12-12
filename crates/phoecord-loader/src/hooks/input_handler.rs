//! The composer's draft, read from the client's memory with no call into the client (task P.29).
//!
//! The draft is the text of the composer editor's `RichTextState` entity: the client's own
//! `RichTextState::text_for_range` reads it as `[state+0x38]` (pointer) and `[state+0x40]` (byte
//! length) (Stable 2.0.101321, ledger 2026-12-12). Calling the editor's `InputHandler` to get it
//! crashed the client (the call leases the entity, and a lease of an entity already being
//! updated, or dropped, panics, and a panic aborts this client), so nothing here calls client
//! code: every step is a read through [`Memory`], which refuses an unreadable address instead
//! of faulting. A read that does not check out is skipped, never trusted.
//!
//! How the editor is found and read:
//!
//! 1. **The entity map, read as the client indexes it** ([`entity_slot`]): `App+0x28` is the map,
//!    its slots at `[map+0x8]` (count `[map+0x10]`), 24 bytes each: a tag byte (0 = holds its
//!    state), the version (the id's low half) at +4, the state's `Box<dyn Any>` at +8/+0x10. The
//!    slot index is the id's high half. A leased slot (tag 1, same version) is skipped.
//! 2. **The type, from bytes** ([`type_id_of`]): each `Any` vtable's `type_id` (vtable+0x18) is
//!    `mov rax,rcx; movups xmm0,[rip+X]; movups [rcx],xmm0; ret`; for `RichTextState` the
//!    16-byte id at `X` is followed by the type's name ([`RICH_TEXT_STATE`]). Only a state whose
//!    vtable's `type_id` loads that id is read as a `RichTextState`.
//! 3. **Which editor** ([`DraftReader`]): the window's input handler (a `(data, vtable)` pair
//!    in the window state, found by a read-only walk from the window, [`locate`]) holds the
//!    edited `Entity<RichTextState>` at its data's start (id, the entity map's `Weak`, the type
//!    id). That entity is taken as the composer's editor only when the composer view's render
//!    reaches the same entity reference ([`reaches`]), so a context menu's or a search field's
//!    editor is never counted. Once known, the editor is read by its id every round, with or
//!    without the handler; it is dropped when its slot is gone or the composer view changes and
//!    no longer reaches it.
//! 4. **The text** ([`rich_text`]): a heap pointer, a length of at most [`DRAFT_MAX`] bytes, the
//!    bytes readable and valid UTF-8.
//!
//! `PHOECORD_DRAFT_READER=off` turns the reader (and the counter) off; `=any` counts whichever
//! `RichTextState` has the input handler, without the composer check (for a live diagnosis).

use crate::hooks::abi::Memory;
use crate::hooks::guard::LogFn;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::time::{Duration, Instant};

/// The kill switch and mode: `off`, `any`, or unset (the composer's editor only).
pub const VAR: &str = "PHOECORD_DRAFT_READER";

/// The type name the client passes for the editor's state, which follows its type id in the
/// image (2.0.101321: id at image+0x14e3b590, name at image+0x14e3b5a0).
pub const RICH_TEXT_STATE: &[u8] = b"mana_gpui::components::rich_text::state::RichTextState";

/// The longest draft read, in bytes: 4000 characters of up to four bytes.
pub const DRAFT_MAX: usize = 4000 * 4;

/// `App`'s entity map (`lea rax,[app+0x28]` before every `EntityMap::get`).
const APP_ENTITIES: usize = 0x28;
/// In the map: the slots' pointer and count.
const MAP_SLOTS: usize = 0x8;
const MAP_LEN: usize = 0x10;
/// One slot: tag byte, version at +4, the state's data and vtable.
const SLOT_SIZE: usize = 24;
const SLOT_VERSION: usize = 4;
const SLOT_DATA: usize = 8;
const SLOT_VTABLE: usize = 0x10;
/// More slots than any app has: a count past it is not a map.
const MAX_SLOTS: usize = 1 << 22;

/// `Any::type_id` in a vtable.
const ANY_TYPE_ID: usize = 0x18;
/// `mov rax,rcx; movups xmm0,[rip+disp32]; movups [rcx],xmm0; ret`; `None` is the displacement.
const TYPE_ID_FN: [Option<u8>; 14] = [
    Some(0x48),
    Some(0x89),
    Some(0xc8),
    Some(0x0f),
    Some(0x10),
    Some(0x05),
    None,
    None,
    None,
    None,
    Some(0x0f),
    Some(0x11),
    Some(0x01),
    Some(0xc3),
];
/// Where the displacement is, and the end of the `movups` load it is relative to.
const TYPE_ID_DISP: usize = 6;
const TYPE_ID_RIP: usize = 10;

/// An `Entity` reference: id, the entity map's `Weak`, the 16-byte type id.
const ENTITY_MAP: usize = 8;
const ENTITY_TYPE: usize = 0x10;
const ENTITY_LEN: usize = 0x20;

/// In a `RichTextState`: its text, as `text_for_range` reads it.
const RICH_TEXT: usize = 0x38;
const RICH_LEN: usize = 0x40;

/// From a `PlatformInputHandler`'s first word (the app's cell) to its `Box<dyn InputHandler>`.
const HANDLER_PAIR: usize = 0x90;
/// Bytes read of the window, of a block one hop from it, then two.
const WINDOW_SCAN: usize = 0x3000;
const STATE_SCAN: usize = 0x1000;
const BLOCK_SCAN: usize = 0x400;
/// How many blocks the search for the handler reads at most.
const READS: usize = 40_000;
/// How often the handler is looked for while no editor is known, and after many misses.
const SEARCH_EVERY: Duration = Duration::from_secs(1);
const SLOW_EVERY: Duration = Duration::from_secs(5);
const SLOW_AFTER: u32 = 30;

/// The walk from the composer view: bytes of the view and of each entity state, of a block
/// behind a plain pointer, how deep, and how many reads.
const VIEW_SCAN: usize = 0x1000;
const WALK_STATE_SCAN: usize = 0x1000;
const WALK_BLOCK_SCAN: usize = 0x200;
const WALK_DEPTH: usize = 4;
/// Plain pointers (not entity references) are followed this many levels from the view.
const WALK_POINTER_DEPTH: usize = 2;
const WALK_READS: usize = 6000;

/// How many lines of one kind are logged.
const LOG_LINES: u32 = 40;

fn pointer_like(word: usize) -> bool {
    word > 0x1_0000 && word < 0x8000_0000_0000 && word.is_multiple_of(8)
}

fn word_at(bytes: &[u8], at: usize) -> usize {
    bytes
        .get(at..at + 8)
        .map_or(0, |b| usize::from_le_bytes(b.try_into().unwrap()))
}

/// What the entity map holds for an id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// The state is in its slot: its `Box<dyn Any>`.
    Live { state: usize, vtable: usize },
    /// The slot is the entity's but its state is out (the entity is being updated).
    Busy,
    /// No such entity now (dropped, the slot reused, or the map not readable).
    Gone,
}

/// The entity `id` in `app`'s entity map, read as the client's `EntityMap::get` indexes it.
pub fn entity_slot(mem: &dyn Memory, app: usize, id: usize) -> Slot {
    let map = app.wrapping_add(APP_ENTITIES);
    let (Some(slots), Some(len)) = (mem.word(map + MAP_SLOTS), mem.word(map + MAP_LEN)) else {
        return Slot::Gone;
    };
    let index = id >> 32;
    if id == 0 || !pointer_like(slots) || len > MAX_SLOTS || index >= len {
        return Slot::Gone;
    }
    let mut slot = [0u8; SLOT_SIZE];
    if !mem.read(slots + index * SLOT_SIZE, &mut slot) {
        return Slot::Gone;
    }
    let version = u32::from_le_bytes(slot[SLOT_VERSION..SLOT_VERSION + 4].try_into().unwrap());
    if version != id as u32 {
        return Slot::Gone;
    }
    if slot[0] != 0 {
        return Slot::Busy;
    }
    let (state, vtable) = (word_at(&slot, SLOT_DATA), word_at(&slot, SLOT_VTABLE));
    if !pointer_like(state) || vtable == 0 {
        return Slot::Gone;
    }
    Slot::Live { state, vtable }
}

/// The 16-byte type id an `Any` vtable's `type_id` returns, and where it is loaded from, read
/// from the function's bytes (it must be the [`TYPE_ID_FN`] shape, all of it in the image).
pub fn type_id_of(
    mem: &dyn Memory,
    image: &Range<usize>,
    vtable: usize,
) -> Option<(usize, [u8; 16])> {
    if !image.contains(&vtable) {
        return None;
    }
    let f = mem
        .word(vtable + ANY_TYPE_ID)
        .filter(|f| image.contains(f))?;
    let mut code = [0u8; TYPE_ID_FN.len()];
    if !mem.read(f, &mut code) {
        return None;
    }
    let shaped = code
        .iter()
        .zip(TYPE_ID_FN)
        .all(|(b, want)| want.is_none_or(|w| *b == w));
    if !shaped {
        return None;
    }
    let disp = i32::from_le_bytes(code[TYPE_ID_DISP..TYPE_ID_DISP + 4].try_into().unwrap());
    let at = (f + TYPE_ID_RIP).checked_add_signed(disp as isize)?;
    if !image.contains(&at) {
        return None;
    }
    let mut id = [0u8; 16];
    mem.read(at, &mut id).then_some((at, id))
}

/// Whether the type id at `at` is `RichTextState`'s: its name follows it.
fn names_rich_text_state(mem: &dyn Memory, at: usize) -> bool {
    let mut name = [0u8; RICH_TEXT_STATE.len()];
    mem.read(at + 16, &mut name) && name == RICH_TEXT_STATE
}

/// Why a state's text was not taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BadText {
    Unreadable,
    TooLong(usize),
    BadPointer(usize),
    NotUtf8,
}

/// The text of a `RichTextState` at `state`: the pointer and length `text_for_range` reads,
/// checked (length at most [`DRAFT_MAX`], a heap pointer, readable, UTF-8).
pub fn rich_text(mem: &dyn Memory, state: usize) -> Result<String, BadText> {
    let (Some(ptr), Some(len)) = (mem.word(state + RICH_TEXT), mem.word(state + RICH_LEN)) else {
        return Err(BadText::Unreadable);
    };
    if len > DRAFT_MAX {
        return Err(BadText::TooLong(len));
    }
    if len == 0 {
        return Ok(String::new());
    }
    if !(0x1_0000..0x8000_0000_0000).contains(&ptr) {
        return Err(BadText::BadPointer(ptr));
    }
    let mut bytes = vec![0u8; len];
    if !mem.read(ptr, &mut bytes) {
        return Err(BadText::Unreadable);
    }
    String::from_utf8(bytes).map_err(|_| BadText::NotUtf8)
}

/// An `Entity` reference read from memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntityRef {
    pub id: usize,
    /// The entity map's `Weak`, shared by every entity of the app.
    pub map: usize,
    pub ty: [u8; 16],
}

impl EntityRef {
    fn read(mem: &dyn Memory, at: usize) -> Option<EntityRef> {
        let mut b = [0u8; ENTITY_LEN];
        mem.read(at, &mut b).then(|| EntityRef {
            id: word_at(&b, 0),
            map: word_at(&b, ENTITY_MAP),
            ty: b[ENTITY_TYPE..ENTITY_LEN].try_into().unwrap(),
        })
    }
}

/// What a walk from the composer view found.
#[derive(Debug, PartialEq, Eq)]
pub enum Reach {
    /// The entity reference, at the offsets from the view (`e` for an entity hop, `p` for a
    /// pointer).
    Found(String),
    /// Not within reach: how many blocks were read.
    NotFound(usize),
}

/// Whether the memory reachable from `view` holds a reference to entity `id` of map `map`:
/// the view and the states of the entities it refers to ([`WALK_DEPTH`] entity hops, their
/// states found in the entity map) first, then blocks behind plain heap pointers (two hops from
/// the view, one from an entity's state), which is how a view keeps children in `Rc`s and
/// `Vec`s. Reads only, at most [`WALK_READS`] blocks.
pub fn reaches(
    mem: &dyn Memory,
    image: &Range<usize>,
    app: usize,
    view: usize,
    (id, map): (usize, usize),
) -> Reach {
    struct Block {
        base: usize,
        /// Entity hops, and plain pointer hops since the last entity.
        depth: usize,
        pointers: usize,
        scan: usize,
        path: String,
    }
    let mut states = VecDeque::from([Block {
        base: view,
        depth: 0,
        pointers: 0,
        scan: VIEW_SCAN,
        path: String::new(),
    }]);
    let mut blocks: VecDeque<Block> = VecDeque::new();
    let mut seen = HashSet::from([view]);
    let mut entities = HashSet::new();
    let mut reads = 0usize;
    let mut buf = vec![0u8; VIEW_SCAN.max(WALK_STATE_SCAN)];
    while let Some(b) = states.pop_front().or_else(|| blocks.pop_front()) {
        if reads >= WALK_READS {
            break;
        }
        reads += 1;
        // A block near the end of its mapping: read a smaller piece of it.
        let Some(n) = [b.scan, WALK_BLOCK_SCAN]
            .into_iter()
            .find(|n| mem.read(b.base, &mut buf[..*n]))
        else {
            continue;
        };
        let bytes = &buf[..n];
        let pointer_hops = if b.depth == 0 { WALK_POINTER_DEPTH } else { 1 };
        for off in (0..n.saturating_sub(15)).step_by(8) {
            let (w, next) = (word_at(bytes, off), word_at(bytes, off + 8));
            if next == map && w != 0 {
                if w == id {
                    return Reach::Found(format!("{} +{off:#x}", b.path));
                }
                if b.depth < WALK_DEPTH
                    && entities.insert(w)
                    && let Slot::Live { state, .. } = entity_slot(mem, app, w)
                    && seen.insert(state)
                {
                    states.push_back(Block {
                        base: state,
                        depth: b.depth + 1,
                        pointers: 0,
                        scan: WALK_STATE_SCAN,
                        path: format!("{} +{off:#x}e", b.path),
                    });
                }
            } else if b.pointers < pointer_hops
                && pointer_like(w)
                && !image.contains(&w)
                && seen.insert(w)
            {
                blocks.push_back(Block {
                    base: w,
                    depth: b.depth,
                    pointers: b.pointers + 1,
                    scan: WALK_BLOCK_SCAN,
                    path: format!("{} +{off:#x}p", b.path),
                });
            }
        }
    }
    Reach::NotFound(reads)
}

/// Whether `cell` is the `Weak<AppCell>` a `PlatformInputHandler` of this app holds in its first
/// word: a heap pointer a little below the `&mut App` the client's code derives from it (the
/// wrapper at image+0x9de5d00 passes `cell + 0x80` on as the app).
fn is_app_cell(cell: usize, app: usize) -> bool {
    pointer_like(cell) && app > cell && app - cell < 0x1000
}

/// A vtable of a trait object: a drop function (or none), a size, a power-of-two alignment,
/// then method pointers into the image.
fn vtable_like(mem: &dyn Memory, image: &Range<usize>, vt: usize) -> bool {
    if !image.contains(&vt) || !vt.is_multiple_of(8) {
        return false;
    }
    let w = |i: usize| mem.word(vt + 8 * i);
    let (Some(drop), Some(size), Some(align)) = (w(0), w(1), w(2)) else {
        return false;
    };
    (drop == 0 || image.contains(&drop))
        && (8..0x400).contains(&size)
        && matches!(align, 8 | 16)
        && (0..6).all(|i| w(3 + i).is_some_and(|f| image.contains(&f)))
}

/// Every place, reachable from the window within two hops, that holds a
/// `PlatformInputHandler`'s `Box<dyn InputHandler>`: the client's `handle_ime_composition`
/// (image+0xd411410) and the wrapper it calls (image+0x9de5d00) read the app's cell in the first
/// word and the `(data, vtable)` pair at `+0x90`, kept in the window's state at `+0x220`.
/// Reads only.
pub fn locate(mem: &dyn Memory, image: &Range<usize>, window: usize, app: usize) -> Vec<usize> {
    let mut queue = VecDeque::from([(window, 0usize)]);
    let mut seen = HashSet::from([window]);
    let mut found = Vec::new();
    let (mut reads, mut buf) = (0usize, vec![0u8; WINDOW_SCAN]);
    while let Some((base, depth)) = queue.pop_front() {
        let n = [WINDOW_SCAN, STATE_SCAN, BLOCK_SCAN][depth];
        if reads >= READS || !mem.read(base, &mut buf[..n]) {
            continue;
        }
        reads += 1;
        let word = |i: usize| word_at(&buf, i);
        for off in (HANDLER_PAIR..n - 8).step_by(8) {
            let (d, vt) = (word(off), word(off + 8));
            if pointer_like(d)
                && !image.contains(&d)
                && image.contains(&vt)
                && is_app_cell(word(off - HANDLER_PAIR), app)
                && !found.contains(&(base + off))
                && vtable_like(mem, image, vt)
            {
                found.push(base + off);
            }
        }
        if depth + 1 < 3 {
            for off in (0..n).step_by(8) {
                let w = word(off);
                if pointer_like(w) && !image.contains(&w) && seen.insert(w) {
                    queue.push_back((w, depth + 1));
                }
            }
        }
    }
    found
}

/// What the kill switch asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The composer's editor only (the default).
    Composer,
    /// Any `RichTextState` with the input handler (diagnosis).
    AnyEditor,
}

impl Mode {
    /// The mode [`VAR`] names; `None` when it switches the reader off.
    pub fn from_env() -> Option<Mode> {
        Self::from_value(std::env::var(VAR).ok().as_deref())
    }

    pub fn from_value(value: Option<&str>) -> Option<Mode> {
        match value.map(str::trim) {
            Some("off" | "0" | "false" | "no") => None,
            Some("any") => Some(Mode::AnyEditor),
            _ => Some(Mode::Composer),
        }
    }
}

/// What one fetch gives the counter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Draft {
    /// The editor's text now.
    Text(String),
    /// Nothing new this round (the editor is being updated, or its text did not check out):
    /// keep what is shown.
    Keep,
    /// No editor known: show nothing.
    Nothing,
}

/// The editor of the composer, once known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Editor {
    id: usize,
    map: usize,
}

/// The reader: [`DraftReader::prepare`] in the composer's render (where the view is valid),
/// [`DraftReader::fetch`] after frames. Both read memory only.
pub struct DraftReader {
    mode: Mode,
    image: Range<usize>,
    /// `RichTextState`'s type id, once a vtable's `type_id` loaded it with the name after it.
    rich: Option<[u8; 16]>,
    /// Vtables already judged: whether they are `RichTextState`'s.
    vtables: HashMap<usize, bool>,
    editor: Option<Editor>,
    /// An editor the handler holds that the composer has not been checked to reach yet.
    pending: Option<Editor>,
    /// Ids the composer's walk judged, and the view they were judged for.
    verdicts: HashMap<usize, bool>,
    view: usize,
    /// Where the handler pair was found, read first on every round.
    home: Option<usize>,
    searched: Option<Instant>,
    tries: u32,
    logged: HashSet<String>,
    lines: HashMap<&'static str, u32>,
}

impl DraftReader {
    /// A reader for the running exe's image, as [`VAR`] asks; `None` when it is switched off or
    /// there is no image.
    pub fn from_env() -> Option<Self> {
        Some(Self::new(Mode::from_env()?, image_range()?))
    }

    pub fn new(mode: Mode, image: Range<usize>) -> Self {
        DraftReader {
            mode,
            image,
            rich: None,
            vtables: HashMap::new(),
            editor: None,
            pending: None,
            verdicts: HashMap::new(),
            view: 0,
            home: None,
            searched: None,
            tries: 0,
            logged: HashSet::new(),
            lines: HashMap::new(),
        }
    }

    /// For the log: the editor and where its handler was found.
    pub fn describe(&self) -> String {
        match (self.editor, self.home) {
            (Some(e), home) => format!(
                "editor entity {:#x}, handler pair at {:#x}",
                e.id,
                home.unwrap_or(0)
            ),
            (None, _) => "no editor yet".to_owned(),
        }
    }

    fn once(&mut self, log: &LogFn, line: String) {
        if self.logged.insert(line.clone()) {
            log(&format!("draft reader: {line}"));
        }
    }

    /// A line of a kind that repeats, at most [`LOG_LINES`] of it.
    fn some(&mut self, log: &LogFn, kind: &'static str, line: String) {
        let n = self.lines.entry(kind).or_insert(0);
        *n += 1;
        if *n <= LOG_LINES {
            log(&format!("draft reader: {line}"));
        }
    }

    /// Whether the state's vtable is `RichTextState`'s.
    fn is_rich(&mut self, mem: &dyn Memory, vtable: usize) -> bool {
        if let Some(known) = self.vtables.get(&vtable) {
            return *known;
        }
        let rich = match type_id_of(mem, &self.image, vtable) {
            Some((_, id)) if self.rich == Some(id) => true,
            Some((at, id)) if self.rich.is_none() && names_rich_text_state(mem, at) => {
                self.rich = Some(id);
                true
            }
            _ => false,
        };
        if self.vtables.len() < 4096 {
            self.vtables.insert(vtable, rich);
        }
        rich
    }

    /// The `RichTextState` entity the handler pair at `loc` edits, when every check passes: the
    /// pair is a `PlatformInputHandler` of this app, its data starts with an entity reference
    /// whose state is in the map now and whose vtable's type id is `RichTextState`'s and equals
    /// the reference's own.
    fn editor_at(&mut self, mem: &dyn Memory, app: usize, loc: usize) -> Option<Editor> {
        let cell = mem.word(loc.checked_sub(HANDLER_PAIR)?)?;
        let (data, vt) = (mem.word(loc)?, mem.word(loc + 8)?);
        if !is_app_cell(cell, app) || !pointer_like(data) || self.image.contains(&data) {
            return None;
        }
        if !self.image.contains(&vt) {
            return None;
        }
        let r = EntityRef::read(mem, data)?;
        if !pointer_like(r.map) {
            return None;
        }
        let Slot::Live { vtable, .. } = entity_slot(mem, app, r.id) else {
            return None;
        };
        (self.is_rich(mem, vtable) && self.rich == Some(r.ty)).then_some(Editor {
            id: r.id,
            map: r.map,
        })
    }

    /// Takes `found` as the editor, or holds it for the composer's check.
    fn consider(&mut self, found: Editor, log: &LogFn) {
        if self.editor == Some(found) {
            return;
        }
        match (self.mode, self.verdicts.get(&found.id)) {
            (Mode::AnyEditor, _) | (Mode::Composer, Some(true)) => {
                self.editor = Some(found);
                self.pending = None;
                self.once(log, format!("editor: entity {:#x}", found.id));
            }
            (Mode::Composer, Some(false)) => {}
            (Mode::Composer, None) => self.pending = Some(found),
        }
    }

    /// In the composer's render: checks that the composer reaches the editor the handler holds
    /// (and, when the view changed, the editor known), by reading memory from the view.
    pub fn prepare(&mut self, mem: &dyn Memory, view: usize, app: usize, log: &LogFn) {
        if view == 0 || app == 0 || self.mode == Mode::AnyEditor {
            return;
        }
        if view != self.view {
            self.view = view;
            self.verdicts.clear();
            // A new composer view: the editor known is kept only if this one reaches it.
            if let Some(e) = self.editor.take() {
                self.pending = Some(e);
            }
        }
        let Some(p) = self.pending.take() else {
            return;
        };
        let reach = reaches(mem, &self.image, app, view, (p.id, p.map));
        let yes = matches!(reach, Reach::Found(_));
        self.verdicts.insert(p.id, yes);
        match reach {
            Reach::Found(path) => {
                self.editor = Some(p);
                self.once(log, format!("editor: entity {:#x}, reached from the composer at{path}", p.id));
            }
            Reach::NotFound(reads) => self.once(
                log,
                format!(
                    "the handler's editor {:#x} is not the composer's (not reached in {reads} blocks)",
                    p.id
                ),
            ),
        }
    }

    /// After a frame: the editor's text, read by its id; the handler looked at for a new editor.
    pub fn fetch(&mut self, mem: &dyn Memory, app: usize, window: usize, log: &LogFn) -> Draft {
        if app == 0 {
            return Draft::Keep;
        }
        // The handler's slot, found before: who has the input handler now.
        if let Some(home) = self.home
            && let Some(found) = self.editor_at(mem, app, home)
        {
            self.consider(found, log);
        }
        if self.editor.is_none() && self.pending.is_none() {
            self.search(mem, app, window, log);
        }
        let Some(editor) = self.editor else {
            return Draft::Nothing;
        };
        match entity_slot(mem, app, editor.id) {
            Slot::Live { state, vtable } => {
                if !self.is_rich(mem, vtable) {
                    self.once(
                        log,
                        format!(
                            "editor {:#x}: its state is not a RichTextState now",
                            editor.id
                        ),
                    );
                    self.editor = None;
                    return Draft::Nothing;
                }
                match rich_text(mem, state) {
                    Ok(text) => Draft::Text(text),
                    Err(why) => {
                        self.some(
                            log,
                            "bad text",
                            format!("editor {:#x}: text not taken ({why:?})", editor.id),
                        );
                        Draft::Keep
                    }
                }
            }
            Slot::Busy => Draft::Keep,
            Slot::Gone => {
                self.once(
                    log,
                    format!("editor {:#x} is gone; waiting for the next one", editor.id),
                );
                self.editor = None;
                Draft::Nothing
            }
        }
    }

    /// Looks for the handler's slot from the window, at most every [`SEARCH_EVERY`].
    fn search(&mut self, mem: &dyn Memory, app: usize, window: usize, log: &LogFn) {
        if window == 0 {
            return;
        }
        let every = if self.tries >= SLOW_AFTER {
            SLOW_EVERY
        } else {
            SEARCH_EVERY
        };
        if self.searched.is_some_and(|t| t.elapsed() < every) {
            return;
        }
        self.searched = Some(Instant::now());
        self.tries = self.tries.saturating_add(1);
        let all = locate(mem, &self.image, window, app);
        let mut best = None;
        for loc in all {
            if let Some(found) = self.editor_at(mem, app, loc) {
                self.some(
                    log,
                    "pair",
                    format!(
                        "handler pair at {loc:#x} edits RichTextState {:#x}",
                        found.id
                    ),
                );
                let composer = self.verdicts.get(&found.id) != Some(&false);
                if best.is_none() || composer {
                    best = Some((loc, found));
                }
            }
        }
        match best {
            Some((loc, found)) => {
                self.home = Some(loc);
                self.tries = 0;
                self.consider(found, log);
            }
            None => {
                if self.tries == 1 || self.tries.is_power_of_two() {
                    self.once(
                        log,
                        format!("try {}: no editor with the input handler yet", self.tries),
                    );
                }
            }
        }
    }
}

/// The running exe's mapped image.
#[cfg(windows)]
fn image_range() -> Option<Range<usize>> {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    // SAFETY: a null name is the host exe, mapped for the life of the process; its headers are in
    // the first page.
    unsafe {
        let base = GetModuleHandleW(std::ptr::null()) as usize;
        if base == 0 {
            return None;
        }
        let nt = base + std::ptr::read_unaligned((base + 0x3c) as *const u32) as usize;
        let size = std::ptr::read_unaligned((nt + 0x18 + 0x38) as *const u32) as usize;
        Some(base..base + size)
    }
}

#[cfg(not(windows))]
fn image_range() -> Option<Range<usize>> {
    None
}
