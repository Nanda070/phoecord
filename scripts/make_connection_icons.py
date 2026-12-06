#!/usr/bin/env python3
"""Makes crates/phoecord-plugins/assets/connections/<slug>.png (task 2.4.17).

ShowConnections draws one icon per linked account. The icons are the marks of Simple Icons
(https://github.com/simple-icons/simple-icons, CC0-1.0), pinned to TAG below, drawn in white on a
transparent background at SIZE x SIZE pixels. The plugin bundles the PNGs with include_bytes!, so
no icon is ever fetched when PhoeCord runs; this script is the only thing that touches the
network, and only when the icons are made again.

    python -m pip install resvg-py
    python scripts/make_connection_icons.py

The slugs come from SERVICES in crates/phoecord-plugins/src/show_connections.rs. A slug Simple
Icons no longer has is reported and left out (the profile draws a first-letter badge for it).
"""
import re
import sys
import urllib.request
from pathlib import Path

import resvg_py

TAG = "16.40.0"
SIZE = 128
ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "crates/phoecord-plugins/src/show_connections.rs"
OUT = ROOT / "crates/phoecord-plugins/assets/connections"


def slugs():
    text = SOURCE.read_text(encoding="utf8")
    return sorted(set(re.findall(r'Some\(\s*"([a-z0-9]+)"\s*\)', text)))


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    missing = []
    for slug in slugs():
        url = f"https://raw.githubusercontent.com/simple-icons/simple-icons/{TAG}/icons/{slug}.svg"
        try:
            svg = urllib.request.urlopen(url, timeout=30).read().decode("utf8")
        except Exception as e:  # noqa: BLE001
            missing.append(f"{slug}: {e}")
            continue
        # Simple Icons draws one black path; make it white.
        svg = svg.replace("<svg ", '<svg fill="#ffffff" ', 1)
        png = bytes(resvg_py.svg_to_bytes(svg_string=svg, width=SIZE, height=SIZE))
        (OUT / f"{slug}.png").write_bytes(png)
        print("ok", slug, len(png))
    for m in missing:
        print("missing", m, file=sys.stderr)


if __name__ == "__main__":
    main()
