"""Paint and assemble grain, planted and wild, and the withered plant of every crop."""

from __future__ import annotations

import math
import random

import numpy as np
from canvas import RGB, blank_canvas, clear_border, draw_line, paint_pixel, shift
from common import Card, Output

from .parts import VARIANTS, Model, collect_crop, ring_slices

# Grain: slender shoots -> pale lime ears -> heavy golden-amber bowing wheat.
GRAIN_SHOOT_MID: RGB = (102, 142, 62)

# Dead crop: muted ash-brown lodged dry stalks.
DEAD_DARK: RGB = (96, 84, 68)
DEAD_MID: RGB = (134, 118, 96)
DEAD_LIT: RGB = (166, 150, 124)


def paint_strip(
    mode: str,
    h_lo: float,
    h_hi: float,
    ear_len: float,
    droop: float,
    rng: random.Random,
) -> np.ndarray:
    """Paint a lush seamless strip of curved grain stalks + leaves + optional ears (like grass-tall)."""
    c = blank_canvas()
    if mode == "ripe":
        pals = [
            ((156, 120, 52), (192, 154, 68), (222, 186, 92)),
            ((142, 108, 46), (176, 138, 60), (208, 172, 82)),
            ((168, 132, 58), (206, 168, 76), (236, 200, 102)),
        ]
        ear_pal = ((166, 118, 42), (212, 162, 62), (240, 202, 106), (236, 212, 134))
        awns = True
    elif mode == "wild":
        pals = [
            ((132, 122, 72), (168, 156, 94), (204, 190, 122)),
            ((116, 108, 64), (154, 144, 86), (192, 180, 114)),
        ]
        ear_pal = (
            (162, 136, 72),
            (214, 188, 112),
            (246, 228, 166),
            (248, 236, 186),
        )
        awns = True
    elif mode == "unripe5":
        pals = [
            ((60, 96, 38), (88, 132, 52), (124, 166, 72)),
            ((52, 84, 34), (78, 120, 48), (112, 152, 66)),
        ]
        ear_pal = ((118, 142, 62), (166, 186, 92), (198, 214, 120), (186, 204, 114))
        awns = False
    elif mode == "unripe4":
        pals = [
            ((60, 96, 38), (88, 132, 52), (124, 166, 72)),
            ((52, 84, 34), (78, 120, 48), (112, 152, 66)),
        ]
        ear_pal = ((102, 134, 56), (144, 174, 78), (176, 198, 98), (176, 198, 98))
        awns = False
    else:
        pals = [
            ((62, 98, 40), (92, 136, 54), (128, 170, 74)),
            ((54, 86, 36), (82, 124, 50), (118, 158, 68)),
        ]
        ear_pal = ((102, 134, 56), (144, 174, 78), (176, 198, 98), (176, 198, 98))
        awns = False

    # Two clean 16-px stem panels (cols 0..15 and 16..31) keep every stalk & ear intact when sliced.
    stalks = []
    panel_xs = (3.2, 6.2, 9.2, 12.2, 19.2, 22.2, 25.2, 28.2)
    for idx, bx in enumerate(panel_xs):
        bx_j = bx + rng.uniform(-0.6, 0.6)
        h = rng.uniform(h_lo, h_hi)
        bend = rng.uniform(-0.10, 0.10)
        curve = rng.uniform(-0.005, 0.005)
        pal = pals[(idx + rng.randrange(len(pals))) % len(pals)]
        stalks.append(
            (
                sum(pal[1]),
                idx,
                bx_j,
                h,
                bend,
                curve,
                pal,
                (1, 15) if idx < 4 else (17, 31),
            )
        )
    # Dark stalks behind, bright sunlit stalks in front (flora/plants.py signature!).
    stalks.sort(key=lambda t: t[0])

    for _, idx, bx, h, bend, curve, pal, cols in stalks:
        steps = max(5, round(h))
        pts: list[tuple[float, float]] = []
        bow_dir = 1.0 if (bend >= 0 if droop < 0.5 else idx % 2 == 0) else -1.0
        for s in range(steps + 1):
            t = s / steps
            sx = (
                bx
                + bend * s
                + curve * s * s
                + bow_dir * droop * (max(0.0, t - 0.52) ** 2.0) * 10.0
            )
            sy = 31.0 - h * t + droop * (max(0.0, t - 0.58) ** 2.05) * 9.0
            pts.append((sx, sy))
            is_node = s in (7, 14, 21) and s < steps - 3
            col = (
                shift(pal[0], -16)
                if is_node
                else pal[2]
                if t > 0.72
                else pal[1]
                if t > 0.28
                else pal[0]
            )
            paint_pixel(c, sx, sy, col, cols)
            if s == max(3, int(steps * rng.uniform(0.28, 0.52))) and h >= 9.0:
                side = -1 if idx % 2 == 0 else 1
                blen = rng.uniform(2.6, 4.2)
                for k in range(1, int(blen) + 1):
                    bt = k / blen
                    paint_pixel(
                        c,
                        sx + side * k,
                        sy - 2.0 * math.sin(bt * math.pi * 0.7) + bt * 0.8,
                        pal[2] if bt > 0.5 else pal[1],
                        cols,
                    )

        if ear_len > 0 and len(pts) >= 5:
            e_count = max(3, int(ear_len))
            e_pts = pts[len(pts) - e_count :]
            for ei, (ex, ey) in enumerate(e_pts):
                et = ei / max(1, len(e_pts) - 1)
                paint_pixel(c, ex, ey, ear_pal[2] if ei % 2 == 0 else ear_pal[1], cols)
                if 0.14 <= et <= 0.84:
                    paint_pixel(
                        c,
                        ex - 0.9,
                        ey,
                        ear_pal[2] if ei % 2 == 1 else ear_pal[1],
                        cols,
                    )
                    paint_pixel(
                        c,
                        ex + 0.9,
                        ey,
                        ear_pal[0] if ei % 2 == 0 else ear_pal[1],
                        cols,
                    )
                if awns and ei % 2 == 0 and et > 0.25:
                    draw_line(
                        c,
                        (ex, ey),
                        (
                            ex + bow_dir * rng.uniform(1.0, 1.8),
                            ey - rng.uniform(1.2, 2.2),
                        ),
                        ear_pal[3],
                        columns=cols,
                    )
    clear_border(c)
    return c


