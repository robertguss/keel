#!/usr/bin/env bash
set -euo pipefail

REPO="${KEEL_REPO:-robertguss/keel-stack}"
METHOD="release"
BIN_DIR="${KEEL_BIN_DIR:-$HOME/.local/bin}"
INSTALL_SHIMS=1
DOCTOR_ONLY=0
NO_DEFAULT_FEATURES=0

usage() {
  cat <<'EOF'
Usage: install.sh [OPTIONS]

Install or verify the unified `keel` data-stack binary (and optional legacy shims).

Options:
  --method release|cargo|local  Install prebuilt GitHub Release tarball (default),
                                via `cargo install --git`, or from local checkout.
  --bin-dir DIR                 Destination bin directory (default: ~/.local/bin).
  --no-shims                    Do not install legacy multi-call symlinks (`datakeel`, etc.).
  --no-default-features         Build without optional first-party packs (cargo/local methods).
  --doctor                      Run `keel doctor` without installing.
  -h, --help                    Show this help message.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --method)
      if [[ $# -lt 2 || -z "$2" || "$2" == -* ]]; then
        echo "error: --method requires a value ('release', 'cargo', or 'local')" >&2
        usage >&2
        exit 2
      fi
      METHOD="$2"
      shift 2
      ;;
    --bin-dir)
      if [[ $# -lt 2 || -z "$2" || "$2" == -* ]]; then
        echo "error: --bin-dir requires a directory path" >&2
        usage >&2
        exit 2
      fi
      BIN_DIR="$2"
      shift 2
      ;;
    --no-shims)
      INSTALL_SHIMS=0
      shift
      ;;
    --no-default-features)
      NO_DEFAULT_FEATURES=1
      shift
      ;;
    --doctor)
      DOCTOR_ONLY=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ "$DOCTOR_ONLY" -eq 1 ]]; then
  if command -v keel >/dev/null 2>&1; then
    exec keel doctor --shims-dir "$BIN_DIR"
  fi
  echo "error: keel not found on PATH" >&2
  exit 1
fi

install_release() {
  command -v curl >/dev/null 2>&1 || { echo "error: curl is required for --method release" >&2; exit 2; }
  command -v tar >/dev/null 2>&1 || { echo "error: tar is required for --method release" >&2; exit 2; }

  local os arch target tmp_dir archive_url sums_url
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os/$arch" in
    Linux/x86_64)  target="x86_64-unknown-linux-gnu" ;;
    Linux/aarch64) target="aarch64-unknown-linux-gnu" ;;
    Darwin/arm64)  target="aarch64-apple-darwin" ;;
    Darwin/x86_64) target="x86_64-apple-darwin" ;;
    *)
      echo "error: unsupported platform $os/$arch for --method release; try --method cargo" >&2
      exit 2
      ;;
  esac

  tmp_dir="$(mktemp -d)"
  trap 'rm -rf -- "$tmp_dir"' RETURN

  archive_url="https://github.com/${REPO}/releases/latest/download/keel-${target}.tar.gz"
  sums_url="https://github.com/${REPO}/releases/latest/download/SHA256SUMS.txt"

  echo "==> Downloading keel (${target}) from ${REPO}..."
  curl -fsSL "$archive_url" -o "$tmp_dir/keel-${target}.tar.gz"
  if curl -fsSL "$sums_url" -o "$tmp_dir/SHA256SUMS.txt" 2>/dev/null; then
    echo "==> Verifying SHA-256 checksum..."
    if command -v sha256sum >/dev/null 2>&1; then
      (cd "$tmp_dir" && grep "keel-${target}.tar.gz" SHA256SUMS.txt | sha256sum -c -)
    elif command -v shasum >/dev/null 2>&1; then
      (cd "$tmp_dir" && grep "keel-${target}.tar.gz" SHA256SUMS.txt | shasum -a 256 -c -)
    fi
  fi

  mkdir -p -- "$BIN_DIR"
  tar -xzf "$tmp_dir/keel-${target}.tar.gz" -C "$tmp_dir"
  install -m 0755 "$tmp_dir/keel" "$BIN_DIR/keel"
}

cargo_feature_flags=()
if [[ "$NO_DEFAULT_FEATURES" -eq 1 ]]; then
  cargo_feature_flags=(--no-default-features)
fi

case "$METHOD" in
  release)
    install_release
    ;;
  cargo)
    command -v cargo >/dev/null 2>&1 || { echo "error: cargo not found on PATH" >&2; exit 2; }
    echo "==> Installing unified keel binary via cargo..."
    cargo install --git "https://github.com/${REPO}" --locked "${cargo_feature_flags[@]}" keel
    ;;
  local)
    command -v cargo >/dev/null 2>&1 || { echo "error: cargo not found on PATH" >&2; exit 2; }
    echo "==> Installing unified keel binary from local checkout..."
    cargo install --path crates/keel --locked "${cargo_feature_flags[@]}"
    ;;
  *)
    echo "error: invalid --method '$METHOD' (expected 'release', 'cargo', or 'local')" >&2
    exit 2
    ;;
esac

KEEL_BIN="$(command -v keel || true)"
if [[ -z "$KEEL_BIN" && -x "$BIN_DIR/keel" ]]; then
  KEEL_BIN="$BIN_DIR/keel"
fi

if [[ "$INSTALL_SHIMS" -eq 1 && -n "$KEEL_BIN" ]]; then
  echo "==> Installing legacy multi-call shims into $BIN_DIR..."
  "$KEEL_BIN" shims install --dir "$BIN_DIR"
fi

if [[ -n "$KEEL_BIN" ]]; then
  echo ""
  "$KEEL_BIN" doctor --shims-dir "$BIN_DIR"
fi
