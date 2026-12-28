"""Paint the quern, oil press, clay oven, compost bin and salt pan."""

from __future__ import annotations

import math
import random

import numpy as np
from blocks.terrain import legacy, rock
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
from pottery import (
    CHAR_DARK,
    CLAY_FIRED_BASE,
    CLAY_FIRED_DARK,
    EMBER_FRAMES,
    clay_fired,
)

# Stone & wood palettes harmonized with existing andesite, planks, fence_post, clay_fired.
STONE_DARK: RGB = (82, 84, 88)
FLOUR_DUST: RGB = (234, 226, 206)
FLOUR_SHADE: RGB = (206, 196, 174)
OAK_DARK: RGB = (88, 56, 30)
OAK_MID: RGB = (138, 92, 46)
OAK_LIT: RGB = (178, 128, 72)
WOOD_SLAT_DARK: RGB = (96, 68, 40)
WOOD_SLAT_MID: RGB = (144, 106, 66)
WOOD_SLAT_LIT: RGB = (178, 138, 88)
TWIG_DARK: RGB = (80, 56, 34)

# Clay oven palettes: sun-baked adobe-terracotta with soot darkening around arch & flue.
OVEN_CLAY_BASE: RGB = (182, 134, 94)
OVEN_CLAY_DARK: RGB = (132, 92, 62)
OVEN_CLAY_WARM: RGB = (206, 158, 114)
OVEN_SOOT: RGB = (62, 50, 44)
OVEN_ASH: RGB = (122, 116, 108)

# Compost & thatch cover palettes.
ROT_DARK: RGB = (58, 46, 30)
ROT_MID: RGB = (92, 74, 46)
ROT_GREEN: RGB = (86, 98, 48)
COMPOST_DARK: RGB = (42, 30, 22)
COMPOST_MID: RGB = (68, 48, 34)
COMPOST_LIT: RGB = (96, 70, 48)
STRAW_LID_DARK: RGB = (132, 106, 52)
STRAW_LID_MID: RGB = (178, 148, 76)
STRAW_LID_LIT: RGB = (214, 184, 104)

# Salt pan & sea-brine palettes.
SALT_CLAY_BASE: RGB = (182, 128, 86)
SALT_CLAY_DARK: RGB = (138, 92, 58)
SALT_CRUST_WHITE: RGB = (242, 246, 250)
SALT_CRUST_COOL: RGB = (210, 222, 232)
SALT_CRUST_WARM: RGB = (224, 214, 198)
BRINE_EDGE: RGB = (76, 128, 136)
BRINE_MID: RGB = (112, 168, 174)
BRINE_LIT: RGB = (182, 222, 224)

# Oil & jam palettes.
OIL_DARK: RGB = (164, 116, 28)
OIL_MID: RGB = (214, 162, 48)
OIL_LIT: RGB = (244, 206, 94)


def quern_side(rng: random.Random) -> Grid:
    """Paint stacked circular quern drums with a flour-dusted hand-dressed parting groove."""
    rows = rock("andesite", rng)
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            if y == 19:
                spill = 0.65 if (x * 7) % 5 < 2 else 0.25
                col = blend_rgb(col, FLOUR_DUST, spill)
            elif y == 20:
                seam = -18 if (x % 4 != 0) else -10
                col = blend_rgb(shift(STONE_DARK, seam), FLOUR_SHADE, 0.14)
            elif y == 21 and x % 5 == 0:
                col = blend_rgb(col, FLOUR_DUST, 0.35)
            elif y in (12, 27):
                col = shift(col, 14)
            elif y in (13, 18, 21, 26) and x % 3 == 0:
                col = shift(col, -12)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def quern_handle(rng: random.Random) -> Grid:
    """Paint turned pale ash wood for the slender quern crank handle."""
    rows = blank_canvas()
    for y in range(SIZE):
        knob = 14 if y < 6 else -12 if y > 26 else 0
        for x in range(SIZE):
            grain = 8 if x % 3 == 0 else -8 if x % 4 == 0 else 0
            col = shift((168, 128, 76), knob + grain + rng.randint(-4, 4))
            paint_pixel(rows, x, y, col)
    return rows


