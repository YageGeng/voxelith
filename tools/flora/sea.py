"""Generate pixel-art textures and card models for Voxelith's seven sea plants.

Plants generated into assets/content/base/:
  - Tuft (1 cell, 18-25 u): eelgrass
  - Lawn tuft (1 cell, 8-11 u): turtle-grass
  - Tall stem (3 variants + 3 matching tips, <=6 cards): giant-kelp
  - Airy stem (3 variants + 3 matching tips, <=8 cards): sargassum
  - Broad bowing blades (1 cell, 20-26 u): sugar-kelp
  - Forked low bush (1 cell, 8-11 u): bladderwrack
  - Lobed fan undergrowth (1 cell, 6-10 u): red-algae

All textures are 32x32 RGBA with hard 0/255 alpha and no biome tinting. Every colour
is calibrated brighter than land flora with lit tips and warm/red/olive hues that
survive blue underwater haze (#4e9298 warm, #4a6c80 cold) and depth attenuation.
"""

import math
import random

import numpy as np
from canvas import blank_canvas, clear_border, paint_pixel
from common import Output
from flora.pack import (
    SHEET,
    check_stem,
    close_joints,
    crossed,
    draw_stem,
    flat_card,
    make_card,
    paint_stem_sheets,
    ring_place,
    rotate_point,
    save_tex,
    stalk_pair,
    upright,
)

# ---------------------------------------------------------------------------
# Palettes (calibrated for depth attenuation and blue underwater haze)
# ---------------------------------------------------------------------------

RGB = tuple[int, int, int]
Bounds = tuple[int, int]

# Eelgrass: darker deeper sea-green to fresher olive tones so neighbours separate cleanly (no bamboo bars).
EELGRASS_TONES: tuple[tuple[RGB, RGB, RGB], ...] = (
    # The body of a blade, its light edge and the edge of its tip
    ((26, 58, 30), (44, 86, 44), (78, 128, 60)),  # deep pine-green
    ((58, 108, 48), (86, 146, 62), (118, 168, 82)),  # fresher olive-green
    ((36, 74, 38), (60, 110, 52), (96, 146, 72)),  # cool mid sea-green
    ((68, 120, 52), (100, 158, 68), (136, 184, 92)),  # sunlit olive-green
)
EELGRASS_OCHRE: tuple[RGB, ...] = (
    (96, 82, 34),
    (132, 112, 46),
    (168, 144, 62),
)
EELGRASS_SHEATH: tuple[RGB, ...] = (
    (78, 92, 56),
    (108, 120, 76),
)

# Turtle-grass: warm yellow-green sabre straps with gentle olive-brown tips (no cattail dots).
TURTLE_GRASS_BLADE: tuple[RGB, ...] = (
    (56, 90, 28),
    (90, 136, 40),
    (130, 174, 54),
    (168, 204, 70),
    (200, 226, 96),
)
TURTLE_GRASS_TIP: tuple[RGB, ...] = (
    (142, 132, 54),  # soft olive-tan transition
    (156, 126, 54),  # warm sun-browned tip
    (174, 142, 66),  # sunlit dry tip edge
)

# Giant kelp: glowing golden-amber blades and round bladders over warm brown stipes (survives 8-12 depth).
KELP_STIPE: tuple[RGB, ...] = (
    (102, 68, 24),
    (154, 108, 40),
    (200, 148, 58),
)
KELP_BLADE: tuple[RGB, ...] = (
    (88, 62, 22),  # dark umber wrinkle trough
    (132, 98, 34),  # warm golden-olive shadow
    (180, 138, 48),  # rich golden-brown body
    (220, 176, 66),  # luminous amber ridge
    (244, 208, 94),  # sunlit honey tip / young blade
    (254, 232, 130),  # brightest canopy edge
)
KELP_BLADDER: tuple[RGB, ...] = (
    (132, 86, 24),
    (198, 148, 42),
    (248, 214, 102),
)

# Sargassum: airy golden-yellow fine stems, delicate toothed leaves, distinct warm amber berries.
SARGASSUM_STEM: tuple[RGB, ...] = (
    (108, 82, 26),
    (158, 124, 40),
    (204, 166, 58),
)
SARGASSUM_LEAF: tuple[RGB, ...] = (
    (208, 176, 60),
    (234, 204, 82),
    (250, 228, 118),
)
SARGASSUM_BERRY: tuple[RGB, ...] = (
    (154, 80, 16),
    (226, 136, 28),
    (255, 204, 72),
)

# Sugar kelp: olive brown leathery blades, soft wandering pale zone, thin amber lit rim. Seven blocks
# of water leave a third of the light, so even the creases stay well above black.
SUGAR_STIPE: tuple[RGB, ...] = (
    (84, 56, 28),
    (120, 82, 40),
    (156, 110, 54),
)
SUGAR_BLADE: tuple[RGB, ...] = (
    (112, 78, 36),  # dark cross-wrinkle crease
    (138, 98, 44),  # chestnut shadow
    (166, 122, 54),  # main leathery olive brown
    (190, 144, 66),  # warm olive-brown body
    (212, 168, 84),  # soft lighter wandering mid-zone
    (240, 194, 96),  # thin amber rim on lit side only
)

# Bladderwrack: darker bronze-olive ribbons, crisp dark midrib, bright golden paired bladders & yellow tips.
WRACK_RIBBON: tuple[RGB, ...] = (
    (44, 40, 20),  # crisp dark olive-umber midrib
    (110, 102, 38),  # warm olive body
    (148, 136, 50),  # lit olive-ochre edge
)
WRACK_BLADDER: tuple[RGB, ...] = (
    (138, 102, 26),
    (208, 168, 48),
    (250, 218, 96),
)
WRACK_TIP: tuple[RGB, ...] = (
    (182, 144, 34),
    (226, 190, 58),
    (252, 228, 104),
)

# Red algae: darker muted burgundy, wine red, and brownish purple (not neon pink).
RED_ALGAE_PAL: tuple[RGB, ...] = (
    (66, 26, 38),  # dark plum-wine holdfast
    (112, 38, 58),  # deep burgundy base
    (150, 54, 76),  # muted wine red body
    (180, 76, 96),  # earthy brownish-crimson-purple upper lobe
    (202, 98, 114),  # subtle rim (one tone lighter, select sunlit edges only)
)


# ---------------------------------------------------------------------------
# 1. Eelgrass (thin, darker, upright 1-unit ribbons with bent tips)
# ---------------------------------------------------------------------------


