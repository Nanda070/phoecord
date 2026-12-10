//! ValidUser: fix mentions of users the client does not know ("@unknown-user").
//!
//! Ported from Vencord `src/plugins/validUser/index.tsx` (GPL-3.0-or-later, Copyright (c) 2022
//! Vendicated and contributors; authors Ven, Dolfies). Vencord waits until you hover an unknown
//! mention and then fetches the user and feeds the client's user store. Here the proxy does it before
//! the client renders: when a message (a new one, an edit, or a page of history) mentions `<@id>` in
//! its text, an embed or a component and that user is not in the message's `mentions` list, the
//! plugin adds the user object to `mentions`, which is where the client reads mention names from.
//!
//! The user object comes from what already passed by (authors, mentions, member events) or else from
//! `GET /users/{id}/profile` through `Host::rest`. The profile route, as Sunbird's
//! `plugins/valid-user/src/lib.rs` (sunbird-tools/sunbird @ d4ea59d, EUPL-1.2) does it: Discord
//! answers `GET /users/{id}` with 403 to user accounts. As there, your own id is never added (a name
//! in an embed would become a ping).
//!
//! Limits: at most `max_per_message` lookups per message (default 3), at most `max_per_minute`
//! lookups in total (default 20); the host allows 5 Discord calls per 5 s per plugin, and the
//! first refusal ends the lookups of that message. Users Discord says do not exist are remembered
//! and not asked again. Only ids, names and avatar hashes are kept, bounded to 5000 users.
//!
//! Switching it on: `[plugins.valid_user] enabled = true`, or `/phoecord toggle valid_user`.
//!
//! Not ported: the hover trigger, the fake profile badges and the profile fetch-failure dispatch
//! (they only exist for the client's user popout, Phase 2).

use crate::state::{Shared, dispatch_data, dispatch_data_mut, is_one_of};
use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Val, Verdict};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

const DEFAULT_PER_MESSAGE: i64 = 3;
const DEFAULT_PER_MINUTE: i64 = 20;
const MAX_IDS_PER_MESSAGE: usize = 20;
const CACHE_CAP: usize = 5000;
/// Dispatches whose user objects are worth keeping.
const USER_EVENTS: &[&str] = &[
    "READY",
    "GUILD_MEMBER_ADD",
    "GUILD_MEMBER_UPDATE",
    "GUILD_MEMBERS_CHUNK",
    "PRESENCE_UPDATE",
    "TYPING_START",
    "VOICE_STATE_UPDATE",
    "RELATIONSHIP_ADD",
];
/// Fields of a user object worth keeping; everything else (email, flags of the account…) is dropped.
const USER_FIELDS: &[&str] = &[
    "id",
    "username",
    "discriminator",
    "global_name",
    "avatar",
    "bot",
    "public_flags",
    "avatar_decoration_data",
];

/// A fixed one-minute window of allowed lookups.
#[derive(Default)]
struct Budget {
    start: Option<Instant>,
    used: i64,
}

impl Budget {
    fn take(&mut self, per_minute: i64) -> bool {
        let now = Instant::now();
        if self
            .start
            .is_none_or(|s| now.duration_since(s) >= Duration::from_secs(60))
        {
            self.start = Some(now);
            self.used = 0;
        }
        if self.used >= per_minute {
            return false;
        }
        self.used += 1;
        true
    }
}

#[derive(Default)]
struct State {
    users: HashMap<u64, Val>,
    order: VecDeque<u64>,
    missing: HashSet<u64>,
    budget: Budget,
}

impl State {
    fn remember(&mut self, id: u64, user: Val) {
        self.missing.remove(&id);
        if self.users.insert(id, user).is_none() {
            self.order.push_back(id);
            while self.order.len() > CACHE_CAP {
                if let Some(old) = self.order.pop_front() {
                    self.users.remove(&old);
                }
            }
        }
    }

    /// Keeps a user object that has a name (a presence often carries the id only).
    fn learn(&mut self, user: Option<&Val>) {
        let Some(user) = user.filter(|u| u.str_at(&["username"]).is_some()) else {
            return;
        };
        if let (Some(id), Some(slim)) = (user.id_at(&["id"]), slim(user)) {
            self.remember(id, slim);
        }
    }

    fn learn_message(&mut self, msg: &Val) {
        self.learn(msg.get("author"));
        self.learn(msg.at(&["referenced_message", "author"]));
        for u in msg.get("mentions").map(Val::as_list).unwrap_or(&[]) {
            self.learn(Some(u));
        }
    }

