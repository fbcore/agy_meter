"""Generate multi-resolution Windows icon (assets/agy_meter.ico)."""

from __future__ import annotations

import io
from pathlib import Path

from PIL import Image
from PySide6.QtCore import QBuffer, QIODevice, QRectF, Qt
from PySide6.QtGui import QColor, QGuiApplication, QPainter, QPen, QPixmap


def _render_frame(size: int) -> Image.Image:
    pm = QPixmap(size, size)
    pm.fill(Qt.transparent)
    p = QPainter(pm)
    p.setRenderHint(QPainter.Antialiasing)

    pad = size * 0.06
    disc_rect = QRectF(pad, pad, size - 2 * pad, size - 2 * pad)
    p.setPen(Qt.NoPen)
    p.setBrush(QColor("#0F172A"))
    p.drawEllipse(disc_rect)

    stroke = max(1.8, size * 0.115)
    ring_pad = pad + stroke * 0.9
    ring_rect = QRectF(ring_pad, ring_pad, size - 2 * ring_pad, size - 2 * ring_pad)
    p.setPen(QPen(QColor("#334155"), stroke))
    p.drawEllipse(ring_rect)

    arc_pen = QPen(QColor("#34D399"), stroke)
    arc_pen.setCapStyle(Qt.RoundCap)
    p.setPen(arc_pen)
    p.drawArc(ring_rect, 90 * 16, int(-0.76 * 360 * 16))

    dot_r = size * 0.15
    p.setPen(Qt.NoPen)
    p.setBrush(QColor("#38BDF8"))
    p.drawEllipse(QRectF(size / 2 - dot_r, size / 2 - dot_r, dot_r * 2, dot_r * 2))
    p.end()

    buf = QBuffer()
    buf.open(QIODevice.WriteOnly)
    pm.save(buf, "PNG")
    data = bytes(buf.data())
    buf.close()
    return Image.open(io.BytesIO(data)).convert("RGBA")


def main() -> int:
    app = QGuiApplication.instance() or QGuiApplication([])
    _ = app
    out_path = Path(__file__).resolve().parents[1] / "assets" / "agy_meter.ico"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    sizes = [256, 128, 64, 48, 32, 16]
    frames = [_render_frame(s) for s in sizes]
    frames[0].save(
        out_path,
        format="ICO",
        sizes=[(s, s) for s in sizes],
        append_images=frames[1:],
    )
    print(f"Generated {out_path} ({out_path.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
