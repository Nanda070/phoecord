//! Phoenix's own restart (Ctrl+R, "Restart" after an update or a setting) keeps PhoeCord.
//!
//! Phoenix restarts the way GPUI does on Windows: it starts `powershell.exe` with a small script
//! and the variables `ZED_RESTART_PID`, `ZED_RESTART_EXECUTABLE` and `ZED_RESTART_ARGUMENTS`, then
//! quits; the script waits for that process to be gone and `Start-Process`es the exe again (the
//! script's text is in the exe, next to "failed to restart: PowerShell is unavailable"). The new
//! process is started by PowerShell, not by `phoecord launch`, so it came back without the loader:
//! without the access gate's bypass (2.4.26), the UI layer and, on the proxy transport, the proxy
//! variables (tester, 2026-12-08, on 0.1.0.2498).
//!
//! The detour on `CreateProcessW` (kernelbase's, which kernel32's export and Rust's
//! `std::process::Command` reach) recognises that one spawn by its variables and starts
//! `phoecord launch --channel phoenix --after-exit <this process>` in its place, without a window,
//! exactly as the settings page's "Restart Discord" does (`ui::system`, 2.3.24): the new launch
//! waits for this process (and its launch's proxy) to be gone, picks the transport from
//! `config.toml` and injects the loader before Phoenix runs. Every other spawn passes through
//! untouched. Phoenix's own restart arguments are not repeated (as with "Restart Discord").
//!
//! Only a client a `phoecord launch` started is changed: without [`crate::choice::ENV_LAUNCHER`]
//! the restart goes through PowerShell as before. **Not run on Phoenix** (2.5.1).

use crate::choice::{ENV_CACHE, ENV_LAUNCHER, ENV_MODE, ENV_SIGNATURES_HASH};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The variables GPUI's restart script reads.
pub const RESTART_PID: &str = "ZED_RESTART_PID";
pub const RESTART_EXECUTABLE: &str = "ZED_RESTART_EXECUTABLE";
pub const RESTART_ARGUMENTS: &str = "ZED_RESTART_ARGUMENTS";

/// The variables a relaunch does not pass on: the restart script's own, the ones the first launch
/// set for the loader (the new launch sets its own), and on the proxy transport the proxy ones
/// (the same list as `ui::system::relaunch`).
fn dropped(name: &str, proxy: bool) -> bool {
    let always = [
        RESTART_PID,
        RESTART_EXECUTABLE,
        RESTART_ARGUMENTS,
        ENV_MODE,
        ENV_CACHE,
        ENV_SIGNATURES_HASH,
        ENV_LAUNCHER,
    ];
    let proxy_vars = ["HTTPS_PROXY", "NO_PROXY"];
    always.iter().any(|v| v.eq_ignore_ascii_case(name))
        || (proxy && proxy_vars.iter().any(|v| v.eq_ignore_ascii_case(name)))
}

/// The variables of a `CREATE_UNICODE_ENVIRONMENT` block, in order. A name may start with `=`
/// (Windows' per-drive folders, `=C:=C:\…`): the separator is the first `=` after the first
/// character. Reading stops at the empty entry that ends the block.
pub fn parse_block(units: &[u16]) -> Vec<(OsString, OsString)> {
    use std::os::windows::ffi::OsStringExt;
    let mut vars = Vec::new();
    for entry in units.split(|&u| u == 0) {
        if entry.is_empty() {
            break;
        }
        let eq = entry
            .iter()
            .skip(1)
            .position(|&u| u == u16::from(b'='))
            .map(|i| i + 1);
        let (name, value) = match eq {
            Some(i) => (&entry[..i], &entry[i + 1..]),
            None => (entry, &[][..]),
        };
        vars.push((OsString::from_wide(name), OsString::from_wide(value)));
    }
    vars
}

/// The block for `vars`, in their order, each `NAME=value` NUL-terminated, ended by one more NUL.
pub fn encode_block(vars: &[(OsString, OsString)]) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let mut block = Vec::new();
    for (n, v) in vars {
        block.extend(n.encode_wide());
        block.push(u16::from(b'='));
        block.extend(v.encode_wide());
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

fn get<'a>(vars: &'a [(OsString, OsString)], name: &str) -> Option<&'a OsString> {
    vars.iter()
        .find(|(n, _)| n.to_str().is_some_and(|n| n.eq_ignore_ascii_case(name)))
        .map(|(_, v)| v)
}

