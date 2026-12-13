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
//!   the size byte) and its user from its picture's link ([`avatar::find_link`], as ViewIcons
//!   reads it). From the avatars with a link the hooks learn where the avatar keeps its user's id
//!   ([`LEARN_FROM`] of them agree on a word); an avatar with no link is then read there, so the
//!   same user gets the same answer whatever its picture holds on that frame.
//!   A user with a status (the model's, else the last one seen within [`STICKY`], so a presence
//!   list being replaced does not make the ring flicker) gets `0xff` in the avatar's status byte
//!   ([`avatar::Layout::status_at`], decoded from the render's code), the `None` the render draws
//!   no status dot for.
//! * **After the render** a round ring of the status colour, as large as the avatar, is centred
//!   over its element ([`Builders::centre_over`]: a root as large as the element, not as its
//!   parent, so a profile's avatar with its cut-out border keeps the ring on the picture). It
//!   takes no room in the layout. Live on 1.0.4+#733 the ring sat at the top left of the avatar's
//!   parent ([`Builders::cover`]'s root fills the parent): off the picture in a profile, and in
//!   the member list's rows wherever the row put it.
//! * **The dots beside avatars**: a profile's header, the DM rows and the member list's nodes draw
//!   their own status dot next to an `Avatar` that has none ([`dot`]); their metrics are made
//!   empty, for every user.
//!
//! Avatars with no user (Discord's default pictures, before the id is learned) and users with no
//! status seen keep the avatar's own look. Where the status byte was not decoded the ring is drawn
//! and the avatar's own dot stays.
//!
//! The log says once each what the hooks saw (`radial status: …`): the first render of each
//! closure with its name, an avatar it could not read, one with no user (its words, as ViewIcons
//! logs them), a user with no status yet, where the user id was learned (or that no word holds
//! it), the first dot hidden (with what the status byte held: `0xff` means the avatar draws no dot
//! itself) and the first dot beside an avatar hidden, and the first ring with its geometry. Every
//! [`SUMMARY_EVERY`] ([`SUMMARIES`] times) a line counts the renders per closure, the rings, the
//! users found by the learned id or a kept status, the misses and the dots hidden.

use crate::found::View;
use crate::hooks::abi::Memory;
use crate::hooks::avatar::{self, AVATAR_AT, Cell, Seen};
use crate::hooks::element::{Block, Builders};
use crate::hooks::guard::LogFn;
use crate::hooks::style::{Border, Hsla, Length, Style};
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use phoecord_plugins::platform_indicators::Status;
use phoecord_plugins::radial_status::{color, width};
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

/// The ring for an avatar of `side` pixels and `status`.
pub fn ring(side: u16, status: Status) -> Style {
    let side = f32::from(side);
    Style {
        width: Some(Length::Px(side)),
        height: Some(Length::Px(side)),
        border: Some(Border {
            width: width(side as u16),
            color: Hsla::rgb(color(status), 1.0),
        }),
        radius: Some(side / 2.0),
        ..Style::default()
    }
}

/// How long a user's last status seen in the model is kept when a later render finds none there
/// (a presence list being replaced): the ring stays steady instead of flickering.
pub const STICKY: Duration = Duration::from_secs(30);
/// How often the hook sums up what it did in `loader.log`, and how many times at most.
pub const SUMMARY_EVERY: Duration = Duration::from_secs(10);
pub const SUMMARIES: usize = 6;
/// Renders with a link the user id's place in the avatar is learned from.
pub const LEARN_FROM: u32 = 3;
/// The most avatar words looked through for the user id.
const WORDS: usize = 64;

/// The time; a stand-in in tests.
pub type Clock = fn() -> Instant;

thread_local! {
    /// The side and status `before` read, for the `after` of the same render.
    static PENDING: StdCell<Option<(u16, Status)>> = const { StdCell::new(None) };
}