    fn observe(&mut self, d: &Val) {
        self.learn(d.get("user"));
        self.learn(d.at(&["member", "user"]));
        for key in ["users", "relationships", "members"] {
            for item in d.get(key).map(Val::as_list).unwrap_or(&[]) {
                self.learn(item.get("user").or(Some(item)));
            }
        }
    }
}

pub struct ValidUser {
    manifest: Manifest,
    state: Shared<State>,
}

impl ValidUser {
    pub fn new() -> ValidUser {
        ValidUser {
            manifest: {
                let mut m = Manifest::new(
                    "valid_user",
                    "ValidUser",
                    env!("CARGO_PKG_VERSION"),
                    "Fix mentions of unknown users showing as @unknown-user",
                );
                m.authors = vec!["Cheterin Group".into()];
                m.vencord = Some("ValidUser".into());
                m
            },
            state: Shared::default(),
        }
    }
}

impl Default for ValidUser {
    fn default() -> Self {
        Self::new()
    }
}

/// `GET /channels/{id}/messages` (a page of history).
fn is_history(method: &str, route: &str) -> bool {
    let path = route.split('?').next().unwrap_or("");
    let seg: Vec<&str> = path.trim_matches('/').split('/').collect();
    method == "GET" && matches!(seg.as_slice(), ["channels", _, "messages"])
}

fn is_message_event(name: &str) -> bool {
    matches!(name, "MESSAGE_CREATE" | "MESSAGE_UPDATE")
}

/// Ids in `<@id>` and `<@!id>`; role mentions (`<@&id>`) do not count.
fn mention_ids(content: &str) -> Vec<u64> {
    let mut out = Vec::new();
    let mut rest = content;
    while let Some(i) = rest.find("<@") {
        rest = &rest[i + 2..];
        let r = rest.strip_prefix('!').unwrap_or(rest);
        let digits = r.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0
            && r[digits..].starts_with('>')
            && let Ok(id) = r[..digits].parse::<u64>()
            && !out.contains(&id)
        {
            out.push(id);
            if out.len() >= MAX_IDS_PER_MESSAGE {
                break;
            }
        }
    }
    out
}

/// Every text of a message that the client renders mentions in: the content, embed titles,
/// descriptions, field names and values, and the text of components (to the depth Discord allows), joined by spaces.
fn mention_text(msg: &Val) -> String {
    fn components(list: Option<&Val>, depth: u8, out: &mut String) {
        for c in list.map(Val::as_list).unwrap_or(&[]) {
            push(c.str_at(&["content"]), out);
            if depth < 4 {
                components(c.get("components"), depth + 1, out);
            }
        }
    }
    fn push(text: Option<&str>, out: &mut String) {
        if let Some(t) = text.filter(|t| t.contains("<@")) {
            out.push_str(t);
            out.push(' ');
        }
    }
    let mut out = String::new();
    push(msg.str_at(&["content"]), &mut out);
    for embed in msg.get("embeds").map(Val::as_list).unwrap_or(&[]) {
        push(embed.str_at(&["title"]), &mut out);
        push(embed.str_at(&["description"]), &mut out);
        for field in embed.get("fields").map(Val::as_list).unwrap_or(&[]) {
            push(field.str_at(&["name"]), &mut out);
            push(field.str_at(&["value"]), &mut out);
        }
    }
    components(msg.get("components"), 0, &mut out);
    out
}

/// A copy of a user object with only [`USER_FIELDS`].
fn slim(user: &Val) -> Option<Val> {
    user.id_at(&["id"])?;
    let mut out = Val::map();
    for f in USER_FIELDS {
        if let Some(v) = user.get(f) {
            out.set(f, v.clone());
        }
    }
    Some(out)
}

fn limit(host: &dyn Host, key: &str, default: i64) -> i64 {
    host.setting(key)
        .and_then(|v| v.as_i64())
        .filter(|n| *n >= 0)
        .unwrap_or(default)
}

