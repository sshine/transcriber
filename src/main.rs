mod analysis;
mod api;
mod client;
mod config;
mod engine;
mod model;
mod render;
mod skill;
mod state;
mod store;
mod worker;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use clap::Parser;
use tokio::signal;

use crate::client::{Client, Summary, write_stdout_or_file};
use crate::config::{Cli, Command, ServerConfig, ensure_parent, parse_formats};
use crate::model::{JobOptions, JobStatus};
use crate::state::AppState;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    match Cli::parse().command {
        Command::Serve(args) => serve(args).await,
        Command::Instructions => {
            print!("{}", skill::SKILL_MD);
            Ok(())
        }
        Command::Submit(args) => submit(args).await,
        Command::Status(args) => status(args).await,
        Command::Wait(args) => wait(args).await,
        Command::Get(args) => get(args).await,
        Command::Cancel(args) => cancel(args).await,
        Command::List(args) => list(args).await,
    }
}

async fn serve(args: config::ServeArgs) -> Result<()> {
    let config = ServerConfig::from_args(args)?;
    let bind = config.bind.clone();
    let data_dir = config.data_dir.clone();
    let model = config.model.clone();
    let has_diarization = config.diarization.is_some();
    let state = Arc::new(AppState::load(config).await?);
    let app = api::router(state.clone());
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .with_context(|| format!("failed to bind {bind}"))?;
    tracing::info!(
        %bind,
        data_dir = %data_dir.display(),
        model = %model.display(),
        diarization = has_diarization,
        "transcriber service listening"
    );
    tokio::spawn(worker::run_worker(state.clone()));
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    if signal::ctrl_c().await.is_ok() {
        tracing::info!("shutting down");
    }
}

async fn submit(args: config::SubmitArgs) -> Result<()> {
    let client = Client::new(&args.client)?;
    let mut options = JobOptions {
        mode: args.mode.into(),
        language: args.language,
        model: args.model,
        num_speakers: args.num_speakers,
        agent_speaker: args.agent_speaker,
        formats: parse_formats(&args.formats)?,
    };
    options
        .normalize()
        .map_err(|error| anyhow::anyhow!(error))?;

    let mut submitted = Vec::new();
    for path in &args.files {
        if !path.is_file() {
            bail!("no such file: {}", path.display());
        }
        let filename = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "upload".to_owned());
        let created = client.submit(path, &options, &filename).await?;
        if args.wait {
            eprintln!(
                "submitted {} ({}, queue position {})",
                created.id, created.status, created.queue_position
            );
            let view = wait_one(&client, &created.id, args.poll, args.wait).await?;
            let output = args
                .output
                .clone()
                .or_else(|| path.parent().map(PathBuf::from));
            let files = client
                .download(&created.id, &view.input_name, output.as_deref())
                .await?;
            let files: Vec<String> = files
                .iter()
                .map(|path| path.display().to_string())
                .collect();
            if args.json {
                submitted.push(Summary {
                    id: created.id.clone(),
                    input: filename.clone(),
                    status: view.status,
                    files,
                });
            } else {
                println!("{}", created.id);
                for file in files {
                    println!("{file}");
                }
            }
        } else if args.json {
            submitted.push(Summary {
                id: created.id.clone(),
                input: filename.clone(),
                status: created.status,
                files: Vec::new(),
            });
        } else {
            println!("{}", created.id);
        }
    }

    if args.json && !submitted.is_empty() {
        println!("{}", serde_json::to_string_pretty(&submitted)?);
    }
    Ok(())
}

async fn status(args: config::StatusArgs) -> Result<()> {
    let client = Client::new(&args.client)?;
    if args.json {
        let mut views = Vec::new();
        for id in &args.ids {
            views.push(client.get(id).await?);
        }
        println!("{}", serde_json::to_string_pretty(&views)?);
        return Ok(());
    }
    for id in &args.ids {
        let view = client.get(id).await?;
        let progress = (view.progress * 100.0).clamp(0.0, 100.0);
        let queue = view
            .queue_position
            .map(|position| format!(" queue={position}"))
            .unwrap_or_default();
        println!(
            "{} {:<10} {:<10} {:>5.1}%{}  {}",
            view.id, view.status, view.stage, progress, queue, view.input_name
        );
        if let Some(error) = view.error {
            println!("  error: {error}");
        }
    }
    Ok(())
}

async fn wait(args: config::WaitArgs) -> Result<()> {
    let client = Client::new(&args.client)?;
    let mut summaries = Vec::new();
    for id in &args.ids {
        let view = wait_one(&client, id, args.poll, false).await?;
        let files = client
            .download(id, &view.input_name, args.output.as_deref())
            .await?;
        let files: Vec<String> = files
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        if args.json {
            summaries.push(Summary {
                id: id.clone(),
                input: view.input_name.clone(),
                status: view.status,
                files,
            });
        } else {
            for file in files {
                println!("{file}");
            }
        }
    }
    if args.json && !summaries.is_empty() {
        println!("{}", serde_json::to_string_pretty(&summaries)?);
    }
    Ok(())
}

async fn wait_one(client: &Client, id: &str, poll: bool, quiet: bool) -> Result<model::JobView> {
    client.wait(id, poll, quiet).await
}

async fn get(args: config::GetArgs) -> Result<()> {
    let client = Client::new(&args.client)?;
    if args.format == "zip" {
        let bytes = client.zip(&args.id).await?;
        let default = format!("{}.zip", args.id);
        let output = args.output.as_deref().or(Some(default.as_str()));
        if let Some(path) = output {
            if path != "-" {
                ensure_parent(std::path::Path::new(path))?;
            }
        }
        write_stdout_or_file(&bytes, output)?;
        return Ok(());
    }
    let bytes = client.artifact(&args.id, &args.format).await?;
    write_stdout_or_file(&bytes, args.output.as_deref())?;
    Ok(())
}

async fn cancel(args: config::CancelArgs) -> Result<()> {
    let client = Client::new(&args.client)?;
    for id in &args.ids {
        let status = client.cancel(id).await?;
        println!("{id} HTTP {status}");
    }
    Ok(())
}

async fn list(args: config::ListArgs) -> Result<()> {
    let client = Client::new(&args.client)?;
    let views = client.list(args.limit).await?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&views)?);
        return Ok(());
    }
    for view in views {
        let progress = (view.progress * 100.0).clamp(0.0, 100.0);
        println!(
            "{} {:<10} {:<10} {:>5.1}%  {}",
            view.id, view.status, view.stage, progress, view.input_name
        );
    }
    Ok(())
}

#[allow(dead_code)]
fn status_rank(status: JobStatus) -> u8 {
    match status {
        JobStatus::Queued => 0,
        JobStatus::Running => 1,
        JobStatus::Completed => 2,
        JobStatus::Failed => 3,
        JobStatus::Cancelled => 4,
    }
}
