//! RadialStatus (task P.85) on the client's avatar component, beside ViewIcons' click
//! (`hooks::avatar`): the closures GPUI calls to render `mana_gpui::components::avatar::Avatar`,
//! whose render draws the status dot (`components/avatar_status.rs`). The avatar's render has
//! three callers on Stable 2.0.101321 (Windows), all such closures: the one that takes it from a
//! `RefCell` ([`View::Avatar`], `avatar_render`) and two that take it from a plain `Option`
//! ([`View::Avatar3`], [`View::Avatar4`]). The plain ones are the element's layout path, which the
//! avatars of the member list, the DM list and messages go through; the `RefCell` one never ran
//! there with avatars on screen (1.0.4's log, #723). The hook is on all of them, on every OS.
//!
//! * **Before the render** the avatar is read from its cell ([`avatar::avatar_of`]: its side from
//!   the size byte), and its status byte gets `0xff` ([`avatar::Layout::status_at`], decoded from
//!   the render's code): the `None` the render draws no status dot for, on every avatar (the
//!   plugin's look has no dots). **What the byte held is the client's own status for that
//!   avatar** ([`tone_of_byte`]: online, idle, dnd, offline, streaming, as the client's table of
//!   names and values says); when it held one, that is the ring's, with no user or presence
//!   needed (live after #739: 289 of 377 avatars in 10 s held one). Only an avatar whose byte was
//!   already `0xff` (its dot drawn beside it, or none) is looked up: its user is its picture's
//!   link's ([`avatar::find_link`]), else the id at the place learned when that id has a status,
//!   else an id among its words ([`Place`]: its own words, and what each points at) that the
//!   model has a status for. A place is learned once [`LEARN_FROM`] avatars with different users
//!   agree on it, and a place that holds the same id in every avatar (the viewer's own) is never
//!   taken. A user with a status (the model's, else the last one seen within [`STICKY`]) gets a
//!   ring.
//! * **Gibbu's geometry**: before the render of an avatar that gets a ring its size byte is set
//!   to [`inset_size`]'s (the client's side nearest the box less the ring and the gap on each
//!   side: 32 px box, 24 px picture; 40, 32; 80, 72), so the picture is drawn smaller; after it,
//!   a root of the box's own size (`Builders::centre_in`) holds the picture in its middle and a
//!   round ring of the status colour on its edge. Nothing grows past the avatar's footprint
//!   (#745 drew the ring outside it, 4 to 5 px around). Where the client has no near side (16,
//!   20, 96, 120, 152 px) the picture keeps its size and the ring lies on its edge
//!   (`Builders::centre_over`).
//! * **The dots beside avatars**: a profile's header, the DM rows and the member list's nodes draw
//!   their own status dot next to an `Avatar` that has none ([`dot`]); their metrics are made
//!   empty, for every user.
//!
//! Avatars with no user found and users with no status seen get no ring, and no dot either. Where
//! the status byte was not decoded the ring is drawn and the avatar's own dot stays.
//!
//! The log says once each what the hooks saw (`radial status: …`): the first render of each
//! closure with its name, an avatar it could not read, one with no user (its words, as ViewIcons
//! logs them, and where its id-like words are), a user with no status yet, where the user id was
//! learned, the first dot hidden (with what the status byte held: `0xff` means the avatar draws no dot
//! itself) and the first dot beside an avatar hidden, and the first ring with its geometry. Every
//! [`SUMMARY_EVERY`] ([`SUMMARIES`] times) a line counts the renders per closure, the rings, the
//! users found by the learned id, by an id among the words or by a kept status, the misses, the
//! avatars' own dots hidden and the dots beside avatars emptied.

use crate::found::View;
use crate::hooks::abi::Memory;
use crate::hooks::avatar::{self, AVATAR_AT, Cell, Seen};
use crate::hooks::element::{Block, Builders};
use crate::hooks::guard::LogFn;
use crate::hooks::style::{Border, Hsla, Length, Style};
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use phoecord_plugins::platform_indicators::Status;
use phoecord_plugins::radial_status::{Tone, picture, width};
use std::cell::Cell as StdCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// What the status byte holds for "no status": the render draws no dot.
pub const NO_STATUS: u8 = 0xff;

/// Writes one byte of the client's memory (the status byte); a stand-in in tests.
pub type Poke = fn(usize, u8);

/// Writes `value` at `at` in this process.
pub fn poke(at: usize, value: u8) {
    // SAFETY: `at` is the status byte of an avatar the client is about to render on this thread:
    // inside its cell, which the hook read as not borrowed, and which the client reads only once
    // the render runs, after this write.
    unsafe { (at as *mut u8).write(value) }
}

/// What the avatar's own status byte says, as the client's table names its values (Stable
/// 2.0.101321: `none` 0xff, `online` 0, `idle` 1, `dnd` 2, `offline` 3, `streaming` 4, a table
/// of names and values beside `mana_gpui`'s avatar status). `None` for 0xff and anything else.
pub fn tone_of_byte(byte: u8) -> Option<Tone> {
    match byte {
        0 => Some(Tone::Online),
        1 => Some(Tone::Idle),
        2 => Some(Tone::DoNotDisturb),
        3 => Some(Tone::Offline),
        4 => Some(Tone::Streaming),
        _ => None,
    }
}

/// The ring for an avatar box of `side` pixels and `tone`, after Gibbu's theme: a circle of
/// [`width`] on the box's own edge (nothing grows past the avatar's footprint), centred over the
/// avatar's element; the picture inside is drawn smaller ([`inset_size`]). It never shrinks (in
/// a box narrower than itself it would turn oval, as on #735's profile popout).
pub fn ring(side: u16, tone: Tone) -> Style {
    let side = f32::from(side);
    Style {
        width: Some(Length::Px(side)),
        height: Some(Length::Px(side)),
        min_width: Some(Length::Px(side)),
        min_height: Some(Length::Px(side)),
        shrink: Some(0.0),
        border: Some(Border {
            width: width(side as u16),
            color: Hsla::rgb(tone.rgb(), 1.0),
        }),
        radius: Some(side / 2.0),
        ..Style::default()
    }
}

