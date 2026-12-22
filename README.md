# Яндекс.Диск через rclone

Неофициальный клиент Яндекс.Диска для Linux, Windows и macOS: выборочная
двусторонняя синхронизация папок через `rclone bisync`, индикатор в трее/панели
KDE, мастер установки, публичные ссылки и пункт контекстного меню.

> Проект не связан с ООО «Яндекс». `rclone` не входит в репозиторий — сборка
> скачивает его с rclone.org (или вы кладёте `rclone` рядом с бинарями).

## Возможности

- двусторонняя синхронизация выбранных папок (`rclone bisync`);
- наблюдение за файлами (`notify`: inotify / FSEvents / ReadDirectoryChangesW):
  изменившиеся папки синхронизируются сразу, полный обход — по интервалу
  как страховка для изменений в облаке;
- дерево папок облака с трёхсостоятельными чекбоксами, ленивой загрузкой и поиском;
- трей: Linux (SNI/AppIndicator), Windows (`pystray` / Win32 `Shell_NotifyIcon`),
  macOS menu bar; виджет KDE Plasma 6;
- современное окно-панель и настройки (egui): нежно-зелёная светлая/тёмная тема
  с автоопределением Windows, боковое меню разделов, карточки, тумблеры, индикатор
  несохранённых изменений;
- быстрый статус (`control status --brief`), журнал, пауза/возобновление;
- защита от массовых удалений (`maxDelete`, `maxDeleteSize`);
- порог «пропущенных» файлов (`skipAfterFailures`), обход недопустимых имён NTFS;
- `deleteEmptyFolders`, watchdog (`maxRunMinutes`/`stallMinutes`);
- публичные ссылки из контекстного меню (Dolphin / проводник Windows);
- автозапуск: systemd (Linux), LaunchAgent (macOS), реестр `Run` (Windows);
- проверка и установка обновлений из GitHub Releases (кнопка в плазмоиде,
  ежедневная автопроверка с уведомлением, проверка SHA-256, сохранение настроек);
- Rust-порт демона и CLI с совместимыми `config.json`/`status.json`.

## Состав репозитория

```
python/
  installer/        Linux (engine.sh) + macOS (engine.py): Qt-мастер и сборка
  plasmoid/         виджет KDE Plasma 6
installer/
  windows/          Windows-сборка: Inno Setup, иконки (build.ps1)
  bin/              трей-хелперы (tray_settings.py, yandex-rclone-tray)
rust/               Rust-workspace: core, sync, control, link, setup, tray,
                    installer, installer-gui
scripts/            обёртки сборки и проверок
docs/               сборка по платформам, архитектура
packaging/          готовые артефакты (не коммитятся)
```

## Быстрый старт

### Linux

```sh
bash scripts/build-linux.sh
sh packaging/yandex-rclone-install-<версия>.run
```

Нужны Python 3.10+, PyQt6 (`python3-pyqt6`), `rclone`, systemd. Подробнее —
[`docs/LINUX-BUILD.md`](docs/LINUX-BUILD.md).

### Windows

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
```

Собирается Rust-версия (трей + окно-панель вместо плазмоида, мастер установки,
автообновления). Нужен Rust stable и Inno Setup 6 (`iscc.exe`); `rclone.exe`
скачивается скриптом. Результат:
`installer/dist/YandexDiskRclone-Setup-<версия>.exe` + `SHA256SUMS`.
Устаревшая Python-сборка — `scripts\build-windows.ps1 -Python`.
Подробнее — [`docs/WINDOWS-BUILD.md`](docs/WINDOWS-BUILD.md).

Rust-бинари собраны со статическим CRT, поэтому VC++ Redistributable на целевой
машине не нужен — достаточно Windows 10/11.

### macOS (Apple Silicon)

Готовый DMG — в [GitHub Releases](https://github.com/wellpopoff/yandex-rclone/releases):
`yandex-rclone-rust-2.1.4.dmg`. Внутри уже есть `rclone v1.76.1` для arm64 и
установщик; Homebrew и системный `rclone` не нужны. После установки приложение
доступно в `~/Applications/yandex-rclone.app` (Applications/Launchpad). Для
автообновления в релизе также публикуется `yandex-rclone-install-rust-2.1.4.run`.

Сборка из исходников:

```sh
bash scripts/build-mac.sh --rust
```

Подробнее — [`docs/RUST-MACOS-BUILD.md`](docs/RUST-MACOS-BUILD.md).
Python/Qt-вариант для macOS — [`docs/MAC-BUILD.md`](docs/MAC-BUILD.md).

### Только Rust

```sh
bash scripts/build-rust.sh        # cargo build --release вне репозитория
```

Бинари: `$CARGO_TARGET_DIR/release/` (по умолчанию — кэш платформы).
Rust-демон совместим с Python-версией по файлам состояния; одновременно
запускать оба демона нельзя. Подробнее — [`rust/README.md`](rust/README.md).

## Проверки

```sh
bash scripts/check.sh
```

Скрипт проверяет синтаксис Python и shell, затем `cargo check --workspace`.
CI делает то же самое на Ubuntu, Windows и macOS (`.github/workflows/ci.yml`).

## Документация

- [Архитектура](docs/ARCHITECTURE.md)
- [Сборка Linux](docs/LINUX-BUILD.md)
- [Сборка Windows](docs/WINDOWS-BUILD.md)
- [Сборка macOS](docs/MAC-BUILD.md)
- [Rust на macOS](docs/RUST-MACOS-BUILD.md)
- [Rust-порт](rust/README.md)

## Статус

- Python/Qt-версия: Linux и Windows собраны и проверены; macOS — по инструкции.
- Rust-порт: все основные компоненты на Linux, Windows и macOS, включая
  установщик, `control`, `link`, `setup`, трей и Finder Quick Action.
- macOS (Rust): собран самодостаточный DMG для Apple Silicon — с `rclone`,
  установщиком и приложением `yandex-rclone.app` в `~/Applications`.
- Релизные бинарники в git не хранятся: `packaging/` исключён, для публикации
  используйте GitHub Releases.

## Разработка с использованием ИИ

**Код, документация и скрипты сборки частично написаны с помощью
искусственного интеллекта** — ассистента OpenCode и больших языковых моделей —
под управлением, проверкой и редактурой автора проекта. ИИ-инструменты
использовались для черновиков кода, текстов, инструкций по сборке, разбора
ошибок и подготовки релизных материалов. Ответственность за итоговый код,
архитектурные решения, лицензирование и распространение несёт автор проекта;
ИИ не указан и не рассматривается как автор или правообладатель.

## Лицензия

GPL-2.0-or-later. См. [`LICENSE`](LICENSE).
