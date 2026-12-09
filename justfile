# Common tasks. Install `just` with: brew install just
default:
    @just --list

# Build and codesign (release)
build:
    ./build.sh

# Run unit tests
test:
    cargo test --workspace

# Lint
lint:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings

# Boot Alpine for a quick smoke test
smoke: build
    ./tests/boot_linux.sh
