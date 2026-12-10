//! Turn-taking dataset from transcript cues and diarization, ported from
//! full-duplex's `scripts/build-dataset.py`.

use std::collections::BTreeMap;

use crate::model::{DiarizationSegment, OverlapRef, Segment, TurnRecord, ms};

#[derive(Clone, Debug)]
struct Turn {
    start: f64,
    end: f64,
    speaker: String,
    segments: Vec<DiarizationSegment>,
    text: String,
}

fn merge_turns(segments: &[DiarizationSegment], max_gap: f64) -> Vec<Turn> {
    let mut sorted = segments.to_vec();
    sorted.sort_by(|a, b| {
        a.start
            .total_cmp(&b.start)
            .then_with(|| a.end.total_cmp(&b.end))
    });

    let mut turns: Vec<Turn> = Vec::new();
    let mut previous: Option<&DiarizationSegment> = None;
    for segment in &sorted {
        let can_merge = previous.is_some_and(|previous| {
            previous.speaker == segment.speaker
                && turns
                    .last()
                    .is_some_and(|turn| turn.speaker == segment.speaker)
                && segment.start - previous.end <= max_gap
        });
        if can_merge {
            let turn = turns.last_mut().expect("can_merge checked a turn exists");
            turn.end = turn.end.max(segment.end);
            turn.segments.push(segment.clone());
        } else {
            turns.push(Turn {
                start: segment.start,
                end: segment.end,
                speaker: segment.speaker.clone(),
                segments: vec![segment.clone()],
                text: String::new(),
            });
        }
        previous = Some(segment);
    }
    turns
}

fn assign_text(turns: &mut [Turn], cues: &[Segment]) {
    for cue in cues {
        let mut best: Option<usize> = None;
        let mut best_overlap = 0.0;
        for (index, turn) in turns.iter().enumerate() {
            let overlap = turn.end.min(cue.end) - turn.start.max(cue.start);
            if overlap > best_overlap {
                best_overlap = overlap;
                best = Some(index);
            }
        }
        if let Some(index) = best {
            let text = turns[index].text.trim();
            turns[index].text = if text.is_empty() {
                cue.text.trim().to_owned()
            } else {
                format!("{} {}", text, cue.text.trim())
            };
        }
    }
}

fn overlaps_with(turn: &Turn, segments: &[DiarizationSegment]) -> Vec<OverlapRef> {
    let mut result = Vec::new();
    for segment in segments {
        if segment.speaker == turn.speaker {
            continue;
        }
        let start = turn.start.max(segment.start);
        let end = turn.end.min(segment.end);
        if end > start {
            result.push(OverlapRef {
                speaker: segment.speaker.clone(),
                start: ms(start),
                end: ms(end),
            });
        }
    }
    result
}

fn union_duration(overlaps: &[OverlapRef]) -> f64 {
    let mut intervals: Vec<(f64, f64)> = overlaps.iter().map(|o| (o.start, o.end)).collect();
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut total = 0.0;
    let mut current: Option<(f64, f64)> = None;
    for (start, end) in intervals {
        match current {
            None => current = Some((start, end)),
            Some((active_start, active_end)) if start <= active_end => {
                current = Some((active_start, active_end.max(end)));
            }
            Some((active_start, active_end)) => {
                total += active_end - active_start;
                current = Some((start, end));
            }
        }
    }
    if let Some((start, end)) = current {
        total += end - start;
    }
    total
}

fn active_at(segments: &[DiarizationSegment], time: f64, exclude_speaker: Option<&str>) -> bool {
    segments.iter().any(|segment| {
        segment.start <= time
            && time < segment.end
            && exclude_speaker.is_none_or(|speaker| segment.speaker != speaker)
    })
}

fn tokens(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(|token| token.to_lowercase())
}

fn pronoun_scores(turns: &[Turn]) -> Vec<(String, i32)> {
    let first_person = ["i", "me", "my", "mine", "myself", "we", "us", "our"];
    let second_person = ["you", "your", "yours", "yourself"];
    let mut scores: BTreeMap<String, i32> = BTreeMap::new();
    for turn in turns {
        let mut score = 0;
        for token in tokens(&turn.text) {
            if first_person.contains(&token.as_str()) {
                score -= 1;
            } else if second_person.contains(&token.as_str()) {
                score += 1;
            }
        }
        *scores.entry(turn.speaker.clone()).or_default() += score;
    }
    let mut scores: Vec<(String, i32)> = scores.into_iter().collect();
    scores.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    scores
}

