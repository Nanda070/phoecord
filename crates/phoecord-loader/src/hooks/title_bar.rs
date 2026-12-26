//! Plugin buttons in Phoenix's title bar (#541): the entries plugins declare with
//! `MenuKind::TitleBar` (`menu = "title_bar"` in a package's `plugin.toml`), at most
//! [`MAX_BUTTONS`], pinned over the title bar after `ChromeView`'s render, as the toolbox is
//! ([`crate::hooks::toolbox`], the same view and [`Builders::overlay`]). rmcord's button is the
//! first: Vencord's rmcord has its button in the window's top bar.
//!
//! The buttons are asked of the [`MenuSink`] every few seconds, as the chat bar's and the server
//! list's are, on a thread of their own; a frame only reads what the last ask brought. The title
//! bar is drawn rarely, so it asks to be rendered again a few seconds later, one request at a time
//! ([`PendingRedraws`]): a button that comes after the first render still shows. A click
//! delivers `UiEvent::TitleBarAction` to the declaring plugin on a thread of its own, with the
//! channel shown when the loader knows it.
//!
//! The title bar is the window's drag area: the row blocks hits, or the OS takes the click. The
//! row sits in the title bar's empty left part, right of the toolbox's place
//! ([`crate::ui::toolbox::LEFT`]), so the two never cover each other.
//!
//! ChannelTabs' bar of bookmarks is a line of its own under the title bar, where Discord's tabs
//! are: drawn from `config.toml` ([`crate::ui::bookmark_bar`]), its clicks sent as entries of that
//! plugin. Where the element rules that make room for it do nothing, it stands in the buttons' row.
//!
//! Needs the element, text, style (with its layout) and click functions; without one the surface
//! stays off and the log says which. Seen on Windows, Stable 2.0.102170.

use crate::hooks::abi::Memory;
use crate::hooks::element::{Block, Builders, Child, ElementError, Placement, holds_element};
use crate::hooks::element_rules::{self, Owner};
use crate::hooks::frames::Frames;
use crate::hooks::guard::LogFn;
use crate::hooks::kit_draw::KitDraw;
use crate::hooks::menu_sink::{Item, MenuSink};
use crate::hooks::pending_redraw::PendingRedraws;
use crate::hooks::style::{Align, Direction, Length, Style};
use crate::hooks::view_wrap::{RenderCall, ViewHook};
use crate::log::Logger;
use crate::theme::elements::Elements;
use crate::ui::bookmark_bar;
use crate::ui::kit::{Node, Press, Tone};
use phoecord_core::MenuKind;
use phoecord_plugins::channel_tabs;
use phoecord_transport::config::Paths;
use phoecord_transport::menu::MenuClick;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use std::time::Duration;

/// The click keys of the title bar's buttons: a base of their own.
pub const TITLE_BAR_KEYS: usize = crate::hooks::click::ROUTED_KEYS + (12 << 20);

/// Buttons shown at most: the title bar's empty part has room for few.
pub const MAX_BUTTONS: usize = 4;

/// The click key of CollapsibleUI's button, past the plugins' own.
const PANELS_KEY: usize = MAX_BUTTONS;

/// The click key of the bookmark bar's first button; its others follow.
const BOOKMARK_KEYS: usize = PANELS_KEY + 1;

/// How often the buttons are asked for, and the title bar rendered again.
const REFRESH: Duration = Duration::from_secs(3);

/// The pinned row's element ID (element rules: `#phoecord-title-buttons`).
const ID: &str = "phoecord-title-buttons";

/// Where the row sits: near the top, past the toolbox's button (which starts at
/// [`crate::ui::toolbox::LEFT`] and is about 100 px wide).
pub const PLACE: Placement = Placement {
    top: 4.0,
    right: 200.0,
    from_bottom: false,
    from_left: true,
};

/// Where it sits while ChannelTabs is on: Discord's tabs stand on the left from there on, and the
/// "+" after them, so the row ends before the inbox instead (seen on Stable 2.0.102170).
pub const PLACE_BY_TABS: Placement = Placement {
    right: 224.0,
    from_left: false,
    ..PLACE
};

/// Where the bookmark bar begins; its rule ends it at the right edge.
const BAR_PLACE: Placement = Placement {
    top: bookmark_bar::TOP,
    right: bookmark_bar::SIDE,
    from_bottom: false,
    from_left: true,
};

