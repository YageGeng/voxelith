"""Paint and assemble sunflowers, planted and wild."""

from __future__ import annotations

import math
import random

import numpy as np
from canvas import RGB, blank_canvas, clear_border, draw_line, paint_pixel, shift
from common import Card, Output
from flora.pack import make_card, upright

from .parts import CROP_SHADE, broad_leaf, collect_crop

# Sunflower: rough green stem & heart leaves, bright sunny gold petals, dark seed head.
SUN_STEM_DARK: RGB = (58, 92, 40)
SUN_STEM_MID: RGB = (86, 126, 56)
SUN_STEM_LIT: RGB = (118, 158, 76)
SUN_DRY_DARK: RGB = (104, 96, 46)
SUN_DRY_MID: RGB = (140, 126, 58)
SUN_DRY_LIT: RGB = (172, 152, 72)
SUN_PETAL_DARK: RGB = (208, 148, 22)
SUN_PETAL_MID: RGB = (244, 198, 42)
SUN_PETAL_LIT: RGB = (255, 232, 96)
SUN_PETAL_DRY_DARK: RGB = (122, 82, 34)
SUN_PETAL_DRY_MID: RGB = (162, 114, 48)
SUN_PETAL_DRY_LIT: RGB = (188, 138, 64)
SUN_DISC_YOUNG: RGB = (88, 56, 30)
SUN_DISC_RIPE: RGB = (36, 32, 30)
SUN_SEED_GLINT: RGB = (74, 68, 62)


def paint_stalk(dry: bool, rng: random.Random) -> np.ndarray:
    """Paint a sturdy slightly ridged sunflower stalk strip (used in 3-card round stalk)."""
    c = blank_canvas()
    pal = (
        (SUN_DRY_DARK, SUN_DRY_MID, SUN_DRY_LIT)
        if dry
        else (SUN_STEM_DARK, SUN_STEM_MID, SUN_STEM_LIT)
    )
    for y in range(2, 32):
        t = (31 - y) / 29.0
        base_w = 2.6 if t < 0.25 else 2.0 if t < 0.8 else 1.5
        for x in range(12, 21):
            if abs(x - 15.5) > base_w:
                continue
            col = pal[0] if x < 15 else pal[2] if x > 16 else pal[1]
            if y % 6 == 0:
                col = shift(col, -10)
            paint_pixel(c, x, y, shift(col, rng.randint(-4, 4)))
    clear_border(c)
    return c


def paint_leaves(dry: bool, rng: random.Random) -> np.ndarray:
    """Paint rough broad heart-shaped sunflower leaves projecting off sturdy petioles."""
    c = blank_canvas()
    pal = (
        (SUN_DRY_DARK, SUN_DRY_MID, SUN_DRY_LIT)
        if dry
        else (SUN_STEM_DARK, SUN_STEM_MID, SUN_STEM_LIT)
    )
    vein = shift(pal[2], 14)
    for bx, cols in ((7.5, (1, 15)), (23.5, (17, 31))):
        draw_line(
            c,
            (bx, 31.0),
            (bx + rng.uniform(-0.8, 0.8), 16.0),
            pal[0],
            columns=cols,
            radius=0.45,
        )
        broad_leaf(c, bx, 13.5, 5.8, 7.2, pal, vein, cols)
    clear_border(c)
    return c


