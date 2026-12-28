"""Paint planks, thatch, straw bales and the walls of earth, mud and wattle."""

from __future__ import annotations

import math
import random
from functools import partial

from canvas import (
    OPAQUE,
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    flecks,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
    stratified_points,
)
from common import TEXTURES, Output

# Plank base colours and groove darkening for every wood species beyond oak.
PLANK_STYLES = {
    "planks_birch": ((226, 215, 184), 52),
    "planks_pine": ((204, 156, 108), 58),
    "planks_spruce": ((108, 74, 48), 44),
    "planks_acacia": ((188, 94, 48), 56),
    "planks_jungle": ((166, 110, 88), 54),
    "planks_willow": ((156, 148, 128), 52),
    "planks_mangrove": ((122, 48, 46), 44),
}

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


def wood_planks(name, rng):
    """Draw four staggered horizontal boards matching the oak planks layout."""
    base, seam_drop = PLANK_STYLES[name]
    patches = [[rng.randint(-12, 12) for _ in range(16)] for _ in range(16)]
    # Subtle tonal bias per board segment keeps adjacent planks distinct.
    board_bias = [[rng.randint(-6, 6) for _ in range(2)] for _ in range(4)]
    rows = blank_canvas()
    for y in range(SIZE):
        board = y // 8
        for x in range(SIZE):
            seg = ((x + 16 * board) // 16) % 2
            shade = (
                rng.randint(-8, 8) + patches[y // 2][x // 2] + board_bias[board][seg]
            )
            if y % 8 == 0 or (x + 16 * board) % SIZE == 0:
                shade -= seam_drop
            elif y % 8 == 1:
                shade += 22
            else:
                # Stretched horizontal wood fibers run along each plank.
                shade += patches[y // 2][x // 8]
            rows[y, x] = (*shift(base, shade), OPAQUE)
    return rows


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


def build(out: Output) -> None:
    """Collect the planks of every wood and the early building materials."""
    out.paint(
        f"{TEXTURES}/block",
        "",
        {name: partial(wood_planks, name) for name in PLANK_STYLES},
    )
    out.paint(
        f"{TEXTURES}/block",
        "block",
        {
            "thatch_side": thatch_side,
            "thatch_top": thatch_top,
            "straw_bale_side": straw_bale_side,
            "straw_bale_top": straw_bale_top,
            "straw_bale_end": straw_bale_end,
            "rammed_earth": rammed_earth,
            "mud_bricks": mud_bricks,
            "wattle_and_daub": wattle_and_daub,
        },
    )
