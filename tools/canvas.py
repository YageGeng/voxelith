"""Pixel grids that every painter shares: colors, noise, sprites, and the unwrapped faces of boxes."""

from __future__ import annotations

import random
import struct
import zlib
from collections.abc import Callable, Mapping, Sequence
from functools import cache

RGB = tuple[int, int, int]
RGBA = tuple[int, int, int, int]
Grid = list[list[RGBA]]
Painter = Callable[[random.Random], Grid]
# Left and upper margin on the 16x16 sprite, and its rows of palette keys
Sprite = tuple[int, int, list[str]]
# Left and upper edge, width and height in pixels
Rect = tuple[int, int, int, int]
# Grid step in pixels and weight of every layer of noise
Octaves = Sequence[tuple[int, float]]

SIZE = 32
OPAQUE = 255


def chunk(tag: bytes, data: bytes) -> bytes:
    """Frame a PNG chunk with a big-endian length and checksum."""
    return (
        struct.pack(">I", len(data))
        + tag
        + data
        + struct.pack(">I", zlib.crc32(tag + data))
    )


def shift(color: RGB, amount: int) -> RGB:
    """Offset an RGB triple while keeping every channel inside 0..255."""
    red, green, blue = (max(0, min(255, value + amount)) for value in color)
    return red, green, blue


def encode(rows: Grid) -> bytes:
    """Encode a rectangular grid of RGBA tuples as an 8-bit truecolour-with-alpha PNG."""
    raw = bytearray()
    for row in rows:
        raw.append(0)  # No PNG filter.
        for pixel in row:
            raw.extend(pixel)
    header = struct.pack(">IIBBBBB", len(rows[0]), len(rows), 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )


