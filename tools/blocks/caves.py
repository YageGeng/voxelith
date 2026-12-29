"""Paint cave textures (dripstone, saltpeter crust, borax) and climbing/lighting blocks (ladder, rope, oil lamp)."""

from __future__ import annotations

import math
import random

from canvas import (
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    flecks,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output


def dripstone(rng: random.Random) -> Grid:
    """Paint pale gray calcite in thin wavy rings, as water leaves it drop by drop."""
    dark, light, rim = (128, 124, 118), (196, 192, 184), (108, 104, 99)
    field = periodic_field(rng, ((8, 0.7), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Rings lie across the stone, so it never looks like the grain of wood.
            ring = math.sin(math.tau * y / SIZE * 6 + field[y][x] * 1.6)
            tone = 0.55 + ring * 0.2 + field[y][x] * 0.3
            col = blend_rgb(dark, light, max(0.0, min(1.0, tone)))
            if ring < -0.86:
                col = blend_rgb(col, rim, 0.45)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    flecks(rows, rng, (222, 220, 214), 26, spread=5)
    return rows


def saltpeter_crust(rng: random.Random) -> Grid:
    """Paint frosty white-cream cave saltpeter efflorescence with ragged cutout edges."""
    field = periodic_field(rng, ((8, 0.85), (4, 0.7), (2, 0.45)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Fade gently near the border so thin floor patches look ragged and organic.
            edge_dist = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
            edge_fade = min(1.0, edge_dist / 5.5)
            score = field[y][x] + edge_fade * 0.55 - 0.12
            if score < 0.08:
                continue
            # Chalky warm-white crystal tufts with pale grey-blue hollows.
            if score > 0.58:
                col = (248, 248, 242)
            elif score > 0.34:
                col = (232, 232, 224)
            elif score > 0.18:
                col = (204, 208, 204)
            else:
                col = (168, 174, 172)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    # Tiny bright saltpeter crystal frost tips.
    for _ in range(36):
        x, y = rng.randrange(2, SIZE - 2), rng.randrange(2, SIZE - 2)
        if rows[y, x, 3] > 0:
            paint_pixel(rows, x, y, shift((254, 254, 250), rng.randint(-2, 2)))
    return rows


def borax(rng: random.Random) -> Grid:
    """Paint dry sun-baked cracked pale ivory borax evaporite crust."""
    # Voronoi cell borders create crisp desert desiccation cracks distinct from snow and rock salt.
    centers = [(rng.randrange(SIZE), rng.randrange(SIZE)) for _ in range(11)]
    field = periodic_field(rng, ((8, 0.6), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            best = 999.0
            second = 999.0
            for cx, cy in centers:
                dx = min(abs(x - cx), SIZE - abs(x - cx))
                dy = min(abs(y - cy), SIZE - abs(y - cy))
                dist = math.hypot(dx, dy)
                if dist < best:
                    second = best
                    best = dist
                elif dist < second:
                    second = dist
            seam = second - best
            if seam < 1.15:
                # Deep dusty tan-grey desiccation crack.
                col = (146, 138, 126)
            elif seam < 2.2:
                # Slightly raised curled crust shoulder catching dry sun.
                col = (242, 238, 224)
            else:
                # Chalky ivory-beige evaporite plate.
                v = field[y][x]
                col = blend_rgb(
                    (206, 200, 186), (234, 230, 218), max(0.0, min(1.0, 0.5 + v * 0.6))
                )
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    flecks(rows, rng, (176, 168, 154), 26, spread=5)
    return rows


def ladder(rng: random.Random) -> Grid:
    """Paint weathered wood rails, horizontal rungs, and rope lashings aligned to exact joints."""
    rail_dark = (92, 60, 32)
    rail_light = (168, 120, 72)
    rung_dark = (112, 74, 40)
    rung_light = (192, 146, 92)
    rope_dark = (96, 72, 42)
    rope_mid = (158, 126, 78)
    rope_light = (206, 174, 118)
    rows = blank_canvas()
    # Exact UV rows for rungs at y=1..3, 5..7, 9..11, 13..15 (v = 1 - y -> PNG rows).
    rung_bands = ((2, 6), (10, 14), (18, 22), (26, 30))

    for y in range(SIZE):
        in_rung = any(a <= y < b for a, b in rung_bands)
        for x in range(SIZE):
            # Side rails project to columns 4..8 and 24..28 on north/south faces, and 0..2 on sides.
            in_rail = (4 <= x < 8) or (24 <= x < 28) or (x < 2)
            if in_rail and in_rung and ((4 <= x < 8) or (24 <= x < 28)):
                # Crisp X-wrapped hemp rope lashing right at each rail-to-rung intersection.
                lx = x - (4 if x < 16 else 24)
                ly = next(y - a for a, b in rung_bands if a <= y < b)
                diag = (lx == ly) or (lx + ly == 3)
                col = (
                    rope_light
                    if diag
                    else (rope_mid if (lx + ly) % 2 == 0 else rope_dark)
                )
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
            elif in_rung and not in_rail:
                grain = math.sin(y * 1.45 + math.sin(x * 0.25) * 0.6) * 10.0
                col = blend_rgb(
                    rung_dark, rung_light, max(0.0, min(1.0, 0.55 + grain / 24.0))
                )
                if any(y == b - 1 for _a, b in rung_bands):
                    col = shift(col, -20)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
            else:
                grain = math.sin(x * 1.35 + math.sin(y * 0.25) * 0.6) * 10.0
                col = blend_rgb(
                    rail_dark, rail_light, max(0.0, min(1.0, 0.50 + grain / 24.0))
                )
                if x in (4, 7, 24, 27):
                    col = shift(col, -16)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def rope_block(rng: random.Random) -> Grid:
    """Paint vertical braided hemp rope with darker knot collar across the middle rows."""
    cord_dark = (98, 76, 46)
    cord_mid = (152, 122, 76)
    cord_light = (196, 166, 112)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Steep diagonal ply reads clearly as twisted vertical climbing rope in dark caves.
            twist = (x * 2 + y) % 6
            if twist in (0, 5):
                col = cord_dark
            elif twist in (2, 3):
                col = cord_light
            else:
                col = cord_mid
            # Horizontal tight knot wraps near mid-height (rows 13..18) for visual grip cues.
            if 13 <= y <= 18:
                wrap = (y - 13) % 3
                col = (
                    cord_dark if wrap == 0 else (cord_light if wrap == 1 else cord_mid)
                )
                if y in (13, 18):
                    col = shift(col, -24)
            # Slight shadow on rope seam edges.
            if x % 4 == 0:
                col = shift(col, -10)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def oil_lamp_flame(rng: random.Random) -> Grid:
    """Paint centered teardrop flame strips matching the exact UV bands of the spout flame box."""
    rows = blank_canvas()
    # Box [12, 3, 7, 14, 8, 9] projects North->4..8, East/West->14..18, South->24..28, rows 16..26.
    wick_dark = (42, 32, 28)
    wick_mid = (70, 52, 40)
    outer = (232, 92, 20)
    mid = (255, 168, 36)
    inner = (255, 228, 92)
    core = (255, 252, 214)
    # Crisp 4x10 symmetric flame sprite stamped into all three vertical UV windows.
    sprite = (
        ".oo.",
        ".om.",
        "omyo",
        "myym",
        "myEy",
        "mEEy",
        "myym",
        ".ww.",
        ".kk.",
        ".kk.",
    )
    pal = {"o": outer, "m": mid, "y": inner, "E": core, "w": wick_mid, "k": wick_dark}
    for x0 in (4, 14, 24):
        for dy, line in enumerate(sprite):
            for dx, ch in enumerate(line):
                if ch == ".":
                    continue
                paint_pixel(rows, x0 + dx, 16 + dy, shift(pal[ch], rng.randint(-4, 4)))
    # Top face UV (x=24..28, z=14..18) shows warm glowing tip core.
    for dy in range(4):
        for dx in range(4):
            paint_pixel(
                rows,
                24 + dx,
                14 + dy,
                inner if 1 <= dx <= 2 and 1 <= dy <= 2 else outer,
            )
    return rows


def build(out: Output) -> None:
    """Collect cave terrain and climbing/lighting block textures."""
    out.paint(
        f"{TEXTURES}/block",
        "caves",
        {
            "dripstone": dripstone,
            "saltpeter_crust": saltpeter_crust,
            "borax": borax,
            "ladder": ladder,
            "rope": rope_block,
            "oil_lamp_flame": oil_lamp_flame,
        },
    )
