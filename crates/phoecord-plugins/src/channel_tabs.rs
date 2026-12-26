//! ChannelTabs: tabs of channels above the chat, and a bar of bookmarks (4.5.1).
//!
//! After the idea of BetterDiscord's ChannelTabs; no code of it was used.
//!
//! **Tabs.** Phoenix has channel tabs of its own (opening, pinning, moving, reopening a closed one,
//! its keys), behind Discord's experiment [`EXPERIMENT`]. The plugin turns them on instead of
//! drawing others: the experiment's assignment in `READY` and `GET /experiments` becomes the
//! variant with the tabs, the same rewrite the Experiments page makes ([`crate::experiment_data`]).
//! An account Discord gave a variant with tabs keeps it. The Experiments plugin runs after this
//! one, so a variant the user picked there still wins. The client reads it when it signs in: a
//! change applies after a restart.
//!
//! **Bookmarks.** The client has none. They are kept in the setting `bookmarks`, one text per
//! bookmark: `<server or @me>/<channel>/<name>` ([`Bookmark`]). "Bookmark" in a channel's menu adds
//! the channel or takes it out; the bar's first button does the same for the channel on screen, a
//! direct message too. The loader draws the bar under the tabs; a click on a bookmark comes back
//! as the title bar entry [`entry_of`] its place and opens the channel with
//! `Host::open_link_in_client`.
//!
//! `[plugins.channel_tabs]`, off by default; `bookmarkBar`, on; `bookmarks`, empty.

use crate::experiment_data::{self as data, Overrides, Seen};
use crate::state::dispatch_data_mut;
use phoecord_core::{
    Event, EventKind, Host, Manifest, MenuEntry, MenuKind, Plugin, UiEvent, Val, Verdict,
};
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

pub const PLUGIN_ID: &str = "channel_tabs";
/// Discord's experiment for its channel tabs.
pub const EXPERIMENT: &str = "2026-12-desktop-channel-tabs";
/// Its first variant with the tabs; every higher one has them too.
const WITH_TABS: i64 = 1;

/// The setting with the bookmarks.
pub const BOOKMARKS: &str = "bookmarks";
/// The setting that shows the bar.
pub const BAR: &str = "bookmarkBar";
/// The most bookmarks kept.
pub const MAX_BOOKMARKS: usize = 20;
/// The longest name kept, in characters.
const MAX_NAME: usize = 100;

/// The entry of a channel's menu.
const MENU: &str = "bookmark";
/// The bar's button for the channel on screen.
pub const TOGGLE: &str = "bookmark_shown";
/// The title bar entries of the bookmarks, by place.
const OPEN: &str = "bookmark_";

/// The title bar entry a click on the bookmark at `index` is delivered as.
pub fn entry_of(index: usize) -> String {
    format!("{OPEN}{index}")
}

fn index_of(entry: &str) -> Option<usize> {
    entry.strip_prefix(OPEN)?.parse().ok()
}

/// One bookmark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    /// The server; `None` for a direct message.
    pub guild: Option<u64>,
    pub channel: u64,
    /// What the bar shows; the user may write another one in the settings.
    pub name: String,
}

impl Bookmark {
    /// Reads `<server or @me>/<channel>/<name>`; without a name the channel's id is shown.
    pub fn parse(text: &str) -> Option<Bookmark> {
        let mut parts = text.trim().splitn(3, '/');
        let guild = match parts.next()?.trim() {
            "@me" => None,
            id => Some(id.parse().ok().filter(|id| *id != 0)?),
        };
        let channel: u64 = parts.next()?.trim().parse().ok().filter(|id| *id != 0)?;
        let name = parts.next().map(str::trim).filter(|n| !n.is_empty());
        Some(Bookmark {
            guild,
            channel,
            name: name.map_or_else(|| channel.to_string(), str::to_owned),
        })
    }

