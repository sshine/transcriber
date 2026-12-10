use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use tokio::sync::{Mutex, Notify};
use tokio_util::sync::CancellationToken;

use crate::config::ServerConfig;
use crate::engine::diarize::DiarizationConfig;
use crate::engine::whisper::WhisperEngine;
use crate::model::LiveProgress;
use crate::store::Store;

pub struct AppState {
    pub config: ServerConfig,
    pub store: Store,
    pub engine: Arc<WhisperEngine>,
    pub diarization: Option<DiarizationConfig>,
    pub live: Mutex<HashMap<String, LiveProgress>>,
    pub cancellations: Mutex<HashMap<String, CancellationToken>>,
    pub notify: Notify,
    pub started_at: DateTime<Utc>,
}

pub type SharedState = Arc<AppState>;

impl AppState {
    pub async fn load(config: ServerConfig) -> Result<Self> {
        std::fs::create_dir_all(&config.data_dir)
            .with_context(|| format!("failed to create {}", config.data_dir.display()))?;
        for directory in ["jobs", "tmp"] {
            std::fs::create_dir_all(config.data_dir.join(directory))?;
        }
        let store = Store::open(&config.data_dir.join("jobs.sqlite")).await?;
        let interrupted = store.fail_interrupted().await?;
        if interrupted > 0 {
            tracing::warn!(interrupted, "marked interrupted jobs as failed");
        }
        if config.retention_days > 0 {
            prune_old_jobs(&store, &config.data_dir, config.retention_days).await?;
        }
        let engine = WhisperEngine::load(&config.model, &config.vad_model, config.threads)?;
        let diarization = config.diarization.clone();
        Ok(Self {
            config,
            store,
            engine: Arc::new(engine),
            diarization,
            live: Mutex::new(HashMap::new()),
            cancellations: Mutex::new(HashMap::new()),
            notify: Notify::new(),
            started_at: Utc::now(),
        })
    }

    pub fn job_dir(&self, id: &str) -> PathBuf {
        self.config.data_dir.join("jobs").join(id)
    }

    pub fn result_dir(&self, id: &str) -> PathBuf {
        self.job_dir(id).join("result")
    }
}

async fn prune_old_jobs(store: &Store, data_dir: &Path, retention_days: u64) -> Result<()> {
    let cutoff = Utc::now() - chrono::Duration::days(retention_days as i64);
    for job in store.list(10_000).await? {
        if job.status.is_terminal() && job.finished_at.is_some_and(|time| time < cutoff) {
            let directory = data_dir.join("jobs").join(&job.id);
            let _ = std::fs::remove_dir_all(&directory);
            store.delete(&job.id).await?;
            tracing::info!(job = %job.id, "pruned expired job");
        }
    }
    Ok(())
}
