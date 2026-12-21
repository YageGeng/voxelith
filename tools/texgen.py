"""Regenerate the base pack's block, item, crack and environment textures with Python alone."""

import random
import struct
import zlib
from math import isqrt, sin, tau
from pathlib import Path

OUTPUT = Path(__file__).resolve().parents[1] / "assets/content/base/textures/block"
SIZE = 32
OPAQUE = 255
# Water is semi-transparent; the mesh material blends it over the terrain.
WATER_ALPHA = 180
# Share of leaf pixels punched out so cutout rendering shows the sky through.
LEAF_CLEAR_PERCENT = 35
# Membership in this table also selects which tiles need greyscale conversion.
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
        rows = [[(0, 0, 0, 0)] * SIZE for _ in range(SIZE)]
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
    rows = [[(0, 0, 0, 0)] * SIZE for _ in range(SIZE)]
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
                for dy, line in enumerate((" uu ", "u*uv", "uuvv", " vv ")):
                    for dx, key in enumerate(line):
                        if key != " ":
                            rows[top + dy][x + offset + dx] = (*ITEM_PALETTE[key], OPAQUE)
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
    tile = [[(0, 0, 0, 0)] * SIZE for _ in range(SIZE)]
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
    tile = [[(0, 0, 0, 0)] * SIZE for _ in range(SIZE)]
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
