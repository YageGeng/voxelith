"""Paint steel tools, blister steel, coke, new ores, powders, crusher caps, and crusher frame."""

from __future__ import annotations

import math
import random

from blocks.power import DARK_OAK_HI, DARK_OAK_LO, DARK_OAK_MID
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
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output
from items.bronze import BRONZE_RAMPS, BRONZE_TOOL_SUFFIXES
from items.chunk_shapes import OUTLINE_RGBA, ROCK_MASK_GREY
from items.iron import HELVE_BRONZES, IRON_EXTRA_SPRITES, IRON_RAMP
from items.metal import METAL_ICON_SPRITES, METAL_PALETTE, MetalRamp

# Cool bright polished blue-grey steel: distinctly brighter and cooler than iron,
# bluer than neutral pewter tin, less teal than zinc, and darker/bluer than white silver.
STEEL_RAMP = MetalRamp(
    hi=(246, 250, 255),
    mid=(146, 166, 198),
    shade=(94, 112, 146),
    dark=(52, 64, 92),
    body_dark=(70, 84, 114),
    body_mid=(134, 154, 188),
    body_warm=(186, 204, 232),
    edge_lo=(150, 172, 206),
    edge_mid=(198, 216, 238),
    edge_hi=(238, 246, 255),
    fleck_hi=(232, 242, 255),
    fleck_lo=(74, 88, 118),
)

# Extra tool/anvil suffixes present on iron beyond BRONZE_TOOL_SUFFIXES.
STEEL_EXTRA_SUFFIXES: tuple[str, ...] = (
    "scythe",
    "scythe_blade",
    "anvil_base",
    "anvil_top",
)

# All suffixes required for steel (must mirror iron's full tool/anvil/material set 1:1).
STEEL_TOOL_SUFFIXES: tuple[str, ...] = (*BRONZE_TOOL_SUFFIXES, *STEEL_EXTRA_SUFFIXES)

# Icon palette for blister steel, coke, new mineral powders, and crusher frame.
STEEL_MATERIAL_PALETTE: dict[str, RGB] = {
    # Blister steel: cool steel bar dotted with raised silvery blisters and glassy black slag.
    "H": (244, 248, 255),
    "B": (182, 200, 228),
    "S": (132, 152, 184),
    "s": (82, 98, 128),
    "d": (46, 56, 78),
    "z": (20, 22, 28),
    "q": (44, 48, 58),
    "g": (118, 134, 158),
    # Coke: bright silvery-grey hard sintered mass full of deep charcoal vesicles.
    "C": (220, 224, 228),
    "c": (172, 178, 184),
    "n": (124, 130, 138),
    "v": (74, 78, 86),
    "p": (34, 36, 42),
    # Dark oiled oak frame and carved grey stone mortar for crusher-frame.
    "W": DARK_OAK_HI,
    "w": DARK_OAK_MID,
    "u": DARK_OAK_LO,
    "K": (172, 174, 178),
    "k": (128, 130, 136),
    "m": (84, 86, 92),
    "x": (56, 58, 64),
}

# Color lookup tables for the four new mineral powders (keyed by luminance high -> deep).
POWDER_PALETTES: dict[str, dict[str, RGB]] = {
    # Quartz powder: luminous crisp pure milky-white with subtle cool sparkle (brighter than lime).
    "quartz_powder": {
        "H": (255, 255, 255),
        "M": (244, 246, 250),
        "m": (218, 222, 228),
        "D": (178, 184, 194),
    },
    # Bauxite powder: rich reddish-brown laterite ochre dust matching bauxite beans.
    "bauxite_powder": {
        "H": (224, 134, 82),
        "M": (188, 92, 52),
        "m": (146, 64, 36),
        "D": (102, 42, 24),
    },
    # Olivine powder: warm mossy yellow-olive granular sand matching olivine crystals.
    "olivine_powder": {
        "H": (206, 224, 114),
        "M": (158, 182, 68),
        "m": (116, 140, 46),
        "D": (76, 96, 30),
    },
    # Ilmenite powder: near-black heavy metallic sand with cool dark-blue glints.
    "ilmenite_powder": {
        "H": (126, 148, 196),
        "M": (64, 74, 102),
        "m": (38, 44, 62),
        "D": (20, 22, 32),
    },
}

