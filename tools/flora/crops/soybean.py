"""Paint and assemble soybeans, planted and wild."""

from __future__ import annotations

import math
import random

import numpy as np
from canvas import RGB, blank_canvas, clear_border, draw_line, paint_pixel, shift
from common import Card, Output

from .parts import blossom, collect_crop, oval_leaf, radial_bush

# Soybean: cool matte emerald trifoliate -> green pods -> warm golden-yellow leaves + tan pods.
SOY_LEAF_DARK: RGB = (48, 86, 40)
SOY_LEAF_MID: RGB = (76, 122, 56)
SOY_LEAF_LIT: RGB = (108, 156, 78)
SOY_FLOWER_PALE: RGB = (232, 224, 240)
SOY_POD_GREEN_DARK: RGB = (78, 118, 42)
SOY_POD_GREEN_LIT: RGB = (138, 182, 74)
SOY_RIPE_DARK: RGB = (128, 102, 40)
SOY_RIPE_MID: RGB = (176, 146, 58)
SOY_RIPE_LIT: RGB = (212, 182, 82)
SOY_POD_DRY_DARK: RGB = (92, 56, 26)
SOY_POD_DRY_MID: RGB = (132, 84, 38)
SOY_POD_DRY_LIT: RGB = (166, 112, 54)


def trifoliate(
    c: np.ndarray,
    ax: float,
    ay: float,
    direction: float,
    scale: float,
    pal: tuple[RGB, RGB, RGB],
    cols: tuple[int, int],
) -> None:
    """Draw a classic soybean trifoliate leaf: one central + two flanking leaflets."""
    base_ang = math.radians(-90.0 + direction * 34.0)
    # Central leaflet extending farthest.
    tx = ax + math.cos(base_ang) * (3.2 * scale)
    ty = ay + math.sin(base_ang) * (3.2 * scale)
    draw_line(c, (ax, ay), (tx, ty), pal[0], columns=cols)
    oval_leaf(
        c,
        tx + math.cos(base_ang) * (1.2 * scale),
        ty + math.sin(base_ang) * (1.2 * scale),
        2.1 * scale,
        1.25 * scale,
        base_ang,
        pal[0],
        pal[1],
        pal[2],
        shift(pal[2], 14),
        cols,
    )
    # Left and right flanking leaflets splayed cleanly.
    for side in (-1, 1):
        ang = base_ang + side * math.radians(56.0)
        lx = ax + math.cos(ang) * (2.2 * scale)
        ly = ay + math.sin(ang) * (2.2 * scale)
        draw_line(c, (ax, ay), (lx, ly), pal[0], columns=cols)
        oval_leaf(
            c,
            lx,
            ly,
            1.7 * scale,
            1.1 * scale,
            ang,
            pal[0],
            pal[1],
            pal[2],
            None,
            cols,
        )


def pod(
    c: np.ndarray,
    x: float,
    y: float,
    side: float,
    dark: RGB,
    mid: RGB,
    lit: RGB,
    cols: tuple[int, int],
) -> None:
    """Draw a plump hanging soybean pod with subtle bean-bulge shading."""
    ex = x + side * 1.6
    ey = y + 4.4
    draw_line(c, (x, y), (ex, ey), dark, columns=cols, radius=0.55)
    for t in (0.28, 0.56, 0.82):
        bx = x + (ex - x) * t
        by = y + (ey - y) * t
        paint_pixel(c, bx, by, lit, cols)
        paint_pixel(c, bx + side * 0.6, by + 0.2, mid, cols)
        paint_pixel(c, bx - side * 0.5, by + 0.3, dark, cols)


