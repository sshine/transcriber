//! Render the canonical transcript as the human and machine formats.

use std::fmt::Write as _;

use crate::analysis::annotate::AnnotatedOverlap;
use crate::model::{
    DiarizationSegment, Interval, Manifest, Overlap, Segment, Transcript, TurnRecord, ms,
};

pub fn srt_time(seconds: f64) -> String {
    let total_ms = (seconds.max(0.0) * 1000.0).round() as u64;
    let hours = total_ms / 3_600_000;
    let minutes = (total_ms % 3_600_000) / 60_000;
    let secs = (total_ms % 60_000) / 1000;
    let millis = total_ms % 1000;
    format!("{hours:02}:{minutes:02}:{secs:02},{millis:03}")
}

pub fn vtt_time(seconds: f64) -> String {
    srt_time(seconds).replace(',', ".")
}

pub fn clock_time(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let secs = total % 60;
    format!("{hours:02}:{minutes:02}:{secs:02}")
}

pub fn render_txt(segments: &[Segment], include_speakers: bool) -> String {
    let mut out = String::new();
    for segment in segments {
        if include_speakers {
            if let Some(speaker) = &segment.speaker {
                let _ = writeln!(out, "{speaker}: {}", segment.text.trim());
                continue;
            }
        }
        let _ = writeln!(out, "{}", segment.text.trim());
    }
    out
}

pub fn render_srt(segments: &[Segment], include_speakers: bool) -> String {
    let mut out = String::new();
    for (index, segment) in segments.iter().enumerate() {
        let _ = writeln!(out, "{}", index + 1);
        let _ = writeln!(
            out,
            "{} --> {}",
            srt_time(segment.start),
            srt_time(segment.end)
        );
        if include_speakers {
            if let Some(speaker) = &segment.speaker {
                let _ = writeln!(out, "{speaker}: {}", segment.text.trim());
                let _ = writeln!(out);
                continue;
            }
        }
        let _ = writeln!(out, "{}", segment.text.trim());
        let _ = writeln!(out);
    }
    out
}

pub fn render_vtt(segments: &[Segment]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for segment in segments {
        let _ = writeln!(
            out,
            "{} --> {}",
            vtt_time(segment.start),
            vtt_time(segment.end)
        );
        let _ = writeln!(out, "{}", segment.text.trim());
        let _ = writeln!(out);
    }
    out
}

pub fn render_tsv(segments: &[Segment]) -> String {
    let mut out = String::from("start\tend\ttext\n");
    for segment in segments {
        let _ = writeln!(
            out,
            "{}\t{}\t{}",
            (segment.start * 1000.0).round() as i64,
            (segment.end * 1000.0).round() as i64,
            segment.text.trim()
        );
    }
    out
}

pub fn render_md(transcript: &Transcript, include_speakers: bool) -> String {
    let mut out = String::new();
    let title = transcript
        .source
        .filename
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(&transcript.source.filename);
    let _ = writeln!(out, "# {title}");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "*{} · {} · {} · language {}*",
        transcript.source.filename,
        clock_time(transcript.source.duration_seconds),
        transcript.engine.model,
        transcript.engine.language
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "Mode: `{}`", transcript.settings.mode);
    if transcript.settings.mode.is_full() && !transcript.diarization.is_empty() {
        let _ = writeln!(
            out,
            "Diarization: {} speaker(s), labels are best-effort.",
            transcript.settings.num_speakers
        );
    }
    let _ = writeln!(out);

    for segment in transcript
        .segments
        .iter()
        .filter(|segment| segment.filtered)
    {
        let time = clock_time(segment.start);
        match (&segment.speaker, include_speakers) {
            (Some(speaker), true) => {
                let _ = writeln!(out, "**{speaker}** · {time} — {}", segment.text.trim());
            }
            _ => {
                let _ = writeln!(out, "**{time}** — {}", segment.text.trim());
            }
        }
        let _ = writeln!(out);
    }
    out
}

pub fn render_json(transcript: &Transcript) -> String {
    serde_json::to_string_pretty(transcript).unwrap_or_else(|_| "{}".to_owned())
}

pub fn render_manifest(manifest: &Manifest) -> String {
    serde_json::to_string_pretty(manifest).unwrap_or_else(|_| "{}".to_owned())
}

pub fn render_vad_csv(intervals: &[Interval]) -> String {
    let mut out = String::from("start,end,duration\n");
    for interval in intervals {
        let _ = writeln!(
            out,
            "{:.2},{:.2},{:.2}",
            ms(interval.start),
            ms(interval.end),
            ms(interval.duration())
        );
    }
    out
}

pub fn render_diarization_txt(segments: &[DiarizationSegment]) -> String {
    let mut out = String::new();
    for segment in segments {
        let _ = writeln!(
            out,
            "{:.3} -- {:.3} {}",
            ms(segment.start),
            ms(segment.end),
            segment.speaker
        );
    }
    out
}

pub fn render_overlaps_csv(overlaps: &[Overlap]) -> String {
    let mut out = String::from("start,end,duration,speaker_pair\n");
    for overlap in overlaps {
        let _ = writeln!(
            out,
            "{:.3},{:.3},{:.3},{}",
            ms(overlap.start),
            ms(overlap.end),
            ms(overlap.end - overlap.start),
            overlap.speakers.join("+")
        );
    }
    out
}

pub fn render_annotated_csv(rows: &[AnnotatedOverlap]) -> String {
    let mut out = String::from(
        "start,end,duration,speaker_pair,before,during,after,second_minus_first,during_words\n",
    );
    for row in rows {
        let _ = writeln!(
            out,
            "{:.3},{:.3},{:.3},{},{},{},{},{},{}",
            row.start,
            row.end,
            row.duration,
            row.speaker_pair,
            csv_escape(&row.before),
            csv_escape(&row.during),
            csv_escape(&row.after),
            row.second_minus_first,
            row.during_words
        );
    }
    out
}

pub fn render_turns_jsonl(records: &[TurnRecord]) -> String {
    let mut out = String::new();
    for record in records {
        if let Ok(line) = serde_json::to_string(record) {
            let _ = writeln!(out, "{line}");
        }
    }
    out
}

fn csv_escape(value: &str) -> String {
    if value.contains(',') || value.contains('"') || value.contains('\n') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_use_the_expected_separators() {
        assert_eq!(srt_time(3661.234), "01:01:01,234");
        assert_eq!(vtt_time(3661.234), "01:01:01.234");
        assert_eq!(clock_time(3661.9), "01:01:02");
    }

    #[test]
    fn srt_is_numbered_and_blank_line_separated() {
        let segments = vec![Segment::new(0.0, 1.5, "hello".to_owned())];
        let srt = render_srt(&segments, false);
        assert_eq!(srt, "1\n00:00:00,000 --> 00:00:01,500\nhello\n\n");
    }

    #[test]
    fn speaker_prefix_is_optional() {
        let mut segment = Segment::new(0.0, 1.0, "hello".to_owned());
        segment.speaker = Some("speaker_00".to_owned());
        assert_eq!(render_txt(&[segment.clone()], false), "hello\n");
        assert_eq!(render_txt(&[segment], true), "speaker_00: hello\n");
    }
}
