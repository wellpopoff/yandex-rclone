# Сборка Windows-версии Яндекс.Диска (rclone)

Windows-версия собрана на Rust и повторяет функционал Linux 2.0.14+:
двусторонняя синхронизация `rclone bisync`, наблюдение за файлами (`notify`),
трей с быстрыми действиями, окно-панель вместо плазмоида (статус, папки,
конфликты, пропущенные, обновления, настройки), мастер установки, публичные
ссылки из контекстного меню проводника и автообновления из GitHub Releases.

## 1. Требования

- Windows 10/11 (x64);
- Rust stable (`rustup`, MSVC Build Tools; статический CRT включается
  `.cargo/config.toml`);
- Inno Setup 6 (`iscc.exe` в PATH или в `%LOCALAPPDATA%\Programs\Inno Setup 6`);
- интернет для скачивания `rclone.exe` (или положите его в `installer\dist\`).

Python и PyInstaller не нужны. Устаревшая Python/Qt-сборка доступна флагом
`-Python` (требования — Python 3.10+, PyQt6, pystray, Pillow, PyInstaller).

## 2. Сборка

Из корня репозитория:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
```

Скрипт вызывает `rust\packaging\build-windows.ps1`:

1. `cargo build --release` (статический CRT, target dir вне репозитория:
   `%CARGO_TARGET_DIR%` или `%LOCALAPPDATA%\yandex-rclone-rust`);
2. копирует бинари в `installer\dist\`, проверяет отсутствие зависимости от
   `VCRUNTIME140.dll`, кладёт `YandexDiskConfigurator.exe` и копию `link` как
   `yandex-rclone-menu.exe`;
3. скачивает `rclone.exe`, если его нет в `installer\dist\`;
4. запускает Inno Setup (`installer\windows\YandexDiskRclone.iss`) с версией из
   `python\installer\VERSION` и обновляет `installer\dist\SHA256SUMS`.

Результат: `installer\dist\YandexDiskRclone-Setup-<версия>.exe` и
`installer\dist\SHA256SUMS`.

## 3. Состав пакета

| exe | Назначение |
|---|---|
| `yandex-rclone-sync.exe` | демон синхронизации (`rclone bisync`, watcher, статус) |
| `yandex-rclone-tray.exe` | значок в трее и меню быстрых действий |
| `yandex-rclone-control.exe` | CLI/JSON для трея, панели и настроек |
| `YandexDiskConfigurator.exe` | мастер установки и окно-панель (`--panel`) |
| `yandex-rclone-link.exe`, `yandex-rclone-menu.exe` | публичные ссылки и контекстное меню |
| `yandex-rclone-setup-oauth.exe`, `yandex-rclone-setup-webdav.exe` | подключение аккаунта |
| `yandex-rclone-installer.exe` | движок установки/удаления (`--stage … --json`) |
| `rclone.exe` | сам rclone (86 МБ) |

Установка per-user без прав администратора: файлы в
`%LOCALAPPDATA%\Programs\yandex-rclone`, настройки —
`%APPDATA%\yandex-rclone\config.json`, состояние (статус, журнал, bisync,
пропущенные, обновления) — `%LOCALAPPDATA%\yandex-rclone`, конфиг rclone —
`%APPDATA%\rclone\rclone.conf`.

Автозапуск: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`,
значения «Яндекс.Диск» (демон) и «Яндекс.Диск (индикатор)» (трей).
Пункт контекстного меню проводника — `HKCU\Software\Classes\*\shell\Яндекс.Диск`
и `...\Directory\shell\Яндекс.Диск`.

## 4. Трей и окно-панель

Правый клик по значку — меню: статус с прогрессом/папкой/ошибкой, «Открыть
панель», «Синхронизировать сейчас», «Завершить и передать», «Пауза/Продолжить»,
«Запустить службу», «Папки синхронизации…», «Конфликты», «Пропущенные файлы»,
«Обновления…», «Настройки…», «Открыть папку», «Журнал», «Яндекс.Диск в
браузере», «Пересинхронизировать все папки», «Повторить пропущенные»,
«Перезапустить службу», «Выход». Левый клик открывает панель.

Панель (`YandexDiskConfigurator.exe --panel [--tab status|folders|conflicts|skipped|updates|settings]`)
содержит вкладки:

- **Статус** — состояние, подробности, прогресс, обработанные папки, последняя
  успешная синхронизация, свободное место, ошибка, кнопки действий;
- **Папки** — дерево облачных папок (`control refresh-folders`/`cloud-folders`,
  `list-subfolders`), поиск, трёхсостоятельные чекбоксы; при снятии папки с
  локальной копией — подтверждение «Оставить / Удалить / Отмена»; «Обновить из
  облака» загружает только корневой список, вложенные папки — по «+»;
- **Конфликты** — список из `status.json`, «Открыть папку», «Удалить копию»
  (с подтверждением), «Скрыть», «Очистить список»;
- **Пропущенные** — список и «Повторить»;
- **Обновления** — проверка (`check-update --force`), доступная версия,
  «Скачать и установить» (`update --yes`) с подтверждением и прогрессом;
- **Настройки** — все параметры `config.json` (интервал, передачи/проверки,
  tpslimit, modifyWindow, bwlimit, trackRenames + стратегия, watch/debounce/
  cooldown, пустые папки, локальный каталог, точка монтирования, remote и
  подкаталог, конфликты, безопасность, исключения, уведомления, ссылки,
  интеграция с проводником, служба).

### Оформление

- Нежно-зелёная (шалфейно-мятная) тема в духе Windows 11 Fluent:
  светлая/тёмная палитра, карточки, скругления, тумблеры, стилизованные поля и кнопки.
- Режим темы «Авто» определяет тему Windows (`AppsUseLightTheme`); в шапке
  панели доступен переключатель «Авто / Светлая / Тёмная». Выбор хранится в
  `%APPDATA%\yandex-rclone\ui.json` (на Linux — в каталоге данных).
- Настройки: боковое меню разделов, закреплённый низ с индикатором
  несохранённых изменений и кнопками «Сохранить настройки» / «Сбросить».
- Страница «Параметры» мастера установки использует те же карточки и контролы.

## 5. Автообновления

`control check-update` обращается к GitHub Releases API, сравнивает версию из
`%APPDATA%\yandex-rclone\installed.json` с последним тегом и кэширует результат
в `%LOCALAPPDATA%\yandex-rclone\update.json`. На Windows ожидаемый ассет —
`YandexDiskRclone-Setup-<версия>.exe`; SHA-256 берётся из ассета
`<exe>.sha256`, `SHA256SUMS` релиза или заметок релиза.

`control update --yes` запускает копию `yandex-rclone-control.exe` из кэша
обновлений как `update-worker`; worker скачивает установщик через `curl`,
сверяет SHA-256, запускает его тихо (`/SILENT /SUPPRESSMSGBOXES /NORESTART`),
обновляет `installed.json` и файл `version`, затем запускает новые
`yandex-rclone-sync.exe` и `yandex-rclone-tray.exe`. Настройки и состояние при
обновлении не перезаписываются.

Чтобы автообновление работало для следующей версии, в GitHub Release нужно
приложить `YandexDiskRclone-Setup-<версия>.exe` и `SHA256SUMS` с его хешем.

## 6. Проверка

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.sh   # bash (Git Bash/WSL) или вручную:
cargo fmt --all --manifest-path rust\Cargo.toml -- --check
cargo check --workspace --manifest-path rust\Cargo.toml
cargo test --workspace --manifest-path rust\Cargo.toml
```

Ручной сценарий: установка `Setup.exe` → мастер (проверка, OAuth/WebDAV,
локальная папка, выбор папок, параметры) → синхронизация и трей → перезагрузка
(автозапуск демона и трея) → действия трея и вкладки панели → публичные ссылки
из контекстного меню (`yandex-rclone-link.exe --diagnose`) → обновление поверх
установленной версии → удаление (настройки сохраняются/удаляются по выбору).

## 7. Возможные проблемы

- Пути с пробелами — всегда в кавычках (реестр, Inno Setup, `Command`).
- Exe собраны без консоли/с `CREATE_NO_WINDOW`; ошибки демона — в
  `%LOCALAPPDATA%\yandex-rclone\logs\sync.log`, трея — `logs\tray.log`.
- Длинные пути — включите long path aware в Windows или используйте префикс `\\?\`.
- Неподписанные `rclone.exe`/установщик могут блокироваться антивирусом или
  SmartScreen — добавьте в исключения (при необходимости code signing).
- NTFS: имена с `:` и т.п. демон пропускает (`skip.json`, `permanent`).
- При установке поверх работающей версии Inno Setup останавливает старые
  процессы (`PrepareToInstall`), а тихое обновление перезапускает их после
  установки.
