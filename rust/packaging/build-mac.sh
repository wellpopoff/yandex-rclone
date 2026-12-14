#!/usr/bin/env bash
# build-mac.sh — собирает macOS-пакет yandex-rclone на Rust-бинарях.
#
# Вызывается из scripts/build-mac.sh --rust (или напрямую на macOS).
# Результат:
#   build-mac-rust/payload/                    Rust-бинари + шаблоны + иконки
#   build-mac-rust/Запустить установку.command  запуск Rust-GUI
#   yandex-rclone-<версия>.dmg                 если доступен hdiutil
#
# Python/Qt в пакет не входит. Трей на macOS пока заглушка (tray-icon — далее).
set -euo pipefail

SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SRC/../.." && pwd)"
# shellcheck source=../../python/installer/rust-build.sh
. "$ROOT/python/installer/rust-build.sh"

VERSION="$(cat "$ROOT/python/installer/VERSION")"
OUT="${1:-$ROOT/packaging/rust/build-mac-rust}"

if [ "$(uname -s 2>/dev/null)" != "Darwin" ] && [ "${YANDEX_RCLONE_ALLOW_CROSS:-0}" != "1" ]; then
    echo "! Rust-пакет macOS собирается на macOS (или YANDEX_RCLONE_ALLOW_CROSS=1)" >&2
    exit 1
fi

# Целевая архитектура — Apple Silicon. На Intel/Rosetta сборка по умолчанию
# запрещена, чтобы случайно не выпустить x86_64-пакет.
if [ "$(uname -s 2>/dev/null)" = "Darwin" ] && [ "$(uname -m)" != "arm64" ]; then
    if [ "${YANDEX_RCLONE_ALLOW_INTEL:-0}" != "1" ]; then
        echo "! Пакет собирается для Apple Silicon (arm64), текущая архитектура: $(uname -m)" >&2
        echo "  Откройте нативный терминал (arch -arm64 zsh) или задайте YANDEX_RCLONE_ALLOW_INTEL=1" >&2
        exit 1
    fi
fi

if ! rust_available; then
    echo "! cargo не найден: установите Rust (https://rustup.rs)" >&2
    exit 1
fi

echo "==> сборка yandex-rclone $VERSION (macOS, Rust)"
rm -rf "$OUT"
PAYLOAD="$OUT/payload"
mkdir -p "$PAYLOAD"

rust_build_release mac
rust_stage_payload "$PAYLOAD" mac

# Запуск мастера: Rust-GUI сам находит движок и payload рядом с собой.
cat > "$OUT/Запустить установку.command" <<'EOF'
#!/bin/sh
DIR="$(cd "$(dirname "$0")" && pwd)"
exec "$DIR/payload/bin/yandex-rclone-installer-gui" "$@"
EOF
chmod +x "$OUT/Запустить установку.command"

# DMG, если доступен hdiutil.
if command -v hdiutil >/dev/null 2>&1; then
    DMG="$OUT/../yandex-rclone-rust-$VERSION.dmg"
    rm -f "$DMG"
    if hdiutil create -volname "Яндекс.Диск" -srcfolder "$OUT" -ov -format UDZO "$DMG" >/dev/null; then
        echo "готово: $DMG ($(du -h "$DMG" | cut -f1))"
    else
        echo "! hdiutil не собрал DMG; пакет: $OUT" >&2
    fi
else
    echo "готово: $OUT"
fi
