//! Puts the JavaScript engine (`js-engine/`) into the build when `PHOECORD_JS_ENGINE` names its
//! component. Without it PhoeCord builds the same and only says it cannot run `.js` plugins, so
//! nobody needs the `wasm32-wasip2` target to work on something else.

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
            let packed = zstd::encode_all(wasm.as_slice(), 19).expect("zstd");
            std::fs::write(out.join("js_engine.zst"), packed).expect("cannot write the engine");
            r#"Some(include_bytes!(concat!(env!("OUT_DIR"), "/js_engine.zst")))"#
        }
        None => "None",
    };
    let code = format!(
        "/// The zstd-compressed engine component of this build.\n\
         const BUNDLED: Option<&[u8]> = {code};\n"
    );
    std::fs::write(out.join("js_engine.rs"), code).expect("cannot write js_engine.rs");
}
