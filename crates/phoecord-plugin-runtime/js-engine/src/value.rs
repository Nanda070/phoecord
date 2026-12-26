//! Value trees and JavaScript values.
//!
//! | tree | JavaScript |
//! |:---|:---|
//! | `int`, `big` | a number up to 2^53, above it a `BigInt` (an id never loses digits) |
//! | `string`, `atom`, `charlist` | a string |
//! | `list`, `tuple` | an array |
//! | `bin` | a `Uint8Array` |
//! | `map` | an object |
//!
//! JavaScript cannot tell an atom from a string or `1.0` from `1`, and Discord's client can. So a
//! changed payload is written next to the original one: a value that still reads the same keeps the
//! node it came from.

use crate::phoecord::plugin::types::{Node, Tree};
use boa_engine::object::JsObject;
use boa_engine::object::builtins::{JsArray, JsUint8Array};
use boa_engine::property::PropertyKey;
use boa_engine::{
    Context, JsBigInt, JsError, JsNativeError, JsResult, JsString, JsValue, JsVariant, js_string,
};

/// The host refuses deeper trees than 256.
const MAX_DEPTH: usize = 200;
/// 2^53 - 1, `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE: i128 = (1 << 53) - 1;

pub fn error(text: &str) -> JsError {
    JsNativeError::error().with_message(text.to_string()).into()
}

fn big(hi: i64, lo: u64) -> i128 {
    (i128::from(hi) << 64) | i128::from(lo)
}

fn integer(n: i128) -> JsValue {
    if n.abs() <= MAX_SAFE {
        match i32::try_from(n) {
            Ok(n) => n.into(),
            Err(_) => (n as f64).into(),
        }
    } else {
        match i64::try_from(n) {
            Ok(n) => JsBigInt::from(n).into(),
            Err(_) => JsBigInt::from_string(&n.to_string())
                .unwrap_or_else(JsBigInt::zero)
                .into(),
        }
    }
}

fn charlist(bytes: &[u8]) -> String {
    bytes.iter().map(|b| char::from(*b)).collect()
}

/// A map key as the property name a plugin sees.
fn key_text(node: &Node) -> String {
    match node {
        Node::String(s) | Node::Atom(s) => s.clone(),
        Node::Int(n) => n.to_string(),
        Node::Big((hi, lo)) => big(*hi, *lo).to_string(),
        Node::Bin(b) => String::from_utf8_lossy(b).into_owned(),
        Node::Charlist(b) => charlist(b),
        other => format!("{other:?}"),
    }
}

/// The value of `key` in the map at `at`.
pub fn field(tree: &Tree, at: u32, key: &str) -> Option<u32> {
    match tree.nodes.get(at as usize)? {
        Node::Map(pairs) => pairs
            .iter()
            .find(|(k, _)| {
                tree.nodes
                    .get(*k as usize)
                    .is_some_and(|k| key_text(k) == key)
            })
            .map(|(_, v)| *v),
        _ => None,
    }
}

pub fn to_js(tree: &Tree, at: u32, context: &mut Context) -> JsResult<JsValue> {
    Ok(match &tree.nodes[at as usize] {
        Node::Null => JsValue::null(),
        Node::Bool(b) => (*b).into(),
        Node::Int(n) => integer(i128::from(*n)),
        Node::Big((hi, lo)) => integer(big(*hi, *lo)),
        Node::Float(f) => (*f).into(),
        Node::String(s) | Node::Atom(s) => js_string!(s.as_str()).into(),
        Node::Charlist(b) => js_string!(charlist(b).as_str()).into(),
        Node::Bin(b) => JsUint8Array::from_iter(b.iter().copied(), context)?.into(),
        Node::List(items) | Node::Tuple(items) => {
            let items = items
                .iter()
                .map(|i| to_js(tree, *i, context))
                .collect::<JsResult<Vec<_>>>()?;
            JsArray::from_iter(items, context).into()
        }
        Node::Map(pairs) => {
            let object = JsObject::with_object_proto(context.intrinsics());
            for (k, v) in pairs {
                let v = to_js(tree, *v, context)?;
                let k = js_string!(key_text(&tree.nodes[*k as usize]).as_str());
                object.create_data_property_or_throw(k, v, context)?;
            }
            object.into()
        }
    })
}

