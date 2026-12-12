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
    // The plugins' windows (ViewIcons' image window, the settings pages' plugin windows): on the
    // root view with the overlay; they come from the proxy over the socket (3.4.4).
    modal_surface(&mut hooks, scan, base, log);
    // Stage 4 (3.4.4): the profile's sections, the avatar and banner clicks, the role pills
    // button; each registers only when its plugins are on and its functions are found, and says
    // why when it is off. The view layout of this build first, as on Windows: the profile reads
    // the viewed user's id at its offset (else at 0.1.0.2208's, where 2.0.x holds none).
    let views = crate::hooks::view_layout::for_build(Some(scan.build));
    match views {
        Some(layout) if layout.profile_known() => {
            crate::hooks::view_layout::set_current(layout);
            log.log(&format!(
                "view layout: build {} (profile user at {:#x})",
                scan.build, layout.profile_user
            ));
            profile_surface(&mut hooks, scan, base, log);
        }
        other => {
            if let Some(layout) = other {
                crate::hooks::view_layout::set_current(layout);
            }
            log.log(
                "view wrap: profile off (the viewed user's offset is not known on this build); \
                 probing its state instead (`profile probe` lines)",
            );
            let out: crate::hooks::guard::LogFn =
                std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
            hooks.add(
                crate::found::View::Profile,
                crate::hooks::profile_probe::ProfileProbe::new(crate::hooks::ProcessMemory, out),
            );
        }
    }
    avatar_surface(&mut hooks, scan, base, log);
    role_button_surface(&mut hooks, scan, base, log);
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

// The profile surfaces and the plugin menus' sinks, shared by Windows and Linux (3.4.4, stage 4).

