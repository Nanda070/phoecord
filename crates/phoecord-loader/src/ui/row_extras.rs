//! What the message-row plugins of task 2.4.13 add to a row: the part that does not depend on
//! GPUI. [`add`] puts their [`Node`]s under the client's own element, next to what
//! [`super::row_ui::plan`] made for MessageLogger and Translate.
//!
//! - **ReplyTimestamp**: "replying to the message from 12:30" under a reply, in Vencord's two
//!   forms (the time alone when both messages are from the same day, else the day and the time).
//! - **UserMessagesPronouns**: "• he/him" after the author's name in Vencord; here a muted line.
//! - **ShowTimeoutDuration**: the time left of the author's timeout, counting down, in red; with
//!   `displayStyle` `tooltip` only while the row is hovered.
//! - **WhoReacted** (P.7): under the message, each reaction's emoji with the avatars of up to
//!   five who reacted and "+N" (the client's own reaction pills cannot be reached); while the
//!   reactors it asked for are on their way the row asks for frames, so they show when they come.
//! - **ShikiCodeblocks**: the message's code blocks again, coloured with the theme's palette, in
//!   a card (the client's own block stays above it: it cannot be replaced from here).
//!
//! Each follows its Vencord plugin (GPL-3.0-or-later, by Vendicated and contributors; see the
//! plugins' own files). MessageClickActions has nothing to draw.

use super::clock;
use super::kit::{Hover, Node, Size, Surface, Tone};
use super::motion::Motions;
use super::row_ui::{ROW_GROUP, RowPlan};
use phoecord_i18n::{Args, Localizer};
use phoecord_plugins::reply_timestamp::Reply;
use phoecord_plugins::shiki_codeblocks::{Block, Kind, Look, MAX_LINES, Palette, highlight};
use phoecord_plugins::show_timeout_duration::Timeout;
use phoecord_plugins::who_reacted::Shown;
use std::time::{Duration, Instant};

/// The keys of these lines' strings, so a test can check both languages have them.
pub const KEYS: &[&str] = &[
    "phoenix-row-reply-time",
    "phoenix-row-timeout",
    "phoenix-row-code-more",
];

/// What the four plugins keep about one message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extras {
    pub reply: Option<Reply>,
    pub timeout: Option<Timeout>,
    pub pronouns: Option<String>,
    pub code: Option<(Vec<Block>, Look)>,
    /// WhoReacted: the reactions with their avatars, and whether more are on their way.
    pub reactions: Option<(Vec<Shown>, bool)>,
}

impl Extras {
    pub fn is_empty(&self) -> bool {
        self.reply.is_none()
            && self.timeout.is_none()
            && self.pronouns.is_none()
            && self.code.is_none()
            && self.reactions.is_none()
    }
}

/// How often the countdown is redrawn: the row asks for frames for this long after each draw.
const TICK: Duration = Duration::from_millis(50);

fn t1(tr: &Localizer, key: &str, name: &str, value: &str) -> String {
    let mut args = Args::new();
    args.set(name.to_string(), value.to_string());
    tr.t_args(key, &args)
}

/// Vencord's `CountDown` with `showUnits`: the days, hours, minutes and seconds that are not
/// zero, as `1d 2h 3m 4s`; `0s` for less than a second.
pub fn remaining(ms: i64) -> String {
    let total = (ms.max(0) + 999) / 1000;
    let (d, h, m, s) = (
        total / 86_400,
        total % 86_400 / 3600,
        total % 3600 / 60,
        total % 60,
    );
    let parts: Vec<String> = [(d, 'd'), (h, 'h'), (m, 'm'), (s, 's')]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, unit)| format!("{n}{unit}"))
        .collect();
    if parts.is_empty() {
        "0s".into()
    } else {
        parts.join(" ")
    }
}

/// ReplyTimestamp's text: the replied-to message's time, with its day when it is not the day of
/// the reply. `offset` is the local time's offset from UTC, in seconds.
pub fn reply_time(reply: &Reply, offset: i64) -> String {
    clock::short(reply.referenced_ms / 1000, reply.base_ms / 1000, offset)
}

