"""Paint food and its ingredients: textures of the held models, and the inventory icons."""

from __future__ import annotations

import math
import random

from blocks.hives import (
    COMB_CELL_DARK,
    HONEY_DARK,
    HONEY_GLINT,
    HONEY_LIGHT,
    HONEY_MID,
    WAX_DARK,
    WAX_LIGHT,
    WAX_MID,
)
from blocks.pens import EGG_CREAM, EGG_SHADE, EGG_SPECK, egg_shell
from blocks.workbenches import FLOUR_DUST
from canvas import (
    ITEM_PALETTE,
    OPAQUE,
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    blend_rgb,
    color_at,
    mottled,
    paint_pixel,
    periodic_field,
    shift,
    soft_field,
)
from common import TEXTURES, Output
from pottery import CLAY_FIRED_BASE, CLAY_FIRED_DARK

# Fired terracotta of bowls and crocks
BOWL_SHADE: RGB = CLAY_FIRED_DARK
BOWL_MID: RGB = CLAY_FIRED_BASE
BOWL_LIGHT: RGB = (208, 136, 78)

MILK_HI: RGB = (246, 244, 236)
MILK_MID: RGB = (232, 228, 214)
MILK_SHADE: RGB = (208, 202, 186)

# River fish tones (silver-olive perch, silver-grey minnow, bronze-olive pike/carp).
FISH_BACK_RAW: RGB = (62, 82, 64)
FISH_MID_RAW: RGB = (128, 146, 126)
FISH_BELLY_RAW: RGB = (208, 212, 198)
FISH_BAR_RAW: RGB = (50, 64, 52)
FISH_FIN_RAW: RGB = (118, 124, 96)
MINNOW_BACK: RGB = (76, 92, 102)
MINNOW_MID: RGB = (156, 166, 172)
MINNOW_BELLY: RGB = (218, 222, 224)
MINNOW_FIN: RGB = (144, 152, 156)
BIG_FISH_BACK: RGB = (66, 72, 48)
BIG_FISH_MID: RGB = (132, 126, 86)
BIG_FISH_BELLY: RGB = (202, 192, 154)
BIG_FISH_SPOT: RGB = (168, 164, 114)
BIG_FISH_FIN: RGB = (126, 88, 52)
FISH_DARK_ROAST: RGB = (82, 46, 24)
FISH_MID_ROAST: RGB = (158, 98, 48)
FISH_LIGHT_ROAST: RGB = (204, 144, 78)
FISH_DRY_SALT: RGB = (164, 158, 142)
FISH_FLESH_SALT: RGB = (214, 206, 186)
SALT_CRYSTAL: RGB = (238, 244, 248)
FISH_OUTLINE: RGB = (46, 37, 35)


def dough_surface(rng: random.Random) -> Grid:
    """Paint smooth matte cream-buff raw kneaded bread dough."""
    return mottled(
        rng, (202, 178, 128), (236, 218, 172), 0.5, 0.4, ((8, 0.7), (4, 0.4)), 3
    )


def bread_crust(rng: random.Random) -> Grid:
    """Paint rustic baked wheat boule crust with dusty pale flour scoring."""

    def touch(col: RGB, x: int, y: int) -> RGB:
        """Bake the lower edge darker."""
        if y > 24:
            return blend_rgb(col, (112, 62, 26), (y - 24) / 10.0)
        return col

    return mottled(
        rng, (148, 88, 38), (206, 146, 76), 0.5, 0.42, ((8, 0.8), (4, 0.5)), 5, touch
    )


def bread_top(rng: random.Random) -> Grid:
    """Paint scored cross-cut rustic boule top dusted lightly with white flour."""
    rows = bread_crust(rng)
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            cross = abs(x - 15.5) < 1.8 or abs(y - 15.5) < 1.8
            if cross and 6 <= x <= 25 and 6 <= y <= 25:
                col = (232, 198, 134)
            elif math.hypot(x - 15.5, y - 15.5) < 11.0 and rng.random() < 0.22:
                col = blend_rgb(col, FLOUR_DUST, 0.5)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def oil_cake(rng: random.Random) -> Grid:
    """Paint dense matte compressed golden-brown oil-seed press cake."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = (146, 108, 52) if rng.random() < 0.6 else (112, 82, 38)
            if rng.random() < 0.14:
                col = (196, 162, 88)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def sugar_pile(rng: random.Random) -> Grid:
    """Paint warm sparkling off-white fine granular sugar pile."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = (236, 226, 200) if rng.random() < 0.7 else (216, 202, 174)
            if rng.random() < 0.16:
                col = (252, 248, 234)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def salt_pile(rng: random.Random) -> Grid:
    """Paint stark cool blue-white chunky faceted crystalline salt pile."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Larger 2x2 crystal facets make salt visually coarser than fine sugar.
            cell = (x // 2 + y // 2) % 3
            col = (
                (244, 250, 255)
                if cell == 0
                else (204, 222, 236)
                if cell == 1
                else (226, 238, 248)
            )
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def raw_meat(rng: random.Random) -> Grid:
    """Paint fresh crimson-coral marbled meat with ivory fat streaks."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            v = field[y][x]
            if v > 0.42:
                col = (242, 232, 218)
            elif v < -0.2:
                col = (154, 44, 44)
            else:
                col = (196, 68, 66)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def salted_meat(rng: random.Random) -> Grid:
    """Paint dark cured mahogany salted meat dusted heavily with white salt frost."""

    def touch(col: RGB, x: int, y: int) -> RGB:
        """Scatter two sizes of salt."""
        if rng.random() < 0.17:
            return (232, 240, 246)
        if rng.random() < 0.08:
            return (188, 198, 206)
        return col

    return mottled(
        rng, (92, 34, 30), (144, 62, 56), 0.5, 0.4, ((8, 0.7), (4, 0.5)), 4, touch
    )


