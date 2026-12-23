"""Regenerate base blocks, item icons, model textures, cracks, environment maps and the traveller skin."""

import random
import struct
import zlib
from functools import cache
from math import atan2, cos, hypot, isqrt, pi, sin, tau
from pathlib import Path

OUTPUT = Path(__file__).resolve().parents[1] / "assets/content/base/textures/block"
SIZE = 32
OPAQUE = 255
# Water is semi-transparent; the mesh material blends it over the terrain.
WATER_ALPHA = 180
# Share of leaf pixels punched out so cutout rendering shows the sky through.
LEAF_CLEAR_PERCENT = 35
# Membership in this table also selects which tiles need greyscale conversion.
# Single tiles are keyed by output name and lifted in main(); two-block plants
# are keyed by base name and lifted once on their 32x64 canvas before splitting
# so both halves share the same brightness offset across the seam.
# Tinted tiles are bright by design: the runtime multiplies them by a colormap
# colour that already carries the full hue and saturation, so the texture only
# supplies shape and shading.  A dark texture would darken that colour towards
# black, which is why each canopy tile is lifted onto a bright mean luminance.
TINTED_TARGETS = {
    "grass_top_lush": 190,
    "grass_top": 205,
    "grass_top_dry": 220,
    # Match the neutral canopy when the colormap tints the side fringe.
    "grass_side_overlay": 205,
    "leaves_oak": 200,
    "leaves_birch": 210,
    "leaves_pine": 185,
    # Ground grasses and ferns share the neutral canopy lift so the grass
    # colormap tints them uniformly with the turf beneath.
    "grass_short": 205,
    "grass_medium": 205,
    "grass_tall": 205,
    "grass_double": 205,
    "fern": 205,
    "fern_large": 205,
    # New biome canopies (each multiplied by its own species colormap).
    "leaves_spruce": 194,
    "leaves_acacia": 212,
    "leaves_jungle": 202,
    "leaves_willow": 208,
    "leaves_mangrove": 194,
    # New tinted biome plants and water pad (multiplied by the grass colormap).
    "shrub_dwarf": 195,
    "lichen": 228,
    "bunchgrass": 205,
    "grass_savanna": 210,
    "vine": 200,
    "reed": 208,
    "lily_pad": 202,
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
    # Log rings and bark
    "log_oak_top": (204, 159, 94),
    "log_oak_side": (109, 72, 42),
    "log_birch_top": (226, 220, 198),
    "log_birch_side": (222, 220, 206),
    "log_pine_top": (168, 106, 74),
    "log_pine_side": (94, 52, 40),
    # Leaves
    "leaves_oak": (60, 120, 44),
    "leaves_birch": (104, 152, 66),
    "leaves_pine": (44, 94, 54),
}

# Materials whose M0 look must stay stable across regenerations.
LEGACY_COLORS = {
    "sand": (230, 206, 145),
    "gravel": (139, 131, 126),
    "cobblestone": (113, 119, 124),
    "planks": (193, 142, 81),
    "bricks": (172, 75, 53),
}


def chunk(tag, data):
    """Frame a PNG chunk with a big-endian length and checksum."""
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))


def shift(color, amount):
    """Offset an RGB triple while keeping every channel inside 0..255."""
    return tuple(max(0, min(255, value + amount)) for value in color)


def encode(rows):
    """Encode a rectangular grid of RGBA tuples as an 8-bit truecolour-with-alpha PNG."""
    raw = bytearray()
    for row in rows:
        raw.append(0)  # No PNG filter.
        for pixel in row:
            raw.extend(pixel)
    header = struct.pack(">IIBBBBB", len(rows[0]), len(rows), 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )


