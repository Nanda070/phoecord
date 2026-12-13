//! SpotifyControls' card on the account panel (task 2.3.17; Vencord: SpotifyControls): after
//! `PanelView`'s render, while a Spotify track plays, a card with its cover, title, artists and
//! a progress bar between the two times, as the topmost item of the account panel's stack: in
//! the layout above the user panel stack ([`Builders::above_stack_begin`]), the `div` that holds
//! the activity card, the voice panel and the account panel, so it takes its own room and covers
//! nothing. It is drawn from the stack's wrapper hook ([`crate::hooks::user_stack`], as the call
//! time is), not from `PanelView`'s root: that root is as large as the window with the panel
//! placed at its bottom left, so a wrapper made there put the card at the top of the window, in
//! the height of one line (#780, 2026-12-13). `PanelView`'s render only asks for the next frame.
//!
//! The track comes from the plugin's note (`phoecord_plugins::spotify_controls`), read through
//! [`NowPlaying`]. Title and artists are text elements whose strings the client never frees, so
//! they go through [`intern`] (bounded; a track costs its two strings once). The times are the
//! call timer's fixed pieces, and the bar is two blocks of a computed width: nothing else is
//! made per second. It asks for a frame every second like the timer, so the bar moves while a
//! track plays and the requests stop when it ends.
//!
//! **Layout** (as Vencord's): the cover and the title and artists on top, each line cut to the
//! card's width with an ellipsis so a long title never moves anything, then the buttons row, then
//! the progress bar between the times.
//!
//! **Buttons**: shuffle, previous, play or pause, next and repeat, as clickable blocks in a row
//! under the names ([`BUTTONS`], keys from [`SPOTIFY_KEYS`], routed by the loader to the plugin's
//! `UiEvent::PlayerAction`). Without the click functions the card has no buttons. **Not run on
//! Phoenix** (2.5.1): where the card lands, the cover, the buttons and that the frames keep
//! coming.

use crate::hooks::abi::Memory;
use crate::hooks::account::PANEL_WIDTH;
use crate::hooks::element::{Above, Block, Builders, Child, Click, intern};
use crate::hooks::frames::{Frames, has_come, now_ms};
use crate::hooks::guard::LogFn;
use crate::hooks::style::{Align, Border, Direction, Edges, Hsla, Justify, Length, Style};
use crate::hooks::user_stack::StackTop;
use crate::hooks::view_wrap::{RenderCall, ViewHook};
use crate::ui::spotify_player::{clock, ellipsize, filled};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

/// The click keys of the player's buttons: past the chat bar's and the avatars'.
pub const SPOTIFY_KEYS: usize = crate::hooks::click::ROUTED_KEYS + (6 << 20);

/// The buttons, left to right: what the plugin is told (`UiEvent::PlayerAction`), the glyph and
/// the element id of the block.
pub const BUTTONS: [(&str, &str, &str); 5] = [
    ("shuffle", "🔀", "spotify-shuffle"),
    ("previous", "⏮", "spotify-previous"),
    ("toggle", "⏯", "spotify-toggle"),
    ("next", "⏭", "spotify-next"),
    ("repeat", "🔁", "spotify-repeat"),
];

/// What is playing, as the card draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playing {
    pub title: String,
    pub artists: String,
    pub cover: Option<String>,
    /// How far into the track, and how long it is, in whole seconds.
    pub position: u64,
    pub length: u64,
    /// The milliseconds into the current second, for the next frame's timing.
    pub subsec_ms: u32,
}

/// The track playing now; `None` when none is.
pub trait NowPlaying: Send + Sync + 'static {
    fn playing(&self) -> Option<Playing>;
}

impl<F: Fn() -> Option<Playing> + Send + Sync + 'static> NowPlaying for F {
    fn playing(&self) -> Option<Playing> {
        self()
    }
}

