//! 22nd Dynamic — a native macOS Dynamic Island.
//!
//! macOS only: on other targets this binary is an empty stub, so the workspace
//! (which also holds the Windows app, `app-win`) checks everywhere.

#[cfg(target_os = "macos")]
mod accessibility;
#[cfg(target_os = "macos")]
mod agents;
#[cfg(target_os = "macos")]
mod app;
#[cfg(target_os = "macos")]
mod backends;
#[cfg(target_os = "macos")]
mod controller;
#[cfg(target_os = "macos")]
mod dev;
#[cfg(target_os = "macos")]
mod dev_page;
#[cfg(target_os = "macos")]
mod digits;
#[cfg(target_os = "macos")]
mod dock;
#[cfg(target_os = "macos")]
mod fx;
#[cfg(any(target_os = "macos", test))]
mod gestures;
#[cfg(any(target_os = "macos", test))]
mod glance;
#[cfg(target_os = "macos")]
mod hot;
#[cfg(target_os = "macos")]
mod input;
#[cfg(target_os = "macos")]
mod island;
#[cfg(target_os = "macos")]
mod marquee;
#[cfg(target_os = "macos")]
mod meeting;
#[cfg(target_os = "macos")]
mod morph;
#[cfg(target_os = "macos")]
mod motion;
#[cfg(any(target_os = "macos", test))]
mod polish;
#[cfg(target_os = "macos")]
mod power;
#[cfg(target_os = "macos")]
mod privacy_cue;
#[cfg(target_os = "macos")]
mod ring;
#[cfg(target_os = "macos")]
mod screen;
#[cfg(target_os = "macos")]
mod shape;
#[cfg(target_os = "macos")]
mod split;
#[cfg(target_os = "macos")]
mod tint;
#[cfg(target_os = "macos")]
mod update;
#[cfg(target_os = "macos")]
mod onboarding;
#[cfg(any(target_os = "macos", test))]
mod pair_view;
#[cfg(target_os = "macos")]
mod widgets;
#[cfg(target_os = "macos")]
mod settings;
#[cfg(target_os = "macos")]
mod single;

#[cfg(target_os = "macos")]
fn main() {
    app::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {}
