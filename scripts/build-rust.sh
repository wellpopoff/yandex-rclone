#!/usr/bin/env bash
# build-rust.sh — сборка всех Rust-бинарей (release).
#
#   bash scripts/build-rust.sh
#
# Артефакты кладутся вне репозитория: $CARGO_TARGET_DIR или кэш платформы.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CARGO_BIN="${CARGO:-cargo}"

if [ -z "${CARGO_TARGET_DIR:-}" ]; then
    case "$(uname -s 2>/dev/null || echo Linux)" in
        Darwin) CARGO_TARGET_DIR="${HOME}/Library/Caches/yandex-rclone-rust" ;;
        MINGW*|MSYS*|CYGWIN*) CARGO_TARGET_DIR="${LOCALAPPDATA:-${HOME}/AppData/Local}/yandex-rclone-rust" ;;
        *) CARGO_TARGET_DIR="${XDG_CACHE_HOME:-${HOME}/.cache}/yandex-rclone-rust" ;;
    esac
fi
export CARGO_TARGET_DIR
mkdir -p "$CARGO_TARGET_DIR"

exec "$CARGO_BIN" build --release --manifest-path "$ROOT/rust/Cargo.toml"
