#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Окно настроек yandex-rclone (PyQt6).

Запускается как `yandex-rclone-tray --settings` или `yandex-rclone-control settings`.
Заменяет прежний GTK-диалог настроек индикатора; используется на всех ОС.
"""
import json
import os
import shutil
import subprocess
from pathlib import Path

import yandex_rclone_platform as platform

try:
    from PyQt6.QtWidgets import (
        QApplication,
        QCheckBox,
        QComboBox,
        QDialog,
        QDialogButtonBox,
        QFileDialog,
        QFormLayout,
        QGroupBox,
        QHBoxLayout,
        QLabel,
        QLineEdit,
        QMessageBox,
        QPlainTextEdit,
        QPushButton,
        QSpinBox,
        QTabWidget,
        QVBoxLayout,
        QWidget,
    )
except ImportError:  # pragma: no cover - PyQt6 ставится установщиком
    QApplication = None

HOME = Path.home()
CONFIG = platform.config_dir() / "config.json"
STATE = platform.state_dir()
FLAGS = STATE / "flags"
SERVICE = "yandex-rclone-sync.service"
RCLONE = platform.find_rclone()

LINK_DEFAULTS = {
    "enabled": True,
    "copyToClipboard": True,
    "notify": True,
    "autoUpload": True,
    "remote": "",
}


def read_json(path, default):
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return default


def write_json(path, data):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")
    tmp.replace(path)


def load_cfg():
    cfg = read_json(CONFIG, {})
    return cfg if isinstance(cfg, dict) else {}


def notify(title, body):
    platform.notify(title, body)


def service_control(*args):
    return platform.service_control(*args)


def service_active():
    res = service_control("is-active", SERVICE)
    return bool(res and res.stdout.strip() == "active")


def service_enabled():
    res = service_control("is-enabled", SERVICE)
    return bool(res and res.stdout.strip() == "enabled")


def wake_daemon():
    FLAGS.mkdir(parents=True, exist_ok=True)
    (FLAGS / "now").write_text("настройки", encoding="utf-8")
    if not service_active():
        service_control("start", SERVICE)


def request_resync():
    FLAGS.mkdir(parents=True, exist_ok=True)
    (FLAGS / "resync").write_text(json.dumps("all"), encoding="utf-8")
    for name in ("pause", "now"):
        (FLAGS / name).unlink(missing_ok=True)
    service_control("start", SERVICE)
    (FLAGS / "now").write_text("1", encoding="utf-8")
    notify("Яндекс.Диск", "Запущена полная пересинхронизация всех папок.")


def open_log():
    log_path = STATE / "logs" / "sync.log"
    try:
        log_path.parent.mkdir(parents=True, exist_ok=True)
        log_path.touch(exist_ok=True)
    except OSError:
        pass
    platform.open_path(log_path)


def link_menu_status():
    if platform.IS_WINDOWS:
        return platform.windows_context_menu_status()
    return (HOME / ".local/share/kio/servicemenus/yandex-rclone-link.desktop").exists()


def apply_link_menu(enabled):
    try:
        platform.run_script("yandex-rclone-control", "link-menu",
                            "on" if enabled else "off",
                            capture_output=True, timeout=180)
    except (OSError, subprocess.TimeoutExpired):
        pass


def link_capability(cfg):
    links = cfg.get("links") if isinstance(cfg.get("links"), dict) else {}
    preferred = (str(links.get("remote") or "").strip(":")
                 or str(cfg.get("remote") or "yandex").strip(":") or "yandex")
    types = {}
    try:
        res = subprocess.run([RCLONE, "config", "dump"],
                             capture_output=True, encoding="utf-8", errors="replace", timeout=20)
        if res.returncode == 0:
            data = json.loads(res.stdout or "{}")
            if isinstance(data, dict):
                types = {name: str(value.get("type") or "")
                         for name, value in data.items() if isinstance(value, dict)}
    except (OSError, ValueError, subprocess.TimeoutExpired):
        types = {}
    if not types:
        return True, preferred, ""
    if types.get(preferred) == "yandex":
        return True, preferred, "yandex"
    for name, kind in sorted(types.items()):
        if kind == "yandex":
            return True, name, "yandex"
    return False, preferred, types.get(preferred, "")


class SettingsDialog(QDialog):
    def __init__(self, parent=None):
        super().__init__(parent)
        self.setWindowTitle("Яндекс.Диск — настройки")
        self.resize(720, 620)
        self.cfg = load_cfg()

        tabs = QTabWidget()
        tabs.addTab(self.page_main(), "Основное")
        tabs.addTab(self.page_conflicts(), "Конфликты")
        tabs.addTab(self.page_safety(), "Безопасность")
        tabs.addTab(self.page_excludes(), "Исключения")
        tabs.addTab(self.page_notifications(), "Уведомления")
        tabs.addTab(self.page_links(), "Ссылки")
        tabs.addTab(self.page_service(), "Служба")

        buttons = QDialogButtonBox(
            QDialogButtonBox.StandardButton.Save | QDialogButtonBox.StandardButton.Cancel)
        buttons.button(QDialogButtonBox.StandardButton.Save).setText("Сохранить")
        buttons.button(QDialogButtonBox.StandardButton.Cancel).setText("Отмена")
        buttons.accepted.connect(self.save)
        buttons.rejected.connect(self.reject)

        layout = QVBoxLayout(self)
        layout.addWidget(tabs)
        layout.addWidget(buttons)

    # ---------- вспомогательное ----------

    def _hint(self, text):
        label = QLabel(text)
        label.setWordWrap(True)
        label.setStyleSheet("color: #6b6b6b;")
        return label

    def _combo(self, options, current):
        combo = QComboBox()
        for value, label in options:
            combo.addItem(label, value)
        idx = combo.findData(current)
        combo.setCurrentIndex(idx if idx >= 0 else 0)
        return combo

    def _spin(self, low, high, step, value):
        spin = QSpinBox()
        spin.setRange(low, high)
        spin.setSingleStep(step)
        try:
            spin.setValue(int(value))
        except (TypeError, ValueError):
            spin.setValue(low)
        return spin

    # ---------- страницы ----------

    def page_main(self):
        cfg = self.cfg
        page = QWidget()
        form = QFormLayout(page)

        self.interval = self._spin(1, 1440, 1, int(cfg.get("intervalSeconds") or 600) // 60)
        form.addRow("Интервал проверки, минут:", self.interval)

        self.transfers = self._spin(1, 32, 1, cfg.get("transfers") or 8)
        form.addRow("Одновременных передач:", self.transfers)

        self.checkers = self._spin(1, 64, 1, cfg.get("checkers") or 16)
        form.addRow("Параллельных проверок:", self.checkers)

        self.tpslimit = self._spin(0, 50, 1, cfg.get("tpslimit") or 4)
        form.addRow("Запросов к API в секунду:", self.tpslimit)

        self.modify_window = QLineEdit(str(cfg.get("modifyWindow") or "2s"))
        form.addRow("Окно сравнения времени:", self.modify_window)

        self.bwlimit = QLineEdit(str(cfg.get("bwlimit") or ""))
        self.bwlimit.setPlaceholderText("пусто = без лимита, например 10M")
        form.addRow("Лимит скорости:", self.bwlimit)

        self.track_renames = QCheckBox("Отслеживать переименования файлов и папок")
        self.track_renames.setChecked(bool(cfg.get("trackRenames", True)))
        form.addRow(self.track_renames)

        self.empty_dirs = QCheckBox("Синхронизировать пустые папки")
        self.empty_dirs.setChecked(bool(cfg.get("createEmptyDirs", True)))
        form.addRow(self.empty_dirs)

        row = QHBoxLayout()
        self.local_root = QLineEdit(str(cfg.get("localRoot") or (HOME / "YandexDisk")))
        choose = QPushButton("Выбрать…")
        choose.clicked.connect(self.on_choose_folder)
        row.addWidget(self.local_root, 1)
        row.addWidget(choose)
        form.addRow("Локальный каталог:", row)

        self.require_mount = QLineEdit(str(cfg.get("requireMount") or ""))
        self.require_mount.setPlaceholderText("пусто = не проверять, например /Files")
        form.addRow("Точка монтирования:", self.require_mount)

        form.addRow(self._hint(
            "Интервал, число передач и лимит запросов применяются со следующего прохода. "
            "Запросов к API у Яндекса около 5 в секунду: 4 — безопасное значение."))
        return page

    def page_conflicts(self):
        cfg = self.cfg
        page = QWidget()
        form = QFormLayout(page)

        self.conflict = self._combo([
            ("newer", "Более новый файл"),
            ("older", "Более старый файл"),
            ("larger", "Файл большего размера"),
            ("smaller", "Файл меньшего размера"),
            ("path1", "Копия в облаке"),
            ("path2", "Локальная копия"),
            ("none", "Не разрешать автоматически"),
        ], cfg.get("conflictResolve") or "newer")
        form.addRow("Побеждает:", self.conflict)

        self.loser = self._combo([
            ("delete", "Удалить (в корзину Яндекса)"),
            ("num", "Переименовать: файл.conflict1"),
            ("pathname", "Переименовать с суффиксом"),
        ], cfg.get("conflictLoser") or "delete")
        form.addRow("Проигравший:", self.loser)

        self.suffix = QLineEdit(str(cfg.get("conflictSuffix") or "conflict"))
        form.addRow("Суффикс:", self.suffix)

        form.addRow(self._hint(
            "«Удалить» даёт ровно одну актуальную версию без дубликатов: при конфликте "
            "остаётся более свежий файл, а проигравший уходит в корзину облака (30 дней)."))
        return page

    def page_safety(self):
        cfg = self.cfg
        page = QWidget()
        form = QFormLayout(page)

        self.max_delete = self._spin(0, 100000, 10, cfg.get("maxDelete") or 100)
        form.addRow("Максимум удалений за проход:", self.max_delete)

        self.max_delete_size = QLineEdit(str(cfg.get("maxDeleteSize") or "1G"))
        self.max_delete_size.setPlaceholderText("например 1G, пусто = без ограничения")
        form.addRow("Максимум удаляемого объёма:", self.max_delete_size)

        self.max_lock = QLineEdit(str(cfg.get("maxLock") or "2m"))
        self.max_lock.setPlaceholderText("например 2m")
        form.addRow("Возраст блокировки bisync:", self.max_lock)

        self.skip_after = self._spin(1, 100, 1, cfg.get("skipAfterFailures") or 3)
        form.addRow("Попыток до исключения файла:", self.skip_after)

        form.addRow(self._hint(
            "Если файл в облаке повреждён и не скачивается, после указанного числа "
            "попыток он исключается из прохода, чтобы не блокировать всю папку."))
        return page

    def page_excludes(self):
        cfg = self.cfg
        page = QWidget()
        layout = QVBoxLayout(page)

        layout.addWidget(QLabel("Шаблоны исключений (по одному в строке):"))
        self.excludes_view = QPlainTextEdit()
        self.excludes_view.setPlainText("\n".join(cfg.get("excludes") or []))
        self.excludes_view.setMinimumHeight(230)
        layout.addWidget(self.excludes_view)

        presets_row = QHBoxLayout()
        presets = (
            ("Зависимости", ["**/node_modules/**", "**/.deps/**", "**/.deps-macos/**",
                             "**/.venv/**", "**/venv/**", "**/__pycache__/**", "**/*.pyc"]),
            ("Сборка", ["**/dist/**", "**/build/**", "**/_toolchain/**"]),
            ("Временные", ["~$*", ".~lock.*", "*.tmp", ".goutputstream-*",
                           ".DS_Store", "desktop.ini"]),
        )
        for label, patterns in presets:
            button = QPushButton(label)
            button.clicked.connect(lambda _c, p=patterns: self.add_patterns(p))
            presets_row.addWidget(button)
        presets_row.addStretch(1)
        layout.addLayout(presets_row)

        resync = QPushButton("Полная пересинхронизация")
        resync.clicked.connect(self.on_resync)
        layout.addWidget(resync)

        layout.addWidget(self._hint(
            "Зависимости и артефакты сборки не нужно хранить в облаке. "
            "После изменения списка будет выполнена полная пересинхронизация."))
        return page

    def page_notifications(self):
        cfg = self.cfg
        notify_cfg = cfg.get("notify") if isinstance(cfg.get("notify"), dict) else {}
        page = QWidget()
        layout = QVBoxLayout(page)

        self.notify_done = QCheckBox("Сообщать о завершении синхронизации")
        self.notify_done.setChecked(bool(notify_cfg.get("done", True)))
        layout.addWidget(self.notify_done)

        self.notify_errors = QCheckBox("Сообщать об ошибках")
        self.notify_errors.setChecked(bool(notify_cfg.get("errors", True)))
        layout.addWidget(self.notify_errors)

        self.notify_conflicts = QCheckBox("Сообщать о конфликтах")
        self.notify_conflicts.setChecked(bool(notify_cfg.get("conflicts", True)))
        layout.addWidget(self.notify_conflicts)

        layout.addWidget(self._hint(
            "Уведомления показываются через системный центр сообщений. "
            "Кнопка «Передать на другой ПК» всегда сообщает о завершении."))
        layout.addStretch(1)
        return page

    def page_links(self):
        cfg = self.cfg
        links = cfg.get("links") if isinstance(cfg.get("links"), dict) else {}
        links = {**LINK_DEFAULTS, **{k: v for k, v in links.items() if k in LINK_DEFAULTS}}
        page = QWidget()
        form = QFormLayout(page)

        self.links_enabled = QCheckBox("Показывать пункт «Яндекс.Диск» в контекстном меню")
        self.links_enabled.setChecked(bool(links.get("enabled", True)))
        form.addRow(self.links_enabled)

        self.links_clipboard = QCheckBox("Копировать ссылку в буфер обмена")
        self.links_clipboard.setChecked(bool(links.get("copyToClipboard", True)))
        form.addRow(self.links_clipboard)

        self.links_notify = QCheckBox("Показывать уведомление о результате")
        self.links_notify.setChecked(bool(links.get("notify", True)))
        form.addRow(self.links_notify)

        self.links_auto_upload = QCheckBox("Загружать в облако, если файл ещё не синхронизирован")
        self.links_auto_upload.setChecked(bool(links.get("autoUpload", True)))
        form.addRow(self.links_auto_upload)

        self.links_remote = QLineEdit(str(links.get("remote") or ""))
        self.links_remote.setPlaceholderText("например yandex-oauth")
        form.addRow("Remote для ссылок (необязательно):", self.links_remote)

        available, remote, kind = link_capability(cfg)
        if available:
            status = f"Публичные ссылки: доступны (remote: {remote})."
        else:
            status = (f"Публичные ссылки: недоступны — подключение «{remote}» "
                      f"типа «{kind}» не умеет их создавать. Нужен OAuth-remote.")
        form.addRow(self._hint(status))
        return page

    def page_service(self):
        cfg = self.cfg
        page = QWidget()
        form = QFormLayout(page)

        self.autostart = QCheckBox("Запускать службу синхронизации при входе")
        self.autostart.setChecked(service_enabled())
        form.addRow(self.autostart)

        box = QHBoxLayout()
        restart = QPushButton("Перезапустить службу")
        restart.clicked.connect(self.on_restart)
        open_log_btn = QPushButton("Открыть журнал")
        open_log_btn.clicked.connect(lambda *_: open_log())
        box.addWidget(restart)
        box.addWidget(open_log_btn)
        box.addStretch(1)
        form.addRow(box)

        try:
            version = subprocess.run([RCLONE, "version"], capture_output=True,
                                     encoding="utf-8", errors="replace", timeout=10).stdout.splitlines()[0]
        except (OSError, subprocess.TimeoutExpired, IndexError):
            version = "rclone не найден"
        info = (f"rclone: {version}\n"
                f"Каталог: {cfg.get('localRoot')}\n"
                f"Папок в синхронизации: {len(cfg.get('folders') or [])}\n"
                f"Настройки: {CONFIG}")
        form.addRow(self._hint(info))
        return page

    # ---------- действия ----------

    def add_patterns(self, patterns):
        existing = [line.strip() for line in self.excludes_view.toPlainText().splitlines()
                    if line.strip()]
        for pattern in patterns:
            if pattern not in existing:
                existing.append(pattern)
        self.excludes_view.setPlainText("\n".join(existing))

    def on_choose_folder(self):
        start = self.local_root.text().strip() or str(HOME)
        chosen = QFileDialog.getExistingDirectory(self, "Локальный каталог синхронизации", start)
        if chosen:
            self.local_root.setText(chosen)

    def on_restart(self):
        service_control("restart", SERVICE)
        notify("Яндекс.Диск", "Служба перезапущена.")

    def on_resync(self):
        answer = QMessageBox.question(
            self, "Пересинхронизация",
            "Пересинхронизировать все папки?\n\n"
            "rclone заново построит список файлов с обеих сторон. "
            "Данные не удаляются, но проход может быть долгим.",
            QMessageBox.StandardButton.Ok | QMessageBox.StandardButton.Cancel,
            QMessageBox.StandardButton.Cancel)
        if answer == QMessageBox.StandardButton.Ok:
            request_resync()

    # ---------- сохранение ----------

    def save(self):
        cfg = load_cfg()
        old_excludes = list(cfg.get("excludes") or [])
        old_root = cfg.get("localRoot")

        cfg["intervalSeconds"] = int(self.interval.value()) * 60
        cfg["transfers"] = int(self.transfers.value())
        cfg["checkers"] = int(self.checkers.value())
        cfg["tpslimit"] = int(self.tpslimit.value())
        cfg["modifyWindow"] = self.modify_window.text().strip() or "2s"
        cfg["bwlimit"] = self.bwlimit.text().strip()
        cfg["trackRenames"] = self.track_renames.isChecked()
        cfg["createEmptyDirs"] = self.empty_dirs.isChecked()
        cfg["requireMount"] = self.require_mount.text().strip()

        root = self.local_root.text().strip()
        if root:
            cfg["localRoot"] = root

        cfg["conflictResolve"] = self.conflict.currentData() or "newer"
        cfg["conflictLoser"] = self.loser.currentData() or "delete"
        cfg["conflictSuffix"] = self.suffix.text().strip() or "conflict"

        cfg["maxDelete"] = int(self.max_delete.value())
        cfg["maxDeleteSize"] = self.max_delete_size.text().strip()
        cfg["maxLock"] = self.max_lock.text().strip()
        cfg["skipAfterFailures"] = int(self.skip_after.value())

        cfg["excludes"] = [line.strip() for line in self.excludes_view.toPlainText().splitlines()
                           if line.strip()]

        cfg["notify"] = {
            "done": self.notify_done.isChecked(),
            "errors": self.notify_errors.isChecked(),
            "conflicts": self.notify_conflicts.isChecked(),
        }

        cfg["links"] = {
            "enabled": self.links_enabled.isChecked(),
            "copyToClipboard": self.links_clipboard.isChecked(),
            "notify": self.links_notify.isChecked(),
            "autoUpload": self.links_auto_upload.isChecked(),
            "remote": self.links_remote.text().strip(),
        }

        write_json(CONFIG, cfg)
        Path(cfg["localRoot"]).expanduser().mkdir(parents=True, exist_ok=True)

        if bool(cfg["links"]["enabled"]) != link_menu_status():
            apply_link_menu(bool(cfg["links"]["enabled"]))

        want_autostart = self.autostart.isChecked()
        if want_autostart and not service_enabled():
            service_control("enable", SERVICE)
        elif not want_autostart and service_enabled():
            service_control("disable", SERVICE)

        filters_changed = old_excludes != cfg["excludes"]
        if old_root and old_root != cfg["localRoot"]:
            for path in (STATE / "bisync").glob("*"):
                shutil.rmtree(path, ignore_errors=True)
            for path in (STATE / "first-run").glob("*.done"):
                path.unlink(missing_ok=True)
            filters_changed = True

        if filters_changed:
            FLAGS.mkdir(parents=True, exist_ok=True)
            (FLAGS / "resync").write_text(json.dumps("all"), encoding="utf-8")

        wake_daemon()
        message = "Настройки сохранены. Применятся со следующего прохода."
        if filters_changed:
            message += " Изменены фильтры — будет полная пересинхронизация."
        notify("Яндекс.Диск", message)
        self.accept()


def run_settings() -> int:
    if QApplication is None:
        print("PyQt6 не установлен (pip install pyqt6)", file=__import__("sys").stderr)
        platform.win_error("Яндекс.Диск", "Не установлен PyQt6 — окно настроек недоступно.")
        return 1
    app = QApplication.instance() or QApplication([])
    dialog = SettingsDialog()
    dialog.exec()
    return 0


if __name__ == "__main__":
    import sys
    sys.exit(run_settings())
