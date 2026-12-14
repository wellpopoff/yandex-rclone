#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Генерация PNG/ICO-иконок из SVG для сборки Windows.

Rasterization: PyQt6 (QSvgRenderer) — не требует нативных cairo-библиотек,
которые нужны cairosvg на Windows. ICO собирается через Pillow.

Требует: pip install pyqt6 pillow
Результат: installer/windows/icons/*.png и *.ico
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent  # installer/
SRC = ROOT / "share" / "icons"
OUT = ROOT / "windows" / "icons"

SIZES = [16, 22, 24, 32, 48, 64, 128, 256]


def svg_to_png(svg: Path, png: Path, size: int = 256) -> bool:
    """Rasterize SVG → PNG. PyQt6, при недоступности — cairosvg."""
    try:
        from PyQt6.QtCore import QSize, Qt  # noqa: F401
        from PyQt6.QtGui import QImage, QPainter
        from PyQt6.QtSvg import QSvgRenderer
        from PyQt6.QtWidgets import QApplication
        app = QApplication.instance() or QApplication([])  # noqa: F841
        renderer = QSvgRenderer(str(svg))
        image = QImage(size, size, QImage.Format.Format_ARGB32)
        image.fill(0)
        painter = QPainter(image)
        renderer.render(painter)
        painter.end()
        return image.save(str(png))
    except Exception:  # noqa: BLE001
        pass
    try:
        import cairosvg
        cairosvg.svg2png(url=str(svg), write_to=str(png),
                         output_width=size, output_height=size)
        return True
    except Exception:  # noqa: BLE001
        return False


def main() -> int:
    try:
        from PIL import Image
    except ImportError:
        print("нужен Pillow: pip install pillow")
        return 1

    OUT.mkdir(parents=True, exist_ok=True)
    ok_count = 0
    for svg in sorted(SRC.glob("*.svg")):
        stem = svg.stem
        png = OUT / f"{stem}.png"
        if not svg_to_png(svg, png, 256):
            print(f"  ! не удалось растеризовать {svg.name}")
            continue
        img = Image.open(png)
        ico = OUT / f"{stem}.ico"
        img.save(ico, format="ICO", sizes=[(s, s) for s in SIZES])
        print(f"  {stem}: png + ico")
        ok_count += 1
    if ok_count == 0:
        print("не удалось собрать ни одной иконки")
        return 1
    print(f"иконки готовы: {OUT}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
