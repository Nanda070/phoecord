//! Questify: tells you of new and finished quests, and hides the ones you do not want.
//!
//! Ported from Sunbird's `questify` plugin (github.com/sunbird-tools/sunbird, EUPL-1.2; author
//! Glitxh, based on Equicord's Questify by Etorix). It reads the answer of `GET /quests/@me` the
//! client loads for its quests page; nothing is fetched. Quests are only announced and left out
//! of that page, never completed (that is `quest_master`).
//!
//! `[plugins.questify]`, off by default: `notify` (true), a desktop notification when a quest
//! shows up or is ready to claim; `hide` (`none`, `claimed` or `all`), what to leave off the
//! quests page. The quests already told are kept per account.

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Val, Verdict};

const PLUGIN_ID: &str = "questify";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hide {
    None,
    Claimed,
    All,
}

impl Hide {
    fn read(host: &dyn Host) -> Hide {
        match host.setting("hide").as_ref().and_then(Val::as_str) {
            Some("claimed") => Hide::Claimed,
            Some("all") => Hide::All,
            _ => Hide::None,
        }
    }
}

/// The quests list, `GET /users/@me/quests` or `GET /quests/@me`, not their sub-resources.
fn is_list(method: &str, route: &str) -> bool {
    let path = route.split('?').next().unwrap_or_default();
    method == "GET"
        && matches!(
            path.trim_end_matches('/'),
            "/quests/@me" | "/users/@me/quests"
        )
}

fn text<'a>(quest: &'a Val, path: &[&str]) -> Option<&'a str> {
    quest.str_at(path).filter(|t| !t.is_empty())
}

/// A field named in the client's camel case or the API's snake case.
fn field<'a>(v: &'a Val, camel: &str, snake: &str) -> Option<&'a Val> {
    v.get(snake).or_else(|| v.get(camel))
}

