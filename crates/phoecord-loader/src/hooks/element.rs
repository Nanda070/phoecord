//! Adding children to the element a view's render returned: the one wrap every UI surface
//! shares. It uses the client's own GPUI functions ([`crate::found::ElementBuilders`] and
//! [`crate::found::ElementText`]), as the private recon note
//! `re-2-3-10-render-abi-2026-11-29.md` (static, 0.1.0.2208) gives them:
//!
//! 1. a render leaves an `AnyElement` of four words in its output: arena, data, vtable, zero.
//!    Check this for your view's render before you wrap it (done for `ProfileView`);
//! 2. `div(out, location)` writes a `Div` handle of `0x88` bytes;
//! 3. a child, an `AnyElement`, is moved onto the children at [`CHILDREN`] of a `Div`;
//! 4. `into_any_element(out, div)` consumes the `Div`;
//! 5. text is `into_any_element` of a 24-byte `SharedString`, used here only in its
//!    `&'static str` form.
//!
//! So the output is read, put into a new unstyled `Div` before PhoeCord's [`Child`]ren, and that
//! `Div` is written back as the output.
//!
//! # Using it
//!
//! Build [`Builders`] once ([`Builders::at`], then [`Builders::with_text`] if the surface writes
//! text), and in a hook's `after` call [`Builders::append`] with the children. Text made at run
//! time goes through [`intern`] first.
//!
//! Nothing here is styled: no note has read GPUI's colour, size or layout setters, so how the
//! children lay out next to the client's element is not known. **Not run on Phoenix** (2.5.1).

use crate::hooks::abi::Memory;
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock, PoisonError};

/// Where a `Div` keeps its children: the first argument of the push.
pub const CHILDREN: usize = 0x40;

/// A function of two pointers, which all three builders are on Windows x64.
pub type Two = unsafe extern "C-unwind" fn(usize, usize);

/// The client's functions an element is built with.
#[derive(Clone, Copy)]
pub struct Builders {
    /// `div(out, location)`.
    pub div: Two,
    /// Pushes the `AnyElement` at the second argument onto the children at the first.
    pub push_child: Two,
    /// `into_any_element(out, div)`.
    pub into_any: Two,
    /// `into_any_element(out, shared_string)` of a `SharedString`; `None` when not located.
    pub text: Option<Two>,
}

/// The `core::panic::Location` PhoeCord gives `div()`: a file string, a line and a column.
#[repr(C)]
struct Location {
    file: *const u8,
    file_len: usize,
    line: u32,
    column: u32,
}

// SAFETY: the one pointer is to a `'static` string, and nothing is ever written.
unsafe impl Sync for Location {}

/// With a NUL after it, outside the length, as the compiler's own file strings have.
const FILE: &str = "phoecord\0";

static LOCATION: Location = Location {
    file: FILE.as_ptr(),
    file_len: FILE.len() - 1,
    line: 1,
    column: 1,
};

/// A `SharedString` in its `&'static str` form: the tag byte `0x18`, then the pointer at 8 and
/// the length at 16.
#[repr(C)]
pub(crate) struct SharedString {
    form: [u8; 8],
    text: *const u8,
    len: usize,
}

impl SharedString {
    pub(crate) fn of(text: &'static str) -> SharedString {
        SharedString {
            form: [0x18, 0, 0, 0, 0, 0, 0, 0],
            text: text.as_ptr(),
            len: text.len(),
        }
    }
}

/// Room for a `Div` handle: the client's own temporaries are this far apart, 16-byte aligned.
#[repr(C, align(16))]
struct DivSlot([u8; 0x90]);

/// An `AnyElement`.
#[repr(C, align(16))]
struct AnySlot([usize; 4]);

fn address<T>(slot: &mut T) -> usize {
    (&raw mut *slot) as usize
}

/// The words of an `AnyElement`.
pub const ANY_ELEMENT_WORDS: usize = 4;

/// A child PhoeCord adds to an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Child {
    /// An unstyled, empty `div`.
    EmptyDiv,
    /// A text element. For a string made at run time see [`intern`].
    Text(&'static str),
    /// An `AnyElement` already built in this draw (a switch row, 2.3.3). It is moved: use the
    /// value in one call of [`Builders::append`] only.
    Ready([usize; ANY_ELEMENT_WORDS]),
}

/// The most strings [`intern`] keeps.
pub const INTERNED_STRINGS: usize = 8192;
/// The most bytes [`intern`] keeps, all strings together.
pub const INTERNED_BYTES: usize = 512 * 1024;
/// The longest string [`intern`] keeps; a longer one is cut and ends in `…`.
pub const INTERNED_LEN: usize = 1024;

