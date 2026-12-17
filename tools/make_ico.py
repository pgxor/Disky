"""Packs the PNGs from tools/make_icon.ps1 into crates/disky-app/assets/disky.ico.

    python tools/make_ico.py

Every size is stored as PNG, which Windows supports from Vista on.
"""

import os
import struct

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ASSETS = os.path.join(ROOT, "crates", "disky-app", "assets")
SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]


def main():
    images = []
    for s in SIZES:
        with open(os.path.join(ASSETS, "icon", f"disky-{s}.png"), "rb") as f:
            images.append((s, f.read()))
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = b""
    for s, data in images:
        dim = 0 if s >= 256 else s
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    with open(os.path.join(ASSETS, "disky.ico"), "wb") as f:
        f.write(header + entries + b"".join(d for _, d in images))
    print(f"wrote disky.ico with {len(images)} sizes")


if __name__ == "__main__":
    main()
