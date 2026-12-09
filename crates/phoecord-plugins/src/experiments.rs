//! Experiments: Discord experiments and developer features (Vencord: Experiments).
//!
//! Ported from Vencord `src/plugins/experiments/index.tsx` (GPL-3.0-or-later, Copyright (c) 2022
//! Vendicated and contributors; authors Megu, Ven, Nickyux, BanTheNons, Nuckyz). Vencord patches
//! the client so `isStaff` is true: that opens the hidden "Experiments" and "Developer options"
//! settings pages and the staff-only menus (setting `enableIsStaff`). The experiment assignments
//! themselves are ordinary data Discord sends.
//!
//! What this port does (data part):
//! - It reads the experiment assignments from `READY` (`experiments`, `guild_experiments`) and
//!   from `GET /experiments` (`assignments`, `guild_experiments`), in the array form Discord uses
//!   and in an object form. It keeps ids, buckets, revisions and names, at most [`MAX_EXPERIMENTS`]
//!   of each kind.
//! - `/phoecord experiments [filter]` shows the counts, whether your account has the staff flag,
//!   and the assignments (`filter` is part of an id or name).
//!
//! Switching it on:
//! - `[plugins.experiments] enabled = true` (off by default, like every plugin). Reading only:
//!   no traffic is changed.
//! - RISK, second switch, also off by default: `enableIsStaff = true` (the Vencord setting name)
//!   rewrites your user object in `READY` and in `USER_UPDATE` about you, setting the `STAFF`
//!   flag (`flags |= 1`), so the client unlocks its staff and developer UI. This is the most
//!   ban-prone thing a plugin here can do: the client then calls staff-only endpoints, which
//!   answer with errors, and an account that behaves like a staff client without being one is
//!   exactly what Discord's abuse detection looks for. Changing an experiment's bucket is not
//!   done (it would only affect the local client and has the same risk). Leave it off unless you
//!   accept that.
//!
//! The Experiments window (P.22): the client's settings page and its toolbar are not located,
//! so the list Discord's own Experiments page shows is a window of its own, opened by an
//! "Experiments" page of PhoeCord's settings section (`MenuKind::SettingsPage`, entry
//! `experiments`). It starts with a warning, as Vencord's page does (and a second one while
//! `enableIsStaff` is on), then the counts, the staff flag and the assignments, 15 to a page;
//! Search filters by part of an id or name (an empty Search shows everything again), Previous
//! and Next page through, Refresh asks Discord for `GET /experiments` again the way the client
//! does. A host that draws no windows gets the `/phoecord experiments` answer as a notification.
//! The switch itself stays on PhoeCord's settings tab, where its label now says it can cost the
//! account.
//!
//! Not ported: Discord's own developer menu in the toolbar (`toolbarDevMenu`: the toolbar's help
//! button is not located, and the menu is the client's staff-only UI, not something PhoeCord can
//! draw), the window inside the client's settings page (not located), `forceStagingBanner`, and
//! any editing of buckets.

use crate::commands::{FnCmd, Subcommand};
use crate::state::{Shared, is_one_of};
use phoecord_core::{
    ButtonTone, Event, EventKind, Host, HostResponse, Manifest, MenuEntry, MenuKind, Modal,
    ModalButton, ModalItem, Plugin, UiEvent, Val, Verdict,
};

const PLUGIN_ID: &str = "experiments";
/// Most assignments of each kind kept.
pub const MAX_EXPERIMENTS: usize = 3000;
const LIST_LIMIT: usize = 30;
/// User flag `STAFF`.
const STAFF: i64 = 1;

const EVENTS: &[&str] = &["READY", "USER_UPDATE"];

/// The entry of the Experiments page in the settings sidebar.
const BUTTON: &str = "experiments";
/// The Experiments window.
const WINDOW: &str = "experiments";
/// Its filter field.
const FIELD: &str = "filter";
const SEARCH: &str = "search";
const PREVIOUS: &str = "previous";
const NEXT: &str = "next";
const REFRESH: &str = "refresh";
const CLOSE: &str = "close";
/// Experiments listed on one page of the window.
const PAGE: usize = 15;
/// What the client asks for the assignments.
const EXPERIMENTS_ROUTE: &str = "/experiments?with_guild_experiments=true";