    fn place(&self) -> String {
        let guild = self.guild.map_or_else(|| "@me".into(), |g| g.to_string());
        format!("{guild}/{}", self.channel)
    }

    /// As the setting keeps it.
    pub fn text(&self) -> String {
        format!("{}/{}", self.place(), self.name)
    }

    /// The link that opens it.
    fn link(&self) -> String {
        format!("https://discord.com/channels/{}", self.place())
    }
}

/// The bookmarks of a `bookmarks` setting's texts: what does not read as one is left out, and so
/// is a channel that is there twice.
pub fn bookmarks_of<'a>(texts: impl IntoIterator<Item = &'a str>) -> Vec<Bookmark> {
    let mut all: Vec<Bookmark> = Vec::new();
    for one in texts.into_iter().filter_map(Bookmark::parse) {
        if all.len() < MAX_BOOKMARKS && all.iter().all(|b| b.channel != one.channel) {
            all.push(one);
        }
    }
    all
}

fn bookmarks(host: &dyn Host) -> Vec<Bookmark> {
    let kept = host.setting(BOOKMARKS);
    let texts = kept.as_ref().map(Val::as_list).unwrap_or(&[]);
    bookmarks_of(texts.iter().filter_map(Val::as_str))
}

/// One line of at most [`MAX_NAME`] characters.
fn clean(name: &str) -> Option<String> {
    let line: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_NAME)
        .collect();
    let line = line.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

/// What to call the channel object `c`: its own name, else the names of who is in it.
fn name_of(c: &Val) -> Option<String> {
    if let Some(name) = c.str_at(&["name"]).and_then(clean) {
        return Some(name);
    }
    let people: Vec<&str> = c
        .get("recipients")
        .map(Val::as_list)
        .unwrap_or(&[])
        .iter()
        .filter_map(|u| u.str_at(&["global_name"]).or(u.str_at(&["username"])))
        .collect();
    clean(&people.join(", "))
}

/// The bookmark for `channel`, its server and name as Discord has them.
fn ask(host: &mut dyn Host, channel: u64, guild: Option<u64>) -> Result<Bookmark, String> {
    let answer = host.rest("GET", &format!("/channels/{channel}"), None)?;
    let body = match (answer.status, &answer.body) {
        (200..=299, Some(body)) => body,
        (status, _) => return Err(format!("HTTP {status}")),
    };
    Ok(Bookmark {
        guild: body.id_at(&["guild_id"]).or(guild),
        channel,
        name: name_of(body).unwrap_or_else(|| channel.to_string()),
    })
}

/// Adds `channel` to the bookmarks, or takes it out when it is one.
fn toggle(host: &mut dyn Host, channel: u64, guild: Option<u64>) {
    let mut all = bookmarks(host);
    let before = all.len();
    all.retain(|b| b.channel != channel);
    if all.len() == before {
        if before >= MAX_BOOKMARKS {
            let max = MAX_BOOKMARKS.to_string();
            return say(host, "channel_tabs-full", &[("max", &max)]);
        }
        match ask(host, channel, guild) {
            Ok(one) => all.push(one),
            Err(e) => return say(host, "channel_tabs-not-saved", &[("error", &e)]),
        }
    }
    let texts = all.iter().map(|b| Val::Str(b.text())).collect();
    if let Err(e) = host.set_setting(BOOKMARKS, Val::List(texts)) {
        say(host, "channel_tabs-not-saved", &[("error", &e)]);
    }
}

fn open(host: &mut dyn Host, index: usize) {
    let Some(one) = bookmarks(host).into_iter().nth(index) else {
        return;
    };
    if let Err(e) = host.open_link_in_client(&one.link()) {
        say(host, "channel_tabs-not-opened", &[("error", &e)]);
    }
}

fn say(host: &mut dyn Host, key: &str, args: &[(&str, &str)]) {
    let title = host.t("channel_tabs-title", &[]);
    let text = host.t(key, args);
    host.notify(&title, &text);
}

