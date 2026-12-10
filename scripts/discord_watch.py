#!/usr/bin/env python3
"""Discord build watch (task 2.4.30), run daily by `.github/workflows/discord-watch.yml`.

Asks Discord's own Phoenix manifest API for the newest Stable and Canary build, skips builds
already checked (a file per build in the `--checked` folder, which the workflow caches), and
for a new one downloads Discord's package, checks its SHA-256, unpacks the client exe and
writes what the workflow needs to run `phoecord sigs` on it.

    python scripts/discord_watch.py new --checked DIR --work DIR   # JSON list of new builds
    python scripts/discord_watch.py report SIGS_OUTPUT VERSION CHANNEL   # issue title and body
    python scripts/discord_watch.py bump VERSION CHANNEL    # rewrites signatures/discord.json

Standard library only, apart from `brotli` for the package (`pip install brotli`).
"""

import argparse
import hashlib
import io
import json
import os
import re
import sys
import tarfile
import urllib.request

API = (
    "https://discord.com/api/updates/distributions/phoenix/manifests/latest"
    "?channel={channel}&platform=win&arch=x64"
)
# The releases PhoeCord supports (2.4.31); Development and PTB are not followed.
CHANNELS = ["stable", "canary"]
HOSTS = ("dl.discordapp.net", "dl2.discordapp.net")
AGENT = "PhoeCord-discord-watch"


def get(url, limit=None):
    req = urllib.request.Request(url, headers={"User-Agent": AGENT})
    with urllib.request.urlopen(req, timeout=600) as resp:
        return resp.read(limit) if limit else resp.read()


def allowed(url):
    m = re.match(r"^https://([a-z0-9.-]+)/", url)
    return bool(m) and any(m.group(1) == h or m.group(1).endswith("." + h) for h in HOSTS)


def latest(channel):
    """`(version, url, sha256)` of the newest build on `channel`, or `None`."""
    try:
        data = json.loads(get(API.format(channel=channel), 64 * 1024))
        full = data["full"]
        version = ".".join(str(p) for p in full["host_version"])
        url, sha = full["url"], full["package_sha256"].lower()
    except Exception as e:  # noqa: BLE001 - a channel without Phoenix answers 500
        print(f"{channel}: no manifest ({e})", file=sys.stderr)
        return None
    if not allowed(url) or not re.fullmatch(r"[0-9a-f]{64}", sha):
        print(f"{channel}: refused {url}", file=sys.stderr)
        return None
    return version, url, sha


def unpack_client(package, out_dir):
    """Writes the client exe `discord-packaging.json` names into `out_dir`; returns its path."""
    import brotli  # noqa: PLC0415 - only this command needs it

    tar = tarfile.open(fileobj=io.BytesIO(brotli.decompress(package)))
    files = {m.name: m for m in tar.getmembers() if m.isfile()}
    meta = json.loads(tar.extractfile(files["files/discord-packaging.json"]).read())
    name = meta["runtime_executable"]
    if "/" in name or "\\" in name or ".." in name:
        raise ValueError(f"odd executable name {name!r}")
    os.makedirs(out_dir, exist_ok=True)
    path = os.path.join(out_dir, name)
    with open(path, "wb") as f:
        f.write(tar.extractfile(files["files/" + name]).read())
    return path


def cmd_new(args):
    os.makedirs(args.checked, exist_ok=True)
    seen = set(os.listdir(args.checked))
    found = []
    by_version = {}
    for channel in CHANNELS:
        got = latest(channel)
        if got is None:
            continue
        version, url, sha = got
        if version in seen:
            print(f"{channel}: {version} already checked", file=sys.stderr)
            continue
        if version in by_version:
            by_version[version]["channels"].append(channel)
            continue
        package = get(url)
        if hashlib.sha256(package).hexdigest() != sha:
            print(f"{channel}: {version} hash mismatch, skipped", file=sys.stderr)
            continue
        exe = unpack_client(package, os.path.join(args.work, version))
        entry = {
            "version": version,
            "channels": [channel],
            "url": url,
            "sha256": sha,
            "size": len(package),
            "exe": exe,
        }
        by_version[version] = entry
        found.append(entry)
    json.dump(found, sys.stdout, indent=2)


def cmd_report(args):
    text = open(args.sigs, encoding="utf-8", errors="replace").read()
    m = re.search(r"Found (\d+) of (\d+)", text)
    found, total = (int(m.group(1)), int(m.group(2))) if m else (0, 0)
    missed = [
        line.strip()
        for line in text.splitlines()
        if re.match(r"^\s+\S.*\s(missed|не найден)", line)
    ]
    title = f"Discord build {args.version}: {found}/{total} locators ({args.channels})"
    body = [
        f"`phoecord sigs` on Discord Phoenix **{args.version}** ({args.channels}), "
        f"found by the daily build watch (`.github/workflows/discord-watch.yml`).",
        "",
        f"**{found} of {total}** structural locators found.",
    ]
    if missed:
        body += ["", "Missed:", "", "```", *missed, "```"]
    body += [
        "",
        "What to do: RUNBOOK, \"A new Discord build\". Until a signature table exists for this "
        "build, PhoeCord starts it gate-only.",
    ]
    print(json.dumps({"title": title, "body": "\n".join(body), "all": found == total and total > 0}))


def size_of(url):
    req = urllib.request.Request(url, method="HEAD", headers={"User-Agent": AGENT})
    with urllib.request.urlopen(req, timeout=120) as resp:
        return int(resp.headers["Content-Length"])


def cmd_bump(args):
    """Points `signatures/discord.json` at `version` on `channel`, x64 and arm64 alike."""
    path = os.path.join(os.path.dirname(__file__), "..", "signatures", "discord.json")
    manifest = json.load(open(path, encoding="utf-8"))
    for key, arch in (("windows-x86_64", "x64"), ("windows-aarch64", "arm64")):
        url = API.format(channel=args.channel).replace("arch=x64", f"arch={arch}")
        full = json.loads(get(url, 64 * 1024))["full"]
        version = ".".join(str(p) for p in full["host_version"])
        if version != args.version or not allowed(full["url"]):
            sys.exit(f"{arch}: Discord now lists {version} at {full['url']}")
        manifest["distros"][key] = {
            "version": version,
            "url": full["url"],
            "sha256": full["package_sha256"].lower(),
            "size": size_of(full["url"]),
        }
    manifest["desktop"]["windows"] = args.version
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        json.dump(manifest, f, indent=2)
        f.write("\n")


def main():
    p = argparse.ArgumentParser()
    sub = p.add_subparsers(dest="cmd", required=True)
    n = sub.add_parser("new")
    n.add_argument("--checked", required=True)
    n.add_argument("--work", required=True)
    r = sub.add_parser("report")
    r.add_argument("sigs")
    r.add_argument("version")
    r.add_argument("channels")
    b = sub.add_parser("bump")
    b.add_argument("version")
    b.add_argument("channel")
    args = p.parse_args()
    {"new": cmd_new, "report": cmd_report, "bump": cmd_bump}[args.cmd](args)


if __name__ == "__main__":
    main()
