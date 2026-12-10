//! VAD coverage and transcript filtering, ported from full-duplex's
//! `scripts/filter-srt.py`.

use crate::model::{Interval, Segment};

/// Seconds of `segment` that are covered by at least one VAD interval.
pub fn speech_seconds(segment: &Segment, intervals: &[Interval]) -> f64 {
    let mut covered = 0.0;
    for interval in intervals {
        if interval.end <= segment.start {
            continue;
        }
        if interval.start >= segment.end {
            break;
        }
        covered += (interval.end.min(segment.end) - interval.start.max(segment.start)).max(0.0);
    }
    covered
}

/// Annotate every segment with its speech coverage and filter flag.
///
/// A cue is kept when it has at least `min_speech` seconds of speech or when at
/// least `min_coverage` of its duration is speech. Returns the number kept.
pub fn annotate_and_filter(
    segments: &mut [Segment],
    intervals: &[Interval],
    min_coverage: f64,
    min_speech: f64,
) -> usize {
    let mut kept = 0;
    for segment in segments.iter_mut() {
        let covered = speech_seconds(segment, intervals);
        let duration = segment.duration();
        let coverage = if duration > 0.0 {
            covered / duration
        } else {
            0.0
        };
        let keep = covered >= min_speech || (duration > 0.0 && coverage >= min_coverage);
        segment.speech_coverage = Some(coverage);
        segment.filtered = keep;
        if keep {
            kept += 1;
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(start: f64, end: f64) -> Segment {
        Segment::new(start, end, "text".to_owned())
    }

    #[test]
    fn coverage_is_clipped_to_the_cue() {
        let intervals = [Interval::new(0.0, 2.0), Interval::new(4.0, 6.0)];
        assert_eq!(speech_seconds(&segment(1.0, 5.0), &intervals), 2.0);
    }

    #[test]
    fn keeps_by_speech_seconds_or_coverage() {
        let intervals = [Interval::new(0.0, 1.0)];
        let mut segments = vec![segment(0.0, 4.0), segment(0.0, 0.5), segment(10.0, 12.0)];
        let kept = annotate_and_filter(&mut segments, &intervals, 0.3, 0.5);
        assert_eq!(kept, 2);
        assert!(segments[0].filtered);
        assert!(segments[1].filtered);
        assert!(!segments[2].filtered);
    }

    #[test]
    fn zero_duration_is_dropped_unless_it_has_speech() {
        let intervals = [Interval::new(1.0, 2.0)];
        let mut segments = vec![segment(1.0, 1.0)];
        let kept = annotate_and_filter(&mut segments, &intervals, 0.3, 0.5);
        assert_eq!(kept, 0);
    }
}
