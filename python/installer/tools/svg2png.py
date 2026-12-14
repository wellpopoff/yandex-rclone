#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""svg2png.py — растрирование SVG-иконок в PNG для rumps (NSStatusItem).

NSImage на macOS не умеет SVG, поэтому иконки индикатора готовятся как PNG
на этапе сборки. Сначала пробуем PyQt6.QtSvg (уже нужен для мастера), затем
rsvg-convert / cairosvg.
"""
from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

SIZES = (22, 44)  # 22pt @1x и 44px @2x
_APP = None


def convert_pyqt(src: Path, dst: Path, size: int) -> bool:
    global _APP
    try:
        os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
        from PyQt6.QtCore import Qt
        from PyQt6.QtGui import QGuiApplication, QImage, QPainter
        from PyQt6.QtSvg import QSvgRenderer
    except Exception:  # noqa: BLE001
        return False
    if _APP is None:
        _APP = QGuiApplication.instance() or QGuiApplication([])
    renderer = QSvgRenderer(str(src))
    if not renderer.isValid():
        return False
    image = QImage(size, size, QImage.Format.Format_ARGB32)
    image.fill(Qt.GlobalColor.transparent)
    painter = QPainter(image)
    renderer.render(painter)
    painter.end()
    return image.save(str(dst), "PNG")


def convert_cli(src: Path, dst: Path, size: int) -> bool:
    rsvg = shutil.which("rsvg-convert")
    if rsvg:
        res = subprocess.run([rsvg, "-w", str(size), "-h", str(size), "-o", str(dst), str(src)],
                             capture_output=True)
        return res.returncode == 0 and dst.exists()
    try:
        import cairosvg  # noqa: PLC0415
        cairosvg.svg2png(url=str(src), write_to=str(dst),
                         output_width=size, output_height=size)
        return dst.exists()
    except Exception:  # noqa: BLE001
        return False


def convert_qlmanage(src: Path, dst: Path, size: int) -> bool:
    """Quick Look на macOS рендерит SVG в PNG без сторонних библиотек."""
    if not shutil.which("qlmanage"):
        return False
    with tempfile.TemporaryDirectory() as tmp:
        subprocess.run(["qlmanage", "-t", "-s", str(size), "-o", tmp, str(src)],
                       capture_output=True)
        produced = Path(tmp) / (src.name + ".png")
        if produced.exists():
            shutil.copyfile(produced, dst)
            return True
    return False


def main(argv) -> int:
    if len(argv) < 2:
        print("usage: svg2png.py SRC_DIR DST_DIR [SIZE]")
        return 2
    src_dir = Path(argv[0])
    dst_dir = Path(argv[1])
    size = int(argv[2]) if len(argv) > 2 else 44
    dst_dir.mkdir(parents=True, exist_ok=True)
    made = 0
    missing = []
    for svg in sorted(src_dir.glob("*.svg")):
        dst = dst_dir / (svg.stem + ".png")
        if (convert_pyqt(svg, dst, size)
                or convert_cli(svg, dst, size)
                or convert_qlmanage(svg, dst, size)):
            made += 1
        else:
            missing.append(svg.name)
    print(f"svg2png: {made} иконок -> {dst_dir}")
    if missing:
        print("не удалось: " + ", ".join(missing), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
