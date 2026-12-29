"""Paint inventory icons and 3D held textures for raw ore chunks across all grades."""

from __future__ import annotations

import math
import random

from blocks.ores import (
    BISMUTH_IRIDESCENCE,
    ORE_STYLES,
    OreOverlayPainter,
    quartz_vein,
)
from canvas import (
    OPAQUE,
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    color_at,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output

# Nine metal ores that drop chunks (order matches the prospecting & mining spec).
CHUNK_ORES: tuple[str, ...] = (
    "native_copper",
    "malachite",
    "cassiterite",
    "sphalerite",
    "bismuthinite",
    "silver",
    "gold",
    "hematite",
    "magnetite",
)

# Ores embedded in pale milky quartz instead of neutral grey host rock.
QUARTZ_HOST_ORES: frozenset[str] = frozenset({"cassiterite", "silver", "gold"})

# Four ore grades with escalated 3D overlay coverage suited to compact fist-sized chunks.
CHUNK_GRADES: tuple[tuple[str, float], ...] = (
    ("poor", 0.14),
    ("medium", 0.28),
    ("rich", 0.48),
    ("bountiful", 0.68),
)

# Dark crisp icon border matching canvas.item_icon so chunks belong with every other icon.
OUTLINE_RGBA: tuple[int, int, int, int] = (46, 37, 35, OPAQUE)

# Angular fist-sized broken rock silhouette on the 16x16 logical grid (neutral grey host).
# Deliberately flat-faceted and chipped along edges so it never reads as a smooth oval pebble.
ROCK_MASK_GREY: tuple[int, int, tuple[str, ...]] = (
    2,
    2,
    (
        "   HHHHHH   ",
        " HHHMMMMMHH ",
        "HHMMCMMMMMMD",
        "HMMMMMMMMMMD",
        "HMMMMMMCMMMD",
        "HMMMMCMMMMDD",
        "HMMMMMMMMDDD",
        "DMMMMMMMDDD ",
        "DMMMMMMDDDD ",
        " DMMMMMMDDD ",
        "  DDDDDDDD  ",
    ),
)

# Slightly taller crystalline-fractured quartz chunk silhouette on the 16x16 logical grid.
ROCK_MASK_QUARTZ: tuple[int, int, tuple[str, ...]] = (
    2,
    1,
    (
        "     HHH    ",
        "    HMMMH   ",
        "  HHMMMMMHH ",
        " HMMMCMMMMDD",
        "HHMMMMMMMMMD",
        "HMMMMMMCMMDD",
        "HMMCMLMMMMDD",
        "DMMMMMMMMMDD",
        " DMMMMMMDDD ",
        " DMMMMMMMDD ",
        "  DMMMMDDDD ",
        "   DDDDDDD  ",
    ),
)

# Host rock shading ramps (neutral stone grey vs warm-cool milky quartz).
GREY_HOST_COLORS: dict[str, RGB] = {
    "H": (168, 170, 174),
    "M": (126, 128, 134),
    "L": (146, 148, 152),
    "D": (84, 86, 92),
    "C": (66, 68, 74),
}

QUARTZ_HOST_COLORS: dict[str, RGB] = {
    "H": (246, 245, 238),
    "M": (222, 218, 208),
    "L": (236, 234, 224),
    "D": (176, 172, 160),
    "C": (150, 146, 134),
}

# Hand-placed ore spot coordinates in (dx, dy) relative to the mask top-left corner.
# Patches accumulate cumulatively from poor -> medium -> rich -> bountiful so grade growth
# reads clearly in place without shifting silhouettes.
# Tone keys: "r" rim, "d" dark, "m" mid, "l" light, "g" glint, "a" accent, "v" violet, "t" teal.
ORE_ICON_PATCHES: dict[str, dict[str, tuple[tuple[int, int, str], ...]]] = {
    # Chunky orange-copper lobes accented with verdigris green-teal pockets.
    "native_copper": {
        "poor": (
            (3, 2, "l"),
            (4, 2, "m"),
            (8, 4, "m"),
            (8, 5, "d"),
            (4, 8, "g"),
            (5, 8, "d"),
        ),
        "medium": (
            (2, 2, "l"),
            (3, 3, "m"),
            (4, 3, "a"),
            (7, 4, "l"),
            (9, 4, "d"),
            (9, 5, "d"),
            (7, 5, "a"),
            (3, 7, "l"),
            (4, 7, "m"),
            (5, 7, "m"),
            (6, 8, "d"),
        ),
        "rich": (
            (4, 1, "l"),
            (5, 1, "m"),
            (5, 2, "d"),
            (1, 4, "l"),
            (2, 4, "m"),
            (2, 5, "m"),
            (3, 4, "d"),
            (6, 3, "g"),
            (6, 4, "m"),
            (7, 3, "l"),
            (8, 3, "m"),
            (10, 4, "d"),
            (9, 6, "d"),
            (8, 6, "d"),
            (2, 7, "m"),
            (2, 8, "a"),
            (6, 7, "m"),
            (7, 8, "d"),
            (4, 9, "d"),
        ),
        "bountiful": (
            (6, 1, "l"),
            (7, 1, "m"),
            (7, 2, "a"),
            (8, 2, "m"),
            (9, 2, "d"),
            (9, 3, "m"),
            (10, 3, "d"),
            (4, 4, "l"),
            (5, 4, "m"),
            (5, 5, "a"),
            (6, 5, "m"),
            (7, 6, "d"),
            (3, 5, "l"),
            (3, 6, "m"),
            (4, 6, "m"),
            (5, 6, "m"),
            (1, 5, "m"),
            (1, 6, "d"),
            (3, 8, "d"),
            (3, 9, "d"),
            (5, 9, "d"),
            (6, 9, "d"),
            (7, 9, "d"),
            (8, 8, "d"),
            (9, 8, "d"),
            (10, 5, "d"),
            (7, 7, "m"),
            (8, 7, "d"),
            (1, 3, "l"),
            (2, 3, "m"),
        ),
    },
    # Diagonal botryoidal emerald-forest malachite bands (no bullseye swirl).
    "malachite": {
        "poor": (
            (3, 2, "l"),
            (4, 2, "d"),
            (7, 4, "m"),
            (8, 5, "d"),
            (4, 8, "l"),
            (5, 8, "d"),
        ),
        "medium": (
            (2, 2, "a"),
            (3, 3, "m"),
            (4, 3, "a"),
            (6, 4, "l"),
            (7, 3, "l"),
            (8, 4, "a"),
            (9, 4, "d"),
            (3, 7, "l"),
            (4, 7, "m"),
            (5, 7, "a"),
            (6, 8, "d"),
        ),
        "rich": (
            (4, 1, "l"),
            (5, 1, "m"),
            (6, 2, "a"),
            (1, 3, "l"),
            (2, 3, "m"),
            (1, 4, "m"),
            (2, 4, "a"),
            (3, 4, "d"),
            (4, 4, "l"),
            (5, 4, "m"),
            (8, 3, "l"),
            (9, 3, "m"),
            (10, 4, "d"),
            (9, 5, "a"),
            (8, 6, "d"),
            (6, 6, "l"),
            (7, 6, "m"),
            (6, 7, "a"),
            (7, 7, "d"),
            (4, 9, "d"),
        ),
        "bountiful": (
            (6, 1, "l"),
            (7, 1, "m"),
            (8, 2, "a"),
            (9, 2, "d"),
            (10, 3, "d"),
            (2, 5, "l"),
            (3, 5, "m"),
            (4, 5, "a"),
            (5, 5, "d"),
            (6, 5, "l"),
            (7, 5, "m"),
            (1, 5, "m"),
            (1, 6, "d"),
            (2, 6, "l"),
            (3, 6, "m"),
            (4, 6, "a"),
            (5, 6, "d"),
            (2, 7, "d"),
            (2, 8, "d"),
            (3, 8, "m"),
            (3, 9, "d"),
            (5, 9, "d"),
            (6, 9, "d"),
            (7, 8, "a"),
            (8, 8, "d"),
            (9, 8, "d"),
            (8, 7, "m"),
            (5, 3, "l"),
            (6, 3, "m"),
            (10, 5, "d"),
        ),
    },
    # Dark espresso-umber cassiterite crystal pockets on pale milky quartz with warm bronze glints.
    "cassiterite": {
        "poor": (
            (4, 3, "d"),
            (5, 3, "g"),
            (8, 5, "d"),
            (8, 6, "m"),
            (4, 8, "d"),
            (5, 8, "a"),
        ),
        "medium": (
            (3, 3, "d"),
            (3, 4, "m"),
            (4, 4, "a"),
            (7, 4, "d"),
            (8, 4, "g"),
            (9, 5, "d"),
            (7, 6, "d"),
            (3, 8, "d"),
            (4, 9, "d"),
            (5, 7, "m"),
            (6, 8, "d"),
        ),
        "rich": (
            (5, 1, "d"),
            (5, 2, "g"),
            (6, 2, "d"),
            (2, 3, "d"),
            (2, 4, "m"),
            (4, 5, "d"),
            (5, 5, "a"),
            (6, 4, "d"),
            (6, 5, "m"),
            (9, 4, "d"),
            (10, 5, "d"),
            (9, 6, "m"),
            (1, 6, "d"),
            (2, 6, "m"),
            (6, 7, "d"),
            (7, 7, "a"),
            (8, 7, "d"),
            (7, 8, "d"),
            (8, 8, "d"),
            (5, 9, "d"),
        ),
        "bountiful": (
            (4, 2, "d"),
            (6, 3, "m"),
            (7, 2, "d"),
            (7, 3, "g"),
            (8, 3, "m"),
            (9, 3, "d"),
            (10, 4, "d"),
            (1, 4, "d"),
            (1, 5, "m"),
            (2, 5, "g"),
            (3, 5, "d"),
            (4, 6, "d"),
            (5, 6, "m"),
            (6, 6, "a"),
            (2, 7, "d"),
            (3, 7, "m"),
            (3, 9, "d"),
            (6, 9, "d"),
            (7, 9, "d"),
            (8, 9, "d"),
            (9, 7, "d"),
            (10, 6, "d"),
            (10, 7, "d"),
            (4, 7, "g"),
            (8, 6, "m"),
            (9, 8, "d"),
            (7, 5, "d"),
            (2, 8, "d"),
        ),
    },
    # Chunky warm amber-honey sphalerite lobes on neutral grey rock.
    "sphalerite": {
        "poor": (
            (3, 2, "g"),
            (4, 2, "m"),
            (8, 4, "l"),
            (8, 5, "d"),
            (4, 8, "l"),
            (5, 8, "d"),
        ),
        "medium": (
            (2, 2, "l"),
            (3, 3, "m"),
            (4, 3, "d"),
            (7, 4, "l"),
            (9, 4, "m"),
            (9, 5, "d"),
            (7, 5, "m"),
            (3, 7, "l"),
            (4, 7, "m"),
            (5, 7, "m"),
            (6, 8, "d"),
        ),
        "rich": (
            (4, 1, "g"),
            (5, 1, "m"),
            (6, 2, "l"),
            (1, 4, "l"),
            (2, 4, "m"),
            (2, 5, "m"),
            (3, 4, "d"),
            (6, 3, "l"),
            (6, 4, "m"),
            (7, 3, "l"),
            (8, 3, "m"),
            (10, 4, "d"),
            (9, 6, "d"),
            (8, 6, "m"),
            (2, 7, "m"),
            (2, 8, "d"),
            (6, 7, "l"),
            (7, 8, "d"),
            (4, 9, "d"),
        ),
        "bountiful": (
            (6, 1, "l"),
            (7, 1, "m"),
            (7, 2, "l"),
            (8, 2, "m"),
            (9, 2, "d"),
            (9, 3, "m"),
            (10, 3, "d"),
            (4, 4, "g"),
            (5, 4, "m"),
            (5, 5, "l"),
            (6, 5, "m"),
            (7, 6, "d"),
            (3, 5, "l"),
            (3, 6, "m"),
            (4, 6, "m"),
            (5, 6, "m"),
            (1, 5, "m"),
            (1, 6, "d"),
            (3, 8, "d"),
            (3, 9, "d"),
            (5, 9, "d"),
            (6, 9, "d"),
            (7, 9, "d"),
            (8, 8, "d"),
            (9, 8, "d"),
            (10, 5, "d"),
            (7, 7, "m"),
            (8, 7, "d"),
            (1, 3, "l"),
            (2, 3, "m"),
        ),
    },
    # Grouped lead-grey acicular needles with subtle coherent violet/teal iridescence.
    "bismuthinite": {
        "poor": (
            (2, 2, "l"),
            (3, 3, "v"),
            (4, 4, "d"),
            (7, 4, "l"),
            (8, 5, "t"),
            (9, 6, "d"),
        ),
        "medium": (
            (3, 2, "l"),
            (4, 3, "m"),
            (5, 4, "d"),
            (6, 3, "l"),
            (7, 3, "t"),
            (8, 4, "m"),
            (3, 7, "l"),
            (4, 7, "v"),
            (5, 8, "m"),
            (6, 8, "d"),
        ),
        "rich": (
            (4, 1, "l"),
            (5, 2, "m"),
            (6, 2, "d"),
            (1, 4, "l"),
            (2, 4, "m"),
            (2, 5, "t"),
            (3, 5, "m"),
            (4, 5, "d"),
            (8, 2, "l"),
            (9, 3, "m"),
            (9, 4, "v"),
            (10, 4, "d"),
            (2, 7, "l"),
            (3, 8, "m"),
            (4, 8, "d"),
            (6, 6, "l"),
            (7, 6, "m"),
            (8, 6, "t"),
            (7, 7, "d"),
            (8, 7, "d"),
        ),
        "bountiful": (
            (6, 1, "l"),
            (7, 1, "m"),
            (8, 1, "d"),
            (9, 2, "d"),
            (10, 3, "d"),
            (2, 3, "l"),
            (3, 4, "m"),
            (4, 4, "v"),
            (5, 5, "m"),
            (6, 5, "t"),
            (7, 5, "d"),
            (1, 5, "m"),
            (1, 6, "d"),
            (2, 6, "l"),
            (3, 6, "m"),
            (4, 6, "d"),
            (5, 6, "l"),
            (5, 7, "v"),
            (6, 7, "m"),
            (3, 9, "d"),
            (4, 9, "d"),
            (5, 9, "d"),
            (6, 9, "d"),
            (7, 8, "d"),
            (8, 8, "d"),
            (9, 8, "d"),
            (1, 3, "m"),
            (5, 3, "l"),
            (10, 5, "d"),
        ),
    },
    # Continuous branching cool silver wire filaments (NO isolated black dots).
    "silver": {
        "poor": (
            (3, 3, "m"),
            (4, 3, "g"),
            (5, 4, "m"),
            (5, 5, "r"),
            (7, 7, "m"),
            (8, 7, "g"),
            (9, 7, "r"),
        ),
        "medium": (
            (3, 2, "m"),
            (4, 4, "g"),
            (5, 3, "g"),
            (6, 3, "m"),
            (7, 3, "g"),
            (8, 3, "r"),
            (3, 7, "m"),
            (4, 7, "g"),
            (5, 7, "m"),
            (6, 8, "r"),
            (7, 6, "m"),
        ),
        "rich": (
            (5, 1, "m"),
            (5, 2, "g"),
            (6, 2, "g"),
            (7, 2, "m"),
            (8, 4, "g"),
            (9, 4, "g"),
            (9, 5, "m"),
            (10, 5, "r"),
            (2, 4, "m"),
            (2, 5, "g"),
            (3, 5, "g"),
            (3, 6, "m"),
            (4, 6, "g"),
            (5, 6, "m"),
            (6, 6, "g"),
            (7, 8, "m"),
            (8, 8, "g"),
            (8, 9, "r"),
            (2, 6, "r"),
            (4, 8, "m"),
        ),
        "bountiful": (
            (4, 2, "m"),
            (6, 1, "m"),
            (7, 1, "g"),
            (8, 2, "g"),
            (9, 3, "g"),
            (10, 4, "m"),
            (1, 4, "m"),
            (1, 5, "g"),
            (2, 3, "g"),
            (3, 4, "g"),
            (4, 5, "g"),
            (5, 5, "m"),
            (6, 4, "g"),
            (6, 5, "g"),
            (7, 5, "m"),
            (8, 5, "g"),
            (9, 6, "g"),
            (10, 6, "m"),
            (2, 7, "m"),
            (3, 7, "g"),
            (3, 8, "g"),
            (3, 9, "r"),
            (5, 8, "g"),
            (6, 7, "g"),
            (7, 6, "m"),
            (9, 7, "m"),
            (9, 8, "r"),
            (6, 9, "r"),
        ),
    },
    # Bright sunlit gold angular pockets framed with warm amber edges on pale quartz.
    "gold": {
        "poor": (
            (4, 3, "g"),
            (4, 4, "m"),
            (5, 4, "r"),
            (8, 5, "l"),
            (8, 6, "r"),
            (4, 8, "g"),
            (5, 8, "r"),
        ),
        "medium": (
            (3, 3, "r"),
            (5, 2, "l"),
            (5, 3, "g"),
            (6, 3, "r"),
            (7, 4, "l"),
            (8, 4, "g"),
            (9, 5, "r"),
            (9, 6, "r"),
            (3, 7, "l"),
            (3, 8, "r"),
            (5, 7, "m"),
            (6, 8, "r"),
        ),
        "rich": (
            (4, 1, "l"),
            (5, 1, "g"),
            (6, 2, "m"),
            (7, 2, "r"),
            (2, 4, "l"),
            (2, 5, "g"),
            (3, 5, "m"),
            (4, 5, "r"),
            (6, 4, "l"),
            (7, 5, "g"),
            (7, 6, "m"),
            (6, 6, "r"),
            (2, 6, "l"),
            (2, 7, "m"),
            (6, 7, "g"),
            (7, 7, "m"),
            (8, 7, "r"),
            (5, 9, "r"),
            (4, 9, "m"),
            (10, 4, "r"),
        ),
        "bountiful": (
            (4, 2, "g"),
            (6, 1, "l"),
            (7, 1, "r"),
            (8, 2, "g"),
            (8, 3, "l"),
            (9, 3, "m"),
            (9, 4, "r"),
            (1, 4, "g"),
            (1, 5, "l"),
            (1, 6, "m"),
            (3, 4, "g"),
            (4, 6, "l"),
            (5, 6, "m"),
            (5, 5, "g"),
            (7, 3, "l"),
            (8, 6, "m"),
            (9, 7, "r"),
            (10, 5, "m"),
            (10, 6, "r"),
            (3, 9, "r"),
            (6, 9, "r"),
            (7, 8, "m"),
            (7, 9, "r"),
            (8, 8, "m"),
            (8, 9, "r"),
            (9, 8, "r"),
            (2, 8, "r"),
            (4, 7, "l"),
        ),
    },
    # Fractured horizontal brick-crimson hematite seams separated by dark rock bedding lines.
    "hematite": {
        "poor": (
            (3, 2, "l"),
            (4, 2, "m"),
            (5, 2, "d"),
            (6, 5, "l"),
            (7, 5, "m"),
            (8, 5, "d"),
        ),
        "medium": (
            (2, 2, "m"),
            (6, 2, "d"),
            (5, 5, "l"),
            (9, 5, "d"),
            (2, 8, "l"),
            (3, 8, "m"),
            (4, 8, "d"),
            (5, 8, "d"),
            (6, 8, "d"),
        ),
        "rich": (
            (3, 1, "l"),
            (4, 1, "m"),
            (5, 1, "d"),
            (6, 1, "d"),
            (1, 4, "l"),
            (2, 4, "m"),
            (3, 4, "m"),
            (4, 4, "d"),
            (7, 4, "l"),
            (8, 4, "m"),
            (9, 4, "d"),
            (10, 4, "d"),
            (1, 6, "d"),
            (2, 6, "l"),
            (3, 6, "m"),
            (4, 6, "d"),
            (7, 7, "l"),
            (8, 7, "m"),
            (9, 7, "d"),
        ),
        "bountiful": (
            (7, 1, "m"),
            (8, 2, "l"),
            (9, 2, "d"),
            (10, 3, "d"),
            (1, 3, "l"),
            (2, 3, "m"),
            (3, 3, "d"),
            (4, 3, "m"),
            (5, 3, "d"),
            (6, 3, "d"),
            (7, 3, "m"),
            (8, 3, "d"),
            (9, 3, "d"),
            (1, 5, "m"),
            (2, 5, "l"),
            (3, 5, "m"),
            (4, 5, "d"),
            (10, 5, "d"),
            (5, 7, "m"),
            (6, 7, "d"),
            (1, 7, "d"),
            (3, 9, "d"),
            (4, 9, "d"),
            (5, 9, "d"),
            (6, 9, "d"),
            (7, 9, "d"),
            (7, 8, "d"),
            (8, 8, "d"),
            (9, 8, "d"),
        ),
    },
    # Heavy indigo-navy magnetite nodules with bold cool steel-blue highlight facets.
    "magnetite": {
        "poor": (
            (3, 2, "g"),
            (4, 2, "l"),
            (4, 3, "d"),
            (7, 4, "l"),
            (8, 5, "d"),
            (4, 8, "g"),
            (5, 8, "d"),
        ),
        "medium": (
            (2, 2, "l"),
            (3, 3, "m"),
            (5, 2, "m"),
            (6, 4, "g"),
            (7, 5, "m"),
            (8, 4, "m"),
            (9, 5, "d"),
            (3, 7, "g"),
            (4, 7, "m"),
            (5, 7, "m"),
            (6, 8, "d"),
        ),
        "rich": (
            (4, 1, "g"),
            (5, 1, "l"),
            (6, 2, "m"),
            (1, 4, "l"),
            (2, 4, "m"),
            (2, 5, "d"),
            (3, 4, "m"),
            (6, 3, "l"),
            (7, 3, "m"),
            (8, 3, "l"),
            (9, 3, "m"),
            (10, 4, "d"),
            (9, 6, "d"),
            (8, 6, "m"),
            (2, 7, "l"),
            (2, 8, "d"),
            (6, 7, "l"),
            (7, 8, "d"),
            (4, 9, "d"),
        ),
        "bountiful": (
            (6, 1, "l"),
            (7, 1, "m"),
            (7, 2, "d"),
            (8, 2, "l"),
            (9, 2, "d"),
            (10, 3, "d"),
            (4, 4, "g"),
            (5, 4, "l"),
            (5, 5, "m"),
            (6, 5, "d"),
            (7, 6, "d"),
            (3, 5, "l"),
            (3, 6, "m"),
            (4, 6, "m"),
            (5, 6, "d"),
            (1, 5, "m"),
            (1, 6, "d"),
            (3, 8, "d"),
            (3, 9, "d"),
            (5, 9, "d"),
            (6, 9, "d"),
            (7, 9, "d"),
            (8, 8, "d"),
            (9, 8, "d"),
            (10, 5, "d"),
            (7, 7, "m"),
            (8, 7, "d"),
            (1, 3, "g"),
            (2, 3, "l"),
            (9, 4, "m"),
        ),
    },
}


def ore_tone_map(ore: str) -> dict[str, RGB]:
    """Return the icon color lookup table for one ore, derived from ores.py."""
    st = ORE_STYLES[ore]
    tones: dict[str, RGB] = {
        "r": st.rim,
        "d": st.dark,
        "m": st.mid,
        "l": st.light,
        "g": st.glint,
        "a": st.accent or st.dark,
    }
    if ore == "bismuthinite":
        tones["v"] = BISMUTH_IRIDESCENCE[0]
        tones["t"] = BISMUTH_IRIDESCENCE[1]
    return tones


def chunk_icon(ore: str, grade: str) -> Grid:
    """Paint a 32x32 ore-chunk icon (16x16 logical grid) with angular rock rim and ore growth."""
    is_quartz = ore in QUARTZ_HOST_ORES
    ox, oy, mask = ROCK_MASK_QUARTZ if is_quartz else ROCK_MASK_GREY
    host_colors = QUARTZ_HOST_COLORS if is_quartz else GREY_HOST_COLORS
    tones = ore_tone_map(ore)

    pixels: dict[tuple[int, int], RGB] = {}
    for dy, row in enumerate(mask):
        for dx, key in enumerate(row):
            if key != " ":
                pixels[ox + dx, oy + dy] = host_colors[key]

    # Accumulate ore patches through the requested grade so higher grades grow in place.
    grade_order = [name for name, _ in CHUNK_GRADES]
    limit = grade_order.index(grade)
    for idx in range(limit + 1):
        for dx, dy, tone_key in ORE_ICON_PATCHES[ore][grade_order[idx]]:
            px, py = ox + dx, oy + dy
            if (px, py) in pixels:
                pixels[px, py] = tones[tone_key]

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


def chunk_host_rock(ore: str, rng: random.Random) -> Grid:
    """Paint the 32x32 seamless rock base for a 3D handheld ore chunk."""
    if ore in QUARTZ_HOST_ORES:
        return quartz_vein(rng, crystal=False)
    field = periodic_field(rng, ((8, 0.75), (4, 0.55), (2, 0.25)))
    rows = blank_canvas()
    dark: RGB = (88, 90, 96)
    mid: RGB = (128, 130, 136)
    light: RGB = (162, 164, 168)
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            if val > 0.18:
                col = blend_rgb(mid, light, min(1.0, (val - 0.1) * 1.35))
            elif val < -0.18:
                col = blend_rgb(mid, dark, min(1.0, (-val - 0.1) * 1.35))
            else:
                col = mid
            # Subtle angular fracture bevel so faces read like broken rock.
            fracture = math.sin((x * 0.45 + y * 0.3) + val * 2.2)
            if abs(fracture) > 0.94:
                col = blend_rgb(col, (68, 70, 76), 0.45)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def _overlay_density(overlay: Grid, x0: int, y0: int, x1: int, y1: int) -> float:
    """Measure opaque fraction inside a sub-rectangle of an ore overlay."""
    region = overlay[y0:y1, x0:x1, 3]
    return float((region > 0).mean())


def _best_shift(overlay: Grid, target: float) -> tuple[int, int]:
    """Find a toroidal roll offset so the chunk's visible UV core matches target ore cover."""
    best_off = (0, 0)
    best_err = 999.0
    # Box models sample X/Z in [8..24] and lower side Y in [16..32].
    for dy in range(0, SIZE, 4):
        for dx in range(0, SIZE, 4):
            rolled = _roll_overlay(overlay, dx, dy)
            side_cov = _overlay_density(rolled, 6, 14, 26, 32)
            top_cov = _overlay_density(rolled, 6, 6, 26, 26)
            err = abs(side_cov - target) * 1.2 + abs(top_cov - target)
            if err < best_err:
                best_err = err
                best_off = (dx, dy)
    return best_off


def _roll_overlay(overlay: Grid, dx: int, dy: int) -> Grid:
    """Toroidally shift an overlay grid by (dx, dy) pixels."""
    shifted = overlay
    if dy:
        shifted = shifted.take([(y - dy) % SIZE for y in range(SIZE)], axis=0)
    if dx:
        shifted = shifted.take([(x - dx) % SIZE for x in range(SIZE)], axis=1)
    return shifted


def chunk_tex(ore: str, grade: str, cover: float, rng: random.Random) -> Grid:
    """Composite a balanced ore overlay from ores.py onto its host rock for 3D chunk models."""
    host = chunk_host_rock(ore, rng)
    overlay = OreOverlayPainter(ore, grade, cover).paint(crystal=False)
    dx, dy = _best_shift(overlay, cover)
    overlay = _roll_overlay(overlay, dx, dy)

    # Soften silver's dark seating rim slightly on 3D quartz so filaments shine cleanly.
    rim_alpha_scale = 0.62 if ore == "silver" else 1.0
    out = host.copy()
    for y in range(SIZE):
        for x in range(SIZE):
            alpha = int(overlay[y, x, 3])
            if alpha == 0:
                continue
            t = (alpha / 255.0) * (rim_alpha_scale if alpha < 255 else 1.0)
            blended = blend_rgb(
                color_at(host, x, y),
                color_at(overlay, x, y),
                t,
            )
            out[y, x] = (*blended, OPAQUE)
    return out


def build(out: Output) -> None:
    """Collect all 36 ore-chunk inventory icons and 36 3D held chunk textures."""
    painters = {}
    for ore in CHUNK_ORES:
        for grade, cover in CHUNK_GRADES:
            name = f"chunk_{ore}_{grade}"
            out.picture(f"item/{name}", chunk_icon(ore, grade))
            painters[name] = lambda rng, o=ore, g=grade, c=cover: chunk_tex(
                o, g, c, rng
            )
    out.paint(f"{TEXTURES}/item3d", "chunks", painters)
