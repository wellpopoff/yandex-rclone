#!/usr/bin/env bash
# engine.sh — движок установщика клиента Яндекс.Диска через rclone.
#
# Используется двумя интерфейсами:
#   * Qt-мастером (installer.sh → ui/main.py) через --stage … --json;
#   * прежним терминальным мастером (--cli / без графики).
#
# Этапы для Qt: check, deps, oauth, webdav, folders, install, uninstall.
# Справка: sh yandex-rclone-install.run --help

# Скрипт написан на bash: если запустили через sh/dash — перезапускаемся в bash.
if [ -z "${BASH_VERSION:-}" ]; then
    exec bash "$0" "$@"
fi

set -uo pipefail
export LC_ALL=C.UTF-8

APP="Яндекс.Диск (rclone)"
SELF="$(readlink -f "$0" 2>/dev/null || echo "$0")"
MARKER="__YANDEX_RCLONE_PAYLOAD__"
REMOTE="yandex"

# ---------- параметры ----------
PREFIX="${HOME}"
NONINTERACTIVE=0
SKIP_DEPS=0
SKIP_RCLONE=0
SKIP_OAUTH=0
SKIP_SERVICE=0
DO_UNINSTALL=0
DESKTOP_OVERRIDE=""
LOCAL_ROOT=""
MOUNT_GUARD=""
INTERVAL_MIN=""
FOLDERS_CSV=""
FOLDERS_FILE=""
CLIENT_ID=""
CLIENT_SECRET=""
RCLONE_CONF_SRC=""

# --- режим для Qt-мастера ---
STAGE=""
PAYLOAD_DIR=""
JSON_MODE=0
CONFLICT=""
OAUTH_MODE="builtin"
PURGE_DATA=0
KEEP_DATA=0
DOLPHIN=""
DESKTOP_SHORTCUT=0
AUTOSTART=""
PANEL_WIDGET=""
LAUNCH_AFTER=0
ELEVATE=""
PAYLOAD_SHA=""
CLEAN_CONFIG=0
APP_VERSION="2.0.10"

WORKDIR=""
BACKEND=""
ADD_TO_PANEL=0
PANEL_ADDED=0

# ---------- вывод ----------
if [ -t 1 ]; then
    C_RED=$'\033[31m'; C_GREEN=$'\033[32m'; C_YELLOW=$'\033[33m'; C_BLUE=$'\033[34m'; C_OFF=$'\033[0m'
else
    C_RED=""; C_GREEN=""; C_YELLOW=""; C_BLUE=""; C_OFF=""
fi

json_str() { python3 -c 'import json,sys; print(json.dumps(sys.argv[1], ensure_ascii=False))' "$1"; }
json_line() { python3 -c 'import json,sys; print(json.dumps(json.loads(sys.argv[1]), ensure_ascii=False))' "$1"; }

log()  { if [ "$JSON_MODE" = 1 ]; then printf '%s\n' "$*" >&2; else printf '%s\n' "$*"; fi; }
step() {
    if [ "$JSON_MODE" = 1 ]; then
        printf '\n==> %s\n' "$*" >&2
        printf '{"event":"step","text":%s}\n' "$(json_str "$*")"
    else
        printf '\n%s==> %s%s\n' "$C_BLUE" "$*" "$C_OFF"
    fi
}
ok() {
    if [ "$JSON_MODE" = 1 ]; then
        printf '{"event":"log","text":%s}\n' "$(json_str "✓ $*")"
    else
        printf '%s✓%s %s\n' "$C_GREEN" "$C_OFF" "$*"
    fi
}
warn() { printf '%s!%s %s\n' "$C_YELLOW" "$C_OFF" "$*" >&2; }
die() {
    if [ "$JSON_MODE" = 1 ]; then
        printf '{"event":"error","text":%s}\n' "$(json_str "$*")"
    else
        printf '%s✗ %s%s\n' "$C_RED" "$*" "$C_OFF" >&2
    fi
    exit 1
}

have() { command -v "$1" >/dev/null 2>&1; }

# Запуск команды с правами администратора: pkexec (polkit, Qt-диалог в KDE),
# sudo -A через askpass (kdialog/zenity) или напрямую, если мы уже root.
run_root() {
    case "$ELEVATE" in
        pkexec) have pkexec && { pkexec "$@"; return $?; } ;;
        sudo)
            if [ -n "${SUDO_ASKPASS:-}" ] && have sudo; then
                sudo -A "$@"; return $?
            fi
            have sudo && { sudo "$@"; return $?; } ;;
    esac
    "$@"
}

setup_elevation() {
    [ -n "$ELEVATE" ] && return 0
    if [ "$(id -u)" -eq 0 ]; then
        ELEVATE="none"
    elif have pkexec && [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
        ELEVATE="pkexec"
    elif have sudo; then
        ELEVATE="sudo"
        if [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
            local helper
            helper="$(mktemp /tmp/yd-askpass-XXXXXX)"
            cat > "$helper" <<'ASKPASS'
#!/bin/sh
if command -v kdialog >/dev/null 2>&1; then
    kdialog --password "$1"
elif command -v zenity >/dev/null 2>&1; then
    zenity --password --title="$1"
fi
ASKPASS
            chmod 0700 "$helper"
            export SUDO_ASKPASS="$helper"
        fi
    else
        ELEVATE="none"
    fi
}

usage() {
    cat <<'EOF'
Установщик Яндекс.Диска через rclone

  sh yandex-rclone-install.run [параметры]

Параметры:
  --prefix DIR          куда ставить (по умолчанию $HOME; для тестов)
  --local-root DIR      локальная папка синхронизации (иначе спросит)
  --mount-point DIR     проверять, что диск смонтирован (необязательно)
  --interval MIN        интервал проверки в минутах (5/10/15/30/60)
  --folders "A,B"       папки облака; all — все (иначе спросит)
  --client-id ID        ClientID OAuth-приложения
  --client-secret S     Client secret OAuth-приложения
  --rclone-conf FILE    взять готовый rclone.conf (перенос/тесты)
  --desktop NAME        zenity | kdialog | tty (по умолчанию авто)
  --conflict MODE       newer | none (политика конфликтов)
  --non-interactive     без вопросов (нужны --local-root и --folders)
  --skip-deps           не устанавливать пакеты
  --skip-rclone         не скачивать rclone (использовать имеющийся)
  --skip-oauth          не настраивать доступ (rclone.conf уже есть)
  --skip-service        не включать systemd-службу и автозапуск
  --uninstall           удалить программу
  --purge-data          при удалении стереть настройки/историю
  --keep-data           при удалении сохранить настройки/историю
  -h, --help            эта справка

Этапы для Qt-мастера:
  --stage check|deps|oauth|webdav|folders|install|uninstall
  --payload DIR         распакованные данные (задаёт лаунчер)
  --json                события в JSON (по одной строке)
  --oauth-mode builtin|custom
  --folders-file FILE   папки облака по одной в строке
  --dolphin on|off      пункт в контекстном меню Dolphin
  --desktop-shortcut    ярлык на рабочем столе
  --autostart on|off    автозапуск службы при входе
  --panel-widget on|off виджет Plasma в панели (Plasma 6)
  --launch-after        запустить индикатор после установки
  --payload-sha SHA     контрольная сумма payload (для installed.json)

Примеры:
  sh yandex-rclone-install.run
  sh yandex-rclone-install.run --local-root ~/YandexDisk --folders all
  sh yandex-rclone-install.run --uninstall
EOF
}

# ---------- разбор аргументов ----------
while [ $# -gt 0 ]; do
    case "$1" in
        --prefix)         PREFIX="${2:?}"; shift 2 ;;
        --local-root)     LOCAL_ROOT="${2:?}"; shift 2 ;;
        --mount-point)    MOUNT_GUARD="${2:?}"; shift 2 ;;
        --interval)       INTERVAL_MIN="${2:?}"; shift 2 ;;
        --folders)        FOLDERS_CSV="${2:?}"; shift 2 ;;
        --client-id)      CLIENT_ID="${2:?}"; shift 2 ;;
        --client-secret)  CLIENT_SECRET="${2:?}"; shift 2 ;;
        --rclone-conf)    RCLONE_CONF_SRC="${2:?}"; shift 2 ;;
        --desktop)        DESKTOP_OVERRIDE="${2:?}"; shift 2 ;;
        --conflict)       CONFLICT="${2:?}"; shift 2 ;;
        --folders-file)   FOLDERS_FILE="${2:?}"; shift 2 ;;
        --stage)          STAGE="${2:?}"; shift 2 ;;
        --payload)        PAYLOAD_DIR="${2:?}"; shift 2 ;;
        --payload-sha)    PAYLOAD_SHA="${2:?}"; shift 2 ;;
        --clean-config)   CLEAN_CONFIG=1; shift ;;
        --json)           JSON_MODE=1; shift ;;
        --oauth-mode)     OAUTH_MODE="${2:?}"; shift 2 ;;
        --purge-data)     PURGE_DATA=1; shift ;;
        --keep-data)      KEEP_DATA=1; shift ;;
        --dolphin)        DOLPHIN="${2:?}"; shift 2 ;;
        --desktop-shortcut) DESKTOP_SHORTCUT=1; shift ;;
        --autostart)      AUTOSTART="${2:?}"; shift 2 ;;
        --panel-widget)   PANEL_WIDGET="${2:?}"; shift 2 ;;
        --launch-after)   LAUNCH_AFTER=1; shift ;;
        --version)        cat "${PAYLOAD_DIR:-.}/VERSION" 2>/dev/null || echo "2.0.10"; exit 0 ;;
        --non-interactive) NONINTERACTIVE=1; shift ;;
        --skip-deps)      SKIP_DEPS=1; shift ;;
        --skip-rclone)    SKIP_RCLONE=1; shift ;;
        --skip-oauth)     SKIP_OAUTH=1; shift ;;
        --skip-service)   SKIP_SERVICE=1; shift ;;
        --uninstall)      DO_UNINSTALL=1; shift ;;
        -h|--help)        usage; exit 0 ;;
        *) die "неизвестный параметр: $1 (см. --help)" ;;
    esac