def quern_top(rng: random.Random) -> Grid:
    """Paint the upper runner stone top with radial grinding grooves and flour dust."""
    rows = rock("andesite", rng)
    for y in range(SIZE):
        for x in range(SIZE):
            dx, dy = x - 15.5, y - 15.5
            r = math.hypot(dx, dy)
            ang = math.atan2(dy, dx)
            col = color_at(rows, x, y)
            if r < 2.8:
                col = shift(STONE_DARK, -34)
            elif r < 4.5:
                col = blend_rgb(col, FLOUR_DUST, 0.35)
            elif r < 11.5:
                # Hand-pecked radial dressing furrows give unmistakable millstone character.
                groove = math.sin(ang * 8.0 + r * 0.35)
                if groove < -0.68:
                    col = shift(col, -18)
                elif groove > 0.72:
                    col = blend_rgb(col, FLOUR_SHADE, 0.25)
            elif r < 13.0:
                col = shift(col, 10)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def quern_trough(rng: random.Random) -> Grid:
    """Paint the lower stone tray with accumulated pale flour dust around the base."""
    rows = rock("andesite", rng)
    for y in range(SIZE):
        for x in range(SIZE):
            r = math.hypot(x - 15.5, y - 15.5)
            col = color_at(rows, x, y)
            if 10.5 <= r <= 14.5:
                dust = 0.65 - abs(r - 12.2) * 0.22 + rng.uniform(-0.12, 0.12)
                col = blend_rgb(col, FLOUR_DUST, max(0.0, min(0.78, dust)))
            elif r < 10.5:
                col = blend_rgb(col, STONE_DARK, 0.25)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def oil_press_wood(rng: random.Random) -> Grid:
    """Paint sturdy weathered oak frame beams with iron-pegged mortise accents."""
    rows = oak_grain(rng, OAK_MID, OAK_DARK, OAK_LIT)
    for px, py in ((5, 6), (26, 6), (5, 25), (26, 25)):
        paint_pixel(rows, px, py, OAK_DARK)
        paint_pixel(rows, px + 1, py, shift(OAK_LIT, -10))
    return rows


