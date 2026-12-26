//! Runs one plugin written as a plain `.js` file.
//!
//! PhoeCord gives the source through `source.get`, this component runs it with Boa and translates
//! between the Plugin API's value trees and JavaScript values. It is a plugin like any other for the
//! host: the same WIT world, sandbox, rights and limits.

mod host_object;
mod value;

#[allow(clippy::too_many_arguments)] // the generated code
mod bindings {
    wit_bindgen::generate!({
        path: ["../../../wit", "wit"],
        world: "phoecord:js-engine/engine",
        generate_all,
        pub_export_macro: true,
    });
}
use bindings::{Guest, export, phoecord};

use crate::phoecord::plugin::types::Node;
use boa_engine::builtins::promise::PromiseState;
use boa_engine::context::ContextBuilder;
use boa_engine::context::time::{Clock, JsInstant};
use boa_engine::module::MapModuleLoader;
use boa_engine::object::{JsObject, ObjectInitializer};
use boa_engine::property::Attribute;
use boa_engine::{Context, JsError, JsResult, JsValue, Module, Source, js_string};
use phoecord::js_engine::source;
use phoecord::plugin::host;
use phoecord::plugin::types::{Event, EventKind, Manifest, Outcome, Reply, Tree, Verdict};
use std::cell::RefCell;
use std::rc::Rc;

/// Errors of a plugin logged in one session; the rest are dropped, so a plugin that fails on every
/// event does not fill the log.
const MAX_LOGGED_ERRORS: u32 = 20;

/// `JSON.stringify` refuses a `BigInt`; an id above 2^53 is one. Discord writes six digits after a
/// second's dot, and Boa's `Date` reads only three, where browsers read any number.
const PRELUDE: &str = r#"
Object.defineProperty(BigInt.prototype, "toJSON", { value() { return this.toString() } });
{
    const Plain = Date, parse = Date.parse;
    const cut = (v) => typeof v === "string" ? v.replace(/(\.\d{3})\d+/, "$1") : v;
    Plain.parse = (text) => parse(cut(String(text)));
    globalThis.Date = new Proxy(Plain, {
        construct: (target, args, self) =>
            Reflect.construct(target, args.length === 1 ? [cut(args[0])] : args, self),
    });
    Plain.prototype.constructor = globalThis.Date;
}
"#;

/// `Date` over the host's clock. There is no other source of time in the sandbox.
struct HostClock;

impl Clock for HostClock {
    fn now(&self) -> JsInstant {
        let ms = host::now_ms();
        JsInstant::new(ms / 1000, (ms % 1000) as u32 * 1_000_000)
    }

    fn system_time_millis(&self) -> i64 {
        host::now_ms() as i64
    }
}

struct Plugin {
    context: Context,
    /// The default export, `this` of `onEvent`.
    this: JsValue,
    on_event: JsObject,
    host: JsObject,
    errors: u32,
}

thread_local! {
    static PLUGIN: RefCell<Option<Plugin>> = const { RefCell::new(None) };
}

impl Plugin {
    fn start(text: &str) -> Result<Plugin, String> {
        let mut context = ContextBuilder::new()
            .clock(Rc::new(HostClock))
            .module_loader(Rc::new(MapModuleLoader::new()))
            .build()
            .map_err(|e| e.to_string())?;
        host_object::set_random(&mut context).map_err(|e| e.to_string())?;
        context
            .eval(Source::from_bytes(PRELUDE))
            .map_err(|e| e.to_string())?;

        let source = Source::from_reader(text.as_bytes(), Some("plugin.js".as_ref()));
        let module = Module::parse(source, None, &mut context).map_err(|e| e.to_string())?;
        let done = module.load_link_evaluate(&mut context);
        settle(done.state(), &mut context, || done.state()).map_err(|e| e.to_string())?;

        let export = module
            .namespace(&mut context)
            .get(js_string!("default"), &mut context)
            .map_err(|e| e.to_string())?;
        let on_event = match export.as_object() {
            Some(o) if o.is_callable() => Some(o),
            Some(o) => o
                .get(js_string!("onEvent"), &mut context)
                .map_err(|e| e.to_string())?
                .as_callable(),
            None => None,
        }
        .ok_or(
            "no onEvent: the file must have `export default { onEvent(event, host) { ... } }`",
        )?;
        let host = host_object::build(&mut context);
        Ok(Plugin {
            context,
            this: export,
            on_event,
            host,
            errors: 0,
        })
    }

