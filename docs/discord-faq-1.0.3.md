# Discord FAQ changes for 1.0.3 (to be applied by the owner's main session)

Do not repost the whole #faq. Edit or replace only the messages below, post the new ones, delete the ones listed last. The text comes from `site/src/lib/faq.ts` (checked against the code on `6b26c3fd`, 2026-12-13); the earlier files are [`discord-faq-0.9.8.md`](discord-faq-0.9.8.md) and [`discord-faq-0.10.0.md`](discord-faq-0.10.0.md). Where an item below replaces a message, the message is named by its first line (the question). If a message is not in the channel any more, post the new text as a new item.

## 1. Edit these existing messages (new text replaces the old)

**Replaces:** "Which Discord Phoenix builds work now?" (0.10.0)

**Which Discord Phoenix builds work now?**
> Phoenix **Stable 2.0.101321** (the default, also Discord's early-access Phoenix) and **Canary 2.0.101441** (most hooks), on Windows. Linux: Stable 2.0.101321. PhoeCord app → **Install** → **Discord build** picks Stable or Canary; from a terminal, `phoecord launch --channel phoenix --release stable|canary --build latest`.

**Replaces:** "A newer Canary opens without plugins. Why?" (0.10.0)

**A newer Canary opens without plugins. Why?**
> A Canary newer than 2.0.101441 is not supported yet: PhoeCord starts it gate-only (past the access screen, no plugins) until the next update. Use Stable or Canary 2.0.101441.

**Replaces:** "Known limits in 0.10.0?" (0.10.0)

**Known limits in 1.0.3?**
> A server's right-click menu has PhoeCord's entries in one "PhoeCord" submenu. Clicking a member in the member list opens nothing: that is a Phoenix issue, also without plugins. Click the author of a message or open the DM instead. On Linux there is no in-process transport, no owner crown, no automatic streamer mode and no CharacterCounter.

**Replaces:** "Why is a plugin missing?" (0.9.8)

**Why is a plugin missing?**
> 1.0.3 removed 16 plugins: ServerInfo, FavoriteAnything, localDevBadges, NotificationVolume, VcNarrator, Questify, OpenInApp, BetterRoleContext, BetterFolders, CollapseChannels, BlurNSFW, FontChanger, GameActivityToggle, IgnoreActivities, AutoDNDWhilePlaying and CustomIdle. CustomRPC is archived: not listed, can't be switched on, the code is kept. Translate has no chat bar button now, its message menu entry stays. Old settings in `config.toml` are ignored.

## 2. New items

**Why does a plugin's entry show only on some messages?**
> Since 1.0.3 a plugin's entry in a message's menu shows only where it fits: Silent Delete on your own messages, image entries on messages with an image, Copy File Contents with a text file, Picture in Picture with a video, Download Attachments with attachments, Copy Emoji Markdown with a custom emoji.

**My Nitro colour theme turned grey.**
> That's ClientTheme: with its default colour it repaints Discord's Nitro colour theme grey. Turn ClientTheme off on the **Plugins** page (restart Discord with Ctrl+R if the grey stays).

**Emojis and GIFs say they're off while Game Mode is active.**
> Turn on AlwaysAnimate and restart Discord. Emojis, GIFs, stickers, server icons and banners move whatever your settings say, and Game Mode is switched off inside the client. Your account settings aren't changed.

**Is there a character counter?**
> Yes, CharacterCounter (off by default): a muted "152/2000" in the chat bar (4000 with Nitro). Windows, Discord Phoenix Stable 2.0.101321. Not on Linux.

**Does PhoeCord update itself?**
> Yes, at most once an hour, and it checks the download's signature first. It installs when you start Discord through the **Discord Phoenix (PhoeCord)** shortcut (a small "Updating PhoeCord" window shows on Windows). Inside Discord a note says "PhoeCord <version> is ready": restart Discord with Ctrl+R to install it.

**Is there a portable version?**
> Not yet. PhoeCord Portable (Windows only, Discord Phoenix with PhoeCord in one folder, no installer) is being made: https://github.com/Nanda070/phoecord-portable. Not released.

**Does PhoeCord run in Discord Phoenix on Linux?** (post if the channel has no such item; since 1.0.0)
> Yes, on Phoenix Stable 2.0.101321 (x86_64): install the `.deb` or `.rpm`, open **PhoeCord**, press **Install PhoeCord**, start Discord with **Discord Phoenix (PhoeCord)**. Settings pages, plugin menu entries, profile sections and plugin windows work; the certificate must be trusted (NSS `certutil`). Phoenix needs `libxkbcommon-x11`.

## 3. Delete these existing messages (out of date)

- "Can I use the newest Discord?" (0.9.8): it is about 0.1.0.2498 and "Other Discord builds", which are gone.
- "0.1.0.2498 signed me out after I tried a new build. What now?" (0.9.8): the Development build is not supported any more.

## 4. Leave as they are

"What is gate-only?", "Where are Experiments and Sessions?", "How do I hide a plugin's button over the chat box?", "Clicking someone in the member list does nothing. Is it PhoeCord?" (it says 0.1.0.2498; if you want it exact, replace that version with "Discord Phoenix"), "I never had Discord Phoenix. Can PhoeCord install it?", "How do I get Canary?", "What happened to Development (0.1.0.2498)?".