/// Copies the subtree at `at` to the end of `out`.
fn copy(tree: &Tree, at: u32, out: &mut Vec<Node>) -> u32 {
    let here = out.len() as u32;
    out.push(Node::Null);
    let node = match &tree.nodes[at as usize] {
        Node::List(items) => Node::List(items.iter().map(|i| copy(tree, *i, out)).collect()),
        Node::Tuple(items) => Node::Tuple(items.iter().map(|i| copy(tree, *i, out)).collect()),
        Node::Map(pairs) => Node::Map(
            pairs
                .iter()
                .map(|(k, v)| (copy(tree, *k, out), copy(tree, *v, out)))
                .collect(),
        ),
        plain => plain.clone(),
    };
    out[here as usize] = node;
    here
}

/// Where a value came from: the original tree and its place in it.
type Origin<'a> = Option<(&'a Tree, u32)>;

fn origin<'a>(from: Origin<'a>) -> Option<&'a Node> {
    from.and_then(|(tree, at)| tree.nodes.get(at as usize))
}

struct Writer<'c> {
    out: Vec<Node>,
    context: &'c mut Context,
}

impl Writer<'_> {
    fn write(&mut self, v: &JsValue, from: Origin, depth: usize) -> JsResult<u32> {
        if depth > MAX_DEPTH {
            return Err(error("the value is nested too deeply (or contains itself)"));
        }
        let here = self.out.len() as u32;
        self.out.push(Node::Null);
        let node = match v.variant() {
            JsVariant::Null | JsVariant::Undefined => Node::Null,
            JsVariant::Boolean(b) => Node::Bool(b),
            JsVariant::Integer32(n) => number(f64::from(n), origin(from)),
            JsVariant::Float64(n) => number(n, origin(from)),
            JsVariant::BigInt(n) => {
                let n: i128 = n
                    .to_string()
                    .parse()
                    .map_err(|_| error("a BigInt is too large to send"))?;
                match (i64::try_from(n), origin(from)) {
                    (Ok(n), Some(Node::Big(_))) => Node::Big((n >> 63, n as u64)),
                    (Ok(n), _) => Node::Int(n),
                    (Err(_), _) => Node::Big(((n >> 64) as i64, n as u64)),
                }
            }
            JsVariant::String(s) => text(&s, origin(from)),
            JsVariant::Symbol(_) => return Err(error("a Symbol cannot be sent")),
            JsVariant::Object(o) => self.object(&o, from, depth)?,
        };
        self.out[here as usize] = node;
        Ok(here)
    }

    fn object(&mut self, o: &JsObject, from: Origin, depth: usize) -> JsResult<Node> {
        if o.is_callable() {
            return Err(error("a function cannot be sent"));
        }
        if let Ok(bytes) = JsUint8Array::from_object(o.clone()) {
            return Ok(Node::Bin(bytes.iter(self.context).collect()));
        }
        if o.is_array() {
            let old: &[u32] = match origin(from) {
                Some(Node::List(items) | Node::Tuple(items)) => items,
                _ => &[],
            };
            let array = JsArray::from_object(o.clone())?;
            let len = array.length(self.context)?;
            let mut items = Vec::new();
            for i in 0..len {
                let v = array.at(i as i64, self.context)?;
                let from = from.and_then(|(t, _)| Some((t, *old.get(i as usize)?)));
                items.push(self.write(&v, from, depth + 1)?);
            }
            return Ok(match origin(from) {
                Some(Node::Tuple(_)) => Node::Tuple(items),
                _ => Node::List(items),
            });
        }
        let old: &[(u32, u32)] = match origin(from) {
            Some(Node::Map(pairs)) => pairs,
            _ => &[],
        };
        let key_of = |pair: usize| {
            let (tree, _) = from?;
            tree.nodes.get(old.get(pair)?.0 as usize)
        };
        let atoms = matches!(key_of(0), Some(Node::Atom(_)));
        let mut pairs = Vec::new();
        for (i, key) in o.own_property_keys(self.context)?.into_iter().enumerate() {
            let name = match &key {
                PropertyKey::String(s) => s.to_std_string_lossy(),
                PropertyKey::Index(n) => n.get().to_string(),
                PropertyKey::Symbol(_) => continue,
            };
            let v = o.get(key, self.context)?;
            if v.is_undefined() {
                continue;
            }
            // The keys of an unchanged object come back in the same order.
            let is = |pair: &usize| key_of(*pair).is_some_and(|k| key_text(k) == name);
            let found = Some(i).filter(is).or_else(|| (0..old.len()).find(is));
            let key = match found.and_then(key_of) {
                Some(k) => k.clone(),
                None if atoms => Node::Atom(name),
                None => Node::String(name),
            };
            let from = from.and_then(|(tree, _)| Some((tree, old[found?].1)));
            let k = self.out.len() as u32;
            self.out.push(key);
            pairs.push((k, self.write(&v, from, depth + 1)?));
        }
        Ok(Node::Map(pairs))
    }
}

