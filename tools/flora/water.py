#!/usr/bin/env -S uv run python
"""Generate pixel-art textures and card models for Voxelith's seven freshwater plants.

Plants generated into assets/content/base/:
  - Stems (3 variants + 3 matching tips): milfoil, pondweed, hornwort
  - Tuft (3 variants): tape-grass
  - Mat (3 variants): stonewort
  - Floating (3 variants, Y = 0 is water surface): water-crowfoot
  - Shore (3 variants, 40-44 units tall): papyrus

All textures are 32x32 RGBA with hard 0/255 alpha and no biome tinting. Every stalk
or tuft root is placed off block centre so neighbouring plants blend naturally without
forming a big cross through (8, 8). Only narrow individual stems use two crossed strips
to read as round stalks.
"""

import json
import math
import random

import numpy as np
from pack import (
    PACK,
    clear_border,
    flat_card,
    make_card,
    new_canvas,
    px,
    save_tex,
    upright,
    write_model,
)
from PIL import Image

MODELS = PACK / "models"


# ---------------------------------------------------------------------------
# Palettes (calibrated slightly brighter than land flora for murky water)
# ---------------------------------------------------------------------------

# Spiked watermilfoil: dull olive-brown-red 1px stem tucked beneath airy grey-green feathery whorls.
MILFOIL_STEM = ((72, 62, 54), (92, 74, 62), (108, 86, 72))
MILFOIL_LEAF: tuple[tuple[int, int, int], ...] = (
    (72, 108, 94),
    (96, 134, 116),
    (122, 158, 138),
    (148, 182, 160),
    (174, 202, 180),
)

# Shining pondweed: warm olive stem with luminous translucent yellow-green oval leaves and light rib.
PONDWEED_STEM = ((106, 128, 50), (136, 158, 66), (168, 188, 86))
PONDWEED_LEAF = (
    (70, 112, 32),
    (106, 154, 44),
    (146, 194, 58),
    (184, 224, 90),
    (216, 240, 146),
)

# Hornwort: richer deep pine/emerald bottle brush, densest and brighter at the rounded crown.
HORNWORT_STEM = ((30, 62, 38), (44, 84, 50), (64, 110, 64))
HORNWORT_LEAF: tuple[tuple[int, int, int], ...] = (
    (36, 74, 42),
    (54, 104, 56),
    (78, 136, 72),
    (108, 168, 90),
    (142, 196, 116),
)

# Tape-grass: rich translucent water-meadow green ribbon blades (not pastel neon).
TAPE_PAL = (
    (40, 86, 38),
    (62, 122, 50),
    (90, 158, 66),
    (126, 190, 88),
    (162, 214, 114),
)

# Stonewort: living moss-to-olive branched carpet with paler yellow-green tips and dark bases.
STONEWORT_PAL: tuple[tuple[int, int, int], ...] = (
    (52, 84, 40),
    (76, 118, 52),
    (104, 150, 64),
    (138, 182, 82),
    (178, 212, 108),
)

# Water-crowfoot: surface-lit emerald-olive leaves, creamy white blossoms, golden eyes, fine submerged threads.
CROWFOOT_LEAF = (
    (46, 82, 36),
    (72, 118, 48),
    (100, 150, 64),
    (132, 180, 82),
)
CROWFOOT_STALK = ((44, 74, 40), (66, 104, 54), (92, 134, 70))
CROWFOOT_PETAL = ((196, 204, 194), (234, 238, 230), (252, 252, 246))
CROWFOOT_EYE = ((192, 136, 24), (232, 184, 44), (250, 218, 86))

# Papyrus: deep slightly olive-green culms and 1px fountain rays; only outermost tips straw yellow.
PAPYRUS_CULM = ((44, 72, 32), (62, 98, 42), (82, 122, 54))
PAPYRUS_BRACT = ((68, 66, 38), (88, 84, 48), (108, 100, 58))
PAPYRUS_RAY = (
    (48, 78, 34),
    (66, 104, 44),
    (86, 128, 56),
    (108, 148, 68),
    (188, 170, 86),
)


# ---------------------------------------------------------------------------
# Pixel and geometry helpers
# ---------------------------------------------------------------------------


def draw_line(img, x0, y0, x1, y1, rgb):
    """Draw a pixel line from (x0, y0) to (x1, y1)."""
    steps = max(1, math.ceil(math.hypot(x1 - x0, y1 - y0) * 1.5))
    for i in range(steps + 1):
        t = i / steps
        px(img, x0 + (x1 - x0) * t, y0 + (y1 - y0) * t, rgb)


def rotation_matrix(rx, ry, rz):
    """Compute the engine rotation matrix: roll Z, then pitch X, then yaw Y (degrees)."""
    ax, ay, az = (math.radians(v) for v in (rx, ry, rz))
    mx = np.array(
        [
            [1.0, 0.0, 0.0],
            [0.0, math.cos(ax), -math.sin(ax)],
            [0.0, math.sin(ax), math.cos(ax)],
        ]
    )
    my = np.array(
        [
            [math.cos(ay), 0.0, math.sin(ay)],
            [0.0, 1.0, 0.0],
            [-math.sin(ay), 0.0, math.cos(ay)],
        ]
    )
    mz = np.array(
        [
            [math.cos(az), -math.sin(az), 0.0],
            [math.sin(az), math.cos(az), 0.0],
            [0.0, 0.0, 1.0],
        ]
    )
    return my @ mx @ mz


def rotate_point(pt, pivot, rotate):
    """Rotate one 3D point around pivot using the engine rotation order."""
    p = np.asarray(pivot, dtype=float)
    return (rotation_matrix(*rotate) @ (np.asarray(pt, dtype=float) - p) + p).tolist()


# ---------------------------------------------------------------------------
# Stem helpers (two 15-pixel-wide exact-centre slots per 32x32 sheet)
# ---------------------------------------------------------------------------

# Slot 0 spans cols [0..14] with exact centre col 7; slot 1 spans [16..30] with centre col 23.
STEM_SLOTS = ((0, 15, 7), (16, 31, 23))
STEM_CARD_WIDTH = 7.5  # 15 pixels at exactly 2 pixels per unit
# Each of the four stalks of a stem has its own seed, so no two look alike.
STALK_SEEDS = (1, 7, 13, 27)


def close_joints(img, slot, rgb, tip_row):
    """Leave only the stem in the rows that meet the next link."""
    left, right, centre = STEM_SLOTS[slot]
    for row in (0, 31) if tip_row is None else (31,):
        img[row, left:right] = 0
        px(img, centre, row, rgb)


