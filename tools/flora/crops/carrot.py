"""Paint and assemble carrots, planted and wild."""

from __future__ import annotations

import math
import random

import numpy as np
from canvas import RGB, blank_canvas, clear_border, draw_line, paint_pixel, shift
from common import Card, Output
from flora.pack import flat_card, upright

from .parts import CROP_SHADE, Model, collect_crop, ring_slices

# Carrot foliage: cool sage-emerald feathery tops, distinct from warm meadow grass.
CARROT_LEAF_DARK: RGB = (58, 96, 48)
CARROT_LEAF_MID: RGB = (82, 126, 62)
CARROT_LEAF_LIT: RGB = (112, 158, 82)
CARROT_STEM_MID: RGB = (74, 110, 56)
CARROT_LEAF_TIP_RIPE: RGB = (162, 154, 72)
CARROT_ROOT_DARK: RGB = (178, 84, 30)
CARROT_ROOT_MID: RGB = (218, 114, 42)
CARROT_ROOT_LIT: RGB = (242, 148, 66)
CARROT_ROOT_COLLAR: RGB = (168, 132, 60)

# Wild carrot (Queen Anne's lace): lacy cream-white umbels with tiny dark center dot.
UMBEL_CREAM: RGB = (242, 238, 224)
UMBEL_WHITE: RGB = (250, 248, 240)
UMBEL_SHADE: RGB = (206, 204, 186)
UMBEL_EYE: RGB = (82, 48, 56)


def umbel(
    image: np.ndarray,
    cx: float,
    cy: float,
    rx: float,
    ry: float,
    rng: random.Random,
    cols: tuple[int, int] = (0, 32),
) -> None:
    """Draw a flat-topped lacy Queen Anne's lace umbel with tiny dark floret center."""
    for dy in range(-math.ceil(ry) - 1, math.ceil(ry) + 2):
        for dx in range(-math.ceil(rx) - 1, math.ceil(rx) + 2):
            norm = (dx / rx) ** 2 + (dy / ry) ** 2
            if norm > 1.08:
                continue
            # Slight lacy edge notches so the flower never reads as a solid sticker.
            if norm > 0.68 and rng.random() < 0.24:
                continue
            if abs(dx) <= 0.6 and abs(dy) <= 0.6:
                col = UMBEL_EYE
            elif dy < 0:
                col = UMBEL_WHITE if rng.random() < 0.65 else UMBEL_CREAM
            else:
                col = UMBEL_CREAM if rng.random() < 0.55 else UMBEL_SHADE
            paint_pixel(image, cx + dx, cy + dy, col, cols)


def fine_frond(
    c: np.ndarray,
    x_center: float,
    y_bot: int,
    y_top: int,
    max_span: float,
    curve: float,
    pal: tuple[RGB, RGB, RGB],
    tip_col: RGB | None = None,
    cols: tuple[int, int] = (0, 32),
) -> None:
    """Draw one delicate fern-like carrot frond (modeled on flora/plants.py paint_fine_frond)."""
    height = max(1, y_bot - y_top)
    for y in range(y_top + 1, y_bot + 1):
        t = (y_bot - y) / height
        cx = x_center + curve * (t**1.55)
        col = pal[0] if t < 0.28 else pal[1] if t < 0.74 else pal[2]
        if tip_col is not None and t > 0.86:
            col = tip_col
        paint_pixel(c, cx, y, col, cols)

    y = y_bot - 3 if height > 12 else y_bot - 2
    row = 0
    while y >= y_top + 2:
        t = (y_bot - y) / height
        cx = x_center + curve * (t**1.55)
        env = math.sin(math.pi * (t**0.72))
        span = max(1, round(max_span * env))
        for side in (-1, 1):
            oy = 0 if side == -1 else -1
            for s in range(1, span + 1):
                st = s / max(1, span)
                if tip_col is not None and (t > 0.80 or (t > 0.68 and st > 0.78)):
                    col = tip_col
                elif st > 0.62 or t > 0.72:
                    col = pal[2]
                elif t < 0.30 or (side > 0 and st < 0.35):
                    col = pal[0]
                else:
                    col = pal[1]
                py = y + oy - round(st * 1.15)
                paint_pixel(c, cx + side * s, py, col, cols)
                # Subtle shaded underside pixel near base for natural feathery depth.
                if s <= span - 1 and t < 0.58 and row % 2 == 0 and s <= 1:
                    paint_pixel(c, cx + side * s, py + 1, shift(col, -20), cols)
        y -= 2 if (row % 2 == 0 or row > 6) else 3
        row += 1
    paint_pixel(c, x_center + curve, y_top + 1, tip_col or shift(pal[2], 14), cols)


