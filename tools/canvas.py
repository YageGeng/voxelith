"""The drawing tools of every painter: canvases, colors, noise, lines, sprites and box faces.

A canvas is an array of rows, columns and the channels red, green, blue and alpha.
"""

from __future__ import annotations

import io
import math
import random
from collections.abc import Callable, Mapping, Sequence
from functools import cache

import numpy as np
from PIL import Image

RGB = tuple[int, int, int]
RGBA = tuple[int, int, int, int]
Grid = np.ndarray
Painter = Callable[[random.Random], Grid]
# Left and upper margin on the 16x16 sprite, and its rows of palette keys
Sprite = tuple[int, int, list[str]]
# Left and upper edge, width and height in pixels
Rect = tuple[int, int, int, int]
# Grid step in pixels and weight of every layer of noise
Octaves = Sequence[tuple[int, float]]

SIZE = 32
OPAQUE = 255


def shift(color: RGB, amount: int) -> RGB:
    """Offset an RGB triple while keeping every channel inside 0..255."""
    red, green, blue = (max(0, min(255, value + amount)) for value in color)
    return red, green, blue


def scale_rgb(color: Sequence[float], factor: float) -> RGB:
    """Darken or brighten a color within the byte range."""
    red, green, blue = (max(0, min(255, round(value * factor))) for value in color)
    return red, green, blue


def color_at(rows: Grid, x: int, y: int) -> RGB:
    """Read a color as plain integers, because the bytes of an array overflow in calculations."""
    red, green, blue = rows[y, x, :3].tolist()
    return red, green, blue


