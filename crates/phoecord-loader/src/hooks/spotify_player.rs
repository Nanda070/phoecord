//! SpotifyControls' card on the account panel (task 2.3.17; Vencord: SpotifyControls): after
//! `PanelView`'s render, while a Spotify track plays, a card with its cover, title, artists and
//! a progress bar between the two times, pinned over the render's root just above the panel, like the timer ([`crate::hooks::call_timer`]) and the quick
//! toggles' card ([`crate::hooks::account`], which moves up to make room, see
//! [`crate::hooks::account::reserve_for_player`]).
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
use crate::hooks::account::{PANEL_HEIGHT, PANEL_INSET, PANEL_WIDTH, PLAYER_LIFT, PLAYER_ROOM};
use crate::hooks::element::{Block, Builders, Child, Click, Placement, holds_element, intern};
use crate::hooks::frames::{Frames, has_come, now_ms};
use crate::hooks::guard::LogFn;
use crate::hooks::style::{Align, Border, Direction, Edges, Hsla, Justify, Length, Style};
use crate::hooks::view_wrap::{RenderCall, ViewHook};
use crate::ui::call_timer::{Format, pieces};
use crate::ui::spotify_player::{ellipsize, filled};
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
        }
    }

    fn turn_off(&self, why: &str) {
        if !self.off.swap(true, Ordering::AcqRel) {
            (self.log)(&format!("spotify player: off ({why})"));
        }
    }
}

const GAP: f32 = 8.0;
const COVER: f32 = 36.0;
const BAR_WIDTH: f32 = 240.0;
const BAR_HEIGHT: f32 = 4.0;
const CARD_HEIGHT: f32 = PLAYER_ROOM - GAP - PLAYER_LIFT;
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

/// The card sits on the panel's left edge, a gap above it.
fn card_at() -> Placement {
    Placement {
        top: PANEL_INSET + PANEL_HEIGHT + PANEL_INSET + PLAYER_LIFT,
        right: PANEL_INSET,
        from_bottom: true,
        from_left: true,
    }
}

