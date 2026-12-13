<p align="center">
  <img src="assets/logo.svg" alt="PhoeCord" width="88" height="88" />
</p>

<h1 align="center">PhoeCord</h1>

<p align="center">
  <strong>Plugins and themes for Discord's native client.</strong><br />
  Built for Project Phoenix (Rust + GPUI), and it works with today's Discord too.
</p>

<p align="center">
  <a href="https://phoecord.dev"><img src="https://img.shields.io/badge/website-phoecord.dev-ff4d1a?style=for-the-badge" alt="phoecord.dev" /></a>
  <a href="https://discord.gg/dV3pVd2aDY"><img src="https://img.shields.io/badge/discord-join-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Discord server" /></a>
  <a href="https://github.com/Nanda070/phoecord/releases/latest"><img src="https://img.shields.io/github/v/release/Nanda070/phoecord?style=for-the-badge&color=ff8a1f&label=release" alt="Latest release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-3da639?style=for-the-badge" alt="GPL-3.0" /></a>
</p>

<p align="center">
  <a href="https://phoecord.dev">Website</a> ·
  <a href="https://phoecord.dev/download">Download</a> ·
  <a href="https://github.com/Nanda070/phoecord-portable">Portable</a> ·
  <a href="https://phoecord.dev/plugins">Plugins</a> ·
  <a href="https://discord.gg/dV3pVd2aDY">Discord</a> ·
  <a href="docs/README.md">Docs</a> ·
  <a href="CONTRIBUTING.md">Contributing</a> ·
  <a href="TERMS.md">Terms</a> ·
  <a href="SECURITY.md">Security</a>
</p>

---

## Why

Phoenix is a compiled Rust binary: there is no JavaScript to patch and no stable ABI between builds. So PhoeCord does the job in two layers, and an update can break at most the smaller one.

| | |
|:---|:---|
| 🌐 **Network** | A local proxy rewrites Discord's REST and Gateway traffic. Most plugins live here and keep working after client updates |
| 🎨 **UI** | A small in-process loader for themes, a settings tab and on-screen extras. If it misses after an update, only the UI turns off |
| 🧩 **Plugins** | One API and sandboxed WASM packages: install third-party plugins without rebuilding anything |
| 🔒 **Private** | A certificate generated on your machine, limited to Discord's domains and never sent anywhere. No telemetry |
| 🔄 **Self-updating** | Installed copies pick up signed releases on their own and check every file before installing |

## Install

