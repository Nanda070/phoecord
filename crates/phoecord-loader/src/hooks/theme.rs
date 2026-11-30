//! The live theme palette on the running Phoenix (task 2.3.1): [`write_theme`] chases
//! `App::global::<ManaTheme>()`'s return value (found by [`crate::locators::theme::find`]) to the
//! live palette and writes a loaded [`Theme`]'s colours into it by token name
//! ([`crate::theme::tokens`]).
//!
//! `phoecord-recon` ("ManaTheme's colour fields found", 2026-11-27) read the return value `P` as:
//!
//! ```text
//! tag   = *(u64*)(P + 0x10)
//! inner = *(u64*)(P + 0x18)
//! palette = tag == 0 ? inner
//!         : tag == 2 ? inner + 0x10   // an ArcInner<…>: strong, weak, then the data
//!         :            inner + 0x40   // tag 1
//! colour(token) = *(u32*)(palette + 4 * token_index)
//! ```
//!
//! checked against two independent read sites that agree on all three tags. The palette is
//! `u32 colours[749]`, `0xRRGGBBAA` packed per colour ([`super::super::theme::Hsla::to_packed_rgba`]
//! builds that value from a loaded theme's `Hsla`).
//!
//! [`prepare`] (Windows x64) puts an inline detour on the accessor that runs [`dump`] on the first
//! call (the live tag and the first default colours, to the loader log) and [`paint`] after every
//! return, under a breaker of its own; a refusal turns off only this hook. The accessor's calling
//! convention (`rcx` = the app, the global in `rax`) is **assumed**, not read: see `Accessor`.
//!
//! **Not run on Phoenix (2.5.1).** The recon notes flag two things a live run has to confirm
//! before this writes anything for real: which tag is live at rest (1 and 2 are two ways the same
//! palette is held — this code handles both, but only a live dump says which is normal), and that
//! writing through the global's own copy (not a copy mid-animation in the `0x8bb8730` queue) is
//! actually safe. [`palette_address`] and [`write_theme`] are read/write-through-an-abstraction
//! and covered by tests on plain buffers; nothing here has run against the real client yet.

use crate::hooks::abi::Memory;
use crate::theme::{Theme, tokens};
use std::fmt;

/// Offset of the tag/discriminant inside the value `App::global::<ManaTheme>()` returns.
pub const TAG_OFFSET: usize = 0x10;
/// Offset of the inner pointer, next to the tag.
pub const INNER_OFFSET: usize = 0x18;

/// [`Memory`] plus the one write primitive this hook needs; nothing else in the loader writes
/// client memory from a plain offset today, so this stays local rather than growing `abi::Memory`
/// for every future writer.
pub trait MemoryWrite: Memory {
    /// Writes `value` at `addr`; `false` when the write was refused (e.g. the page is not
    /// writable, or the address is outside the image).
    fn write_u32(&self, addr: usize, value: u32) -> bool;
}

/// Why the palette could not be reached or written.
#[derive(Debug, PartialEq, Eq)]
pub enum ThemeHookError {
    /// A read at this address was refused.
    Unreadable(usize),
    /// The tag was neither 0, 1 nor 2 — the recon notes' three known shapes.
    UnknownTag(usize),
}

impl fmt::Display for ThemeHookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ThemeHookError::Unreadable(addr) => write!(f, "cannot read the palette at {addr:#x}"),
            ThemeHookError::UnknownTag(tag) => {
                write!(f, "unknown ManaTheme tag {tag} (expected 0, 1 or 2)")
            }
        }
    }
}

impl std::error::Error for ThemeHookError {}

/// The palette's offset from `inner`, for a given tag; the three shapes the recon notes confirm.
fn palette_offset_for_tag(tag: usize) -> Result<usize, ThemeHookError> {
    match tag {
        0 => Ok(0),
        2 => Ok(0x10),
        1 => Ok(0x40),
        other => Err(ThemeHookError::UnknownTag(other)),
    }
}

/// Where the palette is, and which of the three known shapes held it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaletteRef {
    /// The tag at [`TAG_OFFSET`].
    pub tag: usize,
    /// The address of the first of the 749 colours.
    pub palette: usize,
}

