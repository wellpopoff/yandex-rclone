# Участие в разработке

## Структура

Репозиторий — монорепо: Python-части (Linux, macOS, Windows) и Rust-порт:

- `python/installer/` — Linux и macOS;
- `installer/windows/` — Windows-сборка (build.ps1, Inno Setup, иконки);
- `installer/bin/` — трей-хелперы (tray_settings.py, yandex-rclone-tray);
- `python/plasmoid/` — виджет KDE Plasma 6;
- `rust/` — Rust-workspace;
- `scripts/` — обёртки сборки и проверок;
- `docs/` — документация;
- `packaging/` — готовые артефакты, в git не попадают.

## Правила для Python-частей

Общий Python-код (демон, `control`, `link`, `menu`, `setup-*`, `platform`,
Qt-мастер `ui/`, `engine.py`, `share/`, `templates/`, `doc/`) лежит в
`python/installer/` и используется всеми ОС.

Windows-специфичная сборка — в `installer/windows/` (`build.ps1`,
`YandexDiskRclone.iss`, `icons/`, `make_icons.py`); трей-хелперы — в
`installer/bin/` (`tray_settings.py`, `yandex-rclone-tray`).

Не держите копии общих файлов в `installer/windows/`: источник истины один —
`python/installer/`. При изменении общего файла проверьте Linux- и Windows-сборку.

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