def paint_eelgrass_sheet(seed: int, ochre_index: int | None) -> np.ndarray:
    """Paint 6 slender connected 2px eelgrass ribbons with >=2px gaps and progressive curves.

    Pixel runs stay orthogonally connected whenever a blade steps sideways so curved tips
    never shatter into loose floating squares.
    """
    rng = random.Random(seed)
    img = blank_canvas()
    # 6 bases across 32 px: 2 px blade + >=2 px empty gap between every pair of neighbours.
    # (base_x, top_y, curve_dx, tone_idx)
    ribbons = (
        (1, 6, 4.8, 0),
        (6, 1, 6.2, 1),
        (11, 3, 5.4, 2),
        (16, 2, 6.0, 3),
        (21, 5, 5.0, 0),
        (26, 8, 4.2, 1),
    )
    for idx, (bx, top_y, curve_dx, tone_idx) in enumerate(ribbons):
        is_ochre = ochre_index == idx
        steps = 31 - top_y
        cdx = curve_dx + rng.uniform(-0.4, 0.5)
        for i in range(steps + 1):
            t = i / steps
            y = 31 - i
            # Leaves ground upright, curving progressively more strongly toward its tip.
            xf = bx + cdx * (t**2.15) + 0.25 * math.sin(t * 3.2 + idx)
            xi = max(1, min(29, math.floor(xf + 0.5)))
            narrow = t > 0.84
            if i <= 1 and not is_ochre:
                col_a, col_b = EELGRASS_SHEATH
            elif is_ochre:
                oi = 0 if t < 0.35 else (1 if t < 0.72 else 2)
                col_a = EELGRASS_OCHRE[oi]
                col_b = EELGRASS_OCHRE[min(2, oi + 1)]
            else:
                body, edge, lit = EELGRASS_TONES[tone_idx]
                col_a, col_b = (edge, lit) if t > 0.74 else (body, edge)

            if narrow:
                paint_pixel(img, xi, y, col_b)
            else:
                # Strictly 2 px wide ribbon.
                paint_pixel(img, xi, y, col_a)
                paint_pixel(img, xi + 1, y, col_b)
    clear_border(img)
    return img


# ---------------------------------------------------------------------------
# 2. Turtle-grass (short thick sabre-curved yellow-green straps, brown round tips)
# ---------------------------------------------------------------------------


def paint_turtle_grass_sheet(seed: int) -> np.ndarray:
    """Paint short sabre-curved yellow-green strap blades (3-4 px wide, subtly browned round tips)."""
    rng = random.Random(seed)
    img = blank_canvas()
    # Four slimmer sabre straps leave more air near the sand while keeping a thick yellow-green lawn.
    # (base_x, height_px, curve_dx, width_px, tone_bias, browned_tip)
    straps = (
        (3.5, 17, 4.4, 3, 0, True),
        (10.5, 20, 5.2, 3, 1, False),
        (18.0, 18, 4.6, 3, 2, False),
        (24.5, 19, 4.8, 3, 1, True),
    )
    for bx, h_px, cdx, w_px, bias, browned in straps:
        bx_j = bx + rng.uniform(-0.4, 0.4)
        cdx_j = cdx + rng.uniform(-0.4, 0.5)
        samples = h_px * 2
        for i in range(samples + 1):
            t = i / samples
            y = 31.0 - t * h_px
            x = bx_j + cdx_j * (t**1.65)
            # Round blunt strap end (never a sharp spike).
            if t > 0.93:
                cur_w = max(2, w_px - 1)
            else:
                cur_w = w_px
            half = (cur_w - 1) / 2.0
            for j in range(cur_w):
                ox = x + (j - half)
                # Subtle 1 px warm browned edge on half the tips.
                if browned and t > 0.93:
                    rgb = TURTLE_GRASS_TIP[2 if j == cur_w - 1 else 1]
                elif browned and t > 0.87 and j == cur_w - 1:
                    rgb = TURTLE_GRASS_TIP[0]
                else:
                    body_i = min(
                        4,
                        max(
                            0,
                            (0 if t < 0.22 else 1 if t < 0.50 else 2 if t < 0.78 else 3)
                            + (1 if j == cur_w - 1 else 0)
                            + (1 if bias >= 2 and t > 0.42 else 0)
                            - (1 if bias == 0 and j == 0 else 0),
                        ),
                    )
                    rgb = TURTLE_GRASS_BLADE[body_i]
                paint_pixel(img, ox, y, rgb)
    clear_border(img)
    return img


# ---------------------------------------------------------------------------
# 3. Giant kelp (2px golden-brown stipe, round bladders, long drooping wrinkled blades)
# ---------------------------------------------------------------------------

KELP_CARD_WIDTH = 16.0


def draw_bladder(
    img: np.ndarray,
    x: float,
    y: float,
    palette: tuple[RGB, ...],
    bounds: Bounds = (0, 32),
) -> None:
    """Draw a round gas bladder of 2x2 pixels, lit from the upper left."""
    for dx, dy, tone in ((0, 0, 2), (1, 0, 1), (0, 1, 1), (1, 1, 0)):
        paint_pixel(img, x + dx, y + dy, palette[tone], bounds)


def draw_kelp_blade(
    img: np.ndarray,
    stipe_x: float,
    start_y: float,
    side: float,
    length: float,
    max_width: float,
    rise: float,
    droop: float,
    young: bool = False,
) -> None:
    """Draw a long wrinkled golden-brown kelp blade rising slightly then hanging gracefully."""
    # Place round gas bladder snugly beside the stipe right at the blade neck.
    bladder_x = stipe_x + (1.5 if side > 0 else -2.5)
    bladder_y = start_y - 0.5
    draw_bladder(img, bladder_x, bladder_y, KELP_BLADDER)

    ox = stipe_x + side * 3.0
    oy = start_y - 0.5
    samples = max(28, int(length * 3.4))
    for i in range(samples + 1):
        u = i / samples
        # Rise quickly near base, then sweep strongly downward into a hanging underwater ribbon.
        mx = ox + side * (u * length * 0.86)
        my = (
            oy - rise * math.sin(min(1.0, u * 1.65) * math.pi * 0.5) + droop * (u**1.65)
        )
        if u < 0.08:
            half_w = 0.6
        elif u < 0.24:
            half_w = max_width * (0.45 + 0.55 * (u - 0.08) / 0.16) * 0.5
        elif u < 0.70:
            half_w = max_width * 0.5
        else:
            half_w = max(0.0, max_width * 0.5 * (1.0 - (u - 0.70) / 0.30))

        # Diagonal wrinkle ridges read cleanly as crinkled kelp at 20 blocks.
        wrinkle = math.sin(u * 17.0)
        span = max(0, math.ceil(half_w))
        for d in range(-span, span + 1):
            if abs(d) > half_w + 0.15:
                continue
            edge_top = d <= -half_w + 0.55
            edge_bot = d >= half_w - 0.55
            if young:
                if edge_top:
                    ci = 5 if u > 0.22 else 4
                elif edge_bot:
                    ci = 2
                else:
                    ci = 4 if wrinkle > 0.10 else 3
            else:
                if edge_top:
                    ci = (
                        5
                        if (wrinkle > 0.25 and u > 0.30)
                        else (4 if wrinkle > -0.25 else 3)
                    )
                elif edge_bot:
                    ci = 1 if wrinkle > -0.20 else 0
                else:
                    ci = 3 if wrinkle > 0.30 else (2 if wrinkle > -0.35 else 1)
            ripple = 0.55 * math.sin(u * 22.0 + 0.8) if (edge_top or edge_bot) else 0.0
            paint_pixel(img, mx, my + d + ripple, KELP_BLADE[ci])


