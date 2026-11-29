//! What PhoeCord adds to a user's profile (task 2.3.14): the part that does not depend on GPUI.
//!
//! [`sections`] turns what is known about one user ([`Facts`]) into the sections and rows the
//! enabled plugins put on the profile, as plain data. The sections are those of the v1.0 plugins
//! that show something there: ShowConnections, UserVoiceShow, PlatformIndicators,
//! MutualGroupDMs, ReviewDB (reading only) and ViewIcons (what they show follows Vencord's
//! plugins of the same names, GPL-3.0-or-later, by Vendicated and contributors).
//! PermissionsViewer is not here: nothing computes its permission list yet.
//!
//! # Seam: the hook (task 2.3.10)
//!
//! Nothing calls [`sections`] yet. The profile's render function is located
//! ([`crate::found::View::Profile`], signature `profile_render`), and there is deliberately no
//! detour for it here: it goes through the generic view-render wrap of task 2.3.10. The wrapped
//! render still has to (1) learn whose profile the view shows, (2) collect that user's [`Facts`]
//! ([`Facts::from_profile`] for the client's own `GET /users/{id}/profile` answer; voice,
//! platforms, group DMs and reviews live in the plugins' private state, which the Plugin API does
//! not expose) and (3) append [`sections`] to the element the original render returns. The
//! profile popout (`ShellUserPopout`) has no located render function.

use phoecord_core::Val;

/// One linked account, from `connected_accounts` of the profile answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    /// Discord's service id (`github`, `steam`, ...).
    pub kind: String,
    pub name: String,
    pub verified: bool,
}

/// A group DM you share with the user (MutualGroupDMs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub channel_id: u64,
    pub title: String,
    pub members: usize,
}

/// One review (ReviewDB). `author` and `text` are other people's words, shown as they are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    pub author: String,
    pub text: String,
}

/// Where the user is in voice (UserVoiceShow).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voice {
    pub channel_id: u64,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Desktop,
    Mobile,
    Web,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Online,
    Idle,
    DoNotDisturb,
}

/// Everything known about the user whose profile is open. A part nothing filled in stays empty,
/// and its section is left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub connections: Vec<Connection>,
    /// Full-size picture links (ViewIcons).
    pub avatar: Option<String>,
    pub banner: Option<String>,
    pub voice: Option<Voice>,
    /// Where the user is online (PlatformIndicators).
    pub platforms: Vec<(Platform, Status)>,
    pub mutual_groups: Vec<Group>,
    /// `None`: not fetched. An empty list: fetched, and there are none.
    pub reviews: Option<Vec<Review>>,
}

/// What a click on a row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    OpenUrl(String),
    OpenChannel(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub text: String,
    /// The second, dimmer line or tag.
    pub detail: Option<String>,
    pub action: Option<Action>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// The id of the plugin that adds it, as in `config.toml`.
    pub plugin: &'static str,
    pub title: String,
    pub rows: Vec<Row>,
}

/// Services whose own spelling differs from the id Discord uses. Names are not translated.
const SERVICES: &[(&str, &str)] = &[
    ("amazon-music", "Amazon Music"),
    ("battlenet", "Battle.net"),
    ("bluesky", "Bluesky"),
    ("bungie", "Bungie.net"),
    ("crunchyroll", "Crunchyroll"),
    ("domain", "Domain"),
    ("ebay", "eBay"),
    ("epicgames", "Epic Games"),
    ("facebook", "Facebook"),
    ("github", "GitHub"),
    ("instagram", "Instagram"),
    ("leagueoflegends", "League of Legends"),
    ("mastodon", "Mastodon"),
    ("paypal", "PayPal"),
    ("playstation", "PlayStation Network"),
    ("reddit", "Reddit"),
    ("riotgames", "Riot Games"),
    ("roblox", "Roblox"),
    ("spotify", "Spotify"),
    ("steam", "Steam"),
    ("tiktok", "TikTok"),
    ("twitch", "Twitch"),
    ("twitter", "X (Twitter)"),
    ("xbox", "Xbox"),
    ("youtube", "YouTube"),
];

/// The side of a full-size picture, the largest the CDN serves.
const PICTURE_SIZE: u32 = 4096;

/// A string of PhoeCord's bundle with its `{ $name }` values.
pub type Ui<'a> = &'a dyn Fn(&str, &[(&str, &str)]) -> String;

