# Сборка Windows-версии Яндекс.Диск (rclone)

Windows-версия с тем же функционалом, что и Linux: двусторонняя синхронизация
`rclone bisync`, индикатор в системном трее, выбор папок деревом (трёхзначные
чекбоксы, ленивая загрузка, поиск), быстрый `status --brief`, порог «пропущенных»,
защита от недопустимых имён NTFS, `deleteEmptyFolders`, watchdog, публичные ссылки
и пункт в контекстном меню проводника.

> **Статус:** порт реализован. Ниже — актуальное устройство и инструкция сборки.
> Платформенная логика (`fcntl/msvcrt`, служба, уведомления, буфер обмена, пути)
> вынесена в `python/installer/bin/yandex_rclone_platform.py` и работает на всех ОС.
>
> **Две платформенные ветки.** `python/installer/` — Linux (`engine.sh`, sh-меню) и macOS
> (`engine.py`, `build-mac.sh`); `python/windows-build/` — Windows (`engine.py`,
> win-диалоги, `--engine-stage`, Python-меню). Общие файлы (`bin/yandex-rclone-sync`,
> `bin/yandex-rclone-control`, `bin/yandex_rclone_platform.py`) должны совпадать
> в обеих ветках. Windows-сборка запускается из `python/windows-build/`.

## 1. Состав (Windows)

Пути ниже — относительно корня Windows-ветки `python/windows-build/`.

Общий Python-код (переносим, используется и на Linux):

- `bin/yandex-rclone-sync` — демон синхронизации;
- `bin/yandex-rclone-control` — управление (статус, set-folder, resync, ссылки);
- `bin/yandex-rclone-link`, `bin/yandex-rclone-menu` — публичные ссылки;
- `bin/yandex-rclone-setup-oauth`, `bin/yandex-rclone-setup-webdav` — подключение;
- `bin/yandex_rclone_platform.py` — платформенные обёртки (см. §2).

Windows-специфичное:

- `bin/yandex-rclone-tray-win` — трей на `pystray` (собирается как `yandex-rclone-tray.exe`);
  настройки трея — `bin/tray_settings.py` (PyQt6);
- `engine.py` — движок установщика Python-версии (порт `engine.sh`);
  Rust-версия использует `yandex-rclone-installer.exe`;
- `windows/build.ps1` — сборка PyInstaller + Inno Setup;
- `windows/make_icons.py` — генерация `.png`/`.ico` из `.svg`;
- `windows/YandexDiskRclone.iss` — установщик Inno Setup.

Linux-трей (`bin/yandex-rclone-tray`, GTK/SNI/AppIndicator) сохранён без изменений.

## 2. Платформенный слой `yandex_rclone_platform.py`

Уже содержит всё, что зависит от ОС (и ядро им пользуется):

- `FileLock` — `fcntl.flock` (POSIX) / `msvcrt.locking` (Windows);
- `service_control(*args)` — `systemctl --user` / `launchctl` / pid-файл + реестр `Run`;
- `notify`, `copy_to_clipboard`, `open_path` — notify-send / PowerShell / Set-Clipboard / `os.startfile`;
- `local_fs_type` — `/proc/mounts`, на Windows всегда `ntfs`;
- `config_dir()` / `state_dir()` / `rclone_config()` / `share_dir()` — каталоги по ОС;
- `install_dir()` / `script_path()` / `script_command()` / `find_rclone()` — запуск компонентов
  с учётом PyInstaller (`sys.frozen`);
- Windows-диалоги (PowerShell + WinForms): `win_error/info/confirm/input/folder_dialog/file_dialog`;
- `windows_context_menu()` / `windows_context_menu_status()` — контекстное меню проводника.

## 3. Каталоги (Windows)

- программа: `%LOCALAPPDATA%\Programs\yandex-rclone\` (rclone.exe + exe-бандлы + `icons\`);
- config: `%APPDATA%\yandex-rclone\config.json`;
- state: `%LOCALAPPDATA%\yandex-rclone\` (`status.json`, `logs\`, `bisync\`, `flags\`, `skip.json`);
- rclone: `%APPDATA%\rclone\rclone.conf`.

## 4. Сборка

Предварительные требования (на сборочной машине Windows):

- Python 3.10+ (python.org);
- `pip install pyqt6 pystray pillow cairosvg pyinstaller`;
- Inno Setup 6 (`iscc.exe` в PATH) — для `.exe`-установщика;
- интернет (для скачивания `rclone.exe`, либо положить его в `python/windows-build/dist/` заранее).

Сборка из корня репозитория:

```bat
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
:: или без Inno:
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -SkipInno