#[derive(Default)]
struct Interner {
    kept: HashSet<&'static str>,
    bytes: usize,
}

impl Interner {
    fn intern(&mut self, text: &str) -> Option<&'static str> {
        const ELLIPSIS: &str = "…";
        let cut;
        let text = if text.len() > INTERNED_LEN {
            let mut end = INTERNED_LEN - ELLIPSIS.len();
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            cut = format!("{}{ELLIPSIS}", &text[..end]);
            &cut
        } else {
            text
        };
        if let Some(kept) = self.kept.get(text) {
            return Some(kept);
        }
        if self.kept.len() >= INTERNED_STRINGS || self.bytes + text.len() > INTERNED_BYTES {
            return None;
        }
        let kept: &'static str = Box::leak(Box::from(text));
        self.bytes += kept.len();
        self.kept.insert(kept);
        Some(kept)
    }
}

/// `text` as a `'static` string, for a [`Child::Text`] made at run time (a Fluent message, a
/// name). The client keeps only a pointer to a text element's string and says nothing about when
/// it is done with it, so a kept string is **never freed**. That is why the store is bounded:
/// equal strings are kept once, a string over [`INTERNED_LEN`] bytes is cut, and when
/// [`INTERNED_STRINGS`] strings or [`INTERNED_BYTES`] bytes are kept a new string gets `None`
/// (leave that text out). Do not give it text that changes every frame, such as a running timer.
pub fn intern(text: &str) -> Option<&'static str> {
    static KEPT: OnceLock<Mutex<Interner>> = OnceLock::new();
    KEPT.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .intern(text)
}

/// Why nothing was added; the element is as the client left it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElementError {
    /// `out` cannot be read.
    Unreadable,
    /// `out` does not hold an `AnyElement`.
    NotAnElement,
    /// Text was asked for and the client's text element was not found.
    NoText,
}

/// Whether `out` holds an `AnyElement`: three non-zero words and a zero one. For a hook that must
/// know before it builds children for [`Builders::append`].
pub fn holds_element(mem: &dyn Memory, out: usize) -> bool {
    let mut words = [0; ANY_ELEMENT_WORDS];
    for (i, word) in words.iter_mut().enumerate() {
        let Some(read) = mem.word(out + 8 * i) else {
            return false;
        };
        *word = read;
    }
    let [arena, data, vtable, zero] = words;
    arena != 0 && data != 0 && vtable != 0 && zero == 0
}

impl Builders {
    /// The builders at these addresses, without the text element ([`Builders::with_text`]).
    ///
    /// # Safety
    /// Each address must be the entry of that client function in this process.
    #[cfg(target_pointer_width = "64")]
    pub unsafe fn at(div: usize, push_child: usize, into_any: usize) -> Builders {
        // SAFETY: forwarded from the caller's contract; a function pointer is one address.
        let function = |at: usize| unsafe { std::mem::transmute::<usize, Two>(at) };
        Builders {
            div: function(div),
            push_child: function(push_child),
            into_any: function(into_any),
            text: None,
        }
    }

    /// These builders, also able to make text.
    ///
    /// # Safety
    /// `text` must be the entry of the client's `into_any_element` of a `SharedString`.
    #[cfg(target_pointer_width = "64")]
    pub unsafe fn with_text(self, text: usize) -> Builders {
        // SAFETY: forwarded from the caller's contract; a function pointer is one address.
        let text = unsafe { std::mem::transmute::<usize, Two>(text) };
        Builders {
            text: Some(text),
            ..self
        }
    }

