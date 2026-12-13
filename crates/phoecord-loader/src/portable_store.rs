//! Portable mode's own credential store (PhoeCord Portable, M8).
//!
//! Phoenix keeps its sign-in token in Windows Credential Manager (generic credentials whose
//! target contains [`MARKER`]), which the environment the portable launcher sets does not reach.
//! The hooks in `hooks::portable` send those calls here instead. This module is the pure part:
//! which targets are ours, the file format and its operations. No Win32 here, tested on every OS.
//!
//! **Storage choice (owner, 2026-12-13): a plain file, `data\phoecord\credentials.bin`.** DPAPI
//! would tie the token to one user on one PC, so a folder carried on a stick would lose its
//! sign-in on the next PC; a key kept next to the file would protect nothing. Same as portapps:
//! whoever holds the folder holds the sign-in.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A target containing this belongs to Phoenix's token storage; any other target is left alone.
pub const MARKER: &str = "com.discord.libdiscord.storage";

/// First line of the file; the JSON follows.
const MAGIC: &str = "PHOECORD-CREDENTIALS 1\n";

/// `ERROR_NOT_FOUND`, what `CredReadW` and `CredDeleteW` report for a missing credential.
pub const ERROR_NOT_FOUND: u32 = 1168;

/// Whether `target` is one of Phoenix's token credentials (ASCII case-insensitive, like the
/// Credential Manager's own target names).
pub fn is_ours(target: &str) -> bool {
    target
        .to_ascii_lowercase()
        .contains(&MARKER.to_ascii_lowercase())
}

/// One credential, the fields of `CREDENTIALW` that matter (`LastWritten` is kept as the 64-bit
/// FILETIME).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Credential {
    pub target: String,
    pub kind: u32,
    pub flags: u32,
    pub persist: u32,
    pub comment: Option<String>,
    pub alias: Option<String>,
    pub user: Option<String>,
    pub last_written: u64,
    /// Lowercase hex of `CredentialBlob`.
    pub blob: String,
    pub attributes: Vec<Attribute>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attribute {
    pub keyword: String,
    pub flags: u32,
    /// Lowercase hex.
    pub value: String,
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok())
        .collect()
}

/// The credentials, read and written whole.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Store {
    pub entries: Vec<Credential>,
}

impl Store {
    /// Parses a file's text; anything unreadable is an empty store (sign in again).
    pub fn parse(text: &str) -> Store {
        text.strip_prefix(MAGIC)
            .and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_default()
    }

    pub fn render(&self) -> String {
        let json = serde_json::to_string(self).unwrap_or_else(|_| "{\"entries\":[]}".into());
        format!("{MAGIC}{json}")
    }

    pub fn load(path: &Path) -> Store {
        std::fs::read_to_string(path)
            .map(|t| Store::parse(&t))
            .unwrap_or_default()
    }

    /// Writes through a temporary file, so a crash never leaves half a file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, self.render())?;
        std::fs::rename(&tmp, path)
    }

    fn position(&self, target: &str, kind: u32) -> Option<usize> {
        self.entries
            .iter()
            .position(|c| c.kind == kind && c.target.eq_ignore_ascii_case(target))
    }

    pub fn read(&self, target: &str, kind: u32) -> Option<&Credential> {
        self.position(target, kind).map(|i| &self.entries[i])
    }

    /// Adds or replaces (same target and type).
    pub fn write(&mut self, cred: Credential) {
        match self.position(&cred.target, cred.kind) {
            Some(i) => self.entries[i] = cred,
            None => self.entries.push(cred),
        }
    }

    /// Whether something was removed.
    pub fn delete(&mut self, target: &str, kind: u32) -> bool {
        match self.position(target, kind) {
            Some(i) => {
                self.entries.remove(i);
                true
            }
            None => false,
        }
    }

    /// `CredEnumerateW`'s filter: none is all, `prefix*` is a prefix match, else exact.
    pub fn enumerate(&self, filter: Option<&str>) -> Vec<&Credential> {
        self.entries
            .iter()
            .filter(|c| match filter {
                None => true,
                Some(f) => match f.strip_suffix('*') {
                    Some(p) => c
                        .target
                        .to_ascii_lowercase()
                        .starts_with(&p.to_ascii_lowercase()),
                    None => c.target.eq_ignore_ascii_case(f),
                },
            })
            .collect()
    }
}

