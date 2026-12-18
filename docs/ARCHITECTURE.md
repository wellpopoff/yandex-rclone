# Архитектура

## Компоненты

| Компонент | Назначение |
|---|---|
| `yandex-rclone-sync` | демон: наблюдение за файлами (`notify`), цикл по папкам, `rclone bisync`, запись `status.json` |
| `yandex-rclone-control` | CLI/JSON для трея, плазмоида и настроек |
| `yandex-rclone-link`, `-menu` | публичные ссылки из контекстного меню |
| `yandex-rclone-setup-oauth`, `-webdav` | подключение аккаунта |
| `yandex-rclone-tray` | индикатор: Linux SNI/AppIndicator, Windows (pystray / Win32 `Shell_NotifyIcon`), macOS menu bar |
| `plasmoid` `org.yandex.rclone` | виджет KDE Plasma 6 |
| установщик | Qt-мастер + движок этапов (`engine.sh`/`engine.py`) |

## Поток данных

```
локальные файлы ──(notify)──> flags/watch-dirty ──┐ (только изменившиеся папки)
                                                   ▼
config.json ──> sync (цикл) ──> rclone bisync ──> Яндекс.Диск
                    │
                    ├──> status.json ──> tray / plasmoid (control status)
                    ├──> logs/sync.log
                    ├──> flags/{pause,now,resync}
                    └──> skip.json, bisync/<slug>/
```

Наблюдатель (`notify`) следит за локальными папками; после дебаунса
`watchDebounceMs` он дописывает имена изменившихся папок в
`flags/watch-dirty`, и демон запускает `bisync` только для них. Пауза перед
частичным циклом папки адаптивная: `max(watchCooldownSeconds (по умолчанию
120 с), 2 × длительность последнего цикла этой папки)`. Полный цикл по всем папкам
запускается по интервалу `intervalSeconds` и по `flags/now` (ручной `sync`,
изменение настроек) и остаётся страховкой для изменений в облаке.
Параметр `watch: false` отключает наблюдение. Список папок облака берётся из
свежего `cloud-folders.json` (до часа), иначе — обычным листингом rclone.

Трей и плазмоид не читают внутреннее состояние напрямую: они вызывают
`control`, который печатает JSON. Это единый контракт для Python и Rust версий.

## Файлы состояния

| Путь | Назначение |
|---|---|
| `config.json` | настройки синхронизации (camelCase) |
| `status.json` | текущее состояние для индикатора |
| `flags/pause`, `flags/now`, `flags/resync` | управление демоном |
| `flags/watch-dirty` | изменившиеся локальные папки от наблюдателя |
| `skip.json` | файлы, исключённые после ошибок/недопустимых имён |
| `bisync/<slug>-<sha1[0:8]>/` | рабочие листинги `rclone bisync` |
| `cloud-folders.json` | кэш дерева папок облака |
| `.lock` | эксклюзивная блокировка демона |
| `logs/sync.log` | журнал |

Каталоги по ОС:

- Linux: `~/.config/yandex-rclone`, `~/.local/state/yandex-rclone`,
  `~/.local/share/yandex-rclone`, `~/.local/bin`;
- macOS: `~/Library/Application Support/yandex-rclone` (config/state/bin);
- Windows: `%APPDATA%\yandex-rclone`, `%LOCALAPPDATA%\yandex-rclone`,
  `%LOCALAPPDATA%\Programs\yandex-rclone`.

## Защиты демона

- `maxDelete` / `maxDeleteSize` — предел удалений за проход;
- `skipAfterFailures` — после N неудач файл исключается;
- недопустимые имена NTFS (`<>:"/\|?*`, хвостовые пробелы/точки) — `permanent`;
- `deleteEmptyFolders` — очистка облака при полной локальной очистке;
- watchdog `maxRunMinutes`/`stallMinutes` — прерывание зависших проходов;
- `trackRenamesStrategy` — `modtime` (по умолчанию, без md5 всех файлов) или `hash`
  (при `hash` — предупреждение в журнале и настройках);
- служба запускается с `Nice=10`, `IOSchedulingClass=idle`, `CPUWeight=50`,
  `IOWeight=50`;
- однократный авто-resync с маркером `.auto-resync-failed`;
- проверка `requireMount`, очистка stale-блокировок, файловый lock.

## Платформенные каталоги

```
python/
  installer/        Linux (engine.sh) + macOS (engine.py)
installer/
  windows/          Windows (build.ps1, Inno Setup, иконки)
```

Платформенный слой вынесен в `bin/yandex_rclone_platform.py`: блокировки,
служба, уведомления, буфер, пути, запуск компонентов, диалоги, контекстное меню.
Ядро (`sync`/`control`/`link`) не содержит ветвлений по ОС.

Общий Python-код — в `python/installer/` (`sync`, `control`, `platform`,
`engine.py`, `ui/*`, `menu`, `setup-*`); Windows-специфичная сборка —
в `installer/windows/` (`build.ps1`, `.iss`, иконки). Правила — в
[`../CONTRIBUTING.md`](../CONTRIBUTING.md).

## Обновления

`control check-update` запрашивает GitHub Releases API, сравнивает версию из
`installed.json` с последним тегом и кэширует результат в `update.json`.
Ежедневно демон запускает `check-update --if-due --auto` (если включён
`updateAutoCheck`) и один раз уведомляет о новой версии. Установка идёт только
по явному подтверждению: `control update --yes` запускает фоновый
`update-worker`, который скачивает `.run` в кэш, сверяет SHA-256 и версию и
вызывает установщик `--stage update` (конфиг и состояние не перезаписываются).

## Rust-порт

`rust/` повторяет Python-контракт: те же `config.json`, `status.json`, `flags/`,
`skip.json`, тот же slug каталогов bisync. Демон и CLI можно заменить
по отдельности; одновременно два демона не запускаются (общий lock).

Крейты: `core`, `sync`, `control`, `link`, `setup`, `tray`, `installer`,
`installer-gui`. Трей: Linux — SNI (`ksni`), Windows — Win32 `Shell_NotifyIcon`,
macOS — `tray-icon` + menu bar. Движок установщика реализован для Linux, macOS и
Windows; Finder Quick Action на macOS ставится как Automator workflow.

## Сборка и упаковка

```
python/installer/build-installer.sh  -> packaging/yandex-rclone-install-*.run
python/installer/build-mac.sh        -> packaging/build-mac/ (Python)
rust/packaging/build-linux-run.sh    -> packaging/rust/yandex-rclone-install-rust-*.run
rust/packaging/build-mac.sh          -> packaging/rust/build-mac-rust/
scripts/build-windows.ps1            -> installer/dist/Setup-*.exe
```

`manifest.json` фиксирует SHA256 файлов payload Linux-установщика; `packaging/`
исключён из git, контрольные суммы — в `packaging/SHA256SUMS`.
