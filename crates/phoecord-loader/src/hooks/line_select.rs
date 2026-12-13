//! ComposerSelect (P.88): Ctrl+Shift+Up and Ctrl+Shift+Down extend the selection in the message
//! box, as in Electron Discord and browsers.
//!
//! Ctrl+Shift+Up moves the caret end of the selection to the start of its paragraph (a line
//! ended by Enter or Shift+Enter), or, when it is there already, to the start of the paragraph
//! before; Ctrl+Shift+Down to the end of its paragraph, then of the next one. The other end (the
//! anchor) stays where it is. With the setting `wholeText` both keys go straight to the start or
//! the end of the whole message.
//!
//! Phoenix binds no action to Ctrl+Shift+Up/Down. Its rich-text editor (Windows keymap of
//! Stable 2.0.101321, context `RichTextEditor`) binds Shift+arrows, Ctrl+Shift+Left/Right and
//! Ctrl+Shift+Home/End to its own extend-selection actions, so nothing here writes the editor:
//! the key-down is replaced by those keystrokes, sent one by one through the client's own key
//! dispatcher (the hook of [`crate::hooks::ctrl_enter`]), as if the user pressed them. Between
//! two of them the caret is read from the editor's state ([`Selection`], offsets from the
//! `text_selection` locator) until it reaches the target ([`Seek`]): Ctrl+Shift+Home or End
//! when the target is an edge of the text, otherwise lines, then words, then characters.
//!
//! The editor is the focused one when it is a message box (the focus observer and the box's
//! render of CtrlEnterSend, [`crate::hooks::ctrl_enter::Boxes`]); its state is read through the
//! entity map with [`crate::hooks::input_handler`]'s read-only helpers and taken only when its
//! type is `RichTextState`. Anything that does not check out leaves the key to the client
//! untouched. `[plugins.composer_select]`, read when the loader starts.

/// The plugin's table in `config.toml`.
pub const ID: &str = "composer_select";
/// Its setting: both keys go to the edges of the whole text.
pub const WHOLE_TEXT: &str = "wholeText";

/// The most keystrokes one press sends.
pub const MAX_STEPS: usize = 2000;

/// Which key was pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
}

/// The selection as the editor keeps it: a byte range of its text, and whether the caret is at
/// the range's start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub start: usize,
    pub end: usize,
    pub reversed: bool,
}

impl Selection {
    /// The end that moves: the caret.
    pub fn head(&self) -> usize {
        if self.reversed { self.start } else { self.end }
    }

    /// The end that stays.
    pub fn anchor(&self) -> usize {
        if self.reversed { self.end } else { self.start }
    }

    /// Whether the selection fits `text`: an ordered range on character boundaries.
    pub fn fits(&self, text: &str) -> bool {
        self.start <= self.end
            && self.end <= text.len()
            && text.is_char_boundary(self.start)
            && text.is_char_boundary(self.end)
    }
}

/// The start of the paragraph holding byte `at`.
fn paragraph_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// The end of the paragraph holding byte `at` (its `\n`, or the end of the text).
fn paragraph_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i)
}

/// Where the caret at `head` goes for a press of `dir`; `None` when it stays.
pub fn target(text: &str, head: usize, dir: Dir, whole: bool) -> Option<usize> {
    if head > text.len() || !text.is_char_boundary(head) {
        return None;
    }
    let to = match dir {
        Dir::Up if head == 0 => return None,
        Dir::Down if head == text.len() => return None,
        Dir::Up if whole => 0,
        Dir::Down if whole => text.len(),
        Dir::Up => match paragraph_start(text, head) {
            // At a paragraph's start: the one before (the byte before is its `\n`).
            start if start == head => paragraph_start(text, head - 1),
            start => start,
        },
        Dir::Down => match paragraph_end(text, head) {
            // At a paragraph's end (its `\n`): the end of the next one.
            end if end == head => paragraph_end(text, head + 1),
            end => end,
        },
    };
    (to != head).then_some(to)
}

