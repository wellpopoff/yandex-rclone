# Сборка Rust-версии yandex-rclone на macOS (Apple Silicon)

Инструкция для **Mac на Apple Silicon (M1/M2/M3/M4 и новее)**.
Python/Qt-вариант здесь не рассматривается (план портирования — `MAC-BUILD.md`).
Intel и universal-сборка — отдельный сценарий, в этой инструкции не нужны.

## 0. Что работает на macOS

| Компонент | Состояние |
|---|---|
| `sync` (rclone bisync) | работает, пути macOS, watchdog |
| `control` | работает; служба через `launchctl` |
| `link` (CLI) | работает; выбор файлов/папок через `osascript` |
| `setup-oauth` / `setup-webdav` | работают (OAuth/WebDAV, `rclone`) |
| `installer` (движок) | macOS: файлы, конфиг, LaunchAgent sync + tray, uninstall |
| `installer-gui` (egui) | собирается; шрифты macOS, установка через движок |
| трей | menu bar через `tray-icon` + `winit`, LaunchAgent `com.yandex.rclone.tray` |
| Finder Quick Action | Automator workflow в `~/Library/Services`; `control link-menu on|off` |
| плазмоид KDE | не для macOS |

Rust-компиляция проверена под `aarch64-apple-darwin` (core, sync, control, link,
setup, installer, tray, GUI). Целевая архитектура — **arm64** (Apple Silicon).

---

## 1. Требования

- macOS 13+ на Apple Silicon (M1/M2/M3/M4 и новее).
- Xcode Command Line Tools:
  ```sh
  xcode-select --install
  ```
- Rust:
  ```sh
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  . "$HOME/.cargo/env"
  rustc --version
  ```
- Homebrew и отдельный `rclone` для сборки/установки **не нужны**: сборочный
  скрипт сам скачивает закреплённый `rclone` для macOS arm64, проверяет
  SHA-256 и вкладывает его в DMG.
- Для подписи/нотаризации (необязательно): Apple Developer ID.

---

## 2. Сборка (Apple Silicon, arm64)

Сначала убедитесь, что терминал и инструменты нативные arm64, а не под Rosetta:

```sh
uname -m                 # должно быть: arm64
rustc -vV | grep host    # host: aarch64-apple-darwin
```

Если `uname -m` показывает `x86_64`, откройте нативный терминал
(`arch -arm64 zsh`) и переустановите Rust/Homebrew нативно.

```sh
cd /path/to/yandex-rclone/rust
export CARGO_TARGET_DIR="$HOME/Library/Caches/yandex-rclone-rust"

rustup target add aarch64-apple-darwin   # обычно уже установлен

RUSTFLAGS="-D warnings" cargo check
cargo check --target aarch64-apple-darwin

# на Apple Silicon это arm64
cargo build --release
```

Проверка архитектуры:

```sh
file "$CARGO_TARGET_DIR/release/yandex-rclone-sync"
# Mach-O 64-bit executable arm64
lipo -archs "$CARGO_TARGET_DIR/release/yandex-rclone-sync"
# arm64
```

Бинарники:

```text
$CARGO_TARGET_DIR/release/yandex-rclone-sync
$CARGO_TARGET_DIR/release/yandex-rclone-control
$CARGO_TARGET_DIR/release/yandex-rclone-link
$CARGO_TARGET_DIR/release/yandex-rclone-tray
$CARGO_TARGET_DIR/release/yandex-rclone-setup-oauth
$CARGO_TARGET_DIR/release/yandex-rclone-setup-webdav
$CARGO_TARGET_DIR/release/yandex-rclone-installer
$CARGO_TARGET_DIR/release/yandex-rclone-installer-gui
```

Тесты:

```sh
cargo test
```

---

## 3. Пакет установщика

```sh
cd /path/to/yandex-rclone
bash scripts/build-mac.sh --rust
# или:
bash rust/packaging/build-mac.sh
```

Результат:

```text
packaging/rust/build-mac-rust/payload/                    # Rust-бинари, rclone, templates/, иконки, VERSION
packaging/rust/build-mac-rust/Запустить установку.command
packaging/rust/yandex-rclone-rust-<версия>.dmg               # если доступен hdiutil
packaging/rust/yandex-rclone-install-rust-<версия>.run       # для автообновления macOS
```

`rclone` для macOS arm64 скачивается при сборке (или берётся из кэша
`$CARGO_TARGET_DIR/rclone-cache`) и кладётся в `payload/rclone`. Версия и
SHA-256 закреплены в `rust/packaging/build-mac.sh`; без сети при первой
сборке понадобится только этот шаг. Готовый DMG от сети не зависит.

Скрипт собирает только на macOS. Для проверки раскладки на другой ОС:

```sh
YANDEX_RCLONE_ALLOW_CROSS=1 bash rust/packaging/build-mac.sh
```

Запуск:

```sh
open "packaging/rust/build-mac-rust/Запустить установку.command"
```

Если macOS блокирует `.command`:

