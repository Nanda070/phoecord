//! Plugins written as one plain `.js` file (`plugins/<id>/plugin.js`), with no build step.
//!
//! The file's first comment is its manifest; [`header_to_toml`] turns it into the text of a
//! `plugin.toml`, so the same parser, checks and rights dialog serve both kinds of package:
//!
//! ```js
//! /**
//!  * @name Hello
//!  * @version 1.0.0
//!  * @description Counts the letters of new messages
//!  * @author someone
//!  * @events MESSAGE_CREATE, rest_request:POST /channels/{id}/messages
//!  * @rights kv
//!  * @setting shout = { kind = "bool", default = false, label = "Shout" }
//!  */
//! export default { onEvent(event, host) { host.log(event.payload.content.length) } }
//! ```
//!
//! A route part in braces means any text, as `*` does in `plugin.toml`: `*/` would end the comment.
//!
//! The source runs in [`Engine`]: one WASM component with a JavaScript engine in it
//! (`js-engine/`), instantiated once per plugin. It is a guest like any other, so the sandbox, the
//! rights and the limits are those of every WASM package.

use phoecord_core::Val;
use std::borrow::Cow;
use std::sync::OnceLock;
use wasmtime::component::Component;

/// The largest `plugin.js` the runtime reads.
pub const MAX_JS_BYTES: u64 = 1024 * 1024;

// ---------------------------------------------------------------------------------------------
// The header
// ---------------------------------------------------------------------------------------------

/// Tags with one text value, and the `plugin.toml` key of each.
const TEXT: &[&str] = &["id", "name", "version", "description", "vencord"];
/// Tags with a list, and the `plugin.toml` key of each. A tag may repeat.
const LISTS: &[(&str, &str)] = &[
    ("author", "authors"),
    ("events", "events"),
    ("rights", "rights"),
    ("fetch", "fetch"),
    ("layers", "layers"),
];
/// Tags with one `key = { ... }` table: a `[[setting]]` or `[[menu]]` of `plugin.toml`.
const TABLES: &[(&str, &str)] = &[("setting", "key"), ("menu", "id")];

fn is_known(tag: &str) -> bool {
    TEXT.contains(&tag)
        || LISTS.iter().any(|(t, _)| *t == tag)
        || TABLES.iter().any(|(t, _)| *t == tag)
        || matches!(tag, "api" | "license")
}

/// The text inside the first comment of the file, without the ` * ` in front of its lines.
fn first_comment(source: &str) -> Option<String> {
    let mut rest = source.trim_start_matches('\u{feff}').trim_start();
    // `// @ts-check` and the like may stand above it.
    while rest.starts_with("//") {
        rest = rest.split_once('\n')?.1.trim_start();
    }
    let body = rest.strip_prefix("/*")?.split_once("*/")?.0;
    let lines = body.lines().map(|line| {
        let line = line.trim();
        line.strip_prefix('*').unwrap_or(line).trim()
    });
    Some(lines.collect::<Vec<_>>().join("\n"))
}

/// The `@tag text` pairs of a comment. A tag starts a line; one that is known may also follow
/// other text, so a short header fits on one line.
fn tags(comment: &str) -> Result<Vec<(String, String)>, String> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in comment.lines() {
        let mut starts_line = true;
        for word in line.split_whitespace() {
            let tag = word.strip_prefix('@');
            match tag {
                Some(tag) if is_known(tag) => out.push((tag.to_string(), String::new())),
                Some(tag) if starts_line => {
                    return Err(format!("unknown tag @{tag}"));
                }
                _ => {
                    if let Some((_, text)) = out.last_mut() {
                        if !text.is_empty() {
                            text.push(' ');
                        }
                        text.push_str(word);
                    }
                }
            }
            starts_line = false;
        }
    }
    Ok(out)
}

/// `/channels/{id}/messages` as `/channels/*/messages`: `*/` would end the comment the header is in.
fn without_braces(route: &str) -> String {
    let parts = route.split('/').map(|p| match p.strip_prefix('{') {
        Some(name) if name.ends_with('}') => "*",
        _ => p,
    });
    parts.collect::<Vec<_>>().join("/")
}