#[derive(Clone, Debug, PartialEq)]
struct UserExp {
    hash: i64,
    revision: Option<i64>,
    bucket: Option<i64>,
    override_bucket: Option<i64>,
    population: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
struct GuildExp {
    key: String,
    revision: Option<i64>,
    populations: usize,
}

#[derive(Default)]
struct State {
    me: Option<u64>,
    user_flags: Option<i64>,
    /// The STAFF flag was added by us.
    forced: bool,
    user: Vec<UserExp>,
    guild: Vec<GuildExp>,
    window: Window,
}

/// Where the Experiments window is.
#[derive(Default)]
struct Window {
    /// The filter in use (lower case; empty: everything).
    filter: String,
    /// What was typed in the filter field before the click being handled.
    typed: Option<String>,
    /// The page shown, from 0.
    page: usize,
    /// The answer of the last Refresh, shown once.
    note: Option<String>,
}

/// One experiment in the window's list.
enum Entry<'a> {
    User(&'a UserExp),
    Guild(&'a GuildExp),
}

fn int_at(l: &[Val], i: usize) -> Option<i64> {
    l.get(i).and_then(Val::as_i64)
}

/// `[hash, revision, bucket, override, population, ...]` or `{hash|id, revision, bucket, ...}`.
fn user_exp(v: &Val) -> Option<UserExp> {
    if let Val::List(l) | Val::Tuple(l) = v {
        return Some(UserExp {
            hash: int_at(l, 0)?,
            revision: int_at(l, 1),
            bucket: int_at(l, 2),
            override_bucket: int_at(l, 3),
            population: int_at(l, 4),
        });
    }
    let get = |k: &str| v.get(k).and_then(Val::as_i64);
    Some(UserExp {
        hash: get("hash").or_else(|| get("id"))?,
        revision: get("revision"),
        bucket: get("bucket"),
        override_bucket: get("override").or_else(|| get("override_bucket")),
        population: get("population"),
    })
}

/// `[hash, hash_key, revision, populations, overrides, ...]` or an object.
fn guild_exp(v: &Val) -> Option<GuildExp> {
    if let Val::List(l) | Val::Tuple(l) = v {
        let key = match l.get(1) {
            Some(Val::Str(s)) if !s.is_empty() => s.clone(),
            _ => int_at(l, 0)?.to_string(),
        };
        return Some(GuildExp {
            key,
            revision: int_at(l, 2),
            populations: l.get(3).map(|p| p.as_list().len()).unwrap_or(0),
        });
    }
    let key = v
        .str_at(&["hash_key"])
        .or_else(|| v.str_at(&["name"]))
        .map(str::to_string)
        .or_else(|| v.get("hash").and_then(Val::as_i64).map(|h| h.to_string()))?;
    Some(GuildExp {
        key,
        revision: v.get("revision").and_then(Val::as_i64),
        populations: v.get("populations").map(|p| p.as_list().len()).unwrap_or(0),
    })
}

impl State {
    fn learn(&mut self, user: &[Val], guild: &[Val]) {
        if !user.is_empty() {
            self.user = user
                .iter()
                .filter_map(user_exp)
                .take(MAX_EXPERIMENTS)
                .collect();
        }
        if !guild.is_empty() {
            self.guild = guild
                .iter()
                .filter_map(guild_exp)
                .take(MAX_EXPERIMENTS)
                .collect();
        }
    }

    /// READY / USER_UPDATE. `true` if the payload was rewritten.
    fn dispatch(&mut self, name: &str, d: &mut Val, me: Option<u64>, staff: bool) -> bool {
        if me.is_some() {
            self.me = me;
        }
        let user_obj = match name {
            "READY" => {
                let user = d
                    .get("experiments")
                    .map(Val::as_list)
                    .unwrap_or(&[])
                    .to_vec();
                let guild = d
                    .get("guild_experiments")
                    .map(Val::as_list)
                    .unwrap_or(&[])
                    .to_vec();
                self.learn(&user, &guild);
                if let Some(id) = d.id_at(&["user", "id"]) {
                    self.me = Some(id);
                }
                d.get_mut("user")
            }
            // Only about yourself.
            "USER_UPDATE" if d.id_at(&["id"]).is_some() && d.id_at(&["id"]) == self.me => Some(d),
            _ => None,
        };
        let Some(u) = user_obj.filter(|u| matches!(u, Val::Map(_))) else {
            return false;
        };
        let flags = u.get("flags").and_then(Val::as_i64).unwrap_or(0);
        self.user_flags = Some(flags);
        self.forced = false;
        if staff && flags & STAFF == 0 {
            u.set("flags", Val::Int(flags | STAFF));
            self.user_flags = Some(flags | STAFF);
            self.forced = true;
            return true;
        }
        false
    }

    fn render(&self, filter: Option<&str>, staff_rewrite: bool) -> String {
        let f = filter.map(str::to_lowercase).filter(|s| !s.is_empty());
        let hit = |s: &str| f.as_ref().is_none_or(|f| s.to_lowercase().contains(f));
        let overridden = |e: &UserExp| e.override_bucket.is_some_and(|o| o >= 0);
        let mut out = format!(
            "Experiments: {} for you ({} overridden), {} for servers.",
            self.user.len(),
            self.user.iter().filter(|e| overridden(e)).count(),
            self.guild.len()
        );
        out.push_str(match self.user_flags {
            Some(fl) if fl & STAFF != 0 && self.forced => "\nStaff flag: set (by `enableIsStaff`).",
            Some(fl) if fl & STAFF != 0 => "\nStaff flag: set by Discord.",
            Some(_) => "\nStaff flag: not set.",
            None => "\nStaff flag: unknown (no READY seen).",
        });
        out.push_str(if staff_rewrite {
            "\n`enableIsStaff` is **on**: your user flags are rewritten."
        } else {
            "\n`enableIsStaff` is off: nothing is rewritten."
        });
        let mut lines: Vec<String> = Vec::new();
        for e in self.user.iter().filter(|e| hit(&e.hash.to_string())) {
            let mut l = format!("- user {}", e.hash);
            if let Some(b) = e.bucket {
                l.push_str(&format!(": bucket {b}"));
            }
            if let Some(p) = e.population {
                l.push_str(&format!(", population {p}"));
            }
            if overridden(e) {
                l.push_str(&format!(", override {}", e.override_bucket.unwrap_or(0)));
            }
            lines.push(l);
        }
        for e in self.guild.iter().filter(|e| hit(&e.key)) {
            let mut l = format!("- server {}", e.key);
            if let Some(r) = e.revision {
                l.push_str(&format!(" (revision {r}, {} populations)", e.populations));
            }
            lines.push(l);
        }
        let total = lines.len();
        for l in lines.iter().take(LIST_LIMIT) {
            out.push('\n');
            out.push_str(l);
        }
        if total > LIST_LIMIT {
            out.push_str(&format!(
                "\n... and {} more (use a filter)",
                total - LIST_LIMIT
            ));
        }
        out
    }
}

impl State {
    /// The experiments whose id or name contains `filter` (lower case; empty: all of them), the
    /// ones for you first.
    fn entries(&self, filter: &str) -> Vec<Entry<'_>> {
        let hit = |s: &str| filter.is_empty() || s.to_lowercase().contains(filter);
        self.user
            .iter()
            .filter(|e| hit(&e.hash.to_string()))
            .map(Entry::User)
            .chain(self.guild.iter().filter(|e| hit(&e.key)).map(Entry::Guild))
            .collect()
    }
}

/// An optional number as a window string, or nothing.
fn part(host: &dyn Host, key: &str, arg: &str, v: Option<i64>) -> Option<String> {
    v.map(|n| host.t(key, &[(arg, &n.to_string())]))
}

/// One line of the window's list: what the experiment is for and its id, then what is known.
fn entry_line(host: &dyn Host, e: &Entry<'_>) -> String {
    let (head, parts): (String, Vec<Option<String>>) = match e {
        Entry::User(u) => (
            host.t("experiments-window-user", &[("id", &u.hash.to_string())]),
            vec![
                part(host, "experiments-window-bucket", "bucket", u.bucket),
                part(
                    host,
                    "experiments-window-population",
                    "population",
                    u.population,
                ),
                part(
                    host,
                    "experiments-window-override",
                    "override",
                    u.override_bucket.filter(|o| *o >= 0),
                ),
            ],
        ),
        Entry::Guild(g) => (
            host.t("experiments-window-server", &[("key", &g.key)]),
            vec![
                part(host, "experiments-window-revision", "revision", g.revision),
                g.revision.map(|_| {
                    host.t(
                        "experiments-window-populations",
                        &[("count", &g.populations.to_string())],
                    )
                }),
            ],
        ),
    };
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    if parts.is_empty() {
        head
    } else {
        format!("{head}: {}", parts.join(", "))
    }
}

/// The Experiments window for `st`, at its filter and page (the page is clamped here).
fn window(host: &dyn Host, st: &mut State, staff_rewrite: bool) -> Modal {
    let mut m = Modal::new(WINDOW, host.t("experiments-window-title", &[]))
        .with(ModalItem::Alert(host.t("experiments-window-warning", &[])));
    if staff_rewrite {
        m = m.with(ModalItem::Alert(host.t("experiments-window-staff-on", &[])));
    }
    if let Some(note) = st.window.note.take() {
        m = m.with(ModalItem::Muted(note));
    }
    let overridden = st
        .user
        .iter()
        .filter(|e| e.override_bucket.is_some_and(|o| o >= 0))
        .count();
    m = m.text(host.t(
        "experiments-window-counts",
        &[
            ("user", &st.user.len().to_string()),
            ("overridden", &overridden.to_string()),
            ("guild", &st.guild.len().to_string()),
        ],
    ));
    let staff = match st.user_flags {
        Some(fl) if fl & STAFF != 0 && st.forced => "experiments-window-staff-forced",
        Some(fl) if fl & STAFF != 0 => "experiments-window-staff-set",
        Some(_) => "experiments-window-staff-unset",
        None => "experiments-window-staff-unknown",
    };
    m = m.with(ModalItem::Muted(host.t(staff, &[])));
    let filter = st.window.filter.clone();
    if !filter.is_empty() {
        m = m.with(ModalItem::Muted(
            host.t("experiments-window-filter", &[("filter", &filter)]),
        ));
    }
    let entries = st.entries(&filter);
    let pages = entries.len().div_ceil(PAGE).max(1);
    let page = st.window.page.min(pages - 1);
    if entries.is_empty() {
        let key = if filter.is_empty() {
            "experiments-window-empty"
        } else {
            "experiments-window-no-match"
        };
        m = m.with(ModalItem::Muted(host.t(key, &[])));
    }
    for e in entries.iter().skip(page * PAGE).take(PAGE) {
        m = m.text(entry_line(host, e));
    }
    if pages > 1 {
        m = m.with(ModalItem::Muted(host.t(
            "experiments-window-page",
            &[
                ("page", &(page + 1).to_string()),
                ("pages", &pages.to_string()),
            ],
        )));
    }
    st.window.page = page;
    m = m
        .with(ModalItem::Field {
            id: FIELD.into(),
            label: host.t("experiments-window-field", &[]),
        })
        .with(ModalItem::Muted(host.t("experiments-window-hint", &[])))
        .button(
            ModalButton::new(SEARCH, host.t("experiments-window-search", &[]))
                .tone(ButtonTone::Primary)
                .keep_open(),
        );
    if pages > 1 {
        m = m
            .button(
                ModalButton::new(PREVIOUS, host.t("experiments-window-previous", &[])).keep_open(),
            )
            .button(ModalButton::new(NEXT, host.t("experiments-window-next", &[])).keep_open());
    }
    m.button(ModalButton::new(REFRESH, host.t("experiments-window-refresh", &[])).keep_open())
        .button(ModalButton::new(
            CLOSE,
            host.t("experiments-window-close", &[]),
        ))
}

fn is_experiments_route(method: &str, route: &str) -> bool {
    method == "GET" && route.trim_matches('/').split('?').next() == Some("experiments")
}

fn staff_on(host: &dyn Host) -> bool {
    host.setting("enableIsStaff").and_then(|v| v.as_bool()) == Some(true)
}

pub struct Experiments {
    manifest: Manifest,
    state: Shared<State>,
}

impl Experiments {
    pub fn new() -> Experiments {
        Experiments {
            manifest: {
                let mut m = Manifest::new(
                    PLUGIN_ID,
                    "Experiments",
                    env!("CARGO_PKG_VERSION"),
                    "Discord experiments and developer features",
                );
                m.authors = vec!["Cheterin Group".into()];
                m.vencord = Some("Experiments".into());
                m.menu = vec![
                    MenuEntry::new(BUTTON, "settings-page-experiments")
                        .in_menu(MenuKind::SettingsPage),
                ];
                m
            },
            state: Shared::default(),
        }
    }

