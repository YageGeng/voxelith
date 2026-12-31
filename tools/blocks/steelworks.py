"""Paint textures, icons, and animated card models for steelworks (Era IV slice 5)."""

from __future__ import annotations

import math
import random
from functools import partial

from blocks.ironworks import (
    BLOOM_SOOT_DARK,
    BLOOM_SOOT_MID,
    IRON_DARK,
    IRON_MID,
    IRON_RIM,
    CardBuilder,
    emit_model,
)
from blocks.ores import ore_stones_side, ore_stones_top
from blocks.smithing import _hammered_metal_block
from blocks.terrain import rock
from canvas import (
    OPAQUE,
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    blend_rgb,
    color_at,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
    stratified_points,
)
from common import TEXTURES, Card, Output
from items.bronze import BRONZE_RAMPS

# Solid reddish-brown pisolitic bauxite matrix and rounded nodule tones.
BAUXITE_BASE: RGB = (144, 82, 56)
BAUXITE_DARK: RGB = (102, 52, 34)
BAUXITE_LIT: RGB = (176, 108, 72)
BAUXITE_PISOLITE_RIM: RGB = (74, 34, 22)
BAUXITE_PISOLITE_MID: RGB = (128, 66, 42)
BAUXITE_PISOLITE_CORE: RGB = (168, 98, 62)
BAUXITE_GIBBSITE_PALE: RGB = (218, 200, 168)
BAUXITE_GIBBSITE_MID: RGB = (194, 166, 128)
BAUXITE_STONES: tuple[RGB, RGB, RGB] = ((68, 32, 20), (168, 88, 52), (224, 198, 158))

# Deep grey-green host rock densely packed with faceted olive-green crystal grains.
OLIVINE_HOST_DARK: RGB = (38, 46, 40)
OLIVINE_HOST_MID: RGB = (58, 68, 58)
OLIVINE_GRAIN_DARK: RGB = (76, 98, 36)
OLIVINE_GRAIN_MID: RGB = (122, 146, 54)
OLIVINE_GRAIN_LIT: RGB = (162, 182, 76)
OLIVINE_GRAIN_GLINT: RGB = (198, 212, 118)
OLIVINE_STONES: tuple[RGB, RGB, RGB] = ((34, 42, 22), (124, 148, 52), (188, 208, 106))

# Near-black matte rock hosting dark indigo-blue metallic platy ilmenite blades.
ILMENITE_HOST_DARK: RGB = (26, 26, 32)
ILMENITE_HOST_MID: RGB = (44, 44, 52)
ILMENITE_PLATE_DARK: RGB = (26, 38, 62)
ILMENITE_PLATE_MID: RGB = (50, 74, 114)
ILMENITE_PLATE_LIT: RGB = (88, 120, 170)
ILMENITE_PLATE_EDGE: RGB = (144, 174, 218)
ILMENITE_STONES: tuple[RGB, RGB, RGB] = ((16, 22, 36), (60, 86, 134), (146, 176, 218))

# Bright cool blue-grey hammered steel (distinctly cleaner and lighter than dark oxide iron).
STEEL_DARK: RGB = (92, 100, 112)
STEEL_MID: RGB = (146, 156, 170)
STEEL_LIT: RGB = (194, 204, 216)
STEEL_RIM: RGB = (226, 234, 244)
STEEL_GLINT: RGB = (242, 248, 255)

# Three refractory brick tiers: coarse cream-beige (1), denser grey-green (2), fine deep slate (3).
REFRACTORY_TIERS: dict[str, dict[str, RGB]] = {
    "1": {
        "raw_base": (166, 156, 134),
        "raw_dark": (128, 118, 98),
        "raw_lit": (192, 182, 158),
        "fired_base": (214, 198, 160),
        "fired_dark": (176, 158, 122),
        "fired_lit": (236, 224, 190),
        "mortar": (146, 134, 110),
        "scorch": (148, 114, 76),
        "grog": (194, 174, 136),
    },
    "2": {
        "raw_base": (126, 132, 116),
        "raw_dark": (92, 98, 84),
        "raw_lit": (152, 158, 140),
        "fired_base": (158, 166, 144),
        "fired_dark": (120, 128, 108),
        "fired_lit": (188, 196, 174),
        "mortar": (98, 104, 88),
        "scorch": (108, 104, 80),
        "grog": (136, 148, 114),
    },
    "3": {
        "raw_base": (82, 86, 92),
        "raw_dark": (54, 58, 64),
        "raw_lit": (110, 116, 124),
        "fired_base": (96, 102, 110),
        "fired_dark": (66, 72, 80),
        "fired_lit": (128, 136, 146),
        "mortar": (48, 52, 58),
        "scorch": (56, 58, 66),
        "grog": (122, 130, 144),
    },
}

# Forged iron furnace door palette with riveted strap contrast and cold sheen bevels.
FDOOR_DARK: RGB = (36, 36, 40)
FDOOR_MID: RGB = (62, 62, 68)
FDOOR_LIT: RGB = (92, 94, 100)
FDOOR_RIM: RGB = (124, 126, 134)
FDOOR_STRAP_DARK: RGB = (48, 48, 54)
FDOOR_STRAP_MID: RGB = (82, 84, 90)
FDOOR_STRAP_LIT: RGB = (118, 122, 130)
FDOOR_RUST: RGB = (96, 58, 40)
FDOOR_SLIT_EDGE: RGB = (28, 24, 24)