/// `<root>\data\phoecord\credentials.bin`.
pub fn store_path(root: &Path) -> PathBuf {
    phoecord_core::portable::Portable::at(root)
        .phoecord_data()
        .join("credentials.bin")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cred(target: &str, blob: &[u8]) -> Credential {
        Credential {
            target: target.into(),
            kind: 1,
            flags: 0,
            persist: 2,
            comment: None,
            alias: None,
            user: Some("u".into()),
            last_written: 7,
            blob: hex(blob),
            attributes: vec![Attribute {
                keyword: "k".into(),
                flags: 0,
                value: hex(&[1, 2]),
            }],
        }
    }

    #[test]
    fn targets_with_the_marker_are_ours() {
        assert!(is_ours("123:token.com.discord.libdiscord.storage"));
        assert!(is_ours(
            "multi:1:token.com.discord.libdiscord.storage.discord"
        ));
        assert!(is_ours("X.COM.DISCORD.LIBDISCORD.STORAGE.integrated"));
        assert!(!is_ours("git:https://github.com"));
        assert!(!is_ours("com.discord.other"));
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(unhex(&hex(&[0, 255, 16])), Some(vec![0, 255, 16]));
        assert_eq!(unhex("abc"), None);
        assert_eq!(unhex("zz"), None);
    }

    #[test]
    fn write_read_replace_delete() {
        let mut s = Store::default();
        s.write(cred("a.com.discord.libdiscord.storage", b"one"));
        s.write(cred("a.com.discord.libdiscord.storage", b"two"));
        assert_eq!(s.entries.len(), 1);
        let got = s.read("A.com.discord.libdiscord.STORAGE", 1).unwrap();
        assert_eq!(unhex(&got.blob).unwrap(), b"two");
        assert!(s.read("a.com.discord.libdiscord.storage", 2).is_none());
        assert!(s.delete("a.com.discord.libdiscord.storage", 1));
        assert!(!s.delete("a.com.discord.libdiscord.storage", 1));
    }

    #[test]
    fn enumerate_filters() {
        let mut s = Store::default();
        s.write(cred("1:token.com.discord.libdiscord.storage", b"a"));
        s.write(cred("multi:1:token.com.discord.libdiscord.storage", b"b"));
        assert_eq!(s.enumerate(None).len(), 2);
        assert_eq!(s.enumerate(Some("multi:*")).len(), 1);
        assert_eq!(
            s.enumerate(Some("1:token.com.discord.libdiscord.storage"))
                .len(),
            1
        );
        assert_eq!(s.enumerate(Some("nope*")).len(), 0);
    }

    #[test]
    fn file_round_trip_and_garbage() {
        let mut s = Store::default();
        s.write(cred("t.com.discord.libdiscord.storage", b"secret"));
        let dir = std::env::temp_dir().join(format!("phoecord-store-{}", std::process::id()));
        let path = dir.join("nested").join("credentials.bin");
        s.save(&path).unwrap();
        assert_eq!(Store::load(&path), s);
        std::fs::write(&path, "not ours").unwrap();
        assert_eq!(Store::load(&path), Store::default());
        assert_eq!(Store::load(&dir.join("missing")), Store::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_lives_in_the_phoecord_data_folder() {
        assert_eq!(
            store_path(Path::new("R")),
            Path::new("R")
                .join("data")
                .join("phoecord")
                .join("credentials.bin")
        );
    }
}
