use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::analysis::annotate::annotate_overlaps;
use crate::analysis::filter::annotate_and_filter;
use crate::analysis::overlap::find_overlaps;
use crate::analysis::turns::build_turns;
use crate::config::ServerConfig;
use crate::engine::diarize::{DiarizationConfig, assign_speakers, diarize};
use crate::engine::whisper::AsrProgress;
use crate::model::{
    EngineInfo, FileRecord, Job, LiveProgress, Manifest, Mode, PipelineSettings, SCHEMA, Segment,
    SourceInfo, Stage, StageRecord, Transcript,
};
use crate::render::text as render;
use crate::state::{AppState, SharedState};

const SAMPLE_RATE: f64 = 16_000.0;

pub async fn run_worker(state: SharedState) {
    loop {
        let notified = state.notify.notified();
        match state.store.next_queued().await {
            Ok(Some(job)) => run_job(state.clone(), job).await,
            Ok(None) => notified.await,
            Err(error) => {
                tracing::error!(%error, "failed to read the job queue");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
}

async fn run_job(state: SharedState, job: Job) {
    let id = job.id.clone();
    if let Err(error) = state.store.mark_running(&id).await {
        tracing::error!(%error, job = %id, "failed to mark job running");
        return;
    }
    let cancel = CancellationToken::new();
    state
        .cancellations
        .lock()
        .await
        .insert(id.clone(), cancel.clone());
    set_live(
        &state,
        &id,
        LiveProgress {
            stage: Stage::Convert,
            ..LiveProgress::default()
        },
    )
    .await;

    let result = run_pipeline(state.clone(), &job, &cancel).await;
    match result {
        Ok(()) => {
            if let Err(error) = state.store.complete(&id).await {
                tracing::error!(%error, job = %id, "failed to mark job complete");
            }
            if !state.config.keep_input {
                let _ = tokio::fs::remove_file(&job.input_path).await;
            }
        }
        Err(RunError::Cancelled) => {
            let _ = state.store.cancel(&id).await;
        }
        Err(RunError::Failed(error)) => {
            tracing::error!(%error, job = %id, "job failed");
            let _ = state.store.fail(&id, &format!("{error:#}")).await;
        }
    }

    state.cancellations.lock().await.remove(&id);
    state.live.lock().await.remove(&id);
    state.notify.notify_one();
}

enum RunError {
    Cancelled,
    Failed(anyhow::Error),
}

impl<E> From<E> for RunError
where
    E: Into<anyhow::Error>,
{
    fn from(error: E) -> Self {
        Self::Failed(error.into())
    }
}

async fn run_pipeline(
    state: SharedState,
    job: &Job,
    cancel: &CancellationToken,
) -> Result<(), RunError> {
    let job_dir = state.job_dir(&job.id);
    let work_dir = job_dir.join("work");
    let result_dir = state.result_dir(&job.id);
    std::fs::create_dir_all(&work_dir)?;
    std::fs::create_dir_all(&result_dir)?;
    let wav_path = work_dir.join("audio.wav");

    let mut progress = Progress::new(&state, &job.id, job.options.mode);
    progress.begin(Stage::Convert).await?;
    convert_audio(&state.config, Path::new(&job.input_path), &wav_path, cancel).await?;
    progress.finish(Stage::Convert).await?;

    let samples = Arc::new(read_wav(&wav_path)?);
    let duration = samples.len() as f64 / SAMPLE_RATE;
    if duration > state.config.max_duration_seconds {
        return Err(RunError::Failed(anyhow!(
            "audio is {duration:.1}s, over the {:.0}s limit",
            state.config.max_duration_seconds
        )));
    }
    state.store.set_duration(&job.id, duration).await?;

    progress.begin(Stage::Transcribe).await?;
    let (mut segments, detected_language) =
        transcribe(&state, job, Arc::clone(&samples), &mut progress, cancel).await?;
    progress.finish(Stage::Transcribe).await?;

    progress.begin(Stage::Vad).await?;
    let vad = {
        let engine = Arc::clone(&state.engine);
        let samples = Arc::clone(&samples);
        tokio::task::spawn_blocking(move || engine.vad(samples.as_slice()))
            .await
            .map_err(|error| anyhow!("VAD task panicked: {error}"))??
    };
    progress.finish(Stage::Vad).await?;

    progress.begin(Stage::Filter).await?;
    annotate_and_filter(&mut segments, &vad, 0.3, 0.5);
    progress.finish(Stage::Filter).await?;

    let mut diarization = Vec::new();
    let mut overlaps = Vec::new();
    let mut warning = None;

    if job.options.mode.is_full() {
        progress.begin(Stage::Diarize).await?;
        match state.diarization.clone() {
            Some(config) => {
                let config = DiarizationConfig {
                    num_speakers: job.options.num_speakers,
                    ..config
                };
                let samples = Arc::clone(&samples);
                match tokio::task::spawn_blocking(move || diarize(samples.as_slice(), &config))
                    .await
                {
                    Ok(Ok(result)) => {
                        diarization = result;
                        assign_speakers(&mut segments, &diarization);
                    }
                    Ok(Err(error)) => {
                        warning = Some(format!("diarization failed: {error:#}"));
                        tracing::warn!(%error, job = %job.id, "diarization failed");
                    }
                    Err(error) => {
                        warning = Some(format!("diarization task panicked: {error}"));
                        tracing::error!(%error, job = %job.id, "diarization panicked");
                    }
                }
            }
            None => {
                warning = Some(
                    "diarization models are not configured; run the service with \
                     --segmentation-model and --embedding-model"
                        .to_owned(),
                );
            }
        }
        progress.finish(Stage::Diarize).await?;
    }

    let filtered: Vec<Segment> = segments
        .iter()
        .filter(|segment| segment.filtered)
        .cloned()
        .collect();

    if job.options.mode.is_full() && !diarization.is_empty() {
        progress.begin(Stage::Overlaps).await?;
        overlaps = find_overlaps(&diarization, 0.05);
        progress.finish(Stage::Overlaps).await?;

        progress.begin(Stage::Annotate).await?;
        let _ = annotate_overlaps(&overlaps, &filtered, 3.0);
        progress.finish(Stage::Annotate).await?;

        progress.begin(Stage::Turns).await?;
        let _ = build_turns(
            &filtered,
            &diarization,
            job.options.agent_speaker.as_deref(),
            0.4,
        );
        progress.finish(Stage::Turns).await?;
    }

    progress.begin(Stage::Render).await?;
    let transcript = Transcript {
        schema: SCHEMA.to_owned(),
        source: SourceInfo {
            filename: job.input_name.clone(),
            sha256: job.input_sha256.clone().unwrap_or_default(),
            duration_seconds: duration,
            sample_rate: SAMPLE_RATE as u32,
            channels: 1,
        },
        engine: EngineInfo {
            asr: "whisper.cpp".to_owned(),
            model: state.config.model_label.clone(),
            language: detected_language,
        },
        settings: PipelineSettings {
            mode: job.options.mode,
            num_speakers: job.options.num_speakers,
            agent_speaker: job.options.agent_speaker.clone(),
        },
        vad,
        segments,
        diarization,
        overlaps,
    };

    write_results(&result_dir, job, &transcript, warning)?;
    progress.finish(Stage::Render).await?;
    Ok(())
}

async fn transcribe(
    state: &SharedState,
    job: &Job,
    samples: Arc<Vec<f32>>,
    progress: &mut Progress<'_>,
    cancel: &CancellationToken,
) -> Result<(Vec<Segment>, String), RunError> {
    let asr_progress = Arc::new(AsrProgress::default());
    let callback = asr_progress.callback();
    let abort = Arc::new(AtomicBool::new(false));
    let abort_task = {
        let abort = Arc::clone(&abort);
        let cancel = cancel.clone();
        tokio::spawn(async move {
            cancel.cancelled().await;
            abort.store(true, Ordering::Relaxed);
        })
    };
    let ticker = {
        let state = state.clone();
        let id = job.id.clone();
        let asr_progress = Arc::clone(&asr_progress);
        let base = stage_base(job.options.mode, Stage::Transcribe);
        let weight = Stage::Transcribe.weight(job.options.mode);
        let total_weight = total_weight(job.options.mode);
        let total = samples.len() as f64 / SAMPLE_RATE;
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let fraction = asr_progress.percent.load(Ordering::Relaxed) as f32 / 100.0;
                let overall = ((base + weight * fraction) / total_weight).clamp(0.0, 1.0);
                let mut live = state.live.lock().await;
                if let Some(entry) = live.get_mut(&id) {
                    entry.stage = Stage::Transcribe;
                    entry.stage_progress = Some(fraction);
                    entry.progress = overall;
                    entry.audio_seconds = Some(total * fraction as f64);
                    entry.audio_total_seconds = Some(total);
                }
            }
        })
    };

    let engine = Arc::clone(&state.engine);
    let language = job.options.language.clone();
    let asr = tokio::task::spawn_blocking(move || {
        engine.transcribe(samples.as_slice(), &language, callback, abort)
    })
    .await
    .map_err(|error| anyhow!("ASR task panicked: {error}"))?;

    abort_task.abort();
    ticker.abort();

    if cancel.is_cancelled() {
        return Err(RunError::Cancelled);
    }
    let (segments, detected) = asr?;
    progress.force(Stage::Transcribe, 1.0).await?;
    Ok((segments, detected))
}

