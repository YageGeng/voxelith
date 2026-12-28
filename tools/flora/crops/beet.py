"""Paint and assemble sugar beets, planted and wild."""

from __future__ import annotations

import math
import random

import numpy as np
from canvas import (
    RGB,
    blank_canvas,
    blend_rgb,
    clear_border,
    draw_line,
    paint_pixel,
    shift,
)
from common import Card, Output
from flora.pack import upright

from .parts import collect_crop, fruit_volume, oval_leaf, radial_bush

# Beet: glossy deep emerald leaves with vivid crimson-burgundy stems/veins + pale root crown.
BEET_LEAF_DARK: RGB = (42, 82, 42)
BEET_LEAF_MID: RGB = (68, 118, 58)
BEET_LEAF_LIT: RGB = (98, 150, 76)
BEET_LEAF_RIPE_LIT: RGB = (158, 156, 72)
BEET_STEM_DARK: RGB = (116, 26, 52)
BEET_STEM_MID: RGB = (164, 42, 74)
BEET_STEM_LIT: RGB = (204, 74, 102)
BEET_ROOT_DARK: RGB = (176, 148, 134)
BEET_ROOT_MID: RGB = (218, 198, 180)
BEET_ROOT_LIT: RGB = (242, 232, 214)
BEET_ROOT_BLUSH: RGB = (196, 128, 136)


def leaf_blade(
    c: np.ndarray,
    bx: float,
    y_top: int,
    rx: float,
    ripe: bool,
    cols: tuple[int, int],
    rng: random.Random,
) -> None:
    """Draw one broad glossy beet leaf with unmistakable crimson-burgundy petiole & veins."""
    mid_y = (y_top + 20) * 0.5
    ry = max(4.0, (22.0 - y_top) * 0.52)
    for y in range(y_top, 32):
        if y >= 21:
            paint_pixel(c, bx, y, BEET_STEM_MID, cols)
            paint_pixel(c, bx - 0.8, y, BEET_STEM_DARK, cols)
            if y >= 24:
                paint_pixel(c, bx + 0.8, y, BEET_STEM_LIT, cols)
        else:
            dy = (y - mid_y) / ry
            w = (
                rx
                * math.sqrt(max(0.0, 1.0 - dy * dy))
                * (1.0 + 0.12 * math.sin(y * 1.1))
            )
            for dx in range(-math.ceil(w) - 1, math.ceil(w) + 2):
                if abs(dx) > w:
                    continue
                dist_norm = abs(dx) / max(0.6, w)
                is_midrib = abs(dx) <= 0.7
                is_side_vein = (y % 4 == 0) and abs(dx) < w * 0.72 and abs(dx) > 1.0
                if is_midrib:
                    col = BEET_STEM_LIT if y < 14 else BEET_STEM_MID
                elif is_side_vein:
                    col = blend_rgb(BEET_STEM_MID, BEET_LEAF_DARK, 0.35)
                elif ripe and dist_norm > 0.72:
                    col = BEET_LEAF_RIPE_LIT
                elif dy < -0.25 or dx < -w * 0.35:
                    col = BEET_LEAF_LIT
                elif dist_norm > 0.78:
                    col = BEET_LEAF_DARK
                else:
                    col = BEET_LEAF_MID
                paint_pixel(c, bx + dx, y, shift(col, rng.randint(-4, 4)), cols)


def paint_leaves(stage: int, rng: random.Random) -> np.ndarray:
    """Paint twin beet leaves with glowing red stalks (stage 1-2 sprouts, 3-5 full, 6 ripe)."""
    c = blank_canvas()
    ripe = stage == 6
    if stage == 1:
        for bx, cols in ((7.5, (1, 15)), (23.5, (17, 31))):
            draw_line(c, (bx, 31.0), (bx, 23.0), BEET_STEM_MID, columns=cols)
            oval_leaf(
                c,
                bx - 2.2,
                22.0,
                2.0,
                2.6,
                -0.45,
                BEET_LEAF_DARK,
                BEET_LEAF_MID,
                BEET_LEAF_LIT,
                BEET_STEM_LIT,
                cols,
            )
            oval_leaf(
                c,
                bx + 2.2,
                22.0,
                2.0,
                2.6,
                0.45,
                BEET_LEAF_DARK,
                BEET_LEAF_MID,
                BEET_LEAF_LIT,
                BEET_STEM_LIT,
                cols,
            )
    elif stage == 2:
        leaf_blade(c, 7.5, 13, 3.8, False, (1, 15), rng)
        leaf_blade(c, 23.5, 15, 3.4, False, (17, 31), rng)
    else:
        leaf_blade(c, 7.5, 3, 5.4, ripe, (1, 15), rng)
        leaf_blade(c, 23.5, 5, 4.9, ripe, (17, 31), rng)
    clear_border(c)
    return c


