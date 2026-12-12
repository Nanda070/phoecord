//! Portable mode (groundwork for PhoeCord Portable, plan `phoecord-portable` M1; Windows only).
//!
//! A file `portable.txt` beside the running `phoecord.exe`, or one folder up (the layout
//! `<root>\app\phoecord.exe` + `<root>\portable.txt`), makes PhoeCord run from the folder that
//! holds it: every path PhoeCord and the Discord Phoenix it starts use is inside that folder, so
//! nothing is written to the real `%APPDATA%` / `%LOCALAPPDATA%`.
//!
//! ```text
//! <root>\portable.txt
//! <root>\app\phoecord.exe ...          PhoeCord itself (the launcher's business)
//! <root>\phoenix\DiscordPhoenix\app    the one place Phoenix is installed, updated and found
//! <root>\data\phoecord\                PHOECORD_CONFIG (config.toml) and PHOECORD_DATA
//! <root>\data\local\                   LOCALAPPDATA of the client (the loader's PhoeCord\ folder)
//! <root>\data\roaming\                 APPDATA of the client
//! <root>\data\temp\                    TEMP and TMP of the client
//! <root>\data\phoenix\{local,roaming}  LIBDISCORD_DATA_DIR / LIBDISCORD_ROAMING_DIR
//! ```
//!
//! Detection looks at the running executable only, never at the environment, so a restart (Ctrl+R,
//! the updater's relaunch) finds the same folder again. The client is not detected: it gets the
//! paths through its environment ([`Portable::child_env`]), which the loader inside it reads the
//! way it always did.
//!
//! PhoeCord's own code reads `LOCALAPPDATA` / `APPDATA` through [`local_app_data`] and
//! [`roaming_app_data`], and where Phoenix lives through [`phoenix_local_app_data`], so portable
//! mode is one decision made here. No process-wide `set_var`: it is `unsafe` since edition 2024.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The marker file.
pub const MARKER: &str = "portable.txt";

/// Set for the client: the portable root, so the loader can say it once in `loader.log`. Only
/// informative; nothing decides by it.
pub const ENV_ROOT: &str = "PHOECORD_PORTABLE_ROOT";

/// A portable root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Portable {
    root: PathBuf,
}

impl Portable {
    /// A portable run rooted at `root`, marker or not (tests; [`Portable::find`] checks it).
    pub fn at(root: impl Into<PathBuf>) -> Portable {
        Portable { root: root.into() }
    }

    /// The portable root for the executable `exe`: the first of its folder and the one above it
    /// that holds [`MARKER`] as a file.
    pub fn find(exe: &Path) -> Option<Portable> {
        let dir = exe.parent()?;
        [Some(dir), dir.parent()]
            .into_iter()
            .flatten()
            .filter(|d| !d.as_os_str().is_empty())
            .find(|d| d.join(MARKER).is_file())
            .map(Portable::at)
    }

    /// The folder that holds `portable.txt`.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `<root>\data`: everything that changes.
    pub fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    /// `PHOECORD_DATA`: `<root>\data\phoecord` (plugins, themes, `ca.*`, logs, updates).
    pub fn phoecord_data(&self) -> PathBuf {
        self.data().join("phoecord")
    }

    /// `PHOECORD_CONFIG`: `<root>\data\phoecord\config.toml`.
    pub fn config_file(&self) -> PathBuf {
        self.phoecord_data().join("config.toml")
    }

    /// `%LOCALAPPDATA%` for PhoeCord and the client: `<root>\data\local`.
    pub fn local(&self) -> PathBuf {
        self.data().join("local")
    }

    /// `%APPDATA%` for the client: `<root>\data\roaming`.
    pub fn roaming(&self) -> PathBuf {
        self.data().join("roaming")
    }

    /// `%TEMP%` and `%TMP%` for the client: `<root>\data\temp`. Set so nothing Phoenix or its
    /// crash reporter writes there stays in the PC's temp folder.
    pub fn temp(&self) -> PathBuf {
        self.data().join("temp")
    }

    /// The folder Phoenix's own data lives in (`local` and `roaming` inside it, which is what
    /// `LIBDISCORD_DATA_DIR` and `LIBDISCORD_ROAMING_DIR` get).
    pub fn phoenix_data(&self) -> PathBuf {
        self.data().join("phoenix")
    }

    /// Stands for `%LOCALAPPDATA%` where Phoenix is looked for and installed: `<root>\phoenix`,
    /// so PhoeCord's install is `<root>\phoenix\DiscordPhoenix\app` and the Phoenix or Discord
    /// of the PC is never found.
    pub fn phoenix_local(&self) -> PathBuf {
        self.root.join("phoenix")
    }

