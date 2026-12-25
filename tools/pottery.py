#!/usr/bin/env -S uv run python
"""Generate pottery, clay terrain, pit-kiln, glowing ember and item textures for Voxelith.

Run from the repository root with `PYTHONPATH=tools uv run python tools/pottery.py [out_dir]`.
Every texture is seeded independently by its own logical name so edits stay isolated and
repeated runs produce byte-identical PNGs.
"""

from __future__ import annotations

import math
import random
import sys
from pathlib import Path

from texgen import (
    OPAQUE,
    SIZE,
    blank_canvas,
    blend_rgb,
    encode,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
    stratified_points,
    tinted,
)

RGB = tuple[int, int, int]
RGBA = tuple[int, int, int, int]
Grid = list[list[RGBA]]

DEFAULT_OUTPUT = Path(__file__).resolve().parents[1] / "assets/content/base/textures"

# Dark warm espresso outline shared by all 16x16 inventory icons.
ICON_OUTLINE: RGB = (46, 37, 35)
# Mean luminance for biome-tinted grass overlay pixels.
TURF_OVERLAY_LUMINANCE = 205
# Number of square 32x32 frames in animated ember and coal-bed strips (power of 2, 10 fps).
EMBER_FRAMES = 16
# Number of square 32x32 frames played across a flame particle's lifetime.
FLAME_PARTICLE_FRAMES = 8
# Particle sprite canvas sizes (smooth bilinear filtering in game).
SPARK_SIZE = 16
# Subtle per-voxel 2x2 bevel offsets so clayforming cells remain faintly countable.
VOXEL_BEVEL: tuple[tuple[int, int], tuple[int, int]] = ((3, 1), (0, -4))

# Raw wet river clay: cool blue-grey that stands apart from orange clayforming guides.
CLAY_RAW_BASE: RGB = (116, 130, 143)
CLAY_RAW_DARK: RGB = (88, 100, 113)
CLAY_RAW_SHEEN: RGB = (144, 158, 171)

# Fired earthenware terracotta: richer russet-ochre than dusty terracotta or red bricks.
CLAY_FIRED_BASE: RGB = (176, 103, 57)
CLAY_FIRED_DARK: RGB = (124, 69, 40)
CLAY_FIRED_WARM: RGB = (204, 132, 74)
CLAY_FIRED_SOOT: RGB = (92, 56, 38)
SLIP_BAND_DARK: RGB = (86, 48, 30)
SLIP_BAND_LIGHT: RGB = (214, 174, 118)

# Clay soil deposit: smooth putty blue-grey loam distinct from teal water and crisp stone.
CLAY_SOIL_BASE: RGB = (138, 146, 151)
CLAY_SOIL_WARM_FLECK: RGB = (164, 154, 136)
CLAY_SOIL_DARK_CLOD: RGB = (118, 125, 131)

# Pit-kiln fuel palettes.
STRAW_DARK: RGB = (132, 96, 40)
STRAW_MID: RGB = (184, 148, 68)
STRAW_LIGHT: RGB = (218, 186, 98)
STRAW_PALE: RGB = (234, 208, 130)
TWIG_DARK: RGB = (94, 66, 44)
TWIG_MID: RGB = (142, 106, 72)
TWIG_LIGHT: RGB = (178, 140, 100)
LOG_BARK_DARK: RGB = (68, 46, 30)
LOG_BARK_MID: RGB = (116, 78, 48)
LOG_BARK_LIGHT: RGB = (148, 106, 68)
LOG_HEARTWOOD: RGB = (208, 162, 104)
CHAR_DARK: RGB = (30, 25, 24)
CHAR_ASH: RGB = (84, 76, 72)

# Storage-vessel pixel rows from top (row 0 = top of block, y = 16; row 31 = bottom, y = 0).
# Pattern has 14 layers (y = 0..13): belly y = 2..6, lugs y = 7..9, neck y = 10..11, lip y = 12..13.
VESSEL_LIP_ROWS = (4, 5, 6)
VESSEL_NECK_ROWS = (8, 9, 10, 11)
VESSEL_SLIP_ROWS = (18, 19, 20, 21)

# Flowerpot has 7 layers (y = 0..6 -> pixel rows 18..31): collar overhang at y = 5..6.
POT_COLLAR_ROWS = (18, 19, 20, 21)
POT_UNDER_RIM_ROWS = (22, 23)

ITEM_ICON_PALETTE: dict[str, RGB] = {
    # Richer damp blue-slate river clay so icons separate instantly from pale grey stone.
    "c": (152, 186, 206),
    "m": (102, 136, 160),
    "d": (68, 94, 116),
    "s": (48, 66, 84),
    # Sun-dried golden grass sheaf and dark twine tie.
    "p": (244, 220, 138),
    "g": (214, 178, 86),
    "h": (168, 132, 56),
    "t": (122, 84, 46),
    "b": (82, 54, 32),
}