/// The surface.
pub struct SpotifyPlayerHook<M, N> {
    memory: M,
    builders: Builders,
    frames: Option<Frames>,
    now: N,
    log: LogFn,
    off: AtomicBool,
    unasked: AtomicBool,
    /// When the next frame is due ([`now_ms`]); 0 when none is pending.
    due: AtomicU32,
    /// The client image's base, to tell the wrapped element's vtable as an RVA in the log.
    base: usize,
    /// The card went into the stack during the render that is running: the milliseconds into the
    /// track's current second at that time, plus one; 0 when it did not.
    drawn: AtomicU32,
    told: AtomicBool,
}

impl<M: Memory + Send + Sync + 'static, N: NowPlaying> SpotifyPlayerHook<M, N> {
    /// # Safety
    /// `builders` (with text, styling and layout) and `frames` must be the client's own
    /// functions, and the hook registered only on `PanelView`'s render in that client.
    pub unsafe fn new(
        memory: M,
        builders: Builders,
        frames: Option<Frames>,
        now: N,
        log: LogFn,
    ) -> SpotifyPlayerHook<M, N> {
        SpotifyPlayerHook {
            memory,
            builders,
            frames,
            now,
            log,
            off: AtomicBool::new(false),
            unasked: AtomicBool::new(false),
            due: AtomicU32::new(0),
            base: 0,
            drawn: AtomicU32::new(0),
            told: AtomicBool::new(false),
        }
    }

    /// The client image's base, for the log's RVAs.
    #[must_use]
    pub fn with_base(mut self, base: usize) -> Self {
        self.base = base;
        self
    }

    fn turn_off(&self, why: &str) {
        if !self.off.swap(true, Ordering::AcqRel) {
            (self.log)(&format!("spotify player: off ({why})"));
        }
    }
}

const GAP: f32 = 8.0;
const COVER: f32 = 36.0;
const BAR_HEIGHT: f32 = 4.0;
/// What the card's rows have inside the border and the padding, and what a name takes beside
/// the cover.
const INNER: f32 = PANEL_WIDTH - 2.0 - 2.0 * GAP;
const TITLE_SIZE: f32 = 14.0;
const ARTIST_SIZE: f32 = 12.0;
const BACKGROUND: u32 = 0x161618;
const BORDER: u32 = 0x2b2b2e;
const TEXT: u32 = 0xf2_f3_f5;
const QUIET: u32 = 0xb5_ba_c1;
const TRACK: u32 = 0x3f_41_45;
const FILL: u32 = 0x1d_b9_54;

fn card_style() -> Style {
    Style {
        flex: Some(Direction::Column),
        gap: Some(4.0),
        min_width: Some(Length::Px(0.0)),
        margin: Some(Edges::xy(0.0, 4.0)),
        padding: Some(Edges::all(GAP)),
        background: Some(Hsla::rgb(BACKGROUND, 1.0)),
        border: Some(Border {
            width: 1.0,
            color: Hsla::rgb(BORDER, 1.0),
        }),
        radius: Some(8.0),
        clip: true,
        blocks_hits: true,
        ..Style::default()
    }
}

fn row_style(gap: f32) -> Style {
    Style {
        flex: Some(Direction::Row),
        align: Some(Align::Center),
        gap: Some(gap),
        ..Style::default()
    }
}

/// One line of the names: a fixed height and clipped, so it never wraps or widens its column.
fn line_style(size: f32, color: u32) -> Style {
    Style {
        height: Some(Length::Px(size + 4.0)),
        clip: true,
        text_size: Some(size),
        text_color: Some(Hsla::rgb(color, 1.0)),
        ..Style::default()
    }
}

fn bar_style(width: Length, color: u32) -> Style {
    Style {
        width: Some(width),
        height: Some(Length::Px(BAR_HEIGHT)),
        background: Some(Hsla::rgb(color, 1.0)),
        radius: Some(BAR_HEIGHT / 2.0),
        ..Style::default()
    }
}

/// The time as its pieces side by side with no gap.
fn time_style() -> Style {
    Style {
        flex: Some(Direction::Row),
        shrink: Some(0.0),
        ..Style::default()
    }
}

