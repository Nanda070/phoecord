# Posting kit: "Modding a stripped Rust binary"

Texts for posting the article `modding-discord-phoenix.md` (English) and `modding-discord-phoenix.ru.md` (Russian, Habr). Nothing here has been posted. Each site's rules change; re-read them right before posting.

Links used everywhere:

- Repo: https://github.com/Nanda070/phoecord
- Site: https://phoecord.dev
- Article: wherever it is published first (dev.to or the repo's `docs/blog/`); HN and lobste.rs prefer the canonical article or the repo.

---

## Hacker News (Show HN)

**Title** (62 chars):

> Show HN: PhoeCord – Plugins for Discord's new Rust/GPUI client

**URL:** the repo, https://github.com/Nanda070/phoecord (Show HN is for things people can try; the article goes in the first comment).

**First comment, from the author:**

> Discord's new desktop client, Phoenix, is native Rust on GPUI with no JavaScript, so Vencord-style patching does not apply. PhoeCord does it in two layers: a local MITM proxy with a per-install CA name-constrained to Discord's domains, where most plugins rewrite REST and Gateway traffic, and an in-process loader that finds functions in the stripped binary with structural locators (string literals, call-graph shape, type names) instead of byte signatures, so most hooks survive client updates. Third-party plugins are sandboxed WASM components, and updates are minisign-verified. The write-up, including the crashes we caused on the way, is here: <article link>. Client mods break Discord's Terms, so use at your own risk; happy to answer questions about the RE side.

**Rules, briefly:**

- Show HN must be something people can run or try now; no landing pages or sign-up walls. The repo and downloads qualify.
- The author should be in the thread and answer comments, especially in the first hours. No asking anyone for upvotes or comments (vote rings get posts killed).
- Post on a weekday, about 8-10 am US Eastern.
- Title: no hype words, no "the best", no all-caps; HN edits titles that editorialize.

---

## r/rust

**Title:**

> PhoeCord: hooking a stripped Rust/GPUI binary (Discord Phoenix) with structural locators instead of byte signatures

**Body:**

> Discord's new desktop client, Project Phoenix, is native Rust drawn with GPUI (Zed's UI framework). We have been building an open source mod for it, PhoeCord, and wrote up how it works from the Rust side:
>
> - locating functions in a stripped Rust binary from what the source forces into it: string literals, `type_name::<T>()` strings, panic locations, `TypeId`s and call-graph shape, with an index that decodes every function once (iced-x86 / arm64);
> - finding any GPUI view's render from its type name through the cached-view helper's closures;
> - building `Rc<dyn Fn>` click listeners from outside: our own `RcBox` with a pinned strong count and a hand-written `dyn Fn` vtable;
> - a 13-argument builder wrapped by an 11-word detour, which crashed Discord, and how the locator now measures arity so it cannot happen again;
> - `unsafe` confined to one crate, panic breakers on every hook, and WASM plugins on wasmtime with a WIT contract.
>
> Article: <article link>
> Code (GPL-3.0, SDK and WIT are MIT): https://github.com/Nanda070/phoecord
>
> Modifying the Discord client is against Discord's Terms of Service; that is the user's call. Feedback on the detour and layout tricks especially welcome.

**Rules, briefly:** set the project flair (🛠️ project). r/rust is fine with posts about your own project when they are about Rust, but expects the author to stay in the comments and answer; posts that only advertise get removed. Keep the Rust angle in front, not the Discord features.

---

## r/ReverseEngineering

**Title:**

> Structural locators for a stripped Rust binary: hooking Discord's native GPUI client across builds

**Body** (the subreddit is link-first; submit the article link, then add this as a comment):

> We mod Discord Phoenix, a native Rust/GPUI client with no symbols and layouts that move every build. Byte signatures died on every update, so most targets are now found by locators written against what the source forces into the binary: string literals, Rust type names and panic locations, `TypeId` loads, unique-caller chains in the call graph, and instruction semantics (for example "reads its 13th argument from the stack"). Each step must match exactly once or it is a miss with a reason, and a miss disables one feature, not the client. The post also covers relocating GPUI's `dyn Fn` vtables, reading the client's structures through `ReadProcessMemory` on our own process so a wrong offset is a refused read, and rustc's field reordering in `bytes::Bytes`. No addresses or dumps in the post; the locator code is in the repo: https://github.com/Nanda070/phoecord

**Rules, briefly:** technical content only, link posts preferred; no low-effort or "how do I crack" posts. Self-authored work is fine when it is a real technical write-up. Be ready to answer detail questions in the comments.

---

## lobste.rs

**Title:**

> Modding a stripped Rust binary: how PhoeCord adds plugins to Discord Phoenix

**Tags:** `rust`, `reversing`, `show` (if submitting the repo itself, `show` is required; with the article URL, `rust` + `reversing` alone are fine)

**Rules, briefly:** tick "I am the author of the story at this URL". Lobsters frowns on accounts whose activity is mostly self-promotion (a common rule of thumb: well under a quarter of your submissions and comments about your own work), so post from an account that also takes part otherwise. Accounts are invite-only.

---

## dev.to

**Tags** (max 4): `rust`, `reverseengineering`, `discord`, `opensource`

The English article already has dev.to front matter (title, description, tags). Set `canonical_url` if it is published elsewhere first.

**Rules, briefly:** own projects are fine in a real technical article; dev.to's guidelines ask to disclose that you build the project (the article's "we" does that).

---

## Habr (Russian version)

**Title:**

> Как мы моддим Discord, написанный на Rust: PhoeCord и клиент Phoenix

**Hubs** (up to 5): Rust, Реверс-инжиниринг, Open source, Системное программирование, Ненормальное программирование

**Rules, briefly:** the article must be technical and stand on its own; links to your own project inside such an article are fine, but pure advertising is moved or hidden. Mark the post type correctly (an original article, not a translation: the Russian text is written separately). Answer comments; on Habr the first hour of comments shapes the karma of the post. Best time is a weekday morning, Moscow time.