/// A code line's text as one that keeps its spaces: the row's text would fold them.
fn keep_spaces(text: &str) -> String {
    text.replace('\t', "    ").replace(' ', "\u{a0}")
}

/// One code block as a card: the language, then each line as a row of coloured runs.
fn block_node(block: &Block, look: &Look, palette: &Palette) -> Node {
    let mut lines = highlight(&block.lang, &block.code);
    lines.truncate(MAX_LINES);
    let mut rows = Vec::new();
    if look.language_label && !block.lang.is_empty() {
        rows.push(Node::text(
            block.lang.clone(),
            Tone::Rgb(palette.color(Kind::Comment)),
            Size::Caption,
        ));
    }
    for line in lines {
        let runs: Vec<Node> = line
            .into_iter()
            .map(|(text, kind)| {
                Node::text(
                    keep_spaces(&text),
                    Tone::Rgb(palette.color(kind)),
                    Size::Small,
                )
            })
            .collect();
        // An empty line still takes a line's height.
        rows.push(Node::row(
            0.0,
            if runs.is_empty() {
                vec![Node::text("\u{a0}", Tone::Text, Size::Small)]
            } else {
                runs
            },
        ));
    }
    let card = Node::column(1.0, rows);
    // `bgOpacity` 0 draws no card; the card's own fill is the theme's background.
    if look.opacity == 0 {
        card
    } else {
        card.surface(Surface::Card(Tone::Rgb(palette.background)))
    }
}

/// Adds the extras of message `id` to `plan`.
#[allow(clippy::too_many_arguments)]
pub fn add(
    extras: &Extras,
    tr: &Localizer,
    now: Instant,
    now_ms: i64,
    offset: i64,
    motions: &mut Motions,
    plan: &mut RowPlan,
) {
    if let Some(reply) = &extras.reply {
        let text = t1(
            tr,
            "phoenix-row-reply-time",
            "time",
            &reply_time(reply, offset),
        );
        plan.below
            .push(Node::text(format!("↩ {text}"), Tone::Muted, Size::Caption));
    }
    if let Some(pronouns) = &extras.pronouns {
        plan.below.push(Node::text(
            format!("• {pronouns}"),
            Tone::Muted,
            Size::Small,
        ));
    }
    if let Some(timeout) = &extras.timeout {
        let left = remaining(timeout.until_ms - now_ms);
        let mut line = Node::text(
            t1(tr, "phoenix-row-timeout", "time", &left),
            Tone::Danger,
            Size::Small,
        );
        if timeout.hover_only {
            line = line.hover(Hover::Reveal {
                group: ROW_GROUP,
                until: 0.0,
            });
            plan.reveals = true;
        }
        plan.below.push(line);
        // The time left changes by the second: keep asking for frames while it is drawn.
        motions.hold(now + TICK);
    }
    if let Some((shown, waiting)) = &extras.reactions {
        if !shown.is_empty() {
            plan.below.push(reactions_node(shown));
        }
        if *waiting {
            motions.hold(now + WAITING);
        }
    }
    if let Some((blocks, look)) = &extras.code {
        for block in blocks {
            let node = block_node(block, look, &look.palette);
            let hidden = hidden_lines(block);
            plan.below.push(if hidden > 0 {
                Node::column(
                    2.0,
                    vec![
                        node,
                        Node::text(
                            t1(tr, "phoenix-row-code-more", "count", &hidden.to_string()),
                            Tone::Muted,
                            Size::Caption,
                        ),
                    ],
                )
            } else {
                node
            });
        }
    }
}

/// An avatar's or a custom emoji's side under a reaction, in pixels.
const FACE: f32 = 16.0;
/// How long a row keeps asking for frames after a draw while reactors are on their way.
const WAITING: Duration = Duration::from_millis(250);