# Heavy carved stone casket palette (cool warm-grey granite distinct from refractory brick).
CASKET_DARK: RGB = (90, 88, 84)
CASKET_MID: RGB = (128, 124, 118)
CASKET_LIT: RGB = (160, 156, 148)
CASKET_MARK: RGB = (74, 72, 68)
CASKET_LID_MID: RGB = (144, 140, 132)
CASKET_LID_LIT: RGB = (176, 172, 162)
CASKET_SEAL_DARK: RGB = (176, 168, 146)
CASKET_SEAL_MID: RGB = (206, 198, 176)
CASKET_SEAL_LIT: RGB = (228, 220, 198)

# Inventory icon palette for the forged iron furnace door.
FURNACE_DOOR_ICON_PALETTE: dict[str, RGB] = {
    "d": FDOOR_DARK,
    "i": FDOOR_MID,
    "I": FDOOR_LIT,
    "s": FDOOR_STRAP_MID,
    "S": FDOOR_STRAP_LIT,
    "r": FDOOR_RIM,
    "e": (14, 12, 14),
    "o": FDOOR_RUST,
}

# Tall narrow forged iron door with twin horizontal view slits, riveted straps, and latch bolt.
FURNACE_DOOR_ICON_SPRITES: dict[str, Sprite] = {
    "furnace_door": (
        3,
        1,
        [
            "dddddddddd",
            "dIIIIIIIIi",
            "rSrSSSrSSd",
            "dIiiiiiiId",
            "dIiIIIIiId",
            "dIieeeeIId",
            "dIIIIIIIIi",
            "rSrSSSrSSd",
            "dIIIIIIoId",
            "dIiiiiiiId",
            "dIieeeeIId",
            "rSrSSSrSSd",
            "dIIIIIIIIi",
            "dddddddddd",
        ],
    ),
}

# Variant metal plate palettes mounted on the front guide beam of the five crushers.
CRUSHER_PLATE_PALETTES: dict[str, tuple[RGB, RGB, RGB]] = {
    "tin_bronze": (
        BRONZE_RAMPS["tin_bronze"].dark,
        BRONZE_RAMPS["tin_bronze"].mid,
        BRONZE_RAMPS["tin_bronze"].hi,
    ),
    "bismuth_bronze": (
        BRONZE_RAMPS["bismuth_bronze"].dark,
        BRONZE_RAMPS["bismuth_bronze"].mid,
        BRONZE_RAMPS["bismuth_bronze"].hi,
    ),
    "black_bronze": (
        BRONZE_RAMPS["black_bronze"].dark,
        BRONZE_RAMPS["black_bronze"].mid,
        BRONZE_RAMPS["black_bronze"].hi,
    ),
    "iron": (IRON_DARK, IRON_MID, IRON_RIM),
    "steel": (STEEL_DARK, STEEL_MID, STEEL_GLINT),
}