# Shared low pile silhouette echoing lime.json for the four crushed mineral powders.
POWDER_PILE_SPRITE: Sprite = (
    1,
    5,
    [
        "     HHHH     ",
        "    HHMMMH    ",
        "   HMHMmMMH   ",
        "  MMmMMmMHMm  ",
        " mMMmMMMmMMmm ",
        "mDMmDmMMmDmDMm",
        " DDDmmmmmmDDD ",
    ],
)

# Material sprites painted with STEEL_MATERIAL_PALETTE.
STEEL_MATERIAL_SPRITES: dict[str, Sprite] = {
    # Rectangular ingot-shaped steel bar raised with rounded blisters and black slag scabs.
    "blister_steel": (
        1,
        3,
        [
            "  HBHHBSSBSB  ",
            " HSBSHzqgsBSs ",
            "HSsHBSzqzHBHBs",
            "sBHSsSBBSsSHSd",
            "sSSzzSSBszzSSd",
            "dgzqSssSszzssd",
            "ddddsddddddddd",
            " dddddddddddd ",
        ],
    ),
    # Hard angular silvery-grey sintered coke chunk riddled with dark honeycomb pores.
    "coke": (
        2,
        3,
        [
            "   CCCCcC   ",
            " CCcpCcpCCc ",
            "CcCpcCncCpcn",
            "CCnCcpnCCnvn",
            "cnCpCcvCpCvn",
            "vnncvCpcvnvn",
            " vnpvvnvpvv ",
            "  vvvvvvvv  ",
        ],
    ),
    # Empty crusher frame: oiled oak twin posts, top beam, and carved stone mortar below.
    "crusher_frame": (
        1,
        1,
        [
            "WWWWWWWWWWWWWW",
            "wuuwwwwwwwwuuw",
            "Wuu        uuW",
            "Wuu        uuW",
            "Wuu        uuW",
            "Wuu        uuW",
            "Wuu        uuW",
            "WuuKKKKKKKKuuW",
            "WuuKxmmmmxKuuW",
            "WuuKkkkkkkKuuW",
            "wuukkkkkkkkuuw",
            "uuuummmmmmuuuu",
        ],
    ),
}

# A pair of thick upside-down square hammer-head caps side by side with hollow lower rims.
CRUSHER_CAPS_SPRITE: Sprite = (
    1,
    3,
    [
        "HHHHHH  HHHHHH",
        "HCCCCk  HCCCCk",
        "HCCCCk  HCCCCk",
        "HCCCCk  HCCCCk",
        "Hcccck  Hcccck",
        "HCkkCk  HCkkCk",
        "HCkkCk  HCkkCk",
        "HHHHHk  HHHHHk",
        " kkkk    kkkk ",
    ],
)

