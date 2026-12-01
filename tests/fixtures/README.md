# Gateway fixtures (task 2.1.10)

Decoded Discord Gateway events, scrubbed so none of them carry real data, for tests that need a
realistic event shape without touching the network or a real account.

**Status:** `phoenix/HELLO.json`, `phoenix/READY.json` and `phoenix/MESSAGE_CREATE.json` are
recorded (2026-11-26, Phoenix `0.1.0.2208`, task 2.1.4) and loaded by
`crates/phoecord-transport/tests/phoenix_fixtures.rs`. `electron/` is still empty. See
`docs/research/phoenix-recon.md`, "Fixtures", for what was rewritten beyond the scrubber.

## Layout

```
tests/fixtures/
  electron/   today's client: `encoding=json` and `encoding=etf`, both with `zlib-stream`
  phoenix/    Desktop Phoenix: `encoding=json` with `zstd-stream` (confirmed in
              docs/research/phoenix-recon.md, "Gateway wire format")
```

Each file is one decoded event as JSON (`{"op": 0, "t": "MESSAGE_CREATE", "s": ..., "d": {...}}`),
named `<EVENT_NAME>.json` (`HELLO.json`, `READY.json`, `MESSAGE_CREATE.json`, ...). At least
`HELLO`, `READY`, `MESSAGE_CREATE` (task's "done when"); `GUILD_CREATE`, `MESSAGE_UPDATE`,
`MESSAGE_DELETE`, `PRESENCE_UPDATE` and `TYPING_START` are the plan's fuller list.

## Recording

**Use a throwaway account** — one you can afford to have suspended or lose, never a real one.
`docs/research/phoenix-recon.md`, "Before you start" has the general risk notes (a captured
session has the account token; `TERMS.md` on client modification and traffic interception).
**Check which account a client is signed in to before it goes through the recorder:** `READY`
arrives as soon as it connects.

`phoecord dev record-fixtures --out <dir>` is the recorder: PhoeCord's own proxy with no plugins,
which decodes the gateway with its usual codec (`phoecord-proxy/src/codec.rs`: `json` or `etf`,
`zlib-stream` or `zstd-stream`, as the client asks) and writes one `<EVENT>.json` per wanted
event. It never writes a raw frame or anything the client sends, replaces `token` and `*_token`
fields as it writes, and refuses a folder inside a git repository. `CONNECTION.txt` beside the
events names the encoding and compression seen. A later sample replaces a saved one only when it
says more (text in a message, an edit time, a guild with channels, a presence with an activity).

It needs PhoeCord's CA trusted (`phoecord trust`), no other PhoeCord running (`phoecord stop`) and
the client quit completely (tray icon too). One run per client:

```powershell
# Desktop Phoenix (json)
phoecord dev record-fixtures --out "$env:USERPROFILE\phoecord-fixtures\phoenix" --channel phoenix

# Today's Electron client (etf); any installed Electron channel signed in to the throwaway
phoecord dev record-fixtures --out "$env:USERPROFILE\phoecord-fixtures\etf" --channel canary

# The same web app in a browser (json): a new, empty profile, deleted afterwards (it keeps the sign-in)
phoecord dev record-fixtures --out "$env:USERPROFILE\phoecord-fixtures\json" -- "C:\Program Files\Google\Chrome\Application\chrome.exe" "--user-data-dir=$env:USERPROFILE\phoecord-fixtures\chrome-profile" https://discord.com/login
```

What produces each event (the second account is a friend of the throwaway, in a direct message with
it):

| Event | What to do while recording |
|:---|:---|
| `HELLO`, `READY` | arrive when the client connects |
| `GUILD_CREATE` | create a server (or join one) on the throwaway account |
| `MESSAGE_CREATE`, `MESSAGE_UPDATE`, `MESSAGE_DELETE` | send a message, edit its text, delete it |
| `TYPING_START` | type in the direct message from the second account |
| `PRESENCE_UPDATE` | change the second account's status (online → idle or do not disturb) |

The recorder prints every event it saves and the ones still missing; press Ctrl+C when done. A
client that stops at an access screen still receives events: do the actions from another device.

Then scrub the whole folder at once. `--dir` keeps the real-to-fake id map in memory (no map file),
writes nothing if a real id or name got through, and lists the strings it kept as captured:

```powershell
python -I scripts/scrub_fixture.py "$env:USERPROFILE\phoecord-fixtures\phoenix" -o tests/fixtures/phoenix --dir
python -I scripts/scrub_fixture.py "$env:USERPROFILE\phoecord-fixtures\etf" -o tests/fixtures/electron/etf --dir
python -I scripts/scrub_fixture.py "$env:USERPROFILE\phoecord-fixtures\json" -o tests/fixtures/electron/json --dir
```

Open the scrubbed JSON and read it yourself before committing: the scrubber is a heuristic tool,
not a guarantee — look especially at `d.user` / `d.relationships` / `d.user_settings` inside
`READY` (email, phone, session ids, resume URL, analytics token, settings, relationships, server
names). Then delete the whole `phoecord-fixtures` folder: the recorded events are not scrubbed, and
the browser profile holds a sign-in. None of it belongs in the repository (`docs/AGENTS.md`,
"Never commit … traffic dumps").

A raw capture made with another tool (the `mitmproxy` addon in `phoenix-recon.md`, "Capture") is
not read by these tools; `scrub_fixture.py INPUT.json -o OUTPUT.json --map <file>` still scrubs
one decoded event at a time (the map file is never committed).

## Done when

Fixtures load in tests, and a human (Nanda) has reviewed them for personal data before merging —
the scrubber does not replace that review.
