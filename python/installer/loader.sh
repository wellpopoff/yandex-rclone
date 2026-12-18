#!/usr/bin/env bash
# yandex-rclone-install.run — установщик Яндекс.Диска через rclone (Qt-мастер).
#
# Один файл: внутри вшиты Qt-мастер, движок установки, демон, индикатор,
# плазмоид и шаблоны. Запуск от обычного пользователя:
#
#   sh ./yandex-rclone-install.run            # Qt-мастер
#   sh ./yandex-rclone-install.run --cli      # прежний терминальный мастер
#   sh ./yandex-rclone-install.run --help

if [ -z "${BASH_VERSION:-}" ]; then
    exec bash "$0" "$@"
fi

set -uo pipefail
export LC_ALL=C.UTF-8

APP="Яндекс.Диск (rclone)"
SELF="$(readlink -f "$0" 2>/dev/null || echo "$0")"
MARKER="__YANDEX_RCLONE_PAYLOAD__"

CLI=0
ARGS=()
for arg in "$@"; do
    case "$arg" in
        --cli) CLI=1 ;;
        *)     ARGS+=("$arg") ;;
    esac
done
set -- "${ARGS[@]}"

usage() {
    cat <<'EOF'
Установщик Яндекс.Диска через rclone (Qt-мастер)

  sh yandex-rclone-install.run [параметры]

Параметры:
  --cli                 терминальный мастер без графики
  --uninstall           открыть страницу удаления
  --check               проверить систему и напечатать JSON
  --version             показать версию установщика
  --prefix DIR          поставить в другой каталог (для тестов)
  --local-root DIR      локальная папка синхронизации
  --folders "A,B"       папки облака (all — все)
  --interval MIN        интервал синхронизации
  --rclone-conf FILE    готовый rclone.conf (перенос/тесты)
  --non-interactive     без вопросов (нужны --local-root и --folders)
  --skip-deps           не устанавливать пакеты
  --skip-rclone         не скачивать rclone
  --skip-oauth          не настраивать доступ
  --skip-service        не включать службу
  --purge-data          при удалении стереть настройки и копии
  -h, --help            эта справка

Qt-мастер по умолчанию. Если Qt нет, установщик предложит поставить
python3-pyqt6 через pkexec; без графики работает терминальный режим.
EOF
}

die() { printf '✗ %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

case "${1:-}" in
    -h|--help) usage; exit 0 ;;
esac

if [ "$(id -u)" -eq 0 ] && [ -z "${YANDEX_RCLONE_ALLOW_ROOT:-}" ]; then
    die "Запустите установщик от обычного пользователя, без sudo.
Программа ставится в домашний каталог (сейчас HOME=$HOME).
sudo понадобится только для пакетов — установщик вызовет его сам."
fi

# ---------- распаковка ----------
line="$(awk -v m="$MARKER" '$0 == m {print NR + 1; exit}' "$SELF")"
[ -n "$line" ] || die "файл повреждён: не найдены встроенные данные"
WORKDIR="$(mktemp -d /tmp/yandex-rclone-install-XXXXXX)" || die "не удалось создать временный каталог"
trap 'rm -rf "$WORKDIR"' EXIT

tail -n +"$line" "$SELF" | base64 -d | tar -xz -C "$WORKDIR" \
    || die "не удалось распаковать встроенные данные"
[ -f "$WORKDIR/engine.sh" ] || die "в архиве нет движка установки"

PAYLOAD_SHA=""
if [ -f "$WORKDIR/manifest.json" ]; then
    PAYLOAD_SHA="$(python3 - "$WORKDIR" <<'PY' 2>/dev/null || true
import hashlib, json, os, sys
root = sys.argv[1]
with open(os.path.join(root, "manifest.json"), encoding="utf-8") as fh:
    man = json.load(fh)
bad = []
for rel, want in (man.get("files") or {}).items():
    path = os.path.join(root, rel)
    try:
        with open(path, "rb") as fh:
            got = hashlib.sha256(fh.read()).hexdigest()
    except OSError:
        bad.append(rel)
        continue
    if got != want:
        bad.append(rel)
if bad:
    print("BAD:" + ",".join(bad[:5]))
else:
    print("OK:" + str(man.get("payloadSha256", "")))
PY
)"
    case "$PAYLOAD_SHA" in
        OK:*) PAYLOAD_SHA="${PAYLOAD_SHA#OK:}" ;;
        BAD:*)
            printf '! Повреждены файлы установщика: %s\n' "${PAYLOAD_SHA#BAD:}" >&2
            [ "${YANDEX_RCLONE_SKIP_VERIFY:-0}" = 1 ] || die "проверьте файл установщика (или задайте YANDEX_RCLONE_SKIP_VERIFY=1)"
            PAYLOAD_SHA=""
            ;;
        *) PAYLOAD_SHA="" ;;
    esac
