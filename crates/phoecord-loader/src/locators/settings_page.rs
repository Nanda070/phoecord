//! Locator for what PhoeCord's native settings page (task 2.3.3) hooks and calls, apart from the
//! element builders of the signature table, all checked against Phoenix `0.1.0.2208` only.
//!
//! * the user settings section **render**: its own 48-byte prologue (`RENDER_AOB`, from the 2.3.3
//!   settings probe, `phoecord-recon` issue #3), unique on its own;
//! * the client's **switch row** and its **label setter** (a plain `SharedString`), and the
//!   switch row's **`into_any_element`** (private recon note
//!   `ken-static-2.3.3-switch-row-2026-11-30.md`): each a masked AOB of the function's own
//!   start. Stack sizes, stack offsets and `rel32`s are masked. What the hook relies on is not:
//!   the row's size, where the id and the state go, the label's offset, and the length of the
//!   component's type name.

use super::{Found, Image, LocatorError, exactly_one};
use crate::aob::Pattern;

/// The render and the switch row's functions, as RVAs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsPage {
    pub render_rva: u32,
    /// `(out, id_ptr, id_len, checked)`.
    pub switch_row_rva: u32,
    /// `(out, row, shared_string)`.
    pub switch_label_rva: u32,
    /// `into_any_element(out, row)`.
    pub switch_into_any_rva: u32,
}

const RENDER_AOB: &str = "55 41 57 41 56 41 55 41 54 56 57 53 48 81 EC F8 08 00 00 48 8D AC 24 80 00 00 00 48 C7 85 70 08 00 00 FE FF FF FF 4C 89 8D 90 07 00 00 4C 89 85";

/// The `ElementId` (`2`) of a static string (`0x18`) from `rdx`, `r8`; the state from `r9b`.
const SWITCH_ROW_AOB: &str = "55 56 57 53 48 81 EC ?? ?? 00 00 48 8D AC 24 80 00 00 00 48 C7 85 ?? ?? 00 00 FE FF FF FF 44 88 CE 48 89 CB C6 85 ?? ?? 00 00 18 48 89 95 ?? ?? 00 00 4C 89 85 ?? ?? 00 00 C6 85 ?? ?? 00 00 02";

/// Drops the old `SharedString` label at row `+0x98` before it takes the new one from `r8`.
const SWITCH_LABEL_AOB: &str = "55 56 48 83 EC ?? 48 8D 6C 24 ?? 48 C7 45 00 FE FF FF FF 4C 89 45 F8 48 89 CE 48 8D 82 98 00 00 00 48 89 45 E8 48 89 55 F0 0F B6 82 98 00 00 00 3C FF 74 ?? 3C 19 72";

/// Copies the `0x248`-byte row and names the component (a `0x19`-byte type name).
const SWITCH_INTO_ANY_AOB: &str = "56 48 81 EC ?? ?? 00 00 48 89 CE 48 8D 4C 24 30 41 B8 48 02 00 00 E8 ?? ?? ?? ?? C7 84 24 ?? ?? 00 00 00 00 00 00 48 C7 84 24 ?? ?? 00 00 02 00 00 00 48 C7 84 24 ?? ?? 00 00 00 00 00 00 48 C7 44 24 20 00 00 00 00 C6 84 24 ?? ?? 00 00 00 48 8D 05 ?? ?? ?? ?? 48 89 84 24 ?? ?? 00 00 48 C7 84 24 ?? ?? 00 00 19 00 00 00";

/// The one place in `.text` that `aob` matches.
fn unique(image: &Image<'_>, what: &str, aob: &str) -> Result<u32, LocatorError> {
    let pattern = Pattern::parse(aob).expect("locator AOB is a fixed, valid pattern");
    exactly_one(
        what,
        pattern
            .find_all(image.text.bytes)
            .map(|off| image.text.rva + off as u32),
    )
}

/// All four, or none: a page without its switches is not drawn half.
pub fn find(image: &Image<'_>) -> Located<SettingsPage> {
    Ok(Found::new(
        SettingsPage {
            render_rva: unique(image, "user settings section render", RENDER_AOB)?,
            switch_row_rva: unique(image, "switch row", SWITCH_ROW_AOB)?,
            switch_label_rva: unique(image, "switch row label setter", SWITCH_LABEL_AOB)?,
            switch_into_any_rva: unique(image, "switch row into_any_element", SWITCH_INTO_ANY_AOB)?,
        },
        "the render and the switch row, its label setter and its into_any_element: each a \
         masked AOB of the function's start (phoecord-recon, 2026-11-30)",
    ))
}

type Located<T> = Result<Found<T>, LocatorError>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locators::Region;

    /// The pattern with `0x90` in its masked places.
    fn pattern_bytes(pattern: &str) -> Vec<u8> {
        pattern
            .split_whitespace()
            .map(|t| {
                if t == "??" {
                    0x90
                } else {
                    u8::from_str_radix(t, 16).unwrap()
                }
            })
            .collect()
    }

    const PLACED: [(usize, &str); 4] = [
        (0x20, RENDER_AOB),
        (0x200, SWITCH_ROW_AOB),
        (0x400, SWITCH_LABEL_AOB),
        (0x600, SWITCH_INTO_ANY_AOB),
    ];

    /// An image with each of `PLACED` except `without`, and the `again` one a second time.
    fn image(without: Option<usize>, again: Option<usize>) -> Image<'static> {
        let mut text = vec![0xCCu8; 0x1000];
        let mut put = |at: usize, aob: &str| {
            let bytes = pattern_bytes(aob);
            text[at..at + bytes.len()].copy_from_slice(&bytes);
        };
        for (i, (at, aob)) in PLACED.iter().enumerate() {
            if without != Some(i) {
                put(*at, aob);
            }
        }
        if let Some(i) = again {
            put(0x800, PLACED[i].1);
        }
        Image {
            text: Region {
                rva: 0x1000,
                bytes: Box::leak(text.into_boxed_slice()),
            },
            rdata: Region { rva: 0, bytes: &[] },
            functions: vec![],
            image_base: 0,
        }
    }

    #[test]
    fn finds_all_four() {
        assert_eq!(
            find(&image(None, None)).unwrap().value,
            SettingsPage {
                render_rva: 0x1020,
                switch_row_rva: 0x1200,
                switch_label_rva: 0x1400,
                switch_into_any_rva: 0x1600,
            }
        );
    }

    #[test]
    fn one_missing_or_doubled_is_not_guessed() {
        for i in 0..PLACED.len() {
            assert!(
                matches!(
                    find(&image(Some(i), None)),
                    Err(LocatorError::Missing { .. })
                ),
                "{i}"
            );
            assert!(
                matches!(
                    find(&image(None, Some(i))),
                    Err(LocatorError::Ambiguous { count: 2, .. })
                ),
                "{i}"
            );
        }
    }
}