/// The in-process transport of this launch once it runs; always `None` on Linux, where the proxy
/// carries the network (3.4.4).
pub fn in_process() -> Option<std::sync::Arc<crate::transport::InProcessTransport>> {
    #[cfg(windows)]
    {
        crate::start::running()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// The profile surface (2.3.14): registered only when one of its plugins is on at start and the
/// functions it builds with are found. Its switches and language are read once.
pub fn profile_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::ui::profile;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !profile::PLUGINS.iter().any(|id| config.is_enabled(id)) {
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("profile surface: off ({e})"));
            return;
        }
    };
    // The profile's lines are text: without the text element there is nothing to draw.
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => {
            log.log(&format!("profile surface: off ({e})"));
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
    let lang = crate::ui::settings::language(&config);
    // On the proxy transport MutualGroupDMs' list is fetched in the proxy's process (P.2).
    if config.is_enabled(phoecord_plugins::mutual_group_dms::PLUGIN_ID) && in_process().is_none() {
        watch_groups(log);
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the builders are the client's own, and `register` puts the surface on
    // `ProfileView`'s render only.
    let client = unsafe {
        crate::hooks::profile::PhoenixProfile::new(
            crate::hooks::ProcessMemory,
            builders,
            crate::hooks::profile::seen(),
            profile::Models::shared(),
            config,
            &lang,
            out,
        )
    };
    let client = match profile_kit(scan, base, log, builders) {
        Some(kit) => client.with_kit(kit),
        None => client,
    };
    // On the proxy transport the client's profile answers never pass through the loader.
    let client = match in_process() {
        Some(_) => client,
        None => client.with_fetch(Box::new(fetch_profile)),
    };
    let into_any = base + found.target.into_any_rva as usize;
    // Linux (3.4.4): the client calls `into_any` through GOT slots, found by their value.
    #[cfg(windows)]
    let slots: Vec<usize> = Vec::new();
    #[cfg(not(windows))]
    let slots = match crate::linux::running::Running::read() {
        Ok(running) => running.slots_of(into_any),
        Err(e) => {
            log.log(&format!(
                "profile surface: no slots of the client's calls ({e})"
            ));
            Vec::new()
        }
    };
    // Inside the profile's frames, so a popout holds the sections; else after the view.
    // SAFETY: `scan.text` is the image's code at its address, `into_any` the client's
    // `into_any_element` and `slots` pointers to it, and `client` was made with the client's own
    // functions.
    unsafe {
        crate::hooks::profile::install_card(
            hooks,
            scan.text,
            base + scan.text_rva as usize,
            into_any,
            &slots,
            client,
        );
    }
}

/// Asks the proxy for `user`'s profile answer and keeps it for the profile surface.
pub fn fetch_profile(user: u64) {
    // A pipe request blocks: never on the UI thread.
    let spawned = std::thread::Builder::new()
        .name("phoecord-profile-get".into())
        .spawn(move || {
            let Ok(name) = crate::pipe::current_pipe_name() else {
                return;
            };
            if let Ok(crate::ipc::Msg::ProfileData {
                url: Some(url),
                body: Some(body),
                ..
            }) = crate::pipe::request(&name, &crate::ipc::Msg::ProfileGet { id: 1, user })
            {
                crate::hooks::profile::observe_response("GET", &url, 200, body.as_bytes());
                // Counts only: whose profile it is stays out of the log.
                let (accounts, badges) = serde_json::from_str(&body).map_or((0, 0), |v| {
                    let facts = crate::ui::profile::Facts::from_profile(&phoecord_core::Val::from_json(v));
                    (facts.connections.len(), facts.badges.len())
                });
                Logger::from_env().log(&format!(
                    "profile surface: an answer from the proxy ({accounts} linked accounts, {badges} badges)"
                ));
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!(
            "profile surface: no thread to ask the proxy ({e})"
        ));
    }
}

/// The profile's UI kit (2.4.9): with the style functions and their layout; buttons when the
/// click functions are found, motion when the frame functions are.
pub fn profile_kit(
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
    builders: crate::hooks::element::Builders,
) -> Option<crate::hooks::profile::Kit> {
    let found = scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)));
    let styling = match found {
        Ok((styling, _)) => styling,
        Err(e) => {
            log.log(&format!("profile surface: text only ({e})"));
            return None;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and
    // the style's layout was located in it.
    let mut builders = unsafe {
        builders
            .with_styling(crate::hooks::element::Styling::at(
                base + styling.rva as usize,
                base + styling.target.interactivity_rva as usize,
                base + styling.target.default_style_rva as usize,
                base + styling.target.alloc_rva as usize,
            ))
            .with_layout()
    };
    if let Ok(clicks) = scan.element_clicks() {
        // SAFETY: as above.
        builders = builders.with_clicks(unsafe {
            crate::hooks::click::Clicks::at(
                base + clicks.target.interactivity_rva as usize,
                base + clicks.target.alloc_rva as usize,
            )
        });
    }
    // SAFETY: as above.
    let frames = scan.frame_requests().ok().map(|found| unsafe {
        crate::hooks::frames::Frames::at(
            base + found.rva as usize,
            base + found.target.notify_rva as usize,
            found.target.callbacks,
        )
    });
    // ShowConnections' icons are the client's image element.
    match located_images(scan, base) {
        Ok(images) => builders = builders.with_images(images),
        Err(e) => log.log(&format!("profile surface: no pictures ({e})")),
    }
    let shared = crate::hooks::profile::KitShared::new(frames.is_some());
    if builders.clicks.is_some() && !shared.route() {
        log.log("profile surface: clicks not routed");
    }
    // 2.4.16: the roles button and the picture buttons run PermissionsViewer's and ViewIcons'
    // user menu entries: in process when this launch runs the plugins, else through the proxy,
    // whose windows come back through the modal relay (#508 on Stable 2.0.101321).
    if builders.clicks.is_some() {
        shared.set_menu(lazy_plugin_menu());
        log.log("profile surface: buttons run the plugins' menu entries");
    }
    Some(crate::hooks::profile::Kit {
        builders,
        frames,
        shared,
    })
}

/// What runs a plugin's menu entry for a click on PhoeCord's profile buttons, the avatars
/// (2.4.16) and the role pills button (P.1): picked on each click, in process when this launch
/// runs the plugins, else through the proxy's loader IPC, whose windows come back through
/// [`relay_windows`].
pub fn lazy_plugin_menu() -> crate::hooks::profile::ProfileMenu {
    Box::new(|plugin, entry, click| {
        // The pipe may wait for the proxy, and the plugin may take its time: never on the UI
        // thread.
        let spawned = std::thread::Builder::new()
            .name("phoecord-profile-menu".into())
            .spawn(move || match LazyMenu::sink() {
                Some(sink) => sink.click(plugin, entry, click),
                None => Logger::from_env().log(&format!(
                    "profile surface: {plugin} {entry}: no plugins to run it"
                )),
            });
        if let Err(e) = spawned {
            Logger::from_env().log(&format!("profile surface: no menu thread ({e})"));
        }
    })
}

/// ViewIcons' click on a profile picture (2.4.16) and on a profile's banner (P.1): registered
/// only when `view_icons` is on at start and the element, style and click functions are found;
/// it hooks `Avatar`'s render closure (`avatar_render`) and the banner's (`banner_render*`).
pub fn avatar_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::avatar;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("view_icons") {
        return;
    }
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let clicks = scan.element_clicks().map_err(|e| e.to_string())?;
        Ok::<_, String>((builders, styling, clicks))
    })();
    let (found, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("avatar clicks: off ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            base + clicks.target.interactivity_rva as usize,
            base + clicks.target.alloc_rva as usize,
        ))
    };
    let shared = avatar::AvatarClicks::new();
    shared.set_menu(lazy_plugin_menu());
    if !shared.route() {
        return log.log("avatar clicks: off, clicks not routed");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    log.log("avatar clicks: on (profile-sized avatars)");
    // SAFETY: the builders are the client's own, and `add` puts the hook on `Avatar`'s render
    // closure only.
    unsafe {
        avatar::add(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            shared.clone(),
            out.clone(),
        );
    }
    // P.1: the profile's banner takes the same click, through the same keys.
    log.log("banner clicks: on (profile and popout banners)");
    // SAFETY: as above; `add` puts the hook on the banner's render closures only.
    unsafe {
        crate::hooks::banner::add(hooks, crate::hooks::ProcessMemory, builders, shared, out);
    }
}

/// PermissionsViewer's button beside the client's own role pills (P.1): registered only when
/// `permissions_viewer` is on at start and the element, text, style and click functions are
/// found; it hooks the profile's roles section builder (`profile_roles_render`). Its click runs
/// "View Permissions" in process when this launch runs the plugins, else through the proxy
/// (#508 on builds without in-process, such as 0.1.0.2498).
pub fn role_button_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::role_button;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("permissions_viewer") {
        return;
    }
    let menu = lazy_plugin_menu();
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let text = scan.element_text().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let clicks = scan.element_clicks().map_err(|e| e.to_string())?;
        Ok::<_, String>((builders, text, styling, clicks))
    })();
    let (found, text, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("role pills button: off ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            base + clicks.target.interactivity_rva as usize,
            base + clicks.target.alloc_rva as usize,
        ))
    };
    let shared = role_button::RoleClicks::new();
    shared.set_menu(menu);
    if !shared.route() {
        return log.log("role pills button: off, clicks not routed");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    log.log("role pills button: on");
    // SAFETY: the builders are the client's own, and `add` puts the hook on the roles section's
    // builder only.
    unsafe {
        role_button::add(hooks, crate::hooks::ProcessMemory, builders, shared, out);
    }
}