done

# ---------- пути ----------
BIN_DIR="$PREFIX/.local/bin"
SHARE_DIR="$PREFIX/.local/share/yandex-rclone"
ICON_DIR="$SHARE_DIR/icons"
BACKUP_DIR="$SHARE_DIR/backup"
CONFIG_DIR="$PREFIX/.config/yandex-rclone"
CONFIG_JSON="$CONFIG_DIR/config.json"
UNIT_DIR="$PREFIX/.config/systemd/user"
UNIT_FILE="$UNIT_DIR/yandex-rclone-sync.service"
AUTOSTART_DIR="$PREFIX/.config/autostart"
AUTOSTART_FILE="$AUTOSTART_DIR/yandex-rclone-tray.desktop"
PLASMOID_DIR="$PREFIX/.local/share/plasma/plasmoids/org.yandex.rclone"
APPLICATIONS_DIR="$PREFIX/.local/share/applications"
APP_DESKTOP_FILE="$APPLICATIONS_DIR/yandex-rclone.desktop"
ICON_THEME_DIR="$PREFIX/.local/share/icons/hicolor/scalable/apps"
APP_ICON_FILE="$ICON_THEME_DIR/yandex-rclone.svg"
CONTROL_BIN="$BIN_DIR/yandex-rclone-control"
RCLONE_CONF="$PREFIX/.config/rclone/rclone.conf"
RCLONE_BIN="$BIN_DIR/rclone"
STATE_DIR="$PREFIX/.local/state/yandex-rclone"
SERVICE_NAME="yandex-rclone-sync.service"
INSTALLED_JSON="$SHARE_DIR/installed.json"
SERVICEMENU_DIR="$PREFIX/.local/share/kio/servicemenus"
SERVICEMENU_STORE="$SHARE_DIR/servicemenus"
SERVICEMENU_FILE="$SERVICEMENU_DIR/yandex-rclone-link.desktop"
DESKTOP_DIR=""
DEKSTOP_TRY=""

if [ -n "$PAYLOAD_DIR" ] && [ -r "$PAYLOAD_DIR/VERSION" ]; then
    APP_VERSION="$(cat "$PAYLOAD_DIR/VERSION")"
fi
setup_elevation

# ---------- окружение ----------
detect_platform() {
    OS_ID=""; OS_LIKE=""; OS_NAME=""
    if [ -r /etc/os-release ]; then
        # shellcheck disable=SC1091
        . /etc/os-release
        OS_ID="${ID:-}"; OS_LIKE="${ID_LIKE:-}"; OS_NAME="${PRETTY_NAME:-$ID}"
    fi
    case "$OS_ID $OS_LIKE" in
        *debian*|*ubuntu*|*mint*|*pop*|*kali*) PKG="apt" ;;
        *fedora*|*rhel*|*centos*)              PKG="dnf" ;;
        *arch*|*manjaro*|*endeavouros*)        PKG="pacman" ;;
        *opensuse*|*suse*)                     PKG="zypper" ;;
        *)                                     PKG="" ;;
    esac
    case "$(uname -m)" in
        x86_64|amd64)  ARCH="amd64" ;;
        aarch64|arm64) ARCH="arm64" ;;
        armv7l|armv6l) ARCH="arm" ;;
        *)             ARCH="" ;;
    esac
    if [ "$(id -u)" -eq 0 ]; then
        SUDO=""
    elif have sudo; then
        SUDO="sudo"
    else
        SUDO=""
    fi
    # KDE Plasma 6: ставим нативный плазмоид вместо GTK-трея.
    # На Plasma 5 плазмоид не загрузится (он для API 6.0), поэтому там
    # оставляем GTK-трей и его автозапуск.
    IS_KDE=0
    case "$(printf '%s %s' "${XDG_CURRENT_DESKTOP:-}" "${DESKTOP_SESSION:-}")" in
        *KDE*|*kde*|*Plasma*|*plasma*) IS_KDE=1 ;;
    esac
    if [ -n "${KDE_FULL_SESSION:-}${KDE_SESSION_VERSION:-}" ]; then
        IS_KDE=1
    fi
    IS_PLASMA6=0
    if [ "$IS_KDE" = 1 ]; then
        local plasma_ver="${KDE_SESSION_VERSION:-}"
        if [ -z "$plasma_ver" ] && have plasmashell; then
            plasma_ver="$(plasmashell --version 2>/dev/null | grep -oE '^[0-9]+' | head -1)"
        fi
        [ "$plasma_ver" = "6" ] && IS_PLASMA6=1
    fi
}

detect_backend() {
    if [ "$NONINTERACTIVE" = 1 ]; then
        BACKEND="none"
        return
    fi
    if [ -n "$DESKTOP_OVERRIDE" ]; then
        BACKEND="$DESKTOP_OVERRIDE"
        return
    fi
    local de="${XDG_CURRENT_DESKTOP:-}${DESKTOP_SESSION:-}"
    if [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
        case "$de" in
            *KDE*|*Plasma*|*plasma*|*plasmawayland*)
                if have kdialog; then BACKEND="kdialog"; return; fi ;;
        esac
        if have zenity; then BACKEND="zenity"; return; fi
        if have kdialog; then BACKEND="kdialog"; return; fi
    fi
    BACKEND="tty"
}

# ---------- диалоги ----------
ui_info() {
    local title="$1" text="$2"
    case "$BACKEND" in
        kdialog) kdialog --title "$title" --msgbox "$text" ;;
        zenity)  zenity --info --title="$title" --text="$text" --width=560 ;;
        tty)     printf '\n=== %s ===\n%s\n' "$title" "$text"; read -r -p "Нажмите Enter…" _ ;;
        *)       if [ "$JSON_MODE" = 1 ]; then printf '%s: %s\n' "$title" "$text" >&2; else printf '%s: %s\n' "$title" "$text"; fi ;;
    esac
}

ui_error() {
    local title="$1" text="$2"
    case "$BACKEND" in
        kdialog) kdialog --title "$title" --error "$text" ;;
        zenity)  zenity --error --title="$title" --text="$text" --width=560 ;;
        tty)     printf '\n!!! %s\n%s\n' "$title" "$text" >&2; read -r -p "Нажмите Enter…" _ ;;
        *)       printf 'ОШИБКА: %s: %s\n' "$title" "$text" >&2 ;;
    esac
}

ui_yesno() {
    local title="$1" text="$2"
    case "$BACKEND" in
        kdialog) kdialog --title "$title" --yesno "$text"; return $? ;;
        zenity)  zenity --question --title="$title" --text="$text" --width=560; return $? ;;
        tty)     local answer; read -r -p "$text [y/N]: " answer; case "$answer" in y|Y|yes|да|д) return 0 ;; *) return 1 ;; esac ;;
        *)       return 0 ;;
    esac
}

ui_input() {
    local title="$1" text="$2" default="${3:-}"
    case "$BACKEND" in
        kdialog) kdialog --title "$title" --inputbox "$text" "$default" ;;
        zenity)  zenity --entry --title="$title" --text="$text" --entry-text="$default" --width=560 ;;
        tty)     local answer; read -r -p "$text${default:+ [$default]}: " answer; printf '%s\n' "${answer:-$default}" ;;
        *)       printf '%s\n' "$default" ;;
    esac
}

ui_password() {
    local title="$1" text="$2"
    case "$BACKEND" in
        kdialog) kdialog --title "$title" --password "$text" ;;
        zenity)  zenity --password --title="$title" --text="$text" ;;
        tty)     local answer; read -r -s -p "$text: " answer; printf '\n' >&2; printf '%s\n' "$answer" ;;
        *)       printf '\n' ;;
    esac
}

ui_dir() {
    local title="$1" start="$2"
    case "$BACKEND" in
        kdialog) kdialog --title "$title" --getexistingdirectory "$start" ;;
        zenity)  zenity --file-selection --directory --title="$title" --filename="$start/" ;;
        tty)     local answer; read -r -p "$title [$start]: " answer; printf '%s\n' "${answer:-$start}" ;;
        *)       printf '%s\n' "$start" ;;
    esac
}