def paint_milfoil_stalk(img, stalk, base, tip_row=None):
    """Paint one feathery watermilfoil stalk into a 15px slot; seamless when tip_row is None.

    The dull brown-red central stem stays strictly 1 px wide and is partially covered by
    grey-green whorl collars so the foliage dominates. Each stalk slot uses its own whorl
    spacing so neighbouring stalks do not form horizontal stripes.
    """
    slot, seed = stalk % 2, base + STALK_SEEDS[stalk]
    rng = random.Random(seed)
    x0, x1, cx = STEM_SLOTS[slot]
    bounds = (x0, x1)
    top = 0 if tip_row is None else tip_row

    # Strictly 1 px dull brown-red stalk running exact vertical centre for seamless joins.
    for y in range(top, 32):
        tone = (
            0 if (y % 4 == 0) else (2 if (tip_row is not None and y < top + 5) else 1)
        )
        px(img, cx, y, MILFOIL_STEM[tone], bounds)

    # Distinct per-stalk whorl spacing keyed off seed so neighbours never line up horizontally.
    mid_patterns = (
        [2, 6, 9, 13, 17, 20, 24, 28],
        [3, 8, 12, 17, 21, 26, 30],
        [2, 5, 10, 14, 18, 23, 27],
        [4, 8, 12, 16, 20, 24, 28],
    )
    if tip_row is None:
        whorl_rows = mid_patterns[seed % len(mid_patterns)]
    else:
        step_a = 3 if (seed % 2 == 0) else 4
        step_b = 4 if step_a == 3 else 3
        whorl_rows = []
        ry_cur = 29 - (seed % 3)
        toggle = False
        while ry_cur >= top + 2:
            whorl_rows.append(ry_cur)
            ry_cur -= step_a if toggle else step_b
            toggle = not toggle
        if whorl_rows and whorl_rows[-1] - top >= 4:
            whorl_rows.append(top + 3)

    for idx, ry in enumerate(whorl_rows):
        t = (31 - ry) / max(1, 31 - top)
        if tip_row is None:
            reach = rng.choice((4, 5, 6)) if idx % 2 == 0 else rng.choice((3, 4, 5))
            bright = 0
        else:
            reach = max(2, round(5.0 - 2.4 * (t**1.2)))
            bright = 1 if t > 0.68 else 0

        # Wrap grey-green foliage across the centre stalk on every whorl so red stays subtle.
        px(
            img,
            cx,
            ry,
            MILFOIL_LEAF[min(4, bright + (1 if idx % 2 == 0 else 0))],
            bounds,
        )
        if ry + 1 <= 30:
            px(img, cx, ry + 1, MILFOIL_LEAF[min(4, bright)], bounds)
        if idx % 2 == 0 and ry - 1 >= top + 1:
            px(img, cx, ry - 1, MILFOIL_LEAF[min(4, bright + 1)], bounds)

        for side in (-1, 1):
            r_side = max(2, reach + rng.choice((-1, 0, 0, 1)))
            if tip_row is not None and ry <= top + 3:
                r_side = min(r_side, 2)
            for d in range(1, r_side + 1):
                frac = d / r_side
                dy = 1 if (d >= 4 and (tip_row is None or t < 0.65)) else 0
                col_idx = min(
                    4,
                    bright
                    + (0 if d == 1 else (1 if frac < 0.6 else 2 if frac < 0.9 else 3)),
                )
                px(img, cx + side * d, ry + dy, MILFOIL_LEAF[col_idx], bounds)
                if d in (2, 4) and rng.random() < (0.60 if tip_row is None else 0.50):
                    pin_dy = -1 if (idx + d) % 2 == 0 else 1
                    if top + 1 <= ry + dy + pin_dy <= 30:
                        px(
                            img,
                            cx + side * d,
                            ry + dy + pin_dy,
                            MILFOIL_LEAF[min(4, col_idx + 1)],
                            bounds,
                        )

    if tip_row is not None:
        # Open feathery apex covering the tip of the stalk.
        for dx, dy, ci in (
            (0, 0, 4),
            (-1, 1, 3),
            (0, 1, 3),
            (1, 1, 3),
            (-2, 2, 2),
            (2, 2, 3),
        ):
            px(img, cx + dx, top + dy, MILFOIL_LEAF[ci], bounds)

    # Guarantee clean exact-column seamless end pixels on rows 0 and 31.
    close_joints(img, slot, MILFOIL_STEM[1], tip_row)


def draw_oval_pondweed_leaf(
    img, cx, sy, side, length, angle_up, bounds, tip_bright=False
):
    """Draw one broad translucent oval pondweed leaf (2-3 px belly, up to 3 units long) with light rib."""
    ca = math.cos(angle_up)
    sa = -math.sin(angle_up)  # negative Y is up
    px_n, py_n = -sa * side, ca * side

    n = max(5, round(length * 1.8))
    for i in range(n + 1):
        u = i / n
        droop = 1.05 * (u**2.0)
        mx = cx + side * (1.0 + u * length * ca)
        my = sy + u * length * sa + droop

        # Fuller oval profile: 1 px petiole/base, 3 px rounded belly, tapering cleanly to 1 px tip.
        if 0.14 <= u <= 0.84:
            half_w = 1.55 if (0.28 <= u <= 0.72 and length >= 4.2) else 0.95
        else:
            half_w = 0.0

        rib_tone = 4 if (tip_bright or u > 0.42) else 3
        edge_lo = 1 if tip_bright else 0
        edge_hi = 3 if tip_bright else 2

        if half_w > 0.0:
            px(img, mx + px_n, my - abs(py_n), PONDWEED_LEAF[edge_hi], bounds)
            px(img, mx - px_n, my + abs(py_n), PONDWEED_LEAF[edge_lo], bounds)
            if half_w > 1.4 and 0.42 <= u <= 0.62:
                px(
                    img,
                    mx + px_n * 1.4,
                    my - abs(py_n) * 1.2,
                    PONDWEED_LEAF[edge_hi],
                    bounds,
                )
        # Keep the luminous pale midrib crisp down the entire centre of the oval blade.
        px(img, mx, my, PONDWEED_LEAF[rib_tone], bounds)


def paint_pondweed_stalk(img, stalk, base, tip_row=None):
    """Paint one shining pondweed stalk with alternating broad oval leaves and light ribs."""
    slot, seed, phase = stalk % 2, base + STALK_SEEDS[stalk], (0, 2, 1, 3)[stalk]
    rng = random.Random(seed)
    x0, x1, cx = STEM_SLOTS[slot]
    bounds = (x0, x1)
    top = 0 if tip_row is None else tip_row

    for y in range(top, 32):
        tone = (
            0 if (y % 6 == 0) else (2 if (tip_row is not None and y < top + 6) else 1)
        )
        px(img, cx, y, PONDWEED_STEM[tone], bounds)

    if tip_row is None:
        spaced = []
        for ry in [
            2 + phase,
            7 + phase,
            12 + phase,
            17 + phase,
            22 + phase,
            27 + phase,
        ]:
            ry = ((ry - 2) % 28) + 2
            if all(abs(ry - prev) >= 4 for prev in spaced):
                spaced.append(ry)
        node_rows = sorted(spaced)
    else:
        node_rows = list(range(29 - (phase % 3), top + 3, -5))

    for idx, ry in enumerate(node_rows):
        t = (31 - ry) / max(1, 31 - top)
        side = -1 if (idx + phase) % 2 == 0 else 1
        if tip_row is None:
            length = rng.uniform(5.0, 5.8)  # 2.5 to 2.9 units long
            angle_up = rng.uniform(0.38, 0.68)
            tip_bright = False
        else:
            length = max(3.2, rng.uniform(4.8, 5.6) * (1.0 - 0.34 * (t**1.3)))
            angle_up = rng.uniform(0.48, 0.85) + 0.22 * t
            tip_bright = t > 0.55
        # Tiny node dot marks where the broad leaf clasps the translucent stem.
        px(img, cx, ry, PONDWEED_STEM[2], bounds)
        draw_oval_pondweed_leaf(
            img, cx, ry, side, length, angle_up, bounds, tip_bright=tip_bright
        )

    if tip_row is not None:
        # Asymmetric furled luminous young leaf crown.
        first_side = -1 if (phase % 2 == 0) else 1
        draw_oval_pondweed_leaf(
            img, cx, top + 4, first_side, 3.6, 0.96, bounds, tip_bright=True
        )
        draw_oval_pondweed_leaf(
            img, cx, top + 2, -first_side, 3.0, 1.12, bounds, tip_bright=True
        )
        px(img, cx, top, PONDWEED_LEAF[4], bounds)
        px(img, cx, top + 1, PONDWEED_LEAF[3], bounds)

    close_joints(img, slot, PONDWEED_STEM[1], tip_row)


