"""Paint and assemble pumpkins, planted and wild."""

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

from .parts import (
    blossom,
    broad_leaf,
    collect_crop,
    fruit_volume,
    oval_leaf,
    radial_bush,
)

# Pumpkin: lush cucumber-green scalloped broad leaves, sunny yellow blossom, ribbed orange gourd.
PUMP_LEAF_DARK: RGB = (44, 78, 36)
PUMP_LEAF_MID: RGB = (68, 112, 48)
PUMP_LEAF_LIT: RGB = (96, 142, 66)
PUMP_VEIN: RGB = (132, 166, 86)
PUMP_RIPE_DARK: RGB = (62, 84, 38)
PUMP_RIPE_MID: RGB = (92, 114, 48)
PUMP_RIPE_LIT: RGB = (146, 146, 62)
PUMP_FLOWER_DARK: RGB = (206, 146, 26)
PUMP_FLOWER_MID: RGB = (238, 188, 42)
PUMP_FLOWER_LIT: RGB = (252, 226, 98)
PUMP_GREEN_DARK: RGB = (36, 68, 34)
PUMP_GREEN_MID: RGB = (58, 102, 46)
PUMP_GREEN_LIT: RGB = (92, 138, 66)
PUMP_ORANGE_DARK: RGB = (162, 68, 18)
PUMP_ORANGE_MID: RGB = (218, 108, 30)
PUMP_ORANGE_LIT: RGB = (244, 154, 58)
PUMP_STEM_DARK: RGB = (74, 58, 30)
PUMP_STEM_LIT: RGB = (118, 96, 50)


def paint_leaves(
    stage: int, flower: bool, ripe: bool, rng: random.Random
) -> np.ndarray:
    """Paint broad scalloped squash leaves on trailing petioles (optional yellow blossom)."""
    c = blank_canvas()
    pal = (
        (PUMP_RIPE_DARK, PUMP_RIPE_MID, PUMP_RIPE_LIT)
        if ripe
        else (PUMP_LEAF_DARK, PUMP_LEAF_MID, PUMP_LEAF_LIT)
    )
    vein = shift(pal[2], 18) if ripe else PUMP_VEIN
    if stage == 1:
        for bx, cols in ((7.5, (1, 15)), (23.5, (17, 31))):
            draw_line(c, (bx, 31.0), (bx, 22.0), pal[0], columns=cols)
            oval_leaf(
                c,
                bx - 2.6,
                21.5,
                2.5,
                1.8,
                -0.35,
                pal[0],
                pal[1],
                pal[2],
                vein,
                cols,
                False,
            )
            oval_leaf(
                c,
                bx + 2.6,
                21.5,
                2.5,
                1.8,
                0.35,
                pal[0],
                pal[1],
                pal[2],
                vein,
                cols,
                False,
            )
    elif stage == 2:
        for bx, cols in ((7.5, (1, 15)), (23.5, (17, 31))):
            draw_line(
                c,
                (bx, 31.0),
                (bx + rng.uniform(-1, 1), 19.0),
                pal[0],
                columns=cols,
                radius=0.35,
            )
            broad_leaf(c, bx, 18.0, 4.8, 4.2, pal, vein, cols)
    else:
        # Left panel: big broad mature leaf; Right panel: tilted leaf or yellow squash blossom!
        draw_line(c, (7.5, 31.0), (7.5, 14.0), pal[0], columns=(1, 15), radius=0.45)
        broad_leaf(c, 7.5, 13.5, 6.2, 5.8, pal, vein, (1, 15))
        if flower:
            draw_line(
                c, (23.5, 31.0), (23.5, 18.0), pal[0], columns=(17, 31), radius=0.4
            )
            broad_leaf(c, 23.5, 20.0, 5.2, 4.2, pal, vein, (17, 31))
            # Bold 5-point sunny yellow squash flower perched on the vine.
            draw_line(
                c, (23.5, 19.5), (23.5, 10.5), pal[0], columns=(17, 31), radius=0.35
            )
            blossom(
                c,
                23.5,
                9.8,
                3.8,
                PUMP_FLOWER_DARK,
                PUMP_FLOWER_MID,
                PUMP_FLOWER_LIT,
                (196, 124, 24),
                cols=(17, 31),
                notched=True,
            )
        else:
            draw_line(
                c, (23.5, 31.0), (23.5, 15.0), pal[0], columns=(17, 31), radius=0.45
            )
            broad_leaf(
                c,
                23.5,
                14.8,
                5.8,
                5.4,
                (shift(pal[0], -5), shift(pal[1], -5), pal[2]),
                vein,
                (17, 31),
            )
    clear_border(c)
    return c


