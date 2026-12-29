"""Paint block textures for the crushing stone bench and the dual-compartment ore bin."""

from __future__ import annotations

import math
import random

from blocks.terrain import rock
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

# Crushing stone palettes: dark weathered oak stump + cool dressed andesite slab + stone dust.
STUMP_BARK_DARK: RGB = (58, 38, 22)
STUMP_BARK_MID: RGB = (102, 70, 42)
STUMP_BARK_LIT: RGB = (142, 102, 64)
STONE_PIT_DARK: RGB = (62, 64, 68)
STONE_PIT_MID: RGB = (100, 102, 108)
STONE_DUST: RGB = (218, 214, 206)
STONE_DUST_SHADE: RGB = (176, 172, 164)
CHIP_DARK: RGB = (74, 76, 82)
CHIP_MID: RGB = (130, 132, 138)
CHIP_LIT: RGB = (182, 184, 186)
CHIP_COPPER: RGB = (186, 108, 64)

# Ore bin timber harmonized with workbenches.py (oil_press_wood / trough_wood warmth).
FRAME_DARK: RGB = (84, 54, 28)
FRAME_MID: RGB = (132, 88, 46)
FRAME_LIT: RGB = (172, 122, 70)
PLANK_DARK: RGB = (102, 68, 36)
PLANK_MID: RGB = (154, 108, 60)
PLANK_LIT: RGB = (192, 144, 88)
IRON_DARK: RGB = (56, 54, 54)
IRON_LIT: RGB = (102, 98, 96)

# Ore chunk heap palette (chunky matte grey mined rock with muted mineral glints).
CHUNK_CREVICE: RGB = (48, 48, 52)
CHUNK_DARK: RGB = (78, 80, 86)
CHUNK_MID: RGB = (120, 122, 128)
CHUNK_LIT: RGB = (162, 164, 168)
CHUNK_FLECKS: tuple[RGB, ...] = (
    (184, 106, 62),  # copper trace
    (74, 142, 102),  # malachite trace
    (154, 74, 58),  # hematite trace
    (202, 194, 176),  # quartz speck
)

# Crushed metal nugget heap palette (fine rounded metallic pebbles in warm dark shadow).
NUGGET_CREVICE: RGB = (64, 56, 48)
NUGGET_SWATCHES: tuple[tuple[RGB, RGB, RGB], ...] = (
    ((118, 58, 32), (186, 104, 58), (222, 148, 92)),  # native copper
    ((62, 66, 74), (108, 114, 124), (150, 158, 168)),  # iron / magnetite
    ((102, 110, 120), (156, 164, 174), (200, 206, 212)),  # tin / silver
    ((132, 94, 34), (192, 146, 58), (228, 194, 96)),  # gold / sphalerite trace
)