def paint_hornwort_stalk(img, stalk, base, tip_row=None):
    """Paint one dark-green bottle-brush hornwort stalk, densest at a softly rounded crown."""
    slot, seed = stalk % 2, base + STALK_SEEDS[stalk]
    rng = random.Random(seed)
    x0, x1, cx = STEM_SLOTS[slot]
    bounds = (x0, x1)
    top = 0 if tip_row is None else tip_row

    for y in range(top, 32):
        tone = (
            0 if (y % 4 == 0) else (2 if (tip_row is not None and y < top + 7) else 1)
        )
        px(img, cx, y, HORNWORT_STEM[tone], bounds)

    if tip_row is None:
        whorl_rows = [2, 5, 8, 11, 14, 17, 20, 23, 26, 29]
    else:
        # Pack whorls tighter in the upper crown while leaving fine bristle notches at the edge.
        whorl_rows = []
        y = 30
        while y >= top + 2:
            t = (31 - y) / max(1, 31 - top)
            whorl_rows.append(y)
            y -= 2 if t > 0.42 else 3

    for idx, ry in enumerate(whorl_rows):
        t = (31 - ry) / max(1, 31 - top)
        if tip_row is None:
            reach = rng.choice((4, 5, 5, 6)) if idx % 2 == 0 else rng.choice((3, 4, 5))
            boost = 0
        else:
            dist_top = ry - top
            # Soft rounded bottle-brush taper near the apex (never a squared flat top!).
            if dist_top <= 2:
                reach = 2
            elif dist_top <= 4:
                reach = 3
            elif dist_top <= 7:
                reach = 5
            else:
                reach = 5 if idx % 2 == 0 else 4
            boost = 1 if t > 0.62 else 0

        for side in (-1, 1):
            # Vary left/right tips by +-1 px so silhouettes feel ragged and bristly, never rectangular.
            r_side = max(1, min(6, reach + rng.choice((-1, -1, 0, 1))))
            if tip_row is not None and (ry - top) <= 3:
                r_side = min(r_side, 3)
            for d in range(1, r_side + 1):
                frac = d / r_side
                dy = -round(frac * (1.8 if tip_row is not None and t > 0.45 else 1.25))
                # Keep lower mid-stem richer dark pine so lit bottle-brush crowns pop underwater.
                if tip_row is None and d == 1:
                    ci = 0
                else:
                    ci = min(
                        4,
                        boost
                        + (
                            0
                            if d == 1
                            else (1 if frac < 0.52 else 2 if frac < 0.82 else 3)
                        ),
                    )
                px(img, cx + side * d, ry + dy, HORNWORT_LEAF[ci], bounds)
                # Forked interior bristles give bottle-brush fullness without flattening outer edges.
                if (
                    d in (2, 3)
                    and d < r_side
                    and ((idx + d) % 2 == 0 or (tip_row is not None and t > 0.52))
                ) and top + 1 <= ry + dy + 1 <= 30:
                    px(
                        img,
                        cx + side * d,
                        ry + dy + 1,
                        HORNWORT_LEAF[max(0, ci - 1)],
                        bounds,
                    )
                if (
                    tip_row is not None
                    and t > 0.60
                    and d in (2, 3)
                    and d < r_side
                    and ry + dy - 1 >= top + 1
                ):
                    px(
                        img,
                        cx + side * d,
                        ry + dy - 1,
                        HORNWORT_LEAF[min(4, ci + 1)],
                        bounds,
                    )

    if tip_row is not None:
        # Feathered upward-pointing bottle-brush tuft tapering cleanly to 1 px at top.
        for dx, dy, ci in (
            (0, 0, 4),
            (-1, 1, 4),
            (0, 1, 3),
            (1, 1, 4),
            (-2, 2, 3),
            (2, 2, 3),
            (-1, 2, 3),
            (1, 2, 3),
        ):
            px(img, cx + dx, top + dy, HORNWORT_LEAF[ci], bounds)

    close_joints(img, slot, HORNWORT_STEM[1], tip_row)


# Each plant has four stalks on two sheets, and tips that end in these rows
STEMS = (
    ("milfoil", paint_milfoil_stalk, 100, (6, 12, 9, 15)),
    ("pondweed", paint_pondweed_stalk, 300, (4, 11, 7, 14)),
    ("hornwort", paint_hornwort_stalk, 500, (7, 14, 10, 16)),
)


def make_stem_textures():
    """Paint the stalks of every stem and the matching tips."""
    for name, paint, seed, tips in STEMS:
        for part, base, rows in (
            ("stem", seed, (None,) * 4),
            ("tip", seed + 100, tips),
        ):
            for sheet, stalks in (("a", (0, 1)), ("b", (2, 3))):
                img = new_canvas()
                for stalk in stalks:
                    paint(img, stalk, base, rows[stalk])
                save_tex(img, f"{name}_{part}_{sheet}")


# ---------------------------------------------------------------------------
# Tape-grass, stonewort, water-crowfoot, and papyrus textures
# ---------------------------------------------------------------------------


