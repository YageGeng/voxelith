#!/usr/bin/env -S uv run python
"""Generate first-day reed, cut-stub, basket and reed-chest textures and card models.

Run from the repository root with:
    PYTHONPATH=tools uv run python tools/firstday.py [assets_dir]
Every texture is seeded independently by its own logical name so repeated runs stay
byte-identical. Models are emitted directly from the repository's base reed and cattail
layouts so cut stubs line up with the living plants they replace.
"""

from __future__ import annotations

import json
import random
import sys
from pathlib import Path

from texgen import (
    OPAQUE,
    SIZE,
    blank_canvas,
    blend_rgb,
    encode,
    item_icon,
    paint_pixel,
    periodic_field,
    shift,
)

RGB = tuple[int, int, int]
RGBA = tuple[int, int, int, int]
Grid = list[list[RGBA]]

DEFAULT_ASSETS = Path(__file__).resolve().parents[1] / "assets"

# Quiet sun-dried reed palette: calm warm straw-wheat, paler and softer than dry_grass,
# clearly distinct from oak planks and the dark wood chest.
REED_HIGHLIGHT: RGB = (218, 194, 128)
REED_LIGHT: RGB = (202, 178, 114)
REED_MID: RGB = (186, 162, 100)
REED_SHADE: RGB = (164, 140, 82)
REED_WARP_LIT: RGB = (192, 166, 104)
REED_WARP_SHADE: RGB = (168, 144, 86)
REED_UNDER: RGB = (146, 124, 72)
REED_BAND_DARK: RGB = (144, 118, 68)
REED_BAND_LIGHT: RGB = (210, 186, 122)
REED_BINDING: RGB = (134, 108, 64)
REED_GROOVE: RGB = (122, 98, 56)
REED_INNER_LIT: RGB = (184, 160, 102)
REED_INNER_EDGE: RGB = (142, 120, 72)

# Dried reed stalk hues: calm warm straw with soft olive-khaki internode joints.
STALK_PALE: RGB = (224, 204, 140)
STALK_WHEAT: RGB = (200, 178, 112)
STALK_BUFF: RGB = (176, 154, 92)
STALK_OLIVE: RGB = (146, 134, 76)
STALK_NODE: RGB = (148, 126, 72)
STALK_LEAF: RGB = (178, 168, 102)

# Muted pale straw-yellow cut tips matching the living stem widths.
REED_CUT_TIP: RGB = (194, 184, 114)
CATTAIL_CUT_TIP: RGB = (182, 182, 108)
REED_STEM_LIT: RGB = (164, 152, 86)
REED_STEM_MID: RGB = (136, 124, 68)
CATTAIL_STEM_LIT: RGB = (126, 154, 66)
CATTAIL_STEM_MID: RGB = (90, 116, 48)

# Pixel rows of the basket (body y=1..7 -> rows 18..29, tucked foot y=0..1 -> 30..31)
# and reed-chest (lid rim y=7..9 -> rows 14..17, body y=0..7 -> rows 18..31).
BASKET_RIM_ROWS = (18, 19)
BASKET_FOOT_ROWS = (30, 31)
CHEST_LID_EDGE_ROWS = (14, 15)
CHEST_LID_SHADOW_ROW = 18

# 24x24 white-plus-alpha silhouette for the empty basket slot (displayed 1:1 in UI).
BASKET_SLOT_SIZE = 24
BASKET_SLOT_ART: tuple[str, ...] = (
    "                        ",
    "                        ",
    "                        ",
    "        ########        ",
    "       ##      ##       ",
    "      ##        ##      ",
    "      #          #      ",
    "     ##          ##     ",
    "     #            #     ",
    "     #            #     ",
    "   ##################   ",
    "   ##################   ",
    "   ##..##..##..##..##   ",
    "   ####..##..##..####   ",
    "    #..##..##..##..#    ",
    "    ###..##..##..###    ",
    "    #..##..##..##..#    ",
    "     ##..##..##..##     ",
    "     ####..##..####     ",
    "      ############      ",
    "       ##########       ",
    "                        ",
    "                        ",
    "                        ",
)

# Item icon palette: slender jointed reed stalks with calm warm straw shading.
REED_ICON_PALETTE: dict[str, RGB] = {
    "p": STALK_PALE,
    "w": STALK_WHEAT,
    "b": STALK_BUFF,
    "o": STALK_OLIVE,
    "n": STALK_NODE,
    "l": STALK_LEAF,
}

# Two uneven slender diagonal stalks with soft joints and one clear arching leaf.
REED_ICON_SPRITES: dict[str, tuple[int, int, list[str]]] = {
    "reed": (
        1,
        1,
        [
            "             p",
            "            pw",
            "           nb",
            "          pw",
            "         pw  l",
            "        wb  ll",
            "       pn  l",
            "      wb  w",
            "     wb  nb",
            "    pn  pw",
            "   wb  wb",
            "  ob  on",
            " on  o",
            " o",
        ],
    ),
}