/// The names of a quest's rewards.
fn rewards(quest: &Val) -> String {
    quest
        .get("config")
        .and_then(|c| field(c, "rewardsConfig", "rewards_config"))
        .and_then(|r| r.get("rewards"))
        .map(Val::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(|r| r.str_at(&["messages", "name"]))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A quest to announce: its name and rewards.
type Entry = (String, String);

/// What to say and what to remember from one list, given the ids remembered before. `None`
/// for an empty list, which would forget every quest and announce them all next time.
struct Told {
    new: Vec<Entry>,
    ready: Vec<Entry>,
    seen: Vec<String>,
    done: Vec<String>,
}

fn compare(quests: &[Val], seen: &[String], done: &[String]) -> Option<Told> {
    if quests.is_empty() {
        return None;
    }
    let mut out = Told {
        new: Vec::new(),
        ready: Vec::new(),
        seen: Vec::new(),
        done: Vec::new(),
    };
    for quest in quests {
        let Some(id) = text(quest, &["id"]).map(str::to_string) else {
            continue;
        };
        let status = field(quest, "userStatus", "user_status");
        let has = |camel: &str, snake: &str| {
            status
                .and_then(|s| field(s, camel, snake))
                .and_then(Val::as_str)
                .is_some_and(|t| !t.is_empty())
        };
        let completed = has("completedAt", "completed_at");
        let unseen = !seen.contains(&id);
        let finished = completed && !done.contains(&id);
        out.seen.push(id.clone());
        if completed {
            out.done.push(id.clone());
        }
        if has("claimedAt", "claimed_at") || !(unseen || finished) {
            continue;
        }
        let name = quest
            .get("config")
            .and_then(|c| c.get("messages"))
            .and_then(|m| field(m, "questName", "quest_name"))
            .and_then(Val::as_str)
            .map_or_else(|| id.clone(), str::to_string);
        let entry = (name, rewards(quest));
        if finished {
            out.ready.push(entry);
        } else {
            out.new.push(entry);
        }
    }
    Some(out)
}

/// One notification for a whole list.
fn banner(host: &mut dyn Host, new: &[Entry], ready: &[Entry]) {
    let count = |n: usize| n.to_string();
    let (n, r) = (count(new.len()), count(ready.len()));
    let title = match (new.len(), ready.len()) {
        (0, 0) => return,
        (1, 0) => host.t("questify-new", &[]),
        (_, 0) => host.t("questify-new-many", &[("count", &n)]),
        (0, 1) => host.t("questify-ready", &[]),
        (0, _) => host.t("questify-ready-many", &[("count", &r)]),
        _ => host.t("questify-both", &[("new", &n), ("ready", &r)]),
    };
    let all: Vec<&Entry> = new.iter().chain(ready).collect();
    let body = match all.as_slice() {
        [(name, reward)] if !reward.is_empty() => format!("{name}: {reward}"),
        many => many
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
    };
    host.notify(&title, &body);
}

fn ids(host: &dyn Host, key: &str) -> Option<Vec<String>> {
    host.kv_get(key).map(|v| {
        v.as_list()
            .iter()
            .filter_map(Val::as_str)
            .map(str::to_string)
            .collect()
    })
}

fn list_of(ids: &[String]) -> Val {
    Val::List(ids.iter().map(|id| Val::Str(id.clone())).collect())
}

fn announce(host: &mut dyn Host, quests: &[Val]) {
    let me = host.self_id().unwrap_or(0);
    let (seen_key, done_key) = (format!("seen:{me}"), format!("done:{me}"));
    let seen = ids(host, &seen_key);
    // The first list of an account is only remembered: everything in it is old.
    let first = seen.is_none();
    let done = ids(host, &done_key).unwrap_or_default();
    let Some(told) = compare(quests, &seen.unwrap_or_default(), &done) else {
        return;
    };
    host.kv_set(&seen_key, list_of(&told.seen));
    host.kv_set(&done_key, list_of(&told.done));
    if !first
        && host
            .setting("notify")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    {
        banner(host, &told.new, &told.ready);
    }
}

/// Leaves the quests `hide` names out of the list; whether anything changed.
fn hide(quests: &mut Vec<Val>, hide: Hide) -> bool {
    let before = quests.len();
    match hide {
        Hide::None => {}
        Hide::All => quests.clear(),
        Hide::Claimed => quests.retain(|q| {
            field(q, "userStatus", "user_status")
                .and_then(|s| field(s, "claimedAt", "claimed_at"))
                .and_then(Val::as_str)
                .is_none_or(str::is_empty)
        }),
    }
    quests.len() != before
}

pub struct Questify {
    manifest: Manifest,
}

impl Questify {
    pub fn new() -> Questify {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "Questify",
            env!("CARGO_PKG_VERSION"),
            "Notifies you of new and finished quests, and hides the ones you don't want",
        );
        m.authors = vec!["Glitxh".into(), "Etorix".into()];
        Questify { manifest: m }
    }
}

impl Default for Questify {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for Questify {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        matches!(event, EventKind::RestResponse { method, route } if is_list(method, route))
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        let Event::RestResponse {
            method,
            route,
            status,
            body,
        } = event
        else {
            return Verdict::Pass;
        };
        if !is_list(method, route) || !(200..300).contains(&status) {
            return Verdict::Pass;
        }
        let Some(quests) = body.get_mut("quests").and_then(Val::as_list_mut) else {
            return Verdict::Pass;
        };
        announce(host, quests);
        if hide(quests, Hide::read(host)) {
            Verdict::Changed
        } else {
            Verdict::Pass
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Rec, j};

    fn quest(id: &str, completed: bool, claimed: bool) -> String {
        let at = |on: bool| if on { r#""2026-01-01""# } else { "null" };
        format!(
            r#"{{"id":"{id}","config":{{"messages":{{"quest_name":"Quest {id}"}},
               "rewards_config":{{"rewards":[{{"messages":{{"name":"Orbs"}}}}]}}}},
               "user_status":{{"completed_at":{},"claimed_at":{}}}}}"#,
            at(completed),
            at(claimed)
        )
    }

    fn load(p: &Questify, h: &mut Rec, quests: &[String]) -> (Verdict, usize) {
        let mut body = j(&format!(r#"{{"quests":[{}]}}"#, quests.join(",")));
        let v = p.on_event(
            h,
            Event::RestResponse {
                method: "GET",
                route: "/quests/@me",
                status: 200,
                body: &mut body,
            },
        );
        let left = body.get("quests").map(|q| q.as_list().len()).unwrap();
        (v, left)
    }

    #[test]
    fn only_new_and_finished_unclaimed_quests_are_told_after_the_first_list() {
        let p = Questify::new();
        let mut h = Rec::default();
        load(&p, &mut h, &[quest("1", false, false)]);
        assert!(h.notes.is_empty(), "the first list is remembered silently");
        load(
            &p,
            &mut h,
            &[quest("1", false, false), quest("2", false, false)],
        );
        assert_eq!(h.notes.len(), 1);
        assert_eq!(h.notes[0].1, "Quest 2: Orbs");
        load(
            &p,
            &mut h,
            &[quest("1", true, false), quest("2", false, false)],
        );
        assert_eq!(h.notes[1].0, "Quest ready to claim");
        load(
            &p,
            &mut h,
            &[quest("1", true, true), quest("3", false, true)],
        );
        assert_eq!(h.notes.len(), 2, "claimed quests are not told");
        load(&p, &mut h, &[]);
        load(&p, &mut h, &[quest("1", true, true)]);
        assert_eq!(h.notes.len(), 2, "an empty list forgets nothing");
    }

    #[test]
    fn hide_leaves_claimed_or_all_quests_off_the_page() {
        let p = Questify::new();
        let list = [quest("1", false, false), quest("2", true, true)];
        let mut h = Rec::default();
        assert_eq!(load(&p, &mut h, &list), (Verdict::Pass, 2));
        h.settings.insert("hide".into(), Val::Str("claimed".into()));
        assert_eq!(load(&p, &mut h, &list), (Verdict::Changed, 1));
        h.settings.insert("hide".into(), Val::Str("all".into()));
        assert_eq!(load(&p, &mut h, &list), (Verdict::Changed, 0));
    }

    #[test]
    fn other_routes_and_errors_are_left_alone() {
        assert!(is_list("GET", "/users/@me/quests?location=2"));
        for (m, r) in [
            ("POST", "/quests/@me"),
            ("GET", "/quests/@me/claimed"),
            ("GET", "/quests/1/enroll"),
        ] {
            assert!(!is_list(m, r), "{m} {r}");
        }
    }
}