    /// The `/phoecord experiments` command. Register it with `Commands::with`.
    pub fn command(&self) -> Box<dyn Subcommand> {
        let st = self.state.clone();
        FnCmd::new(
            PLUGIN_ID,
            "experiments",
            "Show your Discord experiment assignments",
            move |host, args| st.lock().render(args.get("filter"), staff_on(host)),
        )
        .option("filter", "Part of an experiment id or name", false)
        .boxed()
    }
}

impl Experiments {
    /// Draw the window at its filter and page; where the host draws no windows, the
    /// `/phoecord experiments` answer for the filter comes as a notification.
    fn show(&self, host: &mut dyn Host) {
        let staff = staff_on(host);
        let mut st = self.state.lock();
        let modal = window(host, &mut st, staff);
        if host.open_modal(modal).is_err() {
            let filter = st.window.filter.clone();
            let text = st.render(Some(&filter), staff);
            drop(st);
            host.notify("Experiments", &text);
        }
    }

    /// Ask Discord for the assignments again, as the client does; the answer is read the same
    /// way as the client's own.
    fn refresh(&self, host: &mut dyn Host) {
        let note = match host.rest("GET", EXPERIMENTS_ROUTE, None) {
            Ok(HostResponse {
                status: 200,
                body: Some(body),
                ..
            }) => {
                let user = body.get("assignments").map(Val::as_list).unwrap_or(&[]);
                let guild = body
                    .get("guild_experiments")
                    .map(Val::as_list)
                    .unwrap_or(&[]);
                self.state.lock().learn(user, guild);
                host.t("experiments-window-refreshed", &[])
            }
            Ok(r) => host.t(
                "experiments-window-refresh-failed",
                &[("error", &format!("HTTP {}", r.status))],
            ),
            Err(e) => host.t("experiments-window-refresh-failed", &[("error", &e)]),
        };
        self.state.lock().window.note = Some(note);
    }

