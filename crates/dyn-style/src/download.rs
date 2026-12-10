//! What a download says, the same on both platforms (Rex's status
//! vocabulary, [`crate::status`]):
//!
//! - running is [`Status::Working`]: a progress (the macOS ring, the Windows
//!   bar) in system blue with the percentage, or the bytes so far while the
//!   size is unknown. Not the attention blue: a download never waits for
//!   the user.
//! - finished is [`Status::Done`]: the status's checkmark card, "Downloaded"
//!   over the file name and the click hint; a click shows the file.
//! - cancelled just goes (the user did it: not an `Error`).

use crate::status::Status;

/// The status a download in flight reads as. Documentation of the mapping
/// only: the running pill is not given it (a statused arrival becomes the
/// alert card); it is drawn with [`TINT`] and its progress instead.
pub const RUNNING: Status = Status::Working;
/// The status of a finished download.
pub const FINISHED: Status = Status::Done;

/// Dark-mode system blue: the running download's glyph and progress.
pub const TINT: (f64, f64, f64) = (0.04, 0.52, 1.0);
/// The running download's glyph on its own (the Windows bar pill).
pub const ICON: &str = "arrow.down.circle";
/// The same glyph inside a drawn progress ring (macOS): the ring is its circle.
pub const RING_ICON: &str = "arrow.down";

/// i18n key of the name a download shows before it has one (Chrome's
/// "Unconfirmed …" file).
pub const UNNAMED_KEY: &str = "island.download.unnamed";
/// i18n key of the finished card's title.
pub const FINISHED_KEY: &str = "island.download.finished";
/// i18n key of the finished card's click hint (a `.win` row names the
/// folder instead of Finder).
pub const REVEAL_KEY: &str = "island.download.reveal";

/// The finished card: [`FINISHED`]'s glyph and title; its subtitle is the
/// file's [`name`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DoneCard {
    pub status: Status,
    pub icon: &'static str,
    pub title_key: &'static str,
}

pub const DONE_CARD: DoneCard = DoneCard { status: FINISHED, icon: FINISHED.symbol(), title_key: FINISHED_KEY };

/// The file's name as shown, or `unnamed` (the [`UNNAMED_KEY`] text) while it has none.
pub fn name<'a>(name: &'a str, unnamed: &'a str) -> &'a str {
    match name.trim() {
        "" => unnamed,
        n => n,
    }
}

/// Characters of a file name a download shows before it is cut short.
pub const NAME_MAX: usize = 40;

/// `name` cut to `max` characters, ending in an ellipsis (so the Done
/// card's click hint after it is never the part that gets truncated).
pub fn short_name(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        name.to_string()
    } else {
        format!("{}…", name.chars().take(max.saturating_sub(1)).collect::<String>())
    }
}

/// The finished card's subtitle: the file's name, then the click hint.
pub fn done_subtitle(name: &str, hint: &str) -> String {
    format!("{name} \u{00B7} {hint}")
}

/// `0.456` → `"46%"`.
pub fn percent_label(p: f32) -> String {
    format!("{}%", crate::text::level_value(p))
}

/// How the platform's file manager counts bytes: Finder in powers of 1000,
/// Explorer in powers of 1024 (both say "KB").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Units {
    Decimal,
    Binary,
}

/// Bytes so far, while the size is unknown: "512 B", "38 KB", "12.3 MB", "1.24 GB".
pub fn bytes_label(b: u64, units: Units) -> String {
    let k = match units {
        Units::Decimal => 1000.0,
        Units::Binary => 1024.0,
    };
    let f = b as f64;
    if f < k {
        format!("{b} B")
    } else if f < k * k {
        format!("{:.0} KB", f / k)
    } else if f < k * k * k {
        format!("{:.1} MB", f / (k * k))
    } else {
        format!("{:.2} GB", f / (k * k * k))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_speaks_the_status_vocabulary() {
        assert_eq!(RUNNING, Status::Working);
        assert_eq!((DONE_CARD.status, DONE_CARD.icon), (Status::Done, "checkmark.circle.fill"));
        assert_eq!(DONE_CARD.title_key, FINISHED_KEY);
        // Running is not the "needs you" blue.
        assert_ne!(TINT, crate::status::ATTENTION_BLUE);
        for k in [UNNAMED_KEY, FINISHED_KEY, REVEAL_KEY] {
            assert!(dyn_settings::i18n::has_key(k), "{k}");
        }
    }

    #[test]
    fn names_fall_back_while_unnamed() {
        assert_eq!(name(" a.zip ", "Download"), "a.zip");
        assert_eq!(name("  ", "Download"), "Download");
        assert_eq!(done_subtitle("a.zip", "Click to show in Finder"), "a.zip · Click to show in Finder");
    }

    #[test]
    fn long_names_are_cut_with_an_ellipsis() {
        assert_eq!(short_name("a.zip", NAME_MAX), "a.zip");
        let exact = "x".repeat(NAME_MAX);
        assert_eq!(short_name(&exact, NAME_MAX), exact);
        let long = format!("{}.dmg", "Tệp".repeat(20));
        let s = short_name(&long, NAME_MAX);
        assert_eq!(s.chars().count(), NAME_MAX);
        assert!(s.ends_with('…') && long.starts_with(s.trim_end_matches('…')));
        assert_eq!(short_name("abcd", 3), "ab…");
        assert_eq!(short_name("x", 0), "…");
    }

    #[test]
    fn labels_read_the_same_on_both_platforms() {
        assert_eq!(percent_label(0.0), "0%");
        assert_eq!(percent_label(0.454), "45%");
        assert_eq!(percent_label(0.996), "100%");
        assert_eq!(percent_label(2.0), "100%");
        assert_eq!(bytes_label(512, Units::Binary), "512 B");
        assert_eq!(bytes_label(38 * 1024, Units::Binary), "38 KB");
        assert_eq!(bytes_label(12_900_000, Units::Binary), "12.3 MB");
        assert_eq!(bytes_label(1_331_439_862, Units::Binary), "1.24 GB");
        assert_eq!(bytes_label(850_000, Units::Decimal), "850 KB");
        assert_eq!(bytes_label(12_340_000, Units::Decimal), "12.3 MB");
        assert_eq!(bytes_label(1_260_000_000, Units::Decimal), "1.26 GB");
        assert_eq!(bytes_label(999, Units::Decimal), "999 B");
    }
}
