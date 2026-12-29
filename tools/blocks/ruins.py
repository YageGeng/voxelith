"""Paint weathered ruin bricks, cracked storage vessels with seals, bones, old wood, charred timber and bony soil."""

from __future__ import annotations

import math
import random
from functools import partial

from blocks.terrain import COLORS as ROCK_COLORS
from canvas import (
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    color_at,
    flecks,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
)
from common import TEXTURES, Output
from pottery import (
    CLAY_FIRED_BASE,
    CLAY_FIRED_DARK,
    CLAY_FIRED_SOOT,
    CLAY_FIRED_WARM,
    SLIP_BAND_DARK,
    SLIP_BAND_LIGHT,
    clay_fired,
)

# Per-rock tuning so weathered bricks clearly separate from raw rock on the ground and minimap.
# Values: (face_shift, mortar_color, crack_color, moss_color, highlight_shift, shadow_shift)
WEATHERED_BRICK_STYLES: dict[str, tuple[int, RGB, RGB, RGB, int, int]] = {
    "sandstone": (
        -16,
        (128, 106, 76),
        (104, 84, 58),
        (104, 118, 70),
        12,
        -18,
    ),
    "limestone": (
        -22,
        (134, 128, 112),
        (110, 104, 90),
        (104, 118, 72),
        10,
        -20,
    ),
    "slate": (
        28,
        (56, 66, 78),
        (46, 54, 66),
        (88, 108, 68),
        14,
        -16,
    ),
    "basalt": (
        34,
        (40, 42, 46),
        (30, 32, 36),
        (82, 102, 62),
        14,
        -14,
    ),
    "andesite": (
        -16,
        (74, 76, 80),
        (60, 62, 66),
        (90, 108, 66),
        12,
        -18,
    ),
    "granite": (
        -18,
        (88, 80, 82),
        (68, 62, 64),
        (92, 108, 68),
        12,
        -18,
    ),
}

# Staggered ashlar masonry courses (4 rows of 8 px height, uneven block lengths per course).
BRICK_COURSES: tuple[tuple[int, int, tuple[int, ...]], ...] = (
    (0, 8, (0, 14, 24)),
    (8, 16, (6, 18, 28)),
    (16, 24, (2, 16, 26)),
    (24, 32, (8, 20, 30)),
)

# Aged terracotta palette for cracked ruin vessels (dustier and cooler than freshly fired vessels).
DUST_VEIL: RGB = (146, 134, 118)
CRACK_DARK: RGB = (42, 28, 22)
CRACK_EDGE: RGB = (182, 136, 102)

# Seal base colors (base_dark, base_mid, base_light, emblem_main, emblem_hi) for all seven themes.
SEAL_THEMES: dict[str, tuple[RGB, RGB, RGB, RGB, RGB]] = {
    "seeds": (
        (62, 78, 48),
        (92, 112, 68),
        (124, 142, 92),
        (210, 190, 116),
        (240, 224, 158),
    ),
    "grain": (
        (118, 86, 36),
        (164, 124, 52),
        (198, 158, 76),
        (238, 212, 118),
        (250, 232, 164),
    ),
    "forage": (
        (76, 38, 48),
        (114, 54, 68),
        (146, 78, 92),
        (192, 104, 118),
        (118, 156, 86),
    ),
    "ore": (
        (78, 48, 38),
        (122, 72, 50),
        (162, 104, 68),
        (90, 162, 134),
        (238, 162, 96),
    ),
    "tools": (
        (48, 56, 68),
        (76, 88, 104),
        (108, 122, 138),
        (188, 200, 210),
        (166, 124, 76),
    ),
    "farming": (
        (92, 62, 42),
        (132, 90, 60),
        (168, 122, 84),
        (128, 174, 86),
        (216, 186, 124),
    ),
    "arctic": (
        (74, 96, 112),
        (116, 146, 164),
        (156, 186, 202),
        (224, 240, 248),
        (186, 222, 238),
    ),
}

# Antique weathered bone, rotting bleached wood and unlit charcoal timber palettes.
OLD_BONE_BASE: RGB = (204, 194, 166)
OLD_BONE_PALE: RGB = (224, 216, 192)
OLD_BONE_SHADOW: RGB = (146, 136, 112)
OLD_BONE_CRACK: RGB = (98, 90, 74)