def oil_press_screw(rng: random.Random) -> Grid:
    """Paint steep diagonal wooden screw threads so the press mechanism reads immediately."""
    rows = oak_grain(rng, (152, 108, 62), OAK_DARK, OAK_LIT)
    for y in range(SIZE):
        for x in range(SIZE):
            phase = (y * 1.3 + x * 0.45) % 4.0
            col = color_at(rows, x, y)
            if phase < 1.1:
                col = shift(col, -28)
            elif phase < 2.2:
                col = shift(col, 16)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def oil_press_barrel(rng: random.Random) -> Grid:
    """Paint bound wooden stave pressing basket weeping golden oil droplets."""
    rows = blank_canvas()
    for y in range(SIZE):
        hoop = y in (15, 16, 20, 21)
        for x in range(SIZE):
            if hoop:
                col = (84, 72, 62) if y in (15, 20) else (62, 54, 46)
            else:
                slat = x % 4
                col = OAK_DARK if slat == 0 else OAK_LIT if slat == 2 else OAK_MID
                if slat == 0 and y in (17, 18, 19):
                    col = blend_rgb(col, OIL_MID, 0.72)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def oil_bowl_top(rng: random.Random) -> Grid:
    """Paint the catching bowl rim framing a glowing pool of pressed golden oil."""
    rows = clay_fired(rng, CLAY_FIRED_BASE)
    for y in range(SIZE):
        for x in range(SIZE):
            r = math.hypot(x - 15.5, y - 15.5)
            if r < 5.0:
                col = blend_rgb(OIL_LIT, OIL_MID, r / 5.0)
                if r < 2.0 and x < 16 and y < 16:
                    col = (252, 228, 134)
            elif r < 6.8:
                col = blend_rgb(OIL_DARK, CLAY_FIRED_DARK, 0.35)
            else:
                col = color_at(rows, x, y)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def oven_wall(rng: random.Random) -> Grid:
    """Paint hand-plastered beehive clay oven wall with coil bands, plaster warmth and soot."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        # Subtle horizontal clay coil ripples break up blank side walls nicely.
        coil = round(math.sin(y * math.tau / 6.0) * 6.0)
        masonry_seam = (y % 8 == 0) and y > 10
        for x in range(SIZE):
            val = 0.5 + 0.38 * field[y][x]
            col = blend_rgb(OVEN_CLAY_DARK, OVEN_CLAY_BASE, min(1.0, val * 1.15))
            if val > 0.72:
                col = blend_rgb(col, OVEN_CLAY_WARM, 0.42)
            col = shift(col, coil)
            if masonry_seam and (x + (y // 8) * 5) % 6 != 0:
                col = blend_rgb(col, OVEN_CLAY_DARK, 0.34)
            if y < 8:
                col = blend_rgb(col, OVEN_SOOT, (8 - y) / 13.0)
            elif y > 26:
                col = blend_rgb(col, OVEN_CLAY_DARK, (y - 26) / 9.0)
            if rng.random() < 0.018:
                col = blend_rgb(col, (218, 186, 128), 0.55)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def oven_hearth(rng: random.Random) -> Grid:
    """Paint dark stone-and-baked-clay hearth base with soot dusting near the center."""
    rows = legacy("cobblestone", rng)
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            d = math.hypot(x - 15.5, y - 15.5) / 16.0
            warm = max(0.0, 1.0 - d)
            col = blend_rgb(col, OVEN_CLAY_DARK, 0.22 + warm * 0.25)
            if d < 0.65:
                col = blend_rgb(col, OVEN_SOOT, (0.65 - d) * 0.45)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def oven_soot(rng: random.Random) -> Grid:
    """Paint cold soot-blackened inner vault walls inside the unlit clay oven."""
    return mottled(rng, OVEN_SOOT, OVEN_ASH, 0.14, 0.14, ((8, 0.7), (4, 0.5)), 5)


def oven_ash(rng: random.Random) -> Grid:
    """Paint cold wood-ash floor inside the unlit clay oven."""

    def touch(col: RGB, x: int, y: int) -> RGB:
        """Leave a few bits of charcoal."""
        if rng.random() < 0.04:
            return CHAR_DARK
        return col

    return mottled(
        rng,
        (78, 72, 68),
        (156, 150, 142),
        0.5,
        0.45,
        ((8, 0.7), (4, 0.5), (2, 0.3)),
        5,
        touch,
    )


def oven_embers(rng: random.Random) -> Grid:
    """Generate a 16-frame radiant oven inner wall & coal strip graded warmest at the floor."""
    lumps = periodic_field(rng, ((8, 0.7), (4, 0.8), (2, 0.6)))
    drift = periodic_field(rng, ((8, 0.9), (4, 0.45)))
    frames = []
    for frame in range(EMBER_FRAMES):
        phase = math.tau * frame / EMBER_FRAMES
        tile = blank_canvas()
        for y in range(SIZE):
            # Grade radiant heat hotter near floor coals (rows 22..31) than upper arch vault.
            vertical_boost = max(0.0, (y - 10) / 22.0) * 0.42
            for x in range(SIZE):
                wave = 0.5 + 0.5 * math.sin(phase + drift[y][x] * 3.6 + x * 0.25)
                heat = 0.14 + vertical_boost + 0.34 * lumps[y][x] + 0.24 * wave
                if heat > 0.80:
                    col = (255, 224, 114)
                elif heat > 0.60:
                    col = (242, 130, 28)
                elif heat > 0.42:
                    col = (188, 56, 18)
                elif heat > 0.28:
                    col = (106, 30, 18)
                else:
                    col = blend_rgb(CHAR_DARK, OVEN_SOOT, 0.55)
                paint_pixel(tile, x, y, col)
        frames.append(tile)
    return np.concatenate(frames)


def compost_slats(rng: random.Random) -> Grid:
    """Paint thin horizontal woven wooden slats with crisp transparent gaps (for cutout bin)."""
    rows = blank_canvas()
    # Keep top and bottom rows opaque so thin box edges look solid wood.
    slat_rows = (
        {0, 1, 2, 3}
        | {5, 6, 7}
        | {9, 10, 11}
        | {13, 14, 15}
        | {17, 18, 19}
        | {21, 22, 23}
        | {25, 26, 27}
        | {29, 30, 31}
    )
    for y in range(SIZE):
        band = y // 4
        for x in range(SIZE):
            is_rib = x in (7, 8, 23, 24)
            if y in slat_rows or is_rib:
                if is_rib and y in slat_rows:
                    # Alternate over/under weave for handmade wicker-slat depth.
                    over = ((x // 16) + band) % 2 == 0
                    col = WOOD_SLAT_LIT if over else WOOD_SLAT_DARK
                elif is_rib:
                    col = TWIG_DARK
                else:
                    row_in = y % 4
                    col = (
                        WOOD_SLAT_LIT
                        if row_in == 1
                        else WOOD_SLAT_DARK
                        if row_in == 3
                        else WOOD_SLAT_MID
                    )
                paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
    return rows


def compost_rot_fill(rng: random.Random) -> Grid:
    """Paint olive-green/brown decomposing scraps visible right through the bin slats."""

    def touch(col: RGB, x: int, y: int) -> RGB:
        """Mix in green, straw and brown scraps."""
        roll = rng.random()
        if roll < 0.20:
            return blend_rgb(col, ROT_GREEN, 0.75)
        if roll < 0.28:
            return blend_rgb(col, (148, 128, 66), 0.65)
        if roll < 0.32:
            return blend_rgb(col, (124, 84, 52), 0.60)
        return col

    return mottled(
        rng, ROT_DARK, ROT_MID, 0.5, 0.45, ((8, 0.7), (4, 0.6), (2, 0.4)), 6, touch
    )


def compost_ready_fill(rng: random.Random) -> Grid:
    """Paint deep rich crumbly dark-chocolate finished compost inside compost-bin-ready."""
    field = periodic_field(rng, ((8, 0.75), (4, 0.6), (2, 0.4)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            v = max(0.0, min(1.0, 0.5 + 0.45 * field[y][x]))
            col = (
                blend_rgb(COMPOST_DARK, COMPOST_MID, v * 1.4)
                if v < 0.65
                else blend_rgb(COMPOST_MID, COMPOST_LIT, (v - 0.65) / 0.35)
            )
            if rng.random() < 0.03:
                col = (146, 118, 72)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def compost_lid_thatch(rng: random.Random) -> Grid:
    """Paint a messy woven straw-and-grass fermenting cover lid."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            base = blend_rgb(
                STRAW_LID_DARK, STRAW_LID_MID, 0.4 + 0.4 * ((x + y) % 5) / 4.0
            )
            paint_pixel(rows, x, y, shift(base, rng.randint(-7, 7)))
    for _ in range(110):
        x0, y0 = rng.randrange(SIZE), rng.randrange(SIZE)
        col = rng.choice((STRAW_LID_DARK, STRAW_LID_MID, STRAW_LID_LIT, (132, 138, 72)))
        horiz = rng.random() < 0.65
        for s in range(rng.randint(4, 10)):
            paint_wrap(
                rows,
                x0 + (s if horiz else 0),
                y0 + (0 if horiz else s),
                shift(col, rng.randint(-6, 6)),
            )
    return rows


