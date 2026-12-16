# Сборка и запуск на Linux (KDE Plasma, Qt)

Проект: **Яндекс.Диск для Linux на Qt-мастере (PyQt6)**.
Мастер ставит и настраивает демон синхронизации `rclone bisync`, виджет KDE
Plasma 6 (или GTK-трей в других средах), пункт меню и сервисное меню Dolphin.
Это аналог Windows-установщика `Setup.exe` из `WINDOWS-BUILD.md`: один файл,
проверка окружения, выбор подключения и папок, обнаружение прежней версии,
интеграция в систему и удаление.

## 1. Что понадобится

| Компонент | Версия | Зачем |
|---|---|---|
| Kubuntu / Fedora KDE | 22.04+/24.04, F40+ | целевая система |
| Python | 3.10+ | движок, демон, мастер |
| PyQt6 | 6.4+ | Qt-интерфейс (`python3-pyqt6`) |
| rclone | 1.70+ | синхронизация и публичные ссылки |
| systemd | — | служба и автозапуск |
| kdialog | — | диалоги до установки Qt, резервный режим |

`python3-pyqt6` есть в репозиториях Kubuntu 24.04 (universe) и Fedora
(`python3-pyqt6`). Если пакета нет, установщик предложит поставить его через
`pkexec`, затем попробует отдельное окружение с PyQt6 из PyPI, затем перейдёт
в терминальный режим.

Проверка:

```sh
python3 -c 'import PyQt6.QtWidgets; print("Qt OK")'
rclone version
```

## 2. Сборка из исходников

Каталог Linux/macOS-ветки — `python/installer/` в монорепозитории:

```sh
bash scripts/build-linux.sh                 # из корня репозитория
# или напрямую:
bash python/installer/build-installer.sh
```

Скрипт:

1. проверяет `bash -n` движка и загрузчика, `py_compile` всех файлов мастера;
2. собирает payload: Qt-мастер, `engine.sh`, демон, трей, `control`, `link`,
   `menu`, плазмоид, иконки, шаблоны, README;
3. считает sha256 каждого файла и кладёт `manifest.json`;
4. склеивает `.run` (загрузчик + base64 payload) и проверяет распаковку.

Результат: `packaging/yandex-rclone-install-<версия>.run`.
Версия задаётся файлом `python/installer/VERSION`.

## 3. Установка

```sh
sh yandex-rclone-install-<версия>.run
```

Откроется Qt-мастер:

1. **Состояние** — ОС, Plasma, архитектура, найденная версия. Если программа уже
   стоит: «Обновить», «Удалить и установить заново», «Только удалить».
2. **Проверка системы** — таблица компонентов, кнопки «Проверить снова» и
   «Установить недостающие» (пакеты через pkexec, rclone — с rclone.org).
3. **Подключение** — OAuth встроенным приложением rclone, своим приложением
   Яндекс ID (Callback URI `http://127.0.0.1:53682/` копируется кнопкой) или
   WebDAV; уже настроенное подключение можно оставить.
4. **Локальная папка** — выбор, проверка прав и свободного места, точка
   монтирования для отдельного диска.
5. **Папки облака** — дерево с чекбоксами и поиском, «выбрать все», обновление
   списка из облака.
6. **Параметры** — интервал, наблюдение за файлами, конфликты, автозапуск, виджет панели.
7. **Интеграция** — пункт Dolphin (публичные ссылки), ярлык на рабочем столе.
8. **Установка** — прогресс и журнал, затем итог со статусом службы.

Параметры командной строки:

```sh
sh yandex-rclone-install-<версия>.run --help
sh yandex-rclone-install-<версия>.run --check            # JSON о системе
sh yandex-rclone-install-<версия>.run --cli              # терминальный мастер
sh yandex-rclone-install-<версия>.run --uninstall        # страница удаления
sh yandex-rclone-install-<версия>.run --cli --non-interactive \
    --local-root ~/YandexDisk --folders "Документы,Фото" --interval 10
```

## 4. Обновление и удаление