struct Progress<'a> {
    state: &'a AppState,
    id: &'a str,
    mode: Mode,
    total_weight: f32,
}

impl<'a> Progress<'a> {
    fn new(state: &'a AppState, id: &'a str, mode: Mode) -> Self {
        Self {
            state,
            id,
            mode,
            total_weight: total_weight(mode),
        }
    }

    async fn begin(&mut self, stage: Stage) -> Result<()> {
        self.write(stage, 0.0).await?;
        self.state
            .store
            .update_progress(self.id, stage, self.overall(stage, 0.0))
            .await?;
        Ok(())
    }

    async fn finish(&mut self, stage: Stage) -> Result<()> {
        self.write(stage, 1.0).await?;
        self.state
            .store
            .update_progress(self.id, stage, self.overall(stage, 1.0))
            .await?;
        Ok(())
    }

    async fn force(&mut self, stage: Stage, fraction: f32) -> Result<()> {
        self.write(stage, fraction).await?;
        Ok(())
    }

    fn overall(&self, stage: Stage, fraction: f32) -> f32 {
        ((stage_base(self.mode, stage) + stage.weight(self.mode) * fraction) / self.total_weight)
            .clamp(0.0, 1.0)
    }

    async fn write(&self, stage: Stage, fraction: f32) -> Result<()> {
        let mut live = self.state.live.lock().await;
        live.insert(
            self.id.to_owned(),
            LiveProgress {
                stage,
                stage_progress: Some(fraction),
                progress: self.overall(stage, fraction),
                audio_seconds: None,
                audio_total_seconds: None,
                message: None,
            },
        );
        Ok(())
    }
}

