set positional-arguments

export RUSTDOCFLAGS := "-D warnings"

_:
    @just help

# List available commands
help:
    @just --list

# Check that code compiles across all targets
check:
    cargo check --workspace --all-targets --all-features

# Build all workspace targets in debug mode
build:
    cargo build --workspace --all-features

# Build optimized release artifacts
release:
    cargo build --workspace --all-features --release

# Run all unit, integration, and documentation tests
test *args:
    cargo test --workspace --all-features {{args}}

# Run Clippy with warnings treated as errors
lint:
    cargo clippy --workspace --all-targets --all-features -- -D warnings

# Format all Rust source files
fmt:
    cargo fmt --all

# Check formatting without modifying files
fmt-check:
    cargo fmt --all -- --check

# Apply automated Clippy fixes
fix:
    cargo clippy --workspace --all-targets --all-features --fix --allow-dirty --allow-staged

# Build API documentation and reject rustdoc warnings
docs:
    cargo doc --workspace --all-features --no-deps

# Remove Cargo build artifacts
clean:
    cargo clean

# Run all quality checks (compile, format check, lint, test, docs)
ci: check fmt-check lint test docs

alias format := fmt
