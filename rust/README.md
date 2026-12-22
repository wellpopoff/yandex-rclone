# Rust-порт yandex-rclone

Цель — перенести Python-составляющую на Rust, **не трогая `rclone`** и плазмоид QML.
Rust-бинари совместимы с текущими файлами состояния и CLI-контрактом `control`,
поэтому плазмоид и настройки продолжают работать.

## Статус

- [x] Workspace, `core` (config/status/skip/paths/platform/log)
- [x] `sync` — демон (rclone bisync, статистика, first-run/resync, watchdog,
      lock, сигналы, порог пропусков, NTFS-имена, пустая папка).
- [x] `control` — CLI: status (full/brief), get/set-config, set-folder,
      folder-local-state, refresh-folders, list-subfolders, sync/pause/resume/
      start/stop/restart, resync, retry-skipped, open-*, autostart, link-menu,
      pick-folder, панель, handoff.
- [x] `link` — `--copy`/`--open`/`--unlink`/`--pick-file`/`--pick-dir`/`--diagnose`.
- [x] `tray` — все платформы: Linux SNI (`ksni`), Windows (Win32
      `Shell_NotifyIcon`: расширенное меню, статус/прогресс, панель по клику),
      macOS (`tray-icon` + `winit`, menu bar).
- [x] `setup-oauth` / `setup-webdav` — OAuth через `rclone authorize` + `config create`,
      WebDAV через `obscure` + `config create`; на Windows — WinForms-диалоги.
- [x] `installer` — движок: Linux (systemd/плазмоид/servicemenu), macOS
      (LaunchAgent/Application Support), Windows (Programs, реестр, контекстное
      меню, запуск sync/трея); `--stage check|folders|install|uninstall --json`.
- [x] `installer-gui` — egui/eframe, пошаговый мастер и окно-панель
      (`--panel`): статус, папки, конфликты, пропущенные, обновления, настройки.
- [x] Windows-версия на Rust: сборка по умолчанию
      `powershell -File scripts\build-windows.ps1`, автообновление через
      GitHub Releases (`YandexDiskRclone-Setup-<версия>.exe` + SHA256SUMS).
- [x] Интеграция в сборочные скрипты: `bash scripts/build-linux.sh --rust`,
      `bash scripts/build-mac.sh --rust`,
      `powershell -File scripts\build-windows.ps1` (`-Python` — legacy).
- [x] macOS: Finder Quick Action для публичных ссылок (Automator workflow,
      `control link-menu on|off`).

## Сборка

macOS (только Rust, launchd, ограничения): см. [`../docs/RUST-MACOS-BUILD.md`](../docs/RUST-MACOS-BUILD.md).

```sh
bash scripts/build-rust.sh
# или напрямую:
cargo build --release --manifest-path rust/Cargo.toml
```

Windows (Rust + Inno Setup, по умолчанию):

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
# результат: installer\dist\YandexDiskRclone-Setup-<версия>.exe + SHA256SUMS
```

macOS (Rust, Apple Silicon):

```sh
bash scripts/build-mac.sh --rust
# результат: packaging/rust/yandex-rclone-rust-<версия>.dmg
```

Сборка macOS сама скачивает закреплённый `rclone` для arm64, проверяет SHA-256
и вкладывает его в DMG; установщику не нужны Homebrew и системный `rclone`.

Бинарь: `target/release/yandex-rclone-sync` (или `$CARGO_TARGET_DIR/release/...`).

Рекомендуется собирать **вне** синхронизируемой папки: `scripts/build-rust.sh`
по умолчанию использует `$CARGO_TARGET_DIR` или кэш платформы
(`~/.cache/yandex-rclone-rust`, `~/Library/Caches/...`, `%LOCALAPPDATA%\...`).
`rust/target/` добавлен в `.gitignore` и в исключения синхронизации.

## Запуск (рядом с Python-версией)

Rust-демон использует те же `config.json`, `status.json`, `flags/`, `skip.json`
и тот же lock-файл, поэтому **одновременно** с Python-демоном его запускать нельзя.

```sh
# один пробный проход (нужен отдельный state, чтобы не конфликтовать)
XDG_STATE_HOME=/tmp/yandex-rust-state \
  "$CARGO_TARGET_DIR/yandex-rclone-rust/release/yandex-rclone-sync" --once --dry-run
