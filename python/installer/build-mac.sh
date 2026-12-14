#!/usr/bin/env bash
# build-mac.sh — собирает macOS-пакет установщика Яндекс.Диска (rclone).
#
# Результат:
#   build-mac/payload/                 данные установщика (bin, ui, engine.py, ...)
#   build-mac/Запустить установку.command  запуск Qt-мастера
#   build-mac/Яндекс.Диск-<версия>.dmg  (если есть hdiutil)
#
# py2app не обязателен: скрипты остаются .py и запускаются python3, как в
# docs/MAC-BUILD.md §5. Если py2app установлен — дополнительно собираются .app.
#
#   ./build-mac.sh            Python/Qt-сборка (как раньше)
#   ./build-mac.sh --rust     Rust-сборка (rust/packaging/build-mac.sh)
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
OUT="${1:-$REPO/packaging/build-mac}"
VERSION="$(cat "$SRC/VERSION")"
PAYLOAD="$OUT/payload"

if [ "$RUST" = 1 ]; then
    echo "==> Rust-сборка: rust/packaging/build-mac.sh"
    if [ "$HAS_OUT" -gt 0 ]; then
        exec bash "$SRC/../../rust/packaging/build-mac.sh" "$OUT"
    fi
    exec bash "$SRC/../../rust/packaging/build-mac.sh"
fi

echo "==> сборка yandex-rclone $VERSION (macOS)"
rm -rf "$OUT"
mkdir -p "$PAYLOAD"

# 1. Данные установщика.
for item in bin doc engine.py share templates ui VERSION; do
    cp -a "$SRC/$item" "$PAYLOAD/"
done

# 2. Иконки SVG → PNG (для rumps).
if ! python3 "$SRC/tools/svg2png.py" "$SRC/share/icons" "$PAYLOAD/share/icons" 44; then
    echo "! PNG-иконки не собраны (нет PyQt6/rsvg): трей покажет текстовый заголовок" >&2
fi

# 2b. Графическое приложение-установщик (bootstrap .app, сам ставит зависимости).
APP="$OUT/Установка Яндекс.Диска.app"
cp -a "$SRC/macapp/Установка Яндекс.Диска.app" "$OUT/"
chmod +x "$APP/Contents/MacOS/launcher"
sed -i '' "s/@VERSION@/$VERSION/g" "$APP/Contents/Info.plist"
mkdir -p "$APP/Contents/Resources"
rm -rf "$APP/Contents/Resources/payload"
cp -a "$PAYLOAD" "$APP/Contents/Resources/payload"

# 2c. Иконка приложения (.icns) из yd-idle.svg.
if command -v qlmanage >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
    TMPI="$(mktemp -d)"
    qlmanage -t -s 1024 -o "$TMPI" "$SRC/share/icons/yd-idle.svg" >/dev/null 2>&1 || true
    BASE_PNG="$(find "$TMPI" -name '*.png' | head -1)"
    if [ -n "${BASE_PNG:-}" ]; then
        SET="$TMPI/AppIcon.iconset"; mkdir -p "$SET"
        for s in 16 32 128 256 512; do
            sips -z "$s" "$s" "$BASE_PNG" --out "$SET/icon_${s}x${s}.png" >/dev/null 2>&1 || true
            d=$((s * 2))
            sips -z "$d" "$d" "$BASE_PNG" --out "$SET/icon_${s}x${s}@2x.png" >/dev/null 2>&1 || true
        done
        iconutil -c icns "$SET" -o "$APP/Contents/Resources/AppIcon.icns" >/dev/null 2>&1 || true
    fi
    rm -rf "$TMPI"
fi

# 3. проверка синтаксиса.
python3 -m py_compile \
    "$PAYLOAD/engine.py" \
    "$PAYLOAD"/ui/*.py \
    "$PAYLOAD"/bin/yandex_rclone_platform.py
for script in "$PAYLOAD"/bin/yandex-rclone-*; do
    [ -f "$script" ] || continue
    case "$script" in
        *yandex-rclone-menu) sh -n "$script" ;;
        *) python3 -m py_compile "$script" ;;
    esac
done

# 4. Резервный запуск: открывает графический .app (или мастер из терминала).
cat > "$OUT/Резервный запуск (терминал).command" <<'EOF'
#!/bin/sh
DIR="$(cd "$(dirname "$0")" && pwd)"
if [ -d "$DIR/Установка Яндекс.Диска.app" ] && command -v open >/dev/null 2>&1; then
    exec open "$DIR/Установка Яндекс.Диска.app"
fi
PY="$(command -v python3 || echo /usr/bin/python3)"
exec "$PY" payload/ui/main.py --payload "$DIR/payload" --prefix "$HOME" "$@"
EOF
chmod +x "$OUT/Резервный запуск (терминал).command"

# 5. Необязательные .app через py2app.
if python3 -c "import py2app" >/dev/null 2>&1; then
    echo "==> py2app: сборка .app"
    ( cd "$SRC" && python3 setup.py py2app ) || echo "! py2app: мастер не собран"
    ( cd "$SRC" && python3 setup-tray.py py2app ) || echo "! py2app: трей не собран"
    for app in "Установка Яндекс.Диска.app" "Яндекс.Диск.app"; do
        [ -d "$SRC/dist/$app" ] && cp -a "$SRC/dist/$app" "$OUT/"
    done
else
    echo "==> py2app не установлен — .app пропущены (pip install py2app)"
fi

# 6. DMG.
if command -v hdiutil >/dev/null 2>&1; then
    DMG="$OUT/../yandex-rclone-$VERSION.dmg"
    rm -f "$DMG"
    hdiutil create -volname "Яндекс.Диск" -srcfolder "$OUT" -ov -format UDZO "$DMG" >/dev/null
    echo "готово: $DMG ($(du -h "$DMG" | cut -f1))"
else
    echo "готово: $OUT"
fi