ui_choose_many() {
    local title="$1" text="$2" listfile="$3"
    case "$BACKEND" in
        zenity)
            local args=(--list --checklist --title="$title" --text="$text"
                        --column=" " --column="Папка" --separator=$'\n' --width=560 --height=460)
            local state name flag
            while IFS=$'\t' read -r state name; do
                [ -z "$name" ] && continue
                flag=FALSE; [ "$state" = "ON" ] && flag=TRUE
                args+=("$flag" "$name")
            done < "$listfile"
            zenity "${args[@]}"
            ;;
        kdialog)
            local args=(--title "$title" --checklist "$text")
            local state name flag i=0
            local names=()
            while IFS=$'\t' read -r state name; do
                [ -z "$name" ] && continue
                i=$((i+1)); names+=("$name")
                flag=off; [ "$state" = "ON" ] && flag=on
                # тег — номер, а не имя: папки с пробелами не ломаются
                args+=("$i" "$name" "$flag")
            done < "$listfile"
            local out
            out="$(kdialog "${args[@]}")" || return 1
            local tag
            for tag in $out; do
                [ "$tag" -ge 1 ] 2>/dev/null && [ "$tag" -le "${#names[@]}" ] \
                    && printf '%s\n' "${names[$((tag-1))]}"
            done
            ;;
        tty)
            local i=0 names=()
            while IFS=$'\t' read -r state name; do
                [ -z "$name" ] && continue
                i=$((i+1)); names+=("$name")
                printf '  %2d) %s\n' "$i" "$name" >&2
            done < "$listfile"
            echo "Номера через пробел (all — все, none — ни одной):" >&2
            local answer; read -r answer
            case "$answer" in
                all|'') printf '%s\n' "${names[@]}" ;;
                none)   : ;;
                *)      local n; for n in $answer; do
                            [ "$n" -ge 1 ] 2>/dev/null && [ "$n" -le "${#names[@]}" ] \
                                && printf '%s\n' "${names[$((n-1))]}"
                        done ;;
            esac
            ;;
        *) return 1 ;;
    esac
}

ui_choose_one() {
    local title="$1" text="$2"; shift 2
    local options=("$@")
    case "$BACKEND" in
        zenity)
            local args=(--list --radiolist --title="$title" --text="$text"
                        --column=" " --column="Значение" --width=460)
            local first=TRUE opt
            for opt in "${options[@]}"; do args+=("$first" "$opt"); first=FALSE; done
            zenity "${args[@]}"
            ;;
        kdialog)
            local args=(--title "$title" --radiolist "$text")
            local first=on opt
            for opt in "${options[@]}"; do args+=("$opt" "$opt" "$first"); first=off; done
            kdialog "${args[@]}"
            ;;
        tty)
            local i=0 opt
            for opt in "${options[@]}"; do i=$((i+1)); printf '  %d) %s\n' "$i" "$opt" >&2; done
            local answer; read -r -p "Выбор [1]: " answer; [ -z "$answer" ] && answer=1
            printf '%s\n' "${options[$((answer-1))]}"
            ;;
        *) printf '%s\n' "${options[0]}" ;;
    esac
}

# ---------- зависимости ----------
# Ставит список пакетов: сначала целиком, при ошибке — по одному.
# Нужно из-за dnf/apt: один отсутствующий пакет срывает установку всего списка.
pkg_install() {
    [ "$#" -gt 0 ] || return 0
    local failed=() p
    case "$PKG" in
        apt)
            run_root apt-get update -qq || warn "apt-get update завершился с ошибкой"
            run_root apt-get install -y --no-install-recommends "$@" >/dev/null 2>&1 && return 0
            for p in "$@"; do
                if apt-cache show "$p" >/dev/null 2>&1; then
                    run_root apt-get install -y --no-install-recommends "$p" >/dev/null 2>&1 || failed+=("$p")
                else
                    failed+=("$p")
                fi
            done
            ;;
        dnf)
            run_root dnf install -y "$@" >/dev/null 2>&1 && return 0
            for p in "$@"; do
                run_root dnf install -y "$p" >/dev/null 2>&1 || failed+=("$p")
            done
            ;;
        pacman)
            run_root pacman -Sy --noconfirm --needed "$@" >/dev/null 2>&1 && return 0
            for p in "$@"; do
                run_root pacman -S --noconfirm --needed "$p" >/dev/null 2>&1 || failed+=("$p")
            done
            ;;
        zypper)
            run_root zypper --non-interactive install "$@" >/dev/null 2>&1 && return 0
            for p in "$@"; do
                run_root zypper --non-interactive install "$p" >/dev/null 2>&1 || failed+=("$p")
            done
            ;;
    esac
    if [ "${#failed[@]}" -gt 0 ]; then
        warn "не установились пакеты: ${failed[*]} — проверьте названия для ${OS_NAME:-вашего дистрибутива}"
        return 1
    fi
    return 0
}

install_deps() {
    [ "$SKIP_DEPS" = 1 ] && { warn "установка пакетов пропущена (--skip-deps)"; return; }
    if [ -z "$PKG" ]; then
        warn "неизвестный дистрибутив (${OS_NAME:-?}); поставьте вручную: python3, python3-gi, gtk3, appindicator, zenity/kdialog, curl, unzip"
        return
    fi
    step "Установка зависимостей ($PKG)"
    local pkgs=() extra=()
    case "$PKG" in
        apt)
            pkgs=(python3 python3-gi gir1.2-gtk-3.0 zenity libnotify-bin xdg-utils curl unzip tar ca-certificates kdialog python3-pyqt6)
            extra=(gir1.2-ayatanaappindicator3-0.1 gir1.2-appindicator3-0.1)
            ;;
        dnf)
            pkgs=(python3 python3-gobject gtk3 zenity libnotify xdg-utils curl unzip tar ca-certificates kdialog python3-pyqt6)
            extra=(libayatana-appindicator-gtk3 libappindicator-gtk3)
            ;;
        pacman)
            pkgs=(python python-gobject gtk3 zenity libnotify xdg-utils curl unzip tar ca-certificates kdialog python-pyqt6)
            extra=(libayatana-appindicator libappindicator-gtk3)
            ;;
        zypper)
            pkgs=(python3 python3-gobject gtk3 zenity libnotify-tools xdg-utils curl unzip tar ca-certificates kdialog python3-qt6)
            extra=(typelib-1_0-AyatanaAppIndicator3-0_1 typelib-1_0-AppIndicator3-0_1)
            ;;
    esac
    # В Plasma 6 работает нативный плазмоид, appindicator ему не нужен.
    if [ "$IS_PLASMA6" = 1 ]; then
        extra=()
    fi
    pkg_install "${pkgs[@]}" || true
    if [ "${#extra[@]}" -gt 0 ]; then
        local p
        for p in "${extra[@]}"; do
            pkg_install "$p" >/dev/null 2>&1 && break
        done
    fi
    ok "зависимости установлены (или уже были)"
}

# ---------- rclone ----------
install_rclone() {
    [ "$SKIP_RCLONE" = 1 ] && { warn "установка rclone пропущена (--skip-rclone)"; return; }
    if [ -x "$RCLONE_BIN" ]; then
        log "обновляю rclone: $("$RCLONE_BIN" version 2>/dev/null | head -1)"
    fi
    [ -n "$ARCH" ] || die "архитектура $(uname -m) не поддерживается автоустановкой rclone"
    step "Установка последней версии rclone"
    local url="https://downloads.rclone.org/rclone-current-linux-$ARCH.zip"
    local tmp; tmp="$(mktemp -d)"
    local downloaded=0
    if have curl; then
        curl -fsSL "$url" -o "$tmp/rclone.zip" && downloaded=1
    elif have wget; then
        wget -q "$url" -O "$tmp/rclone.zip" && downloaded=1
    fi
    if [ "$downloaded" != 1 ]; then
        rm -rf "$tmp"
        if [ -x "$RCLONE_BIN" ]; then
            warn "не удалось скачать новую версию — оставляю установленную"
            return
        fi
        if have rclone; then
            warn "не удалось скачать rclone — использую системный $(rclone version | head -1)"
            return
        fi
        die "не удалось скачать rclone с $url (проверьте интернет)"
    fi
    if have unzip; then
        unzip -q "$tmp/rclone.zip" -d "$tmp" || die "не удалось распаковать rclone"
    else
        python3 -m zipfile -e "$tmp/rclone.zip" "$tmp" || die "не удалось распаковать rclone (нет unzip)"
    fi
    local binary; binary="$(find "$tmp" -type f -name rclone | head -1)"
    [ -n "$binary" ] || die "в архиве rclone не найден бинарник"
    mkdir -p "$BIN_DIR"
    install -m 0755 "$binary" "$RCLONE_BIN" || die "не удалось установить rclone в $BIN_DIR"
    rm -rf "$tmp"
    ok "rclone: $("$RCLONE_BIN" version | head -1)"
}

# ---------- payload ----------
extract_payload() {
    if [ -n "$PAYLOAD_DIR" ]; then
        [ -f "$PAYLOAD_DIR/bin/yandex-rclone-sync" ] || die "в данных установщика нет скриптов"
        WORKDIR="$PAYLOAD_DIR"
        return 0
    fi
    step "Распаковка файлов программы"
    local line
    line="$(awk -v m="$MARKER" '$0 == m {print NR + 1; exit}' "$SELF")"
    [ -n "$line" ] || die "файл повреждён: не найдены встроенные данные"
    WORKDIR="$(mktemp -d)"
    trap 'rm -rf "$WORKDIR"' EXIT
    tail -n +"$line" "$SELF" | base64 -d | tar -xz -C "$WORKDIR" \
        || die "не удалось распаковать встроенные данные"
    [ -f "$WORKDIR/bin/yandex-rclone-sync" ] || die "в архиве нет скриптов"
    ok "данные распакованы"
}

# Останавливает работающие компоненты перед заменой файлов (только для реального HOME).
stop_running() {
    [ "$PREFIX" = "$HOME" ] || return 0
    if have systemctl; then
        systemctl --user stop yandex-rclone-sync.service 2>/dev/null || true
    fi
    pkill -f "yandex-rclone-tray" 2>/dev/null || true
    local i
    for i in $(seq 1 20); do
        pgrep -f "yandex-rclone-sync" >/dev/null 2>&1 || break
        sleep 1
    done
    return 0
}

