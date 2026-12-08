//! Embeds `app.manifest` (per-monitor-v2 DPI awareness, Windows 10/11
//! supportedOS, Common Controls v6, asInvoker) into the Windows binary.
//!
//! The MSVC linker does it directly (`/MANIFEST:EMBED` + `/MANIFESTINPUT`), so
//! no resource compiler or extra crate is needed. `/MANIFESTUAC:NO` because
//! the manifest carries its own `trustInfo`.

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os != "windows" {
        return;
    }
    if env != "msvc" {
        println!("cargo:warning=app.manifest is only embedded with the MSVC toolchain");
        return;
    }
    let manifest = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("app.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
}