/// What to start instead of the restart script.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub exe: PathBuf,
    pub command_line: String,
    /// Its folder, as the start menu shortcut and "Restart Discord" start it.
    pub folder: Option<PathBuf>,
    pub env: Vec<(OsString, OsString)>,
    /// Phoenix's own restart arguments, dropped (for the log line).
    pub dropped_arguments: Option<String>,
}

/// The relaunch for a spawn with `vars`, or `None` when the spawn is not this process's GPUI
/// restart (no `ZED_RESTART_EXECUTABLE`, or a `ZED_RESTART_PID` that is another process).
pub fn plan(vars: &[(OsString, OsString)], launcher: &Path, pid: u32, proxy: bool) -> Option<Plan> {
    get(vars, RESTART_EXECUTABLE)?;
    if let Some(p) = get(vars, RESTART_PID)
        && p.to_str().and_then(|p| p.trim().parse::<u32>().ok()) != Some(pid)
    {
        return None;
    }
    let dropped_arguments = get(vars, RESTART_ARGUMENTS)
        .map(|a| a.to_string_lossy().into_owned())
        .filter(|a| !a.trim().is_empty());
    let env = vars
        .iter()
        .filter(|(n, _)| !n.to_str().is_some_and(|n| dropped(n, proxy)))
        .cloned()
        .collect();
    Some(Plan {
        exe: launcher.to_path_buf(),
        // The arguments are fixed tokens; only the path needs quotes (no `"` in a Windows path).
        command_line: format!(
            "\"{}\" launch --channel phoenix --after-exit {pid}",
            launcher.display()
        ),
        folder: launcher.parent().map(Path::to_path_buf),
        env,
        dropped_arguments,
    })
}

#[cfg(all(windows, target_arch = "x86_64", feature = "dll"))]
pub use imp::*;

#[cfg(all(windows, target_arch = "x86_64", feature = "dll"))]
mod imp {
    use super::{Plan, encode_block, parse_block, plan};
    use crate::hook::{HookError, HookSet};
    use std::ffi::{OsStr, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use windows_sys::Win32::Foundation::FALSE;
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Threading::{
        CREATE_NEW_CONSOLE, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, DETACHED_PROCESS,
        PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW,
    };
    use windows_sys::core::BOOL;

    type CreateProcessW = unsafe extern "system" fn(
        *const u16,
        *mut u16,
        *const SECURITY_ATTRIBUTES,
        *const SECURITY_ATTRIBUTES,
        BOOL,
        PROCESS_CREATION_FLAGS,
        *const c_void,
        *const u16,
        *const STARTUPINFOW,
        *mut PROCESS_INFORMATION,
    ) -> BOOL;

    static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

    /// Who relaunches this client, set once at [`prepare`].
    struct Setup {
        launcher: PathBuf,
        proxy: bool,
        log: Option<PathBuf>,
    }
    static SETUP: OnceLock<Setup> = OnceLock::new();

    fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain([0]).collect()
    }

    /// The variables the spawn gets: its own block when it passes one, else this process's.
    ///
    /// # Safety
    /// `env` is null or a block of the kind `flags` says (`CREATE_UNICODE_ENVIRONMENT`: UTF-16).
    unsafe fn spawn_vars(
        env: *const c_void,
        flags: PROCESS_CREATION_FLAGS,
    ) -> Option<Vec<(std::ffi::OsString, std::ffi::OsString)>> {
        if env.is_null() {
            return Some(std::env::vars_os().collect());
        }
        if flags & CREATE_UNICODE_ENVIRONMENT == 0 {
            // An ANSI block: not what Rust's `Command` passes, so not GPUI's restart.
            return None;
        }
        let p = env.cast::<u16>();
        // The block ends with two NULs in a row; a few MB is far past any real environment.
        let mut n = 0usize;
        // SAFETY: the caller passes a NUL-terminated block; reading stops at its end.
        unsafe {
            while n < (4 << 20) && !(*p.add(n) == 0 && (n == 0 || *p.add(n - 1) == 0)) {
                n += 1;
            }
            Some(parse_block(std::slice::from_raw_parts(p, n + 1)))
        }
    }

    /// The relaunch for this spawn, if it is the restart.
    ///
    /// # Safety
    /// As [`spawn_vars`].
    unsafe fn decide(env: *const c_void, flags: PROCESS_CREATION_FLAGS) -> Option<Plan> {
        let setup = SETUP.get()?;
        // SAFETY: forwarded.
        let vars = unsafe { spawn_vars(env, flags) }?;
        plan(&vars, &setup.launcher, std::process::id(), setup.proxy)
    }

