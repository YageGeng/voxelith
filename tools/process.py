"""Generate textures, card models, icons and UI sprites for processing and crop rotation.

Every asset uses an independent seed derived from its logical name so repeated runs emit
byte-identical output. Reuses shared helpers from `common`, `texgen`, `pottery`, and `farming`.
"""

from __future__ import annotations

import math
import random

from common import RGB, TEXTURES, Card, Grid, Output, Sprite
from farming import (
    CARROT_LEAF_DARK,
    CARROT_LEAF_LIT,
    Canvas,
    CardBuilder,
    PotteryPainter,
    UiIconPainter,
)
from pottery import (
    CHAR_DARK,
    CLAY_FIRED_BASE,
    CLAY_FIRED_DARK,
    EMBER_FRAMES,
    clay_fired,
)
from texgen import (
    SIZE,
    blank_canvas,
    blend_rgb,
    legacy,
    paint_pixel,
    paint_wrap,
    periodic_field,
    rock,
    shift,
)

# ---------------------------------------------------------------------------
# Palettes (Vintage Story inspired: muted, natural, handmade)
# ---------------------------------------------------------------------------

# Stone & wood palettes harmonized with existing andesite, planks, fence_post, clay_fired.
STONE_DARK: RGB = (82, 84, 88)
FLOUR_DUST: RGB = (234, 226, 206)
FLOUR_SHADE: RGB = (206, 196, 174)

OAK_DARK: RGB = (88, 56, 30)
OAK_MID: RGB = (138, 92, 46)
OAK_LIT: RGB = (178, 128, 72)
WOOD_SLAT_DARK: RGB = (96, 68, 40)
WOOD_SLAT_MID: RGB = (144, 106, 66)
WOOD_SLAT_LIT: RGB = (178, 138, 88)
TWIG_DARK: RGB = (80, 56, 34)

# Clay oven palettes: sun-baked adobe-terracotta with soot darkening around arch & flue.
OVEN_CLAY_BASE: RGB = (182, 134, 94)
OVEN_CLAY_DARK: RGB = (132, 92, 62)
OVEN_CLAY_WARM: RGB = (206, 158, 114)
OVEN_SOOT: RGB = (62, 50, 44)
OVEN_ASH: RGB = (122, 116, 108)

# Compost & thatch cover palettes.
ROT_DARK: RGB = (58, 46, 30)
ROT_MID: RGB = (92, 74, 46)
ROT_GREEN: RGB = (86, 98, 48)
COMPOST_DARK: RGB = (42, 30, 22)
COMPOST_MID: RGB = (68, 48, 34)
COMPOST_LIT: RGB = (96, 70, 48)
STRAW_LID_DARK: RGB = (132, 106, 52)
STRAW_LID_MID: RGB = (178, 148, 76)
STRAW_LID_LIT: RGB = (214, 184, 104)

# Salt pan & sea-brine palettes.
SALT_CLAY_BASE: RGB = (182, 128, 86)
SALT_CLAY_DARK: RGB = (138, 92, 58)
SALT_CRUST_WHITE: RGB = (242, 246, 250)
SALT_CRUST_COOL: RGB = (210, 222, 232)
SALT_CRUST_WARM: RGB = (224, 214, 198)
BRINE_EDGE: RGB = (76, 128, 136)
BRINE_MID: RGB = (112, 168, 174)
BRINE_LIT: RGB = (182, 222, 224)

# Oil & jam palettes.
OIL_DARK: RGB = (164, 116, 28)
OIL_MID: RGB = (214, 162, 48)
OIL_LIT: RGB = (244, 206, 94)
JAM_EDGE: RGB = (76, 16, 34)
JAM_MID: RGB = (134, 24, 52)
JAM_BRIGHT: RGB = (188, 42, 68)
JAM_GLOSS: RGB = (244, 152, 166)

# ---------------------------------------------------------------------------
# Item icon palette & 16x16 sprites (scaled 2x with dark (46,37,35) outline)
# ---------------------------------------------------------------------------