install_files() {
    step "Установка файлов в $PREFIX"
    stop_running
    mkdir -p "$BIN_DIR" "$ICON_DIR" "$CONFIG_DIR" "$UNIT_DIR" "$AUTOSTART_DIR" "$BACKUP_DIR" \
             "$SERVICEMENU_STORE"
    local stamp; stamp="$(date +%Y%m%d-%H%M%S)"
    local backup="$BACKUP_DIR/install-$stamp"
    mkdir -p "$backup"
    local f
    for f in "$BIN_DIR"/yandex-rclone-sync "$BIN_DIR"/yandex-rclone-tray \
             "$BIN_DIR"/yandex-rclone-setup-oauth "$BIN_DIR"/yandex-rclone-setup-webdav \
             "$BIN_DIR"/yandex-rclone-link "$BIN_DIR"/yandex-rclone-menu \
             "$CONTROL_BIN" "$BIN_DIR/yandex_rclone_platform.py" \
             "$CONFIG_JSON" "$UNIT_FILE" "$AUTOSTART_FILE" \
             "$APP_DESKTOP_FILE" "$APP_ICON_FILE" "$INSTALLED_JSON" "$SERVICEMENU_FILE"; do
        [ -e "$f" ] && cp -a "$f" "$backup/" 2>/dev/null
    done
    [ -d "$PLASMOID_DIR" ] && cp -a "$PLASMOID_DIR" "$backup/" 2>/dev/null

    install -m 0755 "$WORKDIR/bin/yandex-rclone-sync"        "$BIN_DIR/yandex-rclone-sync"
    install -m 0755 "$WORKDIR/bin/yandex-rclone-tray"        "$BIN_DIR/yandex-rclone-tray"
    install -m 0755 "$WORKDIR/bin/yandex-rclone-setup-oauth" "$BIN_DIR/yandex-rclone-setup-oauth"
    install -m 0755 "$WORKDIR/bin/yandex-rclone-setup-webdav" "$BIN_DIR/yandex-rclone-setup-webdav"
    install -m 0755 "$WORKDIR/bin/yandex-rclone-control"     "$CONTROL_BIN"
    [ -f "$WORKDIR/bin/yandex-rclone-link" ] && \
        install -m 0755 "$WORKDIR/bin/yandex-rclone-link"    "$BIN_DIR/yandex-rclone-link"
    [ -f "$WORKDIR/bin/yandex-rclone-menu" ] && \
        install -m 0755 "$WORKDIR/bin/yandex-rclone-menu"    "$BIN_DIR/yandex-rclone-menu"
    [ -f "$WORKDIR/bin/yandex_rclone_platform.py" ] && \
        install -m 0644 "$WORKDIR/bin/yandex_rclone_platform.py" "$BIN_DIR/yandex_rclone_platform.py"
    install -m 0644 "$WORKDIR/share/icons/"*.svg "$ICON_DIR/"
    [ -f "$WORKDIR/doc/README.md" ] && install -m 0644 "$WORKDIR/doc/README.md" "$CONFIG_DIR/README.md"

    # Файл сервисного меню Dolphin (публичные ссылки). Control при включении
    # копирует его из store в kio/servicemenus.
    if [ -f "$WORKDIR/templates/yandex-rclone-link.desktop.in" ]; then
        sed -e "s|@PREFIX@|$PREFIX|g" \
            "$WORKDIR/templates/yandex-rclone-link.desktop.in" > "$SERVICEMENU_STORE/yandex-rclone-link.desktop"
        chmod 0755 "$SERVICEMENU_STORE/yandex-rclone-link.desktop" 2>/dev/null || true
    fi

    # Нативный плазмоид Plasma ставится рядом с остальными plasmoids.
    if [ -d "$WORKDIR/plasmoid" ]; then
        rm -rf "$PLASMOID_DIR"
        mkdir -p "$(dirname "$PLASMOID_DIR")"
        cp -a "$WORKDIR/plasmoid" "$PLASMOID_DIR"
        chmod 0755 "$PLASMOID_DIR/contents/tools/yandex-rclone-control" 2>/dev/null || true
        ok "плазмоид установлен: $PLASMOID_DIR"
    else
        warn "в архиве нет плазмоида — останется GTK-индикатор"
    fi

    PYTHON="$(command -v python3 || true)"
    [ -n "$PYTHON" ] || die "python3 не найден — установите его и повторите"

    # Пункт в меню приложений (KDE, GNOME и прочие, поддерживающие .desktop).
    mkdir -p "$APPLICATIONS_DIR" "$ICON_THEME_DIR"
    install -m 0644 "$WORKDIR/share/icons/yd-idle.svg" "$APP_ICON_FILE"
    sed -e "s|@PYTHON@|$PYTHON|g" -e "s|@PREFIX@|$PREFIX|g" \
        "$WORKDIR/templates/yandex-rclone.desktop.in" > "$APP_DESKTOP_FILE"
    chmod 0644 "$APP_DESKTOP_FILE"
    if have update-desktop-database; then
        update-desktop-database "$APPLICATIONS_DIR" >/dev/null 2>&1 || true
    fi
    for kbs in kbuildsycoca6 kbuildsycoca5; do
        if have "$kbs"; then "$kbs" --noincremental >/dev/null 2>&1 || true; break; fi
    done
    ok "пункт меню: «Яндекс.Диск» ($APP_DESKTOP_FILE)"

    sed -e "s|@PYTHON@|$PYTHON|g" \
        "$WORKDIR/templates/yandex-rclone-sync.service.in" > "$UNIT_FILE"
    chmod 0644 "$UNIT_FILE"

    if [ "$IS_PLASMA6" = 1 ]; then
        # В Plasma 6 индикатор — это плазмоид, отдельный GTK-трей не нужен.
        rm -f "$AUTOSTART_FILE"
        log "KDE Plasma 6: используется плазмоид, автозапуск GTK-трея отключён"
    else
        sed -e "s|@PYTHON@|$PYTHON|g" -e "s|@HOME@|$HOME|g" \
            "$WORKDIR/templates/yandex-rclone-tray.desktop.in" > "$AUTOSTART_FILE"
        chmod 0644 "$AUTOSTART_FILE"
    fi

    # Версия и сведения об установке — по ним мастер понимает, что предлагать.
    printf '%s\n' "$APP_VERSION" > "$SHARE_DIR/version"
    python3 - "$INSTALLED_JSON" "$APP_VERSION" "$PAYLOAD_SHA" "$PREFIX" <<'PY'
import datetime, json, os, sys
path, version, sha, prefix = sys.argv[1:5]
data = {
    "version": version,
    "installedAt": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
    "payloadSha256": sha,
    "prefix": prefix,
    "app": "yandex-rclone",
}
os.makedirs(os.path.dirname(path), exist_ok=True)
with open(path, "w", encoding="utf-8") as fh:
    json.dump(data, fh, ensure_ascii=False, indent=2)
    fh.write("\n")
PY
    chmod 0644 "$INSTALLED_JSON" 2>/dev/null || true
    ok "файлы установлены (резервная копия: $backup)"
}

# ---------- доступ к облаку ----------
rclone_exec() {
    if [ -x "$RCLONE_BIN" ]; then printf '%s' "$RCLONE_BIN"; else command -v rclone; fi
}

cloud_ready() {
    local bin; bin="$(rclone_exec)"
    [ -n "$bin" ] || return 1
    "$bin" --config "$RCLONE_CONF" lsf "$REMOTE:" --dirs-only --max-depth 1 >/dev/null 2>&1
}

oauth_setup() {
    local bin; bin="$(rclone_exec)"
    local cid="$CLIENT_ID" csecret="$CLIENT_SECRET"
    local builtin=0

    if [ -n "$cid" ] || [ -n "$csecret" ]; then
        [ -n "$cid" ] && [ -n "$csecret" ] \
            || die "--client-id и --client-secret указываются только вместе"
    else
        # По умолчанию — встроенное OAuth-приложение rclone: пользователю не нужно
        # регистрировать своё приложение на oauth.yandex.ru.
        builtin=1
        if [ "$BACKEND" != "none" ]; then
            ui_info "Авторизация Яндекс.Диска" "Откроется браузер — войдите в свой аккаунт
и разрешите доступ к Яндекс.Диску.

Логин и пароль вводятся только на сайте Яндекса; установщик их не видит.
Токен доступа сохранится локально в $RCLONE_CONF"
        fi
    fi

    step "Авторизация Яндекс.Диска"
    ui_info "Браузер" "Сейчас откроется браузер. Разрешите доступ к Яндекс.Диску и вернитесь в установщик."
    local out token
    if [ "$builtin" = 1 ]; then
        out="$(timeout 900 "$bin" --config "$RCLONE_CONF" authorize "$REMOTE" 2>&1)" || true
    else
        out="$(timeout 900 "$bin" --config "$RCLONE_CONF" authorize "$REMOTE" "$cid" "$csecret" 2>&1)" || true
    fi
    # rclone печатает токен JSON-строкой (иногда с префиксом) — разбираем надёжно.
    token="$(printf '%s\n' "$out" | python3 -c '
import json, sys
for line in sys.stdin:
    line = line.strip()
    start = line.find("{")
    if start < 0:
        continue
    try:
        data = json.loads(line[start:])
    except ValueError:
        continue
    if isinstance(data, dict) and data.get("access_token"):
        print(line[start:])
        break
')"
    if [ -z "$token" ]; then
        warn "не удалось получить токен"
        printf '%s\n' "$out" | tail -5 >&2
        return 1
    fi
    if [ "$builtin" = 1 ]; then
        "$bin" --config "$RCLONE_CONF" config create "$REMOTE" yandex \
            "token=$token" --non-interactive >/dev/null || return 1
    else
        "$bin" --config "$RCLONE_CONF" config create "$REMOTE" yandex \
            "client_id=$cid" "client_secret=$csecret" "token=$token" --non-interactive >/dev/null \
            || return 1
    fi
    chmod 600 "$RCLONE_CONF" 2>/dev/null || true
    cloud_ready
}