/// How often MutualGroupDMs' list is read from the proxy's store.
pub const GROUPS_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// Re-reads MutualGroupDMs' group list (P.2): on the proxy transport the proxy's copy of the
/// plugin fetches it (`GET /users/@me/channels`, since Phoenix's `READY` names no DM) and writes
/// the store; this process's observer has no network, so the profile's model is filled from
/// there. Says once when the first list arrives (a count only).
pub fn watch_groups(log: &Logger) {
    use phoecord_plugins::mutual_group_dms::{KV_GROUPS, PLUGIN_ID, shared_groups};
    use phoecord_transport::config::Paths;
    let dir = Paths::resolve().data.join("plugins");
    let spawned = std::thread::Builder::new()
        .name("phoecord-groups".into())
        .spawn(move || {
            let log = Logger::from_env();
            let mut said = false;
            loop {
                let mut store = phoecord_transport::host::KvStore::new(dir.clone());
                let saved = store.get(PLUGIN_ID, KV_GROUPS);
                let count = saved.as_ref().map(|v| v.as_list().len());
                if shared_groups().load_saved(saved) && !said {
                    said = true;
                    log.log(&format!(
                        "mutual_group_dms: {} group DM(s) read from the proxy's store",
                        count.unwrap_or(0)
                    ));
                }
                std::thread::sleep(GROUPS_EVERY);
            }
        });
    if let Err(e) = spawned {
        log.log(&format!(
            "mutual_group_dms: no thread to read the group list ({e})"
        ));
    }
}

/// The menu's entries and clicks through the proxy (loader IPC, one connection per request).
pub struct IpcMenu(pub String);

impl crate::hooks::menu_sink::MenuSink for IpcMenu {
    fn items(&self) -> Vec<crate::hooks::menu_sink::Item> {
        self.try_items().unwrap_or_default()
    }

    fn try_items(&self) -> Option<Vec<crate::hooks::menu_sink::Item>> {
        match crate::pipe::request(&self.0, &crate::ipc::Msg::MenuGet { id: 1 }) {
            Ok(crate::ipc::Msg::MenuItems { items, .. }) => Some(
                items
                    .into_iter()
                    .inspect(|i| {
                        // The switches run in the proxy: keep what the bar reads in step.
                        if let Some(on) = i.on {
                            let flag = match i.plugin.as_str() {
                                "silent_message_toggle" => {
                                    phoecord_plugins::silent_message_toggle::shared_armed()
                                }
                                "spoiler_mode" => phoecord_plugins::spoiler_mode::shared_armed(),
                                "fake_deafen" => phoecord_plugins::fake_deafen::shared_on(),
                                _ => return,
                            };
                            flag.store(on, std::sync::atomic::Ordering::Relaxed);
                        }
                    })
                    .map(|i| crate::hooks::menu_sink::Item {
                        plugin: i.plugin,
                        entry: i.entry,
                        label: i.label,
                        menu: i.menu,
                        icon: i.icon,
                    })
                    .collect(),
            ),
            _ => None,
        }
    }

    fn click(&self, plugin: &str, entry: &str, click: phoecord_transport::menu::MenuClick) {
        let msg = crate::ipc::menu_action(plugin, entry, &ipc_click(click));
        if let Err(e) = crate::pipe::send_all(&self.0, &[msg]) {
            Logger::from_env().log(&format!("message menu: click not sent to the proxy ({e})"));
        }
    }
}

/// A click in the IPC's form.
pub fn ipc_click(click: phoecord_transport::menu::MenuClick) -> crate::ipc::Click {
    use phoecord_transport::menu::MenuClick as C;
    let menu = click.kind().name().to_string();
    match click {
        C::Message {
            channel_id,
            message_id,
        } => crate::ipc::Click {
            menu,
            channel_id: Some(channel_id),
            message_id: Some(message_id),
            ..crate::ipc::Click::default()
        },
        C::User {
            user_id,
            guild_id,
            channel_id,
        } => crate::ipc::Click {
            menu,
            user_id: Some(user_id),
            guild_id,
            channel_id,
            ..crate::ipc::Click::default()
        },
        C::Channel {
            channel_id,
            guild_id,
        } => crate::ipc::Click {
            menu,
            channel_id: Some(channel_id),
            guild_id,
            ..crate::ipc::Click::default()
        },
        C::Server { guild_id } => crate::ipc::Click {
            menu,
            guild_id: Some(guild_id),
            ..crate::ipc::Click::default()
        },
        C::ChatBar | C::ServerList | C::SettingsPage => crate::ipc::Click {
            menu,
            ..crate::ipc::Click::default()
        },
        C::Shortcut { channel_id } | C::TitleBar { channel_id } => crate::ipc::Click {
            menu,
            channel_id,
            ..crate::ipc::Click::default()
        },
    }
}

/// The menu's entries and clicks through the engine of an in-process launch once it runs, else
/// through the proxy: asked anew on each call, as the chat bar is set up before the transport.
pub struct LazyMenu;