    fn log(line: &str) {
        if let Some(s) = SETUP.get() {
            crate::log::Logger::new(s.log.clone()).log(line);
        }
    }

    unsafe extern "system" fn on_create_process(
        app: *const u16,
        cmd: *mut u16,
        pa: *const SECURITY_ATTRIBUTES,
        ta: *const SECURITY_ATTRIBUTES,
        inherit: BOOL,
        flags: PROCESS_CREATION_FLAGS,
        env: *const c_void,
        cwd: *const u16,
        si: *const STARTUPINFOW,
        pi: *mut PROCESS_INFORMATION,
    ) -> BOOL {
        let original = ORIGINAL.load(Ordering::Acquire);
        if original == 0 {
            return FALSE;
        }
        // SAFETY: the trampoline of kernelbase's `CreateProcessW`, same signature.
        let original: CreateProcessW = unsafe { std::mem::transmute(original) };
        // A panic must never unwind into the client: then the spawn passes through.
        // SAFETY: `env` and `flags` are the caller's own arguments to `CreateProcessW`.
        let found = std::panic::catch_unwind(|| unsafe { decide(env, flags) })
            .ok()
            .flatten();
        let Some(p) = found else {
            // SAFETY: the caller's own arguments, unchanged.
            return unsafe { original(app, cmd, pa, ta, inherit, flags, env, cwd, si, pi) };
        };
        let exe = wide(p.exe.as_os_str());
        let mut line = wide(OsStr::new(&p.command_line));
        let block = encode_block(&p.env);
        let folder = p.folder.as_ref().map(|f| wide(f.as_os_str()));
        // Without a window, as "Restart Discord": a console flag would contradict it.
        let flags = (flags & !(CREATE_NEW_CONSOLE | DETACHED_PROCESS))
            | CREATE_NO_WINDOW
            | CREATE_UNICODE_ENVIRONMENT;
        // SAFETY: every buffer is NUL-terminated and lives until the call returns; `line` is
        // writable as `CreateProcessW` wants; `block` is a UTF-16 block matching the flag; the
        // caller's security attributes, handle inheritance, startup info and out-struct are
        // passed on as they came.
        let ok = unsafe {
            original(
                exe.as_ptr(),
                line.as_mut_ptr(),
                pa,
                ta,
                inherit,
                flags,
                block.as_ptr().cast(),
                folder.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()),
                si,
                pi,
            )
        };
        let dropped = p
            .dropped_arguments
            .map(|a| format!(" (Phoenix's arguments {a:?} not repeated)"))
            .unwrap_or_default();
        if ok != 0 {
            log(&format!(
                "restart: Phoenix restarts through {}{dropped}",
                p.command_line
            ));
            ok
        } else {
            let e = std::io::Error::last_os_error();
            log(&format!(
                "restart: could not start {} ({e}); Phoenix restarts without PhoeCord",
                p.command_line
            ));
            // SAFETY: the caller's own arguments, unchanged: its restart still happens.
            unsafe { original(app, cmd, pa, ta, inherit, flags, env, cwd, si, pi) }
        }
    }

    /// kernelbase's `CreateProcessW`, where kernel32's export and Rust's `Command` end up.
    fn target() -> Result<usize, String> {
        let name = wide(OsStr::new("kernelbase.dll"));
        // SAFETY: kernelbase is mapped in every Win32 process for its whole life; the names are
        // NUL-terminated.
        unsafe {
            let m = GetModuleHandleW(name.as_ptr());
            if m.is_null() {
                return Err("kernelbase.dll is not loaded".into());
            }
            GetProcAddress(m, c"CreateProcessW".as_ptr().cast())
                .map(|f| f as usize)
                .ok_or_else(|| "kernelbase.dll has no CreateProcessW".into())
        }
    }

    /// Prepares the detour (active after `set.install_all()`): restarts of this process go through
    /// `launcher`. `proxy` drops the proxy variables from the relaunch; `log` is `loader.log`.
    pub fn prepare(
        set: &mut HookSet,
        launcher: PathBuf,
        proxy: bool,
        log: Option<PathBuf>,
    ) -> Result<(), String> {
        let target = target()?;
        SETUP
            .set(Setup {
                launcher,
                proxy,
                log,
            })
            .map_err(|_| "already prepared".to_string())?;
        // SAFETY: `target` is the exported entry of `CreateProcessW`, a normal function with a
        // relocatable prologue; the detour has its exact signature and ABI.
        let hook = unsafe { set.add(target as *const (), on_create_process as *const ()) }
            .map_err(|e: HookError| e.to_string())?;
        ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::{
            PROCESS_NAME_WIN32, QueryFullProcessImageNameW,
        };

        fn image(child: &std::process::Child) -> PathBuf {
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            // SAFETY: a live process handle of our own child; `buf` holds `len` units.
            let ok = unsafe {
                QueryFullProcessImageNameW(
                    child.as_raw_handle() as _,
                    PROCESS_NAME_WIN32,
                    buf.as_mut_ptr(),
                    &mut len,
                )
            };
            assert_ne!(ok, 0);
            PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]))
        }

        /// The real detour on this test process's own kernelbase: a spawn carrying GPUI's
        /// restart variables starts the launcher instead; any other spawn is untouched.
        #[test]
        fn the_restart_spawn_starts_the_launcher_and_others_pass() {
            let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
            // A harmless stand-in for `phoecord.exe`: it ignores `launch …` and exits.
            let launcher = system.join("hostname.exe");
            let mut set = HookSet::new();
            prepare(&mut set, launcher.clone(), true, None).unwrap();
            set.install_all().unwrap();

            let mut restart = std::process::Command::new(system.join("whoami.exe"))
                .env(super::super::RESTART_EXECUTABLE, "C:\\Discord.exe")
                .env(super::super::RESTART_PID, std::process::id().to_string())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let mut other = std::process::Command::new(system.join("whoami.exe"))
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let (r, o) = (image(&restart), image(&other));
            let _ = (restart.wait(), other.wait());
            set.uninstall_all().unwrap();

            assert!(
                r.to_string_lossy().to_lowercase().ends_with("hostname.exe"),
                "restart started {}",
                r.display()
            );
            assert!(
                o.to_string_lossy().to_lowercase().ends_with("whoami.exe"),
                "other spawn started {}",
                o.display()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(n, v)| ((*n).into(), (*v).into()))
            .collect()
    }

    #[test]
    fn a_block_reads_back_in_order_with_drive_folders() {
        let v = vars(&[("=C:", "C:\\x"), ("PATH", "a;b"), ("EMPTY", "")]);
        let block = encode_block(&v);
        assert_eq!(&block[block.len() - 2..], &[0, 0]);
        assert_eq!(parse_block(&block), v);
        assert!(parse_block(&[0, 0]).is_empty());
        assert_eq!(encode_block(&[]), vec![0, 0]);
    }

    #[test]
    fn only_this_processes_gpui_restart_is_replaced() {
        let l = Path::new("C:\\Users\\U\\AppData\\Local\\PhoeCord\\phoecord.exe");
        assert_eq!(plan(&vars(&[("PATH", "x")]), l, 42, false), None);
        let other = vars(&[(RESTART_EXECUTABLE, "D.exe"), (RESTART_PID, "7")]);
        assert_eq!(
            plan(&other, l, 42, false),
            None,
            "another process's restart"
        );

        let mine = vars(&[
            ("=C:", "C:\\x"),
            ("PATH", "x"),
            ("zed_restart_executable", "C:\\Discord.exe"),
            (RESTART_PID, "42"),
            (RESTART_ARGUMENTS, "--foo"),
            (ENV_MODE, "proxy"),
            (ENV_LAUNCHER, "C:\\phoecord.exe"),
            ("HTTPS_PROXY", "http://127.0.0.1:18463"),
            ("https_proxy", "http://127.0.0.1:18463"),
            ("NO_PROXY", "localhost"),
        ]);
        let p = plan(&mine, l, 42, true).unwrap();
        assert_eq!(p.exe, l);
        assert_eq!(
            p.command_line,
            "\"C:\\Users\\U\\AppData\\Local\\PhoeCord\\phoecord.exe\" launch --channel phoenix --after-exit 42"
        );
        assert_eq!(
            p.folder.as_deref(),
            Some(Path::new("C:\\Users\\U\\AppData\\Local\\PhoeCord"))
        );
        assert_eq!(p.env, vars(&[("=C:", "C:\\x"), ("PATH", "x")]));
        assert_eq!(p.dropped_arguments.as_deref(), Some("--foo"));

        // In-process: no proxy variables were set by the launch, any the user has stay.
        let p = plan(&mine, l, 42, false).unwrap();
        assert!(p.env.iter().any(|(n, _)| n == "HTTPS_PROXY"));
    }
}
