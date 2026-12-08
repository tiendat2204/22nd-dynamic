//! Builds the vendored mediaremote-adapter helper (framework + test client +
//! perl script) into `$OUT_DIR/media-helper` and bakes that path into the crate
//! as `DYN_MEDIA_BUILD_HELPER_DIR` for development runs.
//!
//! Set `DYN_MEDIA_SKIP_HELPER_BUILD=1` to skip (e.g. CI without clang); the
//! crate still compiles and falls back to AppleScript at runtime.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("media-helper");
    println!("cargo:rerun-if-changed=helper/build-helper.sh");
    println!("cargo:rerun-if-changed=vendor/mediaremote-adapter");
    println!("cargo:rerun-if-env-changed=DYN_MEDIA_SKIP_HELPER_BUILD");
    println!("cargo:rustc-env=DYN_MEDIA_BUILD_HELPER_DIR={}", out.display());

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "macos" || std::env::var_os("DYN_MEDIA_SKIP_HELPER_BUILD").is_some() {
        return;
    }

    let script = manifest.join("helper/build-helper.sh");
    let status = Command::new("/bin/sh")
        .arg(&script)
        .arg(&out)
        .status()
        .expect("failed to run helper/build-helper.sh");
    if !status.success() {
        panic!("building the media helper failed ({status}); set DYN_MEDIA_SKIP_HELPER_BUILD=1 to skip");
    }
}