# Column spans (left_px, right_px, height_px, bevel_dir) aligned to the existing plant sheets.
# heights 6..11 px at 2 px/unit produce jagged 3.0..5.5 unit stubs.
REED_BLADE_STUBS: tuple[tuple[int, int, int, int], ...] = (
    (2, 4, 8, -1),
    (5, 6, 6, 0),
    (7, 10, 10, 1),
    (11, 13, 7, -1),
    (14, 17, 11, 1),
    (18, 19, 6, 0),
    (21, 23, 9, -1),
    (24, 26, 7, 1),
    (28, 30, 8, -1),
)
REED_STEM_COLS: tuple[tuple[int, int], ...] = (
    (7, 11),
    (16, 9),
    (25, 10),
)

CATTAIL_BLADE_STUBS: tuple[tuple[int, int, int, int], ...] = (
    (3, 4, 7, 0),
    (5, 8, 11, 1),
    (9, 10, 8, 0),
    (11, 13, 10, -1),
    (14, 15, 6, 0),
    (16, 18, 11, -1),
    (19, 21, 9, 1),
    (22, 24, 7, -1),
    (25, 26, 8, 0),
    (27, 30, 10, 1),
)
CATTAIL_STEM_COLS: tuple[tuple[int, int], ...] = (
    (7, 11),
    (23, 9),
)

# Card layout for the handheld/dropped reed bundle (12 cards, flat on y=0, along X).
# (texture_key, from_xyz, to_xyz, uv, pivot_xyz, rotate_deg, shade)
REED_ITEM_CARDS: tuple[dict[str, object], ...] = (
    {
        "texture": "stalks",
        "from": [0.4, 0.25, 7.6],
        "to": [15.4, 0.75, 7.6],
        "uv": [0, 1, 30, 2],
        "pivot": [7.9, 0.5, 7.6],
        "rotate": [8, -4.5, 1.5],
        "shade": [0.80, 1.0],
    },
    {
        "texture": "stalks",
        "from": [0.0, 0.55, 8.15],
        "to": [15.8, 1.05, 8.15],
        "uv": [0, 4, 32, 5],
        "pivot": [7.9, 0.8, 8.15],
        "rotate": [-10, 3.8, -0.8],
        "shade": [0.82, 1.0],
    },
    {
        "texture": "stalks",
        "from": [1.1, 0.95, 7.35],
        "to": [15.1, 1.45, 7.35],
        "uv": [0, 7, 28, 8],
        "pivot": [8.1, 1.2, 7.35],
        "rotate": [14, -6.2, 1.2],
        "shade": [0.82, 1.0],
    },
    {
        "texture": "stalks",
        "from": [0.7, 0.15, 8.5],
        "to": [14.2, 0.65, 8.5],
        "uv": [0, 10, 27, 11],
        "pivot": [7.45, 0.4, 8.5],
        "rotate": [-6, 7.4, 0.4],
        "shade": [0.72, 0.96],
    },
    {
        "texture": "stalks",
        "from": [1.6, 0.7, 6.95],
        "to": [15.6, 1.2, 6.95],
        "uv": [0, 13, 28, 14],
        "pivot": [8.6, 0.95, 6.95],
        "rotate": [6, 5.2, -1.5],
        "shade": [0.78, 0.98],
    },
    {
        "texture": "stalks",
        "from": [0.3, 0.35, 7.9],
        "to": [13.8, 0.85, 7.9],
        "uv": [0, 16, 27, 17],
        "pivot": [7.05, 0.6, 7.9],
        "rotate": [-12, -8.5, 0.6],
        "shade": [0.74, 0.96],
    },
    {
        "texture": "stalks",
        "from": [2.0, 0.05, 8.2],
        "to": [15.5, 0.55, 8.2],
        "uv": [0, 19, 27, 20],
        "pivot": [8.75, 0.3, 8.2],
        "rotate": [4, -2.5, 0.0],
        "shade": [0.70, 0.92],
    },
    # Two horizontal flat cards keep the bundle readable straight from above.
    {
        "texture": "stalks",
        "from": [0.6, 0.85, 7.0],
        "to": [15.4, 0.85, 7.5],
        "uv": [0, 4, 30, 5],
        "pivot": [8.0, 0.85, 7.25],
        "rotate": [0, 6.5, 0],
        "shade": [0.92, 1.0],
    },
    {
        "texture": "stalks",
        "from": [1.0, 0.45, 8.3],
        "to": [14.8, 0.45, 8.8],
        "uv": [0, 1, 28, 2],
        "pivot": [7.9, 0.45, 8.55],
        "rotate": [0, -7.2, 0],
        "shade": [0.88, 0.98],
    },
    # Two slim dry leaf blades fanning outward near the ends instead of crossing the center.
    {
        "texture": "stalks",
        "from": [0.4, 0.45, 7.05],
        "to": [9.4, 0.95, 7.05],
        "uv": [0, 22, 18, 23],
        "pivot": [4.9, 0.7, 7.05],
        "rotate": [18, -14.0, 2.0],
        "shade": [0.78, 0.98],
    },
    {
        "texture": "stalks",
        "from": [6.8, 0.45, 8.65],
        "to": [15.8, 0.95, 8.65],
        "uv": [0, 26, 18, 27],
        "pivot": [11.3, 0.7, 8.65],
        "rotate": [-16, 13.5, -1.8],
        "shade": [0.76, 0.96],
    },
    {
        "texture": "stalks",
        "from": [4.2, 0.25, 8.85],
        "to": [12.2, 0.25, 9.35],
        "uv": [0, 29, 16, 30],
        "pivot": [8.2, 0.25, 9.1],
        "rotate": [0, 12.0, 0],
        "shade": [0.84, 0.96],
    },
)


