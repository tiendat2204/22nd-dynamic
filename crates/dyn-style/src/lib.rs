//! Design tokens shared by the macOS and Windows apps: springs and their
//! maths, animation timings, text roles, rim / glint / shadow specs, island
//! layout, the glass look, and the pure long-title (marquee) and
//! shared-element morph decisions. Pure — no platform types — so it is unit-tested
//! on every host and both apps stay visually in step.

pub mod agent;
pub mod alert;
pub mod calendar;
pub mod dev;
pub mod dev_page;
pub mod brand;
pub mod download;
pub mod focus;
pub mod gesture;
pub mod glass;
pub mod layout;
pub mod look;
pub mod logo;
pub mod lyric_scroll;
pub mod mark;
pub mod marquee;
pub mod morph;
pub mod pair;
pub mod phosphor;
pub mod pin;
pub mod position;
pub mod quota;
pub mod roll;
pub mod speech;
pub mod split;
pub mod spring;
pub mod status;
pub mod symbol;
pub mod sysmon;
pub mod text;
pub mod timing;
pub mod update;

pub use glass::{darkening, GlassLook, TINT_ALPHA_SCALE};
pub use spring::{motion, springs_for, Motion, MotionStyle, Spring, SpringTrack, Springs};
pub use text::{TextRole, TextStyle, Weight};