/// How often, and how many times, the config is looked at after a click on the bar: the proxy
/// writes it a moment later.
const AFTER_CLICK: (Duration, usize) = (Duration::from_millis(200), 15);

/// The space between the buttons.
const GAP: f32 = 6.0;

/// One plugin button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    /// The declaring plugin's id.
    pub plugin: String,
    /// Its entry id, as the click event's `entry`.
    pub entry: String,
    /// Its label, already in the user's language.
    pub label: String,
}

/// The title bar's buttons among a sink's menu entries, in order, at most [`MAX_BUTTONS`].
pub fn buttons_of(items: Vec<Item>) -> Vec<Button> {
    items
        .into_iter()
        .filter(|i| MenuKind::from_name(&i.menu) == Some(MenuKind::TitleBar))
        // Its entries are the bookmarks' clicks, drawn from the settings.
        .filter(|i| i.plugin != channel_tabs::PLUGIN_ID)
        .take(MAX_BUTTONS)
        .map(|i| Button {
            plugin: i.plugin,
            entry: i.entry,
            label: i.label,
        })
        .collect()
}

/// The `index`th button as a kit node: the toolbox's kind of button, in the text colour.
pub fn node(index: usize, b: &Button) -> Node {
    Node::button(
        b.label.clone(),
        Tone::Text,
        Press {
            id: format!("title-bar-{}-{}", b.plugin, b.entry),
            key: index,
        },
    )
}

/// The channel shown now, when the loader knows it.
pub type Shown = fn() -> Option<u64>;

/// What the buttons read and do.
pub struct TitleButtons {
    sink: Option<Arc<dyn MenuSink>>,
    shown: Shown,
    buttons: RwLock<Vec<Button>>,
    /// ChannelTabs' bookmarks; `None` while it draws no bar.
    bookmarks: RwLock<Option<Vec<channel_tabs::Bookmark>>>,
    config: bookmark_bar::Follower,
    /// Discord's tabs were turned on at start: they need the row's usual place.
    tabs: bool,
    /// Whether the bookmarks have their line under the title bar.
    own_line: AtomicBool,
    log: Option<LogFn>,
}

impl TitleButtons {
    /// Buttons of `sink`'s entries (call [`TitleButtons::refresh`] or [`TitleButtons::start`] to
    /// fill them); `shown` gives a click its channel. No config is followed: no
    /// bookmarks.
    pub fn new(sink: Option<Arc<dyn MenuSink>>, shown: Shown) -> Arc<TitleButtons> {
        TitleButtons::with(sink, shown, bookmark_bar::Follower::default(), None)
    }

    /// As [`TitleButtons::new`], with the bookmarks of `config.toml` and saying each click in
    /// `log`.
    pub fn logged(sink: Option<Arc<dyn MenuSink>>, shown: Shown, log: LogFn) -> Arc<TitleButtons> {
        let path = Paths::resolve().config;
        let config = bookmark_bar::Follower::of(path);
        TitleButtons::with(sink, shown, config, Some(log))
    }

    fn with(
        sink: Option<Arc<dyn MenuSink>>,
        shown: Shown,
        config: bookmark_bar::Follower,
        log: Option<LogFn>,
    ) -> Arc<TitleButtons> {
        Arc::new(TitleButtons {
            sink,
            shown,
            buttons: RwLock::new(Vec::new()),
            bookmarks: RwLock::default(),
            tabs: config.tabs(),
            config,
            own_line: AtomicBool::new(false),
            log,
        })
    }

    fn place(&self) -> Placement {
        if self.tabs { PLACE_BY_TABS } else { PLACE }
    }

    /// Asks the sink for the buttons. May block (IPC): never on the UI thread.
    pub fn refresh(&self) {
        if self.read_bookmarks() && self.log.is_some() {
            element_rules::refresh::want_frame();
        }
        let Some(sink) = &self.sink else { return };
        // A failed ask keeps what is shown, so the buttons do not blink.
        let Some(items) = sink.try_items() else {
            return;
        };
        let now = buttons_of(items);
        let mut buttons = self.buttons.write().unwrap_or_else(PoisonError::into_inner);
        if *buttons != now {
            *buttons = now;
        }
    }