def ore_bauxite(rng: random.Random) -> Grid:
    """Paint seamless solid reddish-brown bauxite packed with pisolitic nodules and pale spots."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.55), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            col = (
                blend_rgb(BAUXITE_BASE, BAUXITE_LIT, min(1.0, val * 0.8))
                if val > 0.04
                else blend_rgb(BAUXITE_BASE, BAUXITE_DARK, min(1.0, -val * 0.85))
            )
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))

    # Scatter rounded organic pisolites with varied radii so small grains never turn square.
    for cx, cy in stratified_points(rng, 4):
        radius = rng.uniform(2.35, 3.45)
        span = math.ceil(radius) + 1
        for dy in range(-span, span + 1):
            for dx in range(-span, span + 1):
                # Slight sub-pixel bias breaks 3x3 grid symmetry into smooth pebble silhouettes.
                d = math.hypot(dx + 0.15, dy - 0.15)
                px, py = (int(cx) + dx) % SIZE, (int(cy) + dy) % SIZE
                if radius - 0.72 <= d <= radius + 0.25:
                    col = blend_rgb(color_at(rows, px, py), BAUXITE_PISOLITE_RIM, 0.72)
                    paint_wrap(rows, px, py, shift(col, rng.randint(-3, 3)))
                elif d < radius - 0.72:
                    if dx <= -1 and dy <= -1:
                        col = BAUXITE_PISOLITE_CORE
                    elif d < radius * 0.42:
                        col = (
                            BAUXITE_GIBBSITE_MID
                            if rng.random() < 0.45
                            else BAUXITE_PISOLITE_CORE
                        )
                    else:
                        col = BAUXITE_PISOLITE_MID
                    paint_wrap(rows, px, py, shift(col, rng.randint(-4, 4)))

    # Pale cream gibbsite spots separate bauxite immediately from fractured red hematite.
    for _ in range(18):
        sx, sy = rng.randrange(SIZE), rng.randrange(SIZE)
        paint_wrap(rows, sx, sy, shift(BAUXITE_GIBBSITE_PALE, rng.randint(-5, 5)))
        if rng.random() < 0.55:
            paint_wrap(
                rows,
                sx + rng.choice((-1, 1)),
                sy,
                shift(BAUXITE_GIBBSITE_MID, rng.randint(-5, 5)),
            )
    return rows


def ore_olivine(rng: random.Random) -> Grid:
    """Paint seamless dark grey-green rock densely filled with angular olive-green crystal grains."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.5), (2, 0.3)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            col = blend_rgb(
                OLIVINE_HOST_DARK,
                OLIVINE_HOST_MID,
                max(0.0, min(1.0, 0.5 + val * 0.45)),
            )
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))

    # Dense packed rounded-elliptical olivine grains eliminate isolated '+' cross shapes.
    for cx, cy in stratified_points(rng, 5):
        angle = rng.uniform(0.0, math.pi)
        ca, sa = math.cos(angle), math.sin(angle)
        rx = rng.uniform(2.2, 3.3)
        ry = rng.uniform(1.8, 2.8)
        tone_bias = rng.uniform(-0.14, 0.24)
        span = 4
        for dy in range(-span, span + 1):
            for dx in range(-span, span + 1):
                u = (dx * ca + dy * sa) / rx
                v = (-dx * sa + dy * ca) / ry
                d = math.hypot(u, v)
                if d > 1.04:
                    continue
                px, py = (int(cx) + dx) % SIZE, (int(cy) + dy) % SIZE
                if d > 0.86:
                    col = OLIVINE_HOST_DARK
                elif dx <= -1 and dy <= -1 and tone_bias > 0.0:
                    col = OLIVINE_GRAIN_GLINT
                elif dx + dy < 0:
                    col = blend_rgb(
                        OLIVINE_GRAIN_MID, OLIVINE_GRAIN_LIT, 0.48 + tone_bias
                    )
                else:
                    col = blend_rgb(
                        OLIVINE_GRAIN_DARK, OLIVINE_GRAIN_MID, 0.56 + tone_bias
                    )
                paint_wrap(rows, px, py, shift(col, rng.randint(-4, 4)))
    # Tiny secondary olivine flecks tuck into gaps between larger crystal clusters.
    for _ in range(28):
        fx, fy = rng.randrange(SIZE), rng.randrange(SIZE)
        paint_wrap(rows, fx, fy, shift(OLIVINE_GRAIN_MID, rng.randint(-8, 12)))
    return rows


def ore_ilmenite(rng: random.Random) -> Grid:
    """Paint near-black rock hosting crisp dark-blue metallic platy ilmenite crystal blades."""
    field = periodic_field(rng, ((8, 0.75), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            col = blend_rgb(
                ILMENITE_HOST_DARK,
                ILMENITE_HOST_MID,
                max(0.0, min(1.0, 0.45 + val * 0.42)),
            )
            paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))

    # Overlapping broader tabular plates sell metallic titanium-iron cleavage planes.
    for cx, cy in stratified_points(rng, 4):
        if rng.random() < 0.14:
            continue
        angle = rng.uniform(0.0, math.pi)
        length = rng.uniform(3.4, 5.6)
        half_w = rng.uniform(1.05, 1.65)
        ca, sa = math.cos(angle), math.sin(angle)
        for dy in range(-6, 7):
            for dx in range(-6, 7):
                u = dx * ca + dy * sa
                v = -dx * sa + dy * ca
                if abs(u) > length or abs(v) > half_w:
                    continue
                px, py = (int(cx) + dx) % SIZE, (int(cy) + dy) % SIZE
                # Sharp bevel edge catches dark indigo-blue metallic sheen across each blade.
                if v < -half_w + 0.6:
                    col = (
                        ILMENITE_PLATE_EDGE
                        if abs(u) < length * 0.78
                        else ILMENITE_PLATE_LIT
                    )
                elif v > half_w - 0.55:
                    col = ILMENITE_PLATE_DARK
                elif abs(u) > length - 0.85:
                    col = ILMENITE_PLATE_LIT if u < 0 else ILMENITE_PLATE_DARK
                else:
                    col = ILMENITE_PLATE_MID
                paint_wrap(rows, px, py, shift(col, rng.randint(-3, 3)))
    return rows


def steel_block(rng: random.Random) -> Grid:
    """Paint bright cool blue-grey hammered steel with soft polished sheen and no oxide."""
    rows = _hammered_metal_block(
        rng, STEEL_DARK, STEEL_MID, STEEL_LIT, STEEL_RIM, STEEL_GLINT
    )
    sheen = periodic_field(rng, ((16, 0.7), (8, 0.5), (4, 0.25)))
    for y in range(SIZE):
        for x in range(SIZE):
            cur = color_at(rows, x, y)
            # Soft broad cool sheen reads as brushed steel without stark diagonal stripes.
            if sheen[y][x] > 0.24:
                cur = blend_rgb(cur, STEEL_GLINT, min(0.32, (sheen[y][x] - 0.2) * 0.9))
            elif rng.random() < 0.03:
                cur = blend_rgb(cur, STEEL_GLINT, 0.28)
            if x == 0 or y == 0:
                cur = blend_rgb(cur, STEEL_GLINT, 0.45)
            elif x == SIZE - 1 or y == SIZE - 1:
                cur = blend_rgb(cur, STEEL_DARK, 0.28)
            paint_pixel(rows, x, y, cur)
    return rows


