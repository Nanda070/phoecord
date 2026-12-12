//! No console window for `run` and `launch` (owner, 2026-12-08: "it must not be visible").
//!
//! `phoecord.exe` is a console program, so Windows opens a console window for it whenever it is
//! not started from a terminal: the "Discord Phoenix (PhoeCord)" shortcut, autostart (`run`), a
//! double click. Such a window has no other process on it. Then `run` and `launch` start
//! themselves again with the same arguments and no window ([`ENV`] marks the copy, so it never
//! does this twice), their output going to `<data>/phoecord.log`, and the first copy exits at
//! once: the window closes. Started from a terminal (another process shares the console) they
//! stay where they are, so their output is seen as before. The installer window and Phoenix's own
//! restart already start them without a console.

use std::path::Path;
#[cfg(any(windows, test))]
use std::path::PathBuf;

/// Set on the copy started without a window.
#[cfg(windows)]
pub const ENV: &str = "PHOECORD_DETACHED";
/// Where the copy without a window writes what it would have printed.
#[cfg(any(windows, test))]
pub const LOG: &str = "phoecord.log";

/// Whether this process should start again without a window: it has a console that no other
/// process uses, and it is not that copy already.
#[cfg(any(windows, test))]
pub fn wanted(console_processes: Option<u32>, already: bool) -> bool {
    !already && console_processes == Some(1)
}

/// The log file of the copy without a window.
#[cfg(any(windows, test))]
pub fn log_path(data: &Path) -> PathBuf {
    data.join(LOG)
}

/// How many processes use this process's console (`None`: it has none, or Windows cannot say).
#[cfg(windows)]
fn console_processes() -> Option<u32> {
    let mut ids = [0u32; 4];
    // SAFETY: `ids` holds 4 ids, the count passed; the call writes at most that many.
    let n = unsafe {
        windows_sys::Win32::System::Console::GetConsoleProcessList(
            ids.as_mut_ptr(),
            ids.len() as u32,
        )
    };
    (n > 0).then_some(n)
}

/// Starts this program again without a window when [`wanted`], and then returns `true`: the
/// caller exits. Any failure leaves this process running in its window, as before.
#[cfg(windows)]
pub fn relaunch_hidden(data: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};
    if !wanted(console_processes(), std::env::var_os(ENV).is_some()) {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let file = log_path(data);
    let Ok(out) = std::fs::create_dir_all(data).and_then(|()| std::fs::File::create(&file)) else {
        return false;
    };
    let Ok(err) = out.try_clone() else {
        return false;
    };
    std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .env(ENV, "1")
        .env(crate::timing::ENV_T0, crate::timing::epoch_ms().to_string())
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::null())
        .stdout(out)
        .stderr(err)
        .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .is_ok()
}

#[cfg(not(windows))]
pub fn relaunch_hidden(_: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_window_of_its_own_is_left() {
        assert!(wanted(Some(1), false), "shortcut, autostart, double click");
        assert!(!wanted(Some(2), false), "a terminal shares the console");
        assert!(
            !wanted(None, false),
            "no console at all (the installer window, a restart)"
        );
        assert!(!wanted(Some(1), true), "the copy never starts another");
        assert_eq!(
            log_path(Path::new("d")),
            Path::new("d").join("phoecord.log")
        );
    }
}