ITEM_ICON_SPRITES: dict[str, tuple[int, int, list[str]]] = {
    # Hand-squeezed plump curved coil of wet blue-slate clay, clearly distinct from oval stone.
    "clay": (
        2,
        2,
        [
            "      cccc",
            "     ccmmmc",
            "   cccmmmmd",
            "  cmmmdmmdd",
            " cmmmmddmdd",
            "ccmmmdmmdds",
            "cmmmdmmddss",
            "cmmdmmddds",
            " mddddddss",
            "  ddssss",
        ],
    ),
    # Slender diagonal messy dry-grass bundle: pinched hemp-tied waist and wild uneven tips.
    "dry_grass": (
        0,
        0,
        [
            "            p  p",
            "           pg p",
            "         p pgh",
            "         pggh",
            "        pg",
            "       hgth",
            "      gttb",
            "     hpgh",
            "     pg",
            "   ppg",
            "  pgghp",
            " p g h",
            "g h  h",
            "  g",
        ],
    ),
}


def render_icon(name: str) -> Grid:
    """Render a 16x16 logical sprite doubled to 32x32 with the pack's espresso outline."""
    left, top, rows = ITEM_ICON_SPRITES[name]
    pixels: dict[tuple[int, int], str] = {}
    for dy, line in enumerate(rows):
        for dx, key in enumerate(line):
            if key != " ":
                pixels[left + dx, top + dy] = key
    tile = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            point = (x // 2, y // 2)
            if point in pixels:
                tile[y][x] = (*ITEM_ICON_PALETTE[pixels[point]], OPAQUE)
            elif any(
                (point[0] + dx, point[1] + dy) in pixels
                for dx, dy in ((0, 1), (0, -1), (1, 0), (-1, 0))
            ):
                tile[y][x] = (*ICON_OUTLINE, OPAQUE)
    return tile


def clay_raw(rng: random.Random) -> Grid:
    """Paint damp blue-grey potter's clay with soft coil smears and subtle 2x2 voxel bevels."""
    moisture = periodic_field(rng, ((8, 1.0), (4, 0.5), (2, 0.25)))
    swirl = periodic_field(rng, ((16, 0.7), (8, 0.5), (4, 0.3)))
    rows = blank_canvas()
    for y in range(SIZE):
        coil = round(math.sin(y * math.tau / 4.0) * 2.5)
        for x in range(SIZE):
            field = moisture[y][x] * 0.7 + swirl[y][x] * 0.3
            bevel = VOXEL_BEVEL[y % 2][x % 2]
            if field > 0.2:
                base = blend_rgb(CLAY_RAW_BASE, CLAY_RAW_SHEEN, min(1.0, field))
            elif field < -0.2:
                base = blend_rgb(CLAY_RAW_BASE, CLAY_RAW_DARK, min(1.0, -field))
            else:
                base = CLAY_RAW_BASE
            shade = round(field * 11.0) + bevel + coil + rng.randint(-4, 4)
            if rng.random() < 0.025:
                shade -= 9
            paint_pixel(rows, x, y, shift(base, shade))
    return rows


def clay_fired(rng: random.Random, base_rgb: RGB = CLAY_FIRED_BASE) -> Grid:
    """Paint smooth warm kiln-fired earthenware with fine subtle grog and 2x2 voxel bevels."""
    blush = periodic_field(rng, ((8, 0.9), (4, 0.55), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        coil = round(math.sin(y * math.tau / 4.0) * 2.2)
        for x in range(SIZE):
            val = blush[y][x]
            bevel = VOXEL_BEVEL[y % 2][x % 2]
            if val > 0.15:
                col = blend_rgb(base_rgb, CLAY_FIRED_WARM, min(1.0, val * 0.8))
            elif val < -0.15:
                col = blend_rgb(base_rgb, CLAY_FIRED_DARK, min(1.0, -val * 0.72))
            else:
                col = base_rgb
            shade = round(val * 9.0) + bevel + coil + rng.randint(-4, 4)
            # Keep mineral grog restrained so fired clay reads smooth rather than speckled.
            roll = rng.random()
            if roll < 0.015:
                col = blend_rgb(col, (218, 178, 126), 0.24)
            elif roll < 0.030:
                col = blend_rgb(col, CLAY_FIRED_SOOT, 0.22)
            paint_pixel(rows, x, y, shift(col, shade))
    return rows


def storage_vessel_fired(rng: random.Random) -> Grid:
    """Paint fired vessel sides with soot-kissed foot, slip band and incised chevrons."""
    rows = clay_fired(rng, CLAY_FIRED_BASE)
    for y in range(SIZE):
        for x in range(SIZE):
            col = rows[y][x][:3]
            if y >= 27:
                t = min(1.0, (y - 26) / 5.0) * 0.42
                col = blend_rgb(col, CLAY_FIRED_SOOT, t)
            elif y in VESSEL_LIP_ROWS:
                lift = 10 if y == VESSEL_LIP_ROWS[0] else 4
                col = shift(blend_rgb(col, CLAY_FIRED_WARM, 0.35), lift)
            elif y in VESSEL_NECK_ROWS:
                col = blend_rgb(col, CLAY_FIRED_DARK, 0.24)
            # Slip band wraps the unbroken upper belly (layers 5..6 -> rows 18..21).
            elif y in VESSEL_SLIP_ROWS:
                if y in (VESSEL_SLIP_ROWS[0], VESSEL_SLIP_ROWS[3]):
                    col = blend_rgb(SLIP_BAND_DARK, col, 0.28)
                elif y == VESSEL_SLIP_ROWS[1]:
                    col = (
                        shift(SLIP_BAND_LIGHT, rng.randint(-5, 5))
                        if (x % 4 in (0, 1))
                        else shift(SLIP_BAND_DARK, rng.randint(-4, 4))
                    )
                else:
                    col = (
                        shift(SLIP_BAND_LIGHT, rng.randint(-5, 5))
                        if ((x + 2) % 4 in (0, 1))
                        else shift(SLIP_BAND_DARK, rng.randint(-4, 4))
                    )
            # Subtle incised shoulder groove right under the ear-lug top bridge.
            elif y == 13:
                col = blend_rgb(col, SLIP_BAND_DARK, 0.35)
            elif y in (22, 23):
                col = shift(col, 6)
            paint_pixel(rows, x, y, col)
    return rows


def storage_vessel_top(rng: random.Random) -> Grid:
    """Paint the fired vessel top with radial baked interior shadow inside the hollow mouth."""
    rows = clay_fired(rng, CLAY_FIRED_BASE)
    for y in range(SIZE):
        for x in range(SIZE):
            col = rows[y][x][:3]
            dist = math.hypot(x - 15.5, y - 15.5)
            if dist < 7.8:
                depth = max(0.0, 1.0 - dist / 7.8)
                col = blend_rgb(col, (56, 31, 20), 0.28 + 0.56 * depth)
            elif dist < 10.6:
                col = shift(blend_rgb(col, CLAY_FIRED_WARM, 0.25), 8)
            paint_pixel(rows, x, y, col)
    return rows


def flowerpot_fired(rng: random.Random) -> Grid:
    """Paint warm garden terracotta for the 7-layer flowerpot with under-rim shadow."""
    rows = clay_fired(rng, shift(CLAY_FIRED_BASE, 6))
    for y in range(SIZE):
        for x in range(SIZE):
            col = rows[y][x][:3]
            if y >= 28:
                t = min(1.0, (y - 27) / 4.0) * 0.32
                col = blend_rgb(col, CLAY_FIRED_SOOT, t)
            elif y in POT_UNDER_RIM_ROWS:
                t = 0.44 if y == POT_UNDER_RIM_ROWS[0] else 0.20
                col = blend_rgb(col, CLAY_FIRED_DARK, t)
            elif y == POT_COLLAR_ROWS[0]:
                col = shift(blend_rgb(col, CLAY_FIRED_WARM, 0.35), 9)
            elif y == POT_COLLAR_ROWS[2]:
                col = (
                    blend_rgb(col, SLIP_BAND_LIGHT, 0.26)
                    if x % 4 < 2
                    else blend_rgb(col, SLIP_BAND_DARK, 0.34)
                )
            paint_pixel(rows, x, y, col)
    return rows


def flowerpot_top(rng: random.Random) -> Grid:
    """Paint the flowerpot rim top with soft inner soil-edge darkening."""
    rows = clay_fired(rng, shift(CLAY_FIRED_BASE, 6))
    for y in range(SIZE):
        for x in range(SIZE):
            col = rows[y][x][:3]
            dist = math.hypot(x - 15.5, y - 15.5)
            if dist < 7.2:
                col = blend_rgb(col, CLAY_FIRED_DARK, 0.46)
            elif dist < 10.6:
                col = shift(blend_rgb(col, CLAY_FIRED_WARM, 0.3), 7)
            paint_pixel(rows, x, y, col)
    return rows


def clay_soil(rng: random.Random) -> Grid:
    """Paint seamless, rotation-invariant smooth grey-blue clay earth distinct from water and rock."""
    broad = periodic_field(rng, ((8, 0.85), (4, 0.55), (2, 0.25)))
    clods = periodic_field(rng, ((4, 0.9), (2, 0.45)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = broad[y][x] * 0.68 + clods[y][x] * 0.32
            if val > 0.24:
                col = blend_rgb(CLAY_SOIL_BASE, (158, 166, 170), min(1.0, val - 0.15))
            elif val < -0.24:
                col = blend_rgb(
                    CLAY_SOIL_BASE, CLAY_SOIL_DARK_CLOD, min(1.0, -val * 0.8)
                )
            else:
                col = CLAY_SOIL_BASE
            paint_pixel(rows, x, y, shift(col, round(val * 13.0) + rng.randint(-4, 4)))

    # Soft wrap-around plastic clay lumps evoke dense diggable earth.
    for cx, cy in stratified_points(rng, 4):
        rx = rng.uniform(1.8, 3.0)
        ry = rng.uniform(1.8, 3.0)
        polarity = rng.choice((-1, 1))
        for dy in range(-3, 4):
            for dx in range(-3, 4):
                d = math.hypot(dx / rx, dy / ry)
                if d < 1.0:
                    px = int(cx + dx) % SIZE
                    py = int(cy + dy) % SIZE
                    delta = round((1.0 - d) * 7.0 * polarity)
                    paint_wrap(rows, px, py, shift(rows[py][px][:3], delta))

    # Gentle warm silt flecks and soft dark clods (avoid harsh pinhole contrast).
    for _ in range(26):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        paint_pixel(rows, x, y, shift(CLAY_SOIL_WARM_FLECK, rng.randint(-7, 7)))
    for _ in range(18):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        paint_pixel(rows, x, y, shift(CLAY_SOIL_DARK_CLOD, rng.randint(-5, 5)))
    return rows


def clay_turf_overlay(rng: random.Random) -> Grid:
    """Paint a bright greyscale sparse grass overlay (~36% cover, binary alpha, mean ~205)."""
    # Blend medium and fine octaves to produce small organic grass tufts without tiling echoes.
    clump_field = periodic_field(rng, ((8, 0.55), (4, 0.95), (2, 0.45)))
    blade_field = periodic_field(rng, ((4, 0.55), (2, 0.85)))
    scored = sorted(
        clump_field[y][x] + 0.22 * blade_field[y][x]
        for y in range(SIZE)
        for x in range(SIZE)
    )
    target_cover = 0.36
    threshold = scored[int((1.0 - target_cover) * len(scored))]

    raw = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            score = clump_field[y][x] + 0.22 * blade_field[y][x]
            if score >= threshold:
                edge_lift = min(1.0, (score - threshold) * 3.0)
                base_tone = round(146 + 58 * edge_lift + 18 * blade_field[y][x])
                tone = max(92, min(245, base_tone + rng.randint(-12, 12)))
                raw[y][x] = (tone, tone, tone, OPAQUE)

    cleaned = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            if raw[y][x][3] == 0:
                continue
            neighbours = sum(
                1
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))
                if raw[(y + dy) % SIZE][(x + dx) % SIZE][3] > 0
            )
            if neighbours >= 1:
                cleaned[y][x] = raw[y][x]
    return tinted(cleaned, TURF_OVERLAY_LUMINANCE)


def kiln_grass(rng: random.Random) -> Grid:
    """Paint tightly packed golden-straw side walls with horizontal hay layering."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.55), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        height_bias = round((0.45 - y / (SIZE - 1)) * 18.0)
        for x in range(SIZE):
            col = blend_rgb(STRAW_DARK, STRAW_MID, 0.5 + 0.35 * field[y][x])
            paint_pixel(rows, x, y, shift(col, height_bias + rng.randint(-6, 6)))
    for _ in range(95):
        x0, y0 = rng.randrange(SIZE), rng.randrange(SIZE)
        length = rng.randint(5, 13)
        slope = rng.choice((-1, 0, 0, 0, 1))
        col = rng.choice((STRAW_DARK, STRAW_MID, STRAW_LIGHT, STRAW_PALE))
        for step in range(length):
            sy = y0 + (step * slope) // 4
            if 0 <= sy < SIZE:
                paint_wrap(rows, x0 + step, sy, shift(col, rng.randint(-7, 7)))
    return rows


def kiln_grass_top(rng: random.Random) -> Grid:
    """Paint a radial thatched straw dome top with darker pit-wall edges and bright crown."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            dist = math.hypot(x - 15.5, y - 15.5) / 16.5
            base = blend_rgb(STRAW_LIGHT, STRAW_DARK, min(1.0, dist * 0.92))
            paint_pixel(rows, x, y, shift(base, rng.randint(-7, 7)))
    for _ in range(145):
        cx = rng.uniform(0, SIZE)
        cy = rng.uniform(0, SIZE)
        angle = math.atan2(cy - 15.5, cx - 15.5) + rng.uniform(-0.85, 0.85)
        length = rng.randint(4, 10)
        dist = math.hypot(cx - 15.5, cy - 15.5) / 16.5
        col = rng.choice((STRAW_DARK, STRAW_MID, STRAW_LIGHT, STRAW_PALE))
        if dist > 0.68:
            col = blend_rgb(col, STRAW_DARK, 0.5)
        for step in range(length):
            px = round(cx + math.cos(angle) * step)
            py = round(cy + math.sin(angle) * step)
            if 0 <= px < SIZE and 0 <= py < SIZE:
                paint_pixel(rows, px, py, shift(col, rng.randint(-6, 6)))
    return rows


def _paint_twig_bark(rng: random.Random, *, vertical: bool) -> Grid:
    """Paint rounded rustic twig bark running either East-West or North-South."""
    field = periodic_field(rng, ((8, 0.6), (4, 0.5)))
    rows = blank_canvas()
    ridge = (-22, 6, 18, -14)
    for y in range(SIZE):
        for x in range(SIZE):
            across = x if vertical else y
            along = y if vertical else x
            profile = ridge[across % 4]
            knot = -12 if (along + (across // 4) * 7) % 13 == 0 else 0
            base = blend_rgb(TWIG_DARK, TWIG_MID, 0.55 + 0.3 * field[y][x])
            if profile > 10:
                base = blend_rgb(base, TWIG_LIGHT, 0.45)
            paint_pixel(rows, x, y, shift(base, profile + knot + rng.randint(-6, 6)))
    return rows


def kiln_sticks(rng: random.Random) -> Grid:
    """Paint East-West bark grain for horizontal kiln twigs."""
    return _paint_twig_bark(rng, vertical=False)


def kiln_sticks_ns(rng: random.Random) -> Grid:
    """Paint North-South bark grain for perpendicular lower kiln twigs."""
    return _paint_twig_bark(rng, vertical=True)


def kiln_logs(rng: random.Random) -> Grid:
    """Paint warm split firewood bark aligned to the four kiln log columns."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    log_spans = ((0, 6), (8, 16), (18, 24), (26, 32))
    for y in range(SIZE):
        for x in range(SIZE):
            crown = 0
            for x0, x1 in log_spans:
                if x0 <= x < x1:
                    center = (x0 + x1 - 1) / 2.0
                    half = max(1.0, (x1 - x0) / 2.0)
                    t = abs(x - center) / half
                    crown = round(18.0 * (1.0 - t * t) - 24.0 * max(0.0, t - 0.65))
                    break
            furrow = -14 if (x + (y // 4) * 3) % 5 == 0 else (6 if x % 3 == 0 else 0)
            base = blend_rgb(LOG_BARK_DARK, LOG_BARK_MID, 0.5 + 0.35 * field[y][x])
            if crown > 8:
                base = blend_rgb(base, LOG_BARK_LIGHT, 0.38)
            if y in (0, 31) and 1 < (x % 8) < 6:
                base = blend_rgb(base, LOG_HEARTWOOD, 0.45)
            paint_pixel(rows, x, y, shift(base, crown + furrow + rng.randint(-5, 5)))
    return rows


def kiln_embers(rng: random.Random) -> Grid:
    """Generate a 16-frame charred-log strip dominated by dark bark and ash with broken ember cracks."""
    ash_noise = periodic_field(rng, ((8, 0.75), (4, 0.6), (2, 0.35)))
    crack_noise = periodic_field(rng, ((4, 0.9), (2, 0.85)))
    pocket_noise = periodic_field(rng, ((8, 0.9), (4, 0.5)))
    char_jitter = [[rng.randint(-4, 4) for _ in range(SIZE)] for _ in range(SIZE)]
    log_spans = ((0, 6), (8, 16), (18, 24), (26, 32))
    frames: Grid = []
    for frame in range(EMBER_FRAMES):
        phase = math.tau * frame / EMBER_FRAMES
        tile = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                edge_factor = 0.0
                for x0, x1 in log_spans:
                    if x0 <= x < x1:
                        dist_edge = min(x - x0, x1 - 1 - x)
                        edge_factor = (
                            1.0 if dist_edge == 0 else (0.35 if dist_edge == 1 else 0.0)
                        )
                        break
                # Gate glowing edges heavily by irregular noise so cracks break organically.
                pulse = 0.80 + 0.20 * math.sin(phase + x * 0.55 + y * 0.4)
                crack_mask = max(
                    0.0, crack_noise[y][x] + 0.32 * pocket_noise[y][x] - 0.10
                )
                heat = (
                    max(
                        edge_factor * crack_mask * 1.15,
                        max(0.0, crack_noise[y][x] - 0.34) * 1.55,
                    )
                    * pulse
                )
                if heat > 0.72:
                    col = (255, 192, 62)
                elif heat > 0.48:
                    col = (232, 92, 18)
                elif heat > 0.28:
                    col = (152, 38, 16)
                elif heat > 0.16:
                    col = (74, 24, 18)
                else:
                    ash = max(0.0, ash_noise[y][x] * 0.55 + 0.32)
                    col = shift(blend_rgb(CHAR_DARK, CHAR_ASH, ash), char_jitter[y][x])
                paint_pixel(tile, x, y, col)
        frames.extend(tile)
    return frames


def kiln_coal_bed(rng: random.Random) -> Grid:
    """Generate a 16-frame dark charcoal coal bed with pulsing cherry-red and amber gaps."""
    lumps = periodic_field(rng, ((4, 0.9), (2, 0.75)))
    drift = periodic_field(rng, ((8, 0.9), (4, 0.45)))
    frames: Grid = []
    for frame in range(EMBER_FRAMES):
        phase = math.tau * frame / EMBER_FRAMES
        tile = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                wave = 0.5 + 0.5 * math.sin(phase + drift[y][x] * 4.5 + x * 0.25)
                # Keep ~45% of the bed dark charred coal so the glowing fissures pop realistically.
                heat = 0.28 + 0.46 * lumps[y][x] + 0.28 * wave
                if heat > 0.86:
                    col = (255, 226, 118)
                elif heat > 0.68:
                    col = (244, 140, 28)
                elif heat > 0.50:
                    col = (206, 68, 16)
                elif heat > 0.36:
                    col = (118, 28, 14)
                else:
                    col = shift(CHAR_DARK, round((lumps[y][x] + 1.0) * 8.0))
                paint_pixel(tile, x, y, col)
        frames.extend(tile)
    return frames


def fire_pit_embers(rng: random.Random) -> Grid:
    """Generate a 16-frame charred fire-pit log strip with bark grain and breathing embers."""
    bark_noise = periodic_field(rng, ((8, 0.7), (4, 0.6), (2, 0.35)))
    crack_noise = periodic_field(rng, ((4, 0.9), (2, 0.85)))
    char_jitter = [[rng.randint(-4, 4) for _ in range(SIZE)] for _ in range(SIZE)]
    # Match the horizontal split bark ridges and dark seams of base fire_pit.png.
    seams = {0, 17, 23, 24, 31}
    bark_grooves = (6, 12, -16, -4, 8, 14, -14, -2)
    frames: Grid = []
    for frame in range(EMBER_FRAMES):
        phase = math.tau * frame / EMBER_FRAMES
        tile = blank_canvas()
        for y in range(SIZE):
            seam_boost = 0.48 if y in seams else 0.0
            groove = bark_grooves[y % len(bark_grooves)]
            for x in range(SIZE):
                center_heat = max(0.0, 1.0 - abs(x - 15.5) / 8.0)
                pulse = 0.78 + 0.22 * math.sin(phase + x * 0.48 + y * 0.35)
                crack = max(0.0, crack_noise[y][x] - 0.10)
                heat = (
                    seam_boost * (0.45 + 0.85 * center_heat)
                    + crack * (0.38 + 1.08 * center_heat)
                ) * pulse
                if heat > 0.74:
                    col = (255, 212, 82)
                elif heat > 0.48:
                    col = (242, 106, 20)
                elif heat > 0.28:
                    col = (168, 44, 16)
                elif heat > 0.18:
                    col = (84, 30, 18)
                else:
                    ash = max(0.0, bark_noise[y][x] * 0.45 + 0.32)
                    burnt_bark = blend_rgb((92, 54, 34), CHAR_DARK, center_heat * 0.72)
                    col = shift(
                        blend_rgb(burnt_bark, CHAR_ASH, ash * 0.48),
                        groove + char_jitter[y][x],
                    )
                paint_pixel(tile, x, y, col)
        frames.extend(tile)
    return frames


def particle_flame_tongue(rng: random.Random) -> Grid:
    """Paint an 8-frame 32x32 soft flame-tongue strip morphing from plump teardrop to curling wisp."""
    # Asymmetric lean and twist phases keep every tongue organic rather than symmetric cones.
    lean_sign = rng.choice((-1.0, 1.0))
    frames: Grid = []
    for frame in range(FLAME_PARTICLE_FRAMES):
        age = frame / (FLAME_PARTICLE_FRAMES - 1)
        tile = blank_canvas()
        # Rounded base sits near y=26 and tapers smoothly upward without flat cuts or needle pins.
        base_cy = 18.0 - 2.6 * age
        half_h = 8.4 + 2.8 * math.sin(age * math.pi * 0.8) - 2.0 * (age**1.7)
        base_rx = 9.2 * (1.0 - 0.48 * (age**1.15))
        curl_amp = lean_sign * (1.2 + 3.8 * age)
        wisp_phase = age * 3.6
        for y in range(SIZE):
            v = (base_cy + half_h - y) / max(1.0, 2.0 * half_h)
            if v <= 0.0 or v >= 1.0:
                continue
            # True teardrop envelope: smoothly zero at BOTH bottom base (v=0) and tip (v=1).
            shape_v = math.sin(v * math.pi) ** 0.72 * ((1.0 - v) ** 0.58) * 1.48
            rx = base_rx * shape_v
            if rx <= 0.25:
                continue
            sway = curl_amp * (v**1.4) * math.sin(wisp_phase + v * 2.6)
            center_x = 15.5 + sway
            for x in range(SIZE):
                dx = (x - center_x) / rx
                # Gently pinch upper neck in late frames so small flamelets drift loose organically.
                neck = 0.0
                if age > 0.52 and 0.44 < v < 0.68:
                    neck = (age - 0.52) * 0.92 * (1.0 - abs(v - 0.56) / 0.12)
                dist = abs(dx) + neck
                if dist >= 1.08:
                    continue
                falloff = max(0.0, 1.0 - (dist / 1.08) ** 1.7)
                # Fade top tip softly so late-frame wisps dissolve smoothly into smoke.
                tip_fade = min(1.0, (1.0 - v) * 3.4) * min(1.0, v * 4.2)
                body_alpha = falloff * tip_fade * (1.0 - 0.28 * (age**1.3))
                core_lum = round(235 + 20 * max(0.0, 1.0 - dist))
                alpha = round(max(0.0, min(1.0, body_alpha)) * OPAQUE)
                if alpha > 0:
                    tile[y][x] = (core_lum, core_lum, core_lum, alpha)
        frames.extend(tile)
    return frames


def particle_flame_core(rng: random.Random) -> Grid:
    """Paint a slim vertical incandescent teardrop glow for overlapping white-hot fire hearts."""
    tile = blank_canvas()
    _ = rng
    for y in range(SIZE):
        for x in range(SIZE):
            nx = (x - 15.5) / 7.4
            ny = (y - 17.5) / 12.6
            if ny < 0.0:
                nx /= max(0.42, 1.0 + ny * 0.52)
            d = math.hypot(nx, ny)
            if d < 1.0:
                alpha = math.exp(-3.6 * d * d) * (1.0 - d * d)
                a_byte = round(max(0.0, min(1.0, alpha)) * OPAQUE)
                if a_byte > 0:
                    tile[y][x] = (255, 255, 255, a_byte)
    return tile


def particle_spark(rng: random.Random) -> Grid:
    """Paint a tiny 16x16 luminous ember bead with a smooth fading halo."""
    tile = [[(0, 0, 0, 0)] * SPARK_SIZE for _ in range(SPARK_SIZE)]
    _ = rng
    for y in range(SPARK_SIZE):
        for x in range(SPARK_SIZE):
            d = math.hypot(x - 7.5, y - 7.5) / 6.2
            if d < 1.0:
                core = 1.0 if d < 0.25 else math.exp(-3.2 * (d - 0.18) ** 2)
                alpha = core * (1.0 - d**2)
                a_byte = round(max(0.0, min(1.0, alpha)) * OPAQUE)
                if a_byte > 0:
                    tile[y][x] = (255, 255, 255, a_byte)
    return tile


def particle_smoke(rng: random.Random) -> Grid:
    """Paint a soft asymmetric multi-lobe billowing smoke puff with gentle internal shading."""
    # Five overlapping soft radial puffs yield organic cloud silhouettes when randomly rotated.
    lobes = [
        (15.5, 15.5, 9.8, 0.92),
        (11.0, 14.0, 6.8, 0.72),
        (20.0, 14.5, 6.5, 0.68),
        (13.5, 19.5, 6.6, 0.60),
        (18.5, 11.5, 6.2, 0.76),
    ]
    wisp = periodic_field(rng, ((8, 0.7), (4, 0.65), (2, 0.4)))
    tile = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            density = 0.0
            for cx, cy, rad, weight in lobes:
                d = math.hypot(x - cx, y - cy) / rad
                if d < 1.0:
                    puff = ((1.0 - d * d) ** 1.8) * weight
                    density = max(density, puff)
            # Soft noise breaks up circular rims without hard speckling.
            edge_dist = math.hypot(x - 15.5, y - 15.5) / 14.5
            mask = max(0.0, 1.0 - edge_dist**3)
            density = max(0.0, min(1.0, density + 0.12 * wisp[y][x])) * mask
            alpha = round(density * 185.0)
            if alpha > 0:
                # Top-lit soft cloud gradient helps smoke read dimensional even when backlit.
                lum = round(185 + 55 * max(0.0, 1.0 - y / (SIZE - 1)) + 16 * wisp[y][x])
                lum = max(145, min(250, lum))
                tile[y][x] = (lum, lum, lum, alpha)
    return tile


def item3d_clay(rng: random.Random) -> Grid:
    """Paint the handheld wet clay lump with rounded top sheen and grounded damp base."""
    field = periodic_field(rng, ((8, 0.9), (4, 0.5)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            if y < 22:
                dist = math.hypot((x - 15.0) / 7.5, (y - 15.0) / 7.0)
                lift = round(max(0.0, 1.0 - dist) * 18.0 - max(0.0, dist - 0.75) * 18.0)
                col = blend_rgb(
                    CLAY_RAW_BASE, CLAY_RAW_SHEEN, max(0.0, 0.45 - dist * 0.4)
                )
                col = shift(col, lift + round(val * 8.0) + rng.randint(-4, 4))
            else:
                drop = round((26.0 - y) * 3.2)
                col = shift(CLAY_RAW_BASE, drop + round(val * 8.0) + rng.randint(-5, 5))
            paint_pixel(rows, x, y, col)
    return rows


def item3d_dry_grass(rng: random.Random) -> Grid:
    """Paint the slender cinched grass-bundle core with two pale crooked hemp cord wraps."""
    stalk_tones = (
        STRAW_PALE,
        STRAW_LIGHT,
        STRAW_MID,
        STRAW_DARK,
        (134, 114, 58),
    )
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Two off-kilter pale grass-cord ties evoke the rustic hand-tied VS feel.
            cord_l = x == 12 + (1 if y % 6 < 2 else 0)
            cord_r = x == 19 + (1 if (y + 2) % 6 < 2 else 0)
            if cord_l or cord_r:
                paint_pixel(rows, x, y, shift((206, 190, 142), rng.randint(-9, 9)))
            else:
                stalk = stalk_tones[(y + (x // 4)) % len(stalk_tones)]
                mottle = (
                    -14 if (x + y * 3) % 7 == 0 else (8 if (x * 2 + y) % 9 == 0 else 0)
                )
                edge_shadow = -12 if y in (31, 29) else 0
                paint_pixel(
                    rows, x, y, shift(stalk, mottle + edge_shadow + rng.randint(-7, 7))
                )
    return rows


def item3d_dry_grass_ends(rng: random.Random) -> Grid:
    """Paint straight horizontal 1px and 2px dry-grass stalks on a 32x32 sheet (2 px per unit)."""
    olive_deep: RGB = (112, 94, 46)
    warm_ochre: RGB = (166, 128, 52)
    amber_straw: RGB = (204, 166, 74)
    wheat_sun: RGB = (234, 210, 128)
    wheat_tip: RGB = (242, 222, 146)
    # (top_row, thickness_px, length_px, root_color, tip_color)
    stalks: tuple[tuple[int, int, int, RGB, RGB], ...] = (
        (1, 1, 14, olive_deep, wheat_sun),
        (4, 1, 11, STRAW_DARK, STRAW_LIGHT),
        (7, 1, 16, warm_ochre, wheat_tip),
        (10, 2, 11, olive_deep, amber_straw),
        (14, 1, 12, STRAW_MID, wheat_sun),
        (17, 1, 15, olive_deep, wheat_tip),
        (20, 1, 10, STRAW_DARK, amber_straw),
        (23, 2, 10, STRAW_DARK, STRAW_LIGHT),
        (27, 1, 13, warm_ochre, wheat_sun),
        (30, 1, 9, olive_deep, STRAW_LIGHT),
    )
    rows = blank_canvas()
    for y0, thick, length, root_col, tip_col in stalks:
        for dy in range(thick):
            shade_bias = -9 if (thick == 2 and dy == 1) else 0
            for x in range(length):
                t = x / max(1, length - 1)
                col = blend_rgb(root_col, tip_col, t**0.92)
                # Subtle node tick breaks monotony on long stalks while staying strictly straight.
                node = -10 if x in (5, 10) and dy == 0 else 0
                paint_pixel(
                    rows,
                    x,
                    y0 + dy,
                    shift(col, shade_bias + node + rng.randint(-6, 6)),
                )
    return rows


BLOCK_GENERATORS = {
    "clay_raw": clay_raw,
    "clay_fired": clay_fired,
    "storage_vessel_fired": storage_vessel_fired,
    "storage_vessel_top": storage_vessel_top,
    "flowerpot_fired": flowerpot_fired,
    "flowerpot_top": flowerpot_top,
    "clay_soil": clay_soil,
    "clay_turf_overlay": clay_turf_overlay,
    "kiln_grass": kiln_grass,
    "kiln_grass_top": kiln_grass_top,
    "kiln_sticks": kiln_sticks,
    "kiln_sticks_ns": kiln_sticks_ns,
    "kiln_logs": kiln_logs,
    "kiln_embers": kiln_embers,
    "kiln_coal_bed": kiln_coal_bed,
    "fire_pit_embers": fire_pit_embers,
}

ITEM3D_GENERATORS = {
    "clay": item3d_clay,
    "dry_grass": item3d_dry_grass,
    "dry_grass_ends": item3d_dry_grass_ends,
}

PARTICLE_GENERATORS = {
    "flame_tongue": particle_flame_tongue,
    "flame_core": particle_flame_core,
    "spark": particle_spark,
    "smoke": particle_smoke,
}


def generate_all(output_dir: Path) -> None:
    """Write every pottery block, item3d, particle and inventory icon PNG deterministically."""
    for folder, table, prefix in (
        ("block", BLOCK_GENERATORS, "block:"),
        ("item3d", ITEM3D_GENERATORS, "item3d:"),
        ("particle", PARTICLE_GENERATORS, "particle:"),
    ):
        target = output_dir / folder
        target.mkdir(parents=True, exist_ok=True)
        for name, generator in table.items():
            rows = generator(random.Random(f"{prefix}{name}"))
            (target / f"{name}.png").write_bytes(encode(rows))

    icon_dir = output_dir / "item"
    icon_dir.mkdir(parents=True, exist_ok=True)
    for name in ITEM_ICON_SPRITES:
        (icon_dir / f"{name}.png").write_bytes(encode(render_icon(name)))


def main() -> None:
    """Parse an optional output root directory and regenerate all pottery textures."""
    output_dir = Path(sys.argv[1]) if len(sys.argv) > 1 else DEFAULT_OUTPUT
    generate_all(output_dir)


if __name__ == "__main__":
    main()
