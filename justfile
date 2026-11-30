set shell := ["bash", "-euo", "pipefail", "-c"]

default:
    @just --list

fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all -- --check

clippy:
    cargo clippy --workspace --all-targets --all-features -- -D warnings

check-lean:
    cargo check -p keel --no-default-features

test:
    cargo test --workspace

coverage:
    cargo llvm-cov --workspace --exclude dapkeel --summary-only

docs-gen:
    python3 scripts/update-cli-docs.py

docs-check:
    python3 scripts/update-cli-docs.py --check

lint-scripts:
    bash -n scripts/install.sh scripts/install-skills.sh
    shellcheck scripts/install.sh scripts/install-skills.sh

build:
    cargo build --release -p keel

doctor:
    cargo run -q -p keel -- doctor

completions shell='zsh':
    cargo run -q -p keel -- completions {{quote(shell)}}

check: fmt-check clippy check-lean test docs-check lint-scripts

install-local:
    bash scripts/install.sh --method local

install-cargo:
    bash scripts/install.sh --method cargo

install-release:
    bash scripts/install.sh --method release

install-skills dir='.agents/skills':
    bash scripts/install-skills.sh {{quote(dir)}}
