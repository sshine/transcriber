# transcriber

A self-hosted Whisper transcription and conversation-analysis service. It
accepts an audio file, queues it, processes one job at a time, and returns a
canonical transcript plus subtitles, a Markdown rendering, VAD intervals,
diarization, overlapped-speech intervals and a turn-taking dataset.

The HTTP API is the portable boundary. The `transcriber` CLI is a reference
client; Vocalis, scripts and agents talk to the same endpoints.

## What it produces

The canonical result is `transcript.json`: source metadata, engine and model,
settings, VAD intervals, segments (start/end/text/speaker/speech coverage),
diarization segments and overlaps. The other formats are renderers:

- `transcript.md` — the human/agent entry point, with speaker labels when
  diarization ran.
- `transcript.txt`, `transcript.srt`, `transcript.vtt`, `transcript.tsv` —
  VAD-filtered text and subtitles.
- `transcript.raw.txt`, `transcript.raw.srt` — the unfiltered transcript.
- `vad.csv`, `diarization.txt`, `overlaps.csv`, `overlaps-annotated.csv`,
  `turns.jsonl`, `manifest.json` — the analysis artifacts.

`mode=full` is the default and runs the whole pipeline. `mode=transcribe` skips
diarization and the analysis stages for a fast transcript; the Vocalis button
uses that path.

## Run it

```sh
nix run .#server
```

This starts the service with `large-v3-turbo-q5_0`, the Silero VAD and the
sherpa-onnx diarization models, bound to `127.0.0.1:8720`. The CLI alone is
smaller:

```sh
nix run . -- --help
```

Use the NixOS module for a persistent service:

```nix
{
  inputs.transcriber.url = "github:sshine/transcriber";
  # ...
  services.transcriber.enable = true;
}
```

Set `services.transcriber.environmentFile` to a systemd environment file
containing `TRANSCRIBER_TOKEN=...` if the endpoint is reachable beyond the
local user. The service never terminates TLS; put it behind a reverse proxy.

## Local-only, no API keys

Transcription, VAD and diarization all run on the machine. The models are
fetched by Nix and loaded by `whisper-rs` and `sherpa-onnx`; there is no LLM
API call and no API key. `TRANSCRIBER_TOKEN` is only an optional bearer token
for the HTTP endpoint itself.

## GitHub Releases binary cache

Each release publishes a prebuilt `transcriber-v<version>-x86_64-linux.tar.gz`
and its checksum. This is the GitHub Releases binary cache pattern: `nix/release.nix`
pins the tarball with `fetchurl`, `autoPatchelfHook` patches it against the
consumer's libraries, and `transcriber-full-bin` adds the model environment.

```sh
nix run github:sshine/transcriber#transcriber-bin -- --version
nix build github:sshine/transcriber#transcriber-full-bin
```

`version` and the tarball hashes in `nix/release.nix` deliberately name the last
published release, not the working tree. Bump them after publishing a tag; the
release workflow builds and attaches the tarball, so no Rust toolchain enters a
consumer's build closure.

The source-built packages remain available as `transcriber` and
`transcriber-full` for development and for platforms without a release asset.
There is no Attic or other external cache dependency.

## API

Versioned under `/v1`:

- `POST /v1/jobs` — raw audio body, metadata in query parameters
  (`filename`, `mode`, `language`, `model`, `num_speakers`, `agent_speaker`,
  `formats`). Returns `202` with a self-describing ticket.
- `GET /v1/jobs/{id}` — status and live progress.
- `GET /v1/jobs/{id}/events` — WebSocket JSON: `snapshot`, `progress`,
  `completed`, `failed`, `cancelled`. A `{"type":"cancel"}` message cancels.
- `GET /v1/jobs/{id}/result` — zip of all artifacts.
- `GET /v1/jobs/{id}/result/{artifact}` — one artifact.
- `DELETE /v1/jobs/{id}` — cancel a queued/running job, or delete a finished
  one.
- `GET /healthz` — liveness, loaded model and whether diarization is available.

One FIFO worker runs a job at a time. Jobs and metadata live in SQLite; audio
and artifacts live under the data directory. Queued jobs survive a restart; a
job that was running is marked failed. Uploaded audio is deleted after a
successful job unless `--keep-input` is set.

## CLI

```sh
transcriber submit --wait recording.ogg
transcriber submit --mode transcribe recording.ogg      # ticket only
transcriber wait <id> --output ./transcripts
transcriber status <id>
transcriber list
transcriber get <id> --format turns.jsonl
transcriber instructions
```

`submit` without `--wait` prints a job id and exits. `submit --wait` follows
the WebSocket channel, downloads the result beside the recording and prints the
paths. Progress goes to stderr; paths or `--json` go to stdout. `wait` attaches
to an existing id and falls back to polling if the WebSocket is unavailable.

## Models and quality

The service embeds whisper.cpp through `whisper-rs` for ASR and VAD, and uses
the official `sherpa-onnx` Rust crate for diarization. It builds one pure CPU
pipeline; no Python is involved.

Diarization is best-effort. The pyannote segmentation plus speaker embedding
models can collapse to one dominant cluster on long or noisy recordings.
`num_speakers` is per job and `transcript.json` keeps per-segment confidence.
The overlap intervals remain useful even when the speaker labels do not.
`agent_speaker` adds `candidate_interruption` and `candidate_clean_start` to
`turns.jsonl`; without it, `role` repeats the diarization label.

## Development

```sh
nix develop
cargo test
cargo run -- serve --help
nix build
nix flake check
```

The devshell sets `SHERPA_ONNX_LIB_DIR`, `LIBCLANG_PATH` and the model
environment for a checkout-local `cargo run`. It uses `small.en-q5_1` for fast
iteration; the packaged service uses `large-v3-turbo-q5_0`.

The agent skill is `skills/transcribe-audio/SKILL.md`, embedded with
`include_str!` and printed by `transcriber instructions`. `agency-manager` can
vendor the directory directly.
