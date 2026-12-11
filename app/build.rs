//! Adds `/usr/lib/swift` to the app binary's rpath on macOS.
//!
//! `dyn-focus` links a static Swift library, so the binary loads
//! `@rpath/libswift_Concurrency.dylib` (and other Swift runtime libraries). The
//! runtime ships with macOS under `/usr/lib/swift`. Cargo applies
//! `cargo:rustc-link-arg` only to the targets of the package that prints it, so the
//! `-rpath` in dyn-focus's build script never reaches this binary. Without the rpath,
//! dyld refuses to start the app ("no LC_RPATH's found"). That broke 0.3.3 and 0.3.4.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,/usr/lib/swift");
    }
}