def roasted_meat(rng: random.Random) -> Grid:
    """Paint fire-seared amber-mahogany roast meat with caramelized char flecks."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            v = field[y][x]
            if v > 0.45:
                col = (192, 132, 82)
            elif v < -0.28:
                col = (72, 34, 24)
            else:
                col = (132, 64, 40)
            if rng.random() < 0.08:
                col = (46, 24, 18)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def roasted_egg(rng: random.Random) -> Grid:
    """Paint fire-toasted ivory-amber eggshell with soft gradual char and ember mottling."""
    rows = egg_shell(rng)
    field = periodic_field(rng, ((8, 0.7), (4, 0.55), (2, 0.35)))
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            v = field[y][x]
            # Soft warm roasting blush across shell with gentle scattered scorch flecks.
            toast_t = max(0.0, min(0.75, 0.28 + 0.36 * v))
            col = blend_rgb(col, (176, 128, 76), toast_t)
            if rng.random() < 0.08:
                col = blend_rgb(col, (92, 62, 42), 0.55)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def milk(rng: random.Random) -> Grid:
    """Paint calm creamy off-white fresh milk surface."""
    field = periodic_field(rng, ((8, 0.6), (4, 0.35)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            dist = math.hypot(x - 14.0, y - 13.0) / 16.0
            col = blend_rgb(MILK_HI, MILK_SHADE, min(1.0, dist * 0.55))
            col = blend_rgb(col, MILK_MID, 0.35 + 0.25 * field[y][x])
            paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
    return rows


def honeycomb(rng: random.Random) -> Grid:
    """Paint warm golden hexagonal honeycomb slab texture."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            row_idx = y // 6
            hx = (x + (3 if row_idx % 2 else 0)) % 6
            hy = y % 6
            wall = hx == 0 or hy == 0 or (hy == 5 and hx in (1, 5))
            if wall:
                col = WAX_MID if (hx == 1 or hy == 1) else HONEY_LIGHT
            else:
                col = HONEY_MID if ((x // 6 + row_idx) % 2 == 0) else HONEY_DARK
                if hx == 2 and hy == 2:
                    col = HONEY_GLINT
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def honey(rng: random.Random) -> Grid:
    """Paint thick translucent-looking rich amber honey surface with warm gloss."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            dist = math.hypot(x - 13.0, y - 12.0) / 16.0
            col = blend_rgb(HONEY_LIGHT, HONEY_DARK, min(1.0, dist * 0.65))
            col = blend_rgb(col, HONEY_MID, 0.35 + 0.25 * field[y][x])
            if dist < 0.25 and x < 15 and y < 14:
                col = blend_rgb(col, HONEY_GLINT, 0.55 * (1.0 - dist / 0.25))
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def fish_scales(
    rng: random.Random,
    back: RGB,
    mid: RGB,
    belly: RGB,
    *,
    y_top: int = 0,
    y_bot: int = SIZE - 1,
    bar_color: RGB | None = None,
    spot_color: RGB | None = None,
    roasted: bool = False,
    salted: bool = False,
) -> Grid:
    """Paint symmetric side scales mapped onto the exact world-projected [y_top..y_bot] pixel band.

    Omits single-sided eyes so world-projected East and West faces stay anatomically consistent.
    """
    field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
    rows = blank_canvas()
    span = max(1, y_bot - y_top)
    for y in range(SIZE):
        t = max(0.0, min(1.0, (y - y_top) / span))
        for x in range(SIZE):
            if t < 0.38:
                base = blend_rgb(back, mid, t / 0.38)
            else:
                base = blend_rgb(mid, belly, (t - 0.38) / 0.62)
            # Subtle perch-like vertical flank bars fading cleanly toward belly.
            if bar_color is not None and t < 0.78:
                bar = math.sin(x * 1.15) > 0.35
                if bar:
                    fade = max(0.0, 1.0 - max(0.0, t - 0.12) / 0.68)
                    base = blend_rgb(base, bar_color, 0.68 * fade)
            # Subtle pike/carp flank mottling.
            if spot_color is not None and 0.18 < t < 0.74 and field[y][x] > 0.20:
                base = blend_rgb(base, spot_color, 0.72)
            # Crisp small scale texture aligned to world-projected box resolution.
            sx = (x + (1 if y % 2 else 0)) % 2
            if sx == 0:
                base = shift(base, -8)
            elif y % 2 == 1:
                base = shift(base, 5)
            # Crisp charred diagonal grill stripes.
            if roasted and (x + y // 2) % 9 in (0, 1):
                base = blend_rgb(base, (44, 24, 14), 0.72)
            # Pale dry crust with crisp white salt crystals.
            if salted and rng.random() < 0.14:
                base = SALT_CRYSTAL
            paint_pixel(rows, x, y, shift(base, rng.randint(-4, 4)))
    return rows


def fish_head_tex(
    rng: random.Random,
    back: RGB,
    mid: RGB,
    belly: RGB,
    iris: RGB,
    *,
    y_top: int,
    y_bot: int,
    eye_z_px: int,
    eye_y_px: int,
    big_eye: bool = False,
) -> Grid:
    """Paint a world-projected head texture with symmetric eyes placed for both West & East faces.

    West (-X) samples u = z * 2, East (+X) samples u = 32 - z * 2, so mirroring eye_z_px guarantees
    both sides display the eye at the exact same anatomical spot on the head box.
    """
    rows = fish_scales(rng, back, mid, belly, y_top=y_top, y_bot=y_bot)
    for ex in (eye_z_px, SIZE - 1 - eye_z_px):
        if big_eye:
            for dy in (-1, 0, 1):
                for dx in (-1, 0, 1):
                    col = (24, 24, 26) if (dx == 0 and dy == 0) else iris
                    paint_pixel(rows, ex + dx, eye_y_px + dy, col)
            paint_pixel(rows, ex, eye_y_px - 1, (228, 232, 224))
        else:
            paint_pixel(rows, ex, eye_y_px, (24, 24, 26))
            paint_pixel(rows, ex, eye_y_px - 1, iris)
    return rows


def fish_fin_tex(rng: random.Random, base: RGB, tip: RGB) -> Grid:
    """Paint delicate striated fish fin rays fading gently from base to outer edge."""
    rows = blank_canvas()
    for y in range(SIZE):
        t = y / (SIZE - 1)
        for x in range(SIZE):
            ray = 12 if (x % 3 == 0) else (-7 if x % 3 == 1 else 0)
            col = blend_rgb(tip, base, t)
            paint_pixel(rows, x, y, shift(col, ray + rng.randint(-4, 4)))
    return rows


def fish_raw_side(rng: random.Random) -> Grid:
    """Paint fresh silver-olive river perch scales mapped to y=1..5 (PNG v=22..29)."""
    return fish_scales(
        rng,
        FISH_BACK_RAW,
        FISH_MID_RAW,
        FISH_BELLY_RAW,
        y_top=22,
        y_bot=30,
        bar_color=FISH_BAR_RAW,
    )


def fish_raw_head(rng: random.Random) -> Grid:
    """Paint perch head mapped to y=1..4 (z=3..5) with symmetric amber-ringed eye."""
    return fish_head_tex(
        rng,
        FISH_BACK_RAW,
        FISH_MID_RAW,
        FISH_BELLY_RAW,
        (194, 178, 122),
        y_top=22,
        y_bot=30,
        eye_z_px=7,
        eye_y_px=26,
        big_eye=False,
    )


def fish_raw_fin(rng: random.Random) -> Grid:
    """Paint olive-amber striated perch fin."""
    return fish_fin_tex(rng, FISH_FIN_RAW, (158, 150, 112))


def minnow_body(rng: random.Random) -> Grid:
    """Paint sleek silver-grey minnow scales mapped to y=1..3 (PNG v=26..29)."""
    return fish_scales(rng, MINNOW_BACK, MINNOW_MID, MINNOW_BELLY, y_top=26, y_bot=30)


def minnow_head(rng: random.Random) -> Grid:
    """Paint small silver minnow head (z=5..6, y=1..2) with crisp dark eye."""
    return fish_head_tex(
        rng,
        MINNOW_BACK,
        MINNOW_MID,
        MINNOW_BELLY,
        (206, 214, 220),
        y_top=26,
        y_bot=30,
        eye_z_px=11,
        eye_y_px=28,
        big_eye=False,
    )


def minnow_fin(rng: random.Random) -> Grid:
    """Paint pale smoky-silver minnow fin."""
    return fish_fin_tex(rng, MINNOW_FIN, (202, 208, 214))


def big_fish_body(rng: random.Random) -> Grid:
    """Paint heavy olive-bronze pike/carp scales mapped to y=1..6 (PNG v=20..29)."""
    return fish_scales(
        rng,
        BIG_FISH_BACK,
        BIG_FISH_MID,
        BIG_FISH_BELLY,
        y_top=20,
        y_bot=30,
        spot_color=BIG_FISH_SPOT,
    )


def big_fish_head(rng: random.Random) -> Grid:
    """Paint broad bronze-olive big-fish head (z=2..5, y=1..5) with fierce amber-ringed eye."""
    return fish_head_tex(
        rng,
        BIG_FISH_BACK,
        BIG_FISH_MID,
        BIG_FISH_BELLY,
        (210, 162, 82),
        y_top=20,
        y_bot=30,
        eye_z_px=6,
        eye_y_px=25,
        big_eye=True,
    )


def big_fish_fin(rng: random.Random) -> Grid:
    """Paint warm dusky amber-brown big-fish fin rays."""
    return fish_fin_tex(rng, BIG_FISH_FIN, (166, 124, 74))


def fish_roasted_side(rng: random.Random) -> Grid:
    """Paint browned roasted river fish side with dark grill marks."""
    return fish_scales(
        rng, FISH_DARK_ROAST, FISH_MID_ROAST, FISH_LIGHT_ROAST, roasted=True
    )


def fish_salted_side(rng: random.Random) -> Grid:
    """Paint split, dried, pale salted river fish frosted with salt crystals."""
    return fish_scales(
        rng, FISH_DRY_SALT, FISH_FLESH_SALT, (228, 222, 204), salted=True
    )


def _draw_fish_icon(
    rng: random.Random,
    *,
    length: int,
    half_h: float,
    back: RGB,
    mid: RGB,
    belly: RGB,
    fin: RGB,
    bar: RGB | None = None,
    spot: RGB | None = None,
    double_dorsal: bool = False,
) -> Grid:
    """Paint a native 32x32 side-profile fish icon facing left with crisp dark outline."""
    pixels: dict[tuple[int, int], RGB] = {}
    cx, cy = 15.0, 16.0
    x_head = cx - 0.5 * length
    x_tail_base = x_head + 0.78 * length
    x_tail_end = cx + 0.5 * length

    # Body contour (tapered snout -> broad shoulder -> narrow tail wrist)
    for x in range(int(x_head), int(x_tail_base) + 1):
        u = (x - x_head) / max(1.0, x_tail_base - x_head)
        profile = math.sin(math.pi * (u**0.72))
        top_y = cy - half_h * (0.28 + 0.72 * profile)
        bot_y = cy + half_h * (0.22 + 0.78 * profile)
        for y in range(round(top_y), round(bot_y) + 1):
            t = (y - top_y) / max(1.0, bot_y - top_y)
            col = (
                blend_rgb(back, mid, t / 0.42)
                if t < 0.42
                else blend_rgb(mid, belly, (t - 0.42) / 0.58)
            )
            if (
                bar is not None
                and 0.24 < u < 0.80
                and t < 0.72
                and int(u * 11) % 2 == 0
            ):
                col = blend_rgb(col, bar, 0.52 * (1.0 - t))
            if (
                spot is not None
                and 0.28 < u < 0.84
                and 0.25 < t < 0.74
                and (x * 7 + y * 5) % 9 == 0
            ):
                col = blend_rgb(col, spot, 0.65)
            # Subtle curved gill arc behind eye
            gill_u = 0.25 + 0.04 * math.sin(math.pi * t)
            if abs(u - gill_u) < 0.035 and 0.20 < t < 0.84:
                col = shift(back, -18)
            pixels[x, y] = shift(col, rng.randint(-4, 4))

    # Forked tail fin
    for x in range(int(x_tail_base), int(x_tail_end) + 1):
        tu = (x - x_tail_base) / max(1.0, x_tail_end - x_tail_base)
        spread = half_h * (0.25 + 0.65 * tu)
        notch = half_h * 0.42 * tu
        for y in range(round(cy - spread), round(cy + spread) + 1):
            if abs(y - cy) >= notch:
                pixels[x, y] = shift(fin, -8 if (y % 2) else 6)

    # Dorsal fin (single sweeping or perch two-part)
    dorsal_spans = ((0.30, 0.52), (0.56, 0.70)) if double_dorsal else ((0.34, 0.66),)
    for s0, s1 in dorsal_spans:
        x0 = round(x_head + s0 * (x_tail_base - x_head))
        x1 = round(x_head + s1 * (x_tail_base - x_head))
        for x in range(x0, x1 + 1):
            fu = (x - x0) / max(1.0, x1 - x0)
            body_top = round(
                cy
                - half_h
                * (
                    0.28
                    + 0.72
                    * math.sin(
                        math.pi * (((x - x_head) / (x_tail_base - x_head)) ** 0.72)
                    )
                )
            )
            fh = round(max(1.0, half_h * 0.58 * math.sin(math.pi * (0.2 + 0.8 * fu))))
            for y in range(body_top - fh, body_top + 1):
                pixels[x, y] = shift(fin, -8 if (x % 2 == 0) else 6)

    # Small ventral/pelvic fin
    vx0 = round(x_head + 0.56 * (x_tail_base - x_head))
    for dx in range(max(2, round(length * 0.12))):
        pixels[vx0 + dx, round(cy + half_h * 0.82)] = shift(fin, -6)
        if half_h >= 4.0:
            pixels[vx0 + dx, round(cy + half_h * 0.98)] = shift(fin, -12)

    # Crisp dark eye with tiny highlight
    ex = round(x_head + 0.16 * (x_tail_base - x_head))
    ey = round(cy - 0.18 * half_h)
    pixels[ex, ey] = (24, 24, 26)
    if half_h >= 4.0:
        pixels[ex + 1, ey] = (24, 24, 26)
        pixels[ex, ey - 1] = (224, 230, 228)

    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            if (x, y) in pixels:
                rows[y][x] = (*pixels[x, y], OPAQUE)
            elif any(
                (x + dx, y + dy) in pixels
                for dx, dy in ((0, 1), (0, -1), (1, 0), (-1, 0))
            ):
                rows[y][x] = (*FISH_OUTLINE, OPAQUE)
    return rows


def minnow_icon(rng: random.Random) -> Grid:
    """Paint a native 32x32 slender silver-grey minnow icon."""
    return _draw_fish_icon(
        rng,
        length=18,
        half_h=2.8,
        back=MINNOW_BACK,
        mid=MINNOW_MID,
        belly=MINNOW_BELLY,
        fin=MINNOW_FIN,
    )


def raw_fish_icon(rng: random.Random) -> Grid:
    """Paint a native 32x32 olive-silver river perch icon with vertical bars and split dorsal fin."""
    return _draw_fish_icon(
        rng,
        length=24,
        half_h=5.2,
        back=FISH_BACK_RAW,
        mid=FISH_MID_RAW,
        belly=FISH_BELLY_RAW,
        fin=FISH_FIN_RAW,
        bar=FISH_BAR_RAW,
        double_dorsal=True,
    )


def big_fish_icon(rng: random.Random) -> Grid:
    """Paint a native 32x32 heavy bronze-olive pike/carp icon with mottled flanks."""
    return _draw_fish_icon(
        rng,
        length=28,
        half_h=6.8,
        back=BIG_FISH_BACK,
        mid=BIG_FISH_MID,
        belly=BIG_FISH_BELLY,
        fin=BIG_FISH_FIN,
        spot=BIG_FISH_SPOT,
    )


MEAL_PALETTE: dict[str, RGB] = {
    # Carrot
    "O": (244, 152, 68),
    "g": (86, 132, 62),
    "G": (122, 168, 86),
    # Grain & grain seeds (warm amber wheat berries / pale buff mound)
    "w": (214, 164, 62),
    "Y": (246, 232, 184),
    # Terracotta bowl & meals
    "c": BOWL_MID,
    "C": BOWL_LIGHT,
    "a": BOWL_SHADE,
    "i": (82, 46, 28),
    # Stew (rich brown broth + bright carrot chunks + green herbs)
    "j": (114, 62, 34),
    "J": (146, 86, 48),
    # Soup (bright golden clear broth + grain + green)
    "p": (216, 178, 66),
    "P": (244, 216, 112),
    # Porridge (creamy ivory-oat + toasted specks)
    "q": (218, 202, 168),
    "Q": (242, 232, 204),
    # Compote (deep ruby-plum berry stew + pale gloss)
    "l": (132, 36, 62),
    "L": (184, 58, 86),
    "x": (84, 22, 44),
    "X": (226, 134, 154),
}

MEAL_ICONS: dict[str, Sprite] = {
    # Empty terracotta bowl: wide shallow curve with dark hollow interior.
    "bowl": (
        1,
        4,
        [
            "  CCccccccCC",
            " CaaiiiiiiaaC",
            "CaaaiiiiiiaaaC",
            "CCaaiiiiiiaaCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
    # Meal 1: hearty dark-brown vegetable stew with bright orange carrot chunks & herbs.
    "meal_stew": (
        1,
        3,
        [
            "     G  O",
            "  CCjjOjjjCC",
            " CjJOjgjJjOjC",
            "CJjjjjJOOjJjJC",
            "CCjOjJjjgjjjCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
    # Meal 2: bright golden clear soup with pale grain flecks & green herbs.
    "meal_soup": (
        1,
        3,
        [
            "      g",
            "  CCPPpppPCC",
            " CpPgpYYpPpC",
            "CPppOpPpYpgPPC",
            "CCpPpPpPppPpCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
    # Meal 3: creamy ivory-oat porridge with toasted golden grain speckles.
    "meal_porridge": (
        1,
        3,
        [
            "     QQQQ",
            "  CCQqwQQqCC",
            " CqQQqQqwQQqC",
            "CQqQqwQQQqQqQC",
            "CCqQQqqQqwqqCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
    # Meal 4: glossy deep ruby-plum fruit compote with berry pulp highlights.
    "meal_compote": (
        1,
        3,
        [
            "      X",
            "  CCllLllxCC",
            " ClLXLlxlLLlC",
            "CLllxLLlXllLLC",
            "CClLxLllLlxlCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
}


PANTRY_PALETTE: dict[str, RGB] = {
    # Soybean (warm olive-tan plump beans with dark hilum)
    "s": (184, 158, 86),
    # Pumpkin (rich ribbed harvest orange + woody stem)
    "k": (96, 74, 42),
    # Pumpkin seeds (wide flat cream-ivory ovals with cool buff border)
    "m": (222, 208, 176),
    "M": (248, 242, 222),
    "n": (166, 148, 116),
    # Sunflower seeds (elongated black teardrop with bright white vertical stripes)
    "w": (236, 238, 242),
    # Beet seeds (bumpy russet-brown gnarled clusters)
    "d": (92, 54, 34),
    # Potato & roasted potato
    "x": (116, 68, 34),
    "X": (166, 108, 54),
    "v": (74, 42, 24),
    # Corn, roasted corn & corn seeds
    "Y": (248, 218, 96),
    "c": (76, 46, 24),
    # Grain ears & dough & bread
    "f": (232, 224, 204),
    "F": (250, 246, 234),
    "j": (186, 174, 152),
    "D": (226, 202, 152),
    "i": (192, 166, 114),
    # Bread crust
    "R": (196, 134, 68),
    "1": (164, 98, 42),
    "2": (116, 64, 28),
    "3": (226, 174, 106),
    # Terracotta bowl / oil / oil-cake
    "4": BOWL_MID,
    "5": BOWL_LIGHT,
    "6": BOWL_SHADE,
    "7": (244, 204, 88),
    "8": (208, 154, 40),
    "9": (146, 106, 46),
    # Sugar (warm fine sparkling off-white) vs Salt (stark cool blue-white chunky crystals)
    "0": (240, 232, 212),
    "#": (236, 246, 255),
    "$": (190, 212, 228),
    "%": (148, 172, 192),
    # Meat (raw coral-crimson with ivory fat vs cured deep mahogany with salt frost)
    "^": (192, 68, 66),
    "&": (226, 112, 104),
    "*": (128, 36, 38),
    "+": (124, 44, 40),
    "-": (158, 72, 66),
    "=": (82, 26, 26),
    # Pickles (olive-emerald jarred slices)
    "~": (106, 146, 74),
    "`": (146, 184, 98),
    ":": (70, 102, 48),
    # Jam & cloth-tied crock
    ">": (142, 24, 52),
    "[": (196, 48, 74),
    "]": (88, 16, 34),
    "{": (246, 164, 176),
    "}": (222, 186, 128),
    # Flour burlap sack (warm brown woven cloth)
    "Q": (182, 138, 88),
    "W": (144, 102, 60),
    "U": (106, 72, 42),
    "V": (72, 46, 28),
    # Coarse sugar crystal blocks (crisp white with cool faceted shading)
    "E": (255, 255, 255),
    "H": (236, 242, 248),
    "I": (194, 210, 226),
    "J": (142, 164, 188),
}

PANTRY_ICONS: dict[str, Sprite] = {
    # Open small warm-brown burlap sack with cream-white flour mounded at the mouth.
    "flour": (
        3,
        2,
        [
            "   FFFF   ",
            "  FFffFj  ",
            " QFjffjWU ",
            " QQQWWQUU ",
            "  VUUUUV  ",
            " QWWQWWVU ",
            "QWWWWWWWVU",
            "QWWQWWWWVU",
            "QWWWWWWVVU",
            "UWWQWWWVVU",
            " UWWWWWVU ",
            "  UVVVVU  ",
        ],
    ),
    # Soft round pale wheat dough ball with gentle dimpled top.
    "dough": (
        2,
        4,
        [
            "   DDDDD",
            "  DDFFDDDi",
            " DDFDDDDDii",
            "DDDDDDDDDii",
            "DDDDDDDDiii",
            " iDDDDDiii",
            "  iiiiiii",
        ],
    ),
    # Rustic round crusty golden-brown bread boule with scored cross top.
    "bread": (
        1,
        3,
        [
            "   333333",
            "  3R31R3R1",
            " 3RRRR1RR1R",
            "3RRR3R1RRRR1",
            "3RRRRRRRRRR1",
            "1RRRRRRRRR12",
            "11RRRRRRR112",
            " 2111111122",
            "  22222222",
        ],
    ),
    # Terracotta bowl filled with bright glowing golden oil.
    "oil": (
        1,
        3,
        [
            "      7",
            "  5577788855",
            " 58777878885",
            "5887877888885",
            "5588888888855",
            " 444444444445",
            "  64444444456",
            "   66444466",
            "    666666",
        ],
    ),
    # Flat disc-shaped dark ochre-brown pressed oil-seed cake with fibrous edge.
    "oil_cake": (
        1,
        5,
        [
            "   9999999",
            " 99k9s9k99k9",
            "9k9s9k99k9s9k",
            "9999999999999",
            " k99k999k99k",
            "  kkkkkkkkk",
        ],
    ),
    # Two crisp isometric faceted white sugar blocks + loose crystal chunk (no rounded pile).
    "sugar": (
        2,
        2,
        [
            "  EEEEEEE   ",
            " EHHHHHHHJ  ",
            "EHHHHHHHHJ  ",
            "EEEEEEEEJJ  ",
            "EIIIIIIJJ   ",
            "EIIHIIJJEEE ",
            "EIIIIJJHHHHJ",
            "EIIIIJJEEEEJ",
            "EJJJJJIIIIJJ",
            " JJJJJIIHIJJ",
            "      IIJJJ ",
            "      JJJJ  ",
        ],
    ),
    # Low stark cool blue-white chunky faceted salt crystal heap.
    "salt": (
        2,
        5,
        [
            "   ##   #",
            "  #w##w#$#",
            " $#w#$#w##$",
            "#$#$###$#$#$",
            "%$%##$$#%$#%",
            " %%%%%%%%%%",
        ],
    ),
    # Fresh raw coral-crimson marbled cut with slim ivory fat ribbon.
    "raw_meat": (
        2,
        3,
        [
            "   FFFFF    ",
            "  F&&&&&*   ",
            " F&^^^F^^*  ",
            " F&^^^^^F^* ",
            " F^^^^F^^** ",
            "  *^^^^^**  ",
            "   ******   ",
            "    ====    ",
        ],
    ),
    # Dark cured mahogany salted meat heavily frosted with irregular salt specks.
    "salted_meat": (
        1,
        3,
        [
            "   #---#",
            "  -#---#-",
            " #-++#++-#=",
            "#-++w++#+-#=",
            "F-+==+++w+-=",
            "#+==w++==#=",
            " =++==+===",
            "  ==#====",
            "   =====",
        ],
    ),
    # Rounded glass/stoneware pickle crock showing overlapping brined cucumber rounds.
    "pickles": (
        2,
        2,
        [
            "  MMMMMMM",
            "  n#####n",
            "  n:~~~:n",
            " n:~`~`:~n",
            " n:`:`~:`n",
            " n:~`~`:~n",
            " n:`~`:`:n",
            " n:~`:`~:n",
            "  n:~~~:n",
            "  n:::::n",
            "   nnnnn",
        ],
    ),
    # Smoky charred russet roasted potato split open to show warm buttered gold flesh.
    "roasted_potato": (
        2,
        4,
        [
            "   XXXXXvx",
            "  XX303XXv",
            " XXX0Y0Xvv",
            "XXxX303Xvv",
            "XvxXXxxvvv",
            " vvvvvvvv",
            "  vvvvvv",
        ],
    ),
    # Blistered amber-brown roasted corn cob with slightly charred kernels.
    "roasted_corn": (
        1,
        1,
        [
            "       YXx",
            "      XvXYX",
            "     XYxXvX",
            "    YvXYXY",
            "   cXvXYvc",
            "  kckYXvXck",
            "  kkkcXckk",
            "  kkckkck",
            "   kkkkk",
            "    kkk",
        ],
    ),
    # Bowl of thick ruby-crimson glossy jam (distinct from plum-berry compote).
    "meal_jam": (
        1,
        3,
        [
            "      {",
            "  55>[{[[>55",
            " 5>[[{>>>[>5",
            "5[[>[[[{[[[>5",
            "55>]]>[[>>[55",
            " 444444444445",
            "  64444444456",
            "   66444466",
            "    666666",
        ],
    ),
    # Preserving crock topped with pleated ivory linen cloth & twine cord over ruby rim.
    "crock_jam": (
        3,
        1,
        [
            "   MMMMMM",
            "  MMmMMmMM",
            " mMMmMMmMMm",
            " m[[>{>[[m",
            "  kkkkkkkk",
            " 56dddddd65",
            " 4444444446",
            " 4455555546",
            " 4}}}}}}}}6",
            " 4444444446",
            "  64444446",
            "   664466",
            "    6666",
        ],
    ),
}


CROCK_PALETTE: dict[str, RGB] = {
    # Fired terracotta
    "t": BOWL_MID,
    "T": BOWL_LIGHT,
    "d": BOWL_SHADE,
    "s": (82, 46, 28),
    "c": (222, 186, 128),  # cream slip band
    # Crock meal fill (warm broth + carrot + herb).
    "m": (198, 160, 104),
    "M": (232, 200, 138),
    "o": (224, 106, 40),
    "h": (98, 128, 60),
    # Dried clay seal with thumb dimples.
    "a": (154, 158, 152),
    "A": (190, 196, 190),
    "e": (106, 110, 108),
}

CROCK_ICONS: dict[str, Sprite] = {
    # Empty preserving crock: plump terracotta jar, recessed lid-seat rim, cream slip band.
    "crock": (
        3,
        2,
        [
            "  dddddd  ",
            " dsTTTTsd ",
            " dssTTssd ",
            " dTddddTd ",
            "dttttttttd",
            "dttTTTTttd",
            "dccccccccd",
            "dttttttttd",
            " dttttttd ",
            "  dttttd  ",
            "   dddd   ",
        ],
    ),
    # Open crock with meal: mounded creamy stew, carrot chunks and herb peeking over rim.
    "crock_meal": (
        3,
        2,
        [
            "   MmoM   ",
            "  mMoMmM  ",
            " dTMhmMTd ",
            " dTmmmmTd ",
            "dTddTTddTd",
            "dttttttttd",
            "dccccccccd",
            "dttttttttd",
            " dttttttd ",
            "  dttttd  ",
            "   dddd   ",
        ],
    ),
    # Sealed crock: cool pale-clay domed seal covering top with three pressed dimples.
    "crock_sealed": (
        3,
        2,
        [
            "  AAAAAA  ",
            " AaAeAeAa ",
            "aAeAAAAeAa",
            " aAAAAAAa ",
            "dTaaaaaaTd",
            "dttttttttd",
            "dccccccccd",
            "dttttttttd",
            " dttttttd ",
            "  dttttd  ",
            "   dddd   ",
        ],
    ),
}


ROAST_PALETTE: dict[str, RGB] = {
    "r": (136, 58, 38),  # roasted meat mid
    "c": (76, 34, 24),  # roasted meat char
    "h": (192, 124, 72),  # roasted meat highlight
}

ROAST_ICONS: dict[str, Sprite] = {
    "roasted_meat": (
        2,
        3,
        [
            "   hhhrrr   ",
            "  hhrrrrrc  ",
            " hhrrrccrrc ",
            " hrrrrrcrrc ",
            " crrrrrrrcc ",
            "  ccrrcccc  ",
            "   cccccc   ",
        ],
    ),
}


EGG_MILK_PALETTE: dict[str, RGB] = {
    # Terracotta bowl, as in the icons of the meals.
    "c": BOWL_MID,
    "C": BOWL_LIGHT,
    "a": BOWL_SHADE,
    # Eggshell & roasted egg.
    "e": EGG_CREAM,
    "E": (246, 242, 232),
    "s": EGG_SHADE,
    "p": EGG_SPECK,
    "t": (182, 134, 82),  # toasted egg mid
    "T": (132, 86, 48),  # toasted egg char
    # Fresh creamy milk.
    "m": MILK_MID,
    "M": MILK_HI,
    "n": MILK_SHADE,
}

EGG_MILK_ICONS: dict[str, Sprite] = {
    # Smooth speckled off-white bird egg.
    "egg": (
        4,
        2,
        [
            "  EEe   ",
            " Eeees  ",
            "Eepees  ",
            "Eeeeess ",
            "Eeeepes ",
            "eeeeses ",
            "eseeess ",
            " seses  ",
            "  sss   ",
        ],
    ),
    # Fire-roasted egg with warm toasted brown mottling and pale underside.
    "roasted_egg": (
        4,
        2,
        [
            "  tEe   ",
            " tTeet  ",
            "eTttTts ",
            "etTttTs ",
            "sttttTs ",
            "stTTtts ",
            "ssTttss ",
            " sTtts  ",
            "  sss   ",
        ],
    ),
    # The bowl of the meal icons, filled to the brim with creamy milk.
    "milk_bowl": (
        1,
        3,
        [
            "   MMMMMMMM   ",
            "  CMmMMmMmmC  ",
            " CmmMMMMmmmnC ",
            "CaaMMmmmMmnnaC",
            "CCaannnnnnnaCC",
            " cccccccccccC ",
            "  accccccccCa ",
            "   aacccccaa  ",
            "    aaaaaaa   ",
        ],
    ),
}


HONEY_FISH_PALETTE: dict[str, RGB] = {
    # Honeycomb & golden honey.
    "h": HONEY_MID,
    "H": HONEY_LIGHT,
    "G": HONEY_GLINT,
    "d": HONEY_DARK,
    "c": COMB_CELL_DARK,
    # Pale yellow beeswax cake.
    "w": WAX_MID,
    "W": WAX_LIGHT,
    "v": WAX_DARK,
    # Wooden dipper & green leaf accent for honey dollop icon.
    "l": (84, 128, 56),
    "L": (124, 168, 76),
    "k": (58, 90, 40),
    # River fish (raw silver-olive).
    "f": FISH_MID_RAW,
    "F": (182, 194, 182),
    "b": FISH_BACK_RAW,
    "a": FISH_BELLY_RAW,
    # Roasted fish (browned with dark grill marks).
    "r": FISH_MID_ROAST,
    "R": FISH_LIGHT_ROAST,
    "q": FISH_DARK_ROAST,
    # Salted fish (dry split pale with crisp salt crystals).
    "s": FISH_FLESH_SALT,
    "S": (232, 224, 206),
    "t": FISH_DRY_SALT,
    "*": SALT_CRYSTAL,
    # Fishing rod (bent stick, flax cord, bone hook).
    "e": (32, 28, 24),
}

HONEY_FISH_ICONS: dict[str, Sprite] = {
    # Chunk of golden hexagonal honeycomb with dark hollow cells.
    "honeycomb": (
        2,
        3,
        [
            "   WWHHWW",
            "  WchHhcHW",
            " WhcHhcHhcW",
            " WcHhGcHcHW",
            " wHhHcHhHcw",
            " wchHhHcHdw",
            "  vHcdHcHv",
            "   vddddv",
        ],
    ),
    # Smooth glistening rounded golden honey dollop resting on a forest green leaf.
    "honey": (
        2,
        2,
        [
            "    HHh",
            "   HGHhh",
            "  HHhHHhd",
            "  hHHHHhd",
            "  dhhhddd",
            " kLLLLLLlk",
            "kLLlLLlLLlk",
            " kllLLlllk",
            "  kkllkkk",
            "    kkk",
        ],
    ),
    # Browned roasted river fish with dark char grill marks across its flank.
    "roasted_fish": (
        1,
        4,
        [
            "       qq",
            "     qqrrqq  q",
            "   qqRrqrRrqqq",
            "  qerRrqrRrRqq",
            " qrRrqrqrqrRrq",
            "  RrrqRrRrrqqq",
            "   RRRRqqRR  q",
            "     qqqq",
        ],
    ),
    # Split dried pale salted fish dusted with crisp blue-white salt crystals.
    "salted_fish": (
        1,
        4,
        [
            "       tt",
            "     ttSS*t  t",
            "   tSS*SS*SStt",
            "  teS*SSS*Sstt",
            " tSSs*SsS*sstt",
            "  sS*ssSS*s*tt",
            "   s*ssSSss  t",
            "     tttt",
        ],
    ),
}


ROT_ICON_SPRITES: dict[str, Sprite] = {
    "rot": (
        2,
        3,
        [
            "      gg",
            "   g  mg  l",
            "    mbbmg",
            "  mmlggbbb",
            " mbglgmbwwb",
            " gmggmbbbmm",
            "mbbbwmmlgggb",
            "bbmmmggggmbb",
            " bbbggmbbbb",
            "   bbbbb",
        ],
    ),
}


def rot(rng: random.Random) -> Grid:
    """Generate a sagging brownish-green decaying lump with olive and mold flecks.

    Up faces map to pixel rows 8..22 and side faces map to rows 24..32 so the top
    carries organic mold blotches while the sides ooze darker damp brown towards y=0.
    """
    brown = (94, 58, 34)
    olive = (96, 88, 40)
    moss = (68, 108, 44)
    spore = (142, 180, 67)
    field = soft_field(rng, coarse_amp=14, fine_amp=7)
    mold_field = soft_field(rng, coarse_amp=16, fine_amp=8)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            m = mold_field[y][x]
            if y < 24:
                if m > 11:
                    base = moss
                elif m > 2:
                    base = olive
                else:
                    base = brown
                col = shift(base, field[y][x] // 2 + rng.randint(-6, 6))
                # Scattered chartreuse mold flecks matching rot.png.
                if rng.random() < 0.05:
                    col = shift(spore, rng.randint(-8, 8))
            else:
                # Damp sagging sides darken towards the ground edge (rows 30..31).
                drip = moss if (m > 10 and y < 28) else (olive if m > 2 else brown)
                ground = -24 if y == 31 else (-14 if y == 30 else 0)
                col = shift(drip, field[y][x] // 2 + ground + rng.randint(-6, 6))
            paint_pixel(rows, x, y, col)
    return rows


def build(out: Output) -> None:
    """Collect the food."""
    out.paint(
        f"{TEXTURES}/item3d",
        "process_item3d",
        {
            "dough_surface": dough_surface,
            "bread_crust": bread_crust,
            "bread_top": bread_top,
            "oil_cake": oil_cake,
            "sugar_pile": sugar_pile,
            "salt_pile": salt_pile,
            "raw_meat": raw_meat,
            "salted_meat": salted_meat,
        },
    )
    out.paint(
        f"{TEXTURES}/item3d",
        "hunting_item3d",
        {
            "roasted_meat": roasted_meat,
        },
    )
    out.paint(
        f"{TEXTURES}/item3d",
        "husbandry_item3d",
        {
            "roasted_egg": roasted_egg,
            "milk": milk,
        },
    )
    out.paint(
        f"{TEXTURES}/item3d",
        "ecology_item3d",
        {
            "honeycomb": honeycomb,
            "honey": honey,
            "fish_raw_side": fish_raw_side,
            "fish_raw_head": fish_raw_head,
            "fish_raw_fin": fish_raw_fin,
            "minnow_body": minnow_body,
            "minnow_head": minnow_head,
            "minnow_fin": minnow_fin,
            "big_fish_body": big_fish_body,
            "big_fish_head": big_fish_head,
            "big_fish_fin": big_fish_fin,
            "fish_roasted_side": fish_roasted_side,
            "fish_salted_side": fish_salted_side,
        },
    )
    out.paint(
        f"{TEXTURES}/item",
        "fish_icons32",
        {
            "minnow": minnow_icon,
            "raw_fish": raw_fish_icon,
            "big_fish": big_fish_icon,
        },
    )
    out.icons(MEAL_ICONS, MEAL_PALETTE)
    out.icons(PANTRY_ICONS, PANTRY_PALETTE)
    out.icons(CROCK_ICONS, CROCK_PALETTE)
    out.icons(ROAST_ICONS, ROAST_PALETTE)
    out.icons(EGG_MILK_ICONS, EGG_MILK_PALETTE)
    out.icons(HONEY_FISH_ICONS, HONEY_FISH_PALETTE)
    out.paint(f"{TEXTURES}/item3d", "item3d", {"rot": rot})
    out.icons(ROT_ICON_SPRITES, ITEM_PALETTE)
