# Phase 3: implementation plan

**Goal:** PDSTheme's full functionality inside PhoeCord's setup, credited in the program and on the site.
**Spec:** [`spec.md`](spec.md) · **Ledger:** [`ledger.md`](ledger.md) · **For people:** [`../README.md`](../README.md)

Tasks are grouped by stage. Each has files, steps and "done when". Statuses and owners are in the "Tasks" table of [`README.md`](../README.md), the only place status is tracked. Every task PR also does the living-docs steps from `docs/AGENTS.md`; they are not repeated below.

## Areas

| Area | Owner | Files |
|:---|:---|:---|
| UI: the themes tab, editors, preview | **ken** | `crates/phoecord-installer-gui/src/tabs/` |
| RE: Phoenix drawing what has no token | **ken** | `crates/phoecord-loader/src/hooks/`, `crates/phoecord-loader/src/locators/`, `signatures/` |
| Theme core | **ken** | `crates/phoecord-installer-gui/src/pds/` (theme core module) |
| Saving as a PhoeCord theme, token mapping | **ken** | `crates/phoecord-loader/src/theme/` |
| Credits and licences | **Nanda** | `NOTICE`, `LICENSES/`, `crates/phoecord-installer-gui/src/tabs/settings.rs`, `site/src/lib/credits.ts` |

## Stage 3.1. PDSTheme in the setup

### 3.1.1. Theme core in Rust (ken)

**Files:** a new theme core module in `crates/phoecord-installer-gui/src/` (a crate of its own if the CLI needs it)

- A project model matching PDSTheme's `.pds.json`; read and write it, unknown fields kept.
- Port `pds/cssgen.py` to Rust: the same CSS for the same project.
- Port the 8 presets and the palette randomizer.
- Embed the background image in the CSS as PDSTheme does.
- Ported files carry the PDSTheme / PrikolProvider / MIT header.
- Tests: each preset and a few `.pds.json` fixtures from PDSTheme produce the same CSS as PDSTheme (expected CSS kept as fixtures).

**Done when:** the fixtures pass and a `.pds.json` saved by PDSTheme opens, round-trips and generates the same CSS.

### 3.1.2. The setup's themes tab (ken)

**Files:** `crates/phoecord-installer-gui/src/tabs/` (a new themes tab), `.ftl` files

- A themes tab with the six editors: general, typography, colours, background, shapes, effects.
- A live Discord preview redrawn from the project model of 3.1.1.
- Preset picker, randomizer button, open and save `.pds.json`, custom CSS field, CSS export.
- PDSTheme's UI sounds (`assets/sounds/pdstheme/`, MIT, 3.1.5) at its volumes, with a switch to mute them, as PDSTheme has.
- Strings in English and Russian.

**Done when:** every PDSTheme editor control has a counterpart in the tab, the preview follows every change, and open / save / export work.

### 3.1.3. Saving as a PhoeCord theme (ken)

**Files:** the theme core of 3.1.1, `crates/phoecord-loader/src/theme/`

- Save the project as a PhoeCord theme: the CSS for Electron clients (the `phoecord theme` path) and a `theme.toml` of 2.3.1 tokens for Phoenix.
- A mapping from PDSTheme's values to tokens; values with no token listed as Electron only, shown in the tab.
- Whatever 3.1.4 lands is drawn on Phoenix and drops off the Electron-only list.

**Done when:** a saved theme applies on an Electron client as CSS and on Phoenix through the theme engine, and the tab lists what is Electron only.

### 3.1.4. Phoenix RE for what has no token (ken)

**Files:** `crates/phoecord-loader/src/hooks/`, `crates/phoecord-loader/src/locators/`, `signatures/`

- ken's own RE in his own Ghidra: how Phoenix could draw a background blur, a background image and colours outside the token palette.
- For each item: a hook and its signatures, or a written "cannot" with the reason (in the ledger).
- Phase 2's RE rules apply.

