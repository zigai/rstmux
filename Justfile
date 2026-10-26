set positional-arguments

export RUSTDOCFLAGS := "-D warnings"

_:
  @just help

# List available commands
help:
  @just --list

# Install required rustup components, fetch dependencies, and install pre-commit hooks
setup:
  rustup component add clippy rustfmt
  cargo fetch
  pre-commit install

# Format all targets and apply statement spacing
format:
  cargo statement-spacing fix --format-first

# Run Clippy linter with warnings treated as errors
lint:
  cargo clippy --workspace --all-targets --all-features -- -D warnings

# Apply safe statement spacing and automated Clippy fixes
fix:
  cargo statement-spacing fix --format-first
  cargo clippy --workspace --all-targets --all-features --fix --allow-dirty --allow-staged

# Run unit and integration tests with cargo-nextest
test *args:
  cargo nextest run --workspace --all-features {{args}}

# Run only rustdoc examples
doctest:
  cargo test --workspace --all-features --doc

# Build all workspace targets
build:
  cargo build --workspace --all-features

# Build optimized release artifacts
release:
  cargo build --workspace --all-features --release

# Install executable to ~/.cargo/bin
install:
  cargo install --locked --path . --force

# Build API documentation and reject rustdoc warnings
docs:
  cargo doc --workspace --all-features --no-deps

# Remove build artifacts
clean:
  cargo clean

# Run the complete quality gate
check: lint test doctest docs
  cargo statement-spacing check

alias fmt := format
