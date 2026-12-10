---
name: transcribe-audio
description: Submit local audio to a self-hosted transcriber service and retrieve transcripts, subtitles, diarization, overlaps and turn-taking data. Use whenever the user asks to transcribe a recording, get an SRT or Markdown transcript, diarize a conversation, analyze turn-taking, poll a transcription job, or point an agent at the transcriber API. Also use when a recording needs a spoken-language transcript before summarising, dispatching tasks, or searching its content.
---

# Transcribe audio

A `transcriber` service runs Whisper and optional speaker diarization on a
machine you control. The `transcriber` CLI is the reference client; the HTTP
API is the contract that other programs use.

The service is normally local:

```sh
export TRANSCRIBER_URL=http://127.0.0.1:8720
```

If it is not running, start it from the transcriber checkout:

```sh
nix develop -c transcriber serve
```

or through the NixOS module. The service prints the bind address and whether
diarization is available. `transcriber` reads `TRANSCRIBER_TOKEN` as well when
the endpoint requires a bearer token.

## The common case

```sh
transcriber submit --wait recording.ogg
```

This uploads the file, follows the job over the WebSocket progress channel,
downloads the artifacts beside the recording, and prints their paths. Progress
goes to stderr, so stdout stays useful in a pipeline.

For a fast transcript without diarization:

```sh
transcriber submit --wait --mode transcribe recording.ogg
```

`mode=full` (the default) adds VAD filtering, diarization, overlaps and
turn-taking. It is materially slower on CPU. The Vocalis button uses
`mode=transcribe` for this reason.

## Ticket and wait separately

Long jobs do not need a live connection:

```sh
id=$(transcriber submit --json recording.flac | jq -r '.[0].id')
# ... do other work ...
transcriber wait "$id" --output ./transcripts
```

`wait` attaches to a job that was already submitted, follows it, and downloads
the result. Use `--poll` if a WebSocket is not available.

## Inspect and retrieve

```sh
transcriber status "$id"
transcriber list --limit 20
transcriber get "$id" --format md
transcriber get "$id" --format json
transcriber get "$id" --format turns.jsonl
transcriber get "$id" --format zip -o bundle.zip
```

`get` writes to stdout by default, or to `--output PATH`.

## What the artifacts mean

- `transcript.json` — the canonical result: source metadata, engine and model,
  settings, VAD intervals, segments (start/end/text/speaker/speech coverage),
  diarization segments and overlaps. Parse this, not the subtitles, when you
  need structure.
- `transcript.md` — the human/agent entry point: title, provenance, timed text,
  and speaker labels when diarization ran.
- `transcript.txt` — VAD-filtered plain text, one line per cue.
- `transcript.srt` / `.vtt` — VAD-filtered subtitles.
- `transcript.tsv` — `start<TAB>end<TAB>text` in milliseconds.
- `transcript.raw.txt` / `.raw.srt` — the unfiltered transcript, for comparison.
- `vad.csv` — speech intervals from whisper.cpp's Silero VAD.
- `diarization.txt` — `start -- end speaker_00` lines.
- `overlaps.csv` — intervals where two diarization speakers are active at once.
- `overlaps-annotated.csv` — overlap intervals with before/during/after text and
  a pronoun-based role hint.
- `turns.jsonl` — one record per speaker turn: text, overlap duration, barge-in
  flag, gaps, and (when `--agent-speaker` is given) candidate interruptions and
  clean starts.
- `manifest.json` — job id, model, settings, file sizes and hashes, and any
  warning such as a failed diarization run.

## Options that change the result

- `--mode full|transcribe` — full analysis or fast transcription.
- `--language auto|en|zh|...` — default is auto-detect.
- `--model NAME` — only the model the service has loaded is accepted; the
  response names it if you guess wrong.
- `--num-speakers N` — diarization cluster count, default 2. A monologue still
  needs an explicit 1 if you want one cluster.
- `--agent-speaker speaker_01` — marks that diarization label as the agent and
  adds `candidate_interruption` and `candidate_clean_start` to `turns.jsonl`.
- `--formats txt,srt,md,vtt,tsv,json` — which transcript renderings to write.

## Caveats

- Diarization is best-effort. The pyannote segmentation plus speaker embedding
  models can collapse to one dominant cluster on long, noisy recordings. The
  overlap intervals survive that collapse; the labels may not. Read
  `manifest.json` for a warning and prefer `transcript.json` over guessing.
- `turns.jsonl` only decides which speaker is the agent when
  `--agent-speaker` is supplied. Without it, `role` repeats the diarization
  label.
- The service stores the uploaded audio unless it was started with
  `--keep-input=false`; do not upload audio to an endpoint you do not trust.
- There is no streaming transcription yet. A file is fully uploaded before the
  job starts.
- `GET /healthz` tells you whether the service is alive and whether
  diarization is configured; check it before filing a connection error.

## HTTP shape

The API is versioned under `/v1`: create a job with a raw audio body and query
parameters, read `GET /v1/jobs/{id}`, follow
`GET /v1/jobs/{id}/events` (WebSocket JSON), and download
`GET /v1/jobs/{id}/result` (zip) or `/result/{artifact}`. `DELETE` cancels a
queued or running job. The service processes one job at a time and reports its
queue position.
