//! Plugins written as one `plugin.js`: they load from the plugins folder, run on events with the
//! rights and limits of every package, and say clearly what is wrong with them.
//!
//! `cargo test --release -p phoecord-plugin-runtime --test js`: in a debug build Cranelift needs
//! minutes for the engine, so there these tests are ignored (CI has a job for them).

use phoecord_core::{ChainHost, Host, Val};
use phoecord_plugin_runtime::package::{PackagePlugin, PackageSet, manifest_text};
use phoecord_plugin_runtime::wasm::{WasmLimits, WasmRuntime};
use phoecord_plugin_runtime::{Chain, Outcome, StopKind};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

mod common;
use common::TempDir;

/// One runtime for the whole file: the engine is compiled once.
fn runtime() -> Arc<WasmRuntime> {
    static RT: OnceLock<Arc<WasmRuntime>> = OnceLock::new();
    RT.get_or_init(|| {
        let rt = WasmRuntime::with_limits(WasmLimits {
            // A debug build on a busy machine is slow; the tests of the limits have their own say.
            event_timeout: Duration::from_secs(5),
            hard_timeout: Duration::from_secs(5),
            ..Default::default()
        })
        .unwrap();
        rt.set_js_engine(common::js_engine().to_vec());
        // Compiled here, so the plugins of the tests run at once.
        let data = one_plugin("/** @name P */ export default () => {}");
        PackagePlugin::load(&rt, &data.0.join("plugins/p")).unwrap();
        rt
    })
    .clone()
}

/// A runtime that has compiled nothing yet.
fn cold_runtime() -> Arc<WasmRuntime> {
    let rt = WasmRuntime::with_limits(WasmLimits {
        event_timeout: Duration::from_secs(5),
        hard_timeout: Duration::from_secs(5),
        ..Default::default()
    })
    .unwrap();
    rt.set_js_engine(common::js_engine().to_vec());
    rt
}

/// A data folder with the plugin `p`.
fn one_plugin(source: &str) -> TempDir {
    let data = TempDir::new();
    let dir = data.0.join("plugins/p");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plugin.js"), source).unwrap();
    data
}