    /// Replaces the element at `out` with an unstyled `div` holding it and then `children`, in
    /// order. With no children nothing happens. On an error no client function has been called.
    ///
    /// # Safety
    /// The functions must be the client's own, `out` the output of the render that has just
    /// returned, and the call made on the client's UI thread during that draw.
    pub unsafe fn append(
        &self,
        mem: &dyn Memory,
        out: usize,
        children: &[Child],
    ) -> Result<(), ElementError> {
        if children.is_empty() {
            return Ok(());
        }
        let mut original = AnySlot([0; 4]);
        for (i, word) in original.0.iter_mut().enumerate() {
            *word = mem.word(out + 8 * i).ok_or(ElementError::Unreadable)?;
        }
        let [arena, data, vtable, zero] = original.0;
        if arena == 0 || data == 0 || vtable == 0 || zero != 0 {
            return Err(ElementError::NotAnElement);
        }
        let wants_text = children.iter().any(|c| matches!(c, Child::Text(_)));
        if wants_text && self.text.is_none() {
            return Err(ElementError::NoText);
        }
        let location = (&raw const LOCATION) as usize;
        let mut made = Vec::with_capacity(children.len());
        for child in children {
            let mut element = AnySlot([0; 4]);
            match *child {
                Child::EmptyDiv => {
                    let mut div = DivSlot([0; 0x90]);
                    // SAFETY: forwarded from the caller's contract. Both slots are as large as
                    // what is written and aligned as the client aligns them; the `Div` is
                    // consumed once.
                    unsafe {
                        (self.div)(address(&mut div), location);
                        (self.into_any)(address(&mut element), address(&mut div));
                    }
                }
                Child::Ready(words) => element.0 = words,
                Child::Text(text) => {
                    let Some(convert) = self.text else {
                        return Err(ElementError::NoText);
                    };
                    let mut string = SharedString::of(text);
                    // SAFETY: forwarded from the caller's contract. The converter moves the 24
                    // bytes, which point at a string that is never freed and own nothing.
                    unsafe { convert(address(&mut element), address(&mut string)) };
                }
            }
            made.push(element);
        }
        let mut root = DivSlot([0; 0x90]);
        // SAFETY: forwarded from the caller's contract. The slot holds a `Div` handle, and each
        // value is used once, as a move: a push consumes an `AnyElement`, `into_any` the `Div`.
        // `original` is moved into `root` before `out` is written over.
        unsafe {
            (self.div)(address(&mut root), location);
            let list = address(&mut root) + CHILDREN;
            (self.push_child)(list, address(&mut original));
            for element in &mut made {
                (self.push_child)(list, address(element));
            }
            (self.into_any)(out, address(&mut root));
        }
        Ok(())
    }

    /// [`Builders::append`] of one empty `div`: PhoeCord's mark on a view while a surface has
    /// nothing else to draw.
    ///
    /// # Safety
    /// As [`Builders::append`].
    pub unsafe fn append_empty_div(
        &self,
        mem: &dyn Memory,
        out: usize,
    ) -> Result<(), ElementError> {
        // SAFETY: forwarded from the caller's contract.
        unsafe { self.append(mem, out, &[Child::EmptyDiv]) }
    }
}

#[cfg(test)]
pub(crate) mod stand_in {
    //! Functions with the builders' calling convention that write down what they are given.

    use super::{Builders, CHILDREN};
    use std::cell::RefCell;

    #[derive(Debug, PartialEq)]
    pub enum Call {
        /// `div`: the slot it filled, and the line of its `Location`.
        Div { out: usize, line: u32 },
        /// A push: the children address and the child's four words.
        Push { children: usize, child: [u64; 4] },
        /// `into_any`: where to, and from which `Div`.
        IntoAny { out: usize, div: usize },
        /// `text`: the string's first eight bytes (the form's tag, then zeroes) and its text.
        Text { head: [u8; 8], text: String },
    }

    /// The element the stand-in `text` makes for `text`.
    pub fn text_element(text: &'static str) -> [u64; 4] {
        [0x7E, text.as_ptr() as u64, text.len() as u64, 0]
    }

    thread_local! {
        pub static CALLS: RefCell<Vec<Call>> = const { RefCell::new(Vec::new()) };
    }

    fn note(call: Call) {
        CALLS.with(|c| c.borrow_mut().push(call));
    }

    pub fn take() -> Vec<Call> {
        CALLS.with(|c| std::mem::take(&mut *c.borrow_mut()))
    }

    unsafe extern "C-unwind" fn div(out: usize, location: usize) {
        // SAFETY: the code under test passes its own `Location` (file pointer, length, line,
        // column) and a slot of at least four words.
        unsafe {
            let line = *((location + 16) as *const u32);
            (out as *mut u64).write(0xD1);
            note(Call::Div { out, line });
        }
    }

    unsafe extern "C-unwind" fn push_child(children: usize, child: usize) {
        // SAFETY: the code under test passes an `AnyElement` it owns.
        let child = unsafe { *(child as *const [u64; 4]) };
        note(Call::Push { children, child });
    }

    unsafe extern "C-unwind" fn into_any(out: usize, div: usize) {
        // SAFETY: the code under test passes a slot of four words and a `Div` slot it filled.
        unsafe {
            let tag = *(div as *const u64);
            (out as *mut [u64; 4]).write([0xA0, tag, 0xA2, 0]);
        }
        note(Call::IntoAny { out, div });
    }

