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
