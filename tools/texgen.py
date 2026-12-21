"""Regenerate the base pack's block, item, crack and environment textures with Python alone."""

import random
import struct
import zlib
from math import isqrt, pi, sin, tau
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


def mushroom_bolete(name, rng):
    """Match the chestnut cap and cream stem to the boxes' projected side UVs."""
    rows = grained((159, 76, 34), rng, patch=18, grain=8)
    # The stem occupies the bottom four sixteenths, below the cap's pale rim.
    for y in range(23, SIZE):
        color = (207, 156, 84) if y == 23 else (231, 203, 151)
        rows[y] = [(*shift(color, rng.randint(-17, 12)), OPAQUE) for _ in range(SIZE)]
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


TWO_BLOCK_BUILDERS = {
    "grass_double": _grass_double_canvas,
    "fern_large": _fern_large_canvas,
    "flower_lupine": _flower_lupine_canvas,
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
    # Loose pieces need opaque material on every face of their small boxes.
    "loose_stones": lambda name, rng: rock("andesite", rng),
    "loose_sticks": lambda name, rng: log_side("log_oak_side", rng),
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
}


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
    for stage, rows in enumerate(crack_stages()):
        (misc / f"destroy_stage_{stage}.png").write_bytes(encode(rows))

    # Environment assets are addressed independently of the block atlas.
    environment = OUTPUT.parent / "environment"
    environment.mkdir(exist_ok=True)
    for name in ("sun", "moon_new", "moon_first_quarter", "moon_full", "moon_third_quarter"):
        (environment / f"{name}.png").write_bytes(encode(celestial(name)))
    (environment / "clouds.png").write_bytes(encode(clouds()))


if __name__ == "__main__":
    main()
