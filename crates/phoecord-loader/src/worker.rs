//! The worker's steps shared by Windows and Linux (task 3.4.4): what `entry` (Windows) and
//! `linux::entry` both run once they know the image's base. Each step takes the base and a
//! located plan, so it reads nothing OS-specific itself.

use crate::{ipc::Msg, log::Logger, pipe};
use std::time::Duration;

/// A launch on the proxy transport (task 2.4.28; Linux 3.4.4): the gateway inflate hook goes in read-only, and
/// the loader's own observer engine ([`crate::start::observer_engine_from`]) is handed each
/// dispatch the client decodes, so the UI parts fed by plugin state have data on a build where the
/// in-process transport cannot start. Nothing is changed, dropped, sent, written or notified: the
/// proxy keeps the wire. No `send` or `poll` detour, never marks the build failed, and never runs
/// when the in-process transport started (the caller only gets here for a launch that did not
/// choose it).
pub fn install_gateway_observer(log: &Logger, found: &crate::hooks::found::HookPlan, base: usize) {
    {
        let off = |why: &str| log.log(&format!("gateway observer: off ({why})"));
        let inflate = match &found.inflate {
            Ok(f) => f.rva,
            Err(e) => return off(&e.to_string()),
        };
        let paths = phoecord_transport::config::Paths::resolve();
        let out: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let engine = crate::start::observer_engine_from(&paths, &*out);
        let Ok(mut set) = crate::hook::global().lock() else {
            return off("hook set poisoned");
        };
        let sink = crate::observer::ObserverSink::with_config(
            engine.clone(),
            paths.config.clone(),
            out.clone(),
        );
        // SAFETY: `base + inflate` is the unique match of the `gateway_inflate` locator inside
        // this image.
        let prepared = unsafe {
            crate::hooks::gateway_recv::prepare_read_only(
                &mut set,
                base + inflate as usize,
                Box::new(sink),
                out,
            )
        };
        match prepared.and_then(|()| set.install_all()) {
            Ok(()) => {
                learn_account(engine.clone());
                crate::start::set_observer(engine);
                log.log(
                    "gateway observer: read-only gateway inflate hook installed; the loader's plugins see dispatches, the proxy keeps the wire",
                );
            }
            Err(e) => off(&e.to_string()),
        }
    }
}

/// Keeps the observer's account id as the proxy has it: the launch's `READY` can pass before the
/// read-only hook is in, and without the id no voice state is known to be this account's.
fn learn_account(engine: std::sync::Arc<phoecord_transport::Engine>) {
    let spawned = std::thread::Builder::new()
        .name("phoecord-account".into())
        .spawn(move || {
            let mut said = false;
            loop {
                let answer = pipe::current_pipe_name()
                    .and_then(|name| pipe::request(&name, &Msg::AccountGet { id: 1 }));
                let found = match answer {
                    Ok(Msg::AccountValue {
                        user_id: Some(id), ..
                    }) => engine.shared.account.lock().is_ok_and(|mut account| {
                        account.user_id = Some(id);
                        true
                    }),
                    _ => false,
                };
                if found && !said {
                    said = true;
                    Logger::from_env().log("gateway observer: account id from the proxy");
                }
                // Often until it is known, then now and then: another account may log in.
                std::thread::sleep(Duration::from_secs(if found { 30 } else { 2 }));
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!("gateway observer: no account thread ({e})"));
    }
}

/// The overlay (2.3.21): registered when the functions it wraps with are found. Its language is
/// read once; a missing or unreadable config leaves the system's, else English.
pub fn overlay_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::overlay;
    use phoecord_transport::config::{Config, Paths};
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("overlay: off ({e})"));
            return;
        }
    };
    // Styled cards need the style functions and their layout; without them the cards are lines.
    let styling = scan
        .element_styling()
        .ok()
        .filter(|_| scan.element_layout().is_ok());
    // The cards are text: without the text element there is nothing to draw.
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => {
            log.log(&format!("overlay: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
    };
    let builders = match styling {
        // SAFETY: as above, and the style's layout was located in this image.
        Some(styling) => unsafe {
            builders
                .with_styling(crate::hooks::element::Styling::at(
                    base + styling.rva as usize,
                    base + styling.target.interactivity_rva as usize,
                    base + styling.target.default_style_rva as usize,
                    base + styling.target.alloc_rva as usize,
                ))
                .with_layout()
        },
        None => builders,
    };
    let paths = Paths::resolve();
    let config = Config::load(&paths.config).unwrap_or_default();
    let lang = crate::ui::settings::language(&config);
    // PhoeCord's own updates, told as toasts (2.4.5, 2026-12-11).
    crate::ui::update_notice::watch(
        paths.data,
        paths.config,
        overlay::shared(),
        phoecord_i18n::Localizer::new(&lang),
        |line: &str| Logger::from_env().log(line),
    );
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the builders are the client's own, and the client is only given to the
    // view-render wrap, on the root view's render.
    let mut client =
        unsafe { overlay::WrapClient::new(builders, crate::hooks::ProcessMemory, out) };
    match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => {
            client = unsafe {
                client.with_frames(crate::hooks::frames::Frames::at(
                    base + found.rva as usize,
                    base + found.target.notify_rva as usize,
                    found.target.callbacks,
                ))
            }
        }
        Err(e) => log.log(&format!(
            "overlay: no frame requests ({e}); toasts and a reloaded theme wait for a redraw"
        )),
    }
    overlay::add(
        hooks,
        overlay::shared(),
        phoecord_i18n::Localizer::new(&lang),
        client,
    );
}

