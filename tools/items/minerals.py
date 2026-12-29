"""Paint inventory icons and 3D held textures for new ore nuggets, minerals, ladder, and oil lamps."""

from __future__ import annotations

import math
import random

from canvas import (
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    flecks,
    grained,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output
from items.panning import nugget_tex

# Distinct low-saturation palette for mineral nuggets, cave salts, ladder, and oil lamps.
MINERAL_PALETTE: dict[str, RGB] = {
    # Zinc nugget: cool bluish-teal-grey angular crystalline metal (distinct from round pewter tin)
    "Z": (176, 208, 224),
    "z": (110, 142, 162),
    "x": (58, 82, 100),
    # Bismuth nugget: stepped iridescent hopper crystal
    "B": (206, 178, 112),  # warm gold step
    "m": (176, 108, 152),  # muted magenta-violet step
    "t": (94, 172, 166),  # cool teal step
    "b": (88, 92, 114),  # dark metallic core
    "h": (244, 232, 198),  # crisp specular glint
    # Silver nugget: bright dendritic wire silver
    "S": (248, 250, 254),
    "s": (196, 206, 218),
    "v": (122, 134, 150),
    # Iron nugget: heavy dark gunmetal-rust nodule
    "I": (132, 138, 146),
    "i": (76, 80, 88),
    "k": (42, 42, 48),
    "r": (146, 72, 44),
    "R": (182, 104, 64),
    # Coal: matte black angular blocky lump with cool slate facet sheen
    "C": (96, 102, 112),
    "c": (50, 52, 58),
    "d": (26, 26, 32),
    # Saltpeter: frosty white radiating crystal needles
    "N": (252, 252, 246),
    "n": (218, 222, 214),
    "p": (166, 172, 164),
    # Borax: chalky warm ivory cracked evaporite lump
    "X": (244, 238, 224),
    "a": (214, 206, 188),
    "e": (164, 154, 136),
    # Ladder wood + hemp lashing
    "W": (186, 138, 86),
    "w": (142, 98, 56),
    "u": (92, 60, 32),
    "l": (200, 168, 112),
    # Oil lamp clay bowl + oil pool + flame
    "O": (208, 136, 94),
    "o": (164, 94, 62),
    "q": (108, 56, 36),
    "g": (86, 62, 34),
    "f": (255, 148, 28),
    "y": (255, 224, 78),
    "E": (255, 250, 204),
}

MINERAL_ICON_SPRITES: dict[str, Sprite] = {
    # Leaning bluish slab of zinc, with one step at its side unlike smooth round pewter tin.
    "zinc_nugget": (
        2,
        3,
        [
            "    ZZZZz   ",
            "   ZZZZzzx  ",
            "  ZZZZzzzx  ",
            "  zZzzzzxxx ",
            " ZZzzzzxxzx ",
            " zZzzzxxzzx ",
            " zzzzxxxxxx ",
            "  xxxxxxxx  ",
        ],
    ),
    # Iconic stepped spiral bismuth hopper crystal with gold/magenta/teal iridescence.
    "bismuth_nugget": (
        2,
        2,
        [
            "   BBBBBB   ",
            "  BmmmmmmB  ",
            "  BmtthhmB  ",
            "  BmtbbhmB  ",
            "  BmtbbtmB  ",
            "  BmttttmB  ",
            "  BmmmmmmB  ",
            "  bBBBBBBb  ",
            "   bbbbbb   ",
        ],
    ),
    # Native silver: a knotted lump from which one bent wire grows to the side.
    "silver_nugget": (
        2,
        2,
        [
            "      SSs   ",
            "     Ss SS  ",
            "     Ss  sS ",
            "   SSSSs    ",
            "  SSSSsssv  ",
            " SSSssSssvv ",
            " SssSSssvvv ",
            " sSssssvvsv ",
            "  svvsvvvv  ",
        ],
    ),
    # Heavy craggy charcoal-iron nodule with muted rust-oxide pockets.
    "iron_nugget": (
        2,
        3,
        [
            "   IIrrI    ",
            "  iIiRrIi   ",
            " iIIiikIIk  ",
            "kiIirriIIk  ",
            "kriiIIiik   ",
            " kkkIIrkk   ",
            "  kkrikk    ",
            "   kkkk     ",
        ],
    ),
    # Blocky layered matte-black coal chunk with diagonal cleavage highlight.
    "coal": (
        2,
        3,
        [
            "  CCCCCCc   ",
            " CCCCCCCcd  ",
            "CCccccCCcd  ",
            "ccCCCCccdd  ",
            "cdccCCcddd  ",
            "dcCCCCcddd  ",
            " dcccdddd   ",
            "  dddddd    ",
        ],
    ),
    # Fan of crisp radiating white saltpeter needle crystals.
    "saltpeter": (
        1,
        2,
        [
            "      N      ",
            "  N   Nn  N  ",
            "  Nn  Nn nN  ",
            "   Nn Nn nN  ",
            "   NnnNnnnp  ",
            "  nNNNNnnp   ",
            "   pNNNNpp   ",
            "   ppnnpp    ",
            "    pppp     ",
        ],
    ),
    # Rounded chalky ivory borax lump split by dusty desiccation cracks.
    "borax": (
        2,
        3,
        [
            "   XXXXXX   ",
            "  XXeXXXXa  ",
            " XXXXXeXXa  ",
            "XXaaXXeaXXa ",
            "XaeaaaXXeaa ",
            " aXXeaXaae  ",
            "  aaeeaae   ",
            "   eeeee    ",
        ],
    ),
    # Two-rail wooden ladder with lashed hemp rungs (upright readable icon).
    "ladder": (
        3,
        1,
        [
            "Wu      Wu",
            "lWWWWWWWWl",
            "Wu      Wu",
            "Wu      Wu",
            "lWWWWWWWWl",
            "Wu      Wu",
            "Wu      Wu",
            "lWWWWWWWWl",
            "Wu      Wu",
            "lWWWWWWWWl",
            "Wu      Wu",
            "wu      wu",
        ],
    ),
    # Lit shallow terracotta oil lamp with spout and bright flame.
    "oil_lamp": (
        1,
        2,
        [
            "          E  ",
            "         yEy ",
            "         fyy ",
            "         fy  ",
            "        gg   ",
            "   OOOOOOOOO ",
            "  OOggggggOO ",
            " oOOggggggOOq",
            " qoooooooooq ",
            "  qqoooooqq  ",
            "   qqqqqqq   ",
        ],
    ),
    # Unlit shallow terracotta oil lamp with charred wick tip.
    "oil_lamp_out": (
        1,
        4,
        [
            "          d  ",
            "         dd  ",
            "        gg   ",
            "   OOOOOOOOO ",
            "  OOggggggOO ",
            " oOOggggggOOq",
            " qoooooooooq ",
            "  qqoooooqq  ",
            "   qqqqqqq   ",
        ],
    ),
}


def bismuth_tex(rng: random.Random) -> Grid:
    """Paint concentric iridescent stepped hopper-crystal bands for 3D bismuth."""
    # Muted earthy iridescent ramp cycling across bronze, magenta, teal, and steel-blue.
    ramp = (
        (196, 166, 98),
        (168, 98, 146),
        (82, 162, 158),
        (118, 126, 168),
    )
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Concentric Chebyshev rings mimic cubic bismuth hopper terraces.
            ring = max(abs(x - 15.5), abs(y - 15.5))
            idx = int(ring * 0.65) % len(ramp)
            edge = (ring * 0.65) % 1.0
            col = ramp[idx]
            if edge < 0.16:
                col = shift(col, 24)
            elif edge > 0.86:
                col = shift(col, -28)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def coal_tex(rng: random.Random) -> Grid:
    """Paint angular matte-black bituminous coal with cool conchoidal facet highlights."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.55), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Stepped horizontal cleavage bands break up the dark block silhouette.
            band = (y // 4 + x // 8) % 3
            if band == 0:
                col = (28, 29, 34)
            elif band == 1:
                col = (44, 46, 54)
            else:
                col = (64, 68, 78)
            if field[y][x] > 0.34:
                col = shift(col, 22)
            elif field[y][x] < -0.32:
                col = shift(col, -12)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    flecks(rows, rng, (112, 118, 128), 16, spread=6)
    return rows


def saltpeter_tex(rng: random.Random) -> Grid:
    """Paint frosted vertical prismatic white saltpeter needles."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Vertical needle striations give crisp prismatic texture.
            stripe = (x + (y // 6)) % 4
            col = (
                (248, 248, 240)
                if stripe in (0, 1)
                else ((218, 222, 214) if stripe == 2 else (178, 184, 176))
            )
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def borax_tex(rng: random.Random) -> Grid:
    """Paint chalky warm-ivory borax evaporite with subtle desiccation fracture lines."""
    rows = grained((226, 220, 204), rng, patch=7, grain=5)
    for y in range(SIZE):
        for x in range(SIZE):
            crack = abs(math.sin((x * 0.42 + y * 0.28) + math.sin(y * 0.3) * 0.9))
            if crack < 0.09:
                paint_pixel(rows, x, y, shift((156, 146, 130), rng.randint(-5, 5)))
    flecks(rows, rng, (246, 242, 230), 28, spread=4)
    return rows


def build(out: Output) -> None:
    """Collect new mineral/lamp icons and 3D held mineral textures."""
    out.icons(MINERAL_ICON_SPRITES, MINERAL_PALETTE)
    out.paint(
        f"{TEXTURES}/item3d",
        "minerals",
        {
            "zinc_nugget": lambda rng: nugget_tex(
                rng,
                (58, 82, 100),
                (112, 144, 166),
                (180, 214, 230),
            ),
            "bismuth_nugget": bismuth_tex,
            "silver_nugget": lambda rng: nugget_tex(
                rng,
                (118, 130, 146),
                (196, 206, 218),
                (248, 250, 254),
            ),
            "iron_nugget": lambda rng: nugget_tex(
                rng,
                (42, 44, 50),
                (86, 90, 98),
                (142, 148, 158),
                accent=(156, 78, 46),
            ),
            "coal": coal_tex,
            "saltpeter": saltpeter_tex,
            "borax": borax_tex,
        },
    )