PROCESS_ICON_PALETTE: dict[str, RGB] = {
    # Soybean (warm olive-tan plump beans with dark hilum)
    "s": (184, 158, 86),
    "S": (222, 198, 120),
    "u": (132, 108, 54),
    "h": (78, 60, 36),
    # Pumpkin (rich ribbed harvest orange + woody stem)
    "p": (212, 104, 34),
    "P": (240, 142, 56),
    "q": (158, 68, 22),
    "k": (96, 74, 42),
    "K": (132, 108, 62),
    # Pumpkin seeds (wide flat cream-ivory ovals with cool buff border)
    "m": (222, 208, 176),
    "M": (248, 242, 222),
    "n": (166, 148, 116),
    # Sunflower seeds (elongated black teardrop with bright white vertical stripes)
    "z": (48, 48, 54),
    "Z": (82, 82, 92),
    "w": (236, 238, 242),
    # Beet (deep magenta-burgundy root + crimson stems + green leaves)
    "b": (146, 36, 68),
    "B": (196, 64, 96),
    "r": (96, 22, 46),
    "g": (78, 124, 58),
    "G": (118, 166, 82),
    # Beet seeds (bumpy russet-brown gnarled clusters)
    "t": (142, 88, 56),
    "T": (178, 120, 80),
    "d": (92, 54, 34),
    # Potato & roasted potato
    "a": (186, 148, 96),
    "A": (218, 184, 128),
    "e": (132, 98, 58),
    "x": (116, 68, 34),
    "X": (166, 108, 54),
    "v": (74, 42, 24),
    # Corn, roasted corn & corn seeds
    "y": (226, 182, 54),
    "Y": (248, 218, 96),
    "o": (178, 124, 32),
    "l": (112, 152, 62),
    "L": (154, 188, 86),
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
    "4": (176, 103, 57),
    "5": (208, 136, 78),
    "6": (124, 69, 40),
    "7": (244, 204, 88),
    "8": (208, 154, 40),
    "9": (146, 106, 46),
    # Sugar (warm fine sparkling off-white) vs Salt (stark cool blue-white chunky crystals)
    "0": (240, 232, 212),
    "!": (252, 248, 236),
    "@": (202, 188, 158),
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
    # Ash (cool pale silver-grey with charcoal flecks)
    ";": (162, 162, 164),
    "?": (208, 208, 210),
    ".": (98, 98, 104),
    # Compost (rich dark humus with tiny golden straw specks)
    ",": (72, 52, 36),
    "/": (48, 34, 24),
    "<": (106, 78, 52),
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

PROCESS_ICON_SPRITES: dict[str, Sprite] = {
    # Plump warm yellow-tan round beans with dark seed scar (hilum).
    "soybean": (
        2,
        3,
        [
            "  SSs   SSs",
            " ShSSu SShu",
            "  suu   suu",
            "    SSs",
            " SSshSSu SSs",
            "ShSSusu SShu",
            "  suu  SSsu",
            "      ShSSu",
            "       uuu",
        ],
    ),
    # Big ribbed bright harvest orange pumpkin with short crooked brown stem.
    "pumpkin": (
        1,
        1,
        [
            "      Kk",
            "      kk",
            "   qPPpPPq",
            "  qPpPppPpP",
            " qPpPPppPPpP",
            " qPpPPppPPpP",
            "qPpPPppPPppPq",
            "qPpPPppPPppPq",
            "qPpPPppPPppPq",
            " qPpPppPPpPq",
            "  qppqqppqq",
            "   qqqqqqq",
        ],
    ),
    # Flat wide cream-ivory pumpkin seeds with buff rim, fanned loosely.
    "pumpkin_seeds": (
        2,
        3,
        [
            "  mMm",
            " mMMMn  mMm",
            "  nMn  mMMMn",
            "   n    nMn",
            " mMm     n",
            "mMMMn mMm",
            " nMn mMMMn",
            "  n   nMn",
        ],
    ),
    # Long pointed black sunflower seeds with crisp white vertical stripes.
    "sunflower_seeds": (
        2,
        2,
        [
            "  zwz    zw",
            " zZwZz  zwz",
            " zwZwz zZwZz",
            "  zwz  zwZwz",
            "   z    zwz",
            "   zwz   z",
            "  zZwZz",
            "  zwZwz",
            "   zwz",
            "    z",
        ],
    ),
    # Deep magenta-burgundy beet with flared red stems and green leafy tops.
    "beet": (
        2,
        1,
        [
            " Gg   gG",
            "GGgb bGGg",
            " gGbrbGg",
            "   rbr",
            "  bBBBbb",
            " bBBBbBbr",
            "bBBbBbbbr",
            "bBbBbbbrr",
            " bbbbbbr",
            "  rbbbr",
            "   rrr",
            "    r",
        ],
    ),
    # Knobby russet-brown clustered beet seed burrs.
    "beet_seeds": (
        2,
        4,
        [
            "  Td     Td",
            " tTTd   tTd",
            "  dttd   dd",
            "    dTd",
            " TdtTTd  Td",
            " dttdTd tTTd",
            "  dd     dd",
        ],
    ),
    # Plump tan-ochre potato with darker sunken eyes.
    "potato": (
        2,
        4,
        [
            "   AAAAa",
            "  AAaeAAa",
            " AAAaaAAae",
            "AAaaAAaeaa",
            "AaeAAaaaee",
            " aeaaaaee",
            "  eeeeee",
        ],
    ),
    # Golden corn cob with peeled-back green husk leaves.
    "corn": (
        1,
        1,
        [
            "       YYy",
            "      YoYoY",
            "     YoYYYo",
            "    YoYoYo",
            "   lYoYYol",
            "  LlyYoYolL",
            "  LllyoYll",
            "  LlLllLl",
            "   lLLll",
            "    lll",
        ],
    ),
    # Bright golden flat tooth-shaped corn kernels scattered loosely.
    "corn_seeds": (
        2,
        3,
        [
            " YYo   YYo",
            " YYYo YYYo",
            " oYfo oYfo",
            "  ff   ff",
            "    YYo",
            "   YYYYo",
            "   oYYfo",
            "    ff",
        ],
    ),
    # Handful of unthreshed golden wheat ears with fine radiating awns.
    "grain_ears": (
        1,
        1,
        [
            "   Y  Y  Y",
            "  YYo Yo YY",
            "  oYoYYo oY",
            "   YoYoYYo",
            "  lYoYYoYo",
            "   oYoYoYo",
            "    oYYoo",
            "    koook",
            "     oko",
            "     o o",
            "    o   o",
            "   o     o",
        ],
    ),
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
    # Fresh raw coral-crimson marbled steak with ivory fat edge.
    "raw_meat": (
        1,
        3,
        [
            "   FFFFF",
            "  F&&&&&F",
            " F&^^^&^^&F",
            "F&^^FF^^^^&*",
            "F&^^F^^&^^*",
            "F^^^^^^^**",
            " *^^^^****",
            "  *******",
            "   =====",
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

# ---------------------------------------------------------------------------
# 1. Workbench textures
# ---------------------------------------------------------------------------


class WorkbenchPainter:
    """Paint textures for quern, oil press, clay oven, compost bin, and salt pans."""

    @staticmethod
    def _andesite_base(rng: random.Random) -> Grid:
        """Start from the repository's native andesite stone generator."""
        return rock("andesite", rng)

    @classmethod
    def quern_side(cls, rng: random.Random) -> Grid:
        """Paint stacked circular quern drums with a flour-dusted hand-dressed parting groove."""
        rows = cls._andesite_base(rng)
        for y in range(SIZE):
            for x in range(SIZE):
                col = rows[y][x][:3]
                if y == 19:
                    spill = 0.65 if (x * 7) % 5 < 2 else 0.25
                    col = blend_rgb(col, FLOUR_DUST, spill)
                elif y == 20:
                    seam = -18 if (x % 4 != 0) else -10
                    col = blend_rgb(shift(STONE_DARK, seam), FLOUR_SHADE, 0.14)
                elif y == 21 and x % 5 == 0:
                    col = blend_rgb(col, FLOUR_DUST, 0.35)
                elif y in (12, 27):
                    col = shift(col, 14)
                elif y in (13, 18, 21, 26) and x % 3 == 0:
                    col = shift(col, -12)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    @staticmethod
    def quern_handle(rng: random.Random) -> Grid:
        """Paint turned pale ash wood for the slender quern crank handle."""
        rows = blank_canvas()
        for y in range(SIZE):
            knob = 14 if y < 6 else -12 if y > 26 else 0
            for x in range(SIZE):
                grain = 8 if x % 3 == 0 else -8 if x % 4 == 0 else 0
                col = shift((168, 128, 76), knob + grain + rng.randint(-4, 4))
                paint_pixel(rows, x, y, col)
        return rows

    @classmethod
    def quern_top(cls, rng: random.Random) -> Grid:
        """Paint the upper runner stone top with radial grinding grooves and flour dust."""
        rows = cls._andesite_base(rng)
        for y in range(SIZE):
            for x in range(SIZE):
                dx, dy = x - 15.5, y - 15.5
                r = math.hypot(dx, dy)
                ang = math.atan2(dy, dx)
                col = rows[y][x][:3]
                if r < 2.8:
                    col = shift(STONE_DARK, -34)
                elif r < 4.5:
                    col = blend_rgb(col, FLOUR_DUST, 0.35)
                elif r < 11.5:
                    # Hand-pecked radial dressing furrows give unmistakable millstone character.
                    groove = math.sin(ang * 8.0 + r * 0.35)
                    if groove < -0.68:
                        col = shift(col, -18)
                    elif groove > 0.72:
                        col = blend_rgb(col, FLOUR_SHADE, 0.25)
                elif r < 13.0:
                    col = shift(col, 10)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    @classmethod
    def quern_trough(cls, rng: random.Random) -> Grid:
        """Paint the lower stone tray with accumulated pale flour dust around the base."""
        rows = cls._andesite_base(rng)
        for y in range(SIZE):
            for x in range(SIZE):
                r = math.hypot(x - 15.5, y - 15.5)
                col = rows[y][x][:3]
                if 10.5 <= r <= 14.5:
                    dust = 0.65 - abs(r - 12.2) * 0.22 + rng.uniform(-0.12, 0.12)
                    col = blend_rgb(col, FLOUR_DUST, max(0.0, min(0.78, dust)))
                elif r < 10.5:
                    col = blend_rgb(col, STONE_DARK, 0.25)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    @staticmethod
    def _oak_grain(rng: random.Random, base: RGB, dark: RGB, lit: RGB) -> Grid:
        """Paint vertical hand-hewn oak timber grain."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                v = 0.5 + 0.35 * field[y][x]
                col = blend_rgb(dark, base, min(1.0, v * 1.2))
                if (x + (y // 8)) % 6 == 0:
                    col = shift(col, -12)
                elif (x + (y // 10)) % 7 == 3:
                    col = blend_rgb(col, lit, 0.25)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    @classmethod
    def oil_press_wood(cls, rng: random.Random) -> Grid:
        """Paint sturdy weathered oak frame beams with iron-pegged mortise accents."""
        rows = cls._oak_grain(rng, OAK_MID, OAK_DARK, OAK_LIT)
        for px, py in ((5, 6), (26, 6), (5, 25), (26, 25)):
            paint_pixel(rows, px, py, OAK_DARK)
            paint_pixel(rows, px + 1, py, shift(OAK_LIT, -10))
        return rows

    @classmethod
    def oil_press_screw(cls, rng: random.Random) -> Grid:
        """Paint steep diagonal wooden screw threads so the press mechanism reads immediately."""
        rows = cls._oak_grain(rng, (152, 108, 62), OAK_DARK, OAK_LIT)
        for y in range(SIZE):
            for x in range(SIZE):
                phase = (y * 1.3 + x * 0.45) % 4.0
                col = rows[y][x][:3]
                if phase < 1.1:
                    col = shift(col, -28)
                elif phase < 2.2:
                    col = shift(col, 16)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    @classmethod
    def oil_press_barrel(cls, rng: random.Random) -> Grid:
        """Paint bound wooden stave pressing basket weeping golden oil droplets."""
        rows = blank_canvas()
        for y in range(SIZE):
            hoop = y in (15, 16, 20, 21)
            for x in range(SIZE):
                if hoop:
                    col = (84, 72, 62) if y in (15, 20) else (62, 54, 46)
                else:
                    slat = x % 4
                    col = OAK_DARK if slat == 0 else OAK_LIT if slat == 2 else OAK_MID
                    if slat == 0 and y in (17, 18, 19):
                        col = blend_rgb(col, OIL_MID, 0.72)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    @staticmethod
    def oil_bowl_top(rng: random.Random) -> Grid:
        """Paint the catching bowl rim framing a glowing pool of pressed golden oil."""
        rows = clay_fired(rng, CLAY_FIRED_BASE)
        for y in range(SIZE):
            for x in range(SIZE):
                r = math.hypot(x - 15.5, y - 15.5)
                if r < 5.0:
                    col = blend_rgb(OIL_LIT, OIL_MID, r / 5.0)
                    if r < 2.0 and x < 16 and y < 16:
                        col = (252, 228, 134)
                elif r < 6.8:
                    col = blend_rgb(OIL_DARK, CLAY_FIRED_DARK, 0.35)
                else:
                    col = rows[y][x][:3]
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    @staticmethod
    def oven_wall(rng: random.Random) -> Grid:
        """Paint hand-plastered beehive clay oven wall with coil bands, plaster warmth and soot."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            # Subtle horizontal clay coil ripples break up blank side walls nicely.
            coil = round(math.sin(y * math.tau / 6.0) * 6.0)
            masonry_seam = (y % 8 == 0) and y > 10
            for x in range(SIZE):
                val = 0.5 + 0.38 * field[y][x]
                col = blend_rgb(OVEN_CLAY_DARK, OVEN_CLAY_BASE, min(1.0, val * 1.15))
                if val > 0.72:
                    col = blend_rgb(col, OVEN_CLAY_WARM, 0.42)
                col = shift(col, coil)
                if masonry_seam and (x + (y // 8) * 5) % 6 != 0:
                    col = blend_rgb(col, OVEN_CLAY_DARK, 0.34)
                if y < 8:
                    col = blend_rgb(col, OVEN_SOOT, (8 - y) / 13.0)
                elif y > 26:
                    col = blend_rgb(col, OVEN_CLAY_DARK, (y - 26) / 9.0)
                if rng.random() < 0.018:
                    col = blend_rgb(col, (218, 186, 128), 0.55)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def oven_hearth(rng: random.Random) -> Grid:
        """Paint dark stone-and-baked-clay hearth base with soot dusting near the center."""
        rows = legacy("cobblestone", rng)
        for y in range(SIZE):
            for x in range(SIZE):
                col = rows[y][x][:3]
                d = math.hypot(x - 15.5, y - 15.5) / 16.0
                warm = max(0.0, 1.0 - d)
                col = blend_rgb(col, OVEN_CLAY_DARK, 0.22 + warm * 0.25)
                if d < 0.65:
                    col = blend_rgb(col, OVEN_SOOT, (0.65 - d) * 0.45)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    @staticmethod
    def oven_soot(rng: random.Random) -> Grid:
        """Paint cold soot-blackened inner vault walls inside the unlit clay oven."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.5)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                ash = max(0.0, 0.4 + 0.4 * field[y][x])
                col = blend_rgb(OVEN_SOOT, OVEN_ASH, ash * 0.35)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def oven_ash(rng: random.Random) -> Grid:
        """Paint cold wood-ash floor inside the unlit clay oven."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.5), (2, 0.3)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                v = max(0.0, min(1.0, 0.5 + 0.45 * field[y][x]))
                col = blend_rgb((78, 72, 68), (156, 150, 142), v)
                if rng.random() < 0.04:
                    col = CHAR_DARK
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def oven_embers(rng: random.Random) -> Grid:
        """Generate a 16-frame radiant oven inner wall & coal strip graded warmest at the floor."""
        lumps = periodic_field(rng, ((8, 0.7), (4, 0.8), (2, 0.6)))
        drift = periodic_field(rng, ((8, 0.9), (4, 0.45)))
        frames: Grid = []
        for frame in range(EMBER_FRAMES):
            phase = math.tau * frame / EMBER_FRAMES
            tile = blank_canvas()
            for y in range(SIZE):
                # Grade radiant heat hotter near floor coals (rows 22..31) than upper arch vault.
                vertical_boost = max(0.0, (y - 10) / 22.0) * 0.42
                for x in range(SIZE):
                    wave = 0.5 + 0.5 * math.sin(phase + drift[y][x] * 3.6 + x * 0.25)
                    heat = 0.14 + vertical_boost + 0.34 * lumps[y][x] + 0.24 * wave
                    if heat > 0.80:
                        col = (255, 224, 114)
                    elif heat > 0.60:
                        col = (242, 130, 28)
                    elif heat > 0.42:
                        col = (188, 56, 18)
                    elif heat > 0.28:
                        col = (106, 30, 18)
                    else:
                        col = blend_rgb(CHAR_DARK, OVEN_SOOT, 0.55)
                    paint_pixel(tile, x, y, col)
            frames.extend(tile)
        return frames

    @staticmethod
    def compost_slats(rng: random.Random) -> Grid:
        """Paint thin horizontal woven wooden slats with crisp transparent gaps (for cutout bin)."""
        rows = blank_canvas()
        # Keep top and bottom rows opaque so thin box edges look solid wood.
        slat_rows = (
            {0, 1, 2, 3}
            | {5, 6, 7}
            | {9, 10, 11}
            | {13, 14, 15}
            | {17, 18, 19}
            | {21, 22, 23}
            | {25, 26, 27}
            | {29, 30, 31}
        )
        for y in range(SIZE):
            band = y // 4
            for x in range(SIZE):
                is_rib = x in (7, 8, 23, 24)
                if y in slat_rows or is_rib:
                    if is_rib and y in slat_rows:
                        # Alternate over/under weave for handmade wicker-slat depth.
                        over = ((x // 16) + band) % 2 == 0
                        col = WOOD_SLAT_LIT if over else WOOD_SLAT_DARK
                    elif is_rib:
                        col = TWIG_DARK
                    else:
                        row_in = y % 4
                        col = (
                            WOOD_SLAT_LIT
                            if row_in == 1
                            else WOOD_SLAT_DARK
                            if row_in == 3
                            else WOOD_SLAT_MID
                        )
                    paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
        return rows

    @staticmethod
    def compost_rot_fill(rng: random.Random) -> Grid:
        """Paint olive-green/brown decomposing scraps visible right through the bin slats."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.6), (2, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                v = 0.5 + 0.45 * field[y][x]
                col = blend_rgb(ROT_DARK, ROT_MID, v)
                roll = rng.random()
                if roll < 0.20:
                    col = blend_rgb(col, ROT_GREEN, 0.75)
                elif roll < 0.28:
                    col = blend_rgb(col, (148, 128, 66), 0.65)
                elif roll < 0.32:
                    col = blend_rgb(col, (124, 84, 52), 0.60)
                paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
        return rows

    @staticmethod
    def compost_ready_fill(rng: random.Random) -> Grid:
        """Paint deep rich crumbly dark-chocolate finished compost inside compost-bin-ready."""
        field = periodic_field(rng, ((8, 0.75), (4, 0.6), (2, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                v = max(0.0, min(1.0, 0.5 + 0.45 * field[y][x]))
                col = (
                    blend_rgb(COMPOST_DARK, COMPOST_MID, v * 1.4)
                    if v < 0.65
                    else blend_rgb(COMPOST_MID, COMPOST_LIT, (v - 0.65) / 0.35)
                )
                if rng.random() < 0.03:
                    col = (146, 118, 72)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def compost_lid_thatch(rng: random.Random) -> Grid:
        """Paint a messy woven straw-and-grass fermenting cover lid."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                base = blend_rgb(
                    STRAW_LID_DARK, STRAW_LID_MID, 0.4 + 0.4 * ((x + y) % 5) / 4.0
                )
                paint_pixel(rows, x, y, shift(base, rng.randint(-7, 7)))
        for _ in range(110):
            x0, y0 = rng.randrange(SIZE), rng.randrange(SIZE)
            col = rng.choice(
                (STRAW_LID_DARK, STRAW_LID_MID, STRAW_LID_LIT, (132, 138, 72))
            )
            horiz = rng.random() < 0.65
            for s in range(rng.randint(4, 10)):
                paint_wrap(
                    rows,
                    x0 + (s if horiz else 0),
                    y0 + (0 if horiz else s),
                    shift(col, rng.randint(-6, 6)),
                )
        return rows

    @staticmethod
    def salt_pan_clay(rng: random.Random) -> Grid:
        """Paint shallow sun-baked salt-pan clay dusted with pale efflorescence at the rim."""
        rows = clay_fired(rng, SALT_CLAY_BASE)
        for y in range(SIZE):
            for x in range(SIZE):
                col = rows[y][x][:3]
                if x in (0, 31) or y in (0, 31):
                    col = blend_rgb(col, SALT_CLAY_DARK, 0.38)
                elif (x in (2, 29) or y in (2, 29)) and rng.random() < 0.38:
                    col = blend_rgb(col, SALT_CRUST_COOL, 0.55)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    @staticmethod
    def salt_pan_brine(rng: random.Random) -> Grid:
        """Paint calm horizontal wind-rippled sea-brine with soft mineral crust at clay edges."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.45)))
        rows = blank_canvas()
        for y in range(SIZE):
            ripple = math.sin(y * 0.95) * 0.5 + 0.5
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                v = 0.45 + 0.35 * field[y][x]
                col = blend_rgb(BRINE_EDGE, BRINE_MID, max(0.0, min(1.0, v)))
                if edge <= 2:
                    col = blend_rgb(col, SALT_CRUST_WHITE, (3 - edge) * 0.24)
                elif ripple > 0.86 and math.sin(x * 0.42 + y * 0.2) > 0.25:
                    col = blend_rgb(col, BRINE_LIT, 0.42)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    @staticmethod
    def salt_pan_salt(rng: random.Random) -> Grid:
        """Paint sparkling white evaporated salt crystals with delicate rim shadows."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.7), (2, 0.45)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                v = 0.5 + 0.45 * field[y][x]
                col = (
                    blend_rgb(SALT_CRUST_COOL, SALT_CRUST_WHITE, min(1.0, v * 1.15))
                    if edge > 2
                    else blend_rgb(SALT_CRUST_WARM, SALT_CRUST_COOL, 0.45)
                )
                facet = (x // 2 + y // 2) % 4
                if facet == 0 and rng.random() < 0.35:
                    col = (255, 255, 255)
                elif facet == 2 and rng.random() < 0.30:
                    col = SALT_CRUST_COOL
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows


# ---------------------------------------------------------------------------
# 2. Pot liquids & 3D item textures
# ---------------------------------------------------------------------------


class ProcessPotAndItemPainter:
    """Paint pot brine, thick glossy pot jam, and all 3D handheld item textures."""

    @staticmethod
    def pot_brine(rng: random.Random) -> Grid:
        """Paint cloudier pale sea-brine with crisp salt flecks (distinct from fresh pot_water)."""
        c = PotteryPainter._liquid_base(
            rng, (74, 118, 126), (112, 162, 168), (186, 222, 224), swirl=False
        )
        for sx, sy in (
            (10, 10),
            (11, 10),
            (20, 11),
            (15, 16),
            (12, 22),
            (21, 20),
            (16, 8),
        ):
            paint_wrap(c, sx, sy, (226, 240, 242))
        for _ in range(14):
            rx, ry = rng.randint(6, 25), rng.randint(6, 25)
            paint_wrap(c, rx, ry, (198, 228, 232))
        return c

    @staticmethod
    def pot_jam(rng: random.Random) -> Grid:
        """Paint thick jewel-like glossy ruby-crimson jam swirl (distinct from chunky compote)."""
        c = PotteryPainter._liquid_base(rng, JAM_EDGE, JAM_MID, JAM_BRIGHT, swirl=True)
        for y in range(SIZE):
            for x in range(SIZE):
                dx, dy = (x - 15.5) / 15.5, (y - 15.5) / 15.5
                r = math.hypot(dx, dy)
                ang = math.atan2(dy, dx)
                swirl = math.sin(r * 15.0 + ang * 2.0)
                if 0.16 < r < 0.78 and swirl > 0.65:
                    paint_pixel(c, x, y, blend_rgb(JAM_BRIGHT, JAM_GLOSS, 0.55))
        # Crisp syrup sheen arcs to sell thick jam surface.
        for sx, sy in ((11, 10), (12, 9), (13, 9), (19, 13), (20, 14), (14, 21)):
            paint_pixel(c, sx, sy, JAM_GLOSS)
        return c

    @staticmethod
    def pumpkin_side(rng: random.Random) -> Grid:
        """Paint vertical ribbed harvest-orange pumpkin rind."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                rib = math.sin(x * math.tau / 8.0)
                col = (
                    (164, 72, 22)
                    if rib < -0.55
                    else (238, 138, 48)
                    if rib > 0.55
                    else (212, 104, 32)
                )
                top_shade = 10 if y < 6 else -14 if y > 26 else 0
                paint_pixel(rows, x, y, shift(col, top_shade + rng.randint(-5, 5)))
        return rows

    @staticmethod
    def pumpkin_top(rng: random.Random) -> Grid:
        """Paint radial ribbed pumpkin crown converging on the center stem."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                dx, dy = x - 15.5, y - 15.5
                r = math.hypot(dx, dy)
                ang = math.atan2(dy, dx)
                rib = math.sin(ang * 8.0)
                col = (
                    (158, 68, 20)
                    if rib < -0.5
                    else (242, 148, 56)
                    if rib > 0.55
                    else (214, 106, 34)
                )
                if r < 4.5:
                    col = blend_rgb(col, (124, 62, 24), 0.5)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    @staticmethod
    def pumpkin_stem(rng: random.Random) -> Grid:
        """Paint gnarled woody olive-brown squash stem."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                col = (
                    (118, 96, 52)
                    if (x + y // 3) % 3 == 0
                    else (82, 64, 34)
                    if x % 4 == 0
                    else (98, 80, 44)
                )
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def beet_root(rng: random.Random) -> Grid:
        """Paint deep burgundy-magenta beet skin with faint earthy horizontal rings."""
        rows = blank_canvas()
        for y in range(SIZE):
            ring = -8 if y % 7 == 0 else 4 if y < 8 else 0
            for x in range(SIZE):
                col = (
                    (166, 44, 78)
                    if x < 12
                    else (104, 24, 48)
                    if x > 22
                    else (138, 34, 64)
                )
                paint_pixel(rows, x, y, shift(col, ring + rng.randint(-5, 5)))
        return rows

    @staticmethod
    def beet_top(rng: random.Random) -> Grid:
        """Paint crimson-veined beet foliage top."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                col = (
                    (164, 46, 72)
                    if (x + y) % 6 == 0
                    else CARROT_LEAF_LIT
                    if (x * 2 + y) % 5 == 0
                    else CARROT_LEAF_DARK
                )
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def potato_skin(rng: random.Random) -> Grid:
        """Paint dusty warm tan potato skin with subtle darker eyes."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                col = blend_rgb(
                    (148, 114, 72), (206, 170, 114), 0.5 + 0.4 * field[y][x]
                )
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        for ex, ey in ((8, 10), (22, 14), (13, 24), (24, 22)):
            paint_pixel(rows, ex, ey, (96, 70, 44))
            paint_pixel(rows, ex + 1, ey, (122, 92, 58))
        return rows

    @staticmethod
    def roasted_potato_skin(rng: random.Random) -> Grid:
        """Paint blistered smoky brown roasted potato with crisp pale inner slit."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                col = blend_rgb((78, 44, 24), (156, 98, 48), 0.5 + 0.4 * field[y][x])
                if rng.random() < 0.08:
                    col = shift(col, -20)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def corn_cob(rng: random.Random) -> Grid:
        """Paint plump aligned golden corn kernel rows."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                kx, ky = x % 4, y % 4
                if kx == 0 or ky == 0:
                    col = (176, 122, 28)
                elif kx == 1 and ky == 1:
                    col = (248, 222, 104)
                else:
                    col = (228, 182, 52)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def roasted_corn_cob(rng: random.Random) -> Grid:
        """Paint toasted amber-gold corn kernels with dark charred blisters."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                kx, ky = x % 4, y % 4
                char = rng.random() < 0.16
                if char:
                    col = (74, 40, 20)
                elif kx == 0 or ky == 0:
                    col = (134, 82, 26)
                elif kx == 1 and ky == 1:
                    col = (244, 198, 86)
                else:
                    col = (206, 146, 44)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def corn_husk(rng: random.Random) -> Grid:
        """Paint ribbed pale olive-green peeling corn husk leaves."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                rib = 10 if x % 4 == 1 else -10 if x % 4 == 0 else 0
                col = (122, 156, 68) if y < 22 else (148, 168, 84)
                paint_pixel(rows, x, y, shift(col, rib + rng.randint(-4, 4)))
        return rows

    @staticmethod
    def dough_surface(rng: random.Random) -> Grid:
        """Paint smooth matte cream-buff raw kneaded bread dough."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                col = blend_rgb(
                    (202, 178, 128), (236, 218, 172), 0.5 + 0.4 * field[y][x]
                )
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    @staticmethod
    def bread_crust(rng: random.Random) -> Grid:
        """Paint rustic baked wheat boule crust with dusty pale flour scoring."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.5)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                col = blend_rgb((148, 88, 38), (206, 146, 76), 0.5 + 0.42 * field[y][x])
                if y > 24:
                    col = blend_rgb(col, (112, 62, 26), (y - 24) / 10.0)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def bread_top(rng: random.Random) -> Grid:
        """Paint scored cross-cut rustic boule top dusted lightly with white flour."""
        rows = ProcessPotAndItemPainter.bread_crust(rng)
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

    @staticmethod
    def oil_cake_tex(rng: random.Random) -> Grid:
        """Paint dense matte compressed golden-brown oil-seed press cake."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                col = (146, 108, 52) if rng.random() < 0.6 else (112, 82, 38)
                if rng.random() < 0.14:
                    col = (196, 162, 88)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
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

    @staticmethod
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

    @staticmethod
    def raw_meat_tex(rng: random.Random) -> Grid:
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

    @staticmethod
    def salted_meat_tex(rng: random.Random) -> Grid:
        """Paint dark cured mahogany salted meat dusted heavily with white salt frost."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.5)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                v = field[y][x]
                col = blend_rgb((92, 34, 30), (144, 62, 56), 0.5 + 0.4 * v)
                if rng.random() < 0.17:
                    col = (232, 240, 246)
                elif rng.random() < 0.08:
                    col = (188, 198, 206)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    @staticmethod
    def crock_cloth_lid(rng: random.Random) -> Grid:
        """Paint unbleached woven linen cloth cap tied over crock-jam."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                weave = 6 if (x + y) % 2 == 0 else -6
                col = (232, 222, 198)
                if y > 23 or (x in (0, 31) or y in (0, 31)):
                    col = blend_rgb(col, (186, 172, 144), 0.45)
                paint_pixel(rows, x, y, shift(col, weave + rng.randint(-3, 3)))
        return rows

    @staticmethod
    def crock_twine(rng: random.Random) -> Grid:
        """Paint hemp cord collar tied beneath the linen cap of crock-jam."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                twist = 12 if (x + y) % 4 < 2 else -12
                col = shift((142, 106, 58), twist + rng.randint(-4, 4))
                paint_pixel(rows, x, y, col)
        return rows


# ---------------------------------------------------------------------------
# 3. NPK 16x16 UI icons (distinct silhouettes: leaf / flower / root)
# ---------------------------------------------------------------------------


def _build_ui_icons(out: Output) -> None:
    """Emit colorblind-friendly 16x16 NPK icons matching existing farm_*.png style."""
    outline = (20, 26, 30)
    icons: dict[str, tuple[list[str], dict[str, RGB]]] = {
        # Nitrogen: rounded pointed leaf with central vein.
        "farm_nitrogen": (
            [
                "................",
                "...........ooo..",
                ".........ooGGoo.",
                ".......ooGGGggo.",
                "......oGGGGGggo.",
                ".....oGGgGGggo..",
                "....oGGggGgggo..",
                "...oGGggGgggo...",
                "...oGggGgggo....",
                "..oGggGgggoo....",
                "..oGgGggoo......",
                "..oGggoo........",
                "..ooGo..........",
                "..oGo...........",
                "...o............",
                "................",
            ],
            {
                "o": outline,
                "G": (126, 184, 96),
                "g": (76, 128, 56),
            },
        ),
        # Phosphorus: rounded warm-gold 5-petal blossom with crisp stem.
        "farm_phosphorus": (
            [
                "................",
                "......oooo......",
                ".....oPPPPo.....",
                "..oo.oPppPo.oo..",
                ".oPPooPppPooPPo.",
                ".oPppPoEEoPppPo.",
                "..oPPpFYYFpPPo..",
                "..ooPpFYYFpPoo..",
                ".oPPpoFEEFopPPo.",
                ".oPpppooooPppPo.",
                "..oooo.oG.oooo..",
                "......oGG.......",
                "......oG........",
                "......oG........",
                "......oo........",
                "................",
            ],
            {
                "o": outline,
                "P": (228, 174, 92),
                "p": (182, 126, 56),
                "F": (146, 86, 42),
                "E": (118, 66, 34),
                "Y": (244, 218, 132),
                "G": (106, 146, 72),
            },
        ),
        # Potassium: bold forked root system descending cleanly from wide collar.
        "farm_potassium": (
            [
                "................",
                "....oooooooo....",
                "...oRRRRRRRRo...",
                "...oRrrRRrrRo...",
                "....ooRRRRoo....",
                "....oRRrrRRo....",
                "...oRrRRRRrRo...",
                "..oRrRooooRrRo..",
                "..oRro.oo.oRro..",
                ".oRro.oRro.oRro.",
                ".oRo..oRro..oRo.",
                ".oo..oRrrRo..oo.",
                ".....oRo.oRo....",
                ".....oo...oo....",
                "................",
                "................",
            ],
            {
                "o": outline,
                "R": (196, 118, 108),
                "r": (142, 74, 68),
            },
        ),
    }
    for name, (rows, pal) in icons.items():
        out.add(f"ui/{name}.png", UiIconPainter._icon(rows, pal))


# ---------------------------------------------------------------------------
# 4. Everything that this module draws
# ---------------------------------------------------------------------------


def _build_workbenches_and_items(out: Output) -> None:
    """Emit the textures of workbenches, pot liquids, 3D items, and 26 icons."""
    out.paint(
        f"{TEXTURES}/block",
        "process_benches",
        {
            "quern_side": WorkbenchPainter.quern_side,
            "quern_top": WorkbenchPainter.quern_top,
            "quern_trough": WorkbenchPainter.quern_trough,
            "quern_handle": WorkbenchPainter.quern_handle,
            "oil_press_wood": WorkbenchPainter.oil_press_wood,
            "oil_press_screw": WorkbenchPainter.oil_press_screw,
            "oil_press_barrel": WorkbenchPainter.oil_press_barrel,
            "oil_bowl_top": WorkbenchPainter.oil_bowl_top,
            "oven_wall": WorkbenchPainter.oven_wall,
            "oven_hearth": WorkbenchPainter.oven_hearth,
            "oven_soot": WorkbenchPainter.oven_soot,
            "oven_ash": WorkbenchPainter.oven_ash,
            "oven_embers": WorkbenchPainter.oven_embers,
            "compost_slats": WorkbenchPainter.compost_slats,
            "compost_rot_fill": WorkbenchPainter.compost_rot_fill,
            "compost_ready_fill": WorkbenchPainter.compost_ready_fill,
            "compost_lid_thatch": WorkbenchPainter.compost_lid_thatch,
            "salt_pan_clay": WorkbenchPainter.salt_pan_clay,
            "salt_pan_brine": WorkbenchPainter.salt_pan_brine,
            "salt_pan_salt": WorkbenchPainter.salt_pan_salt,
            "pot_brine": ProcessPotAndItemPainter.pot_brine,
            "pot_jam": ProcessPotAndItemPainter.pot_jam,
        },
    )
    out.paint(
        f"{TEXTURES}/item3d",
        "process_item3d",
        {
            "pumpkin_side": ProcessPotAndItemPainter.pumpkin_side,
            "pumpkin_top": ProcessPotAndItemPainter.pumpkin_top,
            "pumpkin_stem": ProcessPotAndItemPainter.pumpkin_stem,
            "beet_root": ProcessPotAndItemPainter.beet_root,
            "beet_top": ProcessPotAndItemPainter.beet_top,
            "potato_skin": ProcessPotAndItemPainter.potato_skin,
            "roasted_potato_skin": ProcessPotAndItemPainter.roasted_potato_skin,
            "corn_cob": ProcessPotAndItemPainter.corn_cob,
            "roasted_corn_cob": ProcessPotAndItemPainter.roasted_corn_cob,
            "corn_husk": ProcessPotAndItemPainter.corn_husk,
            "dough_surface": ProcessPotAndItemPainter.dough_surface,
            "bread_crust": ProcessPotAndItemPainter.bread_crust,
            "bread_top": ProcessPotAndItemPainter.bread_top,
            "oil_cake": ProcessPotAndItemPainter.oil_cake_tex,
            "sugar_pile": ProcessPotAndItemPainter.sugar_pile,
            "salt_pile": ProcessPotAndItemPainter.salt_pile,
            "raw_meat": ProcessPotAndItemPainter.raw_meat_tex,
            "salted_meat": ProcessPotAndItemPainter.salted_meat_tex,
            "crock_cloth_lid": ProcessPotAndItemPainter.crock_cloth_lid,
            "crock_twine": ProcessPotAndItemPainter.crock_twine,
        },
    )
    out.icons(PROCESS_ICON_SPRITES, PROCESS_ICON_PALETTE)


# ---------------------------------------------------------------------------
# 4. Crop & wild crop palettes and seamless 32x32 sheet painters
# ---------------------------------------------------------------------------

# Soybean: cool matte emerald trifoliate -> green pods -> warm golden-yellow leaves + tan pods.
SOY_LEAF_DARK: RGB = (48, 86, 40)
SOY_LEAF_MID: RGB = (76, 122, 56)
SOY_LEAF_LIT: RGB = (108, 156, 78)
SOY_FLOWER_PALE: RGB = (232, 224, 240)
SOY_POD_GREEN_DARK: RGB = (78, 118, 42)
SOY_POD_GREEN_LIT: RGB = (138, 182, 74)
SOY_RIPE_DARK: RGB = (128, 102, 40)
SOY_RIPE_MID: RGB = (176, 146, 58)
SOY_RIPE_LIT: RGB = (212, 182, 82)
SOY_POD_DRY_DARK: RGB = (92, 56, 26)
SOY_POD_DRY_MID: RGB = (132, 84, 38)
SOY_POD_DRY_LIT: RGB = (166, 112, 54)

# Pumpkin: lush cucumber-green scalloped broad leaves, sunny yellow blossom, ribbed orange gourd.
PUMP_LEAF_DARK: RGB = (44, 78, 36)
PUMP_LEAF_MID: RGB = (68, 112, 48)
PUMP_LEAF_LIT: RGB = (96, 142, 66)
PUMP_VEIN: RGB = (132, 166, 86)
PUMP_RIPE_DARK: RGB = (62, 84, 38)
PUMP_RIPE_MID: RGB = (92, 114, 48)
PUMP_RIPE_LIT: RGB = (146, 146, 62)
PUMP_FLOWER_DARK: RGB = (206, 146, 26)
PUMP_FLOWER_MID: RGB = (238, 188, 42)
PUMP_FLOWER_LIT: RGB = (252, 226, 98)
PUMP_GREEN_DARK: RGB = (36, 68, 34)
PUMP_GREEN_MID: RGB = (58, 102, 46)
PUMP_GREEN_LIT: RGB = (92, 138, 66)
PUMP_ORANGE_DARK: RGB = (162, 68, 18)
PUMP_ORANGE_MID: RGB = (218, 108, 30)
PUMP_ORANGE_LIT: RGB = (244, 154, 58)
PUMP_STEM_DARK: RGB = (74, 58, 30)
PUMP_STEM_LIT: RGB = (118, 96, 50)

# Sunflower: rough green stem & heart leaves, bright sunny gold petals, dark seed head.
SUN_STEM_DARK: RGB = (58, 92, 40)
SUN_STEM_MID: RGB = (86, 126, 56)
SUN_STEM_LIT: RGB = (118, 158, 76)
SUN_DRY_DARK: RGB = (104, 96, 46)
SUN_DRY_MID: RGB = (140, 126, 58)
SUN_DRY_LIT: RGB = (172, 152, 72)
SUN_PETAL_DARK: RGB = (208, 148, 22)
SUN_PETAL_MID: RGB = (244, 198, 42)
SUN_PETAL_LIT: RGB = (255, 232, 96)
SUN_PETAL_DRY_DARK: RGB = (122, 82, 34)
SUN_PETAL_DRY_MID: RGB = (162, 114, 48)
SUN_PETAL_DRY_LIT: RGB = (188, 138, 64)
SUN_DISC_YOUNG: RGB = (88, 56, 30)
SUN_DISC_RIPE: RGB = (36, 32, 30)
SUN_SEED_GLINT: RGB = (74, 68, 62)

# Beet: glossy deep emerald leaves with vivid crimson-burgundy stems/veins + pale root crown.
BEET_LEAF_DARK: RGB = (42, 82, 42)
BEET_LEAF_MID: RGB = (68, 118, 58)
BEET_LEAF_LIT: RGB = (98, 150, 76)
BEET_LEAF_RIPE_LIT: RGB = (158, 156, 72)
BEET_STEM_DARK: RGB = (116, 26, 52)
BEET_STEM_MID: RGB = (164, 42, 74)
BEET_STEM_LIT: RGB = (204, 74, 102)
BEET_ROOT_DARK: RGB = (176, 148, 134)
BEET_ROOT_MID: RGB = (218, 198, 180)
BEET_ROOT_LIT: RGB = (242, 232, 214)
BEET_ROOT_BLUSH: RGB = (196, 128, 136)

# Potato: rounded compound pinnate green leaves, white-violet star flowers, tan tubers.
POT_LEAF_DARK: RGB = (46, 82, 36)
POT_LEAF_MID: RGB = (74, 118, 52)
POT_LEAF_LIT: RGB = (106, 152, 72)
POT_DRY_DARK: RGB = (104, 82, 42)
POT_DRY_MID: RGB = (146, 118, 58)
POT_DRY_LIT: RGB = (178, 148, 76)
POT_FLOWER_DARK: RGB = (176, 154, 212)
POT_FLOWER_MID: RGB = (224, 212, 242)
POT_FLOWER_LIT: RGB = (250, 248, 255)
POT_FLOWER_EYE: RGB = (232, 188, 52)
POT_TUBER_DARK: RGB = (128, 94, 56)
POT_TUBER_MID: RGB = (172, 134, 84)
POT_TUBER_LIT: RGB = (206, 170, 114)

# Corn: arching strap leaves, feathery tan tassel, green husk -> peeled golden cob.
CORN_LEAF_DARK: RGB = (50, 88, 36)
CORN_LEAF_MID: RGB = (82, 128, 54)
CORN_LEAF_LIT: RGB = (116, 162, 74)
CORN_DRY_DARK: RGB = (126, 98, 50)
CORN_DRY_MID: RGB = (168, 138, 74)
CORN_DRY_LIT: RGB = (202, 172, 102)
CORN_TASSEL_DARK: RGB = (148, 112, 52)
CORN_TASSEL_LIT: RGB = (212, 174, 92)
CORN_COB_DARK: RGB = (182, 124, 28)
CORN_COB_MID: RGB = (228, 182, 52)
CORN_COB_LIT: RGB = (250, 224, 98)


class ProcessCropPainter:
    """Paint seamless 32x32 crop and wild crop sheets matching farming.CropPainter quality."""

    @staticmethod
    def _oval_leaf(
        c: Canvas,
        cx: float,
        cy: float,
        rx: float,
        ry: float,
        angle_rad: float,
        dark: RGB,
        mid: RGB,
        lit: RGB,
        vein: RGB | None,
        cols: tuple[int, int],
        pointed: bool = True,
    ) -> None:
        """Draw a rotated leaf blade with midrib shading and crisp binary alpha."""
        ca, sa = math.cos(angle_rad), math.sin(angle_rad)
        reach = math.ceil(max(rx, ry)) + 2
        for dy in range(-reach, reach + 1):
            for dx in range(-reach, reach + 1):
                lx = (dx * ca + dy * sa) / rx
                ly = (-dx * sa + dy * ca) / ry
                # Optional tapered tip along +lx.
                taper = 1.0 - 0.35 * max(0.0, lx) if pointed else 1.0
                if lx * lx + (ly / max(0.25, taper)) ** 2 > 1.0:
                    continue
                if vein is not None and abs(ly) < 0.16 and -0.8 <= lx <= 0.72:
                    col = vein
                elif ly < -0.18 or lx > 0.35:
                    col = lit
                elif ly > 0.25 or lx < -0.45:
                    col = dark
                else:
                    col = mid
                c.px(cx + dx, cy + dy, col, cols)

    @classmethod
    def _trifoliate(
        cls,
        c: Canvas,
        ax: float,
        ay: float,
        direction: float,
        scale: float,
        pal: tuple[RGB, RGB, RGB],
        cols: tuple[int, int],
    ) -> None:
        """Draw a classic soybean trifoliate leaf: one central + two flanking leaflets."""
        base_ang = math.radians(-90.0 + direction * 34.0)
        # Central leaflet extending farthest.
        tx = ax + math.cos(base_ang) * (3.2 * scale)
        ty = ay + math.sin(base_ang) * (3.2 * scale)
        c.line((ax, ay), (tx, ty), pal[0], cols)
        cls._oval_leaf(
            c,
            tx + math.cos(base_ang) * (1.2 * scale),
            ty + math.sin(base_ang) * (1.2 * scale),
            2.1 * scale,
            1.25 * scale,
            base_ang,
            pal[0],
            pal[1],
            pal[2],
            shift(pal[2], 14),
            cols,
        )
        # Left and right flanking leaflets splayed cleanly.
        for side in (-1, 1):
            ang = base_ang + side * math.radians(56.0)
            lx = ax + math.cos(ang) * (2.2 * scale)
            ly = ay + math.sin(ang) * (2.2 * scale)
            c.line((ax, ay), (lx, ly), pal[0], cols)
            cls._oval_leaf(
                c,
                lx,
                ly,
                1.7 * scale,
                1.1 * scale,
                ang,
                pal[0],
                pal[1],
                pal[2],
                None,
                cols,
            )

    @staticmethod
    def _soy_pod(
        c: Canvas,
        x: float,
        y: float,
        side: float,
        dark: RGB,
        mid: RGB,
        lit: RGB,
        cols: tuple[int, int],
    ) -> None:
        """Draw a plump hanging soybean pod with subtle bean-bulge shading."""
        ex = x + side * 1.6
        ey = y + 4.4
        c.line((x, y), (ex, ey), dark, cols, radius=0.55)
        for t in (0.28, 0.56, 0.82):
            bx = x + (ex - x) * t
            by = y + (ey - y) * t
            c.px(bx, by, lit, cols)
            c.px(bx + side * 0.6, by + 0.2, mid, cols)
            c.px(bx - side * 0.5, by + 0.3, dark, cols)

    @classmethod
    def soybean_strip(cls, stage: int, wild: bool, rng: random.Random) -> Canvas:
        """Paint seamless bushy soybean stems with trifoliate leaves and pods (stages 1-6)."""
        c = Canvas()
        ripe = stage == 6 or wild
        pals = (
            (
                (SOY_RIPE_DARK, SOY_RIPE_MID, SOY_RIPE_LIT),
                (shift(SOY_RIPE_DARK, -8), shift(SOY_RIPE_MID, -10), SOY_RIPE_LIT),
            )
            if ripe
            else (
                (SOY_LEAF_DARK, SOY_LEAF_MID, SOY_LEAF_LIT),
                (
                    shift(SOY_LEAF_DARK, -6),
                    shift(SOY_LEAF_MID, -6),
                    shift(SOY_LEAF_LIT, -4),
                ),
            )
        )
        h_range = {
            1: (6.0, 9.0),
            2: (10.0, 14.5),
            3: (16.0, 21.0),
            4: (20.0, 25.5),
            5: (22.5, 28.5),
            6: (23.0, 29.0),
        }[stage]
        if wild:
            h_range = (21.0, 28.5) if stage >= 5 else (14.0, 20.0)
        panels = ((7.5, (1, 15)), (23.5, (17, 31)))
        pods: list[tuple[float, float, float, tuple[int, int]]] = []
        flowers: list[tuple[float, float, tuple[int, int]]] = []
        for idx, (bx, cols) in enumerate(panels):
            pal = pals[idx % len(pals)]
            h = rng.uniform(*h_range)
            sway = rng.uniform(-2.0, 2.0)
            # Slender branching stem.
            c.line((bx, 31.0), (bx + sway, 31.0 - h), pal[0], cols)
            if stage == 1:
                cx, cy = bx + sway * 0.7, 31.0 - h * 0.65
                cls._oval_leaf(
                    c,
                    cx - 2.2,
                    cy,
                    2.0,
                    1.2,
                    -0.4,
                    pal[0],
                    pal[1],
                    pal[2],
                    None,
                    cols,
                )
                cls._oval_leaf(
                    c,
                    cx + 2.2,
                    cy,
                    2.0,
                    1.2,
                    0.4,
                    pal[0],
                    pal[1],
                    pal[2],
                    None,
                    cols,
                )
                continue
            nodes = (
                [(0.55, -0.7), (0.85, 0.7)]
                if stage == 2
                else [(0.36, -0.85), (0.62, 0.85), (0.88, -0.35)]
                if not wild
                else [(0.42, -0.9), (0.72, 0.9), (0.90, -0.2)]
            )
            scale = 0.78 if stage == 2 else 0.95 if not wild else 0.76
            for nt, ndir in nodes:
                nx = bx + sway * nt
                ny = 31.0 - h * nt
                cls._trifoliate(c, nx, ny, ndir, scale, pal, cols)
                if stage == 4 and nt >= 0.35:
                    flowers.append((nx - ndir * 0.8, ny + 0.5, cols))
                if stage >= 5 or (wild and stage >= 5):
                    pods.append((nx + ndir * 0.9, ny + 0.8, -ndir, cols))
                    if stage == 6 or wild:
                        pods.append((nx - ndir * 0.6, ny + 1.4, ndir * 0.8, cols))
        # Paint blossoms and pods LAST so they read sharply against leaves.
        for fx, fy, cols in flowers:
            c.blossom(
                fx,
                fy,
                1.3,
                (176, 168, 198),
                SOY_FLOWER_PALE,
                (252, 248, 255),
                (224, 196, 118),
                cols=cols,
                notched=False,
            )
        for px, py, side, cols in pods:
            if ripe:
                cls._soy_pod(
                    c,
                    px,
                    py,
                    side,
                    SOY_POD_DRY_DARK,
                    SOY_POD_DRY_MID,
                    SOY_POD_DRY_LIT,
                    cols,
                )
            else:
                cls._soy_pod(
                    c,
                    px,
                    py,
                    side,
                    SOY_POD_GREEN_DARK,
                    (104, 152, 56),
                    SOY_POD_GREEN_LIT,
                    cols,
                )
        c.clear_top()
        return c

    @staticmethod
    def _broad_squash_leaf(
        c: Canvas,
        cx: float,
        cy: float,
        rx: float,
        ry: float,
        pal: tuple[RGB, RGB, RGB],
        vein: RGB,
        cols: tuple[int, int],
    ) -> None:
        """Draw a large lobed rounded pumpkin leaf with radiating pale palmate veins."""
        for dy in range(-math.ceil(ry) - 2, math.ceil(ry) + 3):
            for dx in range(-math.ceil(rx) - 2, math.ceil(rx) + 3):
                ang = math.atan2(dy, dx)
                lobe = 1.0 + 0.14 * math.cos(ang * 5.0 - math.pi * 0.5)
                # Classic basal notch where the petiole enters the heart-shaped blade.
                if dy > ry * 0.35 and abs(dx) < rx * 0.28:
                    continue
                norm = math.hypot(dx / (rx * lobe), dy / (ry * lobe))
                if norm > 1.0:
                    continue
                dist_vein = min(
                    abs(dx),
                    abs(dx * 0.65 - dy * 0.55),
                    abs(dx * 0.65 + dy * 0.55),
                )
                if dist_vein < 0.72 and norm < 0.78:
                    col = vein
                elif norm > 0.78 or dy > ry * 0.35:
                    col = pal[0]
                elif dy < -ry * 0.15:
                    col = pal[2]
                else:
                    col = pal[1]
                c.px(cx + dx, cy + dy, col, cols)

    @classmethod
    def pumpkin_leaf_strip(
        cls, stage: int, flower: bool, ripe: bool, rng: random.Random
    ) -> Canvas:
        """Paint broad scalloped squash leaves on trailing petioles (optional yellow blossom)."""
        c = Canvas()
        pal = (
            (PUMP_RIPE_DARK, PUMP_RIPE_MID, PUMP_RIPE_LIT)
            if ripe
            else (PUMP_LEAF_DARK, PUMP_LEAF_MID, PUMP_LEAF_LIT)
        )
        vein = shift(pal[2], 18) if ripe else PUMP_VEIN
        if stage == 1:
            for bx, cols in ((7.5, (1, 15)), (23.5, (17, 31))):
                c.line((bx, 31.0), (bx, 22.0), pal[0], cols)
                cls._oval_leaf(
                    c,
                    bx - 2.6,
                    21.5,
                    2.5,
                    1.8,
                    -0.35,
                    pal[0],
                    pal[1],
                    pal[2],
                    vein,
                    cols,
                    False,
                )
                cls._oval_leaf(
                    c,
                    bx + 2.6,
                    21.5,
                    2.5,
                    1.8,
                    0.35,
                    pal[0],
                    pal[1],
                    pal[2],
                    vein,
                    cols,
                    False,
                )
        elif stage == 2:
            for bx, cols in ((7.5, (1, 15)), (23.5, (17, 31))):
                c.line(
                    (bx, 31.0),
                    (bx + rng.uniform(-1, 1), 19.0),
                    pal[0],
                    cols,
                    radius=0.35,
                )
                cls._broad_squash_leaf(c, bx, 18.0, 4.8, 4.2, pal, vein, cols)
        else:
            # Left panel: big broad mature leaf; Right panel: tilted leaf or yellow squash blossom!
            c.line((7.5, 31.0), (7.5, 14.0), pal[0], (1, 15), radius=0.45)
            cls._broad_squash_leaf(c, 7.5, 13.5, 6.2, 5.8, pal, vein, (1, 15))
            if flower:
                c.line((23.5, 31.0), (23.5, 18.0), pal[0], (17, 31), radius=0.4)
                cls._broad_squash_leaf(c, 23.5, 20.0, 5.2, 4.2, pal, vein, (17, 31))
                # Bold 5-point sunny yellow squash flower perched on the vine.
                c.line((23.5, 19.5), (23.5, 10.5), pal[0], (17, 31), radius=0.35)
                c.blossom(
                    23.5,
                    9.8,
                    3.8,
                    PUMP_FLOWER_DARK,
                    PUMP_FLOWER_MID,
                    PUMP_FLOWER_LIT,
                    (196, 124, 24),
                    cols=(17, 31),
                    notched=True,
                )
            else:
                c.line((23.5, 31.0), (23.5, 15.0), pal[0], (17, 31), radius=0.45)
                cls._broad_squash_leaf(
                    c,
                    23.5,
                    14.8,
                    5.8,
                    5.4,
                    (shift(pal[0], -5), shift(pal[1], -5), pal[2]),
                    vein,
                    (17, 31),
                )
        c.clear_top()
        return c

    @staticmethod
    def pumpkin_fruit_side(ripe: bool, rng: random.Random) -> Canvas:
        """Paint plump softly ribbed pumpkin rind panel (2 wide lobes per facet, barrel curve)."""
        c = Canvas()
        dark = PUMP_ORANGE_DARK if ripe else PUMP_GREEN_DARK
        mid = PUMP_ORANGE_MID if ripe else PUMP_GREEN_MID
        lit = PUMP_ORANGE_LIT if ripe else PUMP_GREEN_LIT
        for y in range(4, 32):
            v = (y - 4) / 27.0
            half_w = 15.6 * (0.86 + 0.16 * math.sin(v * math.pi))
            for x in range(32):
                dx = abs(x - 15.5)
                if dx > half_w:
                    continue
                # Two broad rounded ribs per facet read much plumper than thin stripes.
                rib = math.cos(x * math.tau / 16.0 - math.pi)
                if rib < -0.62:
                    col = dark
                elif rib > 0.35:
                    col = lit
                else:
                    col = mid
                if y > 26:
                    col = blend_rgb(col, dark, (y - 26) / 7.0)
                elif y < 8:
                    col = blend_rgb(col, lit, (8 - y) / 9.0)
                c.px(x, y, shift(col, rng.randint(-4, 4)))
        return c

    @staticmethod
    def pumpkin_fruit_top(ripe: bool, rng: random.Random) -> Canvas:
        """Paint radial ribbed circular pumpkin crown cap closing the 3D multi-card fruit."""
        c = Canvas()
        dark = PUMP_ORANGE_DARK if ripe else PUMP_GREEN_DARK
        mid = PUMP_ORANGE_MID if ripe else PUMP_GREEN_MID
        lit = PUMP_ORANGE_LIT if ripe else PUMP_GREEN_LIT
        for y in range(32):
            for x in range(32):
                dx, dy = x - 15.5, y - 15.5
                r = math.hypot(dx, dy)
                if r > 15.0:
                    continue
                ang = math.atan2(dy, dx)
                rib = math.sin(ang * 6.0)
                col = dark if rib < -0.55 else lit if rib > 0.52 else mid
                if r < 4.5:
                    col = blend_rgb(col, PUMP_STEM_DARK, 0.55)
                c.px(x, y, shift(col, rng.randint(-4, 4)))
        return c

    @staticmethod
    def pumpkin_fruit_stem(rng: random.Random) -> Canvas:
        """Paint gnarled crooked woody olive-brown pumpkin stem."""
        c = Canvas()
        prev = (15.5, 31.0)
        for i in range(1, 9):
            t = i / 8.0
            nx = 15.5 + 3.2 * (t**1.6)
            ny = 31.0 - 20.0 * t
            c.line(
                prev,
                (nx, ny),
                PUMP_STEM_LIT if i % 2 == 0 else PUMP_STEM_DARK,
                radius=1.7 - 0.5 * t,
            )
            prev = (nx, ny)
        c.clear_top()
        return c

    @staticmethod
    def sunflower_stalk(dry: bool, rng: random.Random) -> Canvas:
        """Paint a sturdy slightly ridged sunflower stalk strip (used in 3-card round stalk)."""
        c = Canvas()
        pal = (
            (SUN_DRY_DARK, SUN_DRY_MID, SUN_DRY_LIT)
            if dry
            else (SUN_STEM_DARK, SUN_STEM_MID, SUN_STEM_LIT)
        )
        for y in range(2, 32):
            t = (31 - y) / 29.0
            base_w = 2.6 if t < 0.25 else 2.0 if t < 0.8 else 1.5
            for x in range(12, 21):
                if abs(x - 15.5) > base_w:
                    continue
                col = pal[0] if x < 15 else pal[2] if x > 16 else pal[1]
                if y % 6 == 0:
                    col = shift(col, -10)
                c.px(x, y, shift(col, rng.randint(-4, 4)))
        c.clear_top()
        return c

    @classmethod
    def sunflower_leaf_strip(cls, dry: bool, rng: random.Random) -> Canvas:
        """Paint rough broad heart-shaped sunflower leaves projecting off sturdy petioles."""
        c = Canvas()
        pal = (
            (SUN_DRY_DARK, SUN_DRY_MID, SUN_DRY_LIT)
            if dry
            else (SUN_STEM_DARK, SUN_STEM_MID, SUN_STEM_LIT)
        )
        vein = shift(pal[2], 14)
        for bx, cols in ((7.5, (1, 15)), (23.5, (17, 31))):
            c.line(
                (bx, 31.0),
                (bx + rng.uniform(-0.8, 0.8), 16.0),
                pal[0],
                cols,
                radius=0.45,
            )
            cls._broad_squash_leaf(c, bx, 13.5, 5.8, 7.2, pal, vein, cols)
        c.clear_top()
        return c

    @staticmethod
    def sunflower_head(mode: str, rng: random.Random) -> Canvas:
        """Paint sunflower head card ('bloom', 'disc_ripe', 'calyx', 'bud', 'dry_head')."""
        c = Canvas()
        cx, cy = 15.5, 15.5
        if mode == "calyx":
            for y in range(32):
                for x in range(32):
                    dx, dy = x - cx, y - cy
                    r = math.hypot(dx, dy)
                    ang = math.atan2(dy, dx)
                    bract = 10.6 + 2.6 * (math.cos(ang * 10.0) > 0.25)
                    if r <= bract:
                        col = (
                            SUN_STEM_DARK
                            if r > 8.4
                            else SUN_STEM_LIT
                            if r < 4.5
                            else SUN_STEM_MID
                        )
                        c.px(x, y, shift(col, rng.randint(-4, 4)))
            return c
        if mode == "bud":
            for y in range(32):
                for x in range(32):
                    dx, dy = x - cx, y - cy
                    r = math.hypot(dx, dy)
                    ang = math.atan2(dy, dx)
                    star = 7.2 + 3.4 * max(0.0, math.cos(ang * 7.0))
                    if r <= star:
                        col = (
                            SUN_PETAL_MID
                            if r < 3.2
                            else SUN_STEM_DARK
                            if r > 6.5
                            else SUN_STEM_MID
                        )
                        c.px(x, y, shift(col, rng.randint(-4, 4)))
            return c
        if mode == "bloom":
            for y in range(32):
                for x in range(32):
                    dx, dy = x - cx, y - cy
                    r = math.hypot(dx, dy)
                    ang = math.atan2(dy, dx)
                    petal_r = 11.4 + 4.0 * (abs(math.sin(ang * 7.0)) ** 0.72)
                    if 6.2 <= r <= petal_r:
                        edge = r > petal_r - 1.8
                        col = (
                            SUN_PETAL_DARK
                            if r < 7.6 or edge
                            else SUN_PETAL_LIT
                            if dy < 0
                            else SUN_PETAL_MID
                        )
                        c.px(x, y, shift(col, rng.randint(-5, 5)))
                    elif r < 6.4:
                        col = (
                            SUN_DISC_YOUNG
                            if (x + y) % 2 == 0
                            else shift(SUN_DISC_YOUNG, 16)
                        )
                        c.px(x, y, shift(col, rng.randint(-4, 4)))
            return c
        # 'dry_head': drooping dark charcoal-black seeded disc with ragged dry amber petals.
        for y in range(32):
            for x in range(32):
                dx, dy = x - cx, y - cy
                r = math.hypot(dx, dy)
                ang = math.atan2(dy, dx)
                petal_r = 10.2 + 3.2 * (abs(math.sin(ang * 6.5 + 0.4)) ** 1.1)
                if 7.6 <= r <= petal_r and math.sin(ang * 13.0) > -0.45:
                    col = (
                        SUN_PETAL_DRY_DARK
                        if r < 8.8 or r > petal_r - 1.5
                        else SUN_PETAL_DRY_LIT
                        if (x + y) % 3 == 0
                        else SUN_PETAL_DRY_MID
                    )
                    c.px(x, y, shift(col, rng.randint(-5, 5)))
                elif r < 8.2:
                    # Crisp packed black seeds with faint pale ridges so disc reads richly dark.
                    seed = (x % 2 == 0) and (y % 2 == 0)
                    col = SUN_SEED_GLINT if (seed and r < 6.8) else SUN_DISC_RIPE
                    c.px(x, y, shift(col, rng.randint(-3, 3)))
        return c

    @staticmethod
    def _beet_leaf_blade(
        c: Canvas,
        bx: float,
        y_top: int,
        rx: float,
        ripe: bool,
        cols: tuple[int, int],
        rng: random.Random,
    ) -> None:
        """Draw one broad glossy beet leaf with unmistakable crimson-burgundy petiole & veins."""
        mid_y = (y_top + 20) * 0.5
        ry = max(4.0, (22.0 - y_top) * 0.52)
        for y in range(y_top, 32):
            if y >= 21:
                c.px(bx, y, BEET_STEM_MID, cols)
                c.px(bx - 0.8, y, BEET_STEM_DARK, cols)
                if y >= 24:
                    c.px(bx + 0.8, y, BEET_STEM_LIT, cols)
            else:
                dy = (y - mid_y) / ry
                w = (
                    rx
                    * math.sqrt(max(0.0, 1.0 - dy * dy))
                    * (1.0 + 0.12 * math.sin(y * 1.1))
                )
                for dx in range(-math.ceil(w) - 1, math.ceil(w) + 2):
                    if abs(dx) > w:
                        continue
                    dist_norm = abs(dx) / max(0.6, w)
                    is_midrib = abs(dx) <= 0.7
                    is_side_vein = (y % 4 == 0) and abs(dx) < w * 0.72 and abs(dx) > 1.0
                    if is_midrib:
                        col = BEET_STEM_LIT if y < 14 else BEET_STEM_MID
                    elif is_side_vein:
                        col = blend_rgb(BEET_STEM_MID, BEET_LEAF_DARK, 0.35)
                    elif ripe and dist_norm > 0.72:
                        col = BEET_LEAF_RIPE_LIT
                    elif dy < -0.25 or dx < -w * 0.35:
                        col = BEET_LEAF_LIT
                    elif dist_norm > 0.78:
                        col = BEET_LEAF_DARK
                    else:
                        col = BEET_LEAF_MID
                    c.px(bx + dx, y, shift(col, rng.randint(-4, 4)), cols)

    @classmethod
    def beet_leaf_strip(cls, stage: int, rng: random.Random) -> Canvas:
        """Paint twin beet leaves with glowing red stalks (stage 1-2 sprouts, 3-5 full, 6 ripe)."""
        c = Canvas()
        ripe = stage == 6
        if stage == 1:
            for bx, cols in ((7.5, (1, 15)), (23.5, (17, 31))):
                c.line((bx, 31.0), (bx, 23.0), BEET_STEM_MID, cols)
                cls._oval_leaf(
                    c,
                    bx - 2.2,
                    22.0,
                    2.0,
                    2.6,
                    -0.45,
                    BEET_LEAF_DARK,
                    BEET_LEAF_MID,
                    BEET_LEAF_LIT,
                    BEET_STEM_LIT,
                    cols,
                )
                cls._oval_leaf(
                    c,
                    bx + 2.2,
                    22.0,
                    2.0,
                    2.6,
                    0.45,
                    BEET_LEAF_DARK,
                    BEET_LEAF_MID,
                    BEET_LEAF_LIT,
                    BEET_STEM_LIT,
                    cols,
                )
        elif stage == 2:
            cls._beet_leaf_blade(c, 7.5, 13, 3.8, False, (1, 15), rng)
            cls._beet_leaf_blade(c, 23.5, 15, 3.4, False, (17, 31), rng)
        else:
            cls._beet_leaf_blade(c, 7.5, 3, 5.4, ripe, (1, 15), rng)
            cls._beet_leaf_blade(c, 23.5, 5, 4.9, ripe, (17, 31), rng)
        c.clear_top()
        return c

    @staticmethod
    def beet_root_side(rng: random.Random) -> Canvas:
        """Paint plump pale cream-rosy beet root shoulder panel with soft earthy texture."""
        c = Canvas()
        for y in range(6, 32):
            v = (y - 6) / 25.0
            half_w = 14.8 * (0.76 + 0.26 * math.sin(v * math.pi * 0.9))
            for x in range(32):
                if abs(x - 15.5) > half_w:
                    continue
                col = blend_rgb(BEET_ROOT_LIT, BEET_ROOT_DARK, v * 0.78)
                if y < 14:
                    col = blend_rgb(col, BEET_ROOT_BLUSH, (14 - y) / 16.0)
                if rng.random() < 0.08:
                    col = shift(col, -8)
                c.px(x, y, shift(col, rng.randint(-4, 4)))
        return c

    @staticmethod
    def beet_root_top(rng: random.Random) -> Canvas:
        """Paint pale creamy-beige beet crown top with tiny crimson stem scars."""
        c = Canvas()
        for y in range(32):
            for x in range(32):
                r = math.hypot(x - 15.5, y - 15.5)
                if r > 14.5:
                    continue
                if r < 4.5:
                    col = BEET_STEM_MID if r < 2.2 else BEET_ROOT_BLUSH
                else:
                    col = blend_rgb(BEET_ROOT_LIT, BEET_ROOT_MID, r / 15.0)
                c.px(x, y, shift(col, rng.randint(-4, 4)))
        return c

    @classmethod
    def potato_strip(
        cls, stage: int, flowers: int, dry: bool, rng: random.Random
    ) -> Canvas:
        """Paint compound pinnate potato stems with optional white-violet star blooms."""
        c = Canvas()
        pal = (
            (POT_DRY_DARK, POT_DRY_MID, POT_DRY_LIT)
            if dry
            else (POT_LEAF_DARK, POT_LEAF_MID, POT_LEAF_LIT)
        )
        h_range = {
            1: (6.0, 9.0),
            2: (11.0, 15.5),
            3: (17.0, 22.0),
            4: (21.0, 26.0),
            5: (23.0, 28.5),
            6: (22.0, 27.5),
        }[stage]
        bloom_pts: list[tuple[float, float, tuple[int, int]]] = []
        for idx, (bx, cols) in enumerate(((7.5, (1, 15)), (23.5, (17, 31)))):
            h = rng.uniform(*h_range)
            sway = rng.uniform(-1.8, 1.8)
            c.line((bx, 31.0), (bx + sway, 31.0 - h), pal[0], cols)
            pairs = 1 if stage == 1 else 2 if stage == 2 else 3
            for pi in range(pairs):
                t = 0.30 + 0.54 * pi / max(1, pairs)
                ny = 31.0 - h * t
                nx = bx + sway * t
                for side in (-1, 1):
                    # Stagger left/right heights and angles organically (never rigid fishbone ladders!).
                    oy = rng.uniform(-1.3, 1.3)
                    reach = (2.6 if stage >= 3 else 2.0) * rng.uniform(0.85, 1.15)
                    ang = math.radians(
                        side * rng.uniform(-34.0, -8.0) + (0 if side > 0 else 180)
                    )
                    c.line(
                        (nx, ny + oy * 0.4),
                        (nx + side * reach * 0.65, ny + oy),
                        pal[0],
                        cols,
                    )
                    cls._oval_leaf(
                        c,
                        nx + side * reach,
                        ny + oy,
                        (2.4 if stage >= 3 else 1.9) * rng.uniform(0.9, 1.15),
                        (1.8 if stage >= 3 else 1.4) * rng.uniform(0.9, 1.15),
                        ang,
                        pal[0],
                        pal[1],
                        pal[2],
                        None,
                        cols,
                    )
            # Plump terminal oval leaflet crowning each pinnate frond.
            tx, ty = bx + sway, 31.0 - h
            cls._oval_leaf(
                c,
                tx,
                ty + 0.4,
                2.2,
                1.5,
                -math.pi * 0.5,
                pal[0],
                pal[1],
                pal[2],
                None,
                cols,
            )
            if flowers > 0 and (idx < flowers):
                fx = max(cols[0] + 2.5, min(cols[1] - 2.5, tx + rng.uniform(-2.0, 2.0)))
                fy = max(3.0, ty - 1.5)
                c.line((tx, ty), (fx, fy), pal[0], cols)
                bloom_pts.append((fx, fy, cols))
                if flowers >= 2:
                    f2x = max(
                        cols[0] + 2.5,
                        min(
                            cols[1] - 2.5, bx - sway * 0.6 + (2.5 if idx == 0 else -2.5)
                        ),
                    )
                    f2y = max(4.0, ny - 2.0)
                    c.line((bx + sway * 0.6, ny), (f2x, f2y), pal[0], cols)
                    bloom_pts.append((f2x, f2y, cols))
        for fx, fy, cols in bloom_pts:
            c.blossom(
                fx,
                fy,
                2.2,
                POT_FLOWER_DARK,
                POT_FLOWER_MID,
                POT_FLOWER_LIT,
                POT_FLOWER_EYE,
                cols=cols,
                notched=True,
            )
        c.clear_top()
        return c

    @staticmethod
    def potato_tuber_sheet(top: bool, rng: random.Random) -> Canvas:
        """Paint warm dusty tan-ochre potato tuber half peeking out of ridged soil."""
        c = Canvas()
        for y in range(4 if top else 8, 32):
            for x in range(32):
                dx = (x - 15.5) / 14.2
                dy = (y - (16.0 if top else 22.0)) / (11.5 if top else 13.0)
                d = math.hypot(dx, dy)
                if d > 1.0:
                    continue
                if d > 0.78 or dy > 0.45:
                    col = POT_TUBER_DARK
                elif dy < -0.2 or dx < -0.3:
                    col = POT_TUBER_LIT
                else:
                    col = POT_TUBER_MID
                c.px(x, y, shift(col, rng.randint(-4, 4)))
        for ex, ey in ((11, 14), (21, 16), (16, 22)) if top else ((12, 18), (20, 21)):
            c.px(ex, ey, (94, 68, 42))
            c.px(ex + 1, ey, POT_TUBER_DARK)
        return c

    @staticmethod
    def corn_stalk(dry: bool, rng: random.Random) -> Canvas:
        """Paint sturdy jointed bamboo-like corn stalk with darker horizontal nodes."""
        c = Canvas()
        pal = (
            (CORN_DRY_DARK, CORN_DRY_MID, CORN_DRY_LIT)
            if dry
            else (CORN_LEAF_DARK, CORN_LEAF_MID, CORN_LEAF_LIT)
        )
        for y in range(1, 32):
            node = y in (8, 16, 24)
            for x in range(13, 19):
                col = (
                    shift(pal[0], -14)
                    if node
                    else pal[0]
                    if x == 13
                    else pal[2]
                    if x >= 17
                    else pal[1]
                )
                c.px(x, y, shift(col, rng.randint(-3, 3)))
        return c

    @staticmethod
    def corn_arch_leaf(dry: bool, rng: random.Random) -> Canvas:
        """Paint a long graceful arching drooping maize strap leaf curving from stalk outward."""
        c = Canvas()
        pal = (
            (CORN_DRY_DARK, CORN_DRY_MID, CORN_DRY_LIT)
            if dry
            else (CORN_LEAF_DARK, CORN_LEAF_MID, CORN_LEAF_LIT)
        )
        midrib = shift(pal[2], 18)
        for i in range(60):
            t = i / 59.0
            # Sweep smoothly out from stalk base (x=2, y=24), arch high (y=6), droop low (x=30, y=25).
            cx = 1.5 + 29.0 * t
            cy = 24.0 - 22.0 * math.sin(t * math.pi * 0.88) + 12.0 * (t**2.2)
            half_h = 3.0 * math.sin(math.pi * (t**0.72)) + 0.45
            for dy in range(-math.ceil(half_h), math.ceil(half_h) + 1):
                if abs(dy) > half_h:
                    continue
                col = (
                    midrib
                    if dy == 0 and t < 0.78
                    else pal[2]
                    if dy < 0
                    else pal[0]
                    if dy > half_h * 0.4
                    else pal[1]
                )
                c.px(cx, cy + dy, shift(col, rng.randint(-4, 4)))
        c.clear_top()
        return c

    @staticmethod
    def corn_tassel(dry: bool, rng: random.Random) -> Canvas:
        """Paint feathery branching golden-tan corn tassel rising from stalk apex."""
        c = Canvas()
        d_col = shift(CORN_TASSEL_DARK, -8) if dry else CORN_TASSEL_DARK
        l_col = shift(CORN_TASSEL_LIT, 10) if dry else CORN_TASSEL_LIT
        c.line((15.5, 31.0), (15.5, 4.0), d_col, radius=0.4)
        for side in (-1, 1):
            for by, span, rise in ((23, 8.5, 9), (17, 7.0, 10), (12, 4.5, 7)):
                prev = (15.5, float(by))
                for k in range(1, 7):
                    t = k / 6.0
                    nx = 15.5 + side * span * t
                    ny = by - rise * t + 2.5 * (t**2.1)
                    c.line(prev, (nx, ny), l_col if k % 2 == 0 else d_col)
                    if k % 2 == 1:
                        c.px(nx, ny - 1, l_col)
                    prev = (nx, ny)
        c.clear_top()
        return c

    @staticmethod
    def corn_ear(ripe: bool, rng: random.Random) -> Canvas:
        """Paint husked corn ear: plump green husk (stage 5) or peeled golden cob (stage 6)."""
        c = Canvas()
        cx = 15.5
        for y in range(4, 32):
            t = (31 - y) / 27.0
            hw = 5.4 * (math.sin(t * math.pi * 0.92) ** 0.65)
            for x in range(32):
                if abs(x - cx) > hw:
                    continue
                if ripe and t > 0.34:
                    # Upper two-thirds exposed bright golden kernel rows!
                    kx, ky = x % 2, y % 2
                    col = (
                        CORN_COB_DARK
                        if (kx == 0 and ky == 0)
                        else CORN_COB_LIT
                        if (kx == 1 and ky == 1)
                        else CORN_COB_MID
                    )
                elif ripe:
                    # Dry peeled tan-parchment husk clutching the base.
                    col = (
                        CORN_DRY_DARK
                        if abs(x - cx) > hw * 0.7
                        else CORN_DRY_LIT
                        if x < cx
                        else CORN_DRY_MID
                    )
                else:
                    # Tight bright green husk rib lines.
                    rib = 10 if (x % 3 == 1) else -10 if (x % 3 == 0) else 0
                    col = shift(CORN_LEAF_LIT if x < cx else CORN_LEAF_MID, rib)
                c.px(x, y, shift(col, rng.randint(-4, 4)))
        if ripe:
            # Two flared dry husk wings peeling outward to make the golden ear pop from afar!
            c.line((cx - 4.0, 22.0), (cx - 9.0, 14.0), CORN_DRY_MID, radius=0.8)
            c.line((cx + 4.0, 22.0), (cx + 8.5, 13.0), CORN_DRY_DARK, radius=0.8)
        else:
            # Soft silky brownish tassel threads poking from the green ear tip.
            c.line((cx - 1.0, 5.0), (cx - 3.0, 1.5), CORN_TASSEL_DARK)
            c.line((cx + 1.0, 5.0), (cx + 3.0, 2.0), CORN_TASSEL_LIT)
        c.clear_top()
        return c


# ---------------------------------------------------------------------------
# 5. Crop & wild crop 3D card modelers (zero X-crosses, <= 16 cards per block)
# ---------------------------------------------------------------------------


class ProcessCropModeler:
    """Assemble organic non-intersecting crop & wild models (<= 16 cards, zero X-crosses)."""

    @staticmethod
    def _fruit_volume(
        side_key: str,
        top_key: str,
        stem_key: str | None,
        cx: float,
        cz: float,
        radius: float,
        height: float,
        sides: int = 6,
        top_size: float | None = None,
    ) -> list[Card]:
        """Build a closed 3D ribbed pumpkin volume from angled facet cards + top cap + stem."""
        cards: list[Card] = []
        # Overlap edges slightly (~15%) around the hexagon so zero gaps show from any angle.
        facet_w = 2.0 * radius * math.tan(math.pi / sides) * 1.18
        for k in range(sides):
            ang = math.tau * k / sides + 0.18
            px = cx + math.sin(ang) * radius
            pz = cz + math.cos(ang) * radius
            yaw = math.degrees(ang)
            cards.append(
                CardBuilder.upright(
                    side_key,
                    px,
                    pz,
                    facet_w,
                    height,
                    (0, 2, 32, 32),
                    (-6.0, yaw, 0.0),
                    y=0.0,
                    shade=(0.72, 1.0),
                )
            )
        cap_w = top_size or (radius * 2.15)
        cards.append(
            CardBuilder.flat(
                top_key,
                cx,
                height - 0.22,
                cz,
                cap_w,
                cap_w,
                (0, 0, 32, 32),
                (0.0, 15.0, 0.0),
                shade=(0.94, 1.0),
            )
        )
        if stem_key is not None:
            cards.append(
                CardBuilder.upright(
                    stem_key,
                    cx,
                    cz,
                    2.6,
                    3.0,
                    (10, 8, 24, 32),
                    (6.0, 32.0, 0.0),
                    y=height - 0.35,
                    shade=(0.82, 1.0),
                )
            )
        return cards

    @staticmethod
    def _radial_bush(
        key: str,
        count: int,
        width: float,
        height: float,
        uv_top: int,
        rng: random.Random,
        radii: tuple[float, float] = (1.6, 4.4),
        pitch_range: tuple[float, float] = (10.0, 28.0),
    ) -> list[Card]:
        """Fan whole 16-px panel cards radially outward 360 deg (round top-down, zero X-cross)."""
        cards: list[Card] = []
        yaw0 = rng.uniform(0, 360)
        slots = ((1, uv_top, 15, 32), (17, uv_top, 31, 32))
        for k in range(count):
            yaw = yaw0 + k * (360.0 / count) + rng.uniform(-22, 22)
            rad = math.radians(yaw)
            dist = rng.uniform(*radii)
            x = max(2.2, min(13.8, 8.0 + math.sin(rad) * dist))
            z = max(2.2, min(13.8, 8.0 + math.cos(rad) * dist))
            h = height * rng.uniform(0.84, 1.12)
            w = width * rng.uniform(0.88, 1.08)
            cards.append(
                CardBuilder.upright(
                    key,
                    x,
                    z,
                    w,
                    h,
                    slots[(k + rng.randrange(2)) % 2],
                    (rng.uniform(*pitch_range), yaw, rng.uniform(-5, 5)),
                )
            )
        return cards

    @classmethod
    def soybean_model(
        cls, stage: int, variant: int
    ) -> tuple[dict[str, str], list[Card]]:
        """Build bushy slender-stemmed soybean clumps fanning radially 360 deg (5..12 cards)."""
        rng = random.Random(f"process:model:soybean:{stage}:{variant}")
        specs = {
            1: (5, 7.6, 3.6, 20, (1.5, 4.0), (10, 26)),
            2: (6, 7.8, 5.8, 14, (1.6, 4.2), (12, 28)),
            3: (8, 8.0, 8.2, 8, (1.6, 4.4), (12, 30)),
            4: (9, 8.0, 10.2, 4, (1.6, 4.6), (14, 32)),
            5: (11, 8.0, 11.4, 2, (1.8, 4.8), (16, 34)),
            6: (12, 8.0, 12.2, 2, (1.8, 4.8), (18, 38)),
        }
        count, w, h, uv_top, radii, pitch = specs[stage]
        return {"sheet": f"plant/crop_soybean_{stage}"}, cls._radial_bush(
            "sheet", count, w, h, uv_top, rng, radii=radii, pitch_range=pitch
        )

    @classmethod
    def pumpkin_model(
        cls, stage: int, variant: int
    ) -> tuple[dict[str, str], list[Card]]:
        """Build messy broad-leaf pumpkin vines; stages 5-6 feature plump squat 3D gourds."""
        rng = random.Random(f"process:model:pumpkin:{stage}:{variant}")
        if stage in (1, 2):
            tex = {"leaf": f"plant/crop_pumpkin_{stage}"}
            return tex, cls._radial_bush(
                "leaf",
                4 if stage == 1 else 6,
                7.8,
                3.4 if stage == 1 else 5.2,
                16 if stage == 1 else 10,
                rng,
                radii=(1.6, 4.6),
                pitch_range=(46, 68),
            )
        if stage in (3, 4):
            tex = {"leaf": f"plant/crop_pumpkin_{stage}"}
            return tex, cls._radial_bush(
                "leaf",
                8 if stage == 3 else 10,
                8.8,
                7.4 if stage == 3 else 8.4,
                4 if stage == 3 else 3,
                rng,
                radii=(1.4, 4.8),
                pitch_range=(48, 72),
            )
        ripe = stage == 6
        tex = {
            "leaf": "plant/crop_pumpkin_6" if ripe else "plant/crop_pumpkin_3",
            "f_side": "plant/crop_pumpkin_orange_side"
            if ripe
            else "plant/crop_pumpkin_green_side",
            "f_top": "plant/crop_pumpkin_orange_top"
            if ripe
            else "plant/crop_pumpkin_green_top",
        }
        if ripe:
            tex["stem"] = "plant/crop_pumpkin_stem"
        # Offset each pumpkin organically across variants so a 6x6 patch never looks like a grid.
        ox, oz = rng.uniform(-2.0, 2.0), rng.uniform(-2.0, 2.0)
        cards = cls._fruit_volume(
            "f_side",
            "f_top",
            "stem" if ripe else None,
            8.0 + ox,
            8.0 + oz,
            radius=3.05 if ripe else 1.75,
            height=4.0 if ripe else 2.6,
            sides=6,
            top_size=5.8 if ripe else 3.3,
        )
        # Re-pitch side facets slightly more inward so the gourd reads plump and oblate!
        for fc in cards[:6]:
            fc["rotate"][0] = -11.0
        # 8 huge messy overlapping leaves hugging the gourd base and trailing wide.
        yaw0 = rng.uniform(0, 360)
        slots = ((1, 4, 15, 32), (17, 4, 31, 32))
        for k in range(8):
            yaw = yaw0 + k * 45.0 + rng.uniform(-34, 34)
            rad = math.radians(yaw)
            dist = rng.uniform(1.4, 4.2) if ripe else rng.uniform(1.2, 4.0)
            lx = 8.0 + ox * 0.4 + math.sin(rad) * dist
            lz = 8.0 + oz * 0.4 + math.cos(rad) * dist
            cards.append(
                CardBuilder.upright(
                    "leaf",
                    lx,
                    lz,
                    rng.uniform(7.4, 10.2),
                    rng.uniform(7.2, 10.0),
                    slots[k % 2],
                    (rng.uniform(58, 78), yaw, rng.uniform(-9, 9)),
                    y=0.0,
                    shade=(0.80, 1.0),
                )
            )
        return tex, cards

    @classmethod
    def sunflower_model(
        cls, stage: int, variant: int
    ) -> tuple[dict[str, str], list[Card]]:
        """Build tall single-stalk sunflower (4 -> ~24 units); stage 5 bright, stage 6 bowed dark."""
        rng = random.Random(f"process:model:sunflower:{stage}:{variant}")
        dry = stage == 6
        h = {1: 4.8, 2: 9.8, 3: 15.2, 4: 20.0, 5: 23.8, 6: 22.8}[stage] + rng.uniform(
            -1.0, 1.2
        )
        tex: dict[str, str] = {
            "stalk": "plant/crop_sunflower_stalk_dry"
            if dry
            else "plant/crop_sunflower_stalk",
            "leaf": "plant/crop_sunflower_leaf_dry"
            if dry
            else "plant/crop_sunflower_leaf",
        }
        cx = 8.0 + rng.uniform(-1.5, 1.5)
        cz = 8.0 + rng.uniform(-1.5, 1.5)
        cards: list[Card] = []
        # Tight round 3-card prism stalk (zero air gap, zero X-cross).
        stalk_n = 2 if stage <= 2 else 3
        for k in range(stalk_n):
            yaw = k * (360.0 / stalk_n) + rng.uniform(-8, 8)
            rad = math.radians(yaw)
            cards.append(
                CardBuilder.upright(
                    "stalk",
                    cx + math.sin(rad) * 0.22,
                    cz + math.cos(rad) * 0.22,
                    2.2,
                    h,
                    (11, 2, 21, 32),
                    (rng.uniform(-1.5, 2.0), yaw, 0.0),
                    shade=(0.76, 1.0),
                )
            )
        leaf_n = {1: 2, 2: 4, 3: 5, 4: 6, 5: 6, 6: 6}[stage]
        slots = ((1, 4, 15, 32), (17, 4, 31, 32))
        for k in range(leaf_n):
            ly = h * (0.20 + 0.62 * k / max(1, leaf_n))
            yaw = k * 137.5 + rng.uniform(-28, 28)
            lw = rng.uniform(4.2, 6.2) * (
                0.55 if stage == 1 else 0.78 if stage == 2 else 1.0
            )
            lh = rng.uniform(5.2, 7.6) * (
                0.55 if stage == 1 else 0.78 if stage == 2 else 1.0
            )
            cards.append(
                CardBuilder.upright(
                    "leaf",
                    cx,
                    cz,
                    lw,
                    lh,
                    slots[k % 2],
                    (
                        rng.uniform(56, 78) if dry else rng.uniform(34, 58),
                        yaw,
                        rng.uniform(-6, 6),
                    ),
                    y=ly,
                    shade=(0.78, 1.0),
                )
            )
        if stage >= 4:
            head_yaw = rng.uniform(-58, 58)
            head_rad = math.radians(head_yaw)
            if stage == 4:
                tex["head"] = "plant/crop_sunflower_bud"
                cards.append(
                    CardBuilder.card(
                        "head",
                        (cx - 2.6, h - 2.4, cz),
                        (cx + 2.6, h + 2.8, cz),
                        (0, 0, 32, 32),
                        (cx, h, cz),
                        (-15.0, head_yaw, 0.0),
                        (0.84, 1.0),
                    )
                )
            elif stage == 5:
                tex["head"] = "plant/crop_sunflower_bloom"
                tex["back"] = "plant/crop_sunflower_calyx"
                off_x, off_z = math.sin(head_rad) * 0.45, math.cos(head_rad) * 0.45
                cards.append(
                    CardBuilder.card(
                        "head",
                        (cx + off_x - 4.8, h - 4.8, cz + off_z),
                        (cx + off_x + 4.8, h + 4.8, cz + off_z),
                        (0, 0, 32, 32),
                        (cx + off_x, h, cz + off_z),
                        (-22.0, head_yaw, rng.uniform(-12, 12)),
                        (0.92, 1.0),
                    )
                )
                cards.append(
                    CardBuilder.card(
                        "back",
                        (cx - off_x - 3.8, h - 3.8, cz - off_z),
                        (cx - off_x + 3.8, h + 3.8, cz - off_z),
                        (0, 0, 32, 32),
                        (cx - off_x, h, cz - off_z),
                        (-22.0, head_yaw, 0.0),
                        (0.76, 0.94),
                    )
                )
            else:
                # Stage 6: heavy bowed dark seed head hanging face-down from stalk top!
                tex["head"] = "plant/crop_sunflower_dry_head"
                tex["back"] = "plant/crop_sunflower_calyx"
                dx, dz = math.sin(head_rad) * 0.95, math.cos(head_rad) * 0.95
                bow_pitch = rng.uniform(46.0, 68.0)
                cards.append(
                    CardBuilder.card(
                        "head",
                        (cx + dx - 4.6, h - 5.2, cz + dz),
                        (cx + dx + 4.6, h + 3.6, cz + dz),
                        (0, 0, 32, 32),
                        (cx + dx, h - 0.5, cz + dz),
                        (bow_pitch, head_yaw, rng.uniform(-14, 14)),
                        (0.76, 0.96),
                    )
                )
                cards.append(
                    CardBuilder.card(
                        "back",
                        (cx + dx * 0.55 - 3.6, h - 4.2, cz + dz * 0.55),
                        (cx + dx * 0.55 + 3.6, h + 3.0, cz + dz * 0.55),
                        (0, 0, 32, 32),
                        (cx + dx * 0.55, h - 0.2, cz + dz * 0.55),
                        (bow_pitch, head_yaw, 0.0),
                        (0.70, 0.88),
                    )
                )
        return tex, cards

    @classmethod
    def beet_model(cls, stage: int, variant: int) -> tuple[dict[str, str], list[Card]]:
        """Build crimson-stemmed broad-leaf beet rosette; stage 6 exposes big pale 3D root crown."""
        rng = random.Random(f"process:model:beet:{stage}:{variant}")
        if stage in (1, 2):
            return {"leaf": f"plant/crop_beet_{stage}"}, cls._radial_bush(
                "leaf",
                4 if stage == 1 else 6,
                6.2,
                3.6 if stage == 1 else 5.6,
                16 if stage == 1 else 10,
                rng,
                radii=(0.4, 1.4),
                pitch_range=(28, 48),
            )
        if stage in (3, 4, 5):
            return {"leaf": "plant/crop_beet_leaf"}, cls._radial_bush(
                "leaf",
                {3: 8, 4: 10, 5: 12}[stage],
                6.8,
                {3: 7.4, 4: 9.0, 5: 10.2}[stage],
                2,
                rng,
                radii=(0.4, 1.8),
                pitch_range=(26, 54),
            )
        # Stage 6: 10 parted leaves + 6-card big pale cream-rosy root crown!
        tex = {
            "leaf": "plant/crop_beet_6",
            "r_side": "plant/crop_beet_root_side",
            "r_top": "plant/crop_beet_root_top",
        }
        ox, oz = rng.uniform(-1.0, 1.0), rng.uniform(-1.0, 1.0)
        cards = cls._fruit_volume(
            "r_side",
            "r_top",
            None,
            8.0 + ox,
            8.0 + oz,
            radius=2.25,
            height=2.8,
            sides=5,
            top_size=4.6,
        )
        for fc in cards[:5]:
            fc["rotate"][0] = -14.0
        yaw0 = rng.uniform(0, 360)
        slots = ((1, 2, 15, 32), (17, 2, 31, 32))
        for k in range(10):
            yaw = yaw0 + k * 36.0 + rng.uniform(-24, 24)
            rad = math.radians(yaw)
            dist = rng.uniform(1.3, 2.7)
            cards.append(
                CardBuilder.upright(
                    "leaf",
                    8.0 + ox + math.sin(rad) * dist,
                    8.0 + oz + math.cos(rad) * dist,
                    rng.uniform(5.8, 7.6),
                    rng.uniform(8.0, 10.6),
                    slots[k % 2],
                    (rng.uniform(38, 72), yaw, rng.uniform(-8, 8)),
                    y=0.0,
                    shade=(0.82, 1.0),
                )
            )
        return tex, cards

    @classmethod
    def wild_soybean_model(
        cls, mature: bool, variant: int
    ) -> tuple[dict[str, str], list[Card]]:
        """Build sparser, leaning wild soybean bush visible by golden-tan pods in grass."""
        rng = random.Random(f"process:model:wild:soybean:{mature}:{variant}")
        name = "plant/wild_soybean" if mature else "plant/wild_soybean_young"
        return {"sheet": name}, cls._radial_bush(
            "sheet",
            8 if mature else 5,
            8.0,
            11.8 if mature else 6.8,
            2 if mature else 10,
            rng,
            radii=(1.8, 4.8),
            pitch_range=(20, 44) if mature else (14, 32),
        )

    @classmethod
    def wild_pumpkin_model(
        cls, mature: bool, variant: int
    ) -> tuple[dict[str, str], list[Card]]:
        """Build straggling wild pumpkin vine with a small bright-orange 3D gourd when mature."""
        rng = random.Random(f"process:model:wild:pumpkin:{mature}:{variant}")
        if not mature:
            return {"leaf": "plant/crop_pumpkin_4"}, cls._radial_bush(
                "leaf",
                6,
                8.2,
                6.0,
                4,
                rng,
                radii=(1.6, 4.8),
                pitch_range=(52, 74),
            )
        tex = {
            "leaf": "plant/crop_pumpkin_6",
            "f_side": "plant/crop_pumpkin_orange_side",
            "f_top": "plant/crop_pumpkin_orange_top",
            "stem": "plant/crop_pumpkin_stem",
        }
        ox, oz = rng.uniform(-1.6, 1.6), rng.uniform(-1.6, 1.6)
        cards = cls._fruit_volume(
            "f_side",
            "f_top",
            "stem",
            8.0 + ox,
            8.0 + oz,
            radius=2.05,
            height=2.9,
            sides=6,
            top_size=4.0,
        )
        for fc in cards[:6]:
            fc["rotate"][0] = -11.0
        cards.extend(
            cls._radial_bush(
                "leaf",
                6,
                8.4,
                7.6,
                4,
                rng,
                radii=(1.8, 4.8),
                pitch_range=(58, 78),
            )
        )
        return tex, cards

    @classmethod
    def wild_sunflower_model(
        cls, mature: bool, variant: int
    ) -> tuple[dict[str, str], list[Card]]:
        """Build tall lean crooked wild sunflower popping boldly from meadow grass."""
        rng = random.Random(f"process:model:wild:sunflower:{mature}:{variant}")
        h = (25.0 if mature else 14.5) + rng.uniform(-1.5, 1.8)
        tex: dict[str, str] = {
            "stalk": "plant/crop_sunflower_stalk",
            "leaf": "plant/crop_sunflower_leaf",
        }
        cx, cz = 8.0 + rng.uniform(-1.8, 1.8), 8.0 + rng.uniform(-1.8, 1.8)
        cards: list[Card] = []
        for k in range(2):
            yaw = k * 140.0 + rng.uniform(-15, 15)
            cards.append(
                CardBuilder.upright(
                    "stalk",
                    cx + math.sin(math.radians(yaw)) * 0.4,
                    cz + math.cos(math.radians(yaw)) * 0.4,
                    1.8,
                    h,
                    (11, 2, 21, 32),
                    (rng.uniform(-4, 6), yaw, rng.uniform(-4, 4)),
                )
            )
        for k in range(4):
            ly = h * (0.22 + 0.56 * k / 3.0)
            cards.append(
                CardBuilder.upright(
                    "leaf",
                    cx,
                    cz,
                    rng.uniform(4.2, 5.6),
                    rng.uniform(5.2, 6.8),
                    ((1, 4, 15, 32) if k % 2 == 0 else (17, 4, 31, 32)),
                    (rng.uniform(42, 66), k * 125.0 + rng.uniform(-25, 25), 0.0),
                    y=ly,
                )
            )
        if mature:
            tex["head"] = "plant/crop_sunflower_bloom"
            tex["back"] = "plant/crop_sunflower_calyx"
            head_yaw = rng.uniform(0, 360)
            hr = math.radians(head_yaw)
            ox, oz = math.sin(hr) * 0.4, math.cos(hr) * 0.4
            cards.append(
                CardBuilder.card(
                    "head",
                    (cx + ox - 4.2, h - 4.2, cz + oz),
                    (cx + ox + 4.2, h + 4.2, cz + oz),
                    (0, 0, 32, 32),
                    (cx + ox, h, cz + oz),
                    (-18.0, head_yaw, 0.0),
                    (0.92, 1.0),
                )
            )
            cards.append(
                CardBuilder.card(
                    "back",
                    (cx - ox - 3.3, h - 3.3, cz - oz),
                    (cx - ox + 3.3, h + 3.3, cz - oz),
                    (0, 0, 32, 32),
                    (cx - ox, h, cz - oz),
                    (-18.0, head_yaw, 0.0),
                    (0.76, 0.94),
                )
            )
        return tex, cards

    @classmethod
    def potato_model(
        cls, stage: int, variant: int
    ) -> tuple[dict[str, str], list[Card]]:
        """Build low pinnate potato bushes (4-5 white-violet blooms, 6 lodged yellow + tubers)."""
        rng = random.Random(f"process:model:potato:{stage}:{variant}")
        if stage <= 5:
            specs = {
                1: (4, 7.2, 3.6, 18, (1.0, 3.2), (16, 36)),
                2: (6, 7.6, 5.4, 12, (1.2, 3.6), (18, 38)),
                3: (8, 7.8, 7.2, 6, (1.4, 4.0), (20, 40)),
                4: (9, 8.0, 8.2, 3, (1.4, 4.2), (20, 42)),
                5: (11, 8.0, 9.2, 2, (1.6, 4.4), (22, 46)),
            }
            n, w, h, uv_top, radii, pitch = specs[stage]
            return {"sheet": f"plant/crop_potato_{stage}"}, cls._radial_bush(
                "sheet", n, w, h, uv_top, rng, radii=radii, pitch_range=pitch
            )
        # Stage 6: collapsed yellow-brown vines + 2 plump rounded 3D tan tubers (<= 16 cards)!
        tex = {
            "dry": "plant/crop_potato_6",
            "t_side": "plant/crop_potato_tuber_side",
            "t_top": "plant/crop_potato_tuber_top",
        }
        cards = cls._radial_bush(
            "dry", 6, 8.0, 7.8, 4, rng, radii=(1.8, 4.8), pitch_range=(52, 76)
        )
        # 4-sided plump rounded mounds (5 cards x 2 = 10 + 6 vines = 16 exact, never triangles!).
        for tx, tz, rad in (
            (5.4 + rng.uniform(-0.8, 0.8), 6.0 + rng.uniform(-0.8, 0.8), 1.45),
            (10.6 + rng.uniform(-0.8, 0.8), 9.8 + rng.uniform(-0.8, 0.8), 1.25),
        ):
            tuber = cls._fruit_volume(
                "t_side",
                "t_top",
                None,
                tx,
                tz,
                radius=rad,
                height=1.65,
                sides=4,
                top_size=rad * 2.15,
            )
            for fc in tuber[:4]:
                fc["rotate"][0] = -22.0
            cards.extend(tuber)
        return tex, cards

    @classmethod
    def corn_model(cls, stage: int, variant: int) -> tuple[dict[str, str], list[Card]]:
        """Build tall arching maize stalk (4 -> 24); 4 tassel, 5 green ear, 6 dry tan + gold cob."""
        rng = random.Random(f"process:model:corn:{stage}:{variant}")
        dry = stage == 6
        h = {1: 4.8, 2: 10.4, 3: 16.0, 4: 20.2, 5: 23.2, 6: 24.0}[stage] + rng.uniform(
            -1.0, 1.2
        )
        cx, cz = 8.0 + rng.uniform(-1.5, 1.5), 8.0 + rng.uniform(-1.5, 1.5)
        tex: dict[str, str] = {
            "stalk": "plant/crop_corn_stalk_dry" if dry else "plant/crop_corn_stalk",
            "leaf": "plant/crop_corn_leaf_dry" if dry else "plant/crop_corn_leaf",
        }
        cards: list[Card] = []
        if stage == 1:
            for k in range(4):
                yaw = k * 90.0 + rng.uniform(-24, 24)
                cards.append(
                    CardBuilder.card(
                        "leaf",
                        (cx, 0.0, cz),
                        (cx + 5.2, 4.6, cz),
                        (1, 2, 31, 32),
                        (cx, 0.0, cz),
                        (rng.uniform(-6, 8), yaw, 0.0),
                        (0.80, 1.0),
                    )
                )
            return tex, cards
        for k in range(2):
            yaw = k * 110.0 + rng.uniform(-12, 12)
            cards.append(
                CardBuilder.upright(
                    "stalk",
                    cx + math.sin(math.radians(yaw)) * 0.18,
                    cz + math.cos(math.radians(yaw)) * 0.18,
                    1.75,
                    h,
                    (12, 1, 20, 32),
                    (rng.uniform(-1.5, 1.5), yaw, 0.0),
                    shade=(0.76, 1.0),
                )
            )
        leaf_n = {2: 4, 3: 6, 4: 7, 5: 7, 6: 7}[stage]
        for k in range(leaf_n):
            ly = h * (0.14 + 0.68 * k / max(1, leaf_n))
            yaw = k * 137.5 + rng.uniform(-26, 26)
            lw = rng.uniform(7.8, 11.2) * (0.68 if stage == 2 else 1.0)
            lh = rng.uniform(5.0, 7.2) * (0.72 if stage == 2 else 1.0)
            cards.append(
                CardBuilder.card(
                    "leaf",
                    (cx, ly - lh * 0.55, cz),
                    (cx + lw, ly + lh * 0.45, cz),
                    (1, 2, 31, 32),
                    (cx, ly, cz),
                    (
                        rng.uniform(-8, 10),
                        yaw,
                        rng.uniform(-12, 4) if not dry else rng.uniform(-26, -8),
                    ),
                    (0.76, 1.0),
                )
            )
        if stage >= 4:
            tex["tassel"] = (
                "plant/crop_corn_tassel_dry" if dry else "plant/crop_corn_tassel"
            )
            for k in range(2):
                cards.append(
                    CardBuilder.upright(
                        "tassel",
                        cx,
                        cz,
                        5.6,
                        6.4,
                        (4, 2, 28, 32),
                        (rng.uniform(-6, 6), k * 85.0 + rng.uniform(-18, 18), 0.0),
                        y=h - 2.0,
                        shade=(0.86, 1.0),
                    )
                )
        if stage >= 5:
            tex["ear"] = (
                "plant/crop_corn_ear_ripe" if dry else "plant/crop_corn_ear_green"
            )
            for k in range(2):
                yaw = k * 165.0 + rng.uniform(-35, 35)
                rad = math.radians(yaw)
                ey = h * (0.38 + 0.14 * k)
                cards.append(
                    CardBuilder.upright(
                        "ear",
                        cx + math.sin(rad) * 0.45,
                        cz + math.cos(rad) * 0.45,
                        4.4 if dry else 3.4,
                        6.4,
                        (4, 2, 28, 32),
                        (rng.uniform(22, 34), yaw, 0.0),
                        y=ey,
                        shade=(0.82, 1.0),
                    )
                )
        return tex, cards

    @classmethod
    def wild_potato_model(
        cls, mature: bool, variant: int
    ) -> tuple[dict[str, str], list[Card]]:
        """Build loose sprawling wild potato clump with bright white-violet flowers when mature."""
        rng = random.Random(f"process:model:wild:potato:{mature}:{variant}")
        name = "plant/crop_potato_5" if mature else "plant/crop_potato_2"
        return {"sheet": name}, cls._radial_bush(
            "sheet",
            8 if mature else 5,
            8.0,
            10.0 if mature else 6.0,
            2 if mature else 12,
            rng,
            radii=(1.6, 4.6),
            pitch_range=(28, 56) if mature else (18, 40),
        )

    @classmethod
    def wild_corn_model(
        cls, mature: bool, variant: int
    ) -> tuple[dict[str, str], list[Card]]:
        """Build tall lean wild corn/teosinte stalk leaning messily in meadow grass."""
        rng = random.Random(f"process:model:wild:corn:{mature}:{variant}")
        h = (24.5 if mature else 13.5) + rng.uniform(-1.5, 1.5)
        cx, cz = 8.0 + rng.uniform(-1.6, 1.6), 8.0 + rng.uniform(-1.6, 1.6)
        tex: dict[str, str] = {
            "stalk": "plant/crop_corn_stalk_dry" if mature else "plant/crop_corn_stalk",
            "leaf": "plant/crop_corn_leaf_dry" if mature else "plant/crop_corn_leaf",
        }
        cards: list[Card] = [
            CardBuilder.upright(
                "stalk",
                cx,
                cz,
                1.5,
                h,
                (12, 1, 20, 32),
                (rng.uniform(-4, 6), 20.0, 0.0),
            )
        ]
        for k in range(5 if mature else 4):
            ly = h * (0.18 + 0.60 * k / 4.0)
            cards.append(
                CardBuilder.card(
                    "leaf",
                    (cx, ly - 3.0, cz),
                    (cx + rng.uniform(7.0, 9.6), ly + 2.8, cz),
                    (1, 2, 31, 32),
                    (cx, ly, cz),
                    (
                        rng.uniform(-8, 10),
                        k * 128.0 + rng.uniform(-25, 25),
                        -14.0 if mature else -4.0,
                    ),
                    (0.78, 1.0),
                )
            )
        if mature:
            tex["tassel"] = "plant/crop_corn_tassel_dry"
            tex["ear"] = "plant/crop_corn_ear_ripe"
            cards.append(
                CardBuilder.upright(
                    "tassel", cx, cz, 5.2, 5.8, (4, 2, 28, 32), (0, 35, 0), y=h - 1.2
                )
            )
            cards.append(
                CardBuilder.upright(
                    "ear",
                    cx + 0.8,
                    cz,
                    4.0,
                    5.8,
                    (4, 2, 28, 32),
                    (28, 90, 0),
                    y=h * 0.45,
                )
            )
        return tex, cards

    @classmethod
    def wild_beet_model(
        cls, mature: bool, variant: int
    ) -> tuple[dict[str, str], list[Card]]:
        """Build unruly red-stalked wild beet tuft with pale root shoulder when mature."""
        rng = random.Random(f"process:model:wild:beet:{mature}:{variant}")
        if not mature:
            return {"leaf": "plant/crop_beet_leaf"}, cls._radial_bush(
                "leaf", 5, 6.2, 7.2, 4, rng, radii=(0.6, 1.8), pitch_range=(28, 52)
            )
        tex = {
            "leaf": "plant/crop_beet_6",
            "r_side": "plant/crop_beet_root_side",
            "r_top": "plant/crop_beet_root_top",
        }
        cards = cls._fruit_volume(
            "r_side",
            "r_top",
            None,
            8.0,
            8.0,
            radius=1.65,
            height=2.2,
            sides=5,
            top_size=3.1,
        )
        for fc in cards[:5]:
            fc["rotate"][0] = -14.0
        cards.extend(
            cls._radial_bush(
                "leaf", 8, 6.2, 13.8, 2, rng, radii=(1.0, 2.6), pitch_range=(22, 54)
            )
        )
        return tex, cards


def _build_crops_and_wild(out: Output) -> None:
    """Emit plant sheets and 3-variant models for delivered crops and wild plants."""
    sheets = {
        "crop_soybean_1": lambda r: ProcessCropPainter.soybean_strip(1, False, r),
        "crop_soybean_2": lambda r: ProcessCropPainter.soybean_strip(2, False, r),
        "crop_soybean_3": lambda r: ProcessCropPainter.soybean_strip(3, False, r),
        "crop_soybean_4": lambda r: ProcessCropPainter.soybean_strip(4, False, r),
        "crop_soybean_5": lambda r: ProcessCropPainter.soybean_strip(5, False, r),
        "crop_soybean_6": lambda r: ProcessCropPainter.soybean_strip(6, False, r),
        "wild_soybean": lambda r: ProcessCropPainter.soybean_strip(6, True, r),
        "wild_soybean_young": lambda r: ProcessCropPainter.soybean_strip(3, True, r),
        "crop_pumpkin_1": lambda r: ProcessCropPainter.pumpkin_leaf_strip(
            1, False, False, r
        ),
        "crop_pumpkin_2": lambda r: ProcessCropPainter.pumpkin_leaf_strip(
            2, False, False, r
        ),
        "crop_pumpkin_3": lambda r: ProcessCropPainter.pumpkin_leaf_strip(
            3, False, False, r
        ),
        "crop_pumpkin_4": lambda r: ProcessCropPainter.pumpkin_leaf_strip(
            4, True, False, r
        ),
        "crop_pumpkin_6": lambda r: ProcessCropPainter.pumpkin_leaf_strip(
            6, False, True, r
        ),
        "crop_pumpkin_green_side": lambda r: ProcessCropPainter.pumpkin_fruit_side(
            False, r
        ),
        "crop_pumpkin_green_top": lambda r: ProcessCropPainter.pumpkin_fruit_top(
            False, r
        ),
        "crop_pumpkin_orange_side": lambda r: ProcessCropPainter.pumpkin_fruit_side(
            True, r
        ),
        "crop_pumpkin_orange_top": lambda r: ProcessCropPainter.pumpkin_fruit_top(
            True, r
        ),
        "crop_pumpkin_stem": ProcessCropPainter.pumpkin_fruit_stem,
        "crop_sunflower_stalk": lambda r: ProcessCropPainter.sunflower_stalk(False, r),
        "crop_sunflower_stalk_dry": lambda r: ProcessCropPainter.sunflower_stalk(
            True, r
        ),
        "crop_sunflower_leaf": lambda r: ProcessCropPainter.sunflower_leaf_strip(
            False, r
        ),
        "crop_sunflower_leaf_dry": lambda r: ProcessCropPainter.sunflower_leaf_strip(
            True, r
        ),
        "crop_sunflower_bud": lambda r: ProcessCropPainter.sunflower_head("bud", r),
        "crop_sunflower_bloom": lambda r: ProcessCropPainter.sunflower_head("bloom", r),
        "crop_sunflower_dry_head": lambda r: ProcessCropPainter.sunflower_head(
            "dry_head", r
        ),
        "crop_sunflower_calyx": lambda r: ProcessCropPainter.sunflower_head("calyx", r),
        "crop_beet_1": lambda r: ProcessCropPainter.beet_leaf_strip(1, r),
        "crop_beet_2": lambda r: ProcessCropPainter.beet_leaf_strip(2, r),
        "crop_beet_leaf": lambda r: ProcessCropPainter.beet_leaf_strip(4, r),
        "crop_beet_6": lambda r: ProcessCropPainter.beet_leaf_strip(6, r),
        "crop_beet_root_side": ProcessCropPainter.beet_root_side,
        "crop_beet_root_top": ProcessCropPainter.beet_root_top,
        "crop_potato_1": lambda r: ProcessCropPainter.potato_strip(1, 0, False, r),
        "crop_potato_2": lambda r: ProcessCropPainter.potato_strip(2, 0, False, r),
        "crop_potato_3": lambda r: ProcessCropPainter.potato_strip(3, 0, False, r),
        "crop_potato_4": lambda r: ProcessCropPainter.potato_strip(4, 1, False, r),
        "crop_potato_5": lambda r: ProcessCropPainter.potato_strip(5, 2, False, r),
        "crop_potato_6": lambda r: ProcessCropPainter.potato_strip(6, 0, True, r),
        "crop_potato_tuber_side": lambda r: ProcessCropPainter.potato_tuber_sheet(
            False, r
        ),
        "crop_potato_tuber_top": lambda r: ProcessCropPainter.potato_tuber_sheet(
            True, r
        ),
        "crop_corn_stalk": lambda r: ProcessCropPainter.corn_stalk(False, r),
        "crop_corn_stalk_dry": lambda r: ProcessCropPainter.corn_stalk(True, r),
        "crop_corn_leaf": lambda r: ProcessCropPainter.corn_arch_leaf(False, r),
        "crop_corn_leaf_dry": lambda r: ProcessCropPainter.corn_arch_leaf(True, r),
        "crop_corn_tassel": lambda r: ProcessCropPainter.corn_tassel(False, r),
        "crop_corn_tassel_dry": lambda r: ProcessCropPainter.corn_tassel(True, r),
        "crop_corn_ear_green": lambda r: ProcessCropPainter.corn_ear(False, r),
        "crop_corn_ear_ripe": lambda r: ProcessCropPainter.corn_ear(True, r),
    }
    for name, fn in sheets.items():
        out.add(
            f"{TEXTURES}/plant/{name}.png",
            fn(random.Random(f"process:{name}")).to_png(),
        )

    for stage in range(1, 7):
        for species, model_fn in (
            ("soybean", ProcessCropModeler.soybean_model),
            ("pumpkin", ProcessCropModeler.pumpkin_model),
            ("sunflower", ProcessCropModeler.sunflower_model),
            ("beet", ProcessCropModeler.beet_model),
            ("potato", ProcessCropModeler.potato_model),
            ("corn", ProcessCropModeler.corn_model),
        ):
            for v in (1, 2, 3):
                texs, cards = model_fn(stage, v)
                out.model(f"crop-{species}-{stage}-{v}", texs, cards)

    for species, model_fn in (
        ("soybean", ProcessCropModeler.wild_soybean_model),
        ("pumpkin", ProcessCropModeler.wild_pumpkin_model),
        ("sunflower", ProcessCropModeler.wild_sunflower_model),
        ("beet", ProcessCropModeler.wild_beet_model),
        ("potato", ProcessCropModeler.wild_potato_model),
        ("corn", ProcessCropModeler.wild_corn_model),
    ):
        for mature, suffix in ((True, ""), (False, "-young")):
            for v in (1, 2, 3):
                texs, cards = model_fn(mature, v)
                out.model(f"wild-{species}{suffix}-{v}", texs, cards)


def build(out: Output) -> None:
    """Collect all textures, icons, card models, and UI sprites for processing & rotation."""
    _build_workbenches_and_items(out)
    _build_ui_icons(out)
    _build_crops_and_wild(out)
