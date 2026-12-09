//! The compact equalizer driven by the sound: five spectrum bands
//! (`Event::Spectrum`, bass .. treble, each 0..=1, at most ~30 Hz) become the
//! four bar heights ("bars" style) or the swell of a dot ("pulse" style).
//!
//! Pure and event-driven: the app folds each frame with [`Smoother::feed`] and
//! hands the result to the compositor (which interpolates between frames). A
//! silent frame (all bands at rest) returns `None`: the equalizer falls back to
//! its looping animation until sound returns.

/// Bars in the compact equalizer.
pub const BARS: usize = 4;
/// Lowest bar scale while following the sound (the looping animation's low point too).
pub const FLOOR: f32 = 0.25;
/// A band above this is sound; a frame with none is silence.
pub const SIGNAL: f32 = 0.01;
/// Share of the way to a louder target covered per frame (fast rise).
pub const ATTACK: f32 = 0.7;
/// Share of the way to a quieter target covered per frame (slower fall).
pub const RELEASE: f32 = 0.3;

/// Any band carries sound.
pub fn has_signal(bands: &[f32; 5]) -> bool {
    bands.iter().any(|v| v.is_finite() && *v > SIGNAL)
}

fn unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Bar levels (0..=1, bass on the left) from the five bands: the outer bands
/// alone, the middle ones blended so neighbouring bars move together.
pub fn bar_targets(bands: [f32; 5]) -> [f32; BARS] {
    let b = bands.map(unit);
    [
        b[0],
        b[1] * 0.65 + b[2] * 0.35,
        b[2] * 0.45 + b[3] * 0.55,
        b[3] * 0.35 + b[4] * 0.65,
    ]
}

/// Vertical scale (FLOOR..=1) of a bar at `level` (0..=1).
pub fn bar_scale(level: f32) -> f32 {
    FLOOR + (1.0 - FLOOR) * unit(level)
}

/// How hard the beat hits (0..=1): mostly the bass, a little of the rest.
pub fn pulse_energy(bands: [f32; 5]) -> f32 {
    let b = bands.map(unit);
    let rest = (b[2] + b[3] + b[4]) / 3.0;
    unit(b[0] * 0.6 + b[1] * 0.25 + rest * 0.15).max(b[0] * 0.8)
}

/// The pulse dot at `energy` (0..=1): (halo scale, halo opacity, core scale),
/// scales of the full-size halo / core sprites.
pub fn pulse_look(energy: f32) -> (f32, f32, f32) {
    let e = unit(energy);
    (0.55 + 0.45 * e, 0.24 + 0.25 * e, 0.7 + 0.3 * e)
}

/// The pulse dot at rest (paused, or the "off" look of the pulse style).
pub const PULSE_REST: f32 = 0.12;

/// One frame for the compositor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Vertical scale of each bar (FLOOR..=1).
    pub bars: [f32; BARS],
    /// Energy of the pulse dot (0..=1).
    pub pulse: f32,
}

/// Attack / release smoothing of the bar levels across spectrum frames.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Smoother {
    levels: [f32; BARS],
    pulse: f32,
    live: bool,
}

fn approach(cur: f32, target: f32) -> f32 {
    let k = if target > cur { ATTACK } else { RELEASE };
    cur + (target - cur) * k
}

impl Smoother {
    /// Fold one spectrum frame: the frame to draw, or `None` for silence (the
    /// equalizer goes back to its looping animation; the next sound starts
    /// from the floor).
    pub fn feed(&mut self, bands: [f32; 5]) -> Option<Frame> {
        if !has_signal(&bands) {
            self.reset();
            return None;
        }
        let targets = bar_targets(bands);
        for (cur, t) in self.levels.iter_mut().zip(targets) {
            *cur = approach(*cur, t);
        }
        self.pulse = approach(self.pulse, pulse_energy(bands));
        self.live = true;
        Some(Frame { bars: self.levels.map(bar_scale), pulse: self.pulse })
    }