    /// The folders the client needs to exist before it starts.
    pub fn create_dirs(&self) -> std::io::Result<()> {
        for dir in [
            self.phoecord_data(),
            self.local(),
            self.roaming(),
            self.temp(),
        ] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    /// The variables the client starts with, set over its inherited environment. `config` and
    /// `data` are what [`PHOECORD_CONFIG` / `PHOECORD_DATA`] resolved to (an explicit variable of
    /// the user's wins over the portable folders there, so the loader must see the same).
    /// `LIBDISCORD_*` come from the build's own start (`with_build_env` in the CLI).
    pub fn child_env(&self, config: &Path, data: &Path) -> Vec<(String, String)> {
        let text = |p: &Path| p.display().to_string();
        vec![
            ("PHOECORD_CONFIG".to_string(), text(config)),
            ("PHOECORD_DATA".to_string(), text(data)),
            ("LOCALAPPDATA".to_string(), text(&self.local())),
            ("APPDATA".to_string(), text(&self.roaming())),
            ("TEMP".to_string(), text(&self.temp())),
            ("TMP".to_string(), text(&self.temp())),
            (ENV_ROOT.to_string(), text(&self.root)),
        ]
    }

    /// The line the logs say once at start.
    pub fn log_line(&self) -> String {
        format!("portable: root {}", self.root.display())
    }
}

/// The portable root of this process, decided once from the running executable. Always `None`
/// off Windows (Linux and macOS are unchanged), and for the client itself (its executable has no
/// `portable.txt` beside it; it reads its environment).
pub fn current() -> Option<&'static Portable> {
    static CURRENT: OnceLock<Option<Portable>> = OnceLock::new();
    CURRENT
        .get_or_init(|| {
            if !cfg!(windows) {
                return None;
            }
            Portable::find(&std::env::current_exe().ok()?)
        })
        .as_ref()
}

/// What was already said as skipped in this process: each `portable: skipped <what>` line is
/// logged once, however often the guarded code path runs (`run`, `launch` and `setup` ask every
/// start).
#[derive(Debug, Default)]
pub struct SkipLog {
    said: std::sync::Mutex<std::collections::HashSet<String>>,
}

impl SkipLog {
    /// `true` the first time `what` is noted here, `false` after.
    pub fn first(&self, what: &str) -> bool {
        match self.said.lock() {
            Ok(mut said) => said.insert(what.to_string()),
            Err(_) => false,
        }
    }
}

/// The line logged once for a skipped host write.
pub fn skip_line(what: &str) -> String {
    format!("portable: skipped {what}")
}

/// Portable mode's guard for code that would write to the PC (the registry, the Start menu, the
/// desktop, Discord's own settings, the system updater). `Some(line)` the first time `what` is
/// skipped in this process, to be logged by the caller; the guarded code is skipped either way
/// (`portable` is `Some`), so callers decide with [`current`]`.is_some()` and log with
/// [`note_skipped`].
pub fn note_skipped_in(log: &SkipLog, what: &str) -> Option<String> {
    log.first(what).then(|| skip_line(what))
}

/// [`note_skipped_in`] on the process's own log: `Some(line)` once per `what`.
pub fn note_skipped(what: &str) -> Option<String> {
    static LOG: OnceLock<SkipLog> = OnceLock::new();
    note_skipped_in(LOG.get_or_init(SkipLog::default), what)
}

/// `%LOCALAPPDATA%`, portable-aware: `<root>\data\local` in portable mode.
pub fn local_app_data() -> Option<OsString> {
    local_app_data_of(current(), std::env::var_os("LOCALAPPDATA"))
}

/// `%APPDATA%`, portable-aware: `<root>\data\roaming` in portable mode.
pub fn roaming_app_data() -> Option<OsString> {
    roaming_app_data_of(current(), std::env::var_os("APPDATA"))
}

/// Where Phoenix is looked for and installed (what `%LOCALAPPDATA%` stands for there):
/// `<root>\phoenix` in portable mode, never the PC's own folder.
pub fn phoenix_local_app_data() -> Option<OsString> {
    phoenix_local_app_data_of(current(), std::env::var_os("LOCALAPPDATA"))
}

/// [`local_app_data`] with its inputs given.
pub fn local_app_data_of(portable: Option<&Portable>, env: Option<OsString>) -> Option<OsString> {
    match portable {
        Some(p) => Some(p.local().into_os_string()),
        None => env,
    }
}

/// [`roaming_app_data`] with its inputs given.
pub fn roaming_app_data_of(portable: Option<&Portable>, env: Option<OsString>) -> Option<OsString> {
    match portable {
        Some(p) => Some(p.roaming().into_os_string()),
        None => env,
    }
}

