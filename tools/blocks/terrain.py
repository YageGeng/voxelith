"""Paint the rocks, soils, turf, sand, snow and water of the ground, and the first building blocks."""

from __future__ import annotations

import math
import random
from functools import partial
from math import sin, tau

import numpy as np
from canvas import (
    OPAQUE,
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    color_at,
    flecks,
    grained,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
    stratified_points,
)
from common import TEXTURES, Output

# Water is semi-transparent; the mesh material blends it over the terrain.
WATER_ALPHA = 180

# Membership in this table also selects which tiles need greyscale conversion.
# Tinted tiles are bright by design: the runtime multiplies them by a colormap
# colour that already carries the full hue and saturation, so the texture only
# supplies shape and shading.  A dark texture would darken that colour towards
# black, which is why each tile is lifted onto a bright mean luminance.
TINTED_TARGETS = {
    "grass_top_lush": 190,
    "grass_top": 205,
    "grass_top_dry": 220,
    # Match the top when the colormap tints the side fringe.
    "grass_side_overlay": 205,
}

# Contrast kept around the target mean so lifting the tile does not wash its
# grain and blades out into a flat block of colour.
TINTED_CONTRAST = 0.85
COLORS = {
    # Rocks
    "granite": (150, 138, 140),
    "andesite": (124, 126, 130),
    "basalt": (62, 64, 70),
    "limestone": (216, 210, 190),
    "sandstone": (206, 176, 124),
    "slate": (96, 108, 124),
    # Soils, from dark and rich to pale and dusty
    "soil_high": (86, 54, 36),
    "soil_medium": (135, 89, 57),
    "soil_low": (176, 148, 110),
    # Grass tops, from lush to dry
    "grass_top_lush": (74, 132, 46),
    "grass_top": (102, 158, 60),
    "grass_top_dry": (150, 166, 74),
    "ice": (186, 226, 236),
    "snow": (246, 250, 252),
}

# Materials whose M0 look must stay stable across regenerations.
LEGACY_COLORS = {
    "sand": (230, 206, 145),
    "gravel": (139, 131, 126),
    "cobblestone": (113, 119, 124),
    "planks": (193, 142, 81),
    "bricks": (172, 75, 53),
}

# Mean luminance for biome-tinted clay turf overlay pixels, as for the grass in TINTED_TARGETS.
TURF_OVERLAY_LUMINANCE = 205

# Improved clay soil: matte cool slate-putty blue-grey distinct from teal water and crisp stone.
CLAY_SOIL_BASE: RGB = (138, 148, 160)
CLAY_SOIL_LIGHT: RGB = (164, 172, 180)
CLAY_SOIL_DARK_CLOD: RGB = (116, 126, 138)
CLAY_SOIL_WARM_FLECK: RGB = (170, 158, 138)


