//! The account panel surface (task 2.3.17): after `PanelView`'s render, the client's own switch
//! rows ([`crate::hooks::switch`]) for the plugins of `[plugins.quick_toggles]`
//! ([`crate::ui::account`]). They are the settings page's switches, so a click does what it does
//! there.
//!
//! Both exits of the render on 0.1.0.2208 leave a `Div`'s `AnyElement` in the output (read
//! statically). The rows go after it in a new unstyled `div`: how they sit under the panel, and
//! whether the panel keeps its place inside that `div`, is only known on a running client.
//! **Not run on Phoenix** (2.5.1).

use crate::hooks::abi::Memory;
use crate::hooks::element::{Builders, holds_element};
use crate::hooks::guard::LogFn;
use crate::hooks::switch::Switches;
use crate::hooks::view_wrap::{RenderCall, ViewHook};
use crate::ui::account::toggles;
use crate::ui::settings_view::{self, Actions, Item};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, MutexGuard};

/// The start of the element ids: the settings page's rows have ids of their own.
const ID_PREFIX: &str = "phoecord-quick";

/// Where the switches come from and what their clicks are numbered with
/// (`hooks::settings_host::Host` in the client).
pub trait Source: Send + Sync + 'static {
    /// The settings page's items as they are now.
    fn items(&self) -> Arc<Vec<Item>>;
    /// The numbers the switches report; the click handler reads the same ones.
    fn actions(&self) -> MutexGuard<'_, Actions>;
}

/// The surface.
pub struct QuickToggles<M, S> {
    memory: M,
    builders: Builders,
    switches: Switches,
    source: S,
    ids: Vec<String>,
    log: LogFn,
    off: AtomicBool,
}

impl<M: Memory + Send + Sync + 'static, S: Source> QuickToggles<M, S> {
    /// Switches for the plugins `ids` names, as read at start.
    ///
    /// # Safety
    /// `builders` and `switches` must be the client's own functions, and the surface registered
    /// only on `PanelView`'s render in that client.
    pub unsafe fn new(
        memory: M,
        builders: Builders,
        switches: Switches,
        source: S,
        ids: Vec<String>,
        log: LogFn,
    ) -> QuickToggles<M, S> {
        QuickToggles {
            memory,
            builders,
            switches,
            source,
            ids,
            log,
            off: AtomicBool::new(false),
        }
    }

    /// Turns the surface off for the rest of the run, saying why the first time.
    fn turn_off(&self, why: &str) {
        if !self.off.swap(true, Ordering::AcqRel) {
            (self.log)(&format!("account panel surface: off ({why})"));
        }
    }
}

impl<M: Memory + Send + Sync + 'static, S: Source> ViewHook for QuickToggles<M, S> {
    fn after(&self, call: &RenderCall) {
        if self.off.load(Ordering::Acquire) {
            return;
        }
        let rows = toggles(&self.source.items(), &self.ids);
        if rows.is_empty() {
            return;
        }
        // Checked before anything is built: an element made for nothing would never be dropped.
        if !holds_element(&self.memory, call.out) {
            self.turn_off("the render's output is not an element");
            return;
        }
        // SAFETY: `new`'s contract: the functions are the client's own, and this runs from the
        // wrap of `PanelView`'s render, right after it, on the UI thread. The rows are appended
        // once, right here.
        let appended = unsafe {
            let children = settings_view::children_with(
                &rows,
                &self.switches,
                &mut self.source.actions(),
                ID_PREFIX,
            );
            self.builders.append(&self.memory, call.out, &children)
        };
        if let Err(e) = appended {
            self.turn_off(&format!("nothing added: {e:?}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::View;
    use crate::hooks::element::stand_in;
    use crate::hooks::switch::stand_in as switches;
    use crate::ui::settings_view::Action;
    use std::sync::Mutex;

    /// The render's output, wherever the test put it.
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

    #[derive(Default)]
    struct Fixed {
        items: Vec<Item>,
        actions: Mutex<Actions>,
    }

    impl Source for Arc<Fixed> {
        fn items(&self) -> Arc<Vec<Item>> {
            Arc::new(self.items.clone())
        }

        fn actions(&self) -> MutexGuard<'_, Actions> {
            self.actions.lock().unwrap()
        }
    }

    fn enable(plugin: &str, on: bool) -> Item {
        Item::Switch {
            label: format!("name of {plugin}"),
            on,
            action: Action::Enable {
                plugin: plugin.into(),
            },
        }
    }

    type Surface = QuickToggles<Out, Arc<Fixed>>;

    fn surface(out: usize, ids: &[&str]) -> (Surface, Arc<Fixed>, Arc<Mutex<Vec<String>>>) {
        let source = Arc::new(Fixed {
            items: vec![
                Item::Text("title".into()),
                enable("a", true),
                enable("b", false),
            ],
            ..Fixed::default()
        });
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let log: LogFn = Arc::new(move |line: &str| sink.lock().unwrap().push(line.into()));
        // SAFETY: the functions are the stand-ins; nothing is registered in a client.
        let surface = unsafe {
            QuickToggles::new(
                Out(out),
                stand_in::BUILDERS,
                switches::SWITCHES,
                source.clone(),
                ids.iter().map(|id| id.to_string()).collect(),
                log,
            )
        };
        (surface, source, lines)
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

    #[test]
    fn the_listed_switches_are_appended_after_the_panel() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (surface, source, lines) = surface(at, &["b", "a"]);
        switches::take();
        stand_in::take();
        surface.after(&call(at));
        let rows = switches::take();
        let seen: Vec<(&str, &str, bool)> = rows
            .iter()
            .map(|r| (r.id.as_str(), r.label.as_str(), r.on))
            .collect();
        assert_eq!(
            seen,
            [
                ("phoecord-quick-plugin-b", "name of b", false),
                ("phoecord-quick-plugin-a", "name of a", true),
            ]
        );
        // The panel's own element, then one child for each switch.
        let pushed = stand_in::take()
            .iter()
            .filter(|c| matches!(c, stand_in::Call::Push { .. }))
            .count();
        assert_eq!(pushed, 3);
        // A click on the first row reports the action of its plugin.
        let first = source.actions().get(0).cloned();
        assert_eq!(first, Some(Action::Enable { plugin: "b".into() }));
        assert!(lines.lock().unwrap().is_empty());
    }

    #[test]
    fn with_no_listed_plugin_nothing_is_built() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (surface, _, lines) = surface(at, &["missing"]);
        switches::take();
        stand_in::take();
        surface.after(&call(at));
        assert!(switches::take().is_empty());
        assert!(stand_in::take().is_empty());
        assert!(lines.lock().unwrap().is_empty());
    }

    #[test]
    fn an_output_that_is_no_element_turns_the_surface_off_before_building() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (surface, _, lines) = surface(at, &["a"]);
        switches::take();
        stand_in::take();
        surface.after(&call(0xdead_0000));
        // Even a good output afterwards is left alone.
        surface.after(&call(at));
        assert!(switches::take().is_empty());
        assert!(stand_in::take().is_empty());
        assert_eq!(lines.lock().unwrap().len(), 1);
    }
}
