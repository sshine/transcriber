//! Join acoustic overlap intervals with transcript context, ported from
//! full-duplex's `scripts/annotate-overlaps.py`.

use crate::model::{Overlap, Segment, ms};

#[derive(Clone, Debug)]
pub struct AnnotatedOverlap {
    pub start: f64,
    pub end: f64,
    pub duration: f64,
    pub speaker_pair: String,
    pub before: String,
    pub during: String,
    pub after: String,
    pub second_minus_first: i32,
    pub during_words: usize,
}

fn text_between(cues: &[Segment], start: f64, end: f64) -> String {
    cues.iter()
        .filter(|cue| cue.end.min(end) > cue.start.max(start))
        .map(|cue| cue.text.trim())
        .collect::<Vec<_>>()
        .join(" ")
}

fn pronoun_score(text: &str) -> i32 {
    let first_person = ["i", "me", "my", "mine", "myself", "we", "us", "our"];
    let second_person = ["you", "your", "yours", "yourself"];
    let mut score = 0;
    for token in text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
    {
        let token = token.to_lowercase();
        if first_person.contains(&token.as_str()) {
            score -= 1;
        } else if second_person.contains(&token.as_str()) {
            score += 1;
        }
    }
    score
}

pub fn annotate_overlaps(
    overlaps: &[Overlap],
    cues: &[Segment],
    context: f64,
) -> Vec<AnnotatedOverlap> {
    overlaps
        .iter()
        .map(|overlap| {
            let before = text_between(cues, overlap.start - context, overlap.start);
            let during = text_between(cues, overlap.start, overlap.end);
            let after = text_between(cues, overlap.end, overlap.end + context);
            AnnotatedOverlap {
                start: ms(overlap.start),
                end: ms(overlap.end),
                duration: ms(overlap.end - overlap.start),
                speaker_pair: overlap.speakers.join("+"),
                before,
                during: during.clone(),
                after,
                second_minus_first: pronoun_score(&during),
                during_words: during.split_whitespace().count(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_context_around_the_overlap() {
        let cues = vec![
            Segment::new(0.0, 1.0, "before".to_owned()),
            Segment::new(1.0, 2.0, "during".to_owned()),
            Segment::new(2.0, 3.0, "after".to_owned()),
        ];
        let overlaps = vec![Overlap {
            start: 1.0,
            end: 2.0,
            speakers: vec!["speaker_00".to_owned(), "speaker_01".to_owned()],
        }];
        let rows = annotate_overlaps(&overlaps, &cues, 3.0);
        assert_eq!(rows[0].before, "before");
        assert_eq!(rows[0].during, "during");
        assert_eq!(rows[0].after, "after");
        assert_eq!(rows[0].speaker_pair, "speaker_00+speaker_01");
    }
}