    fn handle(&mut self, event: &Event) -> JsResult<Outcome> {
        let context = &mut self.context;
        host_object::stir(event);
        let (js_event, tree) = js_event(event, context)?;
        let answer = self.on_event.call(
            &self.this,
            &[js_event.clone().into(), self.host.clone().into()],
            context,
        )?;
        // An `async onEvent` is done once its jobs have run: every host call answers at once.
        let answer = match answer.as_promise() {
            Some(p) => settle(p.state(), context, || p.state())?,
            None => answer,
        };
        outcome(answer, &js_event, tree, context)
    }
}

/// The value of a promise after its jobs have run.
fn settle(
    first: PromiseState,
    context: &mut Context,
    state: impl Fn() -> PromiseState,
) -> JsResult<JsValue> {
    let state = match first {
        PromiseState::Pending => {
            context.run_jobs()?;
            state()
        }
        s => s,
    };
    match state {
        PromiseState::Fulfilled(v) => Ok(v),
        PromiseState::Rejected(e) => Err(JsError::from_opaque(e)),
        PromiseState::Pending => Err(value::error(
            "it waits for a promise that nothing will resolve (there are no timers: use host.schedule)",
        )),
    }
}

/// The payload of an event: the tree, and where in it the part shown to the plugin starts. Of a
/// gateway frame (`{op, t, s, d}`) that is `d`.
struct Payload<'a> {
    tree: Option<&'a Tree>,
    frame: bool,
}

impl Payload<'_> {
    fn shown(&self) -> Option<u32> {
        let tree = self.tree?;
        if self.frame {
            value::field(tree, 0, "d")
        } else {
            Some(0)
        }
    }
}

fn js_event<'a>(event: &'a Event, context: &mut Context) -> JsResult<(JsObject, Payload<'a>)> {
    let text = |s: &str| JsValue::from(js_string!(s));
    let (kind, fields, payload) = match event {
        Event::RestRequest(r) => (
            "rest_request",
            vec![("method", text(&r.method)), ("route", text(&r.route))],
            Payload {
                tree: r.body.as_ref(),
                frame: false,
            },
        ),
        Event::RestResponse(r) => (
            "rest_response",
            vec![
                ("method", text(&r.method)),
                ("route", text(&r.route)),
                ("status", r.status.into()),
            ],
            Payload {
                tree: Some(&r.body),
                frame: false,
            },
        ),
        Event::Dispatch(d) => (
            "dispatch",
            vec![("name", text(&d.name))],
            Payload {
                tree: Some(&d.payload),
                frame: true,
            },
        ),
        Event::Send(s) => (
            "send",
            vec![("op", JsValue::new(s.op as f64))],
            Payload {
                tree: Some(&s.payload),
                frame: true,
            },
        ),
        Event::Ui(u) => (
            "ui",
            vec![("name", text(&u.name))],
            Payload {
                tree: Some(&u.payload),
                frame: false,
            },
        ),
    };
    let shown = match (payload.tree, payload.shown()) {
        (Some(tree), Some(at)) => value::to_js(tree, at, context)?,
        _ => JsValue::null(),
    };
    let mut object = ObjectInitializer::new(context);
    object.property(js_string!("type"), js_string!(kind), Attribute::all());
    for (key, v) in fields {
        object.property(js_string!(key), v, Attribute::all());
    }
    object.property(js_string!("payload"), shown, Attribute::all());
    Ok((object.build(), payload))
}

fn pass() -> Outcome {
    Outcome {
        verdict: Verdict::Pass,
        payload: None,
        extra: Vec::new(),
    }
}

/// Whether the payload takes more than about a megabyte while a plugin has it.
fn is_big(event: &Event) -> bool {
    let tree = match event {
        Event::RestRequest(e) => e.body.as_ref(),
        Event::RestResponse(e) => Some(&e.body),
        Event::Dispatch(e) => Some(&e.payload),
        Event::Send(e) => Some(&e.payload),
        Event::Ui(e) => Some(&e.payload),
    };
    let text = |n: &Node| match n {
        Node::String(s) | Node::Atom(s) => s.len(),
        Node::Bin(b) | Node::Charlist(b) => b.len(),
        _ => 0,
    };
    tree.is_some_and(|t| t.nodes.len() > 4000 || t.nodes.iter().map(text).sum::<usize>() > 1 << 18)
}