/// [`phoenix_local_app_data`] with its inputs given.
pub fn phoenix_local_app_data_of(
    portable: Option<&Portable>,
    env: Option<OsString>,
) -> Option<OsString> {
    match portable {
        Some(p) => Some(p.phoenix_local().into_os_string()),
        None => env,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("phoecord-portable-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn marker_beside_the_exe() {
        let root = temp("beside");
        fs::write(root.join(MARKER), "").unwrap();
        let p = Portable::find(&root.join("phoecord.exe")).unwrap();
        assert_eq!(p.root(), root);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn marker_one_folder_up() {
        let root = temp("up");
        fs::create_dir_all(root.join("app")).unwrap();
        fs::write(root.join(MARKER), "").unwrap();
        let p = Portable::find(&root.join("app").join("phoecord.exe")).unwrap();
        assert_eq!(p.root(), root);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_nearest_marker_wins() {
        let root = temp("nearest");
        fs::create_dir_all(root.join("app")).unwrap();
        fs::write(root.join(MARKER), "").unwrap();
        fs::write(root.join("app").join(MARKER), "").unwrap();
        let p = Portable::find(&root.join("app").join("phoecord.exe")).unwrap();
        assert_eq!(p.root(), root.join("app"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn no_marker_two_folders_up_or_a_folder_named_so() {
        let root = temp("none");
        fs::create_dir_all(root.join("a").join("b")).unwrap();
        fs::write(root.join(MARKER), "").unwrap();
        assert!(Portable::find(&root.join("a").join("b").join("phoecord.exe")).is_none());
        // A directory called portable.txt is not the marker.
        let other = temp("dir");
        fs::create_dir_all(other.join(MARKER)).unwrap();
        assert!(Portable::find(&other.join("phoecord.exe")).is_none());
        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&other).unwrap();
    }

    #[test]
    fn a_bare_exe_name_finds_nothing() {
        assert!(Portable::find(Path::new("phoecord.exe")).is_none());
        assert!(Portable::find(Path::new("")).is_none());
    }

    #[test]
    fn everything_is_inside_the_root() {
        let p = Portable::at("R");
        for path in [
            p.data(),
            p.phoecord_data(),
            p.config_file(),
            p.local(),
            p.roaming(),
            p.temp(),
            p.phoenix_data(),
            p.phoenix_local(),
        ] {
            assert!(path.starts_with("R"), "{}", path.display());
        }
        assert_eq!(p.config_file(), Path::new("R/data/phoecord/config.toml"));
        assert_eq!(p.phoenix_local(), Path::new("R/phoenix"));
        assert_eq!(p.log_line(), "portable: root R");
    }

    #[test]
    fn the_client_gets_every_path() {
        let p = Portable::at("R");
        let env = p.child_env(&p.config_file(), &p.phoecord_data());
        let get = |k: &str| {
            env.iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| Path::new(v).to_path_buf())
        };
        assert_eq!(get("PHOECORD_CONFIG").unwrap(), p.config_file());
        assert_eq!(get("PHOECORD_DATA").unwrap(), p.phoecord_data());
        assert_eq!(get("LOCALAPPDATA").unwrap(), p.local());
        assert_eq!(get("APPDATA").unwrap(), p.roaming());
        assert_eq!(get("TEMP").unwrap(), p.temp());
        assert_eq!(get("TMP").unwrap(), p.temp());
        assert_eq!(get(ENV_ROOT).unwrap(), Path::new("R"));
    }

    #[test]
    fn explicit_paths_are_passed_on_as_they_are() {
        let p = Portable::at("R");
        let env = p.child_env(Path::new("X/c.toml"), Path::new("X/d"));
        assert!(env.contains(&(
            "PHOECORD_CONFIG".into(),
            Path::new("X/c.toml").display().to_string()
        )));
        assert!(env.contains(&(
            "PHOECORD_DATA".into(),
            Path::new("X/d").display().to_string()
        )));
    }

    #[test]
    fn app_data_follows_the_mode() {
        let p = Portable::at("R");
        let env = Some(OsString::from("C:/Users/u/AppData/Local"));
        assert_eq!(local_app_data_of(None, env.clone()), env);
        assert_eq!(
            local_app_data_of(Some(&p), env.clone()),
            Some(p.local().into_os_string())
        );
        assert_eq!(
            roaming_app_data_of(Some(&p), env.clone()),
            Some(p.roaming().into_os_string())
        );
        // The PC's Phoenix is never looked at in portable mode, even with the variable set.
        assert_eq!(
            phoenix_local_app_data_of(Some(&p), env.clone()),
            Some(p.phoenix_local().into_os_string())
        );
        assert_eq!(phoenix_local_app_data_of(None, env.clone()), env);
        assert_eq!(local_app_data_of(None, None), None);
    }

    #[test]
    fn a_skip_is_said_once_each() {
        let log = SkipLog::default();
        assert_eq!(
            note_skipped_in(&log, "autostart").as_deref(),
            Some("portable: skipped autostart")
        );
        assert_eq!(note_skipped_in(&log, "autostart"), None);
        assert!(note_skipped_in(&log, "shortcuts").is_some());
    }

    #[test]
    fn dirs_are_created() {
        let root = temp("create");
        let p = Portable::at(&root);
        p.create_dirs().unwrap();
        for d in [p.phoecord_data(), p.local(), p.roaming(), p.temp()] {
            assert!(d.is_dir(), "{}", d.display());
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