# Host tones and mineral patch maps on ROCK_MASK_GREY for the three ungraded ore chunks.
CHUNK_SPECS: dict[
    str, tuple[dict[str, RGB], dict[str, RGB], tuple[tuple[int, int, str], ...]]
] = {
    # Reddish-brown laterite bauxite packed with distinct pale/dark rounded pisolitic beans.
    "bauxite": (
        {
            "H": (182, 92, 54),
            "M": (146, 66, 38),
            "L": (164, 78, 46),
            "D": (98, 42, 24),
            "C": (76, 32, 18),
        },
        {
            "l": (236, 198, 152),
            "m": (208, 142, 86),
            "d": (118, 46, 26),
            "r": (74, 28, 16),
        },
        (
            (3, 2, "l"),
            (4, 2, "m"),
            (3, 3, "m"),
            (4, 3, "d"),
            (7, 2, "m"),
            (8, 2, "l"),
            (7, 3, "d"),
            (1, 5, "l"),
            (2, 5, "m"),
            (2, 6, "d"),
            (5, 5, "l"),
            (6, 5, "m"),
            (5, 6, "m"),
            (6, 6, "r"),
            (9, 4, "l"),
            (10, 4, "m"),
            (9, 5, "d"),
            (10, 5, "r"),
            (3, 7, "m"),
            (4, 7, "l"),
            (3, 8, "d"),
            (7, 7, "l"),
            (8, 7, "m"),
            (8, 8, "d"),
            (5, 9, "d"),
        ),
    ),
    # Dark volcanic basalt cradling bright olive-yellow-green granular olivine crystal clusters.
    "olivine": (
        {
            "H": (106, 108, 104),
            "M": (76, 78, 74),
            "L": (92, 94, 90),
            "D": (50, 52, 50),
            "C": (38, 40, 38),
        },
        {
            "g": (218, 236, 134),
            "l": (176, 206, 86),
            "m": (132, 164, 54),
            "d": (86, 114, 34),
            "r": (48, 66, 22),
        },
        (
            (3, 1, "l"),
            (4, 1, "g"),
            (5, 1, "m"),
            (2, 2, "m"),
            (3, 2, "g"),
            (4, 2, "l"),
            (5, 2, "d"),
            (3, 3, "m"),
            (4, 3, "d"),
            (7, 2, "l"),
            (8, 2, "m"),
            (8, 3, "d"),
            (6, 4, "g"),
            (7, 4, "l"),
            (8, 4, "m"),
            (9, 4, "d"),
            (5, 5, "m"),
            (6, 5, "l"),
            (7, 5, "g"),
            (8, 5, "d"),
            (9, 5, "r"),
            (6, 6, "d"),
            (7, 6, "m"),
            (2, 6, "l"),
            (3, 6, "g"),
            (2, 7, "m"),
            (3, 7, "d"),
            (4, 7, "r"),
            (6, 8, "l"),
            (7, 8, "m"),
            (8, 8, "d"),
        ),
    ),
    # Near-black dense angular ilmenite with cool dark-indigo/slate-blue metallic sheen.
    "ilmenite": (
        {
            "H": (62, 68, 88),
            "M": (38, 42, 56),
            "L": (48, 54, 72),
            "D": (22, 24, 34),
            "C": (14, 16, 22),
        },
        {
            "g": (152, 174, 222),
            "l": (102, 122, 172),
            "m": (66, 80, 122),
            "d": (34, 42, 70),
        },
        (
            (3, 1, "l"),
            (4, 1, "g"),
            (5, 1, "l"),
            (6, 1, "m"),
            (2, 2, "m"),
            (3, 2, "l"),
            (4, 2, "m"),
            (7, 2, "g"),
            (8, 2, "l"),
            (1, 4, "l"),
            (2, 4, "m"),
            (5, 3, "d"),
            (6, 3, "m"),
            (7, 3, "l"),
            (8, 3, "g"),
            (9, 3, "m"),
            (4, 5, "g"),
            (5, 5, "l"),
            (6, 5, "m"),
            (9, 5, "d"),
            (10, 5, "m"),
            (2, 6, "l"),
            (3, 6, "g"),
            (4, 6, "m"),
            (7, 6, "d"),
            (8, 6, "l"),
            (5, 7, "m"),
            (6, 7, "g"),
            (7, 7, "m"),
            (4, 8, "d"),
            (8, 8, "d"),
        ),
    ),
}

# Variant keys for crusher caps matching crusher-caps.json (hyphenated -> snake_case asset).
CRUSHER_CAP_METALS: tuple[tuple[str, MetalRamp], ...] = (
    *((metal, BRONZE_RAMPS[metal]) for metal in HELVE_BRONZES),
    ("iron", IRON_RAMP),
    ("steel", STEEL_RAMP),
)


