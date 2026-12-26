//! NoServerEmojis: server emoji are left out of the `:` autocomplete (Vencord: NoServerEmojis,
//! P.39).
//!
//! Ported from Vencord `src/plugins/noServerEmojis/index.ts` (GPL-3.0-or-later, Copyright (c)
//! 2023 Vendicated and contributors; author UlyssesZhan). Vencord skips a server (guild, type 1)
//! emoji while the client's emoji search folds its matches, by the `shownEmojis` setting:
//! `onlyUnicode` (the default) skips every server emoji, `currentServer` keeps those of the
//! channel's server (none in a DM), `all` keeps them all (Discord's own behaviour). The setting's
//! key and values are Vencord's, so `phoecord import-vencord` maps them.
//!
//! Phoenix's autocomplete is native code: the loader does the work
//! (`phoecord_loader::hooks::no_server_emojis`, Windows x64), taking the custom emoji out of the
//! emoji search's matches just before the chat autocomplete collects them into suggestions.
//! The emoji picker, reactions and typed `:name:` text are left as they are, as in Vencord. A
//! change of the setting needs a client restart.
//!
//! A match names its emoji but not the emoji's server, so for `currentServer` the plugin keeps
//! which emoji each server has ([`Emojis`], ids only) from the gateway: `READY`, `GUILD_CREATE`,
//! `GUILD_UPDATE` and `GUILD_EMOJIS_UPDATE`. It changes nothing in the traffic.
//!
//! `[plugins.no_server_emojis]`, off by default.

use crate::state::{dispatch_data, is_one_of};
use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Val, Verdict};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

pub const PLUGIN_ID: &str = "no_server_emojis";

/// The setting's key, Vencord's.
pub const SHOWN: &str = "shownEmojis";

const EVENTS: &[&str] = &[
    "READY",
    "GUILD_CREATE",
    "GUILD_UPDATE",
    "GUILD_EMOJIS_UPDATE",
];

/// Which emoji the autocomplete keeps (`shownEmojis`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shown {
    /// Unicode emoji only: every server emoji is left out (Vencord's default).
    #[default]
    OnlyUnicode,
    /// Unicode emoji and the current server's own.
    CurrentServer,
    /// Everything, as Discord shows it.
    All,
}

impl Shown {
    /// The setting's value; anything unknown is the default, as Vencord's select falls back.
    #[must_use]
    pub fn parse(value: Option<&str>) -> Shown {
        match value {
            Some("currentServer") => Shown::CurrentServer,
            Some("all") => Shown::All,
            _ => Shown::OnlyUnicode,
        }
    }

    /// The setting's value as Vencord writes it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Shown::OnlyUnicode => "onlyUnicode",
            Shown::CurrentServer => "currentServer",
            Shown::All => "all",
        }
    }

    /// Vencord's `shouldSkip`: whether an emoji of `emoji_guild` (`None` for a Unicode emoji)
    /// is left out in a channel of `channel_guild` (`None` in a DM).
    #[must_use]
    pub fn skips(self, emoji_guild: Option<u64>, channel_guild: Option<u64>) -> bool {
        let Some(guild) = emoji_guild else {
            return false;
        };
        match self {
            Shown::OnlyUnicode => true,
            Shown::CurrentServer => channel_guild != Some(guild),
            Shown::All => false,
        }
    }
}

/// One server's emoji, as the proxy tells them to a loader whose observer went in after the
/// `READY`s ([`Emojis::told`], [`Emojis::learn`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Told {
    ServerEmoji { server: u64, emoji: Vec<u64> },
}

/// Which emoji each server has, which the plugin fills and the loader's hook asks. A server left
/// or lost stays: its emoji are no longer among the client's matches.
#[derive(Debug, Default)]
pub struct Emojis(RwLock<HashMap<u64, HashSet<u64>>>);