    /// Back to rest (the spectrum stopped, or the equalizer left the screen).
    pub fn reset(&mut self) {
        *self = Smoother::default();
    }

    /// The last frame had sound.
    pub fn is_live(&self) -> bool {
        self.live
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_no_signal() {
        assert!(!has_signal(&[0.0; 5]));
        assert!(!has_signal(&[SIGNAL; 5]));
        assert!(!has_signal(&[f32::NAN, 0.0, 0.0, 0.0, 0.0]));
        assert!(has_signal(&[0.0, 0.0, 0.0, 0.0, 0.2]));
    }

    #[test]
    fn bars_map_bass_left_and_treble_right() {
        assert_eq!(bar_targets([1.0, 0.0, 0.0, 0.0, 0.0]), [1.0, 0.0, 0.0, 0.0]);
        let t = bar_targets([0.0, 0.0, 0.0, 0.0, 1.0]);
        assert_eq!((t[0], t[1], t[2]), (0.0, 0.0, 0.0));
        assert!((t[3] - 0.65).abs() < 1e-6);
        // Every bar is a weighted mean: full bands give full bars.
        for v in bar_targets([1.0; 5]) {
            assert!((v - 1.0).abs() < 1e-6);
        }
        // Out of range / NaN bands are clamped.
        assert_eq!(bar_targets([2.0, f32::NAN, -1.0, 0.0, 0.0]), [1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn bar_scale_spans_floor_to_full() {
        assert_eq!(bar_scale(0.0), FLOOR);
        assert_eq!(bar_scale(1.0), 1.0);
        assert_eq!(bar_scale(5.0), 1.0);
        assert!((bar_scale(0.5) - (FLOOR + 1.0) / 2.0).abs() < 1e-6);
    }

    #[test]
    fn pulse_follows_the_bass() {
        assert_eq!(pulse_energy([0.0; 5]), 0.0);
        assert!(pulse_energy([1.0, 0.0, 0.0, 0.0, 0.0]) >= 0.8);
        assert!(pulse_energy([0.0, 0.0, 0.0, 0.0, 1.0]) < 0.1, "treble barely moves it");
        assert!(pulse_energy([1.0; 5]) <= 1.0);
        let (h0, o0, c0) = pulse_look(0.0);
        let (h1, o1, c1) = pulse_look(1.0);
        assert!(h0 < h1 && o0 < o1 && c0 < c1);
        assert_eq!((h1, c1), (1.0, 1.0), "full energy fills the sprites");
    }

    #[test]
    fn smoothing_rises_fast_and_falls_slowly() {
        let mut s = Smoother::default();
        let loud = s.feed([1.0; 5]).unwrap();
        let rise = loud.bars[0] - FLOOR;
        assert!((rise - ATTACK * (1.0 - FLOOR)).abs() < 1e-5, "{rise}");
        let up = s.feed([1.0; 5]).unwrap();
        assert!(up.bars[0] > loud.bars[0]);
        let quiet = s.feed([0.02, 0.02, 0.02, 0.02, 0.02]).unwrap();
        let fall = up.bars[0] - quiet.bars[0];
        assert!(fall > 0.0 && fall < up.bars[0] - FLOOR, "falls part of the way: {fall}");
        assert!(quiet.bars.iter().all(|b| (FLOOR..=1.0).contains(b)));
    }

    #[test]
    fn silence_falls_back_and_restarts_from_the_floor() {
        let mut s = Smoother::default();
        assert!(!s.is_live());
        s.feed([0.8; 5]).unwrap();
        assert!(s.is_live());
        assert_eq!(s.feed([0.0; 5]), None, "silence: back to the looping animation");
        assert!(!s.is_live());
        let again = s.feed([1.0; 5]).unwrap();
        assert!((again.bars[0] - bar_scale(ATTACK)).abs() < 1e-5, "from the floor, not the old level");
    }
}