fn hash() -> u32 {
    data::murmur3(EXPERIMENT.as_bytes())
}

/// Nothing to change where Discord gave the account tabs itself.
fn overrides(seen: &HashMap<u32, Seen>) -> Overrides {
    let assigned = seen.get(&hash()).and_then(|s| s.assigned);
    if assigned.is_some_and(|variant| variant >= WITH_TABS) {
        return Overrides::new();
    }
    Overrides::from([(hash(), WITH_TABS)])
}

fn is_experiments_route(method: &str, route: &str) -> bool {
    method == "GET" && route.trim_matches('/').split('?').next() == Some("experiments")
}

fn verdict(host: &mut dyn Host, changed: bool, place: &str) -> Verdict {
    if !changed {
        return Verdict::Pass;
    }
    host.log(&format!(
        "{PLUGIN_ID}: Discord's channel tabs ({EXPERIMENT}) turned on in {place}"
    ));
    Verdict::Changed
}

/// What an account's `READY` said, for its `GET /experiments` later.
#[derive(Default)]
struct Known {
    seen: HashMap<u32, Seen>,
    guilds: Vec<Val>,
}

pub struct ChannelTabs {
    manifest: Manifest,
    /// By account: two of them can share the process.
    known: Mutex<HashMap<Option<u64>, Known>>,
}