def grained(color, rng, patch=12, grain=10, alpha=OPAQUE):
    """Layer fine noise over larger material patches in a single tile."""
    # A coarser grid gives neighbouring pixels shared patches of light and dark.
    patches = [
        [rng.randint(-patch, patch) for _ in range(SIZE // 2)]
        for _ in range(SIZE // 2)
    ]
    rows = []
    for y in range(SIZE):
        row = []
        for x in range(SIZE):
            shade = patches[y // 2][x // 2] + rng.randint(-grain, grain)
            row.append((*shift(color, shade), alpha))
        rows.append(row)
    return rows


def flecks(rows, rng, color, count, spread=10):
    """Scatter small mineral grains over an already generated tile."""
    for _ in range(count):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        rows[y][x] = (*shift(color, rng.randint(-spread, spread)), OPAQUE)


def blank_canvas(height=SIZE):
    """Allocate a transparent RGBA pixel grid of the requested height."""
    return [[(0, 0, 0, 0)] * SIZE for _ in range(height)]


def paint_pixel(rows, x, y, color):
    """Write an opaque RGB pixel into the canvas when within bounds."""
    if 0 <= y < len(rows) and 0 <= x < SIZE:
        rows[y][x] = (*color, OPAQUE)


def stamp(rows, ox, oy, pattern, palette, rng=None, jitter=0):
    """Stamp a character pattern onto the canvas through a palette with optional jitter."""
    for dy, line in enumerate(pattern):
        for dx, key in enumerate(line):
            if key == " ":
                continue
            color = palette[key]
            if jitter:
                # Accept either a symmetric int range or per-key (lo, hi) bounds.
                lo, hi = jitter[key] if isinstance(jitter, dict) else (-jitter, jitter)
                color = shift(color, rng.randint(lo, hi))
            paint_pixel(rows, ox + dx, oy + dy, color)


def legacy(name, rng):
    """Reproduce the pack's original tile patterns for the unchanged blocks."""
    rows = []
    patches = [
        [rng.randint(-14, 14) for _ in range(16)] for _ in range(16)
    ]
    # The original generator drew a fringe for every material; keep drawing it
    # so the unchanged tiles stay byte-identical.
    for _ in range(SIZE):
        rng.randint(7, 11)
    for y in range(SIZE):
        row = []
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
            row.append((*shift(color, shade), OPAQUE))
        rows.append(row)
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
                    rows[y][x] = (*shift(rows[y][x][:3], -14), OPAQUE)
        return rows
    if name == "limestone":
        rows = grained(COLORS[name], rng, patch=6, grain=6)
        # Soft sedimentary bedding planes.
        for y in (7, 16, 25):
            for x in range(SIZE):
                rows[y][x] = (*shift(rows[y][x][:3], -12), OPAQUE)
        return rows
    if name == "sandstone":
        rows = grained(COLORS[name], rng, patch=7, grain=5)
        # Alternating tan bands with a darker seam between them.
        bands = (0, 8, -6, 10, -3, 6)
        for y in range(SIZE):
            band = bands[(y // 5) % len(bands)]
            for x in range(SIZE):
                rows[y][x] = (*shift(rows[y][x][:3], band), OPAQUE)
            if y % 5 == 4:
                for x in range(SIZE):
                    rows[y][x] = (*shift(rows[y][x][:3], -18), OPAQUE)
        return rows
    # Slate: blue-grey with thin diagonal cleavage lines.
    rows = grained(COLORS[name], rng, patch=7, grain=6)
    for y in range(SIZE):
        for x in range(SIZE):
            if (y * 3 + x) % 17 == 0:
                rows[y][x] = (*shift(rows[y][x][:3], -16), OPAQUE)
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
            rows[y][x] = (*shift(rows[y][x][:3], -25), OPAQUE)
    return rows


def water(name, rng):
    """Loop crossed ripples over a tileable strip with a constant alpha."""
    rows = []
    # Integer frequencies wrap in both spatial axes and over the 32 frames.
    phases = [rng.random() * tau for _ in range(3)]
    for frame in range(32):
        t = tau * frame / 32
        for y in range(SIZE):
            row = []
            v = tau * y / SIZE
            for x in range(SIZE):
                u = tau * x / SIZE
                ripple = (
                    sin(2 * u + 3 * v + t + phases[0])
                    + sin(3 * u - 2 * v - t + phases[1])
                    + sin(u + 5 * v + 2 * t + phases[2])
                )
                grey = round(187 + 15 * ripple + 7 * abs(ripple))
                row.append((grey, grey, grey, WATER_ALPHA))
            rows.append(row)
    return rows


def celestial(name):
    """Paint a square sun or a cratered moon on black for additive blending."""
    rows = []
    for y in range(SIZE):
        row = []
        for x in range(SIZE):
            u, v = x - SIZE // 2, y - SIZE // 2
            # Center the disc between pixels and leave room for the halo.
            radius = max(abs(u + 0.5), abs(v + 0.5))
            if name == "sun":
                glow = max(0, 1 - (radius - 4) / 12) ** 3
                rgb = (255, 254, 226) if radius < 4 else tuple(
                    round(c * glow) for c in (172, 126, 55)
                )
            elif radius < 5:
                lit = name == "moon_full" or (
                    name == "moon_first_quarter" and u >= 0
                ) or (name == "moon_third_quarter" and u < 0)
                crater = (-4 <= u <= -2 and -3 <= v <= -1) or (
                    0 <= u <= 2 and 1 <= v <= 2
                ) or (2 <= u <= 3 and -4 <= v <= -3)
                rgb = shift((218, 229, 255), -45 if crater else 0)
                if not lit:
                    rgb = tuple(c // 6 for c in rgb)
            else:
                rgb = (0, 0, 0)
            row.append((*rgb, OPAQUE))
        rows.append(row)
    return rows


def clouds():
    """Blend periodic noise grids into a continuous 256-square density tile."""
    rng = random.Random("clouds")
    field = [[0.0] * 256 for _ in range(256)]
    # Wrap each lattice independently so the map tiles across world boundaries.
    for step, weight in [(16, 1), (8, 0.65), (4, 0.4), (2, 0.25)]:
        n = 256 // step
        grid = [[rng.uniform(-1, 1) for _ in range(n)] for _ in range(n)]
        for y, row in enumerate(field):
            j, dy = divmod(y, step)
            top, bottom = grid[j], grid[(j + 1) % n]
            for x in range(256):
                i, dx = divmod(x, step)
                k = (i + 1) % n
                a = top[i] * (step - dx) + top[k] * dx
                b = bottom[i] * (step - dx) + bottom[k] * dx
                row[x] += weight * (a * (step - dy) + b * dy) / step ** 2
    # Put the clear-weather threshold at the 70th percentile, retaining
    # continuous values below it so rain can gradually fill the gaps.
    ordered = sorted(value for row in field for value in row)
    threshold = ordered[int(0.7 * len(ordered))]
    rows = []
    for line in field:
        row = []
        for value in line:
            grey = max(0, min(255, round(127.5 + 96 * (value - threshold))))
            row.append((grey, grey, grey, OPAQUE))
        rows.append(row)
    return rows


def ice(rng):
    """Pale cyan with a few faint cracks, fully opaque."""
    rows = grained(COLORS["ice"], rng, patch=5, grain=4)
    for _ in range(7):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        dx, dy = rng.choice(((1, 0), (1, 1), (0, 1), (1, -1)))
        for _ in range(rng.randint(5, 10)):
            if 0 <= x < SIZE and 0 <= y < SIZE:
                rows[y][x] = (*shift(rows[y][x][:3], -22), OPAQUE)
            x += dx
            y += dy
    return rows


def snow(rng):
    """Near-white with faint cool shadows in the hollows."""
    rows = grained(COLORS["snow"], rng, patch=3, grain=3)
    flecks(rows, rng, (222, 234, 244), 40, spread=3)
    return rows


def log_top(wood, ring, bark, rng):
    """Concentric growth rings inside a bark border."""
    rows = []
    for y in range(SIZE):
        row = []
        for x in range(SIZE):
            color = wood
            if min(x, y, SIZE - 1 - x, SIZE - 1 - y) < 3:
                color = bark
            else:
                dx, dy = x - 15, y - 16
                if isqrt(dx * dx + dy * dy) % 4 == 0:
                    color = ring
            row.append((*shift(color, rng.randint(-8, 8)), OPAQUE))
        rows.append(row)
    return rows


def log_side(name, rng):
    """Vertical bark grooves, with birch's horizontal marks on top."""
    rows = grained(COLORS[name], rng, patch=7, grain=7)
    if name == "log_birch_side":
        # Dark horizontal lenticels are what make birch bark recognisable.
        for y in range(SIZE):
            if rng.random() < 0.22:
                x = rng.randrange(SIZE)
                length = rng.randint(3, 9)
                for step in range(length):
                    if x + step < SIZE:
                        rows[y][x + step] = (
                            *shift((52, 50, 46), rng.randint(-10, 10)),
                            OPAQUE,
                        )
        return rows
    pattern = (
        (0, 14, -28, -10, 12, 18, -14, -8)
        if name == "log_oak_side"
        else (0, -16, 10, -26, 6, -12, 18, -20)
    )
    for x in range(SIZE):
        delta = pattern[x % len(pattern)]
        for y in range(SIZE):
            rows[y][x] = (*shift(rows[y][x][:3], delta), OPAQUE)
    return rows


def leaves(name, rng):
    """Punch ragged holes and vary leaf brightness for a cutout canopy."""
    rows = []
    for y in range(SIZE):
        row = []
        for x in range(SIZE):
            if rng.random() * 100 < LEAF_CLEAR_PERCENT:
                # Fully transparent pixels let the sky show through the crown.
                row.append((0, 0, 0, 0))
            else:
                row.append((*shift(COLORS[name], rng.randint(-20, 20)), OPAQUE))
        rows.append(row)
    return rows


def blueberry_bush(name, rng):
    """Keep foliage identical through seasonal changes and add fruit only when ripe."""
    foliage = random.Random("blueberry foliage")
    rows = blank_canvas()
    # Overlapping, two-tone leaf clusters leave holes through the cutout block.
    for _ in range(105):
        x, y = foliage.randrange(SIZE), foliage.randrange(SIZE)
        green = shift((64, 119, 55), foliage.randint(-28, 26))
        direction = foliage.choice((-1, 1))
        for dy, line in enumerate(("  ll", " llld", "lldd", "dd")):
            for dx, key in enumerate(line):
                if key != " ":
                    color = shift(green, 10 if key == "l" else -16)
                    rows[(y + dy) % SIZE][(x + dx * direction) % SIZE] = (*color, OPAQUE)
    if name.endswith("_ripe"):
        # Scatter small bunches, using the inventory sprite's blue ramp.
        for x, y in ((3, 5), (19, 2), (11, 15), (24, 20), (2, 25)):
            for offset in (0, 4):
                top = y + rng.randint(-2, 1)
                stamp(rows, x + offset, top, (" uu ", "u*uv", "uuvv", " vv "), ITEM_PALETTE)
    return rows


def loose_sticks(name, rng):
    """Align oak bark grain and crossing shadows with the stacked twig boxes."""
    base = (146, 98, 56)
    rows = grained(base, rng, patch=9, grain=7)
    grooves = (8, 20, -28, -6, 14, 22, -22, -4)
    for y, row in enumerate(rows):
        groove = grooves[y % len(grooves)]
        for x, pixel in enumerate(row):
            streak = -10 if (x + (y // 2) * 5) % 11 == 0 else 0
            row[x] = (*shift(pixel[:3], groove + streak), OPAQUE)

    # Turn the grain on the two upper twigs, stopping at the side UVs in row 24.
    for x0, y0 in ((6, 0), (22, 12)):
        for y in range(y0, 24):
            for dx, shade in enumerate((-18, 16, 22, -24)):
                paint_pixel(rows, x0 + dx, y, shift(base, shade + rng.randint(-8, 8)))

    # Shade only the exposed bark next to each crossing and along the ground.
    for x0, y0, y1 in ((6, 18, 22), (6, 4, 6), (22, 18, 22)):
        for y in range(y0, y1):
            for dx in (-2, -1, 4, 5):
                x = x0 + dx
                paint_pixel(rows, x, y, shift(rows[y][x][:3], -28))
    rows[-1] = [(*shift(pixel[:3], -22), OPAQUE) for pixel in rows[-1]]
    return rows


def loose_sticks_end(name, rng):
    """Expose pale heartwood on cut faces while retaining bark on the tip boxes."""
    rows = grained((140, 94, 54), rng, patch=7, grain=7)
    grooves = (6, 16, -24, -6, 10, 18, -18, -4)
    for y, row in enumerate(rows):
        groove = grooves[y % len(grooves)]
        rows[y] = [(*shift(pixel[:3], groove), OPAQUE) for pixel in row]

    # East and west faces need brighter cuts than the broad south-facing tip.
    # Only the 4x4 ends have room for a bark rim and a darker central pith.
    cut = ("reer", "ehhe", "ehpe", "reer")
    bright = (138, 92, 52), (248, 218, 154)
    warm = (112, 72, 40), (240, 202, 134)
    for x, y, pattern, (rim, heart) in (
        (10, 28, cut, bright), (18, 28, cut, bright),
        (26, 28, ("hh",) * 4, bright), (4, 28, ("hh",) * 4, bright),
        (20, 26, ("hh",) * 2, bright),
        (6, 24, cut, warm), (22, 26, ("hhhh",) * 2, bright),
    ):
        palette = {
            "r": rim, "e": blend_rgb(rim, heart, 0.6),
            "h": heart, "p": (214, 168, 100),
        }
        stamp(rows, x, y, pattern, palette, rng, jitter=8)

    # Carry the upper twigs' grain across the top of each separate tip.
    for y in range(28, 30):
        for x0 in (6, 22):
            for dx, shade in enumerate((-16, 14, 20, -20)):
                color = shift((146, 98, 56), shade + rng.randint(-6, 6))
                paint_pixel(rows, x0 + dx, y, color)
    return rows


def loose_stones(name, rng):
    """Darken the andesite sides gently where each stone meets the ground."""
    rows = grained(COLORS["andesite"], rng, patch=8, grain=7)
    flecks(rows, rng, (96, 98, 104), 38, spread=7)
    flecks(rows, rng, (144, 146, 150), 22, spread=6)
    # The four-sixteenth-high model samples only the last eight side rows.
    for y, shade in enumerate((6, 6, 6, 6, 0, -4, -10, -18), start=24):
        rows[y] = [(*shift(pixel[:3], shade), OPAQUE) for pixel in rows[y]]
    return rows


def loose_stones_top(name, rng):
    """Give each stone its own muted mineral tint and softly rounded edges."""
    rows = grained((138, 140, 144), rng, patch=7, grain=6)
    flecks(rows, rng, (104, 106, 112), 34, spread=6)
    flecks(rows, rng, (152, 154, 158), 20, spread=5)
    # Each footprint covers both steps so their exposed ledges share one colour.
    for x0, y0, x1, y1, tint in (
        (18, 2, 30, 14, (142, 145, 150)),
        (2, 18, 16, 28, (135, 136, 138)),
        (6, 4, 14, 12, (131, 136, 143)),
        (20, 20, 28, 30, (143, 145, 148)),
    ):
        cx, cy = (x0 + x1 - 1) / 2, (y0 + y1 - 1) / 2
        rx, ry = (x1 - x0) / 2, (y1 - y0) / 2
        for y in range(y0, y1):
            for x in range(x0, x1):
                d = hypot((x - cx) / rx, (y - cy) / ry)
                shade = round(max(0, 1 - d) * 8 - max(0, d - 0.85) * 14)
                shade += rng.randint(-6, 6)
                roll = rng.random()
                fleck = -16 if roll < 0.08 else 10 if roll < 0.13 else 0
                paint_pixel(rows, x, y, shift(tint, shade + fleck))
    return rows


def mushroom_bolete(name, rng):
    """Mottle the entire stepped cap in chestnut tones without horizontal bands."""
    coarse = [[rng.randint(-12, 12) for _ in range(SIZE // 4)] for _ in range(SIZE // 4)]
    patches = [[rng.randint(-7, 7) for _ in range(SIZE // 2)] for _ in range(SIZE // 2)]
    rows = blank_canvas()
    # Both axes interpolate between coarse patch centres, clamped at the tile edges.
    samples = []
    for i in range(SIZE):
        position = max(0.0, min(len(coarse) - 1, (i + 0.5) / 4 - 0.5))
        start = min(len(coarse) - 2, int(position))
        samples.append((start, position - start))
    for y, (iy, fy) in enumerate(samples):
        for x, (ix, fx) in enumerate(samples):
            top = coarse[iy][ix] * (1 - fx) + coarse[iy][ix + 1] * fx
            bottom = coarse[iy + 1][ix] * (1 - fx) + coarse[iy + 1][ix + 1] * fx
            shade = round(top * (1 - fy) + bottom * fy)
            shade += patches[y // 2][x // 2] + rng.randint(-5, 5)
            roll = rng.random()
            speck = -15 if roll < 0.05 else 12 if roll < 0.09 else 0
            paint_pixel(rows, x, y, shift((154, 78, 36), shade + speck))
    return rows


def mushroom_bolete_stem(name, rng):
    """Map pale stem fibres and the buff pore layer to the three lower boxes."""
    cream = (238, 216, 172)
    buff = (204, 166, 108)
    rows = blank_canvas()
    fibers = [rng.randint(-6, 6) for _ in range(SIZE)]
    for y in range(SIZE):
        for x in range(SIZE):
            # The stem's upper ledge shares its UV region with the cap underside.
            if y < 20:
                if 10 <= x < 22 and y >= 10:
                    rgb = shift(cream, fibers[x] + rng.randint(-6, 6))
                else:
                    pore = (x + y) % 2 == 0 and rng.random() < 0.42
                    rgb = shift((170, 134, 80) if pore else buff, rng.randint(-8, 8))
            elif y < 24:
                # The pore cushion brightens towards the rim below the cap.
                base = blend_rgb(buff, (236, 204, 144), (y - 20) / 3)
                pore = -14 if rng.random() < 0.22 else 0
                rgb = shift(base, pore + rng.randint(-6, 6))
            elif y < 26:
                rgb = shift((190, 160, 118), fibers[x] + rng.randint(-6, 6))
            elif y < 30:
                # Round the neck with a warm gradient over the vertical fibres.
                edge = min(1.0, abs(x - 15.5) / 7.5 * 0.55)
                base = blend_rgb((246, 228, 190), cream, edge)
                speck = -14 if rng.random() < 0.07 else 0
                rgb = shift(base, fibers[x] + speck + rng.randint(-5, 5))
            else:
                base = blend_rgb(cream, (198, 164, 116), (y - 29) / 2.5)
                rgb = shift(base, fibers[x] + rng.randint(-6, 5))
            paint_pixel(rows, x, y, rgb)
    return rows


def fire_pit(name, rng):
    """Lay horizontal split bark and charcoal seams along the stacked logs."""
    rows = grained((116, 68, 39), rng, patch=20, grain=11)
    for y, row in enumerate(rows):
        if y in (0, 17, 23, 24, 31):
            rows[y] = [(*shift((57, 34, 26), rng.randint(-9, 9)), OPAQUE) for _ in row]
            continue
        for _ in range(3):
            start = rng.randrange(SIZE)
            shade = rng.choice((-43, -22, 32, 55))
            for x in range(start, min(start + rng.randint(3, 12), SIZE)):
                row[x] = (*shift(row[x][:3], shade), OPAQUE)
    return rows


def chest(name, rng):
    """Frame planks with dark battens. The sides also show the lid seam and a lock."""
    rows = grained((150, 104, 56), rng, patch=12, grain=9)
    # The box insets every face by one sixteenth, so the frame starts there.
    for y in range(SIZE):
        for x in range(SIZE):
            top = 4 if name == "chest_side" else 2
            frame = x < 5 or x >= SIZE - 5 or y < top + 3 or y >= SIZE - 3
            if name == "chest_top":
                frame |= y >= SIZE - 5
            seam = name == "chest_side" and y in (13, 14)
            if frame or seam or (x + 1) % 8 == 0:
                rows[y][x] = (*shift(rows[y][x][:3], -62 if seam else -34), OPAQUE)
            if name == "chest_side" and 14 <= x < 18 and 11 <= y < 18:
                rows[y][x] = (*shift((186, 188, 184), rng.randint(-14, 14)), OPAQUE)
    return rows


def fire(name, rng):
    """Loop three swaying tongues of flame through eight 16-pixel frames."""
    rows = []
    palette = [(0, 0, 0, 0), (218, 57, 17, 255), (255, 128, 16, 255),
               (255, 209, 46, 255), (255, 248, 165, 255)]
    for frame in range(8):
        phase = tau * frame / 8
        for y in range(16):
            row = []
            for x in range(16):
                heat = 0
                for center, peak in ((4, 10), (8, 14), (12, 9)):
                    sway = 1.4 * sin(phase + y * 0.52 + center) * (16 - y) / 16
                    height = peak + 1.6 * sin(phase + center)
                    heat = max(heat, height + y - 15 - 2.6 * abs(x - center - sway))
                row.append(palette[min(4, int(heat / 2.4 + 1)) if heat > 0 else 0])
            rows.append(row)
    return rows


def torch(name, rng):
    """Align the glowing or spent wick with the projected tip of the shaft."""
    rows = grained((142, 85, 42), rng)
    for y in range(21):
        if y >= 19:
            color = (85, 49, 29)
        elif name == "torch_out":
            color = (58, 53, 51) if y < 16 else (38, 31, 29)
        else:
            color = (255, 237, 119) if y < 16 else (255, 132, 23)
        rows[y] = [(*shift(color, rng.randint(-12, 12)), OPAQUE) for _ in range(SIZE)]
    return rows


# Draw at two pixels per texel. Each stone face has a bright cutting edge,
# a midtone and a dark facet, with separate colours for bark and bindings.
ITEM_PALETTE = {
    # Torch flame, hot core and the cool ash on a spent wick.
    "r": (225, 69, 18), "f": (255, 141, 22), "y": (255, 219, 58),
    "h": (255, 253, 201), "k": (55, 49, 51), "d": (87, 76, 73),
    # Berry bloom, foliage, chestnut caps and pale mushroom flesh.
    "*": (167, 200, 255), "u": (75, 104, 194), "v": (41, 47, 110),
    "g": (72, 116, 48), "l": (142, 180, 67), "m": (102, 94, 43),
    "c": (157, 70, 31), "t": (245, 222, 172), "a": (193, 150, 99),
    "+": (213, 222, 223), "o": (152, 163, 170), "s": (91, 102, 115),
    "w": (181, 120, 64), "b": (113, 67, 39), "=": (232, 184, 110),
}
ITEM_SPRITES = {
    # Both torches share the same wrapped grip and diagonal shaft.
    "torch": (1, 1, [
        "          f",
        "         ff  r",
        "       r fyf f",
        "       ffyyyff",
        "       fyhhyf",
        "       ryhhyf",
        "       bfffrr",
        "      =wbbb",
        "      b==b",
        "     wwb",
        "    =wb",
        "   wwb",
        "  wwb",
        "  bb",
    ]),
    "torch_out": (1, 1, [
        "",
        "          os",
        "        osddo",
        "        dkdkk",
        "       sdkkk",
        "       dkkdk",
        "       bdkbk",
        "      awbbb",
        "      baab",
        "     wwb",
        "    =wb",
        "   wwb",
        "  wwb",
        "  bb",
    ]),
    # Cross the logs over a stone ring and expose the cut ends in front.
    "fire_pit": (1, 3, [
        "   ==w    =wb",
        "   wwww  =wwb",
        " ++ bwww=wwb",
        "+oos b=wwbb+o",
        "oss =wwbwwboos",
        "  ==wwbbwwwbs",
        " =t=bbb bb=t=b",
        "+=a=b +oo =a=b",
        "oobbo+ooossbb",
        " sssoossssoo",
        "     ss  ss",
    ]),
    "blueberry": (2, 2, [
        "  lll    lg",
        "   llgg glg",
        "    ggwwgg",
        "   uuu  uuu",
        "  u*uvvu*uuv",
        "  uuuvvuuuvv",
        "  uuvvvuuvvv",
        "   vvuuuvvv",
        "    u*uvu",
        "    uuuvv",
        "    uuvvv",
        "     vvv",
    ]),
    "bolete": (2, 2, [
        "    wwww",
        "  w==wwwcc",
        " ww=wwccccb",
        " wwwwcccccb",
        "wcccccccbbbb",
        "bbaaaaaaaabb",
        "    taaa",
        "    ttta",
        "   ttttaa",
        "   ttttaa",
        "   tttaaa",
        "    aaaa",
    ]),
    # Toasted cap with dark grill marks and a browned stem.
    "roasted_bolete": (2, 2, [
        "    aaaa",
        "  a=wbbwca",
        " wwcbwwcbc=",
        " wcbwwcbcwb",
        "ccbbccbbccbb",
        "bbwwwwwwwwbb",
        "    =wwb",
        "    =awb",
        "   a=awwb",
        "   aawwwb",
        "   wwwwbb",
        "    bbbb",
    ]),
    # The spindle passes through the cord above a notched hearth board.
    "bow_drill": (1, 1, [
        "      bb",
        "     a==b",
        "      wb",
        "      wb     w",
        "      wb  w=w",
        "      w=ww  t",
        "    w=wb   t",
        "  www wbt t",
        " ww   twbt",
        "w ttttwb",
        "      wb",
        "      wb",
        "  awwwbbwwwa",
        "   bbbbbbbb",
    ]),
    "rot": (2, 3, [
        "      gg",
        "   g  mg  l",
        "    mbbmg",
        "  mmlggbbb",
        " mbglgmbwwb",
        " gmggmbbbmm",
        "mbbbwmmlgggb",
        "bbmmmggggmbb",
        " bbbggmbbbb",
        "   bbbbb",
    ]),
    "stone": (3, 4, [
        "    ++++",
        "  +++++oo",
        " ++ooo+ooo",
        "+ooooo+ooos",
        "+ooosoossos",
        "ooosssossss",
        " ossssssss",
        "   sssss",
    ]),
    "stick": (2, 2, [
        "          =w",
        "         wb",
        "      w wb",
        "      bwb",
        "      wb",
        "     wbbbww",
        "    wb",
        "    wb",
        "   wb",
        "  wb",
        " wb",
        "wb",
    ]),
    "stone_pickaxe": (3, 1, [
        "  ++++",
        "   +ooo w",
        "     +oob",
        "      =oo+",
        "     w==oo+",
        "    wb  so+",
        "         so+",
        "          o+",
        "           +",
    ]),
    "stone_axe": (5, 1, [
        "    +++",
        "   +oooo",
        "  +ooossw",
        " +ooos==b",
        " +oos==os",
        " +sswb os",
        "   wb",
    ]),
    "stone_shovel": (7, 1, [
        "     ++",
        "   ++++o",
        "  +oo+oo",
        " +oo+oos",
        " +o+oos",
        "  =oss",
        " ==s",
    ]),
    "stone_knife": (5, 1, [
        "        +",
        "       +o",
        "      +os",
        "     +oos",
        "    +oos",
        "   +oos",
        "  +oos",
        " +oos",
        " =ss",
        "==",
    ]),
}


def item_icon(name):
    """Outline each sprite after adding a diagonal handle to stone tools."""
    pixels = {}
    if name.startswith("stone_"):
        for x in range(2, 12 if name != "stone_knife" else 7):
            pixels[x, 15 - x] = "w"
            pixels[x, 16 - x] = "b"
    left, top, rows = ITEM_SPRITES[name]
    for y, row in enumerate(rows, top):
        for x, key in enumerate(row, left):
            if key != " ":
                pixels[x, y] = key
    tile = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            point = (x // 2, y // 2)
            if point in pixels:
                tile[y][x] = (*ITEM_PALETTE[pixels[point]], OPAQUE)
            elif any((point[0] + dx, point[1] + dy) in pixels
                     for dx, dy in ((0, 1), (0, -1), (1, 0), (-1, 0))):
                tile[y][x] = (46, 37, 35, OPAQUE)
    return tile


def _soft_field(rng, coarse_amp=12, fine_amp=6):
    """Build a smoothly interpolated 32x32 noise field without grid seams."""
    coarse = [
        [rng.randint(-coarse_amp, coarse_amp) for _ in range(SIZE // 4)]
        for _ in range(SIZE // 4)
    ]
    fine = [
        [rng.randint(-fine_amp, fine_amp) for _ in range(SIZE // 2)]
        for _ in range(SIZE // 2)
    ]
    samples = []
    for i in range(SIZE):
        pos = max(0.0, min(len(coarse) - 1, (i + 0.5) / 4.0 - 0.5))
        idx = min(len(coarse) - 2, int(pos))
        samples.append((idx, pos - idx))
    field = []
    for y, (iy, fy) in enumerate(samples):
        row = []
        for x, (ix, fx) in enumerate(samples):
            top = coarse[iy][ix] * (1.0 - fx) + coarse[iy][ix + 1] * fx
            bot = coarse[iy + 1][ix] * (1.0 - fx) + coarse[iy + 1][ix + 1] * fx
            val = round(top * (1.0 - fy) + bot * fy) + fine[y // 2][x // 2]
            row.append(val)
        field.append(row)
    return field


def tool_handle(name, rng):
    """Generate warm vertical oak wood grain shared across tool hafts and bows."""
    base = (152, 100, 54)
    rows = grained(base, rng, patch=7, grain=6)
    # Vertical wood-fiber ridges run along the handle length (Y axis -> V).
    ridges = (-20, 12, 22, -8, -24, 10, 18, -12)
    for y in range(SIZE):
        for x in range(SIZE):
            ridge = ridges[x % len(ridges)]
            # Subtle wavy grain wobble along the shaft length.
            wobble = round(sin(y * 0.45 + x * 0.7) * 5)
            streak = -12 if (y + (x // 2) * 5) % 13 == 0 else 0
            # Gentle hand-rubbed warmth across the grip zone (y=1..5 -> rows 22..30).
            grip = 6 if 22 <= y <= 29 else (-10 if y >= 30 else 0)
            rgb = shift(rows[y][x][:3], ridge + wobble + streak + grip)
            rows[y][x] = (*rgb, OPAQUE)
    return rows


def tool_binding(name, rng):
    """Generate cross-wrapped pale rawhide and plant-fibre lashing cord for tools."""
    cord_light = (232, 186, 114)
    cord_mid = (204, 158, 92)
    cord_dark = (132, 92, 50)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Overlapping diagonal X-lashings create crisp woven cord wraps.
            d1 = (x + y) % 4
            d2 = (x - y) % 4
            if d1 == 0 or d2 == 0:
                base = cord_dark
                jitter = rng.randint(-6, 6)
            elif d1 == 1 or d2 == 2:
                base = cord_light
                jitter = rng.randint(-8, 8)
            else:
                base = cord_mid
                jitter = rng.randint(-7, 7)
            # Darken subtle horizontal wrap grooves every 4 pixels.
            if y % 4 == 3:
                base = blend_rgb(base, cord_dark, 0.38)
            paint_pixel(rows, x, y, shift(base, jitter))
    return rows


def tool_stone(name, rng):
    """Generate knapped flint-grey stone with conchoidal flake scars for tool heads."""
    base = (138, 148, 156)
    field = _soft_field(rng, coarse_amp=16, fine_amp=8)
    rows = blank_canvas()
    # Deterministic flake-scar centres give faceted chipped-stone relief.
    scars = [
        (5, 6, 4.5, -22), (15, 8, 5.0, 16), (25, 5, 4.0, -18),
        (9, 17, 5.2, 14), (21, 16, 4.8, -20), (4, 26, 4.2, 12),
        (16, 25, 5.0, -18), (27, 26, 4.5, 16),
    ]
    for y in range(SIZE):
        for x in range(SIZE):
            shade = field[y][x] + rng.randint(-5, 5)
            for cx, cy, rad, amp in scars:
                d = hypot(x - cx, y - cy)
                if d < rad:
                    # Darker hollow inside the flake scar, crisp lighter ridge near its rim.
                    t = d / rad
                    if t > 0.72:
                        shade += round(abs(amp) * 0.75)
                    else:
                        shade += round(amp * (1.0 - t))
            rgb = shift(base, shade)
            roll = rng.random()
            if roll < 0.07:
                rgb = shift(rgb, -20)
            elif roll < 0.12:
                rgb = shift(rgb, 15)
            paint_pixel(rows, x, y, rgb)
    return rows


def tool_stone_edge(name, rng):
    """Generate sharpened, pale-bevelled knapped flint for cutting edges and pick tips."""
    base = (194, 204, 208)
    field = _soft_field(rng, coarse_amp=10, fine_amp=6)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Diagonal micro-flaking pressure ripples read as a hand-knapped edge.
            ripple = 12 if (x + y * 2) % 5 == 0 else (-11 if (x + y * 2) % 5 == 3 else 0)
            # Subtle cool flint sheen matching ITEM_PALETTE '+' (213, 222, 223).
            shade = field[y][x] + ripple + rng.randint(-5, 5)
            rgb = shift(base, shade)
            if (x * 3 + y) % 11 == 0:
                rgb = blend_rgb(rgb, (218, 226, 228), 0.6)
            elif (x + y * 3) % 13 == 0:
                rgb = blend_rgb(rgb, (124, 134, 144), 0.45)
            paint_pixel(rows, x, y, rgb)
    return rows


def bow_drill_hearth(name, rng):
    """Generate a warm plank hearth board with a scorched spindle friction pit on top."""
    base = (164, 114, 66)
    rows = grained(base, rng, patch=7, grain=6)
    # Horizontal plank wood grain along the board length (X).
    grooves = (10, 18, -22, -6, 12, 16, -18, -4)
    for y in range(SIZE):
        g = grooves[y % len(grooves)]
        for x in range(SIZE):
            rows[y][x] = (*shift(rows[y][x][:3], g), OPAQUE)
    # Darken the bottom edge resting on y=0 (side rows 30..31).
    for y in (30, 31):
        delta = -14 if y == 30 else -24
        for x in range(SIZE):
            rows[y][x] = (*shift(rows[y][x][:3], delta), OPAQUE)
    # Paint the charred spindle pit and V-notch on Up at x=7..8, z=6..8 -> px (14..16, 12..16).
    for y in range(11, 18):
        for x in range(12, 18):
            d = hypot(x - 14.5, y - 14.0)
            if d < 1.6:
                paint_pixel(rows, x, y, shift((44, 32, 26), rng.randint(-6, 6)))
            elif d < 2.8:
                paint_pixel(rows, x, y, shift((86, 54, 34), rng.randint(-7, 7)))
    return rows


def bow_drill_cord(name, rng):
    """Generate pale twisted plant-fibre bowstring cord matching ITEM_PALETTE 't'."""
    pale = (242, 220, 170)
    mid = (214, 184, 128)
    shadow = (158, 124, 78)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Tight diagonal twist reads as spun cord even on a 1-unit-thick string.
            twist = (x + y) % 3
            col = pale if twist == 0 else (mid if twist == 1 else shadow)
            paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
    return rows


def stick_bark(name, rng):
    """Generate rustic vertical oak-twig bark with darker knots for the stick model."""
    base = (146, 98, 56)
    rows = grained(base, rng, patch=8, grain=7)
    grooves = (-24, 12, 22, -6, -20, 14, 18, -10)
    for y in range(SIZE):
        for x in range(SIZE):
            g = grooves[x % len(grooves)]
            # Faint transverse bark lenticels and twig scars.
            scar = -14 if (y * 3 + x) % 19 == 0 else 0
            rows[y][x] = (*shift(rows[y][x][:3], g + scar), OPAQUE)
    # Slightly darken the bottom end of the stick shaft.
    for x in range(SIZE):
        rows[31][x] = (*shift(rows[31][x][:3], -18), OPAQUE)
    return rows


def stick_end(name, rng):
    """Generate oak bark with pale cut heartwood cores at the snapped stick tips."""
    rows = stick_bark(name, rng)
    heart = (242, 210, 146)
    rim = (132, 86, 48)
    # Top main tip [7..8, 6..7] -> px (14..16, 12..14) and fork tip [9..10, 7..8] -> (18..20, 14..16).
    for x0, y0 in ((14, 12), (18, 14)):
        for dy in range(2):
            for dx in range(2):
                col = heart if (dx == 0 and dy == 0) else blend_rgb(heart, rim, 0.25)
                paint_pixel(rows, x0 + dx, y0 + dy, shift(col, rng.randint(-6, 6)))
    return rows


def stone(name, rng):
    """Generate a single faceted weathered field stone matching stone.png.

    Up faces span z=5..11 (pixel rows 10..22) and side faces span y=0..5 (rows 22..32),
    allowing soft top mineral mottling and grounded side facets in one tile.
    """
    base = (130, 138, 146)
    field = _soft_field(rng, coarse_amp=14, fine_amp=7)
    rows = blank_canvas()
    # Natural fracture scars break up planar faces without harsh contrast.
    scars = [(12, 13, 4.0, 16), (19, 16, 4.5, -18), (15, 19, 3.8, -12)]
    for y in range(SIZE):
        for x in range(SIZE):
            shade = field[y][x] + rng.randint(-5, 5)
            if y < 22:
                d = hypot((x - 15.0) / 7.5, (y - 15.0) / 6.0)
                crown = round(max(0.0, 1.0 - d) * 14 - max(0.0, d - 0.72) * 20)
                for cx, cy, rad, amp in scars:
                    ds = hypot(x - cx, y - cy)
                    if ds < rad:
                        crown += round(amp * (1.0 - ds / rad))
                col = shift((140, 148, 155), shade + crown)
            else:
                vert = 6 if y < 26 else (-2 if y < 29 else (-12 if y == 29 else -22))
                facet = -16 if (x + y * 2) % 10 == 0 else (10 if (x - y) % 11 == 0 else 0)
                col = shift(base, shade + vert + facet)
            roll = rng.random()
            if roll < 0.08:
                col = shift(col, -20)
            elif roll < 0.14:
                col = shift(col, 14)
            paint_pixel(rows, x, y, col)
    return rows


def blueberry(name, rng):
    """Generate plump indigo blueberries with waxy pale-blue bloom highlights.

    Up faces occupy pixel rows 10..22 and side faces occupy rows 22..32, cleanly
    separating berry crowns (with dark calyx dimples) from rounded berry sides.
    """
    mid = (74, 102, 190)
    deep = (42, 49, 114)
    bloom = (164, 196, 248)
    rows = blank_canvas()
    # Up-face berry centres in pixel space: 3 lower berries + 1 upper nestled berry.
    top_berries = [
        (12.5, 18.5, 3.2),  # Berry 1: x=5..8, z=8..11 -> px (10..16, 16..22)
        (18.5, 16.5, 3.2),  # Berry 2: x=8..11, z=7..10 -> px (16..22, 14..20)
        (12.5, 12.5, 3.2),  # Berry 3: x=5..8, z=5..8 -> px (10..16, 10..16)
        (14.5, 14.5, 3.2),  # Berry 4: x=6..9, z=6..9 -> px (12..18, 12..18)
    ]
    for y in range(SIZE):
        for x in range(SIZE):
            if y < 22:
                # Shade each berry top with a waxy bloom shoulder and dark outer edge.
                best_d = 9.0
                best_bx = 0.0
                best_by = 0.0
                for cx, cy, rad in top_berries:
                    d = hypot(x - cx, y - cy) / rad
                    if d < best_d:
                        best_d = d
                        best_bx = (x - cx) / rad
                        best_by = (y - cy) / rad
                if best_d < 0.28:
                    # Tiny dark blossom calyx star at berry crown.
                    col = shift((30, 34, 82), rng.randint(-6, 6))
                elif best_bx < -0.05 and best_by < -0.05 and best_d < 0.72:
                    col = shift(blend_rgb(mid, bloom, 0.75), rng.randint(-8, 8))
                else:
                    t = min(1.0, max(0.0, (best_d - 0.35) / 0.65))
                    col = shift(blend_rgb(mid, deep, t * 0.72), rng.randint(-7, 7))
            else:
                # Side faces: upper berry (rows 22..26) and lower cluster (rows 26..32).
                if y < 26:
                    # Upper berry y=3..5 (height 4 px): highlight near top-left, shade below.
                    ly = (y - 22) / 3.0
                    lx = ((x - 12) % 6) / 5.0
                else:
                    # Lower berries y=0..3 (height 6 px): separate adjacent spheres every 6 px.
                    ly = (y - 26) / 5.0
                    lx = ((x - 10) % 6) / 5.0
                d_side = hypot((lx - 0.45) * 1.4, (ly - 0.38) * 1.35)
                if lx < 0.42 and ly < 0.45 and d_side < 0.55:
                    col = shift(blend_rgb(mid, bloom, 0.72), rng.randint(-7, 7))
                elif ly > 0.78 or lx < 0.08 or lx > 0.92:
                    col = shift(deep, rng.randint(-6, 6))
                else:
                    col = shift(blend_rgb(mid, deep, min(1.0, d_side * 0.6)), rng.randint(-7, 7))
            paint_pixel(rows, x, y, col)
    return rows


def blueberry_leaf(name, rng):
    """Generate fresh two-tone botanical green leaves matching blueberry.png."""
    lit = (138, 176, 66)
    mid = (84, 134, 52)
    dark = (58, 98, 40)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Soft central leaf vein and sunlit yellow-green leaf tips.
            vein = abs((x - y) % 6 - 3)
            if vein == 0:
                base = dark
            elif (x + y) % 5 < 2:
                base = lit
            else:
                base = mid
            paint_pixel(rows, x, y, shift(base, rng.randint(-8, 8)))
    return rows


def bolete_cap(name, rng):
    """Generate warm mottled chestnut cap colour for the handheld bolete mushroom."""
    field = _soft_field(rng, coarse_amp=12, fine_amp=6)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            shade = field[y][x] + rng.randint(-5, 5)
            # Subtle warm chestnut-tan lift towards the top centre of the cap.
            if y < 22:
                d = hypot(x - 14.5, y - 14.5) / 8.0
                shade += round(max(0.0, 1.0 - d) * 12)
            roll = rng.random()
            speck = -14 if roll < 0.05 else (12 if roll < 0.09 else 0)
            paint_pixel(rows, x, y, shift((156, 78, 36), shade + speck))
    return rows


def bolete_stem(name, rng):
    """Generate pale cream fibres and buff spongy pores for the 8-high handheld bolete.

    Side UVs map the pore cushion (y=3..4) to rows 24..26, stem neck (y=2..3) to
    rows 26..28, and bulbous stem base (y=0..2) to rows 28..32.
    """
    cream = (238, 216, 172)
    cream_hi = (246, 228, 192)
    buff = (204, 166, 108)
    pore_dark = (168, 132, 78)
    base_tan = (196, 162, 114)
    fibers = [rng.randint(-6, 6) for _ in range(SIZE)]
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            if y < 24:
                # Stem-base Up ledge (10..20, 10..20) gets clean cream; outer rim gets pores.
                if 10 <= x < 20 and 10 <= y < 20:
                    rgb = shift(cream, fibers[x] + rng.randint(-6, 6))
                else:
                    pore = (x + y) % 2 == 0 and rng.random() < 0.42
                    rgb = shift(pore_dark if pore else buff, rng.randint(-8, 8))
            elif y < 26:
                # Buff spongy pore cushion tucked directly beneath the chestnut cap.
                base = blend_rgb(buff, (232, 200, 142), (y - 24) / 1.5)
                pore = -14 if rng.random() < 0.25 else 0
                rgb = shift(base, pore + rng.randint(-6, 6))
            elif y < 28:
                # Soft under-cap shadow across the pinched stem neck (y=2..3).
                rgb = shift((194, 164, 122), fibers[x] + rng.randint(-6, 6))
            elif y < 30:
                edge = min(1.0, abs(x - 14.5) / 6.0 * 0.55)
                base = blend_rgb(cream_hi, cream, edge)
                rgb = shift(base, fibers[x] + rng.randint(-5, 5))
            else:
                base = blend_rgb(cream, base_tan, (y - 29) / 2.2)
                rgb = shift(base, fibers[x] + rng.randint(-6, 5))
            paint_pixel(rows, x, y, rgb)
    return rows


def roasted_bolete_cap(name, rng):
    """Generate a darkened, caramelized cap with subtle sear lines and glossy highlights."""
    field = _soft_field(rng, coarse_amp=10, fine_amp=5)
    base = (114, 56, 26)
    char = (56, 28, 16)
    caramel = (158, 92, 44)
    gloss = (232, 186, 126)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            shade = field[y][x] + rng.randint(-4, 4)
            col = shift(base, shade)
            if y < 22:
                d = hypot(x - 14.5, y - 14.5) / 7.5
                # Caramelized warm brown dome darkening gently towards the charred brim.
                if d < 0.65:
                    col = blend_rgb(col, caramel, (0.65 - d) * 0.45)
                elif d > 0.85:
                    col = blend_rgb(col, char, min(0.55, (d - 0.85) * 1.4))
                # Two crisp, spaced sear grill stripes across the top (not a tight grid).
                diag = x + y
                if diag in (26, 32):
                    col = blend_rgb(col, char, 0.72)
                elif diag in (27, 33):
                    col = blend_rgb(col, char, 0.28)
                # Soft curved glossy sheen along the upper-left roasted shoulder.
                if (x, y) in ((13, 13), (14, 12), (12, 14)):
                    col = shift(gloss, rng.randint(-5, 5))
                elif (x, y) in ((14, 13), (13, 14), (15, 12), (12, 15)):
                    col = blend_rgb(col, gloss, 0.48)
            else:
                # The brim starts at row 22, below all cap highlights.
                rim_dark = 0.35 if y >= 23 else 0.12
                col = blend_rgb(col, char, rim_dark)
            paint_pixel(rows, x, y, col)
    return rows


def roasted_bolete_stem(name, rng):
    """Generate a browned, caramelized stem and seared pore cushion for roasted bolete."""
    toasted = (176, 118, 62)
    toasted_hi = (208, 150, 88)
    sear_dark = (104, 60, 32)
    pore_brown = (146, 92, 46)
    fibers = [rng.randint(-6, 6) for _ in range(SIZE)]
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            if y < 24:
                if 10 <= x < 20 and 10 <= y < 20:
                    rgb = shift(toasted, fibers[x] + rng.randint(-6, 6))
                else:
                    pore = (x + y) % 2 == 0 and rng.random() < 0.45
                    rgb = shift(sear_dark if pore else pore_brown, rng.randint(-7, 7))
            elif y < 26:
                # Seared caramelized pore cushion.
                pore = -14 if rng.random() < 0.28 else 0
                rgb = shift(pore_brown, pore + rng.randint(-6, 6))
            elif y < 28:
                rgb = shift(sear_dark, fibers[x] + rng.randint(-6, 6))
            elif y < 30:
                edge = min(1.0, abs(x - 14.5) / 6.0 * 0.6)
                base = blend_rgb(toasted_hi, toasted, edge)
                rgb = shift(base, fibers[x] + rng.randint(-5, 5))
            else:
                base = blend_rgb(toasted, sear_dark, (y - 29) / 2.2)
                rgb = shift(base, fibers[x] + rng.randint(-6, 5))
            paint_pixel(rows, x, y, rgb)
    return rows


def rot(name, rng):
    """Generate a sagging brownish-green decaying lump with olive and mold flecks.

    Up faces map to pixel rows 8..22 and side faces map to rows 24..32 so the top
    carries organic mold blotches while the sides ooze darker damp brown towards y=0.
    """
    brown = (94, 58, 34)
    olive = (96, 88, 40)
    moss = (68, 108, 44)
    spore = (142, 180, 67)
    field = _soft_field(rng, coarse_amp=14, fine_amp=7)
    mold_field = _soft_field(rng, coarse_amp=16, fine_amp=8)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            m = mold_field[y][x]
            if y < 24:
                if m > 11:
                    base = moss
                elif m > 2:
                    base = olive
                else:
                    base = brown
                col = shift(base, field[y][x] // 2 + rng.randint(-6, 6))
                # Scattered chartreuse mold flecks matching rot.png.
                if rng.random() < 0.05:
                    col = shift(spore, rng.randint(-8, 8))
            else:
                # Damp sagging sides darken towards the ground edge (rows 30..31).
                drip = moss if (m > 10 and y < 28) else (olive if m > 2 else brown)
                ground = -24 if y == 31 else (-14 if y == 30 else 0)
                col = shift(drip, field[y][x] // 2 + ground + rng.randint(-6, 6))
            paint_pixel(rows, x, y, col)
    return rows


ITEM_MODEL_GENERATORS = {
    "tool_handle": tool_handle,
    "tool_binding": tool_binding,
    "tool_stone": tool_stone,
    "tool_stone_edge": tool_stone_edge,
    "bow_drill_hearth": bow_drill_hearth,
    "bow_drill_cord": bow_drill_cord,
    "stick_bark": stick_bark,
    "stick_end": stick_end,
    "stone": stone,
    "blueberry": blueberry,
    "blueberry_leaf": blueberry_leaf,
    "bolete_cap": bolete_cap,
    "bolete_stem": bolete_stem,
    "roasted_bolete_cap": roasted_bolete_cap,
    "roasted_bolete_stem": roasted_bolete_stem,
    "rot": rot,
}


def crack_stages():
    """Extend connected fissures from a shared impact point without erasing earlier stages."""
    rng = random.Random("destroy_stage")
    tile = blank_canvas()
    tips = [(15, 16, 1, -1), (15, 16, -1, 0), (15, 16, 0, 1)]
    for stage in range(10):
        following = []
        for x, y, dx, dy in tips:
            for _ in range(2 + stage % 2):
                if not (0 <= x < SIZE and 0 <= y < SIZE):
                    break
                tile[y][x] = (39, 32, 30, OPAQUE)
                # Keep a dominant direction but allow a one-pixel lateral jog.
                x += dx if dx and (not dy or rng.random() < 0.65) else rng.randint(-1, 1)
                y += dy if dy else rng.randint(-1, 1)
            following.append((x, y, dx, dy))
            if stage in (1, 3, 5, 7):
                turn = rng.choice((-1, 1))
                following.append((x, y, -dy * turn, dx * turn))
        tips = following
        yield tile


# Base foliage tone for tinted ground plants before greyscale lifting.
PLANT_TINT_BASE = (122, 152, 108)


def bezier(p0, ctrl, p1, t):
    """Evaluate a 2D quadratic Bezier curve at parameter t in [0, 1]."""
    inv = 1.0 - t
    a, b, c = inv * inv, 2 * inv * t, t * t
    return (
        a * p0[0] + b * ctrl[0] + c * p1[0],
        a * p0[1] + b * ctrl[1] + c * p1[1],
    )


def draw_blade(
    rows,
    x0,
    y0,
    y_tip,
    bend,
    base_width,
    color,
    rng,
    *,
    layer_shade=0,
    base_shade=-20,
    tip_shade=20,
    curve_exp=2.1,
    tip_curl=0.0,
):
    """Draw a tapered, gracefully arching grass blade from base y0 up to y_tip."""
    span = max(1, y0 - y_tip)
    prev_left = None
    prev_right = None
    for y in range(y0, y_tip - 1, -1):
        t = (y0 - y) / span
        # Rise upright near the base and sweep smoothly outward near the tip.
        cx = x0 + bend * (t ** curve_exp)
        if tip_curl and t > 0.72:
            # Extra horizontal bend on the upper quarter mimics swaying meadow tips.
            u = (t - 0.72) / 0.28
            cx += tip_curl * (u * u)
        width = base_width * ((1.0 - 0.86 * t) ** 0.9) + 0.3
        half = max(0.32, width * 0.5)
        # The 0.15 inset trims outer sub-pixels while half >= 0.32 keeps left <= right.
        left = round(cx - half + 0.15)
        right = round(cx + half - 0.15)
        # Bridge horizontal jumps along strongly curving tips so blades stay connected.
        if prev_left is not None:
            if left > prev_right + 1:
                left = prev_right + 1
            elif right < prev_left - 1:
                right = prev_left - 1
        prev_left, prev_right = left, right
        vert = round(base_shade * (1.0 - t) + tip_shade * t)
        for x in range(left, right + 1):
            edge = 0
            if right > left:
                lit_side = left if (bend + tip_curl) >= 0 else right
                edge = 10 if x == lit_side else (-9 if x in (left, right) else 2)
            shade = layer_shade + vert + edge + rng.randint(-5, 5)
            paint_pixel(rows, x, y, shift(color, shade))


def draw_tuft(rows, blades, rng, bottom, tip_range, jitter, *, pinned=None, **blade_kwargs):
    """Jitter and draw a sequence of grass blades rooted at the given bottom row."""
    x_jitter, bend_jitter = jitter
    tip_lo, tip_hi = tip_range
    for idx, (x0, y_tip, bend, width, layer, curl) in enumerate(blades):
        jx = x0 + rng.uniform(-x_jitter, x_jitter)
        if idx == pinned:
            # Keep the designated hero blade at its exact tip row without consuming RNG.
            jy = y_tip
        else:
            jy = max(tip_lo, y_tip + rng.randint(-1, 1))
            if tip_hi is not None:
                jy = min(tip_hi, jy)
        jb = bend + rng.uniform(-bend_jitter, bend_jitter)
        draw_blade(
            rows, jx, bottom, jy, jb, width, PLANT_TINT_BASE, rng,
            layer_shade=layer, tip_curl=curl, **blade_kwargs,
        )


def draw_curve_stem(rows, x0, y0, x1, y1, bend, color, rng, *, width=1, shade=0):
    """Draw a gently curved botanical stem between two points."""
    steps = max(abs(int(y1 - y0)), abs(int(x1 - x0)), 1) * 3
    p0, p1 = (x0, y0), (x1, y1)
    ctrl = (0.5 * (x0 + x1) + bend, 0.5 * (y0 + y1))
    for step in range(steps + 1):
        t = step / steps
        px, py = bezier(p0, ctrl, p1, t)
        ix, iy = round(px), round(py)
        vert = round(-14 * (1.0 - t) + 8 * t)
        for dx in range(width):
            edge = 6 if (width > 1 and dx == 0) else (-6 if width > 1 else 0)
            tone = shade + vert + edge + rng.randint(-4, 4)
            paint_pixel(rows, ix + dx, iy, shift(color, tone))


def draw_frond(
    rows,
    p0,
    p1,
    p2,
    max_leaflet,
    color,
    rng,
    *,
    layer_shade=0,
    leaflet_step=3.1,
    start_t=0.18,
    forward_sweep=0.82,
):
    """Draw an arched fern frond with a shaded rachis and chevron-angled leaflets."""
    # Sample the quadratic bezier densely to track true arc length.
    samples = 110
    pts = []
    arc = 0.0
    prev = None
    for idx in range(samples + 1):
        t = idx / samples
        px, py = bezier(p0, p1, p2, t)
        if prev is not None:
            dx, dy = px - prev[0], py - prev[1]
            arc += (dx * dx + dy * dy) ** 0.5
        prev = (px, py)
        pts.append((t, arc, px, py))
    total_arc = max(arc, 1.0)

    # Paint the central rachis slightly darker than the pinnae for frond separation.
    for t, _, px, py in pts:
        tone = layer_shade - 20 + round(14 * t) + rng.randint(-4, 4)
        paint_pixel(rows, round(px), round(py), shift(color, tone))

    # Place paired forward-swept leaflets with crisp gaps so fronds read as feathery.
    next_arc = start_t * total_arc
    pair_idx = 0
    for idx in range(1, len(pts) - 1):
        t, dist, px, py = pts[idx]
        if dist < next_arc or t > 0.94:
            continue
        next_arc += leaflet_step
        pair_idx += 1
        tx = pts[idx + 1][2] - pts[idx - 1][2]
        ty = pts[idx + 1][3] - pts[idx - 1][3]
        mag = (tx * tx + ty * ty) ** 0.5 or 1.0
        tx, ty = tx / mag, ty / mag
        nx, ny = -ty, tx
        # Broadest leaflets sit around the lower-mid frond and taper sharply to the tip.
        span = max(0.0, (t - start_t * 0.7) / (1.0 - start_t * 0.7))
        envelope = sin(span * pi) ** 0.82
        length = max(1.1, max_leaflet * envelope)
        steps = max(2, round(length * 2.4))
        for side in (-1, 1):
            # Angle leaflets strongly forward (chevron) to avoid flat horizontal bars.
            vx = side * nx + forward_sweep * tx
            vy = side * ny + forward_sweep * ty
            vmag = (vx * vx + vy * vy) ** 0.5 or 1.0
            vx, vy = vx / vmag, vy / vmag
            # Slight sub-pixel stagger on opposite sides breaks rigid grid alignment.
            stagger = 0.25 if (side == 1 and pair_idx % 2 == 0) else 0.0
            sx = px + tx * stagger
            sy = py + ty * stagger
            for s in range(1, steps + 1):
                frac = s / steps
                lx = sx + vx * length * frac
                ly = sy + vy * length * frac
                sun = 8 if vy < 0.15 else -5
                tone = (
                    layer_shade
                    + round(-2 + 24 * frac + 6 * t)
                    + sun
                    + rng.randint(-5, 5)
                )
                paint_pixel(rows, round(lx), round(ly), shift(color, tone))


def draw_leaf_blade(rows, x0, y0, dx, dy, width, color, rng, *, shade=0, arch_scale=0.16):
    """Draw a pointed botanical leaf sprouting from (x0, y0) by offset (dx, dy)."""
    length = max((dx * dx + dy * dy) ** 0.5, 1.0)
    steps = max(3, round(length * 2.5))
    nx, ny = -dy / length, dx / length
    for s in range(steps + 1):
        t = s / steps
        # Keep the 8-digit pi literal here: full math.pi flips exact .5 tip
        # rounding and the 5/6 width boundary in flower_daisy, altering five
        # flowers and shifting flower_daisy's RNG stream.
        belly = sin(t * 3.14159265)
        arch = -arch_scale * length * belly
        px = x0 + dx * t
        py = y0 + dy * t + arch
        half_w = width * 0.5 * belly
        offsets = range(-round(half_w), round(half_w) + 1)
        for off in offsets:
            lx = round(px + nx * off)
            ly = round(py + ny * off)
            tip_lit = round(-10 + 22 * t)
            edge_lit = 6 if off < 0 else (-6 if off > 0 else 0)
            paint_pixel(rows, lx, ly, shift(color, shade + tip_lit + edge_lit + rng.randint(-4, 4)))


def grass_short(name, rng):
    """Draw a low meadow grass tuft reaching roughly rows 20 to 31."""
    rows = blank_canvas()
    # Eight arching blades clustered tightly at the roots with staggered tips.
    blades = [
        # Back shaded blades
        (10.0, 23, -3.2, 2.0, -30, -0.8),
        (16.2, 21, 2.2, 2.1, -28, 0.8),
        (21.2, 23, 3.0, 1.9, -28, 0.8),
        # Front sunlit blades
        (8.2, 25, -3.2, 1.8, 6, -1.0),
        (12.8, 20, -2.6, 2.1, 16, -1.0),
        (18.0, 20, 3.0, 2.1, 20, 1.2),
        (22.6, 24, 3.0, 1.8, 10, 1.0),
        (15.0, 23, -0.8, 2.0, 24, -0.4),
    ]
    draw_tuft(
        rows, blades, rng, SIZE - 1, (20, 26), (0.3, 0.35),
        base_shade=-18, tip_shade=20, curve_exp=1.8,
    )
    return rows


def grass_medium(name, rng):
    """Draw a medium meadow grass clump reaching roughly rows 12 to 31."""
    rows = blank_canvas()
    blades = [
        # Back layer
        (10.5, 14, -4.4, 2.2, -32, -1.4),
        (16.0, 13, 3.0, 2.3, -30, 1.2),
        (21.2, 15, 4.4, 2.2, -32, 1.4),
        # Mid layer
        (8.0, 18, -4.2, 1.9, -6, -1.4),
        (14.0, 12, -3.2, 2.3, 2, -1.4),
        (23.5, 18, 3.8, 1.9, -4, 1.4),
        # Front sunlit layer
        (11.6, 17, -4.6, 2.0, 16, -1.6),
        (18.4, 12, 4.0, 2.3, 22, 1.6),
        (15.4, 20, -1.4, 1.9, 20, -0.8),
    ]
    # Keep the hero blade pinned near row 12 so the clump fills the medium height band.
    draw_tuft(
        rows, blades, rng, SIZE - 1, (12, 23), (0.3, 0.4), pinned=4,
        base_shade=-20, tip_shade=22, curve_exp=1.9,
    )
    return rows


def grass_tall(name, rng):
    """Draw a full-height swaying meadow grass clump spanning rows 1 to 31."""
    rows = blank_canvas()
    blades = [
        # Back layer
        (10.0, 5, -5.6, 2.4, -34, -2.0),
        (15.8, 2, 4.2, 2.5, -32, 1.8),
        (21.5, 5, 5.4, 2.4, -34, 2.0),
        (13.2, 12, -4.2, 2.1, -24, -1.4),
        # Mid layer
        (7.2, 13, -3.8, 2.0, -8, -1.6),
        (12.5, 2, -4.6, 2.5, 0, -2.2),
        (19.2, 3, 5.0, 2.5, 2, 2.2),
        (24.5, 13, 3.6, 2.0, -6, 1.6),
        # Front sunlit layer
        (10.8, 14, -5.0, 2.1, 18, -2.0),
        (16.2, 6, -3.2, 2.4, 24, -2.0),
        (20.2, 15, 4.6, 2.1, 20, 2.0),
        (15.0, 19, 2.2, 2.0, 16, 1.0),
    ]
    draw_tuft(
        rows, blades, rng, SIZE - 1, (1, 23), (0.3, 0.45),
        base_shade=-22, tip_shade=22, curve_exp=2.0,
    )
    return rows


def _grass_double_canvas(rng):
    """Render a seamless 32x64 double-tall grass clump shared by lower and upper."""
    rows = blank_canvas(SIZE * 2)
    bottom = SIZE * 2 - 1
    # Full-height blades cross y=32->31 seamlessly; slightly slimmer bases preserve
    # visible stem separation inside the dense lower clump while tapering cleanly above.
    tall_blades = [
        # Back layer
        (9.2, 11, -5.2, 2.3, -36, -2.2),
        (14.0, 6, -3.2, 2.4, -32, -2.4),
        (17.8, 5, 3.6, 2.4, -34, 2.4),
        (22.6, 13, 5.0, 2.3, -36, 2.2),
        # Mid layer
        (11.4, 8, -5.0, 2.3, -8, -2.6),
        (16.0, 4, 2.0, 2.4, -2, 2.8),
        (20.4, 9, 4.8, 2.3, -6, 2.5),
        # Front sunlit layer
        (12.8, 16, -5.6, 2.2, 20, -2.6),
        (15.2, 10, -2.4, 2.3, 24, -2.4),
        (18.8, 14, 5.2, 2.2, 22, 2.6),
    ]
    # Asymmetric lower shoots fill out the bottom block naturally without wing-like symmetry.
    lower_blades = [
        (6.4, 35, -3.6, 2.1, -28, -1.6),
        (24.6, 42, 3.2, 2.1, -28, 1.4),
        (8.6, 44, -4.4, 2.0, 18, -1.8),
        (23.0, 37, 4.0, 2.1, 16, 1.6),
        (16.4, 41, 2.6, 2.0, 22, 1.2),
        (13.2, 47, -3.0, 1.9, 14, -1.2),
    ]
    draw_tuft(
        rows, tall_blades, rng, bottom, (4, None), (0.25, 0.35),
        base_shade=-10, tip_shade=12, curve_exp=2.1,
    )
    draw_tuft(
        rows, lower_blades, rng, bottom, (34, None), (0.25, 0.35),
        base_shade=-12, tip_shade=18, curve_exp=1.9,
    )
    return rows


def fern(name, rng):
    """Draw a full-height woodland fern with five distinct arched pinnate fronds."""
    rows = blank_canvas()
    # Five well-separated fronds keep crisp transparent notches between leaflets
    # instead of muddying into overlapping horizontal bars.
    fronds = [
        # Back tall left and upper-right fronds
        ((15.0, 31), (11.5, 11), (4.5, 6), 3.6, -32, 3.1, 0.16),
        ((16.0, 31), (20.5, 12), (27.5, 7), 3.6, -30, 3.1, 0.16),
        # Lower sweeping side fronds arching outward near the ground
        ((14.8, 31), (9.0, 21), (2.0, 21), 3.0, -4, 2.8, 0.14),
        ((16.2, 31), (22.5, 21), (29.5, 20), 3.0, -4, 2.8, 0.14),
        # Prominent bright foreground central-arching hero frond
        ((15.5, 31), (13.5, 10), (20.5, 2), 4.0, 24, 3.2, 0.18),
    ]
    for p0, p1, p2, max_len, layer, step, start_t in fronds:
        draw_frond(
            rows, p0, p1, p2, max_len, PLANT_TINT_BASE, rng,
            layer_shade=layer, leaflet_step=step, start_t=start_t, forward_sweep=0.85,
        )
    return rows


def _fern_large_canvas(rng):
    """Render a seamless 32x64 grand woodland fern shared by lower and upper."""
    rows = blank_canvas(SIZE * 2)
    # Asymmetric fountain of arched fronds flows smoothly from the basal crown across
    # the seam without pinching in the lower half or mirroring mechanically.
    fronds = [
        # Lower broad sweeping fronds framing the bottom block
        ((14.8, 63), (9.0, 42), (2.0, 44), 3.8, -28, 3.1, 0.16),
        ((16.2, 63), (22.5, 38), (29.5, 40), 3.8, -26, 3.1, 0.16),
        # Tall back fronds crossing y=32->31 and arching outward near the top
        ((15.0, 63), (12.0, 24), (5.0, 7), 4.4, -34, 3.4, 0.18),
        ((16.0, 63), (19.5, 20), (26.5, 4), 4.4, -32, 3.4, 0.18),
        # Mid weeping fountain fronds curving gracefully outward in upper
        ((14.8, 63), (10.2, 27), (2.0, 20), 4.2, -6, 3.2, 0.18),
        ((16.2, 63), (21.5, 30), (29.5, 24), 4.0, -4, 3.2, 0.18),
        # Bright foreground lower fronds filling the base and balancing luminance
        ((15.0, 63), (9.5, 50), (4.0, 54), 3.1, 20, 2.8, 0.16),
        ((16.0, 63), (22.0, 49), (27.5, 52), 3.1, 22, 2.8, 0.16),
        # Hero sunlit central-arching frond soaring across the seam to row 4
        ((15.5, 63), (13.8, 22), (20.2, 4), 4.6, 26, 3.4, 0.20),
    ]
    for p0, p1, p2, max_len, layer, step, start_t in fronds:
        draw_frond(
            rows, p0, p1, p2, max_len, PLANT_TINT_BASE, rng,
            layer_shade=layer, leaflet_step=step, start_t=start_t, forward_sweep=0.88,
        )
    return rows


def flower_dandelion(name, rng):
    """Draw a meadow dandelion clump with toothed rosette leaves and yellow disc heads."""
    rows = blank_canvas()
    stem_green = (74, 122, 48)
    leaf_green = (62, 110, 42)
    # Jagged dandelion rosette leaves spread low near the turf inside cols 8..23.
    rosette = [
        (15.5, 31, -6.5, -4.0, 1.6, -14),
        (15.5, 31, 6.5, -3.8, 1.6, -12),
        (15.0, 30, -5.5, -7.2, 1.5, 6),
        (16.0, 30, 5.2, -6.5, 1.5, 8),
    ]
    for x0, y0, dx, dy, width, shade in rosette:
        draw_leaf_blade(rows, x0, y0, dx, dy, width, leaf_green, rng, shade=shade, arch_scale=0.1)
    # Toothed leaf barbs attached directly to the rosette edges.
    for lx, ly, shade in (
        (11, 26, 12), (10, 28, -4), (20, 26, 14), (21, 28, -2),
        (13, 25, 16), (18, 25, 14),
    ):
        paint_pixel(rows, lx, ly, shift(leaf_green, shade + rng.randint(-5, 5)))

    # Gently curving hollow dandelion stems.
    draw_curve_stem(rows, 16.4, 31, 20.0, 20.5, 2.2, stem_green, rng, width=1, shade=-6)
    draw_curve_stem(rows, 15.0, 31, 14.0, 15.5, -2.2, stem_green, rng, width=1, shade=6)

    def paint_head(cx, cy, rx, ry):
        """Stamp a sunny golden dandelion disc with a small green calyx."""
        for dx in (-1, 0, 1):
            paint_pixel(rows, cx + dx, cy + ry, shift(stem_green, -8 + rng.randint(-4, 4)))
        for dy in range(-ry, ry + 1):
            for dx in range(-rx, rx + 1):
                dist = (dx / rx) ** 2 + (dy / ry) ** 2
                if dist > 1.15 + rng.uniform(-0.14, 0.14):
                    continue
                if dist < 0.20:
                    color = (224, 168, 22)
                elif dy < 0:
                    color = (255, 234, 78) if dist > 0.30 else (250, 214, 44)
                elif dy > 0 and dist > 0.60:
                    color = (220, 164, 22)
                else:
                    color = (250, 212, 38)
                paint_pixel(rows, cx + dx, cy + dy, shift(color, rng.randint(-6, 6)))

    paint_head(20, 19, 2, 2)
    paint_head(14, 14, 3, 3)
    return rows


def flower_poppy(name, rng):
    """Draw a wild field poppy with four scarlet petals, dark centre and a side bud."""
    rows = blank_canvas()
    stem_green = (66, 114, 46)
    # Slender curving main stalk and a delicate side stalk with an unopened bud.
    draw_curve_stem(rows, 15.8, 31, 20.6, 19.5, 2.4, stem_green, rng, width=1, shade=-8)
    draw_curve_stem(rows, 15.2, 31, 14.8, 15.0, -1.8, stem_green, rng, width=1, shade=6)
    # Finely cut narrow poppy foliage hugging the lower stem.
    draw_leaf_blade(rows, 14.8, 30, -5.2, -4.5, 1.4, stem_green, rng, shade=-8)
    draw_leaf_blade(rows, 16.0, 29, 5.2, -5.0, 1.4, stem_green, rng, shade=4)
    draw_leaf_blade(rows, 14.4, 25, -4.4, -3.5, 1.2, stem_green, rng, shade=10)
    draw_leaf_blade(rows, 15.5, 23, 3.2, -3.0, 1.1, stem_green, rng, shade=8)

    # Small drooping unopened side bud showing a hint of scarlet.
    stamp(
        rows, 19, 18, (" gg ", "ggrr", " gr "),
        {"g": stem_green, "r": (204, 36, 30)},
        rng, {"g": (-6, 8), "r": (-8, 8)},
    )

    # Sculpted four-petal poppy with rounded upper/lower/side petals, crimson folds
    # and a crisp dark centre dusted with golden-olive stamens.
    poppy_palette = {
        "H": (244, 78, 48),
        "R": (208, 34, 28),
        "D": (140, 16, 22),
        "K": (30, 22, 28),
        "S": (166, 144, 58),
    }
    head = [
        "  HHRH  ",
        " HHRRRH ",
        "  DRRD  ",
        "HRDSKDRH",
        "RRDKKDRR",
        " DRDRRD ",
        "  RRRD  ",
    ]
    stamp(rows, 11, 8, head, poppy_palette, rng, 5)
    paint_pixel(rows, 14, 15, shift(stem_green, -4))
    paint_pixel(rows, 15, 15, shift(stem_green, 6))
    return rows


def flower_cornflower(name, rng):
    """Draw a meadow cornflower with ragged cobalt-blue fringed heads and slender leaves."""
    rows = blank_canvas()
    # Silvery-sage slender stems and narrow lance leaves make the cobalt blue pop.
    stem_green = (78, 120, 72)
    draw_curve_stem(rows, 15.6, 31, 11.2, 19.5, -1.8, stem_green, rng, width=1, shade=-6)
    draw_curve_stem(rows, 16.0, 31, 16.8, 15.2, 1.6, stem_green, rng, width=1, shade=6)
    # Slender narrow lance-shaped leaves angled steeply up along the stems.
    draw_leaf_blade(rows, 15.4, 30, -4.8, -7.8, 1.1, stem_green, rng, shade=-8, arch_scale=0.1)
    draw_leaf_blade(rows, 16.4, 29, 5.2, -8.5, 1.1, stem_green, rng, shade=6, arch_scale=0.1)
    draw_leaf_blade(rows, 16.4, 23, 4.4, -5.8, 1.0, stem_green, rng, shade=12, arch_scale=0.1)
    draw_leaf_blade(rows, 14.5, 25, -4.2, -4.8, 1.0, stem_green, rng, shade=8, arch_scale=0.1)

    blue_palette = {
        "L": (120, 164, 252),
        "B": (58, 102, 224),
        "D": (34, 56, 162),
        "C": (168, 184, 250),
        "g": (82, 114, 64),
        "d": (56, 84, 46),
    }
    main_head = [
        " L  L  L ",
        "  LBBLB  ",
        "L BBDDB L",
        " BBDCDDB ",
        "L BBDDB L",
        "  DBBBD  ",
        "   gdg   ",
    ]
    stamp(rows, 12, 8, main_head, blue_palette, rng, 6)
    side_head = [
        " L  L ",
        " LBBL ",
        "LBDCBL",
        " DBBD ",
        "  gd  ",
    ]
    stamp(rows, 8, 15, side_head, blue_palette, rng, 6)
    return rows


def flower_daisy(name, rng):
    """Draw an oxeye daisy clump with crisp white radiating petals and golden centres."""
    rows = blank_canvas()
    stem_green = (68, 118, 48)
    # Neat spoon-shaped meadow leaves framing the lower stems.
    draw_leaf_blade(rows, 15.0, 31, -5.8, -4.8, 2.0, stem_green, rng, shade=-10)
    draw_leaf_blade(rows, 16.2, 31, 5.8, -4.5, 2.0, stem_green, rng, shade=-6)
    draw_leaf_blade(rows, 14.6, 27, -4.2, -5.2, 1.7, stem_green, rng, shade=8)
    draw_leaf_blade(rows, 16.4, 26, 4.4, -5.2, 1.7, stem_green, rng, shade=10)

    # Gently curved primary stem and lower companion stem.
    draw_curve_stem(rows, 14.6, 31, 11.4, 20.5, -1.8, stem_green, rng, width=1, shade=-6)
    draw_curve_stem(rows, 16.0, 31, 16.6, 16.2, 2.0, stem_green, rng, width=1, shade=6)

    daisy_palette = {
        "W": (252, 252, 248),
        "w": (232, 236, 232),
        "s": (194, 202, 208),
        "Y": (250, 210, 44),
        "y": (212, 154, 20),
    }
    # Eight bright white petals with subtle inner cool shading around a golden disc.
    main_head = [
        "   W W   ",
        " W WwW W ",
        "  wsYsw  ",
        "WWwYYYwWW",
        "  wsysw  ",
        " W WwW W ",
        "   W W   ",
    ]
    stamp(rows, 12, 9, main_head, daisy_palette, rng, 3)
    side_head = [
        " W W ",
        "WwYwW",
        " wsw ",
        " W W ",
    ]
    stamp(rows, 9, 17, side_head, daisy_palette, rng, 3)
    return rows


def flower_heather(name, rng):
    """Draw a low shrubby moorland heather with tiny purple bells along distinct spikes."""
    rows = blank_canvas()
    wood = (92, 66, 48)
    foliage = (60, 96, 50)
    bell_light = (218, 154, 234)
    bell_mid = (166, 86, 186)
    bell_dark = (112, 46, 134)

    # Five splayed dwarf-shrub spikes with staggered tips so individual spikes read clearly.
    spikes = [
        (14.0, 31, 8.8, 19, -1.8),
        (17.2, 31, 22.5, 19, 1.8),
        (14.8, 31, 12.2, 14, -1.4),
        (16.4, 31, 19.2, 15, 1.4),
        (15.6, 31, 15.8, 13, 0.2),
    ]
    # Slender woody twigs tucked right at the shrub crown (y=29..31).
    for x0, _, x1, _, _ in spikes:
        tx = round(x0)
        paint_pixel(rows, tx, 31, shift(wood, rng.randint(-8, 8)))
        paint_pixel(rows, tx, 30, shift(wood, rng.randint(-8, 8)))
    for x0, y0, x1, y1, bend in spikes:
        draw_curve_stem(rows, x0, y0 - 1, x1, y1, bend, foliage, rng, width=1, shade=-6)

    # Dense fine evergreen foliage cushion around the lower half of the shrub.
    for x0, dx, dy, shade in (
        (13.5, -5.0, -3.0, -12),
        (17.5, 5.0, -3.0, -10),
        (14.0, -4.5, -5.5, 4),
        (17.0, 4.5, -5.5, 6),
        (15.0, -2.5, -6.5, 10),
        (16.0, 2.5, -6.5, 8),
    ):
        draw_leaf_blade(rows, x0, 30, dx, dy, 1.6, foliage, rng, shade=shade, arch_scale=0.1)

    # Dot delicate alternating purple bells along the upper portion of each spike,
    # keeping small breathing gaps near the tips so the spike silhouette reads clearly.
    for s_idx, (x0, y0, x1, y1, bend) in enumerate(spikes):
        p0, p1 = (x0, y0), (x1, y1)
        ctrl = (0.5 * (x0 + x1) + bend, 0.5 * (y0 + y1))
        for step in range(4, 11):
            px, py = bezier(p0, ctrl, p1, step / 10.5)
            ix, iy = round(px), round(py)
            side = -1 if (step + s_idx) % 2 == 0 else 1
            if step < 9:
                paint_pixel(rows, ix + side, iy, shift(bell_mid, rng.randint(-9, 9)))
                paint_pixel(rows, ix + side, iy + 1, shift(bell_dark, rng.randint(-8, 8)))
                if step % 2 == 0:
                    paint_pixel(rows, ix, iy, shift(bell_light, rng.randint(-8, 8)))
            else:
                # Tapered rosy-lilac terminal bud at the spike tip.
                paint_pixel(rows, ix, iy, shift(bell_light, rng.randint(-6, 10)))
    return rows


def _flower_lupine_canvas(rng):
    """Render a seamless 32x64 blue-violet lupine shared by lower and upper."""
    rows = blank_canvas(SIZE * 2)
    stem_green = (68, 118, 50)
    leaf_green = (60, 110, 44)

    # Stout central stalk and a gracefully splayed companion side stalk.
    draw_curve_stem(rows, 16.8, 63, 22.8, 22, 2.2, stem_green, rng, width=1, shade=-6)
    draw_curve_stem(rows, 14.8, 63, 14.0, 5, -0.8, stem_green, rng, width=2, shade=4)

    # Crisp star-like palmate lupine leaves with distinct slender finger leaflets.
    palmate_hubs = [
        (10.5, 57, -14, ((-6.0, -1.5), (-5.5, -5.0), (-2.0, -6.5), (1.5, -5.0), (-3.5, 2.5))),
        (20.5, 56, -10, ((6.0, -1.5), (5.2, -5.2), (1.8, -6.5), (-1.5, -4.8), (4.0, 2.5))),
        (11.8, 49, 10, ((-6.5, -2.5), (-4.5, -6.5), (-0.8, -6.8), (2.5, -4.5))),
        (19.2, 48, 12, ((6.5, -2.5), (4.5, -6.2), (1.0, -6.5), (-2.0, -4.5))),
        (15.2, 57, 18, ((-5.2, -3.2), (-2.2, -6.8), (2.2, -6.8), (5.2, -3.2))),
    ]
    for hx, hy, shade, rays in palmate_hubs:
        draw_curve_stem(rows, 15.5, 63, hx, hy, 0.0, stem_green, rng, width=1, shade=shade - 6)
        for dx, dy in rays:
            draw_leaf_blade(rows, hx, hy, dx, dy, 1.25, leaf_green, rng, shade=shade, arch_scale=0.1)

    def paint_spike(cx_bottom, cx_top, y_bottom, y_top, max_radius):
        """Build a tapering conical spire of spiralled blue-violet lupine blossoms."""
        span = max(1, y_bottom - y_top)
        # First lay down the dark-violet core of the raceme, narrowing to a 1px bud tip.
        for y in range(y_bottom, y_top - 1, -1):
            t = (y_bottom - y) / span
            sx = cx_bottom + (cx_top - cx_bottom) * t
            if y <= y_top + 2:
                # Pointed unopened terminal tip at the top of the spire.
                col = (94, 118, 124) if y == y_top else (88, 72, 168)
                paint_pixel(rows, round(sx), y, shift(col, rng.randint(-6, 6)))
                continue
            core_r = max(0.3, (max_radius * 0.72) * ((1.0 - 0.88 * t) ** 0.88))
            for x in range(round(sx - core_r), round(sx + core_r) + 1):
                if t > 0.84:
                    col = (90, 114, 128) if (x + y) % 2 == 0 else (80, 60, 162)
                else:
                    col = (76, 54, 168)
                paint_pixel(rows, x, y, shift(col, rng.randint(-8, 8)))

        # Overlay staggered individual pea-blossoms spiraling organically up the spire.
        floret_idx = 0
        for y in range(y_bottom, y_top + 3, -2):
            t = (y_bottom - y) / span
            sx = cx_bottom + (cx_top - cx_bottom) * t
            radius = max(0.65, max_radius * ((1.0 - 0.86 * t) ** 0.84))
            floret_idx += 1
            offsets = (-radius, 0.0, radius) if floret_idx % 2 == 0 else (-radius * 0.62, radius * 0.62)
            for off in offsets:
                bx = round(sx + off)
                if t > 0.82:
                    paint_pixel(rows, bx, y, shift((96, 76, 186), rng.randint(-8, 8)))
                    continue
                lit = (170, 154, 248) if off <= 0 else (130, 106, 232)
                body = (114, 88, 222)
                shadow = (66, 46, 156)
                paint_pixel(rows, bx, y - 1, shift(lit, rng.randint(-8, 8)))
                paint_pixel(rows, bx, y, shift(body, rng.randint(-8, 8)))
                paint_pixel(rows, bx, y + 1, shift(shadow, rng.randint(-8, 8)))
                # Subtle organic lavender-white wing highlights on scattered sunlit blossoms.
                if off <= radius * 0.2 and rng.random() < 0.42:
                    paint_pixel(rows, bx, y - 1, shift((204, 200, 246), rng.randint(-6, 6)))

    paint_spike(21.6, 22.8, 42, 20, 2.5)
    paint_spike(15.0, 14.0, 44, 4, 4.1)
    return rows


# Plank base colours and groove darkening for every wood species beyond oak.
PLANK_STYLES = {
    "planks_birch": ((226, 215, 184), 52),
    "planks_pine": ((204, 156, 108), 58),
    "planks_spruce": ((108, 74, 48), 44),
    "planks_acacia": ((188, 94, 48), 56),
    "planks_jungle": ((166, 110, 88), 54),
    "planks_willow": ((156, 148, 128), 52),
    "planks_mangrove": ((122, 48, 46), 44),
}

# Heartwood, growth-ring and bark base tones for the five new biome woods.
BIOME_WOODS = {
    "spruce": ((122, 84, 56), (84, 54, 34), (64, 46, 36)),
    "acacia": ((196, 104, 58), (146, 66, 36), (106, 98, 88)),
    "jungle": ((178, 122, 94), (130, 82, 58), (98, 82, 58)),
    "willow": ((166, 156, 134), (122, 112, 94), (84, 80, 72)),
    "mangrove": ((134, 58, 52), (88, 36, 34), (82, 52, 46)),
}


def blend_rgb(a, b, t):
    """Linearly interpolate between two RGB triples by fraction t in [0, 1]."""
    inv = 1.0 - t
    return tuple(round(a[i] * inv + b[i] * t) for i in range(3))


def paint_wrap(rows, x, y, color):
    """Write an opaque pixel with toroidal wrapping so full-block tiles repeat seamlessly."""
    rows[y % SIZE][x % SIZE] = (*color, OPAQUE)


def paint_wrap_y(rows, x, y, color):
    """Write an opaque pixel wrapping vertically so hanging chains tile top-to-bottom."""
    if 0 <= x < SIZE:
        rows[y % SIZE][x] = (*color, OPAQUE)


def periodic_field(rng, octaves=((8, 1.0), (4, 0.55), (2, 0.25))):
    """Build a smoothly wrapping 32x32 noise field normalized approximately to [-1, 1]."""
    field = [[0.0] * SIZE for _ in range(SIZE)]
    total_weight = sum(weight for _, weight in octaves) or 1.0
    for step, weight in octaves:
        n = SIZE // step
        grid = [[rng.uniform(-1.0, 1.0) for _ in range(n)] for _ in range(n)]
        for y in range(SIZE):
            j, dy = divmod(y, step)
            top, bottom = grid[j], grid[(j + 1) % n]
            for x in range(SIZE):
                i, dx = divmod(x, step)
                k = (i + 1) % n
                a = top[i] * (step - dx) + top[k] * dx
                b = bottom[i] * (step - dx) + bottom[k] * dx
                field[y][x] += weight * (a * (step - dy) + b * dy) / (step * step)
    for y in range(SIZE):
        for x in range(SIZE):
            field[y][x] /= total_weight
    return field


def draw_segment(rows, x0, y0, x1, y1, color, rng, *, jitter=5):
    """Rasterize one clipped botanical stroke between two endpoints."""
    steps = max(abs(round(x1 - x0)), abs(round(y1 - y0)), 1) * 2
    for step in range(steps + 1):
        t = step / steps
        ix = round(x0 + (x1 - x0) * t)
        iy = round(y0 + (y1 - y0) * t)
        # Every stroke is one pixel wide. Preserve one shade draw per sample.
        shaded = shift(color, rng.randint(-jitter, jitter) if jitter else 0)
        paint_pixel(rows, ix, iy, shaded)


def wood_planks(name, rng):
    """Draw four staggered horizontal boards matching the oak planks layout."""
    base, seam_drop = PLANK_STYLES[name]
    patches = [[rng.randint(-12, 12) for _ in range(16)] for _ in range(16)]
    # Subtle tonal bias per board segment keeps adjacent planks distinct.
    board_bias = [[rng.randint(-6, 6) for _ in range(2)] for _ in range(4)]
    rows = []
    for y in range(SIZE):
        board = y // 8
        row = []
        for x in range(SIZE):
            seg = ((x + 16 * board) // 16) % 2
            shade = (
                rng.randint(-8, 8)
                + patches[y // 2][x // 2]
                + board_bias[board][seg]
            )
            if y % 8 == 0 or (x + 16 * board) % SIZE == 0:
                shade -= seam_drop
            elif y % 8 == 1:
                shade += 22
            else:
                # Stretched horizontal wood fibers run along each plank.
                shade += patches[y // 2][x // 8]
            row.append((*shift(base, shade), OPAQUE))
        rows.append(row)
    return rows


def biome_log_side(name, rng):
    """Generate species-distinct tileable bark for the five new biome woods."""
    species = name.removeprefix("log_").removesuffix("_side")
    _, _, bark = BIOME_WOODS[species]
    rows = grained(bark, rng, patch=7, grain=7)

    if species == "spruce":
        # Dark boreal spruce bark has vertical plated ridges and warm inner flecks.
        ridge_pattern = (0, 12, 6, -22, -10, 10, 14, -18)
        for x in range(SIZE):
            delta = ridge_pattern[x % len(ridge_pattern)]
            for y in range(SIZE):
                rows[y][x] = (*shift(rows[y][x][:3], delta), OPAQUE)
        # Break ridges into overlapping bark scales with short horizontal cracks.
        for col in range(0, SIZE, 4):
            y = rng.randrange(SIZE)
            for _ in range(4):
                y = (y + rng.randint(6, 10)) % SIZE
                for dx in range(3):
                    px = (col + dx) % SIZE
                    rows[y][px] = (*shift(rows[y][px][:3], -20), OPAQUE)
        flecks(rows, rng, (96, 62, 42), 36, spread=8)
        return rows

    if species == "acacia":
        # Weathered ash-grey bark broken into rough plates with irregular fissures.
        ridge_pattern = (8, 14, -4, -22, 6, 12, -10, -18, 10, 4, -24, -6, 14, 8, -16, 2)
        for x in range(SIZE):
            delta = ridge_pattern[x % len(ridge_pattern)]
            for y in range(SIZE):
                rows[y][x] = (*shift(rows[y][x][:3], delta), OPAQUE)
        # Staggered vertical bark cracks reveal warm dry terracotta inner bark.
        for base_x, phase, span_y in ((3, 0.2, 22), (11, 2.1, 18), (19, 4.0, 24), (27, 5.2, 20)):
            y_start = rng.randrange(SIZE)
            for step in range(span_y):
                y = (y_start + step) % SIZE
                wobble = round(0.9 * sin(tau * y / SIZE + phase))
                fx = (base_x + wobble) % SIZE
                rows[y][fx] = (*shift((54, 46, 42), rng.randint(-6, 6)), OPAQUE)
                if step % 4 == 1:
                    rows[y][(fx + 1) % SIZE] = (
                        *shift((128, 76, 48), rng.randint(-8, 8)),
                        OPAQUE,
                    )
                rows[y][(fx - 1) % SIZE] = (*shift(rows[y][(fx - 1) % SIZE][:3], 14), OPAQUE)
        # Short horizontal bark breaks split the grey plates naturally.
        for _ in range(16):
            bx, by = rng.randrange(SIZE), rng.randrange(SIZE)
            for dx in range(rng.randint(2, 4)):
                px = (bx + dx) % SIZE
                rows[by][px] = (*shift(rows[by][px][:3], -16), OPAQUE)
        return rows

    if species == "jungle":
        # Fibrous olive-brown tropical bark with horizontal lenticel bands and moss flecks.
        pattern = (6, -12, 10, 4, -16, 8, -8, 12)
        for x in range(SIZE):
            delta = pattern[x % len(pattern)]
            for y in range(SIZE):
                rows[y][x] = (*shift(rows[y][x][:3], delta), OPAQUE)
        for y in range(SIZE):
            if rng.random() < 0.24:
                start = rng.randrange(SIZE)
                for step in range(rng.randint(3, 7)):
                    px = (start + step) % SIZE
                    rows[y][px] = (*shift(rows[y][px][:3], -18), OPAQUE)
        # Sparse muted mossy patches cling to damp rainforest trunks.
        for _ in range(7):
            mx, my = rng.randrange(SIZE), rng.randrange(SIZE)
            for dy in (0, 1):
                for dx in range(rng.randint(2, 4)):
                    paint_wrap(
                        rows, mx + dx, my + dy,
                        shift((78, 96, 52), rng.randint(-10, 10)),
                    )
        return rows

    if species == "willow":
        # Gnarled wetland willow bark with smoothly braided vertical ridges.
        for y in range(SIZE):
            t = tau * y / SIZE
            for x in range(SIZE):
                wave_a = sin(tau * x / 8.0 + 1.1 * sin(t))
                wave_b = sin(tau * x / 10.6667 - 0.9 * sin(t + 1.2))
                ridge = round(18 * wave_a + 10 * wave_b)
                rows[y][x] = (*shift(rows[y][x][:3], ridge), OPAQUE)
        return rows

    # Mangrove: dark stringy reddish-brown coastal bark with tight vertical striations.
    pattern = (-22, 8, 16, -10, -24, 12, 6, -14)
    for x in range(SIZE):
        delta = pattern[x % len(pattern)]
        for y in range(SIZE):
            rows[y][x] = (*shift(rows[y][x][:3], delta), OPAQUE)
    # Fine warm-crimson bark streaks along sunlit ridges.
    for _ in range(14):
        sx = rng.randrange(SIZE)
        sy = rng.randrange(SIZE)
        for step in range(rng.randint(4, 10)):
            paint_wrap(rows, sx, sy + step, shift((112, 60, 52), rng.randint(-8, 8)))
    return rows


def stratified_points(rng, grid_n):
    """Return jittered wrap-around centres across a grid_n x grid_n lattice in random order."""
    cell = SIZE / grid_n
    pts = [
        ((gx + rng.uniform(0.15, 0.85)) * cell, (gy + rng.uniform(0.15, 0.85)) * cell)
        for gy in range(grid_n)
        for gx in range(grid_n)
    ]
    rng.shuffle(pts)
    return pts


def leaves_spruce(name, rng):
    """Layer dense chevron needle sprays with crisp cutout gaps for boreal spruce crowns."""
    rows = blank_canvas()
    base = (104, 134, 118)
    # Stratified boughs across three depth layers avoid bare holes when tiled.
    layers = [(-38, 4), (-10, 4), (22, 4)]
    for layer_shade, grid_n in layers:
        for cx, cy in stratified_points(rng, grid_n):
            # Bias needles gently outward and downward like drooping boreal spruce boughs.
            angle = rng.uniform(0, tau)
            dx, dy = cos(angle), sin(angle)
            nx, ny = -dy, dx
            length = rng.uniform(5.2, 6.8)
            steps = round(length * 2)
            for s in range(steps + 1):
                t = s / max(1, steps)
                px, py = cx + dx * length * t, cy + dy * length * t
                paint_wrap(
                    rows, round(px), round(py),
                    shift(base, layer_shade - 24 + rng.randint(-5, 5)),
                )
            # Crisp serrated needles fan forward along both sides of each woody shoot.
            for step in range(1, 6):
                frac = step / 5.5
                bx, by = cx + dx * length * frac, cy + dy * length * frac
                nlen = 2.9 * (1.12 - 0.42 * frac)
                for side in (-1, 1):
                    vx = side * nx * 0.76 + dx * 0.65
                    vy = side * ny * 0.76 + dy * 0.65
                    for ns in (1, 2, 3):
                        nf = ns / 3.0
                        lx = round(bx + vx * nlen * nf)
                        ly = round(by + vy * nlen * nf)
                        tip_lit = 26 if ns == 3 else (6 if ns == 2 else -6)
                        paint_wrap(
                            rows, lx, ly,
                            shift(base, layer_shade + tip_lit + rng.randint(-5, 5)),
                        )
    return rows


def leaves_acacia(name, rng):
    """Scatter airy rounded compound-leaf clusters across a savanna acacia canopy."""
    rows = blank_canvas()
    base = (128, 152, 92)
    # Three stratified passes of dainty rounded clusters yield a lacy ~35% cutout canopy.
    cluster_masks = (
        (
            " lll ",
            "llmml",
            "lmmdm",
            " ddd ",
        ),
        (
            "  ll ",
            " lmml",
            "lmmdd",
            " ddd ",
        ),
    )
    layers = [(-36, 4), (-6, 5), (24, 4)]
    for layer_shade, grid_n in layers:
        for cx, cy in stratified_points(rng, grid_n):
            ox, oy = round(cx) - 2, round(cy) - 2
            flip_x = rng.choice((-1, 1))
            mask = rng.choice(cluster_masks)
            # Slender dark twig peeking beneath each rounded compound cluster.
            paint_wrap(rows, ox + 2 * flip_x, oy + 4, shift(base, layer_shade - 36))
            paint_wrap(rows, ox + 3 * flip_x, oy + 4, shift(base, layer_shade - 32))
            for dy, line in enumerate(mask):
                for dx, key in enumerate(line):
                    if key == " ":
                        continue
                    if (dy in (0, 3) or dx in (0, 4)) and rng.random() < 0.16:
                        continue
                    tone = 24 if key == "l" else (-24 if key == "d" else 2)
                    paint_wrap(
                        rows, ox + dx * flip_x, oy + dy,
                        shift(base, layer_shade + tone + rng.randint(-6, 6)),
                    )
    return rows


def leaves_jungle(name, rng):
    """Layer large broad tropical leaves with highlighted midribs and canopy holes."""
    rows = blank_canvas()
    base = (96, 146, 86)
    # Stratified broad pointed leaves eliminate repeating diagonal gaps across tiles.
    layers = [(-38, 3), (-10, 3), (20, 3)]
    for layer_shade, grid_n in layers:
        for cx, cy in stratified_points(rng, grid_n):
            angle = rng.uniform(0, tau)
            ca, sa = cos(angle), sin(angle)
            half_len = rng.uniform(4.2, 5.2)
            half_wid = rng.uniform(2.2, 2.9)
            steps_u = round(half_len * 4)
            steps_v = round(half_wid * 4)
            for iu in range(-steps_u, steps_u + 1):
                u = iu / max(1, steps_u)
                env = max(0.0, 1.0 - u * u) ** 0.72
                for iv in range(-steps_v, steps_v + 1):
                    v = iv / max(1, steps_v)
                    if abs(v) > env:
                        continue
                    lu = u * half_len
                    lv = v * half_wid
                    px = round(cx + lu * ca - lv * sa)
                    py = round(cy + lu * sa + lv * ca)
                    # Crisp bright midrib vein and darkened leaf border separate overlapping blades.
                    if abs(v) < 0.17 and abs(u) < 0.85:
                        tone = 30
                    elif abs(v) > env - 0.25:
                        tone = -28
                    else:
                        tone = round(14 * u - 10 * v)
                    paint_wrap(
                        rows, px, py,
                        shift(base, layer_shade + tone + rng.randint(-5, 5)),
                    )
    return rows


def leaves_willow(name, rng):
    """Draw cascading vertical strands of long narrow drooping willow leaves."""
    rows = blank_canvas()
    base = (122, 150, 96)
    # Ten periodic strands (including one straddling x=31->0) tile smoothly horizontally and vertically.
    strands = [
        (3.5, 0.3, -36),
        (11.0, 2.1, -34),
        (19.5, 4.0, -36),
        (27.5, 5.4, -32),
        (7.2, 1.2, -2),
        (15.2, 3.1, 2),
        (23.6, 4.8, -2),
        (31.2, 1.6, -4),
        (12.8, 2.6, 26),
        (21.4, 5.1, 24),
    ]
    for base_x, phase, layer_shade in strands:
        for y in range(SIZE):
            sx = base_x + 1.1 * sin(tau * y / SIZE + phase)
            paint_wrap(
                rows, round(sx), y,
                shift(base, layer_shade - 24 + rng.randint(-5, 5)),
            )
        side = 1 if rng.random() < 0.5 else -1
        for y0 in range(0, SIZE, 4):
            side = -side
            ay = y0 + rng.randint(0, 1)
            ax = base_x + 1.1 * sin(tau * ay / SIZE + phase)
            dx = side * rng.uniform(1.8, 2.7)
            dy = rng.uniform(4.4, 5.8)
            for s in range(9):
                t = s / 8.0
                lx = ax + dx * (t ** 0.72)
                ly = ay + dy * t
                tone = round(26 * (1.0 - t) - 12 * t)
                paint_wrap(
                    rows, round(lx), round(ly),
                    shift(base, layer_shade + tone + rng.randint(-5, 5)),
                )
                if 0.2 <= t <= 0.62:
                    paint_wrap(
                        rows, round(lx + side * 0.7), round(ly),
                        shift(base, layer_shade + tone - 14 + rng.randint(-4, 4)),
                    )
    return rows


def leaves_mangrove(name, rng):
    """Scatter tidy clusters of small glossy oval leaves for coastal mangrove crowns."""
    rows = blank_canvas()
    base = (92, 138, 86)
    # Three stratified passes of glossy oval leaves produce balanced ~32% cutout holes.
    layers = [(-36, 4), (-8, 4), (22, 4)]
    for layer_shade, grid_n in layers:
        for cx, cy in stratified_points(rng, grid_n):
            angle = rng.uniform(0, tau)
            ca, sa = cos(angle), sin(angle)
            rx, ry = rng.uniform(2.7, 3.4), rng.uniform(1.8, 2.3)
            steps_u, steps_v = 10, 8
            for iu in range(-steps_u, steps_u + 1):
                u = iu / steps_u
                for iv in range(-steps_v, steps_v + 1):
                    v = iv / steps_v
                    d2 = u * u + v * v
                    if d2 > 1.0:
                        continue
                    px = round(cx + u * rx * ca - v * ry * sa)
                    py = round(cy + u * rx * sa + v * ry * ca)
                    # Glossy upper-left specular highlight gives mangrove foliage a waxy sheen.
                    if (u + 0.28) ** 2 + (v + 0.25) ** 2 < 0.22:
                        tone = 36
                    elif d2 > 0.68:
                        tone = -26
                    else:
                        tone = round(-8 * u - 8 * v)
                    paint_wrap(
                        rows, px, py,
                        shift(base, layer_shade + tone + rng.randint(-5, 5)),
                    )
    return rows


def soil_tundra_top(name, rng):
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


def soil_tundra_side(name, rng):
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
            rows[y][x] = (*shift(rows[y][x][:3], -24), OPAQUE)
    return rows


def podzol_top(name, rng):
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


def podzol_side(name, rng):
    """Draw reddish-brown forest soil with a subtle leached horizon under needle litter."""
    rows = grained((94, 60, 40), rng, patch=10, grain=9)
    # Real podzol has a faint ashy leached band just beneath the dark humus cap.
    for x in range(SIZE):
        band_center = 12.0 + 1.4 * sin(tau * x / SIZE)
        for y in range(7, 19):
            dist = abs(y - band_center)
            if dist < 3.6:
                weight = 0.28 * (1.0 - dist / 3.6)
                rows[y][x] = (*blend_rgb(rows[y][x][:3], (138, 126, 112), weight), OPAQUE)
    flecks(rows, rng, (66, 40, 26), 28, spread=6)
    fringe = [rng.randint(6, 10) for _ in range(SIZE)]
    litter = ((132, 78, 42), (108, 62, 34), (82, 48, 28), (150, 104, 62))
    for x in range(SIZE):
        for y in range(fringe[x]):
            col = litter[(x * 3 + y * 5) % len(litter)] if rng.random() < 0.65 else rng.choice(litter)
            rows[y][x] = (*shift(col, rng.randint(-10, 10)), OPAQUE)
        y = fringe[x]
        if y < SIZE:
            rows[y][x] = (*shift(rows[y][x][:3], -26), OPAQUE)
    return rows


def sand_red(name, rng):
    """Paint warm terracotta desert sand with soft tileable wind ripples."""
    rows = grained((198, 106, 62), rng, patch=7, grain=5)
    for y in range(SIZE):
        for x in range(SIZE):
            # Subtle diagonal wind ripples wrap seamlessly across all four tile borders.
            ripple = round(7.5 * sin(tau * (2 * y + x) / SIZE))
            rows[y][x] = (*shift(rows[y][x][:3], ripple), OPAQUE)
    flecks(rows, rng, (224, 140, 88), 38, spread=8)
    flecks(rows, rng, (154, 70, 40), 34, spread=7)
    return rows


def mud(name, rng):
    """Paint dark wet swamp mud with glossy damp depressions and subtle sheen."""
    rows = grained((68, 56, 48), rng, patch=8, grain=6)
    puddle = periodic_field(rng, ((8, 1.0), (4, 0.5), (2, 0.2)))
    for y in range(SIZE):
        for x in range(SIZE):
            val = puddle[y][x]
            if val < -0.18:
                # Deeper saturated depressions stay dark and glossy.
                rows[y][x] = (*shift(rows[y][x][:3], -16), OPAQUE)
            elif val > 0.24:
                # Raised moist silt ridges catch cool sky highlights.
                rows[y][x] = (*shift(rows[y][x][:3], 14), OPAQUE)
    # Sparse cool damp specular glints convey wetness without looking noisy.
    flecks(rows, rng, (108, 100, 92), 16, spread=6)
    flecks(rows, rng, (40, 32, 28), 32, spread=5)
    return rows


def peat(name, rng):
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


def shrub_dwarf(name, rng):
    """Draw a low gnarled twiggy tundra/bog shrub (tinted by the grass colormap)."""
    rows = blank_canvas()
    twig_dark = shift(PLANT_TINT_BASE, -56)
    twig_mid = shift(PLANT_TINT_BASE, -36)
    # Sturdy woody root crown anchoring five crooked spreading tundra branches.
    for x in range(14, 18):
        paint_pixel(rows, x, 31, shift(twig_dark, rng.randint(-6, 6)))
    for x in range(15, 17):
        paint_pixel(rows, x, 30, shift(twig_mid, rng.randint(-6, 6)))

    branches = [
        # Main spreading limbs and gnarled secondary forks.
        ((15, 30), (11, 26), (6, 22)),
        ((11, 26), (9, 22), (7, 18)),
        ((16, 30), (20, 26), (25, 21)),
        ((20, 26), (22, 22), (24, 18)),
        ((15, 29), (14, 24), (12, 17)),
        ((16, 29), (18, 24), (19, 16)),
        ((15, 27), (16, 22), (16, 16)),
    ]
    for p0, ctrl, p1 in branches:
        for step in range(28):
            px, py = bezier(p0, ctrl, p1, step / 27.0)
            col = twig_dark if step < 12 else twig_mid
            paint_pixel(rows, round(px), round(py), shift(col, rng.randint(-5, 5)))

    # Small clustered dwarf leaves cling along the upper twigs with bright highlights.
    leaf_clusters = [
        (6, 21, -8), (8, 18, 12), (10, 21, 6), (12, 16, 22), (14, 20, 14),
        (16, 15, 28), (19, 16, 24), (21, 20, 10), (24, 17, 16), (25, 21, -4),
        (11, 24, -14), (20, 24, -12), (15, 23, 18), (18, 19, 26), (13, 18, 20),
    ]
    for cx, cy, shade in leaf_clusters:
        for dy, dx, key in (
            (-1, 0, 22), (0, -1, 14), (0, 0, 10), (0, 1, 2), (1, 0, -16),
        ):
            if rng.random() < 0.85:
                paint_pixel(
                    rows, cx + dx, cy + dy,
                    shift(PLANT_TINT_BASE, shade + key + rng.randint(-6, 6)),
                )
    return rows


def cottongrass(name, rng):
    """Draw thin arctic sedge stems topped with fluffy white cotton tufts."""
    rows = blank_canvas()
    stem_green = (78, 114, 54)
    sedge_dark = (58, 92, 44)
    bract_brown = (102, 74, 48)
    # Compact basal rosette of narrow olive-green and bronze-tipped sedge blades.
    basal_blades = [
        (12.0, 22, -4.6, 1.5, -14, -1.2),
        (14.5, 20, -2.8, 1.6, 4, -0.8),
        (17.5, 20, 2.8, 1.6, 6, 0.8),
        (20.0, 23, 4.4, 1.5, -12, 1.2),
        (16.0, 23, -1.2, 1.5, 12, -0.4),
        (13.2, 25, -3.4, 1.4, 10, -0.8),
        (18.8, 25, 3.2, 1.4, 8, 0.8),
    ]
    for x0, y_tip, bend, width, layer, curl in basal_blades:
        draw_blade(
            rows, x0, SIZE - 1, y_tip, bend, width, sedge_dark, rng,
            layer_shade=layer, base_shade=-14, tip_shade=18, curve_exp=1.8, tip_curl=curl,
        )

    # Four slender gracefully curving rush stalks rising to staggered white cotton heads.
    stalks = [
        (14.2, 31, 9.2, 16.5, -2.6, 2),
        (15.2, 31, 13.8, 10.5, -1.5, 3),
        (16.6, 31, 19.0, 12.2, 1.8, 3),
        (17.8, 31, 22.8, 17.5, 2.4, 2),
    ]
    for x0, y0, x1, y1, bend, _ in stalks:
        draw_curve_stem(rows, x0, y0, x1, y1, bend, stem_green, rng, width=1, shade=4)

    cotton_palette = {
        "W": (252, 252, 248),
        "w": (232, 234, 228),
        "s": (194, 198, 194),
        "b": bract_brown,
        "d": (72, 50, 32),
    }
    large_tuft = [
        "  W W  ",
        " WWwWW ",
        "WwWWWwW",
        " wsWsw ",
        "  bdb  ",
    ]
    small_tuft = [
        " W W ",
        "WWwWW",
        "wswsw",
        " bdb ",
    ]
    for _, _, x1, y1, _, size in stalks:
        pattern = large_tuft if size == 3 else small_tuft
        ox = round(x1) - len(pattern[0]) // 2
        oy = round(y1) - len(pattern) + 1
        stamp(rows, ox, oy, pattern, cotton_palette, rng, 4)
    return rows


def lichen(name, rng):
    """Draw a very low pale crusty tundra lichen tuft (tinted by the grass colormap)."""
    rows = blank_canvas()
    # Irregular branching reindeer-lichen cushion hugging rows 22..31 with dark crevices.
    tufts = [
        # Low base crusty mat lobes spanning asymmetrically across cols 5..26.
        (7.5, 29, 2.8, 1.8, -28),
        (12.2, 28, 3.6, 2.4, -18),
        (17.4, 28, 3.8, 2.6, -16),
        (23.2, 29, 3.0, 2.0, -24),
        (10.0, 27, 2.6, 2.0, 6),
        (15.2, 26, 3.0, 2.3, 18),
        (20.6, 27, 2.7, 2.1, 10),
    ]
    for cx, cy, rx, ry, layer in tufts:
        for y in range(22, SIZE):
            for x in range(4, 28):
                dist = ((x - cx) / rx) ** 2 + ((y - cy) / ry) ** 2
                if dist > 1.0 + rng.uniform(-0.22, 0.16):
                    continue
                vert = round(34 * max(0.0, (31 - y) / 9.0) - 24)
                paint_pixel(
                    rows, x, y,
                    shift(PLANT_TINT_BASE, layer + vert + rng.randint(-7, 7)),
                )
    # Branched coral-like lichen prongs rise irregularly out of the crusty cushion.
    prongs = [
        (7, 29, 6, 26), (9, 28, 9, 24), (11, 27, 10, 23), (12, 26, 13, 22),
        (15, 26, 15, 21), (16, 26, 17, 22), (18, 27, 19, 23), (21, 27, 22, 24),
        (24, 29, 25, 26),
    ]
    for x0, y0, x1, y1 in prongs:
        draw_segment(rows, x0, y0, x1, y1, shift(PLANT_TINT_BASE, 16), rng, jitter=6)
        paint_pixel(rows, x1, y1, shift(PLANT_TINT_BASE, 52 + rng.randint(-5, 5)))
        # Tiny forked side tip gives the reindeer-lichen silhouette its crusty antler look.
        if (x1 + y1) % 2 == 0:
            paint_pixel(rows, x1 + 1, y1 + 1, shift(PLANT_TINT_BASE, 36 + rng.randint(-5, 5)))
        paint_pixel(rows, x0, min(SIZE - 1, y0 + 1), shift(PLANT_TINT_BASE, -36))
    return rows


def bunchgrass(name, rng):
    """Draw a tight dense steppe tussock radiating stiff fine spiky blades."""
    rows = blank_canvas()
    # Compact root crown (cols 11..20) fanning sharply outward into a stiff dome.
    blades = [
        # Deep shadowed back spray
        (13.0, 12, -7.0, 1.5, -36, -1.0),
        (15.0, 10, -4.0, 1.6, -34, -0.8),
        (17.2, 10, 4.2, 1.6, -34, 0.8),
        (19.2, 12, 7.2, 1.5, -36, 1.0),
        # Dense mid fountain
        (11.8, 17, -7.8, 1.4, -14, -1.2),
        (13.6, 13, -5.8, 1.5, -10, -1.0),
        (15.6, 11, -1.8, 1.6, -6, -0.6),
        (16.8, 11, 2.0, 1.6, -6, 0.6),
        (18.6, 13, 6.0, 1.5, -10, 1.0),
        (20.4, 17, 7.6, 1.4, -14, 1.2),
        # Bright sunlit foreground spikes
        (12.4, 21, -6.8, 1.4, 14, -1.0),
        (14.2, 15, -4.4, 1.5, 20, -0.8),
        (15.8, 14, -0.6, 1.5, 26, -0.2),
        (17.4, 15, 4.2, 1.5, 22, 0.8),
        (19.6, 20, 6.6, 1.4, 16, 1.0),
        (16.2, 19, 1.6, 1.4, 24, 0.4),
    ]
    draw_tuft(
        rows, blades, rng, SIZE - 1, (10, 24), (0.2, 0.3),
        base_shade=-34, tip_shade=28, curve_exp=1.65,
    )
    return rows


def sagebrush(name, rng):
    """Draw a sprawling silvery grey-green steppe sagebrush on multi-stemmed gnarled wood."""
    rows = blank_canvas()
    wood_mid = (122, 108, 92)
    wood_dark = (82, 70, 58)
    sage_dark = (84, 106, 88)
    sage_mid = (126, 150, 130)
    sage_light = (168, 188, 168)
    sage_frost = (196, 210, 192)

    # Low sprawling multi-stemmed steppe base with twisted pale grey-brown woody limbs.
    stems = [
        ((15, 31), (11, 28), (6, 23)),
        ((16, 31), (20, 28), (25, 22)),
        ((14, 31), (11, 25), (9, 17)),
        ((17, 31), (20, 25), (22, 16)),
        ((15, 31), (15, 24), (15, 14)),
        ((12, 25), (8, 21), (5, 17)),
        ((19, 25), (23, 21), (26, 17)),
    ]
    for p0, ctrl, p1 in stems:
        for step in range(28):
            t = step / 27.0
            px, py = bezier(p0, ctrl, p1, t)
            col = wood_dark if t < 0.4 else wood_mid
            paint_pixel(rows, round(px), round(py), shift(col, rng.randint(-6, 6)))
            if t < 0.25:
                paint_pixel(rows, round(px) + 1, round(py), shift(wood_dark, rng.randint(-5, 5)))

    # Feathery silvery-sage shrub tufts clustered irregularly across the spreading branches.
    tufts = [
        # Deep shadowed interior foliage
        (6, 22, 2.6, -1), (10, 23, 2.8, -1), (15, 22, 3.0, -1),
        (21, 23, 2.8, -1), (25, 21, 2.6, -1), (12, 18, 2.8, -1), (19, 18, 2.8, -1),
        # Mid feathery sage clusters creating a wide ragged shrub silhouette
        (5, 19, 2.4, 0), (9, 17, 2.7, 0), (14, 16, 2.9, 0), (18, 15, 2.7, 0),
        (22, 16, 2.7, 0), (26, 18, 2.3, 0), (8, 22, 2.4, 0), (23, 22, 2.4, 0),
        (16, 19, 2.6, 0),
        # Sunlit frosted-silver sage tips with feathery notches
        (6, 17, 1.9, 1), (10, 14, 2.2, 1), (15, 13, 2.4, 1), (20, 14, 2.2, 1),
        (25, 16, 1.9, 1), (12, 19, 2.0, 1), (19, 19, 2.0, 1),
    ]
    for cx, cy, rad, tier in tufts:
        for dy in range(-round(rad) - 1, round(rad) + 2):
            for dx in range(-round(rad) - 1, round(rad) + 2):
                dist = (dx / rad) ** 2 + (dy / (rad * 0.85)) ** 2
                if dist > 1.0 + rng.uniform(-0.32, 0.14):
                    continue
                if tier < 0:
                    col = sage_dark if dy >= 0 else sage_mid
                elif tier == 0:
                    col = sage_light if dy < 0 else (sage_dark if dy > 1 else sage_mid)
                else:
                    col = sage_frost if dy <= 0 else sage_light
                paint_pixel(rows, cx + dx, cy + dy, shift(col, rng.randint(-7, 7)))
    return rows


def dead_bush(name, rng):
    """Draw a brittle, leafless desert dead bush of angular forked dry twigs."""
    rows = blank_canvas()
    wood_hi = (168, 132, 92)
    wood_mid = (120, 86, 54)
    wood_dark = (76, 52, 34)

    def twig(x0, y0, x1, y1, *, thick=False):
        """Draw a jagged dry desert branch with a sunlit upper edge and dark underside."""
        steps = max(abs(x1 - x0), abs(y1 - y0), 1) * 2
        for s in range(steps + 1):
            t = s / steps
            ix = round(x0 + (x1 - x0) * t)
            iy = round(y0 + (y1 - y0) * t)
            col = wood_hi if t > 0.65 else wood_mid
            paint_pixel(rows, ix, iy, shift(col, rng.randint(-7, 7)))
            if thick:
                paint_pixel(rows, ix + 1, iy, shift(wood_dark, rng.randint(-6, 6)))
            elif s % 3 == 0:
                paint_pixel(rows, ix, iy + 1, shift(wood_dark, rng.randint(-5, 5)))

    # Crooked root stem splitting into asymmetric angular branches and sharp snapped tips.
    twig(15, 31, 15, 25, thick=True)
    # Left main limb + secondary forks
    twig(15, 26, 10, 21)
    twig(10, 21, 5, 17)
    twig(5, 17, 4, 12)
    twig(5, 17, 2, 15)
    twig(10, 21, 10, 14)
    twig(10, 14, 7, 9)
    twig(10, 14, 12, 10)
    # Central crooked spine + dry upper forks
    twig(15, 25, 16, 18)
    twig(16, 18, 14, 12)
    twig(14, 12, 12, 7)
    twig(14, 12, 17, 8)
    twig(16, 18, 19, 13)
    twig(19, 13, 19, 8)
    twig(19, 13, 22, 11)
    # Right main limb + low thorny spurs
    twig(16, 26, 21, 22)
    twig(21, 22, 26, 18)
    twig(26, 18, 28, 13)
    twig(26, 18, 29, 17)
    twig(21, 22, 23, 15)
    twig(23, 15, 25, 10)
    twig(14, 28, 9, 25)
    twig(17, 28, 22, 26)
    return rows


def _grass_savanna_canvas(rng):
    """Render a seamless 32x64 tall savanna grass clump with slender swaying seed plumes."""
    rows = blank_canvas(SIZE * 2)
    bottom = SIZE * 2 - 1
    # Graceful tall blades cross the y=32->31 seam and arch broadly outward.
    tall_blades = [
        (9.5, 20, -6.2, 2.0, -34, -2.2),
        (13.5, 14, -4.4, 2.1, -30, -2.0),
        (18.0, 15, 4.6, 2.1, -30, 2.0),
        (22.2, 22, 6.0, 2.0, -34, 2.2),
        (11.6, 18, -5.4, 2.0, -4, -2.2),
        (16.0, 13, 2.4, 2.1, 4, 2.0),
        (20.0, 19, 5.2, 2.0, -2, 2.2),
        (14.6, 22, -3.2, 1.9, 22, -1.8),
        (17.6, 23, 3.6, 1.9, 20, 1.8),
    ]
    lower_blades = [
        (7.2, 38, -4.4, 1.9, -24, -1.6),
        (24.5, 40, 4.2, 1.9, -24, 1.6),
        (9.6, 44, -4.8, 1.8, 16, -1.6),
        (22.2, 42, 4.6, 1.8, 18, 1.6),
        (15.6, 42, -1.6, 1.8, 22, -0.8),
    ]
    draw_tuft(
        rows, tall_blades, rng, bottom, (12, None), (0.25, 0.35),
        base_shade=-14, tip_shade=16, curve_exp=2.0,
    )
    draw_tuft(
        rows, lower_blades, rng, bottom, (36, None), (0.25, 0.35),
        base_shade=-16, tip_shade=18, curve_exp=1.85,
    )

    # Slender elevated savanna culms crowned by delicate drooping feathered seed spikes.
    culms = [
        (12.2, 63, 7.2, 12, -2.8, -1, 6, -8),
        (15.0, 63, 13.0, 4, -1.8, -1, 8, 18),
        (17.2, 63, 20.2, 6, 2.2, 1, 8, 22),
        (19.8, 63, 25.0, 14, 2.6, 1, 6, 4),
    ]
    for x0, y0, x1, y1, bend, droop_dir, plume_len, layer in culms:
        draw_curve_stem(rows, x0, y0, x1, y1, bend, PLANT_TINT_BASE, rng, width=1, shade=layer - 14)
        # Fine wispy spikelets fan along the top of each swaying culm.
        for s in range(plume_len):
            frac = s / max(1, plume_len - 1)
            px = x1 + droop_dir * (frac * 2.2)
            py = y1 + s * 1.15
            paint_pixel(
                rows, round(px), round(py),
                shift(PLANT_TINT_BASE, layer + 30 + rng.randint(-6, 6)),
            )
            if s % 2 == 0:
                paint_pixel(
                    rows, round(px + droop_dir), round(py - 1),
                    shift(PLANT_TINT_BASE, layer + 38 + rng.randint(-5, 5)),
                )
            if s > 0 and s < plume_len - 1:
                paint_pixel(
                    rows, round(px - droop_dir), round(py + 1),
                    shift(PLANT_TINT_BASE, layer + 14 + rng.randint(-5, 5)),
                )
    return rows


def vine(name, rng):
    """Draw hanging rainforest vine strands that wrap vertically for seamless chains."""
    rows = blank_canvas()
    # Three sinuous stems with periodic horizontal sway connect cleanly across y=31->0.
    strands = [
        (8.4, 0.4, 1.6, -24, (0, 5, 11, 16, 21, 27)),
        (23.0, 2.6, 1.5, -22, (2, 8, 14, 19, 25, 30)),
        (15.6, 4.4, 1.9, 10, (1, 6, 12, 17, 23, 28)),
    ]
    leaf_shapes = (
        (
            (1, 0, 28), (2, 0, 22),
            (1, 1, 14), (2, 1, 8), (3, 1, 20),
            (2, 2, -6), (3, 2, -2), (4, 2, 6),
            (3, 3, -18),
        ),
        (
            (1, 0, 24), (2, 0, 18),
            (1, 1, 10), (2, 1, 14), (3, 1, 6),
            (2, 2, -12), (3, 2, -6),
        ),
    )
    for base_x, phase, amp, layer, stops in strands:
        for y in range(SIZE):
            sx = base_x + amp * sin(tau * y / SIZE + phase)
            paint_wrap_y(
                rows, round(sx), y,
                shift(PLANT_TINT_BASE, layer - 26 + rng.randint(-5, 5)),
            )
        side = 1
        for idx, ay in enumerate(stops):
            side = -side
            ax = base_x + amp * sin(tau * ay / SIZE + phase)
            shape = leaf_shapes[idx % len(leaf_shapes)]
            for dx, dy, tone in shape:
                paint_wrap_y(
                    rows, round(ax + side * dx), ay + dy,
                    shift(PLANT_TINT_BASE, layer + tone + rng.randint(-5, 5)),
                )
            if idx % 3 == 0:
                for tdx, tdy in ((1, 1), (2, 2), (1, 3)):
                    paint_wrap_y(
                        rows, round(ax - side * tdx), ay + tdy,
                        shift(PLANT_TINT_BASE, layer - 8 + rng.randint(-4, 4)),
                    )
    return rows


def flower_orchid(name, rng):
    """Draw a rainforest orchid with glossy broad leaves and pink-purple blossoms."""
    rows = blank_canvas()
    leaf_green = (44, 108, 48)
    stem_green = (62, 118, 52)
    # Glossy strap-shaped tropical leaves arch gracefully out from the base.
    leaves_spec = [
        (14.8, 31, -9.0, -5.0, 2.8, -16),
        (16.6, 31, 8.8, -4.8, 2.8, -14),
        (14.4, 30, -6.8, -9.8, 2.6, 12),
        (17.0, 30, 6.8, -9.0, 2.5, 14),
    ]
    for x0, y0, dx, dy, width, shade in leaves_spec:
        draw_leaf_blade(rows, x0, y0, dx, dy, width, leaf_green, rng, shade=shade, arch_scale=0.22)

    # Graceful arching flower spike rises and curves gently across the upper tile.
    draw_curve_stem(rows, 15.4, 30, 10.6, 8.5, 4.4, stem_green, rng, width=1, shade=4)
    # Short floral pedicels link each cascading orchid blossom onto the arching raceme.
    draw_segment(rows, 15.8, 20, 19.6, 18.5, stem_green, rng, jitter=4)
    draw_segment(rows, 14.8, 13, 17.8, 11.5, stem_green, rng, jitter=4)
    draw_segment(rows, 12.6, 9, 9.6, 8.5, stem_green, rng, jitter=4)

    orchid_palette = {
        "H": (252, 192, 236),
        "P": (226, 116, 198),
        "M": (176, 58, 156),
        "D": (118, 24, 110),
        "Y": (254, 218, 72),
    }
    hero_bloom = [
        "   HP   ",
        "H HPMH H",
        "PHPMDMPH",
        "  MDYDM ",
        "  HDDDH ",
        "   MDM  ",
    ]
    mid_bloom = [
        "  HP  ",
        "HPMMPH",
        " PDYP ",
        " HDDH ",
        "  DM  ",
    ]
    upper_bloom = [
        "  HP ",
        "HPMMH",
        " MDY ",
        "  DD ",
    ]
    top_bud = [
        " HP ",
        "PMDM",
        " MD ",
    ]
    stamp(rows, 16, 15, hero_bloom, orchid_palette, rng, 5)
    stamp(rows, 10, 10, mid_bloom, orchid_palette, rng, 5)
    stamp(rows, 16, 6, upper_bloom, orchid_palette, rng, 5)
    stamp(rows, 7, 5, top_bud, orchid_palette, rng, 5)
    return rows


def _reed_canvas(rng):
    """Render a seamless 32x64 marsh reed clump topped with feathery nodding plumes."""
    rows = blank_canvas(SIZE * 2)
    # Five slender upright jointed reed stalks cross y=32->31 cleanly.
    stalks = [
        (10.0, 63, 7.6, 20, -1.6, -24, -1),
        (13.2, 63, 12.0, 14, -1.0, -8, -1),
        (16.2, 63, 16.8, 11, 0.8, 18, 1),
        (19.2, 63, 21.2, 16, 1.4, 8, 1),
        (22.2, 63, 24.8, 22, 1.8, -18, 1),
    ]
    # Long narrow clasping ribbon leaves sweep outward along the lower and mid stalks.
    ribbon_leaves = [
        (11.0, 56, -7.5, -12.0, 1.7, -22),
        (21.0, 55, 7.5, -11.5, 1.7, -20),
        (13.0, 48, -8.5, -14.0, 1.7, -4),
        (19.0, 47, 8.2, -13.5, 1.7, -2),
        (14.8, 39, -7.5, -11.0, 1.6, 16),
        (17.6, 38, 7.5, -10.5, 1.6, 18),
        (12.2, 62, -6.0, -9.5, 1.8, 10),
        (20.2, 62, 6.2, -9.0, 1.8, 12),
    ]
    for x0, y0, dx, dy, width, shade in ribbon_leaves:
        draw_leaf_blade(rows, x0, y0, dx, dy, width, PLANT_TINT_BASE, rng, shade=shade, arch_scale=0.18)

    for x0, y0, x1, y1, bend, layer, lean in stalks:
        draw_curve_stem(rows, x0, y0, x1, y1, bend, PLANT_TINT_BASE, rng, width=1, shade=layer - 12)
        p0, p1 = (x0, y0), (x1, y1)
        ctrl = (0.5 * (x0 + x1) + bend, 0.5 * (y0 + y1))
        for frac in (0.24, 0.48, 0.72):
            nx, ny = bezier(p0, ctrl, p1, frac)
            paint_pixel(rows, round(nx), round(ny), shift(PLANT_TINT_BASE, layer - 34))

        # Elongated nodding feathery panicle rising smoothly above each stalk tip.
        plume_h = 10 if y1 <= 16 else 8
        p_base = (x1, y1)
        p_ctrl = (x1 + lean * 1.4, y1 - plume_h * 0.55)
        p_tip = (x1 + lean * 3.8, y1 - plume_h + 1.2)
        for s in range(plume_h * 2 + 1):
            frac = s / (plume_h * 2.0)
            cx, cy = bezier(p_base, p_ctrl, p_tip, frac)
            paint_pixel(rows, round(cx), round(cy), shift(PLANT_TINT_BASE, layer - 8 + round(18 * frac)))
            # Wispy upward-swept panicle bristles widest in the lower half, tapering to a single plume tip.
            if s % 2 == 0 and frac < 0.92:
                bristle_len = max(1, round(3.4 * ((1.0 - frac) ** 0.75) * (0.5 + 0.5 * sin(frac * pi))))
                for side in (-1, 1):
                    # Sweep bristles gracefully upward and with the wind lean.
                    vx = side * 0.72 + lean * 0.45
                    vy = -0.68
                    for step in range(1, bristle_len + 1):
                        fx = round(cx + vx * step)
                        fy = round(cy + vy * step)
                        tone = layer + 14 + step * 9 + round(10 * frac) + rng.randint(-5, 5)
                        paint_pixel(rows, fx, fy, shift(PLANT_TINT_BASE, tone))
    return rows


def _cattail_canvas(rng):
    """Render a seamless 32x64 marsh cattail clump with velvety brown sausage heads."""
    rows = blank_canvas(SIZE * 2)
    bottom = SIZE * 2 - 1
    leaf_green = (58, 112, 48)
    stem_green = (68, 122, 52)
    # Tall stiff sword-like marsh blades sweep cleanly across y=32->31 into the upper block.
    swords = [
        # Back shaded blades
        (10.0, 26, -5.8, 2.2, -26, -1.2),
        (14.0, 18, -3.6, 2.3, -24, -1.0),
        (18.0, 20, 3.8, 2.3, -24, 1.0),
        (22.0, 28, 5.6, 2.2, -26, 1.2),
        # Mid blades
        (8.0, 36, -4.6, 2.0, -6, -1.0),
        (12.6, 24, -4.2, 2.2, 2, -1.2),
        (19.6, 25, 4.4, 2.2, 4, 1.2),
        (24.0, 38, 4.4, 2.0, -6, 1.0),
        # Sunlit foreground sword blades
        (11.4, 34, -4.6, 2.0, 18, -1.0),
        (16.0, 28, -1.4, 2.1, 22, -0.5),
        (20.6, 35, 4.4, 2.0, 16, 1.0),
    ]
    for x0, y_tip, bend, width, layer, curl in swords:
        draw_blade(
            rows, x0, bottom, y_tip, bend, width, leaf_green, rng,
            layer_shade=layer, base_shade=-18, tip_shade=20, curve_exp=1.85, tip_curl=curl,
        )

    # Three straight sturdy stalks carry iconic dark-brown cylindrical cattail heads.
    heads = [
        (11.2, 12, 20),
        (16.0, 6, 15),
        (21.0, 15, 23),
    ]
    head_hi = (138, 80, 46)
    head_mid = (90, 48, 28)
    head_dark = (52, 26, 16)
    spike_tan = (176, 152, 98)

    for cx, y_top, y_bot in heads:
        ix = round(cx)
        # Straight marsh reed stem running all the way down to the root crown.
        draw_curve_stem(rows, cx, bottom, cx, y_bot, 0.3, stem_green, rng, width=1, shade=6)
        # Dry slender pollen spike protruding above the velvety brown sausage head.
        for sy in range(y_top - 4, y_top):
            paint_pixel(rows, ix, sy, shift(spike_tan, rng.randint(-8, 8)))
        # Velvety cylindrical sausage head with rounded top and bottom caps.
        for y in range(y_top, y_bot + 1):
            is_cap = y in (y_top, y_bot)
            offsets = (-1, 0, 1) if is_cap else (-1, 0, 1, 2)
            for off in offsets:
                if off == -1:
                    col = head_hi
                elif off == 2 or (is_cap and off == 1):
                    col = head_dark
                else:
                    col = head_mid
                # Slight vertical velvet grain and dark cap shading.
                cap_drop = -14 if is_cap else 0
                paint_pixel(rows, ix + off, y, shift(col, cap_drop + rng.randint(-6, 6)))
    return rows


def cactus_side(name, rng):
    """Draw four fluted cactus ribs and pale spines aligned to the 1/16 inset side face."""
    # The visible face on box [1,0,1,15,16,15] spans x=2..29 (28px = 4 ribs x 7px).
    rib_profile = (
        (34, 78, 34),
        (52, 110, 48),
        (74, 140, 60),
        (96, 162, 74),
        (70, 134, 56),
        (48, 102, 44),
        (34, 78, 34),
    )
    rows = []
    for y in range(SIZE):
        row = []
        for x in range(SIZE):
            if 2 <= x < 30:
                u = (x - 2) % 7
                base = rib_profile[u]
            else:
                # Outer 2px border outside the inset box stays clean dark cactus rind.
                base = (42, 92, 40)
            # Gentle vertical waxy striation blends seamlessly when cacti stack.
            streak = round(4 * sin(tau * y / 16.0 + x))
            row.append((*shift(base, streak + rng.randint(-6, 6)), OPAQUE))
        rows.append(row)

    # Place staggered pale spine tufts along each rib crest (u == 3 -> x = 5, 12, 19, 26).
    areole = (44, 68, 36)
    spine_tip = (224, 218, 168)
    spine_base = (176, 174, 124)
    for rib_idx, rx in enumerate((5, 12, 19, 26)):
        y_offset = (rib_idx % 2) * 4
        for idx, base_y in enumerate(range(y_offset, SIZE, 8)):
            sy = (base_y + 2 + ((rib_idx + idx) % 2)) % SIZE
            paint_wrap_y(rows, rx, sy, shift(areole, rng.randint(-4, 4)))
            # Delicate asymmetric spine bristles read as sharp desert needles without looking boxy.
            paint_wrap_y(rows, rx - 1, sy - 1, shift(spine_tip, rng.randint(-8, 8)))
            paint_wrap_y(rows, rx + 1, sy, shift(spine_tip, rng.randint(-8, 8)))
            if (rib_idx + idx) % 2 == 0:
                paint_wrap_y(rows, rx + 1, sy - 1, shift(spine_base, rng.randint(-6, 6)))
            else:
                paint_wrap_y(rows, rx - 1, sy + 1, shift(spine_base, rng.randint(-6, 6)))
    return rows


def cactus_top(name, rng):
    """Draw a star-ribbed cactus crown aligned to the 1/16 inset top face."""
    # Match the side's 7px rib cadence along all four edges of [2..30) x [2..30).
    rib_profile = (
        (34, 78, 34),
        (52, 110, 48),
        (74, 140, 60),
        (96, 162, 74),
        (70, 134, 56),
        (48, 102, 44),
        (34, 78, 34),
    )
    rows = []
    for y in range(SIZE):
        row = []
        for x in range(SIZE):
            if not (2 <= x < 30 and 2 <= y < 30):
                row.append((*shift((42, 92, 40), rng.randint(-6, 6)), OPAQUE))
                continue
            dx, dy = x - 15.5, y - 15.5
            dist = hypot(dx, dy)
            edge_dist = min(x - 2, 29 - x, y - 2, 29 - y)
            if edge_dist < 3:
                # Outer rim aligns directly with the four vertical ribs on each side face.
                coord = (x - 2) if min(y - 2, 29 - y) <= min(x - 2, 29 - x) else (y - 2)
                base = rib_profile[coord % 7]
                tone = -10 if edge_dist == 0 else 4
            elif dist < 4.2:
                # Recessed woolly pale cream-green growing apex at the crown centre.
                base = (154, 178, 112) if dist > 2.2 else (196, 200, 148)
                tone = 0
            else:
                # Eight fluted ridges radiate cleanly from the apex to the rim ribs.
                angle = atan2(dy, dx)
                flute = cos(8.0 * angle)
                base = blend_rgb((46, 98, 42), (98, 164, 76), 0.5 + 0.5 * flute)
                tone = round(10 * (1.0 - dist / 14.0))
            row.append((*shift(base, tone + rng.randint(-6, 6)), OPAQUE))
        rows.append(row)

    # Small spine areoles dot the radiating crown ridges and apex rim.
    for ring_r in (5.0, 9.5):
        for k in range(8):
            angle = k * (tau / 8.0)
            px = round(15.5 + ring_r * cos(angle))
            py = round(15.5 + ring_r * sin(angle))
            paint_pixel(rows, px, py, shift((224, 220, 170), rng.randint(-6, 6)))
    return rows


def cactus_bottom(name, rng):
    """Draw the pale fibrous underside of a cactus inside a dark fluted rind."""
    rows = []
    for y in range(SIZE):
        row = []
        for x in range(SIZE):
            if not (2 <= x < 30 and 2 <= y < 30):
                row.append((*shift((42, 92, 40), rng.randint(-6, 6)), OPAQUE))
                continue
            edge_dist = min(x - 2, 29 - x, y - 2, 29 - y)
            dx, dy = x - 15.5, y - 15.5
            dist = hypot(dx, dy)
            if edge_dist < 3:
                # Outer dark green cactus skin matching the vertical side grooves.
                coord = (x - 2) if min(y - 2, 29 - y) <= min(x - 2, 29 - x) else (y - 2)
                groove = -14 if coord % 7 in (0, 6) else 8
                base = shift((56, 116, 50), groove)
            elif 5.2 <= dist <= 7.0:
                # Darker olive vascular ring inside the succulent cut flesh.
                base = (118, 144, 82)
            else:
                # Pale fibrous green-tan inner flesh with subtle radial grain.
                radial = round(8 * sin(12.0 * atan2(dy, dx)))
                base = shift((156, 178, 116), radial)
            row.append((*shift(base, rng.randint(-6, 6)), OPAQUE))
        rows.append(row)
    return rows


def lily_pad(name, rng):
    """Draw a top-view notched floating water-lily pad (tinted by the grass colormap)."""
    rows = blank_canvas()
    # Keep the pad strictly inside x,y in 2..29 so rows 30..31 stay transparent,
    # preventing disconnected rim strips on the 1/16-thick box's outer side quads.
    cx, cy = 15.5, 15.5
    notch_angle = 0.36
    vein_angles = [notch_angle + 0.52 + k * 0.76 for k in range(7)]

    for y in range(2, 30):
        for x in range(2, 30):
            dx, dy = x - cx, y - cy
            dist = hypot(dx, dy)
            angle = atan2(dy, dx)
            # Subtle organic rim undulation keeps the circular pad natural.
            max_r = 12.6 + 0.55 * sin(5.0 * angle + 0.7) + 0.35 * cos(3.0 * angle)
            if dist > max_r:
                continue
            # Signed angular distance to the V-shaped cleft with softly rounded mouth lobes.
            diff = (angle - notch_angle + pi) % tau - pi
            r_frac = dist / max_r
            notch_half = 0.07 + 0.25 * (r_frac ** 1.15)
            if dist > 1.4 and abs(diff) < notch_half:
                continue
            # Gently round the two outer corners where the cleft opens onto the rim.
            if r_frac > 0.86 and abs(diff) < notch_half + 0.12 * ((r_frac - 0.86) / 0.14):
                continue

            # Gentle directional sunlight plus darkened curled rim and cleft walls.
            sun = round(-9 * (dx / max_r) - 11 * (dy / max_r))
            rim = -26 if dist > max_r - 1.5 else (-10 if dist > max_r - 2.6 else 0)
            cleft_edge = -20 if (dist > 1.8 and abs(diff) < notch_half + 0.14) else 0

            # Bright radiating palmate veins fan outward from the central petiole hub.
            vein_lit = 0
            if 1.6 <= dist <= max_r - 2.0:
                for va in vein_angles:
                    vdiff = abs((angle - va + pi) % tau - pi)
                    if vdiff * dist < 0.62:
                        vein_lit = max(vein_lit, 24)
                    elif vdiff * dist < 1.35:
                        vein_lit = min(vein_lit, -6)

            # Central petiole dimple surrounded by a pale radiating hub.
            hub = -20 if dist < 1.3 else (22 if dist < 2.6 else 0)
            tone = sun + rim + cleft_edge + vein_lit + hub + rng.randint(-5, 5)
            paint_pixel(rows, x, y, shift(PLANT_TINT_BASE, tone))
    return rows


# Original 16-colour building palette from the coloured-blocks spec (section 2.1).
DYES = {
    "white": (230, 225, 214),
    "silver": (169, 167, 159),
    "gray": (95, 97, 99),
    "black": (38, 37, 42),
    "brown": (118, 80, 47),
    "red": (169, 58, 50),
    "orange": (214, 122, 44),
    "yellow": (224, 184, 63),
    "lime": (147, 180, 68),
    "green": (76, 115, 56),
    "cyan": (47, 133, 135),
    "sky": (114, 169, 207),
    "blue": (58, 78, 155),
    "purple": (117, 67, 150),
    "magenta": (180, 80, 143),
    "pink": (222, 152, 166),
}

# Unglazed warm kiln-fired terracotta distinct from orange, brown, and red.
PLAIN_TERRACOTTA = (169, 108, 84)
# Cool soda-lime glass rim tone so clear glass frames read apart from warm white.
CLEAR_GLASS_FRAME = (200, 224, 232)
# Minimum linear luminance for coloured glass filters so stacked panes stay legible.
GLASS_MIN_LUMINANCE = 0.21
# Interior glints on each cutout frame stay within the 12-pixel limit.
GLASS_HIGHLIGHTS = (
    (4, 8, 0.72),
    (5, 7, 0.80),
    (6, 6, 0.84),
    (7, 5, 0.80),
    (8, 4, 0.72),
    (5, 10, 0.68),
    (6, 9, 0.74),
    (24, 27, 0.66),
    (25, 26, 0.76),
    (26, 25, 0.66),
)


def _srgb_to_linear(channel):
    """Convert an 8-bit sRGB channel value (0..255) to linear light [0, 1]."""
    value = channel / 255.0
    if value <= 0.04045:
        return value / 12.92
    return ((value + 0.055) / 1.055) ** 2.4


def _linear_to_srgb(value):
    """Convert a linear light value in [0, 1] back to an 8-bit sRGB integer."""
    clamped = max(0.0, min(1.0, value))
    if clamped <= 0.0031308:
        encoded = 12.92 * clamped
    else:
        encoded = 1.055 * (clamped ** (1.0 / 2.4)) - 0.055
    return round(encoded * 255)


def _glass_filter_color(dye_name):
    """Derive an opaque multiplicative glass filter colour with linear luminance >= 0.21."""
    if dye_name is None:
        return (255, 255, 255)
    rgb = DYES[dye_name]
    # Affine sRGB lift maps dark dyes (black..white) evenly across the filter range
    # while keeping white distinct from pure-white clear glass.
    lifted = tuple(round(104 + channel * 0.555) for channel in rgb)
    mean = sum(lifted) / 3.0
    # Restore stained-glass chromaticity around the lifted mean so coloured panes stay vivid.
    vivid = tuple(max(60, min(252, round(mean + (channel - mean) * 1.65))) for channel in lifted)
    # Guarantee the linear luminance floor by blending toward white in linear light if needed.
    lin = tuple(_srgb_to_linear(channel) for channel in vivid)
    lum = 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]
    if lum < GLASS_MIN_LUMINANCE:
        factor = (GLASS_MIN_LUMINANCE - lum) / (1.0 - lum)
        vivid = tuple(_linear_to_srgb(c * (1.0 - factor) + factor) for c in lin)
    return vivid


def _glass_frame_color(dye_name):
    """Derive the outer bevelled rim base colour for clear or stained glass."""
    if dye_name is None:
        return CLEAR_GLASS_FRAME
    return blend_rgb(DYES[dye_name], (240, 244, 246), 0.14)


def terracotta(name, rng):
    """Generate matte, desaturated earthy terracotta with seamless fine clay grain."""
    if name == "terracotta":
        base = PLAIN_TERRACOTTA
    else:
        dye = DYES[name.removeprefix("terracotta_")]
        # Desaturate toward luminance and shift softly toward warm baked clay.
        lum = 0.299 * dye[0] + 0.587 * dye[1] + 0.114 * dye[2]
        desat = tuple(dye[i] * 0.72 + lum * 0.28 for i in range(3))
        clay = (148, 114, 92)
        base = tuple(round(desat[i] * 0.80 + clay[i] * 0.20) for i in range(3))

    # Low-amplitude periodic mottle plus faint horizontal kiln striations tile without blotches.
    mottle = periodic_field(rng, ((8, 0.50), (4, 0.75), (2, 0.55)))
    phase_a = rng.random() * tau
    phase_b = rng.random() * tau
    rows = []
    for y in range(SIZE):
        band = (
            1.1 * sin(tau * 3 * y / SIZE + phase_a)
            + 0.6 * sin(tau * 5 * y / SIZE + phase_b)
        )
        row = []
        for x in range(SIZE):
            shade = round(mottle[y][x] * 4.5 + band) + rng.randint(-4, 4)
            row.append((*shift(base, shade), OPAQUE))
        rows.append(row)

    # Subtle mineral grog specks reinforce the matte clay surface without repeating dots.
    for _ in range(28):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        rows[y][x] = (*shift(rows[y][x][:3], rng.randint(-7, -5)), OPAQUE)
    for _ in range(20):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        rows[y][x] = (*shift(rows[y][x][:3], rng.randint(5, 7)), OPAQUE)
    return rows


def plaster(name, rng):
    """Generate nearly flat, saturated lime plaster with faint tileable trowel sweeps."""
    base = DYES[name.removeprefix("plaster_")]
    # Keep tonal variation very gentle so large plaster walls stay calm and architectural.
    wash = periodic_field(rng, ((8, 0.55), (4, 0.65), (2, 0.35)))
    rows = []
    for y in range(SIZE):
        row = []
        for x in range(SIZE):
            shade = round(wash[y][x] * 3.0) + rng.randint(-2, 2)
            row.append((*shift(base, shade), OPAQUE))
        rows.append(row)

    # Distribute shallow curved trowel marks on a 4x4 stratified grid to avoid repeating clumps.
    for cx, cy in stratified_points(rng, 4):
        if rng.random() < 0.22:
            continue
        x0 = round(cx)
        y0 = round(cy)
        length = rng.randint(5, 8)
        curve = rng.choice((-1, 1))
        ridge_lift = rng.randint(4, 6)
        shadow_drop = -rng.randint(3, 5)
        for step in range(length):
            # Shallow one-pixel arch reads as a light plasterer's blade sweep.
            frac = step / max(1, length - 1)
            dy = round(curve * sin(frac * pi) * 0.9)
            px = (x0 + step) % SIZE
            py = (y0 + dy) % SIZE
            rows[py][px] = (*shift(rows[py][px][:3], ridge_lift), OPAQUE)
            sy = (py + 1) % SIZE
            rows[sy][px] = (*shift(rows[sy][px][:3], shadow_drop), OPAQUE)
    return rows


def cloth(name, rng):
    """Generate slightly brightened woven cloth with a visible seamless over-under weave."""
    dye = DYES[name.removeprefix("cloth_")]
    base = blend_rgb(dye, (255, 255, 255), 0.09)

    # 8-pixel weave repeat (4px threads) aligns evenly across 32px edges with zero seam.
    across_profile = (-4, 9, 4, -10)
    arch_profile = (-4, 4, 4, -4)
    # Per-thread dye variation runs full tile width/height so adjacent tiles match seamlessly.
    weft_tint = [rng.randint(-3, 3) for _ in range(SIZE // 4)]
    warp_tint = [rng.randint(-3, 3) for _ in range(SIZE // 4)]
    soft_fold = periodic_field(rng, ((8, 0.6), (4, 0.6)))

    rows = []
    for y in range(SIZE):
        by, v = divmod(y, 4)
        row = []
        for x in range(SIZE):
            bx, u = divmod(x, 4)
            if (bx + by) % 2 == 0:
                # Horizontal weft thread arches over the vertical warp.
                weave = across_profile[v] + arch_profile[u] + weft_tint[by] + 1
            else:
                # Vertical warp thread arches over the horizontal weft.
                weave = across_profile[u] + arch_profile[v] + warp_tint[bx] - 1
            fuzz = round(soft_fold[y][x] * 2.5) + rng.randint(-3, 3)
            row.append((*shift(base, weave + fuzz), OPAQUE))
        rows.append(row)
    return rows


def glass_filter(name, rng):
    """Generate a flat, fully opaque multiplicative glass colour filter tile."""
    dye_name = None if name == "glass" else name.removeprefix("glass_")
    color = _glass_filter_color(dye_name)
    pixel = (*color, OPAQUE)
    return [[pixel] * SIZE for _ in range(SIZE)]


def _glass_bevel(x, y, *, light, shadow, dark_corner, mixed_corner):
    """Shade one outer rim pixel with light from the upper left."""
    top_left = (x == 0) + (y == 0)
    bottom_right = (x == SIZE - 1) + (y == SIZE - 1)
    if top_left == 2:
        return 18
    if bottom_right == 2:
        return dark_corner
    if top_left and bottom_right:
        return mixed_corner
    return light if top_left else shadow


def glass_frame(name, rng):
    """Generate a binary-alpha cutout glass frame: outer 1px bevelled ring plus 10 glints."""
    dye_name = None if name == "glass_frame" else name.removeprefix("glass_frame_")
    rim = _glass_frame_color(dye_name)
    rows = blank_canvas()

    for y in range(SIZE):
        for x in range(SIZE):
            if x not in (0, SIZE - 1) and y not in (0, SIZE - 1):
                continue
            # Sample noise only along the rim to preserve the frame texture.
            bevel = _glass_bevel(
                x, y, light=12, shadow=-14, dark_corner=-18, mixed_corner=0
            )
            paint_pixel(rows, x, y, shift(rim, bevel + rng.randint(-3, 3)))

    # Stamp crisp diagonal specular glints (10 pixels, strictly within the 12-pixel limit).
    glint_target = (248, 253, 255) if dye_name is None else (255, 255, 255)
    for hx, hy, strength in GLASS_HIGHLIGHTS:
        paint_pixel(rows, hx, hy, blend_rgb(rim, glint_target, strength))
    return rows


TWO_BLOCK_BUILDERS = {
    "grass_double": _grass_double_canvas,
    "fern_large": _fern_large_canvas,
    "flower_lupine": _flower_lupine_canvas,
    "grass_savanna": _grass_savanna_canvas,
    "reed": _reed_canvas,
    "cattail": _cattail_canvas,
}


GENERATORS = {
    # Fire uses its own 16-pixel frames while static tiles retain atlas size.
    "fire_pit": fire_pit,
    "chest_side": chest,
    "chest_top": chest,
    "fire": fire,
    "torch": torch,
    "torch_out": torch,
    # Seasonal forms and the mushroom use their own colours without a tint map.
    "berry_bush_blueberry": blueberry_bush,
    "berry_bush_blueberry_ripe": blueberry_bush,
    "mushroom_bolete": mushroom_bolete,
    "mushroom_bolete_stem": mushroom_bolete_stem,
    # Separate cut ends and stone tops follow the new ground models' face UVs.
    "loose_sticks": loose_sticks,
    "loose_sticks_end": loose_sticks_end,
    "loose_stones": loose_stones,
    "loose_stones_top": loose_stones_top,
    "granite": rock,
    "andesite": rock,
    "basalt": rock,
    "limestone": rock,
    "sandstone": rock,
    "slate": rock,
    "soil_high": soil,
    "soil_medium": soil,
    "soil_low": soil,
    "grass_top_lush": grass_top,
    "grass_top": grass_top,
    "grass_top_dry": grass_top,
    "grass_side_high": lambda name, rng: grass_side("soil_high", "grass_top_lush", rng),
    "grass_side_medium": lambda name, rng: grass_side("soil_medium", "grass_top", rng),
    "grass_side_low": lambda name, rng: grass_side("soil_low", "grass_top_dry", rng),
    # The three base tiles have distinct edges; align the shared mask to medium.
    "grass_side_overlay": lambda name, rng: grass_side(
        "soil_medium", "grass_top", random.Random("grass_side_medium"), overlay=True
    ),
    "sand": legacy,
    "gravel": legacy,
    "cobblestone": legacy,
    "planks": legacy,
    "bricks": legacy,
    "water_still": water,
    "ice": lambda name, rng: ice(rng),
    "snow": lambda name, rng: snow(rng),
    "log_oak_top": lambda name, rng: log_top(
        COLORS["log_oak_top"], (150, 108, 60), COLORS["log_oak_side"], rng
    ),
    "log_oak_side": log_side,
    "log_birch_top": lambda name, rng: log_top(
        COLORS["log_birch_top"], (196, 188, 164), COLORS["log_birch_side"], rng
    ),
    "log_birch_side": log_side,
    "log_pine_top": lambda name, rng: log_top(
        COLORS["log_pine_top"], (120, 70, 48), COLORS["log_pine_side"], rng
    ),
    "log_pine_side": log_side,
    "leaves_oak": leaves,
    "leaves_birch": leaves,
    "leaves_pine": leaves,
    # Ground grasses and ferns (tinted by the grass colormap).
    "grass_short": grass_short,
    "grass_medium": grass_medium,
    "grass_tall": grass_tall,
    "fern": fern,
    # Ground wildflowers (full colour, untinted).
    "flower_dandelion": flower_dandelion,
    "flower_poppy": flower_poppy,
    "flower_cornflower": flower_cornflower,
    "flower_daisy": flower_daisy,
    "flower_heather": flower_heather,
    # Additional planks for existing and new biome woods.
    "planks_birch": wood_planks,
    "planks_pine": wood_planks,
    "planks_spruce": wood_planks,
    "planks_acacia": wood_planks,
    "planks_jungle": wood_planks,
    "planks_willow": wood_planks,
    "planks_mangrove": wood_planks,
    # Five new biome logs and species-shaped tinted leaves.
    "log_spruce_top": lambda name, rng: log_top(*BIOME_WOODS["spruce"], rng),
    "log_spruce_side": biome_log_side,
    "leaves_spruce": leaves_spruce,
    "log_acacia_top": lambda name, rng: log_top(*BIOME_WOODS["acacia"], rng),
    "log_acacia_side": biome_log_side,
    "leaves_acacia": leaves_acacia,
    "log_jungle_top": lambda name, rng: log_top(*BIOME_WOODS["jungle"], rng),
    "log_jungle_side": biome_log_side,
    "leaves_jungle": leaves_jungle,
    "log_willow_top": lambda name, rng: log_top(*BIOME_WOODS["willow"], rng),
    "log_willow_side": biome_log_side,
    "leaves_willow": leaves_willow,
    "log_mangrove_top": lambda name, rng: log_top(*BIOME_WOODS["mangrove"], rng),
    "log_mangrove_side": biome_log_side,
    "leaves_mangrove": leaves_mangrove,
    # New biome ground layers (untinted).
    "soil_tundra_top": soil_tundra_top,
    "soil_tundra_side": soil_tundra_side,
    "podzol_top": podzol_top,
    "podzol_side": podzol_side,
    "sand_red": sand_red,
    "mud": mud,
    "peat": peat,
    # New single-block cross plants and hanging vine.
    "shrub_dwarf": shrub_dwarf,
    "cottongrass": cottongrass,
    "lichen": lichen,
    "bunchgrass": bunchgrass,
    "sagebrush": sagebrush,
    "dead_bush": dead_bush,
    "vine": vine,
    "flower_orchid": flower_orchid,
    # Cactus faces and floating lily pad.
    "cactus_side": cactus_side,
    "cactus_top": cactus_top,
    "cactus_bottom": cactus_bottom,
    "lily_pad": lily_pad,
}

# Glass items reuse these same block filters and frames.
GENERATORS["terracotta"] = terracotta
GENERATORS["glass"] = glass_filter
GENERATORS["glass_frame"] = glass_frame
for _dye in DYES:
    GENERATORS[f"terracotta_{_dye}"] = terracotta
    GENERATORS[f"plaster_{_dye}"] = plaster
    GENERATORS[f"cloth_{_dye}"] = cloth
    GENERATORS[f"glass_{_dye}"] = glass_filter
    GENERATORS[f"glass_frame_{_dye}"] = glass_frame


def luminance(rows):
    """Replace every pixel's RGB with its perceived luminance, keeping alpha."""
    greyscale = []
    for row in rows:
        converted = []
        for red, green, blue, alpha in row:
            grey = round(0.299 * red + 0.587 * green + 0.114 * blue)
            converted.append((grey, grey, grey, alpha))
        greyscale.append(converted)
    return greyscale


def tinted(rows, target):
    """Greyscale a tile and lift its opaque pixels onto a bright target mean.

    ``target`` is the mean luminance the visible pixels should reach.  Each
    deviation from the tile's own mean is scaled by ``TINTED_CONTRAST`` and the
    result is re-centred on ``target``, so the generated pattern survives while
    the overall brightness matches what the colormap multiplication expects.
    Alpha is carried over untouched, which keeps the leaves' cutout mask.
    """
    greyscale = luminance(rows)
    # Only visible pixels define the mean; punched-out leaf pixels carry no
    # colour and must not drag the average down.
    visible = [
        pixel[0] for row in greyscale for pixel in row if pixel[3] > 0
    ]
    mean = sum(visible) / len(visible)
    lifted = []
    for row in greyscale:
        converted = []
        for grey, _, _, alpha in row:
            if alpha > 0:
                remapped = round(target + (grey - mean) * TINTED_CONTRAST)
                grey = max(0, min(255, remapped))
            converted.append((grey, grey, grey, alpha))
        lifted.append(converted)
    return lifted


SKIN_SIZE = 128
SKIN_SCALE = 2
# Standard 64-unit humanoid unwrap doubled to 128x128: (W, H, D), inner origin, outer origin.
SKIN_PARTS = {
    "head": ((8, 8, 8), (0, 0), (32, 0)),
    "body": ((8, 12, 4), (16, 16), (16, 32)),
    "right_arm": ((4, 12, 4), (40, 16), (40, 32)),
    "left_arm": ((4, 12, 4), (32, 48), (48, 48)),
    "right_leg": ((4, 12, 4), (0, 16), (0, 32)),
    "left_leg": ((4, 12, 4), (16, 48), (0, 48)),
}
SKIN_RING_SIDES = ("right", "front", "left", "back")

# Muted natural palette matched to the pack's earth, wood and cloth tones (no pure black/white).
TRAVELER_PALETTE = {
    "skin_lit": (226, 184, 150),
    "skin_mid": (212, 166, 130),
    "skin_warm": (206, 150, 122),
    "skin_shade": (182, 134, 100),
    "skin_deep": (152, 106, 78),
    "hair_hi": (126, 86, 58),
    "hair_mid": (96, 62, 40),
    "hair_low": (72, 46, 30),
    "sclera": (226, 222, 212),
    "sclera_shade": (202, 196, 186),
    "iris_hi": (106, 128, 104),
    "iris": (70, 92, 74),
    "pupil": (44, 42, 40),
    "brow": (76, 49, 34),
    "mouth": (162, 110, 92),
    "mouth_soft": (182, 132, 110),
    "tunic_hi": (118, 134, 106),
    "tunic_mid": (94, 110, 86),
    "tunic_low": (74, 88, 68),
    "tunic_deep": (58, 70, 54),
    "trim_ochre": (166, 144, 106),
    "linen_hi": (216, 208, 186),
    "linen_mid": (196, 186, 162),
    "linen_low": (168, 158, 134),
    "linen_deep": (142, 130, 108),
    "leather_hi": (136, 92, 58),
    "leather_mid": (108, 70, 44),
    "leather_low": (82, 52, 34),
    "leather_dark": (58, 39, 28),
    "brass_hi": (204, 174, 102),
    "brass_mid": (170, 138, 74),
    "brass_low": (124, 98, 52),
    "pants_mid": (96, 90, 80),
    "pants_low": (78, 72, 64),
    "pants_deep": (62, 58, 52),
}


# Face rectangles are constant across every brush pass on a skin.
@cache
def skin_face_rect(part, layer, side):
    """Return the (x, y, w, h) pixel rectangle in 128x128 for a part, layer and face side."""
    (w, h, d), inner_origin, outer_origin = SKIN_PARTS[part]
    u, v = inner_origin if layer == "inner" else outer_origin
    rects = {
        "top": (u + d, v, w, d),
        "bottom": (u + d + w, v, w, d),
        "right": (u, v + d, d, h),
        "front": (u + d, v + d, w, h),
        "left": (u + d + w, v + d, d, h),
        "back": (u + 2 * d + w, v + d, w, h),
    }
    rx, ry, rw, rh = rects[side]
    return rx * SKIN_SCALE, ry * SKIN_SCALE, rw * SKIN_SCALE, rh * SKIN_SCALE


class SkinCanvas:
    """128x128 character skin buffer addressed strictly by (part, layer, side)."""

    def __init__(self):
        """Allocate a fully transparent 128x128 RGBA pixel grid."""
        # Unpainted overlay pixels stay transparent without a separate clearing pass.
        self.rows = [[(0, 0, 0, 0)] * SKIN_SIZE for _ in range(SKIN_SIZE)]

    def set(self, part, layer, side, lx, ly, color):
        """Write an opaque RGB colour into local coordinates of the addressed face."""
        rx, ry, rw, rh = skin_face_rect(part, layer, side)
        if 0 <= lx < rw and 0 <= ly < rh:
            # Clamp slightly away from pure black/white to honour the muted palette rule.
            clamped = tuple(max(12, min(244, round(c))) for c in color)
            self.rows[ry + ly][rx + lx] = (*clamped, OPAQUE)

    def get(self, part, layer, side, lx, ly):
        """Read the RGBA pixel at local coordinates of the addressed face."""
        rx, ry, _, _ = skin_face_rect(part, layer, side)
        return self.rows[ry + ly][rx + lx]

    def fill_face(self, part, layer, side, fn):
        """Fill every pixel of one face using fn(lx, ly, rw, rh) -> RGB or None."""
        _, _, rw, rh = skin_face_rect(part, layer, side)
        for ly in range(rh):
            for lx in range(rw):
                color = fn(lx, ly, rw, rh)
                if color is not None:
                    self.set(part, layer, side, lx, ly, color)

    def ring_layout(self, part, layer):
        """Return the ordered [(side, start_p, width, height)] around right->front->left->back."""
        segments = []
        offset = 0
        for side in SKIN_RING_SIDES:
            _, _, rw, rh = skin_face_rect(part, layer, side)
            segments.append((side, offset, rw, rh))
            offset += rw
        return segments, offset

    def set_ring(self, part, layer, p, ly, color):
        """Set a pixel by wrap-around perimeter coordinate p and vertical row ly."""
        segments, perimeter = self.ring_layout(part, layer)
        wrapped = p % perimeter
        for side, start, rw, _ in segments:
            if start <= wrapped < start + rw:
                self.set(part, layer, side, wrapped - start, ly, color)
                return

    def fill_ring(self, part, layer, fn):
        """Fill the four vertical faces seamlessly via fn(p, ly, perimeter, side, lx, rw, rh)."""
        segments, perimeter = self.ring_layout(part, layer)
        for side, start, rw, rh in segments:
            for ly in range(rh):
                for lx in range(rw):
                    color = fn(start + lx, ly, perimeter, side, lx, rw, rh)
                    if color is not None:
                        self.set(part, layer, side, lx, ly, color)


def _weave_delta(p, y, perimeter, amp=4):
    """Return a gentle periodic woven-fabric tonal offset that wraps seamlessly around a ring."""
    # Alternating 2x2 twill gives subtle hand-loomed wool texture without noisy speckle.
    cell = ((p // 2) + (y // 2)) % 2
    thread = (p % 2) if cell == 0 else (y % 2)
    # Integer harmonic over perimeter guarantees exact continuity across the back-right seam.
    freq = max(2, perimeter // 8)
    wave = sin(tau * freq * p / perimeter + y * 0.35) * 0.45 + cos(tau * y / 10.0) * 0.35
    return round((1 if thread == 0 else -1) * (amp * 0.55) + wave * amp * 0.45)


def _ring_side_bias(p, perimeter, outer_center_p, hi, lo):
    """Smoothly interpolate side lighting around a limb or torso ring with zero corner seams."""
    angle = tau * (p - outer_center_p) / perimeter
    t = 0.5 + 0.5 * cos(angle)
    return round(lo + (hi - lo) * t)


def _hair_shade(angle, y, phase=0.0):
    """Evaluate smooth, tousled chestnut hair tone from a periodic angle in [0, tau)."""
    pal = TRAVELER_PALETTE
    # Low integer angular harmonics create broad painterly locks that wrap cleanly across corners.
    strand = sin(5.0 * angle + phase + 0.35 * sin(y * 0.45))
    fine = cos(8.0 * angle - y * 0.30 + phase)
    t = 0.5 + 0.36 * strand + 0.14 * fine
    if t >= 0.55:
        base = blend_rgb(pal["hair_mid"], pal["hair_hi"], (t - 0.55) / 0.45)
    else:
        base = blend_rgb(pal["hair_low"], pal["hair_mid"], max(0.0, t / 0.55))
    # Light falls from above so lower strands deepen smoothly toward the nape.
    top_light = round((0.42 - y / 15.0) * 14)
    return shift(base, top_light)


def _paint_traveler_head(canvas):
    """Paint the traveler's head inner face/hair and tousled outer hair volume."""
    pal = TRAVELER_PALETTE

    # Continuous hairline depth y along the 64-texel ring: right(0..15), front(16..31),
    # left(32..47), back(48..63). Neighbouring corners share identical depths.
    hairline = (
        # right: back-right(0) -> behind ear(0..5) -> arch over ear(6..10) -> sideburn(11..15)
        13, 13, 12, 11, 10, 8, 6, 5, 5, 6, 6, 7, 8, 7, 6, 5,
        # front: right temple(16) -> off-center part(20..22) -> swept left bangs(25..31)
        5, 4, 4, 3, 2, 2, 3, 3, 4, 4, 5, 5, 4, 4, 5, 5,
        # left: front-left temple(32) -> sideburn(33..36) -> arch over ear(37..41) -> nape(42..47)
        5, 6, 7, 8, 7, 6, 6, 5, 5, 6, 8, 10, 11, 12, 13, 13,
        # back: tapered tousled nape(48..63) exposing warm neck skin on bottom rows
        13, 13, 14, 14, 13, 14, 14, 14, 14, 14, 13, 14, 14, 13, 13, 13,
    )

    def head_ring_inner(p, ly, perimeter, side, lx, rw, rh):
        """Fill the inner head ring with seamless hair above the hairline and shaded skin below."""
        cut = hairline[p]
        angle = tau * p / perimeter
        if ly < cut:
            color = _hair_shade(angle, ly, phase=0.6)
            # Soft darker tips right along the hairline edge separate hair from skin.
            if ly == cut - 1:
                color = shift(color, -9)
            return color

        # Base skin with soft top-down lighting and subtle cheek/jaw curvature.
        vert = round((0.45 - ly / 15.0) * 14)
        skin = shift(pal["skin_mid"], vert)
        if ly == cut:
            # Hairline casts a soft warm shadow onto the brow, temples and nape.
            skin = shift(skin, -13)
        elif ly == 15:
            # Bottom jaw/neck edge darkens subtly to meet the head bottom face seamlessly.
            skin = shift(skin, -10)
        return skin

    canvas.fill_ring("head", "inner", head_ring_inner)

    # Paint head top so its perimeter blends continuously into row 0 of all four vertical faces.
    def head_top_inner(lx, ly, rw, rh):
        """Paint sunlit tousled crown hair with an off-center part matching the forehead."""
        dist_edge = min(lx, rw - 1 - lx, ly, rh - 1 - ly)
        # Crown radial angle around the head center flows smoothly to all four edges.
        crown_angle = atan2(ly - 7.5, lx - 7.5)
        crown = shift(_hair_shade(crown_angle, 0, phase=1.1), 10)
        if dist_edge <= 2:
            if ly == dist_edge:
                p_edge = 63 - lx
            elif rh - 1 - ly == dist_edge:
                p_edge = 16 + lx
            elif lx == dist_edge:
                p_edge = ly
            else:
                p_edge = 47 - ly
            edge_col = _hair_shade(tau * p_edge / 64.0, 0, phase=0.6)
            return blend_rgb(edge_col, crown, dist_edge / 3.0)
        # Subtle off-center crown part around (5, 9) aligned with the forehead part.
        d_part = hypot(lx - 5.0, (ly - 9.0) * 0.8)
        if d_part < 1.3:
            return shift(crown, -14)
        if d_part < 4.5:
            return shift(crown, 6)
        return crown

    canvas.fill_face("head", "inner", "top", head_top_inner)

    # Paint softly integrated ears on right and left head sides nestled below the hairline arch.
    ear_rim = blend_rgb(pal["skin_mid"], pal["skin_lit"], 0.45)
    ear_hollow = blend_rgb(pal["skin_mid"], pal["skin_shade"], 0.72)
    for side, ear_x in (("right", 7), ("left", 6)):
        for dy, row_pat in enumerate(("rl ", "rhr", "rhr", " hh")):
            for dx, ch in enumerate(row_pat):
                if ch == " ":
                    continue
                col = ear_rim if ch == "r" else (pal["skin_mid"] if ch == "l" else ear_hollow)
                canvas.set("head", "inner", side, ear_x + dx, 7 + dy, col)

    # Paint readable, plain friendly facial features on the 16x16 front face.
    for lx in range(3, 13):
        if canvas.get("head", "inner", "front", lx, 5)[0] > 140:
            canvas.set("head", "inner", "front", lx, 5, blend_rgb(pal["skin_mid"], pal["skin_lit"], 0.7))
    # Gentle warm cheek tint below outer eyes.
    for cx in (2, 3, 12, 13):
        canvas.set("head", "inner", "front", cx, 10, blend_rgb(pal["skin_mid"], pal["skin_warm"], 0.55))
        canvas.set("head", "inner", "front", cx, 11, blend_rgb(pal["skin_mid"], pal["skin_warm"], 0.30))

    # Expressive arched eyebrows at row 6 (3 texels wide directly above each eye).
    for bx in (3, 4, 5, 10, 11, 12):
        edge = bx in (3, 12)
        col = blend_rgb(pal["brow"], pal["skin_shade"], 0.25) if edge else pal["brow"]
        canvas.set("head", "inner", "front", bx, 6, col)

    # Soft upper-eyelid shadow at row 7 for eye depth without harsh outlines.
    for ex in (3, 4, 5, 10, 11, 12):
        canvas.set("head", "inner", "front", ex, 7, blend_rgb(pal["skin_mid"], pal["skin_shade"], 0.75))

    # Symmetric forward-looking eyes (3x2 at y=8..9): outer sclera, centered dark pupil, inner hazel iris.
    # Centering the pupil in each 3-texel eye keeps the gaze calm and straight ahead from any distance.
    # Right eye (viewer's left, x=3..5):
    canvas.set("head", "inner", "front", 3, 8, pal["sclera_shade"])
    canvas.set("head", "inner", "front", 3, 9, pal["sclera"])
    canvas.set("head", "inner", "front", 4, 8, pal["pupil"])
    canvas.set("head", "inner", "front", 4, 9, pal["pupil"])
    canvas.set("head", "inner", "front", 5, 8, pal["iris_hi"])
    canvas.set("head", "inner", "front", 5, 9, pal["iris"])
    # Left eye (viewer's right, x=10..12), symmetrically mirrored:
    canvas.set("head", "inner", "front", 10, 8, pal["iris_hi"])
    canvas.set("head", "inner", "front", 10, 9, pal["iris"])
    canvas.set("head", "inner", "front", 11, 8, pal["pupil"])
    canvas.set("head", "inner", "front", 11, 9, pal["pupil"])
    canvas.set("head", "inner", "front", 12, 8, pal["sclera_shade"])
    canvas.set("head", "inner", "front", 12, 9, pal["sclera"])

    # Gentle sculpted nose hint at y=9..10 leaving clean skin above the mouth at y=11.
    canvas.set("head", "inner", "front", 7, 9, pal["skin_lit"])
    canvas.set("head", "inner", "front", 8, 9, blend_rgb(pal["skin_mid"], pal["skin_lit"], 0.5))
    canvas.set("head", "inner", "front", 7, 10, blend_rgb(pal["skin_mid"], pal["skin_shade"], 0.55))
    canvas.set("head", "inner", "front", 8, 10, blend_rgb(pal["skin_mid"], pal["skin_shade"], 0.75))

    # Plain friendly closed smile at row 12 with subtle lower-lip shadow at row 13.
    canvas.set("head", "inner", "front", 6, 12, pal["mouth_soft"])
    canvas.set("head", "inner", "front", 7, 12, pal["mouth"])
    canvas.set("head", "inner", "front", 8, 12, pal["mouth"])
    canvas.set("head", "inner", "front", 9, 12, pal["mouth_soft"])
    canvas.set("head", "inner", "front", 7, 13, blend_rgb(pal["skin_mid"], pal["skin_shade"], 0.40))
    canvas.set("head", "inner", "front", 8, 13, blend_rgb(pal["skin_mid"], pal["skin_shade"], 0.40))

    # Head bottom: shaded under-jaw/neck skin matching row 15 of front, sides and back.
    def head_bottom_inner(lx, ly, rw, rh):
        """Shade the head underside continuously with the jaw and neck perimeter."""
        if ly == 0:
            return canvas.get("head", "inner", "front", lx, 15)[:3]
        if ly == rh - 1:
            return canvas.get("head", "inner", "back", rw - 1 - lx, 15)[:3]
        if lx == 0:
            return canvas.get("head", "inner", "right", rh - 1 - ly, 15)[:3]
        if lx == rw - 1:
            return canvas.get("head", "inner", "left", ly, 15)[:3]
        d_center = hypot(lx - 7.5, ly - 7.5)
        return blend_rgb(pal["skin_deep"], pal["skin_shade"], min(1.0, d_center / 8.0))

    canvas.fill_face("head", "inner", "bottom", head_bottom_inner)

    # Outer head layer: tousled hair volume (crown tufts, overhanging bangs, temple locks, shaggy nape).
    outer_drop = (
        # right: shaggy back hair -> arches high over ear -> temple wisp at front corner
        12, 12, 11, 10, 8, 6, 4, 3, 3, 4, 4, 5, 6, 5, 4, 5,
        # front: asymmetric tousled fringe overhanging the forehead cleanly above brows
        5, 4, 3, 2, 1, 2, 3, 4, 4, 5, 5, 4, 3, 4, 5, 5,
        # left: temple wisp -> arches over ear -> shaggy back hair
        5, 4, 5, 6, 5, 4, 4, 3, 3, 4, 6, 8, 10, 11, 12, 12,
        # back: layered tousled locks with slight natural length variation
        12, 13, 12, 13, 13, 12, 13, 14, 13, 12, 13, 13, 12, 13, 12, 12,
    )

    def head_ring_outer(p, ly, perimeter, side, lx, rw, rh):
        """Sculpt tousled outer hair locks with binary alpha and soft sunlit tips."""
        cut = outer_drop[p]
        if ly >= cut:
            return None
        if side == "front" and lx in (4, 5) and ly >= 1:
            return None
        angle = tau * p / perimeter
        color = shift(_hair_shade(angle, ly, phase=0.9), 6)
        if ly == cut - 1:
            color = shift(color, -8)
        return color

    canvas.fill_ring("head", "outer", head_ring_outer)

    def head_top_outer(lx, ly, rw, rh):
        """Sculpt layered crown hair volume on the outer top face, leaving the part open."""
        if lx in (4, 5) and 6 <= ly <= 15:
            return None
        if (lx in (0, 15) and ly in (0, 15)) or (lx in (0, 15) and ly in (7, 8)):
            return None
        return shift(canvas.get("head", "inner", "top", lx, ly)[:3], 8)

    canvas.fill_face("head", "outer", "top", head_top_outer)


def _paint_traveler_body(canvas):
    """Paint the traveler's weathered wool tunic, linen collar, belt, hem and outer belt pouch."""
    pal = TRAVELER_PALETTE

    def body_ring_inner(p, ly, perimeter, side, lx, rw, rh):
        """Fill torso sides seamlessly with woven wool tunic, leather belt, trim hem and trouser top."""
        weave = _weave_delta(p, ly, perimeter, amp=4)
        # Smooth underarm shadow centered on the narrow right (p=3.5) and left (p=27.5) sides.
        side_ao = 0
        if ly < 9:
            d_side = min(abs(p - 3.5), abs(p - 27.5), abs(p - 51.5))
            side_ao = -round(max(0.0, 1.0 - d_side / 5.5) * 10)

        # Bottom row (y=23) shows trousers peeking below the tunic hem to blend into the legs.
        if ly == 23:
            return shift(pal["pants_mid"], weave // 2 - 6)

        # Worn leather belt wrapping seamlessly across all four torso faces at rows 15..18.
        if 15 <= ly <= 18:
            grain = round(sin(tau * 6 * p / perimeter + ly * 1.3) * 3)
            if ly == 15:
                return shift(pal["leather_hi"], grain - 4)
            if ly == 18:
                return shift(pal["leather_dark"], grain)
            return shift(pal["leather_mid"], grain)

        # Tunic skirt below belt (rows 19..22) with earthy ochre woven trim stripe at row 21.
        if ly >= 19:
            if side == "front" and lx in (7, 8) and ly >= 21:
                return shift(pal["pants_mid"], -4)
            if ly == 19:
                return shift(pal["tunic_low"], weave - 6)
            if ly == 21:
                return shift(pal["trim_ochre"], weave // 2)
            if ly == 22:
                return shift(pal["tunic_deep"], weave // 2)
            pleat = round(sin(tau * 12 * p / perimeter) * 5)
            return shift(pal["tunic_mid"], weave + pleat - 4)

        # Upper wool tunic (rows 0..14) with top-down lighting and seamless gathered waist folds.
        top_light = round((0.55 - ly / 15.0) * 14)
        fold = round(sin(tau * 6 * p / perimeter) * 5) if ly >= 9 else 0
        seam = -9 if (side in ("right", "left") and lx == 4) else 0
        color = shift(pal["tunic_mid"], weave + top_light + fold + side_ao + seam)

        # Back shoulder yoke seam (y=4) and gentle center-back pleat distinguish back from front.
        if side == "back":
            if ly == 4:
                color = shift(color, -12)
            elif ly == 5:
                color = shift(color, 6)
            elif ly > 5 and lx in (7, 8):
                color = shift(color, -8 if lx == 7 else 5)
            if ly == 0 and 4 <= lx <= 11:
                color = shift(pal["linen_low"], weave // 2)
        elif side == "front":
            # Open V-neck with oatmeal linen undertunic and warm neck skin at the collar apex.
            if ly == 0 and 6 <= lx <= 9:
                return pal["skin_mid"]
            if ly == 1 and 7 <= lx <= 8:
                return pal["skin_shade"]
            if (ly == 0 and lx in (4, 5, 10, 11)) or (ly == 1 and lx in (5, 6, 9, 10)) or (
                ly == 2 and 6 <= lx <= 9
            ) or (ly == 3 and lx in (7, 8)):
                return shift(pal["linen_mid"], (1 - ly) * 5 + weave // 2)
            # Laced tunic placket running down center front (rows 4..7).
            if 4 <= ly <= 7 and lx in (7, 8):
                if ly in (4, 6):
                    return pal["linen_low"]
                return pal["tunic_deep"]

        return color

    canvas.fill_ring("body", "inner", body_ring_inner)

    # Front aged brass belt buckle (fx=6..9, y=15..18) and back leather belt keeper loop.
    for by in range(15, 19):
        for bx in range(6, 10):
            if bx in (6, 9) or by in (15, 18):
                tone = pal["brass_hi"] if (by == 15 or bx == 6) else pal["brass_low"]
                if bx == 9 and by == 15:
                    tone = pal["brass_mid"]
                canvas.set("body", "inner", "front", bx, by, tone)
            else:
                canvas.set("body", "inner", "front", bx, by, pal["leather_dark"])
    canvas.set("body", "inner", "front", 7, 16, pal["brass_mid"])

    # Back center belt loop (distinct from front buckle).
    for by in range(15, 19):
        canvas.set("body", "inner", "back", 7, by, pal["leather_low"])
        canvas.set("body", "inner", "back", 8, by, pal["leather_dark"])

    # Body top: shoulders match row 0 of front/back/right/left, with neck opening at center.
    def body_top_inner(lx, ly, rw, rh):
        """Fill torso top shoulders and centered neck collar seamlessly with row 0."""
        if ly == rh - 1:
            return canvas.get("body", "inner", "front", lx, 0)[:3]
        if ly == 0:
            return canvas.get("body", "inner", "back", rw - 1 - lx, 0)[:3]
        if lx == 0:
            return canvas.get("body", "inner", "right", ly, 0)[:3]
        if lx == rw - 1:
            return canvas.get("body", "inner", "left", rh - 1 - ly, 0)[:3]
        if 5 <= lx <= 10 and 2 <= ly <= 5:
            return pal["skin_shade"]
        if 4 <= lx <= 11 and 1 <= ly <= 6:
            return pal["linen_mid"]
        return shift(pal["tunic_hi"], _weave_delta(lx, ly, 16, amp=3))

    canvas.fill_face("body", "inner", "top", body_top_inner)

    # Body bottom: trousers matching row 23 of all four sides.
    def body_bottom_inner(lx, ly, rw, rh):
        """Fill torso underside seamlessly with trouser top colour."""
        if ly == 0:
            return canvas.get("body", "inner", "front", lx, 23)[:3]
        if ly == rh - 1:
            return canvas.get("body", "inner", "back", rw - 1 - lx, 23)[:3]
        if lx == 0:
            return canvas.get("body", "inner", "right", rh - 1 - ly, 23)[:3]
        if lx == rw - 1:
            return canvas.get("body", "inner", "left", ly, 23)[:3]
        return pal["pants_low"]

    canvas.fill_face("body", "inner", "bottom", body_bottom_inner)

    # Outer body layer: folded oatmeal-lined collar, raised belt buckle & right-hip leather pouch.
    collar_front = (
        (3, 0, "linen_hi"), (4, 0, "linen_hi"), (5, 0, "linen_mid"),
        (10, 0, "linen_mid"), (11, 0, "linen_hi"), (12, 0, "linen_hi"),
        (3, 1, "tunic_hi"), (4, 1, "linen_mid"), (5, 1, "linen_mid"), (6, 1, "linen_low"),
        (9, 1, "linen_low"), (10, 1, "linen_mid"), (11, 1, "linen_mid"), (12, 1, "tunic_hi"),
        (4, 2, "tunic_mid"), (5, 2, "linen_low"), (6, 2, "linen_low"),
        (9, 2, "linen_low"), (10, 2, "linen_low"), (11, 2, "tunic_mid"),
        (5, 3, "tunic_low"), (6, 3, "linen_deep"),
        (9, 3, "linen_deep"), (10, 3, "tunic_low"),
    )
    for lx, ly, key in collar_front:
        canvas.set("body", "outer", "front", lx, ly, pal[key])

    for lx in range(3, 13):
        canvas.set("body", "outer", "back", lx, 0, pal["linen_hi"])
        canvas.set("body", "outer", "back", lx, 1, pal["linen_mid"] if 4 <= lx <= 11 else pal["tunic_hi"])
        if 4 <= lx <= 11:
            canvas.set("body", "outer", "back", lx, 2, pal["tunic_mid"])

    for lx in range(3, 13):
        for ly in range(0, 8):
            if (lx in (3, 12) or ly in (0, 7)) and not (6 <= lx <= 9 and ly == 7):
                canvas.set("body", "outer", "top", lx, ly, pal["linen_hi"])

    # Raised brass buckle detail on front outer layer.
    for by in range(15, 19):
        for bx in (6, 9):
            canvas.set("body", "outer", "front", bx, by, pal["brass_hi"] if bx == 6 else pal["brass_mid"])
    for bx in (7, 8):
        canvas.set("body", "outer", "front", bx, 15, pal["brass_hi"])
        canvas.set("body", "outer", "front", bx, 18, pal["brass_low"])

    # Leather belt pouch wrapping seamlessly across the right-front hip corner:
    # right side lx=5..7 (touching front lx=0) and front lx=0..4, rows 16..21.
    for p_off in range(8):
        p = 5 + p_off
        for ly in range(16, 22):
            if ly == 21 and p_off in (0, 7):
                continue
            if ly == 16:
                col = pal["leather_dark"]
            elif ly == 17:
                col = pal["leather_hi"]
            elif ly == 18:
                col = pal["leather_mid"]
            elif ly == 19:
                col = pal["leather_dark"]
            elif ly == 20:
                col = pal["leather_mid"] if 1 <= p_off <= 6 else pal["leather_low"]
            else:
                col = pal["leather_low"]
            canvas.set_ring("body", "outer", p, ly, col)
    canvas.set("body", "outer", "front", 2, 18, pal["brass_hi"])
    canvas.set("body", "outer", "front", 2, 19, pal["brass_mid"])


def _paint_traveler_arm(canvas, part):
    """Paint a wool sleeve, rolled linen cuff and plain block-shaped hand."""
    pal = TRAVELER_PALETTE
    is_right = part == "right_arm"
    outer_side = "right" if is_right else "left"
    inner_side = "left" if is_right else "right"
    # Center perimeter coordinate of the arm's outward-facing side (right=3.5, left=19.5).
    outer_p = 3.5 if is_right else 19.5

    def arm_ring_inner(p, ly, perimeter, side, lx, rw, rh):
        """Wrap the sleeve and cuff shadow around a solid-color hand."""
        weave = _weave_delta(p, ly, perimeter, amp=4)
        # Smooth wrap-around lighting: outer arm sunlit, inner arm toward torso softly shaded.
        side_bias = _ring_side_bias(p, perimeter, outer_p, hi=7, lo=-10)

        if ly <= 14:
            top_light = round((0.55 - ly / 14.0) * 14)
            # Soft elbow fold around rows 10..11, centered away from side corners.
            elbow = 0
            if side == "back" and ly == 10 and 1 <= lx <= 6:
                elbow = -7
            elif side == "front" and ly == 11 and 1 <= lx <= 6:
                elbow = 5
            if ly == 14:
                return shift(pal["tunic_deep"], weave // 2 + side_bias // 2)
            return shift(pal["tunic_mid"], weave + top_light + side_bias + elbow)

        # Bare wrist and hand (rows 15..23) shaded smoothly across all four vertical faces.
        if ly == 15:
            # Rolled cuff casts a crisp soft shadow onto the wrist right below it.
            return shift(pal["skin_shade"], side_bias // 2 - 8)
        if ly == 16:
            return shift(pal["skin_mid"], side_bias // 2 - 4)

        # Let the faces supply the shading without painted fingers or palm creases.
        return pal["skin_mid"]

    canvas.fill_ring(part, "inner", arm_ring_inner)

    # Arm top: sunlit wool shoulder cap matching row 0 of all four vertical faces.
    def arm_top_inner(lx, ly, rw, rh):
        """Fill shoulder top cap seamlessly with the sleeve top perimeter."""
        if ly == rh - 1:
            return canvas.get(part, "inner", "front", lx, 0)[:3]
        if ly == 0:
            return canvas.get(part, "inner", "back", rw - 1 - lx, 0)[:3]
        if lx == 0:
            return canvas.get(part, "inner", "right", ly, 0)[:3]
        if lx == rw - 1:
            return canvas.get(part, "inner", "left", rh - 1 - ly, 0)[:3]
        return shift(pal["tunic_hi"], _weave_delta(lx, ly, 16, amp=3))

    canvas.fill_face(part, "inner", "top", arm_top_inner)

    # The end face continues the same unbroken skin tone as the arm sides.
    canvas.fill_face(part, "inner", "bottom", lambda *_: pal["skin_mid"])

    # Outer arm layer: rolled oatmeal linen sleeve cuff wrapping seamlessly around rows 12..15.
    def arm_ring_outer(p, ly, perimeter, side, lx, rw, rh):
        """Paint a folded oatmeal-linen cuff with stitched hem and subtle outer button."""
        if not (12 <= ly <= 15):
            return None
        if ly == 15 and side == inner_side and lx in (3, 4):
            return None
        weave = _weave_delta(p, ly, perimeter, amp=3)
        side_bias = _ring_side_bias(p, perimeter, outer_p, hi=6, lo=-8)
        if ly == 12:
            return shift(pal["linen_hi"], weave + side_bias)
        if ly == 13:
            return shift(pal["linen_mid"], weave + side_bias)
        if ly == 14:
            if side == outer_side and lx == 4:
                return pal["leather_mid"]
            return shift(pal["linen_low"], weave + side_bias)
        return shift(pal["linen_deep"], weave // 2 + side_bias)

    canvas.fill_ring(part, "outer", arm_ring_outer)


def _paint_traveler_leg(canvas, part):
    """Paint one leg: charcoal-taupe trousers, worn leather boots and folded outer boot tops."""
    pal = TRAVELER_PALETTE
    is_right = part == "right_leg"
    outer_side = "right" if is_right else "left"
    outer_p = 3.5 if is_right else 19.5

    def leg_ring_inner(p, ly, perimeter, side, lx, rw, rh):
        """Fill leg sides with seamless trousers (0..14) and worn saddle-leather boots (15..23)."""
        weave = _weave_delta(p, ly, perimeter, amp=3)
        # Smooth cosine shading keeps outer legs lit and inner legs softly separated without seams.
        side_bias = _ring_side_bias(p, perimeter, outer_p, hi=6, lo=-10)

        if ly <= 14:
            top_light = round((0.45 - ly / 14.0) * 10)
            knee_y = 9 if is_right else 10
            knee = 0
            if side == "front" and 1 <= lx <= 6:
                if ly == knee_y:
                    knee = 7
                elif ly == knee_y + 1:
                    knee = -8
            elif side == "back" and ly == knee_y and 1 <= lx <= 6:
                knee = -8
            seam = -7 if (side == outer_side and lx == 4) else 0
            if ly == 14:
                return shift(pal["pants_deep"], side_bias // 2)
            return shift(pal["pants_mid"], weave + top_light + side_bias + knee + seam)

        # Worn leather boots (rows 15..23) with periodic leather grain and thick dark sole.
        grain = round(sin(tau * 4 * p / perimeter + ly * 1.1) * 3)
        if ly == 23:
            return shift(pal["leather_dark"], grain - 4)
        if ly == 22:
            return shift(pal["leather_low"], grain - 6)

        col = shift(pal["leather_mid"], grain + side_bias // 2)
        if side == "front":
            if 15 <= ly <= 18 and lx in (3, 4):
                return pal["leather_dark"] if ly % 2 == 1 else pal["trim_ochre"]
            if 19 <= ly <= 21 and 1 <= lx <= 6:
                scuff = 12 if (ly == 20 and 2 <= lx <= 5) else 6
                col = shift(pal["leather_hi"], grain + scuff - 6)
        elif side == "back":
            if 18 <= ly <= 21 and 1 <= lx <= 6:
                col = shift(pal["leather_low"], grain)
        elif ly == 17 and 1 <= lx <= 6:
            col = shift(col, -8)
        return col

    canvas.fill_ring(part, "inner", leg_ring_inner)

    # Leg top: trousers matching row 0 perimeter.
    def leg_top_inner(lx, ly, rw, rh):
        """Fill leg top hip cap seamlessly with trouser colour."""
        if ly == rh - 1:
            return canvas.get(part, "inner", "front", lx, 0)[:3]
        if ly == 0:
            return canvas.get(part, "inner", "back", rw - 1 - lx, 0)[:3]
        if lx == 0:
            return canvas.get(part, "inner", "right", ly, 0)[:3]
        if lx == rw - 1:
            return canvas.get(part, "inner", "left", rh - 1 - ly, 0)[:3]
        return pal["pants_mid"]

    canvas.fill_face(part, "inner", "top", leg_top_inner)

    # Leg bottom: worn leather boot sole with recessed arch and perimeter matching row 23.
    def leg_bottom_inner(lx, ly, rw, rh):
        """Fill boot sole underside seamlessly with row 23 and subtle tread relief."""
        if ly == 0:
            return canvas.get(part, "inner", "front", lx, 23)[:3]
        if ly == rh - 1:
            return canvas.get(part, "inner", "back", rw - 1 - lx, 23)[:3]
        if lx == 0:
            return canvas.get(part, "inner", "right", rh - 1 - ly, 23)[:3]
        if lx == rw - 1:
            return canvas.get(part, "inner", "left", ly, 23)[:3]
        if ly == 4:
            return shift(pal["leather_dark"], -6)
        return pal["leather_low"] if (lx in (2, 5) or ly in (2, 6)) else pal["leather_dark"]

    canvas.fill_face(part, "inner", "bottom", leg_bottom_inner)

    # Outer leg layer: folded worn-leather boot tops (rows 13..16) with front lace notch.
    def leg_ring_outer(p, ly, perimeter, side, lx, rw, rh):
        """Paint folded leather boot cuffs with a front tongue notch and outer ankle buckle."""
        if not (13 <= ly <= 16):
            return None
        if side == "front" and lx in (3, 4) and ly == 13:
            return None
        grain = round(sin(tau * 4 * p / perimeter + ly) * 3)
        side_bias = _ring_side_bias(p, perimeter, outer_p, hi=6, lo=-8)
        if ly == 13:
            return shift(pal["leather_hi"], grain + side_bias)
        if ly == 14:
            return shift(pal["leather_mid"], grain + side_bias + 4)
        if ly == 15:
            if side == outer_side and lx == 4:
                return pal["brass_mid"]
            return shift(pal["leather_mid"], grain + side_bias - 4)
        return shift(pal["leather_dark"], grain + side_bias // 2)

    canvas.fill_ring(part, "outer", leg_ring_outer)


def traveler_skin():
    """Generate the 128x128 traveler character skin with deterministic, seam-free painting."""
    canvas = SkinCanvas()
    _paint_traveler_head(canvas)
    _paint_traveler_body(canvas)
    _paint_traveler_arm(canvas, "right_arm")
    _paint_traveler_arm(canvas, "left_arm")
    _paint_traveler_leg(canvas, "right_leg")
    _paint_traveler_leg(canvas, "left_leg")
    return canvas.rows


def main():
    """Write every base tile, seeding each material independently."""
    OUTPUT.mkdir(parents=True, exist_ok=True)
    for name, generate in GENERATORS.items():
        # Independent seeds keep existing tiles stable as the pack grows.
        rows = generate(name, random.Random(name))
        if name in TINTED_TARGETS:
            rows = tinted(rows, TINTED_TARGETS[name])
        (OUTPUT / f"{name}.png").write_bytes(encode(rows))

    # Two-block plants render on one 32x64 canvas so tint lifting is shared across the seam.
    for base_name, build in TWO_BLOCK_BUILDERS.items():
        rows = build(random.Random(base_name))
        if base_name in TINTED_TARGETS:
            rows = tinted(rows, TINTED_TARGETS[base_name])
        (OUTPUT / f"{base_name}_lower.png").write_bytes(encode(rows[SIZE:]))
        (OUTPUT / f"{base_name}_upper.png").write_bytes(encode(rows[:SIZE]))

    # Inventory icons and transient cracks do not occupy block atlas slots.
    items = OUTPUT.parent / "item"
    misc = OUTPUT.parent / "misc"
    items.mkdir(exist_ok=True)
    misc.mkdir(exist_ok=True)
    for name in ITEM_SPRITES:
        (items / f"{name}.png").write_bytes(encode(item_icon(name)))
    # Seed model surfaces separately so matching icon and block names keep their artwork.
    models = OUTPUT.parent / "item3d"
    models.mkdir(exist_ok=True)
    for name, generate in ITEM_MODEL_GENERATORS.items():
        rows = generate(name, random.Random(f"item3d:{name}"))
        (models / f"{name}.png").write_bytes(encode(rows))

    for stage, rows in enumerate(crack_stages()):
        (misc / f"destroy_stage_{stage}.png").write_bytes(encode(rows))

    # Environment assets are addressed independently of the block atlas.
    environment = OUTPUT.parent / "environment"
    environment.mkdir(exist_ok=True)
    for name in ("sun", "moon_new", "moon_first_quarter", "moon_full", "moon_third_quarter"):
        (environment / f"{name}.png").write_bytes(encode(celestial(name)))
    (environment / "clouds.png").write_bytes(encode(clouds()))

    # Entity skins live under textures/entity/ at 128x128 resolution.
    entity = OUTPUT.parent / "entity"
    entity.mkdir(exist_ok=True)
    (entity / "traveler.png").write_bytes(encode(traveler_skin()))


if __name__ == "__main__":
    main()