:: напрямую из Windows-ветки:
powershell -ExecutionPolicy Bypass -File python\windows-build\windows\build.ps1

:: Rust-сборка (самодостаточный установщик, без Python):
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Rust
```

Скрипт последовательно: генерирует иконки → собирает PyInstaller `--onefile`-бандлы
(`dist\*.exe`) → скачивает `rclone.exe` → собирает `YandexDiskRclone-Setup-<версия>.exe`.

Rust-вариант (те же этапы установки и трей, но бинари на Rust):

```bat
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Rust -SkipInno
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Rust
```

Rust-сборка кладёт в `python/windows-build/dist/` бинари (`yandex-rclone-*.exe`),
`YandexDiskConfigurator.exe`, `yandex-rclone-installer.exe` и `rclone.exe`;
Inno Setup собирает из них тот же установщик. Движок установщика
(`yandex-rclone-installer.exe`) выполняет `check/folders/install/uninstall`,
пишет реестр `Run`, контекстное меню и запускает sync/трей.

Rust-бинари собираются со **статическим CRT** (`-C target-feature=+crt-static`,
см. `.cargo/config.toml`), поэтому установщик не требует VC++ Redistributable:
все exe зависят только от системных DLL Windows 10/11. `rclone.exe` (Go)
и мастер настройки (Rust + OpenGL) тоже самодостаточны. Сборка скрипта
проверяет это: если в exe остался импорт `VCRUNTIME140.dll`, сборка падает.

Бандлы (имена/флаги):

| exe | источник | флаг |
|---|---|---|
| `yandex-rclone-sync.exe` | `bin/yandex-rclone-sync` | `--windowed` |
| `yandex-rclone-tray.exe` | `bin/yandex-rclone-tray-win` | `--windowed` |
| `yandex-rclone-control.exe` | `bin/yandex-rclone-control` | консоль |
| `yandex-rclone-link.exe` / `-menu.exe` | `bin/...` | `--windowed` |
| `yandex-rclone-setup-*.exe` | `bin/...` | консоль |
| `YandexDiskConfigurator.exe` | `ui/main.py` + `engine.py` | `--windowed` |

## 5. Установщик (Inno Setup)

`python/windows-build/windows/YandexDiskRclone.iss` — per-user установка без прав администратора:

- файлы → `%LOCALAPPDATA%\Programs\yandex-rclone\`;
- ярлыки: «Яндекс.Диск», «Яндекс.Диск — настройки», удаление;
- после копирования запускает `YandexDiskConfigurator.exe --payload {app} --prefix {app}`
  (мастер делает OAuth/WebDAV → выбор папок → `config.json` → автозапуск и контекстное меню);
- при удалении (`[UninstallRun]`) останавливает службу и убирает автозапуск/контекстное меню.

Автозапуск: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Яндекс.Диск` →
`"<путь>\yandex-rclone-sync.exe"`. Контекстное меню: `HKCU\Software\Classes\*\shell\Яндекс.Диск`
и `...\Directory\shell\Яндекс.Диск` → `"<путь>\yandex-rclone-menu.exe" --copy "%1"`.

## 6. Проверка паритета

- [ ] `control status` и `control status --brief` отдают те же поля.
- [ ] Дерево папок: трёхзначные чекбоксы, ленивые подпапки, поиск.
- [ ] `maxDelete` — целое число файлов; `--no-update-dir-modtime` включён (уже в `run_bisync`).
- [ ] `skipAfterFailures` + `permanent` (имена NTFS `<>:"/\|?*`) работают.
- [ ] `deleteEmptyFolders`, watchdog (`maxRunMinutes`/`stallMinutes`).
- [ ] `yandex-rclone-link --diagnose` → «Итог: ссылки работают».
- [ ] Трей показывает состояние и управляет (пауза/возобновить/журнал).
- [ ] Автозапуск переживает перезагрузку.

## 7. Возможные проблемы

- Пути с пробелами — всегда в кавычках (реестр, Inno Setup, `Popen`).
- `pythonw`/`--windowed` без консоли — ошибки демона только в `logs\sync.log`.
- Длинные пути — включить long path aware или префикс `\\?\`.
- Антивирус/SmartScreen может блокировать неподписанные `rclone.exe`/exe — добавить в исключения
  (опционально code signing).
- Установка «поверх» работающей версии: движок сам останавливает sync/трей
  (и Inno Setup делает это через `PrepareToInstall`), перезапуск — в конце установки.
- NTFS: имена с `:` не создать — демон пропускает их (`record_invalid_names` → `permanent`).
- Под PyInstaller движок встроен в мастер (`--engine-stage`); не запускать `engine.py` как скрипт
  из замороженного exe.
