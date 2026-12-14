# Сборка macOS-версии Яндекс.Диск (rclone)

> Практическое пошаговое руководство по сборке **Rust-версии** — в
> [`RUST-MACOS-BUILD.md`](RUST-MACOS-BUILD.md). Этот файл описывает план портирования
> и macOS-специфичные места (включая Python/Qt-вариант).

Инструкция для сборки macOS-версии с тем же функционалом, что и Linux:
двусторонняя синхронизация `rclone bisync`, индикатор в menu bar,
выбор папок деревом (трёхсостоячные чекбоксы, ленивая загрузка, поиск),
быстрый `status --brief`, порог «пропущенных», `deleteEmptyFolders`, watchdog,
публичные ссылки и пункт в меню Finder.

## 1. Состав

Общий Python-код (переносится почти без изменений):
- `yandex-rclone-sync` — демон синхронизации;
- `yandex-rclone-control` — управление (статус, set-folder, resync, ссылки);
- `yandex-rclone-link`, `yandex-rclone-menu` — публичные ссылки;
- `yandex-rclone-setup-oauth`, `yandex-rclone-setup-webdav` — подключение;
- Qt-мастер `python/installer/ui/*.py` (PyQt6);
- `rclone`.

macOS-специфичное:
- трей на `rumps`/`pystray` (menu bar), SNI на macOS нет;
- автозапуск через LaunchAgent;
- уведомления через `osascript`;
- меню Finder через Automator Quick Action / Services;
- `.app` + подпись/нотаризация (для распространения).

## 2. Предварительные требования

- macOS 12+ (Intel или Apple Silicon).
- Python 3.10+ (`python.org` или Homebrew).
- `pip install pyqt6 rumps py2app` (или `pystray pyinstaller`).
- `rclone` (`brew install rclone` или zip с rclone.org).
- **bash 4+** для `engine.sh`: в macOS `/bin/bash` — 3.2, а движок использует
  `mapfile` (bash 4). Поставить `brew install bash` и запускать движок им, либо
  заменить `mapfile` на цикл `while read`, либо портировать движок на Python.
- Apple Developer ID (для подписи/нотаризации при распространении).

## 3. Перенос кода (минимальный)

### `yandex-rclone-sync`

- `fcntl` и `signal.SIGTERM` — работают (POSIX), менять не нужно.
- `local_fs_type()` читает `/proc/mounts`, которого на macOS нет → вернёт `""`.
  На APFS/HFS+ символ `:` в именах допустим, поэтому защита от «недопустимых»
  имён просто не активируется — это корректно, менять ничего не надо.

### `yandex-rclone-control`

1. `systemctl()` и вызовы (`is-active`, `is-enabled`, `start`, `stop`, `enable`,
   `disable`, `restart`) заменить на `launchctl`:
   - установка/запуск: `launchctl load|kickstart ~/Library/LaunchAgents/com.yandex.rclone.plist`;
   - остановка: `launchctl unload …` / `launchctl kill SIGTERM gui/$UID/com.yandex.rclone`;
   - статус: `launchctl print gui/$UID/com.yandex.rclone` или pid-файл.
2. `notify()` — вместо `notify-send`:
   ```python
   subprocess.Popen(["osascript", "-e",
       'display notification "…" with title "Яндекс.Диск"'])
   ```
3. `open_path()` — `subprocess.Popen(["open", str(target)])`.

### `yandex-rclone-link`

1. `notify()` — `osascript` (как выше).
2. `copy_to_clipboard()` — `pbcopy`:
   ```python
   subprocess.run(["pbcopy"], input=text.encode("utf-8"), check=False)
   ```

### `yandex-rclone-tray`

Переписать на `rumps` (menu bar) или `pystray`: иконка `yd-idle/sync/paused/error`,
меню (статус, синхронизировать, пауза, папки, журнал, выход). Данные — из
`status.json` / `control status --brief`.

### Qt-мастер

- `ui/engine_client.py` запускает `bash engine.sh` — на macOS это работает, если
  `bash` из PATH ≥ 4 (см. §2). Иначе — портировать `engine.sh` в `engine.py`.

## 4. Каталоги

- config: `~/Library/Application Support/yandex-rclone/config.json`
  (или `~/.config/yandex-rclone/config.json` — выбрать одно и использовать везде);
- state:  `~/Library/Application Support/yandex-rclone/state/`
  (`status.json`, `logs/`, `bisync/`, `flags/`, `skip.json`);
- rclone: `~/.config/rclone/rclone.conf`.

Ввести `config_dir()` / `state_dir()` и использовать вместо жёстких путей.

## 5. Сборка

```bash
pip install pyqt6 rumps py2app
# .app мастера
python setup.py py2app
# .app трея (menu bar)
python setup-tray.py py2app
```

Скрипты `sync/control/link/menu/setup-*` оставить `.py` (запуск `python3`).
Для распространения — `py2app`/`PyInstaller` с `--windowed`.

## 6. Упаковка, автозапуск, интеграция

- LaunchAgent `~/Library/LaunchAgents/com.yandex.rclone.plist`:
  ```xml
  <key>Label</key><string>com.yandex.rclone</string>
  <key>ProgramArguments</key>
  <array><string>/usr/bin/python3</string>
         <string>/Users/<user>/Library/Application Support/yandex-rclone/yandex-rclone-sync</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  ```
- Подпись/нотаризация:
  ```bash
  codesign --deep --force --sign "Developer ID Application: …" "Яндекс.Диск.app"
  xcrun notarytool submit "Яндекс.Диск.dmg" --keychain-profile "AC_PASSWORD" --wait
  xcrun stapler staple "Яндекс.Диск.dmg"
  ```
- Finder-меню: Automator → Quick Action / Services → `yandex-rclone-menu --copy`
  (или `.workflow` в `~/Library/Services`).

## 7. Проверка паритета

- [ ] `control status` и `control status --brief` отдают те же поля.
- [ ] Дерево папок: трёхсостоячные чекбоксы, ленивые подпапки, поиск.
- [ ] `maxDelete` — целое число файлов; `--no-update-dir-modtime` включён.
- [ ] `skipAfterFailures` работает (защита NTFS-имён на macOS не активируется).
- [ ] `deleteEmptyFolders`, watchdog (`maxRunMinutes`/`stallMinutes`).
- [ ] `yandex-rclone-link --diagnose` → «Итог: ссылки работают».
- [ ] Трей (menu bar) показывает состояние и управляет.
- [ ] LaunchAgent переживает перезаход; `KeepAlive` перезапускает демон.

## 8. Возможные проблемы

- Gatekeeper: неподписанное приложение — «Системные настройки → Безопасность →
  Всё равно открыть» (или подписать/нотаризовать).
- Уведомления `osascript` требуют разрешения «Уведомления» для терминала/python.
- `/bin/bash` 3.2 не умеет `mapfile` — использовать bash 5 из Homebrew или
  заменить `mapfile`.
- LaunchAgent без `KeepAlive` не перезапустит упавший демон — включить `KeepAlive`.
- Пути с пробелами/кириллицей — в кавычках в plist и командах `open`.
