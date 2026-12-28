"""Paint the plank door, and the fences and gates of sticks and planks."""

from __future__ import annotations

import math
import random
from functools import partial

from canvas import (
    OPAQUE,
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    blend_rgb,
    color_at,
    flecks,
    grained,
    paint_pixel,
    shift,
)
from common import TEXTURES, Output

# Warm weathered oak used on doors so they complement golden oak planks.
DOOR_BOARD_TONES: tuple[RGB, ...] = (
    (162, 118, 72),
    (150, 108, 64),
    (170, 125, 78),
    (154, 112, 68),
)
DOOR_LEDGE: RGB = (128, 90, 52)
DOOR_DARK: RGB = (82, 56, 34)
DOOR_HINGE: RGB = (64, 60, 58)
DOOR_HINGE_LIT: RGB = (104, 98, 92)
DOOR_HANDLE: RGB = (112, 76, 44)
DOOR_ROPE: RGB = (198, 170, 112)

# Bark and twine for slender hand-lashed stick fences.
STICK_DARK: RGB = (82, 58, 38)
STICK_MID: RGB = (116, 86, 58)
STICK_LIT: RGB = (146, 112, 76)
TWINE_DARK: RGB = (132, 106, 66)
TWINE_LIT: RGB = (182, 154, 100)

# Clean hand-sawn rustic wood for plank fences and gates.
FENCE_PLANK_BASE: RGB = (164, 124, 78)
FENCE_PLANK_DARK: RGB = (122, 88, 54)


ICON_PALETTE: dict[str, RGB] = {
    "d": DOOR_DARK,
    "w": DOOR_BOARD_TONES[0],
    "l": DOOR_LEDGE,
    "h": DOOR_HINGE_LIT,
    "r": DOOR_ROPE,
}

ICON_SPRITES: dict[str, Sprite] = {
    "door": (
        4,
        1,
        [
            "wwwwwwww",
            "wlllwllw",
            "hllllllw",
            "wwwwwwlw",
            "wwwwwlww",
            "wwwwlwww",
            "wwwlwwwr",
            "wwlwwwwd",
            "wlwwwwww",
            "hllllllw",
            "wlllwllw",
            "wwwwwwww",
            "wlllwllw",
            "wwwwwwww",
        ],
    ),
}


