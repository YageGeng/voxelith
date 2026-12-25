#!/usr/bin/env -S uv run python
"""Generate camp-forming textures, card models and UI icons for Voxelith.

Run from the repository root with:
    PYTHONPATH=tools uv run python tools/camp.py [content_pack_dir]
Every texture is seeded independently by its own logical name so repeated runs stay
byte-identical. Without an argument, output goes to assets/content/base.
"""

from __future__ import annotations

import json
import math
import random
import sys
from pathlib import Path
from typing import Any

from texgen import (
    OPAQUE,
    SIZE,
    blank_canvas,
    blend_rgb,
    encode,
    flecks,
    grained,
    item_icon,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
    stratified_points,
    tinted,
)

RGB = tuple[int, int, int]
RGBA = tuple[int, int, int, int]
Grid = list[list[RGBA]]

DEFAULT_PACK = Path(__file__).resolve().parents[1] / "assets/content/base"
DEFAULT_UI = Path(__file__).resolve().parents[1] / "assets/ui"

# Mean luminance for biome-tinted clay turf overlay pixels (matches pottery.py).
TURF_OVERLAY_LUMINANCE = 205

# ---------------------------------------------------------------------------
# Palettes (muted, handmade Vintage Story tones)
# ---------------------------------------------------------------------------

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

# Early building materials: calm, low-fatigue straw and earth tones.
THATCH_PALETTE: tuple[RGB, ...] = (
    (150, 126, 70),
    (168, 142, 82),
    (184, 156, 92),
    (136, 112, 62),
    (194, 166, 102),
)
STRAW_BALE_PALETTE: tuple[RGB, ...] = (
    (170, 140, 74),
    (190, 158, 86),
    (206, 174, 98),
    (152, 124, 64),
    (216, 188, 110),
)
BALE_ROPE_DARK: RGB = (112, 84, 52)
BALE_ROPE_LIT: RGB = (156, 122, 74)

RAMMED_BANDS: tuple[RGB, ...] = (
    (132, 98, 72),
    (148, 112, 82),
    (118, 86, 62),
    (156, 124, 92),
    (126, 94, 68),
    (140, 106, 78),
)

MUD_BRICK_TONES: tuple[RGB, ...] = (
    (158, 126, 90),
    (148, 118, 84),
    (142, 112, 80),
    (154, 122, 88),
    (138, 108, 76),
    (162, 130, 94),
)
MUD_BRICK_MORTAR: RGB = (108, 86, 62)
MUD_STRAW_FLECK: RGB = (202, 178, 116)

DAUB_BASE: RGB = (198, 182, 154)
DAUB_SHADE: RGB = (176, 158, 130)
WATTLE_TWIG: RGB = (118, 86, 54)
WATTLE_TWIG_LIT: RGB = (154, 118, 76)
WATTLE_DARK: RGB = (68, 48, 30)

# Hay bed straw (soft warm bedding, slightly paler than thatch).
BED_STRAW_PALETTE: tuple[RGB, ...] = (
    (174, 148, 84),
    (194, 166, 98),
    (210, 182, 112),
    (156, 130, 72),
    (222, 196, 126),
)
BED_WOOD: RGB = (146, 104, 62)

# Cattail root palettes (pale fibrous cream-tan raw, warm amber-charred roasted).
ROOT_RAW_BASE: RGB = (196, 172, 136)
ROOT_RAW_DARK: RGB = (138, 112, 82)
ROOT_RAW_LIT: RGB = (226, 208, 176)
ROOT_RAW_FIBER: RGB = (174, 148, 112)
ROOT_RAW_STEM: RGB = (174, 192, 126)
ROOT_RAW_STEM_PALE: RGB = (212, 222, 176)

ROOT_ROAST_BASE: RGB = (156, 98, 48)
ROOT_ROAST_DARK: RGB = (84, 50, 28)
ROOT_ROAST_LIT: RGB = (206, 144, 74)
ROOT_ROAST_CHAR: RGB = (58, 36, 24)
ROOT_ROAST_STEM: RGB = (114, 108, 62)
ROOT_ROAST_STEM_PALE: RGB = (146, 134, 84)

# Improved clay soil: matte cool slate-putty blue-grey distinct from teal water and crisp stone.
CLAY_SOIL_BASE: RGB = (138, 148, 160)
CLAY_SOIL_LIGHT: RGB = (164, 172, 180)
CLAY_SOIL_DARK_CLOD: RGB = (116, 126, 138)
CLAY_SOIL_WARM_FLECK: RGB = (170, 158, 138)

# Berry foliage and fruit palettes (distinct from cool indigo blueberry).
STRAW_LEAF: tuple[RGB, RGB, RGB] = (
    (56, 96, 42),
    (86, 132, 54),
    (122, 164, 70),
)
STRAW_FLOWER: RGB = (242, 238, 226)
STRAW_FLOWER_SHADE: RGB = (206, 204, 192)
STRAW_FLOWER_EYE: RGB = (224, 184, 62)
STRAWBERRY_DEEP: RGB = (138, 26, 30)
STRAWBERRY_MID: RGB = (196, 46, 44)
STRAWBERRY_LIT: RGB = (232, 92, 74)
STRAWBERRY_SEED: RGB = (238, 206, 118)

LINGON_LEAF: tuple[RGB, RGB, RGB] = (
    (42, 78, 48),
    (60, 106, 62),
    (86, 134, 76),
)
LINGON_DEEP: RGB = (118, 22, 34)
LINGON_MID: RGB = (176, 36, 46)
LINGON_LIT: RGB = (226, 96, 92)

ACEROLA_LEAF: tuple[RGB, RGB, RGB] = (
    (66, 116, 40),
    (98, 154, 52),
    (138, 188, 68),
)
ACEROLA_DEEP: RGB = (146, 24, 22)
ACEROLA_MID: RGB = (214, 48, 36)
ACEROLA_LIT: RGB = (246, 118, 86)

BLUEBERRY_CUT_LEAF: tuple[RGB, RGB, RGB] = (
    (70, 96, 40),
    (98, 128, 52),
    (130, 156, 66),
)

# ---------------------------------------------------------------------------
# Small drawing utilities
# ---------------------------------------------------------------------------


def _draw_line(
    rows: Grid,
    x0: float,
    y0: float,
    x1: float,
    y1: float,
    color: RGB,
    *,
    thickness: float = 0.0,
) -> None:
    """Draw a crisp integer-pixel line segment onto a 32x32 canvas."""
    steps = max(1, math.ceil(math.hypot(x1 - x0, y1 - y0) * 2.0))
    reach = range(-math.ceil(thickness), math.ceil(thickness) + 1)
    for step in range(steps + 1):
        t = step / steps
        x = x0 + (x1 - x0) * t
        y = y0 + (y1 - y0) * t
        if thickness <= 0.25:
            paint_pixel(rows, round(x), round(y), color)
        else:
            for dy in reach:
                for dx in reach:
                    if dx * dx + dy * dy <= thickness * thickness + 0.15:
                        paint_pixel(rows, round(x + dx), round(y + dy), color)


def _draw_oval_leaf(
    rows: Grid,
    cx: float,
    cy: float,
    length: float,
    width: float,
    angle: float,
    pal: tuple[RGB, RGB, RGB],
    *,
    serrated: bool = False,
) -> None:
    """Draw a tiny botanical leaf oriented along angle with dark base and lit tip."""
    ca, sa = math.cos(angle), math.sin(angle)
    bound = math.ceil(max(length, width)) + 1
    for dy in range(-bound, bound + 1):
        for dx in range(-bound, bound + 1):
            u = dx * ca + dy * sa
            v = -dx * sa + dy * ca
            if u < -0.5 or u > length + 0.2:
                continue
            t = max(0.0, min(1.0, u / max(0.5, length)))
            half_w = width * 0.5 * math.sin(math.pi * (t**0.78))
            if serrated and 0.2 < t < 0.85 and int(u * 1.4) % 2 == 0:
                half_w += 0.45
            if abs(v) <= half_w + 0.25:
                col = (
                    pal[0]
                    if (t < 0.28 or abs(v) < 0.25)
                    else (pal[2] if t > 0.65 and v < 0 else pal[1])
                )
                paint_pixel(rows, round(cx + dx), round(cy + dy), col)


def _draw_trifoliate(
    rows: Grid,
    cx: float,
    cy: float,
    scale: float,
    angle: float,
    pal: tuple[RGB, RGB, RGB],
) -> None:
    """Draw a strawberry-style three-leaflet leaf cluster radiating from a petiole."""
    for offset, shrink in ((-1.05, 0.82), (1.05, 0.82), (0.0, 1.0)):
        _draw_oval_leaf(
            rows,
            cx,
            cy,
            length=scale * shrink,
            width=scale * 0.62 * shrink,
            angle=angle + offset,
            pal=pal,
            serrated=True,
        )