/// The items of a list tag, separated by commas or spaces.
fn items(tag: &str, text: &str) -> Vec<String> {
    let words = text.split([',', ' ']).filter(|w| !w.is_empty());
    let mut out: Vec<String> = Vec::new();
    match tag {
        // A name may have spaces in it.
        "author" => out.extend(text.split(',').map(|a| a.trim().to_string())),
        "events" => {
            for w in words {
                match out.last_mut() {
                    // `rest_request:POST /channels/*/messages`: the route belongs to the method.
                    Some(last) if w.starts_with('/') => {
                        *last = format!("{last} {}", without_braces(w));
                    }
                    // `MESSAGE_CREATE` is a gateway event.
                    _ if w.starts_with(|c: char| c.is_ascii_uppercase()) => {
                        out.push(format!("dispatch:{w}"));
                    }
                    _ => out.push(w.to_string()),
                }
            }
        }
        _ => out.extend(words.map(str::to_string)),
    }
    out.retain(|i| !i.is_empty());
    out
}

/// `My Plugin` as `my_plugin`.
fn id_of(name: &str) -> String {
    let words = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty());
    words
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join("_")
}

/// The header of a `.js` plugin as the text of a `plugin.toml`.
pub fn header_to_toml(source: &str) -> Result<String, String> {
    use toml::Value;
    let comment = first_comment(source)
        .ok_or("the file must start with a comment that names the plugin: /** @name ... */")?;
    let mut table = toml::Table::new();
    for (tag, text) in tags(&comment)? {
        let text = text.trim();
        if TEXT.contains(&tag.as_str()) {
            if table.insert(tag.clone(), Value::from(text)).is_some() {
                return Err(format!("@{tag} is there twice"));
            }
        } else if let Some((_, key)) = LISTS.iter().find(|(t, _)| *t == tag) {
            let list = table
                .entry(*key)
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(list) = list {
                list.extend(items(&tag, text).into_iter().map(Value::from));
            }
        } else if let Some((_, key)) = TABLES.iter().find(|(t, _)| *t == tag) {
            let wrong = |why: &str| {
                format!("@{tag} {text}: {why} (write it as `@{tag} name = {{ label = \"...\" }}`)")
            };
            let one: toml::Table = toml::from_str(text).map_err(|e| wrong(e.message()))?;
            let mut one = one.into_iter();
            let (Some((name, Value::Table(mut fields))), None) = (one.next(), one.next()) else {
                return Err(wrong("not one table"));
            };
            fields.insert((*key).to_string(), Value::from(name));
            let list = table.entry(tag).or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(list) = list {
                list.push(Value::Table(fields));
            }
        } else if tag == "api" {
            let api: i64 = text
                .parse()
                .map_err(|_| format!("@api {text}: not a number"))?;
            table.insert(tag, Value::from(api));
        }
    }
    let name = table
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
        .ok_or("the header has no @name")?
        .to_string();
    if !table.contains_key("id") {
        let id = id_of(&name);
        if !id.starts_with(|c: char| c.is_ascii_lowercase()) {
            return Err(format!(
                "no id can be made of the name {name:?}: add one, like `@id my_plugin`"
            ));
        }
        table.insert("id".into(), Value::from(id));
    }
    for (key, default) in [("version", Value::from("0.1.0")), ("api", Value::from(1))] {
        table.entry(key).or_insert(default);
    }
    toml::to_string(&table).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------------------------
// The engine
// ---------------------------------------------------------------------------------------------

include!(concat!(env!("OUT_DIR"), "/js_engine.rs"));

/// How many events too big for a `.js` plugin are logged; the rest are left out silently.
pub(crate) const MAX_LOGGED_BIG: u32 = 20;

/// Whether an event with `payload` fits into a `.js` plugin that may use `memory` bytes: the engine
/// holds it as the value tree, as JavaScript objects and, when it was changed, as a second tree.
///
/// This decides only what is handed over. The memory limit itself stays the guard for everything:
/// a plugin that holds much of its own is still stopped by it.
pub(crate) fn fits(payload: &Val, memory: usize) -> bool {
    // A quarter is left for the engine, the plugin and what the estimate gets wrong.
    let budget = memory / 4 * 3;
    let mut used = 0;
    add_cost(payload, &mut used, budget);
    used <= budget
}

/// Adds the bytes `val` takes in the guest, measured on frames of one kind of value each (a change
/// of the event included; `big_frames_are_left_out` in `tests/js.rs` holds them against the engine).
fn add_cost(val: &Val, used: &mut usize, budget: usize) {
    if *used > budget {
        return;
    }
    *used += match val {
        Val::Null | Val::Bool(_) | Val::Int(-0x7fff_ffff..=0x7fff_ffff) | Val::Float(_) => 140,
        Val::Int(_) | Val::Big(_) => 170,
        Val::Str(s) | Val::Atom(s) => 160 + 6 * s.len(),
        Val::Bin(b) | Val::Charlist(b) => 160 + 6 * b.len(),
        Val::List(_) | Val::Tuple(_) => 270,
        Val::Map(pairs) if pairs.is_empty() => 270,
        Val::Map(pairs) => 570 + 90 * pairs.len(),
    };
    match val {
        Val::List(items) | Val::Tuple(items) => {
            for v in items {
                add_cost(v, used, budget);
            }
        }
        Val::Map(pairs) => {
            for (k, v) in pairs {
                add_cost(k, used, budget);
                add_cost(v, used, budget);
            }
        }
        _ => {}
    }
}

/// The component that runs `.js` plugins, compiled at its first use and shared by all of them.
///
/// Compiling takes seconds, so the caller that must not wait asks [`Engine::is_ready`] first and
/// compiles on a thread of its own.
#[derive(Default)]
pub(crate) struct Engine {
    /// Instead of the one this build carries (tests).
    wasm: OnceLock<Vec<u8>>,
    /// Where the compiled engine is kept between starts.
    #[cfg(windows)]
    cache: OnceLock<std::path::PathBuf>,
    component: OnceLock<Result<Component, String>>,
}

impl Engine {
    pub(crate) fn set_wasm(&self, wasm: Vec<u8>) {
        let _ = self.wasm.set(wasm);
    }

    #[cfg(windows)]
    pub(crate) fn set_cache(&self, engine: &wasmtime::Engine, dir: std::path::PathBuf) {
        if self.cache.set(dir.clone()).is_ok() && dir.is_dir() {
            // Without unpacking the engine: this runs at every start.
            let current = match (self.wasm.get(), BUNDLED) {
                (Some(w), _) => cache::name(engine, &cache::hash(w)),
                (None, Some(packed)) => cache::name(engine, &packed[..32]),
                (None, None) => String::new(),
            };
            cache::remove_others(&dir, &current);
        }
    }

    /// Whether [`Engine::component`] answers at once.
    pub(crate) fn is_ready(&self) -> bool {
        self.component.get().is_some()
    }

    /// The compiled engine. The first call compiles it; one that comes meanwhile waits for it.
    pub(crate) fn component(&self, engine: &wasmtime::Engine) -> Result<Component, String> {
        self.component.get_or_init(|| self.load(engine)).clone()
    }

    fn wasm(&self) -> Result<Cow<'_, [u8]>, String> {
        match (self.wasm.get(), BUNDLED) {
            (Some(w), _) => Ok(w.into()),
            (None, Some(packed)) => zstd::decode_all(&packed[32..])
                .map(Cow::from)
                .map_err(|e| e.to_string()),
            (None, None) => Err("this build of PhoeCord cannot run .js plugins".into()),
        }
    }

    fn load(&self, engine: &wasmtime::Engine) -> Result<Component, String> {
        let wasm = self.wasm()?;
        #[cfg(windows)]
        if let Some(dir) = self.cache.get() {
            return cache::load(engine, &wasm, dir);
        }
        compile(engine, &wasm)
    }
}

