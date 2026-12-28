"""Paint the straw skep and the wild hive."""

from __future__ import annotations

import math
import random

from canvas import (
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output

# Straw rope tones for skep hives and bundled straw training dummy.
SKEP_STRAW_DARK: RGB = (122, 92, 42)
SKEP_STRAW_MID: RGB = (176, 140, 68)
SKEP_STRAW_LIGHT: RGB = (212, 178, 98)
SKEP_THREAD: RGB = (76, 54, 30)

# Golden honey and pale beeswax tones.
HONEY_DARK: RGB = (164, 96, 18)
HONEY_MID: RGB = (216, 144, 28)
HONEY_LIGHT: RGB = (244, 194, 62)
HONEY_GLINT: RGB = (252, 228, 128)
COMB_CELL_DARK: RGB = (118, 72, 24)
WAX_DARK: RGB = (190, 166, 98)
WAX_MID: RGB = (224, 204, 132)
WAX_LIGHT: RGB = (242, 230, 174)

# Papery wild hive tones (weathered grey-brown wasp/bee nest paper).
WILD_PAPER_DARK: RGB = (78, 70, 60)
WILD_PAPER_MID: RGB = (120, 108, 92)
WILD_PAPER_LIGHT: RGB = (156, 142, 122)

# Bee markings (tiny readable dark-and-amber silhouettes on hive entrances).
BEE_DARK: RGB = (38, 30, 24)
BEE_GOLD: RGB = (214, 164, 48)
BEE_WING: RGB = (216, 220, 214)


def stamp_bee(rows: Grid, x: int, y: int, *, flip: bool = False) -> None:
    """Stamp a crisp 3x2 pixel honeybee with tiny pale wing glint onto a hive entrance."""
    head = x if not flip else x + 2
    tail = x + 2 if not flip else x
    paint_pixel(rows, head, y, BEE_DARK)
    paint_pixel(rows, x + 1, y, BEE_GOLD)
    paint_pixel(rows, tail, y, BEE_DARK)
    paint_pixel(rows, x + 1, y - 1, BEE_WING)


def skep_straw(rng: random.Random) -> Grid:
    """Paint seamless horizontal coiled straw rope sewn with darker vertical thread ties."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
    rows = blank_canvas()
    coil_h = 4
    for y in range(SIZE):
        cy = y % coil_h
        # Round each horizontal straw coil from sunlit upper ridge to dark seam groove.
        if cy == 0:
            coil_t = 0.85
        elif cy == 1:
            coil_t = 0.65
        elif cy == 2:
            coil_t = 0.35
        else:
            coil_t = 0.08
        for x in range(SIZE):
            straw = blend_rgb(SKEP_STRAW_DARK, SKEP_STRAW_LIGHT, coil_t)
            straw = blend_rgb(straw, SKEP_STRAW_MID, 0.32 + 0.18 * field[y][x])
            # Slight individual straw strand twists along the rope.
            twist = 8 if (x + y * 2) % 5 == 0 else (-6 if (x - y) % 6 == 0 else 0)
            col = shift(straw, twist + rng.randint(-5, 5))
            # Staggered vertical dark stitching binds each coil to the one below.
            stitch_x = (x + 4 * ((y // coil_h) % 2)) % 8
            if stitch_x == 0 and cy in (0, 3):
                col = shift(SKEP_THREAD, rng.randint(-6, 6))
            elif stitch_x == 1 and cy == 3:
                col = blend_rgb(col, SKEP_THREAD, 0.45)
            paint_pixel(rows, x, y, col)
    return rows


def skep_top(rng: random.Random) -> Grid:
    """Paint concentric coiled straw rope viewed from above with radial binding stitches."""
    field = periodic_field(rng, ((8, 0.6), (4, 0.4)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            dx, dy = x - 15.5, y - 15.5
            dist = math.hypot(dx, dy)
            ang = math.atan2(dy, dx)
            # Concentric coil wave repeating outward from center crown knot.
            wave = 0.5 + 0.5 * math.sin(dist * 1.65)
            base = blend_rgb(SKEP_STRAW_DARK, SKEP_STRAW_LIGHT, wave)
            base = blend_rgb(base, SKEP_STRAW_MID, 0.25 + 0.18 * field[y][x])
            if dist < 2.2:
                base = blend_rgb(SKEP_THREAD, SKEP_STRAW_DARK, 0.35)
            else:
                spoke = abs(math.sin(ang * 4.0))
                if spoke < 0.08 and wave < 0.4:
                    base = shift(SKEP_THREAD, rng.randint(-4, 4))
            paint_pixel(rows, x, y, shift(base, rng.randint(-5, 5)))
    return rows


def skep_door(rng: random.Random) -> Grid:
    """Paint coiled straw skep front with a small arched dark flight hole at bottom center."""
    rows = skep_straw(rng)
    for y in range(21, SIZE):
        for x in range(11, 21):
            dx = (x - 15.5) / 4.2
            dy = (y - 31.0) / 8.5
            dist = math.hypot(dx, dy)
            if dist < 0.92:
                paint_pixel(rows, x, y, shift((24, 18, 14), rng.randint(-3, 3)))
            elif dist < 1.15:
                # Darkened worn lip framing the arched entrance hole.
                paint_pixel(rows, x, y, shift(SKEP_THREAD, rng.randint(-6, 6)))
    return rows


def skep_door_bees(rng: random.Random) -> Grid:
    """Paint the skep flight hole with bustling bees around the entrance."""
    rows = skep_door(rng)
    for bx, by, flip in (
        (9, 25, False),
        (20, 23, True),
        (13, 19, False),
        (18, 28, True),
        (7, 17, False),
    ):
        stamp_bee(rows, bx, by, flip=flip)
    return rows


def skep_door_honey(rng: random.Random) -> Grid:
    """Paint the skep entrance with bees and golden honey oozing out of hole and seams."""
    rows = skep_door(rng)
    # Rich amber drips oozing down out of the horizontal coil seams.
    for x0, y0, length in ((5, 11, 5), (24, 15, 6), (11, 7, 4), (20, 19, 4)):
        for step in range(length):
            col = (
                HONEY_LIGHT
                if step == length - 1
                else (HONEY_MID if step % 2 == 0 else HONEY_DARK)
            )
            paint_pixel(rows, x0, y0 + step, shift(col, rng.randint(-5, 5)))
            if step < 2:
                paint_pixel(
                    rows, x0 + 1, y0 + step, shift(HONEY_MID, rng.randint(-5, 5))
                )
    # Thick golden ooze pooling generously from the mouth of the flight hole.
    for y in range(23, SIZE):
        for x in range(10, 22):
            drip_w = 5.4 if y >= 28 else 3.8
            if abs(x - 15.5) <= drip_w and (y >= 27 or (x + y) % 2 == 0):
                col = (
                    HONEY_GLINT
                    if (x == 14 and y == 28)
                    else (HONEY_LIGHT if y >= 29 else HONEY_MID)
                )
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    for bx, by, flip in (
        (7, 23, False),
        (22, 21, True),
        (13, 18, False),
        (18, 26, True),
    ):
        stamp_bee(rows, bx, by, flip=flip)
    return rows


def wild_hive(rng: random.Random) -> Grid:
    """Paint seamless papery grey-brown wild bees' nest with wavy layered scales."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            u = math.tau * x / SIZE
            wave = (
                y
                + math.sin(u * 2.0 + field[y][x] * 0.9) * 1.6
                + math.cos(u * 3.0) * 0.8
            )
            band = (wave % 6.0) / 6.0
            if band < 0.16:
                col = WILD_PAPER_DARK
            elif band < 0.55:
                col = blend_rgb(WILD_PAPER_DARK, WILD_PAPER_MID, (band - 0.16) / 0.39)
            else:
                col = blend_rgb(WILD_PAPER_MID, WILD_PAPER_LIGHT, (band - 0.55) / 0.45)
            col = blend_rgb(col, WILD_PAPER_MID, 0.22 + 0.18 * field[y][x])
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def wild_hive_hole(rng: random.Random) -> Grid:
    """Paint papery wild hive face with an irregular dark entrance hole and guard bees."""
    rows = wild_hive(rng)
    for y in range(15, 25):
        for x in range(11, 21):
            dx = (x - 15.5) / 4.0
            dy = (y - 19.5) / 4.2
            dist = math.hypot(dx, dy)
            if dist < 0.8:
                paint_pixel(rows, x, y, shift((24, 20, 18), rng.randint(-3, 3)))
            elif dist < 1.15:
                paint_pixel(rows, x, y, shift(WILD_PAPER_DARK, rng.randint(-8, 4)))
    for bx, by, flip in ((8, 17, False), (20, 18, True), (14, 12, False)):
        stamp_bee(rows, bx, by, flip=flip)
    return rows


def wild_hive_comb(rng: random.Random) -> Grid:
    """Paint the open underside of a wild hive filled with warm hexagonal honeycomb cells."""
    rows = blank_canvas()
    # Slightly recessed papery outer lip framing the golden comb interior.
    for y in range(SIZE):
        for x in range(SIZE):
            edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
            if edge <= 2:
                col = blend_rgb(WILD_PAPER_DARK, WILD_PAPER_MID, edge / 3.0)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
                continue
            # Staggered hexagonal cell lattice with dark recessed hollows.
            row_idx = y // 5
            hx = (x + (3 if row_idx % 2 else 0)) % 6
            hy = y % 5
            is_wall = hx == 0 or hy == 0 or (hy == 4 and hx in (1, 5))
            if is_wall:
                col = HONEY_LIGHT if (hx == 1 or hy == 1) else HONEY_MID
            else:
                # Half the cells filled with glossy honey, the rest deeper hollow wax.
                filled = ((x // 6) * 13 + row_idx * 7) % 3 != 0
                col = HONEY_DARK if filled else COMB_CELL_DARK
                if filled and hx == 3 and hy == 2:
                    col = HONEY_GLINT
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def build(out: Output) -> None:
    """Collect the hives."""
    out.paint(
        f"{TEXTURES}/block",
        "ecology_block",
        {
            "skep_straw": skep_straw,
            "skep_top": skep_top,
            "skep_door": skep_door,
            "skep_door_bees": skep_door_bees,
            "skep_door_honey": skep_door_honey,
            "wild_hive": wild_hive,
            "wild_hive_hole": wild_hive_hole,
            "wild_hive_comb": wild_hive_comb,
        },
    )
