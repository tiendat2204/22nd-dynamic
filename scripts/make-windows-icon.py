#!/usr/bin/env python3
"""Build the Windows app icon (app-win/res/app.ico) from the macOS master art.

    python scripts/make-windows-icon.py

Input : packaging/icon/AppIcon-1024.png
Output: app-win/res/app.ico  (16, 20, 24, 32, 40, 48, 64, 256 px)

The macOS master leaves a transparent margin around the squircle (room for the
system drop shadow). Windows icons are drawn edge to edge, so the master is
cropped to the opaque shape plus a little padding before it is scaled down.

Sizes below 256 px are stored as classic 32-bit BMP entries (maximum
compatibility with every shell version); the 256 px entry is PNG-compressed,
as Windows itself does. Needs Pillow (`pip install pillow`).
"""
import struct
import sys
from io import BytesIO
from pathlib import Path

from PIL import Image

SIZES = (16, 20, 24, 32, 40, 48, 64, 256)
PAD = 0.03  # fraction of the shape's width kept as transparent padding

root = Path(__file__).resolve().parent.parent
src = root / "packaging" / "icon" / "AppIcon-1024.png"
dst = root / "app-win" / "res" / "app.ico"


def square_crop(img: Image.Image) -> Image.Image:
    """Crop to the opaque shape (alpha > 200) plus padding, as a square."""
    alpha = img.getchannel("A").point(lambda a: 255 if a > 200 else 0)
    left, top, right, bottom = alpha.getbbox()
    side = max(right - left, bottom - top)
    pad = round(side * PAD)
    side += 2 * pad
    cx, cy = (left + right) / 2, (top + bottom) / 2
    box = (round(cx - side / 2), round(cy - side / 2), round(cx + side / 2), round(cy + side / 2))
    return img.crop(box)  # crop pads with transparent pixels if the box overshoots


def bmp_entry(img: Image.Image) -> bytes:
    """ICO image entry as DIB: BITMAPINFOHEADER + bottom-up BGRA + 1-bpp AND mask."""
    w, h = img.size
    px = img.tobytes("raw", "BGRA")
    rows = [px[y * w * 4:(y + 1) * w * 4] for y in range(h)]
    xor = b"".join(reversed(rows))
    header = struct.pack("<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, len(xor), 0, 0, 0, 0)
    mask_row = ((w + 31) // 32) * 4
    and_mask = b"\x00" * (mask_row * h)  # alpha channel carries the transparency
    return header + xor + and_mask


def png_entry(img: Image.Image) -> bytes:
    buf = BytesIO()
    img.save(buf, format="PNG", optimize=True)
    return buf.getvalue()


def main() -> int:
    master = Image.open(src).convert("RGBA")
    master = square_crop(master)
    entries = []
    for size in SIZES:
        scaled = master.resize((size, size), Image.LANCZOS)
        data = png_entry(scaled) if size >= 256 else bmp_entry(scaled)
        entries.append((size, data))

    out = bytearray(struct.pack("<HHH", 0, 1, len(entries)))
    offset = 6 + 16 * len(entries)
    for size, data in entries:
        dim = 0 if size >= 256 else size  # 0 means 256 in the directory
        out += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    for _, data in entries:
        out += data

    dst.parent.mkdir(parents=True, exist_ok=True)
    dst.write_bytes(bytes(out))
    print(f"wrote {dst.relative_to(root)} ({len(out)} bytes, sizes {', '.join(map(str, SIZES))})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