def paint_tape_grass_sheet(seed):
    """Paint slender gracefully curving fresh-green ribbon blades (1-2 px wide, trailing rightward)."""
    rng = random.Random(seed)
    img = new_canvas()
    # Contrasting tone_bias values keep neighbouring ribbons distinct inside dense meadows.
    specs = [
        (2.5, 9, 2.0, 7.2, 0),
        (8.0, 1, 2.0, 9.5, 2),
        (14.5, 5, 2.0, 8.2, 0),
        (20.5, 12, 1.0, 6.2, 1),
        (25.5, 16, 1.0, 4.8, 0),
    ]
    for bx, top_y, base_w, curve, tone_bias in specs:
        steps = 31 - top_y
        bx_j = bx + rng.uniform(-0.7, 0.7)
        curve_j = curve + rng.uniform(-0.8, 0.9)
        for i in range(steps + 1):
            t = i / max(1, steps)
            y = 31 - i
            x = bx_j + curve_j * (t**1.85) + 0.55 * math.sin(t * 3.8 + bx)
            w = 1 if (t > 0.52 or base_w < 1.5) else 2
            body_idx = min(
                3, max(0, tone_bias + (0 if t < 0.30 else 1 if t < 0.70 else 2))
            )
            hi_idx = min(4, body_idx + 1)
            if w == 1:
                px(img, x, y, TAPE_PAL[min(4, hi_idx)])
            else:
                px(img, x, y, TAPE_PAL[body_idx])
                px(img, x + 1, y, TAPE_PAL[hi_idx])
    clear_border(img)
    return img


def draw_stonewort_branch(img, x0, y0, length, angle, depth, rng):
    """Recursively draw readable moss-olive stonewort forks with dark bases and yellow-green tips."""
    if depth <= 0 or length < 2.6:
        return
    ca, sa = math.cos(angle), math.sin(angle)
    px_n, py_n = -sa, ca
    steps = max(2, round(length * 1.4))
    for i in range(steps + 1):
        t = i / steps
        bx = x0 + ca * length * t
        by = y0 + sa * length * t
        # Darker moss base rising cleanly to olive mid-forks and paler yellow-green growing tips.
        if depth == 1 and t > 0.55:
            ci = 4
        elif depth == 1:
            ci = 3
        elif by > 24 or (depth >= 3 and t < 0.5):
            ci = 0
        elif by > 16:
            ci = 1 if t < 0.55 else 2
        else:
            ci = 2 if t < 0.65 else 3
        px(img, bx, by, STONEWORT_PAL[ci])
        # Taper the dark 2px base smoothly into a 1px olive stem (no abrupt flat rectangle step).
        if depth >= 3 and t < 0.42:
            px(
                img,
                bx + px_n * 0.9,
                by + py_n * 0.9,
                STONEWORT_PAL[0 if t < 0.25 else 1],
            )
        # Small readable forked whorl spurs at branch joints.
        if i == steps and depth >= 2:
            for s in (-1, 1):
                px(img, bx + s * px_n, by + s * py_n, STONEWORT_PAL[min(4, ci + 1)])

    end_x = x0 + ca * length
    end_y = y0 + sa * length
    spread = rng.uniform(0.42, 0.66)
    draw_stonewort_branch(
        img, end_x, end_y, length * 0.70, angle - spread, depth - 1, rng
    )
    draw_stonewort_branch(
        img, end_x, end_y, length * 0.68, angle + spread, depth - 1, rng
    )


def paint_stonewort_upright(seed):
    """Paint distinct upright moss-green stonewort tufts with readable forks and bare gaps."""
    rng = random.Random(seed)
    img = new_canvas()
    # Two clear, readable forked clumps with bare gravel space between them (never noisy fuzz).
    roots = [
        (7.5, -math.pi / 2 - 0.10, 12.2),
        (16.0, -math.pi / 2 + 0.06, 13.8),
        (24.0, -math.pi / 2 + 0.14, 10.6),
    ]
    for rx, ang, length in roots:
        draw_stonewort_branch(img, rx, 31, length, ang, 3, rng)
    # Brighten the very outermost growing tips with pale yellow-green so they catch water light.
    for y in range(1, 20):
        for x in range(1, 31):
            if img[y, x, 3] == 255 and img[y - 1, x, 3] == 0:
                px(img, x, y, STONEWORT_PAL[4])
    clear_border(img)
    return img


def paint_stonewort_mat(seed):
    """Paint an open radial moss-olive stonewort tuft base with clear dark-to-light forks."""
    rng = random.Random(seed)
    img = new_canvas()
    cx, cy = 15.5, 15.5
    for i in range(5):
        ang = i * math.tau / 5.0 + rng.uniform(-0.20, 0.20)
        ox = cx + math.cos(ang) * 1.4
        oy = cy + math.sin(ang) * 1.4
        draw_stonewort_branch(img, ox, oy, rng.uniform(5.8, 7.6), ang, 2, rng)
    # Darken centre hub so the tuft reads anchored on gravel from above.
    for dx, dy in ((0, 0), (-1, 0), (1, 0), (0, -1), (0, 1)):
        px(img, cx + dx, cy + dy, STONEWORT_PAL[0])
    clear_border(img, left=True, right=True, bottom=True)
    return img


def draw_crowfoot_leaf(img, cx, cy, radius, rot, shade_shift=0):
    """Draw one delicate 3-lobed notched water-crowfoot floating leaf."""
    ri = math.ceil(radius) + 1
    for dy in range(-ri, ri + 1):
        for dx in range(-ri, ri + 1):
            d = math.hypot(dx, dy)
            ang = math.atan2(dy, dx) - rot
            # Leave a crisp basal sinus notch and 3 gentle scalloped lobes.
            a_wrap = math.atan2(math.sin(ang), math.cos(ang))
            if abs(a_wrap) > 2.45 and d > 0.8:
                continue
            lobe_r = radius * (0.76 + 0.24 * math.cos(a_wrap * 3.0))
            if d <= lobe_r:
                if d > lobe_r - 0.9:
                    ci = max(0, shade_shift)
                elif (-dx - dy) > 0.8:
                    ci = min(3, 2 + shade_shift)
                elif d < radius * 0.38:
                    ci = 3 if shade_shift >= 0 else 2
                else:
                    ci = min(3, max(0, 1 + shade_shift))
                px(img, cx + dx, cy + dy, CROWFOOT_LEAF[ci])


def draw_crowfoot_blossom(img, cx, cy, radius=2.3):
    """Draw one tiny 5-petal white water-crowfoot blossom with a warm yellow eye."""
    # Five petal directions evenly spaced around a crisp golden eye.
    for p in range(5):
        ang = p * math.tau / 5.0 - math.pi / 2.0
        px_c = cx + math.cos(ang) * (radius * 0.62)
        py_c = cy + math.sin(ang) * (radius * 0.62)
        lit = (-math.cos(ang) - math.sin(ang)) > 0.1
        for ox, oy in ((0, 0), (0.6, 0), (-0.6, 0), (0, 0.6), (0, -0.6)):
            dx, dy = px_c + ox - cx, py_c + oy - cy
            if math.hypot(dx, dy) <= radius + 0.15:
                ci = 2 if (lit and (-ox - oy) >= 0) else (0 if (dx + dy) > 1.2 else 1)
                px(img, cx + dx, cy + dy, CROWFOOT_PETAL[ci])
    # Golden eye (1 bright + 1 amber pixel keeps blossoms tiny and crisp).
    px(img, cx, cy, CROWFOOT_EYE[2])
    px(img, cx + 0.5, cy + 0.5, CROWFOOT_EYE[0] if radius < 2.2 else CROWFOOT_EYE[1])