/// Adds the missing mentioned users to `msg["mentions"]`. `true` if the message changed.
fn fix_message(host: &mut dyn Host, st: &mut State, msg: &mut Val) -> bool {
    let wanted = mention_ids(&mention_text(msg));
    st.learn_message(msg);
    if wanted.is_empty() {
        return false;
    }
    let listed: HashSet<u64> = msg
        .get("mentions")
        .map(Val::as_list)
        .unwrap_or(&[])
        .iter()
        .filter_map(|u| u.id_at(&["id"]))
        .collect();
    let per_message = limit(host, "max_per_message", DEFAULT_PER_MESSAGE);
    let per_minute = limit(host, "max_per_minute", DEFAULT_PER_MINUTE);
    let me = host.self_id();
    let mut lookups = 0;
    let mut add = Vec::new();
    for id in wanted {
        if listed.contains(&id) || me == Some(id) {
            continue;
        }
        // Added even when seen before: the client may not have stored that user.
        if let Some(u) = st.users.get(&id) {
            add.push(u.clone());
            continue;
        }
        if st.missing.contains(&id) {
            continue;
        }
        if lookups >= per_message || !st.budget.take(per_minute) {
            break;
        }
        lookups += 1;
        let route =
            format!("/users/{id}/profile?with_mutual_guilds=false&with_mutual_friends=false");
        match host.rest("GET", &route, None) {
            Ok(r) if r.status == 200 => {
                let user = r.body.as_ref().and_then(|b| b.get("user"));
                if let Some(u) = user.and_then(slim) {
                    // The id only, no name: the live check reads this line.
                    host.log(&format!("looked up unknown user {id}"));
                    st.remember(id, u.clone());
                    add.push(u);
                }
            }
            Ok(r) if r.status == 404 || r.status == 403 => {
                host.log(&format!("user {id} not available: status {}", r.status));
                if st.missing.len() >= CACHE_CAP {
                    st.missing.clear();
                }
                st.missing.insert(id);
            }
            // 429, 5xx or our own limiter: try again on a later message.
            Ok(r) => {
                host.log(&format!("lookup of user {id} skipped: status {}", r.status));
                break;
            }
            Err(e) => {
                host.log(&format!("lookup of user {id} skipped: {e}"));
                break;
            }
        }
    }
    let changed = !add.is_empty();
    if changed {
        if let Some(list) = msg.get_mut("mentions").and_then(Val::as_list_mut) {
            list.extend(add);
        } else {
            msg.set("mentions", Val::List(add));
        }
    }
    changed
}

