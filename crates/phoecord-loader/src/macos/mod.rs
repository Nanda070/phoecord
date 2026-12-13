//! The loader on macOS (P.89): `libphoecord_loader.dylib`, inserted into a re-signed copy of
//! Discord Phoenix by `phoecord launch` with `DYLD_INSERT_LIBRARIES` (Phoenix itself is signed
//! with the hardened runtime, which ignores that variable).
//!
//! How it maps onto the other loaders:
//!
//! | Windows | Linux | macOS |
//! |:--|:--|:--|
//! | `DllMain` | an `.init_array` constructor | a `__mod_init_func` constructor |
//! | `retour` (x86-64) | `linux::detour` (x86-64) | [`relocate`] + `detour` (arm64) |
//!
//! The parsing parts build on every OS and are tested there.

pub mod relocate;

#[cfg(target_os = "macos")]
pub mod mach;
#[cfg(target_os = "macos")]
pub mod memory;
