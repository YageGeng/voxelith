"""Lay out the figure of the traveler: a skeleton of sixteen joints and the sheet around it.

One unit is 0.045 of a block, and the figure stands 40 of them tall (1.80 blocks). Proportions
follow Vintage Story's Seraph: head ~17.5% of height, torso ~35% (chest slightly wider than
the head), legs ~45% with flush straight boots, and slim arms reaching mid-thigh.
"""

from __future__ import annotations

import json
from typing import Any

from animals.rig import Box, Part, both_sides, pack_boxes
from common import PACK, Output, tidy

# Blocks for each unit (40 * 0.045 = 1.80 blocks), and pixels on the sheet for each unit.
UNIT = 0.045
TEXELS = 2
# The side of the square sheet in units.
SHEET = 128

# Tiny inset on tucked segments avoids coplanar z-fighting without creating a visible step.
TUCKED = -0.02
# Whatever follows such a segment closes the tiny gap below it.
CLOSED = 0.03
SKIN, CLOTHES = "skin", "clothes"


# How far clothes stand off the skin. The hair is thicker, and sleeves lie over the shoulder of the
# coat, because two faces in one plane would flicker.
CLOTH, HAIR, SLEEVE = 0.25, 0.5, 0.32


def layers(
    at: Any, size: tuple[int, int, int], inflate: float = 0.0, cover: float = CLOTH
) -> list[Box]:
    """Wrap a box of skin into a box of clothes of the same layout."""
    return [Box(at, size, SKIN, inflate), Box(at, size, CLOTHES, inflate + cover)]


# Solid pieces on top of both layers, named by their style. Garments never cover them.
# A little air keeps their faces out of the planes of the layer below.
AIR = -0.08
HAIR_PIECES = [
    Box((-1, 6.7, 1.2), (2, 3, 2), "bun", AIR),
    Box((-1, -3, 3.9), (2, 8, 1), "braid", AIR),
    Box((-0.5, 4, -4.8), (4, 3, 1), "fringe", AIR),
    Box((3.4, -1, -4.6), (1, 7, 1), "lock_r", AIR),
    Box((-4.4, 0, -4.6), (1, 6, 1), "lock_l", AIR),
]
GEAR = [
    Box((0.6, 1.2, -3.2), (3, 3, 1), "pouch", AIR),
    Box((-3, 2.4, 2.1), (6, 2, 2), "roll", AIR),
]


# Trunk from hips (y=18..25, visible 18..24) up through chest (24..32), neck (32..33) to head (33..40).
TRUNK = [
    Part("hips", (0, 18, 0), [*layers((-4, 0, -2), (8, 7, 4), TUCKED), *GEAR]),
    Part("chest", (0, 6, 0), layers((-4, 0, -2), (8, 8, 4)), "hips"),
    Part("neck", (0, 8, 0), layers((-2, -1, -2), (4, 3, 4), TUCKED), "chest"),
    Part(
        "head",
        (0, 1, 0),
        [*layers((-3.5, 0, -3.5), (7, 7, 7), cover=HAIR), *HAIR_PIECES],
        "neck",
    ),
]
# Arms hang from y=31 down to y=14 (exact mid-thigh between hip y=18 and knee y=10).
# Legs span y=0..18 with flush 4x2x4 boots (no protruding toe box).
LIMBS = both_sides(
    Part(
        "upper_arm_l",
        (-5.5, 7, 0),
        layers((-1.5, -7, -2), (3, 8, 4), cover=SLEEVE),
        "chest",
    ),
    Part(
        "forearm_l",
        (0, -7, 0),
        layers((-1.5, -7, -2), (3, 8, 4), TUCKED),
        "upper_arm_l",
    ),
    Part("hand_l", (0, -7, 0), layers((-1.5, -3, -2), (3, 3, 4), CLOSED), "forearm_l"),
    Part("thigh_l", (-2, 0, 0), layers((-2, -8, -2), (4, 8, 4), CLOSED), "hips"),
    Part("shin_l", (0, -8, 0), layers((-2, -8, -2), (4, 9, 4), TUCKED), "thigh_l"),
    Part("foot_l", (0, -8, 0), layers((-2, -2, -2), (4, 2, 4), CLOSED), "shin_l"),
)
PARTS = [*TRUNK, *LIMBS]
BOXES = [box for part in PARTS for box in part.boxes]
CORNERS = pack_boxes([box.size for box in BOXES], SHEET)

# Every box by its part and style, with its size and its corner on the sheet. Both layers of a part
# are found by the name of the part, and the solid pieces by their own.
PLACES = {
    (part.name if box.style in (SKIN, CLOTHES) else box.style, box.style == CLOTHES): (
        box.size,
        tuple(corner),
    )
    for (part, box), corner in zip(
        ((part, box) for part in PARTS for box in part.boxes), CORNERS, strict=True
    )
}


def model() -> dict[str, Any]:
    """Describe the skeleton for the game."""
    corners = iter(CORNERS)
    parts = [
        {
            "name": part.name,
            **({"parent": part.parent} if part.parent else {}),
            "pivot": part.pivot,
            "boxes": [
                {
                    "from": box.at,
                    "size": box.size,
                    "inflate": box.inflate,
                    "uv": next(corners),
                }
                for box in part.boxes
            ],
        }
        for part in PARTS
    ]
    return tidy({"unit": UNIT, "sheet": SHEET, "parts": parts})


def build(out: Output) -> None:
    """Collect the skeleton of the player."""
    text = json.dumps(model(), indent=2) + "\n"
    out.add(f"{PACK}/models/traveler.json", text.encode())
