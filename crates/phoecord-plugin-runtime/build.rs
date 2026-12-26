//! Puts the JavaScript engine (`js-engine/`) into the build when `PHOECORD_JS_ENGINE` names its
//! component. Without it PhoeCord builds the same and only says it cannot run `.js` plugins, so
//! nobody needs the `wasm32-wasip2` target to work on something else.

use sha2::{Digest, Sha256};
use std::path::PathBuf;

fn main() {
    println!("cargo::rerun-if-env-changed=PHOECORD_JS_ENGINE");
    println!("cargo::rerun-if-changed=build.rs");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let code = match std::env::var_os("PHOECORD_JS_ENGINE").filter(|p| !p.is_empty()) {
        Some(path) => {
            let path = PathBuf::from(path);
            println!("cargo::rerun-if-changed={}", path.display());
            let wasm = std::fs::read(&path)
                .unwrap_or_else(|e| panic!("PHOECORD_JS_ENGINE: {}: {e}", path.display()));
            // An empty or cut file must not become a release that cannot run `.js` plugins.
            assert!(
                wasm.starts_with(b"\0asm") && wasm.len() > 1 << 20,
                "PHOECORD_JS_ENGINE: {} is not the engine",
                path.display()
            );
            // The hash first: it names the compiled cache without unpacking, and the release looks
            // for it in every program (`scripts/package/check-js-engine.py`).
            let mut packed = Sha256::digest(&wasm).to_vec();
            packed.extend(zstd::encode_all(wasm.as_slice(), 19).expect("zstd"));
            std::fs::write(out.join("js_engine.bin"), packed).expect("cannot write the engine");
            r#"Some(include_bytes!(concat!(env!("OUT_DIR"), "/js_engine.bin")))"#
        }
        None => "None",
    };
    let code = format!(
        "/// The engine component of this build: its SHA-256, then the component, zstd-compressed.\n\
         const BUNDLED: Option<&[u8]> = {code};\n"
    );
    std::fs::write(out.join("js_engine.rs"), code).expect("cannot write js_engine.rs");
}
