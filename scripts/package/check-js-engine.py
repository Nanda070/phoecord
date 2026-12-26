#!/usr/bin/env python3
"""Stops a release whose programs cannot run `.js` plugins.

    python3 -I scripts/package/check-js-engine.py <engine.wasm> <program> [<program> ...]

A build without PHOECORD_JS_ENGINE works and only refuses such plugins, so nothing else would tell.
`crates/phoecord-plugin-runtime/build.rs` puts the engine's SHA-256 before the engine itself: every
program must hold the hash of this very file.
"""

import hashlib
import sys


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__)
        return 2
    with open(sys.argv[1], "rb") as f:
        digest = hashlib.sha256(f.read()).digest()
    missing = 0
    for path in sys.argv[2:]:
        with open(path, "rb") as f:
            found = digest in f.read()
        print(f"{path}: {'has the JavaScript engine' if found else 'NO JavaScript engine'}")
        if not found:
            print(f"::error::{path} was built without the JavaScript engine")
            missing += 1
    return 1 if missing else 0


if __name__ == "__main__":
    sys.exit(main())