impl Plugin for ValidUser {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Dispatch { name } => is_message_event(name) || is_one_of(name, USER_EVENTS),
            EventKind::RestResponse { method, route } => is_history(method, route),
            _ => false,
        }
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        match event {
            Event::Dispatch { name, payload, .. } if is_message_event(name) => {
                let mut st = self.state.lock();
                if fix_message(host, &mut st, dispatch_data_mut(payload)) {
                    Verdict::Changed
                } else {
                    Verdict::Pass
                }
            }
            Event::Dispatch { name, payload, .. } if is_one_of(name, USER_EVENTS) => {
                self.state.lock().observe(dispatch_data(payload));
                Verdict::Pass
            }
            Event::RestResponse {
                method,
                route,
                status: 200,
                body,
            } if is_history(method, route) => {
                let Some(list) = body.as_list_mut() else {
                    return Verdict::Pass;
                };
                let mut st = self.state.lock();
                // Authors first: a message often mentions someone who wrote on the same page.
                for msg in list.iter() {
                    st.learn_message(msg);
                }
                let mut changed = false;
                for msg in list.iter_mut() {
                    changed |= fix_message(host, &mut st, msg);
                }
                if changed {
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

    fn dispatch(p: &ValidUser, h: &mut Rec, name: &str, payload: &mut Val) -> Verdict {
        let mut extra = Vec::new();
        p.on_event(
            h,
            Event::Dispatch {
                name,
                payload,
                extra: &mut extra,
            },
        )
    }

    const PROFILE: &str = r#"{"user":{"id":"55","username":"zed","global_name":"Zed","avatar":"abc","email":"secret@x"}}"#;
    const ROUTE: &str = "/users/55/profile?with_mutual_guilds=false&with_mutual_friends=false";

    #[test]
    fn mentions_in_embeds_and_components_are_looked_up() {
        let p = ValidUser::new();
        let mut h = Rec::default().answer("GET", ROUTE, 200, PROFILE);
        for body in [
            r#"{"d":{"content":"","embeds":[{"description":"joined <@55>"}]}}"#,
            r#"{"d":{"content":"","embeds":[{"fields":[{"name":"who","value":"<@!55>"}]}]}}"#,
            r#"{"d":{"content":"","components":[{"type":17,"components":[{"type":10,"content":"hi <@55>"}]}]}}"#,
        ] {
            let mut msg = j(body);
            assert_eq!(
                dispatch(&p, &mut h, "MESSAGE_CREATE", &mut msg),
                Verdict::Changed,
                "{body}"
            );
            let d = msg.get("d").unwrap();
            assert_eq!(d.get("mentions").unwrap().as_list().len(), 1);
        }
    }

    #[test]
    fn parses_user_mentions_only() {
        assert_eq!(
            mention_ids("hi <@12> and <@!34> <@&56> <@x> <@78 <@12>"),
            [12, 34]
        );
    }

    #[test]
    fn unknown_mention_is_looked_up_and_added() {
        let p = ValidUser::new();
        let mut h = Rec::default().answer("GET", ROUTE, 200, PROFILE);
        let mut msg = j(
            r#"{"id":"1","content":"hello <@55>","mentions":[],"author":{"id":"9","username":"a"}}"#,
        );
        assert_eq!(
            dispatch(&p, &mut h, "MESSAGE_CREATE", &mut msg),
            Verdict::Changed
        );
        let m = &msg.get("mentions").unwrap().as_list()[0];
        assert_eq!(m.str_at(&["username"]), Some("zed"));
        assert!(m.get("email").is_none(), "only safe fields are copied");
        // Asked once, and the second message uses the cache.
        let mut again = j(r#"{"id":"2","content":"<@55> again","mentions":[]}"#);
        assert_eq!(
            dispatch(&p, &mut h, "MESSAGE_CREATE", &mut again),
            Verdict::Changed
        );
        assert_eq!(h.rest_calls.len(), 1);
    }

    #[test]
    fn unknown_mention_is_added_in_a_real_gateway_frame() {
        use phoecord_plugin_runtime::{Chain, Outcome};
        let chain = Chain::new(vec![Box::new(ValidUser::new())]);
        let mut h = Rec::default().answer("GET", ROUTE, 200, PROFILE);
        let mut frame = j(
            r#"{"op":0,"t":"MESSAGE_CREATE","s":1,"d":{"id":"1","content":"hello <@55>","mentions":[],
               "author":{"id":"9","username":"a"}}}"#,
        );
        let out = chain.dispatch(&mut h, "MESSAGE_CREATE", &mut frame, &mut Vec::new());
        assert_eq!(out, Outcome::Changed);
        let m = &frame.at(&["d", "mentions"]).unwrap().as_list()[0];
        assert_eq!(m.str_at(&["username"]), Some("zed"));
    }

    /// The recorded Phoenix frame (`tests/fixtures`, scrubbed), with a mention put into its
    /// embed as a webhook's would be: not in the content, not in `mentions`.
    #[test]
    fn a_recorded_frame_with_an_unknown_mention_in_its_embed_is_fixed() {
        use phoecord_plugin_runtime::{Chain, Outcome};
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/phoenix/MESSAGE_CREATE.json"
        );
        let mut frame = j(&std::fs::read_to_string(path).unwrap());
        let d = frame.get_mut("d").unwrap();
        let embeds = d.get_mut("embeds").and_then(Val::as_list_mut).unwrap();
        embeds[0].set("description", Val::Str("joined <@55>".into()));
        let chain = Chain::new(vec![Box::new(ValidUser::new())]);
        let mut h = Rec::default().answer("GET", ROUTE, 200, PROFILE);
        let out = chain.dispatch(&mut h, "MESSAGE_CREATE", &mut frame, &mut Vec::new());
        assert_eq!(out, Outcome::Changed);
        let mentions = frame.at(&["d", "mentions"]).unwrap().as_list();
        assert_eq!(mentions.len(), 1);
        assert_eq!(mentions[0].str_at(&["username"]), Some("zed"));
        assert_eq!(h.logs, ["looked up unknown user 55"]);
        assert_eq!(h.rest_calls.len(), 1);
    }

    #[test]
    fn users_seen_in_a_real_gateway_frame_are_added_without_a_lookup() {
        use phoecord_plugin_runtime::{Chain, Outcome};
        let chain = Chain::new(vec![Box::new(ValidUser::new())]);
        let mut h = Rec::default();
        let mut presence = j(
            r#"{"op":0,"t":"GUILD_MEMBER_ADD","s":1,"d":{"guild_id":"3","user":{"id":"55","username":"zed"}}}"#,
        );
        chain.dispatch(&mut h, "GUILD_MEMBER_ADD", &mut presence, &mut Vec::new());
        let mut msg = j(r#"{"op":0,"t":"MESSAGE_CREATE","s":2,"d":{"content":"<@55>"}}"#);
        let out = chain.dispatch(&mut h, "MESSAGE_CREATE", &mut msg, &mut Vec::new());
        assert_eq!(out, Outcome::Changed);
        let m = &msg.at(&["d", "mentions"]).unwrap().as_list()[0];
        assert_eq!(m.str_at(&["username"]), Some("zed"));
        assert!(h.rest_calls.is_empty());
    }

    #[test]
    fn listed_and_seen_users_cost_no_lookup() {
        let p = ValidUser::new();
        let mut h = Rec::default();
        let mut known = j(r#"{"content":"<@5>","mentions":[{"id":"5","username":"e"}]}"#);
        assert_eq!(
            dispatch(&p, &mut h, "MESSAGE_CREATE", &mut known),
            Verdict::Pass
        );
        // User 5 is now known from that mentions list.
        let mut later = j(r#"{"content":"<@5>"}"#);
        assert_eq!(
            dispatch(&p, &mut h, "MESSAGE_UPDATE", &mut later),
            Verdict::Changed
        );
        assert!(h.rest_calls.is_empty());
    }

    #[test]
    fn failed_lookups_are_remembered_and_budgeted() {
        let p = ValidUser::new();
        let mut h = Rec::default()
            .answer(
                "GET",
                "/users/7/profile?with_mutual_guilds=false&with_mutual_friends=false",
                404,
                "{}",
            )
            .with("max_per_message", Val::Int(1));
        let mut m = j(r#"{"content":"<@7> <@8> <@9>"}"#);
        assert_eq!(
            dispatch(&p, &mut h, "MESSAGE_CREATE", &mut m),
            Verdict::Pass
        );
        assert_eq!(h.rest_calls.len(), 1, "max_per_message");
        let mut m = j(r#"{"content":"<@7>"}"#);
        dispatch(&p, &mut h, "MESSAGE_CREATE", &mut m);
        assert_eq!(h.rest_calls.len(), 1, "404 is not asked again");
    }

    /// The join log of the live report: a bot's embed in loaded history.
    #[test]
    fn a_join_log_embed_in_history_is_fixed_and_yourself_is_never_added() {
        let p = ValidUser::new();
        let mut h = Rec::default().answer("GET", ROUTE, 200, PROFILE);
        h.self_id = Some(9);
        let mut body = j(
            r#"[{"content":"","author":{"id":"2","username":"log","bot":true},"mentions":[],
                "embeds":[{"description":"member <@55> (zed) joined, hi <@9>"}]}]"#,
        );
        let v = p.on_event(
            &mut h,
            Event::RestResponse {
                method: "GET",
                route: "/channels/3/messages",
                status: 200,
                body: &mut body,
            },
        );
        assert_eq!(v, Verdict::Changed);
        let mentions = body.as_list()[0].get("mentions").unwrap().as_list();
        assert_eq!(mentions.len(), 1);
        assert_eq!(mentions[0].str_at(&["id"]), Some("55"));
        assert_eq!(h.rest_calls.len(), 1);
    }

    #[test]
    fn history_pages_are_fixed_and_junk_does_not_panic() {
        let p = ValidUser::new();
        let mut h = Rec::default().answer("GET", ROUTE, 200, PROFILE);
        let mut body = j(r#"[{"content":"x <@55>"},{"content":null},"junk",{"mentions":3}]"#);
        let v = p.on_event(
            &mut h,
            Event::RestResponse {
                method: "GET",
                route: "/channels/3/messages?limit=50",
                status: 200,
                body: &mut body,
            },
        );
        assert_eq!(v, Verdict::Changed);
        assert_eq!(
            body.as_list()[0].get("mentions").unwrap().as_list().len(),
            1
        );
        let mut bad = j(r#"{"not":"a list"}"#);
        let v = p.on_event(
            &mut h,
            Event::RestResponse {
                method: "GET",
                route: "/channels/3/messages",
                status: 200,
                body: &mut bad,
            },
        );
        assert_eq!(v, Verdict::Pass);
    }
}
