# Agent instructions

## Issue tracking

GitHub Issues on `sshine/transcriber` are the task tracker. Use `gh` for all
issue work and run it from this repository or pass `-R sshine/transcriber`.
Labels are `bug`, `feature`, `docs`, `research` and `benchmark`; use the ones
that match and do not invent new labels. Close an issue when its acceptance
criteria are met, naming the commit or command that proves it. If only part is
done, comment with what remains and leave it open.

## Git workflow

- No pull requests. Commit and push directly to `main`.
- Conventional commit messages: `feat(scope): ...`, `fix(scope): ...`,
  `docs(scope): ...`, `chore(scope): ...`.
- Before pushing, rebase on `origin/main` and push with
  `git push origin HEAD:main`. Never force-push.
- Keep one logical change per commit.
- Do not commit models, audio, `target/` or `result*`.

## Commands and hooks

- This is a dendritic Nix flake. Enter the devshell with `nix develop`, or run a
  command that is not on `PATH` as `nix develop -c <command>`.
- `pre-commit` runs treefmt (nixfmt, rustfmt, taplo), `commit-msg` enforces
  conventional commits, and `pre-push` runs deadnix.
- Never bypass hooks: no `--no-verify`, no uninstalling them, no rewriting the
  hook config to get a commit through. Fix the cause and commit again.
- If a hook reports a formatting change, review it and include it in the commit.

## Architecture notes

- The HTTP API in `src/api.rs` is the contract. `src/client.rs` and Vocalis are
  clients; do not make the CLI the only way to use the service.
- `transcript.json` is canonical. Add a new output format as a renderer in
  `src/render/`, not by changing the analysis types.
- The analysis modules are ports of `full-duplex`'s Python scripts. Keep the
  defaults and the fixture tests aligned with that repository.
- Diarization is best-effort. Never present speaker labels as ground truth
  without a warning and per-segment confidence.
- `mode=transcribe` must stay fast enough for an interactive button; do not add
  diarization to it.
