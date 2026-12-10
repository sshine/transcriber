use std::path::PathBuf;

use anyhow::{Context, Result, anyhow};
use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::engine::diarize::DiarizationConfig;
use crate::model::{DEFAULT_FORMATS, Mode};

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum ModeArg {
    Full,
    Transcribe,
}

impl From<ModeArg> for Mode {
    fn from(value: ModeArg) -> Self {
        match value {
            ModeArg::Full => Self::Full,
            ModeArg::Transcribe => Self::Transcribe,
        }
    }
}

#[derive(Parser, Debug)]
#[command(
    name = "transcriber",
    version,
    about = "Self-hosted Whisper transcription and conversation analysis"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Run the HTTP/WebSocket service.
    Serve(ServeArgs),
    /// Upload one or more audio files and return a ticket.
    Submit(SubmitArgs),
    /// Print the current state of one or more jobs.
    Status(StatusArgs),
    /// Attach to one or more jobs and wait for completion.
    Wait(WaitArgs),
    /// Download one artifact from a completed job.
    Get(GetArgs),
    /// Cancel one or more jobs.
    Cancel(CancelArgs),
    /// List recent jobs.
    List(ListArgs),
    /// Print the agent skill bundled with this binary.
    Instructions,
}

#[derive(Args, Clone, Debug)]
pub struct ClientArgs {
    /// Base URL of the service.
    #[arg(long, env = "TRANSCRIBER_URL", default_value = "http://127.0.0.1:8720")]
    pub endpoint: String,

    /// Bearer token, when the service requires one.
    #[arg(long, env = "TRANSCRIBER_TOKEN")]
    pub token: Option<String>,
}

#[derive(Args, Debug)]
pub struct ServeArgs {
    /// Address to listen on.
    #[arg(long, env = "TRANSCRIBER_BIND", default_value = "127.0.0.1:8720")]
    pub bind: String,

    /// Directory for the SQLite database, job inputs and results.
    #[arg(long, env = "TRANSCRIBER_DATA_DIR")]
    pub data_dir: Option<PathBuf>,

    /// Whisper model in ggml format.
    #[arg(long, env = "TRANSCRIBER_MODEL")]
    pub model: Option<PathBuf>,

    /// Human-readable model name used in transcripts and the API.
    #[arg(long, env = "TRANSCRIBER_MODEL_LABEL")]
    pub model_label: Option<String>,

    /// whisper.cpp Silero VAD model.
    #[arg(long, env = "TRANSCRIBER_VAD_MODEL")]
    pub vad_model: Option<PathBuf>,

    /// pyannote segmentation model for diarization.
    #[arg(long, env = "TRANSCRIBER_SEGMENTATION_MODEL")]
    pub segmentation_model: Option<PathBuf>,

    /// Speaker embedding model for diarization.
    #[arg(long, env = "TRANSCRIBER_EMBEDDING_MODEL")]
    pub embedding_model: Option<PathBuf>,

    /// ffmpeg executable used to decode input audio.
    #[arg(long, env = "TRANSCRIBER_FFMPEG", default_value = "ffmpeg")]
    pub ffmpeg: PathBuf,

    /// CPU threads for ASR and diarization.
    #[arg(long, env = "TRANSCRIBER_THREADS")]
    pub threads: Option<usize>,

    /// Require this bearer token on every request.
    #[arg(long, env = "TRANSCRIBER_TOKEN")]
    pub token: Option<String>,

    /// Keep uploaded audio after a successful job.
    #[arg(long, env = "TRANSCRIBER_KEEP_INPUT")]
    pub keep_input: bool,

    /// Delete job directories older than this many days. 0 keeps forever.
    #[arg(long, env = "TRANSCRIBER_RETENTION_DAYS", default_value_t = 0)]
    pub retention_days: u64,

    /// Maximum upload size in MiB.
    #[arg(long, default_value_t = 512)]
    pub max_upload_mib: u64,

    /// Maximum accepted audio duration in seconds.
    #[arg(long, default_value_t = 4 * 60 * 60)]
    pub max_duration_seconds: u64,

    /// Default mode for jobs that do not specify one.
    #[arg(long, value_enum, default_value_t = ModeArg::Full)]
    pub default_mode: ModeArg,
}

#[derive(Args, Debug)]
pub struct SubmitArgs {
    #[command(flatten)]
    pub client: ClientArgs,

    /// Audio files to submit.
    #[arg(required = true)]
    pub files: Vec<PathBuf>,

    /// Pipeline mode.
    #[arg(long, value_enum, default_value_t = ModeArg::Full)]
    pub mode: ModeArg,

    /// Spoken language, or "auto".
    #[arg(long, default_value = "auto")]
    pub language: String,

    /// Model name understood by the service.
    #[arg(long)]
    pub model: Option<String>,

    /// Number of speakers for diarization.
    #[arg(long, default_value_t = 2)]
    pub num_speakers: u32,

    /// Diarization label of the agent, e.g. speaker_01.
    #[arg(long)]
    pub agent_speaker: Option<String>,

    /// Comma-separated output formats.
    #[arg(long, value_delimiter = ',', default_values = DEFAULT_FORMATS)]
    pub formats: Vec<String>,

    /// Wait for the job and download the result.
    #[arg(long)]
    pub wait: bool,

    /// Use polling instead of the WebSocket progress channel.
    #[arg(long)]
    pub poll: bool,