def legacy(name, rng):
    """Reproduce the pack's original tile patterns for the unchanged blocks."""
    rows = blank_canvas()
    patches = [[rng.randint(-14, 14) for _ in range(16)] for _ in range(16)]
    # The original generator drew a fringe for every material; keep drawing it
    # so the unchanged tiles stay byte-identical.
    for _ in range(SIZE):
        rng.randint(7, 11)
    for y in range(SIZE):
        for x in range(SIZE):
            color = LEGACY_COLORS[name]
            shade = rng.randint(-10, 10) + patches[y // 2][x // 2]
            if name == "planks":
                if y % 8 == 0 or (x + 16 * (y // 8)) % 32 == 0:
                    shade -= 63
                elif y % 8 == 1:
                    shade += 24
                else:
                    shade += patches[y // 2][x // 8]
            elif name in ("bricks", "cobblestone"):
                width = 16 if name == "bricks" else 8
                # Offset alternating courses; bevel the exposed top edges.
                u, v = (x + width // 2 * (y // 8)) % width, y % 8
                if not u or not v or (width == 8 and u in (1, 7) and v in (1, 7)):
                    color = (192, 173, 151) if name == "bricks" else (66, 70, 74)
                elif v == 1 or u == 1:
                    shade += 25
                elif v == 7 or u == width - 1:
                    shade -= 21
            elif name == "gravel":
                shade += 3 * patches[y // 2][x // 2]
            elif name == "sand":
                shade //= 2
            rows[y, x] = (*shift(color, shade), OPAQUE)
    return rows


def rock(name, rng):
    """Give each rock its own base tone, banding and mineral grain."""
    if name == "granite":
        rows = grained(COLORS[name], rng, patch=10, grain=8)
        # Pink feldspar and dark mica flecks read as speckled granite.
        flecks(rows, rng, (201, 148, 150), 60)
        flecks(rows, rng, (78, 74, 82), 45)
        return rows
    if name == "andesite":
        rows = grained(COLORS[name], rng, patch=8, grain=9)
        flecks(rows, rng, (96, 98, 104), 34)
        return rows
    if name == "basalt":
        rows = grained(COLORS[name], rng, patch=7, grain=7)
        # Faint columnar joints split the dark surface vertically.
        for x in (5, 12, 19, 27):
            for y in range(SIZE):
                if rng.random() < 0.75:
                    rows[y][x] = (*shift(color_at(rows, x, y), -14), OPAQUE)
        return rows
    if name == "limestone":
        rows = grained(COLORS[name], rng, patch=6, grain=6)
        # Soft sedimentary bedding planes.
        for y in (7, 16, 25):
            for x in range(SIZE):
                rows[y][x] = (*shift(color_at(rows, x, y), -12), OPAQUE)
        return rows
    if name == "sandstone":
        rows = grained(COLORS[name], rng, patch=7, grain=5)
        # Alternating tan bands with a darker seam between them.
        bands = (0, 8, -6, 10, -3, 6)
        for y in range(SIZE):
            band = bands[(y // 5) % len(bands)]
            for x in range(SIZE):
                rows[y][x] = (*shift(color_at(rows, x, y), band), OPAQUE)
            if y % 5 == 4:
                for x in range(SIZE):
                    rows[y][x] = (*shift(color_at(rows, x, y), -18), OPAQUE)
        return rows
    # Slate: blue-grey with thin diagonal cleavage lines.
    rows = grained(COLORS[name], rng, patch=7, grain=6)
    for y in range(SIZE):
        for x in range(SIZE):
            if (y * 3 + x) % 17 == 0:
                rows[y][x] = (*shift(color_at(rows, x, y), -16), OPAQUE)
    return rows


def soil(name, rng):
    """Add small clods and grit to a soil tile so the three shades read apart."""
    rows = grained(COLORS[name], rng, patch=11, grain=9)
    if name == "soil_high":
        flecks(rows, rng, (58, 36, 24), 40, spread=6)
    elif name == "soil_low":
        flecks(rows, rng, (198, 172, 134), 40, spread=6)
    return rows


def grass_top(name, rng):
    """Scatter lighter and darker blades over the grass canopy colour."""
    rows = grained(COLORS[name], rng, patch=10, grain=12)
    flecks(rows, rng, shift(COLORS[name], 26), 48, spread=8)
    flecks(rows, rng, shift(COLORS[name], -24), 36, spread=8)
    return rows


def grass_side(soil_name, top_name, rng, *, overlay=False):
    """Draw a ragged turf band, optionally leaving the soil transparent."""
    rows = soil(soil_name, rng)
    fringe = [rng.randint(7, 11) for _ in range(SIZE)]
    # Clear the soil after sampling so the overlay keeps the same silhouette.
    if overlay:
        rows = blank_canvas()
    for x in range(SIZE):
        for y in range(fringe[x]):
            rows[y][x] = (*shift(COLORS[top_name], rng.randint(-12, 8)), OPAQUE)
        # Darken the seam so the turf reads as sitting on the soil.
        y = fringe[x]
        if not overlay and y < SIZE:
            rows[y][x] = (*shift(color_at(rows, x, y), -25), OPAQUE)
    return rows


def water(rng):
    """Loop crossed ripples over a tileable strip with a constant alpha."""
    rows = blank_canvas(SIZE, SIZE * 32)
    # Integer frequencies wrap in both spatial axes and over the 32 frames.
    phases = [rng.random() * tau for _ in range(3)]
    for frame in range(32):
        t = tau * frame / 32
        for y in range(SIZE):
            v = tau * y / SIZE
            for x in range(SIZE):
                u = tau * x / SIZE
                ripple = (
                    sin(2 * u + 3 * v + t + phases[0])
                    + sin(3 * u - 2 * v - t + phases[1])
                    + sin(u + 5 * v + 2 * t + phases[2])
                )
                grey = round(187 + 15 * ripple + 7 * abs(ripple))
                rows[frame * SIZE + y, x] = (grey, grey, grey, WATER_ALPHA)
    return rows


def ice(rng):
    """Pale cyan with a few faint cracks, fully opaque."""
    rows = grained(COLORS["ice"], rng, patch=5, grain=4)
    for _ in range(7):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        dx, dy = rng.choice(((1, 0), (1, 1), (0, 1), (1, -1)))
        for _ in range(rng.randint(5, 10)):
            if 0 <= x < SIZE and 0 <= y < SIZE:
                rows[y][x] = (*shift(color_at(rows, x, y), -22), OPAQUE)
            x += dx
            y += dy
    return rows


def snow(rng):
    """Near-white with faint cool shadows in the hollows."""
    rows = grained(COLORS["snow"], rng, patch=3, grain=3)
    flecks(rows, rng, (222, 234, 244), 40, spread=3)
    return rows


def soil_tundra_top(rng):
    """Paint dark cold tundra soil patched with arctic olive moss and pale crusty lichen."""
    soil_base = (68, 56, 46)
    moss_mid = (86, 104, 56)
    moss_bright = (112, 128, 68)
    lichen_mid = (164, 174, 152)
    lichen_bright = (194, 200, 180)
    # Finer multi-scale octaves break up mossy mats and crusty lichen so tiling reads organic.
    moss_field = periodic_field(rng, ((8, 0.55), (4, 0.85), (2, 0.45)))
    lichen_field = periodic_field(rng, ((8, 0.45), (4, 0.90), (2, 0.55)))
    rows = grained(soil_base, rng, patch=9, grain=8)
    for y in range(SIZE):
        for x in range(SIZE):
            mv = moss_field[y][x]
            lv = lichen_field[y][x]
            if lv > 0.22:
                col = lichen_bright if lv > 0.38 else lichen_mid
                rows[y][x] = (*shift(col, rng.randint(-9, 9)), OPAQUE)
            elif mv > 0.06:
                col = moss_bright if mv > 0.28 else moss_mid
                rows[y][x] = (*shift(col, rng.randint(-9, 9)), OPAQUE)
    flecks(rows, rng, (118, 120, 124), 18, spread=8)
    flecks(rows, rng, (48, 38, 32), 28, spread=6)
    return rows


def soil_tundra_side(rng):
    """Draw dark cold tundra soil beneath a ragged fringe of olive moss and pale lichen."""
    rows = grained((68, 56, 46), rng, patch=10, grain=9)
    flecks(rows, rng, (48, 38, 32), 34, spread=6)
    flecks(rows, rng, (114, 116, 118), 16, spread=7)
    # Organic olive moss turf dotted with irregular pale crustose lichen flecks near the rim.
    lichen_field = periodic_field(rng, ((8, 0.4), (4, 0.9), (2, 0.6)))
    fringe = [rng.randint(5, 9) for _ in range(SIZE)]
    for x in range(SIZE):
        for y in range(fringe[x]):
            # Lichen crusts tend to cap the top of the moss mat rather than forming boxy bars.
            is_lichen = lichen_field[y][x] > (0.14 + 0.06 * y)
            top_col = (172, 180, 158) if is_lichen else (88, 106, 56)
            edge_drop = -14 if y == fringe[x] - 1 else (8 if y == 0 else 0)
            rows[y][x] = (*shift(top_col, edge_drop + rng.randint(-9, 9)), OPAQUE)
        y = fringe[x]
        if y < SIZE:
            rows[y][x] = (*shift(color_at(rows, x, y), -24), OPAQUE)
    return rows


def podzol_top(rng):
    """Layer crisscrossed fallen conifer needles over dark boreal forest humus."""
    rows = grained((72, 48, 32), rng, patch=9, grain=8)
    needles = (
        (134, 80, 44),
        (114, 66, 36),
        (88, 50, 30),
        (156, 112, 68),
        (60, 36, 22),
    )
    # Short diagonal and horizontal strokes simulate a dense mat of pine/spruce duff.
    for _ in range(130):
        x0, y0 = rng.randrange(SIZE), rng.randrange(SIZE)
        dx, dy = rng.choice(((1, 0), (0, 1), (1, 1), (1, -1), (2, 1), (1, 2)))
        col = rng.choice(needles)
        steps = rng.randint(2, 4)
        for s in range(steps):
            px = x0 + round(dx * s / max(1, abs(dx) or 1))
            py = y0 + round(dy * s / max(1, abs(dy) or 1))
            paint_wrap(rows, px, py, shift(col, rng.randint(-8, 8)))
    flecks(rows, rng, (46, 28, 18), 22, spread=5)
    return rows


def podzol_side(rng):
    """Draw reddish-brown forest soil with a subtle leached horizon under needle litter."""
    rows = grained((94, 60, 40), rng, patch=10, grain=9)
    # Real podzol has a faint ashy leached band just beneath the dark humus cap.
    for x in range(SIZE):
        band_center = 12.0 + 1.4 * sin(tau * x / SIZE)
        for y in range(7, 19):
            dist = abs(y - band_center)
            if dist < 3.6:
                weight = 0.28 * (1.0 - dist / 3.6)
                rows[y][x] = (
                    *blend_rgb(color_at(rows, x, y), (138, 126, 112), weight),
                    OPAQUE,
                )
    flecks(rows, rng, (66, 40, 26), 28, spread=6)
    fringe = [rng.randint(6, 10) for _ in range(SIZE)]
    litter = ((132, 78, 42), (108, 62, 34), (82, 48, 28), (150, 104, 62))
    for x in range(SIZE):
        for y in range(fringe[x]):
            col = (
                litter[(x * 3 + y * 5) % len(litter)]
                if rng.random() < 0.65
                else rng.choice(litter)
            )
            rows[y][x] = (*shift(col, rng.randint(-10, 10)), OPAQUE)
        y = fringe[x]
        if y < SIZE:
            rows[y][x] = (*shift(color_at(rows, x, y), -26), OPAQUE)
    return rows


def sand_red(rng):
    """Paint warm terracotta desert sand with soft tileable wind ripples."""
    rows = grained((198, 106, 62), rng, patch=7, grain=5)
    for y in range(SIZE):
        for x in range(SIZE):
            # Subtle diagonal wind ripples wrap seamlessly across all four tile borders.
            ripple = round(7.5 * sin(tau * (2 * y + x) / SIZE))
            rows[y][x] = (*shift(color_at(rows, x, y), ripple), OPAQUE)
    flecks(rows, rng, (224, 140, 88), 38, spread=8)
    flecks(rows, rng, (154, 70, 40), 34, spread=7)
    return rows


def mud(rng):
    """Paint dark wet swamp mud with glossy damp depressions and subtle sheen."""
    rows = grained((68, 56, 48), rng, patch=8, grain=6)
    puddle = periodic_field(rng, ((8, 1.0), (4, 0.5), (2, 0.2)))
    for y in range(SIZE):
        for x in range(SIZE):
            val = puddle[y][x]
            if val < -0.18:
                # Deeper saturated depressions stay dark and glossy.
                rows[y][x] = (*shift(color_at(rows, x, y), -16), OPAQUE)
            elif val > 0.24:
                # Raised moist silt ridges catch cool sky highlights.
                rows[y][x] = (*shift(color_at(rows, x, y), 14), OPAQUE)
    # Sparse cool damp specular glints convey wetness without looking noisy.
    flecks(rows, rng, (108, 100, 92), 16, spread=6)
    flecks(rows, rng, (40, 32, 28), 32, spread=5)
    return rows


def peat(rng):
    """Paint very dark fibrous bog peat woven with compressed organic strands."""
    rows = grained((46, 32, 22), rng, patch=8, grain=6)
    fiber_tones = ((66, 46, 30), (80, 52, 32), (30, 20, 14), (58, 40, 26))
    # Overlapping compressed horizontal/low-angle moss fibers give peat its spongy grain.
    for _ in range(110):
        x0, y0 = rng.randrange(SIZE), rng.randrange(SIZE)
        length = rng.randint(3, 7)
        slope = rng.choice((-1, 0, 0, 0, 1))
        col = rng.choice(fiber_tones)
        for s in range(length):
            py = y0 + (slope if s > length // 2 else 0)
            paint_wrap(rows, x0 + s, py, shift(col, rng.randint(-6, 6)))
    flecks(rows, rng, (26, 17, 12), 26, spread=4)
    return rows


def tinted(rows, target):
    """Greyscale a tile and lift its opaque pixels onto a bright target mean.

    ``target`` is the mean luminance the visible pixels should reach.  Each
    deviation from the tile's own mean is scaled by ``TINTED_CONTRAST`` and the
    result is re-centred on ``target``, so the generated pattern survives while
    the overall brightness matches what the colormap multiplication expects.
    Alpha is carried over untouched, which keeps the cutout mask of overlays.
    """
    red, green, blue, alpha = np.moveaxis(rows.astype(float), 2, 0)
    grey = np.rint(0.299 * red + 0.587 * green + 0.114 * blue)
    # Only visible pixels define the mean; empty pixels carry no colour and
    # must not drag the average down.
    visible = alpha > 0
    lifted = target + (grey - grey[visible].mean()) * TINTED_CONTRAST
    lifted = np.where(visible, np.clip(np.rint(lifted), 0, 255), grey)
    return np.dstack([lifted, lifted, lifted, alpha]).astype(np.uint8)


def clay_soil(rng: random.Random) -> Grid:
    """Paint matte cool slate-putty clay loam clearly distinct from teal water and stone."""
    broad = periodic_field(rng, ((8, 0.85), (4, 0.55), (2, 0.25)))
    clods = periodic_field(rng, ((4, 0.9), (2, 0.45)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = broad[y][x] * 0.68 + clods[y][x] * 0.32
            if val > 0.22:
                col = blend_rgb(CLAY_SOIL_BASE, CLAY_SOIL_LIGHT, min(1.0, val - 0.12))
            elif val < -0.22:
                col = blend_rgb(
                    CLAY_SOIL_BASE, CLAY_SOIL_DARK_CLOD, min(1.0, -val * 0.85)
                )
            else:
                col = CLAY_SOIL_BASE
            paint_pixel(rows, x, y, shift(col, round(val * 12.0) + rng.randint(-4, 4)))

    for cx, cy in stratified_points(rng, 4):
        rx = rng.uniform(2.0, 3.2)
        ry = rng.uniform(1.8, 3.0)
        polarity = rng.choice((-1, 1))
        for dy in range(-3, 4):
            for dx in range(-3, 4):
                d = math.hypot(dx / rx, dy / ry)
                if d < 1.0:
                    px = int(cx + dx) % SIZE
                    py = int(cy + dy) % SIZE
                    delta = round((1.0 - d) * 7.0 * polarity)
                    paint_wrap(rows, px, py, shift(color_at(rows, px, py), delta))

    for _ in range(22):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        paint_pixel(rows, x, y, shift(CLAY_SOIL_WARM_FLECK, rng.randint(-6, 6)))
    for _ in range(14):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        paint_pixel(rows, x, y, shift(CLAY_SOIL_DARK_CLOD, rng.randint(-5, 5)))
    return rows


def clay_turf_overlay(rng: random.Random) -> Grid:
    """Paint a sparser (~26% cover) clumped greyscale grass overlay so clay reads clearly at 48 blocks."""
    clump_field = periodic_field(rng, ((8, 0.9), (4, 0.75), (2, 0.25)))
    blade_field = periodic_field(rng, ((4, 0.45), (2, 0.75)))
    scored = sorted(
        clump_field[y][x] + 0.18 * blade_field[y][x]
        for y in range(SIZE)
        for x in range(SIZE)
    )
    target_cover = 0.26
    threshold = scored[int((1.0 - target_cover) * len(scored))]

    raw = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            score = clump_field[y][x] + 0.18 * blade_field[y][x]
            if score >= threshold:
                edge_lift = min(1.0, (score - threshold) * 3.0)
                base_tone = round(148 + 56 * edge_lift + 16 * blade_field[y][x])
                tone = max(96, min(244, base_tone + rng.randint(-10, 10)))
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


def tinted_grass_top(name: str, rng: random.Random) -> Grid:
    """Paint the canopy that the colormap of the climate tints."""
    return tinted(grass_top(name, rng), TINTED_TARGETS[name])


def grass_side_overlay(_rng: random.Random) -> Grid:
    """Paint the tinted fringe above the bare soil."""
    # The three base tiles have distinct edges; align the shared mask to medium.
    rng = random.Random("grass_side_medium")
    rows = grass_side("soil_medium", "grass_top", rng, overlay=True)
    return tinted(rows, TINTED_TARGETS["grass_side_overlay"])


def build(out: Output) -> None:
    """Collect the ground."""
    named = {
        rock: ("granite", "andesite", "basalt", "limestone", "sandstone", "slate"),
        soil: ("soil_high", "soil_medium", "soil_low"),
        tinted_grass_top: ("grass_top_lush", "grass_top", "grass_top_dry"),
        legacy: LEGACY_COLORS,
    }
    # The seeds of the oldest painters are the bare names.
    out.paint(
        f"{TEXTURES}/block",
        "",
        {name: partial(paint, name) for paint, names in named.items() for name in names}
        | {
            "grass_side_high": partial(grass_side, "soil_high", "grass_top_lush"),
            "grass_side_medium": partial(grass_side, "soil_medium", "grass_top"),
            "grass_side_low": partial(grass_side, "soil_low", "grass_top_dry"),
            "grass_side_overlay": grass_side_overlay,
            "water_still": water,
            "ice": ice,
            "snow": snow,
            # Ground of single biomes, without a tint
            "soil_tundra_top": soil_tundra_top,
            "soil_tundra_side": soil_tundra_side,
            "podzol_top": podzol_top,
            "podzol_side": podzol_side,
            "sand_red": sand_red,
            "mud": mud,
            "peat": peat,
        },
    )
    out.paint(
        f"{TEXTURES}/block",
        "block",
        {"clay_soil": clay_soil, "clay_turf_overlay": clay_turf_overlay},
    )
