"""Paint the timber, walls and thatch of the granary."""

from __future__ import annotations

import math
import random

from canvas import (
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    color_at,
    mottled,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
)
from common import TEXTURES, Output
from pottery import CLAY_FIRED_BASE, CLAY_FIRED_DARK, clay_fired

# Granary materials matched by eye to the planks, reed chest, thatch and wattle_and_daub.
OAK_DARK: RGB = (92, 56, 26)
OAK_MID: RGB = (138, 92, 46)
OAK_LIGHT: RGB = (176, 128, 72)
PLANK_MID: RGB = (191, 140, 79)
PLANK_DARK: RGB = (136, 85, 24)
PLANK_LIGHT: RGB = (217, 166, 105)
DAUB_DARK: RGB = (156, 138, 112)
DAUB_MID: RGB = (192, 174, 144)
DAUB_LIGHT: RGB = (212, 196, 168)
REED_DARK: RGB = (132, 108, 56)
REED_MID: RGB = (174, 149, 88)
REED_LIGHT: RGB = (210, 185, 118)
GRAIN_GOLD: RGB = (224, 180, 72)
GRAIN_DARK: RGB = (168, 122, 40)
SEED_BUFF: RGB = (182, 172, 142)
SEED_SPECK: RGB = (88, 82, 62)


def granary_frame(rng: random.Random) -> Grid:
    """Paint weathered dark oak posts and sills with faint vertical wood grain."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.3)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            grain = round(math.sin((x + field[y][x] * 2.0) * 1.4) * 7.0)
            col = blend_rgb(OAK_DARK, OAK_MID, 0.5 + 0.35 * field[y][x])
            if x in (0, 31) or y in (0, 31):
                col = blend_rgb(col, OAK_DARK, 0.45)
            paint_pixel(rows, x, y, shift(col, grain + rng.randint(-4, 4)))
    # Subtle peg dots spaced along sill beams.
    for px, py in ((6, 26), (25, 26), (6, 7), (25, 7)):
        paint_pixel(rows, px, py, OAK_DARK)
        paint_pixel(rows, px + 1, py, shift(OAK_LIGHT, -12))
    return rows


def draw_door(
    rows: Grid,
    x0: int,
    x1: int,
    y0: int,
    y1: int,
    rng: random.Random,
    *,
    is_grain: bool,
) -> None:
    """Draw one miniature hatch door showing either golden grain or speckled seeds."""
    # Recessed dark frame around the hatch opening.
    for y in range(y0 - 1, y1 + 2):
        for x in range(x0 - 1, x1 + 2):
            if x in (x0 - 1, x1 + 1) or y in (y0 - 1, y1 + 1):
                paint_pixel(rows, x, y, shift(OAK_DARK, rng.randint(-4, 4)))
    # Vertical plank door body with peeking vent window near the upper third.
    for y in range(y0, y1 + 1):
        for x in range(x0, x1 + 1):
            seam = x in (x0 + 3, x0 + 6)
            in_window = y0 + 2 <= y <= y0 + 4 and x0 + 1 <= x <= x1 - 1
            if in_window:
                if is_grain:
                    tone = GRAIN_GOLD if (x + y * 2) % 3 != 0 else GRAIN_DARK
                    col = shift(tone, rng.randint(-9, 9))
                else:
                    # Irregular tiny dark seed specks on warm buff linen (avoid diagonal bars).
                    is_seed = (x - x0, y - y0) in {
                        (1, 2),
                        (4, 2),
                        (2, 3),
                        (5, 3),
                        (1, 4),
                        (3, 4),
                    }
                    tone = SEED_SPECK if is_seed else SEED_BUFF
                    col = shift(tone, rng.randint(-6, 6))
            else:
                base = PLANK_DARK if seam else PLANK_MID
                if x == x0 or y == y0:
                    base = blend_rgb(base, PLANK_LIGHT, 0.35)
                col = shift(base, rng.randint(-5, 5))
            paint_pixel(rows, x, y, col)
    # Upper and lower wooden hinge/batten cross-bars.
    for by in (y0 + 1, y1 - 1):
        for x in range(x0, x1 + 1):
            paint_pixel(rows, x, by, shift(OAK_DARK, 10 + rng.randint(-4, 4)))
    # Small wooden turn-button latch on the inner side facing the center mullion.
    lx = x1 - 1 if is_grain else x0 + 1
    ly = (y0 + y1) // 2 + 1
    paint_pixel(rows, lx, ly, OAK_LIGHT)
    paint_pixel(rows, lx, ly + 1, OAK_DARK)


def granary_side(rng: random.Random) -> Grid:
    """Paint the granary wall with clay-daubed corners, reed trim and two distinct hatches."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    # Note: block box is x=[2,14], y=[4,11], z=[2,14] -> UV x in 4..28, y in 10..24.
    for y in range(SIZE):
        for x in range(SIZE):
            col = blend_rgb(DAUB_DARK, DAUB_MID, 0.52 + 0.36 * field[y][x])
            if field[y][x] > 0.25:
                col = blend_rgb(col, DAUB_LIGHT, 0.25)
            # Subtle horizontal timber planking behind the plaster on upper rows.
            if y in (10, 11, 22, 23):
                col = blend_rgb(OAK_DARK, OAK_MID, 0.4 + 0.3 * field[y][x])
            # Woven reed reinforcing band right along the lower waist and upper eaves.
            if y in (12, 21):
                weave = REED_LIGHT if (x + y) % 2 == 0 else REED_DARK
                col = blend_rgb(weave, REED_MID, 0.35)
            # Center vertical timber mullion splitting grain bin (left) and seed bin (right).
            if x in (15, 16) and 10 <= y <= 23:
                col = blend_rgb(OAK_DARK, OAK_MID, 0.5 if x == 16 else 0.2)
            # Faint dark edge contact shadow directly under the overhanging eaves.
            if y in (10, 11):
                col = blend_rgb(col, OAK_DARK, 0.28)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    # Draw left (grain) and right (seed) hatch doors inside the visible y=13..20 window.
    draw_door(rows, 6, 13, 13, 20, rng, is_grain=True)
    draw_door(rows, 18, 25, 13, 20, rng, is_grain=False)
    # Tiny straw flecks embedded in the clay plaster margins.
    for _ in range(18):
        sx = rng.choice((4, 5, 26, 27))
        sy = rng.randint(12, 21)
        paint_pixel(rows, sx, sy, shift(REED_LIGHT, rng.randint(-10, 10)))
    return rows


