"""Paint the basket and the chest woven from reed."""

from __future__ import annotations

import random

from canvas import (
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    color_at,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output

# Quiet sun-dried reed palette: calm warm straw-wheat, paler and softer than dry_grass,
# clearly distinct from oak planks and the dark wood chest.
REED_HIGHLIGHT: RGB = (218, 194, 128)
REED_LIGHT: RGB = (202, 178, 114)
REED_MID: RGB = (186, 162, 100)
REED_SHADE: RGB = (164, 140, 82)
REED_WARP_LIT: RGB = (192, 166, 104)
REED_WARP_SHADE: RGB = (168, 144, 86)
REED_UNDER: RGB = (146, 124, 72)
REED_BAND_DARK: RGB = (144, 118, 68)
REED_BAND_LIGHT: RGB = (210, 186, 122)
REED_BINDING: RGB = (134, 108, 64)
REED_GROOVE: RGB = (122, 98, 56)
REED_INNER_LIT: RGB = (184, 160, 102)
REED_INNER_EDGE: RGB = (142, 120, 72)

# Pixel rows of the basket (body y=1..7 -> rows 18..29, tucked foot y=0..1 -> 30..31)
# and reed-chest (lid rim y=7..9 -> rows 14..17, body y=0..7 -> rows 18..31).
BASKET_RIM_ROWS = (18, 19)
BASKET_FOOT_ROWS = (30, 31)
CHEST_LID_EDGE_ROWS = (14, 15)
CHEST_LID_SHADOW_ROW = 18


def woven_reed(rng: random.Random) -> Grid:
    """Paint quiet plain-weave wicker with fixed vertical warps and over-under weft strips."""
    weft_noise = periodic_field(rng, ((8, 0.7), (4, 0.35)))
    course_bias = [rng.randint(-3, 3) for _ in range(SIZE // 2)]
    rows = blank_canvas()
    for y in range(SIZE):
        course = y // 2
        local_y = y % 2
        for x in range(SIZE):
            warp = x // 4
            u = x % 4
            val = weft_noise[y][x]
            weft_over = (warp + course) % 2 == 0
            if weft_over:
                # Lit horizontal strip arches across the hidden vertical stake (brightest at u=1,2).
                if u in (1, 2):
                    col = REED_HIGHLIGHT if local_y == 0 else REED_LIGHT
                else:
                    col = REED_LIGHT if local_y == 0 else REED_MID
            else:
                # Fixed vertical warp stake stands forward with soft recessed weft dips beside it.
                if u == 1:
                    col = REED_WARP_LIT
                elif u == 2:
                    col = REED_WARP_SHADE
                else:
                    col = REED_UNDER
            shade = round(val * 4.5) + course_bias[course] + rng.randint(-3, 3)
            # Soft shadow along the lower edge of over-strips gives gentle roundness without noise.
            if weft_over and local_y == 1:
                shade -= 5
            paint_pixel(rows, x, y, shift(col, shade))
    return rows


def whipped_cord(x: int, y: int, tick: RGB) -> RGB:
    """Pick one of the three colours that wind diagonally around every rim and handle."""
    return (tick, REED_HIGHLIGHT, REED_LIGHT)[(x + y) % 3]


def basket_side(rng: random.Random) -> Grid:
    """Paint over-under wicker basket walls with a coiled rim and grounded tucked foot."""
    rows = woven_reed(rng)
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.52)
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            if y in BASKET_RIM_ROWS:
                # Continuous diagonal whipped rim wraps cleanly around the open mouth (y=6..7).
                col = whipped_cord(x, y, rim_tick)
                if y == BASKET_RIM_ROWS[1]:
                    col = blend_rgb(col, REED_UNDER, 0.18)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
            elif y == 20:
                paint_pixel(
                    rows,
                    x,
                    y,
                    shift(blend_rgb(col, REED_GROOVE, 0.20), rng.randint(-3, 3)),
                )
            elif y in BASKET_FOOT_ROWS:
                # Tucked foot band reads as a coiled bottom ring seated firmly on the grass.
                foot_col = REED_WARP_SHADE if y == 31 else REED_WARP_LIT
                if (x + y) % 4 == 0:
                    foot_col = blend_rgb(foot_col, REED_UNDER, 0.26)
                paint_pixel(rows, x, y, shift(foot_col, rng.randint(-3, 3)))
    return rows


def basket_top(rng: random.Random) -> Grid:
    """Paint the coiled basket rim around a warmly lit, concentric woven interior floor."""
    field = periodic_field(rng, ((8, 0.65), (4, 0.35)))
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.52)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Walls occupy x/y in [4..5] and [26..27]; hollow floor is [6..25].
            in_floor = 6 <= x < 26 and 6 <= y < 26
            if in_floor:
                edge_dist = min(x - 6, 25 - x, y - 6, 25 - y)
                ring = max(abs(x - 15.5), abs(y - 15.5))
                coil = int(ring) % 2
                base = (
                    REED_INNER_LIT
                    if coil == 0
                    else blend_rgb(REED_INNER_LIT, REED_WARP_SHADE, 0.28)
                )
                if (x + y) % 6 == 0:
                    base = blend_rgb(base, REED_SHADE, 0.14)
                if edge_dist <= 1:
                    t = 0.44 if edge_dist == 0 else 0.20
                    base = blend_rgb(base, REED_INNER_EDGE, t)
                elif edge_dist == 2:
                    base = blend_rgb(base, REED_INNER_EDGE, 0.08)
                shade = round(field[y][x] * 4.0) + rng.randint(-3, 3)
                paint_pixel(rows, x, y, shift(base, shade))
            else:
                col = whipped_cord(x, y, rim_tick)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def basket_handle(rng: random.Random) -> Grid:
    """Paint softly wrapped reed-cord grain for the slender arching basket handle."""
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.56)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = whipped_cord(x, y, rim_tick)
            if y in (6, 7):
                col = blend_rgb(col, REED_HIGHLIGHT, 0.16)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def reed_chest_side(rng: random.Random) -> Grid:
    """Paint over-under wicker reed-chest sides with a whipped lid edge and tuck shadow."""
    rows = woven_reed(rng)
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.52)
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            if y in CHEST_LID_EDGE_ROWS:
                col = whipped_cord(x, y, rim_tick)
                if y == CHEST_LID_EDGE_ROWS[1]:
                    col = blend_rgb(col, REED_UNDER, 0.22)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
            elif y == CHEST_LID_SHADOW_ROW:
                paint_pixel(
                    rows,
                    x,
                    y,
                    shift(blend_rgb(col, REED_GROOVE, 0.34), rng.randint(-3, 3)),
                )
            elif y == 19:
                paint_pixel(
                    rows,
                    x,
                    y,
                    shift(blend_rgb(col, REED_GROOVE, 0.14), rng.randint(-3, 3)),
                )
            elif y == 31:
                paint_pixel(
                    rows,
                    x,
                    y,
                    shift(blend_rgb(col, REED_WARP_SHADE, 0.38), rng.randint(-3, 3)),
                )
    return rows