webdav_setup() {
    local bin; bin="$(rclone_exec)"
    local login password obscured
    ui_info "WebDAV" "Создайте пароль приложения для «Файлов»:
https://id.yandex.ru/security/app-passwords"
    if have xdg-open; then
        xdg-open "https://id.yandex.ru/security/app-passwords" >/dev/null 2>&1 &
    fi
    login="$(ui_input "WebDAV: логин" "Логин Яндекс ID:")" || return 1
    password="$(ui_password "WebDAV: пароль" "Пароль приложения")" || return 1
    [ -n "$login" ] && [ -n "$password" ] || return 1
    obscured="$("$bin" obscure "$password")" || return 1
    "$bin" --config "$RCLONE_CONF" config create "$REMOTE" webdav \
        "url=https://webdav.yandex.ru" "vendor=other" \
        "user=$login" "pass=$obscured" --non-interactive >/dev/null || return 1
    chmod 600 "$RCLONE_CONF" 2>/dev/null || true
    cloud_ready
}

setup_access() {
    if [ -n "$RCLONE_CONF_SRC" ]; then
        step "Используется готовый rclone.conf"
        [ -r "$RCLONE_CONF_SRC" ] || die "не читается $RCLONE_CONF_SRC"
        mkdir -p "$(dirname "$RCLONE_CONF")"
        install -m 0600 "$RCLONE_CONF_SRC" "$RCLONE_CONF"
        cloud_ready || die "rclone.conf не работает: нет доступа к облаку"
        ok "доступ к облаку проверен"
        return
    fi
    if [ "$SKIP_OAUTH" = 1 ]; then
        warn "настройка доступа пропущена (--skip-oauth)"
        return
    fi
    if cloud_ready; then
        ok "доступ к облаку уже настроен"
        return
    fi
    step "Подключение Яндекс.Диска"
    if oauth_setup; then
        ok "подключение через REST API (OAuth) готово"
        return
    fi
    warn "OAuth не удался, предлагаю резервный способ WebDAV"
    if [ "$BACKEND" != "none" ] && ui_yesno "Резервный доступ" "Попробовать WebDAV (пароль приложения)?"; then
        if webdav_setup; then
            ok "подключение через WebDAV готово"
            return
        fi
    fi
    die "не удалось настроить доступ к Яндекс.Диску"
}

# ---------- мастер ----------
ask_local_root() {
    if [ -n "$LOCAL_ROOT" ]; then
        printf '%s\n' "$LOCAL_ROOT"
        return
    fi
    if [ "$BACKEND" = "none" ]; then
        printf '%s\n' "$HOME/YandexDisk"
        return
    fi
    local default="$HOME/YandexDisk"
    ui_info "Локальная папка" "Выберите папку, в которой будет храниться копия Яндекс.Диска.
Если это отдельный диск, выберите каталог на нём."
    local chosen
    chosen="$(ui_dir "Локальная папка синхронизации" "$HOME")" || true
    [ -n "$chosen" ] || chosen="$default"
    printf '%s\n' "$chosen"
}

ask_mount_guard() {
    if [ -n "$MOUNT_GUARD" ]; then
        printf '%s\n' "$MOUNT_GUARD"
        return
    fi
    if [ "$BACKEND" = "none" ]; then
        printf '\n'
        return
    fi
    ui_info "Защита от немонтированного диска" "Если локальная папка лежит на отдельном диске, укажите точку монтирования (например /mnt/disk).
Тогда при загрузке демон не начнёт работу, пока диск не смонтирован.

Если папка на системном диске — оставьте поле пустым."
    ui_input "Точка монтирования" "Точка монтирования (пусто = не проверять):" ""
}

ask_interval() {
    if [ -n "$INTERVAL_MIN" ]; then
        printf '%s\n' "$INTERVAL_MIN"
        return
    fi
    if [ "$BACKEND" = "none" ]; then
        printf '10\n'
        return
    fi
    ui_choose_one "Интервал" "Как часто проверять изменения?" \
        "5 минут" "10 минут" "15 минут" "30 минут" "60 минут" \
        | grep -oE '^[0-9]+' || printf '10\n'
}

ask_conflict_policy() {
    if [ "$BACKEND" = "none" ]; then
        printf 'newer delete\n'
        return
    fi
    if ui_yesno "Конфликты" "Разрешать конфликты автоматически?
Побеждает более свежий файл, проигравший удаляется (в облаке — в корзину).
Так в папках не остаётся дубликатов.

«Нет» — конфликты не разрешать, копии сохранятся рядом."; then
        printf 'newer delete\n'
    else
        printf 'none num\n'
    fi
}

ask_folders() {
    local bin; bin="$(rclone_exec)"
    local all=()
    mapfile -t all < <("$bin" --config "$RCLONE_CONF" lsf "$REMOTE:" --dirs-only --recursive --max-depth 6 \
        --exclude "**/node_modules/**" --exclude "**/.venv*/**" --exclude "**/venv/**" \
        --exclude "**/tmp-tcc/**" --exclude "**/target/**" \
        --exclude "**/__pycache__/**" --exclude "**/dist/**" --exclude "**/build/**" \
        --exclude "**/_toolchain/**" --exclude "**/.deps/**" \
        2>/dev/null | sed 's:/$::' | sed '/^$/d')
    if [ "${#all[@]}" -eq 0 ]; then
        warn "в облаке не найдено папок"
        return 1
    fi
    if [ -n "$FOLDERS_CSV" ]; then
        if [ "$FOLDERS_CSV" = "all" ]; then
            printf '%s\n' "${all[@]}"
            return
        fi
        printf '%s\n' "$FOLDERS_CSV" | tr ',' '\n' | sed 's/^ *//;s/ *$//' | sed '/^$/d'
        return
    fi
    if [ "$BACKEND" = "none" ]; then
        printf '%s\n' "${all[@]}"
        return
    fi
    local listfile; listfile="$(mktemp)"
    local name
    for name in "${all[@]}"; do printf 'ON\t%s\n' "$name" >> "$listfile"; done
    ui_choose_many "Папки синхронизации" "Отметьте папки облака, которые синхронизировать:" "$listfile"
    rm -f "$listfile"
}

write_config() {
    local local_root="$1" mount_guard="$2" interval_sec="$3" folders="$4" resolve="$5" loser="$6"
    step "Запись настроек"
    mkdir -p "$CONFIG_DIR"
    if [ -f "$CONFIG_JSON" ]; then
        cp -a "$CONFIG_JSON" "$CONFIG_JSON.bak-$(date +%Y%m%d-%H%M%S)"
    fi
    python3 - "$CONFIG_JSON" "$local_root" "$mount_guard" "$interval_sec" "$folders" "$resolve" "$loser" <<'PY'
import json, os, sys

path, root, mount, interval, folders, resolve, loser = sys.argv[1:8]

folder_list = [f.strip().strip("/") for f in folders.splitlines() if f.strip()]
normalized = []
for item in sorted(set(folder_list), key=lambda value: value.count("/")):
    if not any(item == parent or item.startswith(parent + "/") for parent in normalized):
        normalized.append(item)

defaults = {
    "remote": "yandex",
    "remoteRoot": "",
    "localRoot": root,
    "requireMount": mount,
    "folders": normalized,
    "intervalSeconds": int(interval),
    "bwlimit": "",
    "conflictResolve": resolve,
    "conflictLoser": loser,
    "conflictSuffix": "conflict",
    "maxDelete": 50,
    "maxDeleteSize": "1G",
    "maxLock": "2m",
    "transfers": 6,
    "checkers": 16,
    "tpslimit": 8,
    "modifyWindow": "2s",
    "trackRenames": True,
    "createEmptyDirs": True,
    "deleteEmptyFolders": False,
    "skipAfterFailures": 3,
    "excludes": [
        "~$*", ".~lock.*", "*.tmp", ".goutputstream-*", ".DS_Store", "desktop.ini",
        "**/node_modules/**", "**/.deps/**", "**/.deps-macos/**", "**/__pycache__/**",
        "**/*.pyc", "**/.venv*/**", "**/venv/**", "**/tmp-tcc/**", "**/target/**",
        "**/dist/**", "**/build/**", "**/_toolchain/**", "**/.pnpm-store/**",
    ],
    "notify": {"done": True, "errors": True, "conflicts": True},
}

cfg = dict(defaults)
if os.path.exists(path):
    try:
        with open(path, encoding="utf-8") as fh:
            old = json.load(fh)
        if isinstance(old, dict):
            cfg.update(old)
    except (OSError, ValueError):
        pass

cfg.update({
    "localRoot": root,
    "requireMount": mount,
    "folders": normalized,
    "intervalSeconds": int(interval),
    "conflictResolve": resolve,
    "conflictLoser": loser,
})

with open(path, "w", encoding="utf-8") as fh:
    json.dump(cfg, fh, ensure_ascii=False, indent=2)
    fh.write("\n")
print("папки:", ", ".join(cfg["folders"]), file=sys.stderr)
print("интервал:", cfg["intervalSeconds"], "с; конфликты:", cfg["conflictResolve"], "/", cfg["conflictLoser"], file=sys.stderr)
PY
    chmod 600 "$CONFIG_JSON" 2>/dev/null || true
    ok "настройки записаны: $CONFIG_JSON"
}

