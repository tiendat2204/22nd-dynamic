//! The expanded lyric area's line scroll (both apps): which rows move on a
//! line change and the emphasis of each row. Rows are those of
//! `layout::media::lyric_rows`: 0 above (the line leaving), 1 previous,
//! 2 current, 3 next, 4 below (where a new next line comes in from).

/// Opacity and scale of the dimmed neighbour lines: over the Primary line
/// colour that is ≈ 0.55, between Tertiary and Secondary — still clearly
/// behind the current line, and ≥ 4.5:1 over white on the card
/// (`glass::CARD_FLOOR`; 0.42 measured 3.0:1).
pub const NEIGHBOUR_OPACITY: f32 = 0.60;
pub const NEIGHBOUR_SCALE: f32 = 0.92;
/// The emphasis (opacity / scale) follows the scroll over this long (s).
pub const EMPHASIS_SECS: f64 = 0.38;

pub const ABOVE: usize = 0;
pub const PREV: usize = 1;
pub const CUR: usize = 2;
pub const NEXT: usize = 3;
pub const BELOW: usize = 4;

/// The lines on screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines {
    pub idx: Option<usize>,
    pub prev: String,
    pub cur: String,
    pub next: String,
}

/// How a row of the area arrives at its place on a line change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arrive {
    /// Set at once.
    Still,
    /// Springs up from row `from` of `media::lyric_rows` (taking on its emphasis).
    From(usize),
}

/// Opacity and scale of a row at rest.
pub fn emphasis(row: usize) -> (f32, f32) {
    match row {
        CUR => (1.0, 1.0),
        PREV | NEXT => (NEIGHBOUR_OPACITY, NEIGHBOUR_SCALE),
        // ABOVE, BELOW: out of the area.
        _ => (0.0, NEIGHBOUR_SCALE),
    }
}

/// How each row (previous, current, next) and the row above (the line
/// leaving) arrive going from `old` to `new`: on a step forward a line that
/// moved up one row scrolls with it; anything else is set at once.
pub fn arrivals(old: &Lines, new: &Lines, animate: bool) -> ([Arrive; 4], Option<String>) {
    let forward = matches!((old.idx, new.idx), (Some(a), Some(b)) if b > a) || (old.idx.is_none() && new.idx.is_some());
    if !animate || !forward {
        return ([Arrive::Still; 4], None);
    }
    let moved = |from: &str, to: &str| !to.trim().is_empty() && from == to;
    let prev_moved = moved(&old.cur, &new.prev);
    let cur_moved = moved(&old.next, &new.cur);
    let any = prev_moved || cur_moved;
    let prev = if prev_moved { Arrive::From(CUR) } else { Arrive::Still };
    let cur = if cur_moved { Arrive::From(NEXT) } else { Arrive::Still };
    let next = if any { Arrive::From(BELOW) } else { Arrive::Still };
    // The old previous line scrolls out over the top.
    let leaving = (prev_moved && !old.prev.trim().is_empty()).then(|| old.prev.clone());
    let above = if leaving.is_some() { Arrive::From(PREV) } else { Arrive::Still };
    ([above, prev, cur, next], leaving)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(idx: usize, prev: &str, cur: &str, next: &str) -> Lines {
        Lines { idx: Some(idx), prev: prev.into(), cur: cur.into(), next: next.into() }
    }

    #[test]
    fn a_step_forward_scrolls_every_line_up_one_row() {
        let (a, leaving) = arrivals(&lines(1, "a", "b", "c"), &lines(2, "b", "c", "d"), true);
        assert_eq!(a, [Arrive::From(PREV), Arrive::From(CUR), Arrive::From(NEXT), Arrive::From(BELOW)]);
        assert_eq!(leaving.as_deref(), Some("a"));
    }

    #[test]
    fn into_and_out_of_a_break_only_moves_what_moved() {
        // Into a blank line: the sung line moves up, nothing becomes current.
        let (a, _) = arrivals(&lines(1, "a", "b", "c"), &lines(2, "b", "", "c"), true);
        assert_eq!(a[1], Arrive::From(CUR));
        assert_eq!(a[2], Arrive::Still);
        // Out of it: the next line moves up into the current row, the previous stays.
        let (a, leaving) = arrivals(&lines(2, "b", "", "c"), &lines(3, "b", "c", "d"), true);
        assert_eq!(a, [Arrive::Still, Arrive::Still, Arrive::From(NEXT), Arrive::From(BELOW)]);
        assert_eq!(leaving, None);
    }

    #[test]
    fn seeking_back_or_without_animation_swaps_at_once() {
        let (a, l) = arrivals(&lines(5, "e", "f", "g"), &lines(2, "b", "c", "d"), true);
        assert_eq!((a, l), ([Arrive::Still; 4], None));
        let (a, _) = arrivals(&lines(1, "a", "b", "c"), &lines(2, "b", "c", "d"), false);
        assert_eq!(a, [Arrive::Still; 4]);
        // The first line arriving scrolls in from below.
        let (a, _) = arrivals(&Lines { next: "a".into(), ..Lines::default() }, &lines(0, "", "a", "b"), true);
        assert_eq!(a[2], Arrive::From(NEXT));
    }

    #[test]
    fn neighbours_are_dimmed_and_smaller() {
        assert_eq!(emphasis(CUR), (1.0, 1.0));
        let (op, sc) = emphasis(PREV);
        assert!(op <= 0.6 && sc < 1.0);
        assert_eq!(emphasis(PREV), emphasis(NEXT));
        assert_eq!(emphasis(ABOVE).0, 0.0);
        assert_eq!(emphasis(BELOW).0, 0.0);
    }
}