Grab the installer for your system from **[phoecord.dev/download](https://phoecord.dev/download)** or the [latest release](https://github.com/Nanda070/phoecord/releases/latest): `.exe` for Windows, `.dmg` for macOS (Apple Silicon only since 0.10.1; on an Intel Mac, build from source), `.deb` and `.rpm` for Linux (x86_64; other distributions use the `phoecord-*-linux-x86_64.tar.gz` archive: command line, loader included). Pick the Discord you use, press **Install PhoeCord**, and start Discord through PhoeCord. On Windows the setup installs to `%LOCALAPPDATA%\PhoeCord`, makes the **Discord Phoenix (PhoeCord)** shortcut (it runs `phoecord launch --channel phoenix`), starts PhoeCord's proxy at sign-in and, if you leave the option on, opens Discord with PhoeCord at sign-in in place of Discord's own autostart (`phoecord autostart discord on|off`). On Linux, install the package (`sudo apt install ./PhoeCord_<version>_amd64.deb` or `sudo dnf install ./PhoeCord_<version>_x86_64.rpm`), open **PhoeCord** from the app menu, press **Install PhoeCord**, and start Discord Phoenix with the **Discord Phoenix (PhoeCord)** entry (it makes the entry; with no Phoenix on the PC, **Install Discord Phoenix** or `phoecord phoenix install` downloads it; the certificate needs NSS `certutil`, and Phoenix itself needs `libxkbcommon-x11`). `phoecord uninstall` (or Installed apps on Windows) removes everything again.

**Portable (planned):** [PhoeCord Portable](https://github.com/Nanda070/phoecord-portable) is Discord Phoenix with PhoeCord built in, in one folder: no installer, no admin rights, nothing left in AppData, and it updates PhoeCord and Phoenix by itself. Windows only; not released yet, see [its plan](https://github.com/Nanda070/phoecord-portable/blob/main/docs/PLAN.md).

> **Status: 1.0.5 (13 December 2026).** The network layer runs on today's Discord with 60+ plugins, WASM plugins load without a restart, and releases install and update themselves on Windows, macOS and Linux. On Discord Phoenix **Stable 2.0.101321** (Windows, the default) PhoeCord finds all its hooks from the client's own code, and many on-screen plugins and the settings pages work; **Canary 2.0.101441** is supported too, with most hooks found (its server menu has no PhoeCord entries yet); it works with the early-access Phoenix from Discord's own settings (**Settings → Phoenix → Switch to Phoenix**, then open it with the **Discord Phoenix (PhoeCord)** shortcut) and installs Phoenix if that is not available to you. Development builds are not supported, and a build whose hooks it cannot find (a newer Canary, for now) starts gate-only, without plugins. On Stable the server menu's PhoeCord entries sit in one "PhoeCord" submenu. Since 1.0.0 Discord Phoenix **Stable 2.0.101321** on Linux gets the UI layer too, through the proxy: PhoeCord's settings pages, plugin entries in the right-click menus, profile sections, plugin windows, themes and the plugins' parts in the chat ([Phase 3](docs/phase-3/README.md), stage 3.4); not on Linux yet: the in-process transport, the owner crown, streamer mode's automatic switch and CharacterCounter. macOS has the network layer only. CharacterCounter is back since 1.0.2 (off by default, Windows only; it reads the draft from memory only). The rest of the plugins come in 1.x releases ([Phase 2 plugins](docs/phase-2-plugins/README.md)). Client mods break Discord's Terms, as Vencord does: use at your own risk.

## Plugins

Plugin names match Vencord's, so settings carry over 1:1 (the **Import from Vencord** button on the installer's Plugins tab, or `phoecord import-vencord`) and Vencord themes convert with `phoecord theme import`.

| | | Status |
|:---|:---|:---:|
| `NoTrack` | Blocks Discord's analytics and crash reports (on by default) | ✅ |
| `FakeNitro` · `MessageLogger` · `SilentTyping` · `ClearURLs` · `TextReplace` | The everyday favourites | ✅ |
| `PinDMs` (with categories) · `PermissionsViewer` · `CallTimer` · `ShowConnections` · `ViewIcons` · `ForceOwnerCrown` · `TypingTweaks` | On screen in Discord Phoenix Stable 2.0.101321 | ✅ |
| `AlwaysAnimate` · `QuickMention` · `AddAttachments` · `NoTypingAnimation` | New in 1.0.2: animated emojis, GIFs, stickers and server icons without hovering; mention an author, add a file to your message, still typing dots | ✅ |
| `VoiceChatDoubleClick` · `CtrlEnterSend` · `MemberCount` · `ViewIcons` copy and save | New in 1.0.3: join a voice channel on a double click, Ctrl+Enter sends, member counts in a server's tooltip, copy and save from the avatar viewer; plugin entries show in a message's menu only where they fit, plugin buttons are icons | ✅ |
| `MessageLogger` (Vencord's look) · `QuestMaster` window · `RadialStatus` · `ComposerSelect` · `ColorSighted` · `RoleColorEverywhere` · `BetterRoleDot` · `BetterSettings` | New in 1.0.4 and 1.0.5: deleted messages stay in place under a red tint with the edit history under the name; QuestMaster's own window; a status ring round avatars; Ctrl+Shift+Up/Down select by paragraph in the message box; every status mark in the round online shape; role colours in message text and a row of role colour dots in a profile; settings that open without the fade | ✅ |
| `SpotifyControls` · `PinDMs` · `CallTimer` · `ReadAllNotificationsButton` | Redone in 1.0.5: a Spotify player with shuffle and repeat above the voice panel; PinDMs' menu in one "Pin DMs ›" submenu and categories that open at once; CallTimer with several accounts; one click marks every channel, thread and DM as read | ✅ |
| Themes | Default, High Contrast and Light update themselves with PhoeCord (a theme you edited is kept) and cover the whole window | ✅ |
| Settings pages | Plugin switches and settings with Vencord's filters, "Manage plugin UI elements", Themes, Experiments, Sessions | ✅ |
| Discord builds | Latest Phoenix Stable or Canary, updated automatically, kept on the previous build until the new one passes the check | ✅ |
| Everything else on screen | UI layer on Phoenix, see the plugin list | ⏳ Phase 2 |

The full list with search: **[phoecord.dev/plugins](https://phoecord.dev/plugins)**. Every Vencord plugin is mapped one by one in [`docs/PLUGINS.md`](docs/PLUGINS.md). Languages: English and Russian.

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