impl<M: Memory + Send + Sync + 'static, N: NowPlaying> ViewHook for SpotifyPlayerHook<M, N> {
    /// The card itself is put in by the stack's wrapper, inside this render; this only asks for
    /// the next second's frame when it was.
    fn after(&self, call: &RenderCall) {
        let drawn = self.drawn.swap(0, Ordering::AcqRel);
        if drawn != 0 && !self.off.load(Ordering::Acquire) {
            self.ask_for_next_second(call, drawn - 1);
        }
    }
}

/// The same hook shared with the stack's wrapper ([`crate::hooks::user_stack::set_top`]) and
/// `PanelView`'s render.
impl<M: Memory + Send + Sync + 'static, N: NowPlaying> ViewHook
    for std::sync::Arc<SpotifyPlayerHook<M, N>>
{
    fn after(&self, call: &RenderCall) {
        (**self).after(call);
    }
}

impl<M: Memory + Send + Sync + 'static, N: NowPlaying> StackTop for SpotifyPlayerHook<M, N> {
    unsafe fn begin(&self, stack: usize) -> Option<Above> {
        if self.off.load(Ordering::Acquire) {
            return None;
        }
        let playing = self.now.playing()?;
        // Checked before anything is built.
        if stack == 0 || !stack.is_multiple_of(8) || self.memory.word(stack).is_none() {
            self.turn_off("the panel stack is not a div");
            return None;
        }
        // SAFETY: `new`'s contract: the functions are the client's own, and this runs from the
        // wrapper of the user panel render, before its last call, on the UI thread. Each element
        // built here is used once, in the card.
        let card = match unsafe { self.build_card(&playing) } {
            Ok(card) => card,
            Err(why) => {
                self.turn_off(&why);
                return None;
            }
        };
        // SAFETY: as above; `stack` is that render's live `Div`.
        match unsafe {
            self.builders
                .above_stack_begin(&self.memory, stack, &[card])
        } {
            Ok(Some(above)) => {
                self.drawn.store(playing.subsec_ms + 1, Ordering::Release);
                Some(above)
            }
            Ok(None) => {
                self.turn_off("the card cannot be put above the stack in this client");
                None
            }
            Err(e) => {
                self.turn_off(&format!("nothing added: {e:?}"));
                None
            }
        }
    }

    unsafe fn end(&self, above: Above, slot: usize) {
        let report = above.report.clone();
        // SAFETY: the caller's contract: `slot` is the render's return slot, filled just now.
        match unsafe { self.builders.above_stack_end(&self.memory, above, slot) } {
            Ok(true) => {
                if !self.told.swap(true, Ordering::AcqRel) {
                    let vtable = self.memory.word(slot + 16).unwrap_or(0);
                    (self.log)(&format!(
                        "spotify player: card put above the panel stack (element vtable rva {:#x}, arena {:#x}, data {:#x}); stack style: {report}",
                        vtable.wrapping_sub(self.base),
                        self.memory.word(slot).unwrap_or(0),
                        self.memory.word(slot + 8).unwrap_or(0),
                    ));
                }
            }
            Ok(false) => {
                self.drawn.store(0, Ordering::Release);
                self.turn_off("the stack's element was not put in the wrapper");
            }
            Err(e) => {
                self.drawn.store(0, Ordering::Release);
                self.turn_off(&format!(
                    "the stack's element was not put in the wrapper: {e:?}"
                ));
            }
        }
    }
}

