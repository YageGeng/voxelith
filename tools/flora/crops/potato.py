"""Paint and assemble potatoes, planted and wild."""

from __future__ import annotations

import math
import random

import numpy as np
from canvas import RGB, blank_canvas, clear_border, draw_line, paint_pixel, shift
from common import Card, Output

from .parts import blossom, collect_crop, fruit_volume, oval_leaf, radial_bush

# Potato: rounded compound pinnate green leaves, white-violet star flowers, tan tubers.
POT_LEAF_DARK: RGB = (46, 82, 36)
POT_LEAF_MID: RGB = (74, 118, 52)
POT_LEAF_LIT: RGB = (106, 152, 72)
POT_DRY_DARK: RGB = (104, 82, 42)
POT_DRY_MID: RGB = (146, 118, 58)
POT_DRY_LIT: RGB = (178, 148, 76)
POT_FLOWER_DARK: RGB = (176, 154, 212)
POT_FLOWER_MID: RGB = (224, 212, 242)
POT_FLOWER_LIT: RGB = (250, 248, 255)
POT_FLOWER_EYE: RGB = (232, 188, 52)
POT_TUBER_DARK: RGB = (128, 94, 56)
POT_TUBER_MID: RGB = (172, 134, 84)
POT_TUBER_LIT: RGB = (206, 170, 114)


def paint_strip(stage: int, flowers: int, dry: bool, rng: random.Random) -> np.ndarray:
    """Paint compound pinnate potato stems with optional white-violet star blooms."""
    c = blank_canvas()
    pal = (
        (POT_DRY_DARK, POT_DRY_MID, POT_DRY_LIT)
        if dry
        else (POT_LEAF_DARK, POT_LEAF_MID, POT_LEAF_LIT)
    )
    h_range = {
        1: (6.0, 9.0),
        2: (11.0, 15.5),
        3: (17.0, 22.0),
        4: (21.0, 26.0),
        5: (23.0, 28.5),
        6: (22.0, 27.5),
    }[stage]
    bloom_pts: list[tuple[float, float, tuple[int, int]]] = []
    for idx, (bx, cols) in enumerate(((7.5, (1, 15)), (23.5, (17, 31)))):
        h = rng.uniform(*h_range)
        sway = rng.uniform(-1.8, 1.8)
        draw_line(c, (bx, 31.0), (bx + sway, 31.0 - h), pal[0], columns=cols)
        pairs = 1 if stage == 1 else 2 if stage == 2 else 3
        for pi in range(pairs):
            t = 0.30 + 0.54 * pi / max(1, pairs)
            ny = 31.0 - h * t
            nx = bx + sway * t
            for side in (-1, 1):
                # Stagger left/right heights and angles organically (never rigid fishbone ladders!).
                oy = rng.uniform(-1.3, 1.3)
                reach = (2.6 if stage >= 3 else 2.0) * rng.uniform(0.85, 1.15)
                ang = math.radians(
                    side * rng.uniform(-34.0, -8.0) + (0 if side > 0 else 180)
                )
                draw_line(
                    c,
                    (nx, ny + oy * 0.4),
                    (nx + side * reach * 0.65, ny + oy),
                    pal[0],
                    columns=cols,
                )
                oval_leaf(
                    c,
                    nx + side * reach,
                    ny + oy,
                    (2.4 if stage >= 3 else 1.9) * rng.uniform(0.9, 1.15),
                    (1.8 if stage >= 3 else 1.4) * rng.uniform(0.9, 1.15),
                    ang,
                    pal[0],
                    pal[1],
                    pal[2],
                    None,
                    cols,
                )
        # Plump terminal oval leaflet crowning each pinnate frond.
        tx, ty = bx + sway, 31.0 - h
        oval_leaf(
            c,
            tx,
            ty + 0.4,
            2.2,
            1.5,
            -math.pi * 0.5,
            pal[0],
            pal[1],
            pal[2],
            None,
            cols,
        )
        if flowers > 0 and (idx < flowers):
            fx = max(cols[0] + 2.5, min(cols[1] - 2.5, tx + rng.uniform(-2.0, 2.0)))
            fy = max(3.0, ty - 1.5)
            draw_line(c, (tx, ty), (fx, fy), pal[0], columns=cols)
            bloom_pts.append((fx, fy, cols))
            if flowers >= 2:
                f2x = max(
                    cols[0] + 2.5,
                    min(cols[1] - 2.5, bx - sway * 0.6 + (2.5 if idx == 0 else -2.5)),
                )
                f2y = max(4.0, ny - 2.0)
                draw_line(c, (bx + sway * 0.6, ny), (f2x, f2y), pal[0], columns=cols)
                bloom_pts.append((f2x, f2y, cols))
    for fx, fy, cols in bloom_pts:
        blossom(
            c,
            fx,
            fy,
            2.2,
            POT_FLOWER_DARK,
            POT_FLOWER_MID,
            POT_FLOWER_LIT,
            POT_FLOWER_EYE,
            cols=cols,
            notched=True,
        )
    clear_border(c)
    return c