    fn on_ui(&self, host: &mut dyn Host, ui: UiEvent<'_>) {
        match ui {
            UiEvent::SettingsPageAction { entry: BUTTON } => {
                {
                    let mut st = self.state.lock();
                    st.window.typed = None;
                    st.window.note = None;
                }
                self.show(host);
            }
            UiEvent::ModalField {
                modal: WINDOW,
                field: FIELD,
                value,
            } => self.state.lock().window.typed = Some(value.trim().to_lowercase()),
            UiEvent::ModalAction {
                modal: WINDOW,
                action,
            } => {
                {
                    let mut st = self.state.lock();
                    let typed = st.window.typed.take();
                    let w = &mut st.window;
                    match action {
                        // An empty field sends nothing: Search then shows everything.
                        SEARCH => {
                            w.filter = typed.unwrap_or_default();
                            w.page = 0;
                        }
                        PREVIOUS => w.page = w.page.saturating_sub(1),
                        NEXT => w.page += 1,
                        REFRESH => {}
                        _ => return,
                    }
                }
                if action == REFRESH {
                    self.refresh(host);
                }
                self.show(host);
            }
            UiEvent::ModalClosed { modal: WINDOW, .. } => {
                self.state.lock().window.typed = None;
            }
            _ => {}
        }
    }
}

impl Default for Experiments {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for Experiments {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Dispatch { name } => is_one_of(name, EVENTS),
            EventKind::RestResponse { method, route } => is_experiments_route(method, route),
            EventKind::Ui { name } => matches!(
                *name,
                "settings_page_action" | "modal_field" | "modal_action" | "modal_closed"
            ),
            _ => false,
        }
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        match event {
            Event::Ui(ui) => {
                self.on_ui(host, ui);
                Verdict::Pass
            }
            Event::Dispatch { name, payload, .. } if is_one_of(name, EVENTS) => {
                let Some(d) = payload.get_mut("d") else {
                    return Verdict::Pass;
                };
                let staff = staff_on(host);
                let me = host.self_id();
                if self.state.lock().dispatch(name, d, me, staff) {
                    Verdict::Changed
                } else {
                    Verdict::Pass
                }
            }
            Event::RestResponse {
                method,
                route,
                status: 200,
                body,
            } if is_experiments_route(method, route) => {
                let user = body.get("assignments").map(Val::as_list).unwrap_or(&[]);
                let guild = body
                    .get("guild_experiments")
                    .map(Val::as_list)
                    .unwrap_or(&[]);
                self.state.lock().learn(user, guild);
                Verdict::Pass
            }
            _ => Verdict::Pass,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Args;
    use crate::testutil::{Rec, j};
    use phoecord_plugin_runtime::{Chain, Outcome};

    const READY: &str = r#"{"op":0,"t":"READY","d":{"user":{"id":"5","flags":0},
        "experiments":[[2354, 3, 1, -1, 0, 123, 0, 0],[777, 1, 2, 4, 1, 9, 0, 0],"junk"],
        "guild_experiments":[[111, "2021-03_thing", 7, [[[1,2]]], [], [], null, null, 0],[222, null, 1, [], [], [], null, null, 0]]}}"#;