impl LazyMenu {
    pub fn sink() -> Option<Box<dyn crate::hooks::menu_sink::MenuSink>> {
        match in_process() {
            Some(t) => Some(Box::new(InProcessMenu(t))),
            None => crate::pipe::current_pipe_name()
                .ok()
                .map(|name| Box::new(IpcMenu(name)) as Box<dyn crate::hooks::menu_sink::MenuSink>),
        }
    }
}

impl crate::hooks::menu_sink::MenuSink for LazyMenu {
    fn items(&self) -> Vec<crate::hooks::menu_sink::Item> {
        LazyMenu::sink().map(|s| s.items()).unwrap_or_default()
    }

    fn try_items(&self) -> Option<Vec<crate::hooks::menu_sink::Item>> {
        LazyMenu::sink()?.try_items()
    }

    fn click(&self, plugin: &str, entry: &str, click: phoecord_transport::menu::MenuClick) {
        match LazyMenu::sink() {
            Some(s) => s.click(plugin, entry, click),
            None => Logger::from_env().log("chat bar: a click with no engine and no proxy"),
        }
    }
}

/// The menu's entries and clicks through the engine of an in-process launch.
pub struct InProcessMenu(pub std::sync::Arc<crate::transport::InProcessTransport>);

impl crate::hooks::menu_sink::MenuSink for InProcessMenu {
    fn items(&self) -> Vec<crate::hooks::menu_sink::Item> {
        self.0
            .menu_items()
            .into_iter()
            .map(|i| crate::hooks::menu_sink::Item {
                plugin: i.plugin,
                entry: i.entry,
                label: i.label,
                menu: i.menu,
                icon: i.icon,
            })
            .collect()
    }

    fn click(&self, plugin: &str, entry: &str, click: phoecord_transport::menu::MenuClick) {
        if let Err(e) = self.0.menu_action(plugin, entry, click) {
            Logger::from_env().log(&format!("message menu: {e}"));
        }
    }
}

/// The client's image functions (2.4.12), for the surfaces that draw pictures.
pub fn located_images(
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) -> Result<crate::hooks::image::Images, String> {
    let found = scan.element_image().map_err(|e| e.to_string())?;
    let abs = |rva: u32| base + rva as usize;
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // constructor's style default was checked to be the located `element_layout`.
    Ok(unsafe {
        crate::hooks::image::Images::at(
            abs(found.target.source_rva),
            abs(found.rva),
            abs(found.target.into_any_rva),
        )
    })
}

/// What stands behind PhoeCord's switches: one for the process, shared by the settings page and
/// the account panel, because there is one click handler. The first call sets it.
pub fn settings_host_of_process()
-> Result<std::sync::Arc<crate::hooks::settings_host::Host>, String> {
    use crate::hooks::settings_host::{Host, Plugins};
    use phoecord_transport::config::Paths;
    static HOST: std::sync::OnceLock<std::sync::Arc<Host>> = std::sync::OnceLock::new();
    if let Some(host) = HOST.get() {
        return Ok(host.clone());
    }
    let plugins = match in_process() {
        Some(t) => Plugins::Engine(t.engine().clone()),
        None => Plugins::Proxy(
            pipe::current_pipe_name().map_err(|e| format!("cannot name the pipe: {e}"))?,
        ),
    };
    let log: crate::hooks::guard::LogFn = std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    let host = HOST.get_or_init(|| Host::new(plugins, Paths::resolve(), log));
    let clicks = host.clone();
    crate::hooks::switch::set_handler(move |key, on, app| {
        clicks.click(key, on);
        // The title bar and the account panel are not drawn again by themselves: the toolbox
        // (2.3.23) and the quick toggles (2.3.17) show a flip, made there or anywhere else, only
        // once asked. Nothing happens for a surface that is not drawn.
        crate::hooks::toolbox::redraw(app);
        crate::hooks::account::redraw(app);
        crate::hooks::settings_page::redraw(app);
        // "Manage plugin UI elements" is a window of switch rows, and the composer is kept as
        // drawn until something in it changes.
        // SAFETY: a switch's click runs on the UI thread with the client's own app, outside a
        // draw.
        unsafe { crate::hooks::chat_bar::redraw(app) };
    });
    // The buttons of PhoeCord's pages (2.3.24): a click on a block says only its key. The
    // settings view is not rendered again by itself (0.9.3, the every-other-click report): the
    // click marks it dirty.
    let buttons = host.clone();
    crate::hooks::click::set_handler(move |key| {
        // Which click arrived, for the live checks (names of buttons and plugins, no values).
        if let Some(press) = buttons.presses().get(key) {
            Logger::from_env().log(&format!("settings page: click {press:?}"));
        }
        buttons.section_press(key, true);
        if let Some((_, app)) = crate::hooks::click::last_context() {
            crate::hooks::settings_page::redraw(app);
        }
    });
    Ok(host.clone())
}