# Approved cut-stub card layouts extracted from base reed-1/2 and cattail-1/2 models.
CUT_STUB_MODELS: dict[str, dict[str, object]] = {
    "reed-cut-1": {
        "textures": {
            "blades": "plant/reed_cut_blade",
            "stems": "plant/reed_cut_stem",
        },
        "cards": [
            {
                "texture": "blades",
                "from": [4.49, 0, 11.16],
                "to": [14.49, 4.4, 11.16],
                "uv": [8, 20, 28, 32],
                "pivot": [9.49, 0, 11.16],
                "rotate": [-11.27, 37.67, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [0.76, 0, 13.22],
                "to": [10.76, 3.6, 13.22],
                "uv": [3, 20, 23, 32],
                "pivot": [5.76, 0, 13.22],
                "rotate": [-2.84, 159.01, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [0.73, 0, 8.85],
                "to": [10.23, 4.8, 8.85],
                "uv": [1, 20, 20, 32],
                "pivot": [5.73, 0, 8.85],
                "rotate": [-6.64, 153.85, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [0.46, 0, 6.68],
                "to": [10.46, 4.0, 6.68],
                "uv": [3, 20, 23, 32],
                "pivot": [5.46, 0, 6.68],
                "rotate": [8.14, 127.09, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [0.36, 0, 4.64],
                "to": [10.36, 3.4, 4.64],
                "uv": [9, 20, 29, 32],
                "pivot": [5.36, 0, 4.64],
                "rotate": [7.88, 19.49, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [2.13, 0, 3.36],
                "to": [12.13, 4.6, 3.36],
                "uv": [12, 20, 32, 32],
                "pivot": [7.13, 0, 3.36],
                "rotate": [0.17, 127.37, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [4.96, 0, 5.23],
                "to": [14.96, 3.8, 5.23],
                "uv": [10, 20, 30, 32],
                "pivot": [9.96, 0, 5.23],
                "rotate": [3.13, 24.93, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [7.91, 0, 7.72],
                "to": [17.91, 4.4, 7.72],
                "uv": [11, 20, 31, 32],
                "pivot": [12.91, 0, 7.72],
                "rotate": [-10.05, 98.5, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [6.76, 0, 9.99],
                "to": [16.76, 4.1, 9.99],
                "uv": [5, 20, 25, 32],
                "pivot": [11.76, 0, 9.99],
                "rotate": [6.38, 75.68, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "stems",
                "from": [7.04, 0, 9.46],
                "to": [17.04, 4.8, 9.46],
                "uv": [8, 20, 28, 32],
                "pivot": [12.04, 0, 9.46],
                "rotate": [0.87, 85.96, 0],
                "shade": [0.9, 1.0],
            },
            {
                "texture": "stems",
                "from": [1.29, 0, 10.43],
                "to": [10.29, 4.2, 10.43],
                "uv": [3, 20, 21, 32],
                "pivot": [5.29, 0, 10.43],
                "rotate": [-0.55, 101.85, 0],
                "shade": [0.9, 1.0],
            },
            {
                "texture": "stems",
                "from": [3.13, 0, 4.54],
                "to": [12.13, 4.6, 4.54],
                "uv": [3, 20, 21, 32],
                "pivot": [7.13, 0, 4.54],
                "rotate": [2.12, 0.7, 0],
                "shade": [0.9, 1.0],
            },
        ],
    },
    "reed-cut-2": {
        "textures": {
            "blades": "plant/reed_cut_blade",
            "stems": "plant/reed_cut_stem",
        },
        "cards": [
            {
                "texture": "blades",
                "from": [8.28, 0, 9.89],
                "to": [17.78, 4.1, 9.89],
                "uv": [1, 20, 20, 32],
                "pivot": [12.78, 0, 9.89],
                "rotate": [10.16, 99.93, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [4.48, 0, 12.75],
                "to": [14.48, 4.4, 12.75],
                "uv": [3, 20, 23, 32],
                "pivot": [9.48, 0, 12.75],
                "rotate": [-7.22, 47.14, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [0.76, 0, 12.73],
                "to": [10.76, 3.8, 12.73],
                "uv": [12, 20, 32, 32],
                "pivot": [5.76, 0, 12.73],
                "rotate": [10.84, 3.62, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [-1.83, 0, 10.85],
                "to": [8.17, 4.6, 10.85],
                "uv": [6, 20, 26, 32],
                "pivot": [3.17, 0, 10.85],
                "rotate": [-1.51, 1.21, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [-0.38, 0, 8.36],
                "to": [9.62, 3.4, 8.36],
                "uv": [12, 20, 32, 32],
                "pivot": [4.62, 0, 8.36],
                "rotate": [-11.64, 176.33, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [-0.25, 0, 5.44],
                "to": [9.25, 4.0, 5.44],
                "uv": [1, 20, 20, 32],
                "pivot": [4.75, 0, 5.44],
                "rotate": [-10.14, 21.29, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [3.79, 0, 3.17],
                "to": [13.79, 4.8, 3.17],
                "uv": [4, 20, 24, 32],
                "pivot": [8.79, 0, 3.17],
                "rotate": [-1.2, 43.48, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [4.45, 0, 4.56],
                "to": [14.45, 3.6, 4.56],
                "uv": [4, 20, 24, 32],
                "pivot": [9.45, 0, 4.56],
                "rotate": [-11.44, 179.87, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [6.94, 0, 5.37],
                "to": [16.94, 4.4, 5.37],
                "uv": [7, 20, 27, 32],
                "pivot": [11.94, 0, 5.37],
                "rotate": [4.11, 70.39, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "stems",
                "from": [1.87, 0, 8.89],
                "to": [9.87, 4.6, 8.89],
                "uv": [14, 20, 30, 32],
                "pivot": [5.37, 0, 8.89],
                "rotate": [-0.59, 134.67, 0],
                "shade": [0.9, 1.0],
            },
            {
                "texture": "stems",
                "from": [2.59, 0, 4.85],
                "to": [12.59, 4.2, 4.85],
                "uv": [8, 20, 28, 32],
                "pivot": [7.59, 0, 4.85],
                "rotate": [-6.79, 27.44, 0],
                "shade": [0.9, 1.0],
            },
            {
                "texture": "stems",
                "from": [6.2, 0, 10.5],
                "to": [16.2, 4.8, 10.5],
                "uv": [4, 20, 24, 32],
                "pivot": [11.2, 0, 10.5],
                "rotate": [5.81, 48.25, 0],
                "shade": [0.9, 1.0],
            },
        ],
    },
    "cattail-cut-1": {
        "textures": {
            "blades": "plant/cattail_cut_blade",
            "stems": "plant/cattail_cut_stem",
        },
        "cards": [
            {
                "texture": "blades",
                "from": [5.2, 0, 13.31],
                "to": [15.4, 5.4, 13.31],
                "uv": [5, 20, 25, 32],
                "pivot": [10.3, 0, 13.31],
                "rotate": [-8.7, 27.21, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [1.08, 0, 11.95],
                "to": [11.28, 4.6, 11.95],
                "uv": [4, 20, 24, 32],
                "pivot": [6.18, 0, 11.95],
                "rotate": [3.59, 75.73, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [-0.61, 0, 9.65],
                "to": [9.59, 5.2, 9.65],
                "uv": [10, 20, 30, 32],
                "pivot": [4.49, 0, 9.65],
                "rotate": [5.49, 42.78, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [-2.36, 0, 6.14],
                "to": [6.82, 4.4, 6.14],
                "uv": [12, 20, 30, 32],
                "pivot": [2.74, 0, 6.14],
                "rotate": [-1.74, 27.74, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [-0.1, 0, 4.73],
                "to": [10.1, 5.8, 4.73],
                "uv": [9, 20, 29, 32],
                "pivot": [5, 0, 4.73],
                "rotate": [-9.36, 133.02, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [5.09, 0, 3.23],
                "to": [15.29, 4.8, 3.23],
                "uv": [2, 20, 22, 32],
                "pivot": [10.19, 0, 3.23],
                "rotate": [8.93, 130.43, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [5.79, 0, 6.86],
                "to": [15.48, 5.0, 6.86],
                "uv": [11, 20, 30, 32],
                "pivot": [10.89, 0, 6.86],
                "rotate": [-4.9, 116.23, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [5.66, 0, 10.7],
                "to": [15.86, 5.5, 10.7],
                "uv": [7, 20, 27, 32],
                "pivot": [10.76, 0, 10.7],
                "rotate": [3, 89.54, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "stems",
                "from": [4.375, 0, 7.2],
                "to": [6.75, 6.0, 7.2],
                "uv": [5, 20, 10, 32],
                "pivot": [5.8, 0, 7.2],
                "rotate": [5, 38, 0],
                "shade": [0.9, 1.0],
            },
            {
                "texture": "stems",
                "from": [4.375, 0, 7.2],
                "to": [6.75, 5.2, 7.2],
                "uv": [5, 20, 10, 32],
                "pivot": [5.8, 0, 7.2],
                "rotate": [5, 128, 0],
                "shade": [0.9, 1.0],
            },
            {
                "texture": "stems",
                "from": [8.575, 0, 6.2],
                "to": [10.95, 5.6, 6.2],
                "uv": [21, 20, 26, 32],
                "pivot": [10, 0, 6.2],
                "rotate": [6, 152, 0],
                "shade": [0.9, 1.0],
            },
            {
                "texture": "stems",
                "from": [8.575, 0, 6.2],
                "to": [10.95, 6.0, 6.2],
                "uv": [21, 20, 26, 32],
                "pivot": [10, 0, 6.2],
                "rotate": [6, 242, 0],
                "shade": [0.9, 1.0],
            },
            {
                "texture": "stems",
                "from": [7.175, 0, 10.4],
                "to": [9.55, 5.2, 10.4],
                "uv": [5, 20, 10, 32],
                "pivot": [8.6, 0, 10.4],
                "rotate": [7, 270, 0],
                "shade": [0.9, 1.0],
            },
            {
                "texture": "stems",
                "from": [7.175, 0, 10.4],
                "to": [9.55, 5.6, 10.4],
                "uv": [5, 20, 10, 32],
                "pivot": [8.6, 0, 10.4],
                "rotate": [7, 360, 0],
                "shade": [0.9, 1.0],
            },
        ],
    },
    "cattail-cut-2": {
        "textures": {
            "blades": "plant/cattail_cut_blade",
            "stems": "plant/cattail_cut_stem",
        },
        "cards": [
            {
                "texture": "blades",
                "from": [-1.86, 0, 8.17],
                "to": [8.34, 5.5, 8.17],
                "uv": [4, 20, 24, 32],
                "pivot": [3.24, 0, 8.17],
                "rotate": [11.67, 139.59, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [-1.83, 0, 6.77],
                "to": [8.37, 5.0, 6.77],
                "uv": [5, 20, 25, 32],
                "pivot": [3.27, 0, 6.77],
                "rotate": [-9.02, 176.92, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [1.01, 0, 5.4],
                "to": [11.21, 4.8, 5.4],
                "uv": [5, 20, 25, 32],
                "pivot": [6.11, 0, 5.4],
                "rotate": [1.17, 92.97, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [4.82, 0, 5.22],
                "to": [15.02, 5.8, 5.22],
                "uv": [7, 20, 27, 32],
                "pivot": [9.92, 0, 5.22],
                "rotate": [-4.61, 86.52, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [5.75, 0, 7.92],
                "to": [15.95, 4.4, 7.92],
                "uv": [9, 20, 29, 32],
                "pivot": [10.85, 0, 7.92],
                "rotate": [-8.34, 130.07, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [5.84, 0, 11.7],
                "to": [16.04, 5.2, 11.7],
                "uv": [7, 20, 27, 32],
                "pivot": [10.94, 0, 11.7],
                "rotate": [-7.62, 89.55, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [5.57, 0, 12.57],
                "to": [15.77, 4.6, 12.57],
                "uv": [9, 20, 29, 32],
                "pivot": [10.67, 0, 12.57],
                "rotate": [9.47, 52.6, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "blades",
                "from": [0.95, 0, 9.77],
                "to": [11.15, 5.4, 9.77],
                "uv": [2, 20, 22, 32],
                "pivot": [6.05, 0, 9.77],
                "rotate": [12.23, 32.48, 0],
                "tint": True,
                "shade": [0.86, 1.0],
            },
            {
                "texture": "stems",
                "from": [4.375, 0, 7.2],
                "to": [6.75, 5.6, 7.2],
                "uv": [5, 20, 10, 32],
                "pivot": [5.8, 0, 7.2],
                "rotate": [5, 60, 0],
                "shade": [0.9, 1.0],
            },
            {
                "texture": "stems",
                "from": [4.375, 0, 7.2],
                "to": [6.75, 5.2, 7.2],
                "uv": [5, 20, 10, 32],
                "pivot": [5.8, 0, 7.2],
                "rotate": [5, 150, 0],
                "shade": [0.9, 1.0],
            },
            {
                "texture": "stems",
                "from": [8.575, 0, 6.2],
                "to": [10.95, 6.0, 6.2],
                "uv": [21, 20, 26, 32],
                "pivot": [10, 0, 6.2],
                "rotate": [6, 170, 0],
                "shade": [0.9, 1.0],
            },
            {
                "texture": "stems",
                "from": [8.575, 0, 6.2],
                "to": [10.95, 5.6, 6.2],
                "uv": [21, 20, 26, 32],
                "pivot": [10, 0, 6.2],
                "rotate": [6, 260, 0],
                "shade": [0.9, 1.0],
            },
            {
                "texture": "stems",
                "from": [7.175, 0, 10.4],
                "to": [9.55, 5.2, 10.4],
                "uv": [5, 20, 10, 32],
                "pivot": [8.6, 0, 10.4],
                "rotate": [7, 290, 0],
                "shade": [0.9, 1.0],
            },
            {
                "texture": "stems",
                "from": [7.175, 0, 10.4],
                "to": [9.55, 6.0, 10.4],
                "uv": [5, 20, 10, 32],
                "pivot": [8.6, 0, 10.4],
                "rotate": [7, 380, 0],
                "shade": [0.9, 1.0],
            },
        ],
    },
}


def woven_reed(rng: random.Random) -> Grid:
    """Paint quiet plain-weave wicker with fixed vertical warps and over-under weft strips."""
    weft_noise = periodic_field(rng, ((8, 0.7), (4, 0.35)))
    course_bias = [rng.randint(-3, 3) for _ in range(SIZE // 2)]
    rows = blank_canvas()
    for y in range(SIZE):
        course = y // 2
        local_y = y % 2
        for x in range(SIZE):
            warp = x // 4
            u = x % 4
            val = weft_noise[y][x]
            weft_over = (warp + course) % 2 == 0
            if weft_over:
                # Lit horizontal strip arches across the hidden vertical stake (brightest at u=1,2).
                if u in (1, 2):
                    col = REED_HIGHLIGHT if local_y == 0 else REED_LIGHT
                else:
                    col = REED_LIGHT if local_y == 0 else REED_MID
            else:
                # Fixed vertical warp stake stands forward with soft recessed weft dips beside it.
                if u == 1:
                    col = REED_WARP_LIT
                elif u == 2:
                    col = REED_WARP_SHADE
                else:
                    col = REED_UNDER
            shade = round(val * 4.5) + course_bias[course] + rng.randint(-3, 3)
            # Soft shadow along the lower edge of over-strips gives gentle roundness without noise.
            if weft_over and local_y == 1:
                shade -= 5
            paint_pixel(rows, x, y, shift(col, shade))
    return rows


def whipped_cord(x: int, y: int, tick: RGB) -> RGB:
    """Pick one of the three colours that wind diagonally around every rim and handle."""
    return (tick, REED_HIGHLIGHT, REED_LIGHT)[(x + y) % 3]


def basket_side(rng: random.Random) -> Grid:
    """Paint over-under wicker basket walls with a coiled rim and grounded tucked foot."""
    rows = woven_reed(rng)
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.52)
    for y in range(SIZE):
        for x in range(SIZE):
            col = rows[y][x][:3]
            if y in BASKET_RIM_ROWS:
                # Continuous diagonal whipped rim wraps cleanly around the open mouth (y=6..7).
                col = whipped_cord(x, y, rim_tick)
                if y == BASKET_RIM_ROWS[1]:
                    col = blend_rgb(col, REED_UNDER, 0.18)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
            elif y == 20:
                paint_pixel(
                    rows,
                    x,
                    y,
                    shift(blend_rgb(col, REED_GROOVE, 0.20), rng.randint(-3, 3)),
                )
            elif y in BASKET_FOOT_ROWS:
                # Tucked foot band reads as a coiled bottom ring seated firmly on the grass.
                foot_col = REED_WARP_SHADE if y == 31 else REED_WARP_LIT
                if (x + y) % 4 == 0:
                    foot_col = blend_rgb(foot_col, REED_UNDER, 0.26)
                paint_pixel(rows, x, y, shift(foot_col, rng.randint(-3, 3)))
    return rows


def basket_top(rng: random.Random) -> Grid:
    """Paint the coiled basket rim around a warmly lit, concentric woven interior floor."""
    field = periodic_field(rng, ((8, 0.65), (4, 0.35)))
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.52)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Walls occupy x/y in [4..5] and [26..27]; hollow floor is [6..25].
            in_floor = 6 <= x < 26 and 6 <= y < 26
            if in_floor:
                edge_dist = min(x - 6, 25 - x, y - 6, 25 - y)
                ring = max(abs(x - 15.5), abs(y - 15.5))
                coil = int(ring) % 2
                base = (
                    REED_INNER_LIT
                    if coil == 0
                    else blend_rgb(REED_INNER_LIT, REED_WARP_SHADE, 0.28)
                )
                if (x + y) % 6 == 0:
                    base = blend_rgb(base, REED_SHADE, 0.14)
                if edge_dist <= 1:
                    t = 0.44 if edge_dist == 0 else 0.20
                    base = blend_rgb(base, REED_INNER_EDGE, t)
                elif edge_dist == 2:
                    base = blend_rgb(base, REED_INNER_EDGE, 0.08)
                shade = round(field[y][x] * 4.0) + rng.randint(-3, 3)
                paint_pixel(rows, x, y, shift(base, shade))
            else:
                col = whipped_cord(x, y, rim_tick)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def basket_handle(rng: random.Random) -> Grid:
    """Paint softly wrapped reed-cord grain for the slender arching basket handle."""
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.56)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = whipped_cord(x, y, rim_tick)
            if y in (6, 7):
                col = blend_rgb(col, REED_HIGHLIGHT, 0.16)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def reed_chest_side(rng: random.Random) -> Grid:
    """Paint over-under wicker reed-chest sides with a whipped lid edge and tuck shadow."""
    rows = woven_reed(rng)
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.52)
    for y in range(SIZE):
        for x in range(SIZE):
            col = rows[y][x][:3]
            if y in CHEST_LID_EDGE_ROWS:
                col = whipped_cord(x, y, rim_tick)
                if y == CHEST_LID_EDGE_ROWS[1]:
                    col = blend_rgb(col, REED_UNDER, 0.22)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
            elif y == CHEST_LID_SHADOW_ROW:
                paint_pixel(
                    rows,
                    x,
                    y,
                    shift(blend_rgb(col, REED_GROOVE, 0.34), rng.randint(-3, 3)),
                )
            elif y == 19:
                paint_pixel(
                    rows,
                    x,
                    y,
                    shift(blend_rgb(col, REED_GROOVE, 0.14), rng.randint(-3, 3)),
                )
            elif y == 31:
                paint_pixel(
                    rows,
                    x,
                    y,
                    shift(blend_rgb(col, REED_WARP_SHADE, 0.38), rng.randint(-3, 3)),
                )
    return rows


def reed_chest_top(rng: random.Random) -> Grid:
    """Paint a plain-weave wicker hamper lid framed by a whipped coiled rim."""
    field = periodic_field(rng, ((8, 0.65), (4, 0.35)))
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.52)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Raised crown covers x=[6..25], y=[8..23]; outer lid rim covers x=[4..27], y=[6..25].
            in_crown = 6 <= x < 26 and 8 <= y < 24
            if in_crown:
                edge_dist = min(x - 6, 25 - x, y - 8, 23 - y)
                if edge_dist == 0:
                    col = blend_rgb(REED_WARP_SHADE, REED_BINDING, 0.32)
                elif edge_dist == 1:
                    col = REED_HIGHLIGHT
                elif 14 <= x < 18 and 14 <= y < 18:
                    col = REED_BAND_DARK if y in (15, 16) else REED_BAND_LIGHT
                else:
                    course = y // 2
                    local_y = y % 2
                    warp = x // 4
                    u = x % 4
                    if (warp + course) % 2 == 0:
                        col = (
                            REED_HIGHLIGHT
                            if (u in (1, 2) and local_y == 0)
                            else (REED_LIGHT if local_y == 0 else REED_MID)
                        )
                    elif u == 1:
                        col = REED_WARP_LIT
                    elif u == 2:
                        col = REED_WARP_SHADE
                    else:
                        col = REED_UNDER
            else:
                col = whipped_cord(x, y, rim_tick)
                if x in (6, 25) or y in (8, 23):
                    col = blend_rgb(col, REED_GROOVE, 0.20)
            paint_pixel(
                rows,
                x,
                y,
                shift(col, round(field[y][x] * 4.0) + rng.randint(-3, 3)),
            )
    return rows


def basket_slot_icon(_: random.Random) -> Grid:
    """Paint the 24x24 white-plus-alpha empty basket slot silhouette (displayed 1:1)."""
    rows = [[(255, 255, 255, 0)] * BASKET_SLOT_SIZE for _ in range(BASKET_SLOT_SIZE)]
    for y, line in enumerate(BASKET_SLOT_ART):
        for x, ch in enumerate(line):
            if ch == "#":
                rows[y][x] = (255, 255, 255, OPAQUE)
            elif ch == ".":
                rows[y][x] = (255, 255, 255, 110)
    return rows


def reed_chest_clasp(rng: random.Random) -> Grid:
    """Paint a warm dark-twine cord loop and pale wooden toggle on the hamper front."""
    cord = blend_rgb(REED_BINDING, REED_GROOVE, 0.28)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = cord if (x + y) % 3 == 0 else REED_BINDING
            if y in (17, 18) and 14 <= x < 18:
                col = REED_HIGHLIGHT if y == 17 else REED_BAND_LIGHT
            elif x in (14, 17):
                col = blend_rgb(col, REED_GROOVE, 0.28)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def item3d_reed(rng: random.Random) -> Grid:
    """Paint horizontal jointed dried reed culm grain for the slender base stalk box."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
    rows = blank_canvas()
    nodes = (9, 21)
    for y in range(SIZE):
        for x in range(SIZE):
            col = blend_rgb(STALK_BUFF, STALK_WHEAT, 0.55 + 0.3 * field[y][x])
            if x in nodes:
                col = STALK_NODE
            elif x - 1 in nodes or x + 1 in nodes:
                col = STALK_PALE
            elif y % 2 == 1:
                col = blend_rgb(col, STALK_OLIVE, 0.22)
            if y == 31:
                col = blend_rgb(col, STALK_NODE, 0.35)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def item3d_reed_stalks(rng: random.Random) -> Grid:
    """Paint straight horizontal 1 px jointed reed stalks and 2 px dry leaves on a 32x32 sheet."""
    stalk_rows: tuple[tuple[int, int, RGB, RGB, tuple[int, ...]], ...] = (
        (1, 30, STALK_OLIVE, STALK_PALE, (8, 17, 25)),
        (4, 32, STALK_BUFF, STALK_WHEAT, (9, 19, 28)),
        (7, 28, STALK_OLIVE, STALK_WHEAT, (7, 16, 23)),
        (10, 27, STALK_BUFF, STALK_PALE, (10, 20)),
        (13, 28, STALK_OLIVE, STALK_WHEAT, (8, 18)),
        (16, 27, STALK_BUFF, STALK_PALE, (6, 15, 22)),
        (19, 27, STALK_OLIVE, STALK_BUFF, (9, 19)),
    )
    rows = blank_canvas()
    for y, length, root_col, tip_col, nodes in stalk_rows:
        for x in range(length):
            t = x / max(1, length - 1)
            col = blend_rgb(root_col, tip_col, t**0.9)
            if x in nodes:
                col = STALK_NODE
            elif x + 1 in nodes:
                col = blend_rgb(col, STALK_PALE, 0.45)
            elif x in (0, length - 1):
                col = REED_CUT_TIP
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))

    # Three narrow 1 px dry leaf blades tapering gently at the tips.
    for y0, length in ((22, 18), (26, 18), (29, 16)):
        for x in range(length):
            t = x / max(1, length - 1)
            base = blend_rgb(STALK_OLIVE, STALK_LEAF, t * 0.85)
            paint_pixel(rows, x, y0, shift(base, rng.randint(-4, 4)))
    return rows


def cut_blade_sheet(
    rng: random.Random,
    stubs: tuple[tuple[int, int, int, int], ...],
    *,
    base_low: int,
    base_high: int,
) -> Grid:
    """Paint greyscale biome-tinted plant stubs with soft pale cut tips along matching columns."""
    rows = blank_canvas()
    for left, right, height, bevel in stubs:
        width = right - left
        for dx in range(width):
            x = left + dx
            # Apply a crisp 1 px diagonal slant on wider stalks so cuts read hand-reaped.
            slant = 0
            if width >= 2 and bevel != 0:
                slant = dx if bevel > 0 else (width - 1 - dx)
                slant = min(slant, 1)
            tip_y = SIZE - height + slant
            for y in range(tip_y, SIZE):
                dist_tip = y - tip_y
                if dist_tip == 0:
                    # Soft pale cut rim keeps focus on the untinted cream flower-stem cuts.
                    tone = 232 + rng.randint(-5, 6)
                elif dist_tip == 1:
                    tone = 198 + rng.randint(-6, 6)
                else:
                    # Gentle vertical shading darker toward soil; highlight left rib for volume.
                    t = min(1.0, (y - tip_y) / max(1, height))
                    rib = (
                        16
                        if (width >= 2 and dx == 0)
                        else (-12 if dx == width - 1 else 0)
                    )
                    tone = (
                        round(base_high * (1.0 - t) + base_low * t)
                        + rib
                        + rng.randint(-6, 6)
                    )
                tone = max(72, min(245, tone))
                rows[y][x] = (tone, tone, tone, OPAQUE)
    return rows


def cut_stem_sheet(
    rng: random.Random,
    cols: tuple[tuple[int, int], ...],
    *,
    width: int,
    lit: RGB,
    mid: RGB,
    cut_tip: RGB,
) -> Grid:
    """Paint untinted cut flower stalks with flat pale straw-yellow tips matching stem width."""
    rows = blank_canvas()
    for center_x, height in cols:
        tip_y = SIZE - height
        for dx in range(width):
            x = center_x + dx
            for y in range(tip_y, SIZE):
                if y == tip_y:
                    # Single-row muted straw-yellow cut avoids a bulbous mushroom/flower cap.
                    col = cut_tip
                else:
                    col = lit if dx == 0 else mid
                    if y >= SIZE - 2:
                        col = blend_rgb(col, REED_GROOVE, 0.22)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def _dump_json(path: Path, data: dict[str, object]) -> None:
    """Write formatted JSON with stable key order and a trailing newline."""
    path.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(data, indent=2) + "\n"
    path.write_text(text, encoding="utf-8")


BLOCK_GENERATORS = {
    "basket_side": basket_side,
    "basket_top": basket_top,
    "basket_handle": basket_handle,
    "reed_chest_side": reed_chest_side,
    "reed_chest_top": reed_chest_top,
    "reed_chest_clasp": reed_chest_clasp,
}

ITEM3D_GENERATORS = {
    "reed": item3d_reed,
    "reed_stalks": item3d_reed_stalks,
}

PLANT_GENERATORS = {
    "reed_cut_blade": lambda rng: cut_blade_sheet(
        rng, REED_BLADE_STUBS, base_low=102, base_high=166
    ),
    "reed_cut_stem": lambda rng: cut_stem_sheet(
        rng,
        REED_STEM_COLS,
        width=1,
        lit=REED_STEM_LIT,
        mid=REED_STEM_MID,
        cut_tip=REED_CUT_TIP,
    ),
    "cattail_cut_blade": lambda rng: cut_blade_sheet(
        rng, CATTAIL_BLADE_STUBS, base_low=96, base_high=158
    ),
    "cattail_cut_stem": lambda rng: cut_stem_sheet(
        rng,
        CATTAIL_STEM_COLS,
        width=2,
        lit=CATTAIL_STEM_LIT,
        mid=CATTAIL_STEM_MID,
        cut_tip=CATTAIL_CUT_TIP,
    ),
}

GUI_GENERATORS = {
    "basket_slot": basket_slot_icon,
}


def generate_all(assets_dir: Path) -> None:
    """Write all first-day PNG textures and card model JSONs deterministically."""
    content_dir = assets_dir / "content/base"
    tex_root = content_dir / "textures"
    for target, table, prefix in (
        (tex_root / "block", BLOCK_GENERATORS, "block:"),
        (tex_root / "item3d", ITEM3D_GENERATORS, "item3d:"),
        (tex_root / "plant", PLANT_GENERATORS, "plant:"),
        # The interface itself belongs to the client, not to a content pack.
        (assets_dir / "ui", GUI_GENERATORS, "gui:"),
    ):
        target.mkdir(parents=True, exist_ok=True)
        for name, generator in table.items():
            rows = generator(random.Random(f"{prefix}{name}"))
            (target / f"{name}.png").write_bytes(encode(rows))

    icon_dir = tex_root / "item"
    icon_dir.mkdir(parents=True, exist_ok=True)
    for name in REED_ICON_SPRITES:
        icon = item_icon(name, REED_ICON_SPRITES, REED_ICON_PALETTE)
        (icon_dir / f"{name}.png").write_bytes(encode(icon))

    models_dir = content_dir / "models"
    _dump_json(
        models_dir / "reed.json",
        {
            "textures": {"stalks": "item3d/reed_stalks"},
            "cards": list(REED_ITEM_CARDS),
        },
    )
    for name, model in CUT_STUB_MODELS.items():
        _dump_json(models_dir / f"{name}.json", model)


def main() -> None:
    """Parse an optional assets directory and regenerate first-day art."""
    generate_all(Path(sys.argv[1]) if len(sys.argv) > 1 else DEFAULT_ASSETS)


if __name__ == "__main__":
    main()
