#!/bin/sh
# yandex-rclone-install-rust — установщик Яндекс.Диска (Rust-ядро + GUI).
#
# Запуск:  sh yandex-rclone-install-rust.run
# CLI:     sh yandex-rclone-install-rust.run --cli --stage check --json
set -e
SELF="$0"
MARKER="__YANDEX_RCLONE_PAYLOAD__"
line=$(awk -v m="$MARKER" '$0 == m { print NR + 1; exit }' "$SELF")
[ -n "$line" ] || { echo "повреждён установщик: нет данных" >&2; exit 1; }
WORKDIR=$(mktemp -d "${TMPDIR:-/tmp}/yandex-rclone-install-XXXXXX")
trap 'rm -rf "$WORKDIR"' EXIT INT TERM
tail -n +"$line" "$SELF" | base64 -d | tar -xz -C "$WORKDIR" \
    || { echo "не удалось распаковать данные установщика" >&2; exit 1; }
export YANDEX_RCLONE_PAYLOAD="$WORKDIR"
export YANDEX_RCLONE_INSTALLER="$WORKDIR/bin/yandex-rclone-installer"

# Подставляется сборочным скриптом: sha256 tar-payload внутри .run.
PAYLOAD_SHA="@PAYLOAD_SHA@"

usage() {
    cat <<'EOF'
Установщик Яндекс.Диска через rclone (Rust-ядро, GUI на egui)

  sh yandex-rclone-install-rust.run [параметры]

Параметры:
  --cli                 терминальный движок без графики
  --check               проверить систему и напечатать JSON
  --version             показать версию установщика
  --stage check|folders|install|uninstall --json
                        прямой вызов движка (нужен --cli)
  --prefix DIR          поставить в другой каталог (для тестов)
  --local-root DIR      локальная папка синхронизации
  --folders "A,B"       папки облака
  --interval MIN        интервал синхронизации
  --skip-deps           не устанавливать пакеты
  --skip-rclone         не скачивать rclone
  --skip-oauth          не настраивать доступ
  --skip-service        не включать службу
  --keep-data|--purge-data
                        при удалении сохранить/стереть настройки и копии
  -h, --help            эта справка
EOF
}

case "${1:-}" in
    --version) cat "$WORKDIR/VERSION" 2>/dev/null || echo "2.0.13"; exit 0 ;;
    -h|--help) usage; exit 0 ;;
esac

run_and_clean() {
    "$@"
    status=$?
    rm -rf "$WORKDIR"
    trap - EXIT INT TERM
    exit "$status"
}

if [ "${1:-}" = "--cli" ]; then
    shift
    if [ -n "$PAYLOAD_SHA" ]; then
        run_and_clean "$WORKDIR/bin/yandex-rclone-installer" \
            --payload-sha "$PAYLOAD_SHA" "$@"
    fi
    run_and_clean "$WORKDIR/bin/yandex-rclone-installer" "$@"
fi
if [ "${1:-}" = "--check" ]; then
    shift
    if [ -n "$PAYLOAD_SHA" ]; then
        run_and_clean "$WORKDIR/bin/yandex-rclone-installer" \
            --payload-sha "$PAYLOAD_SHA" --stage check --json "$@"
    fi
    run_and_clean "$WORKDIR/bin/yandex-rclone-installer" --stage check --json "$@"
fi
if [ -n "$PAYLOAD_SHA" ]; then
    run_and_clean "$WORKDIR/bin/yandex-rclone-installer-gui" \
        --payload-sha "$PAYLOAD_SHA" "$@"
fi
run_and_clean "$WORKDIR/bin/yandex-rclone-installer-gui" "$@"

