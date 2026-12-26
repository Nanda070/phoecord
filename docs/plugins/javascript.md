# Plugins in one JavaScript file

A plugin can be one plain `.js` file: no Node.js, no build step, no `plugin.toml`. PhoeCord carries a small JavaScript engine and runs the file in the same sandbox as every other package.

It works on Windows, Linux and macOS, in every PhoeCord build made with the engine, which the released ones after 1.6.3 are. An older PhoeCord says that the file is not a PhoeCord plugin. On Android no plugin packages run yet, neither `.js` nor WASM: PhoeCord writes their names to its log and leaves them out.

Back to the [index](README.md).

```js
/**
 * @name Hello
 * @description Counts the letters of new messages
 * @events MESSAGE_CREATE
 */
export default {
    onEvent(event, host) {
        host.log(event.payload.content.length);
    },
};
```

Install it like any package: pick the file in "Add plugin", or `phoecord install hello.js`, or `phoecord install https://.../hello.js` (a link that ends in `.js`). The [catalog](publishing.md) takes such a link too. PhoeCord shows the events and rights the header asks for, and after your yes keeps the file as `plugins/<id>/plugin.js`. Edit that file and save: PhoeCord reloads it at once. A complete example is [`examples/hello-plugin-js`](../../examples/hello-plugin-js/plugin.js).

## The header

The first comment of the file says what `plugin.toml` says for other packages, with the same names and checks:

| Tag | `plugin.toml` | Notes |
|:---|:---|:---|
| `@name` | `name` | required |
| `@id` | `id` | default: the name in `snake_case`. Set it if you may rename the plugin: settings and `kv` belong to the id |
| `@version` | `version` | default `0.1.0` |
| `@description`, `@vencord` | the same | the description may go on over several lines |
| `@author` | `authors` | commas between names, or several tags |
| `@events` | `events` | commas or spaces. `MESSAGE_CREATE` is short for `dispatch:MESSAGE_CREATE`; the other [filters](events.md) are written in full: `rest_request:POST /channels/{id}/messages` |
| `@rights` | `rights` | the nine [rights](rights.md), none by default |
| `@fetch` | `fetch` | outside hosts, with the `fetch` right |
| `@layers`, `@api` | the same | default `network` and `1` |
| `@setting` | `[[setting]]` | `@setting shout = { kind = "bool", default = false, label = "Shout" }`, on one line. The label may be plain text: one file has no translations |
| `@menu` | `[[menu]]` | `@menu copy = { label = "Copy it" }`; add `ui:menu_action` to `@events` |

- Write `{id}` where `plugin.toml` has `*` between slashes: `*/` would end the comment.
- An unknown tag at the start of a line is an error, so a misspelled `@right` is not silently a plugin without rights.
- A folder with a `plugin.toml` is a WASM package; a `plugin.js` in it is ignored.

## Events

`onEvent(event, host)` gets one object. `event.payload` is always the data:

| `event.type` | Other fields | `event.payload` |
|:---|:---|:---|
| `dispatch` | `name` | `d` of the gateway frame: for `MESSAGE_CREATE` the message |
| `send` | `op` | `d` of the frame the client sends |
| `rest_request` | `method`, `route` | the request body, or `null` |
| `rest_response` | `method`, `route`, `status` | the answer's body |
| `ui` | `name` | the fields of the [UI event](events.md) |

What it returns decides what happens:

| Return | Meaning |
|:---|:---|
| nothing | not interested, nothing changed |
| `event` | the payload was changed: edit `event.payload` and return the event. An edit without the `return` does nothing |
| `{ drop: true }` | swallow the event |
| `{ reply: { status, body } }` | answer a REST request without Discord |
| `{ changed: true, extra: [frame] }` | also emit whole gateway frames after this dispatch |

`onEvent` may be `async`. Host calls answer at once, so nothing really waits; a promise nobody resolves is an error.

## Values

Payloads are ordinary objects, arrays, strings and numbers.

- **Ids keep every digit.** An id is a string where Discord sends JSON. The desktop client's gateway sends numbers, and one above 2^53 arrives as a `BigInt`. `String(id)` and `` `${id}` `` are right for both; compare ids as `String(a) === String(b)`. Every `host` call takes either form, and `JSON.stringify` writes a `BigInt` as a string.
- What you do not change goes back exactly as it came, also the types JavaScript cannot tell apart.
- Bytes are a `Uint8Array`.

## The `host` object

The functions of [`wit/phoecord.wit`](../../wit/phoecord.wit) in camelCase: `log`, `setting`, `kvGet`, `kvSet`, `selfId`, `notify`, `emitSend`, `emitDispatch`, `guildEmojis`, `channelGuild`, `rest(method, route, body)`, `restFiles(method, route, payload, files)`, `pluginEnabled`, `setPluginEnabled`, `appendData`, `t`, `schedule(ms, tag)`, `cancelSchedule`, `requestQuery`, `nowMs`. `fetch(url, { method, headers, body })` returns `{ status, body, text, headers, bytes }` directly. A missing value is `undefined`; a refused call throws. Use them inside `onEvent`, not while the file loads.

## What is not there

- Files, sockets, `import`, `setTimeout`, `console`, the DOM: only what `host` gives.
- A time zone: `Date.now()` and `new Date()` give the computer's clock (`host.nowMs()` is the same number), and the local time of a `Date` is UTC.
- `Intl`. `Math.random()` works and is not secure.

## The first seconds

The engine is compiled for the computer it runs on, which takes about 3 seconds. This happens beside everything else and only when a `.js` plugin is switched on: Discord, PhoeCord and the other plugins do not wait. **Until it is done `.js` plugins get no events**, and what they missed is not given to them later.

- On Windows the compiled engine is kept in PhoeCord's data folder (`cache/`, about 16 MB), so this happens once per PhoeCord version; later starts take about 20 ms.
- On Linux and macOS it happens at each start. [`docs/ARCHITECTURE.md`](../ARCHITECTURE.md) says why nothing is kept there.

Installing a `.js` plugin tries it out first, so the first install can take as long; PhoeCord says that it is checking.

## Limits

The same as for [every package](rights.md): 50 ms per event is a strike and three in a minute stop the plugin, 1 s stops it at once, 32 MB of memory. The engine's own objects count, so an event of more than about 1 MB of JSON is not given to a `.js` plugin at all: it passes unchanged, the plugin keeps running, and the log has the line `READY is too big for a .js plugin and was not given to it` (the first 20 times). `READY` is that big for an account in many servers, so do not build on it.

An exception does not stop a plugin: it is logged with its line and the event passes unchanged. After 20 errors the rest are not logged. A file with a syntax error is not loaded, and the log says the line; when you edit a running plugin, the old version keeps running.

## Building

The released builds are made with the engine and `package.yml` stops when it is missing. A build of your own has it only when you ask for it:

```sh
cd crates/phoecord-plugin-runtime/js-engine
cargo build --release --target wasm32-wasip2 --locked
```

Then build PhoeCord with `PHOECORD_JS_ENGINE` set to the full path of `target/wasm32-wasip2/release/phoecord_js_engine.wasm`.
