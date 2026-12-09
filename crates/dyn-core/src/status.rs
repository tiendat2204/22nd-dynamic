//! Short status labels for the idle pill.

use crate::{LoadSample, LyricLine, PowerState};

/// "85%", "⚡40%" while charging; `None` without a battery (desktop Macs).
pub fn battery_label(p: &PowerState) -> Option<String> {
    p.has_battery.then(|| format!("{}{}%", if p.charging { "⚡" } else { "" }, p.percent))
}

/// "CPU 12% · RAM 50%".
pub fn load_label(l: &LoadSample) -> String {
    let ram = if l.mem_total_bytes > 0 { l.mem_used_bytes as f64 / l.mem_total_bytes as f64 } else { 0.0 };
    format!("CPU {:.0}% · RAM {:.0}%", (l.cpu as f64 * 100.0).clamp(0.0, 100.0), (ram * 100.0).clamp(0.0, 100.0))
}

/// Up to `n` sung lines after `idx` (all from the start when `idx` is `None`),
/// skipping instrumental breaks — for a multi-line lyric pill.
pub fn upcoming_lines(lines: &[LyricLine], idx: Option<usize>, n: usize) -> Vec<String> {
    let from = idx.map_or(0, |i| i + 1);
    lines.iter().skip(from).filter(|l| !l.text.trim().is_empty()).take(n).map(|l| l.text.clone()).collect()
}

/// Text of the last non-empty line before `idx` (the expanded lyric area's
/// previous line); `None` before the first line.
pub fn previous_line(lines: &[LyricLine], idx: Option<usize>) -> Option<String> {
    let idx = idx?;
    lines[..idx.min(lines.len())].iter().rev().find(|l| !l.text.trim().is_empty()).map(|l| l.text.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LoadSample, LyricLine, PowerState};

    fn power(percent: u8, charging: bool, has_battery: bool) -> PowerState {
        PowerState { has_battery, percent, charging, on_ac: charging, minutes_remaining: None }
    }

    #[test]
    fn battery_labels() {
        assert_eq!(battery_label(&power(85, false, true)), Some("85%".to_string()));
        assert_eq!(battery_label(&power(40, true, true)), Some("⚡40%".to_string()));
        assert_eq!(battery_label(&power(100, false, false)), None);
    }

    #[test]
    fn load_labels() {
        let l = LoadSample { cpu: 0.123, mem_used_bytes: 8 << 30, mem_total_bytes: 16 << 30 };
        assert_eq!(load_label(&l), "CPU 12% · RAM 50%");
        let z = LoadSample { cpu: 0.0, mem_used_bytes: 0, mem_total_bytes: 0 };
        assert_eq!(load_label(&z), "CPU 0% · RAM 0%");
    }

    fn line(start: f64, text: &str) -> LyricLine {
        LyricLine { start, text: text.into(), ..Default::default() }
    }

    #[test]
    fn upcoming_skips_breaks() {
        let lines = vec![line(1.0, "a"), line(2.0, ""), line(3.0, "b"), line(4.0, "c")];
        assert_eq!(upcoming_lines(&lines, Some(0), 2), ["b", "c"]);
        assert_eq!(upcoming_lines(&lines, None, 1), ["a"]);
        assert_eq!(upcoming_lines(&lines, Some(3), 2), Vec::<String>::new());
        assert_eq!(upcoming_lines(&lines, Some(0), 0), Vec::<String>::new());
    }

    #[test]
    fn previous_skips_breaks() {
        let lines = vec![line(1.0, "a"), line(2.0, ""), line(3.0, "b")];
        assert_eq!(previous_line(&lines, Some(2)).as_deref(), Some("a"));
        assert_eq!(previous_line(&lines, Some(1)).as_deref(), Some("a"));
        assert_eq!(previous_line(&lines, Some(0)), None);
        assert_eq!(previous_line(&lines, None), None);
        assert_eq!(previous_line(&lines, Some(9)).as_deref(), Some("b"));
    }
}