    unsafe extern "C-unwind" fn text(out: usize, string: usize) {
        // SAFETY: the code under test passes a 24-byte `SharedString` in the static form (tag,
        // then a pointer at 8 and a length at 16) and a slot of four words.
        unsafe {
            let head = *(string as *const [u8; 8]);
            let at = *((string + 8) as *const usize);
            let len = *((string + 16) as *const usize);
            let bytes = std::slice::from_raw_parts(at as *const u8, len);
            (out as *mut [u64; 4]).write([0x7E, at as u64, len as u64, 0]);
            note(Call::Text {
                head,
                text: String::from_utf8_lossy(bytes).into_owned(),
            });
        }
    }

    pub const BUILDERS: Builders = Builders {
        div,
        push_child,
        into_any,
        text: Some(text),
    };

    /// The calls of one append onto the element `original`, checked; panics when they differ.
    pub fn assert_wrapped(calls: &[Call], out: usize, original: [u64; 4]) {
        let [
            Call::Div { out: ours, line: a },
            Call::IntoAny {
                out: ours_any,
                div: from_ours,
            },
            Call::Div { out: root, line: b },
            Call::Push {
                children: first_into,
                child: first,
            },
            Call::Push {
                children: second_into,
                child: second,
            },
            Call::IntoAny {
                out: last_out,
                div: last_div,
            },
        ] = calls
        else {
            panic!("unexpected calls: {calls:?}");
        };
        assert_ne!(ours, root);
        assert_ne!(ours_any, root);
        assert!(*a > 0 && *b > 0);
        assert_eq!(from_ours, ours);
        assert_eq!(*first_into, root + CHILDREN);
        assert_eq!(*second_into, root + CHILDREN);
        assert_eq!(*first, original, "the client's element comes first");
        assert_eq!(*second, [0xA0, 0xD1, 0xA2, 0], "then the empty div");
        assert_eq!((*last_out, last_div), (out, root));
        // `movaps` in the client: every slot is 16-byte aligned.
        assert!([ours, ours_any, root].iter().all(|s| *s % 16 == 0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads that succeed only inside the four words at `at`, as copied before the call.
    struct Words {
        at: usize,
        words: [u64; 4],
    }

    impl Memory for Words {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let bytes: Vec<u8> = self.words.iter().flat_map(|w| w.to_le_bytes()).collect();
            let found = addr
                .checked_sub(self.at)
                .and_then(|off| bytes.get(off..off + buf.len()));
            found.map(|src| buf.copy_from_slice(src)).is_some()
        }
    }

    /// Appends onto `words`; returns the result, the output's address and what it holds after.
    fn run(words: [u64; 4], readable: bool) -> (Result<(), ElementError>, usize, [u64; 4]) {
        let mut out = words;
        let at = (&raw mut out) as usize;
        let mem = Words {
            at: if readable { at } else { 0x10 },
            words,
        };
        stand_in::take();
        // SAFETY: the builders are the stand-ins and `out` is four writable words.
        let result = unsafe { stand_in::BUILDERS.append_empty_div(&mem, at) };
        (result, at, out)
    }

    #[test]
    fn the_clients_element_and_an_empty_div_go_into_a_new_root() {
        let original = [0x11, 0x22, 0x33, 0];
        let (result, at, out) = run(original, true);
        assert_eq!(result, Ok(()));
        stand_in::assert_wrapped(&stand_in::take(), at, original);
        assert_eq!(out, [0xA0, 0xD1, 0xA2, 0], "`out` holds the new root");
    }

    /// As [`run`], with a list of children.
    fn append(
        builders: Builders,
        words: [u64; 4],
        children: &[Child],
    ) -> (Result<(), ElementError>, usize, [u64; 4]) {
        let mut out = words;
        let at = (&raw mut out) as usize;
        let mem = Words { at, words };
        stand_in::take();
        // SAFETY: the builders are the stand-ins and `out` is four writable words.
        let result = unsafe { builders.append(&mem, at, children) };
        (result, at, out)
    }

    const ORIGINAL: [u64; 4] = [0x11, 0x22, 0x33, 0];

    fn text_call(text: &str) -> stand_in::Call {
        stand_in::Call::Text {
            head: [0x18, 0, 0, 0, 0, 0, 0, 0],
            text: text.into(),
        }
    }

    #[test]
    fn the_children_follow_the_clients_element_in_the_order_given() {
        use stand_in::Call;
        let (first, second) = ("Привет", "");
        let (result, at, out) = append(
            stand_in::BUILDERS,
            ORIGINAL,
            &[Child::Text(first), Child::EmptyDiv, Child::Text(second)],
        );
        assert_eq!(result, Ok(()));
        let calls = stand_in::take();
        // The children are made first, then the new root.
        assert_eq!(calls[0], text_call(first));
        assert!(matches!(calls[1], Call::Div { .. }));
        assert!(matches!(calls[2], Call::IntoAny { .. }));
        assert_eq!(calls[3], text_call(second));
        let Call::Div { out: root, .. } = calls[4] else {
            panic!("{calls:?}");
        };
        let children = root + CHILDREN;
        assert_eq!(
            calls[5..],
            [
                Call::Push {
                    children,
                    child: ORIGINAL
                },
                Call::Push {
                    children,
                    child: stand_in::text_element(first)
                },
                Call::Push {
                    children,
                    child: [0xA0, 0xD1, 0xA2, 0]
                },
                Call::Push {
                    children,
                    child: stand_in::text_element(second)
                },
                Call::IntoAny { out: at, div: root },
            ]
        );
        assert_eq!(out, [0xA0, 0xD1, 0xA2, 0]);
    }

    #[test]
    fn with_no_children_the_element_is_not_touched() {
        let (result, _, out) = append(stand_in::BUILDERS, ORIGINAL, &[]);
        assert_eq!((result, out), (Ok(()), ORIGINAL));
        assert!(stand_in::take().is_empty());
    }

    #[test]
    fn text_without_the_converter_or_an_element_calls_nothing() {
        let plain = Builders {
            text: None,
            ..stand_in::BUILDERS
        };
        let wanted = [Child::EmptyDiv, Child::Text("a")];
        let (result, _, out) = append(plain, ORIGINAL, &wanted);
        assert_eq!((result, out), (Err(ElementError::NoText), ORIGINAL));
        assert!(stand_in::take().is_empty());
        let (result, _, _) = append(plain, ORIGINAL, &[Child::EmptyDiv]);
        assert_eq!(result, Ok(()), "a div needs no converter");
        let broken = [0x11, 0, 0x33, 0];
        let (result, _, out) = append(stand_in::BUILDERS, broken, &wanted);
        assert_eq!((result, out), (Err(ElementError::NotAnElement), broken));
        assert!(stand_in::take().is_empty());
    }

    #[test]
    fn an_interned_string_is_kept_once() {
        let mut interner = Interner::default();
        let first = interner.intern("Отзывы").unwrap();
        let again = interner.intern(&String::from("Отзывы")).unwrap();
        assert_eq!(first, "Отзывы");
        assert!(std::ptr::eq(first, again));
        assert_eq!((interner.kept.len(), interner.bytes), (1, first.len()));
        assert_eq!(intern("shared"), Some("shared"));
    }

    #[test]
    fn a_long_string_is_cut_at_a_character() {
        let mut interner = Interner::default();
        // Two bytes a letter: the limit falls inside one.
        let cut = interner.intern(&"я".repeat(INTERNED_LEN)).unwrap();
        assert!(
            cut.len() <= INTERNED_LEN && cut.len() > INTERNED_LEN - 8,
            "{}",
            cut.len()
        );
        assert!(cut.ends_with('…') && cut.starts_with("яя"));
        let exact = "a".repeat(INTERNED_LEN);
        assert_eq!(interner.intern(&exact), Some(exact.as_str()));
    }

    #[test]
    fn a_full_interner_keeps_what_it_has_and_takes_no_more() {
        let mut interner = Interner::default();
        for i in 0..INTERNED_STRINGS {
            assert!(interner.intern(&i.to_string()).is_some(), "{i}");
        }
        assert_eq!(interner.intern("one more"), None);
        assert_eq!(
            interner.intern("5"),
            Some("5"),
            "what is kept is still given"
        );
        let mut interner = Interner::default();
        let long = |i: usize| format!("{i:0>width$}", width = INTERNED_LEN);
        let fit = INTERNED_BYTES / INTERNED_LEN;
        for i in 0..fit {
            assert!(interner.intern(&long(i)).is_some(), "{i}");
        }
        assert_eq!(interner.intern(&long(fit)), None);
        assert!(interner.bytes <= INTERNED_BYTES);
    }

    #[test]
    fn what_is_not_an_element_is_left_alone() {
        for words in [
            [0, 0x22, 0x33, 0],
            [0x11, 0, 0x33, 0],
            [0x11, 0x22, 0, 0],
            [0x11, 0x22, 0x33, 1],
        ] {
            let (result, _, out) = run(words, true);
            assert_eq!(result, Err(ElementError::NotAnElement), "{words:x?}");
            assert_eq!(out, words);
            assert!(stand_in::take().is_empty(), "no client function is called");
        }
        let (result, _, _) = run([0x11, 0x22, 0x33, 0], false);
        assert_eq!(result, Err(ElementError::Unreadable));
        assert!(stand_in::take().is_empty());
    }
}