```sh
xattr -dr com.apple.quarantine "packaging/rust/build-mac-rust/Запустить установку.command"
```

---

## 4. Куда ставится Rust-версия

На macOS Rust-порт использует те же каталоги, что и Python-версия:

```text
~/Library/Application Support/yandex-rclone/
├── bin/                     # sync, control, link, setup-*, rclone
├── config.json
├── installed.json
├── version
├── icons/
├── backup/
└── state/
    ├── status.json
    ├── skip.json
    ├── cloud-folders.json
    ├── bisync/
    ├── first-run/
    ├── flags/
    └── logs/sync.log

~/Applications/yandex-rclone.app          # запуск панели управления из Applications/Launchpad

~/Library/LaunchAgents/com.yandex.rclone.plist
```

`rclone.conf` — общий:

```text
~/.config/rclone/rclone.conf
```

---

## 5. Что делает установщик

CLI-этапы (как в Linux-версии):

```sh
"$CARGO_TARGET_DIR/release/yandex-rclone-installer" \
  --stage check --json --payload packaging/rust/build-mac-rust/payload --prefix "$HOME"
```

- `check` — rclone, launchd, сеть, доступ, установленная версия;
- `folders` — список папок облака (`rclone lsf`);
- `install` — файлы в `.../yandex-rclone/bin`, `config.json`,
  `installed.json`, LaunchAgent, `~/Applications/yandex-rclone.app`
  (открывает панель управления из Applications/Launchpad), `launchctl load -w`;
- `uninstall` — `launchctl unload -w`, удаление файлов; `--keep-data` /
  `--purge-data`.

На macOS **не** создаются: systemd-юнит, KDE-плазмоид, Dolphin-меню,
`~/Applications/*.desktop`. Вместо systemd — LaunchAgent
`com.yandex.rclone`.

Проверка службы:

```sh
launchctl print "gui/$UID/com.yandex.rclone" | head -40
launchctl list | grep com.yandex.rclone
tail -n 80 "$HOME/Library/Application Support/yandex-rclone/state/logs/sync.log"
```

Управление:

```sh
export PATH="$HOME/Library/Application Support/yandex-rclone/bin:$PATH"
yandex-rclone-control status --brief
yandex-rclone-control restart
yandex-rclone-control autostart off
```

`control start/stop/restart/autostart` на macOS транслируются в
`launchctl load/unload`.

---

## 6. Тест без установки в домашний каталог

Движок поддерживает `--prefix`; на macOS всё будет в
`<prefix>/Library/Application Support/yandex-rclone`, а служба не
активируется (префикс ≠ `$HOME`).

```sh
T=/tmp/yandex-rclone-test
rm -rf "$T"

"$CARGO_TARGET_DIR/release/yandex-rclone-installer" \
  --stage install --json \
  --payload packaging/rust/build-mac-rust/payload \
  --prefix "$T" \
  --local-root "$T/local" \
  --folders "Test" \
  --interval 5 \
  --skip-service \
  --skip-oauth \
  --skip-rclone \
  --panel-widget off --dolphin off

# проверка
ls "$T/Library/Application Support/yandex-rclone/bin"
cat "$T/Library/Application Support/yandex-rclone/config.json"

# удаление
"$CARGO_TARGET_DIR/release/yandex-rclone-installer" \
  --stage uninstall --json --prefix "$T" --keep-data
```

Для боевой установки запустите `.command` (GUI) или тот же `install` с
`--prefix "$HOME"` и без `--skip-service`.

---

## 7. rclone и доступ

```sh
rclone config          # remote yandex
# или
"$CARGO_TARGET_DIR/release/yandex-rclone-setup-oauth"
"$CARGO_TARGET_DIR/release/yandex-rclone-setup-webdav"
```

Проверка:

```sh
rclone about yandex:
rclone lsf yandex: --dirs-only --max-depth 1
```

Установщик не требует системного `rclone` и не скачивает его при установке:
бинарь уже лежит в DMG как `payload/rclone`, мастер использует его до установки,
а движок копирует в `.../yandex-rclone/bin/rclone`. `check` покажет найденную
версию. Для отладки можно переопределить путь переменной `RCLONE`.

---

## 8. Архитектура: только Apple Silicon

Пакет и все бинарники должны быть `arm64`; universal/Intel не нужен.
Скрипт упаковки проверяет `uname -m` и на Intel/Rosetta завершится с ошибкой
(обойти можно только явно: `YANDEX_RCLONE_ALLOW_INTEL=1`).

```sh
uname -m
rustc -vV | grep host
lipo -archs "$CARGO_TARGET_DIR/release/yandex-rclone-sync"
file "$CARGO_TARGET_DIR/release/yandex-rclone-sync"
```

Проверка бинарника в готовом пакете:

```sh
file packaging/rust/build-mac-rust/payload/bin/yandex-rclone-sync
lipo -archs packaging/rust/build-mac-rust/payload/bin/yandex-rclone-sync
```

Если когда-нибудь понадобится Intel, это отдельная сборка под
`x86_64-apple-darwin` и universal через `lipo`; в этой инструкции она
не рассматривается.