    /// Reads the bookmarks and makes room for them; whether they changed.
    fn read_bookmarks(&self) -> bool {
        let bar = self.config.look();
        // Only a running client's buttons have a log: the rules are the whole process's.
        if self.log.is_some() {
            self.make_room(bar.is_some());
        }
        let mut kept = self
            .bookmarks
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let new = *kept != bar;
        *kept = bar;
        new
    }

    /// Puts the bar's rules in effect or takes them away. Never on the UI thread.
    fn make_room(&self, bar: bool) {
        static RULES: OnceLock<Arc<Elements>> = OnceLock::new();
        let usable = element_rules::unusable().is_none();
        if usable {
            let rules = bar.then(|| {
                RULES
                    .get_or_init(|| {
                        let css = [bookmark_bar::css()];
                        Arc::new(Elements::parse(&css, &Default::default()))
                    })
                    .clone()
            });
            element_rules::set_own(Owner::Bookmarks, rules, &Logger::from_env());
        }
        self.own_line.store(usable, Ordering::Release);
    }

    /// Refreshes the buttons now and every few seconds, on a thread of its own; `false` when it
    /// cannot start.
    pub fn start(self: &Arc<TitleButtons>) -> bool {
        if self.sink.is_none() {
            return true;
        }
        let me = self.clone();
        std::thread::Builder::new()
            .name("phoecord-title-bar".into())
            .spawn(move || {
                loop {
                    me.refresh();
                    std::thread::sleep(REFRESH);
                }
            })
            .is_ok()
    }

    /// The buttons now; a frame never waits for a refresh.
    ///
    /// CollapsibleUI's own goes first, so it is always at the same place.
    pub fn now(&self) -> Vec<Node> {
        let buttons = self.buttons.read().unwrap_or_else(PoisonError::into_inner);
        crate::hooks::collapsible_ui::title_button(PANELS_KEY)
            .into_iter()
            .chain(buttons.iter().enumerate().map(|(i, b)| node(i, b)))
            .chain(
                (!self.own_line.load(Ordering::Acquire))
                    .then(|| self.bookmark_nodes())
                    .into_iter()
                    .flatten(),
            )
            .collect()
    }

    /// The bar's buttons, for its line under the title bar; empty while it has none.
    fn line(&self) -> Vec<Node> {
        if self.own_line.load(Ordering::Acquire) {
            self.bookmark_nodes()
        } else {
            Vec::new()
        }
    }

    fn bookmark_nodes(&self) -> Vec<Node> {
        let bar = self
            .bookmarks
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        bar.as_ref().map_or_else(Vec::new, |bar| {
            bookmark_bar::nodes(bar, (self.shown)(), BOOKMARK_KEYS)
        })
    }

    /// A click on the bookmark bar: the plugin opens the channel, or keeps the one on screen.
    fn press_bookmark(self: &Arc<Self>, key: usize) {
        // The star is key 0, so there is one more button than there are bookmarks.
        let last = self
            .bookmarks
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(Vec::len);
        if last.is_none_or(|last| key > last) {
            return;
        }
        let (Some(entry), Some(sink)) = (bookmark_bar::entry(key), self.sink.clone()) else {
            return;
        };
        let click = MenuClick::TitleBar {
            channel_id: (self.shown)(),
        };
        let me = self.clone();
        // The plugin may ask Discord for the channel's name: never on the UI thread.
        let _ = std::thread::Builder::new()
            .name("phoecord-bookmark".into())
            .spawn(move || {
                sink.click(channel_tabs::PLUGIN_ID, &entry, click);
                let (wait, times) = AFTER_CLICK;
                for _ in 0..times {
                    if me.read_bookmarks() {
                        element_rules::refresh::want_frame();
                        break;
                    }
                    std::thread::sleep(wait);
                }
            });
    }