fn stage_order() -> [Stage; 9] {
    [
        Stage::Convert,
        Stage::Transcribe,
        Stage::Vad,
        Stage::Filter,
        Stage::Diarize,
        Stage::Overlaps,
        Stage::Annotate,
        Stage::Turns,
        Stage::Render,
    ]
}

fn stage_base(mode: Mode, stage: Stage) -> f32 {
    let mut base = 0.0;
    for candidate in stage_order() {
        if candidate == stage {
            break;
        }
        base += candidate.weight(mode);
    }
    base
}

fn total_weight(mode: Mode) -> f32 {
    let total: f32 = stage_order()
        .into_iter()
        .map(|stage| stage.weight(mode))
        .sum();
    if total <= 0.0 { 1.0 } else { total }
}

async fn set_live(state: &AppState, id: &str, progress: LiveProgress) {
    state.live.lock().await.insert(id.to_owned(), progress);
}

async fn convert_audio(
    config: &ServerConfig,
    input: &Path,
    output: &Path,
    cancel: &CancellationToken,
) -> Result<(), RunError> {
    if cancel.is_cancelled() {
        return Err(RunError::Cancelled);
    }
    let result = tokio::process::Command::new(&config.ffmpeg)
        .kill_on_drop(true)
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-y")
        .arg("-i")
        .arg(input)
        .arg("-ac")
        .arg("1")
        .arg("-ar")
        .arg("16000")
        .arg("-c:a")
        .arg("pcm_s16le")
        .arg(output)
        .output()
        .await
        .with_context(|| format!("failed to run {}", config.ffmpeg.display()))?;
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        return Err(RunError::Failed(anyhow!(
            "ffmpeg could not decode {}: {stderr}",
            input.display()
        )));
    }
    if cancel.is_cancelled() {
        return Err(RunError::Cancelled);
    }
    Ok(())
}