def paint_strip(stage: int, wild: bool, rng: random.Random) -> np.ndarray:
    """Paint seamless bushy soybean stems with trifoliate leaves and pods (stages 1-6)."""
    c = blank_canvas()
    ripe = stage == 6 or wild
    pals = (
        (
            (SOY_RIPE_DARK, SOY_RIPE_MID, SOY_RIPE_LIT),
            (shift(SOY_RIPE_DARK, -8), shift(SOY_RIPE_MID, -10), SOY_RIPE_LIT),
        )
        if ripe
        else (
            (SOY_LEAF_DARK, SOY_LEAF_MID, SOY_LEAF_LIT),
            (
                shift(SOY_LEAF_DARK, -6),
                shift(SOY_LEAF_MID, -6),
                shift(SOY_LEAF_LIT, -4),
            ),
        )
    )
    h_range = {
        1: (6.0, 9.0),
        2: (10.0, 14.5),
        3: (16.0, 21.0),
        4: (20.0, 25.5),
        5: (22.5, 28.5),
        6: (23.0, 29.0),
    }[stage]
    if wild:
        h_range = (21.0, 28.5) if stage >= 5 else (14.0, 20.0)
    panels = ((7.5, (1, 15)), (23.5, (17, 31)))
    pods: list[tuple[float, float, float, tuple[int, int]]] = []
    flowers: list[tuple[float, float, tuple[int, int]]] = []
    for idx, (bx, cols) in enumerate(panels):
        pal = pals[idx % len(pals)]
        h = rng.uniform(*h_range)
        sway = rng.uniform(-2.0, 2.0)
        # Slender branching stem.
        draw_line(c, (bx, 31.0), (bx + sway, 31.0 - h), pal[0], columns=cols)
        if stage == 1:
            cx, cy = bx + sway * 0.7, 31.0 - h * 0.65
            oval_leaf(
                c,
                cx - 2.2,
                cy,
                2.0,
                1.2,
                -0.4,
                pal[0],
                pal[1],
                pal[2],
                None,
                cols,
            )
            oval_leaf(
                c,
                cx + 2.2,
                cy,
                2.0,
                1.2,
                0.4,
                pal[0],
                pal[1],
                pal[2],
                None,
                cols,
            )
            continue
        nodes = (
            [(0.55, -0.7), (0.85, 0.7)]
            if stage == 2
            else [(0.36, -0.85), (0.62, 0.85), (0.88, -0.35)]
            if not wild
            else [(0.42, -0.9), (0.72, 0.9), (0.90, -0.2)]
        )
        scale = 0.78 if stage == 2 else 0.95 if not wild else 0.76
        for nt, ndir in nodes:
            nx = bx + sway * nt
            ny = 31.0 - h * nt
            trifoliate(c, nx, ny, ndir, scale, pal, cols)
            if stage == 4 and nt >= 0.35:
                flowers.append((nx - ndir * 0.8, ny + 0.5, cols))
            if stage >= 5 or (wild and stage >= 5):
                pods.append((nx + ndir * 0.9, ny + 0.8, -ndir, cols))
                if stage == 6 or wild:
                    pods.append((nx - ndir * 0.6, ny + 1.4, ndir * 0.8, cols))
    # Paint blossoms and pods LAST so they read sharply against leaves.
    for fx, fy, cols in flowers:
        blossom(
            c,
            fx,
            fy,
            1.3,
            (176, 168, 198),
            SOY_FLOWER_PALE,
            (252, 248, 255),
            (224, 196, 118),
            cols=cols,
            notched=False,
        )
    for x, y, side, cols in pods:
        if ripe:
            pod(
                c,
                x,
                y,
                side,
                SOY_POD_DRY_DARK,
                SOY_POD_DRY_MID,
                SOY_POD_DRY_LIT,
                cols,
            )
        else:
            pod(
                c,
                x,
                y,
                side,
                SOY_POD_GREEN_DARK,
                (104, 152, 56),
                SOY_POD_GREEN_LIT,
                cols,
            )
    clear_border(c)
    return c


def model(stage: int, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build bushy slender-stemmed soybean clumps fanning radially 360 deg (5..12 cards)."""
    rng = random.Random(f"process:model:soybean:{stage}:{variant}")
    specs = {
        1: (5, 7.6, 3.6, 20, (1.5, 4.0), (10, 26)),
        2: (6, 7.8, 5.8, 14, (1.6, 4.2), (12, 28)),
        3: (8, 8.0, 8.2, 8, (1.6, 4.4), (12, 30)),
        4: (9, 8.0, 10.2, 4, (1.6, 4.6), (14, 32)),
        5: (11, 8.0, 11.4, 2, (1.8, 4.8), (16, 34)),
        6: (12, 8.0, 12.2, 2, (1.8, 4.8), (18, 38)),
    }
    count, w, h, uv_top, radii, pitch = specs[stage]
    return {"sheet": f"plant/crop_soybean_{stage}"}, radial_bush(
        "sheet", count, w, h, uv_top, rng, radii=radii, pitch_range=pitch
    )


def wild_model(mature: bool, variant: int) -> tuple[dict[str, str], list[Card]]:
    """Build sparser, leaning wild soybean bush visible by golden-tan pods in grass."""
    rng = random.Random(f"process:model:wild:soybean:{mature}:{variant}")
    name = "plant/wild_soybean" if mature else "plant/wild_soybean_young"
    return {"sheet": name}, radial_bush(
        "sheet",
        8 if mature else 5,
        8.0,
        11.8 if mature else 6.8,
        2 if mature else 10,
        rng,
        radii=(1.8, 4.8),
        pitch_range=(20, 44) if mature else (14, 32),
    )


def build(out: Output) -> None:
    """Collect the soybean."""
    collect_crop(
        out,
        "process",
        "soybean",
        {
            "crop_soybean_1": lambda rng: paint_strip(1, False, rng),
            "crop_soybean_2": lambda rng: paint_strip(2, False, rng),
            "crop_soybean_3": lambda rng: paint_strip(3, False, rng),
            "crop_soybean_4": lambda rng: paint_strip(4, False, rng),
            "crop_soybean_5": lambda rng: paint_strip(5, False, rng),
            "crop_soybean_6": lambda rng: paint_strip(6, False, rng),
            "wild_soybean": lambda rng: paint_strip(6, True, rng),
            "wild_soybean_young": lambda rng: paint_strip(3, True, rng),
        },
        model,
        wild_model,
    )
