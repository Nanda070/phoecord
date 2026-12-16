//! With verbose logs on (`phoecord_core::verbose`, the window's switch), every `phoecord` process
//! also writes its debug messages to `<data>/proxy.log`. Without it a proxy started at sign-in
//! writes nowhere on macOS and Linux. The switch is read again every second, so it applies to a
//! running proxy.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tracing::{Level, Metadata};

pub const FILE: &str = "proxy.log";
/// The log is moved to `proxy.log.old` past this size.
const MAX: u64 = 8 * 1024 * 1024;
const REREAD: Duration = Duration::from_secs(1);

pub struct Switch {
    data: PathBuf,
    last: Mutex<Option<(Instant, bool)>>,
}

impl Switch {
    pub fn new(data: &Path) -> Switch {
        Switch {
            data: data.to_path_buf(),
            last: Mutex::new(None),
        }
    }

    pub fn on(&self) -> bool {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        match *last {
            Some((at, on)) if at.elapsed() < REREAD => on,
            _ => {
                let on = phoecord_core::verbose::is_on(&self.data);
                *last = Some((Instant::now(), on));
                on
            }
        }
    }
}

/// Whether a message belongs in the file: PhoeCord's own, down to debug.
pub fn wanted(meta: &Metadata<'_>) -> bool {
    meta.target().starts_with("phoecord") && *meta.level() <= Level::DEBUG
}

/// The file for one message; a log that cannot be written is dropped, never an error.
pub fn writer(data: &Path) -> Box<dyn io::Write> {
    match open(&data.join(FILE), MAX) {
        Ok(f) => Box::new(f),
        Err(_) => Box::new(io::sink()),
    }
}

fn open(path: &Path, max: u64) -> io::Result<File> {
    if path.metadata().is_ok_and(|m| m.len() > max) {
        std::fs::rename(path, path.with_extension("log.old"))?;
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    OpenOptions::new().create(true).append(true).open(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn the_switch_follows_the_marker() {
        let t = tempfile::tempdir().unwrap();
        assert!(!Switch::new(t.path()).on());
        std::fs::write(phoecord_core::verbose::marker(t.path()), "").unwrap();
        assert!(Switch::new(t.path()).on());
    }

    #[test]
    fn a_full_log_moves_aside() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join(FILE);
        writeln!(open(&p, 3).unwrap(), "first").unwrap();
        writeln!(open(&p, 3).unwrap(), "second").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "second\n");
        let old = std::fs::read_to_string(t.path().join("proxy.log.old")).unwrap();
        assert_eq!(old, "first\n");
    }
}
