//! What a `.js` plugin costs: loading it for the first time, with the compiled engine cached, and
//! beside another one, then the time per event. Run: `cargo bench -p phoecord-plugin-runtime --bench js`.

#[path = "../tests/common/mod.rs"]
mod common;

use phoecord_core::Val;
use phoecord_plugin_runtime::package::PackageSet;
use phoecord_plugin_runtime::wasm::WasmRuntime;
use phoecord_plugin_runtime::{Chain, NullHost};
use std::time::{Duration, Instant};

/// About what Discord sends for one chat message.
const MESSAGE: &str = r#"{"op":0,"t":"MESSAGE_CREATE","s":5,"d":{
"id":"1200000000000000001","channel_id":"1100000000000000002","guild_id":"1000000000000000003",
"author":{"id":"1300000000000000004","username":"someone","discriminator":"0","avatar":"a1b2c3d4e5f60718293a4b5c6d7e8f90","bot":false,"public_flags":0},
"member":{"roles":["1","2","3"],"joined_at":"2021-05-04T10:20:30.000000+00:00","nick":null},
"content":"hey <@1400000000000000005>, have you seen https://example.com/some/long/path?utm_source=x&utm_medium=y yet? it is quite good",
"timestamp":"2025-01-02T03:04:05.678000+00:00",
"mentions":[{"id":"1400000000000000005","username":"other","discriminator":"0","avatar":"a1b2c3d4e5f60718293a4b5c6d7e8f90","bot":false,"public_flags":0}],
"attachments":[{"id":"1500000000000000006","filename":"image.png","size":123456,"url":"https://cdn.discordapp.com/attachments/1/2/image.png","width":800,"height":600}],
"embeds":[],"pinned":false,"type":0,"flags":0,"nonce":"1600000000000000007"}}"#;

fn write(plugins: &std::path::Path, id: &str, body: &str) {
    let dir = plugins.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!(
        "/** @name {id} @events dispatch */\nexport default {{ onEvent(event, host) {{ {body} }} }}"
    );
    std::fs::write(dir.join("plugin.js"), source).unwrap();
}

/// A fresh runtime over the folder, as at a start of PhoeCord.
fn start(plugins: &std::path::Path) -> (Chain, PackageSet, Duration) {
    let rt = WasmRuntime::new().unwrap();
    rt.set_js_engine(common::js_engine().to_vec());
    let chain = Chain::default();
    let mut set = PackageSet::new(rt, plugins.to_path_buf());
    let started = Instant::now();
    set.sync(&chain);
    let returned = started.elapsed();
    wait(&chain);
    println!("  the start itself waited {returned:.1?}");
    (chain, set, started.elapsed())
}

/// Until every plugin runs: the first one compiles the engine on a thread of its own.
fn wait(chain: &Chain) {
    while chain.ids().iter().any(|id| chain.is_waiting(id)) {
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn events(label: &str, chain: &Chain, frame: &Val, n: usize) {
    let mut host = NullHost::default();
    let mut times = Vec::with_capacity(n);
    for i in 0..n + 200 {
        let mut frame = frame.clone();
        let started = Instant::now();
        chain.dispatch(&mut host, "MESSAGE_CREATE", &mut frame, &mut Vec::new());
        if i >= 200 {
            times.push(started.elapsed());
        }
    }
    times.sort();
    let us = |d: Duration| d.as_secs_f64() * 1e6;
    println!(
        "{label:<34} p50 {:7.0} us   p99 {:7.0} us   max {:7.0} us",
        us(times[n / 2]),
        us(times[n * 99 / 100]),
        us(times[n - 1])
    );
    let failed = host.logs.iter().find(|l| l.contains("onEvent"));
    assert!(
        chain.crashed_ids().is_empty() && failed.is_none(),
        "{:?}",
        host.logs
    );
}

fn main() {
    let engine = common::js_engine();
    let packed = zstd::encode_all(engine, 19).unwrap();
    println!(
        "engine: {} bytes, {} compressed",
        engine.len(),
        packed.len()
    );

    let data = common::TempDir::new();
    let plugins = data.0.join("plugins");
    write(&plugins, "one", "");
    let (_, _, first) = start(&plugins);
    let (chain, mut set, second) = start(&plugins);
    println!("load, first time: {first:.0?}");
    println!("load, engine cached: {second:.1?}");
    write(&plugins, "two", "");
    let started = Instant::now();
    set.sync(&chain);
    println!("one more plugin beside it: {:.1?}", started.elapsed());
    let cache = std::fs::read_dir(data.0.join("cache")).unwrap().flatten();
    let cache: u64 = cache.map(|f| f.metadata().unwrap().len()).sum();
    println!("cache on disk: {cache} bytes");

    let frame = Val::from_json(serde_json::from_str(MESSAGE).unwrap());
    let rt = WasmRuntime::new().unwrap();
    rt.set_js_engine(engine.to_vec());
    let run = |label: &str, body: &str, frame: &Val, n: usize| {
        let data = common::TempDir::new();
        let plugins = data.0.join("plugins");
        write(&plugins, "p", body);
        let chain = Chain::default();
        let mut set = PackageSet::new(rt.clone(), plugins);
        set.sync(&chain);
        wait(&chain);
        events(label, &chain, frame, n);
    };
    run("message, does nothing", "", &frame, 5000);
    run(
        "message, one host.setting",
        "host.setting('x')",
        &frame,
        5000,
    );
    let change = "event.payload.content = event.payload.content.replace(/utm_\\w+=\\w+&?/g, ''); return event";
    run("message, regex and change", change, &frame, 5000);
    let work = "let n = 0; for (let i = 0; i < 100000; i++) n += i % 7; return";
    run("a loop of 100 000 steps", work, &frame, 200);

    // How big a frame fits in the memory limit (the READY of an account in many servers has MBs).
    let one = frame.get("d").unwrap().clone();
    for n in [250, 500, 1000, 1250, 1500, 2000, 4000] {
        let data = common::TempDir::new();
        let plugins = data.0.join("plugins");
        write(&plugins, "p", "");
        let mut set = PackageSet::new(rt.clone(), plugins);
        let chain = Chain::default();
        set.sync(&chain);
        wait(&chain);
        let mut big = frame.clone();
        big.set("d", Val::map());
        big.get_mut("d")
            .unwrap()
            .set("list", Val::List(vec![one.clone(); n]));
        let mut host = NullHost::default();
        let started = Instant::now();
        chain.dispatch(&mut host, "READY", &mut big, &mut Vec::new());
        println!(
            "a frame of {n} messages, {} KB: {:.0?}, left out: {}, stopped: {:?}",
            n * MESSAGE.len() / 1024,
            started.elapsed(),
            host.logs.iter().any(|l| l.contains("too big")),
            chain.stopped("p").map(|s| s.kind)
        );
    }
}
