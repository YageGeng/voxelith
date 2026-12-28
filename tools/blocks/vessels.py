"""Paint the cooking pot, bowls and crocks with everything that fills them."""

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
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
)
from common import TEXTURES, Output
from flora.crops.carrot import CARROT_LEAF_MID, CARROT_ROOT_LIT, CARROT_ROOT_MID
from flora.crops.grain import GRAIN_SHOOT_MID
from pottery import (
    CLAY_FIRED_BASE,
    CLAY_FIRED_DARK,
    CLAY_FIRED_SOOT,
    CLAY_FIRED_WARM,
    SLIP_BAND_DARK,
    SLIP_BAND_LIGHT,
    clay_fired,
)

# Dried clay seal: cooler, paler river-clay buff so it reads dry-sealed, not raw wet blue.
SEAL_DARK: RGB = (114, 116, 112)
SEAL_MID: RGB = (148, 150, 142)
SEAL_LIGHT: RGB = (178, 180, 168)
SEAL_THUMB: RGB = (94, 96, 92)

# Meal fill inside an open crock: hearty porridge-stew with carrot and grain specks.
MEAL_BROTH_DARK: RGB = (146, 112, 66)
MEAL_BROTH_MID: RGB = (186, 150, 96)
MEAL_BROTH_LIGHT: RGB = (216, 184, 126)
MEAL_CARROT: RGB = (218, 108, 42)
MEAL_GRAIN: RGB = (232, 196, 92)
MEAL_HERB: RGB = (96, 122, 58)

# Crock texture vertical band rows on 32x32 sheet (y=0 top, y=31 bottom).
# Pattern is 7 layers high (14 px), mapped from block y=0..7 -> rows 18..31.
CROCK_LIP_ROWS = (18, 19)
CROCK_LEDGE_ROWS = (20, 21)
CROCK_GROOVE_ROW = 22
CROCK_SLIP_ROWS = (24, 25, 26)
CROCK_FOOT_ROW = 29
JAM_EDGE: RGB = (76, 16, 34)
JAM_MID: RGB = (134, 24, 52)
JAM_BRIGHT: RGB = (188, 42, 68)
JAM_GLOSS: RGB = (244, 152, 166)


def crock_fired(rng: random.Random) -> Grid:
    """Paint the crock wall in the base terracotta palette with cream slip band and flange."""
    rows = clay_fired(rng, CLAY_FIRED_BASE)
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            if y >= CROCK_FOOT_ROW:
                t = min(1.0, (y - CROCK_FOOT_ROW + 1) / 3.0) * 0.38
                col = blend_rgb(col, CLAY_FIRED_SOOT, t)
            elif y in CROCK_LIP_ROWS:
                lift = 10 if y == CROCK_LIP_ROWS[0] else 3
                col = shift(blend_rgb(col, CLAY_FIRED_WARM, 0.34), lift)
            elif y in CROCK_LEDGE_ROWS:
                col = blend_rgb(col, CLAY_FIRED_DARK, 0.26)
            elif y == CROCK_GROOVE_ROW:
                col = blend_rgb(col, SLIP_BAND_DARK, 0.42)
            elif y in CROCK_SLIP_ROWS:
                if y == CROCK_SLIP_ROWS[1]:
                    col = shift(SLIP_BAND_LIGHT, rng.randint(-5, 5))
                else:
                    col = blend_rgb(SLIP_BAND_DARK, col, 0.35)
            paint_pixel(rows, x, y, col)
    return rows


def crock_top(rng: random.Random) -> Grid:
    """Paint the crock top with bright lid-seat shoulder and dark recessed hollow mouth."""
    rows = clay_fired(rng, CLAY_FIRED_BASE)
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            dist = math.hypot(x - 15.5, y - 15.5)
            if dist < 5.6:
                depth = max(0.0, 1.0 - dist / 5.6)
                col = blend_rgb(col, (52, 30, 20), 0.36 + 0.52 * depth)
            elif dist < 7.8:
                # Inner recessed lid-seat flange.
                col = blend_rgb(col, CLAY_FIRED_DARK, 0.28)
            elif dist < 10.6:
                col = shift(blend_rgb(col, CLAY_FIRED_WARM, 0.30), 8)
            paint_pixel(rows, x, y, col)
    return rows


