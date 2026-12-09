//! FakeDeafen's 🕶 button (Vencord userplugin: FakeDeafen): after `PanelView`'s render, a button
//! pinned over the account panel just left of the microphone. The plugin itself runs where the
//! gateway is (the proxy here), so a click sends one of its channel-menu entries (`on` or `off`)
//! and the button lights while it is on. At start it sends `off`, so the button and the plugin
//! begin alike when the proxy outlived a client restart.

use crate::hooks::abi::Memory;
use crate::hooks::element::{Block, Builders, Placement, holds_element};
use crate::hooks::guard::LogFn;
use crate::hooks::kit_draw::KitDraw;
use crate::hooks::style::Style;
use crate::hooks::view_wrap::{RenderCall, ViewHook};
use crate::ui::kit::{Node, Press, Tone};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// The click keys of the button: past the toolbox's.
pub const DEAFEN_KEYS: usize = crate::hooks::click::ROUTED_KEYS + (6 << 20);
/// Where the button sits: from the window's left edge and bottom, over the panel's right part,
/// before the microphone (panel 8 px in from the corner, 58 high, 359 wide on 0.1.0.2498).
const LEFT: f32 = 206.0;
const BOTTOM: f32 = 21.0;

/// What the button shows.
static ON: AtomicBool = AtomicBool::new(false);
/// `PanelView`'s entity, 0 before the first draw.
static PANEL: AtomicU64 = AtomicU64::new(0);

/// A click on the plugin's menu entry `entry` (the button's or the channel menu's).
pub fn note(entry: &str) {
    ON.store(entry == "on", Ordering::Release);
}

/// Routes the button's click to `send`, which gets the entry to run.
pub fn route(send: impl Fn(&'static str) + Send + Sync + 'static) -> bool {
    crate::hooks::click::route(DEAFEN_KEYS, move |key, app| {
        if key != 0 {
            return;
        }
        let entry = if ON.load(Ordering::Acquire) {
            "off"
        } else {
            "on"
        };
        note(entry);
        send(entry);
        let entity = PANEL.load(Ordering::Acquire);
        if entity != 0 {
            // SAFETY: called from a click, on the UI thread with the client's own app, outside
            // a draw; the id is one the client gave a render.
            unsafe { crate::hooks::frames::notify(app, entity) };
        }
    })
}

fn button(on: bool) -> Node {
    let tone = if on { Tone::Accent } else { Tone::Muted };
    Node::button(
        "\u{1f576}",
        tone,
        Press {
            id: "phoecord-deafen-button".into(),
            key: 0,
        },
    )
}

/// The surface.
pub struct DeafenButton<M> {
    memory: M,
    builders: Builders,
    log: LogFn,
    off: AtomicBool,
}

impl<M: Memory + Send + Sync + 'static> DeafenButton<M> {
    /// # Safety
    /// `builders`, with their styling, layout, text and clicks, must be the client's own
    /// functions, and the surface registered only on `PanelView`'s render in that client.
    pub unsafe fn new(memory: M, builders: Builders, log: LogFn) -> DeafenButton<M> {
        DeafenButton {
            memory,
            builders,
            log,
            off: AtomicBool::new(false),
        }
    }

    fn turn_off(&self, why: &str) {
        if !self.off.swap(true, Ordering::AcqRel) {
            (self.log)(&format!("fake deafen button: off ({why})"));
        }
    }
}

impl<M: Memory + Send + Sync + 'static> ViewHook for DeafenButton<M> {
    fn after(&self, call: &RenderCall) {
        if self.off.load(Ordering::Acquire) {
            return;
        }
        // Checked before anything is built: an element made for nothing would never be dropped.
        if !holds_element(&self.memory, call.out) {
            self.turn_off("the render's output is not an element");
            return;
        }
        if let Some(entity) = crate::hooks::frames::entity_of(&self.memory, call.cx) {
            PANEL.store(entity, Ordering::Release);
        }
        let kit = KitDraw {
            builders: &self.builders,
            key_base: DEAFEN_KEYS,
        };
        let at = Placement {
            top: BOTTOM,
            right: LEFT,
            from_bottom: true,
            from_left: true,
        };
        // SAFETY: `new`'s contract: the functions are the client's own, and this runs from the
        // wrap of `PanelView`'s render, right after it, on the UI thread. The element is used
        // once, right here.
        let drawn = unsafe {
            let Some(child) = kit.draw(&button(ON.load(Ordering::Acquire))) else {
                self.turn_off("the button cannot be drawn in this client");
                return;
            };
            let holder = Block {
                style: Style {
                    blocks_hits: true,
                    ..Style::default()
                },
                children: &[child],
                ..Block::default()
            };
            match self.builders.block(&holder) {
                Ok(built) => self
                    .builders
                    .overlay(&self.memory, call.out, &[built.element], at),
                Err(e) => Err(e),
            }
        };
        match drawn {
            Ok(true) => {}
            Ok(false) => self.turn_off("the button cannot be pinned in this client"),
            Err(e) => self.turn_off(&format!("nothing added: {e:?}")),
        }
    }
}