def paint_fronds(ripe: bool, rng: random.Random) -> np.ndarray:
    """Paint two distinct feathery carrot fronds side by side (16px slot each)."""
    c = blank_canvas()
    # Rich Vintage Story cool-sage emerald carrot greens.
    pal_a = ((52, 86, 40), (78, 122, 54), (112, 156, 74))
    pal_b = ((44, 74, 34), (66, 108, 48), (98, 140, 66))
    tip = CARROT_LEAF_TIP_RIPE if ripe else None
    fine_frond(c, 7.5, 31, 2, 5.8, curve=0.8, pal=pal_a, tip_col=tip, cols=(1, 15))
    fine_frond(c, 23.5, 31, 5, 5.0, curve=-0.7, pal=pal_b, tip_col=tip, cols=(17, 31))
    clear_border(c)
    return c


def paint_sprouts(stage: int, rng: random.Random) -> np.ndarray:
    """Paint tender early-stage carrot sprout sheets (stage 1 cotyledons, stage 2 tiny fronds)."""
    c = blank_canvas()
    pal = ((56, 90, 42), (82, 128, 56), (118, 162, 78))
    if stage == 1:
        for cx in (7.5, 23.5):
            cols = (1, 15) if cx < 16 else (17, 31)
            draw_line(
                c, (cx, 31), (cx + rng.uniform(-0.6, 0.6), 24), pal[0], columns=cols
            )
            draw_line(c, (cx, 25), (cx - 3.2, 22), pal[2], columns=cols)
            draw_line(c, (cx, 25), (cx + 3.2, 22), pal[1], columns=cols)
            paint_pixel(c, cx - 4.0, 21.5, shift(pal[2], 12), cols)
            paint_pixel(c, cx + 4.0, 21.5, pal[2], cols)
    else:
        fine_frond(c, 7.5, 31, 13, 3.8, curve=0.5, pal=pal, cols=(1, 15))
        fine_frond(c, 23.5, 31, 15, 3.4, curve=-0.5, pal=pal, cols=(17, 31))
    clear_border(c)
    return c


def paint_root_cap(rng: random.Random) -> np.ndarray:
    """Paint a subtle organic peeking orange root crown (compact 6x5 px shoulder)."""
    c = blank_canvas()
    cx, cy = 15.5, 28.5
    for dy in range(-3, 4):
        for dx in range(-4, 5):
            d = (dx / 3.8) ** 2 + (dy / 3.0) ** 2
            if d > 1.0:
                continue
            if dy <= -2 and abs(dx) <= 1:
                col = CARROT_ROOT_COLLAR
            elif dx < -1.0 or dy < 0:
                col = CARROT_ROOT_LIT
            elif dx > 1.5 or dy > 1.5:
                col = CARROT_ROOT_DARK
            else:
                col = CARROT_ROOT_MID
            paint_pixel(c, cx + dx, cy + dy, shift(col, rng.randint(-6, 6)))
    paint_pixel(c, cx, cy - 3, CARROT_STEM_MID)
    return c


