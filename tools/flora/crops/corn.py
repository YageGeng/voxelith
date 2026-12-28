"""Paint and assemble corn, planted and wild."""

from __future__ import annotations

import math
import random

import numpy as np
from canvas import RGB, blank_canvas, clear_border, draw_line, paint_pixel, shift
from common import Card, Output
from flora.pack import make_card, upright

from .parts import CROP_SHADE, collect_crop

# Corn: arching strap leaves, feathery tan tassel, green husk -> peeled golden cob.
CORN_LEAF_DARK: RGB = (50, 88, 36)
CORN_LEAF_MID: RGB = (82, 128, 54)
CORN_LEAF_LIT: RGB = (116, 162, 74)
CORN_DRY_DARK: RGB = (126, 98, 50)
CORN_DRY_MID: RGB = (168, 138, 74)
CORN_DRY_LIT: RGB = (202, 172, 102)
CORN_TASSEL_DARK: RGB = (148, 112, 52)
CORN_TASSEL_LIT: RGB = (212, 174, 92)
CORN_COB_DARK: RGB = (182, 124, 28)
CORN_COB_MID: RGB = (228, 182, 52)
CORN_COB_LIT: RGB = (250, 224, 98)


def paint_stalk(dry: bool, rng: random.Random) -> np.ndarray:
    """Paint sturdy jointed bamboo-like corn stalk with darker horizontal nodes."""
    c = blank_canvas()
    pal = (
        (CORN_DRY_DARK, CORN_DRY_MID, CORN_DRY_LIT)
        if dry
        else (CORN_LEAF_DARK, CORN_LEAF_MID, CORN_LEAF_LIT)
    )
    for y in range(1, 32):
        node = y in (8, 16, 24)
        for x in range(13, 19):
            col = (
                shift(pal[0], -14)
                if node
                else pal[0]
                if x == 13
                else pal[2]
                if x >= 17
                else pal[1]
            )
            paint_pixel(c, x, y, shift(col, rng.randint(-3, 3)))
    return c


def paint_leaf(dry: bool, rng: random.Random) -> np.ndarray:
    """Paint a long graceful arching drooping maize strap leaf curving from stalk outward."""
    c = blank_canvas()
    pal = (
        (CORN_DRY_DARK, CORN_DRY_MID, CORN_DRY_LIT)
        if dry
        else (CORN_LEAF_DARK, CORN_LEAF_MID, CORN_LEAF_LIT)
    )
    midrib = shift(pal[2], 18)
    for i in range(60):
        t = i / 59.0
        # Sweep smoothly out from stalk base (x=2, y=24), arch high (y=6), droop low (x=30, y=25).
        cx = 1.5 + 29.0 * t
        cy = 24.0 - 22.0 * math.sin(t * math.pi * 0.88) + 12.0 * (t**2.2)
        half_h = 3.0 * math.sin(math.pi * (t**0.72)) + 0.45
        for dy in range(-math.ceil(half_h), math.ceil(half_h) + 1):
            if abs(dy) > half_h:
                continue
            col = (
                midrib
                if dy == 0 and t < 0.78
                else pal[2]
                if dy < 0
                else pal[0]
                if dy > half_h * 0.4
                else pal[1]
            )
            paint_pixel(c, cx, cy + dy, shift(col, rng.randint(-4, 4)))
    clear_border(c)
    return c


def paint_tassel(dry: bool, rng: random.Random) -> np.ndarray:
    """Paint feathery branching golden-tan corn tassel rising from stalk apex."""
    c = blank_canvas()
    d_col = shift(CORN_TASSEL_DARK, -8) if dry else CORN_TASSEL_DARK
    l_col = shift(CORN_TASSEL_LIT, 10) if dry else CORN_TASSEL_LIT
    draw_line(c, (15.5, 31.0), (15.5, 4.0), d_col, radius=0.4)
    for side in (-1, 1):
        for by, span, rise in ((23, 8.5, 9), (17, 7.0, 10), (12, 4.5, 7)):
            prev = (15.5, float(by))
            for k in range(1, 7):
                t = k / 6.0
                nx = 15.5 + side * span * t
                ny = by - rise * t + 2.5 * (t**2.1)
                draw_line(c, prev, (nx, ny), l_col if k % 2 == 0 else d_col)
                if k % 2 == 1:
                    paint_pixel(c, nx, ny - 1, l_col)
                prev = (nx, ny)
    clear_border(c)
    return c