**Done when:** each of blur, background image and colours outside the palette is either drawn on Phoenix from a saved theme or answered "cannot" in the ledger.

### 3.1.5. Credits and licences (Nanda)

**Files:** `NOTICE`, `LICENSES/`, `crates/phoecord-installer-gui/src/tabs/settings.rs`, `site/src/lib/credits.ts`

- PDSTheme's MIT notice in `NOTICE` and its licence text in `LICENSES/`.
- A PDSTheme line in the setup's Credits section, next to the repository link.
- A `THANKS` entry on the site's credits page, English and Russian.
- PDSTheme's UI sounds: ask its author for their licence; ship them only with a known licence, otherwise leave them out. Settled 2026-12-04: they come under PDSTheme's MIT licence (its README carves out only the font), in `crates/phoecord-installer-gui/assets/sounds/pdstheme/`.

**Done when:** the notice, the Credits line and the site entry are in, and the UI sounds are either licensed and shipped or left out with the reason in the ledger.

## Stage 3.2. The plugins after v1.0 (`1.x`)

After v1.0. Every plugin marked `1.x` in `docs/PLUGINS.md`, on Phoenix in-process. Each one is ported from Vencord's source (the plugin's settings and behaviour; names and keys as in Vencord, so `phoecord import-vencord` carries them over), on the surfaces and hooks Phase 2 built (2.3.x, 2.4.9, 2.4.12). A plugin that needs a new surface gets its RE by the task's owner, in their own Ghidra. Live runs on Phoenix are part of each task (Phase 2's after-release rule, 2.5.1, does not carry over).

### 3.2.1. Chat input and messages (owner: not assigned)

**Moved (ruling 2026-12-07):** these plugins are now tasks P.26–P.45 of [`docs/phase-2-plugins/`](../../phase-2-plugins/README.md); the ones with code to port are Phase 2's 2.4.27. The text below is kept for history.

**Plugins:** AddAttachments, BetterGifPicker, BetterUploadButton, CharacterCounter, CopyEmojiMarkdown, CopyFileContents, DontRoundMyTimestamps, GifPaste, GreetStickerPicker, IrcColors, MentionAvatars, NoMaskedUrlPaste, NoMiddleClickPaste, NoServerEmojis, NoTypingAnimation, PreviewMessage, QuickMention, RevealAllSpoilers, StickerPaste, SuperReactionTweaks.

**Where:** the chat input, message rows, reactions, pickers.

**Done when:** each plugin works on Phoenix as in Vencord (or its row in `docs/PLUGINS.md` says what is left out and why), with its settings, strings in English and Russian, tests on stand-ins, and a live run on the current Phoenix build.

### 3.2.2. Media, embeds and links (owner: not assigned)

**Moved (ruling 2026-12-07):** these plugins are now tasks P.46–P.56 of [`docs/phase-2-plugins/`](../../phase-2-plugins/README.md); the ones with code to port are Phase 2's 2.4.27. The text below is kept for history.

**Plugins:** AlwaysAnimate, BetterGifAltText, BetterYouTubeEmbeds, DirectFileDownload, FixSpotifyEmbeds, HideMedia, ImageFilename, ImageLink, OpenInApp, ReplaceGoogleSearch, UnlockedAvatarZoom.

**Where:** pictures, GIFs, embeds, file downloads, links that open elsewhere.

**Done when:** each plugin works on Phoenix as in Vencord (or its row in `docs/PLUGINS.md` says what is left out and why), with its settings, strings in English and Russian, tests on stand-ins, and a live run on the current Phoenix build.

### 3.2.3. Servers, channels, members and friends (owner: not assigned)

**Moved (ruling 2026-12-07):** these plugins are now tasks P.57–P.68 of [`docs/phase-2-plugins/`](../../phase-2-plugins/README.md); the ones with code to port are Phase 2's 2.4.27. The text below is kept for history.

