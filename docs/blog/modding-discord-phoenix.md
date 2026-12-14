---
title: "Modding a stripped Rust binary: how PhoeCord adds plugins to Discord Phoenix"
description: Discord's new desktop client is native Rust on GPUI, with no JavaScript to patch. Here is how we hook it anyway, and keep the hooks alive across updates.
tags: rust, reverseengineering, discord, opensource
---

# Modding a stripped Rust binary: how PhoeCord adds plugins to Discord Phoenix

Discord is moving its desktop client off Electron. The new client, Project Phoenix, is native Rust drawn with GPUI, the UI framework from the Zed editor, and it is available today through an early-access switch in Discord's settings. For people who use client mods this changes everything. Vencord, BetterDiscord and their relatives work by patching the JavaScript of the web client: the code arrives as text, you find a function with a regex and rewrite it. Phoenix has no JavaScript. It is one compiled, stripped executable whose struct layouts, inlining and function order change from build to build.

We have been building PhoeCord, an open source mod for Phoenix (and, for its network part, for today's Electron client too). This post is about how it works: what we hook, how we find functions in a binary with no symbols without tying ourselves to one build, and which things went wrong on the way.

## Two layers, one rule

The design follows one rule: **everything that can be done with data is done on the network; we go into the client process only for what is visible on screen.**

| Layer | What it touches | Breaks on a Discord update |
|:---|:---|:---|
| Network | REST API and the Gateway websocket | Almost never: the protocol is public and versioned |
| UI | The client's own code: menus, settings, message rows | Possibly on every build, so it is built to fail one feature at a time |

Most plugins (blocking analytics, logging deleted messages, cleaning tracking parameters from links, local slash commands) only need to see and rewrite JSON. They live in the network layer and keep working when Discord ships a new build. The UI layer is the fragile part, and most of the engineering went into making it fail small.

## Layer 1: a local MITM proxy with a constrained CA

The network layer is a local proxy on `127.0.0.1`. Phoenix honours `--proxy-server` and the system certificate store, so `phoecord launch` starts the client with that flag and no hook is needed for it. The proxy accepts `CONNECT host:443` from loopback only. For hosts on a short intercept list (`discord.com`, `*.discord.com`, `discordapp.com`, `gateway*.discord.gg`) it terminates TLS with a certificate from a local CA and opens its own verified TLS connection upstream. Everything else is copied byte for byte without decryption.

A MITM CA in the user's trust store is a serious thing to ask for, so ours is narrow. Every install generates its own CA, and the certificate carries an X.509 name constraint so it can only sign for Discord's domains:

```rust
/// The only names the CA can ever sign for (subdomains included).
pub const CONSTRAINED_TO: &[&str] = &["discord.com", "discordapp.com", "discord.gg"];
pub const CA_NAME: &str = "PhoeCord local CA (this computer only)";
```

The key never leaves the machine, and a TLS stack that honours name constraints refuses anything it signs for another site.

REST bodies are decoded only if an active plugin asked for that route. The Gateway is more interesting. Discord negotiates the encoding (`json` or `etf`) and compression (`zlib-stream` or `zstd-stream`) in the URL query, and the compression is a stream: each frame depends on the context of the previous ones. So every frame is decompressed, decoded into a common value type, run through the plugin chain and re-encoded. Once any frame has been changed, everything after it is compressed with PhoeCord's own context, so the client always sees one valid stream. When no plugin wants Gateway events, frames pass through without decoding.

This layer works on Windows, Linux and macOS, for both the Electron client and Phoenix. On macOS it is all we have for now: Discord's Phoenix there keeps the hardened runtime, which ignores `DYLD_INSERT_LIBRARIES`, so nothing is loaded into the process.

On Windows Phoenix there is a second transport: the same plugin chain runs inside the client, fed by detours on Phoenix's own HTTP `send`, its response `poll`, the Gateway frame inflater and the outgoing frame path. The launcher decides per launch: every network entry point found means in-process, any one missing means the whole launch uses the proxy. Plugins do not know which transport they run behind.

## Layer 2: getting code into a Rust process

The loader is a Rust `cdylib`. On Windows it builds as a proxy `version.dll`: every export forwards to the real DLL, which it loads from `System32` by full path, and `DllMain` does nothing but start a worker thread (heavy work under the loader lock is asking for a deadlock). For the Electron client, DLL sideloading is enough: Windows looks in the application folder first.

Phoenix was different. A `version.dll` placed next to its executable is simply not loaded; a live check showed it resolving the copy in `System32`. So for Phoenix the launcher does the injection itself: `CreateProcess` with the process suspended, `QueueUserAPC` to run `LoadLibraryW` on the target's own main thread, then `ResumeThread`. Nothing is copied into Discord's folder.

On Linux the same loader is an `LD_PRELOAD` library whose constructor acts only in the main `discord-phoenix` process, with a detour engine of our own (iced-x86 relocates the prologue; other threads are parked by a real-time signal while the `jmp` is written).

## Finding functions without symbols or fixed signatures

The classic way to find a function in a closed binary is an AOB (array of bytes) signature: a byte pattern with wildcards for addresses. We started there, and the loader still has an AOB scanner that only accepts a unique match. The problem is that a Rust binary rebuilt with a few changes reshuffles registers, inlining and layout, and signatures die by the dozen.

So most targets are now found by **structural locators** (`crates/phoecord-sigs`). The idea: write each locator against things the *source code* forces into the binary, not against the bytes one compiler run produced. Those things include:

- **string literals**: UI labels, element ids, `format!` templates;
- **panic locations and type names**: Rust embeds `type_name::<T>()` strings and file paths for panics, and GPUI embeds many of them;
- **the call graph**: "the one caller of the one function that loads this string";
- **instruction patterns** checked semantically, for example "reads its argument from this stack slot";
- **`TypeId`s**, which GPUI's entities and globals carry and compare.

An `Index` decodes every function once, on all cores, and keeps sorted tables of calls and address loads, so each question is a binary search, on x86-64 and arm64 alike. Here is a real locator, lightly trimmed: the builder of the profile's roles section, where a plugin adds a button next to a user's roles.

```rust
pub fn roles_section(ix: &Index<'_>) -> Found<usize> {
    let func = ix.literal(b"Collapse Roles").one("profile roles")?;
    let start = if matches!(ix.isa, Isa::X86_64 { .. }) && func.size() < SPLIT_TOGGLE {
        split_builder(&func)?
    } else {
        func.start
    };
    let builder = ix.func(start)?;
    match crate::locate::stack_arity(ix, &builder) {
        Some(args) if args > VIEW_WRAP_ARGS => Err(format!(
            "the roles builder at {start:#x} takes {args} arguments, more than the {VIEW_WRAP_ARGS} \
             the view wrap passes on"
        )),
        _ => Ok(start),
    }
}
```

It finds the one function that loads the string `"Collapse Roles"`. On newer builds the compiler split the toggle into its own function, so a second route walks the call graph: the toggle's one caller, then that caller's one caller. Every step demands exactly one match (`one(...)`). Two candidates is a miss with a message, never a guess. The last check, the argument count, is there because of a crash; more on that below.

A locator returns `Found<T>`, which is just `Result<T, String>`. Results are cached per build, keyed by a hash of the client's code section together with a hash of the locators' own sources, so a fixed locator re-runs on old builds automatically. `phoecord sigs <exe>` runs every locator on a binary on disk, and a daily CI job runs it against Discord's newest build on each channel and opens an issue listing the misses. On the most recent Canary, 114 of 118 locators found their target.

This is not finished. About 80 AOB entries and a few per-build layout tables are still needed, and some chains rest on a single anchor string. When Discord removed one string a chain depended on, we learned to give each chain a second route, so one lost anchor costs one locator instead of a subtree.

### One locator for every view

One structural locator replaced a whole family of signatures. GPUI renders cached views through a generic helper that takes the view's render closure as a `&mut dyn FnMut(&mut Window, &mut App) -> AnyElement`. The same generic code passes `type_name::<T>()` to the placeholder GPUI draws in its other branch. So for any view type we can find the code that names it, follow the closures it builds, and keep the one whose `call_mut` updates the entity and hands its output to `into_any_element`. That gives us the render of the member row, the profile, the chat input and so on, from the view's type name alone, on builds we have never seen.

## Wrapping a render, and the 13-argument crash

With a view's render located, the loader puts an inline detour on it and runs PhoeCord's callbacks before and after the client's own render. Since a render's arguments do not say which view it is, there is one generic entry per slot. In this version the entry took and forwarded sixteen integer arguments:

```rust
pub const WORDS: usize = 16;
const _: () = assert!(WORDS == phoecord_sigs::locate::profile_roles::VIEW_WRAP_ARGS);

unsafe extern "C-unwind" fn entry<const SLOT: usize>(
    out: usize, state: usize, a2: usize, a3: usize, /* ... */ a15: usize,
) -> usize {
    // ... run the `before` callbacks under a panic guard ...
    let ret = unsafe { original(out, state, a2, a3, /* ... */ a15) };
    // ... run the `after` callbacks ...
    ret
}
```

It used to be eleven. In 1.0.5, Discord crashed whenever a profile opened. The roles section builder on Stable takes 13 arguments, with the window and the app context as the last two. Our detour passed on only 11, so the builder read two words of the detour's own stack frame as its window and context, and GPUI died in `Window::current_view` with `0xc000041d`.

The fix has two parts. The wrap now forwards 16 words to every target. That is safe on the Windows x64 and System V conventions because the extra words are the caller's own stack frame: always mapped, only read, and ignored by a target that takes fewer. And the locator now measures the target's arity, from the highest incoming stack slot it reads, and refuses any target that reads more than the wrap passes on. A compile-time assert ties the two constants together. The next build that grows an argument will turn the feature off with a log line instead of crashing.

## Building GPUI elements from outside

Drawing things means producing GPUI elements the client will lay out, paint and click. We do not link GPUI. We call the client's own builder functions (located structurally) and write into the structures they return, at offsets the locators decode from the code that uses them.

Click handlers are the interesting part. A GPUI listener is an `Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>`: two words, a pointer to an `RcBox` and a vtable. The client will clone and drop that `Rc` as it pleases, and free it with its own allocator when the count reaches zero. So we build the box in our own memory with a strong count the client can never bring to zero, and point it at a vtable whose call slots are our functions:

```rust
/// A Rust `dyn Fn` vtable: no drop glue, size, alignment, `call_once`, `call_mut`, `call`.
#[repr(C)]
struct VTable {
    drop_in_place: usize,
    size: usize,
    align: usize,
    call_once: CallFn,
    call_mut: CallFn,
    call: CallFn,
}

/// The `RcBox` behind a callback: both counts, then the closure's data (the key).
#[repr(C)]
struct RcBox {
    strong: usize,
    weak: usize,
    key: usize,
}
```

The "closure" captures a single key that tells our handler which entry was clicked. Boxes are leaked on purpose, one per key, and the call catches any panic before it can unwind into the client's click dispatch. The `dyn` vtable layout is not a stable Rust ABI, so this is checked against each running build.

Context menus work the same way. The message menu is rebuilt on every frame while it is open. Each entry is a record in a `Vec` with a `SharedString` label and an `Rc<dyn Fn>` handler. We detour the helper that appends a record, and right after a native anchor entry we append copies of that record with PhoeCord's label, id and handler. A click becomes a `MenuAction` event for the plugin that declared the entry.

## Reading the client's memory without trusting it

Hooks receive raw pointers into structures whose layout we inferred, and a wrong offset must cost one refused read, not a crash. So the code that reads requests out of Phoenix's HTTP transport never dereferences a pointer: it goes through a `Memory` trait backed by `ReadProcessMemory` on our own process, which fails cleanly on an unmapped page (tests use plain byte buffers). Every field is checked before it is trusted: URL length against capacity, the method against known encodings, a vtable pointer inside the client image.

That paid off early. `bytes::Bytes` declares its fields as `ptr, len, data, vtable`, but rustc reorders them, and in Phoenix the order was vtable, pointer, length, data. With the declared order every request body came out opaque. Because the reader checks that the vtable word points into the client image before trusting the rest, the wrong guess showed up as "opaque body", not as garbage handed to plugins.

## Things that failed

Not everything has a happy ending, and the changelog keeps them:

- **ComposerSelect** sent copies of the user's key-down events and wrote what it thought meant "no typed character". On Stable that value was `u64::MAX`, so the client freed a string that was never there. The copies now keep the client's own value, read at start from the key-down's destructor; a build laid out differently leaves the plugin off.
- **CharacterCounter** read the message draft through the composer's input handler and crashed Discord on Windows. It shipped disabled for a release with a log line, and came back reading the draft from memory only.
- **PlainFolderIcon** crashed Discord at start on the 2.0 builds. It stays off there, and `loader.log` says so.
- **Double-click to reply** ran the client's reply command and crashed on Stable. It stays off until we read that call properly.
- Phoenix's Gateway event registry turned out to have no fixed address: it is a tree built per instance at run time. We hook the frame inflater instead, where each event is still JSON.

## Failing small

Each of these rules exists because of an incident:

- **`unsafe` lives only in the loader crate**, with a `// SAFETY:` comment on every block. That is a project rule enforced in review. The proxy, the plugin runtime and the locators have none; the locators only read slices they are handed.
- **One place decides what runs.** `phoecord_loader::plan` takes the locator results and turns each miss into one disabled feature or entry point. An unknown build gets the network layer with no UI.
- **Every hook entry runs under a breaker.** A panic is caught, logged as `hook <name>: panic: ...; hook disabled`, the hook switches itself off for the rest of the run, and the caller gets the original behaviour. A malformed input falls back for that one call without disabling anything.
- **A panic guard cannot undo a bad memory write.** That is why writes go only to structures the client hands us, at offsets read from the build's own code, and why a locator refuses an ambiguous match.

## The Plugin API

Plugins see one small contract, the same on both transports:

- `wants(&EventKind) -> bool` is a cheap filter, so nothing is decoded that nobody asked for;
- `on_event(host, event) -> Verdict`, where the event is a REST request or response, a Gateway dispatch or send, or a UI event such as a menu click;
- `Verdict` is `Pass`, `Changed`, `Drop` or `Reply { status, body }`. The first `Drop` or `Reply` stops the chain, which is how blocking analytics is a few lines: answer `204` locally.

The `Host` gives plugins settings, a key-value store, notifications, translated strings, timers, sending frames, and `rest` (Discord's API as the user's own session, rate-limited per plugin, with credentials never handed to the plugin). API v1 is frozen; additions only.

Built-in plugins are native Rust. Third-party plugins are WebAssembly components on wasmtime, with the contract written once in WIT, so they can be written in Rust, TypeScript (via componentize-js) or anything else that targets the component model. A package is `plugin.toml` plus `plugin.wasm`; rights such as `rest`, `fetch` or `kv` are declared in the manifest, none by default, and there are no WASI files or sockets. Each event has a 50 ms soft limit (three strikes in a minute disable the plugin), a 1 s hard ceiling enforced by epoch interruption, and a memory limit. Packages hot-reload, and a broken new version leaves the old one running. Overhead is about 26 µs per event per plugin on a `MESSAGE_CREATE`.

Plugin names and settings match Vencord's, so settings import one to one, and some plugins are ported from other open source mods. There are 60+ today.

## Updates you can verify

A mod that injects code into a chat client must not become a way to ship code to its users. PhoeCord updates itself at most once an hour from the repository's GitHub releases, and only installs a release if:

1. the release's `SHA256SUMS` carries a minisign signature that verifies with a public key compiled into the running build;
2. the signature's trusted comment names exactly that release (`phoecord <version>`), so an old signed file cannot be replayed under a new tag;
3. the downloaded file's hash is listed and matches.

The signing key is not in GitHub, so a compromised GitHub account alone cannot ship an update. Updates install at the next start, never in the middle of a session. The binaries themselves are not code-signed yet, so Windows shows a SmartScreen warning on first run. PhoeCord sends no telemetry, and its built-in NoTrack plugin, on by default, blocks Discord's analytics requests.

## A note on Discord's Terms

Client modifications are against Discord's Terms of Service, and Discord may limit, suspend or ban an account that uses one. That is true of PhoeCord as it is of Vencord. Users decide for themselves whether to take that risk.

## Try it, read it, break it

PhoeCord is open source under GPL-3.0-or-later; the plugin SDK and the WIT contract are MIT, so third-party plugins can use any license.

- Code: https://github.com/Nanda070/phoecord
- Site and downloads: https://phoecord.dev

If you know GPUI internals, Rust codegen or how to make inline detours more robust, we would like to hear from you. The best place is an issue on the repository.
