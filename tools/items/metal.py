"""Paint copper tool, head, and material icons plus 3D copper, charcoal, firewood, and leather textures."""

from __future__ import annotations

import math
import random
from dataclasses import dataclass

from canvas import (
    OPAQUE,
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    blend_rgb,
    color_at,
    flecks,
    grained,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output


@dataclass(frozen=True)
class MetalRamp:
    """Four-tone icon ramp and 3D held-texture colors for one metal or alloy."""

    # Icon ramp keys: bright edge, mid-bright face, mid-dark bevel, deep shadow.
    hi: RGB
    mid: RGB
    shade: RGB
    dark: RGB
    # 3D tool / ingot main surface tones.
    body_dark: RGB
    body_mid: RGB
    body_warm: RGB
    # 3D burnished bevel / edge tones.
    edge_lo: RGB
    edge_mid: RGB
    edge_hi: RGB
    # Optional sparse highlight and dark surface flecks.
    fleck_hi: RGB
    fleck_lo: RGB

    @property
    def tones(self) -> tuple[RGB, RGB, RGB, RGB]:
        """List the icon tones from the deepest shadow to the brightest edge."""
        return self.dark, self.shade, self.mid, self.hi

    def icon_palette(self, base: dict[str, RGB]) -> dict[str, RGB]:
        """Return a copy of the base icon palette with the four metal ramp keys replaced."""
        return base | {
            "H": self.hi,
            "C": self.mid,
            "c": self.shade,
            "k": self.dark,
        }


# Warm, earthy, low-saturation palette aligned with stone tools and copper_nugget.
METAL_PALETTE: dict[str, RGB] = {
    # Refined cast/forged copper: bright burnished edge -> warm mid -> deep umber shadow.
    "H": (238, 174, 118),
    "C": (208, 128, 76),
    "c": (166, 86, 48),
    "k": (112, 54, 30),
    # Tool haft wood and bindings matching ITEM_PALETTE.
    "W": (196, 146, 88),
    "w": (164, 108, 56),
    "b": (104, 62, 34),
    "=": (228, 184, 114),
    # Split firewood pale heartwood and warm growth-ring face.
    "e": (224, 188, 130),
    "f": (188, 142, 86),
    # Charcoal: warm fibrous wood-black with subtle pale ash flecks (distinct from cool slate coal).
    "K": (98, 86, 76),
    "n": (54, 48, 44),
    "d": (28, 24, 22),
    "g": (132, 122, 112),
    # Oiled harness leather and pale linen stitching for horse tack.
    "L": (158, 104, 62),
    "l": (118, 72, 42),
    "u": (74, 44, 26),
    "t": (212, 186, 136),
}

# The shades of copper on icons, bodies, edges and armor.
COPPER_RAMP = MetalRamp(
    hi=METAL_PALETTE["H"],
    mid=METAL_PALETTE["C"],
    shade=METAL_PALETTE["c"],
    dark=METAL_PALETTE["k"],
    body_dark=(118, 58, 32),
    body_mid=(182, 98, 56),
    body_warm=(218, 144, 92),
    edge_lo=(158, 86, 48),
    edge_mid=(212, 134, 82),
    edge_hi=(234, 174, 118),
    fleck_hi=(232, 166, 112),
    fleck_lo=(96, 52, 32),
)

METAL_ICON_SPRITES: dict[str, Sprite] = {
    # 12 copper tool heads (clean forged/cast silhouettes, thinner and crisper than stone heads).
    "copper_pickaxe_head": (
        2,
        5,
        [
            "    HHHH    ",
            "  HHCCCCkk  ",
            " HcCcckcckH ",
            "Hc  cccc  kH",
            "H          k",
        ],
    ),
    "copper_hammer_head": (
        3,
        5,
        [
            "HHHcccckk",
            "HCCCCCCkk",
            "HccCCcckk",
            "kccCCcckk",
            "kkkccckkk",
        ],
    ),
    # Slender single curved point on right + compact flat hammer face on left.
    "copper_prospecting_pick_head": (
        1,
        5,
        [
            "HHHcc         ",
            "HCCccCCHHHH   ",
            "kck  cccCCCHH ",
            "          kkH ",
            "            H ",
        ],
    ),
    "copper_axe_head": (
        3,
        4,
        [
            "  HHccccc",
            " HCCCcccc",
            "HCCccCCcc",
            "HCCccccc ",
            "HCCccccc ",
            "HCCccCCcc",
            " HCCCcccc",
            "  HHccccc",
        ],
    ),
    "copper_shovel_head": (
        4,
        3,
        [
            "   HH   ",
            "  HCCc  ",
            " HCccc  ",
            " HCCCCc ",
            " HcCCck ",
            " HCCcck ",
            "  cCck  ",
            "   ck   ",
            "   ck   ",
        ],
    ),
    "copper_knife_blade": (
        3,
        2,
        [
            "        H",
            "       HC",
            "      HCc",
            "     HCc ",
            "    HCck ",
            "   HCck  ",
            "  HCck   ",
            " HCck    ",
            " Hck     ",
            " ck      ",
            " k       ",
        ],
    ),
    "copper_sword_blade": (
        2,
        1,
        [
            "           H",
            "          HH",
            "         HCH",
            "        HCCc",
            "       HCCHc",
            "      HCCHck",
            "     HCCHck ",
            "    HCCHck  ",
            "   HCCHck   ",
            "  HCCHck    ",
            "  CCCHk     ",
            "  kcck      ",
            "   kk       ",
        ],
    ),
    "copper_hoe_head": (
        2,
        4,
        [
            "    cccc    ",
            "    cCCk    ",
            "    cCCk    ",
            "   ccCCkk   ",
            "  CCCCCCCC  ",
            " HCCCCCCCCk ",
            "HHHHHHHHHHkk",
        ],
    ),
    "copper_saw_blade": (
        1,
        5,
        [
            "HHHHHHHHHHHHHH",
            "CCCCCCCCCCCCCk",
            "cccccccccccckk",
            "k k k k k k k ",
        ],
    ),
    "copper_chisel_head": (
        5,
        1,
        [
            "HHHHHH",
            "HCCCCk",
            "kCCCCk",
            " kCCk ",
            "  Ck  ",
            "  Ck  ",
            "  Ck  ",
            "  Ck  ",
            "  Ck  ",
            "  Ck  ",
            "  kk  ",
        ],
    ),
    "copper_spear_head": (
        4,
        1,
        [
            "   H   ",
            "  HHH  ",
            "  HCH  ",
            " HCCHc ",
            " HCCHc ",
            " HCCHc ",
            "  cCk  ",
            "  cCk  ",
            "   ck  ",
            "   ck  ",
            "   kk  ",
        ],
    ),
    "copper_sickle_blade": (
        3,
        3,
        [
            "  HHHHH  ",
            " HCCCCCc ",
            "HCc   ck ",
            "Hc     k ",
            "H        ",
            "H        ",
            "c        ",
            "k        ",
        ],
    ),
    # 12 finished copper tools (diagonal shafts matching stone tool grip/silhouette).
    "copper_pickaxe": (
        1,
        1,
        [
            "   HHHHH     ",
            "  HHCCCCc    ",
            "  H   cc=H   ",
            "       w=CH  ",
            "      wb  CH ",
            "     wb    CH",
            "    wb      H",
            "   wb        ",
            "  wb         ",
            " wb          ",
            "wb           ",
        ],
    ),
    "copper_hammer": (
        1,
        1,
        [
            "    HHHkk    ",
            "   HCCCCck   ",
            "   HCCccCck  ",
            "   Hkk==Cck  ",
            "     w=cck   ",
            "    wb  kk   ",
            "   wb        ",
            "  wb         ",
            " wb          ",
            "wb           ",
        ],
    ),
    # Long slender single spike + compact flat rear hammer poll.
    "copper_prospecting_pick": (
        1,
        1,
        [
            "   HHH       ",
            "   CCk       ",
            "   kk=CCH    ",
            "    w=cCCCH  ",
            "   wb    kcH ",
            "  wb       H ",
            " wb          ",
            "wb           ",
        ],
    ),
    "copper_axe": (
        1,
        1,
        [
            "   HHH       ",
            "  HCCCc      ",
            "  HCCC=c     ",
            "  HCCw=cc    ",
            "  kCwb c     ",
            "   wb        ",
            "  wb         ",
            " wb          ",
            "wb           ",
        ],
    ),
    "copper_shovel": (
        1,
        1,
        [
            "       HH     ",
            "      HCCH    ",
            "     HCCccH   ",
            "    HCCccccH  ",
            "     cccccCH  ",
            "      kcccCk  ",
            "      wbcck   ",
            "     wb kk    ",
            "    wb        ",
            "   wb         ",
            "  wb          ",
            " wb           ",
            "wb            ",
        ],
    ),
    "copper_knife": (
        2,
        2,
        [
            "         HH ",
            "        HCk ",
            "       HCck ",
            "      HCck  ",
            "     HCck   ",
            "     Cck    ",
            "   wbkk     ",
            "  wbb       ",
            " wbb        ",
            " bb         ",
        ],
    ),
    # One-piece forged copper spring shears with a U-bow loop and twin long blades.
    "copper_shears": (
        1,
        1,
        [
            "   H      H   ",
            "   HC    CH   ",
            "   HC    CH   ",
            "   HcC  CcH   ",
            "   HcC  CcH   ",
            "   HcC  CcH   ",
            "   kc    ck   ",
            "    C    C    ",
            "    c    c    ",
            "   kC    Ck   ",
            "  kC      Ck  ",
            "  kC      Ck  ",
            "   kC    Ck   ",
            "    kCCCCk    ",
        ],
    ),
    # About 14 logical pixels tall diagonally across the 16x16 grid.
    "copper_sword": (
        1,
        1,
        [
            "             H",
            "            HC",
            "           HCc",
            "          HCck",
            "         HCck ",
            "        HCck  ",
            "       HCck   ",
            "      HCck    ",
            "   k HCck     ",
            "    kCCk      ",
            "   wb=kk      ",
            "  wb   k      ",
            " wb           ",
            "Hb            ",
        ],
    ),
    "copper_hoe": (
        1,
        1,
        [
            "         HH  ",
            "        HC=H ",
            "       w=CCH ",
            "      wb  CH ",
            "     wb   CH ",
            "    wb     H ",
            "   wb        ",
            "  wb         ",
            " wb          ",
            "wb           ",
        ],
    ),
    # Backed/framed hand saw with crisp serrated lower teeth and warm oak grip.
    "copper_saw": (
        1,
        4,
        [
            "           WWW",
            "          Wwwb",
            "HHHHHHHHHHWbbW",
            "CCCCCCCCCCWbbW",
            "cccccccccckbW ",
            "k k k k k k   ",
        ],
    ),
    "copper_chisel": (
        3,
        1,
        [
            "      HHH  ",
            "      CCCHH",
            "      kCCCH",
            "      HCcCk",
            "     HCck  ",
            "    HCck   ",
            "   HCck    ",
            "   =ck     ",
            " ww=       ",
            "wwbb       ",
            "wbb        ",
            " b         ",
        ],
    ),
    "copper_spear": (
        1,
        1,
        [
            "            HH",
            "          HHCC",
            "         HCCck",
            "       HHCcck ",
            "      HCCcck  ",
            "       ccck   ",
            "       =ck    ",
            "      wbk     ",
            "     wb       ",
            "    wb        ",
            "   wb         ",
            "  wb          ",
            " wb           ",
            "wb            ",
        ],
    ),
    "copper_sickle": (
        2,
        2,
        [
            "   HHHHHH  ",
            "  HCCCCCCc ",
            " HCc    ck ",
            " Hc     k  ",
            " c=        ",
            " wb=       ",
            " wb        ",
            " wb        ",
            "  b        ",
        ],
    ),
    # 9 misc items (ingot, bits, billet, charcoal, firewood, tongs, bell, horseshoe, horse tack).
    "copper_ingot": (
        2,
        4,
        [
            "  HHHHHHHH  ",
            " HCCCCCCCCc ",
            "HCCCCCCCCCck",
            "kccccccccckk",
            "kckkkkkkkkck",
            " kkkkkkkkkk ",
        ],
    ),
    "copper_bits": (
        3,
        3,
        [
            " HH   HHc ",
            "HCck HCCk ",
            " kk   kk  ",
            "   HHc    ",
            "  HCck    ",
            "HH kkk HH ",
            "Cck   HCk ",
            "kk     kk ",
        ],
    ),
    "copper_billet": (
        1,
        5,
        [
            "  HHHHHHHHHH  ",
            " HCCCCCCCCCCk ",
            "HCcCcCCcCcCck ",
            "kckkkkkkkkkk  ",
            " kkkkkkkkkk   ",
        ],
    ),
    # Split charred wood chunk with warm fibrous grain and ash edge (clearly unlike cool blocky coal).
    "charcoal": (
        2,
        3,
        [
            "  KKKKKKKKd ",
            " KnnnnnnKnd ",
            "KnKKKKKKngnd",
            "ndndddKnKnd ",
            "nKnKKnnngnd ",
            "ndnnnnKnnd  ",
            " dggddddn   ",
            "  dddddd    ",
        ],
    ),
    # A small pot of dark fireclay with a round mouth.
    "crucible": (
        2,
        2,
        [
            "   nnnnnn   ",
            " nnKKKKKKnn ",
            "nnKKKKKKKKnd",
            "nnnnnnnnnndd",
            "nnnnnnnndndd",
            " nnnnnnnddd ",
            " nnnnnndndd ",
            " nnnnnnnddd ",
            "  nnnnnddd  ",
            "  dndddddd  ",
            "   dddddd   ",
        ],
    ),
    # Bundle of three split firewood logs showing warm heartwood end grain.
    "firewood": (
        1,
        3,
        [
            "    wwbbbb    ",
            "   efWbbbbbb  ",
            "  wefWbbbbbbb ",
            " wbbwbbbbbwbb ",
            "efWbbbbbwefWbb",
            "wefWbbbbwwefWb",
            " bbbbbb bbbbb ",
        ],
    ),
    # Crossed hinged smithing wooden tongs (held in offhand).
    "wooden_tongs": (
        1,
        1,
        [
            "         WW  ",
            "        Wwb  ",
            "      WWwwb  ",
            "     Wwwbb W ",
            "    Wwwbb Wb ",
            "     =bb Wb  ",
            "    w=w Wb   ",
            "   wwb wb    ",
            "  wwb wb     ",
            " wwb wb      ",
            " wb wb       ",
            "  b  b       ",
        ],
    ),
    # Flared copper livestock bell with hanging loop and dark clapper.
    "copper_bell": (
        3,
        2,
        [
            "    HH    ",
            "   H  k   ",
            "  HHHHkk  ",
            "  HCCCck  ",
            " HCcccCck ",
            " HCccccck ",
            "HCCCccccck",
            "HCCCCCCCCk",
            " kkkdkkkk ",
            "    dd    ",
        ],
    ),
    # Curved U-shaped copper horseshoe with recessed dark nail holes.
    "copper_horseshoe": (
        2,
        2,
        [
            "   HHHHHH   ",
            "  HCCCCCCc  ",
            " HCkCCCCkck ",
            " HCc    cck ",
            "HCk      kck",
            "HCc      cck",
            "HCk      kck",
            " cck    cck ",
            "  kk    kk  ",
        ],
    ),
    # Folded leather bridle/harness straps with distinct copper ring and dangling reins.
    "horse_tack": (
        2,
        1,
        [
            "   LLLLLL   ",
            "  LltlltlL  ",
            " Ll      lL ",
            " Ll      lL ",
            " lLttHHttLl ",
            "  l H  k l  ",
            "  l  HH  l  ",
            "  l      l  ",
            "  Ll    lL  ",
            "  uu    uu  ",
            "  u      u  ",
        ],
    ),
}


def hammered_metal_tex(rng: random.Random, ramp: MetalRamp) -> Grid:
    """Paint hammered 32x32 3D metal plate with planished dimples."""
    field = periodic_field(rng, ((8, 0.75), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    dimples = (
        (6, 7, 3.6, -14),
        (17, 6, 4.0, 12),
        (27, 9, 3.5, -12),
        (11, 18, 4.2, -16),
        (23, 17, 3.8, 10),
        (5, 27, 3.6, 12),
        (18, 26, 4.0, -14),
        (28, 25, 3.4, 10),
    )
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            col = (
                blend_rgb(ramp.body_mid, ramp.body_warm, min(1.0, val * 0.78))
                if val > 0.08
                else blend_rgb(ramp.body_mid, ramp.body_dark, min(1.0, -val * 0.72))
            )
            shade = rng.randint(-4, 4)
            for cx, cy, rad, amp in dimples:
                dist = math.hypot(x - cx, y - cy)
                if dist < rad:
                    t = dist / rad
                    shade += round(abs(amp) * 0.45 if t > 0.74 else amp * (1.0 - t))
            paint_pixel(rows, x, y, shift(col, shade))
    flecks(rows, rng, ramp.fleck_hi, 14, spread=6)
    flecks(rows, rng, ramp.fleck_lo, 12, spread=5)
    return rows


def brushed_edge_tex(rng: random.Random, ramp: MetalRamp) -> Grid:
    """Paint burnished 32x32 edge/bevel metal."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.2)))
    rows = blank_canvas()
    for y in range(SIZE):
        brush = 5 if (y % 4 == 1) else (-3 if (y % 4 == 3) else 0)
        for x in range(SIZE):
            val = field[y][x]
            col = (
                blend_rgb(ramp.edge_mid, ramp.edge_hi, min(1.0, val * 0.65 + 0.20))
                if val > 0.0
                else blend_rgb(ramp.edge_mid, ramp.edge_lo, min(1.0, -val * 0.55))
            )
            paint_pixel(rows, x, y, shift(col, brush + rng.randint(-4, 4)))
    return rows


def charcoal_tex(rng: random.Random) -> Grid:
    """Paint matte wood-grain charcoal with fibrous splits and pale ash dust."""
    rows = blank_canvas()
    grain = periodic_field(rng, ((8, 0.8), (4, 0.45)))
    for y in range(SIZE):
        split_row = (y % 7) == 0
        for x in range(SIZE):
            fiber = (x + (y // 4)) % 5
            if split_row:
                col: RGB = (24, 21, 19)
            elif fiber in (0, 2):
                col = (44, 39, 36)
            elif fiber == 1:
                col = (68, 60, 54)
            else:
                col = (34, 30, 28)
            col = shift(col, round(grain[y][x] * 10) + rng.randint(-4, 4))
            if rng.random() < 0.05:
                col = blend_rgb(col, (148, 138, 126), 0.42)
            paint_pixel(rows, x, y, col)
    return rows


def firewood_bark_tex(rng: random.Random) -> Grid:
    """Paint warm oak bark for handheld split firewood logs."""
    rows = grained((122, 82, 48), rng, patch=7, grain=6)
    grooves = (-20, 10, 18, -8, -18, 12, 16, -10)
    for y in range(SIZE):
        for x in range(SIZE):
            ridge = grooves[x % len(grooves)]
            rows[y][x] = (*shift(color_at(rows, x, y), ridge), OPAQUE)
    return rows


def firewood_heart_tex(rng: random.Random) -> Grid:
    """Paint warm pale split oak heartwood and end-grain rings."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            dist = math.hypot(x - 15.5, y - 15.5)
            ring = 10 if int(dist * 0.7) % 2 == 0 else -8
            col = blend_rgb(
                (196, 150, 92), (226, 190, 132), max(0.0, 1.0 - dist / 18.0)
            )
            if dist > 13.5:
                col = blend_rgb(col, (108, 70, 40), 0.75)
            paint_pixel(rows, x, y, shift(col, ring + rng.randint(-4, 4)))
    return rows


def horse_leather_tex(rng: random.Random) -> Grid:
    """Paint oiled dark saddle leather with subtle stitching marks."""
    rows = grained((118, 72, 42), rng, patch=6, grain=5)
    for y in range(SIZE):
        for x in range(SIZE):
            if (y in (4, 27)) and (x % 4 < 2):
                paint_pixel(rows, x, y, shift((212, 186, 136), rng.randint(-4, 4)))
            elif x in (0, 31) or y in (0, 31):
                paint_pixel(rows, x, y, (72, 42, 24))
    return rows


def build(out: Output) -> None:
    """Collect refined copper tool/item icons and 3D held textures."""
    out.icons(METAL_ICON_SPRITES, METAL_PALETTE)
    out.paint(
        f"{TEXTURES}/item3d",
        "metal",
        {
            "tool_copper": lambda rng: hammered_metal_tex(rng, COPPER_RAMP),
            "tool_copper_edge": lambda rng: brushed_edge_tex(rng, COPPER_RAMP),
            "charcoal": charcoal_tex,
            "firewood_bark": firewood_bark_tex,
            "firewood_heart": firewood_heart_tex,
            "horse_leather": horse_leather_tex,
        },
    )
