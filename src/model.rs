//! The wire and on-disk types shared by the server, the CLI and the skill.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const SCHEMA: &str = "transcriber/v1";
pub const DEFAULT_FORMATS: &[&str] = &["txt", "srt", "md"];
pub const ALL_FORMATS: &[&str] = &["json", "txt", "srt", "md", "vtt", "tsv"];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    #[default]
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

impl fmt::Display for JobStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for JobStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "queued" => Ok(Self::Queued),
            "running" => Ok(Self::Running),
            "completed" => Ok(Self::Completed),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(format!("unknown job status: {other}")),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Full,
    Transcribe,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Transcribe => "transcribe",
        }
    }

    pub fn is_full(self) -> bool {
        self == Self::Full
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Mode {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "full" => Ok(Self::Full),
            "transcribe" | "fast" => Ok(Self::Transcribe),
            other => Err(format!("unknown mode: {other}")),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    #[default]
    Queued,
    Convert,
    Transcribe,
    Vad,
    Filter,
    Diarize,
    Overlaps,
    Annotate,
    Turns,
    Render,
    Done,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Convert => "convert",
            Self::Transcribe => "transcribe",
            Self::Vad => "vad",
            Self::Filter => "filter",
            Self::Diarize => "diarize",
            Self::Overlaps => "overlaps",
            Self::Annotate => "annotate",
            Self::Turns => "turns",
            Self::Render => "render",
            Self::Done => "done",
        }
    }

    /// The share of a full job that this stage is expected to consume.
    pub fn weight(self, mode: Mode) -> f32 {
        match (mode, self) {
            (_, Self::Queued | Self::Done) => 0.0,
            (_, Self::Convert) => 0.02,
            (_, Self::Transcribe) => 0.72,
            (_, Self::Vad) => 0.03,
            (_, Self::Filter) => 0.01,
            (Mode::Transcribe, _) => 0.0,
            (Mode::Full, Self::Diarize) => 0.19,
            (Mode::Full, Self::Overlaps) => 0.01,
            (Mode::Full, Self::Annotate) => 0.01,
            (Mode::Full, Self::Turns) => 0.01,
            (_, Self::Render) => 0.01,
        }
    }
}