class SteelPainter:
    """Paint 3D held textures and ungraded ore-chunk icons for the steel slice."""

    def steel_body(self, rng: random.Random) -> Grid:
        """Paint smooth satin-burnished blue-grey steel without hammer pits or rust."""
        field = periodic_field(rng, ((16, 0.55), (8, 0.45), (4, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Long subtle diagonal polish sheen sells flat, refined forged steel.
                sheen = 0.5 + 0.5 * math.sin((x * 0.22 + y * 0.14) + field[y][x] * 0.85)
                tone = max(0.0, min(1.0, 0.34 + 0.36 * field[y][x] + 0.32 * sheen))
                if tone > 0.62:
                    col = blend_rgb(
                        STEEL_RAMP.body_mid,
                        STEEL_RAMP.body_warm,
                        (tone - 0.62) / 0.38,
                    )
                else:
                    col = blend_rgb(
                        STEEL_RAMP.body_dark, STEEL_RAMP.body_mid, tone / 0.62
                    )
                brush = 2 if (y % 8 in (1, 2)) else (-1 if (y % 8 == 6) else 0)
                paint_pixel(rows, x, y, shift(col, brush + rng.randint(-2, 2)))
        flecks(rows, rng, STEEL_RAMP.fleck_hi, 10, spread=4)
        return rows

    def steel_edge(self, rng: random.Random) -> Grid:
        """Paint mirror-bright cool white-blue honed steel edge bevels."""
        field = periodic_field(rng, ((16, 0.5), (8, 0.35)))
        rows = blank_canvas()
        for y in range(SIZE):
            streak = 6 if (y % 4 == 1) else (-3 if (y % 4 == 3) else 0)
            for x in range(SIZE):
                val = 0.55 + 0.45 * field[y][x]
                col = (
                    blend_rgb(
                        STEEL_RAMP.edge_mid,
                        STEEL_RAMP.edge_hi,
                        min(1.0, (val - 0.45) * 1.45),
                    )
                    if val > 0.45
                    else blend_rgb(STEEL_RAMP.edge_lo, STEEL_RAMP.edge_mid, val / 0.45)
                )
                paint_pixel(rows, x, y, shift(col, streak + rng.randint(-2, 2)))
        return rows

    def blister_steel(self, rng: random.Random) -> Grid:
        """Paint cool blue-steel skin raised with domed blisters and black glassy slag scabs."""
        rows = self.steel_body(rng)
        # Raised domed steel blisters with dark base rings and bright icy top glints.
        blisters = (
            (5, 6, 3.2),
            (15, 5, 3.6),
            (26, 8, 2.9),
            (10, 16, 3.4),
            (21, 17, 3.8),
            (6, 25, 3.1),
            (18, 27, 3.0),
            (28, 23, 2.8),
        )
        for y in range(SIZE):
            for x in range(SIZE):
                for cx, cy, rad in blisters:
                    dist = math.hypot(x - cx, y - cy)
                    if dist < rad + 0.9:
                        if dist > rad - 0.35:
                            paint_pixel(
                                rows, x, y, shift((50, 58, 76), rng.randint(-4, 4))
                            )
                        else:
                            # Offset highlight toward top-left so each bump pops in 3D.
                            lit = math.hypot(x - (cx - 0.8), y - (cy - 0.8)) / rad
                            col = blend_rgb(
                                (236, 244, 255),
                                (122, 140, 172),
                                max(0.0, min(1.0, lit)),
                            )
                            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        # Irregular dark glossy slag pockets trapped between the blisters.
        slag_field = periodic_field(rng, ((4, 0.9), (2, 0.5)))
        for y in range(SIZE):
            for x in range(SIZE):
                if slag_field[y][x] > 0.34:
                    col = (20, 22, 28) if slag_field[y][x] < 0.46 else (92, 106, 128)
                    paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def coke(self, rng: random.Random) -> Grid:
        """Paint hard silvery-grey sintered coke filled with crisp dark honeycomb pores."""
        field = periodic_field(rng, ((8, 0.75), (4, 0.5), (2, 0.35)))
        pores = periodic_field(rng, ((4, 0.95), (2, 0.65)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                p = pores[y][x]
                if p < -0.26:
                    # Deep dark gas vesicle characteristic of metallurgical coke.
                    col: RGB = (30, 34, 40)
                elif p < -0.14:
                    col = (68, 72, 80)
                elif p > 0.28:
                    # Hard bright silvery-ash sintered ridge.
                    col = (212, 218, 224)
                else:
                    col = blend_rgb(
                        (124, 130, 138),
                        (182, 188, 194),
                        max(0.0, min(1.0, 0.5 + 0.55 * field[y][x])),
                    )
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        flecks(rows, rng, (230, 234, 240), 16, spread=5)
        flecks(rows, rng, (24, 26, 30), 14, spread=4)
        return rows

    def chunk_icon(self, ore: str) -> Grid:
        """Paint a 32x32 ungraded ore-chunk icon using ROCK_MASK_GREY and CHUNK_SPECS."""
        host_colors, tones, patches = CHUNK_SPECS[ore]
        ox, oy, mask = ROCK_MASK_GREY
        pixels: dict[tuple[int, int], RGB] = {}
        for dy, row in enumerate(mask):
            for dx, key in enumerate(row):
                if key != " ":
                    pixels[ox + dx, oy + dy] = host_colors[key]
        for dx, dy, tone_key in patches:
            pt = (ox + dx, oy + dy)
            if pt in pixels:
                pixels[pt] = tones[tone_key]
        tile = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                pt = (x // 2, y // 2)
                if pt in pixels:
                    tile[y, x] = (*pixels[pt], OPAQUE)
                elif any(
                    (pt[0] + dx, pt[1] + dy) in pixels
                    for dx, dy in ((0, 1), (0, -1), (1, 0), (-1, 0))
                ):
                    tile[y, x] = OUTLINE_RGBA
        return tile

    def chunk_bauxite(self, rng: random.Random) -> Grid:
        """Paint reddish-brown laterite bauxite studded with rounded pale/dark pisolites."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.45), (2, 0.2)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                t = max(0.0, min(1.0, 0.5 + 0.55 * field[y][x]))
                col = blend_rgb((108, 46, 26), (176, 86, 48), t)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        # Rounded concentric pisolitic beans distributed unevenly across the matrix.
        beans = (
            (5, 5, 2.8, True),
            (14, 4, 2.4, False),
            (24, 7, 3.0, True),
            (9, 14, 2.5, False),
            (19, 15, 3.1, True),
            (28, 18, 2.2, True),
            (4, 23, 2.9, False),
            (14, 26, 2.7, True),
            (24, 27, 2.5, False),
        )
        for y in range(SIZE):
            for x in range(SIZE):
                for cx, cy, rad, pale in beans:
                    dist = math.hypot(x - cx, y - cy)
                    if dist < rad + 0.6:
                        if dist > rad - 0.5:
                            col = (84, 34, 20)
                        elif pale:
                            col = blend_rgb((236, 198, 150), (192, 126, 76), dist / rad)
                        else:
                            col = blend_rgb((148, 62, 34), (104, 40, 22), dist / rad)
                        paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def chunk_olivine(self, rng: random.Random) -> Grid:
        """Paint dark basalt matrix filled with clustered olive-green granular crystals."""
        crystals = periodic_field(rng, ((8, 0.85), (4, 0.6), (2, 0.3)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = crystals[y][x]
                # Bias the central crown (used by the top cap box) toward bright olive crystals.
                in_crown = 10 <= x <= 21 and 10 <= y <= 21
                if val < -0.22 and not in_crown:
                    # Dark host basalt framing the bright olive crystal nodules.
                    col: RGB = (58, 60, 56)
                elif val < 0.0:
                    col = (94, 122, 36)
                elif val < 0.24:
                    col = (146, 178, 62)
                elif val < 0.42:
                    col = (188, 218, 96)
                else:
                    col = (222, 240, 140)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        flecks(rows, rng, (232, 244, 162), 16, spread=5)
        flecks(rows, rng, (40, 46, 36), 14, spread=4)
        return rows

    def chunk_ilmenite(self, rng: random.Random) -> Grid:
        """Paint near-black angular metallic ilmenite with dark indigo-blue plate sheen."""
        field = periodic_field(rng, ((8, 0.75), (4, 0.45)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                facet = ((x * 2 + y) // 11 + (x - y * 2) // 13) % 3
                if facet == 0:
                    col: RGB = (20, 22, 32)
                elif facet == 1:
                    col = (36, 42, 60)
                else:
                    col = (54, 66, 98)
                seam = (x * 2 + y) % 11
                if seam == 0 and field[y][x] > -0.15:
                    col = (132, 152, 206)
                elif seam == 1 and field[y][x] > 0.0:
                    col = (84, 102, 148)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        flecks(rows, rng, (156, 178, 224), 12, spread=5)
        return rows

    def powder(self, rng: random.Random, tones: dict[str, RGB], spark: bool) -> Grid:
        """Paint a fine granular 32x32 powder texture matching its icon palette."""
        choices = (tones["H"], tones["M"], tones["m"], tones["D"])
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Bias toward the mid-bright body tones so piles stay luminous at 40 px.
                pick = rng.choices(choices, weights=(2, 4, 3, 1))[0]
                paint_pixel(rows, x, y, shift(pick, rng.randint(-4, 4)))
        if spark:
            flecks(rows, rng, tones["H"], 22, spread=4)
        return rows

    def crusher_frame_wood(self, rng: random.Random) -> Grid:
        """Paint dark oiled oak beams with tight vertical grain and corner pegs."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.2)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                val = 0.5 + 0.34 * field[y][x]
                col = blend_rgb(DARK_OAK_LO, DARK_OAK_HI, max(0.0, min(1.0, val)))
                if (x + y // 10) % 5 == 0:
                    col = blend_rgb(col, DARK_OAK_LO, 0.42)
                if edge == 0:
                    col = DARK_OAK_LO
                elif edge == 1:
                    col = blend_rgb(col, DARK_OAK_HI, 0.3)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        for px, py in ((4, 4), (26, 4), (4, 26), (26, 26)):
            paint_pixel(rows, px, py, (44, 26, 14))
            paint_pixel(rows, px + 1, py, DARK_OAK_HI)
        return rows

    def crusher_frame_stone(self, rng: random.Random) -> Grid:
        """Paint cool carved stone mortar walls with chisel speckles and recessed border."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.5), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                val = 0.5 + 0.36 * field[y][x]
                col = blend_rgb((84, 86, 92), (168, 170, 176), max(0.0, min(1.0, val)))
                if edge == 0:
                    col = (60, 62, 68)
                elif edge == 1:
                    col = blend_rgb(col, (196, 198, 202), 0.35)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        flecks(rows, rng, (194, 196, 200), 16, spread=5)
        flecks(rows, rng, (62, 64, 70), 14, spread=4)
        return rows


def build(out: Output) -> None:
    """Emit all steel icons, 3D textures, ore chunks, powders, crusher caps, and frame."""
    # Verify steel mirrors iron's full tool, head, blade, anvil, ingot, bits, and billet set.
    expected_iron = {
        *(f"iron_{suffix}" for suffix in BRONZE_TOOL_SUFFIXES),
        *IRON_EXTRA_SPRITES,
    }
    steel_sprites: dict[str, Sprite] = {
        f"steel_{suffix}": METAL_ICON_SPRITES[f"copper_{suffix}"]
        for suffix in BRONZE_TOOL_SUFFIXES
    } | {
        name.replace("iron_", "steel_", 1): sprite
        for name, sprite in IRON_EXTRA_SPRITES.items()
    }
    assert {
        name.replace("steel_", "iron_", 1) for name in steel_sprites
    } == expected_iron
    assert len(steel_sprites) == len(STEEL_TOOL_SUFFIXES)

    out.icons(steel_sprites, STEEL_RAMP.icon_palette(METAL_PALETTE))
    out.icons(STEEL_MATERIAL_SPRITES, STEEL_MATERIAL_PALETTE)

    for powder_name, palette in POWDER_PALETTES.items():
        out.icons({powder_name: POWDER_PILE_SPRITE}, palette)

    for metal_name, ramp in CRUSHER_CAP_METALS:
        out.icons(
            {f"{metal_name}_crusher_caps": CRUSHER_CAPS_SPRITE},
            ramp.icon_palette(METAL_PALETTE),
        )

    painter = SteelPainter()
    for ore in CHUNK_SPECS:
        out.picture(f"item/chunk_{ore}", painter.chunk_icon(ore))

    textures: dict[str, Painter] = {
        "tool_steel": painter.steel_body,
        "tool_steel_edge": painter.steel_edge,
        "blister_steel": painter.blister_steel,
        "coke": painter.coke,
        "chunk_bauxite": painter.chunk_bauxite,
        "chunk_olivine": painter.chunk_olivine,
        "chunk_ilmenite": painter.chunk_ilmenite,
        "quartz_powder": lambda rng: painter.powder(
            rng, POWDER_PALETTES["quartz_powder"], spark=True
        ),
        "bauxite_powder": lambda rng: painter.powder(
            rng, POWDER_PALETTES["bauxite_powder"], spark=False
        ),
        "olivine_powder": lambda rng: painter.powder(
            rng, POWDER_PALETTES["olivine_powder"], spark=True
        ),
        "ilmenite_powder": lambda rng: painter.powder(
            rng, POWDER_PALETTES["ilmenite_powder"], spark=True
        ),
        "crusher_frame_wood": painter.crusher_frame_wood,
        "crusher_frame_stone": painter.crusher_frame_stone,
    }
    out.paint(f"{TEXTURES}/item3d", "steel", textures)
