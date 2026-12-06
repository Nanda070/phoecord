//! USRBG: user banners from the USRBG database, so anyone can have a banner without Nitro
//! (Vencord: USRBG, task 3.2.7).
//!
//! Ported from Vencord `src/plugins/usrbg/index.tsx` (GPL-3.0-or-later, Copyright (c) 2023
//! Vendicated and contributors; authors AutumnVN, katlyn, pylix, TheKodeToad). Vencord patches the
//! profile's banner URL in the web client; here the picture URL hook (task 2.3.8,
//! `phoecord-loader` `hooks/cdn.rs`) swaps the URL Phoenix builds for a user's banner, and this
//! plugin tells it which URL through [`PictureOverrides`].
//!
//! **Privacy:** while it is on, PhoeCord downloads the whole USRBG list,
//! `https://usrbg.is-hardly.online/users` (every user with a USRBG banner), through
//! `Host::fetch_with`: when the gateway connects and again every [`REFRESH_MS`] (after
//! [`RETRY_MS`] when it failed). That server sees your IP address and when you connect; it is never
//! told whose profile you open, since the list is matched locally. The pictures themselves are
//! loaded by the client from the list's `endpoint`. Off by default.
//!
//! On the way in, the answer to `GET /users/{id}/profile` (or `@me`) of a user in the list decides
//! the banner. With Vencord's `nitroFirst` (`true`, the default) a user's own Nitro banner wins and
//! the override is removed; otherwise the USRBG picture is set for that user id. A user with no
//! banner of their own gets a stand-in hash ([`STAND_IN`]) in `user.banner` and
//! `user_profile.banner`, so the client asks for a banner at all. That edit is made only while
//! the hook runs in this process ([`PictureOverrides::hooked`], an in-process launch on
//! Phoenix): anywhere else the client would load the stand-in from the Discord CDN and show a
//! broken picture.
//!
//! Settings (`[plugins.usrbg]`): `nitroFirst` (`true`): the Nitro banner when a user has both.
//! Not ported: `voiceBackground` (USRBG banners behind voice chat tiles) needs a hook on Phoenix's
//! voice tile *(2)*. The hook is installed when the client starts, so switching the plugin on
//! takes a restart of the client, as Vencord's patches do. Needs a live Phoenix run (2.5.1),
//! including whether the client accepts the stand-in hash.

use crate::picture_overrides::{PictureOverrides, shared_pictures};
use crate::state::Shared;
use phoecord_core::{
    Event, EventKind, Host, HostResponse, Manifest, Plugin, TIMER_EVENT, Val, Verdict,
};
use std::collections::HashMap;
use std::sync::Arc;

const PLUGIN_ID: &str = "usrbg";
const HOST: &str = "usrbg.is-hardly.online";
/// Vencord's `API_URL`.
pub const API_URL: &str = "https://usrbg.is-hardly.online/users";
/// How often the list is downloaded again.
pub const REFRESH_MS: u64 = 6 * 60 * 60 * 1000;
/// How long after a failed download it is tried again.
pub const RETRY_MS: u64 = 60 * 1000;
const TAG: &str = "refresh";
/// The banner hash given to a user who has none, so the client builds a banner URL for them.
pub const STAND_IN: &str = "phoecord_usrbg";

/// The downloaded list: Vencord's `UsrbgApiReturn`.
#[derive(Debug, Default, PartialEq, Eq)]
struct List {
    endpoint: String,
    bucket: String,
    prefix: String,
    /// User id -> etag.
    users: HashMap<u64, String>,
}

impl List {
    fn parse(body: &Val) -> Option<List> {
        let text = |key: &str| body.str_at(&[key]).map(str::to_string);
        let users = match body.get("users") {
            Some(Val::Map(m)) => m
                .iter()
                .filter_map(|(k, v)| Some((k.as_str()?.parse().ok()?, v.as_str()?.to_string())))
                .collect(),
            _ => return None,
        };
        Some(List {
            endpoint: text("endpoint")?.trim_end_matches('/').to_string(),
            bucket: text("bucket")?,
            prefix: text("prefix").unwrap_or_default(),
            users,
        })
    }

    /// Vencord's `getImageUrl`: `{endpoint}/{bucket}/{prefix}{userId}?{etag}`.
    fn image_url(&self, user: u64) -> Option<String> {
        let etag = self.users.get(&user)?;
        Some(format!(
            "{}/{}/{}{user}?{etag}",
            self.endpoint, self.bucket, self.prefix
        ))
    }
}

