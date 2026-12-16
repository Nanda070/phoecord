//! The Linux loader's entry (task 3.4.3): an `.init_array` constructor and the worker thread.
//!
//! The dynamic linker runs every preloaded object's constructors before the program's `main`,
//! with the process single-threaded: the same moment as `DllMain` in a launcher-injected Phoenix.
//! The constructor ([`init`]) decides whether this process is the client ([`super::start`]),
//! places the early hooks ([`super::early`]) and starts the worker; it does not log. The worker
//! identifies the build, has the structural locators run (or reads their cached result), logs what
//! they found, reports to the proxy over the socket (`crate::pipe`) and leaves the client alone.
//!
//! Every step runs under `catch_unwind`; a failure is a log line and the client goes on as if the
//! loader were not there.

use super::{locate, running::Running, start};
use crate::{
    choice::{Launched, Mode},
    ipc::{self, Msg},
    log::Logger,
    pipe, version,
};
use std::time::{Duration, Instant};

/// The constructor, in the shared object's `.init_array`.
#[used]
#[unsafe(link_section = ".init_array")]
static INIT: extern "C" fn() = init;

/// When the constructor ran, for the worker's first line.
static STARTED: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// The process's arguments, from `/proc/self/cmdline` (glibc hands a constructor `argv` too, but
/// not every libc does).
fn args() -> Vec<String> {
    std::fs::read("/proc/self/cmdline")
        .map(|b| {
            b.split(|&c| c == 0)
                .filter(|a| !a.is_empty())
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .collect()
        })
        .unwrap_or_default()
}

extern "C" fn init() {
    // A panic must never unwind into the dynamic linker.
    let _ = std::panic::catch_unwind(constructor);
}

fn constructor() {
    let exe = std::fs::read_link("/proc/self/exe").ok();
    let name = exe
        .as_deref()
        .and_then(std::path::Path::file_name)
        .and_then(|n| n.to_str());
    let start::Start::Run {
        gate_only,
        launched,
    } = start::decide(name, &args(), |k| std::env::var(k).ok())
    else {
        return;
    };
    let _ = STARTED.set(Instant::now());
    // Linux Phoenix has no access screen: gate-only does not apply, the start is a full one.
    super::early::install(crate::log::data_dir_from_env());
    let _ = std::thread::Builder::new()
        .name("phoecord-loader".into())
        .spawn(move || {
            let _ = std::panic::catch_unwind(|| worker(gate_only, launched));
        });
}

/// What the worker tells the proxy.
struct Report {
    version: version::ClientVersion,
    detect_ms: u64,
    ui: bool,
    reason: Option<String>,
}

fn worker(gate_only: bool, launched: Option<Launched>) {
    let log = Logger::from_env();
    let exe = std::env::current_exe().unwrap_or_default();
    log.log(&format!(
        "phoecord-loader {} started in {} (Linux, LD_PRELOAD; constructor {} ms ago)",
        env!("CARGO_PKG_VERSION"),
        exe.display(),
        STARTED.get().map_or(0, |t| t.elapsed().as_millis())
    ));
    for line in super::early::status() {
        log.log(line);
    }
    match &launched {
        Some(l) => log.log(&format!("launched with transport {}", l.mode.name())),
        None => log.log("no transport from phoecord launch: LD_PRELOAD was set by hand"),
    }
    if gate_only {
        log.log("gate-only asked, ignored: Linux Phoenix has no access screen; a full start");
    }
    if let Some(r) = analyze(&log, launched.as_ref()) {
        report_to_proxy(&log, &r);
    }
}