def encode(rows: Grid) -> bytes:
    """Encode a canvas as a PNG file."""
    data = io.BytesIO()
    Image.fromarray(rows).save(data, format="PNG")
    return data.getvalue()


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
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            shade = patches[y // 2][x // 2] + rng.randint(-grain, grain)
            rows[y, x] = (*shift(color, shade), alpha)
    return rows


def flecks(
    rows: Grid, rng: random.Random, color: RGB, count: int, spread: int = 10
) -> None:
    """Scatter small mineral grains over an already generated tile."""
    for _ in range(count):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        rows[y][x] = (*shift(color, rng.randint(-spread, spread)), OPAQUE)


def blank_canvas(width: int = SIZE, height: int = SIZE, channels: int = 4) -> Grid:
    """Start a transparent canvas, or a black one with three channels."""
    return np.zeros((height, width, channels), dtype=np.uint8)


def paint_pixel(
    rows: Grid,
    x: float,
    y: float,
    color: Sequence[float],
    columns: tuple[int, int] | None = None,
) -> None:
    """Set the opaque pixel nearest to a position, ignoring points outside the canvas or columns."""
    height, width = rows.shape[:2]
    left, right = columns or (0, width)
    column, row = math.floor(x + 0.5), math.floor(y + 0.5)
    if left <= column < right and 0 <= row < height:
        red, green, blue = (int(max(0, min(255, value))) for value in color)
        rows[row, column] = (red, green, blue, OPAQUE)


def draw_line(
    rows: Grid,
    start: tuple[float, float],
    end: tuple[float, float],
    color: RGB | Callable[[float], RGB],
    radius: float = 0.0,
    density: float = 2.5,
    columns: tuple[int, int] | None = None,
) -> None:
    """Draw a line of single pixels, or of round spots. A color may change along it."""
    steps = max(1, math.ceil(math.dist(start, end) * density))
    reach = range(-math.ceil(radius), math.ceil(radius) + 1)
    for step in range(steps + 1):
        share = step / steps
        x = start[0] + (end[0] - start[0]) * share
        y = start[1] + (end[1] - start[1]) * share
        rgb = color if isinstance(color, tuple) else color(share)
        if radius <= 0.25:
            paint_pixel(rows, x, y, rgb, columns)
            continue
        for dy in reach:
            for dx in reach:
                if dx * dx + dy * dy <= radius * radius + 0.15:
                    paint_pixel(rows, x + dx, y + dy, rgb, columns)


def clear_border(
    rows: Grid,
    left: bool = False,
    right: bool = False,
    top: bool = True,
    bottom: bool = False,
) -> None:
    """Keep a transparent rim so no shape is cut off by its card."""
    if left:
        rows[:, 0] = 0
    if right:
        rows[:, -1] = 0
    if top:
        rows[0] = 0
    if bottom:
        rows[-1] = 0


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


# Draw at two pixels per texel. Each stone face has a bright cutting edge,
# a midtone and a dark facet, with separate colours for bark and bindings.
ITEM_PALETTE: dict[str, RGB] = {
    # Torch flame, hot core and the cool ash on a spent wick.
    "r": (225, 69, 18),
    "f": (255, 141, 22),
    "y": (255, 219, 58),
    "h": (255, 253, 201),
    "k": (55, 49, 51),
    "d": (87, 76, 73),
    # Berry bloom, foliage, chestnut caps and pale mushroom flesh.
    "*": (167, 200, 255),
    "u": (75, 104, 194),
    "v": (41, 47, 110),
    "g": (72, 116, 48),
    "l": (142, 180, 67),
    "m": (102, 94, 43),
    "c": (157, 70, 31),
    "t": (245, 222, 172),
    "a": (193, 150, 99),
    "+": (213, 222, 223),
    "o": (152, 163, 170),
    "s": (91, 102, 115),
    "w": (181, 120, 64),
    "b": (113, 67, 39),
    "=": (232, 184, 110),
}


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


def blend_rgb(a: Sequence[float], b: Sequence[float], t: float) -> RGB:
    """Mix two colors, where a share of 1 gives the second one and more goes on beyond it."""
    inverse = 1.0 - t
    red, green, blue = (round(a[i] * inverse + b[i] * t) for i in range(3))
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


def soft_field(
    rng: random.Random, coarse_amp: int = 12, fine_amp: int = 6
) -> list[list[int]]:
    """Build a smoothly interpolated 32x32 noise field without grid seams."""
    coarse = [
        [rng.randint(-coarse_amp, coarse_amp) for _ in range(SIZE // 4)]
        for _ in range(SIZE // 4)
    ]
    fine = [
        [rng.randint(-fine_amp, fine_amp) for _ in range(SIZE // 2)]
        for _ in range(SIZE // 2)
    ]
    samples = []
    for i in range(SIZE):
        pos = max(0.0, min(len(coarse) - 1, (i + 0.5) / 4.0 - 0.5))
        idx = min(len(coarse) - 2, int(pos))
        samples.append((idx, pos - idx))
    field = []
    for y, (iy, fy) in enumerate(samples):
        row = []
        for x, (ix, fx) in enumerate(samples):
            top = coarse[iy][ix] * (1.0 - fx) + coarse[iy][ix + 1] * fx
            bot = coarse[iy + 1][ix] * (1.0 - fx) + coarse[iy + 1][ix + 1] * fx
            val = round(top * (1.0 - fy) + bot * fy) + fine[y // 2][x // 2]
            row.append(val)
        field.append(row)
    return field


def value_noise(
    rng: random.Random, columns: int, rows: int | None = None
) -> np.ndarray:
    """Draw smooth noise from 0 to 1 that repeats at the edges, with its own period per axis."""
    rows = rows or columns
    grid = np.array([[rng.random() for _ in range(columns)] for _ in range(rows)])

    def cells(period: int) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
        """Find the grid points around every pixel, and the eased way between them."""
        position = np.arange(SIZE) * (period / SIZE)
        first = np.floor(position).astype(int)
        share = position - first
        return first, (first + 1) % period, share * share * (3 - 2 * share)

    (left, right, x), (top, bottom, y) = cells(columns), cells(rows)
    lines = grid[:, left] + (grid[:, right] - grid[:, left]) * x
    return lines[top] + (lines[bottom] - lines[top]) * y[:, None]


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
