//! What stands behind PhoeCord's settings page on the running Phoenix (task 2.3.3): where its
//! rows come from, what a click does, and installing a package.
//!
//! * **In-process launch:** the loader's own engine ([`engine_page`], [`engine_commit`],
//!   [`packages::engine_install`]).
//! * **Proxy transport:** the plugins come over the loader IPC (`plugins.get`, asked on a thread
//!   of its own, never the client's), a click is written to `config.toml` ([`file_commit`]) and an
//!   install only commits to the store; the proxy picks both up live.
//! * **Install:** the page's switch opens the system's file dialog (a `.zip`, or a package
//!   folder's `plugin.toml`), checks the package ([`packages::stage`]) and asks with everything it
//!   wants ([`packages::confirm`]) before committing. Both dialogs are Windows' own, on a thread
//!   of PhoeCord's, so nothing waits on the client's UI thread. `comdlg32` and `user32` are loaded
//!   only then: the loader sideloads as a system DLL and must not add imports.
//!
//! The page is rebuilt at most once in [`FRESH`], and after every click. **Not run on Phoenix**
//! (2.5.1).
//!
//! [`engine_page`]: crate::ui::settings::engine_page
//! [`engine_commit`]: crate::ui::settings::engine_commit
//! [`file_commit`]: crate::ui::settings::file_commit

use crate::hooks::guard::LogFn;
use crate::hooks::settings_sidebar::Labels;
use crate::ipc::{Msg, PluginInfo};
use crate::ui::packages;
use crate::ui::settings::{self, EditError, Page};
use crate::ui::settings_view::{self, Action, Actions, Item};
use crate::ui::themes;
use phoecord_i18n::Localizer;
use phoecord_transport::Engine;
use phoecord_transport::config::{Config, Paths};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long a built page is drawn before it is built again.
pub const FRESH: Duration = Duration::from_secs(1);
/// How often the proxy is asked for its plugins while the page is open.
const ASK: Duration = Duration::from_secs(5);

/// Who runs the plugins.
pub enum Plugins {
    Engine(Arc<Engine>),
    /// The proxy, by the name of its loader pipe.
    Proxy(String),
}

#[derive(Default)]
struct Cache {
    items: Option<(Instant, Arc<Vec<Item>>)>,
    labels: Option<(Instant, Labels)>,
    /// The proxy's last answer.
    infos: Option<Arc<Vec<PluginInfo>>>,
    asked: Option<Instant>,
}

/// The settings page's host. One for the process.
pub struct Host {
    plugins: Plugins,
    paths: Paths,
    log: LogFn,
    cache: Mutex<Cache>,
    actions: Mutex<Actions>,
    installing: AtomicBool,
    /// Whether the title bar's toolbox is open (2.3.23).
    toolbox: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Host {
    pub fn new(plugins: Plugins, paths: Paths, log: LogFn) -> Arc<Host> {
        Arc::new(Host {
            plugins,
            paths,
            log,
            cache: Mutex::default(),
            actions: Mutex::default(),
            installing: AtomicBool::new(false),
            toolbox: AtomicBool::new(false),
        })
    }

    /// The numbers the switches report.
    pub fn actions(&self) -> MutexGuard<'_, Actions> {
        lock(&self.actions)
    }

    /// Where the picker looks for themes (`*.toml`). TODO(2.3.22): nothing copies the shipped
    /// `themes/` here yet.
    fn themes_dir(&self) -> PathBuf {
        self.paths.data.join("themes")
    }

    /// The file the theme hook loads and `watch_theme` polls: `theme.toml` next to `config.toml`,
    /// through the same helper, so the picker and the hook cannot drift apart.
    fn theme_file(&self) -> PathBuf {
        crate::theme::user_theme_path(&self.paths.config)
    }

    /// The config as the plugins have it now.
    fn config(&self) -> Config {
        match &self.plugins {
            Plugins::Engine(engine) => (*engine.cfg()).clone(),
            Plugins::Proxy(_) => Config::load(&self.paths.config).unwrap_or_default(),
        }
    }

    fn strings(&self) -> Localizer {
        Localizer::new(&settings::language(&self.config()))
    }

    /// The names of PhoeCord's section in the settings sidebar (2.3.24), in the language set
    /// now; `None` when a string cannot be kept. They are asked for on every draw, so they are
    /// built as seldom as the page.
    pub fn sidebar_labels(&self) -> Option<Labels> {
        if let Some((at, labels)) = lock(&self.cache).labels
            && at.elapsed() < FRESH
        {
            return Some(labels);
        }
        let tr = self.strings();
        let labels = Labels::new(&|key| tr.t(key))?;
        lock(&self.cache).labels = Some((Instant::now(), labels));
        Some(labels)
    }