/// PhoeCord's settings section on Linux (3.4.4), prepared into `set` with the other UI hooks:
/// the section render and the pane's title as detours, the sidebar's list call afterwards
/// ([`start_linux_settings`]). As on Windows (`entry::install_settings_page`), without the
/// sidebar no page can be opened, so any of its parts missing leaves the section off.
#[cfg(target_os = "linux")]
pub fn prepare_linux_settings(
    log: &Logger,
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) -> Option<LinuxSettings> {
    use crate::hooks::found::SidebarList;
    use crate::hooks::{element, settings_page, settings_sidebar, settings_title, switch};
    let abs = |rva: u32| base + rva as usize;
    let off = |why: &str| -> Option<LinuxSettings> {
        log.log(&format!("settings page: off ({why})"));
        None
    };
    let fns = match crate::structural::current().map(|s| s.targets.settings_page.clone()) {
        Some(Ok(fns)) => fns,
        Some(Err(e)) => return off(&format!("structural locator missed: {e}")),
        None => return off("no structural locators on this build"),
    };
    let Some(found) = crate::locators::settings_page::SettingsPage::from_rvas(fns) else {
        return off("an rva does not fit");
    };
    let (builders, string, sidebar, clicks) = match scan.element_builders().and_then(|b| {
        Ok((
            b,
            scan.element_text()?,
            scan.settings_sidebar()?,
            scan.element_clicks()?,
        ))
    }) {
        Ok(all) => all,
        Err(e) => return off(&e.to_string()),
    };
    if sidebar.target.list != SidebarList::Register {
        return off(&format!(
            "the sidebar's list is caught as {:?}, not a register call",
            sidebar.target.list
        ));
    }
    let build = Some(scan.build);
    let (Some(switch_layout), Some(page_byte), Some(captures)) = (
        switch::layout_for_build(build),
        settings_page::page_byte_for_build(build),
        settings_sidebar::captures_for_build(build),
    ) else {
        return off("no layouts for this build");
    };
    // SAFETY: each address is the unique match of that function's locator in this image.
    let (builders, switches) = unsafe {
        (
            element::Builders::at(
                abs(builders.rva),
                abs(builders.target.push_child_rva),
                abs(builders.target.into_any_rva),
            )
            .with_text(abs(string.rva))
            .with_clicks(crate::hooks::click::Clicks::at(
                abs(clicks.target.interactivity_rva),
                abs(clicks.target.alloc_rva),
            )),
            switch::Switches::at(
                abs(found.switch_row_rva),
                abs(found.switch_label_rva),
                abs(found.switch_into_any_rva),
                switch_layout,
            ),
        )
    };
    let builders = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        // SAFETY: each address is the unique match of that function's locator in this image,
        // and the style's layout was located in it.
        Ok((styling, _)) => unsafe {
            builders
                .with_styling(element::Styling::at(
                    abs(styling.rva),
                    abs(styling.target.interactivity_rva),
                    abs(styling.target.default_style_rva),
                    abs(styling.target.alloc_rva),
                ))
                .with_layout()
        },
        Err(e) => {
            log.log(&format!("settings page: unstyled ({e})"));
            builders
        }
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    let host = match settings_host_of_process() {
        Ok(host) => host,
        Err(e) => return off(&e),
    };
    let inputs = crate::hooks::input::bar_len_for_build(build)
        .ok_or_else(|| "the search bar's size is not known on this build".to_owned())
        .and_then(|len| {
            scan.element_input()
                .map(|input| (input, len))
                .map_err(|e| e.to_string())
        });
    let builders = match inputs {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok((input, bar_len)) => builders.with_inputs(unsafe {
            crate::hooks::input::Inputs::at(
                abs(input.rva),
                abs(input.target.bar_rva),
                abs(input.target.into_any_rva),
                abs(input.target.read_rva),
                abs(input.target.value_rva),
                abs(input.target.dealloc_rva),
                bar_len,
            )
        }),
        Err(e) => {
            log.log(&format!("settings page: no text fields ({e})"));
            builders
        }
    };
    let frames = match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => Some(unsafe {
            crate::hooks::frames::Frames::at(
                abs(found.rva),
                abs(found.target.notify_rva),
                found.target.callbacks,
            )
        }),
        Err(e) => {
            log.log(&format!("settings page: no frame requests ({e})"));
            None
        }
    };
    let transitions =
        std::sync::Mutex::new(crate::ui::transitions::Transitions::new(frames.is_some()));
    let dismiss = match scan.dismiss_stack() {
        // SAFETY: each address is the unique match of its signature in this image.
        Ok((build, register)) => unsafe {
            crate::hooks::dismiss::Dismiss::at(
                &crate::hooks::ProcessMemory,
                abs(build),
                abs(register),
                settings_page::on_dismiss,
            )
        },
        Err(e) => {
            log.log(&format!("settings page: no dismiss stack ({e})"));
            None
        }
    };
    let page = settings_page::Page {
        fields: std::sync::Mutex::default(),
        builders,
        switches,
        host: host.clone(),
        frames,
        escape: crate::hooks::modal::escape_down,
        dismiss,
        viewport: crate::hooks::modal::client_height,
        transitions,
    };
    // SAFETY: each address is the unique match of its signature in this image, and the vtable is
    // the one the row builder loads.
    let rows = unsafe {
        let function = |rva: u32| std::mem::transmute::<usize, element::Two>(abs(rva));
        settings_sidebar::Sidebar::new(
            &crate::hooks::ProcessMemory,
            settings_sidebar::Functions {
                row: std::mem::transmute::<usize, settings_sidebar::RowFn>(abs(sidebar
                    .target
                    .row_rva)),
                push: function(sidebar.target.push_rva),
                clone_context: function(sidebar.target.clone_context_rva),
                clone_weak: function(sidebar.target.clone_weak_rva),
            },
            abs(sidebar.target.row_vtable_rva),
            captures,
        )
    };
    let rows = match rows {
        Ok(rows) => rows,
        Err(e) => return off(&format!("sidebar: {e:?}")),
    };
    let at = base + scan.text_rva as usize;
    let Some(load) = settings_sidebar::dyn_call_load(scan.text, at, abs(sidebar.rva)) else {
        return off(&format!(
            "no load of the sidebar list call's register before rva {:#x}",
            sidebar.rva
        ));
    };
    let before = set.len();
    // SAFETY: the render and the title functions are unique matches of their locators in this
    // image; the entries take their System V arguments.
    let prepared = unsafe {
        settings_page::prepare(
            set,
            abs(found.render_rva),
            page_byte,
            page,
            hook_log.clone(),
        )
    }
    .and_then(|()| settings_sidebar::prepare_list_call(rows, host.clone(), hook_log.clone()));
    if let Err(e) = prepared {
        let _ = set.roll_back(before);
        return off(&e.to_string());
    }
    // The pane's title is a nicety: a miss logs its own line and nothing else.
    match scan.settings_title() {
        Ok(t) => {
            let at = set.len();
            // SAFETY: as above.
            if let Err(e) = unsafe {
                settings_title::prepare(set, abs(t.rva), abs(t.target.title_rva), host, hook_log)
            } {
                let _ = set.roll_back(at);
                log.log(&format!("settings title: off ({e})"));
            }
        }
        Err(e) => log.log(&format!("settings title: off ({e})")),
    }
    Some(LinuxSettings {
        list_call: sidebar.rva,
        load,
        base,
    })
}

