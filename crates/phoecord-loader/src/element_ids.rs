//! The element ID recorder's protocol and bookkeeping, with no OS code: the control file
//! `phoecord theme elements` writes, the dump the loader writes, the paths it counts and how a
//! path is made from the window's ID stack. The hook that feeds it is
//! [`crate::hooks::element_ids`].
//!
//! Adapted from Sunbird's element rules (`crates/runtime-desktop/src/elements/{mod,path}.rs`,
//! EUPL-1.2, reused under its GPL-3.0 compatibility clause): a container's path is the names on
//! the window's element ID stack from the root down, with a level for each container laid out
//! between them that has no ID of its own, so the dump shows what a selector such as
//! `#app-body > div > #sidebar-nav` would match.
//!
//! Both ends live in PhoeCord's data folder (`Paths::resolve().data`), so the CLI reaches the
//! loader on every transport: the in-process launch has no pipe to the CLI at all.
//!
//! | File | Written by | What |
//! |:---|:---|:---|
//! | [`CONTROL_FILE`] | `phoecord theme elements` | [`Control`]: record or not, a dump and a reset asked for by serial |
//! | [`DUMP_FILE`] | the loader | [`Dump`]: every path seen, most often first |

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The control file in PhoeCord's data folder.
pub const CONTROL_FILE: &str = "element-ids-control.json";
/// The dump in PhoeCord's data folder.
pub const DUMP_FILE: &str = "element-ids.json";
/// How many paths a recording keeps (a name's numbers are left out, see [`normalize`], but
/// the other places of an ID can still differ).
pub const MOST_SEEN: usize = 4096;
/// The deepest path read; a deeper container is not counted.
pub const DEEPEST: usize = 128;
/// The longest name read.
pub const LONGEST: usize = 512;
/// The level a container without an ID stands for in a path (CSS's `div`).
pub const UNNAMED: &str = "div";

/// What the CLI asks of the loader. A dump or reset is asked for by raising its serial, so asking
/// twice is two requests and an old request is never repeated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Control {
    /// Whether the container layout hook is in and counting.
    pub record: bool,
    /// Write [`DUMP_FILE`] once more when this changes.
    #[serde(default)]
    pub dump: u64,
    /// Forget what was counted when this changes.
    #[serde(default)]
    pub reset: u64,
}

/// One path seen while recording.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenId {
    /// The container's own ID, the last of `path`.
    pub id: String,
    /// The names from the window's root down to it, [`UNNAMED`] for a container without an ID.
    pub path: Vec<String>,
    /// How many times it was laid out while recording.
    pub count: u64,
}

/// What [`DUMP_FILE`] holds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dump {
    /// Whether this build's container layout could be hooked.
    pub supported: bool,
    pub recording: bool,
    /// Why recording is off for this run, when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off: Option<String>,
    /// The [`Control::dump`] this answers.
    pub serial: u64,
    /// The client build, as the loader read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// Whether [`MOST_SEEN`] paths were reached, so new ones were not counted.
    pub full: bool,
    /// Every path seen, most often first.
    pub elements: Vec<SeenId>,
}

pub fn control_path(data: &Path) -> PathBuf {
    data.join(CONTROL_FILE)
}

pub fn dump_path(data: &Path) -> PathBuf {
    data.join(DUMP_FILE)
}

/// The control file as written, or the default (not recording) when it is missing or unreadable.
pub fn read_control(data: &Path) -> Control {
    std::fs::read(control_path(data))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Writes `what` to `path` through a file beside it, so a reader never sees half of it.
pub fn write_json<T: Serialize>(path: &Path, what: &T) -> std::io::Result<()> {
    let text = serde_json::to_vec_pretty(what).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// The paths counted so far, keyed by their names joined with [`SEP`].
#[derive(Default)]
pub struct Seen {
    counts: HashMap<String, u64>,
    full: bool,
}

/// Between a key's names; no element ID holds it.
const SEP: char = '\u{1f}';

/// The shortest run of digits taken for a snowflake or another ID, not a number in a name.
const LONG_NUMBER: usize = 5;

/// A name with the numbers that make one row different from the next left out, so one row type is
/// one path (Sunbird's `{}-guild` for a name with a guild's ID in it):
///
/// - a run of [`LONG_NUMBER`] digits or more is `{}` (`member-avatar-{}`);
/// - a part between dots that is only a number is `{}`, and a run of them one `{}` (a child's
///   place in its parent: `chat-row-{}.{}.kembed-0.{}.r{}`);
/// - in a name with dots, a part that is a letter and a number (`r0`, `p12`: a repeat) keeps the letter, `p{}`.
///
/// A short number inside a name (`kembed-0`, `settings-category-anchor-2`) stays.
pub fn normalize(name: &str) -> String {
    let mut spaced = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if !c.is_ascii_digit() {
            spaced.push(c);
            continue;
        }
        let mut run = String::from(c);
        while let Some(&d) = chars.peek().filter(|d| d.is_ascii_digit()) {
            run.push(d);
            chars.next();
        }
        if run.len() >= LONG_NUMBER {
            spaced.push_str("{}");
        } else {
            spaced.push_str(&run);
        }
    }
    if !spaced.contains('.') {
        return spaced;
    }
    let mut out: Vec<String> = Vec::new();
    for part in spaced.split('.') {
        let mut letters = part.chars();
        let part = if !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()) {
            "{}".to_owned()
        } else if letters.next().is_some_and(|c| c.is_ascii_alphabetic())
            && part.len() > 1
            && part[1..].chars().all(|c| c.is_ascii_digit())
        {
            format!("{}{{}}", &part[..1])
        } else {
            part.to_owned()
        };
        if part == "{}" && out.last().is_some_and(|last| last == "{}") {
            continue;
        }
        out.push(part);
    }
    out.join(".")
}

