#!/usr/bin/env bash
# build-mac.sh — собирает macOS-пакет yandex-rclone на Rust-бинарях.
#
# Вызывается из scripts/build-mac.sh --rust (или напрямую на macOS).
# Результат:
#   build-mac-rust/payload/                    Rust-бинари + rclone + шаблоны + иконки
#   build-mac-rust/Запустить установку.command  запуск Rust-GUI
#   yandex-rclone-<версия>.dmg                 если доступен hdiutil
#
# Python/Qt в пакет не входит. rclone для macOS arm64 скачивается при сборке
# (или берётся из кэша), проверяется по SHA-256 и кладётся в payload.
set -euo pipefail

SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SRC/../.." && pwd)"
# shellcheck source=../../python/installer/rust-build.sh
. "$ROOT/python/installer/rust-build.sh"

VERSION="$(cat "$ROOT/python/installer/VERSION")"
OUT="${1:-$ROOT/packaging/rust/build-mac-rust}"

# rclone вкладывается в DMG: установка не должна зависеть от brew/системного
# rclone. Версия и SHA-256 архива зафиксированы; при обновлении меняйте оба
# значения вместе.
RCLONE_VERSION="${RCLONE_VERSION:-1.76.1}"
RCLONE_ARM64_SHA256="${RCLONE_ARM64_SHA256:-f8a11796fca19cf93e8f2ea9975c63ce976b48975af3f3ccf734441479eac292}"

# Скачивает/достаёт из кэша rclone для macOS arm64, проверяет целостность и
# кладёт в payload/rclone вместе с лицензией и версией.
stage_rclone_mac() {
    local dest="$1"
    local zip_name="rclone-v${RCLONE_VERSION}-osx-arm64.zip"
    local zip_url="https://downloads.rclone.org/v${RCLONE_VERSION}/${zip_name}"
    local target cache zip actual extract bin archs ver
    target="$(rust_target_dir mac)"
    cache="${RCLONE_CACHE:-$target/rclone-cache}"
    zip="$cache/$zip_name"
    extract="$cache/extract-${RCLONE_VERSION}"
    mkdir -p "$cache"

    if [ ! -f "$zip" ]; then
        echo "==> загрузка rclone v${RCLONE_VERSION} (macOS arm64)"
        curl -fL --retry 3 --connect-timeout 20 --max-time 300 \
            -o "$zip.part" "$zip_url"
        mv "$zip.part" "$zip"
    fi

    if command -v shasum >/dev/null 2>&1; then
        actual="$(shasum -a 256 "$zip" | awk '{print $1}')"
    else
        actual="$(sha256sum "$zip" | awk '{print $1}')"
    fi
    if [ "$actual" != "$RCLONE_ARM64_SHA256" ]; then
        echo "! SHA-256 rclone не совпадает" >&2
        echo "  ожидалось: $RCLONE_ARM64_SHA256" >&2
        echo "  получено:  $actual" >&2
        rm -f "$zip"
        return 1
    fi

    rm -rf "$extract"
    mkdir -p "$extract"
    unzip -q -o "$zip" "rclone-v${RCLONE_VERSION}-osx-arm64/rclone" -d "$extract"
    bin="$extract/rclone-v${RCLONE_VERSION}-osx-arm64/rclone"
    if [ ! -f "$bin" ]; then
        echo "! в архиве rclone нет бинарника rclone" >&2
        return 1
    fi

    if [ "$(uname -s 2>/dev/null)" = "Darwin" ] && command -v lipo >/dev/null 2>&1; then
        archs="$(lipo -archs "$bin" 2>/dev/null || true)"
        case " $archs " in
            *" arm64 "*) ;;
            *)
                echo "! rclone не arm64: $archs" >&2
                return 1
                ;;
        esac
    fi
    if [ "$(uname -s 2>/dev/null)" = "Darwin" ] && [ "$(uname -m)" = "arm64" ]; then
        ver="$("$bin" version 2>/dev/null | head -1 || true)"
        case "$ver" in
            "rclone v${RCLONE_VERSION}"*) ;;
            *)
                echo "! rclone сообщил неожиданную версию: ${ver:-нет ответа}" >&2
                return 1
                ;;
        esac
    fi

    install -m 0755 "$bin" "$dest/rclone"
    mkdir -p "$dest/licenses"
    install -m 0644 "$SRC/licenses/rclone-COPYING.txt" \
        "$dest/licenses/rclone-COPYING.txt"
    printf 'rclone v%s (macOS arm64)\nSHA-256 архива: %s\n' \
        "$RCLONE_VERSION" "$RCLONE_ARM64_SHA256" > "$dest/rclone-VERSION.txt"
    echo "==> rclone v${RCLONE_VERSION} добавлен в payload"
}