def _clear_border(
    rows: Grid,
    *,
    top: bool = True,
    bottom: bool = False,
    left: bool = False,
    right: bool = False,
) -> None:
    """Erase outer alpha rows or columns so silhouettes never clip at card edges."""
    if top:
        rows[0] = [(0, 0, 0, 0)] * SIZE
    if bottom:
        rows[SIZE - 1] = [(0, 0, 0, 0)] * SIZE
    for y in range(SIZE):
        if left:
            rows[y][0] = (0, 0, 0, 0)
        if right:
            rows[y][SIZE - 1] = (0, 0, 0, 0)


def _draw_berry_dot(
    rows: Grid,
    cx: int,
    cy: int,
    radius: float,
    deep: RGB,
    mid: RGB,
    lit: RGB,
    *,
    conical: bool = False,
    seeds: bool = False,
) -> None:
    """Paint a small shaded berry onto a plant card sheet."""
    r = math.ceil(radius) + 1
    for dy in range(-r, r + 2):
        for dx in range(-r, r + 1):
            taper = (1.0 - max(0.0, dy) / (radius * 2.1)) if conical else 1.0
            d = math.hypot(dx / max(0.35, taper), dy * (0.85 if conical else 1.0))
            if d > radius + 0.15:
                continue
            if dx < 0 and dy < 0 and d < radius * 0.72:
                col = lit
            elif dy > radius * 0.35 or dx > radius * 0.55:
                col = deep
            else:
                col = mid
            if seeds and (dx, dy) in ((-1, 0), (1, 0), (0, 1), (-1, 2), (1, 2)):
                col = STRAWBERRY_SEED
            paint_pixel(rows, cx + dx, cy + dy, col)


def _tidy(value: Any) -> Any:
    """Write whole floats without a trailing .0 in JSON model files."""
    if isinstance(value, (list, tuple)):
        return [_tidy(item) for item in value]
    if isinstance(value, float) and value.is_integer():
        return int(value)
    return value


def _trim_card(card: dict[str, Any], sheet: Grid) -> dict[str, Any]:
    """Shrink a card UV and bounds tightly to its opaque pixels."""
    left, top, right, bottom = card["uv"]
    opaque_cols = [
        x
        for x in range(left, right)
        if any(sheet[y][x][3] > 0 for y in range(top, bottom))
    ]
    opaque_rows = [
        y
        for y in range(top, bottom)
        if any(sheet[y][x][3] > 0 for x in range(left, right))
    ]
    if not opaque_cols or not opaque_rows:
        return card
    x0, x1 = (
        (opaque_cols[0] - left) / (right - left),
        (opaque_cols[-1] + 1 - left) / (right - left),
    )
    y0, y1 = (
        1.0 - (opaque_rows[-1] + 1 - top) / (bottom - top),
        1.0 - (opaque_rows[0] - top) / (bottom - top),
    )
    low, high = list(card["from"]), list(card["to"])
    flat = next(axis for axis in range(3) if low[axis] == high[axis])
    right_axis, up_axis = {
        0: ((2, -1), (1, 1)),
        1: ((0, 1), (2, -1)),
        2: ((0, 1), (1, 1)),
    }[flat]
    for (axis, sign), (start, end) in ((right_axis, (x0, x1)), (up_axis, (y0, y1))):
        origin, span = low[axis], high[axis] - low[axis]
        if sign < 0:
            start, end = 1.0 - end, 1.0 - start
        low[axis], high[axis] = (
            round(origin + span * edge, 3) for edge in (start, end)
        )
    foot, tip = card["shade"]
    return card | {
        "from": low,
        "to": high,
        "uv": [
            opaque_cols[0],
            opaque_rows[0],
            opaque_cols[-1] + 1,
            opaque_rows[-1] + 1,
        ],
        "shade": [round(foot + (tip - foot) * edge, 3) for edge in (y0, y1)],
    }


def _dump_model(
    path: Path,
    textures: dict[str, str],
    cards: list[dict[str, Any]],
    sheets: dict[str, Grid],
) -> None:
    """Write a card model JSON file with one compact card object per line."""
    lines = []
    for card in cards:
        trimmed = _trim_card(card, sheets[card["texture"]])
        fields = {key: _tidy(val) for key, val in trimmed.items() if val is not False}
        lines.append("    " + json.dumps(fields))
    text = (
        f'{{\n  "textures": {json.dumps(textures)},\n  "cards": [\n'
        + ",\n".join(lines)
        + "\n  ]\n}\n"
    )
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


# ---------------------------------------------------------------------------
# 1. Door textures (virtual 32x64 door sliced into upper and lower tiles)
# ---------------------------------------------------------------------------


def _build_door_canvas(rng: random.Random, *, braced: bool) -> list[list[RGBA]]:
    """Paint a full 2-block-tall rough plank door canvas (32 wide x 64 tall)."""
    rows: list[list[RGBA]] = [[(0, 0, 0, 0)] * SIZE for _ in range(SIZE * 2)]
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
                rows[y1 + 1][x] = (*shift(rows[y1 + 1][x][:3], -26), OPAQUE)
        for px in (4, 12, 20, 28):
            rows[y0 + 3][px] = (*DOOR_DARK, OPAQUE)
            rows[y0 + 2][px] = (*shift(DOOR_LEDGE, 20), OPAQUE)

    for x in range(SIZE):
        rows[0][x] = (*shift(rows[0][x][:3], -18), OPAQUE)
        rows[SIZE * 2 - 1][x] = (*shift(rows[SIZE * 2 - 1][x][:3], -22), OPAQUE)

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
        return [list(reversed(row)) for row in chunk]
    return chunk


def door_edge(rng: random.Random) -> Grid:
    """Paint the thin vertical grain seen on the edges, top and bottom of the wooden door."""
    rows = grained(DOOR_LEDGE, rng, patch=8, grain=7)
    for y in range(SIZE):
        for x in range(SIZE):
            stripe = -14 if x % 6 == 0 else (8 if x % 6 == 2 else 0)
            rows[y][x] = (*shift(rows[y][x][:3], stripe), OPAQUE)
    return rows


def door_handle_tex(rng: random.Random) -> Grid:
    """Paint worn warm oak for the projecting door latch handle and gate clasp."""
    rows = grained(DOOR_HANDLE, rng, patch=6, grain=5)
    for y in range(SIZE):
        for x in range(SIZE):
            if y % 8 == 0:
                rows[y][x] = (*shift(rows[y][x][:3], -12), OPAQUE)
            elif y % 8 == 1:
                rows[y][x] = (*shift(rows[y][x][:3], 10), OPAQUE)
    return rows


# ---------------------------------------------------------------------------
# 2. Fence and fence gate textures
# ---------------------------------------------------------------------------