```

## Rust-установщик (.run)

```sh
bash rust/packaging/build-linux-run.sh   # → packaging/rust/yandex-rclone-install-rust-<версия>.run
sh packaging/rust/yandex-rclone-install-rust-<версия>.run         # GUI (egui)
sh packaging/rust/yandex-rclone-install-rust-<версия>.run --cli --stage check --json
```

Payload: Rust-бинари, `templates/`, `plasmoid/`, иконки, `VERSION`. Плазмоид
запускает Rust-`control` (Python для работы приложения не нужен).

## Интеграция со сборочными скриптами

Rust-вариант включается флагом; по умолчанию собирается Python/Qt-версия.

```sh
bash scripts/build-linux.sh --rust [OUT]     # Linux .run на Rust
bash scripts/build-mac.sh   --rust [OUT]     # macOS-пакет на Rust
powershell -File scripts\build-windows.ps1   # Windows (Rust + Inno Setup)
powershell -File scripts\build-windows.ps1 -Python  # legacy Python/Qt
```

Общая часть — `python/installer/rust-build.sh` (cargo, каталог сборки вне проекта,
раскладка payload). Каталог сборки: `$CARGO_TARGET_DIR` или кэш платформы.

Windows: `scripts/build-windows.ps1` без флага собирает Rust-версию
(`rust/packaging/build-windows.ps1`): cargo (статический CRT), Inno Setup,
`installer\dist\YandexDiskRclone-Setup-<версия>.exe` и `SHA256SUMS`.
Флаг `-Python` оставлен для устаревшей Python/Qt-сборки из `installer\windows\`.

## Структура репозитория

```
rust/
├── Cargo.toml
├── packaging/          # loader + build-linux-run.sh / build-mac.sh / build-windows.ps1
└── crates/
    ├── core/           # config, status, skip, paths, platform, log
    ├── sync/           # yandex-rclone-sync
    ├── control/        # yandex-rclone-control
    ├── installer/      # yandex-rclone-installer (движок)
    ├── installer-gui/  # yandex-rclone-installer-gui (egui)
    ├── link/           # yandex-rclone-link
    ├── setup/          # setup-oauth + setup-webdav
    └── tray/           # yandex-rclone-tray (SNI / Shell_NotifyIcon / menu bar)
```

Данные установщика для Rust-сборок берутся из `python/installer/` и
`python/plasmoid/`; готовые артефакты складываются в `packaging/`.

## Совместимость

- `config.json` — camelCase-ключи, null-значения игнорируются;
- `status.json` — те же ключи, что пишет Python-версия;
- `skip.json` — `path/count/lastError/lastSeen/permanent`;
- рабочие каталоги bisync — тот же slug (`<имя>-<sha1[0:8]>`), чтобы не терять состояние.

## Замечания

- На Linux для таймаутов листинга используется `timeout`; на macOS обёртки нет,
  но bisync защищён watchdog-потоком (`maxRunMinutes`/`stallMinutes`).
- `service/notify/clipboard/open/paste` в `core` поддерживают Linux, macOS и
  Windows (systemctl/launchctl/реестр Run, notify-send/osascript/WinForms,
  pbcopy/pbpaste/Set-Clipboard, open/start).
- На macOS пути совпадают с Python-версией:
  `~/Library/Application Support/yandex-rclone` (config/state/bin),
  `~/.config/rclone/rclone.conf`.
- Плазмоид QML не меняется: он читает `status.json` и вызывает `control`.