/// Chases `App::global::<ManaTheme>()`'s return value `global_ptr` to the live palette, and says
/// which tag held it.
pub fn palette_ref(mem: &impl Memory, global_ptr: usize) -> Result<PaletteRef, ThemeHookError> {
    let tag = mem
        .word(global_ptr + TAG_OFFSET)
        .ok_or(ThemeHookError::Unreadable(global_ptr + TAG_OFFSET))?;
    let inner = mem
        .word(global_ptr + INNER_OFFSET)
        .ok_or(ThemeHookError::Unreadable(global_ptr + INNER_OFFSET))?;
    let palette = inner
        .checked_add(palette_offset_for_tag(tag)?)
        .ok_or(ThemeHookError::Unreadable(inner))?;
    Ok(PaletteRef { tag, palette })
}

/// Chases `App::global::<ManaTheme>()`'s return value `global_ptr` to the live palette's address
/// (the first of its 749 `u32` colours).
pub fn palette_address(mem: &impl Memory, global_ptr: usize) -> Result<usize, ThemeHookError> {
    palette_ref(mem, global_ptr).map(|p| p.palette)
}

fn read_u32(mem: &impl Memory, addr: usize) -> Option<u32> {
    let mut buf = [0u8; 4];
    mem.read(addr, &mut buf).then(|| u32::from_le_bytes(buf))
}

/// The palette's own bounds are checked before anything is written: both ends must be readable,
/// so a return value of another shape that still happens to hold a tag 0, 1 or 2 fails here
/// instead of being written through.
fn check_bounds(mem: &impl Memory, palette: usize) -> Result<(), ThemeHookError> {
    for index in [0, tokens::TOKEN_COUNT - 1] {
        let addr = palette + 4 * index;
        read_u32(mem, addr).ok_or(ThemeHookError::Unreadable(addr))?;
    }
    Ok(())
}

/// What a theme sets, resolved once to palette slots: `(token index, packed 0xRRGGBBAA)`, by
/// index. A theme field with no matching token is dropped (most themes set only a few of the 749).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resolved(Vec<(usize, u32)>);

impl Resolved {
    pub fn of(theme: &Theme) -> Resolved {
        let mut slots: Vec<(usize, u32)> = theme
            .colors
            .iter()
            .filter_map(|(name, color)| Some((tokens::token_index(name)?, color.to_packed_rgba())))
            .collect();
        slots.sort_unstable();
        Resolved(slots)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Writes every slot at `palette`; returns how many writes were accepted.
    fn write_all(&self, mem: &impl MemoryWrite, palette: usize) -> usize {
        self.0
            .iter()
            .filter(|&&(index, value)| mem.write_u32(palette + 4 * index, value))
            .count()
    }
}

/// What [`paint`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Painted {
    /// The first and last of the theme's colours were already in the palette: nothing written.
    Already,
    /// This many colours were written.
    Written(usize),
}

/// Writes `resolved` into the live palette behind `global_ptr` unless it is already there (its
/// first and last colour are the cheap test: the accessor runs very often, so a call that finds
/// the palette painted costs a handful of reads). A refused write is not counted.
pub fn paint(
    mem: &impl MemoryWrite,
    global_ptr: usize,
    resolved: &Resolved,
) -> Result<Painted, ThemeHookError> {
    let (Some(first), Some(last)) = (resolved.0.first(), resolved.0.last()) else {
        return Ok(Painted::Written(0));
    };
    let palette = palette_address(mem, global_ptr)?;
    check_bounds(mem, palette)?;
    let is_set = |&(index, value): &(usize, u32)| read_u32(mem, palette + 4 * index) == Some(value);
    if is_set(first) && is_set(last) {
        return Ok(Painted::Already);
    }
    Ok(Painted::Written(resolved.write_all(mem, palette)))
}

/// Writes every colour `theme` sets that matches a real Phoenix token ([`tokens::token_index`]);
/// a theme field with no matching token is skipped, not an error (most themes will set only a
/// few of the 749). Returns how many colours were actually written.
pub fn write_theme(
    mem: &impl MemoryWrite,
    global_ptr: usize,
    theme: &Theme,
) -> Result<usize, ThemeHookError> {
    let resolved = Resolved::of(theme);
    if resolved.is_empty() {
        return Ok(0);
    }
    let palette = palette_address(mem, global_ptr)?;
    check_bounds(mem, palette)?;
    Ok(resolved.write_all(mem, palette))
}

/// How many default colours the first call's dump lists.
pub const DUMP_COLOURS: usize = 24;

