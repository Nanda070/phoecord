//! NotificationVolume (2.4.27): the app's own sounds (notification, call, UI) play quieter.
//!
//! Phoenix plays them through one function that takes the sound's volume as an `f32` (the fourth
//! argument, in `xmm3` on Win64) and puts it in the command it sends to the audio thread. Its
//! entry goes through a small shim that multiplies that register by a factor, then jumps to the
//! relocated original with every other register as the client passed it. Voice, video and the
//! media engine's sounds keep their level. The play function is found by
//! `phoecord_sigs::locate::sounds`.
//!
//! `[plugins.notification_volume]`: `enabled`, and `volume` (0 to 100 percent, default 50), read
//! once when the loader starts: a change needs a client restart. Off by default.

use phoecord_transport::config::Config;
use std::sync::atomic::{AtomicU32, Ordering};

/// The plugin's table in `config.toml`.
pub const ID: &str = "notification_volume";
/// The volume when `volume` is not set.
pub const DEFAULT_PERCENT: u8 = 50;

/// The factor as `f32` bits, which the shim reads. 1.0 leaves every volume exact.
static FACTOR: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());

/// Whether the user switched it on.
pub fn wanted(cfg: &Config) -> bool {
    cfg.is_enabled(ID)
}

/// The configured volume, 0 to 100.
pub fn percent(cfg: &Config) -> u8 {
    let value = cfg
        .plugins
        .get(ID)
        .and_then(|t| t.get("volume"))
        .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)));
    match value {
        Some(v) if v.is_finite() => v.round().clamp(0.0, 100.0) as u8,
        _ => DEFAULT_PERCENT,
    }
}

/// Plays sounds at `percent` of the volume the client asks for.
pub fn set(percent: u8) {
    let factor = f32::from(percent.min(100)) / 100.0;
    FACTOR.store(factor.to_bits(), Ordering::Release);
}

/// The factor now in force.
pub fn factor() -> f32 {
    f32::from_bits(FACTOR.load(Ordering::Acquire))
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::prepare;

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::FACTOR;
    use crate::hook::{HookError, HookSet};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The relocated original, which the shim jumps to.
    static PLAY: AtomicUsize = AtomicUsize::new(0);

    /// Scales the volume (`xmm3`) and runs the original with every other register untouched.
    #[unsafe(naked)]
    unsafe extern "C" fn shim() {
        std::arch::naked_asm!(
            "mulss xmm3, dword ptr [rip + {factor}]",
            "jmp qword ptr [rip + {play}]",
            factor = sym FACTOR,
            play = sym PLAY,
        );
    }

    /// Prepares the shim over the sound player at `target`; the original's address is kept when
    /// the set is installed.
    ///
    /// # Safety
    /// `target` must be the entry of the sound player, located by the structural locator, with
    /// enough relocatable bytes at its start.
    pub unsafe fn prepare(set: &mut HookSet, target: usize) -> Result<(), HookError> {
        // SAFETY: forwarded from the caller's contract; the shim keeps the player's ABI.
        let hook = unsafe { set.add(target as *const (), shim as *const ()) }?;
        PLAY.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn config(text: &str) -> Config {
        // Tests run in parallel: each call needs its own directory.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "phoecord-sound-volume-{}-{}",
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
        assert!(wanted(&config(
            "[plugins.notification_volume]\nenabled = true"
        )));
    }

    #[test]
    fn the_volume_is_a_clamped_percent_with_a_default_of_fifty() {
        let p = |extra: &str| {
            percent(&config(&format!(
                "[plugins.notification_volume]\nenabled = true\n{extra}"
            )))
        };
        assert_eq!(p(""), 50);
        assert_eq!(p("volume = 20"), 20);
        assert_eq!(p("volume = 12.6"), 13);
        assert_eq!(p("volume = 400"), 100);
        assert_eq!(p("volume = -3"), 0);
    }

    #[test]
    fn the_factor_follows_the_percent() {
        set(25);
        assert!((factor() - 0.25).abs() < f32::EPSILON);
        set(250);
        assert!((factor() - 1.0).abs() < f32::EPSILON);
        set(100);
    }
}