**Plugins:** AlwaysExpandRoles, BetterRoleDot, ColorSighted, JumpToTop, KeepCurrentChannel, MutedServersActivityBadge, NoOnboardingDelay, NoPendingCount, NoSystemBadge, OnePingPerDM, PermissionFreeWill, PlainFolderIcon, ServerListIndicators, SortFriendRequests.

**Where:** the server rail, channel and member lists, roles, permissions, friend requests, notifications.

**Done when:** each plugin works on Phoenix as in Vencord (or its row in `docs/PLUGINS.md` says what is left out and why), with its settings, strings in English and Russian, tests on stand-ins, and a live run on the current Phoenix build.

### 3.2.4. Account, profiles and activities (owner: not assigned)

**Moved (ruling 2026-12-07):** these plugins are now tasks P.69–P.70 of [`docs/phase-2-plugins/`](../../phase-2-plugins/README.md); the ones with code to port are Phase 2's 2.4.27. The text below is kept for history.

**Plugins:** AccountPanelServerProfile, BetterActivities.

**Where:** the account panel and profiles.

**Done when:** each plugin works on Phoenix as in Vencord (or its row in `docs/PLUGINS.md` says what is left out and why), with its settings, strings in English and Russian, tests on stand-ins, and a live run on the current Phoenix build.

### 3.2.5. Voice, calls and sounds (owner: not assigned)

**Moved (ruling 2026-12-07):** these plugins are now tasks P.71–P.74 of [`docs/phase-2-plugins/`](../../phase-2-plugins/README.md); the ones with code to port are Phase 2's 2.4.27. The text below is kept for history.

**Plugins:** DisableCallIdle, NotificationVolume, SecretRingToneEnabler, SoundboardToVoice, StreamerModeOnStream, VoiceChatDoubleClick.

**Where:** voice channels, calls, streams, ringtones and notification sounds.

**Done when:** each plugin works on Phoenix as in Vencord (or its row in `docs/PLUGINS.md` says what is left out and why), with its settings, strings in English and Russian, tests on stand-ins, and a live run on the current Phoenix build.

### 3.2.6. Search, settings and the rest (owner: not assigned)

**Moved (ruling 2026-12-07):** these plugins are now tasks P.75–P.79 of [`docs/phase-2-plugins/`](../../phase-2-plugins/README.md); the ones with code to port are Phase 2's 2.4.27. The text below is kept for history.

**Plugins:** BetterSearch, BetterSettings, FullSearchContext, LoadingQuotes, NoF1, oneko.

**Where:** search, Discord's settings, loading screen, keys, oneko.

**Done when:** each plugin works on Phoenix as in Vencord (or its row in `docs/PLUGINS.md` says what is left out and why), with its settings, strings in English and Russian, tests on stand-ins, and a live run on the current Phoenix build.

### 3.2.7. Community pictures: USRBG and Decor (owner: ctyzc)

New task (ruling, 2026-12-06), after v1.0. Both plugins were left out of v1.0 (ruling 2026-11-30); the hook they need is in.

**Plugins:** USRBG (community profile banners without Nitro) and Decor (community avatar decorations). Port each from Vencord's source: its settings and behaviour, names and keys as in Vencord, with the attribution header (`docs/PORTING_PLUGINS.md` §0).

**Where:** `crates/phoecord-plugins/src/` (a module per plugin). The pictures reach the client through 2.3.8's picture URL hook: the plugin fills `picture_overrides` (user banner, avatar decoration) and the hook swaps the CDN URL the client builds; anything else keeps the client's URL. Their databases are fetched through `Host` (`Host::fetch`), never a socket of the plugin's own, and cached. No reverse engineering and no `phoecord-recon` access are needed: no new signature, locator or hook.

**Done when:** both plugins are in, off by default, with their settings, strings in English and Russian, tests on stand-ins (no network in tests), their rows in `docs/PLUGINS.md` updated, and the CHANGELOG line; the live run on Phoenix is 2.5.1.

