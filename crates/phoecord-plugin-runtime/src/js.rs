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

use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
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

/// The component that runs `.js` plugins, compiled at its first use and shared by all of them.
#[derive(Default)]
pub(crate) struct Engine {
    /// Instead of the one this build carries (tests).
    wasm: OnceLock<Vec<u8>>,
    /// Where the compiled engine is kept between starts.
    cache: OnceLock<PathBuf>,
    component: OnceLock<Result<Component, String>>,
}

impl Engine {
    pub(crate) fn set_wasm(&self, wasm: Vec<u8>) {
        let _ = self.wasm.set(wasm);
    }

    pub(crate) fn set_cache(&self, dir: PathBuf) {
        let _ = self.cache.set(dir);
    }

    pub(crate) fn component(&self, engine: &wasmtime::Engine) -> Result<Component, String> {
        self.component.get_or_init(|| self.load(engine)).clone()
    }

    fn load(&self, engine: &wasmtime::Engine) -> Result<Component, String> {
        let wasm: Cow<[u8]> = match (self.wasm.get(), BUNDLED) {
            (Some(w), _) => w.into(),
            (None, Some(packed)) => zstd::decode_all(packed).map_err(|e| e.to_string())?.into(),
            (None, None) => return Err("this build of PhoeCord cannot run .js plugins".into()),
        };
        let file = self
            .cache
            .get()
            .map(|dir| (dir.as_path(), cache_name(engine, &wasm)));
        if let Some((dir, name)) = &file
            && let Some(c) = read_cached(engine, &dir.join(name))
        {
            return Ok(c);
        }
        let component = Component::new(engine, &wasm).map_err(|e| format!("{e:#}"))?;
        if let Some((dir, name)) = &file {
            // Without a cache the next start only takes longer.
            let _ = write_cached(&component, dir, name);
        }
        Ok(component)
    }
}

const CACHE_PREFIX: &str = "js-engine-";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// One name per engine component, wasmtime version, compiler settings and processor.
fn cache_name(engine: &wasmtime::Engine, wasm: &[u8]) -> String {
    let mut h = std::hash::DefaultHasher::new();
    engine.precompile_compatibility_hash().hash(&mut h);
    let wasm = Sha256::digest(wasm);
    format!("{CACHE_PREFIX}{}-{:016x}.bin", hex(&wasm[..8]), h.finish())
}

/// A cached engine: the SHA-256 of what follows, then wasmtime's serialized component.
fn read_cached(engine: &wasmtime::Engine, file: &Path) -> Option<Component> {
    let bytes = std::fs::read(file).ok()?;
    let (sum, body) = bytes.split_at_checked(32)?;
    if Sha256::digest(body)[..] != *sum {
        return None;
    }
    // SAFETY: `deserialize` runs the bytes as native code, so they must be an unchanged result of
    // `Component::serialize`. Only `write_cached` writes this file, and the sum above rules out a
    // torn or damaged one. It is no signature: whoever can write to PhoeCord's data folder could
    // forge both, but the same user account can replace PhoeCord itself. Plugins cannot write
    // there (`append_data` stays in `plugins/<id>/`). wasmtime checks its own version and the
    // compiler settings.
    unsafe { Component::deserialize(engine, body) }.ok()
}

fn write_cached(component: &Component, dir: &Path, name: &str) -> Result<(), String> {
    let body = component.serialize().map_err(|e| e.to_string())?;
    let mut bytes = Sha256::digest(&body).to_vec();
    bytes.extend(body);
    let io = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(dir).map_err(io)?;
    // The engines of earlier versions are of no use any more.
    for old in std::fs::read_dir(dir).map_err(io)?.flatten() {
        if old.file_name().to_string_lossy().starts_with(CACHE_PREFIX) {
            let _ = std::fs::remove_file(old.path());
        }
    }
    // Another process may be writing the same file: each has its own temporary name.
    let part = dir.join(format!("{name}.{}.tmp", std::process::id()));
    std::fs::write(&part, bytes).map_err(io)?;
    std::fs::rename(&part, dir.join(name)).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        e.to_string()
    })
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