OLD_WOOD_BASE: RGB = (114, 98, 82)
OLD_WOOD_WEATHERED: RGB = (134, 122, 108)
OLD_WOOD_DARK: RGB = (74, 62, 52)
OLD_WOOD_SEAM: RGB = (50, 42, 36)
OLD_WOOD_MOSS: RGB = (88, 102, 60)

CHARRED_BASE: RGB = (48, 44, 44)
CHARRED_ASH: RGB = (78, 74, 72)
CHARRED_DEEP: RGB = (28, 25, 26)

# Bony soil: dry greyish-brown earth distinctly paler and stonier than rich soil_medium.
BONY_SOIL_BASE: RGB = (120, 102, 84)
BONY_SOIL_DARK: RGB = (84, 70, 58)
BONY_SOIL_PALE: RGB = (148, 128, 106)


def weathered_bricks(rock_name: str, rng: random.Random) -> Grid:
    """Paint seamless weathered ashlar masonry derived from a rock's base tone and grain."""
    base_shift, mortar_col, crack_col, moss_col, hi_shift, lo_shift = (
        WEATHERED_BRICK_STYLES[rock_name]
    )
    rock_rgb = shift(ROCK_COLORS[rock_name], base_shift)
    field = periodic_field(rng, ((8, 0.7), (4, 0.5), (2, 0.25)))
    moss_field = periodic_field(rng, ((8, 0.9), (4, 0.65), (2, 0.3)))
    rows = blank_canvas()

    # Pre-assign slight per-stone tone variation so individual blocks read apart.
    block_bias: dict[tuple[int, int], int] = {}
    for c_idx in range(len(BRICK_COURSES)):
        for s_idx in range(len(BRICK_COURSES[c_idx][2])):
            block_bias[c_idx, s_idx] = rng.randint(-12, 12)

    for y in range(SIZE):
        c_idx, y0, y1, joints = next(
            (i, a, b, j) for i, (a, b, j) in enumerate(BRICK_COURSES) if a <= y < b
        )
        vy = y - y0
        course_h = y1 - y0
        for x in range(SIZE):
            # Locate distance to the nearest vertical mortar joint wrapping around the tile.
            dists = []
            for s_idx, jx in enumerate(joints):
                next_jx = joints[(s_idx + 1) % len(joints)]
                span = (next_jx - jx) % SIZE
                rel = (x - jx) % SIZE
                if rel < span:
                    dists.append((s_idx, rel, span - rel))
            s_idx, d_left, d_right = dists[0]

            is_h_mortar = vy == 0
            is_v_mortar = d_left == 0
            # Occasional eroded chipped corners widen mortar joints at stone intersections.
            near_corner = (vy in (1, course_h - 1)) and (d_left == 1 or d_right == 1)
            chipped = near_corner and (
                field[y][x] > 0.36 or ((x * 5 + y * 7 + c_idx * 3) % 19 == 0)
            )
            if is_h_mortar or is_v_mortar or chipped:
                col = shift(mortar_col, round(field[y][x] * 7.0) + rng.randint(-4, 4))
                if moss_field[y][x] > 0.34:
                    col = blend_rgb(
                        col, moss_col, min(0.65, (moss_field[y][x] - 0.24) * 1.2)
                    )
                paint_pixel(rows, x, y, col)
                continue

            tone = (
                block_bias[c_idx, s_idx]
                + round(field[y][x] * 10.0)
                + rng.randint(-5, 5)
            )
            if vy == 1 or d_left == 1:
                tone += hi_shift
            elif vy == course_h - 1 or d_right == 1:
                tone += lo_shift
            col = shift(rock_rgb, tone)

            # Rock-specific surface hints tie the ruin bricks back to the local stone.
            if rock_name == "granite":
                roll = rng.random()
                if roll < 0.08:
                    col = blend_rgb(col, (192, 138, 140), 0.5)
                elif roll < 0.14:
                    col = blend_rgb(col, (66, 62, 70), 0.5)
            elif rock_name == "sandstone" and vy in (3, 5):
                col = shift(col, -6 if vy == 3 else 5)
            elif rock_name == "slate" and (x + y * 2) % 9 == 0:
                col = shift(col, -8)
            elif rock_name == "basalt" and x % 5 == 0 and rng.random() < 0.35:
                col = shift(col, -9)

            # Faint mossy creep hugging the mortar joints on shaded edges.
            if (vy == course_h - 1 or d_left == 1) and moss_field[y][x] > 0.44:
                col = blend_rgb(col, moss_col, 0.45)
            paint_pixel(rows, x, y, col)

    # Add two subtle hairline fractures blended toward rock shadow so 3x3 tiling stays organic.
    for _ in range(2):
        cx, cy = rng.randrange(SIZE), rng.randrange(SIZE)
        dx = rng.choice((-1, 1))
        for step in range(rng.randint(3, 5)):
            px, py = cx % SIZE, cy % SIZE
            here = color_at(rows, px, py)
            paint_wrap(rows, px, py, blend_rgb(here, crack_col, 0.58))
            if step == 1:
                paint_wrap(
                    rows, px + 1, py, shift(color_at(rows, (px + 1) % SIZE, py), 7)
                )
            if rng.random() < 0.55:
                cy += 1
            else:
                cx += dx
    # Subtle eroded pitting chips break up flat courses without creating repeating hooks.
    for _ in range(10):
        px, py = rng.randrange(SIZE), rng.randrange(SIZE)
        here = color_at(rows, px, py)
        paint_wrap(rows, px, py, blend_rgb(here, crack_col, 0.36))
    return rows