## Stage 3.3. The site

### 3.3.1. The plugin catalogue: a page per plugin and filters (owner: ctyzc)

New task (ruling, 2026-12-06), after v1.0. The site already has the catalogue (`site/src/components/Plugins.astro`, `site/src/lib/plugins.ts`): it reads `docs/PLUGINS.md` at build time, with a search and filters by status.

**Files:** `site/src/` (Astro + TypeScript): `lib/plugins.ts`, `components/Plugins.astro`, new pages under `pages/plugins/` and `pages/ru/plugins/`, `i18n.ts`.

- A page per plugin (`/plugins/<name>`, `/ru/plugins/<name>`), generated from `docs/PLUGINS.md` at build time: name, description, type (🌐 network, 🌐 + 🎨, 🎨 on-screen, 🖌️ theme), release (`v1.0`, `1.x`, `—`), status and its note, and the plugin's settings where the plugin's module lists them; the catalogue's rows link to it.
- Filters by release and by type next to the status filter; they combine with each other and with the search, and the choice survives a reload (in the URL).
- English and Russian, like the rest of the site; nothing written by hand that `docs/PLUGINS.md` already holds.

**Done when:** every plugin in `docs/PLUGINS.md` has its page in both languages, the catalogue filters by status, release and type together, `npm test` covers the parsing of the new fields and `npm run build` passes; no reverse engineering and no `phoecord-recon` access are needed.

### 3.3.2. The site's full redesign (owner: ctyzc)

New task (ruling, 2026-12-06), after v1.0. The whole site (`site/`, Astro + TypeScript): every page, in English and Russian.

**Goal:** the most beautiful and easy-to-use site we can make: a new visual identity (colour palette, fonts, spacing, components), real motion (page and section transitions, hover and scroll effects, the hero), and a mobile version that is designed, not only squeezed. Usability matters as much as looks: clear navigation, fast to find the download, the plugins and the docs.

**Three steps, each approved by ken before the next (rulings 2026-12-07).** No code before step 3:
1. **References.** Find 5–10 very beautiful and convenient sites (any field, not only mods or Discord tools) and post them in a draft PR or a design issue and in the team's Discord: the link, a screenshot, and in one or two lines what we take from each (palette, type, motion, layout, navigation, mobile). ken picks the direction from them.
2. **Samples.** From the chosen references: a short spec (the pages and their layout; the palette with hex values and a WCAG AA contrast check for text; the fonts, free for the web and self-hosted, no third-party font CDN; the motion: what moves, how long, the easing; the mobile breakpoints) and samples: mock-ups of the main page and one inner page, desktop and mobile, plus the motion shown as a short screen recording or a clickable prototype. ken approves in the PR; a change he asks for goes back to step 1 or 2.
3. **Code**, only after step 2 is approved.

**Advice and approval:** ctyzc asks **ken** (Kennurken), who has a lot of experience with this, for questions and design advice; ken also approves the references and the samples (ruling 2026-12-07).

**Rules for the code:** motion follows `prefers-reduced-motion` (none, or a fade only); no heavy runtime (CSS and small scripts first; a library only if the spec names it and ken approves it); the pages stay fast and work without JavaScript where they do now; the plugin catalogue keeps reading `docs/PLUGINS.md` (3.3.1); the existing pages, links and their English and Russian texts stay.

**Credits:** in the same PR, after his first commit, ctyzc adds himself to the site's credits team (`site/src/lib/credits.ts`, `TEAM`: name, role and area in English and Russian, his GitHub link), as the other members are listed.

**Done when:** ken approved the references, then the spec, palette, fonts and samples in the PR; every page has the new design on desktop and mobile in both languages; motion respects reduced motion; `npm test` and `npm run build` pass in `site/`; the 3.3.2 row and `docs/CHANGELOG.md` ("Unreleased") are updated; ctyzc is in the site's credits.

## Stage 3.4. Audit fixes (non-breaking)