def paint_crowfoot_textures():
    """Paint the floating leaves, white blossoms, and trailing submerged stalks of water-crowfoot."""
    # Floating leaf mat with slightly fuller lobed leaves framing the white flowers cleanly.
    lf = new_canvas()
    leaves = [
        (7.0, 8.0, 4.0, 0.3, 0),
        (16.0, 6.0, 3.6, 2.1, 1),
        (24.5, 9.5, 3.9, -1.2, 0),
        (10.5, 16.0, 4.2, 1.1, 1),
        (20.5, 17.0, 3.8, 3.0, 0),
        (6.8, 24.5, 3.6, -0.6, 1),
        (16.0, 25.5, 4.0, 2.5, 0),
        (25.0, 23.5, 3.4, 0.9, 1),
        (14.0, 11.5, 2.9, -0.4, 1),
        (22.5, 13.5, 2.8, 1.8, 0),
    ]
    for lx, ly, lr, lrot, sh in leaves:
        draw_crowfoot_leaf(lf, lx, ly, lr, lrot, sh)
    # Thin floating runners connect nearby leaves.
    for (x0, y0, _, _, _), (x1, y1, _, _, _) in (
        (leaves[0], leaves[3]),
        (leaves[1], leaves[2]),
        (leaves[3], leaves[4]),
        (leaves[4], leaves[6]),
        (leaves[0], leaves[8]),
        (leaves[5], leaves[6]),
    ):
        draw_line(lf, x0, y0, x1, y1, CROWFOOT_LEAF[0])
    clear_border(lf, left=True, right=True, bottom=True)
    save_tex(lf, "crowfoot_leaf")

    # Small clusters of crisp white flowers with tiny green calyx hints (two usable halves).
    fl = new_canvas()
    for fx, fy, fr in (
        (6.5, 7.5, 2.8),
        (12.2, 13.4, 2.5),
        (5.8, 19.2, 2.6),
        (11.4, 24.6, 2.7),
        (21.2, 7.0, 2.6),
        (26.0, 14.8, 2.8),
        (20.5, 20.8, 2.5),
        (25.2, 25.8, 2.4),
    ):
        px(fl, fx + 1, fy + 2, CROWFOOT_LEAF[0])
        px(fl, fx - 1, fy + 2, CROWFOOT_LEAF[1])
        draw_crowfoot_blossom(fl, fx, fy, fr)
    clear_border(fl, left=True, right=True, bottom=True)
    save_tex(fl, "crowfoot_flower")

    # Three separate 1-pixel sinuous trailing stalks (one per card slice) of distinct lengths,
    # each curving gently and ending in a small tassel of delicate thread leaves.
    st = new_canvas()
    stalk_specs = (
        (5, 11, 1.3, 0.7),  # short ~5.5 units
        (16, 19, -1.6, 1.4),  # medium ~9.5 units
        (27, 26, 1.8, 2.1),  # long ~13.0 units
    )
    for bx, length_px, bend, phase in stalk_specs:
        sx_end, sy_end = float(bx), 0.0
        for y in range(length_px + 1):
            t = y / max(1, length_px)
            sx = bx + bend * (t**1.3) + 0.75 * math.sin(t * 3.8 + phase)
            ci = 2 if t < 0.25 else (1 if t < 0.75 else 0)
            px(st, sx, y, CROWFOOT_STALK[ci], (bx - 5, bx + 5))
            sx_end, sy_end = sx, float(y)
        # Open downward-splayed tassel of delicate 1px thread leaves (never a closed berry bulb).
        for dx, dy, ci in (
            (-1, 1, 1),
            (-2, 2, 1),
            (-3, 4, 0),
            (-1, 3, 0),
            (0, 2, 1),
            (0, 4, 0),
            (1, 1, 1),
            (2, 3, 0),
        ):
            px(st, sx_end + dx, sy_end + dy, CROWFOOT_STALK[ci], (bx - 5, bx + 5))
    save_tex(st, "crowfoot_stalk")


# Row inside the 32x32 side-view fountain head texture where the culm attaches.
PAPYRUS_HEAD_HUB_ROW = 15


def paint_papyrus_culm_sheet():
    """Paint plain slender deep-olive vertical culm strips that stretch cleanly with zero distortion."""
    img = new_canvas()
    # Strip [0..3]: 3 px wide rounded culm (dark edge, mid olive, lit edge) mapped to ~1.2 units wide.
    for y in range(32):
        img[y, 0] = (*PAPYRUS_CULM[0], 255)
        img[y, 1] = (*PAPYRUS_CULM[1], 255)
        img[y, 2] = (*PAPYRUS_CULM[2], 255)
    # Strip [4..6]: slightly darker basal shadow variant for subtle stalk separation.
    for y in range(32):
        t = (31 - y) / 31.0
        img[y, 4] = (*PAPYRUS_CULM[0], 255)
        img[y, 5] = (*PAPYRUS_CULM[0 if t < 0.35 else 1], 255)
    return img


def paint_papyrus_head_side():
    """Paint a 32x32 side-view papyrus fountain head at exact 2 px/unit (16x16 units).

    Twelve 1-pixel arching rays rise cleanly from one hub and droop gracefully at their ends,
    leaving generous sky gaps between rays. Deep olive-green throughout with only the outermost
    1-2 tip pixels warm straw yellow and no bulky beige blocks.
    """
    img = new_canvas()
    cx = 15.5
    cy = float(PAPYRUS_HEAD_HUB_ROW)

    # Tiny dark olive-brown bract hub right where the culm meets the rays.
    px(img, cx - 0.5, cy, PAPYRUS_BRACT[1])
    px(img, cx + 0.5, cy, PAPYRUS_BRACT[1])
    px(img, cx - 0.5, cy + 1, PAPYRUS_BRACT[0])
    px(img, cx + 0.5, cy + 1, PAPYRUS_BRACT[0])

    # Clean, non-clumping 1 px fountain arcs leaving sky gaps even near the hub.
    rays = (
        (-13.8, -9.2, 11.4),
        (-11.4, -13.2, 8.8),
        (-8.4, -15.6, 4.6),
        (-4.6, -16.8, -0.4),
        (-1.2, -16.6, -3.4),
        (1.6, -16.4, -3.0),
        (5.0, -16.6, 0.2),
        (8.6, -15.4, 5.0),
        (11.6, -12.8, 9.2),
        (14.0, -8.8, 11.6),
        (-6.8, -6.0, 10.6),
        (7.0, -5.8, 10.2),
    )
    for idx, (dx, lift, dy) in enumerate(rays):
        steps = 24
        pts = []
        for i in range(2, steps + 1):
            u = i / steps
            rx = cx + dx * u
            ry = cy + 2.0 * (1.0 - u) * u * lift + u * u * dy
            xi, yi = math.floor(rx + 0.5), math.floor(ry + 0.5)
            if 0 <= xi < 32 and 1 <= yi < 31 and (not pts or pts[-1] != (xi, yi)):
                pts.append((xi, yi))
        total = max(1, len(pts) - 1)
        for j, (xi, yi) in enumerate(pts):
            u = j / total
            if u < 0.22:
                ci = 0
            elif u < 0.65:
                ci = 1 if (idx % 2 == 0) else 2
            elif j == len(pts) - 1:
                # Only the single outermost tip pixel catches warm straw yellow.
                ci = 4
            else:
                ci = 2 if abs(dx) > 10.0 else 3
            img[yi, xi] = (*PAPYRUS_RAY[ci], 255)
    clear_border(img)
    return img