def cracked_vessel(rng: random.Random) -> Grid:
    """Paint an aged, dusty terracotta vessel wall with dark branching cracks and worn slip band."""
    rows = clay_fired(rng, CLAY_FIRED_BASE)
    dust = periodic_field(rng, ((8, 0.8), (4, 0.55), (2, 0.25)))
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            # Soft pale mineral efflorescence and dust settled in hollows.
            if dust[y][x] > 0.22:
                col = blend_rgb(col, DUST_VEIL, min(0.45, (dust[y][x] - 0.16) * 0.9))
            # Block height is 12/16 -> vertical faces cover rows 8..31 (y=0 bottom is row 31).
            if y >= 27:
                t = (y - 26) / 5.0
                col = blend_rgb(col, CLAY_FIRED_SOOT, 0.42 * t)
            elif y in (8, 9, 10, 11):
                col = shift(blend_rgb(col, CLAY_FIRED_WARM, 0.24), 6 if y == 8 else -4)
            elif y == 13:
                col = blend_rgb(col, CLAY_FIRED_DARK, 0.32)
            # Restrained worn terracotta slip band (incised dark borders around faded cream dashes).
            elif y in (17, 20):
                col = blend_rgb(col, SLIP_BAND_DARK, 0.42)
            elif y in (18, 19):
                if (x + y) % 4 < 2 and dust[y][x] < 0.32:
                    col = blend_rgb(col, SLIP_BAND_LIGHT, 0.48)
                else:
                    col = blend_rgb(col, CLAY_FIRED_DARK, 0.22)
            # Faint weathering lichen/mineral flecks.
            if rng.random() < 0.04:
                col = blend_rgb(col, DUST_VEIL, 0.5)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))

    # One primary diagonal fracture descending from the chipped rim, plus a fine hairline branch.
    primary_crack = (
        (9, 8),
        (10, 9),
        (10, 10),
        (11, 11),
        (11, 12),
        (10, 13),
        (10, 14),
        (11, 15),
        (12, 16),
        (12, 17),
        (13, 18),
        (13, 19),
        (14, 20),
        (14, 21),
    )
    branch_crack = ((10, 13), (9, 14), (8, 15), (8, 16), (7, 17))
    for px, py in primary_crack:
        paint_wrap(rows, px, py, blend_rgb(color_at(rows, px, py), CRACK_DARK, 0.78))
        edge_x = (px + 1) % SIZE
        paint_wrap(
            rows, edge_x, py, blend_rgb(color_at(rows, edge_x, py), CRACK_EDGE, 0.38)
        )
    for px, py in branch_crack:
        paint_wrap(rows, px, py, blend_rgb(color_at(rows, px, py), CRACK_DARK, 0.56))
    return rows