Non-breaking bug and hardening fixes from the 2026-12-07 technical audit (ruling 2026-12-07). Scope is strictly limited to these five tasks; other audit findings are out of scope here. Owners: not assigned yet.

### 3.4.1. Built-in gateway plugins `wants_gateway()` (owner: not assigned)

**Files:** `crates/phoecord-plugins/src/{member_count,platform_indicators,show_connections,typing_indicator,user_voice_show,vc_narrator,view_icons,volume_booster,lib}.rs`

- Add `fn wants_gateway(&self) -> bool { true }` to all 8 `impl Plugin` blocks that match `EventKind::Dispatch` in `wants()` (without it, `Plugin::wants_gateway` defaults to `false` and the proxy skips decoding gateway frames when one of these plugins is enabled on its own).
- Add a regression test in `crates/phoecord-plugins/src/lib.rs` verifying that every built-in plugin returning `true` for any `EventKind::Dispatch` or `EventKind::Send` also returns `true` from `wants_gateway()`.

**Done when:** all 8 plugins override `wants_gateway() -> true`, the regression test passes, and `cargo test --workspace` is green.

### 3.4.2. Proxy, catalog and site bug fixes (owner: not assigned)

**Files:** `crates/phoecord-proxy/src/{hostnet,server,rest,egress,ipc}.rs`, `crates/phoecord-transport/src/config.rs`, `crates/phoecord-catalog/src/store.rs`, `site/src/components/Plugins.astro`, `site/src/lib/settings.ts`

- `hostnet.rs`: in `Net::runtime()`, use `self.rt.set(rt)` and call `extra.shutdown_background()` on race so a losing thread never drops a Tokio `Runtime` inside an async worker context.
- `server.rs`: handle transient `TcpListener::accept()` errors with logging, a short backoff on `EMFILE`/`ENFILE`, and `continue` instead of exiting `serve()`.
- `rest.rs`: only decompress and strip `Content-Encoding` when the response is `gzip` (or absent/`identity`); forward other encodings (`br`, `zstd`, `deflate`) untouched.
- `egress.rs`: strip `[` and `]` around IPv6 literals before `TcpStream::connect` and encode IP literals with SOCKS5 `ATYP=1` (IPv4) / `ATYP=4` (IPv6).
- `ipc.rs` / `config.rs`: use a unique temporary filename per `Config::save()` and synchronize concurrent `config.toml` writes between IPC and `Proxy`.
- `store.rs`: replace direct `u[..8]`/`u[8..]` byte slicing in `is_https` with `u.get(..8)`/`u.get(8..)` so non-ASCII URLs never panic; in `Store::fresh_staging`, retry only on `ErrorKind::AlreadyExists` (and boundedly on `NotFound`) and return other I/O errors immediately.
- `site/src/components/Plugins.astro`: align `CatalogEntry` with `catalog/plugins.schema.json` and validate external link URLs start with `https://`.
- `site/src/lib/settings.ts`: track string literal quotes in `vals()` when balancing parentheses and do not strip whitespace inside string literals.

**Done when:** all 9 fixes are in with unit tests covering each failure mode, and `cargo test --workspace` plus `npm test` / `npm run build` in `site/` pass.

### 3.4.3. WASM plugin sandbox hardening (owner: not assigned)

**Files:** `crates/phoecord-plugin-runtime/src/wasm.rs`, `crates/phoecord-transport/src/host.rs`

- `WasmPlugin::new`: reject host imports called during `instantiate` or `call_manifest` (before the event loop is active) and bound `ready_rx.recv_timeout(...)` so a guest cannot deadlock `WasmPlugin::new` or `verify_package`.
- `WasmPlugin::on_event`: gate `extra.extend(decoded.extra)` on `Right::EmitDispatch` (matching `wit_host::Host::emit_dispatch`), dropping and logging unauthorized frames.
- `StoreLimitsBuilder`: set explicit limits for `.memories(...)`, `.tables(...)`, `.table_elements(...)`, and `.instances(...)` alongside `.memory_size(limits.memory)`.
- Host-call budgeting: enforce a per-event host-call cap and overall wall-clock deadline in `State::call`, and add a per-plugin `RateLimiter` for `ProxyHost::fetch` / `fetch_with`.