def paint_papyrus_cap():
    """Paint a 32x32 top-down radial papyrus umbrella of crisp 1px rays at exact 2 px/unit."""
    rng = random.Random(811)
    img = new_canvas()
    cx, cy = 15.5, 15.5
    ray_count = 14
    for i in range(ray_count):
        ang = i * math.tau / ray_count + rng.uniform(-0.06, 0.06)
        length = rng.uniform(10.5, 13.5)
        steps = 22
        pts = []
        for s in range(3, steps + 1):
            u = s / steps
            rx = cx + math.cos(ang) * length * u
            ry = cy + math.sin(ang) * length * u
            xi, yi = math.floor(rx + 0.5), math.floor(ry + 0.5)
            if 1 <= xi < 31 and 1 <= yi < 31 and (not pts or pts[-1] != (xi, yi)):
                pts.append((xi, yi))
        for j, (xi, yi) in enumerate(pts):
            u = j / max(1, len(pts) - 1)
            if u < 0.28:
                ci = 0
            elif u < 0.68:
                ci = 1 if (i % 2 == 0) else 2
            elif j == len(pts) - 1:
                ci = 4
            else:
                ci = 3
            img[yi, xi] = (*PAPYRUS_RAY[ci], 255)
    # Compact dark olive-brown centre dot.
    px(img, cx - 0.5, cy - 0.5, PAPYRUS_BRACT[1])
    px(img, cx + 0.5, cy + 0.5, PAPYRUS_BRACT[0])
    clear_border(img, left=True, right=True, bottom=True)
    return img


def make_other_textures():
    """Paint textures for tape-grass, stonewort, water-crowfoot, and papyrus."""
    save_tex(paint_tape_grass_sheet(719), "tape_grass_a")
    save_tex(paint_tape_grass_sheet(733), "tape_grass_b")

    save_tex(paint_stonewort_upright(751), "stonewort_a")
    save_tex(paint_stonewort_mat(769), "stonewort_b")

    paint_crowfoot_textures()

    # Reuse the three papyrus texture filenames cleanly: plain culm, side fountain head, top radial cap.
    save_tex(paint_papyrus_culm_sheet(), "papyrus_stalk")
    save_tex(paint_papyrus_head_side(), "papyrus_mop")
    save_tex(paint_papyrus_cap(), "papyrus_shoot")


# ---------------------------------------------------------------------------
# Model builders
# ---------------------------------------------------------------------------


def stalk_pair(x, z, key_a, slot_a, key_b, slot_b, yaw, shade):
    """Build two perpendicular upright strips at exact (x, z) so a thin stalk reads as round."""
    cards = []
    for key, slot, turn in ((key_a, slot_a, yaw), (key_b, slot_b, yaw + 90.0)):
        left, right, _ = STEM_SLOTS[slot]
        cards.append(
            upright(
                key,
                x,
                z,
                STEM_CARD_WIDTH,
                16.0,
                (left, 0, right, 32),
                (0.0, turn, 0),
                shade=shade,
            )
        )
    return cards


def build_stem_plant(name, layouts):
    """Write NAME-1..3 and matching NAME-tip-1..3 models with identical strip positions and headings."""
    for variant, stalks in enumerate(layouts, start=1):
        # Joints share one shade, or stacked blocks would show bands. Only the tips brighten.
        for suffix, part, shade in (
            ("", "stem", (0.94, 0.94)),
            ("-tip", "tip", (0.94, 1.0)),
        ):
            sheets = {"sa": f"plant/{name}_{part}_a", "sb": f"plant/{name}_{part}_b"}
            cards = [card for stalk in stalks for card in stalk_pair(*stalk, shade)]
            write_model(f"{name}{suffix}-{variant}", sheets, cards)


def build_stem_models():
    """Build milfoil, pondweed, and hornwort stem + tip models (3-4 stalks, 6-8 cards each)."""
    # Off-centre stalk coordinates scattered cleanly across the 16x16 cell (none at (8, 8)).
    milfoil_layouts = [
        [
            (3.6, 4.4, "sa", 0, "sa", 1, 14),
            (12.2, 5.2, "sa", 1, "sb", 0, 52),
            (4.8, 12.6, "sb", 0, "sb", 1, 108),
            (11.8, 12.0, "sb", 1, "sa", 0, 148),
        ],
        [
            (4.2, 5.8, "sa", 1, "sb", 0, 28),
            (11.4, 3.8, "sa", 0, "sb", 1, 74),
            (9.8, 13.0, "sb", 0, "sa", 1, 126),
            (3.2, 11.4, "sb", 1, "sa", 0, 166),
        ],
        [
            # Sparser 3-stalk variant adds natural patches of open bed.
            (3.8, 4.6, "sa", 0, "sb", 1, 22),
            (12.6, 8.8, "sb", 0, "sa", 1, 86),
            (5.2, 12.8, "sa", 1, "sb", 0, 138),
        ],
    ]
    build_stem_plant("milfoil", milfoil_layouts)

    pondweed_layouts = [
        [
            (3.8, 4.2, "sa", 0, "sa", 1, 18),
            (12.2, 4.8, "sb", 0, "sb", 1, 64),
            (4.6, 12.2, "sa", 1, "sb", 0, 116),
            (12.0, 12.6, "sb", 1, "sa", 0, 154),
        ],
        [
            (4.6, 3.6, "sa", 0, "sb", 0, 32),
            (12.8, 7.6, "sa", 1, "sb", 1, 82),
            (3.4, 10.6, "sb", 0, "sa", 1, 128),
            (10.6, 13.0, "sb", 1, "sa", 0, 170),
        ],
        [
            (4.0, 5.2, "sa", 0, "sa", 1, 24),
            (12.0, 4.4, "sb", 0, "sa", 0, 96),
            (8.6, 12.6, "sb", 1, "sa", 1, 144),
        ],
    ]
    build_stem_plant("pondweed", pondweed_layouts)

    hornwort_layouts = [
        [
            (4.0, 4.0, "sa", 0, "sa", 1, 10),
            (11.8, 4.6, "sb", 0, "sb", 1, 48),
            (4.4, 11.8, "sb", 1, "sa", 0, 94),
            (12.2, 12.2, "sa", 1, "sb", 0, 142),
        ],
        [
            (5.0, 3.4, "sa", 1, "sb", 0, 26),
            (12.6, 6.8, "sa", 0, "sb", 1, 72),
            (3.6, 9.6, "sb", 0, "sa", 1, 118),
            (10.2, 13.2, "sb", 1, "sa", 0, 162),
        ],
        [
            (3.8, 5.0, "sa", 0, "sb", 1, 35),
            (12.2, 5.6, "sb", 0, "sa", 1, 88),
            (6.4, 12.8, "sa", 1, "sb", 0, 152),
        ],
    ]
    build_stem_plant("hornwort", hornwort_layouts)