fn compile(engine: &wasmtime::Engine, wasm: &[u8]) -> Result<Component, String> {
    Component::new(engine, wasm).map_err(|e| format!("{e:#}"))
}

/// The compiled engine on disk, on Windows only.
///
/// wasmtime runs the file's bytes as native code, so nobody may be able to write it who could not
/// already replace PhoeCord. That holds on Windows, where both the program and the data folder
/// belong to the user. On Linux the program is root's, and on macOS the user may have given
/// PhoeCord.app rights over other apps' files that a forged file would then run with: there the
/// engine is compiled in memory at each start, and this module is not even built.
#[cfg(windows)]
mod cache {
    use sha2::{Digest, Sha256};
    use std::hash::{Hash, Hasher};
    use std::path::Path;
    use std::time::Duration;
    use wasmtime::component::Component;

    const PREFIX: &str = "js-engine-";

    /// The file for this engine component, wasmtime version, target and compiler settings (the
    /// last three are what wasmtime's own hash is made of).
    /// `wasm`: the component's [`hash`].
    pub(super) fn name(engine: &wasmtime::Engine, wasm: &[u8]) -> String {
        let mut h = std::hash::DefaultHasher::new();
        engine.precompile_compatibility_hash().hash(&mut h);
        let wasm: String = wasm[..8].iter().map(|b| format!("{b:02x}")).collect();
        format!("{PREFIX}{wasm}-{:016x}.bin", h.finish())
    }