/// One line for the loader log, the first time the accessor returns: the live tag, where the
/// palette is, and the first `count` colours as the client itself left them, by token name. The
/// 2.5.1 run reads which tag is normal and what the defaults are from it (the defaults are the
/// only way to build a true no-op default theme).
pub fn dump(mem: &impl Memory, global_ptr: usize, count: usize) -> Result<String, ThemeHookError> {
    let found = palette_ref(mem, global_ptr)?;
    check_bounds(mem, found.palette)?;
    let count = count.min(tokens::TOKEN_COUNT);
    let mut line = format!(
        "tag {} (0, 1 or 2 are known), palette at {:#x}, first {count} of {} colours:",
        found.tag,
        found.palette,
        tokens::TOKEN_COUNT
    );
    for index in 0..count {
        let addr = found.palette + 4 * index;
        let value = read_u32(mem, addr).ok_or(ThemeHookError::Unreadable(addr))?;
        line.push_str(&format!(
            " {}={value:08x}",
            tokens::token_name(index).unwrap_or("?")
        ));
    }
    Ok(line)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::{ID, prepare};

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::{DUMP_COLOURS, MemoryWrite, Painted, Resolved, dump, paint};
    use crate::hook::{HookError, HookSet};
    use crate::hooks::detour::ProcessMemory;
    use crate::hooks::guard::{Breaker, LogFn};
    use crate::theme::Theme;
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use windows_sys::Win32::System::{
        Diagnostics::Debug::WriteProcessMemory, Threading::GetCurrentProcess,
    };

    /// Id in the loader log, and the name of this hook's own breaker.
    pub const ID: &str = "theme";

    impl MemoryWrite for ProcessMemory {
        fn write_u32(&self, addr: usize, value: u32) -> bool {
            if addr == 0 {
                return false;
            }
            let bytes = value.to_le_bytes();
            let mut done = 0usize;
            // SAFETY: `WriteProcessMemory` on our own process copies from `bytes` (valid for
            // four bytes) and reports an unwritable page as a failure instead of faulting.
            let ok = unsafe {
                WriteProcessMemory(
                    GetCurrentProcess(),
                    addr as *const c_void,
                    bytes.as_ptr().cast(),
                    bytes.len(),
                    &mut done,
                )
            };
            ok != 0 && done == bytes.len()
        }
    }

    /// `App::global::<ManaTheme>(&App) -> &ManaTheme`: the app in `rcx`, the global in `rax`.
    /// **Assumed, not read:** the recon notes name only the return value and the app check
    /// (`cmp [rcx+0x4d0], 0`); the four register arguments are passed through whatever the
    /// function takes, and a hidden return slot would still come back in `rax`. A different shape
    /// shows in the first call's dump (or fails the palette's bounds check) and turns this hook
    /// off. TODO(2.5.1 / `phoecord-recon`): confirm the argument count and the return shape.
    type Accessor = unsafe extern "C-unwind" fn(usize, usize, usize, usize) -> usize;

    struct State {
        resolved: Resolved,
        log: LogFn,
        breaker: Breaker,
        dumped: AtomicBool,
        /// Set by the first refusal: the original keeps running, nothing more is read or written.
        off: AtomicBool,
    }

    static STATE: OnceLock<State> = OnceLock::new();
    static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

    /// Prepares the detour over `App::global::<ManaTheme>()` at `target` (not active until the
    /// set is installed), painting `theme` after each return. Works once per process. A theme
    /// that sets no real token is not worth a detour on a function this hot, so it is refused.
    ///
    /// # Safety
    /// `target` is the entry of that accessor, located by [`crate::locators::theme::find`], with
    /// enough relocatable bytes at its start.
    pub unsafe fn prepare(
        set: &mut HookSet,
        target: usize,
        theme: &Theme,
        log: LogFn,
    ) -> Result<(), HookError> {
        let resolved = Resolved::of(theme);
        if resolved.is_empty() {
            return Err(HookError::Detour(
                "the theme sets no Phoenix palette token".into(),
            ));
        }
        let state = State {
            resolved,
            log,
            breaker: Breaker::new(ID),
            dumped: AtomicBool::new(false),
            off: AtomicBool::new(false),
        };
        if STATE.set(state).is_err() {
            return Err(HookError::Detour(
                "the theme detour is already prepared".into(),
            ));
        }
        // SAFETY: forwarded from the caller's contract; `entry` passes every argument to the
        // original and returns what it returns.
        let hook = unsafe { set.add(target as *const (), entry as Accessor as *const ()) }?;
        // Stored before the set is installed, so the detour never runs without it.
        ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }

    unsafe extern "C-unwind" fn entry(a: usize, b: usize, c: usize, d: usize) -> usize {
        // SAFETY: the trampoline of the function this detour covers, stored before the detour
        // was enabled; the arguments are the client's own.
        let ret = unsafe {
            let original: Accessor = std::mem::transmute(ORIGINAL.load(Ordering::Acquire));
            original(a, b, c, d)
        };
        if let Some(state) = STATE.get() {
            apply(state, ret);
        }
        ret
    }

    /// Dumps on the first call, then paints. A refusal turns off this hook only.
    fn apply(state: &State, global_ptr: usize) {
        if state.off.load(Ordering::Relaxed) || global_ptr == 0 {
            return;
        }
        state.breaker.guard(
            &state.log,
            || (),
            || {
                if !state.dumped.swap(true, Ordering::Relaxed) {
                    match dump(&ProcessMemory, global_ptr, DUMP_COLOURS) {
                        Ok(line) => (state.log)(&format!("{ID}: first call: {line}")),
                        Err(e) => {
                            (state.log)(&format!("{ID}: off ({e})"));
                            state.off.store(true, Ordering::Relaxed);
                            return;
                        }
                    }
                }
                match paint(&ProcessMemory, global_ptr, &state.resolved) {
                    Ok(Painted::Already) => {}
                    Ok(Painted::Written(n)) => {
                        (state.log)(&format!(
                            "{ID}: wrote {n} of {} colours",
                            state.resolved.len()
                        ));
                    }
                    Err(e) => {
                        (state.log)(&format!("{ID}: off ({e})"));
                        state.off.store(true, Ordering::Relaxed);
                    }
                }
            },
        );
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::theme::Theme;
        use std::hint::black_box;
        use std::sync::{Arc, Mutex};

        /// A stand-in global: tag 0 at +0x10, the palette (749 words) right behind the header.
        struct Fake {
            global: Box<[u64; 0x20]>,
            palette: Box<[u32; 749]>,
        }

        static FAKE: OnceLock<usize> = OnceLock::new();

        /// A stand-in with the accessor's shape: ignores its arguments, returns the global.
        #[inline(never)]
        unsafe extern "C-unwind" fn stand_in(_a: usize, _b: usize, _c: usize, _d: usize) -> usize {
            black_box(*FAKE.get().unwrap())
        }

        #[test]
        fn the_detour_dumps_once_then_paints_and_a_bad_shape_turns_only_it_off() {
            let mut fake = Fake {
                global: Box::new([0; 0x20]),
                palette: Box::new([0x11223344; 749]),
            };
            fake.global[2] = 0; // tag 0
            fake.global[3] = fake.palette.as_ptr() as u64;
            FAKE.set(fake.global.as_ptr() as usize).unwrap();

            let lines: Arc<Mutex<Vec<String>>> = Arc::default();
            let log: LogFn = {
                let lines = lines.clone();
                Arc::new(move |l: &str| lines.lock().unwrap().push(l.into()))
            };
            let (theme, problems) = Theme::from_toml(
                "[colors]\nbackground-brand = \"#ff0000\"\ntext-link = \"#00ff00\"\n",
                "t",
            )
            .unwrap();
            assert!(problems.is_empty(), "{problems:?}");
            let mut set = HookSet::new();
            // SAFETY: the target is a function of this test with the accessor's shape.
            unsafe { prepare(&mut set, stand_in as Accessor as usize, &theme, log) }.unwrap();
            set.install_all().unwrap();

            let brand = crate::theme::tokens::token_index("background-brand").unwrap();
            let link = crate::theme::tokens::token_index("text-link").unwrap();
            // SAFETY: the stand-in takes no meaningful arguments.
            let returned = unsafe { black_box(stand_in as Accessor)(1, 2, 3, 4) };
            assert_eq!(returned, fake.global.as_ptr() as usize, "the return passes");
            assert_eq!(fake.palette[brand], 0xff0000ff);
            assert_eq!(fake.palette[link], 0x00ff00ff);
            assert_eq!(fake.palette[0], 0x11223344, "other colours stay");

            // A second call finds it painted: no second dump, no second write.
            unsafe { black_box(stand_in as Accessor)(1, 2, 3, 4) };
            let seen = lines.lock().unwrap().clone();
            assert_eq!(seen.len(), 2, "{seen:?}");
            assert!(seen[0].starts_with("theme: first call: tag 0"), "{seen:?}");
            assert!(seen[0].contains("activity-timebar-progress-background=11223344"));
            assert_eq!(seen[1], "theme: wrote 2 of 2 colours");

            // The client rebuilt the palette (a new default): painted again.
            fake.palette.fill(0x55555555);
            unsafe { black_box(stand_in as Accessor)(1, 2, 3, 4) };
            assert_eq!(fake.palette[brand], 0xff0000ff);

            // An unknown tag: logged once, the hook is off, the return still passes.
            fake.global[2] = 9;
            let returned = unsafe { black_box(stand_in as Accessor)(1, 2, 3, 4) };
            assert_eq!(returned, fake.global.as_ptr() as usize);
            fake.global[2] = 0;
            fake.palette.fill(0x66666666);
            unsafe { black_box(stand_in as Accessor)(1, 2, 3, 4) };
            assert_eq!(fake.palette[brand], 0x66666666, "off for good");
            let seen = lines.lock().unwrap().clone();
            assert_eq!(
                seen.last().unwrap(),
                "theme: off (unknown ManaTheme tag 9 (expected 0, 1 or 2))"
            );
            set.uninstall_all().unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use std::cell::RefCell;

    /// A plain byte buffer standing in for the client's memory, like [`crate::hooks::abi`]'s own
    /// tests do — every test here runs on every OS, no real pointer involved.
    struct FakeMemory(RefCell<Vec<u8>>);

    impl FakeMemory {
        fn new(len: usize) -> FakeMemory {
            FakeMemory(RefCell::new(vec![0u8; len]))
        }

        fn put_word(&self, addr: usize, value: u64) {
            self.0.borrow_mut()[addr..addr + 8].copy_from_slice(&value.to_le_bytes());
        }

        fn get_u32(&self, addr: usize) -> u32 {
            u32::from_le_bytes(self.0.borrow()[addr..addr + 4].try_into().unwrap())
        }
    }

    impl Memory for FakeMemory {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let buf_ref = self.0.borrow();
            match buf_ref.get(addr..addr + buf.len()) {
                Some(slice) => {
                    buf.copy_from_slice(slice);
                    true
                }
                None => false,
            }
        }
    }

    impl MemoryWrite for FakeMemory {
        fn write_u32(&self, addr: usize, value: u32) -> bool {
            let mut buf = self.0.borrow_mut();
            match buf.get_mut(addr..addr + 4) {
                Some(slice) => {
                    slice.copy_from_slice(&value.to_le_bytes());
                    true
                }
                None => false,
            }
        }
    }

    /// Lays out `global_ptr -> (tag, inner)` and `inner + offset(tag) ->` a palette-sized region
    /// of zeroed `u32`s, big enough for every real token index.
    fn memory_with_tag(tag: u64) -> (FakeMemory, usize, usize) {
        let global_ptr = 0x100;
        let inner = 0x1000;
        let palette_region = inner + 0x100; // room for every tag's own offset before this
        let total = palette_region + tokens::TOKEN_COUNT * 4 + 0x100;
        let mem = FakeMemory::new(total);
        mem.put_word(global_ptr + TAG_OFFSET, tag);
        mem.put_word(global_ptr + INNER_OFFSET, inner as u64);
        (mem, global_ptr, inner)
    }

    #[test]
    fn palette_address_follows_all_three_known_tags() {
        for (tag, expected_extra_offset) in [(0u64, 0usize), (2, 0x10), (1, 0x40)] {
            let (mem, global_ptr, inner) = memory_with_tag(tag);
            let addr = palette_address(&mem, global_ptr).unwrap();
            assert_eq!(addr, inner + expected_extra_offset, "tag {tag}");
        }
    }

    #[test]
    fn an_unknown_tag_is_reported_not_guessed() {
        let (mem, global_ptr, _inner) = memory_with_tag(3);
        assert_eq!(
            palette_address(&mem, global_ptr),
            Err(ThemeHookError::UnknownTag(3))
        );
    }

    #[test]
    fn an_unreadable_global_pointer_is_reported() {
        let mem = FakeMemory::new(0x10); // too small to hold the tag/inner words
        assert!(matches!(
            palette_address(&mem, 0x100),
            Err(ThemeHookError::Unreadable(_))
        ));
    }

    #[test]
    fn write_theme_writes_only_the_tokens_the_theme_sets_and_skips_unknown_ones() {
        let (mem, global_ptr, inner) = memory_with_tag(0);
        let (theme, problems) = Theme::from_toml(
            r##"
            [colors]
            "background-brand" = "#ff0000ff"
            "text-link" = "#00a8fcff"
            "not-a-real-phoenix-token" = "#123456ff"
            "##,
            "t",
        )
        .unwrap();
        assert_eq!(
            problems.len(),
            1,
            "the loader already reported the unknown token"
        );
        let written = write_theme(&mem, global_ptr, &theme).unwrap();
        assert_eq!(written, 2);

        let brand_index = tokens::token_index("background-brand").unwrap();
        let link_index = tokens::token_index("text-link").unwrap();
        assert_eq!(mem.get_u32(inner + 4 * brand_index), 0xff0000ff);
        assert_eq!(mem.get_u32(inner + 4 * link_index), 0x00a8fcff);
    }

    #[test]
    fn write_theme_through_tag_2_writes_the_arc_inner_data_offset() {
        let (mem, global_ptr, inner) = memory_with_tag(2);
        let (theme, _) = Theme::from_toml(
            r##"[colors]
white = "#ffffffff""##,
            "t",
        )
        .unwrap();
        let written = write_theme(&mem, global_ptr, &theme).unwrap();
        assert_eq!(written, 1);
        let white_index = tokens::token_index("white").unwrap();
        assert_eq!(mem.get_u32(inner + 0x10 + 4 * white_index), 0xffffffff);
    }

    #[test]
    fn an_empty_theme_writes_nothing_and_is_not_an_error() {
        let (mem, global_ptr, _inner) = memory_with_tag(0);
        let theme = Theme::default();
        assert_eq!(write_theme(&mem, global_ptr, &theme), Ok(0));
    }
    #[test]
    fn paint_writes_once_then_finds_the_palette_painted() {
        let (mem, global_ptr, inner) = memory_with_tag(0);
        let (theme, _) = Theme::from_toml(
            "[colors]
background-brand = \"#ff0000\"
text-link = \"#00ff00\"
",
            "t",
        )
        .unwrap();
        let resolved = Resolved::of(&theme);
        assert_eq!(resolved.len(), 2);
        assert_eq!(paint(&mem, global_ptr, &resolved), Ok(Painted::Written(2)));
        let brand = tokens::token_index("background-brand").unwrap();
        assert_eq!(mem.get_u32(inner + 4 * brand), 0xff0000ff);
        assert_eq!(paint(&mem, global_ptr, &resolved), Ok(Painted::Already));
    }

    #[test]
    fn a_palette_that_ends_outside_memory_is_not_written() {
        // The pointer chase works, but the 749 colours do not fit: another shape of value.
        let mem = FakeMemory::new(0x1000 + 0x100 + 100 * 4);
        mem.put_word(0x100 + TAG_OFFSET, 0);
        mem.put_word(0x100 + INNER_OFFSET, 0x1000);
        let (theme, _) = Theme::from_toml(
            "[colors]
white = \"#ffffff\"
",
            "t",
        )
        .unwrap();
        assert!(matches!(
            write_theme(&mem, 0x100, &theme),
            Err(ThemeHookError::Unreadable(_))
        ));
        assert!(matches!(
            paint(&mem, 0x100, &Resolved::of(&theme)),
            Err(ThemeHookError::Unreadable(_))
        ));
    }

    #[test]
    fn the_dump_names_the_tag_and_the_first_colours_by_token() {
        let (mem, global_ptr, inner) = memory_with_tag(2);
        let first = tokens::token_name(0).unwrap();
        let second = tokens::token_name(1).unwrap();
        mem.write_u32(inner + 0x10, 0xdeadbeef);
        let line = dump(&mem, global_ptr, 2).unwrap();
        assert!(line.starts_with("tag 2 "), "{line}");
        assert!(line.contains(&format!("{first}=deadbeef")), "{line}");
        assert!(line.ends_with(&format!("{second}=00000000")), "{line}");
        let (mem, global_ptr, _) = memory_with_tag(7);
        assert_eq!(
            dump(&mem, global_ptr, 2),
            Err(ThemeHookError::UnknownTag(7))
        );
    }
}
