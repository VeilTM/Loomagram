"""Значки Loomagram («Петля», чёрно-белый) из одного описания: python scripts/make-icons.py"""
import struct
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BG = (14, 14, 16)
RINGS = [(76, 100, 1.0), (124, 100, 0.72)]  # в квадрате 200x200: центр и непрозрачность
OUTER, INNER = 48, 24


def clamp(v):
    return 0.0 if v < 0 else 1.0 if v > 1 else v


def pixels(size, shape, scale):
    """shape: square (скруглённый квадрат), circle или none (прозрачный фон); scale — доля знака."""
    unit = size / 200
    rows = []
    for py in range(size):
        row = bytearray([0])
        for px in range(size):
            x, y = (px + 0.5) / unit, (py + 0.5) / unit
            if shape == "square":
                qx, qy = max(abs(x - 100) - 52, 0), max(abs(y - 100) - 52, 0)
                back = clamp(0.5 - ((qx * qx + qy * qy) ** 0.5 - 48) * unit)
            elif shape == "circle":
                back = clamp(0.5 - (((x - 100) ** 2 + (y - 100) ** 2) ** 0.5 - 100) * unit)
            else:
                back = 0.0
            mx, my = 100 + (x - 100) / scale, 100 + (y - 100) / scale
            white = 0.0
            for cx, cy, opacity in RINGS:
                d = ((mx - cx) ** 2 + (my - cy) ** 2) ** 0.5
                cover = clamp(0.5 - max(d - OUTER, INNER - d) * unit * scale) * opacity
                white = cover + white * (1 - cover)
            alpha = white + back * (1 - white)
            if alpha <= 0:
                row += bytes(4)
                continue
            color = [round((255 * white + c * back * (1 - white)) / alpha) for c in BG]
            row += bytes(color + [round(alpha * 255)])
        rows.append(bytes(row))
    return b"".join(rows)


def png(size, shape="square", scale=1.0):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    head = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(pixels(size, shape, scale), 9)) + chunk(b"IEND", b"")


def ico(sizes):
    images = [png(s) for s in sizes]
    offset = 6 + 16 * len(sizes)
    table = b""
    for size, data in zip(sizes, images):
        table += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    return struct.pack("<HHH", 0, 1, len(sizes)) + table + b"".join(images)


def main():
    (ROOT / "src/main/icon.png").write_bytes(png(256))
    (ROOT / "src/web/icon.png").write_bytes(png(512))
    (ROOT / "build/icon.png").write_bytes(png(512))
    (ROOT / "client-rs/icon.ico").write_bytes(ico([16, 24, 32, 48, 64, 128, 256]))
    res = ROOT / "client-rs/android/app/src/main/res"
    for density, factor in [("mdpi", 1), ("hdpi", 1.5), ("xhdpi", 2), ("xxhdpi", 3), ("xxxhdpi", 4)]:
        folder = res / f"mipmap-{density}"
        (folder / "ic_launcher.png").write_bytes(png(int(48 * factor)))
        (folder / "ic_launcher_round.png").write_bytes(png(int(48 * factor), "circle", 0.9))
        # у адаптивного значка края обрезаются: знак уменьшен, фон задан цветом
        (folder / "ic_launcher_foreground.png").write_bytes(png(int(108 * factor), "none", 0.72))
    rings = "".join(f'<circle cx="{x}" cy="{y}" r="36" stroke-opacity="{o}"/>' for x, y, o in RINGS)
    (ROOT / "docs/logo/loomagram.svg").write_text(
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 200"><rect width="200" height="200" rx="48" fill="#0e0e10"/>'
        f'<g fill="none" stroke="#fff" stroke-width="24">{rings}</g></svg>\n',
        encoding="utf-8",
    )


if __name__ == "__main__":
    main()
