"""Paint materials, tools and clothes: textures of the held models, and the inventory icons."""

from __future__ import annotations

import math
import random

from blocks.hives import WAX_DARK, WAX_LIGHT, WAX_MID
from blocks.pens import TIMBER_DARK, TIMBER_HEART, TIMBER_LIGHT, TIMBER_MID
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

# Cord lashing tones for rope, wooden shield rim, and wooden cuirass bindings.
CORD_DARK: RGB = (92, 72, 46)
CORD_MID: RGB = (144, 118, 76)
CORD_LIGHT: RGB = (186, 160, 108)

# Wooden fishing rod and float tones.
ROD_WOOD_DARK: RGB = (86, 56, 30)
ROD_WOOD_MID: RGB = (138, 94, 52)
ROD_WOOD_LIGHT: RGB = (176, 126, 72)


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
    """Paint flexible oiled dark yew/walnut bow stave wood."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            grain = 7 if (x + y // 6) % 3 == 0 else -5
            col = shift((116, 76, 42), grain + rng.randint(-4, 4))
            paint_pixel(rows, x, y, col)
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
                shift((154, 146, 132), twist + rng.randint(-3, 3)),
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
    """Paint flexible peeled hazel/ash wood grain for the fishing rod shaft."""

    def touch(col: RGB, x: int, y: int) -> RGB:
        """Run the grain along the rod."""
        grain = 8 if x % 3 == 0 else (-7 if x % 5 == 0 else 0)
        return shift(col, grain)

    return mottled(
        rng, ROD_WOOD_DARK, ROD_WOOD_LIGHT, 0.48, 0.3, ((8, 0.65), (4, 0.4)), 4, touch
    )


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
    "simple_bow": (
        2,
        1,
        [
            "     lm     ",
            "   ll  d    ",
            "  lm    s   ",
            " lm     s   ",
            " ld     s   ",
            " ld     s   ",
            " ld     s   ",
            " ld     s   ",
            " lm     s   ",
            "  lm    s   ",
            "   ll  d    ",
            "     lm     ",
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
    # Bent hazel fishing rod arching forward with taut cord line and J-shaped bone hook.
    "fishing_rod": (
        1,
        1,
        [
            "         PPpp",
            "        Pp  un",
            "       Pp    n",
            "      Pp     n",
            "     Pp      n",
            "    Pp       n",
            "   Pp        n",
            "  Pp         n",
            "  p          n",
            " u          on",
            " u         o o",
            "u          oo",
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
            "bow_string": bow_string,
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
        },
    )
    out.icons(COMPOST_ICONS, COMPOST_PALETTE)
    out.icons(CLOTHES_ICONS, CLOTHES_PALETTE)
    out.icons(HUNT_ICONS, HUNT_PALETTE)
    out.icons(FARMYARD_ICONS, FARMYARD_PALETTE)
    out.icons(WILD_ICONS, WILD_PALETTE)