def close_kelp_joints(img: np.ndarray, tip_row: int | None) -> None:
    """Keep rows 0 and 31 clear except for the exact centered 2-pixel golden-brown stipe."""
    rows = (0, 31) if tip_row is None else (31,)
    for row in rows:
        img[row, :, :] = 0
        img[row, 15] = (*KELP_STIPE[1], 255)
        img[row, 16] = (*KELP_STIPE[2], 255)


def paint_giant_kelp_strip(
    seed: int, node_pattern: tuple[int, ...], tip_row: int | None = None
) -> np.ndarray:
    """Paint one 32x32 giant-kelp stalk strip with staggered drooping 5-7u blades."""
    rng = random.Random(seed)
    img = blank_canvas()
    top = 0 if tip_row is None else tip_row

    # 2px stout golden-brown stipe centered at cols 15 and 16 (center = 16.0).
    for y in range(top, 32):
        shade_l = 0 if y % 5 == 0 else 1
        shade_r = 2 if (tip_row is not None and y < top + 10) or y % 3 != 0 else 1
        img[y, 15] = (*KELP_STIPE[shade_l], 255)
        img[y, 16] = (*KELP_STIPE[shade_r], 255)

    start_side = -1.0 if (seed % 2 == 0) else 1.0
    if tip_row is None:
        nodes = list(node_pattern)
    else:
        nodes = list(range(27 - (seed % 3), top + 4, -6))

    for idx, ny in enumerate(nodes):
        side = start_side if idx % 2 == 0 else -start_side
        t = (31 - ny) / (31 - top)
        if tip_row is None:
            length = rng.uniform(11.2, 13.8)  # 5.6 to 6.9 units
            width = rng.uniform(3.8, 4.8)  # 1.9 to 2.4 units
            rise = rng.uniform(1.6, 3.6) if idx % 2 == 0 else rng.uniform(2.2, 4.0)
            droop = rng.uniform(7.6, 10.6) if idx % 2 == 0 else rng.uniform(5.6, 8.8)
            young = False
        else:
            length = rng.uniform(9.5, 12.6) * (1.0 - 0.16 * t)
            width = rng.uniform(3.4, 4.4)
            rise = rng.uniform(2.6, 4.2)
            droop = rng.uniform(4.2, 7.2)
            young = t > 0.42
        draw_kelp_blade(
            img, 15.5, float(ny), side, length, width, rise, droop, young=young
        )

    if tip_row is not None:
        # Loose buoyant plume of young sunlit golden apical blades.
        draw_kelp_blade(
            img, 15.5, float(top + 4), start_side, 8.8, 3.4, 4.2, 2.2, young=True
        )
        draw_kelp_blade(
            img, 15.5, float(top + 2), -start_side, 7.8, 3.2, 4.4, 1.4, young=True
        )
        for dx, dy, ci in ((0, 0, 5), (1, 0, 4), (-1, 1, 4), (0, 1, 5), (1, 1, 3)):
            paint_pixel(img, 15.5 + dx, top + dy, KELP_BLADE[ci])

    close_kelp_joints(img, tip_row)
    if tip_row is not None:
        # Guarantee tip apical blades stay strictly inside check_stem's 14.5-unit ceiling (row >= 3).
        img[:3, :, :] = 0
    return img


def paint_giant_kelp_canopy(seed: int) -> np.ndarray:
    """Paint two curving young golden kelp blades hanging from one top-center bladder nub."""
    rng = random.Random(seed)
    img = blank_canvas()
    # Attachment hub sits at top-center (15.5, 4) so the card hangs cleanly from a stalk end.
    draw_bladder(img, 14.5, 2.5, KELP_BLADDER)
    # Two asymmetric drooping blades fanning downward (never a flat 3-spoke windmill).
    hanging_blades = (
        (15.5, 4.0, -1.0, 12.5, 4.2, 1.5, 19.5),
        (15.5, 4.5, 1.0, 11.0, 3.8, 2.2, 16.5),
    )
    for ox, oy, side, reach_x, max_w, arch_up, drop_y in hanging_blades:
        jitter = rng.uniform(-0.8, 0.8)
        samples = 46
        for i in range(samples + 1):
            u = i / samples
            mx = ox + side * ((reach_x + jitter) * (u**0.92))
            my = (
                oy
                - arch_up * math.sin(min(1.0, u * 1.8) * math.pi * 0.5)
                + drop_y * (u**1.35)
            )
            if u < 0.14:
                hw = 0.8 + (max_w * 0.5 - 0.8) * (u / 0.14)
            elif u < 0.68:
                hw = max_w * 0.5
            else:
                hw = max_w * 0.5 * (1.0 - (u - 0.68) / 0.32)
            wrinkle = math.sin(u * 15.0)
            span = math.ceil(hw)
            for d in range(-span, span + 1):
                if abs(d) > hw + 0.15:
                    continue
                if d <= -hw + 0.55:
                    ci = 5 if u > 0.2 else 4
                elif d >= hw - 0.55:
                    ci = 2 if wrinkle < -0.2 else 3
                else:
                    ci = 4 if wrinkle > 0.0 else 3
                paint_pixel(img, mx + d * 0.72, my + d * 0.68, KELP_BLADE[ci])
    clear_border(img, left=True, right=True, bottom=True)
    return img


# ---------------------------------------------------------------------------
# 4. Sargassum (airy golden-yellow ascending branching stalks, toothed leaves, amber berries)
# ---------------------------------------------------------------------------