def paint_fruit_side(ripe: bool, rng: random.Random) -> np.ndarray:
    """Paint plump softly ribbed pumpkin rind panel (2 wide lobes per facet, barrel curve)."""
    c = blank_canvas()
    dark = PUMP_ORANGE_DARK if ripe else PUMP_GREEN_DARK
    mid = PUMP_ORANGE_MID if ripe else PUMP_GREEN_MID
    lit = PUMP_ORANGE_LIT if ripe else PUMP_GREEN_LIT
    for y in range(4, 32):
        v = (y - 4) / 27.0
        half_w = 15.6 * (0.86 + 0.16 * math.sin(v * math.pi))
        for x in range(32):
            dx = abs(x - 15.5)
            if dx > half_w:
                continue
            # Two broad rounded ribs per facet read much plumper than thin stripes.
            rib = math.cos(x * math.tau / 16.0 - math.pi)
            if rib < -0.62:
                col = dark
            elif rib > 0.35:
                col = lit
            else:
                col = mid
            if y > 26:
                col = blend_rgb(col, dark, (y - 26) / 7.0)
            elif y < 8:
                col = blend_rgb(col, lit, (8 - y) / 9.0)
            paint_pixel(c, x, y, shift(col, rng.randint(-4, 4)))
    return c


def paint_fruit_top(ripe: bool, rng: random.Random) -> np.ndarray:
    """Paint radial ribbed circular pumpkin crown cap closing the 3D multi-card fruit."""
    c = blank_canvas()
    dark = PUMP_ORANGE_DARK if ripe else PUMP_GREEN_DARK
    mid = PUMP_ORANGE_MID if ripe else PUMP_GREEN_MID
    lit = PUMP_ORANGE_LIT if ripe else PUMP_GREEN_LIT
    for y in range(32):
        for x in range(32):
            dx, dy = x - 15.5, y - 15.5
            r = math.hypot(dx, dy)
            if r > 15.0:
                continue
            ang = math.atan2(dy, dx)
            rib = math.sin(ang * 6.0)
            col = dark if rib < -0.55 else lit if rib > 0.52 else mid
            if r < 4.5:
                col = blend_rgb(col, PUMP_STEM_DARK, 0.55)
            paint_pixel(c, x, y, shift(col, rng.randint(-4, 4)))
    return c


def paint_fruit_stem(rng: random.Random) -> np.ndarray:
    """Paint gnarled crooked woody olive-brown pumpkin stem."""
    c = blank_canvas()
    prev = (15.5, 31.0)
    for i in range(1, 9):
        t = i / 8.0
        nx = 15.5 + 3.2 * (t**1.6)
        ny = 31.0 - 20.0 * t
        draw_line(
            c,
            prev,
            (nx, ny),
            PUMP_STEM_LIT if i % 2 == 0 else PUMP_STEM_DARK,
            radius=1.7 - 0.5 * t,
        )
        prev = (nx, ny)
    clear_border(c)
    return c