def crushing_stone_base(rng: random.Random) -> Grid:
    """Paint high-contrast vertical oak bark ridges for the stout log stump under the slab."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.5), (2, 0.3)))
    rows = blank_canvas()
    # Strong irregular bark furrows read clearly as unpeeled timber from 3/4 view.
    furrows = (-2, 1, 2, -1, -2, 0, 2, 1, -2, -1, 1, 2, 0, -2, 1, -1)
    for y in range(SIZE):
        top_shadow = max(0.0, (8 - y) / 9.0) * 0.45
        bot_damp = max(0.0, (y - 25) / 8.0) * 0.30
        for x in range(SIZE):
            ridge = furrows[(x + round(field[y][x] * 1.2)) % len(furrows)]
            val = 0.48 + 0.28 * field[y][x] + ridge * 0.20
            col = (
                blend_rgb(STUMP_BARK_MID, STUMP_BARK_LIT, min(1.0, (val - 0.5) * 1.9))
                if val > 0.50
                else blend_rgb(STUMP_BARK_DARK, STUMP_BARK_MID, max(0.0, val * 2.0))
            )
            col = blend_rgb(col, (40, 26, 16), top_shadow + bot_damp)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def crushing_stone_side(rng: random.Random) -> Grid:
    """Paint thick rough-dressed stone slab sides with chisel marks and chipped upper edges."""
    rows = rock("andesite", rng)
    field = periodic_field(rng, ((8, 0.75), (4, 0.5)))
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            if y >= 22:
                col = blend_rgb(col, STONE_PIT_DARK, (y - 21) / 14.0)
            if y <= 3:
                col = blend_rgb(col, STONE_DUST_SHADE, 0.32 if y == 0 else 0.16)
            if y == 14 and (x + round(field[y][x] * 3)) % 5 != 0:
                col = blend_rgb(col, STONE_PIT_DARK, 0.28)
            if (x < 7 and y < 7 and x + y < 9) or (
                x > 24 and y < 6 and (31 - x) + y < 8
            ):
                col = blend_rgb(col, CHIP_DARK, 0.58)
            if y < 10 and x in (11, 12, 20, 21) and y < (8 if x in (12, 20) else 5):
                col = blend_rgb(col, STONE_DUST, 0.40)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def crushing_stone_top(rng: random.Random) -> Grid:
    """Paint the hammered crushing slab top with a wide dusty pit and angular gravel chips."""
    rows = rock("andesite", rng)
    field = periodic_field(rng, ((8, 0.8), (4, 0.55), (2, 0.3)))
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            dx = x - 15.5
            dy = y - 15.5
            r = math.hypot(dx, dy)
            # Softened octagonal pit slightly wider than before for a hammered concave look.
            if r < 8.4:
                dust = max(0.0, 1.0 - r / 8.6)
                pit_base = blend_rgb(
                    STONE_PIT_DARK, STONE_PIT_MID, 0.42 + 0.28 * field[y][x]
                )
                col = blend_rgb(pit_base, STONE_DUST, 0.28 + dust * 0.54)
                if dx < -2.0 and dy < -2.0 and r > 4.6:
                    col = blend_rgb(col, STONE_PIT_DARK, 0.50)
            elif r < 10.4:
                col = blend_rgb(
                    col, STONE_PIT_DARK if (dx + dy) < 0 else CHIP_LIT, 0.42
                )
            else:
                if field[y][x] > 0.20:
                    col = blend_rgb(col, STONE_DUST_SHADE, 0.36)
                if (x > 24 and y < 7) or (x > 23 and y > 24) or (x < 7 and y < 7):
                    col = blend_rgb(col, CHIP_DARK, 0.46)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))

    # Crisp angular crushed rock chips inside the shallow pit.
    chips = (
        (10, 13, 3, 2, CHIP_LIT),
        (17, 11, 2, 2, CHIP_MID),
        (19, 17, 3, 2, CHIP_LIT),
        (13, 19, 2, 2, CHIP_DARK),
        (15, 15, 2, 2, CHIP_COPPER),
        (12, 16, 1, 1, STONE_DUST),
        (21, 14, 1, 1, CHIP_DARK),
        (16, 20, 2, 1, CHIP_MID),
        (9, 18, 1, 1, CHIP_LIT),
        (22, 19, 1, 1, CHIP_LIT),
    )
    for cx, cy, w, h, ccol in chips:
        for dy in range(h):
            for dx in range(w):
                tone = shift(ccol, 16 if (dx == 0 and dy == 0) else -14)
                paint_pixel(rows, cx + dx, cy + dy, tone)
    for cx, cy, w, h, _ in chips[:5]:
        for dx in range(w):
            px, py = cx + dx, cy + h
            paint_pixel(
                rows, px, py, blend_rgb(color_at(rows, px, py), STONE_PIT_DARK, 0.58)
            )
    return rows


def crushing_stone_chip(rng: random.Random) -> Grid:
    """Paint broken rock chunks lying loose inside the crushing stone hollow."""
    rows = rock("andesite", rng)
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            if (x + y * 2) % 9 == 0:
                col = blend_rgb(col, STONE_DUST, 0.44)
            elif (x * 3 - y) % 13 == 0:
                col = blend_rgb(col, CHIP_COPPER, 0.58)
            paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
    return rows


def mineral_bin_frame(rng: random.Random) -> Grid:
    """Paint heavy vertical oak corner posts and divider beams with iron straps."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            grain = round(math.sin((x + field[y][x] * 1.8) * 1.5) * 7.0)
            col = blend_rgb(FRAME_DARK, FRAME_MID, 0.5 + 0.34 * field[y][x])
            if field[y][x] > 0.22:
                col = blend_rgb(col, FRAME_LIT, 0.25)
            if x in (0, 31) or y in (0, 31):
                col = blend_rgb(col, FRAME_DARK, 0.42)
            paint_pixel(rows, x, y, shift(col, grain + rng.randint(-4, 4)))
    for py in (5, 6, 25, 26):
        for x in range(SIZE):
            strap = IRON_LIT if py in (5, 25) else IRON_DARK
            paint_pixel(rows, x, py, shift(strap, rng.randint(-4, 4)))
    return rows