fn read_wav(path: &Path) -> Result<Vec<f32>> {
    let mut reader = hound::WavReader::open(path)
        .with_context(|| format!("failed to open {}", path.display()))?;
    let spec = reader.spec();
    if spec.channels != 1 || spec.sample_rate != SAMPLE_RATE as u32 || spec.bits_per_sample != 16 {
        bail!(
            "unexpected WAV format: {} Hz, {} channel(s), {} bits",
            spec.sample_rate,
            spec.channels,
            spec.bits_per_sample
        );
    }
    let samples: Result<Vec<i16>, _> = reader.samples::<i16>().collect();
    Ok(samples?
        .into_iter()
        .map(|sample| sample as f32 / 32768.0)
        .collect())
}

fn write_results(
    result_dir: &Path,
    job: &Job,
    transcript: &Transcript,
    warning: Option<String>,
) -> Result<()> {
    let mut files = BTreeMap::new();
    write_artifact(
        result_dir,
        "transcript.json",
        render::render_json(transcript),
        &mut files,
    )?;

    let filtered: Vec<Segment> = transcript
        .segments
        .iter()
        .filter(|segment| segment.filtered)
        .cloned()
        .collect();
    let formats = &job.options.formats;
    if formats.iter().any(|format| format == "txt") {
        write_artifact(
            result_dir,
            "transcript.txt",
            render::render_txt(&filtered, false),
            &mut files,
        )?;
    }
    if formats.iter().any(|format| format == "srt") {
        write_artifact(
            result_dir,
            "transcript.srt",
            render::render_srt(&filtered, false),
            &mut files,
        )?;
    }
    if formats.iter().any(|format| format == "md") {
        write_artifact(
            result_dir,
            "transcript.md",
            render::render_md(transcript, true),
            &mut files,
        )?;
    }
    if formats.iter().any(|format| format == "vtt") {
        write_artifact(
            result_dir,
            "transcript.vtt",
            render::render_vtt(&filtered),
            &mut files,
        )?;
    }
    if formats.iter().any(|format| format == "tsv") {
        write_artifact(
            result_dir,
            "transcript.tsv",
            render::render_tsv(&filtered),
            &mut files,
        )?;
    }

    write_artifact(
        result_dir,
        "vad.csv",
        render::render_vad_csv(&transcript.vad),
        &mut files,
    )?;

    if job.options.mode.is_full() {
        write_artifact(
            result_dir,
            "transcript.raw.txt",
            render::render_txt(&transcript.segments, false),
            &mut files,
        )?;
        write_artifact(
            result_dir,
            "transcript.raw.srt",
            render::render_srt(&transcript.segments, false),
            &mut files,
        )?;
        if !transcript.diarization.is_empty() {
            write_artifact(
                result_dir,
                "diarization.txt",
                render::render_diarization_txt(&transcript.diarization),
                &mut files,
            )?;
            write_artifact(
                result_dir,
                "overlaps.csv",
                render::render_overlaps_csv(&transcript.overlaps),
                &mut files,
            )?;
            let annotated = annotate_overlaps(&transcript.overlaps, &filtered, 3.0);
            write_artifact(
                result_dir,
                "overlaps-annotated.csv",
                render::render_annotated_csv(&annotated),
                &mut files,
            )?;
            let turns = build_turns(
                &filtered,
                &transcript.diarization,
                job.options.agent_speaker.as_deref(),
                0.4,
            );
            tracing::info!(
                job = %job.id,
                hint = ?turns.pronoun_scores,
                "role hint from second-person pronoun score"
            );
            write_artifact(
                result_dir,
                "turns.jsonl",
                render::render_turns_jsonl(&turns.records),
                &mut files,
            )?;
        }
    }

    let manifest = Manifest {
        schema: SCHEMA.to_owned(),
        job_id: job.id.clone(),
        created_at: job.created_at,
        status: crate::model::JobStatus::Completed,
        source: transcript.source.clone(),
        engine: transcript.engine.clone(),
        settings: transcript.settings.clone(),
        stages: Vec::<StageRecord>::new(),
        files,
        warning,
    };
    write_artifact(
        result_dir,
        "manifest.json",
        render::render_manifest(&manifest),
        &mut BTreeMap::new(),
    )?;
    Ok(())
}

fn write_artifact(
    directory: &Path,
    name: &str,
    contents: String,
    files: &mut BTreeMap<String, FileRecord>,
) -> Result<()> {
    let path = directory.join(name);
    std::fs::write(&path, contents.as_bytes())
        .with_context(|| format!("failed to write {}", path.display()))?;
    files.insert(
        name.to_owned(),
        FileRecord {
            bytes: contents.len() as u64,
            sha256: hex_sha256(contents.as_bytes()),
        },
    );
    Ok(())
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}
