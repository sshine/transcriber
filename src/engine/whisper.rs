//! In-process whisper.cpp ASR and VAD.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use anyhow::{Context, Result, anyhow};
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperVadContext,
    WhisperVadContextParams, WhisperVadParams, get_lang_str,
};

use crate::model::{Interval, Segment};

pub struct WhisperEngine {
    context: WhisperContext,
    vad_model: PathBuf,
    threads: i32,
    multilingual: bool,
}

impl WhisperEngine {
    pub fn load(model: &Path, vad_model: &Path, threads: usize) -> Result<Self> {
        let model = model
            .to_str()
            .ok_or_else(|| anyhow!("model path is not valid UTF-8: {}", model.display()))?;
        let context = WhisperContext::new_with_params(model, WhisperContextParameters::default())
            .with_context(|| format!("failed to load whisper model: {model}"))?;
        let name = model.rsplit('/').next().unwrap_or(model);
        let multilingual = !(name.contains(".en.") || name.contains(".en-"));
        Ok(Self {
            context,
            vad_model: vad_model.to_path_buf(),
            threads: threads.max(1) as i32,
            multilingual,
        })
    }

    /// Transcribe 16 kHz mono f32 samples.
    ///
    /// `progress` receives whisper.cpp's 0..100 percentage, `abort` is checked
    /// before each decoding step.
    pub fn transcribe(
        &self,
        samples: &[f32],
        language: &str,
        progress: Arc<dyn Fn(i32) + Send + Sync>,
        abort: Arc<AtomicBool>,
    ) -> Result<(Vec<Segment>, String)> {
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_n_threads(self.threads);
        params.set_translate(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_token_timestamps(false);
        params.set_no_context(false);
        let effective_language = if language == "auto" && !self.multilingual {
            "en"
        } else {
            language
        };
        if effective_language == "auto" || effective_language.is_empty() {
            params.set_detect_language(true);
        } else {
            params.set_language(Some(effective_language));
        }

        let progress = Arc::clone(&progress);
        let callback: Box<dyn FnMut(i32)> = Box::new(move |value: i32| {
            progress(value);
        });
        params.set_progress_callback_safe::<_, Box<dyn FnMut(i32)>>(Some(callback));
        let abort_flag = Arc::clone(&abort);
        let abort_callback: Box<dyn FnMut() -> bool> =
            Box::new(move || abort_flag.load(Ordering::Relaxed));
        params.set_abort_callback_safe::<_, Box<dyn FnMut() -> bool>>(Some(abort_callback));

        let mut state = self
            .context
            .create_state()
            .context("failed to create whisper state")?;
        state
            .full(params, samples)
            .context("whisper transcription failed")?;

        let detected = if effective_language == "auto" || effective_language.is_empty() {
            get_lang_str(state.full_lang_id_from_state())
                .unwrap_or("en")
                .to_owned()
        } else {
            effective_language.to_owned()
        };
        let mut segments = Vec::with_capacity(state.full_n_segments().max(0) as usize);
        for index in 0..state.full_n_segments() {
            let Some(segment) = state.get_segment(index) else {
                continue;
            };
            let text = segment.to_str_lossy().unwrap_or_default().trim().to_owned();
            if text.is_empty() {
                continue;
            }
            segments.push(Segment::new(
                segment.start_timestamp() as f64 / 100.0,
                segment.end_timestamp() as f64 / 100.0,
                text,
            ));
        }
        Ok((segments, detected))
    }

    pub fn vad(&self, samples: &[f32]) -> Result<Vec<Interval>> {
        let path = self
            .vad_model
            .to_str()
            .ok_or_else(|| anyhow!("VAD model path is not valid UTF-8"))?;
        let mut context = WhisperVadContext::new(path, WhisperVadContextParams::default())
            .with_context(|| format!("failed to load VAD model: {path}"))?;
        let mut segments = context
            .segments_from_samples(WhisperVadParams::default(), samples)
            .context("VAD failed")?;
        let mut intervals = Vec::with_capacity(segments.num_segments().max(0) as usize);
        for segment in &mut segments {
            intervals.push(Interval::new(
                segment.start as f64 / 100.0,
                segment.end as f64 / 100.0,
            ));
        }
        intervals.sort_by(|a, b| a.start.total_cmp(&b.start));
        Ok(intervals)
    }
}

/// Shared progress state used by the callback while ASR runs on a blocking
/// thread.
#[derive(Default)]
pub struct AsrProgress {
    pub percent: AtomicI32,
}

impl AsrProgress {
    pub fn callback(self: &Arc<Self>) -> Arc<dyn Fn(i32) + Send + Sync> {
        let this = Arc::clone(self);
        Arc::new(move |value| {
            this.percent.store(value.clamp(0, 100), Ordering::Relaxed);
        })
    }
}
