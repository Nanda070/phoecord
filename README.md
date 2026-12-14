<p align="center">
  <img src="assets/logo.svg" alt="PhoeCord" width="88" height="88" />
</p>

<h1 align="center">PhoeCord</h1>

<p align="center">
  <strong>The first mod loader for Discord Phoenix, Discord's new native client written in Rust (GPUI).</strong><br />
  Vencord-style plugins for it, in Rust.
</p>

<p align="center">
  <a href="https://github.com/Nanda070/phoecord/releases/latest"><img src="https://img.shields.io/github/v/release/Nanda070/phoecord?style=flat-square&color=ff8a1f&label=release" alt="Latest release" /></a>
  <a href="https://github.com/Nanda070/phoecord/releases"><img src="https://img.shields.io/github/downloads/Nanda070/phoecord/total?style=flat-square&color=ff4d1a&label=downloads" alt="Total downloads" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-3da639?style=flat-square" alt="GPL-3.0" /></a>
  <a href="https://discord.gg/dV3pVd2aDY"><img src="https://img.shields.io/badge/discord-join-5865F2?style=flat-square&logo=discord&logoColor=white" alt="Discord server" /></a>
  <img src="https://img.shields.io/badge/platforms-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS-555?style=flat-square" alt="Windows, Linux, macOS" />
</p>

<p align="center">
  <a href="https://phoecord.dev/download"><b>⬇ Download PhoeCord</b></a> ·
  <a href="https://github.com/Nanda070/phoecord/releases/latest">Releases</a>
</p>

<!-- demo.gif: 10-15 s of Phoenix with PhoeCord (MessageLogger red, chat bar icons, menus) -->

<p align="center">
  <a href="https://phoecord.dev">Website</a> ·
  <a href="https://phoecord.dev/plugins">Plugins</a> ·
  <a href="https://github.com/Nanda070/phoecord-portable">Portable</a> ·
  <a href="https://discord.gg/dV3pVd2aDY">Discord</a> ·
  <a href="docs/README.md">Docs</a> ·
  <a href="CONTRIBUTING.md">Contributing</a> ·
  <a href="TERMS.md">Terms</a> ·
  <a href="SECURITY.md">Security</a>
</p>

---

## Highlights

- **120+ plugins** with Vencord's names: MessageLogger (deleted messages stay under a red tint with the edit history), FakeNitro, PermissionsViewer, ImageZoom, PinDMs, SpotifyControls, QuestMaster and more.
- **Import from Vencord**: your plugin settings carry over 1:1 (`phoecord import-vencord`), Vencord themes convert with `phoecord theme import`.
- **Themes** that cover the whole Phoenix window, plus PhoeCord's own settings pages inside the client.
- **Network plugins through a local proxy** on Windows, Linux and macOS: they keep working after client updates.
- **Structural locators**: hooks are found from the client's own code, not from fixed addresses, so an update breaks at most the on-screen layer, never the client.
- **WASM plugins** (Rust or TypeScript) load without a restart; install third-party plugins without rebuilding anything.
- **Private**: a certificate made on your machine, limited to Discord's domains. No telemetry.
- **Signed updates**: installed copies update themselves and check every file before installing.

## How it works

Phoenix is a compiled Rust binary: there is no JavaScript to patch and no stable ABI between builds. So PhoeCord works in two layers, and an update can break at most the smaller one.

| | |
|:---|:---|
| 🌐 **Network** | A local proxy rewrites Discord's REST and Gateway traffic. Most plugins live here |
| 🎨 **UI** | A small in-process loader for themes, a settings tab and on-screen extras. If it misses after an update, only the UI turns off |

## Install

