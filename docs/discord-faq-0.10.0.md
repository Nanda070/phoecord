# Discord FAQ items for 0.10.0 (to be posted by the owner)

**Which Discord Phoenix builds work now?**
> Phoenix **Stable** (2.0.101321, the default) and **Canary** (2.0.101329), with every plugin. Lunacord Phoenix app → **Install** → **Discord build** picks Stable or Canary; from a terminal, `phoecord launch --channel phoenix --release stable|canary --build latest`.

**I never had Discord Phoenix. Can Lunacord Phoenix install it?**
> Yes. Lunacord Phoenix app → **Install** → **Install Discord Phoenix**, or `phoecord phoenix install [--release stable|canary]`. It downloads the newest build, checks it against Discord's SHA-256 and installs it. Nothing of your other Discord is replaced.

**How do I get Canary?**
> In the app, **Install** → **Discord build** → **Canary** → **Update to …**. Builds of Stable and Canary are kept side by side, so you can switch back.

**What happened to Development (0.1.0.2498)?**
> It is not supported any more. A setup that still started it moves to Stable, with a notice once. The Development build and its data stay on your PC; sign in once on Stable.

**A newer Canary opens without plugins. Why?**
> Canary 2.0.101349 is not supported yet: Lunacord Phoenix starts it gate-only (past the access screen, no plugins) until the next release. Use Stable or Canary 2.0.101329.

**Known limits in 0.10.0?**
> On Phoenix 2.x the server right-click menu has no Lunacord Phoenix entries yet (next release). Clicking a member in the member list opens nothing: that is a Phoenix issue, also without plugins. Click the author of a message or open the DM instead.