def _plank_wall(rng: random.Random, *, low_front: bool) -> Grid:
    """Paint horizontal thick hewn oak planks with bevel seams and iron nails."""
    field = periodic_field(rng, ((8, 0.75), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    seam_rows = (0, 10, 21, 31) if low_front else (0, 8, 16, 24, 31)
    for y in range(SIZE):
        is_seam = y in seam_rows
        is_hi = (y - 1) in seam_rows
        is_lo = (y + 1) in seam_rows
        for x in range(SIZE):
            grain = round(math.sin((y + field[y][x] * 2.0) * 1.4) * 6.0)
            col = blend_rgb(PLANK_DARK, PLANK_MID, 0.50 + 0.36 * field[y][x])
            if field[y][x] > 0.24:
                col = blend_rgb(col, PLANK_LIT, 0.22)
            if is_seam:
                col = blend_rgb(col, FRAME_DARK, 0.65)
            elif is_hi:
                col = shift(col, 14)
            elif is_lo:
                col = shift(col, -12)
            if y > 27:
                col = blend_rgb(col, FRAME_DARK, (y - 27) / 8.0)
            paint_pixel(rows, x, y, shift(col, grain + rng.randint(-4, 4)))

    nail_ys = (5, 15, 26) if low_front else (4, 12, 20, 27)
    for ny in nail_ys:
        for nx in (5, 26):
            paint_pixel(rows, nx, ny, IRON_DARK)
            paint_pixel(rows, nx + 1, ny, IRON_LIT)
    if low_front:
        for y in range(SIZE):
            if y % 2 == 0:
                paint_pixel(
                    rows, 15, y, blend_rgb(color_at(rows, 15, y), FRAME_DARK, 0.35)
                )
                paint_pixel(
                    rows, 16, y, blend_rgb(color_at(rows, 16, y), FRAME_DARK, 0.35)
                )
    return rows


def mineral_bin_side(rng: random.Random) -> Grid:
    """Paint thick horizontal oak side/back plank siding for the ore bin."""
    return _plank_wall(rng, low_front=False)


def mineral_bin_front(rng: random.Random) -> Grid:
    """Paint the shorter front retaining plank panel with subtle wear and iron nails."""
    return _plank_wall(rng, low_front=True)


def mineral_bin_chunks(rng: random.Random) -> Grid:
    """Paint a chunky heap of angular grey mined ore blocks inside the left bin compartment."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            paint_pixel(rows, x, y, shift(CHUNK_CREVICE, rng.randint(-5, 5)))

    chunks = (
        (5, 5, 4.2, 3.6),
        (14, 4, 4.6, 3.5),
        (23, 6, 4.3, 3.8),
        (30, 5, 3.6, 3.2),
        (3, 13, 3.9, 3.7),
        (11, 13, 4.5, 4.0),
        (20, 14, 4.8, 3.9),
        (28, 15, 4.0, 3.5),
        (6, 22, 4.4, 3.8),
        (15, 22, 4.3, 3.9),
        (24, 23, 4.6, 3.7),
        (4, 29, 3.9, 3.3),
        (13, 30, 4.4, 3.4),
        (22, 30, 4.2, 3.2),
        (30, 28, 3.8, 3.5),
    )
    for idx, (cx, cy, rx, ry) in enumerate(chunks):
        fleck_col = CHUNK_FLECKS[idx % len(CHUNK_FLECKS)] if idx % 2 == 0 else None
        for dy in range(-5, 6):
            for dx in range(-5, 6):
                dist = 0.65 * math.hypot(dx / rx, dy / ry) + 0.35 * max(
                    abs(dx) / rx, abs(dy) / ry
                )
                if dist > 0.94:
                    continue
                px, py = (cx + dx) % SIZE, (cy + dy) % SIZE
                if dx < -0.5 and dy < -0.5:
                    col = CHUNK_LIT
                elif dx > 1.0 or dy > 1.0 or dist > 0.78:
                    col = CHUNK_DARK
                else:
                    col = CHUNK_MID
                if (
                    fleck_col is not None
                    and (dx, dy) in ((0, -1), (1, 0), (-1, 1))
                    and rng.random() < 0.75
                ):
                    col = blend_rgb(col, fleck_col, 0.85)
                paint_pixel(rows, px, py, shift(col, rng.randint(-6, 6)))
    return rows


def mineral_bin_nuggets(rng: random.Random) -> Grid:
    """Paint a dense granular heap of small metallic nuggets without harsh black gaps."""
    rows = blank_canvas()
    # Warm earthy shadow bed reads as deep piled metal pebbles instead of black holes.
    for y in range(SIZE):
        for x in range(SIZE):
            paint_pixel(rows, x, y, shift(NUGGET_CREVICE, rng.randint(-5, 5)))

    # Tightly staggered 3px grid packs nuggets closely so the pile looks full and tactile.
    for gy in range(0, SIZE, 3):
        row_shift = 1 if (gy // 3) % 2 else 0
        for gx in range(0, SIZE, 3):
            cx = (gx + row_shift + rng.randint(-1, 1)) % SIZE
            cy = (gy + rng.randint(-1, 1)) % SIZE
            dark, mid, lit = rng.choices(
                NUGGET_SWATCHES, weights=(0.38, 0.28, 0.20, 0.14), k=1
            )[0]
            for dy in (-1, 0, 1):
                for dx in (-1, 0, 1):
                    if abs(dx) == 1 and abs(dy) == 1 and rng.random() < 0.45:
                        continue
                    px, py = (cx + dx) % SIZE, (cy + dy) % SIZE
                    if dx <= 0 and dy <= 0 and (dx + dy) < 0:
                        col = lit
                    elif dx >= 1 or dy >= 1:
                        col = dark
                    else:
                        col = mid
                    paint_pixel(rows, px, py, shift(col, rng.randint(-5, 5)))
    return rows


def build(out: Output) -> None:
    """Collect block textures for crushing-stone and mineral-bin."""
    out.paint(
        f"{TEXTURES}/block",
        "mining",
        {
            "crushing_stone_base": crushing_stone_base,
            "crushing_stone_side": crushing_stone_side,
            "crushing_stone_top": crushing_stone_top,
            "crushing_stone_chip": crushing_stone_chip,
            "mineral_bin_frame": mineral_bin_frame,
            "mineral_bin_side": mineral_bin_side,
            "mineral_bin_front": mineral_bin_front,
            "mineral_bin_chunks": mineral_bin_chunks,
            "mineral_bin_nuggets": mineral_bin_nuggets,
        },
    )
