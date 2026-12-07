//! FontChanger (2.4.27): Discord's own font families swapped for installed ones.
//!
//! GPUI's `TextSystem::resolve_font(&self, font: &Font) -> FontId` is detoured (found by
//! `phoecord_sigs::locate::resolve_font`). On entry, before its caches, a `gg sans` or
//! `ABC Ginto` family becomes the main font and `gg sans mono` the code font, so a change shows
//! once text is laid out again. A family the system cannot find falls back to its UI font, as
//! GPUI does for any font.
//!
//! `[plugins.font_changer]`: `enabled`, `mainFont` and `monoFont` (installed family names, empty
//! for Discord's own), read once when the loader starts: a change needs a client restart. Off by
//! default.

use phoecord_transport::config::Config;
use std::sync::{PoisonError, RwLock};

/// The plugin's table in `config.toml`.
pub const ID: &str = "font_changer";

/// The main and code families, empty for Discord's own.
static FONTS: RwLock<(&'static str, &'static str)> = RwLock::new(("", ""));

/// Whether the user switched it on.
pub fn wanted(cfg: &Config) -> bool {
    cfg.is_enabled(ID)
}

/// The family a setting holds, trimmed, empty when it is not set.
fn family(cfg: &Config, key: &str) -> String {
    cfg.plugins
        .get(ID)
        .and_then(|t| t.get(key))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

/// The configured main and code families, `""` for Discord's own.
pub fn families(cfg: &Config) -> (String, String) {
    (family(cfg, "mainFont"), family(cfg, "monoFont"))
}

/// Keeps both families for the detour (`""` keeps Discord's). Each is leaked once: GPUI borrows a
/// family as a `&'static str`, and this runs once at start.
pub fn set(main: &str, mono: &str) {
    let leak = |s: &str| -> &'static str {
        if s.is_empty() {
            ""
        } else {
            Box::leak(s.to_owned().into_boxed_str())
        }
    };
    *FONTS.write().unwrap_or_else(PoisonError::into_inner) = (leak(main), leak(mono));
}

/// Which of Discord's families a name is.
#[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Main,
    Mono,
}

#[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
impl Role {
    fn of(family: &str) -> Option<Role> {
        if family.starts_with("gg sans mono") {
            Some(Role::Mono)
        } else if family.starts_with("gg sans") || family.starts_with("ABC Ginto") {
            Some(Role::Main)
        } else {
            None
        }
    }
}