/// The view wraps checked on Linux (3.4.4), on the root view's render: the overlay (toasts,
/// PhoeCord's notices) for now, prepared in `set` (active once it is installed). Returns the
/// views prepared. Each view stands alone: one whose render is not located, or whose prologue the
/// detour refuses, stays off.
pub fn prepare_linux_views(
    log: &Logger,
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) -> Vec<&'static str> {
    use crate::hooks::view_wrap::{self, ViewHooks};
    let mut hooks = ViewHooks::new();
    overlay_surface(&mut hooks, scan, base, log);
    let skip = std::env::var(crate::hooks::skip::VAR).unwrap_or_default();
    if !skip.is_empty() {
        log.log(&format!("{}: leaving out {skip}", crate::hooks::skip::VAR));
    }
    hooks.skip(|view| crate::hooks::skip::names(&skip, view.signature()));
    if hooks.is_empty() {
        log.log("view wrap: off (no surface on this build)");
        return Vec::new();
    }
    let locate = |view| {
        scan.view_render(view)
            .map(|found| base + found.rva as usize)
            .map_err(|e| e.to_string())
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    // SAFETY: each address is the unique match of that view's render locator in this image.
    let results = unsafe { view_wrap::prepare(set, hooks, locate, &hook_log) };
    let mut on = Vec::new();
    for (view, result) in results {
        match result {
            Ok(()) => on.push(view.signature()),
            Err(e) => log.log(&format!("view wrap: {} off ({e})", view.signature())),
        }
    }
    on
}

/// The structural theme hook (2.4.20): see [`crate::hooks::mana_theme`].
pub fn install_mana_theme(
    log: &Logger,
    base: usize,
    found: &phoecord_sigs::locate::mana_theme::ManaTheme,
    overlay: &phoecord_sigs::Found<phoecord_sigs::targets::OverlayRender>,
    theme: &crate::theme::Theme,
) -> bool {
    let Ok(mut set) = crate::hook::global().lock() else {
        log.log(&format!(
            "{}: off (hook set poisoned)",
            crate::hooks::mana_theme::ID
        ));
        return false;
    };
    let before = set.len();
    let Some(line) = prepare_mana_theme(log, &mut set, base, found, overlay, theme) else {
        return false;
    };
    match set.install_all() {
        Ok(()) => {
            log.log(&line);
            true
        }
        Err(e) => {
            let _ = set.roll_back(before);
            log.log(&format!(
                "{}: structural hook not installed ({e})",
                crate::hooks::mana_theme::ID
            ));
            false
        }
    }
}

