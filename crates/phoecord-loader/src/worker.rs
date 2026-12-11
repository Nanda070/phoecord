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