# Собирает AppIcon.icns для ~/Applications/yandex-rclone.app из yd-idle.svg.
# Если iconutil/qlmanage недоступны, приложение установится со стандартной иконкой.
stage_app_icon_mac() {
    local dest="$1/share/icons"
    local svg="$ROOT/python/installer/share/icons/yd-idle.svg"
    local tmp base s d iconset
    if [ ! -f "$svg" ] || ! command -v sips >/dev/null 2>&1 \
        || ! command -v iconutil >/dev/null 2>&1; then
        return 0
    fi
    mkdir -p "$dest"
    tmp="$(mktemp -d)"
    # qlmanage рисует 22x22 SVG крошечным в углу 1024x1024; sips -z
    # масштабирует SVG на весь холст.
    base="$tmp/base.png"
    if sips -s format png -z 1024 1024 "$svg" --out "$base" >/dev/null 2>&1 && [ -f "$base" ]; then
        iconset="$tmp/AppIcon.iconset"
        mkdir -p "$iconset"
        for s in 16 32 128 256 512; do
            sips -z "$s" "$s" "$base" --out "$iconset/icon_${s}x${s}.png" >/dev/null 2>&1 || true
            d=$((s * 2))
            sips -z "$d" "$d" "$base" --out "$iconset/icon_${s}x${s}@2x.png" >/dev/null 2>&1 || true
        done
        if iconutil -c icns "$iconset" -o "$dest/AppIcon.icns" >/dev/null 2>&1; then
            echo "==> иконка приложения добавлена в payload"
        fi
    fi
    rm -rf "$tmp"
}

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
stage_app_icon_mac "$PAYLOAD"
stage_rclone_mac "$PAYLOAD"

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

# .run для автообновления macOS: control update на macOS ожидает
# yandex-rclone-install-rust-<версия>.run и запускает его через sh.
RUN="$OUT/../yandex-rclone-install-rust-$VERSION.run"
STAGE="$(mktemp -d)"
ITEMS=(bin templates share VERSION)
[ -d "$PAYLOAD/doc" ] && ITEMS+=(doc)
[ -d "$PAYLOAD/licenses" ] && ITEMS+=(licenses)
[ -f "$PAYLOAD/rclone" ] && ITEMS+=(rclone)
[ -f "$PAYLOAD/rclone-VERSION.txt" ] && ITEMS+=(rclone-VERSION.txt)
COPYFILE_DISABLE=1 tar -czf "$STAGE/payload.tar.gz" -C "$PAYLOAD" "${ITEMS[@]}"
base64 < "$STAGE/payload.tar.gz" > "$STAGE/payload.b64"
if command -v shasum >/dev/null 2>&1; then
    PAYLOAD_SHA="$(shasum -a 256 "$STAGE/payload.tar.gz" | awk '{print $1}')"
else
    PAYLOAD_SHA="$(sha256sum "$STAGE/payload.tar.gz" | awk '{print $1}')"
fi
sed "s/@PAYLOAD_SHA@/$PAYLOAD_SHA/g" "$SRC/loader.sh" > "$RUN"
printf '\n%s\n' "__YANDEX_RCLONE_PAYLOAD__" >> "$RUN"
cat "$STAGE/payload.b64" >> "$RUN"
chmod 0755 "$RUN"
rm -rf "$STAGE"
echo "готово: $RUN ($(du -h "$RUN" | cut -f1))"