fn wait_until(done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "took too long"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A host with settings and a key-value store.
#[derive(Default)]
struct TestHost {
    settings: HashMap<String, Val>,
    kv: HashMap<String, Val>,
    logs: Vec<String>,
}

impl Host for TestHost {
    fn setting(&self, key: &str) -> Option<Val> {
        self.settings.get(key).cloned()
    }
    fn kv_get(&self, key: &str) -> Option<Val> {
        self.kv.get(key).cloned()
    }
    fn kv_set(&mut self, key: &str, value: Val) {
        self.kv.insert(key.into(), value);
    }
    fn self_id(&self) -> Option<u64> {
        Some(1_200_000_000_000_000_001)
    }
    fn notify(&mut self, _: &str, _: &str) {}
    fn log(&mut self, message: &str) {
        if !message.starts_with("slow:") {
            self.logs.push(message.into());
        }
    }
    fn emit_send(&mut self, _: i64, _: Val) {}
    fn guild_emojis(&self, _: u64) -> Vec<u64> {
        Vec::new()
    }
    fn channel_guild(&self, _: u64) -> Option<u64> {
        None
    }
}

impl ChainHost for TestHost {
    fn begin_plugin(&mut self, _: &str) {}
}

/// Loads `source` as `plugins/<id>/plugin.js`; the chain and what loading it logged.
fn load(id: &str, source: &str) -> (Chain, Vec<String>, TempDir) {
    let data = TempDir::new();
    let dir = data.0.join("plugins").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plugin.js"), source).unwrap();
    let chain = Chain::default();
    let logs = PackageSet::new(runtime(), data.0.join("plugins")).sync(&chain);
    (chain, logs, data)
}

/// A plugin `p` with `body` as its `onEvent`, for every event and with the right `kv`.
fn plugin(body: &str) -> Chain {
    let source = format!(
        "/** @name P @events dispatch rest_request send @rights kv */\n\
         export default {{ onEvent(event, host) {{ {body} }} }}"
    );
    let (chain, logs, _) = load("p", &source);
    assert_eq!(chain.ids(), ["p"], "{logs:?}");
    chain
}

fn json(text: &str) -> Val {
    Val::from_json(serde_json::from_str(text).unwrap())
}

fn dispatch(chain: &Chain, host: &mut TestHost, frame: &mut Val) -> Outcome {
    chain.dispatch(host, "MESSAGE_CREATE", frame, &mut Vec::new())
}

#[test]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn the_example_counts_messages_and_changes_yours() {
    let file =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello-plugin-js/plugin.js");
    let (chain, logs, _data) = load("hello_plugin_js", &std::fs::read_to_string(file).unwrap());
    assert_eq!(chain.ids(), ["hello_plugin_js"], "{logs:?}");
    assert_eq!(chain.manifests()[0].settings[0].key, "shout");

    let mut host = TestHost::default();
    let frame = json(
        r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"7","channel_id":"42","content":"secret"}}"#,
    );
    for _ in 0..2 {
        let mut same = frame.clone();
        assert_eq!(dispatch(&chain, &mut host, &mut same), Outcome::Untouched);
        assert_eq!(same, frame);
    }
    assert_eq!(
        host.logs,
        ["message #1: 7 in channel 42", "message #2: 7 in channel 42"]
    );
    assert_eq!(host.kv["seen"], Val::Int(2));

    let send = |host: &mut TestHost, text: &str| {
        let mut body = json(&format!(r#"{{"content":"{text}","tts":false}}"#));
        let out = chain.rest_request(host, "POST", "/channels/42/messages", Some(&mut body));
        (out, body.str_at(&["content"]).unwrap().to_string())
    };
    assert_eq!(send(&mut host, "hi"), (Outcome::Untouched, "hi".into()));
    assert_eq!(send(&mut host, "hi!!"), (Outcome::Changed, "HI!!".into()));
    host.settings.insert("shout".into(), Val::Bool(false));
    assert_eq!(send(&mut host, "hi!!"), (Outcome::Untouched, "hi!!".into()));
}

#[test]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn an_id_keeps_every_digit_and_untouched_values_keep_their_type() {
    let chain = plugin(
        "host.log(`${event.payload.id} ${typeof event.payload.id} ${event.payload.text_id}`);
         host.log(JSON.stringify({ id: event.payload.id }), host.selfId());
         event.payload.content = 'new';
         delete event.payload.gone;
         event.payload.added = event.payload.id;
         return event;",
    );
    let atom = |s: &str| Val::Atom(s.into());
    let big = 18_446_744_073_709_551_615_i128;
    // What the desktop client's ETF holds: atoms, integers for ids, tuples, floats, bytes.
    let payload = |content: &str, rest: Vec<(Val, Val)>| {
        let mut d = vec![
            (atom("id"), Val::Int(1_200_000_000_000_000_001)),
            (atom("huge"), Val::Big(big)),
            (atom("text_id"), Val::Str("1200000000000000003".into())),
            (atom("content"), Val::Str(content.into())),
            (atom("state"), atom("online")),
            (
                atom("pair"),
                Val::Tuple(vec![Val::Float(1.0), Val::Bin(vec![0, 255])]),
            ),
        ];
        d.extend(rest);
        Val::Map(vec![
            (atom("op"), Val::Int(0)),
            (atom("d"), Val::Map(d)),
            (atom("t"), atom("X")),
        ])
    };
    let mut frame = payload("old", vec![(atom("gone"), Val::Null)]);
    let mut host = TestHost::default();
    assert_eq!(
        dispatch(&chain, &mut host, &mut frame),
        Outcome::Changed,
        "{:?}",
        host.logs
    );
    let added = (atom("added"), Val::Int(1_200_000_000_000_000_001));
    assert_eq!(frame, payload("new", vec![added]));
    assert_eq!(
        host.logs,
        [
            "1200000000000000001 bigint 1200000000000000003",
            r#"{"id":"1200000000000000001"} 1200000000000000001"#,
        ]
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn drop_reply_and_a_wrong_answer() {
    let chain = plugin(
        "if (event.type === 'send') return { drop: true };
         if (event.type === 'rest_request') return { reply: { status: 418, body: { ok: [1, 1.5] } } };
         return 5;",
    );
    let mut host = TestHost::default();
    let by = || "p".to_string();
    assert_eq!(
        chain.send(&mut host, 3, &mut Val::map()),
        Outcome::Dropped { by: by() }
    );
    assert_eq!(
        chain.rest_request(&mut host, "GET", "/x", None),
        Outcome::Replied {
            by: by(),
            status: 418,
            body: Some(json(r#"{"ok":[1,1.5]}"#))
        }
    );
    assert_eq!(
        dispatch(&chain, &mut host, &mut json(r#"{"d":{}}"#)),
        Outcome::Untouched
    );
    assert!(
        host.logs[0].contains("onEvent must return"),
        "{:?}",
        host.logs
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn an_exception_is_logged_with_its_place_and_the_plugin_goes_on() {
    let chain = plugin("host.kvSet('n', (host.kvGet('n') ?? 0) + 1);\nevent.payload.author.name;");
    let mut host = TestHost::default();
    for _ in 0..30 {
        dispatch(&chain, &mut host, &mut json(r#"{"d":{}}"#));
    }
    assert_eq!(host.kv["n"], Val::Int(30));
    assert!(chain.stopped("p").is_none());
    let first = &host.logs[0];
    assert!(
        first.contains("TypeError") && first.contains("plugin.js:3"),
        "{first}"
    );
    assert_eq!(
        host.logs.len(),
        21,
        "20 errors and the line that the rest is not logged"
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn a_call_without_its_right_throws() {
    let source = "/** @name P @events dispatch */
        export default { onEvent(event, host) { try { host.kvGet('a') } catch (e) { host.log(e.message) } } }";
    let (chain, logs, _) = load("p", source);
    assert_eq!(chain.ids(), ["p"], "{logs:?}");
    let mut host = TestHost::default();
    dispatch(&chain, &mut host, &mut json(r#"{"d":{}}"#));
    assert!(
        host.logs.iter().any(|l| l.contains("no `kv` right")),
        "{:?}",
        host.logs
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn async_random_and_the_clock() {
    let chain = plugin(
        "return (async () => {
            const n = await Promise.resolve(Math.random());
            host.log(n >= 0 && n < 1 && n !== Math.random());
            host.log(Date.now());
            host.log(new Date().getTime());
            host.log(new Date('2026-12-26T00:00:00Z').getTime());
            const sent = '2026-12-26T00:00:00.123456+00:00';
            class Later extends Date {}
            host.log([new Date(sent).getTime(), Date.parse(sent), new Later(sent).getTime(),
                new Date(sent) instanceof Date, new Later(sent) instanceof Later,
                new Date(2026, 11, 26).getTime(), Date.UTC(2026, 11, 26), typeof Date()].join());
            host.log(Math.abs(host.nowMs() - Date.now()) < 1000);
            host.log(new Date(0).getHours() + ' ' + new Date(0).getTimezoneOffset());
            if (event.payload.forever) await new Promise(() => {});
        })();",
    );
    let now = || {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        t.unwrap().as_millis() as u64
    };
    let mut host = TestHost::default();
    let before = now();
    dispatch(&chain, &mut host, &mut json(r#"{"d":{}}"#));
    let after = now();
    assert_eq!(host.logs[0], "true");
    for line in &host.logs[1..3] {
        let ms: u64 = line.parse().unwrap();
        assert!((before..=after).contains(&ms), "{before} {ms} {after}");
    }
    assert_eq!(host.logs[3], "1798243200000");
    assert_eq!(
        host.logs[4],
        "1798243200123,1798243200123,1798243200123,true,true,1798243200000,1798243200000,string",
        "a timestamp as Discord writes it"
    );
    assert_eq!(host.logs[5], "true");
    assert_eq!(host.logs[6], "0 0", "no time zone: UTC");
    dispatch(&chain, &mut host, &mut json(r#"{"d":{"forever":true}}"#));
    assert!(
        host.logs.last().unwrap().contains("nothing will resolve"),
        "{:?}",
        host.logs
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn the_clock_works_while_the_file_loads() {
    let source = "/** @name P @events dispatch */ const started = Date.now();
        export default (event, host) => host.log(started > 1.7e12 && Date.now() >= started)";
    let (chain, logs, _) = load("p", source);
    assert_eq!(chain.ids(), ["p"], "{logs:?}");
    let mut host = TestHost::default();
    dispatch(&chain, &mut host, &mut json(r#"{"d":{}}"#));
    assert_eq!(host.logs, ["true"]);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn an_endless_loop_is_stopped_and_only_that_plugin() {
    let rt = WasmRuntime::with_limits(WasmLimits {
        hard_timeout: Duration::from_millis(500),
        event_timeout: Duration::from_secs(5),
        ..Default::default()
    })
    .unwrap();
    rt.set_js_engine(common::js_engine().to_vec());
    let data = TempDir::new();
    for (id, body) in [("endless", "for (;;);"), ("good", "host.log('ran')")] {
        let dir = data.0.join("plugins").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let source = format!(
            "/** @name {id} @events dispatch */ export default {{ onEvent(event, host) {{ {body} }} }}"
        );
        std::fs::write(dir.join("plugin.js"), source).unwrap();
    }
    let chain = Chain::default();
    let logs = PackageSet::new(rt, data.0.join("plugins")).sync(&chain);
    assert_eq!(chain.ids(), ["endless", "good"], "{logs:?}");
    wait_until(|| !chain.is_waiting("endless") && !chain.is_waiting("good"));
    let mut host = TestHost::default();
    assert_eq!(
        dispatch(&chain, &mut host, &mut json(r#"{"d":{}}"#)),
        Outcome::Untouched
    );
    assert_eq!(chain.stopped("endless").unwrap().kind, StopKind::Endless);
    assert!(chain.stopped("good").is_none());
    assert_eq!(host.logs.last().unwrap(), "ran");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn deep_recursion_and_too_much_memory_do_not_reach_the_host() {
    let chain = plugin("const f = () => f(); f();");
    let mut host = TestHost::default();
    dispatch(&chain, &mut host, &mut json(r#"{"d":{}}"#));
    assert!(chain.stopped("p").is_none(), "{:?}", host.logs);

    let chain = plugin("const a = []; for (;;) a.push('x'.repeat(100000) + a.length);");
    dispatch(&chain, &mut host, &mut json(r#"{"d":{}}"#));
    let stopped = chain.stopped("p").expect("it still runs");
    assert_eq!(stopped.kind, StopKind::Memory, "{stopped:?}");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn what_cannot_run_says_why() {
    let bad = |source: &str| {
        let (chain, logs, _) = load("p", source);
        assert!(chain.ids().is_empty(), "{logs:?}");
        logs.join("\n")
    };
    let e = bad("/** @name P */\nexport default {\n    onEvent(event host) {}\n}");
    assert!(
        e.contains("plugin.js: ") && e.contains("SyntaxError"),
        "{e}"
    );
    assert!(e.contains("line 3"), "{e}");
    let e = bad("/** @name P */\nlet a = 1;");
    assert!(e.contains("export default"), "{e}");
    let e = bad("/** @name P */\nmissing();\nexport default { onEvent() {} }");
    assert!(e.contains("ReferenceError") && e.contains("missing"), "{e}");
    let e = bad("/** @name P */\nimport x from './x.js';\nexport default { onEvent() {} }");
    assert!(e.contains("it cannot import others"), "{e}");
    let e = bad("export default { onEvent() {} }");
    assert!(e.contains("must start with a comment"), "{e}");
    let e = bad("/** @name Other */ export default { onEvent() {} }");
    assert!(e.contains("must equal the folder name"), "{e}");
}

/// The compiled engine is kept beside `plugins/`; a damaged file is not run but made again.
/// What `js::fits` lets through never costs the plugin its life, whatever the frame is made of, and
/// what it holds back is one line in the log.
#[test]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn big_frames_are_left_out() {
    let message = json(
        r#"{"id":"1200000000000000001","author":{"id":"1300000000000000004","username":"someone",
        "bot":false},"content":"hey, have you seen https://example.com/some/long/path yet?",
        "roles":["1","2"],"nick":null,"type":0}"#,
    );
    let mut ten = Val::map();
    for i in 0..10 {
        ten.set(&format!("k{i}"), Val::Int(i));
    }
    let mut one = Val::map();
    one.set("a", Val::Int(1));
    let list = |v: &Val, n: usize| Val::List(vec![v.clone(); n]);
    let keys = |n: usize| {
        let pair = |i| (Val::Str(format!("k{i}")), Val::Int(1));
        Val::Map((0..n).map(pair).collect())
    };
    type Make<'a> = Box<dyn Fn(usize) -> Val + 'a>;
    let shapes: Vec<(&str, Make)> = vec![
        ("messages", Box::new(|n| list(&message, n))),
        ("ints", Box::new(|n| list(&Val::Int(7), n))),
        (
            "bigints",
            Box::new(|n| list(&Val::Int(1200000000000000001), n)),
        ),
        (
            "ids",
            Box::new(|n| list(&Val::Str("1200000000000000001".into()), n)),
        ),
        ("lists", Box::new(|n| list(&Val::List(vec![]), n))),
        ("maps", Box::new(|n| list(&Val::map(), n))),
        ("maps of 1", Box::new(|n| list(&one, n))),
        ("maps of 10", Box::new(|n| list(&ten, n))),
        ("keys", Box::new(keys)),
        ("latin", Box::new(|n| Val::Str("x".repeat(n)))),
        ("cyrillic", Box::new(|n| Val::Str("ж".repeat(n)))),
        ("bytes", Box::new(|n| Val::Bin(vec![1; n]))),
    ];
    for (name, make) in &shapes {
        let chain = plugin("event.payload.seen = true; host.log('seen'); return event");
        let try_n = |n: usize| {
            let mut host = TestHost::default();
            let (mut frame, mut d) = (Val::map(), Val::map());
            d.set("big", make(n));
            frame.set("d", d);
            dispatch(&chain, &mut host, &mut frame);
            assert!(chain.stopped("p").is_none(), "{name} {n}: {:?}", host.logs);
            assert_eq!(host.logs.len(), 1, "{name} {n}: {:?}", host.logs);
            if host.logs[0] == "seen" {
                let seen = frame.get("d").unwrap().get("seen");
                assert_eq!(seen, Some(&Val::Bool(true)), "{name} {n}");
                return true;
            }
            assert!(
                host.logs[0].contains("is too big for a .js plugin"),
                "{:?}",
                host.logs
            );
            false
        };
        // The biggest one that is let through, to within 2 %.
        let (mut fits, mut not) = (1, 2);
        while try_n(not) {
            (fits, not) = (not, not * 2);
        }
        while not - fits > fits / 50 + 1 {
            let middle = fits.midpoint(not);
            if try_n(middle) {
                fits = middle
            } else {
                not = middle
            }
        }
        println!("{name}: {fits}");
        // And again and again: nothing of it stays behind.
        for _ in 0..5 {
            assert!(try_n(fits), "{name}");
        }
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn nothing_waits_while_the_engine_is_compiled() {
    let source = "/** @name P @events dispatch */
        let seen = 0; export default (event, host) => host.log('js ' + ++seen)";
    let data = one_plugin(source);
    let rt = cold_runtime();
    let chain = Chain::default();
    let mut set = PackageSet::new(rt.clone(), data.0.join("plugins"));
    let mut host = TestHost::default();

    // Off: loaded for the list, and the engine is left alone.
    chain.set_enabled([]);
    set.sync(&chain);
    assert_eq!(chain.ids(), ["p"]);
    std::thread::sleep(Duration::from_millis(200));
    assert!(chain.is_waiting("p") && !rt.js_ready());

    // On: the call returns at once, and an event passes by the plugin without waiting for it.
    let started = Instant::now();
    chain.set_enabled(["p".to_string()]);
    dispatch(&chain, &mut host, &mut json(r#"{"d":{}}"#));
    let took = started.elapsed();
    assert!(chain.is_waiting("p") && !rt.js_ready(), "compiled already");
    assert!(took < Duration::from_millis(200), "{took:?}");
    assert!(chain.wants_gateway(), "decoded by the time it runs");
    assert!(host.logs.is_empty(), "{:?}", host.logs);

    // Ready: events reach it from now on, and the one before is not made up for.
    wait_until(|| !chain.is_waiting("p"));
    dispatch(&chain, &mut host, &mut json(r#"{"d":{}}"#));
    assert_eq!(host.logs, ["js 1"]);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn a_file_that_breaks_after_the_wait_says_why() {
    let data = one_plugin("/** @name P @events dispatch */ export default { oops");
    let chain = Chain::default();
    PackageSet::new(cold_runtime(), data.0.join("plugins")).sync(&chain);
    wait_until(|| !chain.is_waiting("p"));
    let why = chain.stopped("p").expect("stopped").detail;
    assert!(
        why.contains("plugin.js") && why.contains("SyntaxError"),
        "{why}"
    );
}

/// Loads `data`'s plugin the way a new process does.
fn start_anew(data: &TempDir) {
    let chain = Chain::default();
    let logs = PackageSet::new(cold_runtime(), data.0.join("plugins")).sync(&chain);
    wait_until(|| !chain.is_waiting("p"));
    assert!(chain.stopped("p").is_none(), "{logs:?}");
}

#[test]
#[cfg(windows)]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn the_compiled_engine_is_cached_and_a_damaged_cache_is_made_again() {
    let data = one_plugin("/** @name P */ export default () => {}");
    let cached = || {
        let files: Vec<_> = std::fs::read_dir(data.0.join("cache")).unwrap().collect();
        assert_eq!(files.len(), 1);
        files[0].as_ref().unwrap().path()
    };
    start_anew(&data);
    let good = std::fs::read(cached()).unwrap();
    let time = || std::fs::metadata(cached()).unwrap().modified().unwrap();
    let made = time();
    start_anew(&data);
    assert_eq!(time(), made, "used, not made");

    let mut damaged = good.clone();
    let middle = damaged.len() / 2;
    damaged[middle] ^= 0xff;
    std::fs::write(cached(), &damaged).unwrap();
    // One of an older version, which goes away.
    std::fs::write(data.0.join("cache/js-engine-old.bin"), "old").unwrap();
    start_anew(&data);
    assert!(std::fs::read(cached()).unwrap() != damaged);
}

/// Linux and macOS: see `js::cache` for why.
#[test]
#[cfg(not(windows))]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn no_compiled_engine_is_written_here() {
    let data = one_plugin("/** @name P */ export default () => {}");
    start_anew(&data);
    assert!(!data.0.join("cache").exists());
}

#[test]
fn a_plugin_toml_beside_plugin_js_wins() {
    let data = TempDir::new();
    let dir = data.0.join("p");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plugin.js"), "/** @name P */").unwrap();
    assert!(manifest_text(&dir).unwrap().contains("id = \"p\""));
    std::fs::write(dir.join("plugin.toml"), "id = \"q\"").unwrap();
    assert_eq!(manifest_text(&dir).unwrap(), "id = \"q\"");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "compiles the engine: run with --release")]
fn an_edited_file_is_reloaded_and_a_broken_one_leaves_the_old_running() {
    let data = TempDir::new();
    let file = data.0.join("plugins/p/plugin.js");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let write = |body: &str| {
        let source = format!(
            "/** @name P @events dispatch */ export default {{ onEvent(event, host) {{ {body} }} }}"
        );
        std::fs::write(&file, source).unwrap();
    };
    let chain = Chain::default();
    let mut set = PackageSet::new(runtime(), data.0.join("plugins"));
    let mut host = TestHost::default();
    let mut said = |chain: &Chain| {
        let mut extra = Vec::new();
        let mut frame = json(r#"{"d":{}}"#);
        chain.dispatch(&mut host, "MESSAGE_CREATE", &mut frame, &mut extra);
        (host.logs.pop().unwrap(), extra)
    };
    write("host.log('old')");
    set.sync(&chain);
    assert_eq!(said(&chain).0, "old");
    write("host.log('broken' 'file')");
    let logs = set.sync(&chain).join("\n");
    assert!(
        logs.contains("the old version keeps running") && logs.contains("SyntaxError"),
        "{logs}"
    );
    assert_eq!(said(&chain).0, "old");
    write("host.log('newer'); return { changed: true, extra: [{ op: 0, t: 'X', d: null }] }");
    set.sync(&chain);
    let extra = vec![json(r#"{"op":0,"t":"X","d":null}"#)];
    assert_eq!(said(&chain), ("newer".to_string(), extra));
}