    pub(super) fn hash(wasm: &[u8]) -> [u8; 32] {
        Sha256::digest(wasm).into()
    }

    /// From the file in `dir` if it is whole and ours, else compiled and written there.
    pub(super) fn load(
        engine: &wasmtime::Engine,
        wasm: &[u8],
        dir: &Path,
    ) -> Result<Component, String> {
        let name = name(engine, &hash(wasm));
        if let Some(c) = read(engine, dir, &name) {
            return Ok(c);
        }
        let component = super::compile(engine, wasm)?;
        // Without a file the next start only takes longer.
        let _ = write(&component, dir, &name);
        remove_others(dir, &name);
        Ok(component)
    }

    /// What a file starts with: the SHA-256 of its name and its body, so neither a damaged file
    /// nor one renamed from another version is taken.
    fn sum(name: &str, body: &[u8]) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(name);
        h.update(body);
        h.finalize().into()
    }

    fn read(engine: &wasmtime::Engine, dir: &Path, name: &str) -> Option<Component> {
        let bytes = std::fs::read(dir.join(name)).ok()?;
        let (head, body) = bytes.split_at_checked(32)?;
        if sum(name, body)[..] != *head {
            return None;
        }
        // SAFETY: the bytes must be an unchanged result of `Component::serialize`. Only `write`
        // makes this file, and the sum rules out a torn, damaged or renamed one. It is no
        // signature: whoever can write to the data folder can forge it. On Windows, the only
        // system this is built for, that is the user account PhoeCord itself is installed under
        // (per user, in `%LOCALAPPDATA%`; portable: one folder for both), which can replace
        // PhoeCord's own files as well. Plugins cannot write here (`append_data` stays in
        // `plugins/<id>/`). wasmtime checks its version, the target and the settings once more.
        unsafe { Component::deserialize(engine, body) }.ok()
    }

    /// Whole or not at all: written under another name, then renamed over the old file.
    fn write(component: &Component, dir: &Path, name: &str) -> Result<(), String> {
        let body = component.serialize().map_err(|e| e.to_string())?;
        let mut bytes = sum(name, &body).to_vec();
        bytes.extend(body);
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        // Another process may be writing the same file: each has its own temporary name.
        let part = dir.join(format!("{name}.{}.tmp", std::process::id()));
        std::fs::write(&part, bytes)
            .and_then(|()| std::fs::rename(&part, dir.join(name)))
            .map_err(|e| {
                let _ = std::fs::remove_file(&part);
                e.to_string()
            })
    }

    /// Remove the engines of other versions and temporary files left behind.
    pub(super) fn remove_others(dir: &Path, name: &str) {
        for file in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let found = file.file_name().to_string_lossy().into_owned();
            // Another process may be at its own temporary file right now.
            let in_use = found.ends_with(".tmp")
                && file
                    .metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|t| t.elapsed().unwrap_or_default() < Duration::from_secs(600));
            if found.starts_with(PREFIX) && found != name && !in_use {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const A: &[u8] = b"(component)";
        const B: &[u8] = b"(component (core module))";

        fn engine(epochs: bool) -> wasmtime::Engine {
            let mut config = wasmtime::Config::new();
            config.wasm_component_model(true);
            config.epoch_interruption(epochs);
            wasmtime::Engine::new(&config).unwrap()
        }

        fn files(dir: &Path) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(dir)
                .unwrap()
                .map(|f| f.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }

        #[test]
        fn a_file_is_for_one_engine_and_one_compiler_and_the_others_go() {
            let dir =
                std::env::temp_dir().join(format!("phoecord-js-cache-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let e = engine(true);
            assert_ne!(name(&e, &hash(A)), name(&e, &hash(B)));
            assert_ne!(name(&e, &hash(A)), name(&engine(false), &hash(A)));
            assert_eq!(name(&e, &hash(A)), name(&engine(true), &hash(A)));

            std::fs::write(dir.join("js-engine-old.bin"), "x").unwrap();
            std::fs::write(dir.join("js-engine-new.bin.1.tmp"), "being written").unwrap();
            std::fs::write(dir.join("other"), "not ours").unwrap();
            load(&e, A, &dir).unwrap();
            assert!(read(&e, &dir, &name(&e, &hash(A))).is_some());
            let mut left = vec![
                name(&e, &hash(A)),
                "js-engine-new.bin.1.tmp".into(),
                "other".into(),
            ];
            left.sort();
            assert_eq!(files(&dir), left);

            // The file of another engine under this one's name, and half a file.
            std::fs::copy(dir.join(name(&e, &hash(A))), dir.join(name(&e, &hash(B)))).unwrap();
            assert!(read(&e, &dir, &name(&e, &hash(B))).is_none());
            let whole = std::fs::read(dir.join(name(&e, &hash(A)))).unwrap();
            for n in [0, 20, 32, whole.len() / 2, whole.len() - 1] {
                std::fs::write(dir.join(name(&e, &hash(A))), &whole[..n]).unwrap();
                assert!(read(&e, &dir, &name(&e, &hash(A))).is_none(), "{n} bytes");
            }
            load(&e, A, &dir).unwrap();
            assert!(read(&e, &dir, &name(&e, &hash(A))).is_some(), "made again");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::PackageManifest;
    use phoecord_core::{EventKind, SettingKind, Val};

    fn parse(source: &str) -> Result<PackageManifest, String> {
        PackageManifest::parse(&header_to_toml(source)?)
    }

    #[test]
    fn a_header_on_one_line() {
        let p =
            parse("/** @name Hello You  @events MESSAGE_CREATE  @rights kv */\nexport default {}")
                .unwrap();
        assert_eq!(p.manifest.id, "hello_you");
        assert_eq!(p.manifest.name, "Hello You");
        assert_eq!(p.manifest.version, "0.1.0");
        assert_eq!(p.rights, ["kv"]);
        let create = EventKind::Dispatch {
            name: "MESSAGE_CREATE",
        };
        assert!(p.events.matches(&create));
        assert!(!p.events.matches(&EventKind::Dispatch { name: "READY" }));
    }

    #[test]
    fn a_full_header() {
        let p = parse(
            "\u{feff}// @ts-check
/**
 * Free text above the tags is skipped.
 * @id my_plugin
 * @name Мой плагин
 * @version 1.2.0
 * @description Says hello,
 *   twice (mail me@example.com)
 * @author Aigerim, Some One
 * @license MIT
 * @events MESSAGE_*, rest_request:POST /channels/{id}/messages ui:menu_action
 * @events send:3
 * @rights kv, fetch
 * @fetch api.example.com
 * @setting mode = { kind = \"choice\", default = \"a\", options = [\"a\", \"b\"], label = \"Mode\" }
 * @setting on = { kind = \"bool\", default = true, label = \"On\" }
 * @menu copy = { label = \"Copy it\", icon = \"Copy\" }
 */",
        )
        .unwrap();
        let m = &p.manifest;
        assert_eq!(
            (m.id.as_str(), m.name.as_str()),
            ("my_plugin", "Мой плагин")
        );
        assert_eq!(m.description, "Says hello, twice (mail me@example.com)");
        assert_eq!(m.authors, ["Aigerim", "Some One"]);
        assert_eq!(m.fetch, ["api.example.com"]);
        assert_eq!(p.rights, ["kv", "fetch"]);
        assert!(p.events.matches(&EventKind::Send { op: 3 }));
        assert!(p.events.matches(&EventKind::Ui {
            name: "menu_action"
        }));
        assert!(p.events.matches(&EventKind::RestRequest {
            method: "POST",
            route: "/channels/1/messages"
        }));
        assert_eq!(m.settings.len(), 2);
        assert_eq!(m.settings[0].default, Val::Str("a".into()));
        assert_eq!(m.settings[1].kind, SettingKind::Bool);
        assert_eq!(m.menu[0].id, "copy");
    }

    #[test]
    fn wrong_headers_say_what_is_wrong() {
        for (source, why) in [
            ("export default {}", "must start with a comment"),
            ("/** no tags */", "no @name"),
            ("/** @name Привет */", "@id my_plugin"),
            ("/**\n * @name A\n * @right kv\n */", "unknown tag @right"),
            ("/** @name A @name B */", "@name is there twice"),
            ("/** @name A @setting mode bool */", "@setting mode bool"),
            ("/** @name A @setting a = 1 */", "not one table"),
            ("/** @name A @events message:* */", "unknown event kind"),
            ("/** @name A @api 9 */", "API v9"),
        ] {
            let e = parse(source).err().unwrap_or_default();
            assert!(e.contains(why), "{source}: {e}");
        }
    }
}