/// Identifies the build, locates the targets and logs them; `None` when the build cannot be read.
fn analyze(log: &Logger, launched: Option<&Launched>) -> Option<Report> {
    let running = match Running::read() {
        Ok(r) => r,
        Err(e) => {
            log.log(&format!("cannot read the client's image: {e}"));
            return None;
        }
    };
    log.log(&format!(
        "image: {} loaded at {:#x}",
        running.exe.display(),
        running.bias
    ));
    let started = Instant::now();
    let data = crate::log::data_dir_from_env();
    let cache = data.as_deref().map(locate::cache_path);
    let (v, targets, cached) = match locate::cached_or_located(cache.as_deref(), &running.exe) {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("cannot identify the client build: {e}"));
            return None;
        }
    };
    let detect_ms = started.elapsed().as_millis() as u64;
    let build = v.file_version.clone().unwrap_or_else(|| "unknown".into());
    log.log(&format!(
        "client build: version {build} code sha256 {} (structural locators {} in {detect_ms} ms, \
         source {})",
        v.text_hash,
        if cached { "read from the cache" } else { "ran" },
        phoecord_sigs::SOURCE
    ));
    if let Some(line) =
        crate::supported::mismatch_line(Some(&build), &crate::supported::Manifest::builtin())
    {
        log.log(&line);
    }
    let s = crate::structural::Structural { targets };
    for line in s.report() {
        log.log(&line);
    }
    crate::structural::set_current(s);
    let (text_rva, text) = match running.code() {
        Ok(c) => c,
        Err(e) => {
            log.log(&format!("cannot read the client's code: {e}"));
            return Some(Report {
                version: v,
                detect_ms,
                ui: false,
                reason: Some("Linux: the client's code is not readable".into()),
            });
        }
    };
    let scan = crate::found::Scan {
        sigs: &[],
        text,
        text_rva,
        image_len: running.image_len(),
        structural: crate::structural::current(),
        build: &build,
    };
    let found = report_network(log, &scan);
    match launched.map(|l| l.mode) {
        Some(Mode::InProcess) => log.log(
            "in-process: not on Linux yet (the network detours read Win64 registers; their \
             System V entries are task 3.4.4): this launch's traffic does not pass PhoeCord; \
             start with --transport proxy",
        ),
        mode => {
            if mode == Some(Mode::Proxy) {
                log.log("network: the proxy runs the plugin chain for this launch");
            }
            // The proxy keeps the wire; the loader still learns from the dispatches (2.4.28).
            match &found {
                Some(_) if crate::hooks::skip::skipped("observer") => {
                    log.log("gateway observer: off (skipped)")
                }
                Some(found) => crate::worker::install_gateway_observer(log, found, running.bias),
                None => log.log("gateway observer: off (the code was not readable)"),
            }
        }
    }
    if let Some(range) = running.image_range() {
        crate::hooks::set_image(range.clone());
        // The element ID recorder waits for `phoecord theme elements record on`.
        let len = range.len();
        if !crate::hooks::skip::skipped("tweaks") {
            crate::worker::install_linux_tweaks(log, running.bias, range);
        }
        crate::hooks::element_ids::start(log, running.bias, len, v.file_version.clone());
    }
    let ui = install_ui(log, &scan, running.bias);
    Some(Report {
        version: v,
        detect_ms,
        ui,
        reason: (!ui).then(|| "Linux: no on-screen hook went in".to_string()),
    })
}