/// The keys of these strings, so a test can check both languages have them.
pub const KEYS: &[&str] = &[
    "phoenix-profile-connections",
    "phoenix-profile-verified",
    "phoenix-profile-voice",
    "phoenix-profile-voice-in",
    "phoenix-profile-platforms",
    "phoenix-profile-platform-desktop",
    "phoenix-profile-platform-mobile",
    "phoenix-profile-platform-web",
    "phoenix-profile-status-online",
    "phoenix-profile-status-idle",
    "phoenix-profile-status-dnd",
    "phoenix-profile-groups",
    "phoenix-profile-group-members",
    "phoenix-profile-reviews",
    "phoenix-profile-reviews-none",
    "phoenix-profile-pictures",
    "phoenix-profile-view-avatar",
    "phoenix-profile-view-banner",
];

impl Facts {
    /// What the answer to `GET /users/{id}/profile` itself says: linked accounts and pictures.
    pub fn from_profile(body: &Val) -> Facts {
        let connections = body
            .get("connected_accounts")
            .map(Val::as_list)
            .unwrap_or_default()
            .iter()
            .filter_map(|account| {
                Some(Connection {
                    kind: account.str_at(&["type"])?.to_string(),
                    name: account.str_at(&["name"])?.to_string(),
                    verified: account.get("verified").and_then(Val::as_bool) == Some(true),
                })
            })
            .collect();
        let user = body.id_at(&["user", "id"]);
        let picture = |folder: &str, field: &str| picture_url(folder, user?, body, field);
        Facts {
            connections,
            avatar: picture("avatars", "avatar"),
            banner: picture("banners", "banner"),
            ..Facts::default()
        }
    }
}

/// The CDN link of the picture `user.<field>` names. The hash comes from the server and goes into
/// a link the user may open, so anything but letters, digits and `_` is refused.
fn picture_url(folder: &str, user: u64, body: &Val, field: &str) -> Option<String> {
    let hash = body.str_at(&["user", field])?;
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if hash.is_empty() || !hash.chars().all(plain) {
        return None;
    }
    // An `a_` hash is an animated picture.
    let kind = if hash.starts_with("a_") { "gif" } else { "png" };
    Some(format!(
        "https://cdn.discordapp.com/{folder}/{user}/{hash}.{kind}?size={PICTURE_SIZE}"
    ))
}

/// The sections for `facts`, in the order they are shown, for the plugins `enabled` names.
pub fn sections(facts: &Facts, ui: Ui<'_>, enabled: &dyn Fn(&str) -> bool) -> Vec<Section> {
    let reviews = facts.reviews.as_ref().map(|r| review_rows(r, ui));
    [
        (
            "show_connections",
            "phoenix-profile-connections",
            connection_rows(&facts.connections, ui),
        ),
        (
            "user_voice_show",
            "phoenix-profile-voice",
            voice_rows(facts.voice.as_ref(), ui),
        ),
        (
            "platform_indicators",
            "phoenix-profile-platforms",
            platform_rows(&facts.platforms, ui),
        ),
        (
            "mutual_group_dms",
            "phoenix-profile-groups",
            group_rows(&facts.mutual_groups, ui),
        ),
        (
            "review_db",
            "phoenix-profile-reviews",
            reviews.unwrap_or_default(),
        ),
        (
            "view_icons",
            "phoenix-profile-pictures",
            picture_rows(facts, ui),
        ),
    ]
    .into_iter()
    .filter(|(plugin, _, rows)| !rows.is_empty() && enabled(plugin))
    .map(|(plugin, title, rows)| Section {
        plugin,
        title: ui(title, &[]),
        rows,
    })
    .collect()
}

fn plain_row(text: String, detail: Option<String>) -> Row {
    Row {
        text,
        detail,
        action: None,
    }
}

fn connection_rows(connections: &[Connection], ui: Ui<'_>) -> Vec<Row> {
    connections
        .iter()
        .map(|c| {
            let service = SERVICES
                .iter()
                .find(|(id, _)| *id == c.kind)
                .map_or(c.kind.as_str(), |(_, name)| name);
            let detail = if c.verified {
                format!("{service} · {}", ui("phoenix-profile-verified", &[]))
            } else {
                service.to_string()
            };
            plain_row(c.name.clone(), Some(detail))
        })
        .collect()
}

fn voice_rows(voice: Option<&Voice>, ui: Ui<'_>) -> Vec<Row> {
    voice
        .into_iter()
        .map(|v| Row {
            text: ui("phoenix-profile-voice-in", &[("channel", &v.label)]),
            detail: None,
            action: Some(Action::OpenChannel(v.channel_id)),
        })
        .collect()
}