def salt_pan_clay(rng: random.Random) -> Grid:
    """Paint shallow sun-baked salt-pan clay dusted with pale efflorescence at the rim."""
    rows = clay_fired(rng, SALT_CLAY_BASE)
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            if x in (0, 31) or y in (0, 31):
                col = blend_rgb(col, SALT_CLAY_DARK, 0.38)
            elif (x in (2, 29) or y in (2, 29)) and rng.random() < 0.38:
                col = blend_rgb(col, SALT_CRUST_COOL, 0.55)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def salt_pan_brine(rng: random.Random) -> Grid:
    """Paint calm horizontal wind-rippled sea-brine with soft mineral crust at clay edges."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.45)))
    rows = blank_canvas()
    for y in range(SIZE):
        ripple = math.sin(y * 0.95) * 0.5 + 0.5
        for x in range(SIZE):
            edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
            v = 0.45 + 0.35 * field[y][x]
            col = blend_rgb(BRINE_EDGE, BRINE_MID, max(0.0, min(1.0, v)))
            if edge <= 2:
                col = blend_rgb(col, SALT_CRUST_WHITE, (3 - edge) * 0.24)
            elif ripple > 0.86 and math.sin(x * 0.42 + y * 0.2) > 0.25:
                col = blend_rgb(col, BRINE_LIT, 0.42)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def salt_pan_salt(rng: random.Random) -> Grid:
    """Paint sparkling white evaporated salt crystals with delicate rim shadows."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.7), (2, 0.45)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
            v = 0.5 + 0.45 * field[y][x]
            col = (
                blend_rgb(SALT_CRUST_COOL, SALT_CRUST_WHITE, min(1.0, v * 1.15))
                if edge > 2
                else blend_rgb(SALT_CRUST_WARM, SALT_CRUST_COOL, 0.45)
            )
            facet = (x // 2 + y // 2) % 4
            if facet == 0 and rng.random() < 0.35:
                col = (255, 255, 255)
            elif facet == 2 and rng.random() < 0.30:
                col = SALT_CRUST_COOL
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def oak_grain(rng: random.Random, base: RGB, dark: RGB, lit: RGB) -> Grid:
    """Paint vertical hand-hewn oak timber grain."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            v = 0.5 + 0.35 * field[y][x]
            col = blend_rgb(dark, base, min(1.0, v * 1.2))
            if (x + (y // 8)) % 6 == 0:
                col = shift(col, -12)
            elif (x + (y // 10)) % 7 == 3:
                col = blend_rgb(col, lit, 0.25)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def build(out: Output) -> None:
    """Collect the workbenches."""
    out.paint(
        f"{TEXTURES}/block",
        "process_benches",
        {
            "quern_side": quern_side,
            "quern_top": quern_top,
            "quern_trough": quern_trough,
            "quern_handle": quern_handle,
            "oil_press_wood": oil_press_wood,
            "oil_press_screw": oil_press_screw,
            "oil_press_barrel": oil_press_barrel,
            "oil_bowl_top": oil_bowl_top,
            "oven_wall": oven_wall,
            "oven_hearth": oven_hearth,
            "oven_soot": oven_soot,
            "oven_ash": oven_ash,
            "oven_embers": oven_embers,
            "compost_slats": compost_slats,
            "compost_rot_fill": compost_rot_fill,
            "compost_ready_fill": compost_ready_fill,
            "compost_lid_thatch": compost_lid_thatch,
            "salt_pan_clay": salt_pan_clay,
            "salt_pan_brine": salt_pan_brine,
            "salt_pan_salt": salt_pan_salt,
        },
    )