/// A prepared Linux settings section, to finish once its set is installed.
#[cfg(target_os = "linux")]
pub struct LinuxSettings {
    list_call: u32,
    /// The instruction that loads the call's register, its bytes and the register.
    load: (usize, Vec<u8>, u8),
    base: usize,
}

/// Points the sidebar's list call at PhoeCord's section, once the page render it opens is hooked.
#[cfg(target_os = "linux")]
pub fn start_linux_settings(log: &Logger, s: LinuxSettings) {
    let (load, bytes, reg) = s.load;
    // SAFETY: `load` loads the register of the sidebar render's list call of this client
    // (`SidebarList::Register` checked, `dyn_call_load` found it), and the section's state is
    // prepared.
    match unsafe { crate::hooks::settings_sidebar::redirect_dyn_call(load, &bytes, reg) } {
        Ok(()) => log.log(&format!(
            "settings sidebar: list caught at the render's call (rva {:#x}, load rva {:#x} redirected)",
            s.list_call,
            load - s.base
        )),
        Err(e) => log.log(&format!(
            "settings sidebar: not installed ({e}); PhoeCord's pages cannot be opened"
        )),
    }
}

/// The context menus on Linux (3.4.4): plugin entries in the client's message, user and channel
/// menus, prepared into `set` with the other UI hooks (the message menu's build call is
/// redirected at once, as on Windows). Its entries and clicks go to the proxy. The server menu
/// stays off on 2.0, as on Windows; a deleted message's menu keeps its actions (no unwind lookup
/// on Linux yet). Returns the menus' names when any is prepared.
#[cfg(target_os = "linux")]
pub fn prepare_linux_menus(
    log: &Logger,
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) -> Option<String> {
    use crate::hooks::context_menu::{self, IdSource, MenuSink, MenuTarget};
    use crate::ui::context_menu as layout;
    use phoecord_core::MenuKind;
    let Some(menus) = layout::for_build(Some(scan.build)) else {
        log.log(&format!(
            "context menu: off (no menu layout for build {})",
            scan.build
        ));
        return None;
    };
    let mut targets = Vec::new();
    match scan.message_menu() {
        Ok(f) => targets.push(MenuTarget {
            kind: MenuKind::Message,
            push: base + f.rva as usize,
            after_anchor: f
                .target
                .after_anchor_rva
                .map_or(0, |rva| base + rva as usize),
            anchor_id: Some(layout::MESSAGE_ANCHOR_ID),
            ids: IdSource::BuildCall(base + f.target.build_call_rva as usize),
            hide: None,
        }),
        Err(e) => log.log(&format!("context menu: message menu off ({e})")),
    }
    for (kind, at) in [
        (MenuKind::User, menus.user),
        (MenuKind::Channel, Some(menus.channel)),
        (MenuKind::Server, Some(menus.server)),
    ] {
        let ids = match (kind, at) {
            (MenuKind::User, closure) => match scan.user_menu_builder() {
                Ok(rva) => IdSource::BuilderArgs(base + rva as usize),
                Err(e) => match closure {
                    Some(c) => IdSource::Closure(c),
                    None => {
                        log.log(&format!("context menu: user menu off ({e})"));
                        continue;
                    }
                },
            },
            // Discord 2.0.x's server menu: PhoeCord's entries in one submenu, clicks through the
            // menu's id dispatcher (2.4.33), as on Windows.
            (MenuKind::Server, closure) => {
                let found = |name| {
                    crate::structural::current()
                        .and_then(|s| s.rva(name))
                        .map(|r| r.map(|rva| base + rva as usize))
                };
                match (found("server_menu_dispatch"), found("server_menu_submenu")) {
                    (Some(Ok(entry)), Some(Ok(submenu))) => IdSource::Dispatcher { entry, submenu },
                    (Some(Ok(_)), miss) => {
                        let why = match miss {
                            Some(Err(e)) => e,
                            _ => "not located".to_owned(),
                        };
                        log.log(&format!(
                            "context menu: server menu off (no submenu builder: {why})"
                        ));
                        continue;
                    }
                    _ => match closure {
                        Some(c) => IdSource::Closure(c),
                        None => continue,
                    },
                }
            }
            (_, Some(c)) => IdSource::Closure(c),
            (_, None) => continue,
        };
        let anchor_id = match ids {
            IdSource::Dispatcher { .. } => Some(layout::SERVER_ANCHOR_ID),
            IdSource::BuilderArgs(_) => Some(layout::USER_SECTION_ANCHOR_ID),
            _ => None,
        };
        match scan.context_menu(kind) {
            Ok(f) => targets.push(MenuTarget {
                kind,
                push: base + f.rva as usize,
                after_anchor: base + f.target.after_anchor_rva as usize,
                anchor_id,
                ids,
                hide: None,
            }),
            Err(e) => log.log(&format!("context menu: {} menu off ({e})", kind.name())),
        }
    }
    if targets.is_empty() {
        return None;
    }
    let names = targets
        .iter()
        .map(|t| t.kind.name())
        .collect::<Vec<_>>()
        .join(", ");
    let sink: std::sync::Arc<dyn MenuSink> = match pipe::current_pipe_name() {
        Ok(name) => std::sync::Arc::new(IpcMenu(name)),
        Err(e) => {
            log.log(&format!("context menu: off (cannot name the socket: {e})"));
            return None;
        }
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    let icons = crate::structural::current()
        .map(|s| &s.targets.layouts)
        .filter(|l| l.menu_item_size.as_ref().ok() == Some(&menus.item_size))
        .and_then(|l| l.menu_icon.clone().ok())
        .map(|icon| {
            log.log(&format!(
                "context menu: entry icons on ({} client icons)",
                icon.names.len()
            ));
            context_menu::MenuIcons {
                field: icon.field,
                none: icon.none,
                id: Box::new(move |name| icon.id(name)),
            }
        });
    let before = set.len();
    // SAFETY: every target is the unique match of its locator inside this image; the entries
    // take System V arguments.
    match unsafe { context_menu::prepare(set, targets, menus.item_size, icons, sink, hook_log) } {
        Ok(()) => Some(names),
        Err(e) => {
            let _ = set.roll_back(before);
            log.log(&format!("context menu: not installed ({e})"));
            None
        }
    }
}

/// The 2.4.23 plugins' client patches on Linux (3.4.4, `hooks::tweaks`): each switch the user
/// turned on, from the structural locators, checked whole and written with the other threads
/// held. `base` is the load bias, `image` the client's mapped range. Whether any is in place.
#[cfg(target_os = "linux")]
pub fn install_linux_tweaks(log: &Logger, base: usize, image: std::ops::Range<usize>) -> bool {
    use crate::hooks::tweaks;
    use phoecord_transport::config::{Config, Paths};
    let paths = Paths::resolve();
    if !paths.config.is_file() {
        return false;
    }
    let wanted = match Config::load(&paths.config) {
        Ok(cfg) => tweaks::wanted(&cfg),
        Err(e) => {
            log.log(&format!(
                "tweaks: off ({} not readable: {e:#})",
                paths.config.display()
            ));
            return false;
        }
    };
    if wanted.is_empty() {
        return false;
    }
    let Some(found) = crate::structural::current().map(|s| &s.targets.tweaks) else {
        for s in wanted {
            log.log(&format!(
                "{}: {} off (no structural locators on this build)",
                s.plugin(),
                s.setting()
            ));
        }
        return false;
    };
    let mut on = false;
    for s in wanted {
        let applied = s.patches(found).and_then(|patches| {
            // SAFETY: `image` and `base` are the running client's, and `patches` what the
            // structural locators found on this build; every site is checked before any write.
            unsafe { tweaks::apply_all(image.clone(), base, &patches) }
                .map(|()| patches)
                .map_err(|e| e.to_string())
        });
        match applied {
            Ok(patches) => {
                on = true;
                if s == tweaks::Switch::ComposerGift {
                    crate::hooks::chat_bar::GIFT_HIDDEN
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
                let sites: Vec<String> = patches.iter().map(|p| format!("{:#x}", p.site)).collect();
                log.log(&format!(
                    "{}: {} on (rva {})",
                    s.plugin(),
                    s.setting(),
                    sites.join(", ")
                ));
            }
            Err(e) => log.log(&format!("{}: {} off ({e})", s.plugin(), s.setting())),
        }
    }
    on
}

/// The modals plugins open (2.3.12): registered in an in-process launch, when the style and click
/// functions it draws with are found (the text field and the frame functions are optional: without
/// them a field is only a label, and Escape is seen at the next render of the root view).
pub fn modal_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{click, element, frames, modal};
    let abs = |rva: u32| base + rva as usize;
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let text = scan.element_text().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let clicks = scan.element_clicks().map_err(|e| e.to_string())?;
        Ok::<_, String>((builders, text, styling, clicks))
    })();
    let (found, text, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("modal: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let mut builders = unsafe {
        element::Builders::at(
            abs(found.rva),
            abs(found.target.push_child_rva),
            abs(found.target.into_any_rva),
        )
        .with_text(abs(text.rva))
        .with_styling(element::Styling::at(
            abs(styling.rva),
            abs(styling.target.interactivity_rva),
            abs(styling.target.default_style_rva),
            abs(styling.target.alloc_rva),
        ))
        .with_layout()
        .with_clicks(click::Clicks::at(
            abs(clicks.target.interactivity_rva),
            abs(clicks.target.alloc_rva),
        ))
    };
    let inputs = crate::hooks::input::bar_len_for_build(Some(scan.build))
        .ok_or_else(|| "the search bar's size is not known on this build".to_owned())
        .and_then(|len| {
            scan.element_input()
                .map(|input| (input, len))
                .map_err(|e| e.to_string())
        });
    match inputs {
        // SAFETY: as above.
        Ok((input, bar_len)) => {
            builders = builders.with_inputs(unsafe {
                crate::hooks::input::Inputs::at(
                    abs(input.rva),
                    abs(input.target.bar_rva),
                    abs(input.target.into_any_rva),
                    abs(input.target.read_rva),
                    abs(input.target.value_rva),
                    abs(input.target.dealloc_rva),
                    bar_len,
                )
            })
        }
        Err(e) => log.log(&format!("modal: no text fields ({e})")),
    }
    match located_images(scan, base) {
        Ok(images) => builders = builders.with_images(images),
        Err(e) => log.log(&format!("modal: pictures as links ({e})")),
    }
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    // On the proxy transport the plugins run in the proxy: what the user does with their
    // windows goes back over the pipe, and their windows come in over it.
    let deliver: modal::Deliver = std::sync::Arc::new(|said| match in_process() {
        Some(transport) => transport.modal_said(said),
        None => relay_said(said),
    });
    // The Sessions, Experiments and Implicit Friends settings pages open their plugin's window and answer it.
    crate::ui::plugin_pages::connect(
        std::sync::Arc::new(|plugin, entry| {
            use crate::hooks::context_menu::MenuSink as _;
            let click = phoecord_transport::menu::MenuClick::SettingsPage;
            // The plugin may take its time (a request to Discord, IPC): never on the UI thread.
            let _ = std::thread::Builder::new()
                .name("phoecord-settings-page".into())
                .spawn(move || LazyMenu.click(plugin, entry, click));
        }),
        deliver.clone(),
    );
    relay_windows();
    let memory = || crate::hooks::ProcessMemory;
    let modals = crate::ui::modal::shared();
    // SAFETY: the builders are the client's own, and the client is only given to the view-render
    // wrap, on the root view's render.
    let routed = match scan.frame_requests() {
        Ok(found) => {
            // SAFETY: as above.
            let frames = unsafe {
                frames::Frames::at(
                    abs(found.rva),
                    abs(found.target.notify_rva),
                    found.target.callbacks,
                )
            };
            // A plugin opens its modal on its own thread: a click watches the next frames for
            // it (2.4.10).
            frames::set_poller(frames, modal::redraw_if_wanted);
            let redraw = modal::FrameRedraw::new(frames, memory());
            let client =
                unsafe { modal::WrapClient::new(builders, memory(), redraw, modal::escape_down) };
            register_modals(
                hooks,
                modals,
                std::sync::Arc::new(client),
                deliver,
                hook_log,
            )
        }
        Err(e) => {
            log.log(&format!(
                "modal: no frame requests ({e}): Escape waits for a render"
            ));
            let client = unsafe {
                modal::WrapClient::new(builders, memory(), modal::NoFrames, modal::escape_down)
            };
            register_modals(
                hooks,
                modals,
                std::sync::Arc::new(client),
                deliver,
                hook_log,
            )
        }
    };
    if !routed {
        log.log("modal: clicks not routed");
    }
    log.log("modal: the root view is hooked for plugin modals, once the detour is in");
}