    /// The click of `key` (less [`TITLE_BAR_KEYS`]): delivered to the plugin on a thread of its
    /// own.
    pub fn press(self: &Arc<Self>, key: usize) {
        if let Some(key) = key.checked_sub(BOOKMARK_KEYS) {
            return self.press_bookmark(key);
        }
        if key == PANELS_KEY {
            return crate::hooks::collapsible_ui::toggle_menu();
        }
        let Some(button) = self
            .buttons
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .cloned()
        else {
            return;
        };
        let Some(sink) = self.sink.clone() else {
            return;
        };
        // A plugin whose window is a settings page (QuestMaster) opens a real window for this.
        crate::ui::plugin_pages::as_window(&button.plugin);
        let click = MenuClick::TitleBar {
            channel_id: (self.shown)(),
        };
        // Which button was clicked, for the live checks: the click reaches no log further on in
        // the client when it goes to the proxy.
        if let Some(log) = &self.log {
            log(&format!(
                "title bar buttons: click {}/{} sent to the plugin",
                button.plugin, button.entry
            ));
        }
        // The plugin may take its time (kv store, IPC): never on the UI thread.
        let _ = std::thread::Builder::new()
            .name("phoecord-title-bar-click".into())
            .spawn(move || sink.click(&button.plugin, &button.entry, click));
    }

    /// Routes the buttons' clicks here.
    pub fn route(self: &Arc<TitleButtons>) -> bool {
        let me = self.clone();
        crate::hooks::click::route(TITLE_BAR_KEYS, move |key, _app| {
            me.press(key);
            // The plugin opens a window from its own thread or from the proxy.
            // SAFETY: a click runs on the client's UI thread, outside a draw.
            unsafe { crate::hooks::modal::watch(0) };
        })
    }
}

/// The surface.
pub struct TitleBarHook<M> {
    memory: M,
    builders: Builders,
    buttons: Arc<TitleButtons>,
    frames: Option<Frames>,
    /// The redraw already asked for: other renders must not start chains of their own.
    asked: PendingRedraws,
    log: LogFn,
    off: AtomicBool,
}

impl<M: Memory + Send + Sync + 'static> TitleBarHook<M> {
    /// # Safety
    /// `builders`, with their text, styling, layout and clicks, and `frames` must be the client's
    /// own functions, and the surface registered only on `ChromeView`'s render in that client.
    pub unsafe fn new(
        memory: M,
        builders: Builders,
        buttons: Arc<TitleButtons>,
        frames: Option<Frames>,
        log: LogFn,
    ) -> TitleBarHook<M> {
        TitleBarHook {
            memory,
            builders,
            buttons,
            frames,
            asked: PendingRedraws::new(),
            log,
            off: AtomicBool::new(false),
        }
    }

    /// Turns the surface off for the rest of the run, saying why the first time.
    fn turn_off(&self, why: &str) {
        if !self.off.swap(true, Ordering::AcqRel) {
            (self.log)(&format!("title bar buttons: off ({why})"));
        }
    }

    /// The row of buttons pinned over the title bar.
    ///
    /// # Safety
    /// As [`ViewHook::after`] of this hook: on the UI thread, right after `ChromeView`'s render.
    unsafe fn pin(&self, call: &RenderCall, nodes: &[Node]) -> Result<bool, ElementError> {
        let style = Style {
            flex: Some(Direction::Row),
            align: Some(Align::Center),
            gap: Some(GAP),
            // The title bar is the window's drag area: without this the OS takes the click.
            blocks_hits: true,
            ..Style::default()
        };
        // SAFETY: forwarded from the caller's contract.
        unsafe { self.pin_row(call, nodes, style, self.buttons.place(), ID, false) }
    }

    /// The bookmarks' line under the title bar; what does not fit scrolls sideways.
    ///
    /// # Safety
    /// As [`TitleBarHook::pin`].
    unsafe fn pin_line(&self, call: &RenderCall, nodes: &[Node]) -> Result<bool, ElementError> {
        let style = Style {
            flex: Some(Direction::Row),
            align: Some(Align::Center),
            gap: Some(GAP),
            width: Some(Length::Fraction(1.0)),
            height: Some(Length::Px(bookmark_bar::HEIGHT)),
            scroll_x: true,
            blocks_hits: true,
            ..Style::default()
        };
        // SAFETY: forwarded from the caller's contract.
        unsafe { self.pin_row(call, nodes, style, BAR_PLACE, bookmark_bar::ID, true) }
    }

    /// `nodes` in a row of `style`, pinned at `place` as `id`; with `whole` each keeps its width.
    ///
    /// # Safety
    /// As [`TitleBarHook::pin`].
    unsafe fn pin_row(
        &self,
        call: &RenderCall,
        nodes: &[Node],
        style: Style,
        place: Placement,
        id: &'static str,
        whole: bool,
    ) -> Result<bool, ElementError> {
        let kit = KitDraw {
            builders: &self.builders,
            key_base: TITLE_BAR_KEYS,
            secondary: None,
        };
        let mut children = Vec::with_capacity(nodes.len());
        for n in nodes {
            // SAFETY: forwarded from the caller's contract.
            match unsafe { kit.draw(n) } {
                Some(child) if whole => {
                    let inner: [Child; 1] = [child];
                    let kept = Block {
                        style: Style {
                            shrink: Some(0.0),
                            ..Style::default()
                        },
                        children: &inner,
                        ..Block::default()
                    };
                    // SAFETY: forwarded; the child is used once.
                    children.push(unsafe { self.builders.block(&kept) }?.element);
                }
                Some(child) => children.push(child),
                // No room for a new text: nothing in this draw, not off for good.
                None => return Ok(crate::hooks::element::strings_full()),
            }
        }
        let row = Block {
            style,
            children: &children,
            // A scrolling row keeps its place under an id.
            id: whole.then_some("phoecord-bookmarks"),
            ..Block::default()
        };
        // SAFETY: forwarded; the children are used in the row, never again.
        let built = unsafe { self.builders.block(&row) }?;
        // SAFETY: forwarded.
        unsafe {
            // On macOS this is the root view's content, the flexible child of a column.
            if cfg!(target_os = "macos") {
                self.builders.overlay_column_named(
                    &self.memory,
                    call.out,
                    &[built.element],
                    place,
                    id,
                )
            } else {
                self.builders
                    .overlay_named(&self.memory, call.out, &[built.element], place, id)
            }
        }
    }
}