#[derive(Default)]
struct State {
    list: Option<List>,
    /// A download is scheduled or running.
    pending: bool,
}

/// The user of `GET /users/{id or @me}/profile`.
fn profile_user(method: &str, route: &str, me: Option<u64>) -> Option<u64> {
    if method != "GET" {
        return None;
    }
    let id = route
        .trim_end_matches('/')
        .strip_prefix("/users/")?
        .strip_suffix("/profile")?;
    if id == "@me" { me } else { id.parse().ok() }
}

/// A banner hash of the user's own: set, and not the stand-in.
fn own_banner(v: Option<&Val>) -> bool {
    v.and_then(Val::as_str)
        .is_some_and(|h| !h.is_empty() && h != STAND_IN)
}

pub struct Usrbg {
    manifest: Manifest,
    pictures: Arc<PictureOverrides>,
    state: Shared<State>,
}

impl Usrbg {
    /// The plugin, filling the overrides the loader's hook reads.
    pub fn new() -> Usrbg {
        Usrbg::with_pictures(shared_pictures())
    }

    /// The plugin, filling `pictures` (tests use their own).
    pub fn with_pictures(pictures: Arc<PictureOverrides>) -> Usrbg {
        Usrbg {
            manifest: {
                let mut m = Manifest::new(
                    PLUGIN_ID,
                    "USRBG",
                    env!("CARGO_PKG_VERSION"),
                    "Displays user banners from USRBG, allowing anyone to get a banner without Nitro",
                );
                m.authors = vec![
                    "AutumnVN".into(),
                    "katlyn".into(),
                    "pylix".into(),
                    "TheKodeToad".into(),
                ];
                m.vencord = Some("USRBG".into());
                m.fetch = vec![HOST.into()];
                m
            },
            pictures,
            state: Shared::default(),
        }
    }

    fn schedule(&self, host: &mut dyn Host, after_ms: u64) {
        let mut st = self.state.lock();
        if !st.pending && host.schedule(after_ms, TAG).is_ok() {
            st.pending = true;
        }
    }

    fn refresh(&self, host: &mut dyn Host) {
        self.state.lock().pending = false;
        let body = match host.fetch_with("GET", API_URL, &[("Accept", "application/json")], None) {
            Ok(HostResponse {
                status: 200..=299,
                body: Some(b),
                ..
            }) => b,
            Ok(HostResponse { status, .. }) => {
                host.log(&format!("usrbg list: HTTP {status}"));
                return self.schedule(host, RETRY_MS);
            }
            Err(e) => {
                host.log(&format!("usrbg list: {e}"));
                return self.schedule(host, RETRY_MS);
            }
        };
        let Some(list) = List::parse(&body) else {
            host.log("usrbg list: not in the expected shape");
            return self.schedule(host, RETRY_MS);
        };
        // A banner set from the previous list follows the new one (a new etag, or gone).
        let mut st = self.state.lock();
        if let Some(old) = &st.list {
            for user in old.users.keys() {
                if self.pictures.banner(*user).is_some() {
                    match list.image_url(*user) {
                        Some(url) => {
                            self.pictures.set_banner(*user, &url);
                        }
                        None => self.pictures.remove_banner(*user),
                    }
                }
            }
        }
        st.list = Some(list);
        drop(st);
        self.schedule(host, REFRESH_MS);
    }

    /// Decides `user`'s banner from their profile; whether `body` was changed.
    fn on_profile(&self, host: &mut dyn Host, user: u64, body: &mut Val) -> bool {
        let url = {
            let st = self.state.lock();
            if st.list.is_none() && !st.pending {
                drop(st);
                // The list never arrived (the plugin was switched on after READY).
                self.schedule(host, 0);
                return false;
            }
            st.list.as_ref().and_then(|l| l.image_url(user))
        };
        let Some(url) = url else {
            return false;
        };
        let has_own = own_banner(body.at(&["user_profile", "banner"]))
            || own_banner(body.at(&["guild_member_profile", "banner"]))
            || own_banner(body.at(&["user", "banner"]));
        let nitro_first = host
            .setting("nitroFirst")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if has_own && nitro_first {
            self.pictures.remove_banner(user);
            return false;
        }
        if !self.pictures.set_banner(user, &url) {
            host.log("usrbg: the list gave a URL that is not https; skipped");
            return false;
        }
        if has_own || !self.pictures.hooked() {
            return false;
        }
        let mut changed = false;
        for part in ["user", "user_profile"] {
            if let Some(obj @ Val::Map(_)) = body.get_mut(part) {
                obj.set("banner", Val::Str(STAND_IN.into()));
                changed = true;
            }
        }
        changed
    }
}

