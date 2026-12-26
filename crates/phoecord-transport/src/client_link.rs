//! Opening a channel or a message in the client for plugins: the way from
//! `Host::open_link_in_client` to the client.
//!
//! A host that reaches the client's loader puts its own [`ClientLinkSink`] into
//! [`Shared::client_links`](crate::host::Shared::client_links): the loader itself on an in-process
//! launch, the proxy's relay on a proxy launch. Every other host keeps [`NoClientLinks`], which
//! refuses. How the client is told: `docs/re/notes/re-navigation-2026-12-22.md`.

use crate::phoenix_store;
use phoecord_core::client_link::ClientLink;
use std::path::Path;

/// A link and whose it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Asked {
    pub link: ClientLink,
    /// The account whose event asked.
    pub account: u64,
    /// Whether PhoeCord knows of another account beside it.
    pub several: bool,
}

/// Where a plugin's link goes. The sink only takes it; the client opens it on its own thread.
pub trait ClientLinkSink: Send + Sync {
    /// Takes the link, or says why the client cannot be told.
    fn go(&self, plugin: &str, asked: Asked) -> Result<(), String>;
}

/// The sink of a host that does not reach the client.
pub struct NoClientLinks;

impl ClientLinkSink for NoClientLinks {
    fn go(&self, _: &str, _: Asked) -> Result<(), String> {
        Err("Host::open_link_in_client needs PhoeCord's loader inside the client".into())
    }
}

/// Whether the client with its data in `files` shows `asked.account`. The client opens a link as
/// the account on screen, so with several accounts it must be that one, and be known to be: by
/// the client's account panel, else by `files` (Stable 2.0.102170 no longer writes it there).
pub fn on_screen(files: Option<&Path>, asked: &Asked) -> Result<(), String> {
    let file = || phoenix_store::main_account(files?)?.parse().ok();
    may_open(asked, || crate::on_screen::of_the_client().or_else(file))
}

fn may_open(asked: &Asked, shown: impl FnOnce() -> Option<u64>) -> Result<(), String> {
    if !asked.several {
        return Ok(());
    }
    match shown() {
        Some(shown) if shown == asked.account => Ok(()),
        Some(_) => Err("another account is on screen: switch to this one first".into()),
        None => Err("several accounts are signed in and it is not known which is on screen".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::host::{ProxyHost, Shared};
    use phoecord_core::{ChainHost, Host};
    use std::sync::{Arc, Mutex};

    const LINK: &str = "https://discord.com/channels/1/2/3";

    #[derive(Default)]
    struct Recorder(Mutex<Vec<(String, Asked)>>);

    impl ClientLinkSink for Recorder {
        fn go(&self, plugin: &str, asked: Asked) -> Result<(), String> {
            self.0.lock().unwrap().push((plugin.into(), asked));
            Ok(())
        }
    }

    fn dir(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("phoecord-link-{name}-{}", std::process::id()))
    }

    fn signed_in(shared: &Shared, ids: &[u64]) {
        let mut account = shared.account.lock().unwrap();
        account.user_id = ids.last().copied();
        account.known_ids.extend(ids);
    }

    #[test]
    fn a_link_goes_out_as_the_account_of_the_event() {
        let cfg = Config::default();
        let recorder = Arc::new(Recorder::default());
        let mut shared = Shared::new(dir("two"));
        shared.client_links = recorder.clone();
        signed_in(&shared, &[7, 8]);
        // The first account's event, though the second's `READY` was the last.
        let mut host = ProxyHost::new(&shared, &cfg).with_session(Some(7));
        host.begin_plugin("pins");
        assert_eq!(host.open_link_in_client(LINK), Ok(()));
        let link = ClientLink::parse(LINK).unwrap();
        let asked = Asked {
            link,
            account: 7,
            several: true,
        };
        assert_eq!(*recorder.0.lock().unwrap(), [("pins".to_string(), asked)]);
    }

    #[test]
    fn other_links_a_signed_out_client_and_a_host_without_the_client_are_refused() {
        let cfg = Config::default();
        let recorder = Arc::new(Recorder::default());
        let mut shared = Shared::new(dir("refused"));
        shared.client_links = recorder.clone();
        let mut host = ProxyHost::new(&shared, &cfg);
        host.begin_plugin("pins");
        assert!(host.open_link_in_client(LINK).is_err(), "nobody signed in");
        signed_in(&shared, &[7]);
        assert!(host.open_link_in_client("https://example.com/").is_err());
        assert!(recorder.0.lock().unwrap().is_empty());

        let shared = Shared::new(dir("none"));
        signed_in(&shared, &[7]);
        let mut host = ProxyHost::new(&shared, &cfg);
        host.begin_plugin("pins");
        assert!(
            host.open_link_in_client(LINK)
                .unwrap_err()
                .contains("loader")
        );
    }

    #[test]
    fn a_plugin_cannot_flood_the_client() {
        let cfg = Config::default();
        let recorder = Arc::new(Recorder::default());
        let mut shared = Shared::new(dir("flood"));
        shared.client_links = recorder.clone();
        signed_in(&shared, &[7]);
        let mut host = ProxyHost::new(&shared, &cfg);
        host.begin_plugin("pins");
        let taken = (0..20).filter(|_| host.open_link_in_client(LINK).is_ok());
        assert_eq!(taken.count(), crate::host::CLIENT_LINK_BURST);
    }

    #[test]
    fn with_several_accounts_the_one_on_screen_must_have_asked() {
        let asked = |account, several| Asked {
            link: ClientLink::parse(LINK).unwrap(),
            account,
            several,
        };
        assert!(may_open(&asked(7, true), || None).is_err(), "unknown");
        assert!(may_open(&asked(7, false), || None).is_ok());
        assert!(may_open(&asked(7, true), || Some(7)).is_ok());
        assert!(may_open(&asked(8, true), || Some(7)).is_err());
    }
}
