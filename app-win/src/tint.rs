//! Album-art accent on Windows: the artwork is decoded and scaled to a tiny
//! [`SIDE`]×[`SIDE`] RGBA sample with WIC
//! ([`crate::render::Renderer::thumbnail_rgba`]); the colour vote itself is
//! shared with macOS ([`dyn_core::tint`]).

pub use dyn_core::tint::dominant;

/// Side of the WIC sample the colour vote runs on.
pub const SIDE: u32 = dyn_core::tint::SIDE as u32;
