#!/usr/bin/env bash
# Собирает Rust-установщик yandex-rclone (.run) для Linux.
#
# Сборка и раскладка payload живут в python/installer/rust-build.sh — этот скрипт
# только упаковывает готовый payload в самораспаковывающийся .run.
set -euo pipefail

SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SRC/../.." && pwd)"

# Linux-бинари и payload собираются на Linux. На Windows/macOS cargo соберёт
# бинари целевой ОС, и в .run попадёт неправильный payload.
if [ "$(uname -s 2>/dev/null || echo Linux)" != "Linux" ] \
        && [ "${YANDEX_RCLONE_ALLOW_CROSS:-0}" != "1" ]; then
    echo "! Linux .run собирается на Linux (или YANDEX_RCLONE_ALLOW_CROSS=1)" >&2
    exit 1
fi
# shellcheck source=../../python/installer/rust-build.sh
. "$ROOT/python/installer/rust-build.sh"

VERSION="$(cat "$ROOT/python/installer/VERSION")"
OUT="${1:-$ROOT/packaging/rust/yandex-rclone-install-rust-$VERSION.run}"
mkdir -p "$(dirname "$OUT")"

rust_build_release linux

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
rust_stage_payload "$STAGE" linux

ITEMS=(bin templates share VERSION)
[ -d "$STAGE/plasmoid" ] && ITEMS+=(plasmoid)
[ -d "$STAGE/doc" ] && ITEMS+=(doc)

tar --sort=name --mtime='@0' --owner=0 --group=0 --numeric-owner \
    -czf "$STAGE/payload.tar.gz" -C "$STAGE" "${ITEMS[@]}"
base64 "$STAGE/payload.tar.gz" > "$STAGE/payload.b64"
PAYLOAD_SHA=$(sha256sum "$STAGE/payload.tar.gz" | awk '{print $1}')

# loader.sh получает реальный sha256 payload, чтобы установщик записал его
# в installed.json (раньше поле всегда оставалось пустым).
sed "s/@PAYLOAD_SHA@/$PAYLOAD_SHA/g" "$SRC/loader.sh" > "$OUT"
printf '\n%s\n' "__YANDEX_RCLONE_PAYLOAD__" >> "$OUT"
cat "$STAGE/payload.b64" >> "$OUT"
chmod 0755 "$OUT"

echo "готово: $OUT ($(du -h "$OUT" | cut -f1))"
sha256sum "$OUT"