fn platform_rows(platforms: &[(Platform, Status)], ui: Ui<'_>) -> Vec<Row> {
    platforms
        .iter()
        .map(|(platform, status)| {
            let platform = match platform {
                Platform::Desktop => "phoenix-profile-platform-desktop",
                Platform::Mobile => "phoenix-profile-platform-mobile",
                Platform::Web => "phoenix-profile-platform-web",
            };
            let status = match status {
                Status::Online => "phoenix-profile-status-online",
                Status::Idle => "phoenix-profile-status-idle",
                Status::DoNotDisturb => "phoenix-profile-status-dnd",
            };
            plain_row(ui(platform, &[]), Some(ui(status, &[])))
        })
        .collect()
}

fn group_rows(groups: &[Group], ui: Ui<'_>) -> Vec<Row> {
    groups
        .iter()
        .map(|g| Row {
            text: g.title.clone(),
            detail: Some(ui(
                "phoenix-profile-group-members",
                &[("count", &g.members.to_string())],
            )),
            action: Some(Action::OpenChannel(g.channel_id)),
        })
        .collect()
}

fn review_rows(reviews: &[Review], ui: Ui<'_>) -> Vec<Row> {
    if reviews.is_empty() {
        return vec![plain_row(ui("phoenix-profile-reviews-none", &[]), None)];
    }
    reviews
        .iter()
        .map(|r| plain_row(r.text.clone(), Some(r.author.clone())))
        .collect()
}

