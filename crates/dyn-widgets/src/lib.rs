//! Platform-neutral logic behind the expanded island's widget tabs.
//!
//! * [`timer`] — the Focus timer state machine. It never reads a clock or
//!   starts a thread: the host passes an [`std::time::Instant`] into every call
//!   and asks [`timer::FocusTimer::next_wake`] when it next needs to redraw, so
//!   it can arm a single one-shot timer instead of polling.
//! * [`shelf`] — the File Drop Shelf: a short, persisted, de-duplicated list of
//!   file paths (newest first), with atomic JSON persistence.
//!
//! Both mirror the macOS widgets in `app/src/widgets/` so every platform
//! behaves the same; neither depends on a UI toolkit.

pub mod shelf;
pub mod timer;
