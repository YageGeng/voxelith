"""Paint materials, tools and clothes: textures of the held models, and the inventory icons."""

from __future__ import annotations

import math
import random

from blocks.hives import WAX_DARK, WAX_LIGHT, WAX_MID
from blocks.pens import TIMBER_DARK, TIMBER_HEART, TIMBER_LIGHT, TIMBER_MID
from canvas import (
    OPAQUE,
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    blend_rgb,
    mottled,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output

# Cord lashing tones for rope, wooden shield rim, and wooden cuirass bindings.
CORD_DARK: RGB = (92, 72, 46)
CORD_MID: RGB = (144, 118, 76)
CORD_LIGHT: RGB = (186, 160, 108)

# Wooden fishing rod and float tones.
ROD_WOOD_DARK: RGB = (82, 54, 29)
ROD_WOOD_MID: RGB = (134, 92, 52)
ROD_WOOD_LIGHT: RGB = (176, 128, 76)
CORK_DARK: RGB = (122, 92, 56)
CORK_MID: RGB = (168, 134, 88)
CORK_LIGHT: RGB = (196, 162, 112)
FLOAT_RED_DARK: RGB = (118, 34, 24)
FLOAT_RED_MID: RGB = (166, 52, 34)
FLOAT_RED_LIGHT: RGB = (196, 78, 52)
OUTLINE_DARK: RGB = (46, 37, 35)


def outlined(pixels: dict[tuple[int, int], RGB], rng: random.Random) -> Grid:
    """Paint loose pixels with a little noise, and a dark outline around them."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            if (x, y) in pixels:
                rows[y][x] = (*shift(pixels[x, y], rng.randint(-3, 3)), OPAQUE)
            elif any(
                (x + dx, y + dy) in pixels
                for dx, dy in ((0, 1), (0, -1), (1, 0), (-1, 0))
            ):
                rows[y][x] = (*OUTLINE_DARK, OPAQUE)
    return rows


def raw_hide(rng: random.Random) -> Grid:
    """Paint weathered raw animal pelt with coarse fur grain and pale flesh rim."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
            if edge <= 2:
                col = (192, 152, 126)
            else:
                streak = ((x * 23 + (y // 2) * 13) % 9) - 4
                col = shift((138, 98, 66), streak * 3 + rng.randint(-5, 5))
            paint_pixel(rows, x, y, col)
    return rows


def fat(rng: random.Random) -> Grid:
    """Paint creamy pale tallow-fat slab with subtle buttery mottling."""
    return mottled(
        rng, (222, 206, 166), (246, 238, 214), 0.5, 0.4, ((8, 0.7), (4, 0.4)), 4
    )


def bone(rng: random.Random) -> Grid:
    """Paint sun-bleached ivory bone with faint lengthwise marrow grain."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            grain = 4 if (x % 5 == 0) else -2
            col = (224, 214, 192)
            if x < 3 or x > 28:
                col = blend_rgb(col, (176, 164, 140), 0.4)
            paint_pixel(rows, x, y, shift(col, grain + rng.randint(-4, 4)))
    return rows


def feather(rng: random.Random) -> Grid:
    """Paint speckled brown-cream wild bird plume with central pale rachis."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            if abs(x - 16) <= 1:
                col = (228, 218, 198)
            else:
                barb = 8 if ((x + y * 2) % 4 == 0) else -6
                base = (158, 128, 92) if y < 20 else (208, 194, 168)
                col = shift(base, barb)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def antler(rng: random.Random) -> Grid:
    """Paint rugged weathered stag antler with longitudinal bone grooves."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            ridge = 10 if (x % 3 == 0) else -8
            base = blend_rgb((138, 114, 86), (206, 192, 164), y / (SIZE - 1))
            paint_pixel(rows, x, y, shift(base, ridge + rng.randint(-5, 5)))
    return rows


def bone_meal(rng: random.Random) -> Grid:
    """Paint chalky warm-ivory ground bone meal distinct from cool blue-white salt."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            speck = rng.choice(
                ((234, 226, 206), (218, 208, 186), (202, 190, 166), (242, 236, 220))
            )
            paint_pixel(rows, x, y, shift(speck, rng.randint(-4, 4)))
    return rows


def bow_wood(rng: random.Random) -> Grid:
    """Paint flexible oiled dark yew/walnut bow stave wood with organic flowing grain."""
    field = periodic_field(rng, ((8, 0.9), (4, 0.45), (2, 0.2)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            wave = math.sin((x * 0.85) + field[y][x] * 2.2)
            streak = round(wave * 8.0)
            col = blend_rgb((92, 58, 32), (144, 98, 56), 0.5 + 0.32 * field[y][x])
            # Faint longitudinal growth-ring line along the stave center.
            if x in (11, 20) and (y % 5) != 0:
                col = blend_rgb(col, (68, 42, 22), 0.32)
            paint_pixel(rows, x, y, shift(col, streak + rng.randint(-4, 4)))
    return rows


def bow_tip(rng: random.Random) -> Grid:
    """Paint carved bow limb tip transitioning into a dark horn nock with string groove notch."""
    rows = bow_wood(rng)
    for y in range(SIZE):
        for x in range(SIZE):
            # Upper end (v near 0) carries dark antler/horn cap and notched groove on +Z (u near 0).
            if y < 11:
                col = blend_rgb((72, 62, 52), (138, 126, 108), (11 - y) / 14.0)
                if 5 <= y <= 8 and x < 14:
                    col = (44, 34, 26)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
            elif y == 11:
                paint_pixel(rows, x, y, (64, 46, 30))
    return rows


def arrow_shaft(rng: random.Random) -> Grid:
    """Paint straight horizontal ash/birch wood grain for arrow shafts running along Z."""
    rows = blank_canvas()
    for y in range(SIZE):
        grain = 7 if (y % 4 == 0) else (-6 if y % 4 == 2 else 0)
        base = blend_rgb(
            (138, 106, 68), (186, 152, 104), 0.5 + 0.3 * math.sin(y * 0.45)
        )
        for x in range(SIZE):
            paint_pixel(rows, x, y, shift(base, grain + rng.randint(-4, 4)))
    return rows


def arrow_head(rng: random.Random) -> Grid:
    """Paint a flaked dark flint broadhead pointing right (-Z) on a transparent canvas."""
    rows = blank_canvas()
    for y in range(SIZE):
        dy = abs(y - 15.5)
        for x in range(SIZE):
            if x < 9:
                # Sinew/cord lashing collar binding flint to wooden shaft.
                if dy <= 4.5:
                    col = CORD_LIGHT if (x + y) % 3 == 0 else CORD_MID
                    if x in (0, 8):
                        col = CORD_DARK
                    paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
            else:
                # Leaf-shaped knapped flint point tapering cleanly to x=31.
                t = (x - 9) / 22.0
                half_w = 11.5 * ((1.0 - t) ** 0.78)
                if dy <= half_w:
                    edge = half_w - dy
                    col = (84, 88, 96) if (x + y * 2) % 5 else (106, 110, 118)
                    if edge < 1.8:
                        col = (148, 154, 160) if y < 16 else (62, 66, 72)
                    elif dy < 2.2:
                        col = (122, 126, 134)
                    paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def arrow_fletch(rng: random.Random) -> Grid:
    """Paint mirrored upper (v=0..16) and lower (v=16..32) swept feather vanes.

    Upper vane sits on bottom quill edge y=15; lower vane mirrors it onto top quill edge y=16.
    """
    rows = blank_canvas()
    half = SIZE // 2
    for dy in range(half):
        for x in range(SIZE):
            # Taper softly at the rear nock (x near 0..4), tallest around x=5, sweep forward to x=31 (-Z).
            t = x / 31.0
            if t < 0.16:
                height = 12.5 * ((t / 0.16) ** 0.55)
            else:
                height = 12.5 * ((1.0 - (t - 0.16) / 0.84) ** 0.78)
            # dy=0 is the quill edge touching the wooden shaft; dy grows outward toward vane crest.
            if dy <= height:
                if dy <= 1:
                    col = (224, 212, 188)
                elif (x - dy) % 6 in (0, 1):
                    col = (122, 92, 62)
                elif (x - dy) % 6 == 2:
                    col = (214, 200, 170)
                else:
                    col = (176, 150, 114)
                jitter = rng.randint(-5, 5)
                paint_pixel(
                    rows, x, half - 1 - dy, shift(col, jitter)
                )  # upper vane [0..16)
                paint_pixel(
                    rows, x, half + dy, shift(col, jitter)
                )  # lower vane [16..32)
    return rows


def bow_string(rng: random.Random) -> Grid:
    """Paint muted pale flax bowstring cord that reads thinner than bright white against foliage."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            twist = 6 if (x + y) % 3 == 0 else -5
            paint_pixel(
                rows,
                x,
                y,
                shift((162, 152, 134), twist + rng.randint(-3, 3)),
            )
    return rows


def rope(rng: random.Random) -> Grid:
    """Paint braided diagonal hemp/flax rope strands."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            twist = (x + y) % 6
            if twist in (0, 5):
                col = CORD_DARK
            elif twist in (1, 4):
                col = CORD_MID
            else:
                col = CORD_LIGHT
            # Subtle fiber break lines across strand direction.
            if (x - y) % 7 == 0:
                col = blend_rgb(col, CORD_DARK, 0.28)
            paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
    return rows


def shield_wood(rng: random.Random) -> Grid:
    """Paint vertical split-plank shield face with weathered oak seams and subtle boss shadow."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            seam = x in (0, 8, 16, 24)
            grain = round(math.sin((x + field[y][x] * 2.0) * 1.4) * 6.0)
            col = blend_rgb(TIMBER_DARK, TIMBER_LIGHT, 0.5 + 0.35 * field[y][x])
            if seam:
                col = blend_rgb(col, TIMBER_DARK, 0.65)
            elif x in (1, 9, 17, 25):
                col = shift(col, 10)
            # Subtle darker weathering along lower and outer plank margins.
            edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
            if edge <= 2:
                col = blend_rgb(col, TIMBER_DARK, 0.28)
            paint_pixel(rows, x, y, shift(col, grain + rng.randint(-4, 4)))
    return rows


def shield_back(rng: random.Random) -> Grid:
    """Paint darker inner plank backing with two horizontal wooden bracing battens."""
    rows = blank_canvas()
    field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
    for y in range(SIZE):
        batten = 6 <= y <= 9 or 22 <= y <= 25
        for x in range(SIZE):
            if batten:
                col = blend_rgb(TIMBER_DARK, TIMBER_MID, 0.52 + 0.3 * field[y][x])
                if y in (6, 9, 22, 25):
                    col = blend_rgb(col, TIMBER_DARK, 0.45)
            else:
                col = blend_rgb((66, 44, 24), (104, 70, 40), 0.5 + 0.3 * field[y][x])
                if x in (8, 16, 24):
                    col = blend_rgb(col, (48, 32, 18), 0.6)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    for px, py in ((6, 7), (25, 7), (6, 23), (25, 23)):
        paint_pixel(rows, px, py, TIMBER_HEART)
    return rows


def shield_rim(rng: random.Random) -> Grid:
    """Paint tight cord-whipped wooden rim wrapping the shield edge."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            cord = (x + y) % 4 < 2
            col = blend_rgb(CORD_DARK, CORD_LIGHT, 0.72 if cord else 0.18)
            if y in (0, 31):
                col = blend_rgb(col, CORD_DARK, 0.42)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def beeswax(rng: random.Random) -> Grid:
    """Paint smooth pale warm-yellow pressed beeswax cake with soft moulded bevel."""

    def touch(col: RGB, x: int, y: int) -> RGB:
        """Darken the rim of the cake and light the ridge inside it."""
        edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
        if edge <= 2:
            return blend_rgb(col, WAX_DARK, 0.45)
        if edge == 3 and (x < 18 or y < 18):
            return blend_rgb(col, WAX_LIGHT, 0.45)
        return col

    return mottled(
        rng, WAX_DARK, WAX_LIGHT, 0.48, 0.26, ((8, 0.6), (4, 0.35)), 3, touch
    )


def rod_wood(rng: random.Random) -> Grid:
    """Paint peeled hazel/ash fishing rod wood with vertical grain and natural twig knots."""
    knots = ((11.0, 9.0, 2.8, 4.2), (21.0, 23.0, 2.4, 3.6))

    def touch(col: RGB, x: int, y: int) -> RGB:
        """Add vertical grain fibers and weathered branch knot scars."""
        grain = 8 if x % 3 == 0 else (-7 if x % 5 == 0 else 0)
        out = shift(col, grain)
        for kx, ky, rx, ry in knots:
            dist = math.hypot((x - kx) / rx, (y - ky) / ry)
            if dist < 0.72:
                out = blend_rgb((56, 36, 18), (94, 62, 34), dist / 0.72)
            elif dist < 1.25:
                out = blend_rgb(out, ROD_WOOD_DARK, 0.55 * (1.25 - dist) / 0.53)
        return out

    return mottled(
        rng, ROD_WOOD_DARK, ROD_WOOD_LIGHT, 0.48, 0.3, ((8, 0.65), (4, 0.4)), 4, touch
    )


def rod_ring(rng: random.Random) -> Grid:
    """Paint a delicate brass/cord line guide ring; u=0 (+Z) whips to shaft, u=31 (-Z) protrudes forward."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Left side (x <= 10, +Z) attaches tightly to the rod shaft with hemp whipping.
            if x <= 10 and 9 <= y <= 22:
                col = CORD_LIGHT if (x + y) % 3 == 0 else CORD_MID
                if y in (9, 22):
                    col = CORD_DARK
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
            else:
                # Hollow brass loop centered around (20, 16), protruding forward (-Z).
                d = math.hypot((x - 20.5) / 8.5, (y - 16.0) / 9.2)
                if 0.60 <= d <= 1.0:
                    col = (196, 166, 102) if y < 16 else (132, 104, 58)
                    paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
                elif 10 <= x <= 19 and 13 <= y <= 18:
                    # Thin wire leg connecting loop seamlessly back into hemp whipping.
                    paint_pixel(rows, x, y, shift((152, 126, 76), rng.randint(-4, 4)))
    return rows


def float_cork(rng: random.Random) -> Grid:
    """Paint warm finely-speckled natural cork texture (avoiding large dark spots when cropped)."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Even organic speckle pattern so even a 6x4 world-projected box face reads as cork.
            pore = (x * 7 + y * 13) % 11 == 0
            bright = (x * 5 + y * 9) % 13 == 0
            if pore:
                col = blend_rgb(CORK_DARK, (98, 72, 42), 0.35)
            elif bright:
                col = CORK_LIGHT
            else:
                col = blend_rgb(CORK_MID, CORK_LIGHT, 0.35 if (x + y) % 2 == 0 else 0.0)
            paint_pixel(rows, x, y, shift(col, rng.randint(-7, 7)))
    return rows


def float_red(rng: random.Random) -> Grid:
    """Paint weathered matte oxide-vermilion bobber top cap with subtle contrast."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = blend_rgb(
                FLOAT_RED_MID, FLOAT_RED_LIGHT, 0.35 if (x + y) % 3 == 0 else 0.0
            )
            if y % 4 == 3:
                col = blend_rgb(col, FLOAT_RED_DARK, 0.3)
            paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
    return rows


def simple_bow_icon(rng: random.Random) -> Grid:
    """Paint a crisp native 32x32 recurve bow icon with contrasting cord grip and taut flax string."""
    pixels: dict[tuple[int, int], RGB] = {}

    def put(x: int, y: int, col: RGB) -> None:
        """Record a pixel inside the 32x32 icon bounds."""
        if 0 <= x < SIZE and 0 <= y < SIZE:
            pixels[x, y] = col

    # Sweeping recurve stave from y=2 to y=29 (arch left, tips gracefully flicked right).
    for i in range(96):
        t = i / 95.0
        y = 2.0 + t * 27.0
        s = (t - 0.5) * 2.0
        arch = 11.2 * (1.0 - s * s)
        recurve = 3.0 * (((abs(s) - 0.72) / 0.28) ** 2) if abs(s) > 0.72 else 0.0
        cx = 16.5 - arch + recurve
        is_grip = 0.36 <= t <= 0.64
        thickness = 2.1 if is_grip else (1.8 - 0.85 * abs(s))
        for ox in (-1, 0, 1):
            px = round(cx + ox * thickness * 0.52)
            py = round(y)
            if is_grip:
                # High-contrast pale hemp/tan wrap so grip reads clearly at hotbar scale.
                col = (
                    (206, 182, 132)
                    if (px + py) % 2 == 0
                    else (148, 122, 78)
                    if ox <= 0
                    else (104, 82, 48)
                )
            elif py <= 4 or py >= 27:
                col = (144, 132, 112) if ox <= 0 else (76, 66, 54)
            else:
                col = (
                    (172, 124, 72)
                    if ox < 0
                    else (126, 82, 44)
                    if ox == 0
                    else (88, 56, 30)
                )
            put(px, py, col)

    # Taut vertical flax string joining upper and lower horn grooves.
    for y in range(4, 28):
        put(22, y, (218, 208, 184) if y % 2 == 0 else (186, 176, 150))

    return outlined(pixels, rng)


def fishing_rod_icon(rng: random.Random) -> Grid:
    """Paint a crisp native 32x32 arched fishing rod icon with rings, line, and cork/red bobber."""
    pixels: dict[tuple[int, int], RGB] = {}

    def put(x: int, y: int, col: RGB) -> None:
        """Record a pixel inside the 32x32 icon bounds."""
        if 0 <= x < SIZE and 0 <= y < SIZE:
            pixels[x, y] = col

    # Graceful curved hazel rod from bottom-left (3, 28) arching up-right to tip (25, 3).
    for i in range(96):
        t = i / 95.0
        x = 3.0 + 22.0 * t
        y = 28.0 - 25.0 * (t**0.72) - 1.5 * math.sin(t * math.pi)
        px, py = round(x), round(y)
        is_grip = t < 0.24
        thickness = 1 if t < 0.45 else 0
        for d in range(-thickness, thickness + 1):
            qx, qy = px, py + d
            if is_grip:
                col = (
                    (206, 182, 132)
                    if (qx + qy) % 2 == 0
                    else (138, 112, 72)
                    if d <= 0
                    else (98, 76, 46)
                )
            else:
                col = (
                    ROD_WOOD_LIGHT
                    if d < 0
                    else ROD_WOOD_MID
                    if d == 0
                    else ROD_WOOD_DARK
                )
            put(qx, qy, col)
        if i in (44, 68, 84):
            put(px + 1, py + 2, (196, 166, 98))

    # Taut pale flax fishing line dropping from rod tip (25, 3) down to cork bobber.
    for y in range(4, 19):
        put(25, y, (218, 210, 190) if y % 2 == 0 else (190, 182, 162))

    # Small red-and-cork bobber cleanly lifted above bottom margin (x=25, y=19..24).
    put(25, 19, (232, 224, 204))
    for x in (24, 25, 26):
        put(x, 20, FLOAT_RED_LIGHT if x == 24 else FLOAT_RED_MID)
        put(x, 21, FLOAT_RED_MID if x <= 25 else FLOAT_RED_DARK)
        put(x, 22, CORK_LIGHT if x == 24 else CORK_MID)
        put(x, 23, CORK_MID if x <= 25 else CORK_DARK)
    put(25, 24, ROD_WOOD_DARK)
    put(25, 25, (176, 182, 186))
    put(24, 26, (176, 182, 186))
    put(23, 25, (206, 212, 216))

    return outlined(pixels, rng)


COMPOST_PALETTE: dict[str, RGB] = {
    # Soybean (warm olive-tan plump beans with dark hilum)
    "s": (184, 158, 86),
    # Ash (cool pale silver-grey with charcoal flecks)
    ";": (162, 162, 164),
    "?": (208, 208, 210),
    ".": (98, 98, 104),
    # Compost (rich dark humus with tiny golden straw specks)
    ",": (72, 52, 36),
    "/": (48, 34, 24),
    "<": (106, 78, 52),
}

COMPOST_ICONS: dict[str, Sprite] = {
    # Handful of dark crumbly humus compost flecked with pale golden straw bits.
    "compost": (
        1,
        5,
        [
            "    <,s,",
            "   ,<,,<,",
            "  ,/,<,,/,",
            " ,<,s,/,<,/",
            ",/,,,,/,,<,/",
            " /////////,",
            "  ////////",
        ],
    ),
    # Fluffy low drift of cool pale silver-grey wood ash with dark cinders.
    "ash": (
        1,
        6,
        [
            "    ;?;?",
            "  ;??.;??;",
            " ;??;??.;?;",
            ".;?;??;;?.?;",
            ".;.;;;;.;;..",
            " ..........",
        ],
    ),
}


CLOTHES_PALETTE: dict[str, RGB] = {
    # Unbleached flax linen fabric.
    "f": (224, 216, 194),
    "F": (244, 238, 222),
    "w": (184, 174, 148),
    "u": (146, 136, 114),
    "k": (110, 96, 76),  # hemp cord / seam
    # Shaggy reed rainwear (dry grass + reeds + dark cord).
    "r": (178, 150, 86),
    "R": (214, 188, 114),
    "y": (234, 212, 136),
    "n": (132, 106, 52),
    "b": (96, 72, 36),
}

CLOTHES_ICONS: dict[str, Sprite] = {
    # Coarse unbleached flax tunic with laced V-neck and subtle horizontal linen slub.
    "flax_shirt": (
        1,
        2,
        [
            "   ffkfkff    ",
            "  FFfFkfFFF   ",
            " fFFfukuFFff  ",
            "fFFfwwwwwfFFf ",
            "ffw fffff wff ",
            "uu  fFFff  uu ",
            "    fwwff     ",
            "    fffff     ",
            "    ffwwf     ",
            "    fFFff     ",
            "    uwuwu     ",
        ],
    ),
    # Flax trousers with hemp drawstring waist and folded cuffs.
    "flax_trousers": (
        3,
        2,
        [
            "  kkkkkk  ",
            " FffwwffF ",
            " ffFwwFff ",
            " fffFFfff ",
            " fff  fff ",
            " fww  wwf ",
            " fff  fff ",
            " ffF  Fff ",
            " wff  ffw ",
            " fff  fff ",
            " uuu  uuu ",
            " www  www ",
        ],
    ),
    # Layered reed coat (mino): wide-shouldered shaggy thatch cape with jagged uneven hem.
    "reed_coat": (
        1,
        1,
        [
            "    bkkkkb    ",
            "   rRRyRRrr   ",
            "  rRyrRrRyRr  ",
            " nrRrrnrrRrrn ",
            "rbnbbbbbbbbnbr",
            "yRrRyRrRyRrRyR",
            "rRrrnrrnrrnrrR",
            "n rRrrRrrRrr n",
            "  RyrRyrRyrR  ",
            "  rnr nrn nr  ",
            "  r nr rnr r  ",
            "   n   r  n   ",
            "       n      ",
        ],
    ),
    # Shaggy tiered reed leggings with hemp knee ties and uneven hanging straw ends.
    "reed_leggings": (
        2,
        1,
        [
            "  bkkkkkkb  ",
            " rRRyrRyRRr ",
            " nRrrnrrRrn ",
            " bbb bb bbb ",
            " rRr    rRr ",
            " yRr    Rry ",
            " nrn    nrn ",
            " bkb    bkb ",
            " Rry    yrR ",
            " rnr    rnr ",
            " n r    r n ",
            " r        n ",
            "   n        ",
        ],
    ),
}


HUNT_PALETTE: dict[str, RGB] = {
    "d": (86, 58, 34),  # dark hide / wood
    "m": (132, 92, 56),  # mid hide / wood
    "l": (170, 128, 84),  # lit hide / wood
    "f": (208, 192, 162),  # pale fur trim / bone highlight
    "b": (228, 220, 198),  # ivory bone / feather shaft
    "g": (176, 164, 140),  # shaded bone / flint
    "t": (244, 236, 206),  # tallow fat bright
    "y": (214, 194, 148),  # tallow fat shade
    "s": (222, 210, 178),  # bowstring / cord
    "k": (96, 100, 106),  # arrow flint tip
    "w": (246, 248, 248),  # flint glint / crisp highlight
    "a": (152, 128, 96),  # antler mid
    "A": (212, 198, 170),  # antler tip
    "p": (162, 132, 96),  # feather mid
    "P": (110, 84, 56),  # feather bar
}

HUNT_ICONS: dict[str, Sprite] = {
    "raw_hide": (
        1,
        2,
        [
            "  fl      lf  ",
            " flmmlmmmlmmf ",
            " lmmmddddmmml ",
            "  lmmddmmmml  ",
            "  fmmmmmmmmf  ",
            "  lmmddddmml  ",
            "  lmmmmmmmml  ",
            " flmmddmmmmlf ",
            "  fllmmmmlff  ",
            "  fl      lf  ",
        ],
    ),
    "fat": (
        2,
        2,
        [
            "    ttt     ",
            "  tttttty   ",
            " tttwtttyy  ",
            " tttttyyyyy ",
            " ttttyyyyyt ",
            "  tyyyyyyy  ",
            "  yyyyyyy   ",
            "    yyy     ",
        ],
    ),
    "bone": (
        1,
        1,
        [
            "          bb ",
            "         bbbg",
            "         bbgg",
            "        bbg  ",
            "       bbg   ",
            "      bbg    ",
            "     bbg     ",
            "    bbg      ",
            "   bbg       ",
            " ggbb        ",
            " gbbb        ",
            "  bb         ",
        ],
    ),
    "feather": (
        2,
        1,
        [
            "         pbb",
            "        ppb ",
            "       pPb  ",
            "      ppbb  ",
            "     pPPb   ",
            "    ppPb    ",
            "   pPbb     ",
            "   ppb      ",
            "  ppb       ",
            "  b         ",
            " b          ",
            "b           ",
        ],
    ),
    "antler": (
        1,
        1,
        [
            "A         A  ",
            " A   A   A   ",
            " a   a  Aa   ",
            " aa  a  a    ",
            "  aa aa a    ",
            "   aaaaa     ",
            "    aaa      ",
            "     aa      ",
            "     aa      ",
            "      d      ",
            "     ddd     ",
        ],
    ),
    "bone_meal": (
        2,
        4,
        [
            "     bb     ",
            "   bbbbbb   ",
            "  bbbggbbb  ",
            " bbbgbbgbbb ",
            "bbbbbgbbbbbb",
            "bggbbbbbbggb",
            " gggggggggg ",
        ],
    ),
    "arrow": (
        1,
        1,
        [
            "           wk",
            "          wkk",
            "         llkk",
            "        lm   ",
            "       lm    ",
            "      lm     ",
            "     lm      ",
            "    lm       ",
            "   pm        ",
            "  ppP        ",
            " pP          ",
            "p            ",
        ],
    ),
    "hide_coat": (
        1,
        1,
        [
            "   ff  ff   ",
            " llffmmffll ",
            "lllmmmmmmlll",
            "dl mmsmmm ld",
            "dl mmsmmm ld",
            "ff mmmmmM ff".replace("M", "m"),
            "   mmmmmm   ",
            "   ffllff   ",
            "   f f f    ",
        ],
    ),
}


FARMYARD_PALETTE: dict[str, RGB] = {
    # Hemp rope / cord lashing.
    "r": CORD_MID,
    "R": CORD_LIGHT,
    "d": CORD_DARK,
    # Manure lump + straw flecks.
    "u": (96, 70, 44),
    "U": (66, 46, 28),
    "v": (122, 92, 60),
    "g": (192, 166, 94),
    # Split-wood slats for armour and shield.
    "w": TIMBER_MID,
    "W": TIMBER_LIGHT,
    "b": TIMBER_DARK,
    "h": TIMBER_HEART,
}

FARMYARD_ICONS: dict[str, Sprite] = {
    # Coiled hemp/flax rope bound tightly across the center loop.
    "rope": (
        2,
        2,
        [
            "   rRRRrr   ",
            " rRdRRRRdRr ",
            "rRdr    rdRr",
            "Rd  dRRd  dR",
            "rR dR  Rd Rr",
            "dr Rd  dR rd",
            "rR dR  Rd Rr",
            "Rd  rRRr  dR",
            "rRdr    rdRr",
            " rRddddrRr  ",
            "   drrrrd   ",
        ],
    ),
    # Dry fibrous brown manure pat laced with tiny pale straw flecks.
    "manure": (
        2,
        4,
        [
            "    vuvv    ",
            "  vvuguvvu  ",
            " vuuuuuguuu ",
            "vUguuUuuugUv",
            "UuUUuuuUUuUU",
            " UuUuUguUuU ",
            "  UUUUUUUU  ",
        ],
    ),
    # Split-wood slat cuirass bound horizontally with hemp cord and shoulder straps.
    "wooden_armor": (
        2,
        1,
        [
            "  rR    Rr  ",
            "  bW    Wb  ",
            "  bW    Wb  ",
            " bWwWbbWwWb ",
            " bwWhwwhWwb ",
            " brrrrrrrrb ",
            " bwWhwwhWwb ",
            " bwWhwwhWwb ",
            " bddddddddb ",
            " bwWhwwhWwb ",
            " bWwWhhwWWb ",
            "  bWbwbwWb  ",
        ],
    ),
    # Round-ish plank shield with cord-bound rim and raised wooden boss.
    "wooden_shield": (
        2,
        1,
        [
            "   rRRRRr   ",
            " rRwWbWwWRr ",
            "rRwWbWhWwWRr",
            "RbwWbWwWwbWR",
            "RbwWbhhWwbWR",
            "RbwWWhhWwbWR",
            "RbwWbWwWwbWR",
            "RbwWbWwWwbWR",
            "rRwWbWwWwWRr",
            " rRwWbWwWRr ",
            "  dRrrrrRd  ",
            "   dddddd   ",
        ],
    ),
}


WILD_PALETTE: dict[str, RGB] = {
    # Pale yellow beeswax cake.
    "w": WAX_MID,
    "W": WAX_LIGHT,
    "v": WAX_DARK,
    # Fishing rod (bent stick, flax cord, bone hook).
    "p": ROD_WOOD_MID,
    "P": ROD_WOOD_LIGHT,
    "u": ROD_WOOD_DARK,
    "n": (214, 206, 188),
    "o": (232, 226, 206),
}

WILD_ICONS: dict[str, Sprite] = {
    # Moulded pale yellow beeswax cake resting slightly angled.
    "beeswax": (
        2,
        4,
        [
            "   WWWWWW",
            "  WWWWWwWW",
            " WWWWWWWwwv",
            " wWWwWWWWvv",
            " vwwwwwwwvv",
            " vwwwwwwwv",
            "  vvvvvvv",
        ],
    ),
}


def build(out: Output) -> None:
    """Collect the materials, tools and clothes."""
    out.paint(
        f"{TEXTURES}/item3d",
        "hunting_item3d",
        {
            "raw_hide": raw_hide,
            "fat": fat,
            "bone": bone,
            "feather": feather,
            "antler": antler,
            "bone_meal": bone_meal,
            "bow_wood": bow_wood,
            "bow_tip": bow_tip,
            "bow_string": bow_string,
            "arrow_shaft": arrow_shaft,
            "arrow_head": arrow_head,
            "arrow_fletch": arrow_fletch,
        },
    )
    out.paint(
        f"{TEXTURES}/item3d",
        "husbandry_item3d",
        {
            "rope": rope,
            "shield_wood": shield_wood,
            "shield_back": shield_back,
            "shield_rim": shield_rim,
        },
    )
    out.paint(
        f"{TEXTURES}/item3d",
        "ecology_item3d",
        {
            "beeswax": beeswax,
            "rod_wood": rod_wood,
            "rod_ring": rod_ring,
            "float_cork": float_cork,
            "float_red": float_red,
        },
    )
    out.paint(
        f"{TEXTURES}/item",
        "gear_icons32",
        {
            "simple_bow": simple_bow_icon,
            "fishing_rod": fishing_rod_icon,
        },
    )
    out.icons(COMPOST_ICONS, COMPOST_PALETTE)
    out.icons(CLOTHES_ICONS, CLOTHES_PALETTE)
    out.icons(HUNT_ICONS, HUNT_PALETTE)
    out.icons(FARMYARD_ICONS, FARMYARD_PALETTE)
    out.icons(WILD_ICONS, WILD_PALETTE)
