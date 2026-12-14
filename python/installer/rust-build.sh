#!/usr/bin/env bash
# rust-build.sh — общая сборка Rust-части yandex-rclone для сборочных скриптов.
#
# Это вспомогательный слой, а не замена Python-сборке. Он вызывается только
# когда Rust-вариант запрошен явно:
#   scripts/build-linux.sh --rust [OUT]
#   scripts/build-mac.sh --rust [OUT]
#   scripts/build-windows.ps1 -Rust
#
# Можно подключать через `. python/installer/rust-build.sh` — тогда доступны функции
# rust_available / rust_build_release / rust_stage_payload.
#
# CLI:
#   rust-build.sh available
#   rust-build.sh build [linux|mac|windows]
#   rust-build.sh stage DIR [linux|mac|windows]
#   rust-build.sh run [OUT]          # Linux .run целиком
set -o pipefail

rust_project_root() {
    local here
    here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
    # python/installer -> корень монорепозитория
    (cd "$here/../.." && pwd)
}

rust_platform() {
    case "$(uname -s 2>/dev/null || echo Linux)" in
        Darwin)              printf 'mac\n' ;;
        MINGW*|MSYS*|CYGWIN*) printf 'windows\n' ;;
        *)                   printf 'linux\n' ;;
    esac
}

rust_cargo_bin() {
    if [ -n "${CARGO:-}" ] && [ -x "${CARGO}" ]; then
        printf '%s\n' "${CARGO}"
        return 0
    fi
    if command -v cargo >/dev/null 2>&1; then
        command -v cargo
        return 0
    fi
    if [ -x "${HOME:-/root}/.cargo/bin/cargo" ]; then
        printf '%s\n' "${HOME:-/root}/.cargo/bin/cargo"
        return 0
    fi
    return 1
}

# Каталог сборки держим вне синхронизируемой папки проекта: CARGO_TARGET_DIR
# имеет приоритет, иначе — кэш платформы.
rust_target_dir() {
    local plat="${1:-$(rust_platform)}"
    if [ -n "${CARGO_TARGET_DIR:-}" ]; then
        printf '%s\n' "${CARGO_TARGET_DIR}"
        return 0
    fi
    case "$plat" in
        mac)     printf '%s\n' "${HOME}/Library/Caches/yandex-rclone-rust" ;;
        windows) printf '%s\n' "${LOCALAPPDATA:-${HOME}/AppData/Local}/yandex-rclone-rust" ;;
        *)       printf '%s\n' "${XDG_CACHE_HOME:-${HOME}/.cache}/yandex-rclone-rust" ;;
    esac
}

rust_available() {
    local root
    root="$(rust_project_root)"
    [ -f "$root/rust/Cargo.toml" ] || return 1
    rust_cargo_bin >/dev/null 2>&1 || return 1
    return 0
}

rust_build_release() {
    local plat root cargo target
    plat="${1:-$(rust_platform)}"
    root="$(rust_project_root)"
    if ! cargo="$(rust_cargo_bin)"; then
        printf '! cargo не найден: установите Rust или задайте CARGO\n' >&2
        return 1
    fi
    if [ ! -f "$root/rust/Cargo.toml" ]; then
        printf '! нет %s\n' "$root/rust/Cargo.toml" >&2
        return 1
    fi
    target="$(rust_target_dir "$plat")"
    mkdir -p "$target"
    # Windows: статический CRT, иначе exe требуют VCRUNTIME140.dll из
    # VC++ Redistributable, которого нет в чистой системе.
    local rustflags="${RUSTFLAGS:-}"
    if [ "$plat" = "windows" ]; then
        case " $rustflags " in
            *"crt-static"*) ;;
            *) rustflags="${rustflags:+$rustflags }-C target-feature=+crt-static" ;;
        esac
    fi
    printf '==> cargo build --release (%s, target: %s)\n' "$plat" "$target"
    CARGO_TARGET_DIR="$target" RUSTFLAGS="$rustflags" "$cargo" build --release \
        --manifest-path "$root/rust/Cargo.toml"
}