def _build_door_canvas(rng: random.Random, *, braced: bool) -> Grid:
    """Paint a full 2-block-tall rough plank door canvas (32 wide x 64 tall)."""
    rows = blank_canvas(SIZE, SIZE * 2)
    grain = [rng.randint(-9, 9) for _ in range(SIZE)]
    knots = [(4, 18), (19, 44), (26, 26), (11, 54)]

    # Four vertical boards (8px each) continue cleanly across the Y=32 seam.
    for y in range(SIZE * 2):
        for x in range(SIZE):
            board = x // 8
            bx = x % 8
            base = DOOR_BOARD_TONES[board]
            fiber = (
                grain[x]
                + round(math.sin(y * 0.22 + board * 1.9 + x * 0.35) * 6.0)
                + rng.randint(-5, 5)
            )
            if bx == 0:
                col = shift(DOOR_DARK, rng.randint(-4, 4))
            elif bx == 1:
                col = shift(base, fiber + 14)
            elif bx == 7:
                col = shift(base, fiber - 14)
            else:
                col = shift(base, fiber)
            for kx, ky in knots:
                d = math.hypot((x - kx) * 1.3, (y - ky) * 0.7)
                if d < 2.2:
                    col = blend_rgb(col, DOOR_DARK, (1.0 - d / 2.2) * 0.65)
            rows[y][x] = (*col, OPAQUE)

    # Diagonal Z-brace runs seamlessly from upper-right ledge down to lower-left ledge.
    if braced:
        for y in range(13, 52):
            t = (y - 13) / (51 - 13)
            cx = 28.0 * (1.0 - t) + 3.0 * t
            for dx in range(-3, 4):
                px = round(cx + dx)
                if 0 <= px < SIZE:
                    edge = abs(dx) >= 3
                    shade = -16 if dx >= 2 else (14 if dx <= -2 else 0)
                    col = (
                        DOOR_DARK
                        if edge
                        else shift(DOOR_LEDGE, shade + rng.randint(-5, 5))
                    )
                    rows[y][px] = (col[0], col[1], col[2], OPAQUE)

    # Two horizontal ledges: upper (y=9..15) and lower (y=48..54).
    for y0, y1 in ((9, 15), (48, 54)):
        for y in range(y0, y1 + 1):
            for x in range(SIZE):
                if y in (y0, y1):
                    col = shift(DOOR_LEDGE, 18 if y == y0 else -22)
                else:
                    col = shift(DOOR_LEDGE, rng.randint(-6, 6))
                rows[y][x] = (*col, OPAQUE)
        if y1 + 1 < SIZE * 2:
            for x in range(SIZE):
                rows[y1 + 1][x] = (*shift(color_at(rows, x, y1 + 1), -26), OPAQUE)
        for px in (4, 12, 20, 28):
            rows[y0 + 3][px] = (*DOOR_DARK, OPAQUE)
            rows[y0 + 2][px] = (*shift(DOOR_LEDGE, 20), OPAQUE)

    for x in range(SIZE):
        rows[0][x] = (*shift(color_at(rows, x, 0), -18), OPAQUE)
        rows[SIZE * 2 - 1][x] = (*shift(color_at(rows, x, SIZE * 2 - 1), -22), OPAQUE)

    # Two forged-iron hinge straps on the left edge (X=0, hinge SW corner).
    for hy in (10, 49):
        for dy in range(4):
            for x in range(8):
                base = DOOR_HINGE_LIT if dy == 0 else DOOR_HINGE
                if x == 7 or dy == 3:
                    base = shift(base, -16)
                rows[hy + dy][x] = (*shift(base, rng.randint(-4, 4)), OPAQUE)
        rows[hy + 1][6] = (*DOOR_DARK, OPAQUE)
        rows[hy + 1][2] = (*DOOR_DARK, OPAQUE)

    # Wooden latch plate with crisp hemp rope pull at waist height (latch side).
    for y in range(25, 31):
        for x in range(24, 28):
            col = shift(DOOR_HANDLE, 16 if x == 24 else (-16 if x == 27 else 0))
            rows[y][x] = (*shift(col, rng.randint(-4, 4)), OPAQUE)
    for x in (25, 26):
        rows[24][x] = (*DOOR_ROPE, OPAQUE)
        rows[31][x] = (*DOOR_ROPE, OPAQUE)
    rows[26][25] = (*DOOR_ROPE, OPAQUE)
    rows[27][26] = (*DOOR_ROPE, OPAQUE)
    return rows


def _door_slice(rng: random.Random, *, upper: bool, mirror: bool, braced: bool) -> Grid:
    """Extract the upper or lower 32x32 face of the door, optionally mirrored for the back."""
    canvas = _build_door_canvas(rng, braced=braced)
    chunk = canvas[:SIZE] if upper else canvas[SIZE:]
    if mirror:
        return chunk[:, ::-1]
    return chunk


def door_edge(rng: random.Random) -> Grid:
    """Paint the thin vertical grain seen on the edges, top and bottom of the wooden door."""
    rows = grained(DOOR_LEDGE, rng, patch=8, grain=7)
    for y in range(SIZE):
        for x in range(SIZE):
            stripe = -14 if x % 6 == 0 else (8 if x % 6 == 2 else 0)
            rows[y][x] = (*shift(color_at(rows, x, y), stripe), OPAQUE)
    return rows


def door_handle_tex(rng: random.Random) -> Grid:
    """Paint worn warm oak for the projecting door latch handle and gate clasp."""
    rows = grained(DOOR_HANDLE, rng, patch=6, grain=5)
    for y in range(SIZE):
        for x in range(SIZE):
            if y % 8 == 0:
                rows[y][x] = (*shift(color_at(rows, x, y), -12), OPAQUE)
            elif y % 8 == 1:
                rows[y][x] = (*shift(color_at(rows, x, y), 10), OPAQUE)
    return rows


