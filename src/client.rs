use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use serde::Serialize;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use crate::config::ClientArgs;
use crate::model::{CreatedJob, JobEvent, JobOptions, JobStatus, JobView};

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    base: String,
    token: Option<String>,
}

impl Client {
    pub fn new(args: &ClientArgs) -> Result<Self> {
        let base = args.base_url()?;
        let mut headers = reqwest::header::HeaderMap::new();
        if let Some(token) = &args.token {
            headers.insert(
                AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {token}"))
                    .context("token contains invalid header characters")?,
            );
        }
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .timeout(Duration::from_secs(600))
            .build()?;
        Ok(Self {
            http,
            base,
            token: args.token.clone(),
        })
    }

    pub async fn submit(
        &self,
        path: &Path,
        options: &JobOptions,
        filename: &str,
    ) -> Result<CreatedJob> {
        let bytes = tokio::fs::read(path)
            .await
            .with_context(|| format!("failed to read {}", path.display()))?;
        let mut url = reqwest::Url::parse(&format!("{}/v1/jobs", self.base))?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("filename", filename);
            query.append_pair("mode", options.mode.as_str());
            query.append_pair("language", &options.language);
            query.append_pair("num_speakers", &options.num_speakers.to_string());
            query.append_pair("formats", &options.formats.join(","));
            if let Some(model) = &options.model {
                query.append_pair("model", model);
            }
            if let Some(agent) = &options.agent_speaker {
                query.append_pair("agent_speaker", agent);
            }
        }
        let response = self
            .http
            .post(url)
            .header(CONTENT_TYPE, "application/octet-stream")
            .body(bytes)
            .send()
            .await?;
        let status = response.status();
        let body = response.bytes().await?;
        if !status.is_success() {
            bail!("{}", error_message(status.as_u16(), &body));
        }
        Ok(serde_json::from_slice(&body)?)
    }

    pub async fn get(&self, id: &str) -> Result<JobView> {
        let response = self
            .http
            .get(format!("{}/v1/jobs/{id}", self.base))
            .send()
            .await?;
        let status = response.status();
        let body = response.bytes().await?;
        if !status.is_success() {
            bail!("{}", error_message(status.as_u16(), &body));
        }
        Ok(serde_json::from_slice(&body)?)
    }

    pub async fn list(&self, limit: u32) -> Result<Vec<JobView>> {
        let response = self
            .http
            .get(format!("{}/v1/jobs?limit={limit}", self.base))
            .send()
            .await?;
        let status = response.status();
        let body = response.bytes().await?;
        if !status.is_success() {
            bail!("{}", error_message(status.as_u16(), &body));
        }
        Ok(serde_json::from_slice(&body)?)
    }

    pub async fn cancel(&self, id: &str) -> Result<u16> {
        let response = self
            .http
            .delete(format!("{}/v1/jobs/{id}", self.base))
            .send()
            .await?;
        Ok(response.status().as_u16())
    }

    pub async fn artifact(&self, id: &str, artifact: &str) -> Result<Vec<u8>> {
        let response = self
            .http
            .get(format!("{}/v1/jobs/{id}/result/{artifact}", self.base))
            .send()
            .await?;
        let status = response.status();
        let body = response.bytes().await?;
        if !status.is_success() {
            bail!("{}", error_message(status.as_u16(), &body));
        }
        Ok(body.to_vec())
    }

    pub async fn zip(&self, id: &str) -> Result<Vec<u8>> {
        let response = self
            .http
            .get(format!("{}/v1/jobs/{id}/result", self.base))
            .send()
            .await?;
        let status = response.status();
        let body = response.bytes().await?;
        if !status.is_success() {
            bail!("{}", error_message(status.as_u16(), &body));
        }
        Ok(body.to_vec())
    }

    /// Wait for a job, using the WebSocket channel and falling back to polling.
    pub async fn wait(&self, id: &str, poll: bool, quiet: bool) -> Result<JobView> {
        if !poll {
            match self.wait_websocket(id, quiet).await {
                Ok(view) => return Ok(view),
                Err(error) => {
                    if !quiet {
                        eprintln!("websocket unavailable ({error:#}); polling instead");
                    }
                }
            }
        }
        self.wait_polling(id, quiet).await
    }

    async fn wait_websocket(&self, id: &str, quiet: bool) -> Result<JobView> {
        let mut base = self.base.clone();
        if base.starts_with("https://") {
            base = base.replacen("https://", "wss://", 1);
        } else {
            base = base.replacen("http://", "ws://", 1);
        }
        let url = reqwest::Url::parse(&format!("{base}/v1/jobs/{id}/events"))?;
        let mut request = url.as_str().into_client_request()?;
        if let Some(token) = &self.token {
            request.headers_mut().insert(
                AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {token}"))?,
            );
        }
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await?;
        while let Some(message) = socket.next().await {
            match message? {
                Message::Text(text) => {
                    let event: JobEvent = serde_json::from_str(text.as_str())?;
                    print_progress(&event.job, quiet);
                    if event.job.status.is_terminal() {
                        let _ = socket.close(None).await;
                        return terminal_status(event.job);
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        bail!("the progress socket closed before the job finished")
    }

    async fn wait_polling(&self, id: &str, quiet: bool) -> Result<JobView> {
        let mut last = String::new();
        loop {
            let view = self.get(id).await?;
            let line = format!("{} {}", view.stage, view.progress);
            if line != last {
                print_progress(&view, quiet);
                last = line;
            }
            if view.status.is_terminal() {
                return terminal_status(view);
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    pub async fn download(
        &self,
        id: &str,
        input_name: &str,
        output: Option<&Path>,
    ) -> Result<Vec<PathBuf>> {
        let bytes = self.zip(id).await?;
        let directory = match output {
            Some(path) => path.to_path_buf(),
            None => PathBuf::from("."),
        };
        std::fs::create_dir_all(&directory)?;
        let stem = Path::new(input_name)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| id.to_owned());
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
        let mut written = Vec::new();
        for index in 0..archive.len() {
            let mut file = archive.by_index(index)?;
            let Some(name) = file.enclosed_name() else {
                continue;
            };
            let name = name
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let target_name = rename_artifact(&name, &stem);
            let target = directory.join(target_name);
            let mut contents = Vec::new();
            std::io::Read::read_to_end(&mut file, &mut contents)?;
            std::fs::write(&target, contents)?;
            written.push(target);
        }
        written.sort();
        Ok(written)
    }
}

fn rename_artifact(name: &str, stem: &str) -> String {
    match name {
        "transcript.json" => format!("{stem}.json"),
        "transcript.txt" => format!("{stem}.txt"),
        "transcript.srt" => format!("{stem}.srt"),
        "transcript.md" => format!("{stem}.md"),
        "transcript.vtt" => format!("{stem}.vtt"),
        "transcript.tsv" => format!("{stem}.tsv"),
        "transcript.raw.txt" => format!("{stem}.raw.txt"),
        "transcript.raw.srt" => format!("{stem}.raw.srt"),
        other => other.to_owned(),
    }
}

fn print_progress(view: &JobView, quiet: bool) {
    if quiet {
        return;
    }
    let percent = (view.progress * 100.0).clamp(0.0, 100.0);
    let eta = view
        .audio_seconds
        .zip(view.audio_total_seconds)
        .filter(|&(done, _)| done > 0.0)
        .map(|(done, total)| {
            let elapsed = view
                .started_at
                .map(|started| (chrono::Utc::now() - started).num_seconds() as f64)
                .unwrap_or(0.0);
            if done > 0.0 {
                (elapsed / (done / total) - elapsed).max(0.0)
            } else {
                0.0
            }
        });
    match eta {
        Some(eta) => eprintln!(
            "{:>10} {:>5.1}%  eta {}",
            view.stage,
            percent,
            crate::render::text::clock_time(eta)
        ),
        None => eprintln!("{:>10} {:>5.1}%", view.stage, percent),
    }
}

fn terminal_status(view: JobView) -> Result<JobView> {
    match view.status {
        JobStatus::Completed => Ok(view),
        JobStatus::Cancelled => bail!("job {} was cancelled", view.id),
        JobStatus::Failed => bail!(
            "job {} failed: {}",
            view.id,
            view.error.unwrap_or_else(|| "unknown error".to_owned())
        ),
        _ => Ok(view),
    }
}

fn error_message(status: u16, body: &[u8]) -> String {
    if let Ok(error) = serde_json::from_slice::<crate::model::ErrorBody>(body) {
        format!(
            "HTTP {status}: {} ({})",
            error.error.message, error.error.code
        )
    } else {
        let text = String::from_utf8_lossy(body);
        format!("HTTP {status}: {}", text.trim())
    }
}

pub fn write_stdout_or_file(bytes: &[u8], output: Option<&str>) -> Result<()> {
    match output {
        Some("-") | None => {
            let mut stdout = std::io::stdout();
            stdout.write_all(bytes)?;
            stdout.flush()?;
        }
        Some(path) => {
            if let Some(parent) = Path::new(path).parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, bytes)?;
        }
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub id: String,
    pub input: String,
    pub status: JobStatus,
    pub files: Vec<String>,
}
