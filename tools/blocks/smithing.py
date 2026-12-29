"""Paint block textures for copper, firewood piles, forge, water channel, crucible, and moulds."""

from __future__ import annotations

import math
import random

import numpy as np
from blocks.terrain import legacy
from canvas import (
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    color_at,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output
from pottery import CHAR_ASH, CHAR_DARK, EMBER_FRAMES

# Solid forged copper block palette aligned with tool_copper.
COPPER_DARK: RGB = (114, 58, 34)
COPPER_MID: RGB = (176, 94, 54)
COPPER_LIT: RGB = (218, 142, 90)
COPPER_RIM: RGB = (232, 168, 114)
COPPER_PATINA: RGB = (92, 142, 120)

# Bronze anvil block palettes aligned with items/bronze.py ramps:
# (dark, mid, lit, rim, subtle corner patina).
BRONZE_BLOCK_PALETTES: dict[str, tuple[RGB, RGB, RGB, RGB, RGB]] = {
    "tin_bronze": (
        (102, 72, 30),
        (168, 128, 60),
        (218, 180, 100),
        (238, 210, 130),
        (90, 132, 108),
    ),
    "bismuth_bronze": (
        (114, 86, 80),
        (180, 148, 134),
        (222, 196, 180),
        (240, 222, 208),
        (102, 136, 132),
    ),
    "black_bronze": (
        (50, 34, 44),
        (90, 64, 76),
        (148, 118, 86),
        (190, 154, 96),
        (94, 82, 116),
    ),
    "poor_bronze": (
        (60, 54, 44),
        (104, 96, 80),
        (140, 132, 114),
        (160, 152, 132),
        (96, 104, 84),
    ),
}

# Stacked split firewood palette aligned with kiln_logs.
WOOD_BARK_DARK: RGB = (70, 48, 30)
WOOD_BARK_MID: RGB = (118, 80, 48)
WOOD_BARK_LIT: RGB = (152, 108, 68)
WOOD_HEART_MID: RGB = (162, 122, 74)
WOOD_HEART_LIT: RGB = (188, 146, 94)

# Refractory ceramic palettes: distinct from warm red earthenware clay_fired.
MOULD_BASE: RGB = (178, 166, 146)
MOULD_DARK: RGB = (132, 122, 106)
MOULD_LIT: RGB = (204, 194, 174)
CRUCIBLE_BASE: RGB = (88, 82, 76)
CRUCIBLE_DARK: RGB = (52, 48, 44)
CRUCIBLE_LIT: RGB = (118, 110, 100)
CRACK_DARK: RGB = (38, 30, 26)
CRACK_EDGE: RGB = (146, 134, 116)

# Water channel slate-clay bed and calm flowing fresh water.
CHANNEL_BASE: RGB = (112, 108, 100)
CHANNEL_DARK: RGB = (76, 72, 66)
CHANNEL_LIT: RGB = (144, 138, 128)
CHANNEL_WATER_DARK: RGB = (56, 90, 96)
CHANNEL_WATER_MID: RGB = (76, 118, 120)
CHANNEL_WATER_LIT: RGB = (116, 156, 156)


def _hammered_metal_block(
    rng: random.Random,
    dark: RGB,
    mid: RGB,
    lit: RGB,
    rim: RGB,
    patina: RGB,
) -> Grid:
    """Paint a solid hammered metal block plate with planished dimples, rim bevel, and patina."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.2)))
    rows = blank_canvas()
    # Broad staggered hammer-peen craters give an authentic forged plate look.
    dimples = (
        (5, 6, 4.0, -12),
        (15, 5, 4.2, 10),
        (25, 7, 3.8, -10),
        (9, 15, 4.4, -14),
        (21, 14, 4.0, 11),
        (29, 17, 3.6, -11),
        (4, 25, 4.0, 10),
        (15, 24, 4.2, -13),
        (26, 26, 4.0, 11),
    )
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            col = (
                blend_rgb(mid, lit, min(1.0, val * 0.75))
                if val > 0.05
                else blend_rgb(mid, dark, min(1.0, -val * 0.7))
            )
            shade = rng.randint(-4, 4)
            for cx, cy, rad, amp in dimples:
                d = math.hypot(x - cx, y - cy)
                if d < rad:
                    t = d / rad
                    shade += round(abs(amp) * 0.4 if t > 0.74 else amp * (1.0 - t))
            # Crisp hand-rolled plate border reads cleanly on troughs, anvils, and fences.
            if x == 0 or y == 0:
                col = blend_rgb(col, rim, 0.28)
            elif x == SIZE - 1 or y == SIZE - 1:
                col = blend_rgb(col, dark, 0.34)
            paint_pixel(rows, x, y, shift(col, shade))
    # Very restrained patina tucked only near seam edges.
    for px, py in ((1, 30), (2, 30), (30, 1), (29, 2), (2, 2), (30, 30)):
        paint_pixel(rows, px, py, blend_rgb(color_at(rows, px, py), patina, 0.35))
    return rows


def copper_block(rng: random.Random) -> Grid:
    """Paint solid hammered copper sheet with subtle planished dimples and rim bevel."""
    return _hammered_metal_block(
        rng, COPPER_DARK, COPPER_MID, COPPER_LIT, COPPER_RIM, COPPER_PATINA
    )


def firewood_side(rng: random.Random) -> Grid:
    """Paint four horizontal stacked courses of split firewood bark and pale split sides."""
    field = periodic_field(rng, ((8, 0.65), (4, 0.45)))
    rows = blank_canvas()
    for y in range(SIZE):
        course = y // 8
        local_y = y % 8
        seam = local_y in (0, 7)
        # Alternate split pale side and darker bark between stacked courses.
        show_split = (course % 2 == 1) and local_y in (2, 3, 4)
        for x in range(SIZE):
            if seam:
                col = WOOD_BARK_DARK
                shade = -10
            elif show_split:
                col = blend_rgb(
                    WOOD_HEART_MID, WOOD_HEART_LIT, 0.35 + 0.3 * field[y][x]
                )
                shade = 4 if local_y == 3 else -6
            else:
                crown = 14 if local_y in (3, 4) else (4 if local_y in (2, 5) else -12)
                col = blend_rgb(
                    WOOD_BARK_DARK, WOOD_BARK_MID, 0.52 + 0.32 * field[y][x]
                )
                if crown > 8:
                    col = blend_rgb(col, WOOD_BARK_LIT, 0.36)
                shade = crown
            paint_pixel(rows, x, y, shift(col, shade + rng.randint(-5, 5)))
    return rows


def firewood_end(rng: random.Random) -> Grid:
    """Paint staggered stacked log end-grain circles packed tightly inside dark bark crevices."""
    rows = blank_canvas()
    centers = (
        (4, 4),
        (12, 4),
        (20, 4),
        (28, 4),
        (8, 12),
        (16, 12),
        (24, 12),
        (0, 12),
        (4, 20),
        (12, 20),
        (20, 20),
        (28, 20),
        (8, 28),
        (16, 28),
        (24, 28),
        (0, 28),
    )
    for y in range(SIZE):
        for x in range(SIZE):
            best_d = 99.0
            for cx, cy in centers:
                dx = min(abs(x - cx), SIZE - abs(x - cx))
                dy = min(abs(y - cy), SIZE - abs(y - cy))
                d = math.hypot(dx, dy)
                best_d = min(best_d, d)
            if best_d > 4.2:
                col: RGB = (38, 26, 18)
            elif best_d > 3.2:
                col = WOOD_BARK_DARK
            else:
                ring = 10 if int(best_d * 1.1) % 2 == 0 else -8
                col = blend_rgb(WOOD_HEART_LIT, WOOD_HEART_MID, best_d / 3.4)
                col = shift(col, ring)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def firewood_embers(rng: random.Random) -> Grid:
    """Generate a 16-frame smouldering firewood pile strip with dark-red glowing seams."""
    ash_noise = periodic_field(rng, ((8, 0.7), (4, 0.6), (2, 0.3)))
    crack_noise = periodic_field(rng, ((4, 0.9), (2, 0.8)))
    jitter = [[rng.randint(-4, 4) for _ in range(SIZE)] for _ in range(SIZE)]
    frames = []
    for frame in range(EMBER_FRAMES):
        phase = math.tau * frame / EMBER_FRAMES
        tile = blank_canvas()
        for y in range(SIZE):
            course_seam = 1.0 if (y % 8 in (0, 7)) else 0.0
            for x in range(SIZE):
                pulse = 0.78 + 0.22 * math.sin(phase + x * 0.42 + y * 0.32)
                crack = max(0.0, crack_noise[y][x] - 0.14)
                heat = max(course_seam * (0.45 + 0.65 * crack), crack * 0.85) * pulse
                if heat > 0.76:
                    col: RGB = (238, 128, 34)
                elif heat > 0.50:
                    col = (182, 54, 18)
                elif heat > 0.28:
                    col = (106, 26, 16)
                elif heat > 0.16:
                    col = (62, 22, 18)
                else:
                    ash = max(0.0, ash_noise[y][x] * 0.5 + 0.25)
                    col = shift(
                        blend_rgb(CHAR_DARK, CHAR_ASH, ash * 0.55), jitter[y][x]
                    )
                paint_pixel(tile, x, y, col)
        frames.append(tile)
    return np.concatenate(frames)


def forge_wall(rng: random.Random) -> Grid:
    """Paint dark soot-seasoned dry-laid basalt/cobblestone masonry for the smithing forge."""
    rows = legacy("cobblestone", rng)
    soot = periodic_field(rng, ((8, 0.75), (4, 0.45)))
    for y in range(SIZE):
        # Upper hearth rim carries heavier smithing soot than the lower base courses.
        top_soot = max(0.0, (12 - y) / 14.0) * 0.42
        for x in range(SIZE):
            col = color_at(rows, x, y)
            col = blend_rgb(
                col, (62, 58, 56), 0.32 + top_soot + max(0.0, soot[y][x]) * 0.15
            )
            # Subtle warm iron-ash grime near the lower corners.
            if y > 26:
                col = blend_rgb(col, (48, 42, 38), (y - 26) / 12.0)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def forge_coals(rng: random.Random) -> Grid:
    """Paint an unlit forge bed of dark angular charcoal lumps dusted with pale ash."""
    lumps = periodic_field(rng, ((4, 0.9), (2, 0.75)))
    ash = periodic_field(rng, ((8, 0.8), (4, 0.5)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            v = lumps[y][x]
            if v > 0.24:
                col: RGB = (62, 58, 54)
            elif v < -0.22:
                col = (24, 22, 22)
            else:
                col = (40, 36, 34)
            if ash[y][x] > 0.30:
                col = blend_rgb(col, (124, 118, 110), 0.48)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def forge_embers(rng: random.Random) -> Grid:
    """Generate a 16-frame intense charcoal forge bed glowing brightest toward the center."""
    lumps = periodic_field(rng, ((4, 0.9), (2, 0.7)))
    drift = periodic_field(rng, ((8, 0.85), (4, 0.45)))
    frames = []
    for frame in range(EMBER_FRAMES):
        phase = math.tau * frame / EMBER_FRAMES
        tile = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                dist = math.hypot(x - 15.5, y - 15.5) / 18.0
                center_boost = max(0.0, 1.0 - dist * 0.85) * 0.35
                wave = 0.5 + 0.5 * math.sin(phase + drift[y][x] * 4.2 + x * 0.22)
                heat = 0.22 + center_boost + 0.44 * lumps[y][x] + 0.26 * wave
                if heat > 0.84:
                    col: RGB = (255, 228, 128)
                elif heat > 0.66:
                    col = (246, 146, 32)
                elif heat > 0.46:
                    col = (206, 66, 18)
                elif heat > 0.32:
                    col = (122, 30, 14)
                else:
                    col = shift(CHAR_DARK, round((lumps[y][x] + 1.0) * 7.0))
                paint_pixel(tile, x, y, col)
        frames.append(tile)
    return np.concatenate(frames)


def channel_stone(rng: random.Random) -> Grid:
    """Paint carved damp slate-stone and clay irrigation channel masonry."""
    field = periodic_field(rng, ((8, 0.75), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        # Soft stone dressing without harsh outer border seams so channels tile cleanly.
        course = y == 16
        damp = 0.16 if 18 <= y <= 27 else 0.0
        for x in range(SIZE):
            v = field[y][x]
            col = (
                blend_rgb(CHANNEL_BASE, CHANNEL_LIT, min(1.0, v * 0.7))
                if v > 0.08
                else blend_rgb(CHANNEL_BASE, CHANNEL_DARK, min(1.0, -v * 0.7))
            )
            if course:
                col = blend_rgb(col, CHANNEL_DARK, 0.26)
            elif damp > 0.0:
                col = blend_rgb(col, (76, 86, 80), damp)
            # Subtle vertical masonry joints staggered per course.
            joint = (x == 16 and y < 16) or (x == 8 and y >= 16)
            if joint:
                col = blend_rgb(col, CHANNEL_DARK, 0.24)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def channel_water(rng: random.Random) -> Grid:
    """Paint calm blue-grey irrigation water with soft longitudinal flow ripples."""
    field = periodic_field(rng, ((8, 0.6), (4, 0.3)))
    rows = blank_canvas()
    for y in range(SIZE):
        v_ang = math.tau * y / SIZE
        for x in range(SIZE):
            u_ang = math.tau * x / SIZE
            # Elongated ripples along Z/Y convey gentle channel flow.
            ripple = (
                math.sin(2 * u_ang + v_ang * 0.5) * 0.30
                + math.cos(u_ang * 3 - v_ang) * 0.18
                + field[y][x] * 0.32
            )
            if ripple > 0.22:
                col = blend_rgb(
                    CHANNEL_WATER_MID,
                    CHANNEL_WATER_LIT,
                    min(0.8, (ripple - 0.18) * 0.9),
                )
            elif ripple < -0.22:
                col = blend_rgb(
                    CHANNEL_WATER_MID,
                    CHANNEL_WATER_DARK,
                    min(0.8, (-ripple - 0.18) * 0.9),
                )
            else:
                col = CHANNEL_WATER_MID
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def mould_fired(rng: random.Random) -> Grid:
    """Paint pale buff-grey refractory casting clay tempered with fine grog sand."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.55), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            col = (
                blend_rgb(MOULD_BASE, MOULD_LIT, min(1.0, val * 0.72))
                if val > 0.08
                else blend_rgb(MOULD_BASE, MOULD_DARK, min(1.0, -val * 0.72))
            )
            if x in (0, 31) or y in (0, 31):
                col = blend_rgb(col, MOULD_DARK, 0.22)
            roll = rng.random()
            if roll < 0.03:
                col = blend_rgb(col, (224, 214, 192), 0.35)
            elif roll < 0.06:
                col = blend_rgb(col, (104, 94, 80), 0.32)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def crucible_fired(rng: random.Random) -> Grid:
    """Paint dark scorched graphite-grey refractory clay built for molten metal."""
    field = periodic_field(rng, ((8, 0.75), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        # Upper rim darkens slightly from repeated forge exposure.
        scorch = max(0.0, (10 - y) / 14.0) * 0.35
        coil = round(math.sin(y * math.tau / 6.0) * 2.5)
        for x in range(SIZE):
            val = field[y][x]
            col = (
                blend_rgb(CRUCIBLE_BASE, CRUCIBLE_LIT, min(1.0, val * 0.7))
                if val > 0.08
                else blend_rgb(CRUCIBLE_BASE, CRUCIBLE_DARK, min(1.0, -val * 0.72))
            )
            col = blend_rgb(col, (34, 30, 28), scorch)
            paint_pixel(rows, x, y, shift(col, coil + rng.randint(-4, 4)))
    return rows


def build(out: Output) -> None:
    """Collect block textures for copper, bronzes, firewood piles, forge, water channels, crucible, and moulds."""
    blocks = {
        "copper": copper_block,
        **{
            name: (lambda rng, p=pal: _hammered_metal_block(rng, *p))
            for name, pal in BRONZE_BLOCK_PALETTES.items()
        },
        "firewood_side": firewood_side,
        "firewood_end": firewood_end,
        "firewood_embers": firewood_embers,
        "forge_wall": forge_wall,
        "forge_coals": forge_coals,
        "forge_embers": forge_embers,
        "channel": channel_stone,
        "channel_water": channel_water,
        "mould_fired": mould_fired,
        "crucible_fired": crucible_fired,
    }
    out.paint(f"{TEXTURES}/block", "smithing", blocks)