* Мастер сравнивает версию из `~/.local/share/yandex-rclone/installed.json`
  с версией установщика и предлагает обновление.
* Перед заменой файлов служба и `rclone` останавливаются; после — служба
  запускается снова, виджет при необходимости добавляется в панель.
* `config.json`, история bisync и исключения сохраняются (обновление).
  «Удалить и установить заново» очищает настройки синхронизации.
* Удаление: файлы, служба, виджет, пункт Dolphin, ярлык. Настройки, историю и
  локальные копии можно удалить отдельными галочками.

## 5. Проверка после установки

```sh
systemctl --user status yandex-rclone-sync
cat ~/.local/state/yandex-rclone/status.json
rclone check --size-only yandex:Downloads ~/Downloads
```

Ожидается: служба `active (running)`, все папки в `status.json` — `ok`,
`needsResync` пуст, в журнале нет `FAIL/STALL/TIMEOUT/ERROR`.

Журналы и настройки:

```
~/.local/state/yandex-rclone/logs/sync.log
~/.config/yandex-rclone/config.json
~/.config/rclone/rclone.conf
~/.local/share/yandex-rclone/installed.json
```

## 6. Если что-то не работает

| Симптом | Что делать |
|---|---|
| Мастер не открылся | запустить `sh …run --cli`; проверить `python3 -c 'import PyQt6'` |
| «Qt не установлен» и pkexec не сработал | `sudo apt install python3-pyqt6` (Kubuntu), `sudo dnf install python3-pyqt6` (Fedora) |
| Нет доступа к облаку | повторить подключение; при `410 Gone` встроенного OAuth создать своё приложение на oauth.yandex.ru |
| Публичные ссылки не работают | нужен OAuth-remote; WebDAV ссылки не умеет |
| Нет пункта в меню Dolphin | «Параметры» → интеграция, или `yandex-rclone-control link-menu on` |
| Виджета нет в панели | правый клик по панели → «Добавить виджеты», или `yandex-rclone-control add-to-panel` |
| Служба не стартует | `journalctl --user -u yandex-rclone-sync -n 50` |
| Первый проход долгий | это `--resync`: rclone строит списки с обеих сторон |
| Конфликты копятся | в параметрах включить авторазрешение или разобрать копии `*.conflict` |

## 7. Структура

```
python/
  installer/            Linux (engine.sh) + macOS (engine.py)
    loader.sh           загрузчик .run: распаковка, проверка, запуск Qt
    engine.sh           этапы установки (Linux)
    engine.py           этапы установки (macOS)
    bin/                демон, трей, control, link, menu, OAuth/WebDAV
    ui/                 Qt-мастер (PyQt6)
    share/, templates/  иконки, .desktop, служба, сервисное меню Dolphin
    macapp/, tools/     macOS .app и служебные скрипты
    build-installer.sh  сборка Linux .run
    build-mac.sh        сборка macOS-пакета
  plasmoid/             виджет Plasma 6
installer/
  windows/              Windows-сборка (build.ps1, Inno Setup, иконки)
  bin/                  трей-хелперы (tray_settings.py, yandex-rclone-tray)
rust/                   Rust-workspace (core, sync, control, link, ...)
scripts/                build/check-обёртки
docs/                   документация
packaging/              готовые артефакты (не коммитятся)
```

Этапы движка: `check`, `access`, `deps`, `oauth`, `webdav`, `folders`,
`install`, `uninstall`. Каждый этап печатает JSON-события (`step`, `log`,
`done`, `error`), поэтому Qt-мастер не дублирует логику установки.

## 8. Ограничения

* Fedora и чистая Kubuntu проверяются на реальных машинах; сборка ведётся на
  Ubuntu 24.04+/26.04 с Qt 6.
* Установщик не подписан; при скачивании из интернета проверяйте sha256.
* Для системных пакетов нужен polkit-агент (в KDE он есть по умолчанию).
* На не-KDE системах без pkexec используется `sudo` с графическим askpass
  (kdialog/zenity), иначе — терминальный режим.