def paint_tuber(top: bool, rng: random.Random) -> np.ndarray:
    """Paint warm dusty tan-ochre potato tuber half peeking out of ridged soil."""
    c = blank_canvas()
    for y in range(4 if top else 8, 32):
        for x in range(32):
            dx = (x - 15.5) / 14.2
            dy = (y - (16.0 if top else 22.0)) / (11.5 if top else 13.0)
            d = math.hypot(dx, dy)
            if d > 1.0:
                continue
            if d > 0.78 or dy > 0.45:
                col = POT_TUBER_DARK
            elif dy < -0.2 or dx < -0.3:
                col = POT_TUBER_LIT
            else:
                col = POT_TUBER_MID
            paint_pixel(c, x, y, shift(col, rng.randint(-4, 4)))
    for ex, ey in ((11, 14), (21, 16), (16, 22)) if top else ((12, 18), (20, 21)):
        paint_pixel(c, ex, ey, (94, 68, 42))
        paint_pixel(c, ex + 1, ey, POT_TUBER_DARK)
    return c


def model(stage: int, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build low pinnate potato bushes (4-5 white-violet blooms, 6 lodged yellow + tubers)."""
    rng = random.Random(f"process:model:potato:{stage}:{variant}")
    if stage <= 5:
        specs = {
            1: (4, 7.2, 3.6, 18, (1.0, 3.2), (16, 36)),
            2: (6, 7.6, 5.4, 12, (1.2, 3.6), (18, 38)),
            3: (8, 7.8, 7.2, 6, (1.4, 4.0), (20, 40)),
            4: (9, 8.0, 8.2, 3, (1.4, 4.2), (20, 42)),
            5: (11, 8.0, 9.2, 2, (1.6, 4.4), (22, 46)),
        }
        n, w, h, uv_top, radii, pitch = specs[stage]
        return {"sheet": f"plant/crop_potato_{stage}"}, radial_bush(
            "sheet", n, w, h, uv_top, rng, radii=radii, pitch_range=pitch
        )
    # Stage 6: collapsed yellow-brown vines + 2 plump rounded 3D tan tubers (<= 16 cards)!
    tex = {
        "dry": "plant/crop_potato_6",
        "t_side": "plant/crop_potato_tuber_side",
        "t_top": "plant/crop_potato_tuber_top",
    }
    cards = radial_bush(
        "dry", 6, 8.0, 7.8, 4, rng, radii=(1.8, 4.8), pitch_range=(52, 76)
    )
    # 4-sided plump rounded mounds (5 cards x 2 = 10 + 6 vines = 16 exact, never triangles!).
    for tx, tz, rad in (
        (5.4 + rng.uniform(-0.8, 0.8), 6.0 + rng.uniform(-0.8, 0.8), 1.45),
        (10.6 + rng.uniform(-0.8, 0.8), 9.8 + rng.uniform(-0.8, 0.8), 1.25),
    ):
        tuber = fruit_volume(
            "t_side",
            "t_top",
            None,
            tx,
            tz,
            radius=rad,
            height=1.65,
            sides=4,
            top_size=rad * 2.15,
        )
        for fc in tuber[:4]:
            fc["rotate"][0] = -22.0
        cards.extend(tuber)
    return tex, cards


def wild_model(mature: bool, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build loose sprawling wild potato clump with bright white-violet flowers when mature."""
    rng = random.Random(f"process:model:wild:potato:{mature}:{variant}")
    name = "plant/crop_potato_5" if mature else "plant/crop_potato_2"
    return {"sheet": name}, radial_bush(
        "sheet",
        8 if mature else 5,
        8.0,
        10.0 if mature else 6.0,
        2 if mature else 12,
        rng,
        radii=(1.6, 4.6),
        pitch_range=(28, 56) if mature else (18, 40),
    )


def build(out: Output) -> None:
    """Collect the potato."""
    collect_crop(
        out,
        "process",
        "potato",
        {
            "crop_potato_1": lambda rng: paint_strip(1, 0, False, rng),
            "crop_potato_2": lambda rng: paint_strip(2, 0, False, rng),
            "crop_potato_3": lambda rng: paint_strip(3, 0, False, rng),
            "crop_potato_4": lambda rng: paint_strip(4, 1, False, rng),
            "crop_potato_5": lambda rng: paint_strip(5, 2, False, rng),
            "crop_potato_6": lambda rng: paint_strip(6, 0, True, rng),
            "crop_potato_tuber_side": lambda rng: paint_tuber(False, rng),
            "crop_potato_tuber_top": lambda rng: paint_tuber(True, rng),
        },
        model,
        wild_model,
    )
