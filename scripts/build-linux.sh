#!/usr/bin/env bash
# build-linux.sh — сборка Linux-установщика (.run).
#
#   bash scripts/build-linux.sh              Python/Qt-версия
#   bash scripts/build-linux.sh --rust       Rust-версия
#   bash scripts/build-linux.sh OUT.run      свой путь результата
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
exec bash "$ROOT/python/installer/build-installer.sh" "$@"
