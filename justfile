set shell := ["bash", "-euo", "pipefail", "-c"]

default:
    @just --list

fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all -- --check

clippy:
    cargo clippy --workspace --all-targets --all-features -- -D warnings

test:
    cargo test --workspace

docs-gen:
    python3 scripts/update-cli-docs.py

docs-check:
    python3 scripts/update-cli-docs.py --check

build:
    cargo build --release -p keel

doctor:
    cargo run -q -p keel -- doctor

check: fmt-check clippy test docs-check

install-cargo:
    bash scripts/install.sh --method cargo

install-wheels:
    bash scripts/install.sh --method wheel

install-skills dir='.agents/skills':
    bash scripts/install-skills.sh {{quote(dir)}}

check-releases:
    for tool in datakeel sqlkeel loadkeel fetchkeel runkeel dapkeel statkeel mapkeel pgkeel litekeel maskkeel sheetkeel auditkeel scorekeel driftkeel evalkeel textkeel feakeel; do \
        info="$(gh release view -R "robertguss/$tool" --json tagName,assets --jq '"\(.tagName) (\(.assets | length) assets)"' 2>/dev/null || echo 'no release')"; \
        printf "%s: %s\n" "$tool" "$info"; \
    done