def refractory_single_brick(rng: random.Random, tier: str, *, fired: bool) -> Grid:
    """Paint one stacked raw or kiln-fired refractory brick face matching its tier palette."""
    pal = REFRACTORY_TIERS[tier]
    prefix = "fired" if fired else "raw"
    base, dark, lit = pal[f"{prefix}_base"], pal[f"{prefix}_dark"], pal[f"{prefix}_lit"]
    field = periodic_field(rng, ((8, 0.75), (4, 0.5), (2, 0.22)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            col = (
                blend_rgb(base, lit, min(1.0, val * 0.75))
                if val > 0.04
                else blend_rgb(base, dark, min(1.0, -val * 0.72))
            )
            if fired:
                blush = max(0.0, (x + y - 34) / 30.0) * (0.42 if tier == "1" else 0.26)
                col = blend_rgb(col, pal["scorch"], blush)
            # Finer bevel sharpness rises with tier quality.
            if x == 0 or y == 0:
                col = blend_rgb(col, lit, 0.36 if fired else 0.28)
            elif x == SIZE - 1 or y == SIZE - 1:
                col = blend_rgb(col, dark, 0.48)
            paint_pixel(
                rows,
                x,
                y,
                shift(
                    col, rng.randint(-3 if tier != "3" else -2, 3 if tier != "3" else 2)
                ),
            )
    grog_count = {"1": 24, "2": 14, "3": 6}[tier]
    for _ in range(grog_count):
        gx, gy = rng.randint(2, SIZE - 3), rng.randint(2, SIZE - 3)
        paint_pixel(rows, gx, gy, shift(pal["grog"], rng.randint(-8, 8)))
    return rows


def refractory_wall(rng: random.Random, tier: str) -> Grid:
    """Paint seamless running-bond furnace wall masonry scaled in coarseness across tiers 1-3."""
    pal = REFRACTORY_TIERS[tier]
    dark, lit = pal["fired_dark"], pal["fired_lit"]
    mortar = pal["mortar"]
    field = periodic_field(rng, ((8, 0.75), (4, 0.48), (2, 0.22)))
    rows = blank_canvas()

    # Tier 1 uses thick rustic bricks and wide mortar; tier 2 denser courses; tier 3 fine dressed joints.
    course_h = 8
    brick_w = 16
    joint_px = 2 if tier == "1" else 1
    jitter = 4 if tier == "1" else (3 if tier == "2" else 2)
    grog_prob = {"1": 0.085, "2": 0.04, "3": 0.015}[tier]

    for y in range(SIZE):
        course = y // course_h
        ly = y % course_h
        x_shift = (brick_w // 2) if (course % 2 == 1) else 0
        for x in range(SIZE):
            bx = (x + x_shift) // brick_w
            lx = (x + x_shift) % brick_w
            in_mortar = ly >= course_h - joint_px or lx >= brick_w - joint_px
            if in_mortar:
                col = shift(mortar, rng.randint(-jitter, jitter))
                # Tier 3 hairline joints stay darker and cleaner than coarse sandy tier 1 mortar.
                if tier == "3":
                    col = blend_rgb(col, dark, 0.28)
            else:
                b_hash = ((course * 31 + bx * 17) % 7) - 3
                val = field[y][x]
                col = blend_rgb(
                    dark, lit, max(0.0, min(1.0, 0.54 + val * 0.26 + b_hash * 0.04))
                )
                if tier == "1" and (course + bx) % 4 == 0:
                    col = blend_rgb(col, pal["scorch"], 0.24)
                elif tier == "2" and (course * 3 + bx) % 5 == 0:
                    col = blend_rgb(col, pal["grog"], 0.22)
                elif tier == "3" and ly in (1, 2) and (x + y) % 10 == 0:
                    col = blend_rgb(col, lit, 0.22)
                # Edge bevels inside each brick course.
                if ly == 0 or lx == 0:
                    col = blend_rgb(col, lit, 0.28 if tier != "3" else 0.34)
                elif ly == course_h - joint_px - 1 or lx == brick_w - joint_px - 1:
                    col = blend_rgb(col, dark, 0.26 if tier != "3" else 0.30)
                if rng.random() < grog_prob:
                    col = blend_rgb(
                        col,
                        pal["grog"] if rng.random() < 0.6 else dark,
                        0.62 if tier == "1" else 0.42,
                    )
                col = shift(col, rng.randint(-jitter, jitter))
            paint_pixel(rows, x, y, col)
    # Tier 2 adds a crisp extra vertical header seam with bevels so bricks read denser.
    if tier == "2":
        for y in range(SIZE):
            course = y // course_h
            ly = y % course_h
            if ly < course_h - joint_px:
                seam_x = 8 if course % 2 == 0 else 0
                paint_pixel(rows, seam_x, y, shift(mortar, rng.randint(-2, 2)))
                paint_pixel(
                    rows,
                    (seam_x + 1) % SIZE,
                    y,
                    blend_rgb(color_at(rows, (seam_x + 1) % SIZE, y), lit, 0.28),
                )
    return rows


def refractory_bricks_cracked(rng: random.Random) -> Grid:
    """Paint soot-blackened failed furnace brick split by a bold diagonal jagged crack."""
    rows = refractory_wall(random.Random("steelworks:refractory_bricks_1"), "1")
    soot = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
    for y in range(SIZE):
        for x in range(SIZE):
            cur = color_at(rows, x, y)
            # Heavily char the brick face so failure reads immediately from ten blocks away.
            char_mix = 0.58 + max(0.0, soot[y][x]) * 0.24
            col = blend_rgb(cur, BLOOM_SOOT_DARK, min(0.84, char_mix))
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))

    # Centered diagonal fissure tearing cleanly across the middle of the block face.
    crack_path: list[tuple[int, int]] = []
    cx = 9.0
    for y in range(SIZE):
        cx += 0.42 + rng.uniform(-0.35, 0.45)
        ix = max(3, min(SIZE - 4, round(cx)))
        crack_path.append((ix, y))
        for dx in (-2, -1, 0, 1, 2):
            px = (ix + dx) % SIZE
            if dx in (-1, 0):
                paint_wrap(rows, px, y, (14, 12, 12))
            elif dx == 1 and y % 2 == 0:
                paint_wrap(rows, px, y, (28, 22, 20))
            elif dx == -2:
                paint_wrap(rows, px, y, shift((142, 130, 112), rng.randint(-8, 8)))
            elif dx == 2:
                paint_wrap(rows, px, y, shift((116, 102, 86), rng.randint(-8, 8)))

    # Two bold side forks branch outward so failure reads from every angle.
    branches = (
        (crack_path[8][0], 8, 1, 11),
        (crack_path[22][0], 22, -1, 10),
    )
    for sx, sy, step_x, steps in branches:
        bx, by = sx, sy
        for i in range(steps):
            bx = (bx + step_x) % SIZE
            if i % 2 == 0:
                by = (by + rng.choice((-1, 1))) % SIZE
            paint_wrap(rows, bx, by, (14, 12, 12))
            paint_wrap(rows, bx, (by - 1) % SIZE, (128, 116, 98))
    return rows


def _build_furnace_door_canvas(rng: random.Random) -> Grid:
    """Paint the full 32x64 heavy forged iron furnace door with straps, rivets, bolt, and slit frames."""
    rows = blank_canvas(SIZE, SIZE * 2)
    field = periodic_field(rng, ((8, 0.75), (4, 0.48), (2, 0.25)))
    # Vertical riveted iron sheet base across both halves.
    for y in range(SIZE * 2):
        fy = y % SIZE
        for x in range(SIZE):
            val = field[fy][x]
            col = blend_rgb(
                FDOOR_DARK, FDOOR_MID, max(0.0, min(1.0, 0.56 + val * 0.34))
            )
            # Subtle vertical plate seam at center and heavy outer forged border.
            if x in (0, 1, SIZE - 2, SIZE - 1) or y in (
                0,
                1,
                SIZE * 2 - 2,
                SIZE * 2 - 1,
            ):
                col = (
                    FDOOR_DARK
                    if x in (0, SIZE - 1) or y in (0, SIZE * 2 - 1)
                    else FDOOR_LIT
                )
            elif x == 16:
                col = blend_rgb(col, FDOOR_DARK, 0.55)
            elif x == 17:
                col = blend_rgb(col, FDOOR_LIT, 0.3)
            # Cool forge-scale soot near the sill instead of bright warm brown.
            if y > 56:
                col = blend_rgb(col, FDOOR_DARK, (y - 56) / 14.0 * 0.55)
            elif y > 52 and (x + y) % 7 == 0:
                col = blend_rgb(col, FDOOR_RUST, 0.25)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))

    # Two bold horizontal forged iron hoops on each half, flanking the view slits.
    for y0, y1 in ((4, 8), (24, 28), (36, 40), (56, 60)):
        for y in range(y0, y1):
            for x in range(SIZE):
                if y == y0:
                    col = FDOOR_STRAP_LIT
                elif y == y1 - 1:
                    col = FDOOR_DARK
                else:
                    col = blend_rgb(FDOOR_STRAP_DARK, FDOOR_STRAP_MID, 0.6)
                paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        # Evenly spaced forged dome rivets along every strap.
        for rx in (3, 9, 15, 21, 27):
            rows[y0 + 1][rx] = (*FDOOR_RIM, OPAQUE)
            rows[y0 + 2][rx] = (*FDOOR_DARK, OPAQUE)
            rows[y0 + 1][rx + 1] = (*FDOOR_STRAP_LIT, OPAQUE)

    # Dark recessed iron frames around both horizontal narrow slit windows (y=7..9 in each half -> rows 14..18).
    for base_y in (0, SIZE):
        slit_top = base_y + 14
        slit_bot = base_y + 18
        for x in range(5, 27):
            rows[slit_top - 1][x] = (*FDOOR_SLIT_EDGE, OPAQUE)
            rows[slit_bot][x] = (*FDOOR_RIM, OPAQUE)
        for y in range(slit_top, slit_bot):
            rows[y][5] = (*FDOOR_SLIT_EDGE, OPAQUE)
            rows[y][26] = (*FDOOR_RIM, OPAQUE)

    # Heavy left-side iron barrel hinges matching closed/open door pivot orientation.
    for hy in (5, 25, 37, 57):
        for dy in range(4):
            for x in range(4):
                col = FDOOR_RIM if x in (1, 2) else FDOOR_DARK
                rows[hy + dy][x] = (*col, OPAQUE)

    # Forged sliding bolt plate on the right side near waist height (upper half bottom / lower top).
    for y in range(28, 35):
        for x in range(21, 30):
            col = FDOOR_STRAP_LIT if y == 28 or x == 21 else FDOOR_STRAP_MID
            if y == 34 or x == 29:
                col = FDOOR_DARK
            rows[y][x] = (*col, OPAQUE)
    for x in range(23, 30):
        rows[31][x] = (*FDOOR_RIM, OPAQUE)
        rows[32][x] = (*FDOOR_DARK, OPAQUE)
    return rows