/// The one model of the process.
pub fn shared_emojis() -> Arc<Emojis> {
    static SHARED: OnceLock<Arc<Emojis>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

/// A server and its whole emoji list; `None` where `d` carries no such list (a server `READY` left
/// partial, because the client has it in its cache).
fn server_of(d: &Val, id: &str) -> Option<(u64, HashSet<u64>)> {
    if d.str_at(&["data_mode"]) == Some("partial") {
        return None;
    }
    let Some(Val::List(emoji)) = d.get("emojis") else {
        return None;
    };
    let emoji = emoji.iter().filter_map(|e| e.id_at(&["id"])).collect();
    Some((d.id_at(&[id])?, emoji))
}

impl Emojis {
    /// Takes a dispatch.
    pub fn observe(&self, name: &str, d: &Val) {
        let servers: Vec<_> = match name {
            "READY" => {
                let list = d.get("guilds").map(Val::as_list).unwrap_or_default();
                list.iter().filter_map(|g| server_of(g, "id")).collect()
            }
            "GUILD_CREATE" | "GUILD_UPDATE" => server_of(d, "id").into_iter().collect(),
            "GUILD_EMOJIS_UPDATE" => server_of(d, "guild_id").into_iter().collect(),
            _ => return,
        };
        let mut known = self.0.write().unwrap_or_else(PoisonError::into_inner);
        known.extend(servers);
    }

    /// Whether `currentServer` keeps `emoji` in a channel of `server` (`None` in a DM, which has
    /// no emoji of its own). While the server's own list is not known, only an emoji known to be
    /// another server's goes: hiding the rest could take away the server's own.
    #[must_use]
    pub fn kept(&self, emoji: u64, server: Option<u64>) -> bool {
        let Some(server) = server else {
            return false;
        };
        let known = self.0.read().unwrap_or_else(PoisonError::into_inner);
        match known.get(&server) {
            Some(own) => own.contains(&emoji),
            None => !known.values().any(|other| other.contains(&emoji)),
        }
    }

    /// Everything known, a server a piece.
    #[must_use]
    pub fn told(&self) -> Vec<Told> {
        let known = self.0.read().unwrap_or_else(PoisonError::into_inner);
        let told = known.iter().map(|(&server, emoji)| Told::ServerEmoji {
            server,
            emoji: emoji.iter().copied().collect(),
        });
        told.collect()
    }

    /// Takes what the proxy told of the servers not seen here.
    pub fn learn(&self, told: &[Told]) {
        let mut known = self.0.write().unwrap_or_else(PoisonError::into_inner);
        for Told::ServerEmoji { server, emoji } in told {
            known
                .entry(*server)
                .or_insert_with(|| emoji.iter().copied().collect());
        }
    }
}

pub struct NoServerEmojis {
    manifest: Manifest,
    emojis: Arc<Emojis>,
}

impl NoServerEmojis {
    /// The built-in one, filling [`shared_emojis`].
    pub fn builtin() -> NoServerEmojis {
        NoServerEmojis::with_emojis(shared_emojis())
    }

    pub fn with_emojis(emojis: Arc<Emojis>) -> NoServerEmojis {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "NoServerEmojis",
            env!("CARGO_PKG_VERSION"),
            "Server emoji are left out of the emoji autocomplete",
        );
        m.layers = vec![phoecord_core::Layer::Ui];
        m.authors = vec!["UlyssesZhan".into()];
        m.vencord = Some("NoServerEmojis".into());
        NoServerEmojis {
            manifest: m,
            emojis,
        }
    }
}

