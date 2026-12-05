//! Locator for `ClientAccessGate`'s reader (task 2.4.26).
//!
//! Ported from Sunbird's own reverse engineering (`phoenix-sigs::locate::access_gate`; EUPL-1.2;
//! reused under the owner's ruling, ledger 2026-12-05): the function that loads the blocked
//! sign-in page's string, `"desktop_access_gate_blocked"`, calls a short chain two calls deep — a
//! stub of at most 64 bytes whose own first call is the reader itself.
//!
//! Unlike every other locator in this module, this one is not a masked AOB entry in
//! `signatures/phoenix.toml`: it runs Sunbird's search live, against whatever image is loaded,
//! using only the facts [`Image`] and [`CallIndex`] already give every locator here (a string
//! anchor, who calls what, a function's own size). That is also why it needs no signature at
//! all — Sunbird chose this shape for the same reason this task has no AOB entry to put in the
//! table: deriving one needs a real Phoenix dump, which is not available (`docs/AGENTS.md`'s rule
//! against committing or guessing raw bytes). The search below has none of that: it decodes
//! nothing, reads no dump, and finds the answer afresh from whatever `.text`/`.rdata` the running
//! process actually has mapped.
//!
//! **A second, independent port of the same Sunbird function exists**, `phoecord_sigs::locate::
//! access_gate` (the `phoecord-sigs` crate, task 2.4.22), a closer line-for-line port that decodes
//! through `Index`/`Op`/`flow` rather than a byte-level `call rel32` scan. It is not wired into
//! `phoecord_sigs::targets::Targets` and nothing in `phoecord-loader` calls it yet, so it finds
//! nothing live today. This locator is the one actually driving `hooks::access_gate`; folding the
//! two into one is natural follow-up work (`docs/phase-2/README.md`, task 2.4.26's row), not done
//! here to keep this change small and isolated from the `Targets`/`structural` machinery.
//!
//! **Live-verified** against real Phoenix 0.1.0.2498 (not in `signatures/phoenix.toml` at all, so
//! every AOB-based hook stays off there): found at rva `0x737cd8d`, the same address with and
//! without Sunbird also injected, owner-confirmed on the account (ledger, 2026-12-05).

use super::{CallIndex, Found, Image, LocatorError, exactly_one};

/// Anchor string on Phoenix's blocked sign-in page.
const BLOCKED_PAGE: &str = "desktop_access_gate_blocked";

/// A stub this small is a thin wrapper, not logic of its own (Sunbird's own threshold).
const STUB_MAX: u32 = 64;

/// `ClientAccessGate`'s reader entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccessGateRead {
    pub rva: u32,
}

