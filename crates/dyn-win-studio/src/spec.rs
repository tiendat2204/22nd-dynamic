//! Pure parts of the Studio: sections and numeric control specs.
//!
//! Nothing here touches Win32, so it is unit-tested on any platform.

use dyn_settings::i18n::{t_in, Language};

// ------------------------------------------------------------------ sections

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Glass,
    Island,
    Lyrics,
    Media,
    System,
    Agents,
    About,
    /// Not in the sidebar: opened by the What's New card and Studio › About.
    WhatsNew,
    /// Not in the sidebar: the first-run setup (`dyn_onboard::Flow`).
    Welcome,
}

impl Section {
    /// Pages opened by name only (no sidebar row).
    pub const HIDDEN: [Section; 2] = [Self::WhatsNew, Self::Welcome];

    pub const ALL: [Section; 7] = [Self::Glass, Self::Island, Self::Lyrics, Self::Media, Self::System, Self::Agents, Self::About];

    /// i18n key of the section's title.
    pub fn title_key(self) -> &'static str {
        match self {
            Self::Glass => "section.glass",
            Self::Island => "section.island",
            Self::Lyrics => "section.lyrics",
            Self::Media => "section.media",
            Self::System => "section.system",
            Self::Agents => "section.agents",
            Self::About => "section.about",
            Self::WhatsNew => "section.whatsnew",
            Self::Welcome => "onboard.about.tour",
        }
    }

    pub fn title(self, lang: Language) -> &'static str {
        t_in(lang, self.title_key())
    }

    /// Position in [`Section::ALL`] (the navigation order); `usize::MAX`
    /// (no sidebar selection) for a [`Section::HIDDEN`] page.
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(usize::MAX)
    }

    /// Parse "glass" | "island" | "lyrics" | "media" | "system" | "about" (case-insensitive).
    pub fn parse(name: &str) -> Option<Section> {
        let name = name.trim();
        Self::ALL.iter().chain(Self::HIDDEN.iter()).copied().find(|s| format!("{s:?}").eq_ignore_ascii_case(name))
    }
}

// ------------------------------------------------------------------ numeric specs

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Percent,
    Times,
    /// i18n key of the unit text (`unit.ms`, `unit.s`, `unit.px`).
    Key(&'static str),
}

/// Range and display format of a numeric setting. Display value = stored value × `scale`.
///
/// A trackbar drives it in integer steps of `10^-decimals` display units.
#[derive(Clone, Copy, Debug)]
pub struct NumSpec {
    pub min: f64,
    pub max: f64,
    pub decimals: usize,
    pub scale: f64,
    pub unit: Unit,
}

impl NumSpec {
    /// Stored value → display value, rounded to the displayed precision.
    pub fn display(&self, v: f64) -> f64 {
        round_to(v * self.scale, self.decimals)
    }

    /// Stored value → text without unit ("55", "0.22", never "-0.0").
    pub fn format(&self, v: f64) -> String {
        let d = self.display(v);
        let s = format!("{d:.*}", self.decimals);
        if d == 0.0 {
            s.trim_start_matches('-').to_string()
        } else {
            s
        }
    }

    /// Unit text in `lang` ("%", "×", "ms", …).
    pub fn unit_text(&self, lang: Language) -> &'static str {
        match self.unit {
            Unit::Percent => "%",
            Unit::Times => "×",
            Unit::Key(k) => t_in(lang, k),
        }
    }

    /// "55%", "1.00×", "90 ms".
    pub fn format_with_unit(&self, v: f64, lang: Language) -> String {
        let sep = match self.unit {
            Unit::Percent | Unit::Times => "",
            Unit::Key(_) => " ",
        };
        format!("{}{sep}{}", self.format(v), self.unit_text(lang))
    }

    /// Display value → stored value, snapped to the displayed precision and clamped.
    pub fn store(&self, display: f64) -> f64 {
        let lo = self.min * self.scale;
        let hi = self.max * self.scale;
        round_to(display.clamp(lo, hi), self.decimals) / self.scale
    }

    /// Highest trackbar position (the trackbar runs `0..=steps`).
    pub fn steps(&self) -> i32 {
        ((self.max - self.min) * self.scale * self.precision()).round() as i32
    }

    /// Stored value → trackbar position.
    pub fn pos_of(&self, v: f64) -> i32 {
        let lo = self.min * self.scale;
        let d = (v * self.scale).clamp(lo, self.max * self.scale);
        ((d - lo) * self.precision()).round() as i32
    }

    /// Trackbar position → stored value (clamped).
    pub fn value_at(&self, pos: i32) -> f64 {
        let pos = pos.clamp(0, self.steps());
        self.store(self.min * self.scale + f64::from(pos) / self.precision())
    }

    /// Trackbar steps per display unit.
    fn precision(&self) -> f64 {
        10f64.powi(self.decimals as i32)
    }
}