/// The reactions with who reacted, as one wrapping row of pills.
fn reactions_node(shown: &[Shown]) -> Node {
    let pills = shown
        .iter()
        .map(|s| {
            let mut parts = vec![match s.emoji.image() {
                Some(url) => Node::image(url, FACE, FACE),
                None => Node::text(s.emoji.name.clone(), Tone::Text, Size::Small),
            }];
            parts.extend(s.avatars.iter().map(|a| Node::image(a.clone(), FACE, FACE)));
            if s.more > 0 {
                parts.push(Node::text(
                    format!("+{}", s.more),
                    Tone::Muted,
                    Size::Caption,
                ));
            }
            Node::row(3.0, parts).surface(Surface::Pill(Tone::Muted))
        })
        .collect();
    Node::row(6.0, pills).wrap_children()
}

/// How many of a block's lines [`MAX_LINES`] cuts off.
fn hidden_lines(block: &Block) -> usize {
    block.code.lines().count().saturating_sub(MAX_LINES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoecord_plugins::shiki_codeblocks::extract_blocks;

    fn plan_of(extras: &Extras, now_ms: i64, motions: &mut Motions) -> RowPlan {
        let mut plan = RowPlan::default();
        add(
            extras,
            &Localizer::new("en"),
            Instant::now(),
            now_ms,
            0,
            motions,
            &mut plan,
        );
        plan
    }

    #[test]
    fn a_countdown_shows_the_units_that_are_not_zero() {
        assert_eq!(remaining(3_600_000), "1h");
        assert_eq!(remaining(93_784_000), "1d 2h 3m 4s");
        assert_eq!(remaining(61_000), "1m 1s");
        assert_eq!(remaining(1), "1s", "a started second counts");
        assert_eq!(remaining(0), "0s");
        assert_eq!(remaining(-5), "0s");
    }

    #[test]
    fn a_reply_shows_the_time_alone_on_the_same_day_and_the_day_otherwise() {
        let same = Reply {
            referenced_ms: 1_796_385_600_000,
            base_ms: 1_796_385_660_000,
        };
        assert_eq!(reply_time(&same, 0), "12:00");
        let other = Reply {
            referenced_ms: 1_796_385_600_000 - 86_400_000,
            base_ms: 1_796_385_660_000,
        };
        assert_eq!(reply_time(&other, 0), "03.12 12:00");
    }

    #[test]
    fn the_lines_are_drawn_under_the_row_in_both_languages() {
        let extras = Extras {
            reply: Some(Reply {
                referenced_ms: 1_796_385_600_000,
                base_ms: 1_796_385_660_000,
            }),
            timeout: Some(Timeout {
                until_ms: 1_796_385_660_000 + 61_000,
                hover_only: false,
            }),
            pronouns: Some("he/him".into()),
            code: None,
            reactions: None,
        };
        let mut motions = Motions::new(true);
        let plan = plan_of(&extras, 1_796_385_660_000, &mut motions);
        let texts: Vec<String> = plan
            .below
            .iter()
            .flat_map(|n| n.texts().into_iter().map(str::to_string))
            .collect();
        assert_eq!(
            texts,
            [
                "↩ replying to the message from 12:00",
                "• he/him",
                "1m 1s timeout remaining"
            ]
        );
        assert!(!plan.reveals);
        assert!(
            motions.moving(Instant::now()),
            "the countdown asks for frames"
        );
        for lang in ["en", "ru"] {
            let tr = Localizer::new(lang);
            for key in KEYS {
                assert!(tr.try_t(key).is_some(), "{lang}: {key} missing");
            }
        }
    }

    #[test]
    fn a_tooltip_timeout_is_revealed_by_the_row() {
        let extras = Extras {
            timeout: Some(Timeout {
                until_ms: 10_000,
                hover_only: true,
            }),
            ..Extras::default()
        };
        let plan = plan_of(&extras, 0, &mut Motions::new(false));
        assert!(plan.reveals);
        let node = plan.below[0]
            .boxed()
            .expect("hover wraps the text in a box");
        assert!(matches!(
            node.hover,
            Hover::Reveal {
                group: ROW_GROUP,
                ..
            }
        ));
    }

    #[test]
    fn code_is_drawn_in_the_themes_colours_and_keeps_its_spaces() {
        let look = Look::default();
        let blocks = extract_blocks("```rust\nlet x = 1;\n    // done\n```");
        let extras = Extras {
            code: Some((blocks, look.clone())),
            ..Extras::default()
        };
        let plan = plan_of(&extras, 0, &mut Motions::new(false));
        let card = plan.below[0].boxed().unwrap();
        assert!(matches!(card.surface, Surface::Card(Tone::Rgb(0x1E1E1E))));
        let texts = plan.below[0].texts();
        assert_eq!(texts[0], "rust", "the language label");
        assert!(texts.contains(&"let"));
        assert!(
            texts
                .iter()
                .any(|t| t.starts_with("\u{a0}\u{a0}\u{a0}\u{a0}")),
            "{texts:?}"
        );
        // The keyword is in the keyword colour.
        let keyword = card.children[1].boxed().unwrap().children[0].clone();
        assert!(matches!(
            keyword,
            Node::Text { tone: Tone::Rgb(c), .. } if c == look.palette.color(Kind::Keyword)
        ));
    }

    #[test]
    fn a_zero_opacity_has_no_card_and_a_long_block_is_cut_and_counted() {
        let look = Look {
            opacity: 0,
            language_label: false,
            ..Look::default()
        };
        let long = format!("```js\n{}```", "x\n".repeat(MAX_LINES + 5));
        let extras = Extras {
            code: Some((extract_blocks(&long), look)),
            ..Extras::default()
        };
        let plan = plan_of(&extras, 0, &mut Motions::new(false));
        let texts = plan.below[0].texts();
        assert!(
            texts.iter().any(|t| t.contains("5 more lines")),
            "{texts:?}"
        );
        let inner = plan.below[0].boxed().unwrap().children[0].boxed().unwrap();
        assert_eq!(inner.surface, Surface::Plain);
        assert_eq!(inner.children.len(), MAX_LINES);
    }

    #[test]
    fn who_reacted_shows_the_emoji_the_avatars_and_the_rest() {
        use phoecord_plugins::who_reacted::Emoji;
        let face = |n: u8| format!("https://cdn.discordapp.com/embed/avatars/{n}.png");
        let extras = Extras {
            reactions: Some((
                vec![
                    Shown {
                        emoji: Emoji {
                            name: "👍".into(),
                            id: None,
                            animated: false,
                        },
                        count: 7,
                        avatars: (0..5).map(face).collect(),
                        more: 2,
                    },
                    Shown {
                        emoji: Emoji {
                            name: "party".into(),
                            id: Some(555),
                            animated: false,
                        },
                        count: 1,
                        avatars: vec![face(1)],
                        more: 0,
                    },
                ],
                false,
            )),
            ..Extras::default()
        };
        let mut motions = Motions::new(true);
        let plan = plan_of(&extras, 0, &mut motions);
        assert_eq!(plan.below.len(), 1);
        assert_eq!(plan.below[0].texts(), ["👍", "+2"]);
        let row = plan.below[0].boxed().unwrap();
        assert!(row.wrap);
        let pills: Vec<usize> = row
            .children
            .iter()
            .map(|p| p.boxed().unwrap().children.len())
            .collect();
        assert_eq!(
            pills,
            [7, 2],
            "emoji, five avatars, +2; custom emoji and one avatar"
        );
        assert!(!motions.moving(Instant::now()));
        // Still waiting: nothing drawn yet, but frames are asked for.
        let extras = Extras {
            reactions: Some((Vec::new(), true)),
            ..Extras::default()
        };
        let now = Instant::now();
        let mut motions = Motions::new(true);
        let plan = plan_of(&extras, 0, &mut motions);
        assert!(plan.below.is_empty());
        assert!(motions.moving(now));
    }
}