    fn pair() -> (Chain, Experiments) {
        let p = Experiments::new();
        let probe = Experiments {
            manifest: p.manifest.clone(),
            state: p.state.clone(),
        };
        (Chain::new(vec![Box::new(p)]), probe)
    }

    fn ready(chain: &Chain, h: &mut Rec) -> (Outcome, Val) {
        let mut p = j(READY);
        let out = chain.dispatch(h, "READY", &mut p, &mut Vec::new());
        (out, p)
    }

    fn text(probe: &Experiments, h: &mut Rec, filter: Option<&str>) -> String {
        let args = Args {
            options: filter
                .map(|f| vec![("filter".to_string(), f.to_string())])
                .unwrap_or_default(),
        };
        probe.command().run(h, &args)
    }

    #[test]
    fn collects_assignments_without_touching_the_payload() {
        let (chain, probe) = pair();
        let mut h = Rec::default();
        let (out, p) = ready(&chain, &mut h);
        assert_eq!(out, Outcome::Untouched);
        assert_eq!(p.at(&["d", "user", "flags"]).and_then(Val::as_i64), Some(0));
        let t = text(&probe, &mut h, None);
        assert!(t.contains("2 for you (1 overridden), 2 for servers"), "{t}");
        assert!(t.contains("- user 777: bucket 2, population 1, override 4"));
        assert!(t.contains("- server 2021-03_thing (revision 7, 1 populations)"));
        assert!(t.contains("- server 222"));
        assert!(t.contains("Staff flag: not set."));
        assert!(t.contains("`enableIsStaff` is off"));
        let f = text(&probe, &mut h, Some("2021"));
        assert!(f.contains("2021-03_thing") && !f.contains("user 777"));
    }