    /// What the page shows now.
    pub fn items(self: &Arc<Host>) -> Arc<Vec<Item>> {
        self.ask_the_proxy();
        let mut cache = lock(&self.cache);
        if let Some((at, items)) = &cache.items
            && at.elapsed() < FRESH
        {
            return items.clone();
        }
        let config = self.config();
        let lang = settings::language(&config);
        let page = match &self.plugins {
            Plugins::Engine(engine) => {
                settings::engine_page(engine, &self.paths.data.join("plugins"), "")
            }
            Plugins::Proxy(_) => {
                let infos = cache.infos.clone();
                let answered = infos.is_some();
                let mut page: Page =
                    settings::ipc_page(infos.as_deref().map_or(&[], |i| i), &config, &lang, "");
                if !answered {
                    // Nothing to say yet: "no plugin matches" would be wrong.
                    page.empty = None;
                }
                page
            }
        };
        let tr = Localizer::new(&lang);
        let themes = themes::page(&self.themes_dir(), &self.theme_file());
        let items = Arc::new(settings_view::items(&page, &themes, &|key| tr.t(key)));
        cache.items = Some((Instant::now(), items.clone()));
        items
    }

    /// On the proxy transport, asks for the plugins on a thread of its own when due.
    fn ask_the_proxy(self: &Arc<Host>) {
        let Plugins::Proxy(pipe) = &self.plugins else {
            return;
        };
        {
            let mut cache = lock(&self.cache);
            if cache.asked.is_some_and(|at| at.elapsed() < ASK) {
                return;
            }
            cache.asked = Some(Instant::now());
        }
        let (host, pipe) = (self.clone(), pipe.clone());
        std::thread::spawn(move || {
            let last = |m: &Msg| !matches!(m, Msg::PluginsList { more: true, .. });
            match crate::pipe::request_until(&pipe, &Msg::PluginsGet { id: 1 }, last) {
                Ok(lines) => {
                    let infos = lines
                        .into_iter()
                        .filter_map(|m| match m {
                            Msg::PluginsList { plugins, .. } => Some(plugins),
                            _ => None,
                        })
                        .flatten()
                        .collect();
                    let mut cache = lock(&host.cache);
                    cache.infos = Some(Arc::new(infos));
                    cache.items = None;
                }
                Err(e) => (host.log)(&format!(
                    "settings page: no plugin list from the proxy ({e})"
                )),
            }
        });
    }

    /// The next [`Host::items`] builds the page again, and asks the proxy again.
    fn forget(&self) {
        let mut cache = lock(&self.cache);
        cache.items = None;
        cache.asked = None;
    }

    /// The switch with `key` was clicked and now shows `on`. Called on the client's UI thread.
    pub fn click(self: &Arc<Host>, key: usize, on: bool) {
        let Some(action) = self.actions().get(key).cloned() else {
            return;
        };
        if action == Action::Toolbox {
            self.toolbox.store(on, Ordering::Release);
            return;
        }
        if action == Action::Install {
            if on {
                self.start_install();
            }
            return;
        }
        if let Action::Theme { id } = &action {
            // Turning the active theme off leaves it active: the page is drawn again as it is.
            if on && let Err(e) = themes::select(&self.themes_dir(), id, &self.theme_file()) {
                self.report_theme_failure(&e);
            }
            lock(&self.cache).items = None;
            return;
        }
        let Some(edit) = settings_view::edit(&action, on) else {
            return;
        };
        let saved = match &self.plugins {
            Plugins::Engine(engine) => settings::engine_commit(engine, &edit),
            Plugins::Proxy(_) => {
                let infos = lock(&self.cache).infos.clone().unwrap_or_default();
                settings::file_commit(&self.paths.config, &infos, &edit).map(drop)
            }
        };
        if let Err(e) = saved {
            self.report_refusal(&e);
        }
        lock(&self.cache).items = None;
    }

    fn report_refusal(&self, e: &EditError) {
        let tr = self.strings();
        let title = tr.t("phoenix-settings-save-failed");
        let body = e.text(&|key| tr.t(key));
        (self.log)(&format!("settings page: {title} ({body})"));
        std::thread::spawn(move || dialogs::tell(&title, &body));
    }

    fn report_theme_failure(&self, e: &themes::ThemeError) {
        let tr = self.strings();
        let title = tr.t("phoenix-settings-theme-failed");
        let body = e.to_string();
        (self.log)(&format!("settings page: {title} ({body})"));
        std::thread::spawn(move || dialogs::tell(&title, &body));
    }

    fn start_install(self: &Arc<Host>) {
        if self.installing.swap(true, Ordering::AcqRel) {
            return;
        }
        let host = self.clone();
        std::thread::spawn(move || {
            host.install();
            host.installing.store(false, Ordering::Release);
            host.forget();
        });
    }

