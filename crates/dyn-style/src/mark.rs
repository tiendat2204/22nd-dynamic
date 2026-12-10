//! Vector marks the apps draw from SVG path data instead of a system glyph:
//! the island's UI icons (`crate::phosphor`), the AI agents' brand marks
//! (`crate::brand`) and the developer tools' logos (`crate::logo`). One
//! lookup for both apps: a glyph name (SF Symbol name or a mark's token)
//! → [`Mark`], whose segments each app turns into its own path (`CGPath` /
//! `NSBezierPath` on macOS, `ID2D1PathGeometry` on Windows).

use crate::brand::{Brand, Seg};
use crate::logo::Logo;
use crate::phosphor::Icon;

/// Side of the box a Phosphor icon is drawn in, relative to the glyph's
/// point size: Phosphor draws inside a 16-unit margin of its 256 box, an SF
/// Symbol's glyph fills about the point size, so the box is a little
/// larger to land at the same optical size.
pub const ICON_SCALE: f64 = 1.25;

/// A drawable mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// A UI icon, drawn in the current tint (a template).
    Icon(Icon),
    /// An AI tool's brand mark, in its own colour.
    Brand(Brand),
    /// A developer tool's logo, in its own colour.
    Logo(Logo),
}

impl Mark {
    /// The mark a glyph name stands for: a mark's token (`ph:…`,
    /// `brand:…`, `logo:…`), or an SF Symbol name Phosphor replaces.
    /// `None`: a system glyph.
    pub fn resolve(name: &str) -> Option<Mark> {
        Mark::from_token(name).or_else(|| Icon::for_symbol(name).map(Mark::Icon))
    }

    /// The mark a token names (`ph:…`, `brand:…`, `logo:…`; [`key`](Self::key)),
    /// never a plain word: a text surface showing "timer" stays text.
    pub fn from_token(token: &str) -> Option<Mark> {
        Icon::from_token(token)
            .map(Mark::Icon)
            .or_else(|| Brand::from_token(token).map(Mark::Brand))
            .or_else(|| Logo::from_token(token).map(Mark::Logo))
    }

    /// As [`resolve`](Self::resolve), for a glyph drawn at a variable value
    /// (the volume HUD's level).
    pub fn resolve_level(name: &str, value: f64) -> Option<Mark> {
        Icon::for_level(name, value).map(Mark::Icon).or_else(|| Mark::resolve(name))
    }

    /// Side of the path's view box.
    pub const fn view_box(self) -> f64 {
        match self {
            Mark::Icon(_) => crate::phosphor::VIEW_BOX,
            Mark::Brand(_) => crate::brand::VIEW_BOX,
            Mark::Logo(_) => crate::logo::VIEW_BOX,
        }
    }

    /// Side of the box to draw in for a glyph of `points`.
    pub fn side(self, points: f64) -> f64 {
        match self {
            Mark::Icon(i) => (points * ICON_SCALE * i.optical()).round(),
            Mark::Brand(_) | Mark::Logo(_) => points,
        }
    }

    pub fn segments(self) -> Vec<Seg> {
        match self {
            Mark::Icon(i) => i.segments(),
            Mark::Brand(b) => b.segments(),
            Mark::Logo(l) => l.segments(),
        }
    }

    /// The path fills even-odd (else nonzero, SVG's default).
    pub const fn even_odd(self) -> bool {
        matches!(self, Mark::Brand(b) if b.even_odd())
    }

    /// The mark's own colour, or `None`: drawn in the current tint.
    pub fn color(self, high_contrast: bool) -> Option<(f64, f64, f64)> {
        match self {
            Mark::Icon(_) => None,
            Mark::Brand(b) => Some(b.tint(high_contrast)),
            Mark::Logo(l) => Some(l.tint(high_contrast)),
        }
    }

    /// A cache key part: what the drawing depends on besides the size.
    pub fn key(self) -> String {
        match self {
            Mark::Icon(i) => i.token(),
            Mark::Brand(b) => b.token().to_string(),
            Mark::Logo(l) => l.token(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_resolve() {
        assert_eq!(Mark::resolve("play.fill"), Some(Mark::Icon(Icon::PlayFill)));
        assert_eq!(Mark::resolve("ph:play-fill"), Some(Mark::Icon(Icon::PlayFill)));
        assert_eq!(Mark::resolve("brand:claude"), Some(Mark::Brand(Brand::Claude)));
        assert_eq!(Mark::resolve("logo:vite"), Some(Mark::Logo(Logo::Vite)));
        assert_eq!(Mark::resolve("airpods"), None);
        assert_eq!(Mark::resolve("logo:nope"), None);
        // Tokens only: a plain word is never a mark.
        assert_eq!(Mark::from_token("timer"), None);
        for m in [Mark::Icon(Icon::TimerBold), Mark::Brand(Brand::Codex), Mark::Logo(Logo::Vite)] {
            assert_eq!(Mark::from_token(&m.key()), Some(m));
        }
        assert_eq!(Mark::resolve_level("speaker.wave.3.fill", 0.1), Some(Mark::Icon(Icon::SpeakerLowFill)));
    }

    #[test]
    fn colours_and_boxes() {
        assert_eq!(Mark::Icon(Icon::PlayFill).color(false), None);
        assert_eq!(Mark::Logo(Logo::Next).color(false), Some((1.0, 1.0, 1.0)));
        assert_eq!(Mark::Icon(Icon::PlayFill).view_box(), 256.0);
        assert_eq!(Mark::Logo(Logo::Vite).view_box(), 24.0);
        assert_eq!(Mark::Icon(Icon::PlayFill).side(14.0), 18.0);
        assert_eq!(Mark::Brand(Brand::Claude).side(14.0), 14.0);
        assert!(Mark::Brand(Brand::Codex).even_odd());
        assert!(!Mark::Icon(Icon::PlayFill).even_odd());
    }
}