**Done when:** regression tests verify startup host-call rejection, `Outcome.extra` refusal without `Right::EmitDispatch`, multi-memory/table cap enforcement, and host-call/fetch throttling; existing WASM plugin tests pass.

### 3.4.4. Decompression and body buffering limits (owner: not assigned)

**Files:** `crates/phoecord-core/src/etf.rs`, `crates/phoecord-proxy/src/{codec,rest}.rs`

- `etf.rs`: cap `COMPRESSED` (tag 80) `ZlibDecoder` output via `.take(MAX + 1)` (e.g. 32 MiB), cap initial `Vec::with_capacity` to a small bound (e.g. 64 KiB), and use `checked_add` in `Reader::take`.
- `codec.rs`: cap `Inflater::Zlib` accumulation buffer and `Inflater::Zlib`/`Zstd` decompressed output (e.g. 64 MiB), cap initial `Vec::with_capacity`, and add no-progress guards in `Inflater::Zstd` and `Deflater::Zlib`.
- `rest.rs`: bound JSON request bodies, `/interactions` multipart bodies, and JSON response bodies with `http_body_util::Limited`, and cap `GzDecoder` output with `.take(MAX + 1)`.

**Done when:** unit tests confirm oversized/zip-bomb payloads and no-progress streams fail cleanly with errors instead of OOM or spinning, and existing proxy/ETF tests pass.

### 3.4.5. Crypto, updater and loader hardening (owner: not assigned)

**Files:** `crates/phoecord-proxy/src/ca.rs`, `crates/phoecord-installer/src/update.rs`, `crates/phoecord-loader/src/hook.rs`, `crates/phoecord-loader/src/entry.rs`, `crates/phoecord-loader/src/hooks/{volume,tweaks,detour,settings_page,settings_sidebar,frames}.rs`

- `ca.rs`: add `0.0.0.0/0` and `::/0` to `NameConstraints.excluded_subtrees` in `ca_params()` (applies to newly generated CAs; existing `ca.pem` files remain valid) and reject IP literals and hosts outside `CONSTRAINED_TO` in `Authority::leaf()`.
- `hook.rs`: return non-allocating `Result<(), retour::Error>` from the `while_suspended` closure and convert to `HookError::Detour(e.to_string())` only after threads are resumed.
- `volume.rs` / `tweaks.rs` / `entry.rs`: run `volume::lift_all` and `tweaks::apply` inside `hook::while_suspended(&sites, ...)`, and replace `write_unaligned` in `tweaks::apply` with aligned `AtomicU8`/`AtomicU16`/`AtomicU32::store(..., Ordering::Release)`.
- `detour.rs`, `settings_page.rs`, `settings_sidebar.rs`, `frames.rs`: wrap the full body of every `extern "C"` and `extern "C-unwind"` callback in `std::panic::catch_unwind` (including `PENDING`, `futures`, `log`, and `poller.done`).
- `update.rs`: tighten `is_loopback_http` to match exact loopback hosts (`127.0.0.1`, `[::1]`, `localhost`) or `<host>:<u16>`; validate `Pending.file` against `asset_name(...)` in `Updater::ready`, persist `SHA256SUMS` + `SHA256SUMS.minisig` in `<data>/updates/`, and re-verify the minisign signature against `UPDATE_KEY` before applying.

**Done when:** unit tests cover CA IP-constraint exclusion and leaf allowlist, `is_loopback_http` (`http://127.0.0.1.attacker.com/` rejected), `Updater::ready` signature re-verification and path validation; Windows loader build (`cargo check -p phoecord-loader`) and `cargo test --workspace` are green.