def paint_root_side(rng: random.Random) -> np.ndarray:
    """Paint plump pale cream-rosy beet root shoulder panel with soft earthy texture."""
    c = blank_canvas()
    for y in range(6, 32):
        v = (y - 6) / 25.0
        half_w = 14.8 * (0.76 + 0.26 * math.sin(v * math.pi * 0.9))
        for x in range(32):
            if abs(x - 15.5) > half_w:
                continue
            col = blend_rgb(BEET_ROOT_LIT, BEET_ROOT_DARK, v * 0.78)
            if y < 14:
                col = blend_rgb(col, BEET_ROOT_BLUSH, (14 - y) / 16.0)
            if rng.random() < 0.08:
                col = shift(col, -8)
            paint_pixel(c, x, y, shift(col, rng.randint(-4, 4)))
    return c


def paint_root_top(rng: random.Random) -> np.ndarray:
    """Paint pale creamy-beige beet crown top with tiny crimson stem scars."""
    c = blank_canvas()
    for y in range(32):
        for x in range(32):
            r = math.hypot(x - 15.5, y - 15.5)
            if r > 14.5:
                continue
            if r < 4.5:
                col = BEET_STEM_MID if r < 2.2 else BEET_ROOT_BLUSH
            else:
                col = blend_rgb(BEET_ROOT_LIT, BEET_ROOT_MID, r / 15.0)
            paint_pixel(c, x, y, shift(col, rng.randint(-4, 4)))
    return c


def model(stage: int, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build crimson-stemmed broad-leaf beet rosette; stage 6 exposes big pale 3D root crown."""
    rng = random.Random(f"process:model:beet:{stage}:{variant}")
    if stage in (1, 2):
        return {"leaf": f"plant/crop_beet_{stage}"}, radial_bush(
            "leaf",
            4 if stage == 1 else 6,
            6.2,
            3.6 if stage == 1 else 5.6,
            16 if stage == 1 else 10,
            rng,
            radii=(0.4, 1.4),
            pitch_range=(28, 48),
        )
    if stage in (3, 4, 5):
        return {"leaf": "plant/crop_beet_leaf"}, radial_bush(
            "leaf",
            {3: 8, 4: 10, 5: 12}[stage],
            6.8,
            {3: 7.4, 4: 9.0, 5: 10.2}[stage],
            2,
            rng,
            radii=(0.4, 1.8),
            pitch_range=(26, 54),
        )
    # Stage 6: 10 parted leaves + 6-card big pale cream-rosy root crown!
    tex = {
        "leaf": "plant/crop_beet_6",
        "r_side": "plant/crop_beet_root_side",
        "r_top": "plant/crop_beet_root_top",
    }
    ox, oz = rng.uniform(-1.0, 1.0), rng.uniform(-1.0, 1.0)
    cards = fruit_volume(
        "r_side",
        "r_top",
        None,
        8.0 + ox,
        8.0 + oz,
        radius=2.25,
        height=2.8,
        sides=5,
        top_size=4.6,
    )
    for fc in cards[:5]:
        fc["rotate"][0] = -14.0
    yaw0 = rng.uniform(0, 360)
    slots = ((1, 2, 15, 32), (17, 2, 31, 32))
    for k in range(10):
        yaw = yaw0 + k * 36.0 + rng.uniform(-24, 24)
        rad = math.radians(yaw)
        dist = rng.uniform(1.3, 2.7)
        cards.append(
            upright(
                "leaf",
                8.0 + ox + math.sin(rad) * dist,
                8.0 + oz + math.cos(rad) * dist,
                rng.uniform(5.8, 7.6),
                rng.uniform(8.0, 10.6),
                slots[k % 2],
                (rng.uniform(38, 72), yaw, rng.uniform(-8, 8)),
                y=0.0,
                shade=(0.82, 1.0),
            )
        )
    return tex, cards


def wild_model(mature: bool, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build unruly red-stalked wild beet tuft with pale root shoulder when mature."""
    rng = random.Random(f"process:model:wild:beet:{mature}:{variant}")
    if not mature:
        return {"leaf": "plant/crop_beet_leaf"}, radial_bush(
            "leaf", 5, 6.2, 7.2, 4, rng, radii=(0.6, 1.8), pitch_range=(28, 52)
        )
    tex = {
        "leaf": "plant/crop_beet_6",
        "r_side": "plant/crop_beet_root_side",
        "r_top": "plant/crop_beet_root_top",
    }
    cards = fruit_volume(
        "r_side",
        "r_top",
        None,
        8.0,
        8.0,
        radius=1.65,
        height=2.2,
        sides=5,
        top_size=3.1,
    )
    for fc in cards[:5]:
        fc["rotate"][0] = -14.0
    cards.extend(
        radial_bush(
            "leaf", 8, 6.2, 13.8, 2, rng, radii=(1.0, 2.6), pitch_range=(22, 54)
        )
    )
    return tex, cards


def build(out: Output) -> None:
    """Collect the sugar beet."""
    collect_crop(
        out,
        "process",
        "beet",
        {
            "crop_beet_1": lambda rng: paint_leaves(1, rng),
            "crop_beet_2": lambda rng: paint_leaves(2, rng),
            "crop_beet_leaf": lambda rng: paint_leaves(4, rng),
            "crop_beet_6": lambda rng: paint_leaves(6, rng),
            "crop_beet_root_side": paint_root_side,
            "crop_beet_root_top": paint_root_top,
        },
        model,
        wild_model,
    )