fn card_style() -> Style {
    Style {
        flex: Some(Direction::Column),
        gap: Some(4.0),
        width: Some(Length::Px(PANEL_WIDTH)),
        height: Some(Length::Px(CARD_HEIGHT)),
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

fn bar_style(width: f32, color: u32) -> Style {
    Style {
        width: Some(Length::Px(width)),
        height: Some(Length::Px(BAR_HEIGHT)),
        background: Some(Hsla::rgb(color, 1.0)),
        radius: Some(BAR_HEIGHT / 2.0),
        ..Style::default()
    }
}

impl<M: Memory + Send + Sync + 'static, N: NowPlaying> ViewHook for SpotifyPlayerHook<M, N> {
    fn after(&self, call: &RenderCall) {
        if self.off.load(Ordering::Acquire) {
            return;
        }
        let Some(playing) = self.now.playing() else {
            return;
        };
        // Checked before anything is built: an element made for nothing would never be dropped.
        if !holds_element(&self.memory, call.out) {
            self.turn_off("the render's output is not an element");
            return;
        }
        // SAFETY: `new`'s contract: the functions are the client's own, and this runs from the
        // wrap of `PanelView`'s render, right after it, on the UI thread. Each element built here
        // is used once, in the card.
        let drawn = unsafe { self.draw(call, &playing) };
        match drawn {
            Ok(true) => {}
            Ok(false) => {
                self.turn_off("the card cannot be pinned in this client");
                return;
            }
            Err(why) => {
                self.turn_off(&why);
                return;
            }
        }
        self.ask_for_next_second(call, playing.subsec_ms);
    }
}

impl<M: Memory + Send + Sync + 'static, N: NowPlaying> SpotifyPlayerHook<M, N> {
    /// # Safety
    /// As [`ViewHook::after`] of this hook.
    unsafe fn draw(&self, call: &RenderCall, playing: &Playing) -> Result<bool, String> {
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
                width: Some(Length::Px(names_width)),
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
            bar_style(filled(playing.position, playing.length, BAR_WIDTH), FILL),
            &[],
        )?;
        let track = block(bar_style(BAR_WIDTH, TRACK), &[fill])?;
        let mut bottom: Vec<Child> = pieces(playing.position, Format::Stopwatch)
            .into_iter()
            .map(Child::Text)
            .collect();
        bottom.push(track);
        bottom.extend(
            pieces(playing.length, Format::Stopwatch)
                .into_iter()
                .map(Child::Text),
        );
        let bottom = block(
            Style {
                text_size: Some(11.0),
                text_color: Some(Hsla::rgb(QUIET, 1.0)),
                ..row_style(GAP)
            },
            &bottom,
        )?;

        rows.push(bottom);
        let card = block(card_style(), &rows)?;
        // SAFETY: the caller's contract.
        unsafe { b.overlay(&self.memory, call.out, &[card], card_at()) }
            .map_err(|e| format!("nothing added: {e:?}"))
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

    struct Out(usize);

    impl Memory for Out {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let word = addr
                .checked_sub(self.0)
                .filter(|off| *off < 32 && off % 8 == 0)
                .map(|off| [0x11u64, 0x22, 0x33, 0][off / 8]);
            match word {
                Some(w) if buf.len() == 8 => {
                    buf.copy_from_slice(&w.to_le_bytes());
                    true
                }
                _ => false,
            }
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
        SpotifyPlayerHook<Out, impl NowPlaying>,
        Arc<Mutex<Vec<String>>>,
    ) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let log: LogFn = Arc::new(move |line: &str| sink.lock().unwrap().push(line.into()));
        // SAFETY: the builders are the stand-ins; nothing is registered in a client.
        let hook =
            unsafe { SpotifyPlayerHook::new(Out(0), builders, None, move || now.clone(), log) };
        (hook, lines)
    }

    fn call(out: usize) -> RenderCall {
        RenderCall {
            view: View::AccountPanel,
            out,
            state: 0x10,
            window: 0x20,
            cx: 0x40,
        }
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
    fn a_playing_track_draws_its_names_and_both_times() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (mut h, lines) = hook(stand_in::BUILDERS, Some(playing()));
        h.memory = Out(at);
        stand_in::take();
        h.after(&call(at));
        let drawn = texts();
        assert!(drawn.iter().any(|t| t == "A song"), "{drawn:?}");
        assert!(drawn.iter().any(|t| t == "Someone"), "{drawn:?}");
        assert_eq!(drawn.concat(), "A songSomeone🔀⏮⏯⏭🔁01:0203:20");
        assert_ne!(out, [0x11, 0x22, 0x33, 0]);
        assert!(lines.lock().unwrap().is_empty());
    }

    #[test]
    fn the_buttons_are_drawn_when_clicks_are_there_and_key_to_their_actions() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (mut h, _) = hook(stand_in::BUILDERS, Some(playing()));
        h.memory = Out(at);
        stand_in::take();
        h.after(&call(at));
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
        let (mut h, _) = hook(none, Some(playing()));
        h.memory = Out(at);
        stand_in::take();
        h.after(&call(at));
        let drawn = texts();
        assert!(drawn.iter().any(|t| t == "A song"));
        assert!(!drawn.iter().any(|t| t == "⏯"), "{drawn:?}");
    }

    #[test]
    fn with_nothing_playing_nothing_is_built() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (mut h, lines) = hook(stand_in::BUILDERS, None);
        h.memory = Out(at);
        stand_in::take();
        h.after(&call(at));
        assert!(stand_in::take().is_empty());
        assert_eq!(out, [0x11, 0x22, 0x33, 0]);
        assert!(lines.lock().unwrap().is_empty());
    }

    #[test]
    fn without_the_style_layout_nothing_is_drawn_and_it_says_so_once() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let plain = Builders {
            layout: false,
            ..stand_in::BUILDERS
        };
        let (mut h, lines) = hook(plain, Some(playing()));
        h.memory = Out(at);
        h.after(&call(at));
        h.after(&call(at));
        assert_eq!(out, [0x11, 0x22, 0x33, 0]);
        assert_eq!(lines.lock().unwrap().len(), 1);
    }

    #[test]
    fn an_output_that_is_no_element_turns_the_surface_off_before_building() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (mut h, lines) = hook(stand_in::BUILDERS, Some(playing()));
        h.memory = Out(at);
        stand_in::take();
        h.after(&call(0xdead_0000));
        h.after(&call(at));
        assert!(stand_in::take().is_empty());
        assert_eq!(lines.lock().unwrap().len(), 1);
    }
}