impl fmt::Display for Stage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Stage {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "queued" => Ok(Self::Queued),
            "convert" => Ok(Self::Convert),
            "transcribe" => Ok(Self::Transcribe),
            "vad" => Ok(Self::Vad),
            "filter" => Ok(Self::Filter),
            "diarize" => Ok(Self::Diarize),
            "overlaps" => Ok(Self::Overlaps),
            "annotate" => Ok(Self::Annotate),
            "turns" => Ok(Self::Turns),
            "render" => Ok(Self::Render),
            "done" => Ok(Self::Done),
            other => Err(format!("unknown stage: {other}")),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct JobOptions {
    pub mode: Mode,
    pub language: String,
    pub model: Option<String>,
    pub num_speakers: u32,
    pub agent_speaker: Option<String>,
    pub formats: Vec<String>,
}

impl Default for JobOptions {
    fn default() -> Self {
        Self {
            mode: Mode::Full,
            language: "auto".to_owned(),
            model: None,
            num_speakers: 2,
            agent_speaker: None,
            formats: DEFAULT_FORMATS.iter().map(|s| (*s).to_owned()).collect(),
        }
    }
}

impl JobOptions {
    pub fn normalize(&mut self) -> Result<(), String> {
        if self.num_speakers == 0 || self.num_speakers > 20 {
            return Err("num_speakers must be between 1 and 20".to_owned());
        }
        if self.formats.is_empty() {
            self.formats = DEFAULT_FORMATS.iter().map(|s| (*s).to_owned()).collect();
        }
        for format in &self.formats {
            if !ALL_FORMATS.contains(&format.as_str()) {
                return Err(format!(
                    "unknown format: {format}; expected one of {}",
                    ALL_FORMATS.join(", ")
                ));
            }
        }
        self.formats.sort();
        self.formats.dedup();
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub status: JobStatus,
    pub options: JobOptions,
    pub input_name: String,
    pub input_path: String,
    pub input_sha256: Option<String>,
    pub duration_seconds: Option<f64>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub stage: Stage,
    pub progress: f32,
    pub error: Option<String>,
    pub result_dir: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LiveProgress {
    pub stage: Stage,
    pub stage_progress: Option<f32>,
    pub progress: f32,
    pub audio_seconds: Option<f64>,
    pub audio_total_seconds: Option<f64>,
    pub message: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JobView {
    pub id: String,
    pub status: JobStatus,
    pub options: JobOptions,
    pub input_name: String,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub stage: Stage,
    pub progress: f32,
    pub stage_progress: Option<f32>,
    pub audio_seconds: Option<f64>,
    pub audio_total_seconds: Option<f64>,
    pub queue_position: Option<i64>,
    pub error: Option<String>,
    pub status_url: String,
    pub events_url: String,
    pub result_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreatedJob {
    pub id: String,
    pub status: JobStatus,
    pub queue_position: i64,
    pub status_url: String,
    pub events_url: String,
    pub result_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JobEvent {
    pub seq: u64,
    pub event: String,
    pub job: JobView,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Interval {
    pub start: f64,
    pub end: f64,
}

impl Interval {
    pub fn new(start: f64, end: f64) -> Self {
        Self { start, end }
    }

    pub fn duration(self) -> f64 {
        (self.end - self.start).max(0.0)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Word {
    pub start: f64,
    pub end: f64,
    pub word: String,
    pub probability: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<Word>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speech_coverage: Option<f64>,
    #[serde(default)]
    pub filtered: bool,
}

impl Segment {
    pub fn new(start: f64, end: f64, text: String) -> Self {
        Self {
            start,
            end,
            text,
            words: Vec::new(),
            speaker: None,
            speech_coverage: None,
            filtered: false,
        }
    }

    pub fn duration(&self) -> f64 {
        (self.end - self.start).max(0.0)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiarizationSegment {
    pub start: f64,
    pub end: f64,
    pub speaker: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Overlap {
    pub start: f64,
    pub end: f64,
    pub speakers: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OverlapRef {
    pub speaker: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TurnRecord {
    pub index: usize,
    pub speaker: String,
    pub role: String,
    pub start: f64,
    pub end: f64,
    pub duration: f64,
    pub text: String,
    pub words: usize,
    pub overlap_duration: f64,
    pub overlaps: Vec<OverlapRef>,
    pub barge_in: bool,
    pub preceding_gap: Option<f64>,
    pub following_gap: Option<f64>,
    pub raw_segments: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidate_interruption: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidate_clean_start: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceInfo {
    pub filename: String,
    pub sha256: String,
    pub duration_seconds: f64,
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EngineInfo {
    pub asr: String,
    pub model: String,
    pub language: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PipelineSettings {
    pub mode: Mode,
    pub num_speakers: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_speaker: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Transcript {
    pub schema: String,
    pub source: SourceInfo,
    pub engine: EngineInfo,
    pub settings: PipelineSettings,
    pub vad: Vec<Interval>,
    pub segments: Vec<Segment>,
    pub diarization: Vec<DiarizationSegment>,
    pub overlaps: Vec<Overlap>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StageRecord {
    pub stage: Stage,
    pub seconds: f64,
    pub status: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileRecord {
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: String,
    pub job_id: String,
    pub created_at: DateTime<Utc>,
    pub status: JobStatus,
    pub source: SourceInfo,
    pub engine: EngineInfo,
    pub settings: PipelineSettings,
    pub stages: Vec<StageRecord>,
    pub files: BTreeMap<String, FileRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrorDetail {
    pub code: String,
    pub message: String,
}

impl ErrorBody {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            error: ErrorDetail {
                code: code.into(),
                message: message.into(),
            },
        }
    }
}

/// Round to milliseconds for stable text output.
pub fn ms(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}