def paint_wild(mature: bool, rng: random.Random) -> np.ndarray:
    """Paint seamless spindly wild carrot stalks topped with lacy Queen Anne's lace umbels."""
    c = blank_canvas()
    pal = ((52, 84, 42), (76, 116, 56), (108, 148, 74))
    stems = (
        ((7, 6, 6, 4.8), (16, 15, 4, 5.4), (25, 26, 9, 4.4))
        if mature
        else ((8, 7, 13, 0.0), (17, 18, 11, 0.0), (24, 26, 15, 0.0))
    )
    for bx, tx, ty, r in stems:
        steps = 31 - ty
        for i in range(steps + 1):
            t = i / max(1, steps)
            sx = bx + (tx - bx) * (t**1.2)
            sy = 31.0 - steps * t
            paint_pixel(
                c, sx, sy, pal[0] if t < 0.25 else pal[1] if t < 0.72 else pal[2]
            )
            if 0.2 < t < 0.65 and i % 4 == 0:
                side = -1 if (i // 4) % 2 == 0 else 1
                draw_line(c, (sx, sy), (sx + side * 2.4, sy - 1.4), pal[1])
        if mature:
            umbel(c, tx, ty, r, r * 0.48, rng)
        else:
            paint_pixel(c, tx, ty - 1, pal[2])
            paint_pixel(c, tx - 1, ty, pal[1])
            paint_pixel(c, tx + 1, ty, pal[1])
    clear_border(c)
    return c


def rosette(
    key: str,
    cx: float,
    cz: float,
    outer_count: int,
    inner_count: int,
    height: float,
    rng: random.Random,
    outer_pitch: tuple[float, float] = (46.0, 62.0),
    inner_pitch: tuple[float, float] = (20.0, 34.0),
    uv_top: int = 2,
) -> list[Card]:
    """Arrange delicate fern-like carrot fronds in a real 3D rosette (exact fern-1.json style)."""
    cards: list[Card] = []
    yaw0 = rng.uniform(0, 360)
    slots = ((1, uv_top, 15, 32), (17, uv_top, 31, 32))
    for k in range(outer_count):
        yaw = yaw0 + k * (360.0 / outer_count) + rng.uniform(-18, 18)
        rad = math.radians(yaw)
        uv = slots[k % 2]
        ox, oz = cx + math.cos(rad) * 0.45, cz + math.sin(rad) * 0.45
        h = height * rng.uniform(0.88, 1.12)
        w = rng.uniform(4.4, 5.4)
        cards.append(
            upright(
                key,
                ox,
                oz,
                w,
                h,
                uv,
                (rng.uniform(*outer_pitch), yaw, rng.uniform(-3.0, 3.0)),
                shade=CROP_SHADE,
            )
        )
    for k in range(inner_count):
        yaw = yaw0 + 40.0 + k * (360.0 / max(1, inner_count)) + rng.uniform(-22, 22)
        rad = math.radians(yaw)
        uv = slots[(k + 1) % 2]
        ox, oz = cx + math.cos(rad) * 0.25, cz + math.sin(rad) * 0.25
        h = height * 0.86 * rng.uniform(0.86, 1.10)
        w = rng.uniform(3.8, 4.6)
        cards.append(
            upright(
                key,
                ox,
                oz,
                w,
                h,
                uv,
                (rng.uniform(*inner_pitch), yaw, rng.uniform(-3.0, 3.0)),
                shade=CROP_SHADE,
            )
        )
    return cards


def model(stage: int, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build lush fern-like carrot rosettes, two per block, with subtle root crowns at stage 6."""
    rng = random.Random(f"farming:model:carrot:{stage}:{variant}")
    cards: list[Card] = []
    if stage in (1, 2):
        tex = {"fronds": f"plant/crop_carrot_{stage}"}
        pts = ((5.0, 5.2), (11.0, 10.6)) if stage == 1 else ((4.8, 5.4), (11.0, 10.4))
        uv_top = 20 if stage == 1 else 12
        for px, pz in pts:
            jx, jz = px + rng.uniform(-1.1, 1.1), pz + rng.uniform(-1.1, 1.1)
            cards.extend(
                rosette(
                    "fronds",
                    jx,
                    jz,
                    3 if stage == 1 else 4,
                    0 if stage == 1 else 1,
                    3.8 if stage == 1 else 5.8,
                    rng,
                    outer_pitch=(22, 38) if stage == 1 else (36, 52),
                    uv_top=uv_top,
                )
            )
        return tex, cards

    if stage == 3:
        tex = {"fronds": "plant/crop_carrot_fronds"}
        for px, pz in ((5.2, 5.6), (10.8, 10.4)):
            cards.extend(
                rosette(
                    "fronds",
                    px + rng.uniform(-1.2, 1.2),
                    pz + rng.uniform(-1.2, 1.2),
                    4,
                    2,
                    7.6,
                    rng,
                    outer_pitch=(42, 56),
                    inner_pitch=(18, 30),
                )
            )
        return tex, cards

    # Stages 4, 5, 6: two lush organic 3D rosettes (14-20 cards total, exact fern-1.json beauty!).
    ripe = stage == 6
    tex = {
        "fronds": "plant/crop_carrot_fronds_ripe"
        if ripe
        else "plant/crop_carrot_fronds"
    }
    if ripe:
        tex["root"] = "plant/crop_carrot_root_cap"
    pts = (
        ((5.2, 5.4), (10.8, 10.6))
        if variant == 1
        else ((10.6, 5.2), (5.4, 10.8))
        if variant == 2
        else ((4.8, 8.6), (11.2, 7.2))
    )
    height = {4: 9.0, 5: 10.6, 6: 11.0}[stage]
    outer_n, inner_n = {4: (4, 2), 5: (5, 3), 6: (5, 3)}[stage]
    for px, pz in pts:
        cx, cz = px + rng.uniform(-1.0, 1.0), pz + rng.uniform(-1.0, 1.0)
        cards.extend(
            rosette(
                "fronds",
                cx,
                cz,
                outer_n,
                inner_n,
                height,
                rng,
                outer_pitch=(50, 66) if ripe else (44, 58),
                inner_pitch=(24, 38) if ripe else (18, 32),
            )
        )
        if ripe:
            # Subtle organic peeking orange shoulder nestled inside the parted rosette center.
            cards.append(
                flat_card(
                    "root",
                    cx,
                    1.08,
                    cz,
                    rng.uniform(2.7, 3.2),
                    depth=rng.uniform(2.7, 3.2),
                    uv=(10, 24, 22, 32),
                    rotate=(
                        rng.uniform(-10, 10),
                        rng.uniform(0, 180),
                        rng.uniform(-10, 10),
                    ),
                )
            )
    return tex, cards


def wild_model(mature: bool, variant: int) -> Model:
    """Stand umbel stalks around a rosette of fronds, sparser and taller than the crop."""
    suffix = "" if mature else "_young"
    rng = random.Random(f"farming:model:wild:carrot{suffix}:{variant}")
    textures = {
        "fronds": "plant/crop_carrot_fronds",
        "umbels": f"plant/wild_carrot{suffix}",
    }
    cx, cz = 8.0 + rng.uniform(-1.8, 1.8), 8.0 + rng.uniform(-1.8, 1.8)
    cards = rosette(
        "fronds",
        cx,
        cz,
        4,
        2 if mature else 1,
        7.6 if mature else 6.2,
        rng,
        outer_pitch=(46, 62),
        inner_pitch=(22, 36),
    )
    cards += ring_slices(
        "umbels",
        5 if mature else 3,
        7.2,
        15.2 if mature else 10.0,
        2 if mature else 8,
        rng,
        radii=(1.6, 4.0),
        pitch_range=(-8, 16),
    )
    return textures, cards


def build(out: Output) -> None:
    """Collect the carrot."""
    collect_crop(
        out,
        "farming",
        "carrot",
        {
            "crop_carrot_1": lambda rng: paint_sprouts(1, rng),
            "crop_carrot_2": lambda rng: paint_sprouts(2, rng),
            "crop_carrot_fronds": lambda rng: paint_fronds(False, rng),
            "crop_carrot_fronds_ripe": lambda rng: paint_fronds(True, rng),
            "crop_carrot_root_cap": paint_root_cap,
            "wild_carrot": lambda rng: paint_wild(True, rng),
            "wild_carrot_young": lambda rng: paint_wild(False, rng),
        },
        model,
        wild_model,
    )
