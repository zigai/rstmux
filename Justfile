set positional-arguments

# Install repository dependencies
setup:
    @rustup component add clippy rustfmt
    @cargo fetch

# Format every supported first-party file type
format:
    @cargo statement-spacing fix --format-first
    @git ls-files -co --exclude-standard -z | while IFS= read -r -d '' file; do if [[ -f $file ]]; then printf '%s\0' "$file"; fi; done | xargs -0 -r oxfmt --no-error-on-unmatched-pattern '!**/*.md'
    @git ls-files -co --exclude-standard -z | while IFS= read -r -d '' file; do if [[ -f $file ]]; then printf '%s\0' "$file"; fi; done | xargs -0 -r shfmt -f | xargs -r -d '\n' shfmt -w
    @git ls-files -co --exclude-standard -- Justfile justfile "*.just" | while IFS= read -r file; do just --justfile "$file" --fmt; done
    @just markdown fmt

# Run every configured linter on the whole project, stopping on failure
lint:
    @cargo clippy --workspace --all-targets --all-features

# Apply safe lint autofixes, then format every supported file type
fix: && format
    cargo clippy --workspace --all-targets --all-features --fix --allow-dirty --allow-staged

# Run fast Rust unit tests
[positional-arguments]
test *args:
    @cargo nextest run --workspace --all-features --lib --test library --test recovery --test unit_command --test unit_config --test unit_control_codec -E 'not (test(subscriptions_filter_all_pane_events_and_keep_global_events) | test(overflowing_subscriber_is_dropped_without_blocking_commands))' "$@"

# Run only rustdoc examples
doctest:
    cargo test --workspace --all-features --doc

# Check types across all workspace targets
typecheck:
    @cargo check --workspace --all-targets --all-features

# Measure coverage across all local test suites
coverage *args:
    @cargo llvm-cov --workspace --all-features {{ args }}

# Build all workspace targets
build:
    cargo build --workspace --all-features

# Install executable to ~/.local/bin
install:
    RSTMUX_BUILD_VERSION="$(git describe --tags --dirty --always)" cargo +"$(rustup show active-toolchain | cut -d' ' -f1)" install --locked --path . --force --root "$HOME/.local"

# Build API documentation and reject rustdoc warnings
docs:
    cargo doc --workspace --all-features --no-deps

# Remove generated output and caches
clean: (remove "coverage" "lcov.info" "*.profraw")
    @printf '\n'
    @cargo clean

# Run the commit checks
check: (run-checks "formatcheck" "lockcheck" "lint" "docs" "test" "doctest")

# Check the same files and tools without writing
formatcheck:
    @cargo fmt --check
    @cargo statement-spacing check
    @git ls-files -co --exclude-standard -z | while IFS= read -r -d '' file; do if [[ -f $file ]]; then printf '%s\0' "$file"; fi; done | xargs -0 -r oxfmt --check --no-error-on-unmatched-pattern '!**/*.md'
    @git ls-files -co --exclude-standard -z | while IFS= read -r -d '' file; do if [[ -f $file ]]; then printf '%s\0' "$file"; fi; done | xargs -0 -r shfmt -f | xargs -r -d '\n' shfmt -d
    @git ls-files -co --exclude-standard -- Justfile justfile "*.just" | while IFS= read -r file; do just --justfile "$file" --fmt --check; done
    @just markdown check
    @git ls-files -co --exclude-standard -z | while IFS= read -r -d '' file; do if [[ -f $file ]]; then printf '%s\0' "$file"; fi; done | xargs -0 -r editorconfig-checker -disable-indent-size -disable-indentation -disable-max-line-length -disable-charset

# Run integration and PTY tests against isolated tmux servers
integration *args:
    cargo nextest run --workspace --all-features --lib --test api --test attach --test buffers --test checked_execution --test clients --test control --test control_fault --test coordination --test gaps --test graph --test hooks --test hooks_ext --test integration --test integration_ext --test metamorphic --test options --test options_ext --test process_execution --test program --test pty_interactive --test regressions --test resources --test security --test subscriptions --test ui --test unit_dispatcher --test unit_events -E 'not binary(rstmux) | test(subscriptions_filter_all_pane_events_and_keep_global_events) | test(overflowing_subscriber_is_dropped_without_blocking_commands)' {{ args }}

