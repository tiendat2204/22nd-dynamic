//! The settings model and UI strings shared by every platform build of 22nd Dynamic.
//!
//! * [`config`] — the persisted [`Config`] (JSON on disk, lenient loading, clamping).
//! * [`i18n`] — the string table (English, Vietnamese, Simplified Chinese) and [`i18n::t_in`].
//! * [`search`] — the Studio search matcher (both Studios).
//! * [`portable`] — settings export / import (a file the user keeps or moves).
//!
//! No UI toolkit appears here. Platform glue (main-thread state, change
//! notification, "current language", the settings window) lives in each app.

pub mod config;
pub mod i18n;
pub mod portable;
pub mod search;

pub use config::{
    format_clock, track_key, Accent, Align, Calendar, Config, Dock, Glass, GlassPreset, HudStyle, Island, Language,
    Lyrics, Media, MotionSettings, MotionStyle, MultiActivity, IslandStyle, PillWidth, Position, System, TempUnit, Transition,
    VisualizerStyle, Weather,
};
