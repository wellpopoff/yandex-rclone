#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Окно настроек Яндекс.Диска (Qt, страница «Параметры»).

Запускается лаунчером `yandex-rclone-settings` как
``python3 ui/main.py --options``. Сохраняет изменения через
``yandex-rclone-control set-config`` (единый источник истины), а переключатели
автозапуска и Finder — командами ``autostart`` и ``link-menu``.
"""
from __future__ import annotations

import json
import os
import subprocess
import sys

from PyQt6.QtCore import Qt
from PyQt6.QtWidgets import (
    QCheckBox,
    QComboBox,
    QDialog,
    QDialogButtonBox,
    QFormLayout,
    QGroupBox,
    QHBoxLayout,
    QLabel,
    QMessageBox,
    QPushButton,
    QRadioButton,
    QVBoxLayout,
)

IS_MACOS = sys.platform == "darwin"


def _platform(payload: str):
    sys.path.insert(0, os.path.join(payload, "bin"))
    try:
        import yandex_rclone_platform as platform  # noqa: PLC0415
        return platform
    except Exception:  # noqa: BLE001
        return None


class SettingsDialog(QDialog):
    def __init__(self, payload: str, prefix: str = "", parent=None):
        super().__init__(parent)
        self.payload = payload
        self.prefix = prefix or os.path.expanduser("~")
        self.platform = _platform(payload)
        self.setWindowTitle("Яндекс.Диск — настройки")
        self.setMinimumWidth(520)

        self.config_path = self._config_path()
        self.control = self._control_path()
        self.cfg = self._read_config()

        self.interval = QComboBox()
        for minutes in (5, 10, 15, 30, 60):
            self.interval.addItem(f"{minutes} минут", minutes * 60)

        conflict_box = QGroupBox("Конфликты")
        self.conflict_auto = QRadioButton("Разрешать автоматически: побеждает более свежий файл")
        self.conflict_keep = QRadioButton("Не разрешать: сохранять обе копии рядом")
        cfl = QVBoxLayout(conflict_box)
        cfl.addWidget(self.conflict_auto)
        cfl.addWidget(self.conflict_keep)

        integration = QGroupBox("Интеграция")
        self.autostart = QCheckBox("Запускать синхронизацию при входе в систему")
        self.finder = QCheckBox("Пункт «Яндекс.Диск — ссылка» в Finder (публичные ссылки)")
        ifl = QVBoxLayout(integration)
        ifl.addWidget(self.autostart)
        ifl.addWidget(self.finder)

        root = str(self.cfg.get("localRoot") or "")
        folders = self.cfg.get("folders") or []
        info = QLabel(
            f"<b>Локальная папка:</b> <code>{root}</code><br>"
            f"<b>Папок облака:</b> {len(folders)}<br>"
            f"<span style='color:#666'>Набор папок меняется в мастере установки.</span>")
        info.setWordWrap(True)

        row = QHBoxLayout()
        row.addWidget(QLabel("Интервал проверки:"))
        row.addWidget(self.interval)
        row.addStretch(1)

        buttons = QDialogButtonBox(
            QDialogButtonBox.StandardButton.Save | QDialogButtonBox.StandardButton.Cancel)
        buttons.button(QDialogButtonBox.StandardButton.Save).setText("Сохранить")
        buttons.button(QDialogButtonBox.StandardButton.Cancel).setText("Отмена")
        buttons.accepted.connect(self._save)
        buttons.rejected.connect(self.reject)

        layout = QVBoxLayout(self)
        layout.addWidget(info)
        layout.addLayout(row)
        layout.addWidget(conflict_box)
        layout.addWidget(integration)
        reopen = QPushButton("Открыть папку настроек")
        reopen.clicked.connect(self._open_config_dir)
        layout.addWidget(reopen, alignment=Qt.AlignmentFlag.AlignLeft)
        layout.addStretch(1)
        layout.addWidget(buttons)

        self._load()

    # ---- пути и чтение ----
    def _config_path(self) -> str:
        if self.platform:
            return str(self.platform.config_dir() / "config.json")
        if IS_MACOS:
            return os.path.join(self.prefix, "Library", "Application Support",
                                "yandex-rclone", "config.json")
        return os.path.join(self.prefix, ".config", "yandex-rclone", "config.json")

    def _control_path(self) -> str:
        if self.platform:
            path = self.platform.bindir() / "yandex-rclone-control"
            if path.exists():
                return str(path)
        return os.path.join(self.prefix, ".local", "bin", "yandex-rclone-control")

    def _read_config(self) -> dict:
        try:
            with open(self.config_path, encoding="utf-8") as fh:
                data = json.load(fh)
            return data if isinstance(data, dict) else {}
        except (OSError, ValueError):
            return {}

    def _load(self) -> None:
        seconds = int(self.cfg.get("intervalSeconds") or 600)
        index = self.interval.findData(seconds)
        self.interval.setCurrentIndex(index if index >= 0 else 1)
        resolve = str(self.cfg.get("conflictResolve") or "none")
        self.conflict_auto.setChecked(resolve != "none")
        self.conflict_keep.setChecked(resolve == "none")
        integ = self.cfg.get("integration") or {}
        self.autostart.setChecked(integ.get("autostart", "on") != "off")
        finder = integ.get("finder", integ.get("dolphin", "on"))
        self.finder.setChecked(finder != "off")

    # ---- сохранение ----
    def _run_control(self, *args, timeout: int = 120) -> None:
        try:
            subprocess.run([sys.executable or "python3", self.control, *args],
                           capture_output=True, text=True, timeout=timeout)
        except (OSError, subprocess.TimeoutExpired):
            pass

    def _save(self) -> None:
        interval = int(self.interval.currentData())
        resolve = "newer" if self.conflict_auto.isChecked() else "none"
        integ = dict(self.cfg.get("integration") or {})
        integ["autostart"] = "on" if self.autostart.isChecked() else "off"
        integ["finder"] = "on" if self.finder.isChecked() else "off"
        values = {
            "intervalSeconds": interval,
            "conflictResolve": resolve,
            "conflictLoser": "pathname" if resolve == "newer" else "pathname",
            "integration": integ,
        }
        if os.path.exists(self.control):
            self._run_control("set-config", json.dumps(values, ensure_ascii=False))
            self._run_control("autostart", "on" if self.autostart.isChecked() else "off")
            self._run_control("link-menu", "on" if self.finder.isChecked() else "off")
        else:
            cfg = dict(self.cfg)
            cfg.update(values)
            try:
                os.makedirs(os.path.dirname(self.config_path), exist_ok=True)
                with open(self.config_path, "w", encoding="utf-8") as fh:
                    json.dump(cfg, fh, ensure_ascii=False, indent=2)
                    fh.write("\n")
            except OSError as exc:
                QMessageBox.critical(self, "Настройки", f"Не удалось сохранить: {exc}")
                return
        self.accept()

    def _open_config_dir(self) -> None:
        target = os.path.dirname(self.config_path)
        if self.platform:
            self.platform.open_path(target)
        elif IS_MACOS:
            subprocess.Popen(["open", target])
        else:
            subprocess.Popen(["xdg-open", target])
