//! Portable mode's tidy-up of `%LOCALAPPDATA%\DiscordPhoenix` (PhoeCord Portable M9, Windows).
//!
//! Phoenix resolves the known folder itself (`SHGetKnownFolderPath`), so it writes caches and logs
//! to the PC's own `%LOCALAPPDATA%\DiscordPhoenix` although the environment points into the
//! portable folder. A portable run must leave the PC as it found it, so [`Guard::begin`] notes
//! whether that folder exists before the client starts; only when it did not, a marker
//! `<data>\phoenix-appdata.created` (holding the folder's path) is written, and [`Guard::end`]
//! deletes the folder once the client is gone. [`cleanup_leftover`] does the same for what a crash
//! left behind, on the next portable launch, and only when the marker names that very folder. A
//! folder that existed before is never touched. Outside portable mode every function does nothing.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// The marker's name in the data folder.
pub const MARKER: &str = "phoenix-appdata.created";

/// The folder's name under `%LOCALAPPDATA%`.
pub const FOLDER: &str = "DiscordPhoenix";

/// `<data>\phoenix-appdata.created`.
pub fn marker_path(data: &Path) -> PathBuf {
    data.join(MARKER)
}

/// The PC's own `DiscordPhoenix` folder: the known folder, not `LOCALAPPDATA` (which portable mode
/// points into its own folder).
pub fn real_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join(FOLDER))
}

/// The folder the marker says PhoeCord created; `None` for no or a damaged marker.
fn marked(marker: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(marker).ok()?;
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| PathBuf::from(line))
}

/// Deletes `dir` (when there) and the marker. `Ok(true)` when the folder was removed.
fn remove_both(dir: &Path, marker: &Path) -> Result<bool> {
    let existed = dir.exists();
    if existed {
        std::fs::remove_dir_all(dir).with_context(|| format!("deleting {}", dir.display()))?;
    }
    std::fs::remove_file(marker).with_context(|| format!("deleting {}", marker.display()))?;
    Ok(existed)
}

/// Start of a portable launch: delete the folder a crashed session left. Only when the marker
/// names exactly `real` (a marker for any other path, or a damaged one, deletes nothing but
/// itself). `Ok(true)` when a folder was removed.
pub fn cleanup_leftover(portable: bool, real: &Path, data: &Path) -> Result<bool> {
    let marker = marker_path(data);
    if !portable || !marker.exists() {
        return Ok(false);
    }
    match marked(&marker) {
        Some(p) if p == real => remove_both(real, &marker),
        _ => {
            std::fs::remove_file(&marker).ok();
            Ok(false)
        }
    }
}

/// A portable session that must remove the folder the client creates.
#[derive(Debug)]
pub struct Guard {
    dir: PathBuf,
    marker: PathBuf,
}

impl Guard {
    /// Before the client starts. `Ok(None)` when not portable and when the folder exists already
    /// (the PC's own, never PhoeCord's to delete).
    pub fn begin(portable: bool, real: &Path, data: &Path) -> Result<Option<Guard>> {
        if !portable || real.exists() {
            return Ok(None);
        }
        let marker = marker_path(data);
        std::fs::create_dir_all(data).ok();
        std::fs::write(&marker, format!("{}\n", real.display()))
            .with_context(|| format!("writing {}", marker.display()))?;
        Ok(Some(Guard {
            dir: real.to_path_buf(),
            marker,
        }))
    }

    /// The client has exited: delete what it created. `Ok(true)` when a folder was removed. On a
    /// failure the marker stays, so the next portable launch tries again.
    pub fn end(self) -> Result<bool> {
        remove_both(&self.dir, &self.marker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("phoecord-pdir-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn created_by_the_client_is_removed_at_the_end() {
        let t = temp("created");
        let (real, data) = (t.join("DiscordPhoenix"), t.join("data"));
        let g = Guard::begin(true, &real, &data).unwrap().unwrap();
        assert!(marker_path(&data).exists());
        fs::create_dir_all(real.join("cache")).unwrap();
        fs::write(real.join("cache").join("hw-caps-v1.json"), "{}").unwrap();
        assert!(g.end().unwrap());
        assert!(!real.exists());
        assert!(!marker_path(&data).exists());
        let _ = fs::remove_dir_all(&t);
    }

    #[test]
    fn a_folder_that_existed_is_never_touched() {
        let t = temp("existed");
        let (real, data) = (t.join("DiscordPhoenix"), t.join("data"));
        fs::create_dir_all(&real).unwrap();
        assert!(Guard::begin(true, &real, &data).unwrap().is_none());
        assert!(!marker_path(&data).exists());
        assert!(real.exists());
        let _ = fs::remove_dir_all(&t);
    }

    #[test]
    fn not_portable_does_nothing() {
        let t = temp("plain");
        let (real, data) = (t.join("DiscordPhoenix"), t.join("data"));
        assert!(Guard::begin(false, &real, &data).unwrap().is_none());
        assert!(!marker_path(&data).exists());
        fs::create_dir_all(&real).unwrap();
        fs::create_dir_all(&data).unwrap();
        fs::write(marker_path(&data), format!("{}\n", real.display())).unwrap();
        assert!(!cleanup_leftover(false, &real, &data).unwrap());
        assert!(real.exists());
        let _ = fs::remove_dir_all(&t);
    }

    #[test]
    fn a_crash_leftover_goes_on_the_next_launch() {
        let t = temp("crash");
        let (real, data) = (t.join("DiscordPhoenix"), t.join("data"));
        let _ = Guard::begin(true, &real, &data).unwrap().unwrap();
        fs::create_dir_all(real.join("logs")).unwrap();
        // The launcher died: no `end`.
        assert!(cleanup_leftover(true, &real, &data).unwrap());
        assert!(!real.exists());
        assert!(!marker_path(&data).exists());
        assert!(!cleanup_leftover(true, &real, &data).unwrap());
        let _ = fs::remove_dir_all(&t);
    }

    #[test]
    fn a_marker_for_another_path_deletes_nothing() {
        let t = temp("other");
        let (real, data) = (t.join("DiscordPhoenix"), t.join("data"));
        let elsewhere = t.join("Important");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::create_dir_all(&real).unwrap();
        fs::create_dir_all(&data).unwrap();
        fs::write(marker_path(&data), format!("{}\n", elsewhere.display())).unwrap();
        assert!(!cleanup_leftover(true, &real, &data).unwrap());
        assert!(elsewhere.exists() && real.exists());
        assert!(!marker_path(&data).exists());
        fs::write(marker_path(&data), "").unwrap();
        assert!(!cleanup_leftover(true, &real, &data).unwrap());
        assert!(real.exists());
        let _ = fs::remove_dir_all(&t);
    }

    #[test]
    fn end_when_the_client_made_nothing() {
        let t = temp("nothing");
        let (real, data) = (t.join("DiscordPhoenix"), t.join("data"));
        let g = Guard::begin(true, &real, &data).unwrap().unwrap();
        assert!(!g.end().unwrap());
        assert!(!marker_path(&data).exists());
        let _ = fs::remove_dir_all(&t);
    }
}