def model(stage: int, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build messy broad-leaf pumpkin vines; stages 5-6 feature plump squat 3D gourds."""
    rng = random.Random(f"process:model:pumpkin:{stage}:{variant}")
    if stage in (1, 2):
        tex = {"leaf": f"plant/crop_pumpkin_{stage}"}
        return tex, radial_bush(
            "leaf",
            4 if stage == 1 else 6,
            7.8,
            3.4 if stage == 1 else 5.2,
            16 if stage == 1 else 10,
            rng,
            radii=(1.6, 4.6),
            pitch_range=(46, 68),
        )
    if stage in (3, 4):
        tex = {"leaf": f"plant/crop_pumpkin_{stage}"}
        return tex, radial_bush(
            "leaf",
            8 if stage == 3 else 10,
            8.8,
            7.4 if stage == 3 else 8.4,
            4 if stage == 3 else 3,
            rng,
            radii=(1.4, 4.8),
            pitch_range=(48, 72),
        )
    ripe = stage == 6
    tex = {
        "leaf": "plant/crop_pumpkin_6" if ripe else "plant/crop_pumpkin_3",
        "f_side": "plant/crop_pumpkin_orange_side"
        if ripe
        else "plant/crop_pumpkin_green_side",
        "f_top": "plant/crop_pumpkin_orange_top"
        if ripe
        else "plant/crop_pumpkin_green_top",
    }
    if ripe:
        tex["stem"] = "plant/crop_pumpkin_stem"
    # Offset each pumpkin organically across variants so a 6x6 patch never looks like a grid.
    ox, oz = rng.uniform(-2.0, 2.0), rng.uniform(-2.0, 2.0)
    cards = fruit_volume(
        "f_side",
        "f_top",
        "stem" if ripe else None,
        8.0 + ox,
        8.0 + oz,
        radius=3.05 if ripe else 1.75,
        height=4.0 if ripe else 2.6,
        sides=6,
        top_size=5.8 if ripe else 3.3,
    )
    # Re-pitch side facets slightly more inward so the gourd reads plump and oblate!
    for fc in cards[:6]:
        fc["rotate"][0] = -11.0
    # 8 huge messy overlapping leaves hugging the gourd base and trailing wide.
    yaw0 = rng.uniform(0, 360)
    slots = ((1, 4, 15, 32), (17, 4, 31, 32))
    for k in range(8):
        yaw = yaw0 + k * 45.0 + rng.uniform(-34, 34)
        rad = math.radians(yaw)
        dist = rng.uniform(1.4, 4.2) if ripe else rng.uniform(1.2, 4.0)
        lx = 8.0 + ox * 0.4 + math.sin(rad) * dist
        lz = 8.0 + oz * 0.4 + math.cos(rad) * dist
        cards.append(
            upright(
                "leaf",
                lx,
                lz,
                rng.uniform(7.4, 10.2),
                rng.uniform(7.2, 10.0),
                slots[k % 2],
                (rng.uniform(58, 78), yaw, rng.uniform(-9, 9)),
                y=0.0,
                shade=(0.80, 1.0),
            )
        )
    return tex, cards


def wild_model(mature: bool, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build straggling wild pumpkin vine with a small bright-orange 3D gourd when mature."""
    rng = random.Random(f"process:model:wild:pumpkin:{mature}:{variant}")
    if not mature:
        return {"leaf": "plant/crop_pumpkin_4"}, radial_bush(
            "leaf",
            6,
            8.2,
            6.0,
            4,
            rng,
            radii=(1.6, 4.8),
            pitch_range=(52, 74),
        )
    tex = {
        "leaf": "plant/crop_pumpkin_6",
        "f_side": "plant/crop_pumpkin_orange_side",
        "f_top": "plant/crop_pumpkin_orange_top",
        "stem": "plant/crop_pumpkin_stem",
    }
    ox, oz = rng.uniform(-1.6, 1.6), rng.uniform(-1.6, 1.6)
    cards = fruit_volume(
        "f_side",
        "f_top",
        "stem",
        8.0 + ox,
        8.0 + oz,
        radius=2.05,
        height=2.9,
        sides=6,
        top_size=4.0,
    )
    for fc in cards[:6]:
        fc["rotate"][0] = -11.0
    cards.extend(
        radial_bush(
            "leaf",
            6,
            8.4,
            7.6,
            4,
            rng,
            radii=(1.8, 4.8),
            pitch_range=(58, 78),
        )
    )
    return tex, cards


def build(out: Output) -> None:
    """Collect the pumpkin."""
    collect_crop(
        out,
        "process",
        "pumpkin",
        {
            "crop_pumpkin_1": lambda rng: paint_leaves(1, False, False, rng),
            "crop_pumpkin_2": lambda rng: paint_leaves(2, False, False, rng),
            "crop_pumpkin_3": lambda rng: paint_leaves(3, False, False, rng),
            "crop_pumpkin_4": lambda rng: paint_leaves(4, True, False, rng),
            "crop_pumpkin_6": lambda rng: paint_leaves(6, False, True, rng),
            "crop_pumpkin_green_side": lambda rng: paint_fruit_side(False, rng),
            "crop_pumpkin_green_top": lambda rng: paint_fruit_top(False, rng),
            "crop_pumpkin_orange_side": lambda rng: paint_fruit_side(True, rng),
            "crop_pumpkin_orange_top": lambda rng: paint_fruit_top(True, rng),
            "crop_pumpkin_stem": paint_fruit_stem,
        },
        model,
        wild_model,
    )
