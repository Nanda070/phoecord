//! What the macOS constructor decides before the client's `main` (P.89): whether this process is
//! the one to work in.
//!
//! dyld inserts the library into the process `phoecord launch` started, PhoeCord's re-signed copy
//! of Phoenix. The variable is inherited by what Phoenix starts, but its helpers
//! (`Frameworks/Discord Helper*.app`) keep Discord's hardened signature, for which dyld ignores
//! it; a helper that did load it (or a re-signed one) is told apart by its executable's name and
//! by Chromium's `--type=`, as on Linux.
//!
//! Plain string logic: built and tested on every OS.

use crate::choice::{ENV_GATE_ONLY, Launched, gate_only_value};
pub use crate::linux::start::{ENV_OFF, Start};

/// Set in the environment of Phoenix's crash handler, the client's own executable started again.
pub const CRASH_PARENT: &str = "DISCORD_DESKTOP_CRASH_PARENT";

/// Whether `exe` is the client's own executable: `<bundle>.app/Contents/MacOS/<name>`, not one of
/// the helper apps inside `Contents/Frameworks`.
pub fn is_client_exe(exe: &str) -> bool {
    let mut parts = exe.rsplit('/');
    let (Some(name), Some(macos), Some(contents), Some(app)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let in_frameworks = exe.contains("/Contents/Frameworks/");
    !name.is_empty()
        && !name.starts_with("Discord Helper")
        && macos == "MacOS"
        && contents == "Contents"
        && app.ends_with(".app")
        && !in_frameworks
}

/// The decision, from the executable's path, the process's arguments and its environment.
pub fn decide(exe: Option<&str>, args: &[String], get: impl Fn(&str) -> Option<String>) -> Start {
    if get(ENV_OFF).is_some_and(|v| v.trim() == "0") {
        return Start::StayOut("turned off by PHOECORD_LOADER=0");
    }
    let Some(exe) = exe else {
        return Start::StayOut("no executable path");
    };
    if !is_client_exe(exe) {
        return Start::StayOut("not the Discord client");
    }
    if args
        .iter()
        .any(|a| crate::version::is_child_process(a.as_str()))
    {
        return Start::StayOut("a helper process of the client");
    }
    // Phoenix starts its own executable again as its crash handler, named "Discord Phoenix Crash
    // Handler" in `argv[0]` and told its parent's pid (live, 2.0.101321).
    if get(CRASH_PARENT).is_some() || args.first().is_some_and(|a| a.contains("Crash Handler")) {
        return Start::StayOut("the client's crash handler");
    }
    Start::Run {
        gate_only: gate_only_value(get(ENV_GATE_ONLY).as_deref()),
        launched: Launched::from_vars(&get),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENT: &str = "/Users/u/Library/Application Support/phoecord/phoenix-macos/Discord.app/Contents/MacOS/Discord";

    #[test]
    fn only_the_bundle_s_own_executable_is_worked_in() {
        assert!(is_client_exe(CLIENT));
        assert!(!is_client_exe(
            "/x/Discord.app/Contents/Frameworks/Discord Helper (Renderer).app/Contents/MacOS/Discord Helper (Renderer)"
        ));
        assert!(!is_client_exe("/bin/sh"));
        assert!(!is_client_exe("/x/Discord.app/Contents/Resources/Discord"));
        let none = |_: &str| None;
        assert_eq!(
            decide(Some("/usr/bin/open"), &[], none),
            Start::StayOut("not the Discord client")
        );
        let helper = [CLIENT.to_string(), "--type=gpu-process".to_string()];
        assert_eq!(
            decide(Some(CLIENT), &helper, none),
            Start::StayOut("a helper process of the client")
        );
        assert_eq!(
            decide(Some(CLIENT), &[CLIENT.to_string()], none),
            Start::Run {
                gate_only: false,
                launched: None
            }
        );
        let crash = |k: &str| (k == CRASH_PARENT).then(|| "25935".to_string());
        assert_eq!(
            decide(Some(CLIENT), &[CLIENT.to_string()], crash),
            Start::StayOut("the client's crash handler")
        );
        assert_eq!(
            decide(
                Some(CLIENT),
                &["Discord Phoenix Crash Handler".to_string()],
                none
            ),
            Start::StayOut("the client's crash handler")
        );
        let off = |k: &str| (k == ENV_OFF).then(|| "0".to_string());
        assert!(matches!(decide(Some(CLIENT), &[], off), Start::StayOut(_)));
    }
}