def granary_thatch(rng: random.Random) -> Grid:
    """Paint staggered golden-ochre roof thatch with drooping reeds and a binding cord."""
    rows = mottled(
        rng, REED_DARK, REED_MID, 0.5, 0.38, ((8, 0.7), (4, 0.55), (2, 0.3)), 6
    )
    # Vertical overlapping straw bundles with slight irregularity.
    for _ in range(110):
        x0 = rng.randrange(SIZE)
        y0 = rng.randrange(SIZE)
        length = rng.randint(4, 10)
        col = rng.choice((REED_DARK, REED_MID, REED_LIGHT, (224, 198, 128)))
        for step in range(length):
            py = (y0 + step) % SIZE
            drift = 1 if (step == length - 1 and rng.random() < 0.25) else 0
            paint_wrap(rows, x0 + drift, py, shift(col, rng.randint(-7, 7)))
    # Soften the horizontal reed-cord rows so thatch reads natural rather than striped.
    for cy in (7, 15, 23, 31):
        for x in range(SIZE):
            if (x + cy) % 4 != 0:
                cord = blend_rgb(REED_DARK, OAK_MID, 0.35)
                paint_pixel(rows, x, cy, shift(cord, rng.randint(-5, 5)))
    return rows


def granary_cap(rng: random.Random) -> Grid:
    """Paint the fired clay-daubed ridge cap that weights down the thatch crown."""
    rows = clay_fired(rng, blend_rgb(CLAY_FIRED_BASE, DAUB_MID, 0.28))
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            if x in (0, 31) or y in (0, 31):
                col = blend_rgb(col, CLAY_FIRED_DARK, 0.35)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def build(out: Output) -> None:
    """Collect the granary."""
    out.paint(
        f"{TEXTURES}/block",
        "warm_block",
        {
            "granary_frame": granary_frame,
            "granary_side": granary_side,
            "granary_thatch": granary_thatch,
            "granary_cap": granary_cap,
        },
    )