def cracked_vessel_top(rng: random.Random) -> Grid:
    """Paint an aged terracotta rim top with chipped crack lines and dark mouth interior."""
    rows = clay_fired(rng, CLAY_FIRED_BASE)
    for y in range(SIZE):
        for x in range(SIZE):
            col = color_at(rows, x, y)
            col = blend_rgb(col, DUST_VEIL, 0.16)
            dist = math.hypot(x - 15.5, y - 15.5)
            if dist < 5.0:
                depth = max(0.0, 1.0 - dist / 5.0)
                col = blend_rgb(col, (38, 24, 18), 0.55 + 0.35 * depth)
            elif dist < 7.2:
                col = blend_rgb(col, CLAY_FIRED_DARK, 0.36)
            elif dist < 10.0:
                col = shift(blend_rgb(col, CLAY_FIRED_WARM, 0.22), 6)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    for px, py in ((9, 9), (10, 10), (11, 11), (20, 21), (21, 22), (22, 22)):
        paint_pixel(rows, px, py, blend_rgb(color_at(rows, px, py), CRACK_DARK, 0.72))
    return rows


def seal_emblem_pattern(theme: str) -> list[str]:
    """Return a 10x10 stamp centered inside the 12x12 seal mouth (px 10..21)."""
    # '.' transparent, 'M' emblem main, 'H' emblem highlight
    patterns: dict[str, list[str]] = {
        "seeds": [
            "..........",
            "..HH..HH..",
            ".HMM..MMH.",
            ".HMM..MMH.",
            "..MM..MM..",
            "....HH....",
            "...HMMH...",
            "...HMMH...",
            "....MM....",
            "..........",
        ],
        "grain": [
            "....HH....",
            "...HMMH...",
            "..HM.HM...",
            "..MM.MM...",
            "...HMH....",
            "..MM.MM...",
            "...HMH....",
            "....MM....",
            "....MM....",
            "..........",
        ],
        "forage": [
            ".....H....",
            "....HH....",
            "...MMMM...",
            "..MMHMMM..",
            "..MMHMMM..",
            ".MMMHMHMM.",
            ".MMMMMMMM.",
            "..MMMMMM..",
            "...MMMM...",
            "..........",
        ],
        "ore": [
            "..........",
            "....HH....",
            "...HMHH...",
            "..MMMMMM..",
            "..HMHMMM..",
            ".MMHHMMHM.",
            "..MMMMHH..",
            "...MMMM...",
            "..........",
            "..........",
        ],
        "tools": [
            "..HHHHHH..",
            ".HH..MMHH.",
            "....HM....",
            "....HM....",
            "....HM....",
            "...HMM....",
            "...HM.....",
            "..HM......",
            "..HH......",
            "..........",
        ],
        "farming": [
            "..HH..HH..",
            ".HMM..MMH.",
            "..HM..MH..",
            "...HMMH...",
            "....MM....",
            "....MM....",
            "..HHHHHH..",
            ".MMMMMMMM.",
            "..........",
            "..........",
        ],
        "arctic": [
            "....HH....",
            ".H..MM..H.",
            "..H.MM.H..",
            "...HMMH...",
            ".MMMMMMMM.",
            "...HMMH...",
            "..H.MM.H..",
            ".H..MM..H.",
            "....HH....",
            "..........",
        ],
    }
    return patterns[theme]


def vessel_seal(theme: str, rng: random.Random) -> Grid:
    """Paint a clay jar seal whose visible center carries a bold theme-colored wax emblem."""
    dark, mid, light, emb_m, emb_h = SEAL_THEMES[theme]
    field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            dist = math.hypot(x - 15.5, y - 15.5)
            col = blend_rgb(dark, mid, 0.55 + 0.35 * field[y][x])
            # Raised lip right inside the chipped rim box (10..21) frames the stamped emblem.
            if dist < 5.0:
                col = blend_rgb(col, mid, 0.4)
            elif 5.0 <= dist < 6.4:
                col = blend_rgb(col, light, 0.5)
            elif dist >= 6.4:
                col = blend_rgb(col, dark, 0.55)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))

    # Stamp a 1px dark pressed halo beneath the raised theme emblem for crisp readability.
    pattern = seal_emblem_pattern(theme)
    ox, oy = 11, 11
    for dy, line in enumerate(pattern):
        for dx, ch in enumerate(line):
            if ch != ".":
                paint_pixel(rows, ox + dx, oy + dy + 1, shift(dark, -18))
    for dy, line in enumerate(pattern):
        for dx, ch in enumerate(line):
            if ch == "M":
                paint_pixel(rows, ox + dx, oy + dy, emb_m)
            elif ch == "H":
                paint_pixel(rows, ox + dx, oy + dy, emb_h)
    return rows


