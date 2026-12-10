//! Overlapped-speech intervals from diarization, ported from full-duplex's
//! `scripts/overlap.py`.

use crate::model::{DiarizationSegment, Interval, Overlap};

fn intersect(a: &DiarizationSegment, b: &DiarizationSegment) -> Option<Overlap> {
    let start = a.start.max(b.start);
    let end = a.end.min(b.end);
    if end <= start {
        return None;
    }
    let mut speakers = vec![a.speaker.clone(), b.speaker.clone()];
    speakers.sort();
    speakers.dedup();
    if speakers.len() < 2 {
        return None;
    }
    Some(Overlap {
        start,
        end,
        speakers,
    })
}

fn merge_intervals(mut intervals: Vec<Overlap>, max_gap: f64) -> Vec<Overlap> {
    if intervals.is_empty() {
        return intervals;
    }
    intervals.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut merged: Vec<Overlap> = Vec::with_capacity(intervals.len());
    for interval in intervals {
        if let Some(previous) = merged.last_mut() {
            if interval.start <= previous.end + max_gap && interval.speakers == previous.speakers {
                previous.end = previous.end.max(interval.end);
                continue;
            }
        }
        merged.push(interval);
    }
    merged
}

/// Find intervals where two different diarization speakers are active at once.
pub fn find_overlaps(segments: &[DiarizationSegment], max_gap: f64) -> Vec<Overlap> {
    let mut segments = segments.to_vec();
    segments.sort_by(|a, b| {
        a.start
            .total_cmp(&b.start)
            .then_with(|| a.end.total_cmp(&b.end))
    });

    let mut by_pair: std::collections::BTreeMap<String, Vec<Overlap>> =
        std::collections::BTreeMap::new();
    for (index, first) in segments.iter().enumerate() {
        for second in &segments[index + 1..] {
            if second.start >= first.end {
                break;
            }
            if first.speaker == second.speaker {
                continue;
            }
            if let Some(overlap) = intersect(first, second) {
                let key = overlap.speakers.join("+");
                by_pair.entry(key).or_default().push(overlap);
            }
        }
    }

    let mut result = Vec::new();
    for (_, overlaps) in by_pair {
        result.extend(merge_intervals(overlaps, max_gap));
    }
    result.sort_by(|a, b| {
        a.start
            .total_cmp(&b.start)
            .then_with(|| a.end.total_cmp(&b.end))
    });
    result
}

/// Total union duration of a set of overlaps.
#[allow(dead_code)]
pub fn total_duration(overlaps: &[Overlap]) -> f64 {
    let mut intervals: Vec<Interval> = overlaps
        .iter()
        .map(|overlap| Interval::new(overlap.start, overlap.end))
        .collect();
    intervals.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut total = 0.0;
    let mut current: Option<Interval> = None;
    for interval in intervals {
        match current {
            None => current = Some(interval),
            Some(ref mut active) if interval.start <= active.end => {
                active.end = active.end.max(interval.end);
            }
            Some(active) => {
                total += active.duration();
                current = Some(interval);
            }
        }
    }
    if let Some(active) = current {
        total += active.duration();
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(start: f64, end: f64, speaker: &str) -> DiarizationSegment {
        DiarizationSegment {
            start,
            end,
            speaker: speaker.to_owned(),
            confidence: None,
        }
    }

    #[test]
    fn finds_the_intersection_of_two_speakers() {
        let segments = vec![
            segment(0.0, 2.0, "speaker_00"),
            segment(1.0, 3.0, "speaker_01"),
        ];
        let overlaps = find_overlaps(&segments, 0.05);
        assert_eq!(overlaps.len(), 1);
        assert_eq!(overlaps[0].start, 1.0);
        assert_eq!(overlaps[0].end, 2.0);
        assert_eq!(overlaps[0].speakers, vec!["speaker_00", "speaker_01"]);
    }

    #[test]
    fn ignores_the_same_speaker() {
        let segments = vec![
            segment(0.0, 2.0, "speaker_00"),
            segment(1.0, 3.0, "speaker_00"),
        ];
        assert!(find_overlaps(&segments, 0.05).is_empty());
    }

    #[test]
    fn merges_adjacent_intersections_for_one_pair() {
        let segments = vec![
            segment(0.0, 3.0, "speaker_00"),
            segment(1.0, 1.5, "speaker_01"),
            segment(1.6, 2.0, "speaker_01"),
        ];
        let overlaps = find_overlaps(&segments, 0.2);
        assert_eq!(overlaps.len(), 1);
        assert_eq!(overlaps[0].start, 1.0);
        assert_eq!(overlaps[0].end, 2.0);
    }
}