pub struct TurnAnalysis {
    pub records: Vec<TurnRecord>,
    pub pronoun_scores: Vec<(String, i32)>,
}

pub fn build_turns(
    cues: &[Segment],
    diarization: &[DiarizationSegment],
    agent_speaker: Option<&str>,
    merge_gap: f64,
) -> TurnAnalysis {
    let mut turns = merge_turns(diarization, merge_gap);
    assign_text(&mut turns, cues);
    let pronoun_scores = pronoun_scores(&turns);

    let mut records = Vec::with_capacity(turns.len());
    for (index, turn) in turns.iter().enumerate() {
        let preceding = index.checked_sub(1).map(|i| &turns[i]);
        let following = turns.get(index + 1);
        let overlaps = overlaps_with(turn, diarization);
        let overlap_duration = union_duration(&overlaps);
        let barge_in = active_at(diarization, turn.start + 0.001, Some(turn.speaker.as_str()));
        let role = match agent_speaker {
            Some(agent) if turn.speaker == agent => "agent",
            Some(_) => "user",
            None => turn.speaker.as_str(),
        };
        let preceding_gap = preceding.map(|p| ms((turn.start - p.end).max(0.0)));
        let following_gap = following.map(|f| ms((f.start - turn.end).max(0.0)));

        let mut record = TurnRecord {
            index,
            speaker: turn.speaker.clone(),
            role: role.to_owned(),
            start: ms(turn.start),
            end: ms(turn.end),
            duration: ms(turn.end - turn.start),
            text: turn.text.clone(),
            words: turn.text.split_whitespace().count(),
            overlap_duration: ms(overlap_duration),
            overlaps,
            barge_in,
            preceding_gap,
            following_gap,
            raw_segments: turn.segments.len(),
            candidate_interruption: None,
            candidate_clean_start: None,
        };

        if agent_speaker.is_some() {
            let is_agent = record.role == "agent";
            record.candidate_interruption =
                Some(is_agent && (record.barge_in || record.overlap_duration >= 0.15));
            record.candidate_clean_start = Some(
                is_agent
                    && !record.barge_in
                    && record.overlap_duration == 0.0
                    && record.preceding_gap.unwrap_or(0.0) >= 0.3,
            );
        }

        records.push(record);
    }

    TurnAnalysis {
        records,
        pronoun_scores,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diar(start: f64, end: f64, speaker: &str) -> DiarizationSegment {
        DiarizationSegment {
            start,
            end,
            speaker: speaker.to_owned(),
            confidence: None,
        }
    }

    fn cue(start: f64, end: f64, text: &str) -> Segment {
        Segment::new(start, end, text.to_owned())
    }

    #[test]
    fn merges_consecutive_segments_of_one_speaker() {
        let turns = merge_turns(
            &[
                diar(0.0, 1.0, "speaker_00"),
                diar(1.2, 2.0, "speaker_00"),
                diar(2.1, 3.0, "speaker_01"),
            ],
            0.4,
        );
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].start, 0.0);
        assert_eq!(turns[0].end, 2.0);
        assert_eq!(turns[1].speaker, "speaker_01");
    }

    #[test]
    fn assigns_cue_text_to_the_best_overlapping_turn() {
        let mut turns = merge_turns(
            &[diar(0.0, 1.0, "speaker_00"), diar(1.0, 2.0, "speaker_01")],
            0.4,
        );
        assign_text(
            &mut turns,
            &[cue(0.0, 1.0, "hello"), cue(1.0, 2.0, "world")],
        );
        assert_eq!(turns[0].text, "hello");
        assert_eq!(turns[1].text, "world");
    }

    #[test]
    fn agent_role_and_candidate_flags() {
        let analysis = build_turns(
            &[cue(0.0, 1.0, "user talks"), cue(1.0, 2.0, "agent answers")],
            &[diar(0.0, 1.0, "speaker_00"), diar(1.0, 2.0, "speaker_01")],
            Some("speaker_01"),
            0.4,
        );
        assert_eq!(analysis.records[0].role, "user");
        assert_eq!(analysis.records[1].role, "agent");
        assert_eq!(analysis.records[1].candidate_interruption, Some(false));
    }
}