impl Plugin for NoServerEmojis {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        matches!(event, EventKind::Dispatch { name } if is_one_of(name, EVENTS))
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, _: &mut dyn Host, event: Event<'_>) -> Verdict {
        if let Event::Dispatch { name, payload, .. } = event {
            self.emojis.observe(name, dispatch_data(payload));
        }
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Rec, j};

    /// Server 1 has emoji 11 and 12, server 2 has 21, server 3 came without its list.
    const READY: &str = r#"{"user":{"id":"7"},"guilds":[
        {"id":"1","emojis":[{"id":"11"},{"id":"12"}]},
        {"id":"2","data_mode":"full","emojis":[{"id":"21"}]},
        {"id":"3","data_mode":"partial","emojis":[]}]}"#;

    fn known() -> Emojis {
        let emojis = Emojis::default();
        emojis.observe("READY", &j(READY));
        emojis
    }

    #[test]
    fn a_server_keeps_its_own_emoji_only() {
        let emojis = known();
        assert!(emojis.kept(11, Some(1)) && emojis.kept(12, Some(1)));
        assert!(!emojis.kept(21, Some(1)));
        // The same emoji after a switch to the other server.
        assert!(emojis.kept(21, Some(2)) && !emojis.kept(11, Some(2)));
    }

    #[test]
    fn a_direct_message_keeps_none() {
        assert!(!known().kept(11, None));
        assert!(!Emojis::default().kept(11, None), "nor one never seen");
    }

    #[test]
    fn an_emoji_of_an_unknown_server_goes_only_where_the_list_is_known() {
        let emojis = known();
        assert!(!emojis.kept(99, Some(1)), "server 1's list has no 99");
        assert!(emojis.kept(99, Some(3)), "it may be server 3's");
        assert!(!emojis.kept(11, Some(3)), "server 1's");
        assert!(Emojis::default().kept(11, Some(1)), "nothing known yet");
    }

    #[test]
    fn changes_replace_a_servers_list() {
        let emojis = known();
        emojis.observe(
            "GUILD_EMOJIS_UPDATE",
            &j(r#"{"guild_id":"1","emojis":[{"id":"12"},{"id":"13"}]}"#),
        );
        assert!(emojis.kept(13, Some(1)) && !emojis.kept(11, Some(1)));
        emojis.observe("GUILD_CREATE", &j(r#"{"id":"3","emojis":[{"id":"31"}]}"#));
        assert!(emojis.kept(31, Some(3)) && !emojis.kept(99, Some(3)));
        emojis.observe("GUILD_UPDATE", &j(r#"{"id":"3","name":"new"}"#));
        assert!(emojis.kept(31, Some(3)), "an update without a list");
    }

    #[test]
    fn what_the_proxy_tells_fills_only_what_was_missed() {
        let wire = serde_json::to_string(&known().told()).unwrap();
        let late = Emojis::default();
        late.observe("GUILD_CREATE", &j(r#"{"id":"1","emojis":[{"id":"14"}]}"#));
        late.learn(&serde_json::from_str::<Vec<Told>>(&wire).unwrap());
        assert!(late.kept(21, Some(2)));
        assert!(late.kept(14, Some(1)) && !late.kept(11, Some(1)));
        assert!(late.kept(99, Some(3)), "still not known");
    }

    #[test]
    fn the_setting_reads_vencords_values() {
        for shown in [Shown::OnlyUnicode, Shown::CurrentServer, Shown::All] {
            assert_eq!(Shown::parse(Some(shown.as_str())), shown);
        }
        assert_eq!(Shown::parse(None), Shown::OnlyUnicode);
        assert_eq!(Shown::parse(Some("everything")), Shown::OnlyUnicode);
    }

    #[test]
    fn unicode_emoji_are_always_kept() {
        for shown in [Shown::OnlyUnicode, Shown::CurrentServer, Shown::All] {
            assert!(!shown.skips(None, Some(1)));
            assert!(!shown.skips(None, None));
        }
    }

    #[test]
    fn only_unicode_skips_every_server_emoji() {
        assert!(Shown::OnlyUnicode.skips(Some(1), Some(1)));
        assert!(Shown::OnlyUnicode.skips(Some(2), None));
    }

    #[test]
    fn current_server_keeps_only_the_channels_own() {
        assert!(!Shown::CurrentServer.skips(Some(1), Some(1)));
        assert!(Shown::CurrentServer.skips(Some(2), Some(1)));
        // A DM has no server, so every server emoji goes, as Vencord's `null` guild.
        assert!(Shown::CurrentServer.skips(Some(1), None));
    }

    #[test]
    fn all_keeps_everything() {
        assert!(!Shown::All.skips(Some(1), Some(2)));
        assert!(!Shown::All.skips(Some(1), None));
    }

    #[test]
    fn the_plugin_feeds_its_model_and_changes_nothing() {
        let emojis = Arc::new(Emojis::default());
        let plugin = NoServerEmojis::with_emojis(emojis.clone());
        assert_eq!(plugin.manifest().id, PLUGIN_ID);
        assert!(plugin.wants(&EventKind::Dispatch { name: "READY" }));
        assert!(!plugin.wants(&EventKind::Dispatch {
            name: "MESSAGE_CREATE"
        }));
        let mut payload = j(&format!(r#"{{"op":0,"t":"READY","d":{READY}}}"#));
        let before = payload.clone();
        let mut extra = Vec::new();
        let verdict = plugin.on_event(
            &mut Rec::default(),
            Event::Dispatch {
                name: "READY",
                payload: &mut payload,
                extra: &mut extra,
            },
        );
        assert!(matches!(verdict, Verdict::Pass));
        assert_eq!(payload, before);
        assert!(extra.is_empty() && emojis.kept(21, Some(2)));
    }
}