Grab the installer for your system from **[phoecord.dev/download](https://phoecord.dev/download)** or the [latest release](https://github.com/Nanda070/phoecord/releases/latest): `.exe` for Windows, `.dmg` for macOS (Apple Silicon only since 0.10.1; on an Intel Mac, build from source), `.deb` and `.rpm` for Linux (x86_64; other distributions use the `phoecord-*-linux-x86_64.tar.gz` archive: command line, loader included). Pick the Discord you use, press **Install PhoeCord**, and start Discord through PhoeCord. On Windows the setup installs to `%LOCALAPPDATA%\PhoeCord`, makes the **Discord Phoenix (PhoeCord)** shortcut (it runs `phoecord launch --channel phoenix`), starts PhoeCord's proxy at sign-in and, if you leave the option on, opens Discord with PhoeCord at sign-in in place of Discord's own autostart (`phoecord autostart discord on|off`). On Linux, install the package (`sudo apt install ./PhoeCord_<version>_amd64.deb` or `sudo dnf install ./PhoeCord_<version>_x86_64.rpm`), open **PhoeCord** from the app menu, press **Install PhoeCord**, and start Discord Phoenix with the **Discord Phoenix (PhoeCord)** entry (it makes the entry; with no Phoenix on the PC, **Install Discord Phoenix** or `phoecord phoenix install` downloads it; the certificate needs NSS `certutil`, and Phoenix itself needs `libxkbcommon-x11`). `phoecord uninstall` (or Installed apps on Windows) removes everything again.

**Portable (planned):** [PhoeCord Portable](https://github.com/Nanda070/phoecord-portable) is Discord Phoenix with PhoeCord built in, in one folder: no installer, no admin rights, nothing left in AppData, and it updates PhoeCord and Phoenix by itself. Windows only; not released yet, see [its plan](https://github.com/Nanda070/phoecord-portable/blob/main/docs/PLAN.md).

> **Status: 1.0.5 (13 December 2026).** The network layer runs on today's Discord with 60+ plugins, WASM plugins load without a restart, and releases install and update themselves on Windows, macOS and Linux. On Discord Phoenix **Stable 2.0.101321** (Windows, the default) PhoeCord finds all its hooks from the client's own code, and many on-screen plugins and the settings pages work; **Canary 2.0.101441** is supported too, with most hooks found (its server menu has no PhoeCord entries yet); it works with the early-access Phoenix from Discord's own settings (**Settings → Phoenix → Switch to Phoenix**, then open it with the **Discord Phoenix (PhoeCord)** shortcut) and installs Phoenix if that is not available to you. Development builds are not supported, and a build whose hooks it cannot find (a newer Canary, for now) starts gate-only, without plugins. On Stable the server menu's PhoeCord entries sit in one "PhoeCord" submenu. Since 1.0.0 Discord Phoenix **Stable 2.0.101321** on Linux gets the UI layer too, through the proxy: PhoeCord's settings pages, plugin entries in the right-click menus, profile sections, plugin windows, themes and the plugins' parts in the chat ([Phase 3](docs/phase-3/README.md), stage 3.4); not on Linux yet: the in-process transport, the owner crown, streamer mode's automatic switch and CharacterCounter. macOS has the network layer only. CharacterCounter is back since 1.0.2 (off by default, Windows only; it reads the draft from memory only). The rest of the plugins come in 1.x releases ([Phase 2 plugins](docs/phase-2-plugins/README.md)). Client mods break Discord's Terms, as Vencord does: use at your own risk.

## Plugins

Plugin names match Vencord's. The full list with search: **[phoecord.dev/plugins](https://phoecord.dev/plugins)**; every Vencord plugin is mapped one by one in [`docs/PLUGINS.md`](docs/PLUGINS.md). Languages: English and Russian.

<details>
<summary>Plugins that ship today (grouped)</summary>

- **Messages:** MessageLogger, ClearURLs, TextReplace, SilentTyping, SilentMessageToggle, NoReplyMention, ReplyTimestamp, MessageClickActions, QuickReply, QuickMention, AddAttachments, CtrlEnterSend, ComposerSelect, TypingTweaks, NoTypingAnimation, ViewRaw, Translate, ShikiCodeblocks
- **Media and nitro:** FakeNitro, ImageZoom, ViewIcons, AlwaysAnimate, NoMosaic, BetterGifAltText, GifPaste, VoiceMessages, VoiceDownload, VolumeBooster, PictureInPicture
- **Servers, DMs and users:** PinDMs, PermissionsViewer, ShowConnections, MemberCount, PlatformIndicators, RelationshipNotifier, ForceOwnerCrown, RoleColorEverywhere, BetterRoleDot, RadialStatus, ColorSighted, UserVoiceShow, WhoReacted, ServerListIndicators, ReadAllNotificationsButton
- **Voice and music:** CallTimer, VoiceChatDoubleClick, SpotifyControls, SpotifyShareCommands, MusicRichPresence, DisableCallIdle
- **Privacy and cleanup:** NoTrack (on by default), AnonymiseFileNames, NoBlockedMessages, NoPendingCount, NoF1, AlwaysTrust, StreamerModeOnStream
- **Client:** BetterSettings, BetterSessions, Experiments, ClientTheme, USRBG, Decor, QuestMaster, CharacterCounter (Windows)
- **Themes:** Default, High Contrast and Light, which update themselves with PhoeCord (a theme you edited is kept)

Everything except NoTrack is off until you turn it on.

</details>

## Community

Questions, themes, plugin ideas and release news: **[discord.gg/dV3pVd2aDY](https://discord.gg/dV3pVd2aDY)**. Bugs and feature requests go to [Issues](https://github.com/Nanda070/phoecord/issues); vulnerabilities and leaks privately, see [`SECURITY.md`](SECURITY.md).

## Build

```bash
git clone https://github.com/nanda070/phoecord && cd phoecord
cargo run                       # Rust 1.88+
bash scripts/check.sh           # all checks (Windows: powershell -File scripts/check.ps1)
```

Branches, commits and PRs: [`CONTRIBUTING.md`](CONTRIBUTING.md). Rules for people and AI agents: [`AGENTS.md`](docs/AGENTS.md). Where every file lives: [`docs/CODE_MAP.md`](docs/CODE_MAP.md). Porting a plugin into PhoeCord: [`docs/PORTING_PLUGINS.md`](docs/PORTING_PLUGINS.md). Writing your own WASM plugin (Rust or TypeScript): [`docs/plugins/`](docs/plugins/README.md).

## Team

PhoeCord is built by a team, not by one person. [Nanda](https://github.com/Nanda070) founded the project and maintains it; everyone below develops it.

| Who | Role | What they work on |
|:---|:---|:---|
| [Nanda](https://github.com/Nanda070) | Founder, main developer | Reverse engineering of Phoenix, the Plugin API, security and releases. |
| [ken](https://github.com/Kennurken) | Main developer | The proxy, the transport and the in-process hooks inside Phoenix. |
| [matvee](https://github.com/matveee) | Main developer | Reverse engineering, typed locators and the theme engine. |
| [buslan](https://github.com/Buslan07) | Main developer | Client discovery, tooling and signature updates. |
| [meeeooooowwwwwww](https://github.com/meeeooooowwwwwww) | Main developer | Channel and server lists, the chat input and theme plugins inside Phoenix. |
| [jinjer](https://github.com/Jinjer07) | Main developer | User names and the themes picker inside Phoenix. |
| [ctyzc](https://github.com/ctyzc) | Developer | The website and its redesign, plugin windows and menus inside Phoenix. |
| Mark | Creative vision | Ideas and direction across Cheterin Group. |

The same list is on [phoecord.dev/credits](https://phoecord.dev/credits).

## Contributors

<!-- contributors:start -->
<p>
  <a href="https://github.com/Nanda070" title="Nanda070"><img src="https://github.com/Nanda070.png?size=96" width="64" height="64" alt="Nanda070" /></a>
  <a href="https://github.com/Kennurken" title="Kennurken"><img src="https://github.com/Kennurken.png?size=96" width="64" height="64" alt="Kennurken" /></a>
  <a href="https://github.com/matveee" title="matveee"><img src="https://github.com/matveee.png?size=96" width="64" height="64" alt="matveee" /></a>
  <a href="https://github.com/buslan07" title="buslan07"><img src="https://github.com/buslan07.png?size=96" width="64" height="64" alt="buslan07" /></a>
  <a href="https://github.com/meeeooooowwwwwww" title="meeeooooowwwwwww"><img src="https://github.com/meeeooooowwwwwww.png?size=96" width="64" height="64" alt="meeeooooowwwwwww" /></a>
  <a href="https://github.com/Jinjer07" title="Jinjer07"><img src="https://github.com/Jinjer07.png?size=96" width="64" height="64" alt="Jinjer07" /></a>
  <a href="https://github.com/claude" title="claude"><img src="https://github.com/claude.png?size=96" width="64" height="64" alt="claude" /></a>
  <a href="https://github.com/ctyzc" title="ctyzc"><img src="https://github.com/ctyzc.png?size=96" width="64" height="64" alt="ctyzc" /></a>
</p>
<!-- contributors:end -->

Everyone with a merged commit, from GitHub's contributors list ([graph](https://github.com/Nanda070/phoecord/graphs/contributors)); refreshed with `python scripts/update_contributors.py` when a new contributor's PR is merged. Want to join? See [`CONTRIBUTING.md`](CONTRIBUTING.md).

Thanks to [Vencord](https://github.com/Vendicated/Vencord) for the plugin ideas and to [Zed](https://github.com/zed-industries/zed) for open-sourcing GPUI. Not affiliated with Discord Inc., Vencord or Zed Industries.

---

<p align="center">
  <sub>© 2026 Cheterin Group · <a href="LICENSE">GPL-3.0</a> · <a href="SECURITY.md">report a leak privately</a></sub>
</p>