fn picture_rows(facts: &Facts, ui: Ui<'_>) -> Vec<Row> {
    [
        ("phoenix-profile-view-avatar", &facts.avatar),
        ("phoenix-profile-view-banner", &facts.banner),
    ]
    .into_iter()
    .filter_map(|(key, url)| {
        Some(Row {
            text: ui(key, &[]),
            detail: None,
            action: Some(Action::OpenUrl(url.clone()?)),
        })
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoecord_i18n::{Args, Localizer};

    fn val(json: &str) -> Val {
        Val::from_json(serde_json::from_str(json).unwrap())
    }

    /// The key and its values, so tests see which string was asked for.
    fn keys(key: &str, args: &[(&str, &str)]) -> String {
        args.iter()
            .fold(key.to_string(), |s, (k, v)| format!("{s} {k}={v}"))
    }

    fn everything() -> Facts {
        Facts {
            connections: vec![Connection {
                kind: "github".into(),
                name: "octocat".into(),
                verified: true,
            }],
            avatar: Some("https://cdn.discordapp.com/avatars/1/ab.png?size=4096".into()),
            banner: None,
            voice: Some(Voice {
                channel_id: 5,
                label: "Guild / #talk".into(),
            }),
            platforms: vec![(Platform::Mobile, Status::DoNotDisturb)],
            mutual_groups: vec![Group {
                channel_id: 9,
                title: "Raid night".into(),
                members: 3,
            }],
            reviews: Some(vec![Review {
                author: "ann".into(),
                text: "nice".into(),
            }]),
        }
    }

    fn row(text: &str, detail: Option<&str>, action: Option<Action>) -> Row {
        Row {
            text: text.into(),
            detail: detail.map(Into::into),
            action,
        }
    }

    #[test]
    fn the_profile_answer_gives_connections_and_pictures() {
        let facts = Facts::from_profile(&val(
            r#"{"user":{"id":"42","avatar":"a_0f9","banner":"beef"},
            "connected_accounts":[
                {"type":"github","name":"octocat","verified":true},
                {"type":"steam","name":"gabe"},
                {"type":"x"},
                {"name":"no type"},
                7]}"#,
        ));
        assert_eq!(
            facts.connections,
            [
                Connection {
                    kind: "github".into(),
                    name: "octocat".into(),
                    verified: true,
                },
                Connection {
                    kind: "steam".into(),
                    name: "gabe".into(),
                    verified: false,
                },
            ]
        );
        assert_eq!(
            facts.avatar.as_deref(),
            Some("https://cdn.discordapp.com/avatars/42/a_0f9.gif?size=4096")
        );
        assert_eq!(
            facts.banner.as_deref(),
            Some("https://cdn.discordapp.com/banners/42/beef.png?size=4096")
        );
        assert_eq!(facts.voice, None);
        assert_eq!(facts.reviews, None);
    }

    #[test]
    fn a_picture_needs_a_numeric_user_and_a_plain_hash() {
        for body in [
            r#"{"user":{"id":"42","avatar":null}}"#,
            r#"{"user":{"id":"42","avatar":""}}"#,
            r#"{"user":{"id":"42","avatar":"../../x"}}"#,
            r#"{"user":{"id":"42","avatar":"ab?size=1"}}"#,
            r#"{"user":{"id":"nobody","avatar":"ab"}}"#,
            r#"{}"#,
            r#"[]"#,
        ] {
            assert_eq!(Facts::from_profile(&val(body)), Facts::default(), "{body}");
        }
    }

    #[test]
    fn every_plugin_gets_its_own_section_in_a_fixed_order() {
        let out = sections(&everything(), &keys, &|_| true);
        assert_eq!(
            out.iter()
                .map(|s| (s.plugin, s.title.as_str()))
                .collect::<Vec<_>>(),
            [
                ("show_connections", "phoenix-profile-connections"),
                ("user_voice_show", "phoenix-profile-voice"),
                ("platform_indicators", "phoenix-profile-platforms"),
                ("mutual_group_dms", "phoenix-profile-groups"),
                ("review_db", "phoenix-profile-reviews"),
                ("view_icons", "phoenix-profile-pictures"),
            ]
        );
        let rows: Vec<Vec<Row>> = out.into_iter().map(|s| s.rows).collect();
        assert_eq!(
            rows,
            [
                vec![row(
                    "octocat",
                    Some("GitHub · phoenix-profile-verified"),
                    None
                )],
                vec![row(
                    "phoenix-profile-voice-in channel=Guild / #talk",
                    None,
                    Some(Action::OpenChannel(5))
                )],
                vec![row(
                    "phoenix-profile-platform-mobile",
                    Some("phoenix-profile-status-dnd"),
                    None
                )],
                vec![row(
                    "Raid night",
                    Some("phoenix-profile-group-members count=3"),
                    Some(Action::OpenChannel(9))
                )],
                vec![row("nice", Some("ann"), None)],
                vec![row(
                    "phoenix-profile-view-avatar",
                    None,
                    Some(Action::OpenUrl(
                        "https://cdn.discordapp.com/avatars/1/ab.png?size=4096".into()
                    ))
                )],
            ]
        );
    }

    #[test]
    fn a_plugin_that_is_off_adds_nothing() {
        let only = sections(&everything(), &keys, &|id| id == "review_db");
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].plugin, "review_db");
        assert!(sections(&everything(), &keys, &|_| false).is_empty());
    }

    #[test]
    fn nothing_known_means_no_sections() {
        assert!(sections(&Facts::default(), &keys, &|_| true).is_empty());
    }

    #[test]
    fn fetched_reviews_with_none_say_so() {
        let facts = Facts {
            reviews: Some(Vec::new()),
            ..Facts::default()
        };
        let out = sections(&facts, &keys, &|_| true);
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0].rows,
            [row("phoenix-profile-reviews-none", None, None)]
        );
    }

    #[test]
    fn an_unknown_service_keeps_its_id_and_both_pictures_get_buttons() {
        let facts = Facts {
            connections: vec![Connection {
                kind: "newthing".into(),
                name: "me".into(),
                verified: false,
            }],
            avatar: Some("a".into()),
            banner: Some("b".into()),
            ..Facts::default()
        };
        let out = sections(&facts, &keys, &|_| true);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].rows, [row("me", Some("newthing"), None)]);
        assert_eq!(out[1].rows.len(), 2);
        assert_eq!(out[1].rows[1].action, Some(Action::OpenUrl("b".into())));
    }

    #[test]
    fn every_string_exists_in_both_languages_and_takes_its_values() {
        for lang in ["en", "ru"] {
            let tr = Localizer::new(lang);
            for key in KEYS {
                assert!(tr.try_t(key).is_some(), "{lang}: {key} missing");
            }
            let ui = |key: &str, args: &[(&str, &str)]| {
                let mut fluent = Args::new();
                for (k, v) in args {
                    fluent.set(k.to_string(), v.to_string());
                }
                tr.t_args(key, &fluent)
            };
            let all = format!("{:?}", sections(&everything(), &ui, &|_| true));
            assert!(all.contains("Guild / #talk"), "{lang}: {all}");
            assert!(!all.contains("phoenix-profile-"), "{lang}: {all}");
            assert!(!all.contains("{$"), "{lang}: {all}");
        }
    }
}
