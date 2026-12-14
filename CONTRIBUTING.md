# Участие в разработке

## Структура

Репозиторий — монорепо из двух платформенных веток Python и Rust-порта:

- `python/installer/` — Linux и macOS;
- `installer/windows/` — Windows-сборка (build.ps1, Inno Setup, иконки);
- `python/plasmoid/` — виджет KDE Plasma 6;
- `rust/` — Rust-workspace;
- `scripts/` — обёртки сборки и проверок;
- `docs/` — документация;
- `packaging/` — готовые артефакты, в git не попадают.

## Правила для Python-частей (Linux/macOS и Windows)

`python/installer/` и `installer/windows/` — **разные платформенные части**,
а не копии друг друга.

Общие файлы должны совпадать:

- `bin/yandex-rclone-sync`;
- `bin/yandex-rclone-control`;
- `bin/yandex_rclone_platform.py`;
- `bin/yandex-rclone-link`, `bin/yandex-rclone-tray-win`, `bin/tray_settings.py`;
- `share/`, `templates/`, `doc/`.

Платформенные файлы не сливать: `engine.py`, `ui/main.py`, `ui/engine_client.py`,
`ui/pages.py`, `setup-oauth`, `setup-webdav`, `bin/yandex-rclone-menu`.

При изменении общего файла перенесите его во вторую ветку и проверьте обе сборки.

## Проверки перед PR

```sh
bash scripts/check.sh
```

Дополнительно:

- Linux: `bash scripts/build-linux.sh` (результат в `packaging/`);
- Windows: `powershell -File scripts\build-windows.ps1 -SkipInno`;
- Rust: `cargo test --workspace --manifest-path rust/Cargo.toml`.

## Стиль

- Python: PEP 8, 4 пробела, UTF-8, LF; комментарии и сообщения — по-русски.
- Rust: `cargo fmt`, `cargo clippy` (по возможности).
- Shell: `bash -n`, `shellcheck` при наличии.
- Markdown: короткие абзацы, ссылки на `docs/`.

## Коммиты и релизы

- Бинарники (`*.exe`, `*.run`, `*.dmg`), `target/`, `build/`, `dist/`,
  `packaging/*` в git не коммитятся.
- Версия задаётся в `python/installer/VERSION`.
- Изменения фиксируйте в `CHANGELOG.md`.
- Релизы публикуются через GitHub Releases; `packaging/SHA256SUMS` — контрольные
  суммы артефактов.

## Лицензия

Отправляя PR, вы соглашаетесь с лицензией проекта GPL-2.0-or-later.