/// The size index the picture of an avatar box of `side` pixels is drawn at inside its ring:
/// the client's side nearest below Gibbu's inset ([`picture`]: the box less the ring and the gap
/// on each side), within 4 px under it or 2 px over (a gap of 1 to 5 px). `None` where the
/// client has no such side (16, 20, 96, 120 and 152 px): there the picture keeps its size and
/// the ring lies on its edge.
pub fn inset_size(side: u16) -> Option<u8> {
    let target = picture(side);
    avatar::SIDES
        .iter()
        .enumerate()
        .filter(|&(_, &s)| {
            let s = f32::from(s);
            s < f32::from(side) && s >= target - 4.0 && s <= target + 2.0
        })
        .max_by_key(|&(_, &s)| s)
        .and_then(|(i, _)| u8::try_from(i).ok())
}

/// How long a user's last status seen in the model is kept when a later render finds none there
/// (a presence list being replaced): the ring stays steady instead of flickering.
pub const STICKY: Duration = Duration::from_secs(30);
/// How often the hook sums up what it did in `loader.log`, and how many times at most.
pub const SUMMARY_EVERY: Duration = Duration::from_secs(10);
pub const SUMMARIES: usize = 6;
/// Avatars (with different users) that must agree on the user id's place before it is learned.
pub const LEARN_FROM: u32 = 3;
/// The most avatar words looked through for the user id.
const WORDS: usize = 64;

/// The time; a stand-in in tests.
pub type Clock = fn() -> Instant;

thread_local! {
    /// The side and status `before` read, for the `after` of the same render.
    static PENDING: StdCell<Option<(u16, Tone, bool)>> = const { StdCell::new(None) };
}

/// What the hooks of all the avatar closures share: the user id's place in the avatar, learned
/// from the renders whose avatar has a link, the statuses seen, and the counts for the summary.
#[derive(Default)]
pub struct Memo {
    /// Each place an avatar held an id the model has a status for (or its link's user), how many
    /// avatars did, and whether the ids there differed (the viewer's own id, the same in every
    /// avatar, is not a user's place).
    places: HashMap<Place, Seat>,
    /// The place once [`LEARN_FROM`] avatars with different ids agreed on it.
    learned: Option<Place>,
    statuses: HashMap<u64, (Status, Instant)>,
    counts: Counts,
    since: Option<Instant>,
    summaries: usize,
}

/// Where an avatar may keep its user's id: one of its own words, or a word of what one of its
/// words points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Place {
    Word(usize),
    Inner(usize, usize),
}

