"""Paint and assemble flax, planted and wild."""

from __future__ import annotations

import random

import numpy as np
from canvas import RGB, blank_canvas, clear_border, draw_line, paint_pixel
from common import Card, Output

from .parts import Model, blossom, collect_crop, ring_slices

# Flax: wispy blue-green stalks -> airy sky-blue flowers -> warm buff-tan bolls.
FLAX_BUD: RGB = (136, 166, 120)
FLAX_FLOWER_DARK: RGB = (92, 138, 196)
FLAX_FLOWER_MID: RGB = (132, 178, 228)
FLAX_FLOWER_LIT: RGB = (186, 218, 248)
FLAX_FLOWER_EYE: RGB = (238, 218, 132)
FLAX_BOLL_DARK: RGB = (108, 78, 44)
FLAX_BOLL_MID: RGB = (146, 110, 62)
FLAX_BOLL_LIT: RGB = (182, 144, 88)


def paint_strip(stage: int, wild: bool, rng: random.Random) -> np.ndarray:
    """Paint an airy seamless flax flower/boll strip (modeled on flora/plants.py daisy atlas)."""
    c = blank_canvas()
    dry = stage == 6 and not wild
    if dry:
        pals = [
            ((126, 112, 82), (160, 144, 108), (190, 174, 134)),
            ((114, 100, 74), (148, 134, 98), (178, 162, 124)),
        ]
    else:
        pals = [
            ((50, 86, 66), (76, 120, 92), (108, 152, 120)),
            ((44, 76, 58), (66, 108, 82), (96, 140, 110)),
        ]

    # Two clean 16-px stem panels (cols 1..14 and 17..30) prevent sliced/floating blooms or bolls!
    panel_specs = [
        (4.0, (1, 15)),
        (8.0, (1, 15)),
        (11.8, (1, 15)),
        (20.0, (17, 31)),
        (24.0, (17, 31)),
        (27.8, (17, 31)),
    ]
    if wild:
        panel_specs = [
            (4.8, (1, 15)),
            (10.5, (1, 15)),
            (21.2, (17, 31)),
            (26.8, (17, 31)),
        ]
    h_range = {
        1: (6.0, 9.0),
        2: (10.5, 14.5),
        3: (16.5, 22.0),
        4: (20.5, 26.5),
        5: (22.0, 29.0),
        6: (22.5, 29.0),
    }[stage]
    if wild:
        h_range = (22.5, 29.5) if stage >= 5 else (14.5, 21.0)

    heads: list[tuple[float, float, str, tuple[int, int]]] = []
    for idx, (bx, cols) in enumerate(panel_specs):
        pal = pals[idx % len(pals)]
        h = rng.uniform(*h_range)
        tx = max(cols[0] + 1.5, min(cols[1] - 2.0, bx + rng.uniform(-1.8, 1.8)))
        ty = 31.0 - h
        steps = max(4, round(h))
        for i in range(steps + 1):
            t = i / steps
            sx = bx + (tx - bx) * (t**1.25)
            sy = 31.0 - h * t
            col = pal[0] if t < 0.25 else pal[1] if t < 0.72 else pal[2]
            paint_pixel(c, sx, sy, col, cols)
            if not dry and 0.18 < t < 0.80 and i % 4 == 0:
                side = -1 if (i // 4 + idx) % 2 == 0 else 1
                paint_pixel(c, sx + side, sy - 0.8, col, cols)
                paint_pixel(c, sx + side * 1.5, sy - 1.8, pal[2], cols)
        if h >= 18.0 and (stage >= 4 or wild) and idx % 2 == 0:
            fx = (bx + tx) * 0.5 + (tx - bx) * 0.25
            fy = 31.0 - h * 0.72
            side = -1 if tx >= bx else 1
            ftx = max(
                cols[0] + 1.5, min(cols[1] - 2.0, fx + side * rng.uniform(1.8, 2.6))
            )
            fty = fy - rng.uniform(3.0, 4.4)
            draw_line(c, (fx, fy), (ftx, fty), pal[2], columns=cols)
            if stage == 4 and not wild:
                heads.append((ftx, fty, "bud", cols))
            elif stage == 5 or (wild and stage >= 5):
                heads.append((ftx, fty, "flower", cols))
            elif dry:
                heads.append((ftx, fty, "boll", cols))

        if stage == 3 or (wild and stage < 5):
            heads.append((tx, ty, "bud", cols))
        elif stage == 4 and not wild:
            heads.append((tx, ty, "flower" if idx in (1, 4) else "bud", cols))
        elif stage == 5 or (wild and stage >= 5):
            heads.append((tx, ty, "flower", cols))
        elif dry:
            heads.append((tx, ty, "boll", cols))

    # Paint heads LAST inside their own panel cols so petals/bolls never bleed across cut edges!
    for idx, (hx, hy, kind, cols) in enumerate(heads):
        if kind == "bud":
            paint_pixel(c, hx, hy - 1, FLAX_BUD, cols)
            paint_pixel(c, hx - 1, hy, pals[0][2], cols)
            paint_pixel(c, hx + 1, hy, pals[0][1], cols)
        elif kind == "flower":
            if wild or idx % 2 == 0:
                blossom(
                    c,
                    hx,
                    hy,
                    2.1,
                    (72, 114, 180),
                    (118, 168, 228),
                    (186, 220, 250),
                    FLAX_FLOWER_EYE,
                    cols=cols,
                    notched=True,
                )
            else:
                blossom(
                    c,
                    hx,
                    hy,
                    2.0,
                    FLAX_FLOWER_DARK,
                    FLAX_FLOWER_MID,
                    FLAX_FLOWER_LIT,
                    FLAX_FLOWER_EYE,
                    cols=cols,
                    notched=True,
                )
        else:
            paint_pixel(c, hx, hy - 1, FLAX_BOLL_LIT, cols)
            paint_pixel(c, hx - 1, hy, FLAX_BOLL_LIT, cols)
            paint_pixel(c, hx, hy, FLAX_BOLL_MID, cols)
            paint_pixel(c, hx + 1, hy, FLAX_BOLL_DARK, cols)
            paint_pixel(c, hx, hy + 1, FLAX_BOLL_DARK, cols)
            paint_pixel(c, hx - 1, hy + 1, FLAX_BOLL_MID, cols)
    clear_border(c)
    return c


def model(stage: int, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build airy seamless flax models using whole 16-px panels (zero floating bolls, zero X-crosses)."""
    rng = random.Random(f"farming:model:flax:{stage}:{variant}")
    specs = {
        1: (6, 7.6, 4.2, 18, (2.0, 4.6), (-8, 12)),
        2: (7, 7.8, 7.0, 14, (2.0, 4.8), (-8, 14)),
        3: (8, 8.0, 10.4, 7, (2.0, 5.0), (-10, 15)),
        4: (8, 8.0, 12.6, 4, (2.0, 5.0), (-10, 16)),
        5: (9, 8.0, 14.4, 2, (2.0, 5.2), (-10, 16)),
        6: (9, 8.0, 14.8, 2, (2.0, 5.2), (-8, 18)),
    }
    count, w, h, uv_top, radii, pitch = specs[stage]
    return {"sheet": f"plant/crop_flax_{stage}"}, ring_slices(
        "sheet",
        count,
        w,
        h,
        uv_top,
        rng,
        radii=radii,
        pitch_range=pitch,
        panel_mode=True,
    )


def wild_model(mature: bool, variant: int) -> Model:
    """Ring a few tall flowering stalks that stand out from meadow grass."""
    suffix = "" if mature else "_young"
    rng = random.Random(f"farming:model:wild:flax{suffix}:{variant}")
    return {"sheet": f"plant/wild_flax{suffix}"}, ring_slices(
        "sheet",
        6 if mature else 4,
        8.0,
        15.4 if mature else 10.8,
        2 if mature else 8,
        rng,
        radii=(2.0, 5.0),
        pitch_range=(-10, 18),
        panel_mode=True,
    )


def build(out: Output) -> None:
    """Collect the flax."""
    collect_crop(
        out,
        "farming",
        "flax",
        {
            "crop_flax_1": lambda rng: paint_strip(1, False, rng),
            "crop_flax_2": lambda rng: paint_strip(2, False, rng),
            "crop_flax_3": lambda rng: paint_strip(3, False, rng),
            "crop_flax_4": lambda rng: paint_strip(4, False, rng),
            "crop_flax_5": lambda rng: paint_strip(5, False, rng),
            "crop_flax_6": lambda rng: paint_strip(6, False, rng),
            "wild_flax": lambda rng: paint_strip(5, True, rng),
            "wild_flax_young": lambda rng: paint_strip(3, True, rng),
        },
        model,
        wild_model,
    )