def paint_head(mode: str, rng: random.Random) -> np.ndarray:
    """Paint sunflower head card ('bloom', 'disc_ripe', 'calyx', 'bud', 'dry_head')."""
    c = blank_canvas()
    cx, cy = 15.5, 15.5
    if mode == "calyx":
        for y in range(32):
            for x in range(32):
                dx, dy = x - cx, y - cy
                r = math.hypot(dx, dy)
                ang = math.atan2(dy, dx)
                bract = 10.6 + 2.6 * (math.cos(ang * 10.0) > 0.25)
                if r <= bract:
                    col = (
                        SUN_STEM_DARK
                        if r > 8.4
                        else SUN_STEM_LIT
                        if r < 4.5
                        else SUN_STEM_MID
                    )
                    paint_pixel(c, x, y, shift(col, rng.randint(-4, 4)))
        return c
    if mode == "bud":
        for y in range(32):
            for x in range(32):
                dx, dy = x - cx, y - cy
                r = math.hypot(dx, dy)
                ang = math.atan2(dy, dx)
                star = 7.2 + 3.4 * max(0.0, math.cos(ang * 7.0))
                if r <= star:
                    col = (
                        SUN_PETAL_MID
                        if r < 3.2
                        else SUN_STEM_DARK
                        if r > 6.5
                        else SUN_STEM_MID
                    )
                    paint_pixel(c, x, y, shift(col, rng.randint(-4, 4)))
        return c
    if mode == "bloom":
        for y in range(32):
            for x in range(32):
                dx, dy = x - cx, y - cy
                r = math.hypot(dx, dy)
                ang = math.atan2(dy, dx)
                petal_r = 11.4 + 4.0 * (abs(math.sin(ang * 7.0)) ** 0.72)
                if 6.2 <= r <= petal_r:
                    edge = r > petal_r - 1.8
                    col = (
                        SUN_PETAL_DARK
                        if r < 7.6 or edge
                        else SUN_PETAL_LIT
                        if dy < 0
                        else SUN_PETAL_MID
                    )
                    paint_pixel(c, x, y, shift(col, rng.randint(-5, 5)))
                elif r < 6.4:
                    col = (
                        SUN_DISC_YOUNG
                        if (x + y) % 2 == 0
                        else shift(SUN_DISC_YOUNG, 16)
                    )
                    paint_pixel(c, x, y, shift(col, rng.randint(-4, 4)))
        return c
    # 'dry_head': drooping dark charcoal-black seeded disc with ragged dry amber petals.
    for y in range(32):
        for x in range(32):
            dx, dy = x - cx, y - cy
            r = math.hypot(dx, dy)
            ang = math.atan2(dy, dx)
            petal_r = 10.2 + 3.2 * (abs(math.sin(ang * 6.5 + 0.4)) ** 1.1)
            if 7.6 <= r <= petal_r and math.sin(ang * 13.0) > -0.45:
                col = (
                    SUN_PETAL_DRY_DARK
                    if r < 8.8 or r > petal_r - 1.5
                    else SUN_PETAL_DRY_LIT
                    if (x + y) % 3 == 0
                    else SUN_PETAL_DRY_MID
                )
                paint_pixel(c, x, y, shift(col, rng.randint(-5, 5)))
            elif r < 8.2:
                # Crisp packed black seeds with faint pale ridges so disc reads richly dark.
                seed = (x % 2 == 0) and (y % 2 == 0)
                col = SUN_SEED_GLINT if (seed and r < 6.8) else SUN_DISC_RIPE
                paint_pixel(c, x, y, shift(col, rng.randint(-3, 3)))
    return c


