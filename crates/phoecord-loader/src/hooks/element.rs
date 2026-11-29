//! Adding a child to the element a view's render returned (2.3.14), with the client's own GPUI
//! functions ([`crate::found::ElementBuilders`]), as the private recon note
//! `re-2-3-10-render-abi-2026-11-29.md` (static, 0.1.0.2208) gives them:
//!
//! 1. a render leaves an `AnyElement` of four words in its output: arena, data, vtable, zero (for
//!    `ProfileView` checked in its render's one return path);
//! 2. `div(out, location)` writes a `Div` handle of `0x88` bytes;
//! 3. a child, an `AnyElement`, is moved onto the children at [`CHILDREN`] of a `Div`;
//! 4. `into_any_element(out, div)` consumes the `Div`.
//!
//! So the output is read, put into a new unstyled `Div` before PhoeCord's own child, and that
//! `Div` is written back as the output. How the second child lays out depends on style setters no
//! note has read, and there is no text element yet: PhoeCord's child is an empty `Div`.
//! **Not run on Phoenix** (2.5.1).

use crate::hooks::abi::Memory;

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

/// Room for a `Div` handle: the client's own temporaries are this far apart, 16-byte aligned.
#[repr(C, align(16))]
struct DivSlot([u8; 0x90]);

/// An `AnyElement`.
#[repr(C, align(16))]
struct AnySlot([usize; 4]);

fn address<T>(slot: &mut T) -> usize {
    (&raw mut *slot) as usize
}

/// Why nothing was added; the element is as the client left it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElementError {
    /// `out` cannot be read.
    Unreadable,
    /// `out` does not hold an `AnyElement`.
    NotAnElement,
}

impl Builders {
    /// Replaces the element at `out` with an unstyled `div` of it and an empty `div`.
    ///
    /// The builders at these addresses.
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
        }
    }

    /// Replaces the element at `out` with an unstyled `div` of it and an empty `div`.
    ///
    /// # Safety
    /// The three functions must be the client's own, `out` the output of the render that has just
    /// returned, and the call made on the client's UI thread during that draw.
    pub unsafe fn append_empty_div(
        &self,
        mem: &dyn Memory,
        out: usize,
    ) -> Result<(), ElementError> {
        let mut original = AnySlot([0; 4]);
        for (i, word) in original.0.iter_mut().enumerate() {
            *word = mem.word(out + 8 * i).ok_or(ElementError::Unreadable)?;
        }
        let [arena, data, vtable, zero] = original.0;
        if arena == 0 || data == 0 || vtable == 0 || zero != 0 {
            return Err(ElementError::NotAnElement);
        }
        let location = (&raw const LOCATION) as usize;
        let mut ours = DivSlot([0; 0x90]);
        let mut ours_element = AnySlot([0; 4]);
        let mut root = DivSlot([0; 0x90]);
        // SAFETY: forwarded from the caller's contract. Every slot is as large as what the
        // function writes and aligned as the client aligns it, and each value is used once, as
        // a move: `into_any` consumes a `Div`, a push consumes the `AnyElement`. `original` is
        // moved into `root` before `out` is written over.
        unsafe {
            // TODO(2.3.14, text): put the sections' text into `ours`. No text element is located,
            // so it stays an empty `div()`.
            (self.div)(address(&mut ours), location);
            (self.into_any)(address(&mut ours_element), address(&mut ours));
            (self.div)(address(&mut root), location);
            let children = address(&mut root) + CHILDREN;
            (self.push_child)(children, address(&mut original));
            (self.push_child)(children, address(&mut ours_element));
            (self.into_any)(out, address(&mut root));
        }
        Ok(())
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

    pub const BUILDERS: Builders = Builders {
        div,
        push_child,
        into_any,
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