/// The on-screen hooks of Linux: the view wraps and the theme, prepared first and then installed
/// in one window with the other threads held. Whether any went in.
fn install_ui(log: &Logger, scan: &crate::found::Scan<'_>, base: usize) -> bool {
    let Ok(mut set) = crate::hook::global().lock() else {
        log.log("UI hooks: off (hook set poisoned)");
        return false;
    };
    let before = set.len();
    let views = crate::worker::prepare_linux_views(log, &mut set, scan, base);
    let theme = if crate::hooks::skip::skipped("theme") {
        None
    } else {
        crate::worker::prepare_linux_theme(log, &mut set, base)
    };
    let settings = if crate::hooks::skip::skipped("settings") {
        None
    } else {
        crate::worker::prepare_linux_settings(log, &mut set, scan, base)
    };
    let menus = if crate::hooks::skip::skipped("menus") {
        None
    } else {
        crate::worker::prepare_linux_menus(log, &mut set, scan, base)
    };
    if views.is_empty() && theme.is_none() && settings.is_none() && menus.is_none() {
        return false;
    }
    let started = Instant::now();
    let installed = set.install_all();
    let left = super::suspend::left_running();
    if !left.is_empty() {
        log.log(&format!(
            "hooks: {} thread(s) block the stop signal and ran on: {}",
            left.len(),
            left.join(", ")
        ));
    }
    match installed {
        Ok(()) => {
            log.log(&format!(
                "hooks: installed in {} ms with the other threads held",
                started.elapsed().as_millis()
            ));
            if !views.is_empty() {
                log.log(&format!("view wrap: on ({})", views.join(", ")));
            }
            // A plugin may open a window only once the root view's render is wrapped.
            if views.contains(&crate::found::View::App.signature()) {
                crate::ui::modal::set_available(true);
            }
            // As on Windows: the rows now say what was deleted or edited and show translations,
            // so the plugins in this process stop writing them into the messages' text.
            // As on Windows: the row hands MessageLogger's red text and earlier versions to the
            // message's body only once a closure that draws it is wrapped; until then the red
            // went on a wrapper only, which a body the client had cached did not take.
            if crate::hooks::message_body::VIEWS
                .iter()
                .any(|view| views.contains(&view.signature()))
            {
                crate::hooks::message_body::set_on();
            }
            if views.contains(&crate::found::View::MessageRow.signature()) {
                // Linux runs the plugins in the proxy: the rows draw its MessageLogger's marks
                // (`logger.sub`), so the proxy stops writing the history into the messages'
                // text, as on Windows' proxy transport.
                if crate::worker::in_process().is_none()
                    && crate::hooks::message_row::rows_known()
                    && phoecord_transport::config::Config::load(
                        &phoecord_transport::config::Paths::resolve().config,
                    )
                    .is_ok_and(|cfg| cfg.is_enabled("message_logger"))
                {
                    crate::hooks::logger_marks::start();
                }
                phoecord_plugins::message_logger::shared_marks().show_in_rows();
                phoecord_plugins::translate::shared_translations().show_in_rows();
                phoecord_plugins::message_link_embeds::shared_previews().show_in_rows();
                if crate::worker::ROW_IMAGES.load(std::sync::atomic::Ordering::Relaxed) {
                    phoecord_plugins::fake_nitro_view::shared_view().show_images();
                }
            }
            if views.contains(&crate::found::View::ComposerButtons.signature()) {
                crate::hooks::chat_bar::ROW_WRAPPED
                    .store(true, std::sync::atomic::Ordering::Release);
            }
            if let Some(t) = theme {
                crate::worker::start_linux_theme(log, t);
            }
            if let Some(names) = menus {
                log.log(&format!(
                    "context menu: hooked ({names}); plugin entries show there"
                ));
            }
            if let Some(s) = settings {
                log.log("settings page: hooked (render, title; the sidebar's list call next)");
                crate::worker::start_linux_settings(log, s);
            }
            true
        }
        Err(e) => {
            let _ = set.roll_back(before);
            log.log(&format!(
                "UI hooks: not installed ({e}); the client runs untouched"
            ));
            false
        }
    }
}

/// Which network entry points this build has, as on Windows (`entry::report_network_plan`).
fn report_network(log: &Logger, scan: &crate::found::Scan<'_>) -> Option<crate::found::HookPlan> {
    let found = crate::found::HookPlan::locate(scan);
    for line in found.failures() {
        log.log(&line);
    }
    let plan = crate::plan::Plan::from_hooks(&found);
    for line in plan.report_network() {
        log.log(&line);
    }
    Some(found)
}

/// Retries in the background a few times, then gives up quietly: no proxy means a client started
/// without `phoecord launch`, which is fine.
fn report_to_proxy(log: &Logger, r: &Report) {
    let name = match pipe::current_pipe_name() {
        Ok(n) => n,
        Err(e) => return log.log(&format!("ipc: cannot name the socket: {e}")),
    };
    // MessageLogger reads a message deleted before PhoeCord saw it from Phoenix's own cache:
    // in this process (in-process launch) and, over the pipe, in the proxy.
    let store_dir =
        phoecord_transport::phoenix_store::data_dir_here().map(|d| d.display().to_string());
    if let Some(dir) = &store_dir {
        phoecord_transport::phoenix_store::set_data_dir(std::path::PathBuf::from(dir));
    }
    let msgs = [
        Msg::Hello {
            loader_version: env!("CARGO_PKG_VERSION").to_string(),
            client_version: r.version.file_version.clone(),
            text_hash: r.version.text_hash.clone(),
            pid: std::process::id(),
            detect_ms: r.detect_ms,
        },
        Msg::Status {
            ui: r.ui,
            reason: r.reason.clone(),
        },
        // Last: an older proxy drops the connection at a type it does not know.
        Msg::PhoenixStore {
            dir: store_dir.clone().unwrap_or_default(),
        },
    ];
    let mut last = None;
    for (i, delay) in ipc::CONNECT_DELAYS_MS.iter().enumerate() {
        std::thread::sleep(Duration::from_millis(*delay));
        match pipe::send_all(&name, &msgs) {
            Ok(()) => return log.log(&format!("ipc: reported to the proxy (attempt {})", i + 1)),
            Err(e) => last = Some(e),
        }
    }
    if let Some(e) = last {
        log.log(&format!(
            "ipc: no proxy reachable on {name} ({e}); giving up, the client runs without it"
        ));
    }
}