impl Seen {
    /// Counts one layout of the container at `path`, root first, its own ID last.
    pub fn count<'a>(&mut self, path: impl IntoIterator<Item = &'a [u8]>) {
        let mut key = String::new();
        for (i, name) in path.into_iter().enumerate() {
            if i > 0 {
                key.push(SEP);
            }
            key.push_str(&normalize(&String::from_utf8_lossy(name)));
        }
        if let Some(count) = self.counts.get_mut(&key) {
            *count += 1;
        } else if self.counts.len() < MOST_SEEN {
            self.counts.insert(key, 1);
        } else {
            self.full = true;
        }
    }

    pub fn clear(&mut self) {
        self.counts.clear();
        self.full = false;
    }

    pub fn len(&self) -> usize {
        self.counts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.counts.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.full
    }

    /// Every path, most often first, then by path.
    pub fn elements(&self) -> Vec<SeenId> {
        let mut out = self
            .counts
            .iter()
            .map(|(key, &count)| {
                let path: Vec<String> = key.split(SEP).map(str::to_owned).collect();
                SeenId {
                    id: path.last().cloned().unwrap_or_default(),
                    path,
                    count,
                }
            })
            .collect::<Vec<_>>();
        out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.path.cmp(&b.path)));
        out
    }
}

/// One container whose layout is under way on the UI thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// The window's ID stack's length with this container's own entry on it.
    pub id_len: usize,
    /// Its own ID has a name: the stack's last entry.
    pub named: bool,
}

