#!/usr/bin/env bash
# check.sh — быстрые проверки без сборки установщиков.
#
#   bash scripts/check.sh
#
# * синтаксис Python-скриптов (python3 -m py_compile);
# * синтаксис shell-скриптов (bash -n);
# * cargo check всего Rust-workspace.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PY="${PYTHON:-python3}"

echo "== python =="
"$PY" - "$ROOT" <<'PY'
import sys
from pathlib import Path

root = Path(sys.argv[1])
count = 0
for path in (root / "python").rglob("*"):
    if not path.is_file():
        continue
    head = path.read_bytes()[:48]
    is_python = path.suffix == ".py" or (
        path.suffix == "" and head.startswith(b"#!") and b"python" in head.split(b"\n")[0]
    )
    if is_python:
        # compile() проверяет синтаксис, не создавая __pycache__ в дереве.
        compile(path.read_text(encoding="utf-8"), str(path), "exec")
        count += 1
print(f"python: {count} files OK")
PY

echo "== windows snapshot guard =="
if grep -l -E "engine-stage|_BIN_DIR" "$ROOT"/python/installer/ui/*.py 2>/dev/null | grep -q .; then
    echo "! В python/installer/ui найдены Windows-маркеры (--engine-stage/_BIN_DIR)." >&2
    echo "  windows-build/ui — отдельная ветка; не копируйте её в installer/ui." >&2
    exit 1
fi
echo "windows guard: OK"

echo "== shell =="
for script in \
    "$ROOT/python/installer/engine.sh" \
    "$ROOT/python/installer/loader.sh" \
    "$ROOT/python/installer/build-installer.sh" \
    "$ROOT/python/installer/build-mac.sh" \
    "$ROOT/python/installer/rust-build.sh" \
    "$ROOT/rust/packaging/loader.sh" \
    "$ROOT/rust/packaging/build-linux-run.sh" \
    "$ROOT/rust/packaging/build-mac.sh" \
    "$ROOT/scripts/"*.sh; do
    [ -f "$script" ] || continue
    bash -n "$script"
done
echo "shell: OK"

echo "== rust =="
"${CARGO:-cargo}" fmt --all --manifest-path "$ROOT/rust/Cargo.toml" -- --check
"${CARGO:-cargo}" check --workspace --manifest-path "$ROOT/rust/Cargo.toml"
