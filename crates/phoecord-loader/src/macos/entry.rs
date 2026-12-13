//! The macOS loader's entry (P.89): a `__mod_init_func` constructor and the worker thread.
//!
//! dyld runs an inserted library's initializers before the program's own, with the process
//! single-threaded, as `.init_array` on Linux. The constructor ([`init`]) decides whether this is
//! the client ([`super::start`]) and starts the worker; it does not log. The worker reads where
//! dyld put the image, identifies the build from the file, has the structural locators run (or
//! reads their cached result), logs what they found and reports to the proxy over the socket.
//! No hook goes in yet: the on-screen hooks need arm64 entries (P.89, next steps).
//!
//! Every step runs under `catch_unwind`; a failure is a log line and the client goes on as if the
//! loader were not there.

use super::{locate, mach, start};
use crate::{
    choice::Launched,
    ipc::{self, Msg},
    log::Logger,
    pipe, version,
};
use std::time::{Duration, Instant};

/// The constructor, in the library's `__mod_init_func`.
#[used]
#[unsafe(link_section = "__DATA,__mod_init_func")]
static INIT: extern "C" fn() = init;

/// When the constructor ran, for the worker's first line.
static STARTED: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

extern "C" fn init() {
    // A panic must never unwind into dyld.
    let _ = std::panic::catch_unwind(constructor);
}

fn constructor() {
    let exe = std::env::current_exe().ok();
    let args: Vec<String> = std::env::args().collect();
    let start::Start::Run {
        gate_only,
        launched,
    } = start::decide(exe.as_deref().and_then(|p| p.to_str()), &args, |k| {
        std::env::var(k).ok()
    })
    else {
        return;
    };
    let _ = STARTED.set(Instant::now());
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

/// The main image's Mach header in memory: where `__TEXT` was loaded.
fn main_header() -> Option<usize> {
    // SAFETY: dyld's own bookkeeping; image 0 is the main executable.
    let header = unsafe { mach::_dyld_get_image_header(0) };
    (!header.is_null()).then_some(header as usize)
}

fn worker(gate_only: bool, launched: Option<Launched>) {
    let log = Logger::from_env();
    let exe = std::env::current_exe().unwrap_or_default();
    log.log(&format!(
        "phoecord-loader {} started in {} (macOS, DYLD_INSERT_LIBRARIES; constructor {} ms ago)",
        env!("CARGO_PKG_VERSION"),
        exe.display(),
        STARTED.get().map_or(0, |t| t.elapsed().as_millis())
    ));
    match &launched {
        Some(l) => log.log(&format!("launched with transport {}", l.mode.name())),
        None => log.log("no transport from phoecord launch: DYLD_INSERT_LIBRARIES was set by hand"),
    }
    if gate_only {
        log.log("gate-only asked, ignored: macOS Phoenix has no access screen; a full start");
    }
    let Some(header) = main_header() else {
        return log.log("cannot find the client's image in dyld's list");
    };
    log.log(&format!("image: {} loaded at {header:#x}", exe.display()));
    let started = Instant::now();
    let data = crate::log::data_dir_from_env();
    let cache = data.as_deref().map(|d| d.join(locate::CACHE_FILE));
    let (v, targets, cached) = match locate::cached_or_located(cache.as_deref(), &exe) {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("cannot identify the client build: {e}"));
            return;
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
    log.log("UI hooks: none on macOS yet; the client runs untouched");
    report_to_proxy(
        &log,
        &Report {
            version: v,
            detect_ms,
            ui: false,
            reason: Some("macOS: the on-screen hooks are not in yet".into()),
        },
    );
}

/// As on Linux: retries in the background a few times, then gives up quietly.
fn report_to_proxy(log: &Logger, r: &Report) {
    let name = match pipe::current_pipe_name() {
        Ok(n) => n,
        Err(e) => return log.log(&format!("ipc: cannot name the socket: {e}")),
    };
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