def old_bone(rng: random.Random) -> Grid:
    """Paint yellowed, weathered antique bone with faint fissures and mineral staining."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            t = 0.5 + 0.5 * field[y][x]
            col = blend_rgb(OLD_BONE_SHADOW, OLD_BONE_BASE, min(1.0, t * 1.15))
            if t > 0.65:
                col = blend_rgb(col, OLD_BONE_PALE, (t - 0.65) / 0.35 * 0.6)
            # Subtle longitudinal porous bone striations.
            if (x * 3 + (y // 4)) % 7 == 0:
                col = shift(col, -6)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    # Very delicate fissures so 3D skull/rib faces read old without repeating dots.
    for _ in range(2):
        cx, cy = rng.randrange(SIZE), rng.randrange(SIZE)
        for _ in range(rng.randint(3, 5)):
            here = color_at(rows, cx % SIZE, cy % SIZE)
            paint_wrap(rows, cx, cy, blend_rgb(here, OLD_BONE_CRACK, 0.36))
            cy += 1
            if rng.random() < 0.45:
                cx += rng.choice((-1, 1))
    flecks(rows, rng, OLD_BONE_SHADOW, 18, spread=6)
    return rows


def old_wood(rng: random.Random) -> Grid:
    """Paint bleached, cracked rotting chest planks with long horizontal wood fibers."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    # Long continuous wood grain prevents old_wood from resembling stone masonry.
    row_bias = [rng.randint(-9, 9) for _ in range(SIZE)]
    for y in range(SIZE):
        board = y // 8
        board_shift = (-7, 5, -3, 8)[board]
        for x in range(SIZE):
            col = blend_rgb(
                OLD_WOOD_BASE, OLD_WOOD_WEATHERED, max(0.0, field[y][x] * 0.65 + 0.35)
            )
            grain = round(math.sin(y * 1.15 + math.sin(x * 0.25 + board) * 1.6) * 6.0)
            col = shift(
                col, board_shift + row_bias[y] // 2 + grain + rng.randint(-4, 4)
            )
            # Only horizontal plank grooves and a single staggered end seam per board pair.
            if y % 8 == 0:
                col = blend_rgb(col, OLD_WOOD_SEAM, 0.68)
            elif y % 8 == 1:
                col = shift(col, 9)
            elif (x + board * 16) % SIZE == 0 and board in (1, 3):
                col = blend_rgb(col, OLD_WOOD_SEAM, 0.58)
            # Subtle weathered dark wood rim framing the chest silhouette.
            if x in (3, 4, 27, 28):
                col = blend_rgb(col, OLD_WOOD_DARK, 0.38)
            # Sparse muted dampness moss along the bottom edge.
            if y > 24 and field[y][x] > 0.34:
                col = blend_rgb(col, OLD_WOOD_MOSS, 0.42)
            paint_pixel(rows, x, y, col)
    # Fine horizontal split-grain cracks running along the planks.
    for sy, sx, length in ((6, 8, 7), (19, 14, 9), (26, 4, 6)):
        for dx in range(length):
            px, py = (sx + dx) % SIZE, sy
            paint_wrap(
                rows, px, py, blend_rgb(color_at(rows, px, py), OLD_WOOD_SEAM, 0.55)
            )
    return rows