fi

case "${1:-}" in
    --version) cat "$WORKDIR/VERSION" 2>/dev/null || echo "2.0.14"; exit 0 ;;
esac

# ---------- выбор python для Qt ----------
QTPY=""

qt_ok() {
    "$1" -c 'import PyQt6.QtWidgets' >/dev/null 2>&1
}

ensure_qt() {
    [ -n "$(command -v python3 || true)" ] || return 1
    if qt_ok python3; then QTPY="python3"; return 0; fi
    local py
    py="$(command -v python3)"

    local pkg=""
    if [ -r /etc/os-release ]; then
        . /etc/os-release
        case "${ID:-} ${ID_LIKE:-}" in
            *debian*|*ubuntu*|*mint*|*pop*) pkg="python3-pyqt6" ;;
            *fedora*|*rhel*)               pkg="python3-pyqt6" ;;
            *arch*)                        pkg="python-pyqt6" ;;
            *suse*)                        pkg="python3-qt6" ;;
        esac
    fi

    local ask=0
    if [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
        if have kdialog; then
            kdialog --title "Qt-интерфейс" --yesno \
"Для мастера установки нужен компонент Qt ($pkg, около 40 МБ).
Установить его сейчас? Понадобится пароль администратора." && ask=1
        elif have zenity; then
            zenity --question --title="Qt-интерфейс" --width=480 \
--text="Для мастера установки нужен компонент Qt ($pkg). Установить?" && ask=1
        fi
    else
        read -r -p "Установить $pkg для Qt-мастера? [Y/n]: " a
        case "${a:-y}" in y|Y|yes|да|д) ask=1 ;; esac
    fi

    if [ "$ask" = 1 ] && [ -n "$pkg" ] && have pkexec; then
        case "$pkg" in
            python3-pyqt6|python-pyqt6)
                if [ -n "${ID:-}" ] && { [ "${ID}" = "fedora" ] || [ "${ID_LIKE:-}" = "fedora" ]; }; then
                    pkexec dnf install -y "$pkg"
                elif have apt-get; then
                    pkexec apt-get install -y --no-install-recommends "$pkg"
                else
                    pkexec pacman -S --noconfirm --needed "$pkg" 2>/dev/null || pkexec zypper --non-interactive install "$pkg"
                fi ;;
            *) pkexec zypper --non-interactive install "$pkg" ;;
        esac
        if qt_ok python3; then QTPY="python3"; return 0; fi
    fi

    # Запасной путь: отдельное окружение с PyQt6 из PyPI.
    if [ "$ask" = 1 ]; then
        pkg=""
        local venv="${XDG_DATA_HOME:-$HOME/.local/share}/yandex-rclone/installer-venv"
        if "$py" -m venv --system-site-packages "$venv" >/dev/null 2>&1; then
            "$venv/bin/python" -m pip install --upgrade pip >/dev/null 2>&1 || true
            if "$venv/bin/python" -m pip install PyQt6 >/dev/null 2>&1 && \
               "$venv/bin/python" -c 'import PyQt6.QtWidgets' >/dev/null 2>&1; then
                QTPY="$venv/bin/python"; return 0
            fi
        fi
    fi
    return 1
}

run_cli() {
    local extra=()
    [ -n "$PAYLOAD_SHA" ] && extra=(--payload-sha "$PAYLOAD_SHA")
    exec bash "$WORKDIR/engine.sh" --payload "$WORKDIR" "${extra[@]}" "$@"
}

if [ "$CLI" = 1 ] || [ "${1:-}" = "--check" ] || [ "${1:-}" = "--non-interactive" ]; then
    if [ "${1:-}" = "--check" ]; then
        shift
        run_cli --stage check --json "$@"
    fi
    run_cli "$@"
fi
if [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
    run_cli "$@"
fi

if ! ensure_qt; then
    printf '! Qt не установлен — запускаю терминальный мастер.\n' >&2
    if have x-terminal-emulator; then
        exec x-terminal-emulator -e bash "$WORKDIR/engine.sh" --payload "$WORKDIR" --payload-sha "$PAYLOAD_SHA" "$@"
    fi
    run_cli "$@"
fi

UI_ARGS=(--payload "$WORKDIR" --prefix "${YANDEX_RCLONE_PREFIX:-$HOME}" "$@")
[ -n "$PAYLOAD_SHA" ] && UI_ARGS=(--payload "$WORKDIR" --payload-sha "$PAYLOAD_SHA" --prefix "${YANDEX_RCLONE_PREFIX:-$HOME}" "$@")
exec "$QTPY" "$WORKDIR/ui/main.py" "${UI_ARGS[@]}"

