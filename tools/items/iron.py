"""Paint iron tool, head, material, bloom, anvil-half, coal, fire-clay, and bronze helve-head assets."""

from __future__ import annotations

import random

from canvas import (
    OPAQUE,
    RGB,
    SIZE,
    Grid,
    Painter,
    Sprite,
    blank_canvas,
    blend_rgb,
    flecks,
    grained,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output
from items.bronze import BRONZE_RAMPS, BRONZE_TOOL_SUFFIXES
from items.metal import (
    METAL_ICON_SPRITES,
    METAL_PALETTE,
    MetalRamp,
    brushed_edge_tex,
    hammered_metal_tex,
)

# Dark forged iron with warm brownish forge-scale shadows and a crisp cold-white ground edge.
# Clearly darker than light cool stone, mid-light pewter tin, and bright silver even at 40 px.
IRON_RAMP = MetalRamp(
    hi=(232, 240, 250),
    mid=(112, 110, 114),
    shade=(78, 66, 58),
    dark=(48, 38, 32),
    body_dark=(52, 42, 36),
    body_mid=(98, 92, 90),
    body_warm=(138, 132, 130),
    edge_lo=(116, 118, 126),
    edge_mid=(186, 198, 212),
    edge_hi=(236, 244, 252),
    fleck_hi=(170, 176, 184),
    fleck_lo=(44, 34, 28),
)

# Shared icon palette for wrought iron bloom, fuels, and refractory fire-clay.
IRON_MATERIAL_PALETTE: dict[str, RGB] = {
    # Sponge-iron bloom: dark warm charcoal-iron, rust-umber pores, glossy black slag nodules.
    "I": (118, 108, 104),
    "i": (78, 66, 58),
    "d": (46, 36, 32),
    "r": (118, 68, 42),
    "R": (152, 92, 54),
    "S": (146, 158, 176),
    "s": (30, 32, 38),
    # Lignite: warm brown-tan loose fibrous brown coal resembling decayed wood.
    "L": (182, 144, 102),
    "l": (142, 102, 66),
    "o": (102, 70, 44),
    "u": (66, 44, 28),
    # Anthracite: glossy jet-black sharp faceted coal with crisp cool-blue specular glint.
    "A": (162, 198, 240),
    "a": (78, 98, 128),
    "q": (34, 40, 52),
    "z": (14, 16, 24),
    # Fire-clay: pale greyish-white buff/beige clay (clearly apart from cool blue-slate clay).
    "F": (242, 234, 210),
    "f": (212, 202, 176),
    "m": (168, 158, 134),
    "e": (122, 112, 92),
}

# Bronze alloys that are strong enough for a power-hammer helve head (poor bronze excluded).
HELVE_BRONZES: tuple[str, ...] = ("tin_bronze", "bismuth_bronze", "black_bronze")

# New iron sprites that have no copper counterpart.
IRON_EXTRA_SPRITES: dict[str, Sprite] = {
    # Long diagonal snath with projecting mid-handle nib and sweeping curved blade across top.
    "iron_scythe": (
        1,
        1,
        [
            "  cccccccckk  ",
            " cCCCCCCCCc=  ",
            "cCHHHHHHHHcwb ",
            "cH        kcb ",
            "H          wb ",
            "           wb ",
            "          wb  ",
            "         wb   ",
            "      wwwb    ",
            "       wb     ",
            "      wb      ",
            "     wb       ",
            "    wb        ",
            "   wb         ",
        ],
    ),
    # Wide sweeping curved blade, much longer and shallower than iron_sickle_blade.
    "iron_scythe_blade": (
        1,
        4,
        [
            "   cccccccckk ",
            "  cCCCCCCCCCc ",
            " cCHHHHHHHHHk ",
            "cCHc       kk ",
            "cH            ",
            "H             ",
            "H             ",
        ],
    ),
    # Lower pedestal half of the iron anvil with splayed foot and bright flat mating seam.
    "iron_anvil_base": (
        2,
        4,
        [
            "  HHHHHHHHHH  ",
            "  cCCCCCCCCk  ",
            "   kCCCCCCk   ",
            "   kCccccCk   ",
            "   kCccccCk   ",
            "  cCCCCCCCck  ",
            " cCCCCCCCCCck ",
            " kcccccccccck ",
            " kkkkkkkkkkkk ",
        ],
    ),
    # Upper horned slab half of the iron anvil with cold-white working face and mounting neck.
    "iron_anvil_top": (
        1,
        5,
        [
            "HHHHHHHHHHHHHH",
            "CCCCCCCCCCCCCk",
            " cCCCCCCCCCck ",
            "  kkCCCCCCkk  ",
            "   kcCCCCck   ",
            "   kkkkkkkk   ",
        ],
    ),
}

# Material icons painted with IRON_MATERIAL_PALETTE.
MATERIAL_ICON_SPRITES: dict[str, Sprite] = {
    # Heavy dark brown-black sponge-iron bloom with deep pores and connected glossy slag lobes.
    "iron_bloom": (
        1,
        3,
        [
            "   IIIIIi     ",
            "  IIiIIiSSi   ",
            " IIddIIisssI  ",
            "iIirriIsssSSi ",
            "idIIiiIiissdi ",
            "iiIIddIiiiisi ",
            " iirddiiiddd  ",
            "  iddiiidd    ",
            "   dddddd     ",
        ],
    ),
    # Crumbly, layered brown-tan lignite chunk resembling fibrous decayed wood.
    "lignite": (
        2,
        3,
        [
            "  LLloLLo   ",
            " LllolLLlou ",
            "llLLLLlolou ",
            "ooolllooluu ",
            "LllooLLllou ",
            "oloolllouu  ",
            " uooulluuu  ",
            "  uuuuuuu   ",
        ],
    ),
    # Sharp angular faceted jet-black anthracite lump with bright cool-blue cleavage glint.
    "anthracite": (
        2,
        2,
        [
            "    AAAAa   ",
            "   AaqqAaa  ",
            "  Aaqzzqaq  ",
            " Aaqqqaqzqz ",
            "aqqAaqzzzzz ",
            "zqAazqzqazz ",
            " zqzzzzzaz  ",
            "  zzzzzzz   ",
        ],
    ),
    # Plump coil of pale greyish-white buff fire-clay echoing clay's silhouette.
    "fire_clay": (
        2,
        2,
        [
            "      FFFF  ",
            "     FFfffF ",
            "   FFFffffm ",
            "  Ffffmffmm ",
            " Fffffmmfmm ",
            "FFfffmffmme ",
            "Ffffmffmmee ",
            "Fffmffmmme  ",
            " mmmmmmmee  ",
            "  mmeeee    ",
        ],
    ),
}

# Heavy boxy power-hammer head filling the frame with an unmistakable central square eye-hole.
HELVE_HEAD_SPRITE: Sprite = (
    2,
    3,
    [
        "HHHHHHHHHHkk",
        "HCCCCCCCCCCk",
        "HCCckkkkCCCk",
        "HCCk    cCCk",
        "HCCk    cCCk",
        "HCCk    cCCk",
        "HCCcCCCCCCCk",
        "Hcccccccccck",
        "Hcccccccccck",
        "kkkkkkkkkkkk",
    ],
)


class IronPainter:
    """Paint 3D held textures for forged iron bloom, lignite, anthracite, and fire-clay."""

    def bloom(self, rng: random.Random) -> Grid:
        """Paint pitted dark brown-black sponge iron inlaid with shiny black glassy slag."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.6), (2, 0.3)))
        pits = periodic_field(rng, ((4, 0.95), (2, 0.55)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = field[y][x]
                pit = pits[y][x]
                if pit < -0.28:
                    # Deep dark sponge pore.
                    col: RGB = (38, 28, 24)
                elif pit > 0.30:
                    # Connected glassy black slag pocket with restrained cool sheen.
                    col = (24, 26, 32) if pit < 0.44 else (76, 86, 102)
                elif val > 0.16:
                    col = (108, 96, 90)
                elif val < -0.14:
                    col = (66, 52, 44)
                else:
                    col = (84, 72, 64)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        # Sparse muted rust-oxide pockets and rare slag specular flecks.
        flecks(rows, rng, (118, 66, 40), 12, spread=6)
        flecks(rows, rng, (132, 146, 166), 6, spread=5)
        return rows

    def lignite(self, rng: random.Random) -> Grid:
        """Paint loose warm brown-tan lignite with horizontal fibrous decayed-wood striations."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.3)))
        rows = blank_canvas()
        for y in range(SIZE):
            split = y % 6 == 0
            fiber_row = y % 3 == 1
            for x in range(SIZE):
                val = field[y][x]
                if split:
                    col: RGB = (62, 42, 26)
                elif fiber_row and val > -0.1:
                    col = blend_rgb((138, 98, 62), (186, 148, 104), 0.45 + val * 0.4)
                elif val > 0.18:
                    col = (154, 114, 74)
                elif val < -0.2:
                    col = (84, 56, 34)
                else:
                    col = (118, 84, 52)
                paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
        flecks(rows, rng, (194, 158, 112), 18, spread=7)
        flecks(rows, rng, (52, 34, 20), 16, spread=5)
        return rows

    def anthracite(self, rng: random.Random) -> Grid:
        """Paint glossy jet-black anthracite with broad angular cleavage planes and blue glint."""
        field = periodic_field(rng, ((8, 0.75), (4, 0.45)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Broad sharp-edged crystal planes separate glossy faces without speckling.
                plane = (x + y * 2) % 32
                facet = ((x * 2 + y * 3) // 16 + (x - y) // 16) % 3
                if facet == 0:
                    col: RGB = (14, 16, 24)
                elif facet == 1:
                    col = (24, 28, 40)
                else:
                    col = (40, 50, 70)
                # Crisp narrow cool-blue specular reflection along hard facet seams.
                if plane in (0, 1) and field[y][x] > -0.1:
                    col = (128, 164, 210) if plane == 0 else (72, 94, 128)
                elif plane == 16 and field[y][x] > 0.15:
                    col = (66, 86, 118)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def fire_clay(self, rng: random.Random) -> Grid:
        """Paint smooth matte pale greyish-white buff fire-clay with fine sand grog."""
        rows = grained((214, 204, 180), rng, patch=8, grain=5)
        field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        for y in range(SIZE):
            for x in range(SIZE):
                tone = round(field[y][x] * 12)
                r, g, b = (int(c) for c in rows[y, x, :3])
                rows[y, x] = (*shift((r, g, b), tone), OPAQUE)
        flecks(rows, rng, (242, 236, 214), 24, spread=4)
        flecks(rows, rng, (152, 142, 118), 20, spread=5)
        return rows


def build(out: Output) -> None:
    """Emit all iron, bloom, anvil-half, coal, fire-clay, and bronze helve-head assets."""
    iron_icon_palette = IRON_RAMP.icon_palette(METAL_PALETTE)
    iron_mirrored: dict[str, Sprite] = {
        f"iron_{suffix}": METAL_ICON_SPRITES[f"copper_{suffix}"]
        for suffix in BRONZE_TOOL_SUFFIXES
    }
    out.icons(iron_mirrored | IRON_EXTRA_SPRITES, iron_icon_palette)
    out.icons(MATERIAL_ICON_SPRITES, IRON_MATERIAL_PALETTE)

    for metal in HELVE_BRONZES:
        out.icons(
            {f"{metal}_helve_head": HELVE_HEAD_SPRITE},
            BRONZE_RAMPS[metal].icon_palette(METAL_PALETTE),
        )

    painter = IronPainter()
    textures: dict[str, Painter] = {
        "tool_iron": lambda rng: hammered_metal_tex(rng, IRON_RAMP),
        "tool_iron_edge": lambda rng: brushed_edge_tex(rng, IRON_RAMP),
        "iron_bloom": painter.bloom,
        "lignite": painter.lignite,
        "anthracite": painter.anthracite,
        "fire_clay": painter.fire_clay,
    }
    out.paint(f"{TEXTURES}/item3d", "iron", textures)