def paint_dead(rng: random.Random) -> np.ndarray:
    """Paint varied withered, bent, snapped ash-brown stalks seamlessly rooted on soil."""
    c = blank_canvas()
    for bx in (4, 9, 14, 19, 24, 28):
        side = -1 if rng.random() < 0.5 else 1
        reach = rng.uniform(5.5, 9.5) * side
        peak = rng.uniform(7.5, 13.5)
        prev = (float(bx), 31.0)
        for i in range(1, 10):
            t = i / 9.0
            x = bx + reach * t
            y = min(
                31.0,
                31.0
                - peak * math.sin(t * math.pi * 0.86)
                + (t * t * 3.8 if t > 0.5 else 0.0),
            )
            col = DEAD_LIT if t < 0.35 else DEAD_MID if t < 0.70 else DEAD_DARK
            draw_line(c, prev, (x, y), col)
            prev = (x, y)
    clear_border(c)
    return c


def model(stage: int, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build lush seamless grain models using whole 16-px panels (zero sliced ears, zero X-crosses)."""
    rng = random.Random(f"farming:model:grain:{stage}:{variant}")
    specs = {
        1: (6, 7.6, 4.4, 18, (2.2, 4.8), (-8, 12)),
        2: (7, 7.8, 7.4, 12, (2.2, 5.0), (-8, 14)),
        3: (8, 8.0, 10.6, 6, (2.2, 5.2), (-10, 15)),
        4: (8, 8.0, 13.0, 3, (2.2, 5.4), (-8, 14)),
        5: (9, 8.0, 14.8, 2, (2.2, 5.5), (-8, 14)),
        6: (10, 8.0, 15.8, 1, (2.2, 5.6), (-6, 18)),
    }
    count, w, h, uv_top, radii, pitch = specs[stage]
    return {"sheet": f"plant/crop_grain_{stage}"}, ring_slices(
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


def dead_model(variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build collapsed withered ash-brown dead-crop ring (7 low-leaning cards <= 12)."""
    rng = random.Random(f"farming:model:dead:{variant}")
    return {"sheet": "plant/crop_dead"}, ring_slices(
        "sheet", 7, 6.8, 6.8, 14, rng, radii=(1.8, 4.4), pitch_range=(18, 42)
    )


def wild_model(mature: bool, variant: int) -> Model:
    """Ring a few tall stalks that stand out from meadow grass."""
    suffix = "" if mature else "_young"
    rng = random.Random(f"farming:model:wild:grain{suffix}:{variant}")
    return {"sheet": f"plant/wild_grain{suffix}"}, ring_slices(
        "sheet",
        6 if mature else 4,
        8.0,
        16.0 if mature else 11.2,
        2 if mature else 8,
        rng,
        radii=(2.0, 5.0),
        pitch_range=(-8, 18),
        panel_mode=True,
    )


def build(out: Output) -> None:
    """Collect the grain, and the withered plant that every crop turns into."""
    collect_crop(
        out,
        "farming",
        "grain",
        {
            "crop_grain_1": lambda rng: paint_strip("young", 5.5, 9.0, 0.0, 0.0, rng),
            "crop_grain_2": lambda rng: paint_strip("young", 11.0, 15.5, 0.0, 0.0, rng),
            "crop_grain_3": lambda rng: paint_strip("young", 17.5, 22.0, 0.0, 0.0, rng),
            "crop_grain_4": lambda rng: paint_strip(
                "unripe4", 22.0, 26.5, 5.0, 0.0, rng
            ),
            "crop_grain_5": lambda rng: paint_strip(
                "unripe5", 25.0, 29.5, 7.5, 0.0, rng
            ),
            "crop_grain_6": lambda rng: paint_strip("ripe", 26.0, 30.2, 9.0, 0.52, rng),
            "crop_dead": paint_dead,
            "wild_grain": lambda rng: paint_strip("wild", 25.0, 30.5, 8.2, 0.46, rng),
            "wild_grain_young": lambda rng: paint_strip(
                "young", 15.0, 21.5, 0.0, 0.0, rng
            ),
        },
        model,
        wild_model,
    )
    for variant in VARIANTS:
        out.model(f"crop-dead-{variant}", *dead_model(variant))