impl<M: Memory + Send + Sync + 'static> ViewHook for TitleBarHook<M> {
    fn after(&self, call: &RenderCall) {
        if self.off.load(Ordering::Acquire) {
            return;
        }
        if let Some(frames) = &self.frames {
            // SAFETY: a render's own window and context, on the UI thread: the title bar is
            // rendered again in a few seconds, so buttons that come later show.
            let _ = unsafe {
                self.asked
                    .request_in(frames, &self.memory, call.window, call.cx, REFRESH)
            };
        }
        let nodes = self.buttons.now();
        let line = self.buttons.line();
        if nodes.is_empty() && line.is_empty() {
            return;
        }
        // Checked before anything is built: an element made for nothing would never be dropped.
        if !holds_element(&self.memory, call.out) {
            self.turn_off("the render's output is not an element");
            return;
        }
        // SAFETY: `new`'s contract: the functions are the client's own, and this runs from the
        // wrap of `ChromeView`'s render, right after it, on the UI thread.
        let pinned = unsafe {
            let row = if nodes.is_empty() {
                Ok(true)
            } else {
                self.pin(call, &nodes)
            };
            match row {
                Ok(true) if !line.is_empty() => self.pin_line(call, &line),
                row => row,
            }
        };
        match pinned {
            Ok(true) => {}
            Ok(false) => self.turn_off("the buttons cannot be pinned in this client"),
            Err(e) => self.turn_off(&format!("nothing added: {e:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::View;
    use crate::hooks::element::stand_in;
    use std::sync::Mutex;
    use std::sync::mpsc;

    fn item(plugin: &str, entry: &str, menu: &str) -> Item {
        Item {
            plugin: plugin.into(),
            entry: entry.into(),
            label: format!("{plugin} {entry}"),
            menu: menu.into(),
            icon: None,
            when: None,
        }
    }

    struct Fixed(Vec<Item>);
    impl MenuSink for Fixed {
        fn items(&self) -> Vec<Item> {
            self.0.clone()
        }
        fn click(&self, _: &str, _: &str, _: MenuClick) {}
    }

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

    fn call(out: usize) -> RenderCall {
        RenderCall {
            view: View::WindowChrome,
            out,
            state: 0x10,
            window: 0x20,
            cx: 0x40,
        }
    }

    fn surface(
        out: usize,
        buttons: Arc<TitleButtons>,
    ) -> (TitleBarHook<Out>, Arc<Mutex<Vec<String>>>) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let log: LogFn = Arc::new(move |line: &str| sink.lock().unwrap().push(line.into()));
        // SAFETY: the functions are the stand-ins; nothing is registered in a client.
        let hook = unsafe { TitleBarHook::new(Out(out), stand_in::BUILDERS, buttons, None, log) };
        (hook, lines)
    }

    #[test]
    fn many_renders_within_the_refresh_leave_one_pending_request() {
        use crate::hooks::frames::tests::{Direct, frames, setup};
        let (window, list, _items) = setup();
        let buttons = TitleButtons::new(None, || None);
        let log: LogFn = Arc::new(|_: &str| {});
        // SAFETY: stand-ins; nothing is registered in a client.
        let hook =
            unsafe { TitleBarHook::new(Direct, stand_in::BUILDERS, buttons, Some(frames()), log) };
        let cx: [u32; 4] = [0, 0, 11, 1];
        let render = |cx: &[u32; 4]| {
            hook.after(&RenderCall {
                window: window.0.as_ptr() as usize,
                cx: cx.as_ptr() as usize,
                ..call(0)
            })
        };
        for _ in 0..50 {
            render(&cx);
        }
        assert_eq!(list.len, 1);
        // The title bar built anew is another view: the request above never renders it.
        let rebuilt: [u32; 4] = [0, 0, 11, 3];
        for _ in 0..10 {
            render(&rebuilt);
        }
        assert_eq!(list.len, 2);
    }

    #[test]
    fn only_the_title_bar_entries_are_buttons_and_at_most_four() {
        let mut items = vec![item("a", "x", "chat_bar"), item("b", "y", "server_list")];
        items.extend((0..6).map(|i| item("rmcord", &format!("e{i}"), "title_bar")));
        let buttons = buttons_of(items);
        assert_eq!(buttons.len(), MAX_BUTTONS);
        assert!(buttons.iter().all(|b| b.plugin == "rmcord"));
        assert_eq!(buttons[0].entry, "e0");
    }

    #[test]
    fn the_buttons_are_pinned_over_the_title_bar_once_known() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let buttons = TitleButtons::new(
            Some(Arc::new(Fixed(vec![item("rmcord", "panel", "title_bar")]))),
            || None,
        );
        let (hook, lines) = surface(at, buttons.clone());
        stand_in::take();
        stand_in::take_looks();
        // Before the first ask: nothing drawn, the window left alone, the surface still on.
        hook.after(&call(at));
        assert_eq!(out, [0x11, 0x22, 0x33, 0]);
        buttons.refresh();
        hook.after(&call(at));
        assert_ne!(out, [0x11, 0x22, 0x33, 0]);
        let texts: Vec<String> = stand_in::take()
            .into_iter()
            .filter_map(|c| match c {
                stand_in::Call::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["rmcord panel"]);
        let looks = stand_in::take_looks();
        let holder = looks.iter().find(|l| l.layout.position == 1).unwrap();
        assert_eq!(holder.layout.top, (1, PLACE.top / 16.0));
        assert_eq!(
            holder.layout.left,
            (1, PLACE.right / 16.0),
            "from the left edge"
        );
        assert!(lines.lock().unwrap().is_empty());
    }

    /// Hands each click on.
    struct Heard(Vec<Item>, mpsc::Sender<(String, String, MenuClick)>);
    impl MenuSink for Heard {
        fn items(&self) -> Vec<Item> {
            self.0.clone()
        }
        fn click(&self, plugin: &str, entry: &str, click: MenuClick) {
            let _ = self.1.send((plugin.into(), entry.into(), click));
        }
    }

    #[test]
    fn a_click_reaches_its_plugin_and_a_page_plugin_opens_a_real_window() {
        use crate::ui::plugin_pages::{IMPLICIT, take, window};
        use phoecord_core::Modal;
        let (tx, rx) = mpsc::channel();
        let items = vec![
            item("rmcord", "panel", "title_bar"),
            item(IMPLICIT, "dashboard", "title_bar"),
        ];
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = lines.clone();
        let log: LogFn = Arc::new(move |line: &str| sink.lock().unwrap().push(line.into()));
        let buttons = TitleButtons::logged(Some(Arc::new(Heard(items, tx))), || Some(9), log);
        buttons.refresh();
        // A page's window, as QuestMaster's after its autoStart (another page's plugin here: the
        // pages' tests use QuestMaster's).
        let modal = Modal::new("implicit", "Implicit Friends");
        assert!(take(IMPLICIT, &modal));
        buttons.press(1);
        let (plugin, entry, click) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((plugin.as_str(), entry.as_str()), (IMPLICIT, "dashboard"));
        assert_eq!(
            click,
            MenuClick::TitleBar {
                channel_id: Some(9)
            }
        );
        assert_eq!(
            lines.lock().unwrap().as_slice(),
            ["title bar buttons: click implicit_relationships/dashboard sent to the plugin"]
        );
        // What it opens now is a window, not the page nobody looks at.
        assert!(!take(IMPLICIT, &modal));
        assert_eq!(window(IMPLICIT), None);
        // rmcord has no page: its click changes nothing there.
        buttons.press(0);
        let (plugin, ..) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(plugin, "rmcord");
        // Back to the page for the other tests.
        assert!(!crate::ui::plugin_pages::selected(Some(IMPLICIT)));
    }

    #[test]
    fn the_row_sits_right_of_the_toolbox() {
        const {
            assert!(PLACE.from_left);
            assert!(PLACE.right > crate::ui::toolbox::LEFT + 100.0);
        }
    }

    #[test]
    fn an_output_that_is_no_element_turns_the_surface_off_and_says_why() {
        let buttons = TitleButtons::new(
            Some(Arc::new(Fixed(vec![item("rmcord", "panel", "title_bar")]))),
            || None,
        );
        buttons.refresh();
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (hook, lines) = surface(at, buttons);
        // The stand-in memory knows `at`; the render's output is elsewhere: no element there.
        hook.after(&call(0xdead_0000));
        hook.after(&call(0xdead_0000));
        assert_eq!(out, [0x11, 0x22, 0x33, 0]);
        let lines = lines.lock().unwrap();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("title bar buttons: off"), "{lines:?}");
    }

    #[test]
    fn a_click_reaches_the_declaring_plugin_with_the_shown_channel() {
        struct Spy(Mutex<mpsc::Sender<(String, String, MenuClick)>>);
        impl MenuSink for Spy {
            fn items(&self) -> Vec<Item> {
                vec![
                    item("a", "x", "title_bar"),
                    item("rmcord", "panel", "title_bar"),
                ]
            }
            fn click(&self, plugin: &str, entry: &str, click: MenuClick) {
                let _ = self
                    .0
                    .lock()
                    .unwrap()
                    .send((plugin.into(), entry.into(), click));
            }
        }
        let (tx, rx) = mpsc::channel();
        let buttons = TitleButtons::new(Some(Arc::new(Spy(Mutex::new(tx)))), || Some(9));
        buttons.refresh();
        buttons.press(1);
        let (plugin, entry, click) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((plugin.as_str(), entry.as_str()), ("rmcord", "panel"));
        assert_eq!(
            click,
            MenuClick::TitleBar {
                channel_id: Some(9)
            }
        );
        assert_eq!(click.kind(), MenuKind::TitleBar);
        buttons.press(9);
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());

        // With a bar: the star, a bookmark, and nothing past the last one.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let text = "[plugins.channel_tabs]\nenabled = true\nbookmarks = [\"1/2/a\"]\n";
        std::fs::write(&path, text).unwrap();
        let (tx, rx) = mpsc::channel();
        let sink: Arc<dyn MenuSink> = Arc::new(Spy(Mutex::new(tx)));
        let config = bookmark_bar::Follower::of(path);
        let buttons = TitleButtons::with(Some(sink), || Some(9), config, None);
        buttons.refresh();
        assert_eq!(
            buttons.now().len(),
            4,
            "two buttons, the star and a bookmark"
        );
        let at = buttons.place();
        assert!(!at.from_left, "Discord's tabs are on the left");
        assert!(TitleButtons::new(None, || None).place().from_left);
        let pressed = [
            (BOOKMARK_KEYS, channel_tabs::TOGGLE.to_owned()),
            (BOOKMARK_KEYS + 1, channel_tabs::entry_of(0)),
        ];
        for (key, id) in pressed {
            buttons.press(key);
            let (plugin, entry, _) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!((plugin.as_str(), entry), (channel_tabs::PLUGIN_ID, id));
        }
        buttons.press(BOOKMARK_KEYS + 2);
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    }
}
