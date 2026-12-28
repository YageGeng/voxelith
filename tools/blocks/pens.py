"""Paint the troughs, nests, eggs and dung of kept animals."""

from __future__ import annotations

import math
import random

from canvas import (
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    mottled,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
)
from common import TEXTURES, Output

# Fresh water calm blue-grey tone matched to assets/content/base/colormaps/water.json (temperate).
WATER_CALM_DARK: RGB = (58, 92, 96)
WATER_CALM_MID: RGB = (74, 114, 116)
WATER_CALM_LIGHT: RGB = (102, 142, 142)

# Hewn timber tones matched to oil_press_wood.png and trap_wood_frame.png.
TIMBER_DARK: RGB = (82, 54, 30)
TIMBER_MID: RGB = (122, 84, 48)
TIMBER_LIGHT: RGB = (158, 114, 68)
TIMBER_HEART: RGB = (178, 134, 84)

# Speckled eggshell.
EGG_CREAM: RGB = (232, 224, 206)
EGG_SHADE: RGB = (206, 194, 170)
EGG_SPECK: RGB = (174, 152, 126)


def trough_wood(rng: random.Random) -> Grid:
    """Paint horizontal hewn oak plank siding with adze marks and pegged joints."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        plank_seam = y in (0, 15, 16, 31)
        bevel = 10 if y in (1, 17) else (-8 if y in (14, 30) else 0)
        for x in range(SIZE):
            grain = round(math.sin((y + field[y][x] * 2.2) * 1.35) * 6.0)
            adze = -6 if ((x + (y // 4) * 7) % 11 == 0) else 0
            base = blend_rgb(TIMBER_DARK, TIMBER_MID, 0.52 + 0.34 * field[y][x])
            if plank_seam:
                base = blend_rgb(base, TIMBER_DARK, 0.58)
            paint_pixel(
                rows, x, y, shift(base, grain + adze + bevel + rng.randint(-4, 4))
            )
    # Wooden dowel pegs anchoring the plank ends cleanly.
    for px, py in ((4, 7), (27, 7), (4, 23), (27, 23)):
        paint_pixel(rows, px, py, TIMBER_DARK)
        paint_pixel(rows, px + 1, py, shift(TIMBER_HEART, -12))
    return rows


def trough_wood_end(rng: random.Random) -> Grid:
    """Paint cut timber end grain and plank rim matching trough_wood warmth."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            border = x in (0, 1, 30, 31) or y in (0, 1, 30, 31)
            dx = (x - 15.5) * 0.92
            dy = (y - 15.5) * 1.08
            dist = math.hypot(dx, dy) + field[y][x] * 1.4
            ring = 1 if int(dist * 0.65) % 2 == 0 else -1
            if border:
                base = blend_rgb(TIMBER_DARK, TIMBER_MID, 0.45)
            else:
                base = blend_rgb(TIMBER_MID, TIMBER_HEART, 0.42 + 0.25 * field[y][x])
                base = shift(base, ring * 9)
            # Faint drying radial check crack from center.
            if 2 < x < 15 and y == 16 and rng.random() < 0.7:
                base = blend_rgb(base, TIMBER_DARK, 0.5)
            paint_pixel(rows, x, y, shift(base, rng.randint(-4, 4)))
    return rows


def trough_hay(rng: random.Random) -> Grid:
    """Paint loose golden-olive hay straws tangled seamlessly across top and sides."""
    straws = (
        (132, 106, 48),
        (164, 136, 62),
        (196, 168, 82),
        (220, 194, 108),
        (148, 128, 66),
    )
    rows = mottled(
        rng, (118, 92, 42), (168, 140, 68), 0.5, 0.35, ((8, 0.7), (4, 0.5)), 7
    )
    for _ in range(135):
        x0, y0 = rng.randrange(SIZE), rng.randrange(SIZE)
        dx, dy = rng.choice(((1, 0), (1, 1), (1, -1), (0, 1), (2, 1), (2, -1)))
        length = rng.randint(5, 11)
        col = rng.choice(straws)
        for s in range(length):
            px = x0 + (dx * s) // max(1, abs(dx))
            py = y0 + (dy * s) // max(1, abs(dx))
            paint_wrap(rows, px, py, shift(col, rng.randint(-8, 8)))
    return rows


def trough_mash(rng: random.Random) -> Grid:
    """Paint damp crushed grain mash flecked with chopped orange carrot and pale root bits."""
    rows = mottled(
        rng,
        (148, 118, 72),
        (194, 164, 108),
        0.5,
        0.38,
        ((8, 0.85), (4, 0.55), (2, 0.3)),
        6,
    )
    # Crushed oat flecks, carrot chunks, and pale parsnip/beet pieces wrapped seamlessly.
    for _ in range(28):
        cx, cy = rng.randrange(SIZE), rng.randrange(SIZE)
        kind = rng.random()
        if kind < 0.38:
            tone = (212, 110, 44)  # chopped carrot
            paint_wrap(rows, cx, cy, shift(tone, rng.randint(-8, 8)))
            paint_wrap(rows, cx + 1, cy, shift(tone, rng.randint(-12, 2)))
        elif kind < 0.65:
            tone = (224, 210, 168)  # pale root chunk
            paint_wrap(rows, cx, cy, shift(tone, rng.randint(-6, 6)))
            paint_wrap(rows, cx, cy + 1, shift(tone, rng.randint(-10, 0)))
        elif kind < 0.82:
            tone = (138, 66, 68)  # beet fleck
            paint_wrap(rows, cx, cy, shift(tone, rng.randint(-8, 8)))
        else:
            tone = (224, 186, 86)  # whole grain berry
            paint_wrap(rows, cx, cy, shift(tone, rng.randint(-8, 8)))
    return rows