## Stage 3.4. Hardening and bug fixes (non-breaking)

Added 2026-12-07 (ruling 2026-12-07): self-contained, non-breaking bug fixes and hardening items from the 2026-12-07 technical audit. Scope is strictly limited to the items listed below; other findings stay out of this stage.

### 3.4.1. Built-in gateway plugins: `wants_gateway() -> true` (owner: not assigned)

**Files:** `crates/phoecord-plugins/src/{member_count,platform_indicators,show_connections,typing_indicator,user_voice_show,vc_narrator,view_icons,volume_booster}.rs`, `crates/phoecord-plugins/src/lib.rs`

- Add `fn wants_gateway(&self) -> bool { true }` to all 8 `impl Plugin` blocks that match `EventKind::Dispatch` in `wants()` and handle `Event::Dispatch` in `on_event()`, so enabling any of them on its own decodes Gateway traffic.
- Add a regression test in `crates/phoecord-plugins/src/lib.rs` verifying that every built-in plugin returning `true` for any `EventKind::Dispatch` or `EventKind::Send` also returns `true` from `wants_gateway()`.

**Done when:** all 8 plugins return `wants_gateway() == true`, the regression test passes, and `cargo test --workspace` is green.

### 3.4.2. Proxy, catalog and site bug fixes (owner: not assigned)

**Files:** `crates/phoecord-proxy/src/{hostnet,server,rest,egress,ipc}.rs`, `crates/phoecord-transport/src/config.rs`, `crates/phoecord-catalog/src/store.rs`, `site/src/components/Plugins.astro`, `site/src/lib/settings.ts`

- `Net::runtime()` (`hostnet.rs`): use `self.rt.set(rt)` and call `extra.shutdown_background()` on race loss (or initialize under a `Mutex`) so a second Tokio runtime is never dropped on an async worker thread.
- `server.rs`: handle transient `TcpListener::accept()` errors with logging/backoff and `continue` instead of terminating `serve()`.
- `rest.rs`: only strip `Content-Encoding` when the response was actually gzip-decompressed (leave `br`/`zstd`/other encodings intact).
- `egress.rs`: strip surrounding `[` / `]` on IPv6 literals for direct `TcpStream::connect` and use SOCKS5 `ATYP=1` / `ATYP=4` for IP literals instead of `ATYP=3`.
- `config.rs` / `ipc.rs`: write `config.toml` through a unique temp file name and synchronize IPC and Proxy config saves behind a shared lock.
- `phoecord-catalog/src/store.rs`: replace raw `u[..8]` slicing in `is_https` with `u.get(..8)` / `u.get(8..)` so non-ASCII URLs cannot panic; in `fresh_staging`, retry only on `ErrorKind::AlreadyExists` (and boundedly on `NotFound`) and return other I/O errors immediately.
- `site/src/components/Plugins.astro`: align `CatalogEntry` with `catalog/plugins.schema.json` and validate link URLs start with `https://` before rendering `href`.
- `site/src/lib/settings.ts`: track string literal quotes/escapes when balancing parentheses in `vals()` and stop stripping whitespace inside string defaults.

**Done when:** each fix has a unit test covering the failure mode, `cargo test --workspace` passes, and `npm test && npm run build` pass in `site/`.

### 3.4.3. WASM runtime sandbox limits (owner: not assigned)

**Files:** `crates/phoecord-plugin-runtime/src/wasm.rs`, `crates/phoecord-transport/src/host.rs`

- Reject all host imports during WASM instantiation and `manifest()` (before the plugin enters its event loop) and bound `ready_rx.recv_timeout(...)` in `WasmPlugin::new` to prevent startup deadlocks.
- Enforce `Right::EmitDispatch` on `decoded.extra` in `WasmPlugin::on_event` (drop `decoded.extra` and log a refusal when the right is absent).
- Set explicit caps for `.memories(...)`, `.tables(...)`, `.table_elements(...)`, and `.instances(...)` in `StoreLimitsBuilder` (or enforce an aggregate byte cap via a custom `ResourceLimiter`).
- Add a per-event host-call cap and an overall wall-clock deadline in `wasm.rs`, and add a per-plugin rate limiter on `ProxyHost::fetch` / `fetch_with`.

