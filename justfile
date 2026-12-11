# Build the debug binary in the devshell.
build:
    cargo build

# Run the unit tests.
test:
    cargo test

# Format the tree with the flake's formatter.
fmt:
    nix fmt

# Run every check the flake knows about.
check:
    nix flake check

# Start the service from the checkout. The devshell supplies the model paths.
serve:
    cargo run -- serve

# Print the bundled agent skill.
instructions:
    cargo run -- instructions

# Build the prebuilt release tarball for a tag, e.g. `just dist v0.1.0`.
dist version:
    #!/usr/bin/env bash
    set -euo pipefail
    nix build .#transcriber
    rm -rf dist
    mkdir -p dist
    cp -L result/bin/.transcriber-wrapped dist/transcriber
    name="transcriber-{{version}}-x86_64-linux.tar.gz"
    tar -czf "dist/$name" -C dist transcriber
    rm dist/transcriber
    ( cd dist && sha256sum "$name" > "$name.sha256" )
    ls -l "dist/$name" "dist/$name.sha256"