def crock_meal_fill(rng: random.Random) -> Grid:
    """Paint hearty creamy broth with carrot cubes, golden grain and herb specks."""
    swirl = periodic_field(rng, ((8, 0.9), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = swirl[y][x]
            if val > 0.2:
                col = blend_rgb(MEAL_BROTH_MID, MEAL_BROTH_LIGHT, min(1.0, val))
            elif val < -0.2:
                col = blend_rgb(MEAL_BROTH_MID, MEAL_BROTH_DARK, min(1.0, -val))
            else:
                col = MEAL_BROTH_MID
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    # Chunky visible ingredients scattered organically inside the crock mouth.
    for _ in range(18):
        cx = rng.randint(6, 24)
        cy = rng.randint(6, 24)
        kind = rng.random()
        if kind < 0.42:
            tone = MEAL_CARROT
        elif kind < 0.78:
            tone = MEAL_GRAIN
        else:
            tone = MEAL_HERB
        paint_pixel(rows, cx, cy, shift(tone, rng.randint(-8, 8)))
        if kind < 0.42:
            paint_pixel(rows, cx + 1, cy, shift(tone, rng.randint(-12, 0)))
            paint_pixel(rows, cx, cy + 1, shift(tone, rng.randint(-14, -4)))
    return rows


def crock_sealed_cap(rng: random.Random) -> Grid:
    """Paint a dried river-clay lid seal with three visible finger-pressed thumb dimples."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.25)))
    dimples = ((12.0, 13.0), (19.5, 13.5), (15.8, 19.8))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            dist_edge = math.hypot(x - 15.5, y - 15.5)
            col = blend_rgb(SEAL_DARK, SEAL_MID, 0.55 + 0.35 * field[y][x])
            if dist_edge < 6.0:
                col = blend_rgb(col, SEAL_LIGHT, 0.26)
            elif dist_edge > 8.5:
                col = blend_rgb(col, SEAL_DARK, 0.32)
            # Finger-pressed thumbprint ovals leave soft darker basins and bright lips.
            for dx, dy in dimples:
                d = math.hypot((x - dx) / 2.3, (y - dy) / 2.0)
                if d < 1.0:
                    col = blend_rgb(col, SEAL_THUMB, 0.68 * (1.0 - d * 0.6))
                elif d < 1.38 and y < dy + 0.5:
                    col = blend_rgb(col, SEAL_LIGHT, 0.38)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def cooking_pot_fired(rng: random.Random) -> Grid:
    """Paint fired terracotta pot sides with soot-kissed belly and dark slip shoulder band."""
    canvas = blank_canvas()
    field = periodic_field(rng, ((8, 0.7), (4, 0.3)))
    for y in range(SIZE):
        # Row 16 = y=8 (rim top), row 31 = y=0 (base).
        soot = max(0.0, (y - 25) / 6.0)
        for x in range(SIZE):
            v = 0.5 + 0.5 * field[y][x]
            col = blend_rgb(CLAY_FIRED_DARK, CLAY_FIRED_BASE, min(1.0, v * 1.1))
            if v > 0.72:
                col = blend_rgb(col, CLAY_FIRED_WARM, (v - 0.72) / 0.28 * 0.65)
            if soot > 0.0:
                col = blend_rgb(col, CLAY_FIRED_SOOT, soot * 0.55)
            # Rim lip highlight/shadow around y=7..8 (rows 16..18).
            if y == 16:
                col = shift(CLAY_FIRED_WARM, rng.randint(-5, 6))
            elif y == 18:
                col = shift(CLAY_FIRED_DARK, rng.randint(-6, 4))
            # Classic storage-vessel slip band on upper belly (rows 21..23).
            elif y == 21:
                col = shift(SLIP_BAND_DARK, rng.randint(-4, 4))
            elif y == 22:
                col = (
                    shift(SLIP_BAND_LIGHT, rng.randint(-6, 6))
                    if (x % 4 != 0)
                    else shift(SLIP_BAND_DARK, 0)
                )
            elif y == 23:
                col = shift(SLIP_BAND_DARK, rng.randint(-4, 4))
            paint_pixel(canvas, x, y, shift(col, rng.randint(-5, 5)))
    return canvas


def cooking_pot_top(rng: random.Random) -> Grid:
    """Paint warm terracotta top face for the cooking pot rim and lugs."""
    canvas = blank_canvas()
    field = periodic_field(rng, ((8, 0.7), (4, 0.3)))
    for y in range(SIZE):
        for x in range(SIZE):
            t = max(0.0, min(1.0, 0.5 + 0.5 * field[y][x]))
            col = blend_rgb(CLAY_FIRED_BASE, CLAY_FIRED_WARM, t * 0.55)
            paint_pixel(canvas, x, y, shift(col, rng.randint(-6, 5)))
    return canvas


def bowl_fired(rng: random.Random) -> Grid:
    """Paint fired terracotta bowl stack sides with crisp rim shadow bands every 2 units (4 px)."""
    canvas = blank_canvas()
    for y in range(SIZE):
        # Each stacked bowl spans 4 px vertically; bottom row of each gets contact shadow.
        phase = y % 4
        for x in range(SIZE):
            col = CLAY_FIRED_BASE
            if phase == 0:
                col = shift(CLAY_FIRED_WARM, rng.randint(-4, 5))
            elif phase == 2:
                col = shift(CLAY_FIRED_DARK, rng.randint(-5, 4))
            elif phase == 3:
                col = shift(CLAY_FIRED_SOOT, rng.randint(-4, 4))
            # Subtle horizontal pottery wheel groove variation.
            col = shift(col, int(math.sin(x * 0.4 + y * 1.1) * 4) + rng.randint(-4, 4))
            paint_pixel(canvas, x, y, col)
    return canvas


def liquid_base(
    rng: random.Random,
    edge_col: RGB,
    mid_col: RGB,
    hi_col: RGB,
    swirl: bool = False,
) -> Grid:
    """Paint a concentric 32x32 pot liquid surface with subtle rim darkening."""
    canvas = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            dx, dy = (x - 15.5) / 15.5, (y - 15.5) / 15.5
            r = math.hypot(dx, dy)
            t = max(0.0, min(1.0, 1.0 - r * 0.9))
            col = blend_rgb(edge_col, mid_col, t)
            if swirl:
                ring = math.sin(r * 13.0 + math.atan2(dy, dx) * 1.5)
                if ring > 0.45:
                    col = blend_rgb(col, hi_col, 0.42)
            elif r < 0.72 and (abs(math.sin(r * 10.0)) > 0.85):
                col = blend_rgb(col, hi_col, 0.28)
            paint_pixel(canvas, x, y, shift(col, rng.randint(-5, 5)))
    return canvas


def pot_water(rng: random.Random) -> Grid:
    """Paint cool slate-teal calm pot water with gentle light shimmer."""
    c = liquid_base(rng, (46, 78, 86), (68, 114, 120), (118, 168, 174), swirl=False)
    for sx, sy in ((11, 10), (12, 10), (10, 11), (19, 13), (14, 21)):
        paint_pixel(c, sx, sy, (166, 206, 210))
    return c


def pot_stew(rng: random.Random) -> Grid:
    """Paint hearty rich brown vegetable stew with orange carrot rounds and sage herbs."""
    c = liquid_base(rng, (86, 46, 26), (124, 68, 38), (158, 94, 54), swirl=False)
    # Chunky orange carrot rounds sitting right at the surface.
    for cx, cy in ((10, 11), (21, 12), (14, 20), (22, 22), (9, 22)):
        for dy in range(-2, 3):
            for dx in range(-2, 3):
                if dx * dx + dy * dy <= 4:
                    col = CARROT_ROOT_LIT if dx + dy < 0 else CARROT_ROOT_MID
                    paint_wrap(c, cx + dx, cy + dy, shift(col, rng.randint(-8, 8)))
    # Earthy root/bolete chunks.
    for cx, cy in ((16, 10), (11, 17), (19, 18)):
        for dy in range(-1, 2):
            for dx in range(-1, 2):
                paint_wrap(
                    c, cx + dx, cy + dy, shift((184, 152, 108), rng.randint(-8, 8))
                )
    # Scattered green herb flecks.
    for _ in range(14):
        paint_wrap(
            c,
            rng.randint(6, 25),
            rng.randint(6, 25),
            shift(CARROT_LEAF_MID, rng.randint(-10, 12)),
        )
    return c


def pot_soup(rng: random.Random) -> Grid:
    """Paint bright clear golden vegetable-grain soup with delicate diced carrot & grain."""
    c = liquid_base(rng, (158, 124, 44), (208, 170, 62), (240, 212, 110), swirl=False)
    # Pale grain pearls floating softly in golden broth.
    for _ in range(18):
        gx, gy = rng.randint(6, 25), rng.randint(6, 25)
        paint_wrap(c, gx, gy, shift((244, 230, 176), rng.randint(-6, 6)))
        paint_wrap(c, gx + 1, gy, shift((226, 206, 136), rng.randint(-6, 6)))
    # Small orange carrot dices & bright green herb dots.
    for cx, cy in ((11, 12), (20, 15), (15, 22)):
        paint_wrap(c, cx, cy, CARROT_ROOT_LIT)
        paint_wrap(c, cx + 1, cy, CARROT_ROOT_MID)
    for _ in range(10):
        paint_wrap(
            c,
            rng.randint(7, 24),
            rng.randint(7, 24),
            shift(GRAIN_SHOOT_MID, rng.randint(-8, 10)),
        )
    return c


def pot_porridge(rng: random.Random) -> Grid:
    """Paint thick creamy oat-ivory porridge with concentric spoon swirl and toasted flecks."""
    c = liquid_base(rng, (184, 166, 132), (218, 202, 168), (244, 234, 208), swirl=True)
    for _ in range(24):
        px, py = rng.randint(6, 25), rng.randint(6, 25)
        paint_wrap(c, px, py, shift((174, 136, 78), rng.randint(-12, 12)))
    return c


def pot_compote(rng: random.Random) -> Grid:
    """Paint glossy deep ruby-plum fruit compote with dark berries and pale shine."""
    c = liquid_base(rng, (84, 22, 42), (144, 38, 66), (204, 78, 104), swirl=False)
    for cx, cy in ((11, 11), (19, 13), (14, 21), (22, 20)):
        for dy in range(-2, 2):
            for dx in range(-2, 2):
                if dx * dx + dy * dy <= 3:
                    paint_wrap(c, cx + dx, cy + dy, (68, 36, 84))
        paint_wrap(c, cx - 1, cy - 1, (148, 114, 178))
    for cx, cy in ((16, 16), (9, 18), (21, 10)):
        paint_wrap(c, cx, cy, (232, 132, 152))
        paint_wrap(c, cx + 1, cy, (194, 58, 86))
    return c


def pot_brine(rng: random.Random) -> Grid:
    """Paint cloudier pale sea-brine with crisp salt flecks (distinct from fresh pot_water)."""
    c = liquid_base(rng, (74, 118, 126), (112, 162, 168), (186, 222, 224), swirl=False)
    for sx, sy in (
        (10, 10),
        (11, 10),
        (20, 11),
        (15, 16),
        (12, 22),
        (21, 20),
        (16, 8),
    ):
        paint_wrap(c, sx, sy, (226, 240, 242))
    for _ in range(14):
        rx, ry = rng.randint(6, 25), rng.randint(6, 25)
        paint_wrap(c, rx, ry, (198, 228, 232))
    return c


def pot_jam(rng: random.Random) -> Grid:
    """Paint thick jewel-like glossy ruby-crimson jam swirl (distinct from chunky compote)."""
    c = liquid_base(rng, JAM_EDGE, JAM_MID, JAM_BRIGHT, swirl=True)
    for y in range(SIZE):
        for x in range(SIZE):
            dx, dy = (x - 15.5) / 15.5, (y - 15.5) / 15.5
            r = math.hypot(dx, dy)
            ang = math.atan2(dy, dx)
            swirl = math.sin(r * 15.0 + ang * 2.0)
            if 0.16 < r < 0.78 and swirl > 0.65:
                paint_pixel(c, x, y, blend_rgb(JAM_BRIGHT, JAM_GLOSS, 0.55))
    # Crisp syrup sheen arcs to sell thick jam surface.
    for sx, sy in ((11, 10), (12, 9), (13, 9), (19, 13), (20, 14), (14, 21)):
        paint_pixel(c, sx, sy, JAM_GLOSS)
    return c


def crock_cloth_lid(rng: random.Random) -> Grid:
    """Paint unbleached woven linen cloth cap tied over crock-jam."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            weave = 6 if (x + y) % 2 == 0 else -6
            col = (232, 222, 198)
            if y > 23 or (x in (0, 31) or y in (0, 31)):
                col = blend_rgb(col, (186, 172, 144), 0.45)
            paint_pixel(rows, x, y, shift(col, weave + rng.randint(-3, 3)))
    return rows


def crock_twine(rng: random.Random) -> Grid:
    """Paint hemp cord collar tied beneath the linen cap of crock-jam."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            twist = 12 if (x + y) % 4 < 2 else -12
            col = shift((142, 106, 58), twist + rng.randint(-4, 4))
            paint_pixel(rows, x, y, col)
    return rows


def build(out: Output) -> None:
    """Collect the pots, bowls and crocks."""
    out.paint(
        f"{TEXTURES}/block",
        "farming_pottery",
        {
            "cooking_pot_fired": cooking_pot_fired,
            "cooking_pot_top": cooking_pot_top,
            "bowl_fired": bowl_fired,
            "pot_water": pot_water,
            "pot_stew": pot_stew,
            "pot_soup": pot_soup,
            "pot_porridge": pot_porridge,
            "pot_compote": pot_compote,
        },
    )
    out.paint(
        f"{TEXTURES}/block",
        "process_benches",
        {
            "pot_brine": pot_brine,
            "pot_jam": pot_jam,
        },
    )
    out.paint(
        f"{TEXTURES}/block",
        "warm_block",
        {
            "crock_fired": crock_fired,
            "crock_top": crock_top,
            "crock_meal_fill": crock_meal_fill,
            "crock_sealed_cap": crock_sealed_cap,
        },
    )
    out.paint(
        f"{TEXTURES}/item3d",
        "process_item3d",
        {
            "crock_cloth_lid": crock_cloth_lid,
            "crock_twine": crock_twine,
        },
    )