**Done when:** unit tests cover startup host-call rejection, `Outcome.extra` refusal without `emit_dispatch`, memory/table growth caps, and host-call/fetch limits; all existing WASM plugin tests and examples continue to pass.

### 3.4.4. Decompression and body buffering limits (owner: not assigned)

**Files:** `crates/phoecord-core/src/etf.rs`, `crates/phoecord-proxy/src/codec.rs`, `crates/phoecord-proxy/src/rest.rs`

- `etf.rs`: bound `ZlibDecoder` output with `.take(MAX + 1)` on `COMPRESSED` terms, cap initial `Vec::with_capacity` to a small baseline, and use `checked_add` in `Reader::take`.
- `codec.rs`: enforce a hard cap (e.g. 64 MiB) on `Inflater::Zlib` accumulation `buf` and on decompressed `out` in both `Inflater::Zlib` and `Inflater::Zstd`; use `saturating_mul` with a capped initial capacity; add no-progress guards to `Inflater::Zstd` and `Deflater::Zlib`.
- `rest.rs`: wrap buffered JSON request bodies, `/interactions` multipart bodies, and JSON response bodies in `http_body_util::Limited`, and cap `GzDecoder` decompression with `.take(MAX + 1)`.

**Done when:** unit tests verify zip-bomb/oversized payload rejection and no-progress termination without affecting normal Discord REST/Gateway traffic; `cargo test --workspace` passes.

### 3.4.5. CA constraints, loader safety and updater verification (owner: not assigned)

**Files:** `crates/phoecord-proxy/src/ca.rs`, `crates/phoecord-loader/src/{hook,entry}.rs`, `crates/phoecord-loader/src/hooks/{volume,tweaks,detour,settings_page,settings_sidebar,frames}.rs`, `crates/phoecord-installer/src/update.rs`

- `ca.rs`: add `0.0.0.0/0` and `::/0` (`GeneralSubtree::IpAddress`) to `excluded_subtrees` in `ca_params()`, and reject IP literals and hosts outside `CONSTRAINED_TO` in `Authority::leaf()` (existing user `ca.pem` files continue to work unchanged).
- `phoecord-loader/src/hook.rs`: return a non-allocating `Result<(), retour::Error>` from inside `while_suspended` and format `HookError::Detour` only after threads resume.
- `phoecord-loader/src/hooks/{volume,tweaks}.rs` and `entry.rs`: run `volume::lift_all` and `tweaks::apply` inside `hook::while_suspended(&sites, ...)` and use atomic stores in `tweaks::apply`.
- `phoecord-loader/src/hooks/{detour,settings_page,settings_sidebar,frames}.rs`: wrap the full body of every `extern "C"` / `extern "C-unwind"` callback in `std::panic::catch_unwind` (including `PENDING`, `futures`, `log`, and `poller.done`).
- `phoecord-installer/src/update.rs`: tighten `is_loopback_http` to match exact loopback hosts (`127.0.0.1`, `[::1]`, `localhost` with optional `:port`); validate `p.file` matches `asset_name(...)`, keep `SHA256SUMS` + `SHA256SUMS.minisig` and re-verify the minisign signature in `Updater::ready()`, and verify the package SHA-256 inside the privileged Linux `pkexec` step before `dpkg`/`rpm`.

**Done when:** unit tests cover CA IP exclusion, `is_loopback_http` edge cases (`127.0.0.1.attacker.com`), `Updater::ready` signature re-verification and filename validation, and all `phoecord-loader` / workspace checks (`cargo check`, `cargo clippy --workspace --all-targets`, `cargo test --workspace`) pass.