/// Prepares the structural theme hook in `set` (active once the set is installed); `Some` with
/// the line to log once it is, `None` (logged) when it cannot be prepared.
pub fn prepare_mana_theme(
    log: &Logger,
    set: &mut crate::hook::HookSet,
    base: usize,
    found: &phoecord_sigs::locate::mana_theme::ManaTheme,
    overlay: &phoecord_sigs::Found<phoecord_sigs::targets::OverlayRender>,
    theme: &crate::theme::Theme,
) -> Option<String> {
    use crate::hooks::mana_theme::{ID, Shape, Targets, prepare};
    let abs = |rva: usize| base + rva;
    let overlay = match overlay {
        Ok(o) => Some((abs(o.render), o.args)),
        Err(e) => {
            log.log(&format!(
                "{ID}: no overlay render ({e}); a theme shows only once the client installs its \
                 own (a theme switch), and the live reload waits for one"
            ));
            None
        }
    };
    let targets = Targets {
        set_global: abs(found.set_global),
        global: abs(found.global),
        sync_theme: abs(found.sync_theme),
        sync_pool: abs(found.sync_pool),
        drop_in_place: abs(found.drop_in_place),
        get_mut: abs(found.get_mut),
        overlay,
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    // SAFETY: every address is what the structural locators found in this image, the shape read
    // from the same build; `prepare` checks the shape and tests `get_mut` first.
    match unsafe { prepare(set, targets, Shape::of(found), theme, hook_log) } {
        Ok(unknown) => {
            log_unknown_tokens(log, &unknown);
            Some(format!(
                "{ID}: \"{}\" on set_global {:#x} (size {:#x}, colours {:#x}), applied {}",
                theme.name,
                found.set_global,
                found.size,
                found.colors_size,
                if overlay.is_some() {
                    "at the next overlay render"
                } else {
                    "when the client installs its theme"
                }
            ))
        }
        Err(e) => {
            log.log(&format!("{ID}: structural hook not prepared ({e})"));
            None
        }
    }
}

/// One line naming the theme's colours this build has no slot for (skipped, never guessed).
pub fn log_unknown_tokens(log: &Logger, unknown: &[String]) {
    if !unknown.is_empty() {
        log.log(&format!(
            "{}: {} colour(s) this build has no token for, skipped: {}",
            crate::hooks::mana_theme::ID,
            unknown.len(),
            unknown.join(", ")
        ));
    }
}

/// The live reload of `theme.toml` (2.3.1): a thread of our own polls the file and hands every
/// change to the theme hook, which applies it at the next overlay render (the structural hook,
/// 2.4.20) or the accessor's next call (its fallback). It also watches `config.toml` for
/// ClientTheme's switch and colour (2.4.15), which go with the file's theme. The themes picker
/// polls the same state right after it writes the file ([`crate::theme::RELOAD`]), so the theme
/// just picked is the one its click's frame draws, not the one picked before it.
pub fn watch_theme(
    path: std::path::PathBuf,
    config: std::path::PathBuf,
    theme: crate::theme::Theme,
) {
    use crate::hooks::mana_theme::ID;
    use crate::theme::{POLL_INTERVAL, ThemeWatcher};
    use std::sync::{Arc, Mutex, PoisonError};
    let mut watcher = ThemeWatcher::new(&path);
    // The file as `install_theme` just loaded it: only later changes count.
    let _ = watcher.poll();
    let config_seen = file_stamp(&config);
    let state = Arc::new(Mutex::new(ThemeState {
        watcher,
        theme,
        config,
        config_seen,
    }));
    let picker = state.clone();
    crate::theme::RELOAD.set(Box::new(move || {
        let mut state = picker.lock().unwrap_or_else(PoisonError::into_inner);
        poll_theme(&mut state, &Logger::from_env());
    }));
    let spawned = std::thread::Builder::new()
        .name("phoecord-theme".into())
        .spawn(move || {
            let log = Logger::from_env();
            loop {
                std::thread::sleep(POLL_INTERVAL);
                let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
                poll_theme(&mut state, &log);
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!("{ID}: no live reload ({e})"));
    }
}

/// When a file last changed; `None` when it cannot be read.
fn file_stamp(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// What the live reload keeps between polls: the theme file's watcher, the theme in force
/// (with ClientTheme's tint) and when `config.toml` last changed.
struct ThemeState {
    watcher: crate::theme::ThemeWatcher,
    theme: crate::theme::Theme,
    config: std::path::PathBuf,
    config_seen: Option<std::time::SystemTime>,
}

/// Looks at the theme file and `config.toml` once and applies what changed: by the live
/// reload's thread, and by the themes picker on the client's UI thread.
fn poll_theme(state: &mut ThemeState, log: &Logger) {
    #[cfg(windows)]
    use crate::hooks::colour_remap::set_remap;
    use crate::hooks::mana_theme::ID;
    #[cfg(windows)]
    use crate::hooks::theme::set_theme;
    use crate::theme::{Change, Theme};
    let path = state.watcher.path().to_path_buf();
    let mut changed = false;
    match state.watcher.poll() {
        None => {}
        Some(Change::Loaded(Ok((loaded, problems)))) => {
            for p in problems {
                log.log(&format!(
                    "{ID}: {}: {}: {}",
                    path.display(),
                    p.key,
                    p.reason
                ));
            }
            state.theme = Theme {
                tint: state.theme.tint,
                ..loaded
            };
            changed = true;
            log.log(&format!(
                "{ID}: \"{}\" loaded ({} palette colours, {} [remap] entries)",
                state.theme.name,
                state.theme.colors.len(),
                state.theme.remap.len()
            ));
        }
        Some(Change::Loaded(Err(e))) => {
            log.log(&format!(
                "{ID}: {}: {e} (the current theme stays)",
                path.display()
            ));
        }
        Some(Change::Removed) => {
            state.theme = Theme {
                tint: state.theme.tint,
                ..Theme::default()
            };
            changed = true;
            log.log(&format!(
                "{ID}: {} removed: the client's own colours",
                path.display()
            ));
        }
    }
    // ClientTheme's switch and colour live in `config.toml` (2.4.15).
    let seen = file_stamp(&state.config);
    if seen != state.config_seen {
        state.config_seen = seen;
        let tint = client_tint(&state.config, log);
        if tint != state.theme.tint {
            state.theme.tint = tint;
            changed = true;
        }
    }
    if changed {
        match crate::hooks::mana_theme::set_theme(&state.theme) {
            Some(unknown) => log_unknown_tokens(log, &unknown),
            // Before the structural hook, the palette accessor's detour (Windows only).
            #[cfg(windows)]
            None => {
                set_theme(&state.theme);
            }
            #[cfg(not(windows))]
            None => {}
        }
        #[cfg(windows)]
        {
            set_remap(&state.theme.remap);
            crate::entry::apply_background(&state.theme, log);
        }
    }
}

/// ClientTheme's colour (2.4.15) when the plugin is on: its `color` setting, or Vencord's default
/// when that is not six hex digits (logged).
pub fn client_tint(config: &std::path::Path, log: &Logger) -> Option<crate::theme::tint::Tint> {
    use crate::theme::tint::{DEFAULT_COLOR, Tint};
    use phoecord_plugins::client_theme::PLUGIN_ID;
    use phoecord_transport::config::Config;
    let cfg = Config::load(config).ok()?;
    if !cfg.is_enabled(PLUGIN_ID) {
        return None;
    }
    let text = cfg
        .plugins
        .get(PLUGIN_ID)
        .and_then(|t| t.get("color"))
        .and_then(|v| v.as_str())
        .unwrap_or(DEFAULT_COLOR);
    let tint = Tint::parse(text);
    match tint {
        Some(_) => log.log(&format!("{PLUGIN_ID}: colour {text}")),
        None => log.log(&format!(
            "{PLUGIN_ID}: colour {text:?} is not six hex digits; {DEFAULT_COLOR} instead"
        )),
    }
    tint.or_else(|| Tint::parse(DEFAULT_COLOR))
}

/// The theme on Linux (3.4.4): the structural `ManaTheme` hook only (the palette accessor's AOB,
/// the colour remap and the background picture are Windows' for now), prepared in `set`. Returns
/// what [`start_linux_theme`] needs once the set is installed.
pub fn prepare_linux_theme(
    log: &Logger,
    set: &mut crate::hook::HookSet,
    base: usize,
) -> Option<LinuxTheme> {
    use crate::hooks::mana_theme::ID;
    use phoecord_transport::config::Paths;
    let paths = Paths::resolve();
    if let Err(e) = crate::ui::themes::seed(&paths.data.join("themes")) {
        log.log(&format!("{ID}: shipped themes not written ({e})"));
    }
    let path = crate::theme::user_theme_path(&paths.config);
    let mut theme = match crate::theme::Theme::at_start(&path) {
        Ok((theme, problems)) => {
            for p in problems {
                log.log(&format!(
                    "{ID}: {}: {}: {}",
                    path.display(),
                    p.key,
                    p.reason
                ));
            }
            theme
        }
        Err(e) => {
            log.log(&format!("{ID}: off ({}: {e})", path.display()));
            return None;
        }
    };
    theme.tint = client_tint(&paths.config, log);
    if !path.is_file() {
        log.log(&format!(
            "{ID}: no {} yet; the client keeps its own colours until a theme is picked",
            path.display()
        ));
    }
    let Some(targets) = crate::structural::current().map(|s| &s.targets) else {
        log.log(&format!("{ID}: off (no structural locators on this build)"));
        return None;
    };
    let found = match &targets.mana_theme {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("{ID}: off (structural locator missed: {e})"));
            return None;
        }
    };
    let line = prepare_mana_theme(log, set, base, found, &targets.overlay_render, &theme)?;
    Some(LinuxTheme {
        line,
        path,
        config: paths.config,
        theme,
    })
}

/// A prepared Linux theme hook, to start once its set is installed.
pub struct LinuxTheme {
    line: String,
    path: std::path::PathBuf,
    config: std::path::PathBuf,
    theme: crate::theme::Theme,
}

/// Logs the installed theme hook and starts its live reload.
pub fn start_linux_theme(log: &Logger, t: LinuxTheme) {
    log.log(&t.line);
    watch_theme(t.path, t.config, t.theme);
}