    #[test]
    fn staff_rewrite_is_opt_in_and_only_about_yourself() {
        let (chain, probe) = pair();
        let mut h = Rec::default().with("enableIsStaff", Val::Bool(true));
        let (out, p) = ready(&chain, &mut h);
        assert_eq!(out, Outcome::Changed);
        assert_eq!(p.at(&["d", "user", "flags"]).and_then(Val::as_i64), Some(1));
        assert!(text(&probe, &mut h, None).contains("Staff flag: set (by `enableIsStaff`)"));
        // Already staff: nothing to change. Other users: untouched.
        let mut own = j(r#"{"d":{"id":"5","flags":1}}"#);
        assert_eq!(
            chain.dispatch(&mut h, "USER_UPDATE", &mut own, &mut Vec::new()),
            Outcome::Untouched
        );
        let mut mine = j(r#"{"d":{"id":"5","flags":64}}"#);
        assert_eq!(
            chain.dispatch(&mut h, "USER_UPDATE", &mut mine, &mut Vec::new()),
            Outcome::Changed
        );
        assert_eq!(mine.at(&["d", "flags"]).and_then(Val::as_i64), Some(65));
        let mut other = j(r#"{"d":{"id":"6","flags":0}}"#);
        assert_eq!(
            chain.dispatch(&mut h, "USER_UPDATE", &mut other, &mut Vec::new()),
            Outcome::Untouched
        );
    }

    #[test]
    fn rest_experiments_answer_is_read() {
        let (chain, probe) = pair();
        let mut h = Rec::default();
        let mut body = j(r#"{"fingerprint":"1.x","assignments":[[10,1,3,-1,0,5,0,0]],
            "guild_experiments":[{"hash_key":"2022-01_x","revision":2,"populations":[[]]}]}"#);
        let out = chain.rest_response(
            &mut h,
            "GET",
            "/experiments?with_guild_experiments=true",
            200,
            &mut body,
        );
        assert_eq!(out, Outcome::Untouched);
        let t = text(&probe, &mut h, None);
        assert!(t.contains("- user 10: bucket 3"), "{t}");
        assert!(t.contains("- server 2022-01_x (revision 2, 1 populations)"));
        // An error answer or another route is ignored.
        assert!(!probe.wants(&EventKind::RestResponse {
            method: "POST",
            route: "/experiments"
        }));
    }

    #[test]
    fn malformed_payloads_and_off_plugin() {
        let (chain, probe) = pair();
        let mut h = Rec::default().with("enableIsStaff", Val::Bool(true));
        for (n, b) in [
            ("READY", "{}"),
            (
                "READY",
                r#"{"d":{"experiments":"x","guild_experiments":[[],[{}],5],"user":7}}"#,
            ),
            ("USER_UPDATE", r#"{"d":{}}"#),
        ] {
            let mut p = j(b);
            assert_eq!(
                chain.dispatch(&mut h, n, &mut p, &mut Vec::new()),
                Outcome::Untouched
            );
        }
        h.plugins.insert(PLUGIN_ID.into(), false);
        assert!(text(&probe, &mut h, None).contains("is off"));
        assert!(!probe.wants(&EventKind::Dispatch {
            name: "MESSAGE_CREATE"
        }));
    }

    fn ui(p: &Experiments, h: &mut Rec, event: UiEvent<'_>) {
        assert_eq!(p.on_event(h, Event::Ui(event)), Verdict::Pass);
    }

    fn press(p: &Experiments, h: &mut Rec, action: &str) {
        ui(
            p,
            h,
            UiEvent::ModalAction {
                modal: WINDOW,
                action,
            },
        );
    }

    fn open(p: &Experiments, h: &mut Rec) {
        ui(p, h, UiEvent::SettingsPageAction { entry: BUTTON });
    }

    fn texts(m: &Modal) -> Vec<String> {
        m.body
            .iter()
            .filter_map(|i| match i {
                ModalItem::Text(t) | ModalItem::Muted(t) | ModalItem::Alert(t) => Some(t.clone()),
                _ => None,
            })
            .collect()
    }

    fn button_ids(m: &Modal) -> Vec<&str> {
        m.buttons.iter().map(|b| b.id.as_str()).collect()
    }

    fn drawing() -> Rec {
        Rec {
            draws_modals: true,
            ..Rec::default()
        }
    }

    #[test]
    fn button_is_declared_under_home() {
        let p = Experiments::new();
        assert!(
            p.manifest()
                .menu
                .iter()
                .any(|e| e.id == BUTTON && e.menu == MenuKind::SettingsPage)
        );
        for name in [
            "settings_page_action",
            "modal_field",
            "modal_action",
            "modal_closed",
        ] {
            assert!(p.wants(&EventKind::Ui { name }), "{name}");
        }
    }

    #[test]
    fn window_shows_the_warning_counts_and_list() {
        let (chain, probe) = pair();
        let mut h = drawing();
        ready(&chain, &mut h);
        open(&probe, &mut h);
        let m = &h.modals[0];
        assert!(m.check().is_ok());
        assert_eq!(m.title, "Experiments");
        assert!(
            matches!(&m.body[0], ModalItem::Alert(t) if t.starts_with("Experiments are Discord features"))
        );
        let t = texts(m);
        assert!(
            t.contains(&"2 for you (1 overridden), 2 for servers".to_string()),
            "{t:?}"
        );
        assert!(t.contains(&"Staff flag: not set.".to_string()));
        assert!(
            t.contains(&"For you: 2354: bucket 1, population 0".to_string()),
            "{t:?}"
        );
        assert!(t.contains(&"For you: 777: bucket 2, population 1, override 4".to_string()));
        assert!(t.contains(&"For servers: 2021-03_thing: revision 7, populations: 1".to_string()));
        assert!(t.contains(&"For servers: 222: revision 1, populations: 0".to_string()));
        // One page: no paging buttons; nothing about the staff switch while it is off.
        assert_eq!(button_ids(m), [SEARCH, REFRESH, CLOSE]);
        assert!(!t.iter().any(|l| l.contains("riskiest")));
        assert!(
            m.body
                .iter()
                .any(|i| matches!(i, ModalItem::Field { id, .. } if id == FIELD))
        );
        // Looking changes nothing and asks Discord nothing.
        assert!(h.rest_calls.is_empty() && h.sent.is_empty());
    }

    #[test]
    fn staff_switch_is_warned_about_in_the_window() {
        let (chain, probe) = pair();
        let mut h = drawing().with("enableIsStaff", Val::Bool(true));
        ready(&chain, &mut h);
        open(&probe, &mut h);
        let m = &h.modals[0];
        assert!(matches!(&m.body[1], ModalItem::Alert(t) if t.contains("riskiest")));
        assert!(
            texts(m)
                .contains(&"Staff flag: set by PhoeCord (\"Act as Discord staff\").".to_string())
        );
    }

    #[test]
    fn search_filters_and_an_empty_search_clears() {
        let (chain, probe) = pair();
        let mut h = drawing();
        ready(&chain, &mut h);
        open(&probe, &mut h);
        ui(
            &probe,
            &mut h,
            UiEvent::ModalField {
                modal: WINDOW,
                field: FIELD,
                value: " 2021 ",
            },
        );
        press(&probe, &mut h, SEARCH);
        let t = texts(h.modals.last().unwrap());
        assert!(t.contains(&"Filter: 2021".to_string()));
        assert!(t.iter().any(|l| l.contains("2021-03_thing")));
        assert!(!t.iter().any(|l| l.contains("777")));
        // The filter stays for the next opening.
        open(&probe, &mut h);
        assert!(texts(h.modals.last().unwrap()).contains(&"Filter: 2021".to_string()));
        ui(
            &probe,
            &mut h,
            UiEvent::ModalField {
                modal: WINDOW,
                field: FIELD,
                value: "nothing-like-this",
            },
        );
        press(&probe, &mut h, SEARCH);
        assert!(
            texts(h.modals.last().unwrap())
                .contains(&"No experiment matches the filter.".to_string())
        );
        // Search with the field left empty: everything again.
        press(&probe, &mut h, SEARCH);
        let t = texts(h.modals.last().unwrap());
        assert!(!t.iter().any(|l| l.starts_with("Filter:")));
        assert!(t.iter().any(|l| l.contains("777")));
        // Something typed, then the window closed: not used by the next Search.
        ui(
            &probe,
            &mut h,
            UiEvent::ModalField {
                modal: WINDOW,
                field: FIELD,
                value: "777",
            },
        );
        ui(
            &probe,
            &mut h,
            UiEvent::ModalClosed {
                modal: WINDOW,
                reason: phoecord_core::CloseReason::Escape,
            },
        );
        press(&probe, &mut h, SEARCH);
        assert!(
            texts(h.modals.last().unwrap())
                .iter()
                .any(|l| l.contains("2354"))
        );
    }

    #[test]
    fn many_experiments_page_through() {
        let p = Experiments::new();
        let user: Vec<Val> = (0..40)
            .map(|i| Val::List(vec![Val::Int(1000 + i), Val::Int(1), Val::Int(0)]))
            .collect();
        p.state.lock().learn(&user, &[]);
        let mut h = drawing();
        open(&p, &mut h);
        let m = h.modals.last().unwrap();
        assert_eq!(button_ids(m), [SEARCH, PREVIOUS, NEXT, REFRESH, CLOSE]);
        let t = texts(m);
        assert!(t.contains(&"Page 1 of 3".to_string()));
        assert!(t.iter().any(|l| l.starts_with("For you: 1014:")));
        assert!(!t.iter().any(|l| l.starts_with("For you: 1015:")));
        press(&p, &mut h, NEXT);
        press(&p, &mut h, NEXT);
        press(&p, &mut h, NEXT);
        let t = texts(h.modals.last().unwrap());
        assert!(t.contains(&"Page 3 of 3".to_string()), "{t:?}");
        assert!(t.iter().any(|l| l.starts_with("For you: 1039:")));
        press(&p, &mut h, PREVIOUS);
        assert!(texts(h.modals.last().unwrap()).contains(&"Page 2 of 3".to_string()));
        // A Search goes back to the first page.
        press(&p, &mut h, SEARCH);
        assert!(texts(h.modals.last().unwrap()).contains(&"Page 1 of 3".to_string()));
        // Close and other windows' clicks draw nothing.
        let n = h.modals.len();
        press(&p, &mut h, CLOSE);
        ui(
            &p,
            &mut h,
            UiEvent::ModalAction {
                modal: "other",
                action: NEXT,
            },
        );
        assert_eq!(h.modals.len(), n);
    }

    #[test]
    fn refresh_asks_discord_and_says_how_it_went() {
        let p = Experiments::new();
        let mut h = drawing().answer(
            "GET",
            EXPERIMENTS_ROUTE,
            200,
            r#"{"assignments":[[10,1,3,-1,0,5,0,0]],
                "guild_experiments":[{"hash_key":"2022-01_x","revision":2,"populations":[[]]}]}"#,
        );
        open(&p, &mut h);
        assert!(
            texts(&h.modals[0]).contains(
                &"No experiments yet. Press Refresh to ask Discord for them.".to_string()
            )
        );
        press(&p, &mut h, REFRESH);
        assert_eq!(h.rest_calls[0].0, format!("GET {EXPERIMENTS_ROUTE}"));
        let t = texts(h.modals.last().unwrap());
        assert!(t.contains(&"Updated from Discord.".to_string()), "{t:?}");
        assert!(t.contains(&"For you: 10: bucket 3, population 0".to_string()));
        assert!(t.contains(&"For servers: 2022-01_x: revision 2, populations: 1".to_string()));
        // The note is shown once.
        press(&p, &mut h, SEARCH);
        assert!(!texts(h.modals.last().unwrap()).contains(&"Updated from Discord.".to_string()));
        // An error answer keeps what was known.
        let mut h2 = drawing();
        h2.rest_answers = std::mem::take(&mut h.rest_answers);
        h2.rest_answers.clear();
        press(&p, &mut h2, REFRESH);
        let t = texts(h2.modals.last().unwrap());
        assert!(
            t.contains(&"Could not ask Discord: HTTP 404".to_string()),
            "{t:?}"
        );
        assert!(t.iter().any(|l| l.starts_with("For you: 10:")));
    }

    #[test]
    fn without_windows_the_answer_comes_as_a_notification() {
        let (chain, probe) = pair();
        let mut h = Rec::default();
        ready(&chain, &mut h);
        open(&probe, &mut h);
        assert!(h.modals.is_empty());
        let (title, body) = &h.notes[0];
        assert_eq!(title, "Experiments");
        assert!(
            body.contains("2 for you (1 overridden), 2 for servers"),
            "{body}"
        );
    }

    #[test]
    fn window_in_russian() {
        let (chain, probe) = pair();
        let mut h = Rec {
            draws_modals: true,
            lang: "ru",
            ..Rec::default()
        };
        ready(&chain, &mut h);
        open(&probe, &mut h);
        let m = &h.modals[0];
        assert_eq!(m.title, "Эксперименты");
        let t = texts(m);
        assert!(
            t.contains(&"Для вас: 2 (переопределено: 1), для серверов: 2".to_string()),
            "{t:?}"
        );
        assert!(t.contains(&"Для вас: 777: группа 2, популяция 1, переопределение 4".to_string()));
        assert_eq!(m.buttons[0].label, "Найти");
    }
}