def paint_ear(ripe: bool, rng: random.Random) -> np.ndarray:
    """Paint husked corn ear: plump green husk (stage 5) or peeled golden cob (stage 6)."""
    c = blank_canvas()
    cx = 15.5
    for y in range(4, 32):
        t = (31 - y) / 27.0
        hw = 5.4 * (math.sin(t * math.pi * 0.92) ** 0.65)
        for x in range(32):
            if abs(x - cx) > hw:
                continue
            if ripe and t > 0.34:
                # Upper two-thirds exposed bright golden kernel rows!
                kx, ky = x % 2, y % 2
                col = (
                    CORN_COB_DARK
                    if (kx == 0 and ky == 0)
                    else CORN_COB_LIT
                    if (kx == 1 and ky == 1)
                    else CORN_COB_MID
                )
            elif ripe:
                # Dry peeled tan-parchment husk clutching the base.
                col = (
                    CORN_DRY_DARK
                    if abs(x - cx) > hw * 0.7
                    else CORN_DRY_LIT
                    if x < cx
                    else CORN_DRY_MID
                )
            else:
                # Tight bright green husk rib lines.
                rib = 10 if (x % 3 == 1) else -10 if (x % 3 == 0) else 0
                col = shift(CORN_LEAF_LIT if x < cx else CORN_LEAF_MID, rib)
            paint_pixel(c, x, y, shift(col, rng.randint(-4, 4)))
    if ripe:
        # Two flared dry husk wings peeling outward to make the golden ear pop from afar!
        draw_line(c, (cx - 4.0, 22.0), (cx - 9.0, 14.0), CORN_DRY_MID, radius=0.8)
        draw_line(c, (cx + 4.0, 22.0), (cx + 8.5, 13.0), CORN_DRY_DARK, radius=0.8)
    else:
        # Soft silky brownish tassel threads poking from the green ear tip.
        draw_line(c, (cx - 1.0, 5.0), (cx - 3.0, 1.5), CORN_TASSEL_DARK)
        draw_line(c, (cx + 1.0, 5.0), (cx + 3.0, 2.0), CORN_TASSEL_LIT)
    clear_border(c)
    return c