def _furnace_door_slice(rng: random.Random, *, upper: bool, mirror: bool) -> Grid:
    """Slice upper or lower 32x32 iron furnace door face, optionally mirrored for the back."""
    canvas = _build_furnace_door_canvas(rng)
    chunk = canvas[:SIZE] if upper else canvas[SIZE:]
    return chunk[:, ::-1] if mirror else chunk


def furnace_door_edge(rng: random.Random) -> Grid:
    """Paint dark thick forged iron edge grain for the furnace door perimeter and slit jambs."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = blend_rgb(FDOOR_DARK, FDOOR_MID, 0.45 + 0.35 * field[y][x])
            if x in (0, SIZE - 1):
                col = FDOOR_DARK
            elif x == 1:
                col = FDOOR_LIT
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def furnace_door_latch(rng: random.Random) -> Grid:
    """Paint bright brushed iron for the projecting sliding bolt and latch handle."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = FDOOR_STRAP_LIT if (x < 6 or y < 6) else FDOOR_STRAP_MID
            if x > SIZE - 5 or y > SIZE - 5:
                col = FDOOR_DARK
            paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
    return rows


def _chiseled_stone(
    rng: random.Random, dark: RGB, mid: RGB, lit: RGB, *, soot_bottom: bool
) -> Grid:
    """Paint mason-dressed stone with varied broken chisel marks so it never reads as brick."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.48), (2, 0.22)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            col = (
                blend_rgb(mid, lit, min(1.0, val * 0.72))
                if val > 0.04
                else blend_rgb(mid, dark, min(1.0, -val * 0.74))
            )
            # Clean top-left lit bevel and bottom-right shadow bevel frame the carved slab.
            edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
            if edge == 0:
                col = dark
            elif x in (1, 2) or y in (1, 2):
                col = dark if (x >= SIZE - 2 or y >= SIZE - 2) else lit
            elif x in (SIZE - 2, SIZE - 3) or y in (SIZE - 2, SIZE - 3):
                col = dark
            elif edge == 3:
                col = blend_rgb(col, CASKET_MARK, 0.34)
            if soot_bottom and y > 24:
                col = blend_rgb(col, BLOOM_SOOT_MID, (y - 24) / 14.0 * 0.45)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))

    # Broken hand-dressed chisel strokes (varied length and angle) sell authentic carved stone.
    for _ in range(26):
        sx = rng.randint(4, SIZE - 6)
        sy = rng.randint(4, SIZE - 6)
        length = rng.randint(3, 8)
        dy_step = 1 if rng.random() < 0.35 else 0
        for step in range(length):
            px = min(SIZE - 5, sx + step)
            py = min(SIZE - 5, sy + (step * dy_step) // 3)
            paint_pixel(
                rows, px, py, blend_rgb(color_at(rows, px, py), CASKET_MARK, 0.52)
            )
            if py + 1 <= SIZE - 5:
                paint_pixel(
                    rows, px, py + 1, blend_rgb(color_at(rows, px, py + 1), lit, 0.22)
                )
    return rows


def casket_side(rng: random.Random) -> Grid:
    """Paint heavy carved stone casket body side with diagonal chisel marks and soot base."""
    return _chiseled_stone(rng, CASKET_DARK, CASKET_MID, CASKET_LIT, soot_bottom=True)


def casket_lid_side(rng: random.Random) -> Grid:
    """Paint slightly lighter overhanging dressed stone casket lid rim."""
    return _chiseled_stone(
        rng, CASKET_DARK, CASKET_LID_MID, CASKET_LID_LIT, soot_bottom=False
    )


def casket_top(rng: random.Random) -> Grid:
    """Paint thick carved stone casket lid top with recessed chiselled center slab."""
    rows = _chiseled_stone(
        rng, CASKET_DARK, CASKET_LID_MID, CASKET_LID_LIT, soot_bottom=False
    )
    for y in range(6, 26):
        for x in range(6, 26):
            cur = color_at(rows, x, y)
            if x in (6, 25) or y in (6, 25):
                paint_pixel(rows, x, y, CASKET_MARK)
            else:
                paint_pixel(rows, x, y, blend_rgb(cur, CASKET_MID, 0.25))
    return rows


def casket_seal(rng: random.Random) -> Grid:
    """Paint pale warm refractory clay lute seal tucked between casket box and lid."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            col = (
                blend_rgb(CASKET_SEAL_MID, CASKET_SEAL_LIT, min(1.0, val * 0.8))
                if val > 0.04
                else blend_rgb(CASKET_SEAL_MID, CASKET_SEAL_DARK, min(1.0, -val * 0.75))
            )
            # Subtle thumb-smoothed clay ridges along the horizontal seal seam.
            if x % 5 == 0:
                col = blend_rgb(col, CASKET_SEAL_DARK, 0.24)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def crusher_plate(rng: random.Random, variant: str) -> Grid:
    """Paint metal nameplate matching box [5,13,1,11,16,2] projected UVs (x=10..22, y=0..6)."""
    lo, mid, hi = CRUSHER_PLATE_PALETTES[variant]
    field = periodic_field(rng, ((8, 0.6), (4, 0.35)))
    rows = blank_canvas()
    # Fill entire tile cleanly so top/side faces of the badge plate match its metal hue.
    for y in range(SIZE):
        for x in range(SIZE):
            val = 0.5 + 0.32 * field[y][x]
            col = blend_rgb(lo, mid, max(0.0, min(1.0, val * 1.15)))
            if 10 <= x <= 21 and 0 <= y <= 5:
                # Crisp bevel border and twin corner rivets aligned to the front face projection.
                if y == 0 or x == 10:
                    col = hi
                elif y == 5 or x == 21:
                    col = lo
                elif (x + y) % 5 == 0:
                    col = blend_rgb(col, hi, 0.22)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    for rx, ry in ((12, 2), (19, 2)):
        paint_pixel(rows, rx, ry, hi)
        paint_pixel(rows, rx, ry + 1, lo)
    return rows