def build_tape_grass_models():
    """Build 3 sweeping fresh-green tape-grass tuft models (8 cards each, 20-28 units tall)."""
    sheets = {"a": "plant/tape_grass_a", "b": "plant/tape_grass_b"}
    for v in range(1, 4):
        rng = random.Random(1100 + v * 31)
        cards = []
        # All cards in a tuft trail harmonically toward the current side with graceful variation.
        base_yaw = rng.uniform(-16.0, 16.0)
        for i in range(8):
            angle = math.radians(i * 45.0 + rng.uniform(-18.0, 18.0))
            radius = rng.uniform(2.2, 5.8)
            x = 8.0 + math.cos(angle) * radius
            z = 8.0 + math.sin(angle) * radius
            tex = "a" if (i + v) % 2 == 0 else "b"
            # Full width slices let all 4 curved slender ribbons read cleanly with gaps between.
            slice_w = rng.choice((20, 24, 28))
            left = rng.randrange(0, 32 - slice_w + 1)
            height = rng.uniform(21.5, 28.0)
            width = slice_w * 0.50
            pitch = rng.uniform(8.0, 18.0)
            # Wider yaw scatter prevents tufts from disappearing edge-on while keeping current flow.
            yaw = base_yaw + rng.uniform(-38.0, 38.0)
            roll = rng.uniform(-5.0, 5.0)
            cards.append(
                upright(
                    tex,
                    x,
                    z,
                    width,
                    height,
                    (left, 0, left + slice_w, 32),
                    (pitch, yaw, roll),
                    shade=(0.78, 1.0),
                )
            )
        write_model(f"tape-grass-{v}", sheets, cards)


def build_stonewort_models():
    """Build 3 moss-olive stonewort carpet models with distinct tuft heights and bare gaps."""
    sheets = {"up": "plant/stonewort_a", "flat": "plant/stonewort_b"}
    # Three clusters per cell at clearly different heights leave gravel peeking between tufts.
    cluster_sets = [
        [(4.2, 4.8, 9.2, 12), (11.8, 5.6, 6.8, 68), (6.4, 12.2, 5.4, 134)],
        [(5.0, 4.2, 8.8, 28), (12.2, 8.2, 7.2, 92), (4.8, 12.0, 5.6, 156)],
        [(4.4, 6.0, 9.5, 18), (11.4, 4.4, 6.4, 82), (9.6, 12.4, 5.2, 146)],
    ]
    for v, clusters in enumerate(cluster_sets, start=1):
        rng = random.Random(1300 + v * 29)
        cards = []
        for idx, (cx, cz, h_target, yaw_base) in enumerate(clusters):
            # Two angled non-crossing upright sprigs per tuft read cleanly from every side.
            width = 9.0 if h_target > 7.5 else 7.6
            pitch_a = rng.uniform(10.0, 18.0)
            pitch_b = -rng.uniform(12.0, 20.0)
            cards.append(
                upright(
                    "up",
                    cx,
                    cz,
                    width,
                    h_target * 1.08,
                    (0, 0, 32, 32),
                    (pitch_a, yaw_base, 0.0),
                    shade=(0.74, 1.0),
                )
            )
            cards.append(
                upright(
                    "up",
                    cx + rng.uniform(-0.8, 0.8),
                    cz + rng.uniform(-0.8, 0.8),
                    width * 0.9,
                    h_target * 0.92,
                    (0, 0, 32, 32),
                    (pitch_b, yaw_base + 58.0, 0.0),
                    shade=(0.74, 1.0),
                )
            )
        # Two small low radial base mats anchor the taller tufts from top-down view without noise.
        c0, c1 = clusters[0], clusters[1]
        cards.append(
            flat_card(
                "flat",
                c0[0],
                0.9,
                c0[1],
                8.8,
                (0, 0, 32, 32),
                (4.0, 25 * v, 0.0),
                shade=(0.80, 0.96),
            )
        )
        cards.append(
            flat_card(
                "flat",
                c1[0],
                0.7,
                c1[1],
                7.4,
                (0, 0, 32, 32),
                (-5.0, 118 + 29 * v, 0.0),
                shade=(0.82, 0.96),
            )
        )
        write_model(f"stonewort-{v}", sheets, cards)


def build_water_crowfoot_models():
    """Build 3 floating water-crowfoot models (8 cards each; Y = 0 surface, 3 thin bent stalks)."""
    sheets = {
        "leaf": "plant/crowfoot_leaf",
        "flower": "plant/crowfoot_flower",
        "stalk": "plant/crowfoot_stalk",
    }
    stalk_slices = (
        ((0, 0, 10, 32), 6.2),  # short ~5-6 units with tassel
        ((11, 0, 21, 32), 10.2),  # medium ~9-10 units
        ((22, 0, 32, 32), 13.8),  # long ~13-14 units
    )
    for v in range(1, 4):
        rng = random.Random(1500 + v * 37)
        cards = [
            # Keep floating leaf mats and flower clusters exactly as in the approved game capture.
            flat_card(
                "leaf",
                7.4 + rng.uniform(-0.8, 0.8),
                0.25,
                8.6 + rng.uniform(-0.8, 0.8),
                14.5,
                (0, 0, 32, 32),
                (0.0, v * 41.0, 0.0),
                shade=(0.90, 0.98),
            ),
            flat_card(
                "leaf",
                8.6 + rng.uniform(-1.0, 1.0),
                0.50,
                7.4 + rng.uniform(-1.0, 1.0),
                13.0,
                (0, 0, 32, 32),
                (0.0, 95.0 + v * 33.0, 0.0),
                shade=(0.94, 1.0),
            ),
        ]
        flower_specs = [
            (5.6, 1.25, 6.4, 7.6, (0, 0, 16, 32)),
            (10.4, 1.85, 9.2, 7.8, (16, 0, 32, 32)),
            (7.8, 2.25, 10.6, 7.2, (0, 0, 16, 32)),
        ]
        for fx, fy, fz, fsize, fuv in flower_specs:
            ox = rng.uniform(-0.6, 0.6)
            oz = rng.uniform(-0.6, 0.6)
            cards.append(
                flat_card(
                    "flower",
                    fx + ox,
                    fy,
                    fz + oz,
                    fsize,
                    fuv,
                    (rng.uniform(-14, 14), rng.uniform(0, 360), rng.uniform(-8, 8)),
                    shade=(0.96, 1.0),
                    depth=fsize * 1.05,
                )
            )

        # Only three individual 1-pixel hanging stalks per plant, each bent/slanted at its own length.
        for i, (suv, target_len) in enumerate(stalk_slices):
            angle = math.radians(i * 120.0 + v * 34.0 + rng.uniform(-22, 22))
            radius = rng.uniform(2.0, 4.4)
            sx = 8.0 + math.cos(angle) * radius
            sz = 8.0 + math.sin(angle) * radius
            yaw = math.degrees(angle) + rng.uniform(-35, 35)
            pitch = rng.uniform(10.0, 22.0) * (1 if i % 2 == 0 else -1)
            roll = rng.uniform(-10.0, 10.0)
            # Pre-trim box height scales the cropped slice length cleanly into 4..14 units.
            slice_h = target_len * (
                32.0 / (14.0 if i == 0 else (22.0 if i == 1 else 29.0))
            )
            cards.append(
                make_card(
                    "stalk",
                    (sx - 2.5, 0.25 - slice_h, sz),
                    (sx + 2.5, 0.25, sz),
                    suv,
                    (sx, 0.25, sz),
                    (pitch, yaw, roll),
                    False,
                    (0.76, 0.96),
                )
            )
        write_model(f"water-crowfoot-{v}", sheets, cards)


