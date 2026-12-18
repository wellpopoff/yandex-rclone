#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""setup.py — сборка .app мастера установки для macOS (py2app).

    pip install pyqt6 py2app
    python setup.py py2app

Готовое приложение: dist/Установка Яндекс.Диска.app
"""
from __future__ import annotations

import os
import sys

from setuptools import setup

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "ui"))
sys.path.insert(0, os.path.join(HERE, "bin"))

try:
    VERSION = open(os.path.join(HERE, "VERSION"), encoding="utf-8").read().strip()
except OSError:
    VERSION = "2.0.14"

APP = [os.path.join("ui", "main.py")]
DATA_FILES = ["ui", "share", "templates", "doc", "bin", "engine.py", "VERSION"]

OPTIONS = {
    "argv_emulation": False,
    "packages": ["PyQt6"],
    "includes": ["engine_client", "pages", "widgets", "settings", "yandex_rclone_platform"],
    "excludes": ["tkinter"],
    "plist": {
        "CFBundleName": "Установка Яндекс.Диска",
        "CFBundleDisplayName": "Установка Яндекс.Диска",
        "CFBundleIdentifier": "com.yandex.rclone.installer",
        "CFBundleShortVersionString": VERSION,
        "CFBundleVersion": VERSION,
        "NSHighResolutionCapable": True,
    },
}

setup(
    name="YandexDiskInstaller",
    app=APP,
    data_files=DATA_FILES,
    options={"py2app": OPTIONS},
    setup_requires=["py2app"],
)
