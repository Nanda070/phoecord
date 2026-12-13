//! Portable mode's proxy certificate (PhoeCord Portable M3, Windows only).
//!
//! An installed PhoeCord trusts its CA once and leaves it there. Portable mode must not leave
//! anything on the PC, so the CA is in the Current User > Trusted Root store only for a session
//! that has to use the proxy: [`Session::start`] adds it when a portable launch picks the proxy,
//! [`Session::end`] (also on drop) takes it out when Discord closes, and the marker file
//! `<data>\proxy-ca.trusted` (the SHA-1 thumbprint) lets [`cleanup_leftover`] remove what a crash
//! left behind on the next start. Only the certificate PhoeCord added is removed, by thumbprint;
//! one the user had trusted already is never touched. Outside portable mode every function here
//! does nothing (`portable == false`).

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

/// The marker's name in the data folder.
pub const MARKER: &str = "proxy-ca.trusted";

/// The certificate store, behind a trait so tests never touch the real one.
pub trait CaStore {
    /// Add the CA in `ca_pem` (Current User > Trusted Root).
    fn add(&self, ca_pem: &Path) -> Result<()>;
    /// Remove the certificate with this SHA-1 thumbprint, and only it.
    fn remove(&self, thumbprint: &str) -> Result<()>;
    /// Is the certificate with this SHA-1 thumbprint in the store?
    fn has(&self, ca_pem: &Path) -> Result<bool>;
    /// The SHA-1 thumbprint of the certificate in `ca_pem`.
    fn thumbprint(&self, ca_pem: &Path) -> Result<String>;
}

/// The real store (`certutil -user`, no admin).
pub struct RealStore;

impl CaStore for RealStore {
    fn add(&self, ca_pem: &Path) -> Result<()> {
        phoecord_proxy::trust::install(ca_pem)
    }
    fn remove(&self, thumbprint: &str) -> Result<()> {
        phoecord_proxy::trust::uninstall_thumbprint(thumbprint)
    }
    fn has(&self, ca_pem: &Path) -> Result<bool> {
        phoecord_proxy::trust::is_trusted(ca_pem)
    }
    fn thumbprint(&self, ca_pem: &Path) -> Result<String> {
        phoecord_proxy::trust::thumbprint(ca_pem)
    }
}

/// `<data>\proxy-ca.trusted`.
pub fn marker_path(data: &Path) -> PathBuf {
    data.join(MARKER)
}

/// A thumbprint is 40 hex digits: it goes to `certutil` as an argument, so nothing else passes.
fn valid_thumbprint(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What a marker says: the thumbprint PhoeCord added, or `None` for a damaged marker.
fn read_marker(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let t = text.lines().next()?.trim().to_lowercase();
    valid_thumbprint(&t).then_some(t)
}

/// Remove the certificate a marker names and the marker. `Ok(true)` when something was removed,
/// `Ok(false)` when there was no marker. A damaged marker is deleted without touching the store.
/// When the store refuses, the marker stays so the next start tries again.
fn remove_marked(store: &dyn CaStore, marker: &Path) -> Result<bool> {
    if !marker.exists() {
        return Ok(false);
    }
    match read_marker(marker) {
        Some(t) => {
            store
                .remove(&t)
                .with_context(|| format!("removing certificate {t}"))?;
            std::fs::remove_file(marker)
                .with_context(|| format!("deleting {}", marker.display()))?;
            Ok(true)
        }
        None => {
            std::fs::remove_file(marker).ok();
            Ok(false)
        }
    }
}

/// Start of a portable run: remove the certificate a crashed session left (the marker). Not portable:
/// nothing happens. Call it only when no PhoeCord proxy of this folder runs.
pub fn cleanup_leftover(portable: bool, store: &dyn CaStore, data: &Path) -> Result<bool> {
    if !portable {
        return Ok(false);
    }
    remove_marked(store, &marker_path(data))
}

/// A portable session's trust of the proxy CA. Taken back on [`Session::end`] or drop.
pub struct Session<'a> {
    store: &'a dyn CaStore,
    marker: PathBuf,
    live: bool,
}