/// Every `call rel32` target inside `[begin, end)`, in address order, duplicates kept: one
/// function's own list of calls, the direction [`CallIndex`] does not keep (it maps a target to
/// its callers, not a caller to its targets in order) and this locator's shape needs.
fn calls_in(image: &Image<'_>, begin: u32, end: u32) -> Vec<u32> {
    let Some(code) = image.text.at(begin) else {
        return Vec::new();
    };
    let code = &code[..((end - begin) as usize).min(code.len())];
    let is_function_start = |rva: u32| {
        if image.functions.is_empty() {
            image.text.contains(rva)
        } else {
            image
                .functions
                .binary_search_by_key(&rva, |(b, _)| *b)
                .is_ok()
        }
    };
    let disp = |at: usize| {
        code.get(at..at + 4)
            .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let mut out = Vec::new();
    for (i, &byte) in code.iter().enumerate() {
        let here = begin + i as u32;
        if byte == 0xE8
            && let Some(rel) = disp(i + 1)
            && let Some(t) = u32::try_from(i64::from(here + 5) + i64::from(rel)).ok()
            && is_function_start(t)
        {
            out.push(t);
        }
    }
    out
}

/// Locates `ClientAccessGate`'s reader by Sunbird's own shape (module doc): the function loading
/// `"desktop_access_gate_blocked"`'s calls, taken two at a time, where the first of a pair is a
/// stub of at most 64 bytes whose own first call is the second of the pair.
pub fn find(image: &Image<'_>) -> Result<Found<AccessGateRead>, LocatorError> {
    let string_rva = image.find_str(BLOCKED_PAGE)?;
    let index = CallIndex::build(image);
    let page = exactly_one(
        "function loading the blocked-page string",
        index.loaders(image, string_rva),
    )?;
    let (page_begin, page_end) = image.function_of(page).ok_or_else(|| LocatorError::Bad {
        what: "blocked-page function".into(),
        why: "its own start has no .pdata entry".into(),
    })?;
    let mut reads: Vec<u32> = calls_in(image, page_begin, page_end)
        .windows(2)
        .filter_map(|pair| {
            let (stub_begin, stub_end) = image.function_of(pair[0])?;
            if stub_end - stub_begin > STUB_MAX {
                return None;
            }
            let first = *calls_in(image, stub_begin, stub_end).first()?;
            (first == pair[1]).then_some(pair[1])
        })
        .collect();
    // The same stub → reader chain can legitimately show up at more than one adjacent pair of
    // calls (the blocked-page function calling the same stub more than once); that is one
    // candidate seen twice, not two candidates.
    reads.sort_unstable();
    reads.dedup();
    let rva = exactly_one("ClientAccessGate reader", reads)?;
    Ok(Found::new(
        AccessGateRead { rva },
        "blocked-page string's loader's own calls, a <=64-byte stub whose first call is the next \
         call in that list (Sunbird's shape, ported; no AOB signature involved)",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locators::Region;

    /// `page` @0x1000 loads the string then calls `stub` (small) then `reader` (also `stub`'s own
    /// first call); `other` @0x1090 is never called by anything above and must not be picked.
    fn image() -> Image<'static> {
        let mut text = vec![0x90u8; 0x100];
        // page @0x1000: lea rcx, [rip + disp] -> the string ; call stub ; call reader ; ret
        // (the shape: `page`'s second call also happens to be `stub`'s own first call)
        text[0x00..0x03].copy_from_slice(&[0x48, 0x8D, 0x0D]);
        text[0x03..0x07].copy_from_slice(&((0x8002i64 - 0x1007) as i32).to_le_bytes());
        text[0x07] = 0xE8;
        text[0x08..0x0C].copy_from_slice(&((0x1030i64 - 0x100C) as i32).to_le_bytes());
        text[0x0C] = 0xE8;
        text[0x0D..0x11].copy_from_slice(&((0x1060i64 - 0x1011) as i32).to_le_bytes());
        text[0x11] = 0xC3;
        // stub @0x1030: call reader ; ret (small; its own first call is also `page`'s next call)
        text[0x30] = 0xE8;
        text[0x31..0x35].copy_from_slice(&((0x1060i64 - 0x1035) as i32).to_le_bytes());
        text[0x35] = 0xC3;
        // reader @0x1060: mov al, 1 ; ret
        text[0x60] = 0xC3;
        // other @0x1090: a function nothing above calls; must not be picked
        text[0x90] = 0xC3;
        let rdata = b"..desktop_access_gate_blocked..";
        Image {
            text: Region {
                rva: 0x1000,
                bytes: Box::leak(text.into_boxed_slice()),
            },
            rdata: Region {
                rva: 0x8000,
                bytes: Box::leak(rdata.to_vec().into_boxed_slice()),
            },
            functions: vec![
                (0x1000, 0x1020),
                (0x1030, 0x1036),
                (0x1060, 0x1061),
                (0x1090, 0x1091),
            ],
            image_base: 0,
        }
    }

    #[test]
    fn finds_the_reader_two_calls_deep_through_a_small_stub() {
        let found = find(&image()).unwrap();
        assert_eq!(found.value.rva, 0x1060);
    }

    #[test]
    fn missing_string_is_not_guessed() {
        let mut img = image();
        img.rdata = Region {
            rva: 0x8000,
            bytes: b"",
        };
        assert!(matches!(find(&img), Err(LocatorError::Missing { .. })));
    }

    #[test]
    fn a_stub_too_big_is_not_the_shape() {
        let mut img = image();
        // Widen `stub`'s own function bounds past STUB_MAX.
        img.functions[1] = (0x1030, 0x1030 + STUB_MAX + 1);
        assert!(matches!(find(&img), Err(LocatorError::Missing { .. })));
    }
}
