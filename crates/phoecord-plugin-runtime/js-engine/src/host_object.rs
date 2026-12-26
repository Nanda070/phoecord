//! The `host` object of a plugin: `interface host` of `wit/phoecord.wit` in camelCase. A call that
//! fails (no right, a refused host) throws an `Error` with the host's text.

use crate::phoecord::plugin::host;
use crate::phoecord::plugin::types::{Event, FilePart, HostResponse, Node, Tree};
use crate::value::{error, list, to_js, to_optional_tree, to_tree};
use boa_engine::native_function::NativeFunctionPointer;
use boa_engine::object::builtins::JsUint8Array;
use boa_engine::object::{JsObject, ObjectInitializer};
use boa_engine::property::Attribute;
use boa_engine::{Context, JsArgs, JsResult, JsValue, NativeFunction, js_string};
use std::cell::Cell;

fn text(args: &[JsValue], at: usize, context: &mut Context) -> JsResult<String> {
    Ok(args
        .get_or_undefined(at)
        .to_string(context)?
        .to_std_string_lossy())
}

/// An id as a string, a number or a `BigInt`.
fn id(args: &[JsValue], at: usize, context: &mut Context) -> JsResult<u64> {
    let s = text(args, at, context)?;
    s.parse().map_err(|_| error(&format!("{s:?} is not an id")))
}

fn maybe(tree: Option<Tree>, context: &mut Context) -> JsResult<JsValue> {
    match tree {
        Some(t) if !t.nodes.is_empty() => to_js(&t, 0, context),
        _ => Ok(JsValue::undefined()),
    }
}

/// Ids are strings in JavaScript, as Discord's JSON has them.
fn js_id(id: u64) -> JsValue {
    js_string!(id.to_string().as_str()).into()
}

fn done(r: Result<(), String>) -> JsResult<JsValue> {
    r.map(|()| JsValue::undefined()).map_err(|e| error(&e))
}

/// `{ status, body, text, headers, bytes }`.
fn response(r: Result<HostResponse, String>, context: &mut Context) -> JsResult<JsValue> {
    let r = r.map_err(|e| error(&e))?;
    let body = maybe(r.body, context)?;
    let bytes = match r.bytes {
        Some(b) => JsUint8Array::from_iter(b, context)?.into(),
        None => JsValue::undefined(),
    };
    let headers = JsObject::with_object_proto(context.intrinsics());
    for (k, v) in &r.headers {
        let v = js_string!(v.as_str());
        headers.create_data_property_or_throw(js_string!(k.as_str()), v, context)?;
    }
    let text = match r.text {
        Some(t) => js_string!(t.as_str()).into(),
        None => JsValue::undefined(),
    };
    Ok(ObjectInitializer::new(context)
        .property(js_string!("status"), r.status, Attribute::all())
        .property(js_string!("body"), body, Attribute::all())
        .property(js_string!("text"), text, Attribute::all())
        .property(js_string!("headers"), headers, Attribute::all())
        .property(js_string!("bytes"), bytes, Attribute::all())
        .build()
        .into())
}

/// An object's own fields as text pairs (headers, the arguments of a string).
fn pairs(v: &JsValue, context: &mut Context) -> JsResult<Vec<(String, String)>> {
    let Some(o) = v.as_object() else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for key in o.own_property_keys(context)? {
        let v = o.get(key.clone(), context)?.to_string(context)?;
        out.push((key.to_string(), v.to_std_string_lossy()));
    }
    Ok(out)
}