/// The family `name` becomes under `fonts`, `None` to keep it.
#[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
fn replacement(fonts: (&'static str, &'static str), name: &str) -> Option<&'static str> {
    let to = match Role::of(name)? {
        Role::Main => fonts.0,
        Role::Mono => fonts.1,
    };
    (!to.is_empty()).then_some(to)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::prepare;

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::{FONTS, replacement};
    use crate::hook::{HookError, HookSet};
    use std::sync::PoisonError;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// `gpui::SharedString` (24 bytes): tag `0x18` is `Static(&'static str)` and `0x19` is
    /// `Arc<str>`, the `ArcInner` at `ptr` with the bytes at `+0x10`. A smaller tag is the length
    /// of up to 23 bytes stored inline after it.
    #[repr(C)]
    struct SharedString {
        tag: u8,
        _pad: [u8; 7],
        ptr: *const u8,
        len: usize,
    }

    const STATIC: u8 = 0x18;
    const ARC: u8 = 0x19;

    /// `TextSystem::resolve_font(&self, &Font) -> FontId`; the family is the font's first field.
    type ResolveFn = unsafe extern "C" fn(*const u8, *mut SharedString) -> usize;

    /// The relocated original.
    static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

    /// The family's text, borrowed from `family`.
    ///
    /// # Safety
    /// `family` is a live `SharedString`.
    unsafe fn text(family: &SharedString) -> Option<&str> {
        let (bytes, len) = match family.tag {
            len @ 0..STATIC => {
                let inline = std::ptr::from_ref(family).cast::<u8>().wrapping_add(1);
                (inline, usize::from(len))
            }
            STATIC => (family.ptr, family.len),
            // SAFETY: an `Arc<str>`'s bytes follow its two counts.
            ARC => (unsafe { family.ptr.add(16) }, family.len),
            _ => return None,
        };
        if bytes.is_null() || len > 256 {
            return None;
        }
        // SAFETY: the string's own bytes, live as long as `family`.
        std::str::from_utf8(unsafe { std::slice::from_raw_parts(bytes, len) }).ok()
    }

    /// Rewrites `font.family`, then runs the original.
    unsafe extern "C" fn on_resolve_font(system: *const u8, family: *mut SharedString) -> usize {
        let fonts = *FONTS.read().unwrap_or_else(PoisonError::into_inner);
        // A panic must not unwind into the text system.
        let _ = std::panic::catch_unwind(|| {
            if fonts == ("", "") || family.is_null() {
                return;
            }
            // SAFETY: `resolve_font` received a live `&Font` whose `family` starts it.
            let Some(to) = (unsafe { text(&*family) }).and_then(|name| replacement(fonts, name))
            else {
                return;
            };
            // SAFETY: the caller's `Font` outlives the call, and a static string needs no drop.
            // An `Arc` family overwritten keeps one count it never gives back, so its bytes live
            // on, bounded by Discord's few families.
            unsafe {
                family.write(SharedString {
                    tag: STATIC,
                    _pad: [0; 7],
                    ptr: to.as_ptr(),
                    len: to.len(),
                })
            };
        });
        let original = ORIGINAL.load(Ordering::Acquire);
        if original == 0 {
            return 0;
        }
        // SAFETY: the trampoline runs the original with the client's arguments.
        let original: ResolveFn = unsafe { std::mem::transmute(original) };
        unsafe { original(system, family) }
    }

    /// Prepares the detour over `resolve_font` at `target`.
    ///
    /// # Safety
    /// `target` must be the entry of `TextSystem::resolve_font`, located by the structural
    /// locator, with enough relocatable bytes at its start.
    pub unsafe fn prepare(set: &mut HookSet, target: usize) -> Result<(), HookError> {
        // SAFETY: forwarded from the caller's contract; the detour has the function's ABI.
        let hook = unsafe { set.add(target as *const (), on_resolve_font as *const ()) }?;
        ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn config(text: &str) -> Config {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "phoecord-font-changer-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        std::fs::write(&file, text).unwrap();
        let cfg = Config::load(&file).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        cfg
    }

    #[test]
    fn off_by_default_and_on_when_enabled() {
        assert!(!wanted(&Config::default()));
        assert!(wanted(&config("[plugins.font_changer]\nenabled = true")));
    }

    #[test]
    fn the_families_are_the_trimmed_settings() {
        let cfg = config(
            "[plugins.font_changer]\nenabled = true\nmainFont = \" Segoe UI \"\nmonoFont = \"Consolas\"",
        );
        assert_eq!(
            families(&cfg),
            ("Segoe UI".to_owned(), "Consolas".to_owned())
        );
        assert_eq!(families(&Config::default()), (String::new(), String::new()));
    }

    #[test]
    fn discords_families_map_to_the_roles() {
        assert_eq!(Role::of("gg sans"), Some(Role::Main));
        assert_eq!(Role::of("gg sans Medium"), Some(Role::Main));
        assert_eq!(Role::of("ABC Ginto Normal"), Some(Role::Main));
        assert_eq!(Role::of("gg sans mono"), Some(Role::Mono));
        assert_eq!(Role::of("Segoe UI"), None);
    }

    #[test]
    fn only_a_family_with_a_replacement_changes() {
        let fonts = ("Segoe UI", "");
        assert_eq!(replacement(fonts, "gg sans"), Some("Segoe UI"));
        assert_eq!(replacement(fonts, "gg sans mono"), None, "no code font set");
        assert_eq!(replacement(fonts, "Arial"), None);
        assert_eq!(replacement(("", ""), "gg sans"), None);
    }
}