def build_papyrus_models():
    """Build 3 shore papyrus models (15 cards each, 3 separated culms + exact 2 px/u heads)."""
    sheets = {
        "culm": "plant/papyrus_stalk",
        "head": "plant/papyrus_mop",
        "cap": "plant/papyrus_shoot",
    }
    # Three culms per cell at clearly staggered heights (~44, ~36, ~28 units) and off-centre roots.
    # Tuple: (x, z, hub_y, lean_deg, yaw_deg, head_size, culm_w, culm_uv)
    layouts = [
        [
            (4.4, 4.8, 38.0, 2.5, 16, 16.0, 1.25, (0, 0, 3, 32)),
            (11.8, 6.2, 30.5, 3.5, 72, 15.0, 1.15, (0, 0, 3, 32)),
            (6.0, 12.2, 22.5, 4.0, 138, 14.0, 1.05, (4, 0, 6, 32)),
        ],
        [
            (5.0, 4.2, 38.5, 2.0, 34, 16.0, 1.25, (0, 0, 3, 32)),
            (11.4, 10.8, 29.5, 3.5, 118, 15.0, 1.15, (0, 0, 3, 32)),
            (3.8, 11.4, 21.5, 4.0, 164, 14.0, 1.05, (4, 0, 6, 32)),
        ],
        [
            (11.0, 4.6, 37.5, 2.5, 52, 16.0, 1.25, (0, 0, 3, 32)),
            (4.2, 8.8, 30.0, 3.0, 128, 15.0, 1.15, (0, 0, 3, 32)),
            (11.2, 12.0, 22.0, 3.5, 178, 14.0, 1.05, (4, 0, 6, 32)),
        ],
    ]
    for variant, culms in enumerate(layouts, start=1):
        cards = []
        for x, z, hub_y, lean, yaw, head_size, culm_w, culm_uv in culms:
            # Strip A (pitch lean) and Strip B (yaw+90, roll lean) share the exact same leaned 3D axis.
            rot_a = (lean, yaw, 0.0)
            rot_b = (0.0, yaw + 90.0, lean)
            cards.append(
                upright("culm", x, z, culm_w, hub_y, culm_uv, rot_a, shade=(0.82, 1.0))
            )
            cards.append(
                upright("culm", x, z, culm_w, hub_y, culm_uv, rot_b, shade=(0.82, 1.0))
            )

            # Verify exact top-hub alignment and mount the crisp 2 px/unit fountain head right on top.
            top_a = rotate_point((x, hub_y, z), (x, 0.0, z), rot_a)
            top_b = rotate_point((x, hub_y, z), (x, 0.0, z), rot_b)
            assert math.dist(top_a, top_b) < 0.05, (
                f"papyrus culm mismatch: {top_a} vs {top_b}"
            )
            hx, hy, hz = top_a
            head_y0 = hy - head_size * ((32.0 - PAPYRUS_HEAD_HUB_ROW) / 32.0)
            for turn in (yaw, yaw + 90.0):
                low, high = (
                    (hx - head_size / 2.0, head_y0, hz),
                    (hx + head_size / 2.0, head_y0 + head_size, hz),
                )
                cards.append(
                    make_card(
                        "head",
                        low,
                        high,
                        (0, 0, 32, 32),
                        (hx, hy, hz),
                        (0.0, turn, 0.0),
                        False,
                        (0.90, 1.0),
                    )
                )
            # Compact horizontal radial umbrella cap sits tucked inside the dome without whiskers.
            cap_size = head_size * 0.72
            cards.append(
                flat_card(
                    "cap",
                    hx,
                    hy + 1.0,
                    hz,
                    cap_size,
                    (0, 0, 32, 32),
                    (0.0, yaw + 23.0, 0.0),
                    shade=(0.92, 1.0),
                )
            )
        write_model(f"papyrus-{variant}", sheets, cards)


# ---------------------------------------------------------------------------
# The content tests check every model, but not whether the links of a stem meet
# ---------------------------------------------------------------------------


def check_joints():
    """Verify that every link of a stem continues in the next link and in its tip."""
    for name, *_ in STEMS:
        for v in range(1, 4):
            mid = json.loads((MODELS / f"{name}-{v}.json").read_text())
            tip = json.loads((MODELS / f"{name}-tip-{v}.json").read_text())
            assert len(mid["cards"]) == len(tip["cards"]), (
                f"{name}-{v}: mid/tip card count mismatch"
            )
            assert 1 <= len(mid["cards"]) <= 8, (
                f"{name}-{v}: invalid card count {len(mid['cards'])}"
            )
            mid_sheets = {
                k: np.asarray(Image.open(PACK / f"textures/{p}.png").convert("RGBA"))
                for k, p in mid["textures"].items()
            }
            for mc, tc in zip(mid["cards"], tip["cards"]):
                assert mc["from"][1] == 0 and mc["to"][1] == 16, (
                    f"{name}-{v}: stem piece must span Y=0..16, got {mc['from'][1]}..{mc['to'][1]}"
                )
                assert mc["uv"][1] == 0 and mc["uv"][3] == 32, (
                    f"{name}-{v}: stem uv must cover rows 0..32, got {mc['uv']}"
                )
                assert tc["from"][1] == 0, f"{name}-tip-{v}: tip must start at Y=0"
                assert 6 <= tc["to"][1] <= 14.5, (
                    f"{name}-tip-{v}: tip height {tc['to'][1]} out of range 6..14"
                )
                assert mc["pivot"] == tc["pivot"] and mc["rotate"] == tc["rotate"], (
                    f"{name}-{v}: mid/tip pivot or rotate mismatch"
                )
                # Confirm top and bottom rows both contain an opaque stem pixel.
                tex = mid_sheets[mc["texture"]]
                l, _, r, _ = mc["uv"]
                assert (tex[0, l:r, 3] == 255).any() and (
                    tex[31, l:r, 3] == 255
                ).any(), f"{name}-{v}: stem texture breaks at seam"


def main():
    """Rebuild all seven freshwater plants and check their joints."""
    make_stem_textures()
    make_other_textures()
    build_stem_models()
    build_tape_grass_models()
    build_stonewort_models()
    build_water_crowfoot_models()
    build_papyrus_models()
    check_joints()


if __name__ == "__main__":
    main()