/// `[{ filename, contentType, data }]`; `data` is a `Uint8Array` or a string.
fn files(v: &JsValue, context: &mut Context) -> JsResult<Vec<FilePart>> {
    let mut out = Vec::new();
    for file in list(v, context)? {
        let file = file
            .as_object()
            .ok_or_else(|| error("a file must be an object"))?;
        let mut get = |key: &str| file.get(js_string!(key), context);
        let (name, kind, data) = (get("filename")?, get("contentType")?, get("data")?);
        let bytes = data
            .as_object()
            .and_then(|o| JsUint8Array::from_object(o).ok());
        out.push(FilePart {
            filename: name.to_string(context)?.to_std_string_lossy(),
            content_type: kind.to_string(context)?.to_std_string_lossy(),
            data: match bytes {
                Some(b) => b.iter(context).collect(),
                None => data.to_string(context)?.to_std_string_lossy().into_bytes(),
            },
        });
    }
    Ok(out)
}

const CALLS: &[(&str, usize, NativeFunctionPointer)] = &[
    ("setting", 1, |_, a, c| {
        let key = text(a, 0, c)?;
        maybe(host::setting(&key), c)
    }),
    ("kvGet", 1, |_, a, c| {
        let key = text(a, 0, c)?;
        maybe(host::kv_get(&key).map_err(|e| error(&e))?, c)
    }),
    ("kvSet", 2, |_, a, c| {
        let key = text(a, 0, c)?;
        done(host::kv_set(
            &key,
            &to_tree(a.get_or_undefined(1), None, c)?,
        ))
    }),
    ("selfId", 0, |_, _, _| {
        Ok(host::self_id().map_or(JsValue::undefined(), js_id))
    }),
    ("notify", 2, |_, a, c| {
        done(host::notify(&text(a, 0, c)?, &text(a, 1, c)?))
    }),
    ("log", 1, |_, a, c| {
        let mut line = Vec::new();
        for v in a {
            line.push(match v.as_string() {
                Some(s) => s.to_std_string_lossy(),
                None => v.display().to_string(),
            });
        }
        let _ = c;
        host::log(&line.join(" "));
        Ok(JsValue::undefined())
    }),
    ("emitSend", 2, |_, a, c| {
        let op = a.get_or_undefined(0).to_number(c)? as i64;
        done(host::emit_send(
            op,
            &to_tree(a.get_or_undefined(1), None, c)?,
        ))
    }),
    ("emitDispatch", 1, |_, a, c| {
        done(host::emit_dispatch(&to_tree(
            a.get_or_undefined(0),
            None,
            c,
        )?))
    }),
    ("guildEmojis", 1, |_, a, c| {
        let ids = host::guild_emojis(id(a, 0, c)?).map_err(|e| error(&e))?;
        Ok(boa_engine::object::builtins::JsArray::from_iter(ids.into_iter().map(js_id), c).into())
    }),
    ("channelGuild", 1, |_, a, c| {
        let guild = host::channel_guild(id(a, 0, c)?).map_err(|e| error(&e))?;
        Ok(guild.map_or(JsValue::undefined(), js_id))
    }),
    // host.fetch(url, { method, headers, body })
    ("fetch", 2, |_, a, c| {
        let url = text(a, 0, c)?;
        let (mut method, mut headers, mut body) = ("GET".to_string(), Vec::new(), None);
        if let Some(o) = a.get_or_undefined(1).as_object() {
            let m = o.get(js_string!("method"), c)?;
            if !m.is_undefined() {
                method = m.to_string(c)?.to_std_string_lossy();
            }
            headers = pairs(&o.get(js_string!("headers"), c)?, c)?;
            body = to_optional_tree(&o.get(js_string!("body"), c)?, c)?;
        }
        let r = if headers.is_empty() {
            host::fetch(&method, &url, body.as_ref())
        } else {
            host::fetch_with(&method, &url, &headers, body.as_ref())
        };
        response(r, c)
    }),
    ("rest", 3, |_, a, c| {
        let (method, route) = (text(a, 0, c)?, text(a, 1, c)?);
        let body = to_optional_tree(a.get_or_undefined(2), c)?;
        response(host::rest(&method, &route, body.as_ref()), c)
    }),
    ("restFiles", 4, |_, a, c| {
        let (method, route) = (text(a, 0, c)?, text(a, 1, c)?);
        let payload = to_optional_tree(a.get_or_undefined(2), c)?;
        let files = files(a.get_or_undefined(3), c)?;
        response(
            host::rest_files(&method, &route, payload.as_ref(), &files),
            c,
        )
    }),
    ("pluginEnabled", 1, |_, a, c| {
        let on = host::plugin_enabled(&text(a, 0, c)?).map_err(|e| error(&e))?;
        Ok(on.map_or(JsValue::undefined(), JsValue::from))
    }),
    ("setPluginEnabled", 2, |_, a, c| {
        done(host::set_plugin_enabled(
            &text(a, 0, c)?,
            a.get_or_undefined(1).to_boolean(),
        ))
    }),
    ("appendData", 2, |_, a, c| {
        done(host::append_data(&text(a, 0, c)?, &text(a, 1, c)?))
    }),
    ("t", 2, |_, a, c| {
        let args = pairs(a.get_or_undefined(1), c)?;
        Ok(js_string!(host::t(&text(a, 0, c)?, &args).as_str()).into())
    }),
    ("schedule", 2, |_, a, c| {
        let ms = a.get_or_undefined(0).to_number(c)?;
        done(host::schedule(ms.max(0.0) as u64, &text(a, 1, c)?))
    }),
    ("cancelSchedule", 1, |_, a, c| {
        host::cancel_schedule(&text(a, 0, c)?);
        Ok(JsValue::undefined())
    }),
    ("requestQuery", 0, |_, _, _| {
        Ok(host::request_query().map_or(JsValue::undefined(), |q| js_string!(q.as_str()).into()))
    }),
    ("nowMs", 0, |_, _, _| {
        Ok(JsValue::new(host::now_ms() as f64))
    }),
];

