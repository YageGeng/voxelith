"""Paint harvested crops: textures of the held models, and the inventory icons."""

from __future__ import annotations

import math
import random

from canvas import (
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    blend_rgb,
    mottled,
    paint_pixel,
    shift,
)
from common import TEXTURES, Output
from flora.crops.carrot import (
    CARROT_LEAF_DARK,
    CARROT_LEAF_LIT,
    CARROT_LEAF_MID,
    CARROT_ROOT_DARK,
    CARROT_ROOT_LIT,
    CARROT_ROOT_MID,
)


def carrot(rng: random.Random) -> Grid:
    """Paint 3D carrot body orange root texture with horizontal faint rings."""
    canvas = blank_canvas()
    for y in range(SIZE):
        ring = -8 if y % 6 == 0 else 0
        for x in range(SIZE):
            col = (
                CARROT_ROOT_LIT
                if x < 12
                else CARROT_ROOT_DARK
                if x > 22
                else CARROT_ROOT_MID
            )
            paint_pixel(canvas, x, y, shift(col, ring + rng.randint(-6, 6)))
    return canvas


def carrot_top(rng: random.Random) -> Grid:
    """Paint 3D carrot leafy tuft green texture."""
    canvas = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = (
                CARROT_LEAF_LIT
                if (x + y) % 5 == 0
                else CARROT_LEAF_DARK
                if (x * 2 + y) % 7 == 0
                else CARROT_LEAF_MID
            )
            paint_pixel(canvas, x, y, shift(col, rng.randint(-6, 6)))
    return canvas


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


def beet_root(rng: random.Random) -> Grid:
    """Paint deep burgundy-magenta beet skin with faint earthy horizontal rings."""
    rows = blank_canvas()
    for y in range(SIZE):
        ring = -8 if y % 7 == 0 else 4 if y < 8 else 0
        for x in range(SIZE):
            col = (
                (166, 44, 78) if x < 12 else (104, 24, 48) if x > 22 else (138, 34, 64)
            )
            paint_pixel(rows, x, y, shift(col, ring + rng.randint(-5, 5)))
    return rows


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


def potato_skin(rng: random.Random) -> Grid:
    """Paint dusty warm tan potato skin with subtle darker eyes."""
    rows = mottled(
        rng, (148, 114, 72), (206, 170, 114), 0.5, 0.4, ((8, 0.7), (4, 0.4)), 5
    )
    for ex, ey in ((8, 10), (22, 14), (13, 24), (24, 22)):
        paint_pixel(rows, ex, ey, (96, 70, 44))
        paint_pixel(rows, ex + 1, ey, (122, 92, 58))
    return rows


def roasted_potato_skin(rng: random.Random) -> Grid:
    """Paint blistered smoky brown roasted potato with crisp pale inner slit."""

    def touch(col: RGB, x: int, y: int) -> RGB:
        """Scorch a few blisters."""
        if rng.random() < 0.08:
            return shift(col, -20)
        return col

    return mottled(
        rng, (78, 44, 24), (156, 98, 48), 0.5, 0.4, ((8, 0.7), (4, 0.4)), 5, touch
    )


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