fn round_to(v: f64, decimals: usize) -> f64 {
    let p = 10f64.powi(decimals as i32);
    (v * p).round() / p
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERCENT: NumSpec = NumSpec { min: 0.0, max: 1.0, decimals: 0, scale: 100.0, unit: Unit::Percent };
    const OFFSET1: NumSpec = NumSpec { min: -5.0, max: 5.0, decimals: 1, scale: 1.0, unit: Unit::Key("unit.s") };
    const OFFSET2: NumSpec = NumSpec { min: -5.0, max: 5.0, decimals: 2, scale: 1.0, unit: Unit::Key("unit.s") };
    const SIZE: NumSpec = NumSpec { min: 0.85, max: 1.25, decimals: 2, scale: 1.0, unit: Unit::Times };
    const DELAY: NumSpec = NumSpec { min: 0.0, max: 600.0, decimals: 0, scale: 1.0, unit: Unit::Key("unit.ms") };
    const WIDTH: NumSpec = NumSpec { min: 160.0, max: 520.0, decimals: 0, scale: 1.0, unit: Unit::Key("unit.px") };
    const SPEED: NumSpec = NumSpec { min: 0.3, max: 2.5, decimals: 1, scale: 1.0, unit: Unit::Times };
    const ALL: [NumSpec; 7] = [PERCENT, OFFSET1, OFFSET2, SIZE, DELAY, WIDTH, SPEED];

    #[test]
    fn percent_display_and_store() {
        assert_eq!(PERCENT.display(0.554), 55.0);
        assert_eq!(PERCENT.format(0.554), "55");
        assert_eq!(PERCENT.store(55.4), 0.55);
        assert_eq!(PERCENT.store(150.0), 1.0);
        assert_eq!(PERCENT.store(-3.0), 0.0);
    }

    #[test]
    fn format_never_shows_negative_zero() {
        assert_eq!(OFFSET1.format(-0.01), "0.0");
        assert_eq!(OFFSET1.format(-1.25), "-1.3");
        assert_eq!(OFFSET2.format(0.22), "0.22");
        assert_eq!(SIZE.format(1.0), "1.00");
    }

    #[test]
    fn store_clamps_to_the_range() {
        assert_eq!(OFFSET1.store(-9.0), -5.0);
        assert_eq!(OFFSET1.store(9.0), 5.0);
        assert_eq!(SIZE.store(2.0), 1.25);
        assert_eq!(SIZE.store(0.1), 0.85);
        assert_eq!(DELAY.store(90.4), 90.0);
    }

    #[test]
    fn units_follow_the_language() {
        assert_eq!(PERCENT.format_with_unit(0.55, Language::En), "55%");
        assert_eq!(SIZE.format_with_unit(1.0, Language::En), "1.00×");
        assert_eq!(DELAY.format_with_unit(90.0, Language::En), "90 ms");
        assert_eq!(OFFSET1.format_with_unit(-0.5, Language::En), "-0.5 s");
        assert_eq!(OFFSET1.format_with_unit(-0.5, Language::Vi), "-0.5 giây");
        assert_eq!(DELAY.format_with_unit(90.0, Language::Zh), "90 毫秒");
        assert_eq!(WIDTH.format_with_unit(300.0, Language::En), "300 pt");
    }

    #[test]
    fn trackbar_range_matches_the_display_precision() {
        assert_eq!(PERCENT.steps(), 100);
        assert_eq!(OFFSET1.steps(), 100);
        assert_eq!(OFFSET2.steps(), 1000);
        assert_eq!(SIZE.steps(), 40);
        assert_eq!(DELAY.steps(), 600);
        assert_eq!(WIDTH.steps(), 360);
        assert_eq!(SPEED.steps(), 22);
    }

    #[test]
    fn trackbar_ends_map_to_min_and_max() {
        for s in ALL {
            assert_eq!(s.value_at(0), s.store(s.min * s.scale));
            assert_eq!(s.value_at(s.steps()), s.store(s.max * s.scale));
            assert_eq!(s.pos_of(s.min), 0);
            assert_eq!(s.pos_of(s.max), s.steps());
        }
    }

    #[test]
    fn trackbar_positions_round_trip() {
        for s in ALL {
            for pos in 0..=s.steps() {
                let v = s.value_at(pos);
                assert_eq!(s.pos_of(v), pos, "{s:?} pos {pos} -> {v}");
                assert!(v >= s.min - 1e-9 && v <= s.max + 1e-9, "{s:?} pos {pos} -> {v} out of range");
            }
        }
    }

    #[test]
    fn trackbar_values_outside_the_range_are_clamped() {
        assert_eq!(PERCENT.pos_of(2.0), 100);
        assert_eq!(PERCENT.pos_of(-1.0), 0);
        assert_eq!(PERCENT.value_at(-5), 0.0);
        assert_eq!(PERCENT.value_at(500), 1.0);
    }

    #[test]
    fn known_positions() {
        assert_eq!(PERCENT.value_at(72), 0.72);
        assert_eq!(PERCENT.pos_of(0.7), 70);
        assert_eq!(OFFSET1.value_at(50), 0.0);
        assert_eq!(OFFSET2.pos_of(0.22), 522);
        assert_eq!(SIZE.pos_of(1.0), 15);
        assert_eq!(SPEED.pos_of(1.0), 7);
    }

    #[test]
    fn section_names_parse_case_insensitively() {
        assert_eq!(Section::parse("glass"), Some(Section::Glass));
        assert_eq!(Section::parse("Island"), Some(Section::Island));
        assert_eq!(Section::parse("LYRICS"), Some(Section::Lyrics));
        assert_eq!(Section::parse("media"), Some(Section::Media));
        assert_eq!(Section::parse("system"), Some(Section::System));
        assert_eq!(Section::parse("about"), Some(Section::About));
        assert_eq!(Section::parse(" about "), Some(Section::About));
        assert_eq!(Section::parse("nope"), None);
        assert_eq!(Section::parse(""), None);
        assert_eq!(Section::parse("whatsnew"), Some(Section::WhatsNew));
        assert_eq!(Section::parse("welcome"), Some(Section::Welcome));
        assert_eq!(Section::WhatsNew.index(), usize::MAX, "no sidebar row");
    }

    #[test]
    fn sections_are_indexed_in_navigation_order() {
        for (i, s) in Section::ALL.iter().enumerate() {
            assert_eq!(s.index(), i);
        }
        assert_eq!(Section::Glass.title(Language::En), "Glass");
        assert_eq!(Section::Lyrics.title(Language::Vi), "Lời bài hát");
        assert_eq!(Section::About.title(Language::Zh), "关于");
    }
}