# ---------- служба ----------
enable_services() {
    [ "$SKIP_SERVICE" = 1 ] && { warn "служба и автозапуск не включены (--skip-service)"; return; }
    if [ "$PREFIX" != "$HOME" ]; then
        warn "нестандартный prefix: служба systemd не включается"
        return
    fi
    step "Включение службы и автозапуска"
    if have systemctl; then
        systemctl --user daemon-reload 2>/dev/null || true
        # enable + перезапуск (если уже работала — подхватит новые версии скриптов).
        if [ "${AUTOSTART:-on}" = "off" ]; then
            systemctl --user disable yandex-rclone-sync.service 2>/dev/null || true
            log "автозапуск при входе отключён (служба запущена вручную)"
        else
            systemctl --user enable yandex-rclone-sync.service 2>/dev/null || true
        fi
        systemctl --user try-restart yandex-rclone-sync.service 2>/dev/null || true
        systemctl --user start yandex-rclone-sync.service 2>/dev/null \
            && ok "служба запущена" \
            || warn "не удалось включить службу (проверьте systemctl --user status yandex-rclone-sync)"
    else
        warn "systemctl не найден — запускайте ~/.local/bin/yandex-rclone-sync вручную"
    fi
    if have loginctl; then
        loginctl enable-linger "$(id -un)" 2>/dev/null \
            && ok "работа без входа в систему включена" \
            || warn "linger не включён (не критично)"
    fi

    # Пункт «Яндекс.Диск» в контекстном меню Dolphin (публичные ссылки).
    if [ -n "$DOLPHIN" ] && [ -x "$CONTROL_BIN" ]; then
        "$PYTHON" "$CONTROL_BIN" link-menu "$DOLPHIN" >/dev/null 2>&1 \
            && { [ "$DOLPHIN" = "on" ] && ok "пункт Dolphin включён" || log "пункт Dolphin выключен"; } \
            || warn "не удалось настроить пункт Dolphin"
    fi
    if [ "$DESKTOP_SHORTCUT" = 1 ]; then
        install_desktop_shortcut && ok "ярлык на рабочем столе создан" || true
    fi

    if [ "$IS_PLASMA6" = 1 ]; then
        # На Plasma 6 отдельный GTK-трей не нужен: если он остался от старой версии — гасим.
        pkill -f "yandex-rclone-tray" 2>/dev/null || true
        local want_panel="${PANEL_WIDGET:-}"
        [ -z "$want_panel" ] && [ "${ADD_TO_PANEL:-0}" = 1 ] && want_panel="on"
        if [ "$want_panel" = "on" ] && [ -x "$CONTROL_BIN" ] \
           && [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
            "$PYTHON" "$CONTROL_BIN" add-to-panel >/dev/null 2>&1 \
                && { PANEL_ADDED=1; ok "виджет добавлен в панель Plasma"; } \
                || warn "добавьте виджет «Яндекс.Диск» в панель вручную (правый клик по панели → Добавить виджеты)"
        elif [ "$want_panel" = "off" ]; then
            log "виджет в панель не добавляется (по выбору пользователя)"
        else
            log "виджет «Яндекс.Диск» можно добавить в панель: правый клик по панели → Добавить виджеты"
        fi
    elif [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] && [ -x "$BIN_DIR/yandex-rclone-tray" ]; then
        pkill -f "yandex-rclone-tray" 2>/dev/null || true
        sleep 1
        setsid nohup "$PYTHON" "$BIN_DIR/yandex-rclone-tray" >/dev/null 2>&1 < /dev/null &
        ok "индикатор запущен"
    fi
}

# Ярлык на рабочем столе (KDE/GNOME): открывает окно настроек.
install_desktop_shortcut() {
    local dir=""
    if have xdg-user-dir; then
        dir="$(xdg-user-dir DESKTOP 2>/dev/null || true)"
    fi
    [ -n "$dir" ] && [ "$dir" != "$HOME" ] || dir="$HOME/Desktop"
    [ -d "$dir" ] || mkdir -p "$dir" 2>/dev/null || return 1
    local f="$dir/yandex-rclone.desktop"
    sed -e "s|@PYTHON@|$PYTHON|g" -e "s|@PREFIX@|$PREFIX|g" \
        "$WORKDIR/templates/yandex-rclone.desktop.in" > "$f" || return 1
    chmod 0755 "$f"
    # KDE просит отметить ярлык как доверенный; без этого он просто не запустится
    # двойным щелчком, но останется на месте.
    if have gio; then
        gio set "$f" metadata::trusted true >/dev/null 2>&1 || true
    fi
    return 0
}

# ---------- удаление ----------
do_uninstall() {
    step "Удаление программы"
    if [ "$PREFIX" = "$HOME" ] && have systemctl; then
        systemctl --user disable --now yandex-rclone-sync.service 2>/dev/null || true
    fi
    if [ "$PREFIX" = "$HOME" ]; then
        pkill -f "yandex-rclone-tray" 2>/dev/null || true
    fi
    if [ "$PREFIX" = "$HOME" ] && [ "$IS_PLASMA6" = 1 ] \
       && [ -x "$CONTROL_BIN" ] && [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
        python3 "$CONTROL_BIN" remove-from-panel >/dev/null 2>&1 || true
    fi
    local shortcut=""
    shortcut="$(desktop_shortcut_path 2>/dev/null || true)"
    rm -f "$UNIT_FILE" "$AUTOSTART_FILE" \
          "$BIN_DIR/yandex-rclone-sync" "$BIN_DIR/yandex-rclone-tray" \
          "$BIN_DIR/yandex-rclone-setup-oauth" "$BIN_DIR/yandex-rclone-setup-webdav" \
          "$BIN_DIR/yandex-rclone-link" "$BIN_DIR/yandex-rclone-menu" \
          "$CONTROL_BIN" "$BIN_DIR/yandex_rclone_platform.py" \
          "$APP_DESKTOP_FILE" "$APP_ICON_FILE" \
          "$SERVICEMENU_FILE" "$SERVICEMENU_STORE/yandex-rclone-link.desktop" \
          "$INSTALLED_JSON" "$SHARE_DIR/version"
    [ -n "$shortcut" ] && rm -f "$shortcut"
    rm -rf "$PLASMOID_DIR"
    if have update-desktop-database; then
        update-desktop-database "$APPLICATIONS_DIR" >/dev/null 2>&1 || true
    fi
    for kbs in kbuildsycoca6 kbuildsycoca5; do
        if have "$kbs"; then "$kbs" --noincremental >/dev/null 2>&1 || true; break; fi
    done
    if [ "$PREFIX" = "$HOME" ] && have systemctl; then systemctl --user daemon-reload 2>/dev/null || true; fi
    local purge="$PURGE_DATA" keep="$KEEP_DATA"
    if [ "$purge" = 0 ] && [ "$keep" = 0 ] && [ "$NONINTERACTIVE" = 0 ] \
       && [ "${BACKEND:-none}" != "none" ] \
       && ui_yesno "Удаление" "Удалить настройки, историю синхронизации и локальные копии?
Локальные копии: ${LOCAL_ROOT:-не выбраны}"; then
        purge=1
    fi
    if [ "$purge" = 1 ]; then
        rm -rf "$CONFIG_DIR" "$STATE_DIR" "$ICON_DIR" "$SHARE_DIR"
        [ -n "${LOCAL_ROOT:-}" ] && [ -d "$LOCAL_ROOT" ] && rm -rf "$LOCAL_ROOT"
        ok "настройки, история и локальные копии удалены"
    else
        rm -rf "$ICON_DIR"
        log "настройки и данные сохранены: $CONFIG_DIR, $STATE_DIR"
    fi
    ok "программа удалена (rclone не удалялся)"
}

desktop_shortcut_path() {
    local dir=""
    if have xdg-user-dir; then
        dir="$(xdg-user-dir DESKTOP 2>/dev/null || true)"
    fi
    [ -n "$dir" ] && [ "$dir" != "$HOME" ] || dir="$HOME/Desktop"
    printf '%s/yandex-rclone.desktop\n' "$dir"
}

# ---------- итог ----------
summary() {
    local folders="$1"
    printf '\n%sУстановка завершена.%s\n' "$C_GREEN" "$C_OFF"
    cat <<EOF

  Локальная папка : $LOCAL_ROOT
  Папки облака    : $(printf '%s' "$folders" | tr '\n' ' ')
  Интервал        : ${INTERVAL_MIN:-10} мин
  Настройки       : $CONFIG_JSON
  Журнал          : $STATE_DIR/logs/sync.log

  Проверить:  systemctl --user status yandex-rclone-sync
  Статус:     cat $STATE_DIR/status.json
  Меню:       «Яндекс.Диск» — настройки и управление
EOF
    if [ "$IS_PLASMA6" = 1 ]; then
        if [ "${PANEL_ADDED:-0}" = 1 ]; then
            cat <<EOF

  Виджет KDE: «Яндекс.Диск» добавлен в панель.
EOF
        else
            cat <<EOF

  Виджет KDE: добавьте в панель вручную
              (правый клик по панели → «Добавить виджеты» → «Яндекс.Диск»).
EOF
        fi
    else
        cat <<EOF

  Индикатор в трее запустится при входе в систему.
EOF
    fi
}

# ---------- этапы для Qt-мастера ----------
stage_check() {
    python3 - "$PREFIX" "$HOME" "$CONFIG_JSON" "$INSTALLED_JSON" "$RCLONE_BIN" "$RCLONE_CONF" \
             "$OS_NAME" "$PKG" "$ARCH" "$IS_KDE" "$IS_PLASMA6" "$SERVICE_NAME" "$STAGE" <<'PY'
import json, os, shutil, socket, subprocess, sys

(prefix, home, config_path, installed_path, rclone_bin, rclone_conf,
 os_name, pkg, arch, is_kde, is_plasma6, service, stage) = sys.argv[1:14]

def which(name):
    return shutil.which(name)

def out(cmd, timeout=10):
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
        return (r.stdout or r.stderr or "").strip()
    except Exception:
        return ""

def pkg_installed(name):
    if pkg == "apt":
        r = subprocess.run(["dpkg", "-s", name], capture_output=True, text=True)
        return r.returncode == 0
    if pkg == "dnf":
        r = subprocess.run(["rpm", "-q", name], capture_output=True, text=True)
        return r.returncode == 0
    if pkg == "pacman":
        r = subprocess.run(["pacman", "-Q", name], capture_output=True, text=True)
        return r.returncode == 0
    if pkg == "zypper":
        r = subprocess.run(["rpm", "-q", name], capture_output=True, text=True)
        return r.returncode == 0
    return False

def net_ok(host, port=443):
    try:
        with socket.create_connection((host, port), timeout=3):
            return True
    except OSError:
        return False

items = []
def item(ident, title, ok, detail="", required=True, hint=""):
    items.append({"id": ident, "title": title, "ok": bool(ok),
                  "detail": detail, "required": required, "hint": hint})

pyqt6 = False
for mod in ("PyQt6", "PyQt5"):
    try:
        __import__(mod)
        pyqt6 = mod
        break
    except Exception:
        pass
item("qt", "Qt-интерфейс (PyQt6)", pyqt6, pyqt6 or "не найден",
     hint="python3-pyqt6")

rclone = os.path.join(prefix, ".local", "bin", "rclone")
if not os.path.exists(rclone):
    rclone = which("rclone") or ""
rver = out([rclone, "version"]) if rclone else ""
rver = rver.splitlines()[0] if rver else ""
item("rclone", "rclone", bool(rclone), rver or "не найден",
     hint="скачивается автоматически с rclone.org")

for ident, title, binary, required, hint in [
    ("curl", "curl или wget", "curl", True, "curl"),
    ("unzip", "unzip (или python zipfile)", "unzip", False, "unzip"),
    ("tar", "tar", "tar", True, "tar"),
    ("systemd", "systemd (systemctl --user)", "systemctl", True, "systemd"),
    ("notify", "Уведомления (notify-send)", "notify-send", False, "libnotify-bin"),
    ("xdg", "Открытие ссылок (xdg-open)", "xdg-open", False, "xdg-utils"),
    ("kdialog", "kdialog (диалоги KDE)", "kdialog", False, "kdialog"),
]:
    ok = bool(which(binary))
    if ident == "curl":
        ok = bool(which("curl") or which("wget"))
        binary = "curl" if which("curl") else ("wget" if which("wget") else "curl")
    detail = binary if ok else "не найден"
    if ident == "unzip" and not ok:
        try:
            import zipfile  # noqa: F401
            ok, detail = True, "python zipfile"
        except Exception:
            pass
    item(ident, title, ok, detail, required, hint)

if str(is_plasma6) == "1":
    item("plasma", "KDE Plasma 6 (виджет)", bool(which("plasmashell") or which("kpackagetool6")),
         "Plasma 6" if which("plasmashell") else "не обнаружен", False,
         "plasma-workspace")
    item("kbuildsycoca", "Сервисное меню Dolphin", bool(which("kbuildsycoca6") or which("kbuildsycoca5")),
         "kbuildsycoca6" if which("kbuildsycoca6") else "не найден", False, "kservice")
else:
    try:
        import gi  # noqa: F401
        gi_ok = True
    except Exception:
        gi_ok = False
    item("gtk", "GTK-трей (python3-gi)", gi_ok, "python3-gi" if gi_ok else "не найден",
         False, "python3-gi gir1.2-gtk-3.0")

rst = net_ok("downloads.rclone.org")
item("net-rclone", "Доступ к rclone.org", rst, "OK" if rst else "нет соединения",
     hint="проверьте интернет")
yandex = net_ok("cloud-api.yandex.net")
item("net-yandex", "Доступ к API Яндекса", yandex, "OK" if yandex else "нет соединения",
     hint="проверьте интернет/блокировки")

bin_path = os.path.join(prefix, ".local", "bin")
path_ok = bin_path in os.environ.get("PATH", "").split(":")
item("path", "~/.local/bin в PATH", path_ok, "OK" if path_ok else "не добавлен",
     False, "добавьте в ~/.profile")

conflicts = []
if which("pgrep"):
    if subprocess.run(["pgrep", "-x", "yandex-disk"], capture_output=True).returncode == 0:
        conflicts.append("запущен официальный клиент yandex-disk")
    mp = out(["pgrep", "-af", "rclone.*mount.*yandex"])
    if mp:
        conflicts.append("есть монтирование Яндекс.Диска через rclone")
item("conflicts", "Нет конфликтующих программ", not conflicts,
     "; ".join(conflicts) if conflicts else "конфликтов нет", False,
     "закройте официальный клиент или монтирование")

installed = None
try:
    with open(installed_path, encoding="utf-8") as fh:
        installed = json.load(fh)
except Exception:
    if os.path.exists(os.path.join(prefix, ".local", "bin", "yandex-rclone-sync")):
        installed = {"version": "earlier", "installedAt": "", "legacy": True}

cfg = {}
try:
    with open(config_path, encoding="utf-8") as fh:
        cfg = json.load(fh)
except Exception:
    pass

service_state = ""
if os.path.abspath(prefix) == os.path.abspath(home) and which("systemctl"):
    service_state = out(["systemctl", "--user", "is-active", service]) or "inactive"

free = None
try:
    probe = cfg.get("localRoot") or home
    free = shutil.disk_usage(probe).free
except Exception:
    try:
        free = shutil.disk_usage(home).free
    except Exception:
        pass
item("disk", "Свободное место", (free or 0) > 2 * 1024**3,
     f"{round((free or 0)/2**30,1)} ГБ свободно", True, "освободите место")

required = [i for i in items if i["required"]]
result = {
    "os": os_name,
    "pkg": pkg,
    "arch": arch,
    "kde": str(is_kde) == "1",
    "plasma6": str(is_plasma6) == "1",
    "prefix": prefix,
    "installed": installed,
    "config": {
        "localRoot": cfg.get("localRoot", ""),
        "folders": cfg.get("folders", []),
        "intervalSeconds": cfg.get("intervalSeconds", 600),
        "conflictResolve": cfg.get("conflictResolve", "none"),
        "integration": cfg.get("integration", {}),
    },
    "access": bool(cfg.get("folders")) and bool(rclone_conf and os.path.exists(rclone_conf)),
    "service": service_state,
    "deps": items,
    "deps_ok": all(i["ok"] for i in required),
    "free": free,
}
print(json.dumps(result, ensure_ascii=False))
PY
}

stage_deps() {
    install_deps
    install_rclone
    printf '{"event":"done","ok":true}\n'
}

stage_access() {
    cloud_ready || die "нет доступа к облаку — подключите аккаунт заново"
    printf '{"event":"done","ok":true}\n'
}

stage_oauth() {
    BACKEND="none"
    if [ "$OAUTH_MODE" = "custom" ]; then
        [ -n "$CLIENT_ID" ] && [ -n "$CLIENT_SECRET" ] \
            || die "для своего OAuth-приложения нужны Client ID и Client Secret"
    else
        CLIENT_ID=""; CLIENT_SECRET=""
    fi
    printf '{"event":"oauth-wait","text":%s}\n' "$(json_str "Откройте браузер и разрешите доступ")"
    if oauth_setup; then
        printf '{"event":"done","ok":true}\n'
    else
        die "не удалось подключиться к Яндекс.Диску"
    fi
}

stage_webdav() {
    local bin login password obscured
    bin="$(rclone_exec)"
    [ -n "$bin" ] || die "rclone не найден"
    login="${YD_WEBDAV_LOGIN:-}"
    password="${YD_WEBDAV_PASSWORD:-}"
    [ -n "$login" ] && [ -n "$password" ] || die "не переданы логин и пароль приложения"
    obscured="$("$bin" obscure "$password")" || die "не удалось зашифровать пароль"
    mkdir -p "$(dirname "$RCLONE_CONF")"
    "$bin" --config "$RCLONE_CONF" config create "$REMOTE" webdav \
        "url=https://webdav.yandex.ru" "vendor=other" \
        "user=$login" "pass=$obscured" --non-interactive >/dev/null \
        || die "не удалось сохранить настройки WebDAV"
    chmod 600 "$RCLONE_CONF" 2>/dev/null || true
    cloud_ready || die "WebDAV не отвечает — проверьте логин и пароль приложения"
    printf '{"event":"done","ok":true}\n'
}

stage_folders() {
    local bin
    bin="$(rclone_exec)"
    [ -n "$bin" ] || die "rclone не найден"
    cloud_ready || die "нет доступа к облаку — сначала подключите аккаунт"
    "$bin" --config "$RCLONE_CONF" lsf "$REMOTE:" --dirs-only --recursive --max-depth 6 \
        --exclude "**/node_modules/**" --exclude "**/.venv*/**" --exclude "**/venv/**" \
        --exclude "**/tmp-tcc/**" --exclude "**/target/**" \
        --exclude "**/__pycache__/**" --exclude "**/dist/**" --exclude "**/build/**" \
        --exclude "**/_toolchain/**" --exclude "**/.deps/**" \
        2>/dev/null | sed 's:/$::' | sed '/^$/d' \
        | python3 -c '
import json, sys
items = [line.rstrip("\n") for line in sys.stdin if line.strip()]
print(json.dumps({"event": "folders", "items": items}, ensure_ascii=False))
'
}

stage_install() {
    [ -n "$LOCAL_ROOT" ] || die "не выбрана локальная папка"
    case "$LOCAL_ROOT" in
        "~"/*) LOCAL_ROOT="$HOME/${LOCAL_ROOT#\~/}" ;;
    esac
    mkdir -p "$LOCAL_ROOT" || die "не удалось создать $LOCAL_ROOT"
    LOCAL_ROOT="$(cd "$LOCAL_ROOT" && pwd)"

    local folders
    if [ -n "$FOLDERS_FILE" ]; then
        [ -r "$FOLDERS_FILE" ] || die "не читается список папок"
        folders="$(cat "$FOLDERS_FILE")"
    else
        folders="$(printf '%s' "$FOLDERS_CSV" | tr ',' '\n')"
    fi
    folders="$(printf '%s\n' "$folders" | sed 's/^ *//;s/ *$//' | sed '/^$/d')"
    [ -n "$folders" ] || die "не выбраны папки для синхронизации"

    extract_payload

    # Доступ: либо готовый rclone.conf, либо уже выполненные этапы oauth/webdav.
    if [ -n "$RCLONE_CONF_SRC" ]; then
        mkdir -p "$(dirname "$RCLONE_CONF")"
        install -m 0600 "$RCLONE_CONF_SRC" "$RCLONE_CONF"
    fi
    if [ "$SKIP_OAUTH" != 1 ]; then
        cloud_ready || die "доступ к Яндекс.Диску не настроен"
    fi

    install_files

    local interval_min="${INTERVAL_MIN:-10}"
    case "$interval_min" in ''|*[!0-9]*) interval_min=10 ;; esac
    local resolve="none" loser="pathname"
    case "$CONFLICT" in
        ""|none) resolve="none"; loser="pathname" ;;
        newer) resolve="newer"; loser="pathname" ;;
        *) warn "неизвестная политика конфликтов: $CONFLICT — использую newer" ;;
    esac

    local old_root=""
    old_root="$(python3 - "$CONFIG_JSON" <<'PY' 2>/dev/null || true