fn number(n: f64, old: Option<&Node>) -> Node {
    if let Some(Node::Float(f)) = old
        && (*f == n || n.fract() == 0.0)
    {
        return Node::Float(n);
    }
    if !n.is_finite() {
        // As `JSON.stringify` does.
        Node::Null
    } else if n.fract() == 0.0 && n.abs() <= MAX_SAFE as f64 {
        match old {
            Some(Node::Big(_)) => Node::Big(((n as i64) >> 63, n as i64 as u64)),
            _ => Node::Int(n as i64),
        }
    } else {
        Node::Float(n)
    }
}

fn text(s: &JsString, old: Option<&Node>) -> Node {
    let s = s.to_std_string_lossy();
    match old {
        Some(Node::Atom(a)) if *a == s => Node::Atom(s),
        Some(Node::Charlist(b)) if charlist(b) == s => Node::Charlist(b.clone()),
        _ => Node::String(s),
    }
}

/// `v` as a tree; what reads the same as at `from` keeps its type.
pub fn to_tree(v: &JsValue, from: Origin, context: &mut Context) -> JsResult<Tree> {
    let mut w = Writer {
        out: Vec::new(),
        context,
    };
    w.write(v, from, 0)?;
    Ok(Tree { nodes: w.out })
}

/// The map `tree` with the value at `place` (one of its fields) replaced by `v`.
pub fn to_tree_inside(
    tree: &Tree,
    place: u32,
    v: &JsValue,
    context: &mut Context,
) -> JsResult<Tree> {
    let Node::Map(pairs) = &tree.nodes[0] else {
        return Err(error("the frame is not a map"));
    };
    let mut w = Writer {
        out: vec![Node::Null],
        context,
    };
    let mut new = Vec::with_capacity(pairs.len());
    for (key, old) in pairs {
        let key = copy(tree, *key, &mut w.out);
        let value = if *old == place {
            w.write(v, Some((tree, place)), 1)?
        } else {
            copy(tree, *old, &mut w.out)
        };
        new.push((key, value));
    }
    w.out[0] = Node::Map(new);
    Ok(Tree { nodes: w.out })
}

/// `undefined` is no tree at all; `null` is a tree.
pub fn to_optional_tree(v: &JsValue, context: &mut Context) -> JsResult<Option<Tree>> {
    if v.is_undefined() {
        return Ok(None);
    }
    to_tree(v, None, context).map(Some)
}

/// The items of an array.
pub fn list(v: &JsValue, context: &mut Context) -> JsResult<Vec<JsValue>> {
    let array = v
        .as_object()
        .filter(|o| o.is_array())
        .ok_or_else(|| error("expected an array"))?;
    let array = JsArray::from_object(array)?;
    (0..array.length(context)?)
        .map(|i| array.at(i as i64, context))
        .collect()
}