def crusher_mortar_side(rng: random.Random) -> Grid:
    """Paint stone mortar sides with an iron hoop aligned to projected rows y=24..28 (block y=2..4)."""
    rows = rock("andesite", rng)
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            # Mortar walls sit at block y=2..4 -> mesher projects rows 24..27; base is 28..31.
            if 24 <= y <= 27:
                col = IRON_RIM if y == 24 else (IRON_DARK if y == 27 else IRON_MID)
            elif y >= 30:
                col = blend_rgb(col, (52, 50, 48), 0.38)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    for rx in (4, 12, 20, 28):
        paint_pixel(rows, rx, 25, IRON_RIM)
        paint_pixel(rows, rx, 26, IRON_DARK)
    return rows


def crusher_mortar_top(rng: random.Random) -> Grid:
    """Paint dusty dressed stone mortar basin floor dusted with crushed mineral grit."""
    rows = rock("andesite", rng)
    dust = periodic_field(rng, ((8, 0.7), (4, 0.45)))
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            if 4 <= x <= SIZE - 5 and 4 <= y <= SIZE - 5:
                col = blend_rgb(col, (172, 166, 154), 0.34 + max(0.0, dust[y][x]) * 0.2)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


class CrusherModelBuilder(CardBuilder):
    """Assemble the rotating eccentric cam shaft and the reciprocating stamp models."""

    def cam(self) -> tuple[dict[str, str], list[Card]]:
        """Build Z-axis through shaft with two eccentric cams staggered 180 degrees apart."""
        textures = {
            "axle": "block/power_axle",
            "wood": "block/power_oak_dark",
            "iron": "block/power_iron",
            "bronze": "block/power_bronze",
        }
        cards: list[Card] = []
        # Through square axle aligned along Z (engine rotates to E-W across crusher bearings).
        cards.extend(self._box("axle", 6.0, 6.0, 0.0, 10.0, 10.0, 16.0, faces="ewud"))
        # Two eccentric cam lobes placed at z=4.3..6.7 and z=9.3..11.7 to meet both stamps cleanly.
        for (z0, z1), angle in (((4.3, 6.7), 90.0), ((9.3, 11.7), -90.0)):
            cards.extend(
                self._box(
                    "wood",
                    5.4,
                    5.4,
                    z0,
                    10.6,
                    13.0,
                    z1,
                    rotate=(0.0, 0.0, angle),
                    shade_top=0.96,
                    shade_side=0.91,
                    shade_end=0.87,
                )
            )
            cards.extend(
                self._box(
                    "iron",
                    5.8,
                    11.4,
                    z0 - 0.1,
                    10.2,
                    13.4,
                    z1 + 0.1,
                    uv=(0, 0, 16, 16),
                    rotate=(0.0, 0.0, angle),
                    shade_top=0.98,
                    shade_side=0.92,
                )
            )
            cards.extend(
                self._box(
                    "bronze",
                    5.2,
                    5.2,
                    z0 + 0.4,
                    10.8,
                    10.8,
                    z0 + 1.0,
                    uv=(0, 0, 24, 12),
                    faces="ewud",
                    rotate=(0.0, 0.0, angle),
                    shade_top=0.97,
                )
            )
        return textures, cards

    def stamp(self, metal_tex: str) -> tuple[dict[str, str], list[Card]]:
        """Build one wooden stamp beam with a chunky metal hammer cap at mid-stroke (travel +-3)."""
        textures = {
            "wood": "block/power_oak",
            "dark": "block/power_oak_dark",
            "iron": "block/power_iron",
            "cap": metal_tex,
        }
        cards: list[Card] = []
        # Mid-stroke bottom y=5.5 clears mortar floor y=2.0 even at lowest travel (-3 -> y=2.5).
        x0, x1 = 4.0, 7.0
        # Square oak stamp shaft rising through the top guide slot.
        cards.extend(
            self._box(
                "wood",
                x0,
                9.0,
                6.0,
                x1,
                18.5,
                10.0,
                shade_top=0.99,
                shade_side=0.93,
                shade_end=0.89,
            )
        )
        # Chunky forged metal hammer head cap fitted solidly onto the beam foot.
        cards.extend(
            self._box(
                "cap",
                x0 - 0.4,
                5.5,
                5.6,
                x1 + 0.4,
                9.0,
                10.4,
                shade_top=0.98,
                shade_side=0.93,
                shade_end=0.89,
            )
        )
        # Forged iron collar band locking the metal cap to the oak shaft.
        cards.extend(
            self._box(
                "iron",
                x0 - 0.2,
                8.5,
                5.8,
                x1 + 0.2,
                9.5,
                10.2,
                uv=(0, 0, 24, 10),
                faces="nsewud",
                shade_top=0.96,
                shade_side=0.90,
            )
        )
        # Tappet guide collar near the upper frame crossbeam.
        cards.extend(
            self._box(
                "dark",
                x0 - 0.25,
                12.2,
                5.75,
                x1 + 0.25,
                13.2,
                10.25,
                uv=(0, 0, 24, 10),
                faces="nsewud",
                shade_top=0.95,
                shade_side=0.90,
            )
        )
        return textures, cards