/// One extend-selection keystroke the editor binds; Shift is held with each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Ctrl+Shift+Home and Ctrl+Shift+End.
    TextStart,
    TextEnd,
    /// Shift+Up and Shift+Down.
    LineUp,
    LineDown,
    /// Ctrl+Shift+Left and Ctrl+Shift+Right.
    WordLeft,
    WordRight,
    /// Shift+Left and Shift+Right.
    CharLeft,
    CharRight,
}

impl Step {
    /// The key's name in a GPUI keystroke.
    pub fn key(self) -> &'static str {
        match self {
            Step::TextStart => "home",
            Step::TextEnd => "end",
            Step::LineUp => "up",
            Step::LineDown => "down",
            Step::WordLeft | Step::CharLeft => "left",
            Step::WordRight | Step::CharRight => "right",
        }
    }

    /// Whether Ctrl is held with Shift.
    pub fn ctrl(self) -> bool {
        matches!(
            self,
            Step::TextStart | Step::TextEnd | Step::WordLeft | Step::WordRight
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Edge,
    Lines,
    Words,
    Chars,
    Done,
}

/// Brings the caret to a target with [`Step`]s, told after each where the caret is now. Each
/// phase (lines, words, characters) moves towards the target until it passes it or stops
/// moving; the next, finer one comes back. Ctrl+Shift+Home or End first when the target is an
/// edge of the text.
#[derive(Debug)]
pub struct Seek {
    target: usize,
    len: usize,
    phase: Phase,
    /// The way this phase goes (`true`: back), and the caret before its last step.
    back: Option<bool>,
    last: Option<usize>,
    steps: usize,
}

impl Seek {
    /// A seek to `target` in a text of `len` bytes.
    pub fn new(target: usize, len: usize) -> Seek {
        Seek {
            target,
            len,
            phase: Phase::Edge,
            back: None,
            last: None,
            steps: 0,
        }
    }

    /// Keystrokes asked for so far.
    pub fn steps(&self) -> usize {
        self.steps
    }

    fn next_phase(&mut self) {
        self.phase = match self.phase {
            Phase::Edge => Phase::Lines,
            Phase::Lines => Phase::Words,
            Phase::Words => Phase::Chars,
            Phase::Chars | Phase::Done => Phase::Done,
        };
        self.back = None;
        self.last = None;
    }

    /// The next keystroke with the caret at `head`; `None` when it is at the target, or the
    /// steps are used up, or nothing moves it any closer.
    pub fn next(&mut self, head: usize) -> Option<Step> {
        loop {
            if head == self.target || self.steps >= MAX_STEPS {
                return None;
            }
            let step = match self.phase {
                Phase::Done => return None,
                Phase::Edge => {
                    self.next_phase();
                    if self.target == 0 {
                        Step::TextStart
                    } else if self.target == self.len {
                        Step::TextEnd
                    } else {
                        continue;
                    }
                }
                phase => {
                    let back = head > self.target;
                    let stuck = self.last == Some(head);
                    let passed = self.back.is_some_and(|b| b != back);
                    if stuck || passed {
                        self.next_phase();
                        continue;
                    }
                    self.back = Some(back);
                    self.last = Some(head);
                    match (phase, back) {
                        (Phase::Lines, true) => Step::LineUp,
                        (Phase::Lines, false) => Step::LineDown,
                        (Phase::Words, true) => Step::WordLeft,
                        (Phase::Words, false) => Step::WordRight,
                        (_, true) => Step::CharLeft,
                        (_, false) => Step::CharRight,
                    }
                }
            };
            self.steps += 1;
            return Some(step);
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use live::{Dispatch, Live, Setup};

#[cfg(all(windows, target_arch = "x86_64"))]
mod live {
    use super::{Dir, Seek, Selection, Step, target};
    use crate::hooks::abi::Memory;
    use crate::hooks::detour::ProcessMemory;
    use crate::hooks::guard::LogFn;
    use crate::hooks::input_handler::{Slot, entity_slot, is_rich_text_state, rich_text};
    use phoecord_sigs::locate::gpui::KeyDown;
    use phoecord_sigs::locate::text_selection::TextSelection;
    use std::ffi::c_void;
    use std::ops::Range;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// The dispatcher: window, owned key-down, app; whether it took the key, and whether it
    /// handled it.
    pub type Dispatch = unsafe fn(*mut c_void, *mut u8, *mut c_void) -> (bool, bool);
    type Alloc = unsafe extern "C" fn(usize, usize) -> *mut u8;
    type DropEvent = unsafe extern "C" fn(*mut u8);

    /// `Option<String>::None` in a key-down's `key_char`: the capacity's niche.
    const NO_STRING: usize = 1 << 63;
    /// The bytes of a key-down copied into a sent keystroke, and the buffer it is built in
    /// (larger than any `PlatformInput`).
    const EVENT_WORDS: usize = 0x40;

    /// What the loader found for the plugin, set before the hook is installed.
    pub struct Setup {
        pub layout: TextSelection,
        pub whole: bool,
        /// The client's allocator shim (`__rust_alloc`) and the key-down's destructor, as
        /// addresses.
        pub alloc: usize,
        pub drop_event: usize,
        /// The exe's mapped image, where `Any` vtables and type ids are.
        pub image: Range<usize>,
        pub log: LogFn,
    }

    /// The running plugin.
    pub struct Live {
        layout: TextSelection,
        whole: bool,
        alloc: Alloc,
        drop_event: DropEvent,
        image: Range<usize>,
        log: LogFn,
        said: [AtomicBool; 4],
    }

    impl Live {
        /// # Safety
        /// `setup.alloc` is the client's `__rust_alloc(size, align)` and `setup.drop_event` its
        /// `PlatformInput` destructor.
        pub unsafe fn new(setup: Setup) -> Live {
            // SAFETY: the caller's contract: both are the client's functions with these
            // signatures.
            let (alloc, drop_event) = unsafe {
                (
                    std::mem::transmute::<usize, Alloc>(setup.alloc),
                    std::mem::transmute::<usize, DropEvent>(setup.drop_event),
                )
            };
            Live {
                layout: setup.layout,
                whole: setup.whole,
                alloc,
                drop_event,
                image: setup.image,
                log: setup.log,
                said: Default::default(),
            }
        }

        fn once(&self, which: usize, line: &str) {
            if !self.said[which].swap(true, Ordering::Relaxed) {
                (self.log)(&format!("{}: {line}", super::ID));
            }
        }

        /// The editor `entity`'s state, its text and selection, when each checks out.
        fn read(&self, mem: &dyn Memory, app: usize, entity: u64) -> Option<(String, Selection)> {
            let Slot::Live { state, vtable } = entity_slot(mem, app, entity as usize) else {
                return None;
            };
            if !is_rich_text_state(mem, &self.image, vtable) {
                self.once(
                    0,
                    "the focused message box is not a RichTextState; key left alone",
                );
                return None;
            }
            let text = rich_text(mem, state).ok()?;
            let reversed = {
                let mut b = [0u8];
                mem.read(state + self.layout.reversed, &mut b)
                    .then_some(b[0])?
            };
            let sel = Selection {
                start: mem.word(state + self.layout.start)?,
                end: mem.word(state + self.layout.end)?,
                reversed: match reversed {
                    0 => false,
                    1 => true,
                    _ => return None,
                },
            };
            if !sel.fits(&text) {
                self.once(
                    1,
                    "the editor's selection does not fit its text; key left alone",
                );
                return None;
            }
            Some((text, sel))
        }

        /// Ctrl+Shift+`dir` in the focused message box `entity`: sends the keystrokes that move
        /// the caret, then drops `event`. `None` (nothing sent, `event` untouched) when the caret
        /// stays or anything does not check out: the caller passes `event` on.
        ///
        /// # Safety
        /// On the client's UI thread inside its key dispatch: `window`, `event` (an owned
        /// key-down laid out as `key_down` says) and `app` are the dispatcher's own arguments,
        /// and `dispatch` is the original dispatcher.
        #[allow(clippy::too_many_arguments)]
        pub unsafe fn press(
            &self,
            dispatch: Dispatch,
            key_down: &KeyDown,
            window: *mut c_void,
            event: *mut u8,
            app: *mut c_void,
            dir: Dir,
            entity: u64,
        ) -> Option<(bool, bool)> {
            let mem = ProcessMemory;
            let (text, sel) = self.read(&mem, app as usize, entity)?;
            let to = target(&text, sel.head(), dir, self.whole)?;
            // The key-down as the client built it: copied into each keystroke sent.
            let mut original = [0u64; EVENT_WORDS];
            let copy = (key_down.held + 8).min(EVENT_WORDS * 8);
            // SAFETY: `original` is plain words, `copy` bytes of it.
            let bytes =
                unsafe { std::slice::from_raw_parts_mut(original.as_mut_ptr().cast::<u8>(), copy) };
            if !mem.read(event as usize, bytes)
                || mem.word(event as usize + key_down.key_char)? != NO_STRING
            {
                return None;
            }
            let mut seek = Seek::new(to, text.len());
            let mut head = sel.head();
            let mut last = None;
            while let Some(step) = seek.next(head) {
                // SAFETY: the caller's contract; `original` is a key-down of this layout.
                let Some(result) =
                    (unsafe { self.send(dispatch, key_down, &original, window, app, step) })
                else {
                    self.once(
                        2,
                        "the client's allocator refused a keystroke; key left alone",
                    );
                    break;
                };
                last = Some(result);
                // The editor gone, or its text changed under the keys: stop there.
                match self.read(&mem, app as usize, entity) {
                    Some((now_text, now)) if now_text == text => head = now.head(),
                    _ => break,
                }
            }
            if seek.steps() > 1 && head != to {
                self.once(3, &format!("the caret stopped at {head}, not {to}"));
            }
            let result = last?;
            // SAFETY: the dispatcher owns `event` and would have dropped it; it is not passed on.
            unsafe { (self.drop_event)(event) };
            Some(result)
        }

        /// Sends `step` as a key-down built from `original`: Shift (and Ctrl when the step
        /// wants it) held, its key name in a string of the client's own allocator, which the
        /// dispatcher drops with the event. `None` when the allocator refused.
        ///
        /// # Safety
        /// As [`Live::press`]; `original` is the key-down's first bytes, with no `key_char`.
        unsafe fn send(
            &self,
            dispatch: Dispatch,
            key_down: &KeyDown,
            original: &[u64; EVENT_WORDS],
            window: *mut c_void,
            app: *mut c_void,
            step: Step,
        ) -> Option<(bool, bool)> {
            let name = step.key().as_bytes();
            // SAFETY: the client's `__rust_alloc` with a non-zero size and alignment 1.
            let ptr = unsafe { (self.alloc)(name.len(), 1) };
            if ptr.is_null() {
                return None;
            }
            // SAFETY: `ptr` holds `name.len()` fresh bytes.
            unsafe { std::ptr::copy_nonoverlapping(name.as_ptr(), ptr, name.len()) };
            let mut event = *original;
            let e = event.as_mut_ptr().cast::<u8>();
            // SAFETY: every offset is inside the key-down's first bytes, within `event`; the
            // key is `(cap, ptr, len)`, owned by the event from here on.
            unsafe {
                e.add(key_down.key)
                    .cast::<usize>()
                    .write_unaligned(name.len());
                e.add(key_down.key + 8)
                    .cast::<*mut u8>()
                    .write_unaligned(ptr);
                e.add(key_down.key + 16)
                    .cast::<usize>()
                    .write_unaligned(name.len());
                e.add(key_down.control).write(u8::from(step.ctrl()));
                e.add(key_down.shift).write(1);
                e.add(key_down.alt).write(0);
                e.add(key_down.platform).write(0);
            }
            // SAFETY: the original dispatcher with its own window and app, and an owned
            // key-down it drops.
            Some(unsafe { dispatch(window, e, app) })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The caret at `|` in `marked`: the text and the caret's byte offset.
    fn at(marked: &str) -> (String, usize) {
        let i = marked.find('|').expect("a caret");
        (marked.replacen('|', "", 1), i)
    }

    fn goes(marked: &str, dir: Dir) -> Option<usize> {
        let (text, head) = at(marked);
        target(&text, head, dir, false)
    }

    #[test]
    fn one_line_goes_to_the_start_and_the_end_of_the_text() {
        assert_eq!(goes("hello wo|rld", Dir::Up), Some(0));
        assert_eq!(goes("hello wo|rld", Dir::Down), Some(11));
        assert_eq!(goes("|hello", Dir::Up), None, "already at the start");
        assert_eq!(goes("hello|", Dir::Down), None, "already at the end");
        assert_eq!(goes("|", Dir::Up), None);
        assert_eq!(goes("|", Dir::Down), None);
    }

    #[test]
    fn several_lines_go_by_paragraph() {
        // "one\ntwo two\nthree": paragraphs at 0..3, 4..11, 12..17.
        assert_eq!(goes("one\ntwo t|wo\nthree", Dir::Up), Some(4));
        assert_eq!(goes("one\ntwo t|wo\nthree", Dir::Down), Some(11));
        // At a paragraph's start: the one before; at its end: the next one's end.
        assert_eq!(goes("one\n|two two\nthree", Dir::Up), Some(0));
        assert_eq!(goes("one\ntwo two|\nthree", Dir::Down), Some(17));
        assert_eq!(goes("one|\ntwo two\nthree", Dir::Up), Some(0));
        assert_eq!(goes("one\ntwo two\n|three", Dir::Down), Some(17));
    }

    #[test]
    fn repeated_presses_extend_paragraph_by_paragraph() {
        let text = "a\nbb\nccc\ndddd";
        let mut head = text.len() - 1;
        let mut ups = Vec::new();
        while let Some(t) = target(text, head, Dir::Up, false) {
            ups.push(t);
            head = t;
        }
        assert_eq!(ups, [9, 5, 2, 0]);
        let mut downs = Vec::new();
        while let Some(t) = target(text, head, Dir::Down, false) {
            downs.push(t);
            head = t;
        }
        assert_eq!(downs, [1, 4, 8, 13]);
    }

    #[test]
    fn empty_paragraphs_are_paragraphs_too() {
        assert_eq!(goes("a\n\n|b", Dir::Up), Some(3 - 1));
        assert_eq!(goes("a\n|\nb", Dir::Up), Some(0));
        assert_eq!(goes("a|\n\nb", Dir::Down), Some(2));
    }

    #[test]
    fn whole_text_goes_to_the_edges() {
        let (text, head) = at("one\ntwo t|wo\nthree");
        assert_eq!(target(&text, head, Dir::Up, true), Some(0));
        assert_eq!(target(&text, head, Dir::Down, true), Some(text.len()));
    }

    #[test]
    fn a_caret_off_a_character_boundary_or_past_the_text_goes_nowhere() {
        let text = "héllo";
        assert_eq!(target(text, 2, Dir::Up, false), None);
        assert_eq!(target(text, 99, Dir::Down, false), None);
        assert_eq!(target(text, 3, Dir::Up, false), Some(0));
    }

    #[test]
    fn the_caret_is_the_moving_end_and_the_anchor_the_other() {
        let forward = Selection {
            start: 2,
            end: 7,
            reversed: false,
        };
        assert_eq!((forward.head(), forward.anchor()), (7, 2));
        let back = Selection {
            reversed: true,
            ..forward
        };
        assert_eq!((back.head(), back.anchor()), (2, 7));
        assert!(forward.fits("0123456789"));
        assert!(!forward.fits("0123"));
        assert!(
            !Selection {
                start: 2,
                end: 1,
                reversed: false
            }
            .fits("0123")
        );
    }

    /// A stand-in editor: paragraphs wrapped at `width` characters, selection with an anchor,
    /// each step as the client's extend-selection actions move the caret.
    struct Editor {
        text: Vec<char>,
        width: usize,
        anchor: usize,
        head: usize,
    }

    impl Editor {
        fn new(text: &str, width: usize, anchor: usize, head: usize) -> Editor {
            Editor {
                text: text.chars().collect(),
                width,
                anchor,
                head,
            }
        }

        /// Visual lines as (start, end) character ranges.
        fn lines(&self) -> Vec<(usize, usize)> {
            let mut lines = Vec::new();
            let mut start = 0;
            for (i, c) in self.text.iter().chain(std::iter::once(&'\n')).enumerate() {
                if *c == '\n' {
                    let mut s = start;
                    while i - s > self.width {
                        lines.push((s, s + self.width));
                        s += self.width;
                    }
                    lines.push((s, i));
                    start = i + 1;
                }
            }
            lines
        }

        fn line_of(&self, at: usize) -> usize {
            let lines = self.lines();
            lines.iter().rposition(|&(s, _)| s <= at).unwrap_or(0)
        }

        fn is_word(&self, i: usize) -> bool {
            self.text[i].is_alphanumeric()
        }

        fn apply(&mut self, step: Step) {
            let n = self.text.len();
            let lines = self.lines();
            let h = self.head;
            self.head = match step {
                Step::TextStart => 0,
                Step::TextEnd => n,
                Step::CharLeft => h.saturating_sub(1),
                Step::CharRight => (h + 1).min(n),
                Step::LineUp | Step::LineDown => {
                    let l = self.line_of(h);
                    let col = h - lines[l].0;
                    let to = if step == Step::LineUp {
                        l.checked_sub(1)
                    } else {
                        (l + 1 < lines.len()).then_some(l + 1)
                    };
                    match to {
                        Some(t) => (lines[t].0 + col).min(lines[t].1),
                        None if step == Step::LineUp => 0,
                        None => n,
                    }
                }
                Step::WordLeft => {
                    let mut i = h;
                    while i > 0 && !self.is_word(i - 1) {
                        i -= 1;
                    }
                    while i > 0 && self.is_word(i - 1) {
                        i -= 1;
                    }
                    i
                }
                Step::WordRight => {
                    let mut i = h;
                    while i < n && !self.is_word(i) {
                        i += 1;
                    }
                    while i < n && self.is_word(i) {
                        i += 1;
                    }
                    i
                }
            };
        }

        /// Presses Ctrl+Shift+`dir` as the plugin does.
        fn press(&mut self, dir: Dir, whole: bool) -> usize {
            let text: String = self.text.iter().collect();
            let Some(to) = target(&text, self.head, dir, whole) else {
                return 0;
            };
            let mut seek = Seek::new(to, text.len());
            while let Some(step) = seek.next(self.head) {
                self.apply(step);
            }
            seek.steps()
        }
    }

    const MESSAGE: &str = "first paragraph is here\nsecond one is a much longer paragraph that \
        wraps over several visual lines in the box\n\nfourth after an empty one\nlast";

    #[test]
    fn the_seek_reaches_every_target_and_keeps_the_anchor() {
        for width in [8, 20, 200] {
            for start in 0..=MESSAGE.len() {
                for dir in [Dir::Up, Dir::Down] {
                    let mut e = Editor::new(MESSAGE, width, 5, start);
                    let Some(to) = target(MESSAGE, start, dir, false) else {
                        continue;
                    };
                    let steps = e.press(dir, false);
                    assert_eq!(e.head, to, "width {width}, from {start}, {dir:?}");
                    assert_eq!(e.anchor, 5, "the anchor stays");
                    assert!(
                        steps <= 80,
                        "{steps} steps from {start} ({dir:?}, width {width})"
                    );
                }
            }
        }
    }

    #[test]
    fn an_edge_of_the_text_takes_one_keystroke() {
        let mut e = Editor::new(MESSAGE, 20, 30, 30);
        assert_eq!(e.press(Dir::Up, true), 1);
        assert_eq!((e.anchor, e.head), (30, 0));
        let mut e = Editor::new("one line", 20, 3, 3);
        assert_eq!(e.press(Dir::Down, false), 1);
        assert_eq!(e.head, 8);
    }

    #[test]
    fn repeated_presses_select_everything_above() {
        let mut e = Editor::new(MESSAGE, 20, 0, MESSAGE.len() - 2);
        let mut presses = 0;
        while e.head > 0 {
            e.press(Dir::Up, false);
            presses += 1;
            assert!(presses < 10);
        }
        assert_eq!(presses, 5, "one per paragraph, the empty one included");
    }

    #[test]
    fn a_caret_that_never_moves_gives_up() {
        let mut seek = Seek::new(3, 10);
        let mut asked = 0;
        while seek.next(7).is_some() {
            asked += 1;
            assert!(asked < 10);
        }
        assert_eq!(asked, 3, "one try of lines, words and characters");
    }
}
