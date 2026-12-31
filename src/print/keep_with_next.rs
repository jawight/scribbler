use crate::rich_text::ParagraphKeep;

/// Measured lines, in manuscript order. A keep belongs to the first line of
/// its paragraph. A forced break before a line also ends any pending keep.
#[derive(Clone, Copy)]
pub struct Line {
    pub height: f64,
    pub paragraph_start: bool,
    pub keep: ParagraphKeep,
    pub break_before: bool,
}

pub fn page_end(lines: &[Line], usable: f64, protected: bool) -> usize {
    let mut height = 0.0;
    let mut cut = 0;
    while cut < lines.len() {
        if cut > 0 && (lines[cut].break_before || height + lines[cut].height > usable) {
            break;
        }
        height += lines[cut].height;
        cut += 1;
    }
    keep_adjusted_end(lines, cut, usable, protected)
}

/// Refine the ordinary break supplied by the surface's renderer.
pub fn keep_adjusted_end(lines: &[Line], ordinary: usize, usable: f64, protected: bool) -> usize {
    let mut cut = ordinary;
    let mut start = 0;
    while start < cut {
        let keep = lines[start].keep;
        if keep == ParagraphKeep::Off && !protected {
            start += 1;
            continue;
        }
        let end = paragraph_end(lines, start);
        if keep != ParagraphKeep::Off && end < lines.len() && !lines[end].break_before {
            let required = required_end(lines, end, protected);
            let carried = if keep == ParagraphKeep::Splittable {
                let tail = if protected { 2 } else { 1 };
                let head = if protected { 2 } else { 1 };
                if end - start >= head + tail {
                    end - tail
                } else {
                    start
                }
            } else {
                start
            };
            let fits_fresh = height(&lines[carried..required]) <= usable;
            let can_move_overflow = end <= ordinary
                || (end - start >= 2 && height(&lines[start..end]) < usable)
                || carried > start;
            if required > cut && fits_fresh && can_move_overflow && carried > 0 {
                cut = cut.min(carried);
                break;
            }
            if required <= cut {
                let mut next = end;
                for _ in 0..4 {
                    if lines[next].keep == ParagraphKeep::Off
                        || height(&lines[start..paragraph_end(lines, next)]) >= usable / 2.0
                    {
                        break;
                    }
                    let next_end = paragraph_end(lines, next);
                    if next_end == lines.len() || lines[next_end].break_before {
                        break;
                    }
                    let target = required_end(lines, next_end, protected);
                    if target > cut {
                        if carried > 0 && height(&lines[carried..target]) <= usable {
                            cut = cut.min(carried);
                        }
                        break;
                    }
                    next = next_end;
                }
            }
        }
        if protected && cut > start && cut < end {
            let adjustment = if cut - start == 1 && end - start > 1 {
                start
            } else if end - cut == 1 && cut - start > 2 {
                cut - 1
            } else if end - cut == 1 && height(&lines[start..end]) <= usable {
                start
            } else {
                cut
            };
            if adjustment > 0
                && (adjustment > start || height(&lines[start..end.min(start + 2)]) <= usable)
            {
                cut = adjustment;
            }
        }
        start = end;
    }
    cut
}

fn paragraph_end(lines: &[Line], start: usize) -> usize {
    start
        + 1
        + lines[start + 1..]
            .iter()
            .take_while(|line| !line.paragraph_start && !line.break_before)
            .count()
}

fn required_end(lines: &[Line], start: usize, protected: bool) -> usize {
    let length = paragraph_end(lines, start) - start;
    let count = if protected {
        if length == 3 { 3 } else { length.min(2) }
    } else {
        1
    };
    start + count
}

fn height(lines: &[Line]) -> f64 {
    lines.iter().map(|line| line.height).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ParagraphKeep::{Atomic, Off, Splittable};

    fn paragraphs(groups: &[(usize, ParagraphKeep)]) -> Vec<Line> {
        groups
            .iter()
            .flat_map(|&(count, keep)| {
                (0..count).map(move |index| Line {
                    height: 10.0,
                    paragraph_start: index == 0,
                    keep: if index == 0 { keep } else { Off },
                    break_before: false,
                })
            })
            .collect()
    }

    fn assignments(mut lines: &[Line], height: f64, protected: bool) -> Vec<usize> {
        let mut counts = Vec::new();
        while !lines.is_empty() {
            let count = page_end(lines, height, protected);
            assert!(count > 0);
            counts.push(count);
            lines = &lines[count..];
        }
        counts
    }

    #[test]
    fn skn_t01_role_keep_moves_one_line_cue() {
        let mut lines = paragraphs(&[(1, Off), (1, Atomic), (3, Off)]);
        assert_eq!(assignments(&lines, 20.0, false), [1, 2, 2]);
        lines[1].keep = Off;
        assert_eq!(assignments(&lines, 20.0, false), [2, 2, 1]);
    }

    #[test]
    fn skn_t02_widow_orphan_protection_reserves_successor_lines() {
        for filler in [3, 2] {
            let lines = paragraphs(&[(filler, Off), (1, Atomic), (3, Off)]);
            assert_eq!(assignments(&lines, 50.0, false), [5, filler - 1]);
            assert_eq!(assignments(&lines, 50.0, true), [filler, 4]);
        }
    }

    #[test]
    fn skn_t03_lookahead_has_height_and_count_limits() {
        let mut lines = paragraphs(&[(8, Off), (1, Atomic), (1, Atomic), (1, Off)]);
        assert_eq!(assignments(&lines, 100.0, false), [8, 3]);
        lines[9].keep = Off;
        assert_eq!(assignments(&lines, 100.0, false), [10, 1]);

        let mut lines = paragraphs(&[(5, Off), (3, Atomic), (2, Atomic), (1, Off)]);
        assert_eq!(assignments(&lines, 100.0, false), [8, 3]);
        lines[8].keep = Off;
        assert_eq!(assignments(&lines, 100.0, false), [10, 1]);

        let mut lines = paragraphs(&[
            (14, Off),
            (1, Atomic),
            (1, Atomic),
            (1, Atomic),
            (1, Atomic),
            (1, Atomic),
            (1, Atomic),
            (1, Off),
        ]);
        assert_eq!(assignments(&lines, 200.0, false), [15, 6]);
        lines[15..20].iter_mut().for_each(|line| line.keep = Off);
        assert_eq!(assignments(&lines, 200.0, false), [20, 1]);
    }

    #[test]
    fn skn_t04_atomic_splittable_and_oversized_cues() {
        let mut lines = paragraphs(&[(3, Off), (4, Atomic), (1, Off)]);
        assert_eq!(assignments(&lines, 60.0, false), [3, 5]);
        lines[3].keep = Splittable;
        assert_eq!(assignments(&lines, 60.0, false), [6, 2]);
        assert_eq!(assignments(&lines, 60.0, true), [5, 3]);

        let lines = paragraphs(&[(3, Off), (9, Atomic), (1, Off)]);
        assert_eq!(assignments(&lines, 60.0, false), [6, 6, 1]);
    }

    #[test]
    fn skn_t05_deliberate_and_terminal_breaks() {
        let mut lines = paragraphs(&[(3, Off), (1, Atomic), (1, Off), (1, Atomic)]);
        lines[4].break_before = true;
        assert_eq!(assignments(&lines, 40.0, false), [4, 2]);
        for line in &mut lines {
            line.keep = Off;
        }
        assert_eq!(assignments(&lines, 40.0, false), [4, 2]);
    }
}
