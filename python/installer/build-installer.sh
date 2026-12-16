#!/usr/bin/env bash
# Собирает yandex-rclone-install-2.0.x.run из исходников в этом каталоге.
#
#   ./build-installer.sh            Python/Qt-сборка (как раньше)
#   ./build-installer.sh --rust     Rust-сборка (rust/packaging/build-linux-run.sh)
set -euo pipefail

RUST="${YANDEX_RCLONE_RUST:-0}"
ARGS=()
for arg in "$@"; do
    case "$arg" in
        --rust) RUST=1 ;;
        *)      ARGS+=("$arg") ;;
    esac
done
HAS_OUT=${#ARGS[@]}
set -- ${ARGS[@]+"${ARGS[@]}"}

SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$SRC/../.." && pwd)"
OUT="${1:-$REPO/packaging/yandex-rclone-install-2.0.12.run}"
mkdir -p "$(dirname "$OUT")"
MARKER="__YANDEX_RCLONE_PAYLOAD__"

if [ "$RUST" = 1 ]; then
    echo "==> Rust-сборка: rust/packaging/build-linux-run.sh"
    if [ "$HAS_OUT" -gt 0 ]; then
        exec bash "$SRC/../../rust/packaging/build-linux-run.sh" "$OUT"
    fi
    exec bash "$SRC/../../rust/packaging/build-linux-run.sh"
fi

VERSION="$(cat "$SRC/VERSION")"
python3 - "$SRC" "$VERSION" <<'PY'
import hashlib, json, os, sys
from pathlib import Path
root = Path(sys.argv[1]); version = sys.argv[2]
man = json.loads((root / "manifest.json").read_text(encoding="utf-8"))
man["version"] = version
# Каталоги и файлы, которые не попадают в payload .run (артефакты сборки,
# конфликты синхронизации, кэш Python). Раньше .conflict* попадали и в manifest,
# и в сам payload выпущенного .run.
SKIP_DIRS = {"build", "dist", "__pycache__", "macapp", "windows", "tools"}
SKIP_FILES = {"manifest.json", "VERSION", "build-installer.sh", "loader.sh"}
files = {}
for path in sorted(root.rglob("*")):
    if not path.is_file():
        continue
    rel = path.relative_to(root).as_posix()
    parts = rel.split("/")
    if rel in SKIP_FILES:
        continue
    if any(part in SKIP_DIRS for part in parts[:-1]):
        continue
    if ".conflict" in path.name or path.suffix in (".pyc", ".tmp"):
        continue
    files[rel] = hashlib.sha256(path.read_bytes()).hexdigest()
man["files"] = files
man["payloadSha256"] = ""
(root / "manifest.json").write_text(json.dumps(man, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
print("manifest files:", len(files))
PY

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
STAGE="$WORK/payload"
mkdir -p "$STAGE"
for item in bin doc engine.sh manifest.json share templates ui VERSION; do
    cp -a "$SRC/$item" "$STAGE/"
done
cp -a "$SRC/../plasmoid" "$STAGE/plasmoid"

# Защита от мусора: конфликты синхронизации и кэш Python не должны попадать
# в установщик, даже если появятся в дереве после будущих sync-конфликтов.
find "$STAGE" \( -name '*.conflict*' -o -name '*.pyc' \) -delete
find "$STAGE" -type d -name '__pycache__' -prune -exec rm -rf {} +

tar --sort=name --mtime='@0' --owner=0 --group=0 --numeric-owner \
    -czf "$WORK/payload.tar.gz" -C "$STAGE" .
{
    cat "$SRC/loader.sh"
    printf '\n%s\n' "$MARKER"
    base64 "$WORK/payload.tar.gz"
} > "$OUT"
chmod 0755 "$OUT"
bash -n "$OUT"
echo "готово: $OUT ($(du -h "$OUT" | cut -f1))"
sha256sum "$OUT"
