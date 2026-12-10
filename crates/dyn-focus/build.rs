//! Compiles `swift/FocusFilter.swift` (the App Intents Focus filter) into
//! `libdynfocus.a` with `xcrun swiftc` and links it, on a macOS host building for
//! macOS. Also writes `DynFocus.swiftconstvalues` beside it for
//! `packaging/bundle.sh` (`appintentsmetadataprocessor`).
//!
//! Otherwise the crate builds its Rust stub (`cfg(dyn_focus_stub)`, same API):
//! - the target is not macOS, or the host is not a Mac (zig has no `swiftc`);
//! - `DYN_FOCUS_SKIP_SWIFT_BUILD` is set (`scripts/check-macos.sh` sets it);
//! - `swiftc` fails (a `cargo:warning` says so; the app runs without a filter).

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(dyn_focus_stub)");
    println!("cargo:rerun-if-changed=swift/FocusFilter.swift");
    println!("cargo:rerun-if-changed=swift/protocols.json");
    println!("cargo:rerun-if-env-changed=DYN_FOCUS_SKIP_SWIFT_BUILD");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let host = std::env::var("HOST").unwrap_or_default();
    let skip = target_os != "macos"
        || !host.ends_with("-apple-darwin")
        || std::env::var_os("DYN_FOCUS_SKIP_SWIFT_BUILD").is_some();
    if skip || !build_swift() {
        println!("cargo:rustc-cfg=dyn_focus_stub");
    }
}

/// Compile and link the Swift filter. False (with a warning) when it cannot.
fn build_swift() -> bool {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86_64") => "x86_64",
        other => {
            println!("cargo:warning=dyn-focus: no Swift build for arch {other:?}; the Focus filter is off");
            return false;
        }
    };
    let triple = format!("{arch}-apple-macos14.0");
    let source = manifest.join("swift/FocusFilter.swift");
    let protocols = manifest.join("swift/protocols.json");
    let lib = out.join("libdynfocus.a");
    let consts = out.join("DynFocus.swiftconstvalues");

    let base = |cmd: &mut Command| {
        cmd.args(["--sdk", "macosx", "swiftc", "-parse-as-library", "-emit-library", "-static", "-O"])
            .args(["-module-name", "DynFocus", "-target", &triple])
            .arg(&source)
            .arg("-o")
            .arg(&lib);
    };
    // The const values feed the App Intents metadata step; an older swiftc without the
    // flags still gets a library (and bundle.sh then warns that the filter has no metadata).
    let mut with_consts = Command::new("xcrun");
    base(&mut with_consts);
    with_consts
        .arg("-emit-const-values-path")
        .arg(&consts)
        .args(["-Xfrontend", "-const-gather-protocols-file", "-Xfrontend"])
        .arg(&protocols);
    let built = run(&mut with_consts) || {
        println!("cargo:warning=dyn-focus: swiftc refused the const-values flags; building without them");
        let mut plain = Command::new("xcrun");
        base(&mut plain);
        run(&mut plain)
    };
    if !built {
        println!("cargo:warning=dyn-focus: swiftc failed; the Focus filter is off in this build");
        return false;
    }

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=dynfocus");
    // AppIntents is macOS 13+; the app's minimum is 14 (LSMinimumSystemVersion).
    println!("cargo:rustc-link-lib=framework=AppIntents");
    println!("cargo:rustc-link-lib=framework=Foundation");
    for dir in swift_runtime_dirs(&triple) {
        println!("cargo:rustc-link-search=native={}", dir.display());
    }
    // The Swift runtime ships with the OS.
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    println!("cargo:rustc-env=DYN_FOCUS_CONSTVALUES={}", consts.display());
    true
}

fn run(cmd: &mut Command) -> bool {
    match cmd.status() {
        Ok(s) => s.success(),
        Err(e) => {
            println!("cargo:warning=dyn-focus: cannot run xcrun: {e}");
            false
        }
    }
}

/// Where the Swift runtime and compatibility libraries live for `triple`
/// (`swiftc -print-target-info`), plus the OS copy.
fn swift_runtime_dirs(triple: &str) -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from("/usr/lib/swift")];
    let info = Command::new("xcrun")
        .args(["--sdk", "macosx", "swiftc", "-print-target-info", "-target", triple])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok());
    if let Some(paths) = info.as_ref().and_then(|v| v.get("paths")) {
        if let Some(list) = paths.get("runtimeLibraryPaths").and_then(|v| v.as_array()) {
            dirs.extend(list.iter().filter_map(|p| p.as_str()).map(PathBuf::from));
        }
        if let Some(res) = paths.get("runtimeResourcePath").and_then(|v| v.as_str()) {
            dirs.push(Path::new(res).join("macosx"));
        }
    }
    dirs.dedup();
    dirs
}