def draw_sargassum_twig(
    img: np.ndarray,
    cx: float,
    sy: float,
    side: float,
    reach: int,
    slope: float,
    bounds: Bounds,
    rng: random.Random,
    young: bool = False,
) -> None:
    """Draw one lacy ascending twig with delicate 2-3px toothed leaflets and warm amber berries."""
    tx, ty = cx, sy
    for d in range(1, reach + 1):
        tx = cx + side * d
        ty = sy - d * slope
        paint_pixel(img, tx, ty, SARGASSUM_STEM[2 if young else 1], bounds)
        # Alternating narrow toothed leaves 2 to 3 px long angled upward off the twig.
        if d in (1, 3, 5) or (d == 2 and reach <= 3):
            up_sign = -1.0 if (d % 2 == 1) else 0.7
            leaf_len = 2 if rng.random() < 0.55 else 3
            for step in range(1, leaf_len + 1):
                lx = tx + side * (0.45 * step)
                ly = ty + up_sign * step
                ci = 2 if (young and step == leaf_len) else (1 if step >= 2 else 0)
                paint_pixel(img, lx, ly, SARGASSUM_LEAF[ci], bounds)
    # Single distinct warm amber berry nestled near the lower axil.
    bx = cx + side * max(1.0, min(2.0, reach - 2.0)) - (0.5 if side < 0 else 0.0)
    by = sy - 1.5
    draw_bladder(img, bx, by, SARGASSUM_BERRY, bounds)
    # Occasional second berry nearer the outer fork for buoyant bushy texture.
    if reach >= 5 and rng.random() < 0.55:
        outer = tx - (1.0 if side < 0 else 0.0)
        draw_bladder(img, outer, ty - 1.0, SARGASSUM_BERRY, bounds)


def paint_sargassum_stalk(
    img: np.ndarray, stalk: int, seed: int, tip_row: int | None = None
) -> None:
    """Paint one airy golden-yellow sargassum stalk with ascending twigs and rounded tip plume."""
    slot = stalk % 2
    rng = random.Random(seed + stalk * 23)
    cx, bounds, top = draw_stem(img, slot, SARGASSUM_STEM, 5, 8, tip_row)

    mid_patterns = (
        (3, 9, 14, 20, 26),
        (4, 10, 16, 22, 28),
        (2, 8, 15, 21, 27),
        (5, 11, 17, 23, 29),
    )
    nodes = (
        list(mid_patterns[stalk % len(mid_patterns)])
        if tip_row is None
        else list(range(29 - (stalk % 2), top + 4, -5))
    )

    for idx, ny in enumerate(nodes):
        if ny < top + 3:
            continue
        t = (31 - ny) / (31 - top)
        side = -1.0 if (idx + stalk) % 2 == 0 else 1.0
        if tip_row is None:
            reach = rng.choice((4, 5, 6))
            slope = rng.uniform(0.65, 0.95)
        else:
            # Upper twigs narrow and angle sharply upward into a soft pointed plume.
            reach = round(5.2 - 2.8 * (t**1.2))
            slope = rng.uniform(0.75, 1.15) + 0.35 * t
        draw_sargassum_twig(
            img, cx, ny, side, reach, slope, bounds, rng, young=t > 0.55
        )
        if rng.random() < 0.38 and ny + 2 < 30:
            draw_sargassum_twig(
                img,
                cx,
                ny + 2,
                -side,
                max(2, reach - 2),
                slope + 0.15,
                bounds,
                rng,
                young=t > 0.65,
            )

    if tip_row is not None:
        # Rounded ascending crown plume (no flat horizontal top bar).
        draw_sargassum_twig(img, cx, top + 5, -1.0, 2, 1.25, bounds, rng, young=True)
        draw_sargassum_twig(img, cx, top + 4, 1.0, 2, 1.25, bounds, rng, young=True)
        paint_pixel(img, cx - 1, top + 2, SARGASSUM_LEAF[1], bounds)
        paint_pixel(img, cx + 1, top + 2, SARGASSUM_LEAF[2], bounds)
        paint_pixel(img, cx, top + 1, SARGASSUM_BERRY[2], bounds)
        paint_pixel(img, cx, top, SARGASSUM_LEAF[2], bounds)

    close_joints(img, slot, SARGASSUM_STEM[1], tip_row)


def paint_sargassum_spray(seed: int) -> np.ndarray:
    """Paint one airy curved sargassum sprig for the upper crown cards of sargassum-tip."""
    rng = random.Random(seed)
    img = blank_canvas()
    pts: list[tuple[float, float]] = []
    for i in range(25):
        u = i / 24.0
        sx = 15.5 + 3.8 * math.sin(u * 2.3)
        sy = 30.0 - u * 24.0
        paint_pixel(img, sx, sy, SARGASSUM_STEM[1 if u < 0.5 else 2])
        pts.append((sx, sy))
    for i in (5, 10, 15, 20):
        sx, sy = pts[i]
        side = -1.0 if i % 10 == 0 else 1.0
        reach = 5 if i < 15 else (3 if i == 15 else 2)
        draw_sargassum_twig(img, sx, sy, side, reach, 1.05, (0, 32), rng, young=True)
    paint_pixel(img, pts[-1][0], pts[-1][1] - 1.0, SARGASSUM_BERRY[2])
    paint_pixel(img, pts[-1][0] - 1.0, pts[-1][1], SARGASSUM_LEAF[2])
    paint_pixel(img, pts[-1][0] + 1.0, pts[-1][1] - 1.0, SARGASSUM_LEAF[1])
    clear_border(img, left=True, right=True, bottom=True)
    return img


# ---------------------------------------------------------------------------
# 5. Sugar kelp (broad leathery chestnut ribbons, slow edge waves, wandering pale zone)
# ---------------------------------------------------------------------------


def shade_sugar_pixel(
    x: int,
    row_coord: float,
    xi_l: int,
    xi_r: int,
    wandering_mid: float,
    is_tip: bool,
    phase: float,
) -> RGB:
    """Shade one leathery chestnut-olive sugar-kelp pixel with broken soft mid-zone and lit-side amber rim."""
    # Cross-wrinkles curve unevenly across the blade, breaking up the lighter wandering zone.
    wrinkle_a = math.sin(row_coord * 0.42 + (x - wandering_mid) * 0.24 + phase)
    wrinkle_b = math.sin(row_coord * 0.23 - (x - wandering_mid) * 0.14 + phase * 1.7)
    wrinkle = 0.65 * wrinkle_a + 0.35 * wrinkle_b
    dist_mid = abs(x - wandering_mid)

    # Thin amber rim on the light side (left/upper edge) only; shaded right side stays deep brown.
    if x == xi_l and (not is_tip or wrinkle > -0.3):
        return SUGAR_BLADE[5]
    if x == xi_r:
        return SUGAR_BLADE[0 if wrinkle < 0.0 else 1]
    if is_tip and wrinkle > 0.25:
        return SUGAR_BLADE[4]

    # Soft lighter 2-3 px zone wandering organically with the blade, broken by dark cross wrinkles.
    if dist_mid <= 1.35 and wrinkle > -0.18:
        return SUGAR_BLADE[4 if wrinkle > 0.32 else 3]
    if wrinkle < -0.58:
        return SUGAR_BLADE[0]
    if wrinkle < -0.15:
        return SUGAR_BLADE[1]
    if wrinkle > 0.42:
        return SUGAR_BLADE[3]
    return SUGAR_BLADE[2]