# Run the commit checks and tmux integration tests
checkfull: (run-checks "formatcheck" "lockcheck" "lint" "docs" "test" "doctest" "integration")

# Synchronize dependency locks without upgrading dependencies
[no-exit-message]
lock:
    @cargo update --workspace

# Verify dependency manifests and locks without changing files
[no-exit-message]
lockcheck:
    @cargo metadata --locked --format-version 1 > /dev/null

# List available recipes
[default]
help:
    @just --list

alias fmt := format

[positional-arguments]
[private]
remove +paths:
    #!/usr/bin/env bash
    set -euo pipefail
    shopt -s nullglob globstar
    size() { LC_ALL=C numfmt --from-unit=1024 --to=iec-i --suffix=B --format=%.1f "$1"; }
    rows=() total=0
    for pattern in "$@"; do
        found=()
        for path in $pattern; do
            if [[ -e $path || -L $path ]]; then found+=("$path"); fi
        done
        if (( ${#found[@]} == 0 )); then continue; fi
        kib=$(du -sck -- "${found[@]}" | tail -n1 | cut -f1)
        rm -rf -- "${found[@]}"
        label=$pattern
        if (( ${#found[@]} > 1 )); then label+=" (${#found[@]})"; fi
        rows+=("removed  $label|$(size "$kib")")
        total=$(( total + kib ))
    done
    if [[ -n ${CLEAN_TOTAL_FILE:-} ]]; then echo "$total" >> "$CLEAN_TOTAL_FILE"; fi
    if (( ${#rows[@]} == 0 )); then echo "nothing to clean"; exit 0; fi
    printf '%s\n' "${rows[@]}" "total freed|$(size "$total")" | column -t -s '|' -R 2

[positional-arguments]
[private]
run-checks +steps:
    #!/usr/bin/env bash
    set -uo pipefail
    LC_NUMERIC=C
    log_dir="${XDG_CACHE_HOME:-$HOME/.cache}/just-check"
    mkdir -p "$log_dir"
    log=$(mktemp "$log_dir/step.XXXXXX")
    trap 'rm -f "$log"' EXIT
    width=0 failed=()
    for step in "$@"; do (( ${#step} > width )) && width=${#step}; done
    for step in "$@"; do
        read -ra command <<< "$step"
        printf 'check  %-*s  ' "$width" "$step"
        start=$EPOCHREALTIME
        run=(just --justfile {{ quote(justfile()) }} "${command[@]}")
        if [[ -t 1 ]]; then run=(script -qefc "${run[*]@Q}" /dev/null); fi
        if "${run[@]}" < /dev/null > "$log" 2>&1; then status=ok; else status=FAIL; failed+=("$step"); fi
        printf '%-4s  %7.1fs\n' "$status" "$(LC_NUMERIC=C awk -v a="$start" -v b="$EPOCHREALTIME" 'BEGIN { print b - a }')"
        if [[ "$status" == FAIL ]]; then sed 's/\r$//; s/^/    /' "$log"; printf '\n'; fi
    done
    if (( ${#failed[@]} )); then printf '%d of %d failed: %s\n' "${#failed[@]}" "$#" "${failed[*]}"; exit 1; fi
    printf 'all %d passed\n' "$#"

[private]
markdown *args:
    rumdl {{ args }} --disable MD001,MD013,MD024,MD025,MD026,MD031,MD032,MD033,MD034,MD036,MD041,MD058 --config 'MD060.enabled=true' --config 'MD060.style="aligned"' --config 'MD003.style="atx"' --config 'MD004.style="dash"' --config 'MD029.style="ordered"' --config 'MD046.style="fenced"' --config 'MD048.style="backtick"' --config 'MD049.style="asterisk"' --config 'MD050.style="asterisk"' --config 'MD055.style="leading_and_trailing"'
