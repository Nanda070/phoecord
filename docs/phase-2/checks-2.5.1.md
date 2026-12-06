# Checks run for task 2.5.1 (batch 1)

Run 2026-12-06 on the owner's machine: Windows 11, Phoenix 0.1.0.2498 (`.text` sha256 `150b5198…2eec82dadf`), PhoeCord 0.9.1 (CLI built from `main` at `a32930c1`). Nothing was written to the user's Discord account. The 2.5.1 row in `README.md` stays open; each check below is one item taken out of it. "No table" means `main` has no signature table for 2498 yet (PR #311 adds it).

## Client-free checks

### 1. `phoecord check <Discord.exe>` on 0.1.0.2498 (builds) — PARTIAL
Run: `phoecord check %LOCALAPPDATA%\DiscordPhoenix\app\Discord.exe`.
Expected: all signatures found. Saw: `No signature table matches this build`; typed locators 2 of 5; structural locators 16 of 16; exit with `error: the signature check failed`. The failure is the missing table, not a locator regression.

### 2. `phoecord check --no-addresses` on 0.1.0.2498 (builds, 2.2.6) — PASS (for the log format)
Same counts as check 1 (typed 2/5, structural 16/16), no addresses or offsets printed (only found/missed), so the output is safe to paste into a log. Exit code is still the "signature check failed" error because of the missing table.

### 3. Typed locators on 2498 (2.2.5) — PARTIAL
Found: `gateway_registry` (0x0b96b900, masked AOB confirmed by a reference to its event-name seed blob), `colour_builder` (copy 1 at 0x0019b3c7). Missed: `http_send` ("ReqwestTransport::send: not found"), `allocator` ("__rust_alloc: not found"), `settings_page` ("user settings section render: not found"). The first two are covered by the structural locators (`http_send` 0x0041c510, `rust_alloc` 0x00014e00); `settings_page` has no structural fallback, so the settings page stays off on 2498 until the table lands.

### 4. `gateway_registry` is unique (2.2.6) — PASS on 2498
Typed locators follow the "unique or off" rule (`hooks/found.rs`); the registry is reported `found`, so exactly one place matched, and the seed-blob reference confirmed it. Only 2498 was run; 2208 is not installed, so the 2.2.6 claim for 2208 was not repeated.

### 5. `discover` finds a renamed `DiscordDevelopment.exe` (2.4.22 b) — FAIL
Did: a throwaway test (not committed) built a temp folder `DiscordPhoenix\app` holding `DiscordDevelopment.exe` and a `discord-packaging.json` with `"runtime_executable": "DiscordDevelopment.exe"`, then called `phoecord_installer::discover::clients_at(app)`. The real install was not touched.
Expected: 1 client. Saw: 0. Control, same folder with the file named `Discord.exe`: 1.
Cause (not fixed): `discover.rs` `phoenix_at` only looks for the constant `PHOENIX_EXE = "Discord.exe"`. `discord_build.rs` knows the second name (`CLIENTS`, `packaged`), but `discover` does not use it, so a package that renames the executable is invisible to `discover`, to `phoecord launch --channel phoenix` and to the installer's client tiles.

### 6. The loader's build log line on 2498 (2.4.22 b) — PASS for the line, FINDING for the mismatch
`loader.log` (two runs, pids 14880 and 24608): `client build: version 0.1.0.2498 .text sha256 150b5198… (detected in 414 ms)` followed by `unknown client build: no signature table; structural locators only, the UI layer stays off` and `using signature table none (structural locators only)`. So the line exists and is accurate for `main`.
Finding: `launch.log` for the run with pid 24608 says `loader connected: build 0.1.0.2498, hash 150b…, UI layer on (loader 0.9.1)` while `loader.log` of the same pid says the UI layer stays off. The proxy side's "UI layer on" is wrong for this run (the loader used was `D:\PhoeCordTest\loader\version.dll`, a test copy). The Install tab row (Supported / checked build) was not run: the installer GUI is not an installed app that computer use can open.