def paint_sugar_row(
    img: np.ndarray,
    y: int,
    row: float,
    center: float,
    half_w: float,
    phase: float,
    is_tip: bool = False,
) -> None:
    """Fill one row between two edges with slow waves of their own, `row` counting from the seam."""
    wave_l = 1.35 * math.sin(row * math.tau / 15.0 + phase)
    wave_r = 1.35 * math.sin(row * math.tau / 18.0 + (phase + 1.9))
    left = math.floor(center - (half_w + wave_l) + 0.5)
    right = math.floor(center + (half_w + wave_r) + 0.5)
    if left > right:
        left = right = math.floor(center + 0.5)
    middle = center + 0.9 * math.sin(row * 0.22 + phase)
    for x in range(left, right + 1):
        rgb = shade_sugar_pixel(x, row, left, right, middle, is_tip, phase)
        paint_pixel(img, x, y, rgb)


def paint_sugar_kelp_blade(
    max_half_w: float, phase: float, sway: float
) -> tuple[np.ndarray, np.ndarray]:
    """Paint the lower sheet with stalk and holdfast, and the upper one with the rounded tip."""
    lower, upper = blank_canvas(), blank_canvas()
    # Short stout holdfast claw anchored to rock (rows 30 and 31), then a slender stipe.
    for dx in (-2, -1, 0, 1, 2):
        paint_pixel(lower, 15.5 + dx, 31, SUGAR_STIPE[0])
    for dx in (-1, 0, 1):
        paint_pixel(lower, 15.5 + dx, 30, SUGAR_STIPE[0 if dx == 0 else 1])
    for y in range(26, 30):
        paint_pixel(lower, 15.0, y, SUGAR_STIPE[1])
        paint_pixel(lower, 16.0, y, SUGAR_STIPE[2])
    for y in range(26):
        t = (25 - y) / 25.0
        # Smoothly broaden from narrow stipe neck to full 5-7 u leathery blade (10-14 px).
        half_w = 1.0 + (max_half_w - 1.0) * min(1.0, (t / 0.48) ** 0.78)
        center = 15.5 + sway * 1.15 * math.sin(t * 2.2)
        paint_sugar_row(lower, y, float(y), center, half_w, phase)
    # The centre and the waves continue across the seam between both sheets.
    join = 15.5 + sway * 1.15 * math.sin(2.2)
    for y in range(2, 32):
        t = (31 - y) / 29.0
        half_w = max_half_w
        if t >= 0.52:
            # Smooth rounded tip (never a needle or squared cutoff).
            fade = (t - 0.52) / 0.48
            half_w = max(0.9, max_half_w * math.sqrt(max(0.0, 1.0 - fade**1.9)))
        center = join + sway * (1.8 * math.sin(t * 2.1))
        paint_sugar_row(upper, y, float(y - 31), center, half_w, phase, t > 0.88)
    clear_border(upper)
    return lower, upper


# ---------------------------------------------------------------------------
# 6. Bladderwrack (dichotomous olive-brown ribbons, paired bladders, rounded yellow tips)
# ---------------------------------------------------------------------------


def draw_wrack_segment(
    img: np.ndarray,
    x0: float,
    y0: float,
    length: float,
    angle: float,
    depth: int,
    rng: random.Random,
) -> None:
    """Recursively draw forked flat bladderwrack ribbons with dark midribs, paired bladders, and rounded yellow tips."""
    ca, sa = math.cos(angle), math.sin(angle)
    nx, ny = -sa, ca
    steps = math.ceil(length * 2.0)
    width_half = 1.25 if depth == 3 else 0.95
    for i in range(steps + 1):
        u = i / steps
        mx = x0 + ca * length * u
        my = y0 + sa * length * u
        is_tip = depth == 1 and u > 0.50
        if is_tip:
            # Rounded swollen golden-yellow receptacle pod (never a flat rectangle end).
            if u > 0.90:
                tip_hw = 0.55
            elif 0.60 <= u <= 0.86:
                tip_hw = 1.25
            else:
                tip_hw = 0.90
            span = math.ceil(tip_hw)
            for d in range(-span, span + 1):
                if abs(d) <= tip_hw + 0.1:
                    tone = 2 if (u > 0.68 and d <= 0) else (1 if abs(d) < 0.95 else 0)
                    paint_pixel(img, mx + nx * d, my + ny * d, WRACK_TIP[tone])
        else:
            span = math.ceil(width_half)
            for d in range(-span, span + 1):
                if abs(d) <= width_half + 0.1:
                    if d == 0:
                        rgb = WRACK_RIBBON[0]
                    else:
                        rgb = WRACK_RIBBON[2 if d < 0 else 1]
                    paint_pixel(img, mx + nx * d, my + ny * d, rgb)
        # Prominent paired oval golden bladders flanking the dark midrib.
        if depth >= 2 and i == int(steps * 0.48):
            for side in (-1.0, 1.0):
                bx = mx + nx * side * 1.55
                by = my + ny * side * 1.55
                paint_pixel(img, bx, by, WRACK_BLADDER[2])
                paint_pixel(img, bx + ca * 0.85, by + sa * 0.85, WRACK_BLADDER[1])
                paint_pixel(
                    img, bx + nx * side * 0.55, by + ny * side * 0.55, WRACK_BLADDER[0]
                )

    if depth <= 1:
        return
    ex = x0 + ca * length
    ey = y0 + sa * length
    spread = rng.uniform(0.46, 0.68)
    for turn, low, high in ((-spread, 0.74, 0.86), (spread, 0.72, 0.84)):
        fork = length * rng.uniform(low, high)
        draw_wrack_segment(img, ex, ey, fork, angle + turn, depth - 1, rng)


def paint_bladderwrack_upright(seed: int) -> np.ndarray:
    """Paint an upright-fanning forked bladderwrack clump with paired bladders and rounded yellow tips."""
    rng = random.Random(seed)
    img = blank_canvas()
    draw_wrack_segment(img, 11.0, 30.5, 9.0, -math.pi / 2 - 0.16, 3, rng)
    draw_wrack_segment(img, 21.0, 30.5, 8.0, -math.pi / 2 + 0.18, 3, rng)
    clear_border(img)
    return img


