"""Paint tanning hides, leather armor, gambeson, buckets, barrel liquids, bowls, cheese, butter, and silage."""

from __future__ import annotations

import math
import random
from dataclasses import dataclass

from blocks.pens import TIMBER_DARK, TIMBER_LIGHT, TIMBER_MID
from canvas import (
    RGB,
    SIZE,
    Grid,
    Painter,
    Sprite,
    blank_canvas,
    blend_rgb,
    grained,
    mottled,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output
from items.food import EGG_MILK_ICONS, EGG_MILK_PALETTE
from items.metal import COPPER_RAMP

# Hides & tanned leather ramps — arranged to read clearly in order from raw_hide to leather.
SOAKED_LIGHT: RGB = (206, 208, 204)
SOAKED_MID: RGB = (162, 166, 162)
SOAKED_SHADE: RGB = (116, 122, 120)
SOAKED_FUR: RGB = (118, 92, 68)

SCRAPED_LIGHT: RGB = (238, 228, 208)
SCRAPED_MID: RGB = (212, 198, 174)
SCRAPED_SHADE: RGB = (176, 160, 136)

HALF_TAN_LIGHT: RGB = (208, 168, 122)
HALF_TAN_MID: RGB = (174, 126, 78)
HALF_TAN_SHADE: RGB = (132, 88, 52)

LEATHER_HI: RGB = (182, 98, 58)
LEATHER_MID: RGB = (138, 66, 36)
LEATHER_SHADE: RGB = (96, 44, 24)
LEATHER_DARK: RGB = (64, 28, 16)
STITCH_LIGHT: RGB = (224, 204, 164)

# Gambeson quilted unbleached flax linen palette (warmer and puffier than raw linen_cloth).
GAMBESON_HI: RGB = (238, 232, 214)
GAMBESON_MID: RGB = (208, 200, 178)
GAMBESON_SHADE: RGB = (166, 156, 136)
GAMBESON_SEAM: RGB = (116, 108, 92)
GAMBESON_TRIM: RGB = (118, 88, 60)

# Bucket wood staves, iron/dark cord hoops, and twisted rope handle.
HOOP_DARK: RGB = (58, 56, 56)
HOOP_MID: RGB = (98, 96, 94)
ROPE_HI: RGB = (196, 170, 118)
ROPE_MID: RGB = (148, 122, 78)
ROPE_DARK: RGB = (96, 74, 48)

# Cheese, butter, leaf backing, and damp olive-yellow silage.
CHEESE_HI: RGB = (244, 218, 112)
CHEESE_MID: RGB = (224, 186, 68)
CHEESE_SHADE: RGB = (182, 138, 42)
CHEESE_RIND: RGB = (138, 88, 36)
BUTTER_HI: RGB = (252, 246, 198)
BUTTER_MID: RGB = (236, 220, 138)
BUTTER_SHADE: RGB = (196, 176, 96)
LEAF_HI: RGB = (116, 154, 68)
LEAF_MID: RGB = (76, 114, 46)
LEAF_DARK: RGB = (48, 76, 32)
SILAGE_HI: RGB = (172, 178, 78)
SILAGE_MID: RGB = (128, 138, 54)
SILAGE_SHADE: RGB = (88, 96, 38)
SILAGE_DARK: RGB = (58, 62, 26)


@dataclass(frozen=True)
class LiquidTone:
    """Color triple and surface style for a bucket or bowl liquid."""

    hi: RGB
    mid: RGB
    shade: RGB
    flecks: RGB | None = None
    swirl: bool = False
    glint: bool = False


# All 10 barrel liquids with distinct hue, lightness, and surface cues.
LIQUIDS: dict[str, LiquidTone] = {
    "water": LiquidTone(
        hi=(158, 224, 232),
        mid=(90, 176, 188),
        shade=(52, 122, 138),
        glint=True,
    ),
    "lime_water": LiquidTone(
        hi=(232, 246, 240),
        mid=(190, 224, 218),
        shade=(144, 184, 178),
        swirl=True,
    ),
    "borax_solution": LiquidTone(
        hi=(240, 248, 255),
        mid=(146, 176, 202),
        shade=(98, 128, 156),
        glint=True,
    ),
    "weak_tannin": LiquidTone(
        hi=(228, 186, 112),
        mid=(192, 138, 62),
        shade=(136, 90, 38),
    ),
    "strong_tannin": LiquidTone(
        hi=(154, 72, 46),
        mid=(106, 42, 28),
        shade=(64, 22, 16),
    ),
    "brine": LiquidTone(
        hi=(158, 178, 158),
        mid=(116, 138, 118),
        shade=(78, 98, 82),
        flecks=(214, 228, 222),
        swirl=True,
    ),
    "milk": LiquidTone(
        hi=(252, 248, 238),
        mid=(240, 234, 218),
        shade=(208, 200, 180),
    ),
    "sour_milk": LiquidTone(
        hi=(228, 220, 152),
        mid=(204, 194, 124),
        shade=(162, 150, 88),
        flecks=(246, 242, 218),
        swirl=True,
    ),
    "fruit_wine": LiquidTone(
        hi=(184, 60, 90),
        mid=(124, 28, 56),
        shade=(72, 12, 34),
        glint=True,
    ),
    "mead": LiquidTone(
        hi=(248, 206, 98),
        mid=(218, 152, 40),
        shade=(160, 100, 20),
        glint=True,
    ),
}

# Shared palette for hides, leather goods, leather armor, gambeson, and bucket hardware.
LEATHER_PALETTE: dict[str, RGB] = {
    # Soaked hide (pale grey-white wet skin with sloughing brown hair patches)
    "S": SOAKED_LIGHT,
    "s": SOAKED_MID,
    "q": SOAKED_SHADE,
    "f": SOAKED_FUR,
    # Scraped hide (clean cream off-white bare pelt with faint scratch lines)
    "C": SCRAPED_LIGHT,
    "c": SCRAPED_MID,
    "v": SCRAPED_SHADE,
    # Half-tanned hide (uneven light ochre-tan)
    "H": HALF_TAN_LIGHT,
    "h": HALF_TAN_MID,
    "u": HALF_TAN_SHADE,
    # Finished reddish-brown tanned leather
    "L": LEATHER_HI,
    "l": LEATHER_MID,
    "d": LEATHER_SHADE,
    "k": LEATHER_DARK,
    "t": STITCH_LIGHT,
    # Copper/brass buckle and rivets
    "b": COPPER_RAMP.mid,
    "B": COPPER_RAMP.hi,
    "a": COPPER_RAMP.dark,
    # Gambeson padded flax linen
    "G": GAMBESON_HI,
    "g": GAMBESON_MID,
    "e": GAMBESON_SHADE,
    "n": GAMBESON_SEAM,
    "m": GAMBESON_TRIM,
    # Wood bucket staves, dark hoops, rope handle
    "W": TIMBER_LIGHT,
    "w": TIMBER_MID,
    "o": TIMBER_DARK,
    "i": HOOP_DARK,
    "I": HOOP_MID,
    "r": ROPE_MID,
    "R": ROPE_HI,
    "p": ROPE_DARK,
}

# Palette for cheese, butter, and silage icons.
PROVISION_PALETTE: dict[str, RGB] = {
    "Y": CHEESE_HI,
    "y": CHEESE_MID,
    "z": CHEESE_SHADE,
    "r": CHEESE_RIND,
    "R": (96, 58, 22),
    "B": BUTTER_HI,
    "b": BUTTER_MID,
    "s": BUTTER_SHADE,
    "L": LEAF_HI,
    "l": LEAF_MID,
    "d": LEAF_DARK,
    "G": SILAGE_HI,
    "g": SILAGE_MID,
    "e": SILAGE_SHADE,
    "k": SILAGE_DARK,
    "t": (196, 186, 102),
}

# Hide progression echoes raw_hide's stretched shape at first, then turns clean and neatly folded.
HIDE_ICONS: dict[str, Sprite] = {
    # Wet grey-white pelt with uneven darker moisture patches and tufts of shedding hair.
    "soaked_hide": (
        1,
        2,
        [
            "  Ss      sS  ",
            " SsfSssssSssS ",
            " ssSssqqssfss ",
            "  ssqqqqsfqs  ",
            "  qSSsssqqsq  ",
            "  qssffqssqq  ",
            "  ssSssqqqss  ",
            " SqqssssssqsS ",
            "  qqssssssqq  ",
            "  sq      qs  ",
        ],
    ),
    # Clean smooth cream bare skin with light diagonal scraper lines and no fur left.
    "scraped_hide": (
        1,
        2,
        [
            "  CC      CC  ",
            " CCCCcCCCCCcC ",
            " CccvCCCCcvcC ",
            "  cCCCCvCCCC  ",
            "  CccCCCCcvC  ",
            "  CCCCcvCCCC  ",
            "  CvCCCCccCC  ",
            " CcccCCCCcvcC ",
            "  vvccccccvv  ",
            "  vv      vv  ",
        ],
    ),
    # Light tan hide with uneven darker tannin rings soaking inward from the borders.
    "half_tanned_hide": (
        1,
        2,
        [
            "  uh      hu  ",
            " uHHHhhhHHhhu ",
            " hHHhhHHuHHhh ",
            "  uhHuuuHhhh  ",
            "  uHhhhHHuhu  ",
            "  hhHuuHhhhH  ",
            "  uhhHHhhhhu  ",
            " uuuHhhhhhuuu ",
            "  uuuuuuuuuu  ",
            "  uu      uu  ",
        ],
    ),
    # Neatly folded supple stack of rich reddish-brown tanned leather.
    "leather": (
        1,
        2,
        [
            "   LLLLLLLLLL ",
            "  LllllllllLL ",
            " Llllllllllld ",
            " LLddddddddkd ",
            "  LllllllllLL ",
            " Llllllllllld ",
            " dldddddddddk ",
            "  LlllllllllL ",
            "  dkkkkkkkkkk ",
            "              ",
        ],
    ),
    # Clean coiled oval reddish-brown leather belt with square hollow copper buckle in front.
    "leather_belt": (
        1,
        3,
        [
            "   LLLLLLll   ",
            "  LlkddddklL  ",
            " Ll        lL ",
            " ld  BaaB  dl ",
            " BaaB      dl ",
            " B  Blllllldk ",
            " BaaBdddddkk  ",
            "  kkkkkkkk    ",
        ],
    ),
}

# Armor icons use the exact 14x14 active frame of wooden_armor / copper_scale_armor.
ARMOR_ICONS: dict[str, Sprite] = {
    # Clean molded reddish-brown leather cuirass with smooth pauldrons, brass rivets, waist belt, and tassets.
    "leather_armor": (
        1,
        1,
        [
            "  LL      LL  ",
            " LBLl    lLBL ",
            "LLllL    LllLL",
            "kddLllLLllLddk",
            " d LLllllLL d ",
            "   LllLLllL   ",
            "   LllLLllL   ",
            "   dllttlld   ",
            "   kddBBddk   ",
            "   kdlBBldk   ",
            "   Lll  llL   ",
            "   dll  lld   ",
            "   Bdk  kdB   ",
            "    kk  kk    ",
        ],
    ),
    # Long pale off-white quilted linen coat with bound standing collar, continuous vertical ribs, and front lacing.
    "gambeson": (
        1,
        1,
        [
            "    mm  mm    ",
            "   mGGmmGGm   ",
            "  GGgGmmGgGG  ",
            " GGeGgmmgGeGG ",
            "GGeGgGmmGgGeGG",
            "gGe gGttGg eGg",
            "mm  gGmmGg  mm",
            "    gGmmGg    ",
            "   mddBBddm   ",
            "   GeGeGeGe   ",
            "   GeGeGeGe   ",
            "   GeGeGeGe   ",
            "   GeG  GeG   ",
            "   mmm  mmm   ",
        ],
    ),
}

# Provision icons: cut cheese wedge with rind, butter block on green leaf, compressed silage wad.
PROVISION_ICONS: dict[str, Sprite] = {
    # Cut wedge of yellow cheese showing brown rind on top/back and round holes on cut face.
    "cheese": (
        1,
        2,
        [
            "      rrrRR   ",
            "    rrYYYYrr  ",
            "  rrYYYYyYYrr ",
            " rYYzYYYyYYYrr",
            "rYYYYYYzYYYYrR",
            "rYzzYYzzYYyYrR",
            "rYYYYzYYYYyYrR",
            "rYyyYYYYzYyyRR",
            "rYYYYzYYYyYrr ",
            "RRRRRRRRRRR   ",
        ],
    ),
    # Soft pale yellow butter block resting cleanly on a dark green veined leaf.
    "butter": (
        1,
        3,
        [
            "   BBBBBB     ",
            "  BBBBBBbb    ",
            "  bbbbbbbb    ",
            "  bBBBBbbbs   ",
            "  lssssssslL  ",
            " lLLLLlLLLLLd ",
            "dlLllLllLllLld",
            " dlllllllllld ",
            "  dddddddddd  ",
        ],
    ),
    # Dense compacted mound of damp yellow-green fermented fodder with stray pale stalks.
    "silage": (
        1,
        2,
        [
            "   tGgGggG    ",
            "  GGggteGgG   ",
            " gGtGeGgGtGg  ",
            "egGgGGegGGgge ",
            "eGeegGGegGege ",
            "kegGeggeegGek ",
            "egegeGGeggege ",
            " keggekeggek  ",
            "  kkkkkkkkk   ",
        ],
    ),
}

# Base 16x16 bucket silhouette: rope handle above, stave body with two dark hoops.
# Spaces marked '1', '2', '3' inside the mouth become hi/mid/shade liquid pixels for filled variants.
BUCKET_EMPTY_ROWS = [
    "   pRRRRRRp   ",
    "  Rp      pR  ",
    "  r        r  ",
    " oWWWWWWWWWWo ",
    "oWoWWWWWWWWoWo",
    "oWoowooooowoWo",
    "owowowowowowow",
    "iIIIIIIIIIIIIi",
    "owowowowowowow",
    "owowowowowowow",
    "iIIIIIIIIIIIIi",
    "owowowowowowow",
    " oowowowowooo ",
    "  oooooooooo  ",
]

BUCKET_FILLED_ROWS = [
    "   pRRRRRRp   ",
    "  Rp      pR  ",
    "  r        r  ",
    " oWWWWWWWWWWo ",
    "oW1111222111Wo",
    "oW3222112223Wo",
    "oW3332222333Wo",
    "iIIIIIIIIIIIIi",
    "owowowowowowow",
    "owowowowowowow",
    "iIIIIIIIIIIIIi",
    "owowowowowowow",
    " oowowowowooo ",
    "  oooooooooo  ",
]


def _bucket_sprite(liquid: LiquidTone | None) -> tuple[Sprite, dict[str, RGB]]:
    """Build a bucket icon sprite and palette, empty or filled with one liquid."""
    rows = BUCKET_EMPTY_ROWS if liquid is None else BUCKET_FILLED_ROWS
    palette = dict(LEATHER_PALETTE)
    if liquid is not None:
        palette["1"] = liquid.hi
        palette["2"] = liquid.mid
        palette["3"] = liquid.shade
        if liquid.flecks is not None:
            # Sprinkle a few suspended curds or salt sheen specks inside the mouth.
            filled = list(rows)
            row5 = list(filled[5])
            row5[4] = "4"
            row5[9] = "4"
            filled[5] = "".join(row5)
            row6 = list(filled[6])
            row6[6] = "4"
            filled[6] = "".join(row6)
            rows = filled
            palette["4"] = liquid.flecks
    return (1, 1, rows), palette


class LeatherPainter:
    """Paint seamless 3D textures for the tanning hide progression, buckets, liquids, and food."""

    def soaked_hide(self, rng: random.Random) -> Grid:
        """Paint wet grey-white hide with soggy sheen and shedding patches of brown hair."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.55), (2, 0.3)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = field[y][x]
                if val > 0.38:
                    # Lingering clump of shedding wet brown fur.
                    col = shift(SOAKED_FUR, rng.randint(-6, 6))
                elif val < -0.25:
                    col = SOAKED_SHADE
                elif val > 0.10:
                    col = SOAKED_LIGHT
                else:
                    col = SOAKED_MID
                # Soft wet sheen along diagonal ripples.
                if (x + y * 2) % 13 == 0 and val < 0.3:
                    col = blend_rgb(col, (226, 232, 232), 0.35)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def scraped_hide(self, rng: random.Random) -> Grid:
        """Paint clean smooth cream bare skin with light directional scraper marks."""
        rows = mottled(
            rng,
            SCRAPED_SHADE,
            SCRAPED_LIGHT,
            0.55,
            0.25,
            ((8, 0.7), (4, 0.4)),
            3,
        )
        for y in range(SIZE):
            for x in range(SIZE):
                # Faint parallel scraping marks running obliquely across the grain.
                groove = (x + y) % 7 == 0 and (x * 3 + y) % 5 < 3
                if groove:
                    base = tuple(int(c) for c in rows[y, x, :3])
                    paint_pixel(rows, x, y, blend_rgb(base, SCRAPED_SHADE, 0.42))
        return rows

    def half_tanned_hide(self, rng: random.Random) -> Grid:
        """Paint uneven light ochre-tan hide with darker tannin stains near borders."""
        field = periodic_field(rng, ((8, 0.9), (4, 0.5), (2, 0.3)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                edge_darken = max(0.0, (5 - edge) / 5.0) * 0.45
                val = field[y][x]
                if val > 0.25:
                    col = HALF_TAN_LIGHT
                elif val < -0.22:
                    col = HALF_TAN_SHADE
                else:
                    col = HALF_TAN_MID
                col = blend_rgb(col, HALF_TAN_SHADE, edge_darken)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    def leather(self, rng: random.Random) -> Grid:
        """Paint warm uniform reddish-brown tanned leather with crisp trimmed borders."""
        rows = grained(LEATHER_MID, rng, patch=5, grain=4)
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                if edge == 0:
                    paint_pixel(rows, x, y, LEATHER_DARK)
                elif edge == 1:
                    paint_pixel(rows, x, y, LEATHER_SHADE)
                elif edge == 2 and (x < 24 and y < 24):
                    paint_pixel(rows, x, y, blend_rgb(LEATHER_MID, LEATHER_HI, 0.45))
                elif (x + y * 3) % 19 == 0:
                    # Subtle smooth pebble grain highlight.
                    paint_pixel(rows, x, y, shift(LEATHER_HI, rng.randint(-6, 4)))
        return rows

    def leather_belt(self, rng: random.Random) -> Grid:
        """Paint coiled reddish-brown leather belt strap with subtle edge stitching and punched holes."""
        rows = grained(LEATHER_MID, rng, patch=4, grain=3)
        for y in range(SIZE):
            for x in range(SIZE):
                if y in (0, SIZE - 1):
                    paint_pixel(rows, x, y, LEATHER_DARK)
                elif y in (2, SIZE - 3) and x % 5 < 2:
                    paint_pixel(rows, x, y, shift(HALF_TAN_LIGHT, rng.randint(-4, 4)))
                elif y in (15, 16) and x % 6 == 3:
                    paint_pixel(rows, x, y, LEATHER_DARK)
        return rows

    def bucket_side(self, rng: random.Random) -> Grid:
        """Paint vertical wooden barrel staves bound with two dark iron/cord hoops."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
        rows = blank_canvas()
        for y in range(SIZE):
            hoop = 6 <= y <= 8 or 23 <= y <= 25
            for x in range(SIZE):
                if hoop:
                    shade = HOOP_MID if y in (7, 24) else HOOP_DARK
                    rivet = x in (4, 12, 20, 28) and y in (7, 24)
                    col = (146, 146, 148) if rivet else shade
                    paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
                else:
                    seam = x % 4 == 0
                    stave_tone = ((x // 4) % 3 - 1) * 7
                    col = blend_rgb(
                        TIMBER_DARK, TIMBER_LIGHT, 0.48 + 0.25 * field[y][x]
                    )
                    if seam:
                        col = blend_rgb(col, TIMBER_DARK, 0.65)
                    elif x % 4 == 1:
                        col = shift(col, 9)
                    paint_pixel(rows, x, y, shift(col, stave_tone + rng.randint(-4, 4)))
        return rows

    def bucket_rim(self, rng: random.Random) -> Grid:
        """Paint wood stave end-grain along the top rim of the bucket."""
        rows = grained(TIMBER_MID, rng, patch=6, grain=5)
        for y in range(SIZE):
            for x in range(SIZE):
                if (x % 4 == 0) or (y % 4 == 0):
                    paint_pixel(rows, x, y, TIMBER_DARK)
                elif x % 8 == 2 or y % 8 == 2:
                    paint_pixel(rows, x, y, TIMBER_LIGHT)
        return rows

    def bucket_bottom(self, rng: random.Random) -> Grid:
        """Paint dark damp interior plank floor inside an empty bucket."""
        rows = grained((78, 54, 34), rng, patch=6, grain=5)
        for y in range(SIZE):
            for x in range(SIZE):
                if x in (8, 16, 24):
                    paint_pixel(rows, x, y, (46, 32, 20))
                elif x < 3 or x > 28 or y < 3 or y > 28:
                    paint_pixel(rows, x, y, (56, 38, 24))
        return rows

    def liquid(self, rng: random.Random, tone: LiquidTone) -> Grid:
        """Paint a calm top surface for one of the ten barrel liquids."""
        field = periodic_field(rng, ((8, 0.75), (4, 0.45), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                dist = math.hypot(x - 15.5, y - 15.5) / 18.0
                val = field[y][x]
                if tone.swirl:
                    swirl = math.sin(x * 0.45 + val * 2.4) * math.cos(y * 0.4)
                    val = val * 0.65 + swirl * 0.35
                col = blend_rgb(
                    tone.hi, tone.shade, max(0.0, min(1.0, dist * 0.55 - val * 0.35))
                )
                col = blend_rgb(col, tone.mid, max(0.0, min(1.0, 0.45 + val * 0.25)))
                if tone.glint:
                    # Soft curved meniscus highlight near upper-left instead of a straight stripe.
                    g1 = math.hypot((x - 10.5) / 4.2, (y - 9.5) / 2.6)
                    g2 = math.hypot((x - 20.0) / 2.5, (y - 20.5) / 1.8)
                    if g1 < 1.0:
                        col = blend_rgb(col, tone.hi, 0.58 * (1.0 - g1))
                    elif g2 < 1.0:
                        col = blend_rgb(col, tone.hi, 0.35 * (1.0 - g2))
                if tone.flecks is not None and val > 0.34:
                    col = blend_rgb(col, tone.flecks, 0.85)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def cheese(self, rng: random.Random) -> Grid:
        """Paint golden-yellow cut cheese interior with round darker eyes."""
        rows = mottled(
            rng, CHEESE_SHADE, CHEESE_HI, 0.55, 0.28, ((8, 0.6), (4, 0.35)), 3
        )
        holes = (
            (9.0, 10.0, 3.2),
            (21.0, 14.0, 2.5),
            (14.0, 23.0, 2.8),
            (24.0, 25.0, 1.8),
        )
        for y in range(SIZE):
            for x in range(SIZE):
                for hx, hy, hr in holes:
                    d = math.hypot(x - hx, y - hy)
                    if d < hr:
                        rim = blend_rgb(CHEESE_SHADE, (142, 98, 28), 0.55)
                        core = (122, 82, 22)
                        paint_pixel(rows, x, y, core if d < hr * 0.65 else rim)
        return rows

    def cheese_rind(self, rng: random.Random) -> Grid:
        """Paint firm warm-brown waxed natural cheese rind."""
        return mottled(
            rng, (108, 66, 26), (168, 112, 46), 0.5, 0.35, ((8, 0.7), (4, 0.4)), 4
        )

    def butter(self, rng: random.Random) -> Grid:
        """Paint smooth creamy pale yellow butter with a soft pressed sheen."""
        return mottled(
            rng, BUTTER_SHADE, BUTTER_HI, 0.65, 0.22, ((8, 0.55), (4, 0.3)), 2
        )

    def butter_leaf(self, rng: random.Random) -> Grid:
        """Paint fresh dark green broad leaf with lighter central vein."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                vein = abs(x - 15.5) < 1.3 or abs((x - 15.5) * 0.6 - (y % 8 - 4)) < 0.7
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y) <= 2
                if vein:
                    col = LEAF_HI
                elif edge:
                    col = LEAF_DARK
                else:
                    col = LEAF_MID
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def silage(self, rng: random.Random) -> Grid:
        """Paint tightly packed damp olive-yellow fermented fodder stalks."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.5), (2, 0.35)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                stalk = (x * 3 + y * 5) % 9
                val = field[y][x]
                if stalk in (0, 1):
                    col = SILAGE_HI if val > 0 else SILAGE_MID
                elif stalk in (2, 3, 4):
                    col = SILAGE_MID if val > -0.2 else SILAGE_SHADE
                else:
                    col = SILAGE_DARK if val < -0.25 else SILAGE_SHADE
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows


def build(out: Output) -> None:
    """Emit all leather-tanning, armor, bucket, liquid, bowl, cheese, butter, and silage assets."""
    painter = LeatherPainter()

    # Standard flat icons using shared palettes.
    out.icons(HIDE_ICONS | ARMOR_ICONS, LEATHER_PALETTE)
    out.icons(PROVISION_ICONS, PROVISION_PALETTE)

    # Empty and ten filled bucket icons sharing one stave silhouette.
    empty_sprite, empty_palette = _bucket_sprite(None)
    out.icons({"bucket": empty_sprite}, empty_palette)
    for name, tone in LIQUIDS.items():
        sprite, palette = _bucket_sprite(tone)
        out.icons({f"bucket_{name}": sprite}, palette)

    # Reuse milk_bowl's exact terracotta bowl silhouette for fruit wine and mead bowls.
    wine_palette = EGG_MILK_PALETTE | {
        "M": LIQUIDS["fruit_wine"].hi,
        "m": LIQUIDS["fruit_wine"].mid,
        "n": LIQUIDS["fruit_wine"].shade,
    }
    mead_palette = EGG_MILK_PALETTE | {
        "M": LIQUIDS["mead"].hi,
        "m": LIQUIDS["mead"].mid,
        "n": LIQUIDS["mead"].shade,
    }
    out.icons({"wine_bowl": EGG_MILK_ICONS["milk_bowl"]}, wine_palette)
    out.icons({"mead_bowl": EGG_MILK_ICONS["milk_bowl"]}, mead_palette)

    # 3D held item textures.
    textures: dict[str, Painter] = {
        "soaked_hide": painter.soaked_hide,
        "scraped_hide": painter.scraped_hide,
        "half_tanned_hide": painter.half_tanned_hide,
        "leather": painter.leather,
        "leather_belt": painter.leather_belt,
        "bucket_side": painter.bucket_side,
        "bucket_rim": painter.bucket_rim,
        "bucket_bottom": painter.bucket_bottom,
        "cheese": painter.cheese,
        "cheese_rind": painter.cheese_rind,
        "butter": painter.butter,
        "butter_leaf": painter.butter_leaf,
        "silage": painter.silage,
    }
    for name, tone in LIQUIDS.items():
        textures[f"bucket_{name}"] = lambda rng, t=tone: painter.liquid(rng, t)
    out.paint(f"{TEXTURES}/item3d", "leather", textures)