def reed_chest_top(rng: random.Random) -> Grid:
    """Paint a plain-weave wicker hamper lid framed by a whipped coiled rim."""
    field = periodic_field(rng, ((8, 0.65), (4, 0.35)))
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.52)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Raised crown covers x=[6..25], y=[8..23]; outer lid rim covers x=[4..27], y=[6..25].
            in_crown = 6 <= x < 26 and 8 <= y < 24
            if in_crown:
                edge_dist = min(x - 6, 25 - x, y - 8, 23 - y)
                if edge_dist == 0:
                    col = blend_rgb(REED_WARP_SHADE, REED_BINDING, 0.32)
                elif edge_dist == 1:
                    col = REED_HIGHLIGHT
                elif 14 <= x < 18 and 14 <= y < 18:
                    col = REED_BAND_DARK if y in (15, 16) else REED_BAND_LIGHT
                else:
                    course = y // 2
                    local_y = y % 2
                    warp = x // 4
                    u = x % 4
                    if (warp + course) % 2 == 0:
                        col = (
                            REED_HIGHLIGHT
                            if (u in (1, 2) and local_y == 0)
                            else (REED_LIGHT if local_y == 0 else REED_MID)
                        )
                    elif u == 1:
                        col = REED_WARP_LIT
                    elif u == 2:
                        col = REED_WARP_SHADE
                    else:
                        col = REED_UNDER
            else:
                col = whipped_cord(x, y, rim_tick)
                if x in (6, 25) or y in (8, 23):
                    col = blend_rgb(col, REED_GROOVE, 0.20)
            paint_pixel(
                rows,
                x,
                y,
                shift(col, round(field[y][x] * 4.0) + rng.randint(-3, 3)),
            )
    return rows


def reed_chest_clasp(rng: random.Random) -> Grid:
    """Paint a warm dark-twine cord loop and pale wooden toggle on the hamper front."""
    cord = blend_rgb(REED_BINDING, REED_GROOVE, 0.28)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = cord if (x + y) % 3 == 0 else REED_BINDING
            if y in (17, 18) and 14 <= x < 18:
                col = REED_HIGHLIGHT if y == 17 else REED_BAND_LIGHT
            elif x in (14, 17):
                col = blend_rgb(col, REED_GROOVE, 0.28)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def build(out: Output) -> None:
    """Collect the basket and the reed chest."""
    out.paint(
        f"{TEXTURES}/block",
        "block",
        {
            "basket_side": basket_side,
            "basket_top": basket_top,
            "basket_handle": basket_handle,
            "reed_chest_side": reed_chest_side,
            "reed_chest_top": reed_chest_top,
            "reed_chest_clasp": reed_chest_clasp,
        },
    )