def paint_bladderwrack_flat(seed: int) -> np.ndarray:
    """Paint a radial splayed top-down bladderwrack clump rich in paired bladders and rounded tips."""
    rng = random.Random(seed)
    img = blank_canvas()
    for i in range(4):
        ang = i * math.tau / 4.0 + rng.uniform(-0.20, 0.20)
        draw_wrack_segment(
            img,
            15.5 + math.cos(ang) * 1.2,
            15.5 + math.sin(ang) * 1.2,
            rng.uniform(5.6, 6.8),
            ang,
            3,
            rng,
        )
    for dx, dy in ((0, 0), (-1, 0), (1, 0), (0, -1), (0, 1)):
        paint_pixel(img, 15.5 + dx, 15.5 + dy, WRACK_RIBBON[0])
    clear_border(img, left=True, right=True, bottom=True)
    return img


# ---------------------------------------------------------------------------
# 7. Red algae (broad palmate rounded spoon lobes, crisp U-notches, wine-to-rose glow)
# ---------------------------------------------------------------------------


def draw_red_fan(
    img: np.ndarray,
    bx: float,
    by: float,
    scale: float,
    tilt: float,
    spread: float,
    lobes: tuple[float, ...],
    bounds: Bounds,
    rng: random.Random,
) -> None:
    """Draw one palmate red-algae fan splitting cleanly into broad rounded spoon-like lobes."""
    stalk_h = int(3.0 * scale)
    for i in range(stalk_h):
        paint_pixel(img, bx + math.sin(tilt) * i, by - i, RED_ALGAE_PAL[0], bounds)

    hx = bx + math.sin(tilt) * stalk_h
    hy = by - stalk_h
    fan_r = 10.0 * scale
    # Crisp transparent U-notches separate the rounded paddles, whose lengths differ.
    lobe_angles = [
        tilt - spread * 0.5 + spread * i / (len(lobes) - 1) + rng.uniform(-0.05, 0.05)
        for i in range(len(lobes))
    ]
    lobe_lens = [fan_r * (length + rng.uniform(-0.07, 0.07)) for length in lobes]

    ri = math.ceil(fan_r) + 4
    for dy in range(-ri, 3):
        for dx in range(-ri, ri + 1):
            px_x = hx + dx
            px_y = hy + dy
            d = math.hypot(dx, dy)
            if d > fan_r + 3.0:
                continue
            ang = math.atan2(dx, -dy)
            if abs(ang - tilt) > 1.38:
                continue
            # Tight palm base wedge so clefts cut deep and cleanly between lobes.
            in_palm = d <= fan_r * 0.28 and abs(ang - tilt) <= 0.78
            best_edge = (fan_r * 0.28 - d) if in_palm else -99.0
            for la, ll in zip(lobe_angles, lobe_lens):
                ca, sa = math.sin(la), -math.cos(la)
                proj = dx * ca + dy * sa
                perp = abs(-dx * sa + dy * ca)
                if 0.0 <= proj <= ll + 2.5:
                    u = proj / ll
                    lobe_w = (0.72 + 1.48 * (min(1.0, u) ** 0.72)) * scale
                    if proj <= ll:
                        edge_d = lobe_w - perp
                    else:
                        edge_d = lobe_w - math.hypot(perp, proj - ll)
                    best_edge = max(best_edge, edge_d)
            if best_edge >= 0.0:
                norm_h = d / fan_r
                # Subtle rim only one tone lighter on the upper-left lit edge of taller lobes.
                lit_edge = (
                    best_edge < 0.78
                    and norm_h > 0.62
                    and (dx <= 0 or dy < -fan_r * 0.58)
                )
                if lit_edge:
                    ci = 4
                elif norm_h < 0.24:
                    ci = 0
                elif norm_h < 0.48:
                    ci = 1
                elif norm_h < 0.74:
                    ci = 2
                else:
                    ci = 3
                paint_pixel(img, px_x, px_y, RED_ALGAE_PAL[ci], bounds)


def paint_red_algae_sheet(seed: int) -> np.ndarray:
    """Paint two distinct 3- and 4-lobed palmate red-algae fans side by side at exact 2 px/unit."""
    rng = random.Random(seed)
    img = blank_canvas()
    three, four = (0.76, 1.08, 0.64), (0.62, 1.08, 0.84, 0.58)
    draw_red_fan(img, 8.0, 31.0, 1.02, -0.05, 1.55, three, (0, 16), rng)
    draw_red_fan(img, 24.0, 31.0, 0.92, 0.08, 1.85, four, (16, 32), rng)
    clear_border(img)
    return img


# ---------------------------------------------------------------------------
# Texture generation
# ---------------------------------------------------------------------------


def make_textures(out: Output) -> None:
    """Paint and save all 32x32 RGBA textures of the seven sea plants."""
    # Exactly 1 ochre blade across 12 total blades (6 per sheet) -> ~1 in 12 in meadows.
    save_tex(out, paint_eelgrass_sheet(101, ochre_index=2), "eelgrass_a")
    save_tex(out, paint_eelgrass_sheet(137, ochre_index=None), "eelgrass_b")

    save_tex(out, paint_turtle_grass_sheet(211), "turtle_grass_a")
    save_tex(out, paint_turtle_grass_sheet(241), "turtle_grass_b")

    # Distinct node heights across the four strips prevent a ladder of level blades.
    kelp_nodes = (
        (4, 11, 19, 26),
        (2, 9, 17, 24),
        (5, 13, 21, 27),
        (3, 10, 16, 23),
    )
    for i, (suffix, nodes) in enumerate(zip("abcd", kelp_nodes)):
        stem = paint_giant_kelp_strip(307 + i * 19, nodes, None)
        save_tex(out, stem, f"giant_kelp_stem_{suffix}")
        tip = paint_giant_kelp_strip(359 + i * 19, nodes, (7, 13, 10, 16)[i])
        save_tex(out, tip, f"giant_kelp_tip_{suffix}")
    save_tex(out, paint_giant_kelp_canopy(397), "giant_kelp_canopy")

    paint_stem_sheets(
        out, "sargassum", paint_sargassum_stalk, (409, 457), (5, 11, 8, 14)
    )
    save_tex(out, paint_sargassum_spray(491), "sargassum_spray")

    save_tex(out, paint_bladderwrack_upright(601), "bladderwrack_up")
    save_tex(out, paint_bladderwrack_flat(643), "bladderwrack_flat")

    # Two full 32x32 leathery sugar-kelp blades (large 6.2 u wide, small 4.4 u wide) + upper halves.
    for name, half_w, phase, sway in (
        ("sugar_kelp", 6.2, 0.7, 1.0),
        ("sugar_kelp_small", 4.4, 2.5, -1.0),
    ):
        lower, upper = paint_sugar_kelp_blade(half_w, phase, sway)
        save_tex(out, lower, f"{name}_lo")
        save_tex(out, upper, f"{name}_hi")

    save_tex(out, paint_red_algae_sheet(701), "red_algae_a")
    save_tex(out, paint_red_algae_sheet(739), "red_algae_b")