def model(stage: int, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build tall single-stalk sunflower (4 -> ~24 units); stage 5 bright, stage 6 bowed dark."""
    rng = random.Random(f"process:model:sunflower:{stage}:{variant}")
    dry = stage == 6
    h = {1: 4.8, 2: 9.8, 3: 15.2, 4: 20.0, 5: 23.8, 6: 22.8}[stage] + rng.uniform(
        -1.0, 1.2
    )
    tex: dict[str, str] = {
        "stalk": "plant/crop_sunflower_stalk_dry"
        if dry
        else "plant/crop_sunflower_stalk",
        "leaf": "plant/crop_sunflower_leaf_dry" if dry else "plant/crop_sunflower_leaf",
    }
    cx = 8.0 + rng.uniform(-1.5, 1.5)
    cz = 8.0 + rng.uniform(-1.5, 1.5)
    cards: list[Card] = []
    # Tight round 3-card prism stalk (zero air gap, zero X-cross).
    stalk_n = 2 if stage <= 2 else 3
    for k in range(stalk_n):
        yaw = k * (360.0 / stalk_n) + rng.uniform(-8, 8)
        rad = math.radians(yaw)
        cards.append(
            upright(
                "stalk",
                cx + math.sin(rad) * 0.22,
                cz + math.cos(rad) * 0.22,
                2.2,
                h,
                (11, 2, 21, 32),
                (rng.uniform(-1.5, 2.0), yaw, 0.0),
                shade=(0.76, 1.0),
            )
        )
    leaf_n = {1: 2, 2: 4, 3: 5, 4: 6, 5: 6, 6: 6}[stage]
    slots = ((1, 4, 15, 32), (17, 4, 31, 32))
    for k in range(leaf_n):
        ly = h * (0.20 + 0.62 * k / max(1, leaf_n))
        yaw = k * 137.5 + rng.uniform(-28, 28)
        lw = rng.uniform(4.2, 6.2) * (
            0.55 if stage == 1 else 0.78 if stage == 2 else 1.0
        )
        lh = rng.uniform(5.2, 7.6) * (
            0.55 if stage == 1 else 0.78 if stage == 2 else 1.0
        )
        cards.append(
            upright(
                "leaf",
                cx,
                cz,
                lw,
                lh,
                slots[k % 2],
                (
                    rng.uniform(56, 78) if dry else rng.uniform(34, 58),
                    yaw,
                    rng.uniform(-6, 6),
                ),
                y=ly,
                shade=(0.78, 1.0),
            )
        )
    if stage >= 4:
        head_yaw = rng.uniform(-58, 58)
        head_rad = math.radians(head_yaw)
        if stage == 4:
            tex["head"] = "plant/crop_sunflower_bud"
            cards.append(
                make_card(
                    "head",
                    (cx - 2.6, h - 2.4, cz),
                    (cx + 2.6, h + 2.8, cz),
                    (0, 0, 32, 32),
                    (cx, h, cz),
                    (-15.0, head_yaw, 0.0),
                    shade=(0.84, 1.0),
                    tint=False,
                )
            )
        elif stage == 5:
            tex["head"] = "plant/crop_sunflower_bloom"
            tex["back"] = "plant/crop_sunflower_calyx"
            off_x, off_z = math.sin(head_rad) * 0.45, math.cos(head_rad) * 0.45
            cards.append(
                make_card(
                    "head",
                    (cx + off_x - 4.8, h - 4.8, cz + off_z),
                    (cx + off_x + 4.8, h + 4.8, cz + off_z),
                    (0, 0, 32, 32),
                    (cx + off_x, h, cz + off_z),
                    (-22.0, head_yaw, rng.uniform(-12, 12)),
                    shade=(0.92, 1.0),
                    tint=False,
                )
            )
            cards.append(
                make_card(
                    "back",
                    (cx - off_x - 3.8, h - 3.8, cz - off_z),
                    (cx - off_x + 3.8, h + 3.8, cz - off_z),
                    (0, 0, 32, 32),
                    (cx - off_x, h, cz - off_z),
                    (-22.0, head_yaw, 0.0),
                    shade=(0.76, 0.94),
                    tint=False,
                )
            )
        else:
            # Stage 6: heavy bowed dark seed head hanging face-down from stalk top!
            tex["head"] = "plant/crop_sunflower_dry_head"
            tex["back"] = "plant/crop_sunflower_calyx"
            dx, dz = math.sin(head_rad) * 0.95, math.cos(head_rad) * 0.95
            bow_pitch = rng.uniform(46.0, 68.0)
            cards.append(
                make_card(
                    "head",
                    (cx + dx - 4.6, h - 5.2, cz + dz),
                    (cx + dx + 4.6, h + 3.6, cz + dz),
                    (0, 0, 32, 32),
                    (cx + dx, h - 0.5, cz + dz),
                    (bow_pitch, head_yaw, rng.uniform(-14, 14)),
                    shade=(0.76, 0.96),
                    tint=False,
                )
            )
            cards.append(
                make_card(
                    "back",
                    (cx + dx * 0.55 - 3.6, h - 4.2, cz + dz * 0.55),
                    (cx + dx * 0.55 + 3.6, h + 3.0, cz + dz * 0.55),
                    (0, 0, 32, 32),
                    (cx + dx * 0.55, h - 0.2, cz + dz * 0.55),
                    (bow_pitch, head_yaw, 0.0),
                    shade=(0.70, 0.88),
                    tint=False,
                )
            )
    return tex, cards


def wild_model(mature: bool, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build tall lean crooked wild sunflower popping boldly from meadow grass."""
    rng = random.Random(f"process:model:wild:sunflower:{mature}:{variant}")
    h = (25.0 if mature else 14.5) + rng.uniform(-1.5, 1.8)
    tex: dict[str, str] = {
        "stalk": "plant/crop_sunflower_stalk",
        "leaf": "plant/crop_sunflower_leaf",
    }
    cx, cz = 8.0 + rng.uniform(-1.8, 1.8), 8.0 + rng.uniform(-1.8, 1.8)
    cards: list[Card] = []
    for k in range(2):
        yaw = k * 140.0 + rng.uniform(-15, 15)
        cards.append(
            upright(
                "stalk",
                cx + math.sin(math.radians(yaw)) * 0.4,
                cz + math.cos(math.radians(yaw)) * 0.4,
                1.8,
                h,
                (11, 2, 21, 32),
                (rng.uniform(-4, 6), yaw, rng.uniform(-4, 4)),
                shade=CROP_SHADE,
            )
        )
    for k in range(4):
        ly = h * (0.22 + 0.56 * k / 3.0)
        cards.append(
            upright(
                "leaf",
                cx,
                cz,
                rng.uniform(4.2, 5.6),
                rng.uniform(5.2, 6.8),
                ((1, 4, 15, 32) if k % 2 == 0 else (17, 4, 31, 32)),
                (rng.uniform(42, 66), k * 125.0 + rng.uniform(-25, 25), 0.0),
                y=ly,
                shade=CROP_SHADE,
            )
        )
    if mature:
        tex["head"] = "plant/crop_sunflower_bloom"
        tex["back"] = "plant/crop_sunflower_calyx"
        head_yaw = rng.uniform(0, 360)
        hr = math.radians(head_yaw)
        ox, oz = math.sin(hr) * 0.4, math.cos(hr) * 0.4
        cards.append(
            make_card(
                "head",
                (cx + ox - 4.2, h - 4.2, cz + oz),
                (cx + ox + 4.2, h + 4.2, cz + oz),
                (0, 0, 32, 32),
                (cx + ox, h, cz + oz),
                (-18.0, head_yaw, 0.0),
                shade=(0.92, 1.0),
                tint=False,
            )
        )
        cards.append(
            make_card(
                "back",
                (cx - ox - 3.3, h - 3.3, cz - oz),
                (cx - ox + 3.3, h + 3.3, cz - oz),
                (0, 0, 32, 32),
                (cx - ox, h, cz - oz),
                (-18.0, head_yaw, 0.0),
                shade=(0.76, 0.94),
                tint=False,
            )
        )
    return tex, cards


def build(out: Output) -> None:
    """Collect the sunflower."""
    collect_crop(
        out,
        "process",
        "sunflower",
        {
            "crop_sunflower_stalk": lambda rng: paint_stalk(False, rng),
            "crop_sunflower_stalk_dry": lambda rng: paint_stalk(True, rng),
            "crop_sunflower_leaf": lambda rng: paint_leaves(False, rng),
            "crop_sunflower_leaf_dry": lambda rng: paint_leaves(True, rng),
            "crop_sunflower_bud": lambda rng: paint_head("bud", rng),
            "crop_sunflower_bloom": lambda rng: paint_head("bloom", rng),
            "crop_sunflower_dry_head": lambda rng: paint_head("dry_head", rng),
            "crop_sunflower_calyx": lambda rng: paint_head("calyx", rng),
        },
        model,
        wild_model,
    )