    /// Directory for downloaded artifacts (default: beside the input).
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Print machine-readable JSON on stdout.
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct StatusArgs {
    #[command(flatten)]
    pub client: ClientArgs,

    #[arg(required = true)]
    pub ids: Vec<String>,

    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct WaitArgs {
    #[command(flatten)]
    pub client: ClientArgs,

    #[arg(required = true)]
    pub ids: Vec<String>,

    /// Use polling instead of the WebSocket progress channel.
    #[arg(long)]
    pub poll: bool,

    /// Directory for downloaded artifacts (default: current directory).
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Give up after this many seconds.
    #[arg(long, default_value_t = 24 * 60 * 60)]
    pub timeout: u64,

    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct GetArgs {
    #[command(flatten)]
    pub client: ClientArgs,

    pub id: String,

    /// Artifact name: json, txt, srt, md, vtt, tsv, vad.csv, diarization.txt,
    /// overlaps.csv, overlaps-annotated.csv, turns.jsonl, manifest.json, or zip.
    #[arg(long, default_value = "md")]
    pub format: String,

    /// Write to this path, or "-" for stdout.
    #[arg(short, long)]
    pub output: Option<String>,
}

#[derive(Args, Debug)]
pub struct CancelArgs {
    #[command(flatten)]
    pub client: ClientArgs,

    #[arg(required = true)]
    pub ids: Vec<String>,
}

#[derive(Args, Debug)]
pub struct ListArgs {
    #[command(flatten)]
    pub client: ClientArgs,

    #[arg(long, default_value_t = 20)]
    pub limit: u32,

    #[arg(long)]
    pub json: bool,
}

#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub bind: String,
    pub data_dir: PathBuf,
    pub model: PathBuf,
    pub model_label: String,
    pub vad_model: PathBuf,
    pub diarization: Option<DiarizationConfig>,
    pub ffmpeg: PathBuf,
    pub threads: usize,
    pub token: Option<String>,
    pub keep_input: bool,
    pub retention_days: u64,
    pub max_upload_bytes: usize,
    pub max_duration_seconds: f64,
    pub default_mode: Mode,
}

impl ServerConfig {
    pub fn from_args(args: ServeArgs) -> Result<Self> {
        let data_dir = args.data_dir.unwrap_or_else(default_data_dir);
        let model = args
            .model
            .ok_or_else(|| anyhow!("set --model or TRANSCRIBER_MODEL to a ggml whisper model"))?;
        let vad_model = args.vad_model.ok_or_else(|| {
            anyhow!("set --vad-model or TRANSCRIBER_VAD_MODEL to the Silero VAD model")
        })?;
        for path in [&model, &vad_model] {
            if !path.is_file() {
                return Err(anyhow!("model file does not exist: {}", path.display()));
            }
        }
        let model_label = args.model_label.unwrap_or_else(|| {
            model
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "whisper".to_owned())
        });

        let threads = args
            .threads
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()));

        let diarization = match (args.segmentation_model, args.embedding_model) {
            (Some(segmentation_model), Some(embedding_model)) => {
                for path in [&segmentation_model, &embedding_model] {
                    if !path.is_file() {
                        return Err(anyhow!(
                            "diarization model file does not exist: {}",
                            path.display()
                        ));
                    }
                }
                Some(DiarizationConfig::new(
                    segmentation_model,
                    embedding_model,
                    2,
                    threads,
                ))
            }
            (None, None) => None,
            _ => {
                return Err(anyhow!(
                    "set both --segmentation-model and --embedding-model, or neither"
                ));
            }
        };

        Ok(Self {
            bind: args.bind,
            data_dir,
            model,
            model_label,
            vad_model,
            diarization,
            ffmpeg: args.ffmpeg,
            threads,
            token: args.token,
            keep_input: args.keep_input,
            retention_days: args.retention_days,
            max_upload_bytes: args.max_upload_mib as usize * 1024 * 1024,
            max_duration_seconds: args.max_duration_seconds as f64,
            default_mode: args.default_mode.into(),
        })
    }
}

pub fn default_data_dir() -> PathBuf {
    if let Some(path) = std::env::var_os("XDG_DATA_HOME") {
        PathBuf::from(path).join("transcriber")
    } else if let Some(home) = std::env::var_os("HOME") {
        PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("transcriber")
    } else {
        PathBuf::from(".transcriber")
    }
}

impl ClientArgs {
    pub fn base_url(&self) -> Result<String> {
        let url = self.endpoint.trim_end_matches('/');
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(anyhow!("endpoint must start with http:// or https://"));
        }
        Ok(url.to_owned())
    }
}

pub fn parse_formats(formats: &[String]) -> Result<Vec<String>> {
    let mut result = Vec::new();
    for format in formats {
        let format = format.trim();
        if format.is_empty() {
            continue;
        }
        if !crate::model::ALL_FORMATS.contains(&format) {
            return Err(anyhow!(
                "unknown format: {format}; expected one of {}",
                crate::model::ALL_FORMATS.join(", ")
            ));
        }
        result.push(format.to_owned());
    }
    if result.is_empty() {
        result = DEFAULT_FORMATS.iter().map(|s| (*s).to_owned()).collect();
    }
    result.sort();
    result.dedup();
    Ok(result)
}

pub fn ensure_parent(path: &std::path::Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    Ok(())
}