# ---------------------------------------------------------------------------
# Model builders
# ---------------------------------------------------------------------------


def build_eelgrass_models(out: Output) -> None:
    """Build 3 flowing slender eelgrass tuft models (7 cards each, 19-24 units tall)."""
    sheets = {"a": "plant/eelgrass_a", "b": "plant/eelgrass_b"}
    for v in range(1, 4):
        rng = random.Random(2100 + v * 41)
        cards = []
        # Harmonious meadow flow direction (like tape-grass in ref/game-sea-light.jpg).
        base_yaw = rng.uniform(-18.0, 18.0)
        for i in range(7):
            x, z, _ = ring_place(rng, i * 51.4, 18.0, (2.6, 5.8))
            tex = "a" if (i + v) % 2 == 0 else "b"
            # Wide non-chopping UV windows aligned to 2px ribbon slots.
            left, right = rng.choice(((0, 22), (5, 27), (10, 32)))
            slice_w = right - left
            height = rng.uniform(19.0, 24.0)
            width = slice_w * 0.5
            pitch = rng.uniform(4.0, 12.0)
            yaw = base_yaw + rng.uniform(-34.0, 34.0)
            roll = rng.uniform(-4.0, 4.0)
            uv, turn = (left, 0, right, 32), (pitch, yaw, roll)
            cards.append(upright(tex, x, z, width, height, uv, turn, shade=(0.76, 1.0)))
        out.model(f"eelgrass-{v}", sheets, cards)


def build_turtle_grass_models(out: Output) -> None:
    """Build 3 short thick turtle-grass lawn models (8 cards each, 8-10.5 u tall, exact 2 px/unit)."""
    sheets = {"a": "plant/turtle_grass_a", "b": "plant/turtle_grass_b"}
    for v in range(1, 4):
        rng = random.Random(2200 + v * 37)
        cards = []
        for i in range(8):
            x, z, _ = ring_place(rng, i * 45.0, 16.0, (2.4, 5.8))
            tex = "a" if (i + v) % 2 == 0 else "b"
            slice_w = rng.choice((18, 22, 26))
            left = rng.randrange(0, 32 - slice_w + 1)
            # Straps occupy rows 11..31 (21 px = 10.5 u max at exact 2 px/unit).
            top_uv = rng.choice((11, 12, 14))
            height = (32 - top_uv) * 0.5
            width = slice_w * 0.5
            # Full radial yaw scatter fills the cell from above like a thick lawn.
            pitch = rng.uniform(8.0, 18.0)
            yaw = i * 45.0 + v * 21.0 + rng.uniform(-22.0, 22.0)
            roll = rng.uniform(-5.0, 5.0)
            uv, turn = (left, top_uv, left + slice_w, 32), (pitch, yaw, roll)
            cards.append(upright(tex, x, z, width, height, uv, turn, shade=(0.78, 1.0)))
        out.model(f"turtle-grass-{v}", sheets, cards)


def build_giant_kelp_models(out: Output) -> None:
    """Build three links with two stalks each, and tips that add two hanging crowns."""
    layouts = (
        [(4.2, 4.4, "a", "b", 18.0), (12.2, 11.8, "c", "d", 108.0)],
        [(11.8, 4.2, "b", "c", 42.0), (3.8, 12.0, "d", "a", 136.0)],
        [(4.6, 11.4, "c", "a", 66.0), (12.0, 4.8, "a", "d", 156.0)],
    )
    for variant, stalks in enumerate(layouts, start=1):
        for part, shade in (("stem", (0.94, 0.94)), ("tip", (0.92, 1.0))):
            sheets = {key: f"plant/giant_kelp_{part}_{key}" for key in "abcd"}
            cards = []
            for x, z, *keys, yaw in stalks:
                strips = [(key, SHEET) for key in keys]
                cards += crossed(x, z, strips, KELP_CARD_WIDTH, yaw, shade)
            name = f"giant-kelp-{variant}"
            if part == "tip":
                name = f"giant-kelp-tip-{variant}"
                sheets["can"] = "plant/giant_kelp_canopy"
                # The crowns hang from the ends of the stalks and lean enough to show no edge alone.
                specs = ((12.4, 34.0, 38.0, 8.0), (10.6, 42.0, 122.0, -8.0))
                cards += [
                    make_card(
                        "can",
                        (x - 6.5, y - 12.0, z),
                        (x + 6.5, y, z),
                        SHEET,
                        (x, y, z),
                        (pitch, yaw + turn, roll),
                        False,
                        (0.88, 1.0),
                    )
                    for (x, z, _, _, yaw), (y, pitch, turn, roll) in zip(stalks, specs)
                ]
            out.model(name, sheets, cards)


def build_sargassum_models(out: Output) -> None:
    """Build 3 airy sargassum stem pieces (6 cards) and matching tips (6 stalks + 2 crown sprays = 8)."""
    layouts = (
        [
            (3.6, 4.4, "sa", 0, "sa", 1, 14.0),
            (12.2, 6.0, "sb", 0, "sb", 1, 72.0),
            (6.2, 12.6, "sa", 1, "sb", 0, 134.0),
        ],
        [
            (4.4, 11.8, "sb", 1, "sa", 0, 28.0),
            (12.0, 4.2, "sa", 0, "sb", 1, 88.0),
            (11.4, 12.4, "sb", 0, "sa", 1, 152.0),
        ],
        [
            (4.0, 5.2, "sa", 1, "sb", 1, 22.0),
            (12.4, 9.2, "sb", 0, "sa", 0, 96.0),
            (5.4, 12.8, "sa", 0, "sb", 0, 164.0),
        ],
    )
    for variant, stalks in enumerate(layouts, start=1):
        for suffix, part, shade in (
            ("", "stem", (0.94, 0.94)),
            ("-tip", "tip", (0.92, 1.0)),
        ):
            sheets = {key: f"plant/sargassum_{part}_{key[1]}" for key in ("sa", "sb")}
            cards = [card for stalk in stalks for card in stalk_pair(*stalk, shade)]
            if part == "tip":
                sheets["sp"] = "plant/sargassum_spray"
                turns = ((26.0, 28.0 * variant), (-24.0, 128.0 + 31.0 * variant))
                cards += [
                    upright(
                        "sp",
                        x,
                        z,
                        9.5,
                        12.5,
                        SHEET,
                        (pitch, yaw, 0.0),
                        shade=(0.94, 1.0),
                    )
                    for (x, z, *_), (pitch, yaw) in zip(stalks, turns)
                ]
            out.model(f"sargassum{suffix}-{variant}", sheets, cards)