def charred(rng: random.Random) -> Grid:
    """Paint unlit blackened charcoal timber with longitudinal grain fissures and ash ridges."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.6), (2, 0.35)))
    rows = blank_canvas()
    # Vertical wood fibers and irregular splits read unmistakably as burnt wood, not brick.
    col_bias = [rng.randint(-7, 7) for _ in range(SIZE)]
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            fiber = round(math.sin(x * 1.1 + math.sin(y * 0.25) * 1.2) * 5.0)
            col = shift(CHARRED_BASE, col_bias[x] // 2 + fiber + round(val * 10.0))
            if val > 0.28:
                col = blend_rgb(col, CHARRED_ASH, min(0.65, (val - 0.18) * 1.1))
            elif val < -0.32:
                col = blend_rgb(col, CHARRED_DEEP, 0.68)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    # Wandering vertical carbon splits run with the grain instead of forming brick rows.
    for sx in (5, 13, 21, 28):
        cx = sx
        for y in range(SIZE):
            if rng.random() < 0.78:
                paint_wrap(rows, cx, y, CHARRED_DEEP)
                if rng.random() < 0.35:
                    paint_wrap(
                        rows, cx + 1, y, blend_rgb(CHARRED_BASE, CHARRED_ASH, 0.45)
                    )
            if rng.random() < 0.22:
                cx = (cx + rng.choice((-1, 1))) % SIZE
    flecks(rows, rng, CHARRED_ASH, 18, spread=7)
    return rows


def paint_bone_shard(
    rows: Grid, cx: int, cy: int, angle: str, rng: random.Random
) -> None:
    """Stamp a crisp pale bone chip or rib fragment emerging from dark soil."""
    patterns = {
        "h": [
            ".##..",
            "#PP#.",
            ".##..",
        ],
        "d": [
            "#...",
            "PP..",
            ".PP.",
            "..#.",
        ],
        "rib": [
            ".####..",
            "#P..P#.",
            "#....#.",
        ],
        "end": [
            "#P.",
            "PP#",
            ".#.",
        ],
    }
    pat = patterns[angle]
    for dy, line in enumerate(pat):
        for dx, ch in enumerate(line):
            if ch == ".":
                continue
            # Soft soil shadow beneath each protruding bone keeps it seated in dirt.
            if dy + 1 < len(pat) and pat[dy + 1][dx] == ".":
                here = color_at(rows, (cx + dx) % SIZE, (cy + dy + 1) % SIZE)
                paint_wrap(
                    rows, cx + dx, cy + dy + 1, blend_rgb(here, BONY_SOIL_DARK, 0.52)
                )
            col = OLD_BONE_PALE if ch == "P" else OLD_BONE_BASE
            paint_wrap(rows, cx + dx, cy + dy, shift(col, rng.randint(-5, 5)))


def bony_soil(rng: random.Random, *, top: bool) -> Grid:
    """Paint dry pale-brown ruin earth clearly studded with exposed bone fragments."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.55), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            t = 0.5 + 0.5 * field[y][x]
            col = blend_rgb(BONY_SOIL_DARK, BONY_SOIL_BASE, min(1.0, t * 1.1))
            if t > 0.65:
                col = blend_rgb(col, BONY_SOIL_PALE, (t - 0.65) / 0.35 * 0.6)
            paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
    flecks(rows, rng, BONY_SOIL_DARK, 42, spread=7)
    flecks(rows, rng, BONY_SOIL_PALE, 28, spread=8)

    if top:
        shards = (
            (3, 5, "d"),
            (16, 4, "rib"),
            (7, 18, "h"),
            (21, 18, "end"),
            (13, 25, "d"),
        )
    else:
        shards = (
            (3, 6, "h"),
            (17, 9, "rib"),
            (8, 20, "d"),
            (22, 22, "end"),
            (2, 24, "d"),
        )
    for sx, sy, kind in shards:
        paint_bone_shard(rows, sx, sy, kind, rng)
    return rows


def build(out: Output) -> None:
    """Collect weathered bricks, cracked vessels, seals, ruin props and bony soil textures."""
    out.paint(
        f"{TEXTURES}/block",
        "ruins_bricks",
        {
            f"weathered_bricks_{rock}": partial(weathered_bricks, rock)
            for rock in WEATHERED_BRICK_STYLES
        },
    )
    out.paint(
        f"{TEXTURES}/block",
        "ruins_vessels",
        {
            "cracked_vessel": cracked_vessel,
            "cracked_vessel_top": cracked_vessel_top,
            **{f"seal_{theme}": partial(vessel_seal, theme) for theme in SEAL_THEMES},
        },
    )
    out.paint(
        f"{TEXTURES}/block",
        "ruins_props",
        {
            "old_bone": old_bone,
            "old_wood": old_wood,
            "charred": charred,
            "bony_soil": partial(bony_soil, top=False),
            "bony_soil_top": partial(bony_soil, top=True),
        },
    )