impl<M: Memory + Send + Sync + 'static, N: NowPlaying> SpotifyPlayerHook<M, N> {
    /// The card for `playing`, built (not yet put anywhere) as an element.
    ///
    /// # Safety
    /// As [`StackTop::begin`].
    unsafe fn build_card(&self, playing: &Playing) -> Result<Child, String> {
        let b = &self.builders;
        let block = |style: Style, children: &[Child]| -> Result<Child, String> {
            // SAFETY: the caller's contract.
            match unsafe {
                b.block(&Block {
                    style,
                    children,
                    ..Block::default()
                })
            } {
                Ok(built) if built.styled => Ok(built.element),
                Ok(_) => Err("the style layout is not in this client".into()),
                Err(e) => Err(format!("nothing added: {e:?}")),
            }
        };
        let text = |s: &str| intern(s).map(Child::Text);

        let has_cover = playing.cover.is_some();
        let names_width = if has_cover {
            INNER - COVER - GAP
        } else {
            INNER
        };
        let mut lines = Vec::new();
        for (line, size, color) in [
            (&playing.title, TITLE_SIZE, TEXT),
            (&playing.artists, ARTIST_SIZE, QUIET),
        ] {
            let t = text(&ellipsize(line, names_width, size))
                .ok_or_else(|| "the interned strings are full".to_string())?;
            lines.push(block(line_style(size, color), &[t])?);
        }
        let names = block(
            Style {
                flex: Some(Direction::Column),
                grow: Some(1.0),
                min_width: Some(Length::Px(0.0)),
                clip: true,
                ..Style::default()
            },
            &lines,
        )?;

        let mut top = Vec::new();
        if let Some(cover) = &playing.cover
            // SAFETY: the caller's contract.
            && let Some(image) = unsafe { b.image(cover, COVER, COVER) }
        {
            top.push(image);
        }
        top.push(names);
        let top = block(row_style(GAP), &top)?;

        let mut rows = vec![top];
        if b.clicks.is_some() {
            let mut buttons = Vec::new();
            for (i, (_, glyph, id)) in BUTTONS.iter().enumerate() {
                let style = Style {
                    padding: Some(Edges::xy(8.0, 4.0)),
                    pointer: true,
                    text_size: Some(16.0),
                    text_color: Some(Hsla::rgb(TEXT, 1.0)),
                    ..Style::default()
                };
                // SAFETY: the caller's contract.
                let built = unsafe {
                    b.block(&Block {
                        style,
                        click: Some(Click {
                            id,
                            key: SPOTIFY_KEYS + i,
                        }),
                        children: &[Child::Text(glyph)],
                        ..Block::default()
                    })
                }
                .map_err(|e| format!("nothing added: {e:?}"))?;
                buttons.push(built.element);
            }
            rows.push(block(
                Style {
                    justify: Some(Justify::Center),
                    ..row_style(GAP)
                },
                &buttons,
            )?);
        }

        let fill = block(
            bar_style(
                Length::Fraction(filled(playing.position, playing.length, 1.0)),
                FILL,
            ),
            &[],
        )?;
        let track = block(
            Style {
                grow: Some(1.0),
                min_width: Some(Length::Px(0.0)),
                ..bar_style(Length::Auto, TRACK)
            },
            &[fill],
        )?;
        let elapsed = block(
            time_style(),
            &clock(playing.position)
                .into_iter()
                .map(Child::Text)
                .collect::<Vec<_>>(),
        )?;
        let length = block(
            time_style(),
            &clock(playing.length)
                .into_iter()
                .map(Child::Text)
                .collect::<Vec<_>>(),
        )?;
        let bottom = block(
            Style {
                text_size: Some(11.0),
                text_color: Some(Hsla::rgb(QUIET, 1.0)),
                ..row_style(GAP)
            },
            &[elapsed, track, length],
        )?;
        rows.push(bottom);
        block(card_style(), &rows)
    }

    /// Asks for this view to be rendered at the next whole second of the track, unless a request
    /// made earlier has not come due yet (renders for other reasons must not pile requests up).
    fn ask_for_next_second(&self, call: &RenderCall, subsec_ms: u32) {
        let Some(frames) = &self.frames else {
            return;
        };
        let now = now_ms();
        let due = self.due.load(Ordering::Acquire);
        if due != 0 && !has_come(now, due) {
            return;
        }
        let wait = Duration::from_millis(1000 - u64::from(subsec_ms.min(999)));
        // 0 means "none pending", so a deadline that lands on it is moved by a millisecond.
        let deadline = now.wrapping_add(wait.as_millis() as u32).max(1);
        // SAFETY: the window and context of the render that is running now.
        match unsafe { frames.request_in(&self.memory, call.window, call.cx, wait) } {
            Ok(()) => self.due.store(deadline, Ordering::Release),
            Err(e) => {
                if !self.unasked.swap(true, Ordering::AcqRel) {
                    (self.log)(&format!("spotify player: no next frame ({e:?})"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::View;
    use crate::hooks::element::stand_in;
    use std::sync::{Arc, Mutex};

    /// Reads the test's own memory: the stand-in `Div`s and elements are real allocations here.
    struct Local;

    impl Memory for Local {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            if addr == 0 {
                return false;
            }
            // SAFETY: the tests only pass addresses of live stand-in `Div`s and arrays.
            unsafe {
                std::ptr::copy_nonoverlapping(addr as *const u8, buf.as_mut_ptr(), buf.len())
            };
            true
        }
    }

    fn playing() -> Playing {
        Playing {
            title: "A song".into(),
            artists: "Someone".into(),
            cover: None,
            position: 62,
            length: 200,
            subsec_ms: 250,
        }
    }

    fn hook(
        builders: Builders,
        now: Option<Playing>,
    ) -> (
        SpotifyPlayerHook<Local, impl NowPlaying>,
        Arc<Mutex<Vec<String>>>,
    ) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let log: LogFn = Arc::new(move |line: &str| sink.lock().unwrap().push(line.into()));
        // SAFETY: the builders are the stand-ins; nothing is registered in a client.
        let hook =
            unsafe { SpotifyPlayerHook::new(Local, builders, None, move || now.clone(), log) };
        (hook, lines)
    }

    /// A stand-in `Div` (what the user panel render's last call is given).
    fn stack() -> Box<[u64; 0x90 / 8]> {
        let mut div = Box::new([0u64; 0x90 / 8]);
        let location = [0u64; 4];
        // SAFETY: the stand-in `div` fills the slot and reads the location's line.
        unsafe { (stand_in::BUILDERS.div)(div.as_mut_ptr() as usize, location.as_ptr() as usize) };
        div
    }

    fn texts() -> Vec<String> {
        stand_in::take()
            .into_iter()
            .filter_map(|c| match c {
                stand_in::Call::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_playing_track_goes_above_the_stack_with_its_names_and_both_times() {
        let mut stack = stack();
        let mut slot = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut slot) as usize;
        let (h, lines) = hook(stand_in::BUILDERS, Some(playing()));
        stand_in::take();
        // SAFETY: the stand-in builders over the stand-in stack and a slot of four words.
        unsafe {
            let above = h.begin(stack.as_mut_ptr() as usize).expect("a card");
            h.end(above, at);
        }
        let drawn = texts();
        assert!(drawn.iter().any(|t| t == "A song"), "{drawn:?}");
        assert!(drawn.iter().any(|t| t == "Someone"), "{drawn:?}");
        assert_eq!(drawn.concat(), "A songSomeone🔀⏮⏯⏭🔁1:023:20");
        assert_ne!(slot, [0x11, 0x22, 0x33, 0]);
        let lines = lines.lock().unwrap();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains("card put above the panel stack"),
            "{lines:?}"
        );
        assert!(lines[0].contains("vtable rva"), "{lines:?}");
    }

    #[test]
    fn the_wrapper_holds_the_card_first_and_the_stack_element_after_it() {
        let mut stack = stack();
        let mut slot = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut slot) as usize;
        let (h, _) = hook(stand_in::BUILDERS, Some(playing()));
        stand_in::take();
        // SAFETY: as above.
        unsafe {
            let above = h.begin(stack.as_mut_ptr() as usize).expect("a card");
            h.end(above, at);
        }
        let calls = stand_in::take();
        // The last push onto a div is the original element, after the card; then the div is made
        // into the element at the slot.
        let pushes: Vec<_> = calls
            .iter()
            .filter_map(|c| match c {
                stand_in::Call::Push { children, child } => Some((*children, *child)),
                _ => None,
            })
            .collect();
        let (_, last) = pushes.last().expect("pushes");
        assert_eq!(
            *last,
            [0x11, 0x22, 0x33, 0],
            "the stack's element goes last"
        );
        assert!(matches!(
            calls.last(),
            Some(stand_in::Call::IntoAny { out, .. }) if *out == at
        ));
    }

    #[test]
    fn the_render_asks_for_a_frame_only_when_the_card_went_in() {
        let mut stack = stack();
        let mut slot = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut slot) as usize;
        let (h, _) = hook(stand_in::BUILDERS, Some(playing()));
        let call = RenderCall {
            view: View::AccountPanel,
            out: 0,
            state: 0x10,
            window: 0x20,
            cx: 0x40,
        };
        // No frame functions in the test: nothing to ask, but the mark is read and cleared.
        h.after(&call);
        assert_eq!(h.drawn.load(Ordering::Acquire), 0);
        // SAFETY: as above.
        unsafe {
            let above = h.begin(stack.as_mut_ptr() as usize).expect("a card");
            assert_eq!(h.drawn.load(Ordering::Acquire), 251);
            h.end(above, at);
        }
        h.after(&call);
        assert_eq!(h.drawn.load(Ordering::Acquire), 0);
    }

    #[test]
    fn the_buttons_are_drawn_when_clicks_are_there_and_key_to_their_actions() {
        let mut stack = stack();
        let (h, _) = hook(stand_in::BUILDERS, Some(playing()));
        stand_in::take();
        // SAFETY: as above.
        assert!(unsafe { h.begin(stack.as_mut_ptr() as usize) }.is_some());
        let drawn = texts();
        for (_, glyph, _) in BUTTONS {
            assert!(drawn.iter().any(|t| t == glyph), "{glyph}: {drawn:?}");
        }
        assert_eq!(
            BUTTONS.map(|b| b.0),
            ["shuffle", "previous", "toggle", "next", "repeat"]
        );
        // No click functions, no buttons; the card itself stays.
        let none = Builders {
            clicks: None,
            ..stand_in::BUILDERS
        };
        let mut stack = self::stack();
        let (h, _) = hook(none, Some(playing()));
        stand_in::take();
        // SAFETY: as above.
        assert!(unsafe { h.begin(stack.as_mut_ptr() as usize) }.is_some());
        let drawn = texts();
        assert!(drawn.iter().any(|t| t == "A song"));
        assert!(!drawn.iter().any(|t| t == "⏯"), "{drawn:?}");
    }

    #[test]
    fn with_nothing_playing_nothing_is_built() {
        let mut stack = stack();
        let (h, lines) = hook(stand_in::BUILDERS, None);
        stand_in::take();
        // SAFETY: as above.
        assert!(unsafe { h.begin(stack.as_mut_ptr() as usize) }.is_none());
        assert!(stand_in::take().is_empty());
        assert!(lines.lock().unwrap().is_empty());
    }

    #[test]
    fn without_the_style_layout_nothing_is_drawn_and_it_says_so_once() {
        let mut stack = stack();
        let plain = Builders {
            layout: false,
            ..stand_in::BUILDERS
        };
        let (h, lines) = hook(plain, Some(playing()));
        // SAFETY: as above.
        unsafe {
            assert!(h.begin(stack.as_mut_ptr() as usize).is_none());
            assert!(h.begin(stack.as_mut_ptr() as usize).is_none());
        }
        assert_eq!(lines.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_stack_that_is_no_div_turns_the_surface_off_before_building() {
        let (h, lines) = hook(stand_in::BUILDERS, Some(playing()));
        stand_in::take();
        // SAFETY: nothing is read at address 0 and 4.
        unsafe {
            assert!(h.begin(0).is_none());
            assert!(h.begin(4).is_none());
        }
        assert!(stand_in::take().is_empty());
        assert_eq!(lines.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_return_slot_that_holds_no_element_is_left_alone_and_turns_it_off() {
        let mut stack = stack();
        let mut slot = [0u64; 4];
        let at = (&raw mut slot) as usize;
        let (h, lines) = hook(stand_in::BUILDERS, Some(playing()));
        // SAFETY: as above.
        unsafe {
            let above = h.begin(stack.as_mut_ptr() as usize).expect("a card");
            h.end(above, at);
        }
        assert_eq!(slot, [0; 4]);
        assert_eq!(lines.lock().unwrap().len(), 1);
    }
}
