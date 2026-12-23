"""Gambar ikon Sorot sendiri: lingkaran fokus teal, titik merah, kotak gelap.
Menghasilkan PNG dan ICO tanpa pustaka tambahan.
Pakai: python tools/make_icon.py [folder_keluaran]
"""
import math
import struct
import sys
import zlib
from pathlib import Path


def draw(size):
    rows = []
    center = size / 2.0
    corner = size * 0.22
    ring_r = size * 0.265
    ring_w = size * 0.058
    dot_r = size * 0.094
    for y in range(size):
        row = bytearray()
        for x in range(size):
            dx = x + 0.5 - center
            dy = y + 0.5 - center
            qx = abs(dx) - (center - corner)
            qy = abs(dy) - (center - corner)
            box_d = math.hypot(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - corner
            if box_d > 0:
                row += bytes((0, 0, 0, 0))
                continue
            dist = math.hypot(dx, dy)
            if abs(dist - ring_r) < ring_w / 2:
                row += bytes((45, 212, 191, 255))
            elif dist < dot_r:
                row += bytes((248, 113, 113, 255))
            else:
                row += bytes((26, 28, 38, 255))
        rows.append(bytes(row))
    return rows


def png_bytes(size):
    rows = draw(size)
    raw = b"".join(b"\x00" + r for r in rows)

    def chunk(tag, data):
        c = struct.pack(">I", len(data)) + tag + data
        return c + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def ico_bytes():
    sizes = [16, 32, 48, 64, 128, 256]
    images = [png_bytes(s) for s in sizes]
    header = struct.pack("<HHH", 0, 1, len(sizes))
    offset = len(header) + 16 * len(sizes)
    entries = b""
    for s, img in zip(sizes, images):
        entries += struct.pack(
            "<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(img), offset
        )
        offset += len(img)
    return header + entries + b"".join(images)


def main():
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(".")
    out.mkdir(parents=True, exist_ok=True)
    (out / "icon.png").write_bytes(png_bytes(256))
    (out / "icon.ico").write_bytes(ico_bytes())
    print(f"icon.png dan icon.ico ditulis ke {out}")


if __name__ == "__main__":
    main()
