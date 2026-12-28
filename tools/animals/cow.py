"""Primitive aurochs-like red-brown cow: heavy shoulders, pale muzzle ring, dark bull crest."""

from __future__ import annotations

from dataclasses import replace

from animals.coats import CoatPalette
from animals.livestock import LivestockCoatPainter, graze, head_butt, lie, walk
from animals.rig import (
    Box,
    Leg,
    Part,
    Species,
    both_sides,
    bound,
    clip,
    fall,
    four_legs,
    gallop,
    move,
    swing,
    turn,
)
from common import Output

# Primitive aurochs-inspired red-brown coat with pale muzzle ring.
ADULT = CoatPalette(
    dorsal=(96, 54, 34),
    mid=(134, 78, 48),
    flank=(156, 98, 62),
    belly=(176, 134, 98),
    dark=(56, 36, 26),
    accent=(82, 50, 34),
    muzzle=(68, 46, 34),
    nose=(38, 30, 26),
    inner_ear=(164, 114, 98),
    hoof=(34, 28, 24),
    tail_light=(214, 200, 174),
)

# Calf: lighter warm tan coat, no horns, no udder, no bull crest.
YOUNG = CoatPalette(
    dorsal=(160, 116, 76),
    mid=(188, 146, 102),
    flank=(206, 168, 126),
    belly=(224, 202, 168),
    dark=(104, 74, 48),
    accent=(140, 104, 70),
    muzzle=(132, 100, 74),
    nose=(56, 44, 36),
    inner_ear=(188, 142, 124),
    hoof=(54, 44, 36),
    tail_light=(226, 214, 192),
)

FRONT_LEG = Leg(
    "shoulder",
    (-3.4, -4.8, -4.2),
    Box((-1.5, -5.5, -1.5), (3, 6, 3), "leg_upper"),
    (-5.5, 0),
    Box((-1, -5.5, -1), (2, 6, 2), "leg_lower"),
)
BACK_LEG = replace(FRONT_LEG, parent="body", hip=(-3.4, -4, 5.2))
# 1.2 blocks wide, 1.5 high and about 2 long
PARTS = [
    Part("body", (0, 15, 2), [Box((-5, -4.5, -5), (10, 9, 13), "body")]),
    Part(
        "shoulder",
        (0, 0.8, -5),
        [Box((-5.5, -5.2, -7), (11, 10, 8), "shoulder")],
        "body",
    ),
    # The dark crest over the shoulders of a bull
    Part(
        "bull_hump",
        (0, 2.2, -3.5),
        [Box((-4.2, 0, -2.5), (8, 4, 8), "bull_neck", 0.2)],
        "shoulder",
        only="male",
    ),
    Part(
        "tail",
        (0, 3, 7.9),
        [Box((-0.6, -8.8, -0.5), (1, 9, 1), "tail", 0.05)],
        "body",
        (-10, 0, 0),
    ),
    Part(
        "tail_tuft",
        (0, -8.8, 0),
        [Box((-1, -3.4, -0.9), (2, 4, 2), "tail_tuft")],
        "tail",
    ),
    Part(
        "udder",
        (0, -4.5, 4.4),
        [Box((-2, -1.5, -2), (4, 2, 4), "udder", -0.1)],
        "body",
        only="female",
    ),
    Part(
        "neck",
        (0, 0.8, -6.4),
        [Box((-2.5, -2.5, -4.8), (5, 6, 7), "neck")],
        "shoulder",
        (14, 0, 0),
    ),
    # A sheath that follows the neck of the bull
    Part(
        "bull_neck",
        (0, 0, 0),
        [Box((-2.5, -2.5, -4.8), (5, 6, 7), "bull_neck", 0.52)],
        "neck",
        only="male",
    ),
    Part(
        "head",
        (0, 2.6, -4.2),
        [Box((-3, -2.8, -5.2), (6, 6, 6), "head")],
        "neck",
        (-14, 0, 0),
    ),
    Part(
        "muzzle",
        (0, -1.2, -5.1),
        [Box((-2, -1.5, -3), (4, 3, 3), "muzzle_cow", 0.05)],
        "head",
    ),
    *both_sides(
        Part(
            "ear_l",
            (-3, 1.4, -1.6),
            [Box((-3, -0.6, -0.8), (3, 2, 2), "ear", -0.1)],
            "head",
            (0, 10, 12),
        )
    ),
    *both_sides(
        Part(
            # Outward, then forward
            "horn_l",
            (-2.6, 2.3, -1.6),
            [
                Box((-3, -0.5, -0.5), (3, 1, 1), "horn_cow", 0.12),
                Box((-3.2, 0.2, -4.3), (1, 1, 4), "horn_cow", 0.12),
            ],
            "head",
            (18, -8, 12),
            only="adult",
        )
    ),
    *four_legs(FRONT_LEG, BACK_LEG),
]
CLIPS = {
    "idle": clip(
        {
            "body": move(0, (0.5, 0.18), 0),
            "head": turn(0, (0.35, (3, 8, 0)), (0.7, (2, -6, 0)), 0),
            "tail": turn(
                0, (0.25, (0, 0, 12)), (0.5, (0, 0, -10)), (0.75, (0, 0, 6)), 0
            ),
            "tail_tuft": turn(
                0, (0.25, (0, 0, 14)), (0.5, (0, 0, -12)), (0.75, (0, 0, 8)), 0
            ),
        },
        seconds=4.2,
    ),
    "walk": walk(2.1, step=(-18, 18), knees=(-4, -18, -2), sink=(-0.22, 0.1), nod=2),
    "run": clip(
        {
            "body": bound(0.45, 1.8, 6, -6),
            **gallop((-34, 32), (-28, 36), (36, -28), (32, -34)),
            "tail": swing(-36, -46),
        },
        stride=3.2,
    ),
    "graze": graze(3, crouch=0.65, lean=5, neck=(-54, -58), head=(18, 12, 14), look=8),
    "alert": clip(
        {
            "neck": turn(14, 14),
            "head": swing(-8, (-8, 8, 0)),
            "tail": turn(-20, -20),
        },
        seconds=2.6,
    ),
    "attack": head_butt(
        0.65,
        crouch=(0, 0.3, 1.4),
        lunge=(0, 1.45, -3.8),
        body=(5, -10),
        neck=(8, -38),
        head=(-12, -22),
    ),
    "dead": fall(0.7, 0.65, 8.82, neck=-20, leg_fl=-16, leg_bl=18),
    "held": lie(3.6, body=(-5.85, -5.7), neck=(4, 2), head=((-4, 6, 0), (-6, -6, 0))),
}


def build(out: Output) -> None:
    """Collect the cow."""
    species = Species("cow", 128, 0.6, PARTS, CLIPS, ADULT, YOUNG, LivestockCoatPainter)
    out.animal(*species.animal())