def build(out: Output) -> None:
    """Collect steelworks block textures, furnace door icon, and crusher card models."""
    painters = {
        "ore_bauxite": ore_bauxite,
        "ore_olivine": ore_olivine,
        "ore_ilmenite": ore_ilmenite,
        "ore_stones_bauxite": partial(ore_stones_side, BAUXITE_STONES),
        "ore_stones_bauxite_top": partial(
            ore_stones_top, BAUXITE_STONES, lambda _dx, _dy: None
        ),
        "ore_stones_olivine": partial(ore_stones_side, OLIVINE_STONES),
        "ore_stones_olivine_top": partial(
            ore_stones_top, OLIVINE_STONES, lambda _dx, _dy: None
        ),
        "ore_stones_ilmenite": partial(ore_stones_side, ILMENITE_STONES),
        "ore_stones_ilmenite_top": partial(
            ore_stones_top, ILMENITE_STONES, lambda _dx, _dy: None
        ),
        "steel": steel_block,
        "refractory_bricks_cracked": refractory_bricks_cracked,
        "furnace_door_lower": partial(_furnace_door_slice, upper=False, mirror=False),
        "furnace_door_upper": partial(_furnace_door_slice, upper=True, mirror=False),
        "furnace_door_lower_back": partial(
            _furnace_door_slice, upper=False, mirror=True
        ),
        "furnace_door_upper_back": partial(
            _furnace_door_slice, upper=True, mirror=True
        ),
        "furnace_door_edge": furnace_door_edge,
        "furnace_door_latch": furnace_door_latch,
        "casket_side": casket_side,
        "casket_lid_side": casket_lid_side,
        "casket_top": casket_top,
        "casket_seal": casket_seal,
        "crusher_mortar_side": crusher_mortar_side,
        "crusher_mortar_top": crusher_mortar_top,
    }
    for tier in ("1", "2", "3"):
        painters[f"refractory_brick_raw_{tier}"] = partial(
            refractory_single_brick, tier=tier, fired=False
        )
        painters[f"refractory_brick_fired_{tier}"] = partial(
            refractory_single_brick, tier=tier, fired=True
        )
        painters[f"refractory_bricks_{tier}"] = partial(refractory_wall, tier=tier)

    for variant in CRUSHER_PLATE_PALETTES:
        painters[f"crusher_plate_{variant}"] = partial(crusher_plate, variant=variant)

    out.paint(f"{TEXTURES}/block", "steelworks", painters)
    out.icons(FURNACE_DOOR_ICON_SPRITES, FURNACE_DOOR_ICON_PALETTE)

    builder = CrusherModelBuilder()
    models = {
        "power/crusher-cam": builder.cam(),
        "power/stamp-bronze": builder.stamp("block/tin_bronze"),
        "power/stamp-iron": builder.stamp("block/iron"),
        "power/stamp-steel": builder.stamp("block/steel"),
    }
    for name, (textures, cards) in models.items():
        emit_model(out, name, textures, cards)
