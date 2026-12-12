//! BetterRoleDot: a click on a role's colour dot copies the colour (Vencord: BetterRoleDot).
//!
//! Ported from Vencord `src/plugins/betterRoleDot/index.ts` (GPL-3.0-or-later, Copyright (c) 2023
//! Vendicated and contributors; authors Ven, Cyn). Vencord does two things: the role dot of a role
//! pill (the user popout's roles, the member list's dot style) copies the role's colour when
//! clicked, and the setting `bothStyles` shows the dot and the coloured name together, where
//! Discord's own "role colour style" shows only one.
//!
//! Settings as Vencord's (`[plugins.better_role_dot]`): `bothStyles` (`false`) and
//! `copyRoleColorInEmbed` (`false`: the colour is copied as `#rrggbb`; `true`: as the link of a
//! single-colour image, which Discord shows as a swatch when the link is sent). Read when the
//! client starts.
//!
//! **On Phoenix** (live run of P.58, 2026-12-12, Stable 2.0.101321): the member list, the author
//! header and the autocomplete never draw a role dot (no role-colour style setting exists in
//! Phoenix's Accessibility page), so `bothStyles` has nothing to switch and is kept only so a
//! config carried over from Vencord reads. Phoenix's own role pills draw their dot inside a
//! builder with no hook for a click, so the loader (`phoecord_loader::hooks::role_dots`) draws a
//! row of the member's role colours as dots under the profile's roles, each a button that copies
//! its colour. The colours come from the names model ([`crate::names::Names::role_colors`]).
//!
//! The plugin reacts to no traffic; it is the switch and the settings.

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Verdict};

const PLUGIN_ID: &str = "better_role_dot";
/// The single-colour image service Vencord's "copy in embed" uses.
const SWATCH_URL: &str = "https://singlecolorimage.com/get";

/// The settings, as the loader reads them at start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Vencord's `bothStyles`; no effect on Phoenix (see the module docs).
    pub both_styles: bool,
    /// Vencord's `copyRoleColorInEmbed`.
    pub copy_in_embed: bool,
}

impl Options {
    /// The options from a `[plugins.better_role_dot]` table's values.
    pub fn from_flags(both_styles: Option<bool>, copy_in_embed: Option<bool>) -> Options {
        Options {
            both_styles: both_styles.unwrap_or(false),
            copy_in_embed: copy_in_embed.unwrap_or(false),
        }
    }
}

/// The key of `bothStyles`.
pub const KEY_BOTH_STYLES: &str = "bothStyles";
/// The key of `copyRoleColorInEmbed`.
pub const KEY_EMBED: &str = "copyRoleColorInEmbed";
/// The plugin's id (its table in `config.toml`).
pub const ID: &str = PLUGIN_ID;

/// `0xRRGGBB` as `#rrggbb`.
pub fn hex(color: u32) -> String {
    format!("#{:06x}", color & 0x00ff_ffff)
}

/// What a click copies for `color`.
pub fn copied(color: u32, options: Options) -> String {
    let hex = hex(color);
    if options.copy_in_embed {
        format!("{SWATCH_URL}/{}/80x80", &hex[1..])
    } else {
        hex
    }
}

pub struct BetterRoleDot {
    manifest: Manifest,
}

impl BetterRoleDot {
    pub fn new() -> BetterRoleDot {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "BetterRoleDot",
            env!("CARGO_PKG_VERSION"),
            "Copies a role's colour when its dot is clicked, and can show the dot with the coloured name.",
        );
        m.authors = vec!["Ven".into(), "Cyn".into()];
        m.vencord = Some("BetterRoleDot".into());
        BetterRoleDot { manifest: m }
    }
}

impl Default for BetterRoleDot {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for BetterRoleDot {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The loader draws the dots; nothing in the traffic changes.
    fn wants(&self, _: &EventKind) -> bool {
        false
    }

    fn on_event(&self, _: &mut dyn Host, _: Event<'_>) -> Verdict {
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_is_six_lowercase_hex_digits() {
        assert_eq!(hex(0xff0000), "#ff0000");
        assert_eq!(hex(0x00000a), "#00000a");
        assert_eq!(hex(0xff_12_34_56), "#123456", "the top byte is dropped");
    }

    #[test]
    fn the_embed_copy_is_a_swatch_link() {
        let plain = Options::default();
        assert_eq!(copied(0x1abc9c, plain), "#1abc9c");
        let embed = Options::from_flags(None, Some(true));
        assert_eq!(
            copied(0x1abc9c, embed),
            "https://singlecolorimage.com/get/1abc9c/80x80"
        );
    }

    #[test]
    fn settings_default_to_vencords() {
        assert_eq!(Options::from_flags(None, None), Options::default());
        assert!(Options::from_flags(Some(true), None).both_styles);
    }

    #[test]
    fn it_is_a_switch_only() {
        let p = BetterRoleDot::new();
        assert_eq!(p.manifest().id, PLUGIN_ID);
        assert!(!p.wants(&EventKind::Dispatch {
            name: "GUILD_ROLE_UPDATE"
        }));
    }
}
