#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""setup-tray.py — сборка .app индикатора (menu bar) для macOS (py2app).

    pip install rumps py2app
    python setup-tray.py py2app

Готовое приложение: dist/Яндекс.Диск.app (LSUIElement — без иконки в Dock).
"""
from __future__ import annotations

import os
import sys

from setuptools import setup

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "bin"))

try:
    VERSION = open(os.path.join(HERE, "VERSION"), encoding="utf-8").read().strip()
except OSError:
    VERSION = "2.0.11"

APP = [os.path.join("bin", "yandex-rclone-tray-macos")]
DATA_FILES = [os.path.join("bin", "yandex_rclone_platform.py")]

OPTIONS = {
    "argv_emulation": False,
    "includes": ["rumps", "yandex_rclone_platform"],
    "plist": {
        "CFBundleName": "Яндекс.Диск",
        "CFBundleDisplayName": "Яндекс.Диск",
        "CFBundleIdentifier": "com.yandex.rclone.tray",
        "CFBundleShortVersionString": VERSION,
        "CFBundleVersion": VERSION,
        "LSUIElement": True,
        "NSHighResolutionCapable": True,
    },
}

setup(
    name="YandexDiskTray",
    app=APP,
    data_files=DATA_FILES,
    options={"py2app": OPTIONS},
    setup_requires=["py2app"],
)