def grained(
    color: RGB,
    rng: random.Random,
    patch: int = 12,
    grain: int = 10,
    alpha: int = OPAQUE,
) -> Grid:
    """Layer fine noise over larger material patches in a single tile."""
    # A coarser grid gives neighbouring pixels shared patches of light and dark.
    patches = [
        [rng.randint(-patch, patch) for _ in range(SIZE // 2)] for _ in range(SIZE // 2)
    ]
    rows = []
    for y in range(SIZE):
        row = []
        for x in range(SIZE):
            shade = patches[y // 2][x // 2] + rng.randint(-grain, grain)
            row.append((*shift(color, shade), alpha))
        rows.append(row)
    return rows


def flecks(
    rows: Grid, rng: random.Random, color: RGB, count: int, spread: int = 10
) -> None:
    """Scatter small mineral grains over an already generated tile."""
    for _ in range(count):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        rows[y][x] = (*shift(color, rng.randint(-spread, spread)), OPAQUE)


def blank_canvas(width: int = SIZE, height: int = SIZE) -> Grid:
    """Allocate a transparent RGBA pixel grid."""
    return [[(0, 0, 0, 0)] * width for _ in range(height)]


def paint_pixel(rows: Grid, x: int, y: int, color: RGB) -> None:
    """Write an opaque RGB pixel into the canvas when within bounds."""
    if 0 <= y < len(rows) and 0 <= x < len(rows[y]):
        rows[y][x] = (*color, OPAQUE)


def stamp(
    rows: Grid,
    ox: int,
    oy: int,
    pattern: Sequence[str],
    palette: Mapping[str, RGB],
    rng: random.Random | None = None,
    jitter: int = 0,
) -> None:
    """Stamp a character pattern onto the canvas, leaving its dots free."""
    # A short row would shift nothing and lose its right end without a trace.
    if len({len(line) for line in pattern}) != 1:
        raise ValueError("the rows of a pattern differ in width")
    for dy, line in enumerate(pattern):
        for dx, key in enumerate(line):
            if key == ".":
                continue
            color = palette[key]
            if jitter:
                assert rng is not None, "jitter needs a random generator"
                color = shift(color, rng.randint(-jitter, jitter))
            paint_pixel(rows, ox + dx, oy + dy, color)


def picture(pattern: Sequence[str], palette: Mapping[str, RGB]) -> Grid:
    """Draw a pattern as a picture of its own size."""
    rows = blank_canvas(len(pattern[0]), len(pattern))
    stamp(rows, 0, 0, pattern, palette)
    return rows


def item_icon(
    name: str, sprites: Mapping[str, Sprite], palette: Mapping[str, RGB]
) -> Grid:
    """Outline each sprite after adding a diagonal handle to stone tools."""
    pixels = {}
    if name in ("stone_pickaxe", "stone_axe", "stone_shovel", "stone_knife"):
        for x in range(2, 12 if name != "stone_knife" else 7):
            pixels[x, 15 - x] = "w"
            pixels[x, 16 - x] = "b"
    left, top, rows = sprites[name]
    for y, row in enumerate(rows, top):
        for x, key in enumerate(row, left):
            if key != " ":
                pixels[x, y] = key
    tile = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            point = (x // 2, y // 2)
            if point in pixels:
                tile[y][x] = (*palette[pixels[point]], OPAQUE)
            elif any(
                (point[0] + dx, point[1] + dy) in pixels
                for dx, dy in ((0, 1), (0, -1), (1, 0), (-1, 0))
            ):
                tile[y][x] = (46, 37, 35, OPAQUE)
    return tile


def blend_rgb(a: RGB, b: RGB, t: float) -> RGB:
    """Linearly interpolate between two RGB triples by fraction t in [0, 1]."""
    inv = 1.0 - t
    red, green, blue = (round(a[i] * inv + b[i] * t) for i in range(3))
    return red, green, blue


def paint_wrap(rows: Grid, x: int, y: int, color: RGB) -> None:
    """Write an opaque pixel with toroidal wrapping so full-block tiles repeat seamlessly."""
    rows[y % SIZE][x % SIZE] = (*color, OPAQUE)


def wrapped_lattice(
    rng: random.Random, size: int, octaves: Octaves
) -> list[list[float]]:
    """Add up octaves `(step, weight)` of noise, each on a grid that wraps at the edges."""
    field = [[0.0] * size for _ in range(size)]
    for step, weight in octaves:
        n = size // step
        grid = [[rng.uniform(-1, 1) for _ in range(n)] for _ in range(n)]
        for y, row in enumerate(field):
            j, dy = divmod(y, step)
            top, bottom = grid[j], grid[(j + 1) % n]
            for x in range(size):
                i, dx = divmod(x, step)
                k = (i + 1) % n
                a = top[i] * (step - dx) + top[k] * dx
                b = bottom[i] * (step - dx) + bottom[k] * dx
                row[x] += weight * (a * (step - dy) + b * dy) / step**2
    return field


def periodic_field(
    rng: random.Random, octaves: Octaves = ((8, 1.0), (4, 0.55), (2, 0.25))
) -> list[list[float]]:
    """Build a smoothly wrapping 32x32 noise field normalized approximately to [-1, 1]."""
    total = sum(weight for _, weight in octaves)
    return [
        [value / total for value in row] for row in wrapped_lattice(rng, SIZE, octaves)
    ]


def mottled(
    rng: random.Random,
    dark: RGB,
    light: RGB,
    base: float,
    gain: float,
    octaves: Octaves,
    jitter: int,
    touch: Callable[[RGB, int, int], RGB] | None = None,
) -> Grid:
    """Blend two tones by smooth noise around `base`, then roughen every pixel by `jitter`.

    `touch` may change the tone of a pixel before the jitter is drawn.
    """
    field = periodic_field(rng, octaves)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = blend_rgb(dark, light, base + gain * field[y][x])
            if touch:
                col = touch(col, x, y)
            paint_pixel(rows, x, y, shift(col, rng.randint(-jitter, jitter)))
    return rows


def stratified_points(rng: random.Random, grid_n: int) -> list[tuple[float, float]]:
    """Return jittered wrap-around centres across a grid_n x grid_n lattice in random order."""
    cell = SIZE / grid_n
    pts = [
        ((gx + rng.uniform(0.15, 0.85)) * cell, (gy + rng.uniform(0.15, 0.85)) * cell)
        for gy in range(grid_n)
        for gx in range(grid_n)
    ]
    rng.shuffle(pts)
    return pts


SKIN_SIZE = 128
SKIN_SCALE = 2
# Standard 64-unit humanoid unwrap doubled to 128x128: (W, H, D), inner origin, outer origin.
SKIN_PARTS = {
    "head": ((8, 8, 8), (0, 0), (32, 0)),
    "body": ((8, 12, 4), (16, 16), (16, 32)),
    "right_arm": ((4, 12, 4), (40, 16), (40, 32)),
    "left_arm": ((4, 12, 4), (32, 48), (48, 48)),
    "right_leg": ((4, 12, 4), (0, 16), (0, 32)),
    "left_leg": ((4, 12, 4), (16, 48), (0, 48)),
}


def box_faces(u: int, v: int, w: int, h: int, d: int) -> dict[str, Rect]:
    """Unwrap a box into the rectangles that the engine reads its six faces from."""
    return {
        "up": (u + d, v, w, d),
        "down": (u + d + w, v, w, d),
        "east": (u, v + d, d, h),
        "north": (u + d, v + d, w, h),
        "west": (u + d + w, v + d, d, h),
        "south": (u + 2 * d + w, v + d, w, h),
    }


# Face rectangles are constant across every brush pass on a skin.
@cache
def skin_face(part: str, face: str, *, outer: bool) -> Rect:
    """Find one face of a body part, or of the layer around it, on a skin sheet."""
    size, inner_origin, outer_origin = SKIN_PARTS[part]
    x, y, w, h = box_faces(*(outer_origin if outer else inner_origin), *size)[face]
    return x * SKIN_SCALE, y * SKIN_SCALE, w * SKIN_SCALE, h * SKIN_SCALE