    /// The whole install, on PhoeCord's own thread.
    fn install(&self) {
        let tr = self.strings();
        let Some(path) = dialogs::pick_package(&tr.t("phoenix-settings-install-pick")) else {
            return;
        };
        let ui = packages::localized(&tr);
        let store = packages::store(&self.paths.data, &self.paths.config);
        let failed = |e: &phoecord_catalog::store::Error| {
            let why = packages::error_text(e, &ui);
            (self.log)(&format!("settings page: package not installed ({why})"));
            dialogs::tell(&tr.t("phoenix-settings-install-failed"), &why);
        };
        let candidate = match packages::stage(&store, &path) {
            Ok(c) => c,
            Err(e) => return failed(&e),
        };
        let confirm = packages::confirm(&candidate, &ui);
        if !dialogs::ask(&confirm.title, &settings_view::dialog_body(&confirm)) {
            return store.discard(&candidate);
        }
        let installed = match &self.plugins {
            Plugins::Engine(engine) => packages::engine_install(engine, &store, &candidate),
            Plugins::Proxy(_) => store.commit(&candidate),
        };
        match installed {
            Ok(id) => {
                (self.log)(&format!("settings page: package {id} installed"));
                let name = candidate.manifest.manifest.name.clone();
                let done = ui("phoenix-settings-install-done", &[("name", &name)]);
                dialogs::tell(&confirm.title, &done);
            }
            Err(e) => failed(&e),
        }
    }
}

impl crate::hooks::account::Source for Arc<Host> {
    fn items(&self) -> Arc<Vec<Item>> {
        Host::items(self)
    }

    fn actions(&self) -> MutexGuard<'_, Actions> {
        Host::actions(self)
    }
}

impl crate::hooks::toolbox::ToolboxSource for Arc<Host> {
    fn toolbox_open(&self) -> bool {
        self.toolbox.load(Ordering::Acquire)
    }
}

/// Windows' own dialogs. Both libraries come from `System32` and are loaded at the first use.
mod dialogs {
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows_sys::Win32::UI::Controls::Dialogs::{
        OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO,
        MESSAGEBOX_STYLE,
    };

    type MessageBoxFn = unsafe extern "system" fn(HWND, *const u16, *const u16, u32) -> i32;
    type OpenFileFn = unsafe extern "system" fn(*mut OPENFILENAMEW) -> i32;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// The address of `name` in the system's `library`.
    fn function(library: &str, name: &'static str) -> Option<unsafe extern "system" fn() -> isize> {
        debug_assert!(name.ends_with('\0'));
        let library = wide(library);
        // SAFETY: both strings are NUL-terminated; the library is taken from `System32` only and
        // stays loaded.
        unsafe {
            let module = LoadLibraryExW(
                library.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if module.is_null() {
                return None;
            }
            GetProcAddress(module, name.as_ptr())
        }
    }

    fn message_box(title: &str, body: &str, style: MESSAGEBOX_STYLE) -> i32 {
        let Some(address) = function("user32.dll", "MessageBoxW\0") else {
            return 0;
        };
        // SAFETY: `MessageBoxW` has this signature.
        let show: MessageBoxFn = unsafe { std::mem::transmute(address) };
        let (title, body) = (wide(title), wide(body));
        // SAFETY: no owner window; both strings are NUL-terminated and outlive the call.
        unsafe {
            show(
                std::ptr::null_mut(),
                body.as_ptr(),
                title.as_ptr(),
                style | MB_SETFOREGROUND | MB_TOPMOST,
            )
        }
    }

    pub fn tell(title: &str, body: &str) {
        message_box(title, body, MB_OK);
    }

    /// Yes or no, with "No" as the default; `false` when the box cannot be shown.
    pub fn ask(title: &str, body: &str) -> bool {
        message_box(title, body, MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES
    }

    /// The file the user picks, `None` on cancel.
    pub fn pick_package(title: &str) -> Option<PathBuf> {
        let address = function("comdlg32.dll", "GetOpenFileNameW\0")?;
        // SAFETY: `GetOpenFileNameW` has this signature.
        let open: OpenFileFn = unsafe { std::mem::transmute(address) };
        let title = wide(title);
        // Pairs of a name and its patterns, each NUL-terminated, then one more NUL.
        let filter = wide("PhoeCord package\0*.zip;plugin.toml;plugin.wasm\0");
        let mut file = vec![0u16; 32 * 1024];
        // SAFETY: this thread is PhoeCord's own; the dialog's shell parts want an apartment. A
        // failure only means one was set already.
        unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        // SAFETY: an all-zero `OPENFILENAMEW` is its empty form.
        let mut ask: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ask.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        ask.lpstrTitle = title.as_ptr();
        ask.lpstrFilter = filter.as_ptr();
        ask.lpstrFile = file.as_mut_ptr();
        ask.nMaxFile = file.len() as u32;
        ask.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        // SAFETY: every pointer in `ask` is to a buffer that outlives the call, of the length
        // given.
        if unsafe { open(&mut ask) } == 0 {
            return None;
        }
        let len = file.iter().position(|c| *c == 0)?;
        Some(PathBuf::from(std::ffi::OsString::from_wide(&file[..len])))
    }
}
