use std::path::Path;

use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Utc};
use sqlx::Row;
use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};

use crate::model::{Job, JobOptions, Stage};

#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
}

impl Store {
    pub async fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await
            .with_context(|| format!("failed to open {}", path.display()))?;
        let store = Self { pool };
        store.migrate().await?;
        Ok(store)
    }

    async fn migrate(&self) -> Result<()> {
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS jobs (
                id TEXT PRIMARY KEY,
                status TEXT NOT NULL,
                options_json TEXT NOT NULL,
                input_name TEXT NOT NULL,
                input_path TEXT NOT NULL,
                input_sha256 TEXT,
                duration_seconds REAL,
                created_at TEXT NOT NULL,
                started_at TEXT,
                finished_at TEXT,
                stage TEXT NOT NULL,
                progress REAL NOT NULL DEFAULT 0,
                error TEXT,
                result_dir TEXT NOT NULL
            )
            "#,
        )
        .execute(&self.pool)
        .await?;
        sqlx::query("CREATE INDEX IF NOT EXISTS jobs_status_created ON jobs(status, created_at)")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn create(&self, job: &Job) -> Result<()> {
        let options = serde_json::to_string(&job.options)?;
        sqlx::query(
            r#"
            INSERT INTO jobs
                (id, status, options_json, input_name, input_path, input_sha256,
                 duration_seconds, created_at, started_at, finished_at, stage,
                 progress, error, result_dir)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&job.id)
        .bind(job.status.as_str())
        .bind(options)
        .bind(&job.input_name)
        .bind(&job.input_path)
        .bind(&job.input_sha256)
        .bind(job.duration_seconds)
        .bind(job.created_at.to_rfc3339())
        .bind(job.started_at.map(|value| value.to_rfc3339()))
        .bind(job.finished_at.map(|value| value.to_rfc3339()))
        .bind(job.stage.as_str())
        .bind(job.progress)
        .bind(&job.error)
        .bind(&job.result_dir)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get(&self, id: &str) -> Result<Option<Job>> {
        let row = sqlx::query("SELECT * FROM jobs WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| row_to_job(&row)).transpose()
    }

    pub async fn list(&self, limit: u32) -> Result<Vec<Job>> {
        let rows = sqlx::query("SELECT * FROM jobs ORDER BY created_at DESC LIMIT ?")
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(row_to_job).collect()
    }

    pub async fn next_queued(&self) -> Result<Option<Job>> {
        let row = sqlx::query(
            "SELECT * FROM jobs WHERE status = 'queued' ORDER BY created_at ASC LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| row_to_job(&row)).transpose()
    }

    pub async fn queue_position(&self, job: &Job) -> Result<i64> {
        let row = sqlx::query(
            "SELECT COUNT(*) AS n FROM jobs WHERE status = 'queued' AND created_at < ?",
        )
        .bind(job.created_at.to_rfc3339())
        .fetch_one(&self.pool)
        .await?;
        Ok(row.try_get::<i64, _>("n").unwrap_or(0) + 1)
    }

    pub async fn mark_running(&self, id: &str) -> Result<()> {
        sqlx::query(
            "UPDATE jobs SET status = 'running', started_at = ?, stage = 'convert', progress = 0 WHERE id = ?",
        )
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn update_progress(&self, id: &str, stage: Stage, progress: f32) -> Result<()> {
        sqlx::query("UPDATE jobs SET stage = ?, progress = ? WHERE id = ?")
            .bind(stage.as_str())
            .bind(progress.clamp(0.0, 1.0))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn complete(&self, id: &str) -> Result<()> {
        sqlx::query(
            "UPDATE jobs SET status = 'completed', stage = 'done', progress = 1, finished_at = ? WHERE id = ?",
        )
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn fail(&self, id: &str, error: &str) -> Result<()> {
        sqlx::query("UPDATE jobs SET status = 'failed', error = ?, finished_at = ? WHERE id = ?")
            .bind(error)
            .bind(Utc::now().to_rfc3339())
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn cancel(&self, id: &str) -> Result<bool> {
        let changed = sqlx::query(
            "UPDATE jobs SET status = 'cancelled', finished_at = ? WHERE id = ? AND status IN ('queued', 'running')",
        )
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(changed > 0)
    }

    pub async fn set_duration(&self, id: &str, duration: f64) -> Result<()> {
        sqlx::query("UPDATE jobs SET duration_seconds = ? WHERE id = ?")
            .bind(duration)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn fail_interrupted(&self) -> Result<u64> {
        let result = sqlx::query(
            "UPDATE jobs SET status = 'failed', error = 'interrupted by service restart', finished_at = ? WHERE status = 'running'",
        )
        .bind(Utc::now().to_rfc3339())
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }

    pub async fn delete(&self, id: &str) -> Result<bool> {
        let changed = sqlx::query("DELETE FROM jobs WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(changed > 0)
    }
}

fn row_to_job(row: &sqlx::sqlite::SqliteRow) -> Result<Job> {
    let options_json: String = row.try_get("options_json")?;
    let options: JobOptions = serde_json::from_str(&options_json).with_context(|| {
        format!(
            "invalid options_json for job {}",
            row.try_get::<String, _>("id").unwrap_or_default()
        )
    })?;
    let status: String = row.try_get("status")?;
    let stage: String = row.try_get("stage")?;
    Ok(Job {
        id: row.try_get("id")?,
        status: status.parse().map_err(|error: String| anyhow!(error))?,
        options,
        input_name: row.try_get("input_name")?,
        input_path: row.try_get("input_path")?,
        input_sha256: row.try_get("input_sha256")?,
        duration_seconds: row.try_get("duration_seconds")?,
        created_at: parse_time(&row.try_get::<String, _>("created_at")?)?,
        started_at: row
            .try_get::<Option<String>, _>("started_at")?
            .map(|value| parse_time(&value))
            .transpose()?,
        finished_at: row
            .try_get::<Option<String>, _>("finished_at")?
            .map(|value| parse_time(&value))
            .transpose()?,
        stage: stage.parse().map_err(|error: String| anyhow!(error))?,
        progress: row.try_get::<f64, _>("progress").unwrap_or(0.0) as f32,
        error: row.try_get("error")?,
        result_dir: row.try_get("result_dir")?,
    })
}

fn parse_time(value: &str) -> Result<DateTime<Utc>> {
    Ok(DateTime::parse_from_rfc3339(value)
        .with_context(|| format!("invalid timestamp: {value}"))?
        .with_timezone(&Utc))
}