def model(stage: int, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build tall arching maize stalk (4 -> 24); 4 tassel, 5 green ear, 6 dry tan + gold cob."""
    rng = random.Random(f"process:model:corn:{stage}:{variant}")
    dry = stage == 6
    h = {1: 4.8, 2: 10.4, 3: 16.0, 4: 20.2, 5: 23.2, 6: 24.0}[stage] + rng.uniform(
        -1.0, 1.2
    )
    cx, cz = 8.0 + rng.uniform(-1.5, 1.5), 8.0 + rng.uniform(-1.5, 1.5)
    tex: dict[str, str] = {
        "stalk": "plant/crop_corn_stalk_dry" if dry else "plant/crop_corn_stalk",
        "leaf": "plant/crop_corn_leaf_dry" if dry else "plant/crop_corn_leaf",
    }
    cards: list[Card] = []
    if stage == 1:
        for k in range(4):
            yaw = k * 90.0 + rng.uniform(-24, 24)
            cards.append(
                make_card(
                    "leaf",
                    (cx, 0.0, cz),
                    (cx + 5.2, 4.6, cz),
                    (1, 2, 31, 32),
                    (cx, 0.0, cz),
                    (rng.uniform(-6, 8), yaw, 0.0),
                    shade=(0.80, 1.0),
                    tint=False,
                )
            )
        return tex, cards
    for k in range(2):
        yaw = k * 110.0 + rng.uniform(-12, 12)
        cards.append(
            upright(
                "stalk",
                cx + math.sin(math.radians(yaw)) * 0.18,
                cz + math.cos(math.radians(yaw)) * 0.18,
                1.75,
                h,
                (12, 1, 20, 32),
                (rng.uniform(-1.5, 1.5), yaw, 0.0),
                shade=(0.76, 1.0),
            )
        )
    leaf_n = {2: 4, 3: 6, 4: 7, 5: 7, 6: 7}[stage]
    for k in range(leaf_n):
        ly = h * (0.14 + 0.68 * k / max(1, leaf_n))
        yaw = k * 137.5 + rng.uniform(-26, 26)
        lw = rng.uniform(7.8, 11.2) * (0.68 if stage == 2 else 1.0)
        lh = rng.uniform(5.0, 7.2) * (0.72 if stage == 2 else 1.0)
        cards.append(
            make_card(
                "leaf",
                (cx, ly - lh * 0.55, cz),
                (cx + lw, ly + lh * 0.45, cz),
                (1, 2, 31, 32),
                (cx, ly, cz),
                (
                    rng.uniform(-8, 10),
                    yaw,
                    rng.uniform(-12, 4) if not dry else rng.uniform(-26, -8),
                ),
                shade=(0.76, 1.0),
                tint=False,
            )
        )
    if stage >= 4:
        tex["tassel"] = (
            "plant/crop_corn_tassel_dry" if dry else "plant/crop_corn_tassel"
        )
        for k in range(2):
            cards.append(
                upright(
                    "tassel",
                    cx,
                    cz,
                    5.6,
                    6.4,
                    (4, 2, 28, 32),
                    (rng.uniform(-6, 6), k * 85.0 + rng.uniform(-18, 18), 0.0),
                    y=h - 2.0,
                    shade=(0.86, 1.0),
                )
            )
    if stage >= 5:
        tex["ear"] = "plant/crop_corn_ear_ripe" if dry else "plant/crop_corn_ear_green"
        for k in range(2):
            yaw = k * 165.0 + rng.uniform(-35, 35)
            rad = math.radians(yaw)
            ey = h * (0.38 + 0.14 * k)
            cards.append(
                upright(
                    "ear",
                    cx + math.sin(rad) * 0.45,
                    cz + math.cos(rad) * 0.45,
                    4.4 if dry else 3.4,
                    6.4,
                    (4, 2, 28, 32),
                    (rng.uniform(22, 34), yaw, 0.0),
                    y=ey,
                    shade=(0.82, 1.0),
                )
            )
    return tex, cards


def wild_model(mature: bool, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build tall lean wild corn/teosinte stalk leaning messily in meadow grass."""
    rng = random.Random(f"process:model:wild:corn:{mature}:{variant}")
    h = (24.5 if mature else 13.5) + rng.uniform(-1.5, 1.5)
    cx, cz = 8.0 + rng.uniform(-1.6, 1.6), 8.0 + rng.uniform(-1.6, 1.6)
    tex: dict[str, str] = {
        "stalk": "plant/crop_corn_stalk_dry" if mature else "plant/crop_corn_stalk",
        "leaf": "plant/crop_corn_leaf_dry" if mature else "plant/crop_corn_leaf",
    }
    cards: list[Card] = [
        upright(
            "stalk",
            cx,
            cz,
            1.5,
            h,
            (12, 1, 20, 32),
            (rng.uniform(-4, 6), 20.0, 0.0),
            shade=CROP_SHADE,
        )
    ]
    for k in range(5 if mature else 4):
        ly = h * (0.18 + 0.60 * k / 4.0)
        cards.append(
            make_card(
                "leaf",
                (cx, ly - 3.0, cz),
                (cx + rng.uniform(7.0, 9.6), ly + 2.8, cz),
                (1, 2, 31, 32),
                (cx, ly, cz),
                (
                    rng.uniform(-8, 10),
                    k * 128.0 + rng.uniform(-25, 25),
                    -14.0 if mature else -4.0,
                ),
                shade=(0.78, 1.0),
                tint=False,
            )
        )
    if mature:
        tex["tassel"] = "plant/crop_corn_tassel_dry"
        tex["ear"] = "plant/crop_corn_ear_ripe"
        cards.append(
            upright(
                "tassel",
                cx,
                cz,
                5.2,
                5.8,
                (4, 2, 28, 32),
                (0, 35, 0),
                y=h - 1.2,
                shade=CROP_SHADE,
            )
        )
        cards.append(
            upright(
                "ear",
                cx + 0.8,
                cz,
                4.0,
                5.8,
                (4, 2, 28, 32),
                (28, 90, 0),
                y=h * 0.45,
                shade=CROP_SHADE,
            )
        )
    return tex, cards


def build(out: Output) -> None:
    """Collect the corn."""
    collect_crop(
        out,
        "process",
        "corn",
        {
            "crop_corn_stalk": lambda rng: paint_stalk(False, rng),
            "crop_corn_stalk_dry": lambda rng: paint_stalk(True, rng),
            "crop_corn_leaf": lambda rng: paint_leaf(False, rng),
            "crop_corn_leaf_dry": lambda rng: paint_leaf(True, rng),
            "crop_corn_tassel": lambda rng: paint_tassel(False, rng),
            "crop_corn_tassel_dry": lambda rng: paint_tassel(True, rng),
            "crop_corn_ear_green": lambda rng: paint_ear(False, rng),
            "crop_corn_ear_ripe": lambda rng: paint_ear(True, rng),
        },
        model,
        wild_model,
    )