---

## 9. Подпись и нотаризация (для распространения)

Сейчас Rust-пакет — это `.command` + payload, без `.app`-обёртки. Для
распространения можно подписать отдельные Mach-O бинарники и DMG:

```sh
for bin in packaging/rust/build-mac-rust/payload/bin/yandex-rclone-*; do
  codesign --force --options runtime \
    --sign "Developer ID Application: ИМЯ (TEAMID)" "$bin" || true
done

xcrun notarytool submit "packaging/rust/yandex-rclone-rust-<версия>.dmg" \
  --keychain-profile "AC_PASSWORD" --wait
xcrun stapler staple "packaging/rust/yandex-rclone-rust-<версия>.dmg"
```

Для полноценного `.app` оберните `.command`/GUI через Platypus или
`osacompile`; тогда подписывается и нотаризуется `.app`, а не скрипт.

Без подписи — `xattr -dr com.apple.quarantine` и «Всё равно открыть» в
«Конфиденциальность и безопасность».

---

## 10. Ограничения Rust-версии на macOS

- **Трей** — menu bar через `tray-icon` (`ActivationPolicy::Accessory`), отдельный
  LaunchAgent `com.yandex.rclone.tray`; статус читается из `status.json`.
  Иконки берутся из `share/icons/*.png`. При установке поверх Python-версии
  старый LaunchAgent трея Python удаляется.
- **Finder Quick Action** ставится как Automator workflow
  `~/Library/Services/Яндекс.Диск — ссылка.workflow`, вызывает
  `yandex-rclone-menu --copy`; управление — `control link-menu on|off`.
- **rclone** вкладывается в DMG сборочным скриптом; отдельный `brew install
  rclone` для установки не нужен.
- **KDE-плазмоид** не устанавливается (он только для Linux).
- **GUI-шрифты**: добавлены пути Arial/Arial Unicode; если кириллица всё
  равно квадратами, положите TTF (DejaVu/Noto) в `/Library/Fonts` или
  укажите путь в `setup_fonts`.
- **Подпись** не автоматизирована: `.command`/DMG нужно подписывать вручную.

---

## 11. Частые проблемы

| Симптом | Решение |
|---|---|
| `cargo check --target aarch64-apple-darwin` не находит target | `rustup target add aarch64-apple-darwin` |
| rclone не найден | проверьте `payload/rclone` в DMG и `.../yandex-rclone/bin/rclone`; при необходимости задайте `RCLONE=/path/to/rclone` |
| `launchctl` не запускает службу | `launchctl unload -w ~/Library/LaunchAgents/com.yandex.rclone.plist`, затем `load -w`; смотрите `state/logs/sync.log` |
| Служба не активировалась при temp-prefix | это ожидаемо: `enable_services` работает только для `$HOME` |
| Нет иконки в menu bar | проверьте `com.yandex.rclone.tray.plist`, `state/logs/tray.log` и наличие `share/icons/*.png` |
| Нет пункта в Finder | `control link-menu on`; проверьте `~/Library/Services/Яндекс.Диск — ссылка.workflow` |
| GUI: квадраты вместо кириллицы | добавить macOS TTF в `setup_fonts` |
| `.command` не открывается | `xattr -dr com.apple.quarantine …` |
| `uname -m` показывает `x86_64` | терминал под Rosetta; откройте нативный (`arch -arm64 zsh`), переустановите Rust/Homebrew |
| `file` показывает `x86_64` | сборка шла под Rosetta/Intel; `cargo clean`, затем `cargo build --release` в arm64-терминале |
| Homebrew установлен в `/usr/local` | это Intel-префикс; для M-series используйте `/opt/homebrew` и `brew shellenv` |
| Бинарь не запускается | `lipo -archs` должен показать `arm64`; при `x86_64` пересоберите нативно |

---

## 12. Чек-лист

- [ ] `uname -m` = `arm64`, `rustc -vV | grep host` = `aarch64-apple-darwin`.
- [ ] `xcode-select --install`; отдельный Homebrew/rclone не требуется.
- [ ] `cargo check` и `cargo check --target aarch64-apple-darwin` без ошибок.
- [ ] `cargo test` проходит.
- [ ] `lipo -archs` у собранных бинарей и payload — `arm64`.
- [ ] `bash scripts/build-mac.sh --rust` создаёт payload и `.command`/DMG.
- [ ] `--stage check --json` находит rclone и launchd.
- [ ] Установка в temp-prefix создаёт `bin`, `config.json`, `installed.json`.
- [ ] В `~/Applications` создаётся `yandex-rclone.app`, запускающий панель управления.
- [ ] Боевая установка создаёт LaunchAgent и запускает службу.
- [ ] `launchctl print gui/$UID/com.yandex.rclone` показывает job.
- [ ] `control status --brief` отдаёт валидный JSON.
- [ ] `yandex-rclone-link --diagnose` работает.
- [ ] Для распространения: подпись + нотаризация + staple DMG.