/// Puts the modal hook on the root view and routes its clicks; whether the route took.
pub fn register_modals<C: crate::hooks::modal::ModalClient>(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    modals: std::sync::Arc<std::sync::Mutex<crate::ui::modal::Modals>>,
    client: std::sync::Arc<C>,
    deliver: crate::hooks::modal::Deliver,
    log: crate::hooks::guard::LogFn,
) -> bool {
    let surface = crate::hooks::modal::Surface::new(modals, client, deliver);
    crate::hooks::modal::add(hooks, surface.clone(), log);
    crate::hooks::modal::route(surface)
}

/// Sends the proxy what the user did with its plugins' windows, off the UI thread.
pub fn relay_said(said: Vec<crate::ui::modal::Outgoing>) {
    let spawned = std::thread::Builder::new()
        .name("phoecord-modal-relay".into())
        .spawn(move || {
            let msgs: Vec<Msg> = said
                .iter()
                .filter_map(|one| crate::ipc::modal_event(one.plugin(), &one.event()))
                .collect();
            let sent = pipe::current_pipe_name().and_then(|name| pipe::send_all(&name, &msgs));
            if let Err(e) = sent {
                Logger::from_env().log(&format!("modal: the proxy was not told ({e})"));
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!("modal: no thread to tell the proxy ({e})"));
    }
}

/// Takes the windows the proxy's plugins open and close (`modal.poll`) and gives them to the
/// modal surface. Ends when this process turns out to run the plugins itself.
pub fn relay_windows() {
    use phoecord_transport::modal::ModalSink;
    let Ok(name) = pipe::current_pipe_name() else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("phoecord-modal-poll".into())
        .spawn(move || {
            let sink = crate::ui::modal::SharedSink;
            let mut id = 0;
            while in_process().is_none() {
                id += 1;
                match pipe::request(&name, &Msg::ModalPoll { id }) {
                    Ok(Msg::ModalOp {
                        op: Some(crate::ipc::ModalOp::Open { plugin, modal }),
                        ..
                    }) => {
                        if let Err(e) = sink.open(&plugin, modal.into()) {
                            Logger::from_env().log(&format!("modal: {plugin}: {e}"));
                        }
                    }
                    Ok(Msg::ModalOp {
                        op: Some(crate::ipc::ModalOp::Close { plugin, modal }),
                        ..
                    }) => sink.close(&plugin, &modal),
                    Ok(_) => {}
                    // No proxy (yet): ask again later.
                    Err(_) => std::thread::sleep(Duration::from_secs(2)),
                }
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!("modal: no thread for the proxy's windows ({e})"));
    }
}