/// The path of the container whose frame is the last of `frames`, through `name(index)`, the
/// name of the stack's entry `index` if it has one: each frame's entries above its parent's, and
/// [`UNNAMED`] for a frame without a name of its own. `None` when it is deeper than [`DEEPEST`].
pub fn path<'a>(
    frames: &[Frame],
    stack_len: usize,
    name: impl Fn(usize) -> Option<&'a [u8]>,
) -> Option<Vec<&'a [u8]>> {
    let mut out = Vec::new();
    let mut start = 0;
    for frame in frames {
        let end = frame.id_len.clamp(start, stack_len);
        out.extend((start..end).filter_map(&name));
        if !frame.named {
            out.push(UNNAMED.as_bytes());
        }
        if out.len() > DEEPEST {
            return None;
        }
        start = end;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_has_the_names_and_a_level_for_each_unnamed_container() {
        // The window's stack: app, a component's name, the container's own ID, and an ID with no
        // name (an integer) of a component under it.
        let names: [Option<&[u8]>; 4] = [Some(b"app"), Some(b"mana::Avatar"), Some(b"face"), None];
        let frames = [
            Frame {
                id_len: 1,
                named: true,
            },
            Frame {
                id_len: 1,
                named: false,
            },
            Frame {
                id_len: 3,
                named: true,
            },
        ];
        let path = path(&frames, names.len(), |i| names[i]).expect("path");
        let path: Vec<&str> = path
            .iter()
            .map(|n| std::str::from_utf8(n).unwrap())
            .collect();
        assert_eq!(path, ["app", "div", "mana::Avatar", "face"]);
    }

    #[test]
    fn a_frame_past_the_stack_reads_only_what_is_there() {
        let names: [Option<&[u8]>; 1] = [Some(b"root")];
        let frames = [Frame {
            id_len: 5,
            named: true,
        }];
        let path = path(&frames, 1, |i| names[i]).expect("path");
        assert_eq!(path, [b"root".as_slice()]);
    }

    #[test]
    fn a_path_deeper_than_the_limit_is_not_read() {
        let frames = vec![Frame::default(); DEEPEST + 1];
        assert!(path(&frames, 0, |_| None).is_none());
        let frames = vec![Frame::default(); DEEPEST];
        assert_eq!(path(&frames, 0, |_| None).map(|p| p.len()), Some(DEEPEST));
    }

    #[test]
    fn seen_counts_most_often_first_and_stops_at_the_cap() {
        let mut seen = Seen::default();
        for _ in 0..3 {
            seen.count([b"app".as_slice(), b"sidebar-nav"]);
        }
        seen.count([b"app".as_slice(), b"div", b"user-panels"]);
        let elements = seen.elements();
        assert_eq!(elements[0].id, "sidebar-nav");
        assert_eq!(elements[0].count, 3);
        assert_eq!(elements[1].path, ["app", "div", "user-panels"]);
        for i in 0..MOST_SEEN + 10 {
            seen.count([format!("x{i}").as_bytes()]);
        }
        assert_eq!(seen.len(), MOST_SEEN);
        assert!(seen.is_full());
        // A path already counted still counts once the cap is reached.
        seen.count([b"app".as_slice(), b"sidebar-nav"]);
        assert_eq!(seen.elements()[0].count, 4);
        seen.clear();
        assert!(seen.is_empty() && !seen.is_full());
    }

    #[test]
    fn numbers_that_tell_rows_apart_are_left_out_of_a_name() {
        // Real names from a live dump (Phoenix 2.0.101321).
        for (name, want) in [
            (
                "chat-row-1582195764396826777.2.0.0.kembed-0.1.0.0.3.0.1.0.0.0.r0",
                "chat-row-{}.{}.kembed-0.{}.r{}",
            ),
            (
                "chat-row-1582562791959826453.1.0.0.kembed-0.1.0.0.2.0.3.0.r1.p2",
                "chat-row-{}.{}.kembed-0.{}.r{}.p{}",
            ),
            ("member-avatar-1038821078304292914", "member-avatar-{}"),
            (
                "embed-title-1582562791959826453-0.p10",
                "embed-title-{}-0.p{}",
            ),
            (
                "profile-mutual-servers-1038821078304292914",
                "profile-mutual-servers-{}",
            ),
            (
                "mh.0.kmember-list-rows.k1219803151180370021.kmb-1219803151180370021.2.0.0.0.1",
                "mh.{}.kmember-list-rows.k{}.kmb-{}.{}",
            ),
            (
                "mh.0.kmember-list-rows.k4663210253020576469.0",
                "mh.{}.kmember-list-rows.k{}.{}",
            ),
            ("mana-tooltip-of:360584325266127183", "mana-tooltip-of:{}"),
            ("reaction-1581710672025354301-❤️-n", "reaction-{}-❤️-n"),
            // Short numbers in a name stay; so do names Discord already gave a `{}`.
            ("x12", "x12"),
            ("settings-category-anchor-2", "settings-category-anchor-2"),
            ("a11y-announcer-polite", "a11y-announcer-polite"),
            ("{}-guild-icon", "{}-guild-icon"),
            ("app-body", "app-body"),
            ("", ""),
        ] {
            assert_eq!(normalize(name), want, "{name}");
        }
    }

    #[test]
    fn rows_that_differ_by_an_id_are_one_path() {
        let mut seen = Seen::default();
        seen.count([
            b"member-list".as_slice(),
            b"member-avatar-1038821078304292914",
        ]);
        seen.count([
            b"member-list".as_slice(),
            b"member-avatar-1219803151180370021",
        ]);
        seen.count([
            b"member-list".as_slice(),
            b"member-avatar-337654182095880205",
        ]);
        let elements = seen.elements();
        assert_eq!(elements.len(), 1);
        assert_eq!(elements[0].count, 3);
        assert_eq!(elements[0].id, "member-avatar-{}");
        assert_eq!(elements[0].path, ["member-list", "member-avatar-{}"]);
    }

    #[test]
    fn the_control_file_reads_as_not_recording_when_missing_or_broken() {
        let dir = std::env::temp_dir().join(format!("phoecord-eid-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_control(&dir), Control::default());
        std::fs::write(control_path(&dir), b"{not json").unwrap();
        assert_eq!(read_control(&dir), Control::default());
        let want = Control {
            record: true,
            dump: 2,
            reset: 1,
        };
        write_json(&control_path(&dir), &want).unwrap();
        assert_eq!(read_control(&dir), want);
        // An older file without the serials is still read.
        std::fs::write(control_path(&dir), br#"{"record":true}"#).unwrap();
        assert!(read_control(&dir).record);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