pub fn build(context: &mut Context) -> JsObject {
    let mut o = ObjectInitializer::new(context);
    for (name, length, call) in CALLS {
        o.function(
            NativeFunction::from_fn_ptr(*call),
            js_string!(*name),
            *length,
        );
    }
    o.build()
}

thread_local! {
    /// The state of `Math.random`: never zero.
    static RANDOM: Cell<u64> = const { Cell::new(0x9e37_79b9_7f4a_7c15) };
}

/// Mixes the event and the time into `Math.random`, so it differs from message to message and run to run.
pub fn stir(event: &Event) {
    let tree = match event {
        Event::RestRequest(r) => r.body.as_ref(),
        Event::RestResponse(r) => Some(&r.body),
        Event::Dispatch(d) => Some(&d.payload),
        Event::Send(s) => Some(&s.payload),
        Event::Ui(u) => Some(&u.payload),
    };
    let mut state = RANDOM.get();
    let mut mix = |n: u64| state = (state ^ n).wrapping_mul(0x0100_0000_01b3).rotate_left(23);
    mix(host::now_ms());
    for node in tree.iter().flat_map(|t| t.nodes.iter()).take(256) {
        match node {
            Node::Int(n) => mix(*n as u64),
            Node::String(s) => s.bytes().take(32).for_each(|b| mix(u64::from(b))),
            _ => {}
        }
    }
    RANDOM.set(state | 1);
}

/// `Math.random` over [`RANDOM`] (xorshift64*). The engine's own would ask WASI and end the plugin.
pub fn set_random(context: &mut Context) -> JsResult<()> {
    let random = NativeFunction::from_fn_ptr(|_, _, _| {
        let mut x = RANDOM.get();
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        RANDOM.set(x);
        let bits = x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11;
        Ok((bits as f64 / (1u64 << 53) as f64).into())
    });
    let random = random.to_js_function(context.realm());
    let math = context.global_object().get(js_string!("Math"), context)?;
    if let Some(math) = math.as_object() {
        math.set(js_string!("random"), random, false, context)?;
    }
    Ok(())
}