/// What the hooks of all the avatar closures share: the user id's place in the avatar, learned
/// from the renders whose avatar has a link, the statuses seen, and the counts for the summary.
#[derive(Default)]
pub struct Memo {
    /// The words equal to the user's id on every render with a link so far (bit `i`: word `i`).
    mask: u64,
    links: u32,
    /// `Some(offset)` once learned.
    user_at: Option<usize>,
    statuses: HashMap<u64, (Status, Instant)>,
    counts: Counts,
    since: Option<Instant>,
    summaries: usize,
}

#[derive(Default)]
struct Counts {
    renders: Vec<(View, usize)>,
    rings: usize,
    by_id: usize,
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
            "radial status: last {} s: {renders} avatar renders ({views}), {} rings, {} users by \
             the learned id, {} by a kept status, {} without a user, {} with no status; dots: {} \
             hidden, {} had none",
            every.as_secs(),
            self.rings,
            self.by_id,
            self.kept,
            self.no_user,
            self.no_status,
            self.hidden,
            self.no_dot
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

    /// Learns where the avatar keeps its user's id from a render whose link named `user`.
    fn learn(&self, at: usize, user: u64) {
        let bits = self
            .words(at)
            .iter()
            .enumerate()
            .filter(|(_, w)| **w as u64 == user)
            .fold(0u64, |mask, (i, _)| mask | 1 << i);
        let mut memo = self.memo();
        memo.mask = if memo.links == 0 {
            bits
        } else {
            memo.mask & bits
        };
        memo.links = memo.links.saturating_add(1);
        let (mask, links) = (memo.mask, memo.links);
        memo.user_at =
            (links >= LEARN_FROM && mask != 0).then(|| mask.trailing_zeros() as usize * 8);
        let user_at = memo.user_at;
        drop(memo);
        match user_at {
            Some(off) => self.once(Said::Learned, || {
                format!(
                    "radial status: an avatar keeps its user's id at +{off:#x} (learned from \
                     {links} avatars with a link); avatars without a link are read there"
                )
            }),
            None if mask == 0 && links >= LEARN_FROM => self.once(Said::NotLearned, || {
                "radial status: no avatar word holds its user's id: only avatars with a link of \
                 their own get a ring"
                    .to_owned()
            }),
            None => {}
        }
    }