def fence_stick_bark(rng: random.Random) -> Grid:
    """Paint gnarly dark twig bark with subtle lengthwise splits and twine accents."""
    rows = grained(STICK_MID, rng, patch=8, grain=7)
    for y in range(SIZE):
        for x in range(SIZE):
            wobble = round(math.sin(y * 0.45 + x * 0.6) * 5.0)
            ridge = -16 if (x + wobble // 4) % 5 == 0 else (12 if x % 5 == 2 else 0)
            rows[y][x] = (*shift(color_at(rows, x, y), ridge + wobble), OPAQUE)
    # Subtle hemp lashings at the three rail attachment heights (Y=2..3, 7..8, 12..13).
    for y_row in (5, 6, 15, 16, 25, 26):
        for x in range(SIZE):
            col = TWINE_LIT if (x + y_row) % 2 == 0 else TWINE_DARK
            paint_pixel(rows, x, y_row, shift(col, rng.randint(-5, 5)))
    flecks(rows, rng, STICK_DARK, 24, spread=5)
    return rows


def fence_stick_rail(rng: random.Random) -> Grid:
    """Paint horizontal weathered stick rails with twine lashing wraps near post ends."""
    rows = grained(STICK_MID, rng, patch=7, grain=6)
    for y in range(SIZE):
        for x in range(SIZE):
            wobble = round(math.sin(x * 0.4 + y * 0.65) * 4.0)
            ridge = -14 if (y + wobble // 4) % 4 == 0 else (10 if y % 4 == 1 else 0)
            rows[y][x] = (*shift(color_at(rows, x, y), ridge + wobble), OPAQUE)
    for x in (13, 14, 17, 18):
        for y in range(SIZE):
            col = TWINE_LIT if (x + y) % 2 == 0 else TWINE_DARK
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def fence_plank_tex(rng: random.Random) -> Grid:
    """Paint clean hand-sawn horizontal plank grain for plank fences and gates."""
    rows = grained(FENCE_PLANK_BASE, rng, patch=7, grain=5)
    for y in range(SIZE):
        board_shade = -7 if (y // 8) % 2 == 0 else 6
        for x in range(SIZE):
            wave = round(math.sin(x * 0.25 + (y // 8) * 1.4) * 5.0)
            seam = -16 if y % 8 == 0 else (10 if y % 8 == 1 else 0)
            rows[y][x] = (
                *shift(color_at(rows, x, y), board_shade + wave + seam),
                OPAQUE,
            )
    flecks(rows, rng, FENCE_PLANK_DARK, 10, spread=4)
    return rows


def fence_post_tex(rng: random.Random) -> Grid:
    """Paint clean vertical hand-split wood post grain matching plank fences."""
    rows = grained(FENCE_PLANK_BASE, rng, patch=7, grain=5)
    for y in range(SIZE):
        for x in range(SIZE):
            wave = round(math.sin(y * 0.3 + x * 0.5) * 5.0)
            seam = -14 if x % 8 == 0 else (9 if x % 8 == 1 else 0)
            rows[y][x] = (*shift(color_at(rows, x, y), wave + seam - 4), OPAQUE)
    flecks(rows, rng, FENCE_PLANK_DARK, 8, spread=4)
    return rows


def build(out: Output) -> None:
    """Collect the door and the fences."""
    out.paint(
        f"{TEXTURES}/block",
        "block",
        {
            "door_lower": partial(_door_slice, upper=False, mirror=False, braced=True),
            "door_upper": partial(_door_slice, upper=True, mirror=False, braced=True),
            "door_lower_back": partial(
                _door_slice, upper=False, mirror=True, braced=True
            ),
            "door_upper_back": partial(
                _door_slice, upper=True, mirror=True, braced=True
            ),
            "door_edge": door_edge,
            "door_handle": door_handle_tex,
            "fence_stick_bark": fence_stick_bark,
            "fence_stick_rail": fence_stick_rail,
            "fence_plank": fence_plank_tex,
            "fence_post": fence_post_tex,
        },
    )
    out.icons(ICON_SPRITES, ICON_PALETTE)
