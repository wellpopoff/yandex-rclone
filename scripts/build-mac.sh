#!/usr/bin/env bash
# build-mac.sh — сборка macOS-пакета.
#
#   bash scripts/build-mac.sh            Python/Qt-версия
#   bash scripts/build-mac.sh --rust     Rust-версия
#   bash scripts/build-mac.sh OUT        свой путь результата
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
exec bash "$ROOT/python/installer/build-mac.sh" "$@"