# Раскладывает собранные бинари и данные установщика в DIR.
# DIR должен быть пустым каталогом payload.
rust_stage_payload() {
    local dest="${1:-}"
    local plat="${2:-$(rust_platform)}"
    local root target ext name src
    if [ -z "$dest" ]; then
        printf '! rust_stage_payload: не указан каталог\n' >&2
        return 1
    fi
    root="$(rust_project_root)"
    target="$(rust_target_dir "$plat")"
    ext=""
    [ "$plat" = "windows" ] && ext=".exe"

    mkdir -p "$dest/bin"
    for name in sync control link tray setup-oauth setup-webdav installer installer-gui; do
        src="$target/release/yandex-rclone-$name$ext"
        if [ ! -f "$src" ]; then
            printf '! не собрано: %s (сначала rust_build_release)\n' "$src" >&2
            return 1
        fi
        install -m 0755 "$src" "$dest/bin/"
    done

    if [ "$plat" = "windows" ]; then
        # В контекстном меню Windows используется тот же link, что и в PyInstaller.
        install -m 0755 "$dest/bin/yandex-rclone-link.exe" \
            "$dest/bin/yandex-rclone-menu.exe"
    elif [ "$plat" = "mac" ]; then
        # Finder Quick Action вызывает menu --copy; отдельного sh-меню нет.
        install -m 0755 "$dest/bin/yandex-rclone-link" "$dest/bin/yandex-rclone-menu"
    else
        install -m 0755 "$root/python/installer/bin/yandex-rclone-menu" "$dest/bin/"
    fi

    [ -d "$root/python/installer/templates" ] && cp -a "$root/python/installer/templates" "$dest/"
    [ -d "$root/python/installer/doc" ] && cp -a "$root/python/installer/doc" "$dest/"
    [ -d "$root/python/installer/share/icons" ] && {
        mkdir -p "$dest/share"
        cp -a "$root/python/installer/share/icons" "$dest/share/"
    }
    [ -f "$root/python/installer/VERSION" ] && cp "$root/python/installer/VERSION" "$dest/VERSION"

    if [ "$plat" = "linux" ] && [ -d "$root/python/plasmoid" ]; then
        cp -a "$root/python/plasmoid" "$dest/plasmoid"
        if [ -d "$dest/plasmoid/contents/tools" ]; then
            install -m 0755 "$dest/bin/yandex-rclone-control" \
                "$dest/plasmoid/contents/tools/yandex-rclone-control"
            rm -f "$dest/plasmoid/contents/tools/yandex_rclone_platform.py"
            # В payload Linux не должно быть Python-кэша и Windows-бинарей.
            rm -f "$dest/plasmoid/contents/tools/"*.exe
        fi
        find "$dest/plasmoid" -type d -name '__pycache__' -prune -exec rm -rf {} + 2>/dev/null || true
        find "$dest/plasmoid" -name '*.pyc' -delete 2>/dev/null || true
    fi
}

rust_usage() {
    cat <<'EOF'
rust-build.sh — сборка Rust-части yandex-rclone

  rust-build.sh available            проверить cargo и rust/Cargo.toml
  rust-build.sh build [PLATFORM]     cargo build --release
  rust-build.sh stage DIR [PLATFORM] разложить бинари и данные в DIR
  rust-build.sh run [OUT]            собрать Linux .run целиком

PLATFORM: linux (по умолчанию), mac, windows
Каталог сборки: $CARGO_TARGET_DIR или кэш платформы вне проекта.
EOF
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
    set -euo pipefail
    sub="${1:-}"
    [ $# -gt 0 ] && shift || true
    case "$sub" in
        available)
            if rust_available; then
                echo "yes"
            else
                echo "no"
                exit 1
            fi
            ;;
        build)
            rust_build_release "${1:-$(rust_platform)}"
            ;;
        stage)
            dest="${1:-}"
            [ $# -gt 0 ] && shift || true
            plat="${1:-$(rust_platform)}"
            rust_build_release "$plat"
            rust_stage_payload "$dest" "$plat"
            ;;
        run)
            exec bash "$(rust_project_root)/rust/packaging/build-linux-run.sh" "$@"
            ;;
        -h|--help|"") rust_usage ;;
        *)
            printf '! неизвестная команда: %s\n' "$sub" >&2
            rust_usage
            exit 2
            ;;
    esac
fi
