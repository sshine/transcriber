//! In-process speaker diarization through the official sherpa-onnx Rust API.

use std::path::PathBuf;

use anyhow::{Result, anyhow};
use sherpa_onnx::{
    FastClusteringConfig, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig,
    OfflineSpeakerSegmentationModelConfig, OfflineSpeakerSegmentationPyannoteModelConfig,
    SpeakerEmbeddingExtractorConfig,
};

use crate::model::DiarizationSegment;

#[derive(Clone, Debug)]
pub struct DiarizationConfig {
    pub segmentation_model: PathBuf,
    pub embedding_model: PathBuf,
    pub num_speakers: u32,
    pub threads: usize,
    pub min_duration_on: f32,
    pub min_duration_off: f32,
    pub window_shift_ratio: f32,
}

impl DiarizationConfig {
    pub fn new(
        segmentation_model: PathBuf,
        embedding_model: PathBuf,
        num_speakers: u32,
        threads: usize,
    ) -> Self {
        Self {
            segmentation_model,
            embedding_model,
            num_speakers,
            threads,
            min_duration_on: 0.3,
            min_duration_off: 0.5,
            window_shift_ratio: 0.1,
        }
    }

    fn to_sherpa(&self) -> OfflineSpeakerDiarizationConfig {
        OfflineSpeakerDiarizationConfig {
            segmentation: OfflineSpeakerSegmentationModelConfig {
                pyannote: OfflineSpeakerSegmentationPyannoteModelConfig {
                    model: Some(self.segmentation_model.to_string_lossy().into_owned()),
                    window_shift_ratio: self.window_shift_ratio,
                },
                num_threads: self.threads.max(1) as i32,
                debug: false,
                provider: Some("cpu".to_owned()),
            },
            embedding: SpeakerEmbeddingExtractorConfig {
                model: Some(self.embedding_model.to_string_lossy().into_owned()),
                num_threads: self.threads.max(1) as i32,
                debug: false,
                provider: Some("cpu".to_owned()),
            },
            clustering: FastClusteringConfig {
                num_clusters: self.num_speakers as i32,
                threshold: 0.5,
                compute_confidence: true,
            },
            min_duration_on: self.min_duration_on,
            min_duration_off: self.min_duration_off,
        }
    }
}

/// Run offline diarization on 16 kHz mono f32 samples.
pub fn diarize(samples: &[f32], config: &DiarizationConfig) -> Result<Vec<DiarizationSegment>> {
    let sherpa_config = config.to_sherpa();
    let diarizer = OfflineSpeakerDiarization::create(&sherpa_config)
        .ok_or_else(|| anyhow!("failed to create sherpa-onnx diarizer"))?;
    let sample_rate = diarizer.sample_rate();
    if sample_rate != 16_000 {
        return Err(anyhow!(
            "diarizer expects {sample_rate} Hz, but the pipeline provides 16 kHz"
        ));
    }

    let result = diarizer
        .process(samples)
        .ok_or_else(|| anyhow!("sherpa-onnx diarization failed"))?;

    let mut segments = Vec::new();
    for segment in result.sort_by_start_time() {
        segments.push(DiarizationSegment {
            start: segment.start as f64,
            end: segment.end as f64,
            speaker: format!("speaker_{:02}", segment.speaker),
            confidence: (segment.confidence >= -1.0).then_some(segment.confidence),
        });
    }
    segments.sort_by(|a, b| {
        a.start
            .total_cmp(&b.start)
            .then_with(|| a.end.total_cmp(&b.end))
    });
    Ok(segments)
}

/// Assign each transcript segment the speaker with the largest overlap, if any.
pub fn assign_speakers(segments: &mut [crate::model::Segment], diarization: &[DiarizationSegment]) {
    for segment in segments {
        let mut best: Option<(&str, f64)> = None;
        for candidate in diarization {
            let overlap = segment.end.min(candidate.end) - segment.start.max(candidate.start);
            if overlap <= 0.0 {
                continue;
            }
            if best.is_none_or(|(_, best_overlap)| overlap > best_overlap) {
                best = Some((candidate.speaker.as_str(), overlap));
            }
        }
        if let Some((speaker, _)) = best {
            segment.speaker = Some(speaker.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Segment;

    #[test]
    fn assigns_the_speaker_with_the_largest_overlap() {
        let mut segments = vec![Segment::new(0.0, 2.0, "hello".to_owned())];
        let diarization = vec![
            DiarizationSegment {
                start: 0.0,
                end: 0.8,
                speaker: "speaker_00".to_owned(),
                confidence: None,
            },
            DiarizationSegment {
                start: 0.8,
                end: 2.0,
                speaker: "speaker_01".to_owned(),
                confidence: None,
            },
        ];
        assign_speakers(&mut segments, &diarization);
        assert_eq!(segments[0].speaker.as_deref(), Some("speaker_01"));
    }
}
