#!/usr/bin/env bash
set -euo pipefail

ALL_ENGINES=0
TARGET_DIR=".agents/skills"

usage() {
  cat <<'EOF'
Usage: install-skills.sh [OPTIONS] [TARGET_DIR]

Install the unified `keel` router SKILL.md into TARGET_DIR (default: .agents/skills).

Options:
  --all-engines  Also install individual engine SKILL.md files alongside the router skill.
  -h, --help     Show this help message.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --all-engines)
      ALL_ENGINES=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    -*)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
    *)
      TARGET_DIR="$1"
      shift
      ;;
  esac
done

command -v keel >/dev/null 2>&1 || { echo "error: keel not found on PATH; run scripts/install.sh first" >&2; exit 2; }

mkdir -p -- "$TARGET_DIR"
keel skill --install "$TARGET_DIR"

installed=1
if [[ "$ALL_ENGINES" -eq 1 ]]; then
  for verb in data sql load fetch run stat map pg lite mask sheet audit score drift eval text fea; do
    keel "$verb" skill --install "$TARGET_DIR" --format human >/dev/null
    installed=$((installed + 1))
  done
  if keel pack info canvas --format agent | grep -q '"enabled":true'; then
    keel pack canvas skill --install "$TARGET_DIR" --format human >/dev/null
    installed=$((installed + 1))
  fi
fi

echo "Installed $installed Keel SKILL.md file(s) into $TARGET_DIR."