def trough_clay(rng: random.Random) -> Grid:
    """Paint smooth muted river-clay trough lining distinct from raw wet blue clay."""

    def touch(col: RGB, x: int, y: int) -> RGB:
        """Press a few darker grits into the clay."""
        if rng.random() < 0.04:
            return blend_rgb(col, (108, 90, 72), 0.45)
        return col

    return mottled(
        rng,
        (138, 118, 96),
        (168, 146, 120),
        0.5,
        0.36,
        ((8, 0.8), (4, 0.5), (2, 0.25)),
        5,
        touch,
    )


def trough_water(rng: random.Random) -> Grid:
    """Paint opaque calm blue-grey still trough water matching temperate fresh water."""
    field = periodic_field(rng, ((8, 0.55), (4, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        v_ang = math.tau * y / SIZE
        for x in range(SIZE):
            u_ang = math.tau * x / SIZE
            ripple = (
                math.sin(u_ang + 2 * v_ang) * 0.28
                + math.cos(2 * u_ang - v_ang) * 0.22
                + field[y][x] * 0.35
            )
            if ripple > 0.22:
                col = blend_rgb(
                    WATER_CALM_MID,
                    WATER_CALM_LIGHT,
                    min(0.75, (ripple - 0.22) * 0.85),
                )
            elif ripple < -0.22:
                col = blend_rgb(
                    WATER_CALM_MID,
                    WATER_CALM_DARK,
                    min(0.75, (-ripple - 0.22) * 0.85),
                )
            else:
                col = WATER_CALM_MID
            paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
    return rows


def nest_straw(rng: random.Random) -> Grid:
    """Paint coiled woven golden straw for the interior bowl of a chicken nest."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            dx, dy = x - 15.5, y - 15.5
            dist = math.hypot(dx, dy)
            angle = math.atan2(dy, dx)
            coil = math.sin(dist * 1.45 + math.sin(angle * 3.0) * 0.35)
            depth = min(1.0, dist / 15.0)
            base = blend_rgb((138, 108, 48), (206, 178, 96), 0.42 + 0.32 * coil)
            # Slightly darker recessed bowl center.
            if depth < 0.55:
                base = blend_rgb(base, (108, 84, 38), (0.55 - depth) * 0.48)
            paint_pixel(rows, x, y, shift(base, rng.randint(-7, 7)))
    return rows


def nest_rim(rng: random.Random) -> Grid:
    """Paint organic twisted horizontal braided straw strands for the outer nest rim."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            base = blend_rgb((154, 126, 62), (186, 158, 78), 0.5)
            if y in (0, 31) or y % 8 == 0:
                base = blend_rgb(base, (98, 76, 36), 0.36)
            paint_pixel(rows, x, y, shift(base, rng.randint(-7, 7)))
    # Lay staggered diagonal-horizontal straw twists wrapping cleanly around X.
    tones = ((132, 102, 46), (176, 148, 72), (206, 180, 96), (222, 196, 114))
    for _ in range(95):
        x0, y0 = rng.randrange(SIZE), rng.randrange(SIZE)
        slope = rng.choice((-1, 0, 1))
        col = rng.choice(tones)
        for s in range(rng.randint(6, 12)):
            px = x0 + s
            py = y0 + (slope * s) // 4
            paint_wrap(rows, px, py, shift(col, rng.randint(-8, 8)))
    return rows


def egg_shell(rng: random.Random) -> Grid:
    """Paint warm off-white eggshell with very faint tan mineral speckles."""
    rows = mottled(rng, EGG_SHADE, EGG_CREAM, 0.65, 0.25, ((8, 0.7), (4, 0.4)), 3)
    for _ in range(34):
        sx, sy = rng.randrange(SIZE), rng.randrange(SIZE)
        paint_pixel(rows, sx, sy, shift(EGG_SPECK, rng.randint(-10, 10)))
    return rows


def dung(rng: random.Random) -> Grid:
    """Paint dry weathered dark-brown dung pat laced with pale chopped straw flecks."""
    rows = mottled(
        rng, (72, 52, 34), (108, 80, 52), 0.5, 0.4, ((8, 0.9), (4, 0.6), (2, 0.35)), 6
    )
    for _ in range(38):
        x0, y0 = rng.randrange(SIZE), rng.randrange(SIZE)
        dx, dy = rng.choice(((1, 0), (1, 1), (0, 1), (1, -1)))
        col = rng.choice(((178, 152, 86), (148, 124, 68), (196, 170, 102)))
        for s in range(rng.randint(2, 4)):
            paint_wrap(rows, x0 + dx * s, y0 + dy * s, shift(col, rng.randint(-8, 8)))
    return rows


def build(out: Output) -> None:
    """Collect the troughs, nests, eggs and dung."""
    out.paint(
        f"{TEXTURES}/block",
        "husbandry_block",
        {
            "trough_wood": trough_wood,
            "trough_wood_end": trough_wood_end,
            "trough_hay": trough_hay,
            "trough_mash": trough_mash,
            "trough_clay": trough_clay,
            "trough_water": trough_water,
            "nest_straw": nest_straw,
            "nest_rim": nest_rim,
            "egg_shell": egg_shell,
            "dung": dung,
        },
    )
    out.paint(
        f"{TEXTURES}/item3d",
        "husbandry_item3d",
        {
            "egg_shell": egg_shell,
            "manure": dung,
        },
    )