impl Default for Usrbg {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for Usrbg {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Dispatch { name } => *name == "READY" || *name == TIMER_EVENT,
            EventKind::RestResponse { method, route } => {
                *method == "GET" && route.starts_with("/users/") && route.ends_with("/profile")
            }
            _ => false,
        }
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        match event {
            Event::Dispatch { name: "READY", .. } => {
                if self.state.lock().list.is_none() {
                    self.schedule(host, 0);
                }
                Verdict::Pass
            }
            Event::Dispatch {
                name: TIMER_EVENT,
                payload,
                ..
            } => {
                let tag = payload
                    .str_at(&["d", "tag"])
                    .or_else(|| payload.str_at(&["tag"]));
                if tag == Some(TAG) {
                    self.refresh(host);
                }
                Verdict::Pass
            }
            Event::RestResponse {
                method,
                route,
                status: 200..=299,
                body,
            } => {
                let Some(user) = profile_user(method, route, host.self_id()) else {
                    return Verdict::Pass;
                };
                if matches!(body, Val::Map(_)) && self.on_profile(host, user, body) {
                    Verdict::Changed
                } else {
                    Verdict::Pass
                }
            }
            _ => Verdict::Pass,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Rec, j};

    const LIST: &str = r#"{"endpoint":"https://cdn.usrbg.example/","bucket":"usrbg","prefix":"v2/",
        "users":{"5":"etag5","6":"etag6","x":"bad"}}"#;

    fn ev(p: &Usrbg, h: &mut Rec, t: &str, frame: &str) {
        let mut f = j(frame);
        p.on_event(
            h,
            Event::Dispatch {
                name: t,
                payload: &mut f,
                extra: &mut Vec::new(),
            },
        );
    }

    fn timer(p: &Usrbg, h: &mut Rec) {
        ev(
            p,
            h,
            TIMER_EVENT,
            &Rec::timer_frame(TAG).to_json().to_string(),
        );
    }

    fn profile(p: &Usrbg, h: &mut Rec, route: &str, body: &str) -> (Verdict, Val) {
        let mut b = j(body);
        let v = p.on_event(
            h,
            Event::RestResponse {
                method: "GET",
                route,
                status: 200,
                body: &mut b,
            },
        );
        (v, b)
    }

    fn loaded(hooked: bool) -> (Usrbg, Rec, Arc<PictureOverrides>) {
        let pictures = Arc::new(PictureOverrides::default());
        if hooked {
            pictures.mark_hooked();
        }
        let p = Usrbg::with_pictures(pictures.clone());
        let mut h = Rec::default().answer_fetch("GET", API_URL, 200, LIST);
        h.self_id = Some(6);
        ev(&p, &mut h, "READY", r#"{"op":0,"t":"READY","d":{}}"#);
        assert_eq!(h.scheduled, vec![(0, TAG.to_string())]);
        timer(&p, &mut h);
        assert_eq!(h.fetch_calls.len(), 1);
        assert_eq!(h.scheduled[1], (REFRESH_MS, TAG.to_string()));
        (p, h, pictures)
    }

    const URL5: &str = "https://cdn.usrbg.example/usrbg/v2/5?etag5";

    #[test]
    fn a_user_without_a_banner_gets_the_usrbg_one() {
        let (p, mut h, pictures) = loaded(true);
        let (v, b) = profile(
            &p,
            &mut h,
            "/users/5/profile",
            r#"{"user":{"id":"5","banner":null},"user_profile":{"banner":null}}"#,
        );
        assert_eq!(v, Verdict::Changed);
        assert_eq!(b.str_at(&["user", "banner"]), Some(STAND_IN));
        assert_eq!(b.str_at(&["user_profile", "banner"]), Some(STAND_IN));
        assert_eq!(pictures.banner(5).as_deref(), Some(URL5));
        // @me is the signed-in user; nobody outside the list is touched.
        profile(&p, &mut h, "/users/@me/profile", r#"{"user":{"id":"6"}}"#);
        assert!(pictures.banner(6).is_some());
        let (v, _) = profile(&p, &mut h, "/users/7/profile", r#"{"user":{"id":"7"}}"#);
        assert_eq!(v, Verdict::Pass);
        assert_eq!(pictures.banner(7), None);
    }

    #[test]
    fn nitro_first_decides_between_two_banners() {
        let (p, mut h, pictures) = loaded(true);
        let own = r#"{"user":{"id":"5","banner":"a_nitro"},"user_profile":{"banner":"a_nitro"}}"#;
        // Default: the Nitro banner stays, and an earlier override goes.
        assert!(pictures.set_banner(5, URL5));
        let (v, b) = profile(&p, &mut h, "/users/5/profile", own);
        assert_eq!(v, Verdict::Pass);
        assert_eq!(b.str_at(&["user", "banner"]), Some("a_nitro"));
        assert_eq!(pictures.banner(5), None);
        // nitroFirst = false: the USRBG picture replaces it, the client's hash is kept.
        h.settings.insert("nitroFirst".into(), Val::Bool(false));
        let (v, b) = profile(&p, &mut h, "/users/5/profile", own);
        assert_eq!(v, Verdict::Pass);
        assert_eq!(b.str_at(&["user_profile", "banner"]), Some("a_nitro"));
        assert_eq!(pictures.banner(5).as_deref(), Some(URL5));
    }

    #[test]
    fn without_the_hook_the_profile_is_left_alone() {
        let (p, mut h, pictures) = loaded(false);
        let (v, b) = profile(&p, &mut h, "/users/5/profile", r#"{"user":{"id":"5"}}"#);
        assert_eq!(v, Verdict::Pass);
        assert_eq!(b.str_at(&["user", "banner"]), None);
        assert_eq!(pictures.banner(5).as_deref(), Some(URL5));
    }

    #[test]
    fn a_refresh_follows_the_new_list() {
        let (p, mut h, pictures) = loaded(true);
        profile(&p, &mut h, "/users/5/profile", r#"{"user":{"id":"5"}}"#);
        profile(&p, &mut h, "/users/6/profile", r#"{"user":{"id":"6"}}"#);
        h = h.answer_fetch(
            "GET",
            API_URL,
            200,
            r#"{"endpoint":"https://cdn.usrbg.example","bucket":"usrbg","prefix":"v2/","users":{"5":"new"}}"#,
        );
        timer(&p, &mut h);
        assert_eq!(
            pictures.banner(5).as_deref(),
            Some("https://cdn.usrbg.example/usrbg/v2/5?new")
        );
        assert_eq!(pictures.banner(6), None);
    }

    #[test]
    fn failures_retry_and_a_late_switch_on_fetches() {
        let pictures = Arc::new(PictureOverrides::default());
        let p = Usrbg::with_pictures(pictures.clone());
        let mut h = Rec::default();
        let (v, _) = profile(&p, &mut h, "/users/5/profile", r#"{"user":{"id":"5"}}"#);
        assert_eq!(v, Verdict::Pass);
        assert_eq!(h.scheduled, vec![(0, TAG.to_string())]);
        timer(&p, &mut h);
        assert_eq!(h.scheduled[1], (RETRY_MS, TAG.to_string()));
        // Only one timer at a time.
        profile(&p, &mut h, "/users/5/profile", r#"{"user":{"id":"5"}}"#);
        assert_eq!(h.scheduled.len(), 2);
        // A list in another shape is a failure too.
        let mut h = Rec::default().answer_fetch("GET", API_URL, 200, r#"{"users":[]}"#);
        let p = Usrbg::with_pictures(pictures.clone());
        ev(&p, &mut h, "READY", r#"{"op":0,"t":"READY","d":{}}"#);
        timer(&p, &mut h);
        assert_eq!(h.scheduled[1], (RETRY_MS, TAG.to_string()));
        assert!(pictures.is_empty());
    }

    #[test]
    fn helpers() {
        let list = List::parse(&j(LIST)).unwrap();
        assert_eq!(list.users.len(), 2, "a key that is no user id is skipped");
        assert_eq!(list.image_url(5).as_deref(), Some(URL5));
        assert_eq!(list.image_url(7), None);
        assert_eq!(profile_user("GET", "/users/@me/profile", None), None);
        assert_eq!(profile_user("GET", "/users/5/profile", None), Some(5));
        assert_eq!(profile_user("PATCH", "/users/5/profile", None), None);
        assert_eq!(profile_user("GET", "/users/5/notes", None), None);
        assert!(!own_banner(Some(&Val::Str(STAND_IN.into()))));
        assert!(!own_banner(Some(&Val::Null)));
        assert!(own_banner(Some(&Val::Str("abc".into()))));
    }
}