    /// The user of an avatar with no link, at the learned place.
    fn learned_user(&self, at: usize) -> Option<u64> {
        let off = self.memo().user_at?;
        let id = self.memory.word(at + off)? as u64;
        // A snowflake: past 2015 and below the sign bit.
        (id > 1 << 40 && id < 1 << 62).then_some(id)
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

    /// Hides the dot: `0xff` in the status byte; logs once what the byte held.
    fn hide_dot(&self, at: usize) {
        let Some(byte) = self.status_at else {
            return;
        };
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
        let user = match avatar::find_link(&self.memory, at) {
            Some(picture) => {
                self.learn(at, picture.user);
                Some(picture.user)
            }
            None => {
                let user = self.learned_user(at);
                if user.is_some() {
                    self.memo().counts.by_id += 1;
                }
                user
            }
        };
        let Some(user) = user else {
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
        self.hide_dot(at);
        PENDING.with(|p| p.set(Some((side, status))));
    }

    fn after(&self, call: &RenderCall) {
        let Some((side, status)) = PENDING.with(|p| p.take()) else {
            return;
        };
        let style = ring(side, status);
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
                self.builders
                    .centre_over(&self.memory, call.out, &[built.element])
            })
        };
        match done {
            Ok(true) => {
                self.memo().counts.rings += 1;
                self.once(Said::Ring, || {
                    format!(
                        "radial status: first ring drawn ({side} px, {}; a {side}x{side} px div, \
                         border {} px #{:06x}, radius {}, centred over the avatar's element \
                         {:#x} (vtable {:#x}) in a root as large as it, {})",
                        status.id(),
                        width(side),
                        color(status),
                        f32::from(side) / 2.0,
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

    #[cfg(all(windows, target_arch = "x86_64"))]
    mod install {
        use super::{FLOATS, hidden};
        use crate::hook::{HookError, HookSet};
        use crate::hooks::guard::LogFn;
        use std::sync::OnceLock;
        use std::sync::atomic::{AtomicBool, Ordering};

        /// `metrics(out, size, bool, bool) -> out`, Win64.
        type MetricsFn = unsafe extern "C" fn(*mut f32, u8, u8, u8) -> *mut f32;

        static ORIGINAL: OnceLock<MetricsFn> = OnceLock::new();
        static LOG: OnceLock<LogFn> = OnceLock::new();
        static SAID: AtomicBool = AtomicBool::new(false);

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
                if !SAID.swap(true, Ordering::AcqRel)
                    && let Some(log) = LOG.get()
                {
                    log(&format!(
                        "radial status: first status dot beside an avatar hidden (size index \
                         {size}, it was {:.1}x{:.1} px at {:.1}, {:.1})",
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
        assert_eq!(poked(), [(CELL + STATUS_AT, NO_STATUS)]);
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
            let h = hook(m, status);
            stand_in::take();
            h.before(&call(0x7000));
            h.after(&call(0x7000));
            assert!(poked().is_empty());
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
        assert!(no_status[1].contains("no status known yet"));
        // The link's id is in no word of this avatar: said once three links are seen.
        assert!(no_status[2].contains("no avatar word holds its user's id"));
        let no_link = say(
            avatar("https://cdn.discordapp.com/embed/avatars/1.png?size=40&xxxxxxxxxxxx"),
            |_| Some(Status::Online),
        );
        assert_eq!(no_link.len(), 2, "{no_link:?}");
        assert!(no_link[1].contains("holds no user's avatar link"));
        let empty = say(Bytes::default(), |_| Some(Status::Online));
        assert_eq!(empty.len(), 1, "{empty:?}");
        assert!(empty[0].contains("NoAvatar"), "{empty:?}");
    }

    /// Where the stand-in avatars keep their user's id, when they do.
    const ID_WORD: usize = 9;

    fn with_id(mut m: Bytes, avatar: usize) -> Bytes {
        m.put_word(avatar + ID_WORD * 8, USER);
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
    fn the_user_id_is_learned_from_linked_avatars_and_read_where_there_is_no_link() {
        let (log, lines) = logging();
        let avatar_at = CELL + AVATAR_AT;
        // SAFETY: as in `hook`.
        let mut h = unsafe {
            RingHook::new(
                with_id(avatar(LINK), avatar_at),
                stand_in::BUILDERS,
                (|u| (u == USER).then_some(Status::Idle)) as fn(u64) -> Option<Status>,
                Some(STATUS_AT),
                record,
                log,
            )
        };
        for _ in 0..LEARN_FROM {
            render(&mut h);
        }
        assert!(
            lines_of(&lines)
                .iter()
                .any(|l| l.contains(&format!("user's id at +{:#x}", ID_WORD * 8))),
        );
        // The same user's avatar, now without a link (its picture already decoded).
        h.memory = with_id(
            avatar("https://cdn.discordapp.com/embed/avatars/1.png?size=40&xxxxxxxxxxxx"),
            avatar_at,
        );
        assert_eq!(
            render(&mut h),
            [(avatar_at + STATUS_AT, NO_STATUS)],
            "a ring by the id"
        );
        assert_eq!(h.memo().counts.by_id, 1);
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
        let rings = |h: &mut RingHook<Bytes, fn(u64) -> Option<Status>>| render(h).len();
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
        assert!(summary.contains("2 hidden"), "{summary}");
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
    fn a_dot_beside_an_avatar_keeps_its_place_and_loses_its_size() {
        assert_eq!(
            dot::hidden([28.0, 28.0, 12.0, 12.0, 6.0]),
            [28.0, 28.0, 0.0, 0.0, 0.0]
        );
    }

    #[test]
    fn the_ring_is_as_large_as_the_avatar_and_round() {
        let style = ring(40, Status::DoNotDisturb);
        assert_eq!(style.width, Some(Length::Px(40.0)));
        assert_eq!(style.radius, Some(20.0));
        let border = style.border.unwrap();
        assert_eq!(border.width, 2.0);
        assert_eq!(border.color, Hsla::rgb(0xf23f43, 1.0));
    }
}
