//! Windows build glue for the `22nd-dynamic-win` binary.
//!
//! 1. **Manifest** (`app.manifest`: per-monitor-v2 DPI awareness, Windows 10/11
//!    supportedOS, Common Controls v6, asInvoker). The MSVC linker embeds it
//!    directly (`/MANIFEST:EMBED` + `/MANIFESTINPUT`), `/MANIFESTUAC:NO`
//!    because the manifest carries its own `trustInfo`.
//! 2. **Icon + VERSIONINFO** (`res/app.rc`, `res/app.ico`). The `.rc` is a
//!    template: the version comes from `CARGO_PKG_VERSION`, so this script
//!    fills it in, writes it to `OUT_DIR` and compiles it with `rc.exe`
//!    (via the `embed-resource` crate). The icon is resource id 1.
//!
//! The `.rc` deliberately has no `RT_MANIFEST`, so there is only one manifest.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=res/app.rc");
    println!("cargo:rerun-if-changed=res/app.ico");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os != "windows" {
        return;
    }
    if env != "msvc" {
        println!("cargo:warning=app.manifest and the icon/version resource are only embedded with the MSVC toolchain");
        return;
    }
    let manifest_dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());

    // ---- manifest
    let manifest = manifest_dir.join("app.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");

    // ---- icon + version resource
    #[cfg(windows)]
    embed_resources(&manifest_dir);
}

#[cfg(windows)]
fn embed_resources(manifest_dir: &std::path::Path) {
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let num = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u16>().ok()).unwrap_or(0);
    let version_comma = format!(
        "{},{},{},0",
        num("CARGO_PKG_VERSION_MAJOR"),
        num("CARGO_PKG_VERSION_MINOR"),
        num("CARGO_PKG_VERSION_PATCH"),
    );
    // rc.exe treats `\` as an escape inside strings; forward slashes are fine.
    let icon = manifest_dir.join("res").join("app.ico").display().to_string().replace('\\', "/");

    let template = std::fs::read_to_string(manifest_dir.join("res").join("app.rc")).expect("read res/app.rc");
    let rc = template
        .replace("@ICON@", &icon)
        .replace("@VERSION_COMMA@", &version_comma)
        .replace("@VERSION@", &version);

    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let rc_path = out_dir.join("app.rc");
    std::fs::write(&rc_path, rc).expect("write generated app.rc");

    embed_resource::compile(&rc_path, embed_resource::NONE)
        .manifest_required()
        .expect("compile res/app.rc with rc.exe (is the Windows SDK installed?)");
}