import json, sys
try:
    print(json.load(open(sys.argv[1], encoding="utf-8")).get("localRoot", ""))
except Exception:
    pass
PY
)"
    if [ "$CLEAN_CONFIG" = 1 ]; then
        rm -f "$CONFIG_JSON"
        rm -rf "${STATE_DIR:?}/bisync" "${STATE_DIR:?}/first-run" 2>/dev/null || true
        log "чистая установка: старые настройки синхронизации удалены"
    fi

    write_config "$LOCAL_ROOT" "$MOUNT_GUARD" "$((interval_min * 60))" "$folders" "$resolve" "$loser"

    # Сохраняем выбранную интеграцию, чтобы при обновлении подставить её снова.
    python3 - "$CONFIG_JSON" "$AUTOSTART" "$PANEL_WIDGET" "$DOLPHIN" "$DESKTOP_SHORTCUT" <<'PY'
import json, sys
path, autostart, panel, dolphin, shortcut = sys.argv[1:6]
with open(path, encoding="utf-8") as fh:
    cfg = json.load(fh)
cfg["integration"] = {
    "autostart": autostart or "on",
    "panelWidget": panel or "on",
    "dolphin": dolphin or "on",
    "desktopShortcut": bool(int(shortcut or 0)),
}
with open(path, "w", encoding="utf-8") as fh:
    json.dump(cfg, fh, ensure_ascii=False, indent=2)
    fh.write("\n")