def fence_stick_bark(rng: random.Random) -> Grid:
    """Paint gnarly dark twig bark with subtle lengthwise splits and twine accents."""
    rows = grained(STICK_MID, rng, patch=8, grain=7)
    for y in range(SIZE):
        for x in range(SIZE):
            wobble = round(math.sin(y * 0.45 + x * 0.6) * 5.0)
            ridge = -16 if (x + wobble // 4) % 5 == 0 else (12 if x % 5 == 2 else 0)
            rows[y][x] = (*shift(rows[y][x][:3], ridge + wobble), OPAQUE)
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
            rows[y][x] = (*shift(rows[y][x][:3], ridge + wobble), OPAQUE)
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
            rows[y][x] = (*shift(rows[y][x][:3], board_shade + wave + seam), OPAQUE)
    flecks(rows, rng, FENCE_PLANK_DARK, 10, spread=4)
    return rows


def fence_post_tex(rng: random.Random) -> Grid:
    """Paint clean vertical hand-split wood post grain matching plank fences."""
    rows = grained(FENCE_PLANK_BASE, rng, patch=7, grain=5)
    for y in range(SIZE):
        for x in range(SIZE):
            wave = round(math.sin(y * 0.3 + x * 0.5) * 5.0)
            seam = -14 if x % 8 == 0 else (9 if x % 8 == 1 else 0)
            rows[y][x] = (*shift(rows[y][x][:3], wave + seam - 4), OPAQUE)
    flecks(rows, rng, FENCE_PLANK_DARK, 8, spread=4)
    return rows


# ---------------------------------------------------------------------------
# 3. Early building materials (seamless full-block tiles)
# ---------------------------------------------------------------------------


def thatch_side(rng: random.Random) -> Grid:
    """Paint ragged vertical courses of dried hanging straw for roof and wall thatch."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.5), (2, 0.3)))
    rows = blank_canvas()
    fringe_a = [
        15 + round(math.sin(x * 0.55) * 1.8) + rng.randint(-1, 2) for x in range(SIZE)
    ]
    fringe_b = [
        30 + round(math.cos(x * 0.65) * 1.5) + rng.randint(-1, 1) for x in range(SIZE)
    ]
    stalk_bias = [rng.randint(-9, 9) for _ in range(SIZE)]

    for y in range(SIZE):
        for x in range(SIZE):
            base = THATCH_PALETTE[(x * 3 + y // 16 * 2) % len(THATCH_PALETTE)]
            tone = round(field[y][x] * 12.0) + stalk_bias[x] + rng.randint(-5, 5)
            if y == (fringe_a[x] + 1) % SIZE or y == (fringe_b[x] + 1) % SIZE:
                tone -= 30
            elif y == fringe_a[x] or y == fringe_b[x]:
                tone -= 14
            elif y == (fringe_a[x] - 2) % SIZE or y == (fringe_b[x] - 2) % SIZE:
                tone += 10
            if (x + (y // 16) * 5) % 9 == 0 and rng.random() < 0.45:
                tone -= 18
            paint_pixel(rows, x, y, shift(base, tone))

    for _ in range(48):
        sx, sy = rng.randrange(SIZE), rng.randrange(SIZE)
        length = rng.randint(4, 9)
        col = rng.choice(THATCH_PALETTE)
        drift = rng.choice((-1, 0, 0, 0, 1))
        for step in range(length):
            paint_wrap(
                rows,
                sx + (drift if step > length // 2 else 0),
                sy + step,
                shift(col, rng.randint(-7, 10)),
            )
    return rows


def thatch_top(rng: random.Random) -> Grid:
    """Paint dense cropped straw butt-ends and combed fibers for thatch tops."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.6), (2, 0.3)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            base = THATCH_PALETTE[(x + y * 2) % len(THATCH_PALETTE)]
            tone = round(field[y][x] * 14.0) + rng.randint(-10, 10)
            paint_pixel(rows, x, y, shift(base, tone))
    for _ in range(95):
        sx, sy = rng.randrange(SIZE), rng.randrange(SIZE)
        dx, dy = rng.choice(((1, 0), (1, 1), (0, 1), (-1, 1)))
        col = rng.choice(THATCH_PALETTE)
        for step in range(rng.randint(2, 5)):
            paint_wrap(
                rows, sx + dx * step, sy + dy * step, shift(col, rng.randint(-8, 12))
            )
    return rows


def straw_bale_side(rng: random.Random) -> Grid:
    """Paint compressed horizontal straw bound tightly by two dark hemp ropes."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        row_bias = rng.randint(-8, 8)
        for x in range(SIZE):
            base = STRAW_BALE_PALETTE[(y * 3 + (x // 8)) % len(STRAW_BALE_PALETTE)]
            tone = round(field[y][x] * 12.0) + row_bias + rng.randint(-5, 5)
            # Softened pinch shading hugging both binding cords (7..9 and 22..24).
            if x in (6, 10, 21, 25):
                tone -= 18
            elif x in (5, 11, 20, 26):
                tone += 8
            paint_pixel(rows, x, y, shift(base, tone))
    for _ in range(68):
        sx, sy = rng.randrange(SIZE), rng.randrange(SIZE)
        col = rng.choice(STRAW_BALE_PALETTE)
        for step in range(rng.randint(5, 10)):
            paint_wrap(rows, sx + step, sy, shift(col, rng.randint(-7, 9)))
    for rx in (7, 8, 9, 22, 23, 24):
        for y in range(SIZE):
            twist = (rx + y) % 3 == 0
            col = BALE_ROPE_DARK if (rx in (7, 22) or twist) else BALE_ROPE_LIT
            paint_pixel(rows, rx, y, shift(col, rng.randint(-5, 5)))
    return rows


def straw_bale_top(rng: random.Random) -> Grid:
    """Paint the broad top and bottom of a horizontal bale matching its side ropes."""
    return straw_bale_side(rng)


def straw_bale_end(rng: random.Random) -> Grid:
    """Paint tightly packed cut hollow straw ends on the bale end faces."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.6), (2, 0.35)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            base = STRAW_BALE_PALETTE[(x + y) % len(STRAW_BALE_PALETTE)]
            tone = round(field[y][x] * 13.0) + rng.randint(-10, 10)
            if x in (0, SIZE - 1) or y in (0, SIZE - 1):
                tone -= 20
            paint_pixel(rows, x, y, shift(base, tone))
    for cx, cy in stratified_points(rng, 6):
        px, py = round(cx) % SIZE, round(cy) % SIZE
        paint_wrap(rows, px, py, (98, 76, 40))
        paint_wrap(rows, px + 1, py, shift(STRAW_BALE_PALETTE[2], 14))
        paint_wrap(rows, px, py + 1, shift(STRAW_BALE_PALETTE[1], -8))
    return rows


def rammed_earth(rng: random.Random) -> Grid:
    """Paint gently undulating horizontal compacted-earth lifts with fine mineral grit."""
    wave_field = periodic_field(rng, ((8, 0.9), (4, 0.5), (2, 0.2)))
    rows = blank_canvas()
    lift_edges = (0, 5, 11, 16, 22, 27, 32)
    for y in range(SIZE):
        for x in range(SIZE):
            wobble = round(
                math.sin(x * math.tau / SIZE * 1.0) * 1.2 + wave_field[y][x] * 1.5
            )
            wy = (y + wobble) % SIZE
            band_idx = 0
            for i in range(len(lift_edges) - 1):
                if lift_edges[i] <= wy < lift_edges[i + 1]:
                    band_idx = i
                    break
            base = RAMMED_BANDS[band_idx]
            is_seam = wy in lift_edges[:-1]
            shade = round(wave_field[y][x] * 10.0) + rng.randint(-6, 6)
            if is_seam:
                shade -= 18
            elif (wy - 1) % SIZE in lift_edges[:-1]:
                shade += 8
            paint_pixel(rows, x, y, shift(base, shade))
    flecks(rows, rng, (176, 152, 122), 34, spread=9)
    flecks(rows, rng, (86, 62, 46), 28, spread=7)
    return rows


def mud_bricks(rng: random.Random) -> Grid:
    """Paint staggered rectangular adobe bricks (3 wide courses) with straw-flecked mortar."""
    field = periodic_field(rng, ((8, 0.75), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    # Three courses (11, 10, 11 px tall) yield classic wide adobe bricks distinct from 8px red brick.
    course_bounds = ((0, 11, 0), (11, 21, 9), (21, 32, 19))
    for y in range(SIZE):
        c_idx, y0, y1, offset = next(
            (i, a, b, off) for i, (a, b, off) in enumerate(course_bounds) if a <= y < b
        )
        vy = y - y0
        course_h = y1 - y0
        for x in range(SIZE):
            ux = (x + offset) % 16
            b_idx = (c_idx * 2 + ((x + offset) // 16)) % len(MUD_BRICK_TONES)
            is_mortar = vy == 0 or vy == course_h - 1 or ux == 0 or ux == 15
            if is_mortar:
                col = shift(
                    MUD_BRICK_MORTAR, round(field[y][x] * 9.0) + rng.randint(-5, 5)
                )
                if rng.random() < 0.16:
                    col = shift(MUD_STRAW_FLECK, rng.randint(-10, 10))
            else:
                shade = round(field[y][x] * 13.0) + rng.randint(-5, 5)
                if vy == 1 or ux == 1:
                    shade += 12
                elif vy == course_h - 2 or ux == 14:
                    shade -= 13
                col = shift(MUD_BRICK_TONES[b_idx], shade)
            paint_pixel(rows, x, y, col)
    for _ in range(36):
        sx, sy = rng.randrange(SIZE), rng.randrange(SIZE)
        dx, dy = rng.choice(((1, 0), (1, 1), (1, -1)))
        for step in range(rng.randint(2, 4)):
            paint_wrap(
                rows,
                sx + dx * step,
                sy + dy * step,
                shift(MUD_STRAW_FLECK, rng.randint(-9, 9)),
            )
    flecks(rows, rng, (98, 76, 54), 18, spread=5)
    return rows


def wattle_and_daub(rng: random.Random) -> Grid:
    """Paint warm mud plaster with one continuous horizontal exposed strip of woven sticks."""
    field = periodic_field(rng, ((8, 0.9), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()

    for y in range(SIZE):
        for x in range(SIZE):
            u = x * math.tau / SIZE
            # One continuous undulating strip (~25% exposed) links across tile edges without
            # zebra stripes or isolated dots, while faint ribs hint at wattle behind plaster.
            center = 18.0 + 1.4 * math.sin(u + 0.5)
            half_w = 2.9 + 1.2 * math.sin(u * 2.0 + 1.2) + field[y][x] * 1.15
            edge_dist = abs(y - center) - half_w

            if edge_dist < 0.0:
                row_slot = y % 4
                stake = (x % 8) in (3, 4)
                weave_over = ((x // 8) + (y // 4)) % 2 == 0
                if row_slot in (1, 2) and (not stake or weave_over):
                    lit = 14 if row_slot == 1 else -8
                    col = shift(WATTLE_TWIG_LIT, lit + rng.randint(-5, 5))
                elif stake and row_slot != 0:
                    col = shift(WATTLE_TWIG, -6 + rng.randint(-4, 4))
                elif row_slot == 3:
                    col = shift(WATTLE_TWIG, -14 + rng.randint(-4, 4))
                else:
                    col = shift(WATTLE_DARK, rng.randint(-4, 4))
            else:
                # Subtle horizontal reed shadows bleed gently through the upper/lower daub.
                rib = (
                    round(math.sin(y * math.tau / 4.0) * 2.2) if edge_dist < 7.0 else 0
                )
                smear = round(math.sin(y * 0.55 + field[y][x] * 2.2) * 2.5)
                tone = round(field[y][x] * 10.0) + smear + rib + rng.randint(-4, 4)
                base = blend_rgb(DAUB_BASE, DAUB_SHADE, max(0.0, -field[y][x] * 0.45))
                if edge_dist < 1.0:
                    tone -= 18
                elif edge_dist < 2.0:
                    tone += 6
                col = shift(base, tone)
            paint_pixel(rows, x, y, col)

    # Chopped golden straw flecks embedded in the earthen plaster.
    for _ in range(34):
        sx, sy = rng.randrange(SIZE), rng.randrange(SIZE)
        dx = rng.choice((-1, 1))
        paint_wrap(rows, sx, sy, shift(MUD_STRAW_FLECK, rng.randint(-10, 8)))
        paint_wrap(rows, sx + dx, sy, shift(DAUB_SHADE, -6))
    return rows


# ---------------------------------------------------------------------------
# 4. Hay bed textures and wispy protruding straw cards
# ---------------------------------------------------------------------------


def hay_bed_straw(rng: random.Random) -> Grid:
    """Paint loose, long crisscrossing golden bedding hay distinct from neat thatch."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            base = BED_STRAW_PALETTE[(x // 2 + y // 2) % len(BED_STRAW_PALETTE)]
            tone = round(field[y][x] * 12.0) + rng.randint(-7, 7)
            paint_pixel(rows, x, y, shift(base, tone))
    # Long overlapping golden stalks read as soft loose hay rather than speckled noise.
    for _ in range(130):
        sx, sy = rng.randrange(SIZE), rng.randrange(SIZE)
        angle = rng.uniform(0, math.tau)
        length = rng.randint(6, 12)
        col = rng.choice(BED_STRAW_PALETTE)
        ca, sa = math.cos(angle), math.sin(angle)
        for step in range(length):
            shade = -10 if step < 2 else (8 if step > length - 3 else 0)
            paint_wrap(
                rows,
                round(sx + ca * step),
                round(sy + sa * step),
                shift(col, shade + rng.randint(-5, 5)),
            )
    return rows


def hay_bed_pillow(rng: random.Random) -> Grid:
    """Paint a slightly paler, tighter-bunched straw bolster for the head pillow."""
    rows = hay_bed_straw(rng)
    for y in range(SIZE):
        for x in range(SIZE):
            rows[y][x] = (*shift(rows[y][x][:3], 12), OPAQUE)
    return rows


def hay_bed_frame(rng: random.Random) -> Grid:
    """Paint rustic oak side boards and corner rails for the thin bed base."""
    rows = grained(BED_WOOD, rng, patch=7, grain=5)
    for y in range(SIZE):
        for x in range(SIZE):
            seam = -20 if y in (24, 31) else (10 if y == 25 else 0)
            grain = round(math.sin(x * 0.35 + y * 0.2) * 5.0)
            rows[y][x] = (*shift(rows[y][x][:3], seam + grain), OPAQUE)
    return rows


def hay_bed_strands(rng: random.Random) -> Grid:
    """Paint slender curved golden straw blades across 3-row bands so cards stay thin and bent."""
    rows = blank_canvas()
    # Ten 3-row horizontal bands (rows 0..2, 3..5, ..., 27..29); each card uses uv height=3
    # stretched over ~0.65 units (~0.22 units per texel = less than half the old stick width),
    # letting a single 1px blade bend gently and taper softly instead of looking like a dowel.
    for band in range(10):
        base_y = band * 3 + 1
        length = rng.randint(18, 30)
        col = rng.choice(BED_STRAW_PALETTE)
        curve = rng.choice((-1, 1))
        for x in range(length):
            t = x / max(1, length - 1)
            # Gentle bow (at most +/- 1 px) breaks the ruler-straight chopstick silhouette.
            offset = curve if t > 0.72 else 0
            if band % 3 == 0 and t < 0.22:
                offset = -curve
            py = base_y + offset
            shade = round(-10.0 + 18.0 * t) + rng.randint(-5, 5)
            paint_pixel(rows, x, py, shift(col, shade))
    return rows


# ---------------------------------------------------------------------------
# 5. Cattail root textures & slender radial rootlet cards
# ---------------------------------------------------------------------------


def _cattail_root_body(
    rng: random.Random, base: RGB, dark: RGB, lit: RGB, *, charred: bool
) -> Grid:
    """Paint knobby ringed rhizome skin (raw pale cream-tan or smoothly toasted amber)."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
    rows = grained(base, rng, patch=7, grain=5)
    for y in range(SIZE):
        for x in range(SIZE):
            ring = x % 7
            tone = -18 if ring == 0 else (12 if ring == 2 else 0)
            shade = (
                tone
                + round(field[y][x] * 12.0)
                + (10 if y % 8 in (1, 2) else (-10 if y % 8 in (6, 7) else 0))
            )
            col = shift(rows[y][x][:3], shade)
            if charred and field[y][x] < -0.22:
                col = blend_rgb(
                    col, ROOT_ROAST_CHAR, min(0.75, (-field[y][x] - 0.15) * 1.4)
                )
            paint_pixel(rows, x, y, col)
    flecks(rows, rng, lit, 22, spread=6)
    flecks(rows, rng, dark, 16, spread=5)
    return rows


def _cattail_root_stem(rng: random.Random, base: RGB, pale: RGB) -> Grid:
    """Paint the cut greenish-white (or seared olive-brown) shoot stub at one rhizome end."""
    rows = grained(base, rng, patch=7, grain=5)
    for y in range(SIZE):
        for x in range(SIZE):
            stripe = 14 if x % 4 == 1 else (-10 if x % 4 == 3 else 0)
            col = blend_rgb(rows[y][x][:3], pale, 0.45 if y < 10 else 0.12)
            paint_pixel(rows, x, y, shift(col, stripe))
    return rows


def _cattail_root_fibers(rng: random.Random, main: RGB, tip: RGB) -> Grid:
    """Paint single-pixel fine rootlet strips matching dry_grass_ends.png layout."""
    rows = blank_canvas()
    for row in range(1, SIZE, 2):
        length = rng.randint(10, 26)
        for x in range(length):
            t = x / max(1, length - 1)
            col = blend_rgb(main, tip, t)
            paint_pixel(rows, x, row, shift(col, rng.randint(-6, 6)))
    return rows


# ---------------------------------------------------------------------------
# 6. Improved clay soil and turf overlay (48-block readability + 4 seasons)
# ---------------------------------------------------------------------------


def clay_soil(rng: random.Random) -> Grid:
    """Paint matte cool slate-putty clay loam clearly distinct from teal water and stone."""
    broad = periodic_field(rng, ((8, 0.85), (4, 0.55), (2, 0.25)))
    clods = periodic_field(rng, ((4, 0.9), (2, 0.45)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = broad[y][x] * 0.68 + clods[y][x] * 0.32
            if val > 0.22:
                col = blend_rgb(CLAY_SOIL_BASE, CLAY_SOIL_LIGHT, min(1.0, val - 0.12))
            elif val < -0.22:
                col = blend_rgb(
                    CLAY_SOIL_BASE, CLAY_SOIL_DARK_CLOD, min(1.0, -val * 0.85)
                )
            else:
                col = CLAY_SOIL_BASE
            paint_pixel(rows, x, y, shift(col, round(val * 12.0) + rng.randint(-4, 4)))

    for cx, cy in stratified_points(rng, 4):
        rx = rng.uniform(2.0, 3.2)
        ry = rng.uniform(1.8, 3.0)
        polarity = rng.choice((-1, 1))
        for dy in range(-3, 4):
            for dx in range(-3, 4):
                d = math.hypot(dx / rx, dy / ry)
                if d < 1.0:
                    px = int(cx + dx) % SIZE
                    py = int(cy + dy) % SIZE
                    delta = round((1.0 - d) * 7.0 * polarity)
                    paint_wrap(rows, px, py, shift(rows[py][px][:3], delta))

    for _ in range(22):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        paint_pixel(rows, x, y, shift(CLAY_SOIL_WARM_FLECK, rng.randint(-6, 6)))
    for _ in range(14):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        paint_pixel(rows, x, y, shift(CLAY_SOIL_DARK_CLOD, rng.randint(-5, 5)))
    return rows


def clay_turf_overlay(rng: random.Random) -> Grid:
    """Paint a sparser (~26% cover) clumped greyscale grass overlay so clay reads clearly at 48 blocks."""
    clump_field = periodic_field(rng, ((8, 0.9), (4, 0.75), (2, 0.25)))
    blade_field = periodic_field(rng, ((4, 0.45), (2, 0.75)))
    scored = sorted(
        clump_field[y][x] + 0.18 * blade_field[y][x]
        for y in range(SIZE)
        for x in range(SIZE)
    )
    target_cover = 0.26
    threshold = scored[int((1.0 - target_cover) * len(scored))]

    raw = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            score = clump_field[y][x] + 0.18 * blade_field[y][x]
            if score >= threshold:
                edge_lift = min(1.0, (score - threshold) * 3.0)
                base_tone = round(148 + 56 * edge_lift + 16 * blade_field[y][x])
                tone = max(96, min(244, base_tone + rng.randint(-10, 10)))
                raw[y][x] = (tone, tone, tone, OPAQUE)

    cleaned = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            if raw[y][x][3] == 0:
                continue
            neighbours = sum(
                1
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))
                if raw[(y + dy) % SIZE][(x + dx) % SIZE][3] > 0
            )
            if neighbours >= 1:
                cleaned[y][x] = raw[y][x]
    return tinted(cleaned, TURF_OVERLAY_LUMINANCE)


# ---------------------------------------------------------------------------
# 7. Berry bush and cutting plant sheets (binary alpha)
# ---------------------------------------------------------------------------


def _paint_strawberry_sheet(rng: random.Random, *, ripe: bool) -> Grid:
    """Paint low-growing trifoliate strawberry foliage with white blossoms or red berries."""
    rows = blank_canvas()
    for sx, tx, ty in ((8, 5, 18), (15, 16, 13), (22, 26, 17), (12, 8, 22)):
        _draw_line(rows, sx, 31, tx, ty, STRAW_LEAF[0])
    for _ in range(18):
        cx = rng.uniform(5, 27)
        cy = rng.uniform(11, 29)
        if math.hypot((cx - 15.5) / 14.0, (cy - 22.0) / 12.5) > 1.05:
            continue
        _draw_trifoliate(
            rows, cx, cy, rng.uniform(4.2, 5.6), rng.uniform(-2.6, -0.5), STRAW_LEAF
        )
    if ripe:
        for bx, by in ((7, 21), (13, 17), (19, 22), (24, 18), (11, 25), (18, 27)):
            _draw_berry_dot(
                rows,
                bx,
                by,
                2.25,
                STRAWBERRY_DEEP,
                STRAWBERRY_MID,
                STRAWBERRY_LIT,
                conical=True,
                seeds=True,
            )
            paint_pixel(rows, bx, by - 2, STRAW_LEAF[2])
            paint_pixel(rows, bx - 1, by - 2, STRAW_LEAF[1])
            paint_pixel(rows, bx + 1, by - 2, STRAW_LEAF[1])
    else:
        for fx, fy in ((8, 17), (16, 13), (23, 18), (13, 24), (20, 22)):
            for dx, dy in (
                (0, -2),
                (0, 2),
                (-2, 0),
                (2, 0),
                (-1, -1),
                (1, -1),
                (-1, 1),
                (1, 1),
            ):
                col = STRAW_FLOWER if dy <= 0 else STRAW_FLOWER_SHADE
                paint_pixel(rows, fx + dx, fy + dy, col)
            paint_pixel(rows, fx, fy, STRAW_FLOWER_EYE)
    _clear_border(rows, top=True, left=True, right=True)
    return rows


def _paint_lingonberry_sheet(rng: random.Random, *, ripe: bool) -> Grid:
    """Paint dense dark-green evergreen lingonberry twigs with tight crimson clusters."""
    rows = blank_canvas()
    for sx, tx, ty in ((8, 6, 12), (14, 13, 8), (19, 21, 9), (24, 26, 14)):
        _draw_line(rows, sx, 31, tx, ty, STICK_DARK)
    for _ in range(74):
        cx = rng.uniform(4, 28)
        cy = rng.uniform(7, 29)
        if math.hypot((cx - 15.5) / 14.0, (cy - 19.5) / 13.5) > 1.02:
            continue
        _draw_oval_leaf(
            rows,
            cx,
            cy,
            rng.uniform(3.0, 4.4),
            rng.uniform(2.0, 2.8),
            rng.uniform(-math.pi, math.pi),
            LINGON_LEAF,
        )
    if ripe:
        for sx, sy in (
            (8, 14),
            (15, 11),
            (22, 15),
            (10, 21),
            (17, 19),
            (23, 23),
            (14, 26),
        ):
            for ox, oy in ((0, 0), (2, 1), (-1, 2), (1, 3)):
                _draw_berry_dot(
                    rows,
                    sx + ox,
                    sy + oy,
                    1.15,
                    LINGON_DEEP,
                    LINGON_MID,
                    LINGON_LIT,
                )
    _clear_border(rows, top=True, left=True, right=True)
    return rows


def _paint_acerola_sheet(rng: random.Random, *, ripe: bool) -> Grid:
    """Paint airy slender acerola branches with bright green leaves and glossy cherries."""
    rows = blank_canvas()
    branches = (
        ((15, 31), (10, 18), (4, 8)),
        ((16, 31), (15, 14), (14, 3)),
        ((16, 31), (22, 16), (28, 7)),
        ((13, 22), (7, 15), (3, 14)),
        ((19, 20), (25, 14), (29, 13)),
    )
    for p0, p1, p2 in branches:
        _draw_line(rows, *p0, *p1, STICK_MID)
        _draw_line(rows, *p1, *p2, STICK_LIT)
    for _ in range(44):
        bx, by = rng.uniform(3, 29), rng.uniform(3, 26)
        near_branch = any(
            math.hypot(
                bx - (p1[0] * 0.5 + p2[0] * 0.5), by - (p1[1] * 0.5 + p2[1] * 0.5)
            )
            < 7.5
            for _, p1, p2 in branches
        )
        if not near_branch and rng.random() < 0.72:
            continue
        _draw_oval_leaf(
            rows,
            bx,
            by,
            rng.uniform(3.6, 5.2),
            rng.uniform(2.0, 2.8),
            rng.uniform(-math.pi, math.pi),
            ACEROLA_LEAF,
        )
    if ripe:
        for bx, by in (
            (6, 10),
            (14, 6),
            (25, 9),
            (9, 17),
            (19, 14),
            (27, 15),
            (15, 21),
        ):
            _draw_berry_dot(rows, bx, by, 1.7, ACEROLA_DEEP, ACEROLA_MID, ACEROLA_LIT)
            paint_pixel(rows, bx - 1, by - 1, ACEROLA_LIT)
            paint_pixel(rows, bx, by - 2, STICK_DARK)
    _clear_border(rows, top=True)
    return rows


def _paint_cutting_sheet(species: str) -> Grid:
    """Paint a single freshly planted slender twig with two or three species-matched leaves."""
    rows = blank_canvas()
    if species == "blueberry":
        _draw_line(rows, 15, 31, 16, 12, STICK_DARK)
        _draw_line(rows, 16, 20, 20, 15, STICK_MID)
        _draw_oval_leaf(rows, 16, 12, 6.2, 3.2, -1.25, BLUEBERRY_CUT_LEAF)
        _draw_oval_leaf(rows, 20, 15, 5.8, 3.0, -0.35, BLUEBERRY_CUT_LEAF)
        _draw_oval_leaf(rows, 15, 22, 5.6, 2.8, -2.5, BLUEBERRY_CUT_LEAF)
    elif species == "strawberry":
        _draw_line(rows, 15, 31, 16, 19, STRAW_LEAF[0])
        _draw_line(rows, 16, 23, 10, 18, STRAW_LEAF[1])
        _draw_trifoliate(rows, 16, 18, 7.2, -1.35, STRAW_LEAF)
        _draw_oval_leaf(rows, 10, 18, 4.8, 3.0, -2.3, STRAW_LEAF, serrated=True)
    elif species == "lingonberry":
        _draw_line(rows, 16, 31, 16, 14, STICK_DARK)
        for cx, cy, ang in (
            (16, 14, -1.5),
            (15, 19, -2.55),
            (17, 19, -0.55),
            (16, 24, -2.2),
        ):
            _draw_oval_leaf(rows, cx, cy, 4.4, 3.0, ang, LINGON_LEAF)
    else:  # acerola
        _draw_line(rows, 15, 31, 17, 10, STICK_MID)
        _draw_line(rows, 16, 21, 11, 16, STICK_LIT)
        _draw_oval_leaf(rows, 17, 10, 6.8, 3.2, -1.1, ACEROLA_LEAF)
        _draw_oval_leaf(rows, 11, 16, 6.2, 2.9, -2.45, ACEROLA_LEAF)
        _draw_oval_leaf(rows, 17, 18, 5.8, 2.8, -0.25, ACEROLA_LEAF)
    _clear_border(rows, top=True, left=True, right=True)
    return rows


# ---------------------------------------------------------------------------
# 8. Item3d textures for berries
# ---------------------------------------------------------------------------


def _berry_fruit_tex(
    rng: random.Random,
    deep: RGB,
    mid: RGB,
    lit: RGB,
    *,
    seeds: bool = False,
) -> Grid:
    """Paint a plump rounded berry texture with naturally scattered achenes when requested."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            u = ((x % 16) - 7.5) / 7.5
            v = ((y % 16) - 7.5) / 7.5
            d = math.hypot(u, v)
            if u < -0.1 and v < -0.1 and d < 0.72:
                col = blend_rgb(mid, lit, 0.72)
            elif d > 0.72 or v > 0.5:
                col = blend_rgb(mid, deep, min(1.0, (d - 0.35) * 1.1))
            else:
                col = mid
            paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
    if seeds:
        # Irregular stratified single-pixel achenes avoid artificial diagonal stripes.
        for sx, sy in stratified_points(rng, 5):
            px, py = round(sx) % SIZE, round(sy) % SIZE
            paint_pixel(rows, px, py, shift(STRAWBERRY_SEED, rng.randint(-12, 8)))
    return rows


def _leaf_item_tex(rng: random.Random, pal: tuple[RGB, RGB, RGB]) -> Grid:
    """Paint two-tone foliage texture for 3D berry item calyxes and sprigs."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            vein = abs((x - y) % 6 - 3)
            base = pal[0] if vein == 0 else (pal[2] if (x + y) % 5 < 2 else pal[1])
            paint_pixel(rows, x, y, shift(base, rng.randint(-7, 7)))
    return rows


# ---------------------------------------------------------------------------
# 9. 16x16 icons (scaled 2x to 32x32) and 16x16 UI checkboxes
# ---------------------------------------------------------------------------

ICON_PALETTE: dict[str, RGB] = {
    "d": DOOR_DARK,
    "w": DOOR_BOARD_TONES[0],
    "l": DOOR_LEDGE,
    "h": DOOR_HINGE_LIT,
    "r": DOOR_ROPE,
    "s": BED_STRAW_PALETTE[2],
    "S": BED_STRAW_PALETTE[0],
    "p": BED_STRAW_PALETTE[4],
    "b": BED_WOOD,
    "B": DOOR_DARK,
    "k": ROOT_RAW_BASE,
    "K": ROOT_RAW_DARK,
    "P": ROOT_RAW_LIT,
    "o": ROOT_ROAST_BASE,
    "O": ROOT_ROAST_DARK,
    "g": ROOT_ROAST_LIT,
    "c": ROOT_ROAST_CHAR,
    "m": ROOT_RAW_STEM,
    "M": ROOT_RAW_STEM_PALE,
    "n": ROOT_ROAST_STEM,
    "N": ROOT_ROAST_STEM_PALE,
    "1": STRAWBERRY_DEEP,
    "2": STRAWBERRY_MID,
    "3": STRAWBERRY_LIT,
    "y": STRAWBERRY_SEED,
    "4": LINGON_DEEP,
    "5": LINGON_MID,
    "6": LINGON_LIT,
    "7": ACEROLA_DEEP,
    "8": ACEROLA_MID,
    "9": ACEROLA_LIT,
    "e": STRAW_LEAF[1],
    "E": STRAW_LEAF[0],
    "f": LINGON_LEAF[1],
    "F": LINGON_LEAF[0],
    "a": ACEROLA_LEAF[2],
    "A": ACEROLA_LEAF[1],
    "t": STICK_MID,
    "T": STICK_DARK,
    "u": BLUEBERRY_CUT_LEAF[1],
    "U": BLUEBERRY_CUT_LEAF[0],
}

ICON_SPRITES: dict[str, tuple[int, int, list[str]]] = {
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
    "hay_bed": (
        1,
        4,
        [
            " ppp          ",
            "pppSSsssssSSs ",
            "pSSssssSssSss ",
            "ssssSssssSsssS",
            "bBBBBBBBBBBBBb",
            "bB          Bb",
        ],
    ),
    "cattail_root": (
        1,
        1,
        [
            "            M ",
            "           Mm ",
            "          Pm  ",
            "        PPk   ",
            "       Pkk    ",
            "     PkkK     ",
            "    kkK   K   ",
            "   kK         ",
            "  PK   K      ",
            " kK           ",
            "K  K          ",
            "              ",
        ],
    ),
    "roasted_cattail_root": (
        1,
        1,
        [
            "            N ",
            "           Nn ",
            "          gn  ",
            "        ggo   ",
            "       goo    ",
            "     gcoO     ",
            "    ooO   O   ",
            "   oO         ",
            "  gO   O      ",
            " oO           ",
            "O  O          ",
            "              ",
        ],
    ),
    "strawberry": (
        3,
        2,
        [
            "  Eee eE  ",
            "   eEEe   ",
            "  322221  ",
            " 32y22y21 ",
            " 2222y221 ",
            " 2y222221 ",
            "  22y221  ",
            "  222y11  ",
            "   2211   ",
            "    11    ",
        ],
    ),
    "lingonberry": (
        3,
        3,
        [
            "  ff  TT  ",
            " Ff  Tff  ",
            "    654FF ",
            " 654554   ",
            " 554  654 ",
            "  4  554  ",
            "  654 4   ",
            "  54      ",
        ],
    ),
    "acerola": (
        2,
        2,
        [
            "   aAAa  t  ",
            "    AA  tT  ",
            "  9888 t  t ",
            " 98887t 9887",
            " 88887 98887",
            " 8887  88887",
            "  77   8887 ",
            "        77  ",
        ],
    ),
    "blueberry_cutting": (
        4,
        2,
        [
            "   uuU  ",
            "  uuU   ",
            "   T uU ",
            "   Tuu  ",
            " uUT    ",
            "  UT    ",
            "   T    ",
            "   T    ",
            "   T    ",
            "   T    ",
        ],
    ),
    "strawberry_cutting": (
        3,
        2,
        [
            "   eee    ",
            " eEeEee   ",
            " eE e eE  ",
            "  E e     ",
            "    e ee  ",
            "    EEe   ",
            "    E     ",
            "    E     ",
            "    E     ",
            "    E     ",
        ],
    ),
    "lingonberry_cutting": (
        4,
        2,
        [
            "   FF   ",
            "  fFFf  ",
            "   T    ",
            " fFTFF  ",
            " F T F  ",
            "   T    ",
            "  FT    ",
            "   T    ",
            "   T    ",
            "   T    ",
        ],
    ),
    "acerola_cutting": (
        3,
        2,
        [
            "     aAA  ",
            "    aAA   ",
            "    t     ",
            " aAAt     ",
            "  AAt aA  ",
            "    taA   ",
            "    t     ",
            "    t     ",
            "    t     ",
            "    t     ",
        ],
    ),
}


def goal_checkbox(*, done: bool) -> Grid:
    """Paint a 16x16 handbook goal checkbox matching the calm gold-and-slate palette."""
    size = 16
    edge: RGB = (146, 126, 86) if done else (94, 114, 122)
    fill: RGB = (38, 48, 42) if done else (18, 28, 34)
    inner_hi: RGB = (64, 78, 66) if done else (32, 46, 54)
    tick: RGB = (255, 204, 102)
    tick_shade: RGB = (196, 146, 62)

    rows: Grid = [[(0, 0, 0, 0)] * size for _ in range(size)]
    for y in range(2, 14):
        for x in range(2, 14):
            if x in (2, 13) or y in (2, 13):
                rows[y][x] = (*edge, OPAQUE)
            elif x == 3 or y == 3:
                rows[y][x] = (*inner_hi, OPAQUE)
            else:
                rows[y][x] = (*fill, OPAQUE)
    if done:
        for cx, cy in (
            (5, 8),
            (6, 9),
            (7, 10),
            (8, 9),
            (9, 8),
            (10, 7),
            (11, 6),
            (12, 5),
        ):
            rows[cy][cx] = (*tick, OPAQUE)
            if cy + 1 < 13:
                rows[cy + 1][cx] = (*tick_shade, OPAQUE)
    return rows


# ---------------------------------------------------------------------------
# 10. Card model builders
# ---------------------------------------------------------------------------


def _upright_card(
    texture: str,
    x: float,
    z: float,
    width: float,
    height: float,
    rotate: tuple[float, float, float],
    *,
    y: float = 0.0,
    shade: tuple[float, float] = (0.82, 1.0),
) -> dict[str, Any]:
    """Create a vertical card standing on (x, y, z) pivoted at its bottom centre."""
    return {
        "texture": texture,
        "from": [x - width / 2.0, y, z],
        "to": [x + width / 2.0, y + height, z],
        "uv": [0, 0, SIZE, SIZE],
        "pivot": [x, y, z],
        "rotate": list(rotate),
        "shade": list(shade),
    }


def _flat_card(
    texture: str,
    x: float,
    y: float,
    z: float,
    span: float,
    rotate: tuple[float, float, float],
    *,
    shade: tuple[float, float] = (0.92, 1.0),
) -> dict[str, Any]:
    """Create a horizontal canopy card centred on (x, y, z)."""
    half = span / 2.0
    return {
        "texture": texture,
        "from": [x - half, y, z - half],
        "to": [x + half, y, z + half],
        "uv": [0, 0, SIZE, SIZE],
        "pivot": [x, y, z],
        "rotate": list(rotate),
        "shade": list(shade),
    }


def _bush_cards(species: str, variant: int) -> list[dict[str, Any]]:
    """Build deterministic card layouts tailored to each berry species silhouette."""
    rng = random.Random(f"bush:{species}:{variant}")
    cards: list[dict[str, Any]] = []
    if species == "strawberry":
        for i in range(6):
            yaw = i * 60.0 + rng.uniform(-16.0, 16.0)
            tilt = rng.uniform(32.0, 48.0)
            rad = rng.uniform(2.0, 3.6)
            cx = 8.0 + math.sin(math.radians(yaw)) * rad
            cz = 8.0 + math.cos(math.radians(yaw)) * rad
            cards.append(
                _upright_card(
                    "leaves",
                    cx,
                    cz,
                    rng.uniform(10.5, 13.0),
                    rng.uniform(6.0, 7.8),
                    (tilt, yaw, rng.uniform(-8.0, 8.0)),
                    shade=(0.82, 0.98),
                )
            )
        cards.append(
            _flat_card(
                "leaves",
                8.0,
                rng.uniform(3.4, 4.4),
                8.0,
                11.5,
                (8.0, variant * 43.0, 0.0),
            )
        )
        return cards
    if species == "lingonberry":
        for i in range(7):
            yaw = i * (360.0 / 7.0) + rng.uniform(-14.0, 14.0)
            tilt = rng.uniform(10.0, 24.0)
            rad = rng.uniform(2.2, 3.8)
            cx = 8.0 + math.sin(math.radians(yaw)) * rad
            cz = 8.0 + math.cos(math.radians(yaw)) * rad
            cards.append(
                _upright_card(
                    "leaves",
                    cx,
                    cz,
                    rng.uniform(10.0, 12.2),
                    rng.uniform(7.5, 9.2),
                    (tilt, yaw, rng.uniform(-6.0, 6.0)),
                    shade=(0.80, 0.98),
                )
            )
        cards.append(
            _flat_card(
                "leaves",
                7.8,
                rng.uniform(6.8, 7.8),
                8.2,
                11.0,
                (10.0, variant * 37.0, 0.0),
            )
        )
        cards.append(
            _flat_card(
                "leaves",
                8.3,
                rng.uniform(5.2, 6.2),
                7.6,
                11.8,
                (-9.0, 95.0 + variant * 29.0, 0.0),
            )
        )
        return cards
    # Acerola: tall loose warm-climate shrub (height 14..16).
    for i in range(8):
        yaw = i * 45.0 + rng.uniform(-18.0, 18.0)
        tilt = rng.uniform(-12.0, 20.0)
        rad = rng.uniform(1.4, 3.2)
        cx = 8.0 + math.sin(math.radians(yaw)) * rad
        cz = 8.0 + math.cos(math.radians(yaw)) * rad
        cards.append(
            _upright_card(
                "leaves",
                cx,
                cz,
                rng.uniform(12.0, 14.5),
                rng.uniform(14.0, 16.0),
                (tilt, yaw, rng.uniform(-8.0, 8.0)),
                shade=(0.82, 1.0),
            )
        )
    cards.append(
        _flat_card(
            "leaves",
            8.0,
            rng.uniform(12.4, 13.8),
            8.0,
            13.0,
            (12.0, variant * 51.0, 0.0),
        )
    )
    return cards


def _cutting_cards(species: str, variant: int) -> list[dict[str, Any]]:
    """Build two slender crossed cards representing a newly planted cutting."""
    rng = random.Random(f"cutting:{species}:{variant}")
    height = {"blueberry": 7.0, "strawberry": 5.8, "lingonberry": 6.2, "acerola": 8.0}[
        species
    ]
    yaw = variant * 57.0 + rng.uniform(-12.0, 12.0)
    lean = rng.uniform(-6.0, 8.0)
    return [
        _upright_card(
            "cutting", 8.0, 8.0, 8.0, height, (lean, yaw, 0.0), shade=(0.86, 1.0)
        ),
        _upright_card(
            "cutting",
            8.0,
            8.0,
            7.4,
            height * 0.92,
            (-lean * 0.7, yaw + 86.0, 0.0),
            shade=(0.84, 0.98),
        ),
    ]


def _hay_bed_cards(*, head: bool) -> list[dict[str, Any]]:
    """Scatter 16 slender curved straw wisps loosely across top and edges of one bed half."""
    rng = random.Random(f"hay-bed-cards:{'head' if head else 'foot'}")
    cards: list[dict[str, Any]] = []

    def stem(
        x0: float,
        y0: float,
        z0: float,
        length: float,
        rot: tuple[float, float, float],
        *,
        band: int,
        flat: bool = False,
        shade: tuple[float, float] = (0.80, 0.98),
    ) -> dict[str, Any]:
        # Each 3px-tall band spans 0.66 units (~0.22 units per pixel), making blades twice as
        # slender as a 0.5-unit single-row card while allowing a gentle natural curve.
        uv_y = (band % 10) * 3
        uv_end = min(SIZE, max(16, round(length * 4.5)))
        if flat:
            return {
                "texture": "strands",
                "from": [x0, y0, z0 - 0.33],
                "to": [x0 + length, y0, z0 + 0.33],
                "uv": [0, uv_y, uv_end, uv_y + 3],
                "pivot": [x0, y0, z0],
                "rotate": list(rot),
                "shade": list(shade),
            }
        return {
            "texture": "strands",
            "from": [x0, y0 - 0.33, z0],
            "to": [x0 + length, y0 + 0.33, z0],
            "uv": [0, uv_y, uv_end, uv_y + 3],
            "pivot": [x0, y0, z0],
            "rotate": list(rot),
            "shade": list(shade),
        }

    # 3 slender wisps per long side — tucked deeper in with short soft overhang (~1.6..3.0 u).
    for i in range(3):
        zw = rng.uniform(2.2, 13.8)
        ze = rng.uniform(2.2, 13.8)
        yw = rng.uniform(3.8, 4.7)
        ye = rng.uniform(3.8, 4.7)
        cards.append(
            stem(
                3.8,
                yw,
                zw,
                rng.uniform(4.2, 5.6),
                (rng.uniform(-10, 10), rng.uniform(122, 232), rng.uniform(-12, 8)),
                band=i * 2,
            )
        )
        cards.append(
            stem(
                12.2,
                ye,
                ze,
                rng.uniform(4.2, 5.6),
                (rng.uniform(-10, 10), rng.uniform(-58, 52), rng.uniform(-12, 8)),
                band=i * 2 + 1,
            )
        )

    # 4 wisps spilling softly over the outer head (-Z) or foot (+Z) rim (slightly drooped).
    end_z = 3.2 if head else 12.8
    for i in range(4):
        x = 3.0 + i * 3.2 + rng.uniform(-0.7, 0.7)
        y = rng.uniform(4.2, 5.5 if head else 4.7)
        base_yaw = rng.uniform(48, 132) if head else rng.uniform(-132, -48)
        cards.append(
            stem(
                x,
                y,
                end_z,
                rng.uniform(4.0, 5.4),
                (rng.uniform(-8, 8), base_yaw, rng.uniform(-10, 6)),
                band=i + 4,
            )
        )

    # 6 wisps resting nearly flat across the mattress top (including across the Z seam).
    for i in range(6):
        x = rng.uniform(3.2, 11.4)
        z = (
            rng.uniform(11.2, 14.8)
            if (head and i == 0)
            else (
                rng.uniform(0.6, 4.0)
                if (not head and i == 0)
                else rng.uniform(2.6, 13.4)
            )
        )
        y = rng.uniform(5.05, 5.14)
        cards.append(
            stem(
                x,
                y,
                z,
                rng.uniform(4.8, 7.6),
                (rng.uniform(-2.5, 3.0), rng.uniform(0, 360), rng.uniform(-3.0, 4.0)),
                band=i + 3,
                flat=True,
                shade=(0.86, 1.0),
            )
        )
    return cards


def _cattail_root_cards() -> list[dict[str, Any]]:
    """Radiate 12 slender 1px rootlet cards of varied length flat across the ground around nodes."""
    rng = random.Random("cattail-root-cards")
    cards: list[dict[str, Any]] = []
    # Anchor points follow the bent segmented rhizome (X=2..13, Z=6.5..8.5).
    anchors = (
        (2.8, 7.4, 155.0),
        (3.4, 7.6, -142.0),
        (4.6, 6.4, 112.0),
        (5.8, 6.2, 68.0),
        (6.2, 7.8, -88.0),
        (7.4, 6.6, 128.0),
        (8.6, 7.9, -54.0),
        (9.4, 7.1, 44.0),
        (10.8, 8.0, -118.0),
        (11.6, 7.2, 82.0),
        (12.6, 8.6, -34.0),
        (13.2, 7.4, 22.0),
    )
    for i, (ax, az, yaw) in enumerate(anchors):
        length = rng.uniform(2.4, 5.2)
        row = 1 + (i * 2) % 30
        uv_end = min(SIZE, max(10, round(length * 5)))
        cards.append(
            {
                "texture": "fibers",
                "from": [ax, 0.22 + (i % 3) * 0.08, az - 0.22],
                "to": [ax + length, 0.22 + (i % 3) * 0.08, az + 0.22],
                "uv": [0, row, uv_end, row + 1],
                "pivot": [ax, 0.22 + (i % 3) * 0.08, az],
                "rotate": [
                    rng.uniform(-4, 6),
                    yaw + rng.uniform(-14, 14),
                    rng.uniform(-4, 8),
                ],
                "shade": [0.76, 0.96],
            }
        )
    return cards


# ---------------------------------------------------------------------------
# 11. Generator registries and pack output
# ---------------------------------------------------------------------------

BLOCK_GENERATORS = {
    "door_lower": lambda rng: _door_slice(rng, upper=False, mirror=False, braced=True),
    "door_upper": lambda rng: _door_slice(rng, upper=True, mirror=False, braced=True),
    "door_lower_back": lambda rng: _door_slice(
        rng, upper=False, mirror=True, braced=True
    ),
    "door_upper_back": lambda rng: _door_slice(
        rng, upper=True, mirror=True, braced=True
    ),
    "door_edge": door_edge,
    "door_handle": door_handle_tex,
    "fence_stick_bark": fence_stick_bark,
    "fence_stick_rail": fence_stick_rail,
    "fence_plank": fence_plank_tex,
    "fence_post": fence_post_tex,
    "thatch_side": thatch_side,
    "thatch_top": thatch_top,
    "straw_bale_side": straw_bale_side,
    "straw_bale_top": straw_bale_top,
    "straw_bale_end": straw_bale_end,
    "rammed_earth": rammed_earth,
    "mud_bricks": mud_bricks,
    "wattle_and_daub": wattle_and_daub,
    "hay_bed_straw": hay_bed_straw,
    "hay_bed_pillow": hay_bed_pillow,
    "hay_bed_frame": hay_bed_frame,
    "hay_bed_strands": hay_bed_strands,
    "clay_soil": clay_soil,
    "clay_turf_overlay": clay_turf_overlay,
}

ITEM3D_GENERATORS = {
    "cattail_root": lambda rng: _cattail_root_body(
        rng, ROOT_RAW_BASE, ROOT_RAW_DARK, ROOT_RAW_LIT, charred=False
    ),
    "cattail_root_fibers": lambda rng: _cattail_root_fibers(
        rng, ROOT_RAW_FIBER, ROOT_RAW_LIT
    ),
    "cattail_root_stem": lambda rng: _cattail_root_stem(
        rng, ROOT_RAW_STEM, ROOT_RAW_STEM_PALE
    ),
    "roasted_cattail_root": lambda rng: _cattail_root_body(
        rng, ROOT_ROAST_BASE, ROOT_ROAST_DARK, ROOT_ROAST_LIT, charred=True
    ),
    "roasted_cattail_root_fibers": lambda rng: _cattail_root_fibers(
        rng, ROOT_ROAST_DARK, ROOT_ROAST_BASE
    ),
    "roasted_cattail_root_stem": lambda rng: _cattail_root_stem(
        rng, ROOT_ROAST_STEM, ROOT_ROAST_STEM_PALE
    ),
    "strawberry": lambda rng: _berry_fruit_tex(
        rng, STRAWBERRY_DEEP, STRAWBERRY_MID, STRAWBERRY_LIT, seeds=True
    ),
    "strawberry_leaf": lambda rng: _leaf_item_tex(rng, STRAW_LEAF),
    "lingonberry": lambda rng: _berry_fruit_tex(
        rng, LINGON_DEEP, LINGON_MID, LINGON_LIT
    ),
    "lingonberry_leaf": lambda rng: _leaf_item_tex(rng, LINGON_LEAF),
    "acerola": lambda rng: _berry_fruit_tex(
        rng, ACEROLA_DEEP, ACEROLA_MID, ACEROLA_LIT
    ),
    "acerola_leaf": lambda rng: _leaf_item_tex(rng, ACEROLA_LEAF),
}

PLANT_GENERATORS = {
    "strawberry_leaf": lambda rng: _paint_strawberry_sheet(rng, ripe=False),
    "strawberry_leaf_ripe": lambda rng: _paint_strawberry_sheet(rng, ripe=True),
    "lingonberry_leaf": lambda rng: _paint_lingonberry_sheet(rng, ripe=False),
    "lingonberry_leaf_ripe": lambda rng: _paint_lingonberry_sheet(rng, ripe=True),
    "acerola_leaf": lambda rng: _paint_acerola_sheet(rng, ripe=False),
    "acerola_leaf_ripe": lambda rng: _paint_acerola_sheet(rng, ripe=True),
    "blueberry_cutting": lambda _rng: _paint_cutting_sheet("blueberry"),
    "strawberry_cutting": lambda _rng: _paint_cutting_sheet("strawberry"),
    "lingonberry_cutting": lambda _rng: _paint_cutting_sheet("lingonberry"),
    "acerola_cutting": lambda _rng: _paint_cutting_sheet("acerola"),
}


def generate_all(pack_dir: Path) -> None:
    """Write every camp-forming texture, card model and UI icon deterministically."""
    tex_root = pack_dir / "textures"
    generated_blocks: dict[str, Grid] = {}
    generated_item3d: dict[str, Grid] = {}
    generated_plants: dict[str, Grid] = {}

    for folder, table, prefix, cache in (
        ("block", BLOCK_GENERATORS, "block:", generated_blocks),
        ("item3d", ITEM3D_GENERATORS, "item3d:", generated_item3d),
        ("plant", PLANT_GENERATORS, "plant:", generated_plants),
    ):
        target = tex_root / folder
        target.mkdir(parents=True, exist_ok=True)
        for name, generator in table.items():
            rows = generator(random.Random(f"{prefix}{name}"))
            cache[name] = rows
            (target / f"{name}.png").write_bytes(encode(rows))

    icon_dir = tex_root / "item"
    icon_dir.mkdir(parents=True, exist_ok=True)
    for name in ICON_SPRITES:
        icon = item_icon(name, ICON_SPRITES, ICON_PALETTE)
        (icon_dir / f"{name}.png").write_bytes(encode(icon))

    ui_dir = DEFAULT_UI if pack_dir == DEFAULT_PACK else pack_dir / "ui"
    ui_dir.mkdir(parents=True, exist_ok=True)
    (ui_dir / "goal_done.png").write_bytes(encode(goal_checkbox(done=True)))
    (ui_dir / "goal_open.png").write_bytes(encode(goal_checkbox(done=False)))

    models_dir = pack_dir / "models"
    for name, head in (("hay-bed", False), ("hay-bed-head", True)):
        _dump_model(
            models_dir / f"{name}.json",
            {"strands": "block/hay_bed_strands"},
            _hay_bed_cards(head=head),
            {"strands": generated_blocks["hay_bed_strands"]},
        )

    for name in ("cattail-root", "roasted-cattail-root"):
        tex_key = f"{name.replace('-', '_')}_fibers"
        _dump_model(
            models_dir / f"{name}.json",
            {"fibers": f"item3d/{tex_key}"},
            _cattail_root_cards(),
            {"fibers": generated_item3d[tex_key]},
        )

    for species in ("strawberry", "lingonberry", "acerola"):
        for variant in (1, 2, 3):
            cards = _bush_cards(species, variant)
            for suffix in ("", "-ripe"):
                tex_name = f"{species}_leaf{'_ripe' if suffix else ''}"
                _dump_model(
                    models_dir / f"berry-bush-{species}{suffix}-{variant}.json",
                    {"leaves": f"plant/{tex_name}"},
                    cards,
                    {"leaves": generated_plants[tex_name]},
                )

    for species in ("blueberry", "strawberry", "lingonberry", "acerola"):
        tex_name = f"{species}_cutting"
        for variant in (1, 2):
            _dump_model(
                models_dir / f"{species}-cutting-{variant}.json",
                {"cutting": f"plant/{tex_name}"},
                _cutting_cards(species, variant),
                {"cutting": generated_plants[tex_name]},
            )


def main() -> None:
    """Parse an optional content pack directory and regenerate camp-forming art."""
    # The UI icons go beside the shipped pack however somebody spells its path.
    pack_dir = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else DEFAULT_PACK
    generate_all(pack_dir)


if __name__ == "__main__":
    main()