/// What `onEvent` returned: nothing, the event itself (changed), or `{ drop, reply, changed,
/// extra }`.
fn outcome(
    answer: JsValue,
    event: &JsObject,
    payload: Payload,
    context: &mut Context,
) -> JsResult<Outcome> {
    if answer.is_null_or_undefined() {
        return Ok(pass());
    }
    let wrong = || {
        value::error(
            "onEvent must return nothing, the event (it was changed), or { drop: true }, { reply: { status, body } } or { changed: true, extra: [...] }",
        )
    };
    let answer = answer.as_object().ok_or_else(wrong)?;
    let mut out = pass();
    let mut changed = JsObject::equals(&answer, event);
    if !changed {
        let keys = answer.own_property_keys(context)?;
        if keys.is_empty() {
            return Err(wrong());
        }
        for key in keys {
            let name = key.to_string();
            let v = answer.get(key, context)?;
            match name.as_str() {
                "drop" if v.to_boolean() => out.verdict = Verdict::Drop,
                "changed" => changed = v.to_boolean(),
                "drop" => {}
                "reply" => {
                    let reply = v.as_object().ok_or_else(wrong)?;
                    let status = reply.get(js_string!("status"), context)?;
                    let body = reply.get(js_string!("body"), context)?;
                    out.verdict = Verdict::Reply(Reply {
                        status: if status.is_undefined() {
                            200
                        } else {
                            status.to_uint16(context)?
                        },
                        body: value::to_optional_tree(&body, context)?,
                    });
                }
                "extra" => {
                    for frame in value::list(&v, context)? {
                        out.extra.push(value::to_tree(&frame, None, context)?);
                    }
                }
                _ => return Err(wrong()),
            }
        }
    }
    if changed {
        let new = event.get(js_string!("payload"), context)?;
        out.payload = Some(match (payload.tree, payload.shown()) {
            (Some(tree), Some(at)) if payload.frame => {
                value::to_tree_inside(tree, at, &new, context)?
            }
            (Some(tree), _) if payload.frame => {
                return Err(value::error(&format!(
                    "this frame has no payload to change ({} values)",
                    tree.nodes.len()
                )));
            }
            (old, _) => value::to_tree(&new, old.map(|t| (t, 0)), context)?,
        });
        if matches!(out.verdict, Verdict::Pass) {
            out.verdict = Verdict::Changed;
        }
    }
    Ok(out)
}

struct Engine;

impl Guest for Engine {
    /// Runs the source. The answer itself is not read: a package's header says what it is.
    fn manifest() -> Manifest {
        match Plugin::start(&source::get()) {
            Ok(p) => PLUGIN.with(|slot| *slot.borrow_mut() = Some(p)),
            Err(why) if why.contains("Module could not be found") => {
                source::refuse("a plugin is one file: it cannot import others");
            }
            Err(why) => source::refuse(&why.replace(" (native)", "")),
        }
        Manifest {
            id: "js_plugin".into(),
            name: String::new(),
            version: String::new(),
            description: String::new(),
            authors: Vec::new(),
            vencord: None,
            layers: Vec::new(),
            api: 1,
        }
    }

    fn wants(_: EventKind) -> bool {
        true
    }

    fn on_event(event: Event) -> Outcome {
        PLUGIN.with(|slot| {
            let mut slot = slot.borrow_mut();
            let Some(plugin) = slot.as_mut() else {
                return pass();
            };
            let answer = plugin.handle(&event).unwrap_or_else(|e| {
                plugin.errors += 1;
                if plugin.errors <= MAX_LOGGED_ERRORS {
                    host::log(&format!("error in onEvent: {e}"));
                }
                if plugin.errors == MAX_LOGGED_ERRORS {
                    host::log("further errors of this plugin are not logged");
                }
                pass()
            });
            // The collector counts objects, not the text in them, and would let a second big
            // event come before the first one's memory is free.
            if is_big(&event) {
                boa_engine::gc::force_collect();
            }
            answer
        })
    }
}

export!(Engine with_types_in bindings);