PY

    if [ -n "$old_root" ] && [ "$old_root" != "$LOCAL_ROOT" ]; then
        rm -rf "${STATE_DIR:?}/bisync"/* "${STATE_DIR:?}/first-run"/* 2>/dev/null || true
        log "локальная папка изменилась — состояние bisync сброшено"
    fi
    if [ -f "$CONFIG_DIR/README.md" ]; then
        sed -i "s|/Files/YandexDiskRclone|$LOCAL_ROOT|g" "$CONFIG_DIR/README.md" 2>/dev/null || true
    fi

    enable_services
    printf '{"event":"done","ok":true,"localRoot":%s,"folders":%s,"panelAdded":%s}\n' \
        "$(json_str "$LOCAL_ROOT")" "$(python3 -c 'import json,sys;print(json.dumps([x for x in sys.stdin.read().splitlines() if x.strip()],ensure_ascii=False))' <<<"$folders")" \
        "$([ "${PANEL_ADDED:-0}" = 1 ] && echo true || echo false)"
}

stage_uninstall() {
    [ -f "$CONFIG_JSON" ] && LOCAL_ROOT="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["localRoot"])' "$CONFIG_JSON" 2>/dev/null || true)"
    do_uninstall
    printf '{"event":"done","ok":true}\n'
}

run_stage() {
    case "$STAGE" in
        check)     stage_check ;;
        access)    stage_access ;;
        deps)      stage_deps ;;
        oauth)     stage_oauth ;;
        webdav)    stage_webdav ;;
        folders)   stage_folders ;;
        install)   stage_install ;;
        uninstall) stage_uninstall ;;
        *)         die "неизвестный этап: $STAGE" ;;
    esac
}

# ---------- main ----------
main() {
    log "$APP — установщик"
    if [ "$(id -u)" -eq 0 ] && [ -z "${YANDEX_RCLONE_ALLOW_ROOT:-}" ]; then
        die "Запустите установщик от обычного пользователя, без sudo.
Программа ставится в домашний каталог (сейчас HOME=$HOME).
sudo понадобится только для пакетов — установщик вызовет его сам."
    fi
    detect_platform

    if [ -n "$STAGE" ]; then
        run_stage
        exit 0
    fi

    detect_backend
    log "Система: ${OS_NAME:-неизвестно}; пакеты: ${PKG:-вручную}; архитектура: ${ARCH:-$(uname -m)}; диалоги: $BACKEND"

    if [ "$DO_UNINSTALL" = 1 ]; then
        # shellcheck disable=SC1090
        [ -f "$CONFIG_JSON" ] && LOCAL_ROOT="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["localRoot"])' "$CONFIG_JSON" 2>/dev/null || true)"
        do_uninstall
        exit 0
    fi

    if [ "$NONINTERACTIVE" = 1 ]; then
        [ -n "$LOCAL_ROOT" ] || die "для --non-interactive нужен --local-root"
        [ -n "$FOLDERS_CSV" ] || die "для --non-interactive нужен --folders"
    fi

    if [ "$BACKEND" != "none" ]; then
        ui_info "Добро пожаловать" "Установщик настроит двустороннюю синхронизацию выбранных папок Яндекс.Диска через rclone.

Будут установлены: rclone (последняя версия), демон синхронизации и индикатор.
В KDE Plasma это нативный виджет панели, в других средах — значок в трее.

Понадобится доступ к аккаунту Яндекс.Диска."
    fi

    install_deps
    detect_backend
    install_rclone
    extract_payload
    install_files

    # На Plasma 6 виджет сразу ставится в панель — без вопросов.
    if [ "$IS_PLASMA6" = 1 ] && [ -x "$CONTROL_BIN" ] \
       && [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
        ADD_TO_PANEL=1
    fi

    setup_access

    LOCAL_ROOT="$(ask_local_root | head -1)"
    [ -n "$LOCAL_ROOT" ] || die "не выбрана локальная папка"
    case "$LOCAL_ROOT" in
        "~"/*) LOCAL_ROOT="$HOME/${LOCAL_ROOT#\~/}" ;;
    esac
    mkdir -p "$LOCAL_ROOT" || die "не удалось создать $LOCAL_ROOT"
    LOCAL_ROOT="$(cd "$LOCAL_ROOT" && pwd)"

    MOUNT_GUARD="$(ask_mount_guard | head -1)"
    if [ -n "$MOUNT_GUARD" ] && ! mountpoint -q "$MOUNT_GUARD" 2>/dev/null; then
        warn "сейчас $MOUNT_GUARD не смонтирован — демон будет ждать монтирования"
    fi

    local folders
    folders="$(ask_folders)" || die "не выбраны папки для синхронизации"
    [ -n "$folders" ] || die "не выбраны папки для синхронизации"

    local old_root=""
    old_root="$(python3 - "$CONFIG_JSON" <<'PY' 2>/dev/null || true
import json, sys
try:
    print(json.load(open(sys.argv[1], encoding="utf-8")).get("localRoot", ""))
except Exception:
    pass
PY
)"

    local interval_min policy resolve loser
    interval_min="$(ask_interval | head -1)"
    case "$interval_min" in ''|*[!0-9]*) interval_min=10 ;; esac
    INTERVAL_MIN="$interval_min"
    policy="$(ask_conflict_policy | head -1)"
    resolve="${policy%% *}"
    loser="${policy##* }"

    write_config "$LOCAL_ROOT" "$MOUNT_GUARD" "$((interval_min * 60))" "$folders" "$resolve" "$loser"

    if [ -n "$old_root" ] && [ "$old_root" != "$LOCAL_ROOT" ]; then
        rm -rf "${STATE_DIR:?}/bisync"/* "${STATE_DIR:?}/first-run"/* 2>/dev/null || true
        log "локальная папка изменилась — состояние bisync сброшено"
    fi
    if [ -f "$CONFIG_DIR/README.md" ]; then
        sed -i "s|/Files/YandexDiskRclone|$LOCAL_ROOT|g" "$CONFIG_DIR/README.md" 2>/dev/null || true
    fi

    enable_services
    summary "$folders"
}

main "$@"
exit 0