impl Place {
    fn describe(self) -> String {
        match self {
            Place::Word(i) => format!("+{:#x}", i * 8),
            Place::Inner(i, j) => format!("[+{:#x}]+{:#x}", i * 8, j * 8),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Seat {
    avatars: u32,
    first: u64,
    varied: bool,
}

/// Whether `value` looks like a user's Discord id: past 2^56 (the first users' ids, 2015, are
/// about 8e16; no pointer, and no word of packed small fields, comes near) and below 2^62.
pub fn snowflake(value: u64) -> bool {
    value > 1 << 56 && value < 1 << 62
}

/// The most words of a pointed-at value looked through.
const INNER: usize = 16;

#[derive(Default)]
struct Counts {
    renders: Vec<(View, usize)>,
    rings: usize,
    by_byte: usize,
    inset: usize,
    by_id: usize,
    by_scan: usize,
    kept: usize,
    no_user: usize,
    no_status: usize,
    hidden: usize,
    no_dot: usize,
}

impl Counts {
    fn render(&mut self, view: View) {
        match self.renders.iter_mut().find(|(v, _)| *v == view) {
            Some((_, n)) => *n += 1,
            None => self.renders.push((view, 1)),
        }
    }

    fn line(&self, every: Duration) -> String {
        let renders = self.renders.iter().map(|(_, n)| n).sum::<usize>();
        let views = self
            .renders
            .iter()
            .map(|(v, n)| format!("{} {n}", v.signature()))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "radial status: last {} s: {renders} avatar renders ({views}), {} rings ({} with the \
             picture drawn smaller), {} by the avatar's own status, {} users by the learned id, {} by an id found among the words, {} by a kept status, {} without \
             a user, {} with no status; dots: {} hidden, {} had none, {} beside avatars emptied",
            every.as_secs(),
            self.rings,
            self.inset,
            self.by_byte,
            self.by_id,
            self.by_scan,
            self.kept,
            self.no_user,
            self.no_status,
            self.hidden,
            self.no_dot,
            dot::emptied()
        )
    }
}

/// The ring surface.
pub struct RingHook<M, S> {
    memory: M,
    builders: Builders,
    status: S,
    status_at: Option<usize>,
    poke: Poke,
    cell: Cell,
    log: LogFn,
    clock: Clock,
    memo: Arc<Mutex<Memo>>,
    /// Whether each of [`Said`]'s lines was logged.
    said: Arc<[AtomicBool; SAID]>,
    /// Whether this closure's first render was logged.
    rendered: AtomicBool,
    off: Arc<AtomicBool>,
}

/// The lines the hooks log once each.
#[derive(Clone, Copy)]
enum Said {
    NoAvatar,
    NoLink,
    NoStatus,
    Ring,
    Learned,
    NotLearned,
    Hidden,
    NoDot,
}

const SAID: usize = 8;

impl<M, S> RingHook<M, S>
where
    M: Memory + Send + Sync + 'static,
    S: Fn(u64) -> Option<Status> + Send + Sync + 'static,
{
    /// `status_at`: the avatar's status byte, `None` to leave the client's dot.
    ///
    /// # Safety
    /// `builders` must be the client's own functions (with the style functions), the hook may
    /// run only around the avatar's render closure, on the thread that draws it, with the
    /// [`RenderCall`] of that call, and `poke` must write the client's memory at the address it
    /// is given.
    pub unsafe fn new(
        memory: M,
        builders: Builders,
        status: S,
        status_at: Option<usize>,
        poke: Poke,
        log: LogFn,
    ) -> Self {
        RingHook {
            memory,
            builders,
            status,
            status_at,
            poke,
            cell: Cell::Ref,
            log,
            clock: Instant::now,
            memo: Arc::default(),
            said: Arc::new([const { AtomicBool::new(false) }; SAID]),
            rendered: AtomicBool::new(false),
            off: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Logs `line` the first time `which` is seen by any of the sharing hooks.
    fn once(&self, which: Said, line: impl FnOnce() -> String) {
        if !self.said[which as usize].swap(true, Ordering::AcqRel) {
            (self.log)(&line());
        }
    }

    fn memo(&self) -> std::sync::MutexGuard<'_, Memo> {
        self.memo.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The avatar's words (at most [`WORDS`]).
    fn words(&self, at: usize) -> Vec<usize> {
        let count = (avatar::layout().len / 8).min(WORDS);
        let mut bytes = vec![0u8; count * 8];
        if !self.memory.read(at, &mut bytes) {
            return Vec::new();
        }
        bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|w| u64::from_le_bytes(*w) as usize)
            .collect()
    }

    /// Every id-like value of the avatar at `at`, with its place: its own words, and the first
    /// [`INNER`] words of what each of them points at.
    fn ids(&self, at: usize) -> Vec<(Place, u64)> {
        let words = self.words(at);
        let mut out = Vec::new();
        for (i, &w) in words.iter().enumerate() {
            let w64 = w as u64;
            if snowflake(w64) {
                out.push((Place::Word(i), w64));
                continue;
            }
            if w < 0x1_0000 || w % 8 != 0 {
                continue;
            }
            let mut inner = [0u8; INNER * 8];
            if !self.memory.read(w, &mut inner) {
                continue;
            }
            for (j, v) in inner.as_chunks::<8>().0.iter().enumerate() {
                let v = u64::from_le_bytes(*v);
                if snowflake(v) {
                    out.push((Place::Inner(i, j), v));
                }
            }
        }
        out
    }

    /// The id at `place` in the avatar at `at`.
    fn id_at(&self, at: usize, place: Place) -> Option<u64> {
        let id = match place {
            Place::Word(i) => self.memory.word(at + i * 8)? as u64,
            Place::Inner(i, j) => self.memory.word(self.memory.word(at + i * 8)? + j * 8)? as u64,
        };
        snowflake(id).then_some(id)
    }

    /// Notes that the avatar held a user's id at each of `places`; learns the place once
    /// [`LEARN_FROM`] avatars with different ids agree.
    fn note(&self, places: &[(Place, u64)]) {
        let mut memo = self.memo();
        if memo.learned.is_some() {
            return;
        }
        for &(place, id) in places {
            let seat = memo.places.entry(place).or_insert(Seat {
                avatars: 0,
                first: id,
                varied: false,
            });
            seat.avatars = seat.avatars.saturating_add(1);
            seat.varied |= seat.first != id;
        }
        let learned = memo
            .places
            .iter()
            .filter(|(_, seat)| seat.varied && seat.avatars >= LEARN_FROM)
            .max_by_key(|(place, seat)| (seat.avatars, std::cmp::Reverse(**place)))
            .map(|(place, seat)| (*place, seat.avatars));
        if let Some((place, avatars)) = learned {
            memo.learned = Some(place);
            drop(memo);
            self.once(Said::Learned, || {
                format!(
                    "radial status: an avatar keeps its user's id at {} (learned from {avatars} \
                     avatars with different users)",
                    place.describe()
                )
            });
        }
    }

    /// The avatar's user: its link's, else the id at the learned place, else an id among its
    /// words that the model has a status for (not one that is the same in every avatar).
    fn user_of(&self, at: usize) -> Option<u64> {
        if let Some(picture) = avatar::find_link(&self.memory, at) {
            let places = self
                .ids(at)
                .into_iter()
                .filter(|&(_, id)| id == picture.user)
                .collect::<Vec<_>>();
            self.note(&places);
            return Some(picture.user);
        }
        // The learned place, when the id there has a status (another kind of avatar may keep
        // something else there: then the words are looked through as before learning).
        let learned = self.memo().learned;
        if let Some(user) = learned
            .and_then(|place| self.id_at(at, place))
            .filter(|&id| (self.status)(id).is_some() || self.memo().statuses.contains_key(&id))
        {
            self.memo().counts.by_id += 1;
            return Some(user);
        }
        let ids = self.ids(at);
        let known = ids
            .iter()
            .copied()
            .filter(|&(_, id)| (self.status)(id).is_some())
            .collect::<Vec<_>>();
        self.note(&known);
        let memo = self.memo();
        // A place whose id was the same in several avatars holds no user's id of its own.
        let constant = |place: Place| {
            memo.places
                .get(&place)
                .is_some_and(|seat| !seat.varied && seat.avatars >= LEARN_FROM)
        };
        let user = known
            .iter()
            .find(|(place, _)| !constant(*place))
            .map(|&(_, id)| id);
        drop(memo);
        if user.is_some() {
            self.memo().counts.by_scan += 1;
        } else {
            self.once(Said::NotLearned, || {
                format!(
                    "radial status: an avatar with no link and no id the model knows; its id-like \
                     words are at {}",
                    if ids.is_empty() {
                        "none".to_owned()
                    } else {
                        ids.iter()
                            .map(|(place, _)| place.describe())
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                )
            });
        }
        user
    }

    /// The user's status: the model's, else the last one seen within [`STICKY`].
    fn status_of(&self, user: u64, now: Instant) -> Option<Status> {
        let fresh = (self.status)(user);
        let mut memo = self.memo();
        match fresh {
            Some(status) => {
                memo.statuses.insert(user, (status, now));
                Some(status)
            }
            None => match memo.statuses.get(&user) {
                Some(&(status, seen)) if now.saturating_duration_since(seen) < STICKY => {
                    memo.counts.kept += 1;
                    Some(status)
                }
                Some(_) => {
                    memo.statuses.remove(&user);
                    None
                }
                None => None,
            },
        }
    }

    /// Logs the counts every [`SUMMARY_EVERY`], [`SUMMARIES`] times.
    fn summary(&self, now: Instant) {
        let mut memo = self.memo();
        let since = *memo.since.get_or_insert(now);
        if memo.summaries >= SUMMARIES || now.saturating_duration_since(since) < SUMMARY_EVERY {
            return;
        }
        let line = memo.counts.line(SUMMARY_EVERY);
        memo.counts = Counts::default();
        memo.since = Some(now);
        memo.summaries += 1;
        drop(memo);
        (self.log)(&line);
    }

    /// Rings the avatar at `at` after its render: first its picture is made smaller (its size
    /// byte set to [`inset_size`]'s, where the client has such a side), so the ring and the gap
    /// fit inside the box as in Gibbu's theme.
    fn pend(&self, at: usize, side: u16, tone: Tone) {
        let inset = inset_size(side).is_some_and(|index| {
            (self.poke)(at + avatar::layout().size_at, index);
            true
        });
        if inset {
            self.memo().counts.inset += 1;
        }
        PENDING.with(|p| p.set(Some((side, tone, inset))));
    }

    /// Hides the dot: `0xff` in the status byte; logs once what the byte held, and returns it.
    fn hide_dot(&self, at: usize) -> Option<u8> {
        let byte = self.status_at?;
        let mut was = [0u8; 1];
        let read = self.memory.read(at + byte, &mut was);
        (self.poke)(at + byte, NO_STATUS);
        if read && was[0] == NO_STATUS {
            self.memo().counts.no_dot += 1;
            self.once(Said::NoDot, || {
                format!(
                    "radial status: an avatar's status byte (+{byte:#x}) was already 0xff: the \
                     client draws no dot on it, a dot beside it comes from elsewhere"
                )
            });
        } else {
            self.memo().counts.hidden += 1;
            self.once(Said::Hidden, || {
                format!(
                    "radial status: first dot hidden (status byte +{byte:#x} was {}, now 0xff)",
                    if read {
                        format!("{:#04x}", was[0])
                    } else {
                        "unreadable".to_owned()
                    }
                )
            });
        }
        read.then_some(was[0])
    }
}

impl<M, S> ViewHook for RingHook<M, S>
where
    M: Memory + Send + Sync + 'static,
    S: Fn(u64) -> Option<Status> + Send + Sync + 'static,
{
    fn before(&self, call: &RenderCall) {
        PENDING.with(|p| p.set(None));
        if self.off.load(Ordering::Acquire) {
            return;
        }
        let now = (self.clock)();
        self.summary(now);
        self.memo().counts.render(call.view);
        let read = avatar::avatar_of(&self.memory, call.state, self.cell);
        if !self.rendered.swap(true, Ordering::AcqRel) {
            (self.log)(&format!(
                "radial status: first avatar render ({}, {:?} cell: {})",
                call.view.signature(),
                self.cell,
                match &read {
                    Ok((_, side)) => format!("{side} px"),
                    Err(seen) => format!("{seen:?}"),
                }
            ));
        }
        let (at, side) = match read {
            Ok(read) => read,
            Err(seen) => {
                // An empty or borrowed cell is common; only a size past the table is news.
                if let Seen::OddSize(_) = seen {
                    self.once(Said::NoAvatar, || {
                        format!("radial status: an avatar was not read ({seen:?})")
                    });
                }
                return;
            }
        };
        // The plugin's look has no status dots: the avatar's own goes for every user, as the
        // dots beside avatars do ([`dot`]). What it held is the client's own status for this
        // avatar: the ring's, when it held one.
        if let Some(tone) = self.hide_dot(at).and_then(tone_of_byte) {
            self.memo().counts.by_byte += 1;
            self.pend(at, side, tone);
            return;
        }
        let Some(user) = self.user_of(at) else {
            self.memo().counts.no_user += 1;
            self.once(Said::NoLink, || {
                let start = self
                    .memory
                    .word(call.state)
                    .map(|cell| match self.cell {
                        Cell::Ref => cell + AVATAR_AT,
                        Cell::Plain => cell,
                    })
                    .unwrap_or(0);
                format!(
                    "radial status: an avatar of {side} px holds no user's avatar link (its \
                     words: {})",
                    avatar::word_kinds(&self.memory, start, avatar::layout().len)
                )
            });
            return;
        };
        let Some(status) = self.status_of(user, now) else {
            self.memo().counts.no_status += 1;
            self.once(Said::NoStatus, || {
                format!(
                    "radial status: no status known yet for an avatar's user ({side} px); the \
                     presences come from the gateway (PlatformIndicators' model)"
                )
            });
            return;
        };
        self.pend(at, side, status.into());
    }

    fn after(&self, call: &RenderCall) {
        let Some((side, tone, inset)) = PENDING.with(|p| p.take()) else {
            return;
        };
        let style = ring(side, tone);
        let block = Block {
            style,
            click: None,
            children: &[],
            hover: Default::default(),
            id: None,
        };
        let element = [
            self.memory.word(call.out + 8).unwrap_or(0),
            self.memory.word(call.out + 16).unwrap_or(0),
        ];
        // SAFETY: what `new` requires: the client's builders, right after the avatar's render
        // wrote its element to `out`, on the UI thread.
        let done = unsafe {
            self.builders.block(&block).and_then(|built| {
                // The picture was drawn smaller: the root keeps the box's size.
                let keep = inset.then_some(f32::from(side));
                self.builders
                    .centre_in(&self.memory, call.out, &[built.element], keep)
            })
        };
        match done {
            Ok(true) => {
                self.memo().counts.rings += 1;
                self.once(Said::Ring, || {
                    format!(
                        "radial status: first ring drawn ({side} px, {}; a {side}x{side} px \
                         circle, border {} px #{:06x}, {}, centred over the avatar's element \
                         {:#x} (vtable {:#x}), {})",
                        tone.id(),
                        width(side),
                        tone.rgb(),
                        match inset {
                            true => format!(
                                "the picture drawn at {} px in a {side} px box",
                                inset_size(side)
                                    .and_then(|i| avatar::SIDES.get(usize::from(i)))
                                    .copied()
                                    .unwrap_or(side)
                            ),
                            false => "the picture at its own size".to_owned(),
                        },
                        element[0],
                        element[1],
                        call.view.signature()
                    )
                });
            }
            Ok(false) => self.once(Said::Ring, || {
                "radial status: the ring was built but the avatar's element took no cover"
                    .to_owned()
            }),
            Err(e) => {
                if !self.off.swap(true, Ordering::AcqRel) {
                    (self.log)(&format!("radial status: off ({e:?})"));
                }
            }
        }
    }
}

/// The avatar closures the ring is on, with how each keeps the avatar: [`View::Avatar`] and its
/// twin ([`View::Avatar2`], Linux 2.0.101321) in a `RefCell`, and the two that keep it in a plain
/// cell ([`View::Avatar3`], [`View::Avatar4`]), on every OS: on Windows Stable 2.0.101321 the
/// member list's, the DM list's and the messages' avatars are drawn through those two. A closure
/// a build does not have is turned off by the view wrap, which logs it (`view wrap:
/// avatar_render_N off (…)`).
pub const VIEWS: [(View, Cell); 4] = [
    (View::Avatar, Cell::Ref),
    (View::Avatar2, Cell::Ref),
    (View::Avatar3, Cell::Plain),
    (View::Avatar4, Cell::Plain),
];

/// Registers the surface on [`VIEWS`].
///
/// # Safety
/// As [`RingHook::new`].
pub unsafe fn add<M, S>(
    hooks: &mut ViewHooks,
    memory: M,
    builders: Builders,
    status: S,
    status_at: Option<usize>,
    log: LogFn,
) where
    M: Memory + Clone + Send + Sync + 'static,
    S: Fn(u64) -> Option<Status> + Clone + Send + Sync + 'static,
{
    // One memo, one set of once-lines and one off switch for every closure: an avatar may be
    // drawn by any of them, and what is learned or decided holds for all.
    let memo: Arc<Mutex<Memo>> = Arc::default();
    let said = Arc::new([const { AtomicBool::new(false) }; SAID]);
    let off = Arc::new(AtomicBool::new(false));
    for (view, cell) in VIEWS {
        // SAFETY: forwarded from the caller's contract; `poke` writes this process.
        let mut hook = unsafe {
            RingHook::new(
                memory.clone(),
                builders,
                status.clone(),
                status_at,
                poke,
                log.clone(),
            )
        };
        hook.cell = cell;
        hook.memo = memo.clone();
        hook.said = said.clone();
        hook.off = off.clone();
        hooks.add(view, hook);
    }
}

/// The status dots drawn beside an avatar rather than by it (a profile's header, the DM rows, the
/// member list's nodes on Stable 2.0.101321): each takes its place and size from one function,
/// `metrics(out: &mut [f32; 5], size: u8, bool, bool) -> out` (sigs' `status_dot_metrics`): its
/// place, width, height and corner radius. The detour lets it run and then gives the dot no width,
/// height or radius, so it is drawn as nothing; the avatar's own dot is hidden through its status
/// byte instead. The ring stands for the status where the user's is known; elsewhere the dot is
/// gone without one (the plugin's look: no status dots).
pub mod dot {
    /// The metrics' floats: x, y, width, height, radius.
    pub const FLOATS: usize = 5;

    /// The metrics with the dot made empty: its place kept, no size.
    pub fn hidden(mut metrics: [f32; FLOATS]) -> [f32; FLOATS] {
        metrics[2] = 0.0;
        metrics[3] = 0.0;
        metrics[4] = 0.0;
        metrics
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    pub use install::prepare;

    /// How many dots beside avatars the detour emptied since the last call (0 where it is not
    /// in place).
    pub fn emptied() -> usize {
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            install::EMPTIED.swap(0, std::sync::atomic::Ordering::Relaxed)
        }
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        {
            0
        }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    mod install {
        use super::{FLOATS, hidden};
        use crate::hook::{HookError, HookSet};
        use crate::hooks::guard::LogFn;
        use std::sync::OnceLock;
        use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

        /// `metrics(out, size, bool, bool) -> out`, Win64.
        type MetricsFn = unsafe extern "C" fn(*mut f32, u8, u8, u8) -> *mut f32;

        static ORIGINAL: OnceLock<MetricsFn> = OnceLock::new();
        pub(super) static EMPTIED: AtomicUsize = AtomicUsize::new(0);
        static LOG: OnceLock<LogFn> = OnceLock::new();
        static SIZES: AtomicU32 = AtomicU32::new(0);

        /// Adds the detour over the metrics at `target` to `set` (installed with the set).
        ///
        /// # Safety
        /// `target` must be the status dot's metrics the structural locator found in this
        /// image: a Win64 function of [`MetricsFn`]'s signature that writes five `f32`s to `out`.
        pub unsafe fn prepare(
            set: &mut HookSet,
            target: usize,
            log: LogFn,
        ) -> Result<(), HookError> {
            // SAFETY: forwarded from the caller's contract; the detour has the signature and ABI
            // of the function it replaces.
            let hook = unsafe { set.add(target as *const (), metrics as MetricsFn as *const ()) }?;
            // SAFETY: the trampoline runs the original with its own signature.
            let original = unsafe { std::mem::transmute::<*const (), MetricsFn>(hook.original()) };
            let _ = ORIGINAL.set(original);
            let _ = LOG.set(log);
            Ok(())
        }

        unsafe extern "C" fn metrics(out: *mut f32, size: u8, a: u8, b: u8) -> *mut f32 {
            let Some(original) = ORIGINAL.get() else {
                return out;
            };
            // SAFETY: the client's own call, passed on unchanged; the original writes the five
            // floats at `out`.
            let ret = unsafe { original(out, size, a, b) };
            if out.is_null() {
                return ret;
            }
            // SAFETY: `out` is the client's `[f32; 5]` the original has just written; it is only
            // read and written back whole, on the calling thread.
            unsafe {
                let floats = out.cast::<[f32; FLOATS]>();
                let was = floats.read_unaligned();
                floats.write_unaligned(hidden(was));
                EMPTIED.fetch_add(1, Ordering::Relaxed);
                // Once per size index (16 of them): which avatars' dots go through here.
                let bit = 1u32 << (size & 31);
                if SIZES.fetch_or(bit, Ordering::AcqRel) & bit == 0
                    && let Some(log) = LOG.get()
                {
                    log(&format!(
                        "radial status: a status dot beside an avatar hidden (size index \
                         {size}, first of its size; it was {:.1}x{:.1} px at {:.1}, {:.1})",
                        was[2], was[3], was[0], was[1]
                    ));
                }
            }
            ret
        }
    }
}

/// The status the built-in `radial_status` reads: PlatformIndicators' presence model.
pub fn plugin_status(user: u64) -> Option<Status> {
    phoecord_plugins::platform_indicators::shared_presences().status(user)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::avatar::{AVATAR_AT, AVATAR_LEN, SIZE_AT};
    use crate::hooks::element::stand_in;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    const USER: u64 = 715_548_813_896_581_222;
    const LINK: &str = "https://cdn.discordapp.com/avatars/715548813896581222/a_0f9e.webp?size=40";
    const STATE: usize = 0x1000;
    const CELL: usize = 0x2000;
    const TEXT: usize = 0x9000;
    const STATUS_AT: usize = 0x175;

    #[derive(Default, Clone)]
    struct Bytes(HashMap<usize, u8>);

    impl Bytes {
        fn put(&mut self, at: usize, bytes: &[u8]) {
            for (i, b) in bytes.iter().enumerate() {
                self.0.insert(at + i, *b);
            }
        }
        fn put_word(&mut self, at: usize, w: u64) {
            self.put(at, &w.to_le_bytes());
        }
    }

    impl Memory for Bytes {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            buf.iter_mut().enumerate().all(|(i, b)| {
                self.0.get(&(addr + i)).is_some_and(|v| {
                    *b = *v;
                    true
                })
            })
        }
    }

    /// A 40 px avatar (size index 4) whose link is at its fourth word.
    fn avatar(link: &str) -> Bytes {
        let mut m = Bytes::default();
        m.put_word(STATE, CELL as u64);
        m.put_word(CELL, 0);
        let avatar = CELL + AVATAR_AT;
        m.put(avatar, &[0u8; AVATAR_LEN]);
        m.put(avatar + SIZE_AT, &[4]);
        // No status of its own: the avatar's dot is drawn beside it, or not at all.
        m.put(avatar + STATUS_AT, &[NO_STATUS]);
        m.put_word(avatar + 3 * 8, TEXT as u64);
        m.put_word(avatar + 4 * 8, link.len() as u64);
        m.put(TEXT, link.as_bytes());
        m
    }

    /// The same avatar in a plain `Option` cell (`avatar_render_3`/`_4`): no borrow flag, the
    /// avatar from the cell's start.
    fn plain_avatar(link: &str) -> Bytes {
        let mut m = Bytes::default();
        m.put_word(STATE, CELL as u64);
        m.put(CELL, &[0u8; AVATAR_LEN]);
        m.put(CELL + SIZE_AT, &[4]);
        m.put(CELL + STATUS_AT, &[NO_STATUS]);
        m.put_word(CELL + 3 * 8, TEXT as u64);
        m.put_word(CELL + 4 * 8, link.len() as u64);
        m.put(TEXT, link.as_bytes());
        m
    }

    thread_local! {
        /// The bytes `record` was asked to write, per test thread (tests run in parallel).
        static POKED: std::cell::RefCell<Vec<(usize, u8)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn record(at: usize, value: u8) {
        POKED.with(|p| p.borrow_mut().push((at, value)));
    }

    fn poked() -> Vec<(usize, u8)> {
        POKED.with(|p| std::mem::take(&mut *p.borrow_mut()))
    }

    fn call(out: usize) -> RenderCall {
        call_on(View::Avatar, out)
    }

    fn call_on(view: View, out: usize) -> RenderCall {
        RenderCall {
            view,
            out,
            state: STATE,
            window: 0,
            cx: 0,
        }
    }

    fn hook(
        m: Bytes,
        status: fn(u64) -> Option<Status>,
    ) -> RingHook<Bytes, fn(u64) -> Option<Status>> {
        let log: LogFn = Arc::new(|_| {});
        // SAFETY: the stand-in builders over buffers of this test; `record` writes nothing.
        unsafe { RingHook::new(m, stand_in::BUILDERS, status, Some(STATUS_AT), record, log) }
    }

    #[test]
    fn a_user_with_a_status_loses_the_dot_and_gets_a_ring() {
        let original = [0x11usize, 0x22, 0x33, 0];
        let mut out = original;
        let at = (&raw mut out) as usize;
        let mut m = avatar(LINK);
        for (i, w) in original.iter().enumerate() {
            m.put_word(at + 8 * i, *w as u64);
        }
        poked();
        let h = hook(m, |u| (u == USER).then_some(Status::Idle));
        stand_in::take();
        h.before(&call(at));
        h.after(&call(at));
        let calls = stand_in::take();
        assert!(poked().contains(&(CELL + AVATAR_AT + STATUS_AT, NO_STATUS)));
        assert_ne!(out, original, "the avatar is covered");
        assert!(calls.iter().any(|c| matches!(
            c,
            stand_in::Call::Push {
                child: [0x11, 0x22, 0x33, 0],
                ..
            }
        )));
    }

    #[test]
    fn an_avatar_in_a_plain_cell_loses_the_dot_and_gets_a_ring() {
        let original = [0x44usize, 0x55, 0x66, 0];
        let mut out = original;
        let at = (&raw mut out) as usize;
        let mut m = plain_avatar(LINK);
        for (i, w) in original.iter().enumerate() {
            m.put_word(at + 8 * i, *w as u64);
        }
        poked();
        let mut h = hook(m, |u| (u == USER).then_some(Status::Online));
        h.cell = Cell::Plain;
        stand_in::take();
        h.before(&call_on(View::Avatar3, at));
        h.after(&call_on(View::Avatar3, at));
        stand_in::take();
        // The dot goes, and the 40 px picture is drawn at 32 px (size index 3) inside the ring.
        assert_eq!(
            poked(),
            [(CELL + STATUS_AT, NO_STATUS), (CELL + SIZE_AT, 3)]
        );
        assert_ne!(out, original, "the avatar is covered");
    }

    #[test]
    fn an_empty_plain_cell_is_left_alone() {
        let mut m = plain_avatar(LINK);
        m.put_word(CELL, u64::MAX - 1);
        poked();
        let mut h = hook(m, |_| Some(Status::Online));
        h.cell = Cell::Plain;
        stand_in::take();
        h.before(&call_on(View::Avatar4, 0x7000));
        h.after(&call_on(View::Avatar4, 0x7000));
        assert!(poked().is_empty());
        assert!(stand_in::take().is_empty());
    }

    #[test]
    fn the_ring_is_on_every_avatar_closure_on_every_os() {
        let mut hooks = ViewHooks::new();
        let log: LogFn = Arc::new(|_| {});
        // SAFETY: registered only, never run.
        unsafe {
            add(
                &mut hooks,
                Bytes::default(),
                stand_in::BUILDERS,
                |_| None,
                Some(STATUS_AT),
                log,
            );
        }
        assert_eq!(
            hooks.views(),
            [View::Avatar, View::Avatar2, View::Avatar3, View::Avatar4]
        );
        assert!(
            VIEWS.iter().all(|&(view, cell)| (cell == Cell::Plain)
                == matches!(view, View::Avatar3 | View::Avatar4))
        );
    }

    #[test]
    fn no_status_or_no_link_leaves_the_avatar_alone() {
        for (m, status) in [
            (avatar(LINK), (|_| None) as fn(u64) -> Option<Status>),
            (
                avatar("https://cdn.discordapp.com/embed/avatars/1.png?size=40&xxxxxxxxxxxx"),
                |_| Some(Status::Online),
            ),
            (Bytes::default(), |_| Some(Status::Online)),
        ] {
            poked();
            let readable = m.0.contains_key(&STATE);
            let h = hook(m, status);
            stand_in::take();
            h.before(&call(0x7000));
            h.after(&call(0x7000));
            // The avatar's own dot goes whoever it is; no ring without a user and a status.
            let expected = if readable {
                vec![(CELL + AVATAR_AT + STATUS_AT, NO_STATUS)]
            } else {
                Vec::new()
            };
            assert_eq!(poked(), expected);
            assert!(stand_in::take().is_empty());
        }
    }

    #[test]
    fn what_the_hook_saw_is_logged_once_each() {
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let log: LogFn = {
            let lines = lines.clone();
            Arc::new(move |l: &str| lines.lock().unwrap().push(l.to_owned()))
        };
        let say = |m: Bytes, status: fn(u64) -> Option<Status>| {
            // SAFETY: as in `hook`.
            let h = unsafe {
                RingHook::new(
                    m,
                    stand_in::BUILDERS,
                    status,
                    Some(STATUS_AT),
                    record,
                    log.clone(),
                )
            };
            for _ in 0..3 {
                h.before(&call(0x7000));
                h.after(&call(0x7000));
            }
            stand_in::take();
            std::mem::take(&mut *lines.lock().unwrap())
        };
        let no_status = say(avatar(LINK), |_| None);
        assert_eq!(no_status.len(), 3, "{no_status:?}");
        assert!(
            no_status[0].contains("first avatar render (avatar_render, Ref cell: 40 px)"),
            "{no_status:?}"
        );
        assert!(no_status[1].contains("status byte (+0x175) was already 0xff"));
        assert!(no_status[2].contains("no status known yet"));
        let no_link = say(
            avatar("https://cdn.discordapp.com/embed/avatars/1.png?size=40&xxxxxxxxxxxx"),
            |_| Some(Status::Online),
        );
        assert_eq!(no_link.len(), 4, "{no_link:?}");
        assert!(
            no_link[2].contains("no link and no id the model knows; its id-like words are at none"),
            "{no_link:?}"
        );
        assert!(no_link[3].contains("holds no user's avatar link"));
        let empty = say(Bytes::default(), |_| Some(Status::Online));
        assert_eq!(empty.len(), 1, "{empty:?}");
        assert!(empty[0].contains("NoAvatar"), "{empty:?}");
    }

    /// Where the stand-in avatars keep their user's id, when they do: behind a pointer at
    /// word 9 (as `[+0x48]+0x10`), and the viewer's id at word 12 of every avatar.
    const ID_PTR: usize = 9;
    const ID_INNER: usize = 0x2_0000;
    const ME: u64 = 1_219_803_151_180_370_021;
    const OTHER: u64 = 1_446_978_881_566_412_850;

    fn holding(link: &str, user: u64) -> Bytes {
        let mut m = avatar(link);
        let at = CELL + AVATAR_AT;
        m.put_word(at + ID_PTR * 8, ID_INNER as u64);
        m.put(ID_INNER, &[0u8; 16 * 8]);
        m.put_word(ID_INNER + 2 * 8, user);
        m.put_word(at + 12 * 8, ME);
        m
    }

    /// One render of `h` into a real element slot (the stand-in builders write it); the pokes.
    fn render(h: &mut RingHook<Bytes, fn(u64) -> Option<Status>>) -> Vec<(usize, u8)> {
        let mut out = [0x11usize, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        for (i, w) in out.iter().enumerate() {
            h.memory.put_word(at + 8 * i, *w as u64);
        }
        poked();
        h.before(&call(at));
        h.after(&call(at));
        stand_in::take();
        assert!(!h.off.load(Ordering::Acquire), "the hook stays on");
        poked()
    }

    fn lines_of(lines: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        std::mem::take(&mut *lines.lock().unwrap())
    }

    fn logging() -> (LogFn, Arc<Mutex<Vec<String>>>) {
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let log: LogFn = {
            let lines = lines.clone();
            Arc::new(move |l: &str| lines.lock().unwrap().push(l.to_owned()))
        };
        (log, lines)
    }

    #[test]
    fn an_avatar_without_a_link_is_known_by_an_id_among_its_words_then_by_the_learned_place() {
        const NO_LINK: &str = "https://cdn.discordapp.com/embed/avatars/1.png?size=40&xxxxxxxxxxxx";
        let (log, lines) = logging();
        // SAFETY: as in `hook`.
        let mut h = unsafe {
            RingHook::new(
                holding(NO_LINK, USER),
                stand_in::BUILDERS,
                (|u| [USER, OTHER, ME].contains(&u).then_some(Status::Idle))
                    as fn(u64) -> Option<Status>,
                Some(STATUS_AT),
                record,
                log,
            )
        };
        let rings = |h: &mut RingHook<Bytes, fn(u64) -> Option<Status>>| {
            let before = h.memo().counts.rings;
            render(h);
            h.memo().counts.rings - before
        };
        // Found by the scan before anything is learned (the viewer's id comes later in the words).
        assert_eq!(rings(&mut h), 1);
        assert_eq!(h.memo().counts.by_scan, 1);
        for user in [OTHER, USER] {
            h.memory = holding(NO_LINK, user);
            assert_eq!(rings(&mut h), 1);
        }
        // Three avatars, two users at `[+0x48]+0x10`; the viewer's id never varied.
        assert_eq!(h.memo().learned, Some(Place::Inner(ID_PTR, 2)));
        assert!(
            lines_of(&lines)
                .iter()
                .any(|l| l.contains("user's id at [+0x48]+0x10 (learned from 3 avatars")),
        );
        h.memory = holding(NO_LINK, OTHER);
        assert_eq!(rings(&mut h), 1);
        assert_eq!(h.memo().counts.by_id, 1);
    }

    #[test]
    fn a_place_that_holds_the_same_id_in_every_avatar_is_not_the_users() {
        const NO_LINK: &str = "https://cdn.discordapp.com/embed/avatars/1.png?size=40&xxxxxxxxxxxx";
        let (log, _lines) = logging();
        // Only the viewer has a status: the scan finds `ME` in every avatar.
        // SAFETY: as in `hook`.
        let mut h = unsafe {
            RingHook::new(
                holding(NO_LINK, USER),
                stand_in::BUILDERS,
                (|u| (u == ME).then_some(Status::Online)) as fn(u64) -> Option<Status>,
                Some(STATUS_AT),
                record,
                log,
            )
        };
        for _ in 0..LEARN_FROM {
            render(&mut h);
        }
        assert_eq!(h.memo().learned, None);
        let before = h.memo().counts.rings;
        render(&mut h);
        assert_eq!(h.memo().counts.rings, before, "no ring by the viewer's id");
    }

    #[test]
    fn ids_are_told_from_pointers() {
        assert!(snowflake(USER));
        assert!(snowflake(ME));
        assert!(!snowflake(0x7ff6_1234_5678));
        assert!(!snowflake(u64::MAX - 1));
        // A word of packed bytes (the status byte and the size byte side by side).
        assert!(!snowflake(0x0004_ff00_0000_0000));
    }

    thread_local! {
        static KNOWN: StdCell<bool> = const { StdCell::new(true) };
        static NOW: StdCell<Option<Instant>> = const { StdCell::new(None) };
    }

    fn now() -> Instant {
        NOW.with(|n| *n.get().get_or_insert_with(Instant::now))
    }

    fn later(by: Duration) {
        NOW.with(|n| n.set(Some(now() + by)));
    }

    #[test]
    fn a_status_missing_on_one_render_keeps_the_last_one_for_a_while() {
        let (log, lines) = logging();
        // SAFETY: as in `hook`.
        let mut h = unsafe {
            RingHook::new(
                avatar(LINK),
                stand_in::BUILDERS,
                (|_| KNOWN.with(|k| k.get()).then_some(Status::Online))
                    as fn(u64) -> Option<Status>,
                Some(STATUS_AT),
                record,
                log,
            )
        };
        h.clock = now;
        // The rings of one render (a summary in between starts the count again).
        let rings = |h: &mut RingHook<Bytes, fn(u64) -> Option<Status>>| {
            let before = h.memo().counts.rings;
            render(h);
            let after = h.memo().counts.rings;
            if after >= before {
                after - before
            } else {
                after
            }
        };
        KNOWN.with(|k| k.set(true));
        assert_eq!(rings(&mut h), 1);
        KNOWN.with(|k| k.set(false));
        later(Duration::from_secs(5));
        assert_eq!(rings(&mut h), 1, "kept");
        later(STICKY);
        assert_eq!(rings(&mut h), 0, "gone after a while");
        // That render came past the summary's interval: the counts of the two before it.
        let summary = lines_of(&lines);
        let summary = summary
            .iter()
            .find(|l| l.contains("avatar renders"))
            .unwrap();
        assert!(
            summary.contains("2 avatar renders (avatar_render 2), 2 rings"),
            "{summary}"
        );
        assert!(summary.contains("1 by a kept status"), "{summary}");
        assert!(summary.contains("0 hidden, 2 had none"), "{summary}");
    }

    #[test]
    fn the_dot_hiding_says_what_the_status_byte_held() {
        let (log, lines) = logging();
        let at = CELL + AVATAR_AT;
        for (byte, says) in [(2u8, "was 0x02, now 0xff"), (NO_STATUS, "was already 0xff")] {
            let mut m = avatar(LINK);
            m.put(at + STATUS_AT, &[byte]);
            // SAFETY: as in `hook`.
            let mut h = unsafe {
                RingHook::new(
                    m,
                    stand_in::BUILDERS,
                    (|_| Some(Status::Online)) as fn(u64) -> Option<Status>,
                    Some(STATUS_AT),
                    record,
                    log.clone(),
                )
            };
            render(&mut h);
            let lines = lines_of(&lines);
            assert!(lines.iter().any(|l| l.contains(says)), "{lines:?}");
        }
    }

    #[test]
    fn the_avatars_own_status_rings_it_without_a_user() {
        const NO_LINK: &str = "https://cdn.discordapp.com/embed/avatars/1.png?size=40&xxxxxxxxxxxx";
        for (byte, tone) in [
            (0u8, Tone::Online),
            (1, Tone::Idle),
            (2, Tone::DoNotDisturb),
            (3, Tone::Offline),
            (4, Tone::Streaming),
        ] {
            let mut m = plain_avatar(NO_LINK);
            m.put(CELL + STATUS_AT, &[byte]);
            // No user and no model: the byte alone decides.
            let mut h = hook(m, |_| None);
            h.cell = Cell::Plain;
            assert_eq!(
                render(&mut h),
                [(CELL + STATUS_AT, NO_STATUS), (CELL + SIZE_AT, 3)]
            );
            assert_eq!(h.memo().counts.by_byte, 1, "{tone:?}");
            assert_eq!(h.memo().counts.inset, 1, "{tone:?}");
            assert_eq!(h.memo().counts.rings, 1, "{tone:?}");
            assert_eq!(tone_of_byte(byte), Some(tone));
        }
        assert_eq!(tone_of_byte(NO_STATUS), None);
        assert_eq!(tone_of_byte(5), None);
        assert_eq!(
            ring(32, Tone::Offline).border.unwrap().color,
            Hsla::rgb(0x80848e, 1.0)
        );
    }

    #[test]
    fn the_picture_is_drawn_at_the_clients_side_nearest_gibbus_inset() {
        // (box, picture): the box less a 2 px ring and a 2 px gap (3 px from 80 px up) on each
        // side, at the client's nearest side.
        let at = |side: u16| inset_size(side).map(|i| avatar::SIDES[usize::from(i)]);
        assert_eq!(at(16), None);
        assert_eq!(at(20), None);
        assert_eq!(at(24), Some(16));
        assert_eq!(at(32), Some(24));
        assert_eq!(at(40), Some(32));
        assert_eq!(at(48), Some(40));
        assert_eq!(at(56), Some(48));
        assert_eq!(at(72), Some(60));
        assert_eq!(at(80), Some(72));
        // No side of the client's near enough: the picture keeps its size.
        assert_eq!(at(96), None);
        assert_eq!(at(120), None);
        assert_eq!(at(152), None);
    }

    #[test]
    fn a_dot_beside_an_avatar_keeps_its_place_and_loses_its_size() {
        assert_eq!(
            dot::hidden([28.0, 28.0, 12.0, 12.0, 6.0]),
            [28.0, 28.0, 0.0, 0.0, 0.0]
        );
    }

    #[test]
    fn the_ring_is_as_large_as_the_avatar_and_round() {
        // On the 40 px box's own edge: 40 px across, round, never shrunk.
        let style = ring(40, Tone::DoNotDisturb);
        assert_eq!(style.width, Some(Length::Px(40.0)));
        assert_eq!(style.height, Some(Length::Px(40.0)));
        assert_eq!(style.min_width, Some(Length::Px(40.0)));
        assert_eq!(style.shrink, Some(0.0));
        assert_eq!(style.radius, Some(20.0));
        let border = style.border.unwrap();
        assert_eq!(border.width, 2.0);
        assert_eq!(border.color, Hsla::rgb(0xf23f43, 1.0));
    }
}