def build_sugar_kelp_models(out: Output) -> None:
    """Build 3 sugar-kelp models: 2 large deeply bowing leathery blades + 1 smaller blade (6 cards)."""
    sheets = {
        "lo": "plant/sugar_kelp_lo",
        "hi": "plant/sugar_kelp_hi",
        "slo": "plant/sugar_kelp_small_lo",
        "shi": "plant/sugar_kelp_small_hi",
    }
    # (x, z, yaw, lo_pitch, hi_pitch, hi_roll, is_small, lo_h, hi_h)
    # Sweeping bows (46-88 deg) keep max Y in 20-24 u while avoiding pinched inverted seams.
    layouts = (
        [
            (4.6, 5.2, 24.0, 14.0, 56.0, 12.0, False, 16.0, 14.5),
            (11.6, 8.0, 162.0, 18.0, 86.0, -12.0, False, 15.5, 14.0),
            (6.8, 12.4, 278.0, 16.0, 48.0, 8.0, True, 11.0, 10.0),
        ],
        [
            (11.4, 4.8, 48.0, 16.0, 60.0, -10.0, False, 16.0, 14.5),
            (4.8, 11.4, 208.0, 14.0, 84.0, 12.0, False, 15.0, 13.5),
            (10.6, 12.2, 316.0, 20.0, 52.0, -8.0, True, 10.5, 9.5),
        ],
        [
            (4.4, 6.4, 14.0, 16.0, 88.0, 12.0, False, 15.5, 13.5),
            (11.8, 11.0, 144.0, 14.0, 58.0, -12.0, False, 16.0, 14.5),
            (9.8, 4.2, 256.0, 14.0, 46.0, 8.0, True, 11.5, 10.0),
        ],
    )
    for variant, blades in enumerate(layouts, start=1):
        cards = []
        for x, z, yaw, lo_pitch, hi_pitch, hi_roll, is_small, lo_h, hi_h in blades:
            lo_key, hi_key = ("slo", "shi") if is_small else ("lo", "hi")
            half_span = 6.5 if is_small else 8.0
            lo_rot = (lo_pitch, yaw, 0.0)
            hi_rot = (hi_pitch, yaw, hi_roll)
            width = half_span * 2.0
            cards.append(
                upright(lo_key, x, z, width, lo_h, SHEET, lo_rot, shade=(0.74, 0.94))
            )
            # Hinge upper bowing half right at top of lower half with slight overlap to hide seam.
            hx, hy, hz = rotate_point((x, lo_h, z), (x, 0.0, z), lo_rot)
            overlap_y = hy - 1.3
            low = (hx - half_span, overlap_y, hz)
            high = (hx + half_span, overlap_y + hi_h, hz)
            pivot, shade = (hx, hy, hz), (0.90, 1.0)
            cards.append(
                make_card(hi_key, low, high, SHEET, pivot, hi_rot, False, shade)
            )
        out.model(f"sugar-kelp-{variant}", sheets, cards)


def build_bladderwrack_models(out: Output) -> None:
    """Build 3 low bushy bladderwrack models (8 cards each, 8-10 u tall, cushion-like from above)."""
    sheets = {"up": "plant/bladderwrack_up", "flat": "plant/bladderwrack_flat"}
    for variant in range(1, 4):
        rng = random.Random(2600 + variant * 29)
        cards = []
        for i in range(4):
            x, z, angle = ring_place(rng, i * 90.0 + variant * 24.0, 16.0, (2.0, 4.0))
            yaw = math.degrees(angle) + rng.uniform(-22.0, 22.0)
            pitch = rng.uniform(34.0, 54.0)
            turn = (pitch, yaw, 0.0)
            cards.append(
                upright("up", x, z, 16.0, 16.0, SHEET, turn, shade=(0.76, 1.0))
            )
        for i in range(4):
            degrees = i * 90.0 + 42.0 + variant * 19.0
            x, z, _ = ring_place(rng, degrees, 18.0, (1.8, 4.2))
            y = 1.4 + i * 1.15
            turn = tuple(rng.uniform(*r) for r in ((-10, 10), (0, 360), (-10, 10)))
            cards.append(
                flat_card("flat", x, y, z, 15.5, SHEET, turn, shade=(0.82, 1.0))
            )
        out.model(f"bladderwrack-{variant}", sheets, cards)


def build_red_algae_models(out: Output) -> None:
    """Build 3 palmate red-algae undergrowth tufts (7 cards each, 7-9.5 u tall, exact 2 px/unit)."""
    sheets = {"a": "plant/red_algae_a", "b": "plant/red_algae_b"}
    for variant in range(1, 4):
        rng = random.Random(2700 + variant * 31)
        cards = []
        tuft_centers = ((4.6, 5.2), (11.6, 7.0), (7.2, 12.2))
        for i in range(7):
            cx, cz = tuft_centers[i % len(tuft_centers)]
            x = cx + rng.uniform(-1.3, 1.3)
            z = cz + rng.uniform(-1.3, 1.3)
            tex = "a" if (i + variant) % 2 == 0 else "b"
            uv = (0, 0, 16, 32) if i % 2 == 0 else (16, 0, 32, 32)
            pitch = rng.uniform(10.0, 30.0) if i < 5 else rng.uniform(42.0, 56.0)
            yaw = i * 52.0 + variant * 29.0 + rng.uniform(-18.0, 18.0)
            turn = (pitch, yaw, rng.uniform(-7.0, 7.0))
            cards.append(upright(tex, x, z, 8.0, 16.0, uv, turn, shade=(0.76, 1.0)))
        out.model(f"red-algae-{variant}", sheets, cards)


def build(out: Output) -> None:
    """Rebuild all seven sea plants and verify every stem joint."""
    make_textures(out)
    build_eelgrass_models(out)
    build_turtle_grass_models(out)
    build_giant_kelp_models(out)
    build_sargassum_models(out)
    build_sugar_kelp_models(out)
    build_bladderwrack_models(out)
    build_red_algae_models(out)
    check_stem(out, "giant-kelp", 6)
    check_stem(out, "sargassum", 8)
