"""Regenerate the base pack's 32-pixel block tiles with Python alone."""

import random
import struct
import zlib
from math import isqrt
from pathlib import Path

OUTPUT = Path(__file__).resolve().parents[1] / "assets/content/base/textures/block"
SIZE = 32
COLORS = {
    "dirt": (135, 89, 57),
    "stone": (130, 134, 140),
    "cobblestone": (113, 119, 124),
    "grass_top": (102, 158, 60),
    "grass_side": (135, 89, 57),
    "sand": (230, 206, 145),
    "gravel": (139, 131, 126),
    "planks": (193, 142, 81),
    "log_top": (204, 159, 94),
    "log_side": (109, 72, 42),
    "bricks": (172, 75, 53),
}


def chunk(tag, data):
    """Frame a PNG chunk with a big-endian length and checksum."""
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))


def tile(name, rng):
    """Layer fine noise over larger material patterns in a single RGBA tile."""
    rows = bytearray()
    # A coarser grid gives neighboring pixels shared patches of light and dark.
    patches = [[rng.randint(-14, 14) for _ in range(16)] for _ in range(16)]
    fringe = [rng.randint(7, 11) for _ in range(SIZE)]
    for y in range(SIZE):
        rows.append(0)  # No PNG filter.
        for x in range(SIZE):
            color = COLORS[name]
            shade = rng.randint(-10, 10) + patches[y // 2][x // 2]
            if name == "grass_side":
                if y < fringe[x]:
                    color = COLORS["grass_top"]
                elif y == fringe[x]:
                    shade -= 25
            elif name == "log_top":
                dx, dy = x - 15, y - 16
                radius = isqrt(dx * dx + dy * dy)
                if min(x, y, 31 - x, 31 - y) < 3:
                    color = COLORS["log_side"]
                elif radius % 4 == 0:
                    shade -= 44
            elif name == "log_side":
                shade += (0, 14, -28, -10, 12, 18, -14, -8)[x % 8]
            elif name == "planks":
                if y % 8 == 0 or (x + 16 * (y // 8)) % 32 == 0:
                    shade -= 63
                elif y % 8 == 1:
                    shade += 24
                else:
                    shade += patches[y // 2][x // 8]
            elif name in ("bricks", "cobblestone"):
                width = 16 if name == "bricks" else 8
                # Offset alternating courses; bevel the exposed top edges.
                u, v = (x + width // 2 * (y // 8)) % width, y % 8
                if not u or not v or (width == 8 and u in (1, 7) and v in (1, 7)):
                    color = (192, 173, 151) if name == "bricks" else (66, 70, 74)
                elif v == 1 or u == 1:
                    shade += 25
                elif v == 7 or u == width - 1:
                    shade -= 21
            elif name == "gravel":
                shade += 3 * patches[y // 2][x // 2]
            elif name == "sand":
                shade //= 2
            rows.extend(max(0, min(255, c + shade)) for c in color)
            rows.append(255)

    header = struct.pack(">IIBBBBB", SIZE, SIZE, 8, 6, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


if __name__ == "__main__":
    OUTPUT.mkdir(parents=True, exist_ok=True)
    for material in COLORS:
        # Independent seeds keep existing tiles stable as the pack grows.
        (OUTPUT / f"{material}.png").write_bytes(tile(material, random.Random(material)))
