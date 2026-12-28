"""Paint food and its ingredients: textures of the held models, and the inventory icons."""

from __future__ import annotations

import math
import random

from blocks.hives import (
    COMB_CELL_DARK,
    HONEY_DARK,
    HONEY_GLINT,
    HONEY_LIGHT,
    HONEY_MID,
    WAX_DARK,
    WAX_LIGHT,
    WAX_MID,
)
from blocks.pens import EGG_CREAM, EGG_SHADE, EGG_SPECK, egg_shell
from blocks.workbenches import FLOUR_DUST
from canvas import (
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
from pottery import CLAY_FIRED_BASE, CLAY_FIRED_DARK

# Fired terracotta of bowls and crocks
BOWL_SHADE: RGB = CLAY_FIRED_DARK
BOWL_MID: RGB = CLAY_FIRED_BASE
BOWL_LIGHT: RGB = (208, 136, 78)

MILK_HI: RGB = (246, 244, 236)
MILK_MID: RGB = (232, 228, 214)
MILK_SHADE: RGB = (208, 202, 186)

# River fish tones (silver-olive fresh, browned roasted, pale dry salted).
FISH_BACK_RAW: RGB = (68, 86, 72)
FISH_MID_RAW: RGB = (134, 148, 134)
FISH_BELLY_RAW: RGB = (206, 210, 198)
FISH_DARK_ROAST: RGB = (82, 46, 24)
FISH_MID_ROAST: RGB = (158, 98, 48)
FISH_LIGHT_ROAST: RGB = (204, 144, 78)
FISH_DRY_SALT: RGB = (164, 158, 142)
FISH_FLESH_SALT: RGB = (214, 206, 186)
SALT_CRYSTAL: RGB = (238, 244, 248)


def dough_surface(rng: random.Random) -> Grid:
    """Paint smooth matte cream-buff raw kneaded bread dough."""
    return mottled(
        rng, (202, 178, 128), (236, 218, 172), 0.5, 0.4, ((8, 0.7), (4, 0.4)), 3
    )


def bread_crust(rng: random.Random) -> Grid:
    """Paint rustic baked wheat boule crust with dusty pale flour scoring."""

    def touch(col: RGB, x: int, y: int) -> RGB:
        """Bake the lower edge darker."""
        if y > 24:
            return blend_rgb(col, (112, 62, 26), (y - 24) / 10.0)
        return col

    return mottled(
        rng, (148, 88, 38), (206, 146, 76), 0.5, 0.42, ((8, 0.8), (4, 0.5)), 5, touch
    )


def bread_top(rng: random.Random) -> Grid:
    """Paint scored cross-cut rustic boule top dusted lightly with white flour."""
    rows = bread_crust(rng)
    for y in range(SIZE):
        for x in range(SIZE):
            col = rows[y][x][:3]
            cross = abs(x - 15.5) < 1.8 or abs(y - 15.5) < 1.8
            if cross and 6 <= x <= 25 and 6 <= y <= 25:
                col = (232, 198, 134)
            elif math.hypot(x - 15.5, y - 15.5) < 11.0 and rng.random() < 0.22:
                col = blend_rgb(col, FLOUR_DUST, 0.5)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def oil_cake(rng: random.Random) -> Grid:
    """Paint dense matte compressed golden-brown oil-seed press cake."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = (146, 108, 52) if rng.random() < 0.6 else (112, 82, 38)
            if rng.random() < 0.14:
                col = (196, 162, 88)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def sugar_pile(rng: random.Random) -> Grid:
    """Paint warm sparkling off-white fine granular sugar pile."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = (236, 226, 200) if rng.random() < 0.7 else (216, 202, 174)
            if rng.random() < 0.16:
                col = (252, 248, 234)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def salt_pile(rng: random.Random) -> Grid:
    """Paint stark cool blue-white chunky faceted crystalline salt pile."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Larger 2x2 crystal facets make salt visually coarser than fine sugar.
            cell = (x // 2 + y // 2) % 3
            col = (
                (244, 250, 255)
                if cell == 0
                else (204, 222, 236)
                if cell == 1
                else (226, 238, 248)
            )
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def raw_meat(rng: random.Random) -> Grid:
    """Paint fresh crimson-coral marbled meat with ivory fat streaks."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            v = field[y][x]
            if v > 0.42:
                col = (242, 232, 218)
            elif v < -0.2:
                col = (154, 44, 44)
            else:
                col = (196, 68, 66)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def salted_meat(rng: random.Random) -> Grid:
    """Paint dark cured mahogany salted meat dusted heavily with white salt frost."""

    def touch(col: RGB, x: int, y: int) -> RGB:
        """Scatter two sizes of salt."""
        if rng.random() < 0.17:
            return (232, 240, 246)
        if rng.random() < 0.08:
            return (188, 198, 206)
        return col

    return mottled(
        rng, (92, 34, 30), (144, 62, 56), 0.5, 0.4, ((8, 0.7), (4, 0.5)), 4, touch
    )


def roasted_meat(rng: random.Random) -> Grid:
    """Paint fire-seared amber-mahogany roast meat with caramelized char flecks."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            v = field[y][x]
            if v > 0.45:
                col = (192, 132, 82)
            elif v < -0.28:
                col = (72, 34, 24)
            else:
                col = (132, 64, 40)
            if rng.random() < 0.08:
                col = (46, 24, 18)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def roasted_egg(rng: random.Random) -> Grid:
    """Paint fire-toasted ivory-amber eggshell with soft gradual char and ember mottling."""
    rows = egg_shell(rng)
    field = periodic_field(rng, ((8, 0.7), (4, 0.55), (2, 0.35)))
    for y in range(SIZE):
        for x in range(SIZE):
            col = rows[y][x][:3]
            v = field[y][x]
            # Soft warm roasting blush across shell with gentle scattered scorch flecks.
            toast_t = max(0.0, min(0.75, 0.28 + 0.36 * v))
            col = blend_rgb(col, (176, 128, 76), toast_t)
            if rng.random() < 0.08:
                col = blend_rgb(col, (92, 62, 42), 0.55)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def milk(rng: random.Random) -> Grid:
    """Paint calm creamy off-white fresh milk surface."""
    field = periodic_field(rng, ((8, 0.6), (4, 0.35)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            dist = math.hypot(x - 14.0, y - 13.0) / 16.0
            col = blend_rgb(MILK_HI, MILK_SHADE, min(1.0, dist * 0.55))
            col = blend_rgb(col, MILK_MID, 0.35 + 0.25 * field[y][x])
            paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
    return rows


def honeycomb(rng: random.Random) -> Grid:
    """Paint warm golden hexagonal honeycomb slab texture."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            row_idx = y // 6
            hx = (x + (3 if row_idx % 2 else 0)) % 6
            hy = y % 6
            wall = hx == 0 or hy == 0 or (hy == 5 and hx in (1, 5))
            if wall:
                col = WAX_MID if (hx == 1 or hy == 1) else HONEY_LIGHT
            else:
                col = HONEY_MID if ((x // 6 + row_idx) % 2 == 0) else HONEY_DARK
                if hx == 2 and hy == 2:
                    col = HONEY_GLINT
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def honey(rng: random.Random) -> Grid:
    """Paint thick translucent-looking rich amber honey surface with warm gloss."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            dist = math.hypot(x - 13.0, y - 12.0) / 16.0
            col = blend_rgb(HONEY_LIGHT, HONEY_DARK, min(1.0, dist * 0.65))
            col = blend_rgb(col, HONEY_MID, 0.35 + 0.25 * field[y][x])
            if dist < 0.25 and x < 15 and y < 14:
                col = blend_rgb(col, HONEY_GLINT, 0.55 * (1.0 - dist / 0.25))
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def fish_scales(
    rng: random.Random,
    back: RGB,
    mid: RGB,
    belly: RGB,
    *,
    roasted: bool = False,
    salted: bool = False,
) -> Grid:
    """Paint side scales of a river fish with dorsal-to-belly countershading."""
    rows = blank_canvas()
    for y in range(SIZE):
        t = y / (SIZE - 1)
        for x in range(SIZE):
            if t < 0.35:
                base = blend_rgb(back, mid, t / 0.35)
            else:
                base = blend_rgb(mid, belly, (t - 0.35) / 0.65)
            # Overlapping scale arcs.
            sx = (x + (2 if (y // 3) % 2 else 0)) % 4
            sy = y % 3
            if sx == 0 or sy == 0:
                base = shift(base, -10)
            elif sx == 2 and sy == 1:
                base = shift(base, 8)
            # Crisp charred diagonal grill stripes.
            if roasted and (x + y // 2) % 9 in (0, 1):
                base = blend_rgb(base, (44, 24, 14), 0.72)
            # Pale dry crust with crisp white salt crystals.
            if salted and rng.random() < 0.14:
                base = SALT_CRYSTAL
            paint_pixel(rows, x, y, shift(base, rng.randint(-4, 4)))
    # Subtle gill line and dark fish eye near left/front edge for 3D legibility.
    for y in range(8, 24):
        paint_pixel(rows, 8, y, shift(back, -18))
    paint_pixel(rows, 4, 12, (28, 26, 24))
    paint_pixel(rows, 5, 12, (28, 26, 24))
    paint_pixel(rows, 4, 11, (220, 224, 222) if not roasted else (140, 116, 86))
    return rows


def fish_raw_side(rng: random.Random) -> Grid:
    """Paint fresh silver-olive river fish side scales."""
    return fish_scales(rng, FISH_BACK_RAW, FISH_MID_RAW, FISH_BELLY_RAW)


def fish_roasted_side(rng: random.Random) -> Grid:
    """Paint browned roasted river fish side with dark grill marks."""
    return fish_scales(
        rng, FISH_DARK_ROAST, FISH_MID_ROAST, FISH_LIGHT_ROAST, roasted=True
    )


def fish_salted_side(rng: random.Random) -> Grid:
    """Paint split, dried, pale salted river fish frosted with salt crystals."""
    return fish_scales(
        rng, FISH_DRY_SALT, FISH_FLESH_SALT, (228, 222, 204), salted=True
    )


MEAL_PALETTE: dict[str, RGB] = {
    # Carrot
    "O": (244, 152, 68),
    "g": (86, 132, 62),
    "G": (122, 168, 86),
    # Grain & grain seeds (warm amber wheat berries / pale buff mound)
    "w": (214, 164, 62),
    "Y": (246, 232, 184),
    # Terracotta bowl & meals
    "c": BOWL_MID,
    "C": BOWL_LIGHT,
    "a": BOWL_SHADE,
    "i": (82, 46, 28),
    # Stew (rich brown broth + bright carrot chunks + green herbs)
    "j": (114, 62, 34),
    "J": (146, 86, 48),
    # Soup (bright golden clear broth + grain + green)
    "p": (216, 178, 66),
    "P": (244, 216, 112),
    # Porridge (creamy ivory-oat + toasted specks)
    "q": (218, 202, 168),
    "Q": (242, 232, 204),
    # Compote (deep ruby-plum berry stew + pale gloss)
    "l": (132, 36, 62),
    "L": (184, 58, 86),
    "x": (84, 22, 44),
    "X": (226, 134, 154),
}

MEAL_ICONS: dict[str, Sprite] = {
    # Empty terracotta bowl: wide shallow curve with dark hollow interior.
    "bowl": (
        1,
        4,
        [
            "  CCccccccCC",
            " CaaiiiiiiaaC",
            "CaaaiiiiiiaaaC",
            "CCaaiiiiiiaaCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
    # Meal 1: hearty dark-brown vegetable stew with bright orange carrot chunks & herbs.
    "meal_stew": (
        1,
        3,
        [
            "     G  O",
            "  CCjjOjjjCC",
            " CjJOjgjJjOjC",
            "CJjjjjJOOjJjJC",
            "CCjOjJjjgjjjCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
    # Meal 2: bright golden clear soup with pale grain flecks & green herbs.
    "meal_soup": (
        1,
        3,
        [
            "      g",
            "  CCPPpppPCC",
            " CpPgpYYpPpC",
            "CPppOpPpYpgPPC",
            "CCpPpPpPppPpCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
    # Meal 3: creamy ivory-oat porridge with toasted golden grain speckles.
    "meal_porridge": (
        1,
        3,
        [
            "     QQQQ",
            "  CCQqwQQqCC",
            " CqQQqQqwQQqC",
            "CQqQqwQQQqQqQC",
            "CCqQQqqQqwqqCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
    # Meal 4: glossy deep ruby-plum fruit compote with berry pulp highlights.
    "meal_compote": (
        1,
        3,
        [
            "      X",
            "  CCllLllxCC",
            " ClLXLlxlLLlC",
            "CLllxLLlXllLLC",
            "CClLxLllLlxlCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
}


PANTRY_PALETTE: dict[str, RGB] = {
    # Soybean (warm olive-tan plump beans with dark hilum)
    "s": (184, 158, 86),
    # Pumpkin (rich ribbed harvest orange + woody stem)
    "k": (96, 74, 42),
    # Pumpkin seeds (wide flat cream-ivory ovals with cool buff border)
    "m": (222, 208, 176),
    "M": (248, 242, 222),
    "n": (166, 148, 116),
    # Sunflower seeds (elongated black teardrop with bright white vertical stripes)
    "w": (236, 238, 242),
    # Beet seeds (bumpy russet-brown gnarled clusters)
    "d": (92, 54, 34),
    # Potato & roasted potato
    "x": (116, 68, 34),
    "X": (166, 108, 54),
    "v": (74, 42, 24),
    # Corn, roasted corn & corn seeds
    "Y": (248, 218, 96),
    "c": (76, 46, 24),
    # Grain ears & dough & bread
    "f": (232, 224, 204),
    "F": (250, 246, 234),
    "j": (186, 174, 152),
    "D": (226, 202, 152),
    "i": (192, 166, 114),
    # Bread crust
    "R": (196, 134, 68),
    "1": (164, 98, 42),
    "2": (116, 64, 28),
    "3": (226, 174, 106),
    # Terracotta bowl / oil / oil-cake
    "4": BOWL_MID,
    "5": BOWL_LIGHT,
    "6": BOWL_SHADE,
    "7": (244, 204, 88),
    "8": (208, 154, 40),
    "9": (146, 106, 46),
    # Sugar (warm fine sparkling off-white) vs Salt (stark cool blue-white chunky crystals)
    "0": (240, 232, 212),
    "#": (236, 246, 255),
    "$": (190, 212, 228),
    "%": (148, 172, 192),
    # Meat (raw coral-crimson with ivory fat vs cured deep mahogany with salt frost)
    "^": (192, 68, 66),
    "&": (226, 112, 104),
    "*": (128, 36, 38),
    "+": (124, 44, 40),
    "-": (158, 72, 66),
    "=": (82, 26, 26),
    # Pickles (olive-emerald jarred slices)
    "~": (106, 146, 74),
    "`": (146, 184, 98),
    ":": (70, 102, 48),
    # Jam & cloth-tied crock
    ">": (142, 24, 52),
    "[": (196, 48, 74),
    "]": (88, 16, 34),
    "{": (246, 164, 176),
    "}": (222, 186, 128),
    # Flour burlap sack (warm brown woven cloth)
    "Q": (182, 138, 88),
    "W": (144, 102, 60),
    "U": (106, 72, 42),
    "V": (72, 46, 28),
    # Coarse sugar crystal blocks (crisp white with cool faceted shading)
    "E": (255, 255, 255),
    "H": (236, 242, 248),
    "I": (194, 210, 226),
    "J": (142, 164, 188),
}

PANTRY_ICONS: dict[str, Sprite] = {
    # Open small warm-brown burlap sack with cream-white flour mounded at the mouth.
    "flour": (
        3,
        2,
        [
            "   FFFF   ",
            "  FFffFj  ",
            " QFjffjWU ",
            " QQQWWQUU ",
            "  VUUUUV  ",
            " QWWQWWVU ",
            "QWWWWWWWVU",
            "QWWQWWWWVU",
            "QWWWWWWVVU",
            "UWWQWWWVVU",
            " UWWWWWVU ",
            "  UVVVVU  ",
        ],
    ),
    # Soft round pale wheat dough ball with gentle dimpled top.
    "dough": (
        2,
        4,
        [
            "   DDDDD",
            "  DDFFDDDi",
            " DDFDDDDDii",
            "DDDDDDDDDii",
            "DDDDDDDDiii",
            " iDDDDDiii",
            "  iiiiiii",
        ],
    ),
    # Rustic round crusty golden-brown bread boule with scored cross top.
    "bread": (
        1,
        3,
        [
            "   333333",
            "  3R31R3R1",
            " 3RRRR1RR1R",
            "3RRR3R1RRRR1",
            "3RRRRRRRRRR1",
            "1RRRRRRRRR12",
            "11RRRRRRR112",
            " 2111111122",
            "  22222222",
        ],
    ),
    # Terracotta bowl filled with bright glowing golden oil.
    "oil": (
        1,
        3,
        [
            "      7",
            "  5577788855",
            " 58777878885",
            "5887877888885",
            "5588888888855",
            " 444444444445",
            "  64444444456",
            "   66444466",
            "    666666",
        ],
    ),
    # Flat disc-shaped dark ochre-brown pressed oil-seed cake with fibrous edge.
    "oil_cake": (
        1,
        5,
        [
            "   9999999",
            " 99k9s9k99k9",
            "9k9s9k99k9s9k",
            "9999999999999",
            " k99k999k99k",
            "  kkkkkkkkk",
        ],
    ),
    # Two crisp isometric faceted white sugar blocks + loose crystal chunk (no rounded pile).
    "sugar": (
        2,
        2,
        [
            "  EEEEEEE   ",
            " EHHHHHHHJ  ",
            "EHHHHHHHHJ  ",
            "EEEEEEEEJJ  ",
            "EIIIIIIJJ   ",
            "EIIHIIJJEEE ",
            "EIIIIJJHHHHJ",
            "EIIIIJJEEEEJ",
            "EJJJJJIIIIJJ",
            " JJJJJIIHIJJ",
            "      IIJJJ ",
            "      JJJJ  ",
        ],
    ),
    # Low stark cool blue-white chunky faceted salt crystal heap.
    "salt": (
        2,
        5,
        [
            "   ##   #",
            "  #w##w#$#",
            " $#w#$#w##$",
            "#$#$###$#$#$",
            "%$%##$$#%$#%",
            " %%%%%%%%%%",
        ],
    ),
    # Fresh raw coral-crimson marbled cut with slim ivory fat ribbon.
    "raw_meat": (
        2,
        3,
        [
            "   FFFFF    ",
            "  F&&&&&*   ",
            " F&^^^F^^*  ",
            " F&^^^^^F^* ",
            " F^^^^F^^** ",
            "  *^^^^^**  ",
            "   ******   ",
            "    ====    ",
        ],
    ),
    # Dark cured mahogany salted meat heavily frosted with irregular salt specks.
    "salted_meat": (
        1,
        3,
        [
            "   #---#",
            "  -#---#-",
            " #-++#++-#=",
            "#-++w++#+-#=",
            "F-+==+++w+-=",
            "#+==w++==#=",
            " =++==+===",
            "  ==#====",
            "   =====",
        ],
    ),
    # Rounded glass/stoneware pickle crock showing overlapping brined cucumber rounds.
    "pickles": (
        2,
        2,
        [
            "  MMMMMMM",
            "  n#####n",
            "  n:~~~:n",
            " n:~`~`:~n",
            " n:`:`~:`n",
            " n:~`~`:~n",
            " n:`~`:`:n",
            " n:~`:`~:n",
            "  n:~~~:n",
            "  n:::::n",
            "   nnnnn",
        ],
    ),
    # Smoky charred russet roasted potato split open to show warm buttered gold flesh.
    "roasted_potato": (
        2,
        4,
        [
            "   XXXXXvx",
            "  XX303XXv",
            " XXX0Y0Xvv",
            "XXxX303Xvv",
            "XvxXXxxvvv",
            " vvvvvvvv",
            "  vvvvvv",
        ],
    ),
    # Blistered amber-brown roasted corn cob with slightly charred kernels.
    "roasted_corn": (
        1,
        1,
        [
            "       YXx",
            "      XvXYX",
            "     XYxXvX",
            "    YvXYXY",
            "   cXvXYvc",
            "  kckYXvXck",
            "  kkkcXckk",
            "  kkckkck",
            "   kkkkk",
            "    kkk",
        ],
    ),
    # Bowl of thick ruby-crimson glossy jam (distinct from plum-berry compote).
    "meal_jam": (
        1,
        3,
        [
            "      {",
            "  55>[{[[>55",
            " 5>[[{>>>[>5",
            "5[[>[[[{[[[>5",
            "55>]]>[[>>[55",
            " 444444444445",
            "  64444444456",
            "   66444466",
            "    666666",
        ],
    ),
    # Preserving crock topped with pleated ivory linen cloth & twine cord over ruby rim.
    "crock_jam": (
        3,
        1,
        [
            "   MMMMMM",
            "  MMmMMmMM",
            " mMMmMMmMMm",
            " m[[>{>[[m",
            "  kkkkkkkk",
            " 56dddddd65",
            " 4444444446",
            " 4455555546",
            " 4}}}}}}}}6",
            " 4444444446",
            "  64444446",
            "   664466",
            "    6666",
        ],
    ),
}


CROCK_PALETTE: dict[str, RGB] = {
    # Fired terracotta
    "t": BOWL_MID,
    "T": BOWL_LIGHT,
    "d": BOWL_SHADE,
    "s": (82, 46, 28),
    "c": (222, 186, 128),  # cream slip band
    # Crock meal fill (warm broth + carrot + herb).
    "m": (198, 160, 104),
    "M": (232, 200, 138),
    "o": (224, 106, 40),
    "h": (98, 128, 60),
    # Dried clay seal with thumb dimples.
    "a": (154, 158, 152),
    "A": (190, 196, 190),
    "e": (106, 110, 108),
}

CROCK_ICONS: dict[str, Sprite] = {
    # Empty preserving crock: plump terracotta jar, recessed lid-seat rim, cream slip band.
    "crock": (
        3,
        2,
        [
            "  dddddd  ",
            " dsTTTTsd ",
            " dssTTssd ",
            " dTddddTd ",
            "dttttttttd",
            "dttTTTTttd",
            "dccccccccd",
            "dttttttttd",
            " dttttttd ",
            "  dttttd  ",
            "   dddd   ",
        ],
    ),
    # Open crock with meal: mounded creamy stew, carrot chunks and herb peeking over rim.
    "crock_meal": (
        3,
        2,
        [
            "   MmoM   ",
            "  mMoMmM  ",
            " dTMhmMTd ",
            " dTmmmmTd ",
            "dTddTTddTd",
            "dttttttttd",
            "dccccccccd",
            "dttttttttd",
            " dttttttd ",
            "  dttttd  ",
            "   dddd   ",
        ],
    ),
    # Sealed crock: cool pale-clay domed seal covering top with three pressed dimples.
    "crock_sealed": (
        3,
        2,
        [
            "  AAAAAA  ",
            " AaAeAeAa ",
            "aAeAAAAeAa",
            " aAAAAAAa ",
            "dTaaaaaaTd",
            "dttttttttd",
            "dccccccccd",
            "dttttttttd",
            " dttttttd ",
            "  dttttd  ",
            "   dddd   ",
        ],
    ),
}


ROAST_PALETTE: dict[str, RGB] = {
    "r": (136, 58, 38),  # roasted meat mid
    "c": (76, 34, 24),  # roasted meat char
    "h": (192, 124, 72),  # roasted meat highlight
}

ROAST_ICONS: dict[str, Sprite] = {
    "roasted_meat": (
        2,
        3,
        [
            "   hhhrrr   ",
            "  hhrrrrrc  ",
            " hhrrrccrrc ",
            " hrrrrrcrrc ",
            " crrrrrrrcc ",
            "  ccrrcccc  ",
            "   cccccc   ",
        ],
    ),
}


EGG_MILK_PALETTE: dict[str, RGB] = {
    # Terracotta bowl, as in the icons of the meals.
    "c": BOWL_MID,
    "C": BOWL_LIGHT,
    "a": BOWL_SHADE,
    # Eggshell & roasted egg.
    "e": EGG_CREAM,
    "E": (246, 242, 232),
    "s": EGG_SHADE,
    "p": EGG_SPECK,
    "t": (182, 134, 82),  # toasted egg mid
    "T": (132, 86, 48),  # toasted egg char
    # Fresh creamy milk.
    "m": MILK_MID,
    "M": MILK_HI,
    "n": MILK_SHADE,
}

EGG_MILK_ICONS: dict[str, Sprite] = {
    # Smooth speckled off-white bird egg.
    "egg": (
        4,
        2,
        [
            "  EEe   ",
            " Eeees  ",
            "Eepees  ",
            "Eeeeess ",
            "Eeeepes ",
            "eeeeses ",
            "eseeess ",
            " seses  ",
            "  sss   ",
        ],
    ),
    # Fire-roasted egg with warm toasted brown mottling and pale underside.
    "roasted_egg": (
        4,
        2,
        [
            "  tEe   ",
            " tTeet  ",
            "eTttTts ",
            "etTttTs ",
            "sttttTs ",
            "stTTtts ",
            "ssTttss ",
            " sTtts  ",
            "  sss   ",
        ],
    ),
    # The bowl of the meal icons, filled to the brim with creamy milk.
    "milk_bowl": (
        1,
        3,
        [
            "   MMMMMMMM   ",
            "  CMmMMmMmmC  ",
            " CmmMMMMmmmnC ",
            "CaaMMmmmMmnnaC",
            "CCaannnnnnnaCC",
            " cccccccccccC ",
            "  accccccccCa ",
            "   aacccccaa  ",
            "    aaaaaaa   ",
        ],
    ),
}


HONEY_FISH_PALETTE: dict[str, RGB] = {
    # Honeycomb & golden honey.
    "h": HONEY_MID,
    "H": HONEY_LIGHT,
    "G": HONEY_GLINT,
    "d": HONEY_DARK,
    "c": COMB_CELL_DARK,
    # Pale yellow beeswax cake.
    "w": WAX_MID,
    "W": WAX_LIGHT,
    "v": WAX_DARK,
    # Wooden dipper & green leaf accent for honey dollop icon.
    "l": (84, 128, 56),
    "L": (124, 168, 76),
    "k": (58, 90, 40),
    # River fish (raw silver-olive).
    "f": FISH_MID_RAW,
    "F": (182, 194, 182),
    "b": FISH_BACK_RAW,
    "a": FISH_BELLY_RAW,
    # Roasted fish (browned with dark grill marks).
    "r": FISH_MID_ROAST,
    "R": FISH_LIGHT_ROAST,
    "q": FISH_DARK_ROAST,
    # Salted fish (dry split pale with crisp salt crystals).
    "s": FISH_FLESH_SALT,
    "S": (232, 224, 206),
    "t": FISH_DRY_SALT,
    "*": SALT_CRYSTAL,
    # Fishing rod (bent stick, flax cord, bone hook).
    "e": (32, 28, 24),
}

HONEY_FISH_ICONS: dict[str, Sprite] = {
    # Chunk of golden hexagonal honeycomb with dark hollow cells.
    "honeycomb": (
        2,
        3,
        [
            "   WWHHWW",
            "  WchHhcHW",
            " WhcHhcHhcW",
            " WcHhGcHcHW",
            " wHhHcHhHcw",
            " wchHhHcHdw",
            "  vHcdHcHv",
            "   vddddv",
        ],
    ),
    # Smooth glistening rounded golden honey dollop resting on a forest green leaf.
    "honey": (
        2,
        2,
        [
            "    HHh",
            "   HGHhh",
            "  HHhHHhd",
            "  hHHHHhd",
            "  dhhhddd",
            " kLLLLLLlk",
            "kLLlLLlLLlk",
            " kllLLlllk",
            "  kkllkkk",
            "    kkk",
        ],
    ),
    # Whole silver-olive river fish in crisp side profile with connected forked tail.
    "raw_fish": (
        1,
        4,
        [
            "       bb",
            "     bbbbbb  b",
            "   bbbFFFFFbbb",
            "  beFFFFFFfFbb",
            " bFFfFffFffffb",
            "  aFffFFFfaabb",
            "   aaaaaaaa  b",
            "     aaaa",
        ],
    ),
    # Browned roasted river fish with dark char grill marks across its flank.
    "roasted_fish": (
        1,
        4,
        [
            "       qq",
            "     qqrrqq  q",
            "   qqRrqrRrqqq",
            "  qerRrqrRrRqq",
            " qrRrqrqrqrRrq",
            "  RrrqRrRrrqqq",
            "   RRRRqqRR  q",
            "     qqqq",
        ],
    ),
    # Split dried pale salted fish dusted with crisp blue-white salt crystals.
    "salted_fish": (
        1,
        4,
        [
            "       tt",
            "     ttSS*t  t",
            "   tSS*SS*SStt",
            "  teS*SSS*Sstt",
            " tSSs*SsS*sstt",
            "  sS*ssSS*s*tt",
            "   s*ssSSss  t",
            "     tttt",
        ],
    ),
}


def build(out: Output) -> None:
    """Collect the food."""
    out.paint(
        f"{TEXTURES}/item3d",
        "process_item3d",
        {
            "dough_surface": dough_surface,
            "bread_crust": bread_crust,
            "bread_top": bread_top,
            "oil_cake": oil_cake,
            "sugar_pile": sugar_pile,
            "salt_pile": salt_pile,
            "raw_meat": raw_meat,
            "salted_meat": salted_meat,
        },
    )
    out.paint(
        f"{TEXTURES}/item3d",
        "hunting_item3d",
        {
            "roasted_meat": roasted_meat,
        },
    )
    out.paint(
        f"{TEXTURES}/item3d",
        "husbandry_item3d",
        {
            "roasted_egg": roasted_egg,
            "milk": milk,
        },
    )
    out.paint(
        f"{TEXTURES}/item3d",
        "ecology_item3d",
        {
            "honeycomb": honeycomb,
            "honey": honey,
            "fish_raw_side": fish_raw_side,
            "fish_roasted_side": fish_roasted_side,
            "fish_salted_side": fish_salted_side,
        },
    )
    out.icons(MEAL_ICONS, MEAL_PALETTE)
    out.icons(PANTRY_ICONS, PANTRY_PALETTE)
    out.icons(CROCK_ICONS, CROCK_PALETTE)
    out.icons(ROAST_ICONS, ROAST_PALETTE)
    out.icons(EGG_MILK_ICONS, EGG_MILK_PALETTE)
    out.icons(HONEY_FISH_ICONS, HONEY_FISH_PALETTE)