def corn_husk(rng: random.Random) -> Grid:
    """Paint ribbed pale olive-green peeling corn husk leaves."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            rib = 10 if x % 4 == 1 else -10 if x % 4 == 0 else 0
            col = (122, 156, 68) if y < 22 else (148, 168, 84)
            paint_pixel(rows, x, y, shift(col, rib + rng.randint(-4, 4)))
    return rows


FIELD_PALETTE: dict[str, RGB] = {
    # Carrot
    "o": (222, 114, 40),
    "O": (244, 152, 68),
    "r": (172, 78, 26),
    "g": (86, 132, 62),
    "G": (122, 168, 86),
    "d": (58, 94, 44),
    # Carrot seeds (cool grey-olive narrow ribbed seeds)
    "u": (118, 116, 86),
    "U": (152, 148, 112),
    "v": (80, 78, 56),
    # Grain & grain seeds (warm amber wheat berries / pale buff mound)
    "w": (214, 164, 62),
    "W": (242, 204, 108),
    "b": (166, 118, 42),
    "y": (228, 204, 142),
    "Y": (246, 232, 184),
    "z": (176, 148, 92),
    # Straw (straight bright golden sheaf)
    "s": (218, 180, 74),
    "S": (244, 218, 118),
    "t": (166, 128, 46),
    "k": (118, 80, 44),
    # Flax fiber (airy pale linen-ivory silk hank)
    "f": (208, 200, 178),
    "F": (236, 230, 212),
    "e": (162, 152, 130),
    # Flax seeds (glossy rich reddish-chestnut flat teardrops)
    "n": (132, 66, 38),
    "N": (178, 102, 62),
    "m": (84, 38, 22),
    "h": (228, 178, 146),
}

FIELD_ICONS: dict[str, Sprite] = {
    # Crisp slender diagonal orange carrot with feathery green tuft.
    "carrot": (
        1,
        1,
        [
            "          d  G",
            "           dgG",
            "          gGdg",
            "         ggdg",
            "        OOo",
            "       OOor",
            "      OOor",
            "     OOor",
            "    OOor",
            "   Ooor",
            "  oor",
            " or",
            "r",
        ],
    ),
    # Carrot seeds: loose flat pinch of tiny narrow grey-olive oblong seeds.
    "carrot_seeds": (
        2,
        4,
        [
            "  vU     Uv",
            "   uv   vu",
            "       Uu",
            " Uv   vv   Uv",
            "  u   Uu   u",
            "   Uv    vU",
            "  vv  Uu  vu",
        ],
    ),
    # Grain: three plump golden-amber wheat kernels in a neat loose bundle.
    "grain": (
        2,
        2,
        [
            "       WW",
            "      Wwwb",
            "   WW Wwwb",
            "  WwwbWwb WW",
            "  WwwbbwbWwwb",
            "   bwbbwbWwwb",
            "    bb bWwwb",
            "        Wwb",
            "         bb",
        ],
    ),
    # Grain seeds: compact taller conical heap of pale buff pointed kernels.
    "grain_seeds": (
        2,
        3,
        [
            "     Y",
            "    YyY",
            "   YyzYY",
            "  YyzyYyY",
            " YyzYYyzzY",
            "YyyzyzYyyz",
            "zzzyzzzzyz",
            " zzzzzzzz",
        ],
    ),
    # Straw: sleek, straight, parallel bright-golden stalks bound cleanly at the waist.
    "straw": (
        1,
        4,
        [
            "SSsssssssssSss",
            " sSSSssktSSSss",
            "SSssSSsktSSssS",
            " tttttskttttt ",
            "SSsssSsktSSssS",
            "sSSSsssktSSSss",
            "ttttttttkttttt",
        ],
    ),
    # Flax fiber: soft diagonal twisted skein of pale silver-linen silky strands.
    "flax_fiber": (
        1,
        2,
        [
            "         FFF",
            "       FFeFFf",
            "      FFe Ffe",
            "     FFf  FFe",
            "    eFFfeFFe",
            "    eFffFFe",
            "   FFeFFe",
            "  Ffe eFf",
            " FFf  fFe",
            "fFfe FFe",
            " eFFee",
        ],
    ),
    # Flax seeds: compact glossy pile of dark reddish-chestnut flat teardrops.
    "flax_seeds": (
        3,
        4,
        [
            "   mNnm",
            "  mNhNnm",
            " mNNnnNnm",
            " mNnmhNnm",
            "mNhNnnNNm",
            " mNnnNnm",
            "  mmmmmm",
        ],
    ),
}


ROTATION_PALETTE: dict[str, RGB] = {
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
    # Corn, roasted corn & corn seeds
    "y": (226, 182, 54),
    "Y": (248, 218, 96),
    "o": (178, 124, 32),
    "l": (112, 152, 62),
    "L": (154, 188, 86),
    # Grain ears & dough & bread
    "f": (232, 224, 204),
}

ROTATION_ICONS: dict[str, Sprite] = {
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
}


def build(out: Output) -> None:
    """Collect the harvested crops."""
    out.paint(
        f"{TEXTURES}/item3d",
        "farming_item3d",
        {
            "carrot": carrot,
            "carrot_top": carrot_top,
        },
    )
    out.paint(
        f"{TEXTURES}/item3d",
        "process_item3d",
        {
            "pumpkin_side": pumpkin_side,
            "pumpkin_top": pumpkin_top,
            "pumpkin_stem": pumpkin_stem,
            "beet_root": beet_root,
            "beet_top": beet_top,
            "potato_skin": potato_skin,
            "roasted_potato_skin": roasted_potato_skin,
            "corn_cob": corn_cob,
            "roasted_corn_cob": roasted_corn_cob,
            "corn_husk": corn_husk,
        },
    )
    out.icons(FIELD_ICONS, FIELD_PALETTE)
    out.icons(ROTATION_ICONS, ROTATION_PALETTE)