impl<'a> Session<'a> {
    /// A portable launch that uses the proxy: trust the CA at `ca_pem`. `Ok(None)` when not portable,
    /// and when the certificate is in the store already (the user's own; not PhoeCord's to remove).
    /// The marker is written before the store changes, so a crash in between leaves it behind.
    pub fn start(
        portable: bool,
        store: &'a dyn CaStore,
        data: &Path,
        ca_pem: &Path,
    ) -> Result<Option<Session<'a>>> {
        if !portable {
            return Ok(None);
        }
        if store.has(ca_pem).unwrap_or(false) {
            return Ok(None);
        }
        let thumbprint = store.thumbprint(ca_pem)?;
        if !valid_thumbprint(&thumbprint) {
            bail!("unexpected thumbprint {thumbprint:?}");
        }
        let marker = marker_path(data);
        std::fs::write(&marker, format!("{thumbprint}\n"))
            .with_context(|| format!("writing {}", marker.display()))?;
        if let Err(e) = store.add(ca_pem) {
            // Nothing was added (or the user said no): no marker to find later.
            std::fs::remove_file(&marker).ok();
            return Err(e);
        }
        Ok(Some(Session {
            store,
            marker,
            live: true,
        }))
    }

    /// Discord closed: take the certificate out.
    pub fn end(mut self) -> Result<()> {
        self.take_back()
    }

    fn take_back(&mut self) -> Result<()> {
        if !self.live {
            return Ok(());
        }
        self.live = false;
        remove_marked(self.store, &self.marker).map(drop)
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        if let Err(e) = self.take_back() {
            // The marker stays: the next start removes it.
            tracing::warn!("could not remove the proxy certificate: {e:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        /// Thumbprints in the "store".
        store: RefCell<Vec<String>>,
        calls: RefCell<Vec<String>>,
        deny_add: bool,
        deny_remove: RefCell<bool>,
    }

    const TP: &str = "0123456789abcdef0123456789abcdef01234567";

    impl CaStore for Fake {
        fn add(&self, _: &Path) -> Result<()> {
            self.calls.borrow_mut().push("add".into());
            if self.deny_add {
                bail!("declined");
            }
            self.store.borrow_mut().push(TP.into());
            Ok(())
        }
        fn remove(&self, t: &str) -> Result<()> {
            self.calls.borrow_mut().push(format!("remove {t}"));
            if *self.deny_remove.borrow() {
                bail!("refused");
            }
            self.store.borrow_mut().retain(|x| x != t);
            Ok(())
        }
        fn has(&self, _: &Path) -> Result<bool> {
            Ok(self.store.borrow().iter().any(|x| x == TP))
        }
        fn thumbprint(&self, _: &Path) -> Result<String> {
            Ok(TP.into())
        }
    }

    fn pem() -> PathBuf {
        PathBuf::from("ca.pem")
    }

    #[test]
    fn portable_proxy_trusts_and_writes_the_marker() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::default();
        let s = Session::start(true, &f, d.path(), &pem()).unwrap();
        assert!(s.is_some());
        assert_eq!(f.store.borrow().as_slice(), [TP]);
        assert_eq!(read_marker(&marker_path(d.path())).as_deref(), Some(TP));
    }

    #[test]
    fn exit_untrusts_and_deletes_the_marker() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::default();
        let s = Session::start(true, &f, d.path(), &pem()).unwrap().unwrap();
        s.end().unwrap();
        assert!(f.store.borrow().is_empty());
        assert!(!marker_path(d.path()).exists());
    }

    #[test]
    fn dropping_the_session_untrusts_too() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::default();
        drop(Session::start(true, &f, d.path(), &pem()).unwrap());
        assert!(f.store.borrow().is_empty());
        assert!(!marker_path(d.path()).exists());
    }

    #[test]
    fn leftover_marker_is_cleaned_up_on_the_next_start() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::default();
        // A crash: the session never ended (forget skips drop).
        std::mem::forget(Session::start(true, &f, d.path(), &pem()).unwrap());
        assert_eq!(f.store.borrow().len(), 1);
        assert!(cleanup_leftover(true, &f, d.path()).unwrap());
        assert!(f.store.borrow().is_empty());
        assert!(!marker_path(d.path()).exists());
        // Nothing left: the second start does nothing.
        assert!(!cleanup_leftover(true, &f, d.path()).unwrap());
    }

    #[test]
    fn not_portable_touches_nothing() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::default();
        assert!(
            Session::start(false, &f, d.path(), &pem())
                .unwrap()
                .is_none()
        );
        std::fs::write(marker_path(d.path()), format!("{TP}\n")).unwrap();
        assert!(!cleanup_leftover(false, &f, d.path()).unwrap());
        assert!(f.calls.borrow().is_empty());
        assert!(marker_path(d.path()).exists());
    }

    #[test]
    fn a_certificate_trusted_before_is_not_ours_to_remove() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::default();
        f.store.borrow_mut().push(TP.into());
        let s = Session::start(true, &f, d.path(), &pem()).unwrap();
        assert!(s.is_none());
        assert!(!marker_path(d.path()).exists());
        assert_eq!(f.store.borrow().len(), 1);
        assert!(f.calls.borrow().is_empty());
    }

    #[test]
    fn a_declined_trust_leaves_no_marker() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake {
            deny_add: true,
            ..Fake::default()
        };
        assert!(Session::start(true, &f, d.path(), &pem()).is_err());
        assert!(!marker_path(d.path()).exists());
    }

    #[test]
    fn a_refused_removal_keeps_the_marker_for_the_next_start() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::default();
        let s = Session::start(true, &f, d.path(), &pem()).unwrap().unwrap();
        *f.deny_remove.borrow_mut() = true;
        assert!(s.end().is_err());
        assert!(marker_path(d.path()).exists());
        *f.deny_remove.borrow_mut() = false;
        assert!(cleanup_leftover(true, &f, d.path()).unwrap());
        assert!(f.store.borrow().is_empty());
    }

    #[test]
    fn a_damaged_marker_never_reaches_the_store() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::default();
        std::fs::write(marker_path(d.path()), "-delstore; calc\n").unwrap();
        assert!(!cleanup_leftover(true, &f, d.path()).unwrap());
        assert!(f.calls.borrow().is_empty());
        assert!(!marker_path(d.path()).exists());
    }
}