impl ChannelTabs {
    pub fn new() -> ChannelTabs {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "ChannelTabs",
            env!("CARGO_PKG_VERSION"),
            "Tabs of channels above the chat and a bar of bookmarks (Phoenix, restart needed)",
        );
        m.layers = vec![phoecord_core::Layer::Ui];
        m.authors = vec!["ibryew".into()];
        m.menu = vec![
            MenuEntry::new(MENU, "channel_tabs-bookmark")
                .with_icon("Pin")
                .in_menu(MenuKind::Channel),
            MenuEntry::new(TOGGLE, "channel_tabs-bookmark").in_menu(MenuKind::TitleBar),
        ];
        m.menu.extend((0..MAX_BOOKMARKS).map(|i| {
            MenuEntry::new(entry_of(i), "channel_tabs-bookmark").in_menu(MenuKind::TitleBar)
        }));
        ChannelTabs {
            manifest: m,
            known: Mutex::default(),
        }
    }

    fn known(&self) -> std::sync::MutexGuard<'_, HashMap<Option<u64>, Known>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for ChannelTabs {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for ChannelTabs {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Dispatch { name } => *name == "READY",
            EventKind::RestResponse { method, route } => is_experiments_route(method, route),
            EventKind::Ui { name } => {
                matches!(*name, "channel_menu_action" | "title_bar_action")
            }
            _ => false,
        }
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        match event {
            Event::Dispatch {
                name: "READY",
                payload,
                ..
            } => {
                let d = dispatch_data_mut(payload);
                let seen = data::learn(d);
                let me = d.id_at(&["user", "id"]).or(host.self_id());
                let changed = data::apply_ready(d, &overrides(&seen), &seen, me);
                let guilds = data::guilds_of(d);
                self.known().insert(me, Known { seen, guilds });
                verdict(host, changed, "READY")
            }
            Event::RestResponse {
                method,
                route,
                status: 200,
                body,
            } if is_experiments_route(method, route) => {
                let me = host.self_id();
                let known = self.known();
                // Before `READY` nothing is known: then the answer alone says what is assigned.
                let none = Known::default();
                let k = known.get(&me).unwrap_or(&none);
                let changed = data::apply_rest(body, &overrides(&k.seen), &k.seen, &k.guilds);
                drop(known);
                verdict(host, changed, "GET /experiments")
            }
            Event::Ui(UiEvent::ChannelMenuAction {
                entry: MENU,
                channel_id,
                guild_id,
            }) => {
                toggle(host, channel_id, guild_id);
                Verdict::Pass
            }
            Event::Ui(UiEvent::TitleBarAction { entry, channel_id }) => {
                match (entry, channel_id) {
                    (TOGGLE, Some(channel)) => {
                        let guild = host.channel_guild(channel);
                        toggle(host, channel, guild);
                    }
                    (TOGGLE, None) => say(host, "channel_tabs-no-channel", &[]),
                    _ => {
                        if let Some(index) = index_of(entry) {
                            open(host, index);
                        }
                    }
                }
                Verdict::Pass
            }
            _ => Verdict::Pass,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Rec, j};

    fn ready(p: &ChannelTabs, h: &mut Rec, payload: &mut Val) -> Verdict {
        p.on_event(
            h,
            Event::Dispatch {
                name: "READY",
                payload,
                extra: &mut Vec::new(),
            },
        )
    }

    fn payload(bucket: i64) -> Val {
        j(&format!(
            r#"{{"op":0,"t":"READY","d":{{"user":{{"id":"5"}},"experiments":[[{},0,{bucket},-1,0],[7,0,2,-1,0]]}}}}"#,
            hash()
        ))
    }

    fn bucket(list: &Val, hash: u32) -> Option<i64> {
        list.as_list()
            .iter()
            .map(Val::as_list)
            .find(|e| e[0].as_i64() == Some(hash.into()))
            .and_then(|e| e[2].as_i64())
    }

    fn click(h: &mut Rec, entry: &str, channel_id: Option<u64>) {
        ChannelTabs::new().on_event(h, Event::Ui(UiEvent::TitleBarAction { entry, channel_id }));
    }

    fn kept(texts: &[&str]) -> Val {
        Val::List(texts.iter().map(|t| Val::Str((*t).into())).collect())
    }

    #[test]
    fn the_tabs_are_on_in_ready_and_the_rest_answer() {
        let p = ChannelTabs::new();
        let mut h = Rec {
            self_id: Some(5),
            ..Rec::default()
        };
        let mut d = payload(0);
        assert_eq!(ready(&p, &mut h, &mut d), Verdict::Changed);
        let list = d.at(&["d", "experiments"]).unwrap();
        assert_eq!(bucket(list, hash()), Some(WITH_TABS));
        assert_eq!(bucket(list, 7), Some(2), "the other experiment stays");

        let route = "/experiments?with_guild_experiments=true";
        assert!(p.wants(&EventKind::RestResponse {
            method: "GET",
            route
        }));
        let mut body = j(&format!(r#"{{"assignments":[[{},0,0,-1,0]]}}"#, hash()));
        let v = p.on_event(
            &mut h,
            Event::RestResponse {
                method: "GET",
                route,
                status: 200,
                body: &mut body,
            },
        );
        assert_eq!(v, Verdict::Changed);
        let list = body.get("assignments").unwrap();
        assert_eq!(bucket(list, hash()), Some(WITH_TABS));
    }

    #[test]
    fn an_account_not_in_the_experiment_is_put_in_it() {
        let mut h = Rec::default();
        let mut d = j(r#"{"op":0,"t":"READY","d":{"user":{"id":"5"},"experiments":[]}}"#);
        assert_eq!(ready(&ChannelTabs::new(), &mut h, &mut d), Verdict::Changed);
        let list = d.at(&["d", "experiments"]).unwrap();
        assert_eq!(bucket(list, hash()), Some(WITH_TABS));
    }

    #[test]
    fn a_variant_with_tabs_from_discord_stays() {
        for variant in [1, 2] {
            let mut h = Rec::default();
            let mut d = payload(variant);
            let before = d.clone();
            assert_eq!(ready(&ChannelTabs::new(), &mut h, &mut d), Verdict::Pass);
            assert_eq!(d, before);
        }
    }

    #[test]
    fn a_bookmark_reads_back_as_written_with_any_name() {
        for one in [
            Bookmark {
                guild: Some(1),
                channel: 2,
                name: "a/b c".into(),
            },
            Bookmark {
                guild: None,
                channel: 3,
                name: "Ann, Bob".into(),
            },
        ] {
            assert_eq!(Bookmark::parse(&one.text()), Some(one));
        }
        assert_eq!(Bookmark::parse("1/2").unwrap().name, "2");
        for bad in ["", "x", "1", "1/x/n", "0/2/n", "1/0/n", "@you/2/n"] {
            assert_eq!(Bookmark::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_channel_is_kept_once_and_the_list_has_an_end() {
        let all = bookmarks_of(["1/2/a", "nonsense", "1/2/b", "@me/3/c"]);
        let names: Vec<&str> = all.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["a", "c"]);
        let many: Vec<String> = (1..=50).map(|i| format!("1/{i}/n")).collect();
        let all = bookmarks_of(many.iter().map(String::as_str));
        assert_eq!(all.len(), MAX_BOOKMARKS);
    }

    #[test]
    fn the_channel_menu_adds_a_channel_and_takes_it_out() {
        let p = ChannelTabs::new();
        let mut h = Rec::default().answer(
            "GET",
            "/channels/2",
            200,
            r#"{"id":"2","guild_id":"1","name":"general"}"#,
        );
        let event = || {
            Event::Ui(UiEvent::ChannelMenuAction {
                entry: MENU,
                channel_id: 2,
                guild_id: Some(1),
            })
        };
        p.on_event(&mut h, event());
        assert_eq!(h.written, [(BOOKMARKS.to_string(), kept(&["1/2/general"]))]);
        h = h.with(BOOKMARKS, kept(&["@me/9/x", "1/2/general"]));
        p.on_event(&mut h, event());
        assert_eq!(h.written[1].1, kept(&["@me/9/x"]));
        assert_eq!(h.rest_calls.len(), 1, "taking out asks nothing");
    }

    #[test]
    fn the_button_keeps_the_channel_on_screen_and_a_dm_by_who_is_in_it() {
        let mut h = Rec::default().answer(
            "GET",
            "/channels/3",
            200,
            r#"{"id":"3","name":null,"recipients":[{"username":"ann","global_name":"Ann"},{"username":"bob","global_name":null}]}"#,
        );
        click(&mut h, TOGGLE, Some(3));
        assert_eq!(h.written[0].1, kept(&["@me/3/Ann, bob"]));
        click(&mut h, TOGGLE, None);
        assert_eq!(h.written.len(), 1);
        assert_eq!(h.notes.len(), 1, "no channel on screen is said");
    }

    #[test]
    fn nothing_is_written_when_discord_does_not_answer_or_the_bar_is_full() {
        let mut h = Rec::default();
        click(&mut h, TOGGLE, Some(3));
        let many: Vec<String> = (1..=20).map(|i| format!("1/{i}/n")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        h = h.with(BOOKMARKS, kept(&many));
        click(&mut h, TOGGLE, Some(300));
        assert!(h.written.is_empty());
        assert_eq!((h.notes.len(), h.rest_calls.len()), (2, 1));
    }

    #[test]
    fn a_click_on_a_bookmark_opens_its_channel() {
        let mut h = Rec::default().with(BOOKMARKS, kept(&["1/2/a", "@me/3/b"]));
        click(&mut h, &entry_of(0), Some(77));
        click(&mut h, &entry_of(1), None);
        click(&mut h, &entry_of(2), None);
        let urls: Vec<String> = h.client_links.iter().map(|l| l.app_url()).collect();
        assert_eq!(
            urls,
            ["discord://-/channels/1/2", "discord://-/channels/@me/3"]
        );
    }

    #[test]
    fn every_place_has_its_entry() {
        let p = ChannelTabs::new();
        for i in 0..MAX_BOOKMARKS {
            let entry = entry_of(i);
            assert_eq!(index_of(&entry), Some(i));
            assert!(p.manifest().menu.iter().any(|e| e.id == entry));
        }
        assert_eq!(index_of(TOGGLE), None);
    }
}
