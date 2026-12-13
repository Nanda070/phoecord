//! RadialStatus (task P.85) on the client's avatar component, beside ViewIcons' click
//! (`hooks::avatar`): the same render closure of `mana_gpui::components::avatar::Avatar`
//! ([`View::Avatar`]), which every avatar goes through (the member list, the DM list, messages,
//! profiles).
//!
//! * **Before the render** the avatar is read from its cell ([`avatar::avatar_of`]: its side from
//!   the size byte) and its user from its picture's link ([`avatar::find_link`], as ViewIcons
//!   reads it).
//!   A user with a status in the presence model gets `0xff` in the avatar's status byte
//!   ([`avatar::Layout::status_at`], decoded from the render's code: `+0x178` on 0.1.0.2498), the
//!   `None` the render draws no status dot for.
//! * **After the render** a ring of the status colour, as large as the avatar and round, is
//!   pinned over the element ([`Builders::cover`]): it takes no room in the layout.
//!
//! Avatars with no link of a user's own picture (Discord's default ones) and users with no status
//! seen are left as the client draws them. Where the status byte was not decoded the ring is
//! drawn and the client's dot stays.
//!
//! The log says once each what the hook saw (`radial status: …`): the first render of an avatar
//! (none means the avatars on screen are not drawn by this closure, so the hook never runs), an
//! avatar it could not read, one with no user's avatar link (its words, as ViewIcons logs them),
//! a user with no status in the model yet, and the first ring. On 1.0.3 (Stable 2.0.101321, a
//! proxy launch) the owner saw no ring in the member list, and the log had no line past `on`.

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
use std::sync::atomic::{AtomicBool, Ordering};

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

thread_local! {
    /// The side and status `before` read, for the `after` of the same render.
    static PENDING: StdCell<Option<(u16, Status)>> = const { StdCell::new(None) };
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
    /// Whether each of [`Said`]'s lines was logged.
    said: [AtomicBool; SAID],
    off: AtomicBool,
}

/// The lines the hook logs once each.
#[derive(Clone, Copy)]
enum Said {
    Render,
    NoAvatar,
    NoLink,
    NoStatus,
    Ring,
}

const SAID: usize = 5;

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
            said: [const { AtomicBool::new(false) }; SAID],
            off: AtomicBool::new(false),
        }
    }

    /// Logs `line` the first time `which` is seen.
    fn once(&self, which: Said, line: impl FnOnce() -> String) {
        if !self.said[which as usize].swap(true, Ordering::AcqRel) {
            (self.log)(&line());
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
        let read = avatar::avatar_of(&self.memory, call.state, self.cell);
        self.once(Said::Render, || {
            format!(
                "radial status: first avatar render ({:?} cell: {})",
                self.cell,
                match &read {
                    Ok((_, side)) => format!("{side} px"),
                    Err(seen) => format!("{seen:?}"),
                }
            )
        });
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
        let Some(picture) = avatar::find_link(&self.memory, at) else {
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
        let Some(status) = (self.status)(picture.user) else {
            self.once(Said::NoStatus, || {
                format!(
                    "radial status: no status known yet for an avatar's user ({side} px); the \
                     presences come from the gateway (PlatformIndicators' model)"
                )
            });
            return;
        };
        if let Some(byte) = self.status_at {
            (self.poke)(at + byte, NO_STATUS);
        }
        PENDING.with(|p| p.set(Some((side, status))));
    }

    fn after(&self, call: &RenderCall) {
        let Some((side, status)) = PENDING.with(|p| p.take()) else {
            return;
        };
        let block = Block {
            style: ring(side, status),
            click: None,
            children: &[],
            hover: Default::default(),
            id: None,
        };
        // SAFETY: what `new` requires: the client's builders, right after the avatar's render
        // wrote its element to `out`, on the UI thread.
        let done = unsafe {
            self.builders.block(&block).and_then(|built| {
                self.builders
                    .cover(&self.memory, call.out, &[built.element])
            })
        };
        match done {
            Ok(true) => self.once(Said::Ring, || {
                format!(
                    "radial status: first ring drawn ({side} px, {})",
                    status.id()
                )
            }),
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

/// Registers the surface on the avatar closures ViewIcons hooks ([`avatar::add`]):
/// [`View::Avatar`] and its twin ([`View::Avatar2`]), and on Linux the two that keep the avatar
/// in a plain cell ([`View::Avatar3`], [`View::Avatar4`]).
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
    let views: &[(View, Cell)] = if cfg!(target_os = "linux") {
        &[
            (View::Avatar, Cell::Ref),
            (View::Avatar2, Cell::Ref),
            (View::Avatar3, Cell::Plain),
            (View::Avatar4, Cell::Plain),
        ]
    } else {
        &[(View::Avatar, Cell::Ref), (View::Avatar2, Cell::Ref)]
    };
    for &(view, cell) in views {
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
        hooks.add(view, hook);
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
        RenderCall {
            view: View::Avatar,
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
        assert_eq!(no_status.len(), 2, "{no_status:?}");
        assert!(no_status[0].contains("first avatar render (Ref cell: 40 px)"));
        assert!(no_status[1].contains("no status known yet"));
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
