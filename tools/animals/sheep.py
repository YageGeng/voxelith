"""Primitive Soay/mouflon fleece sheep: bulky inflated wool, slim dark face, curled ram horns."""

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
    mirrored,
    move,
    swing,
    turn,
)
from common import Output

# Primitive Soay/mouflon: dark brown face/legs, shaggy cream-to-brown fleece coat.
ADULT = CoatPalette(
    dorsal=(120, 96, 72),
    mid=(112, 86, 62),
    flank=(172, 152, 122),
    belly=(198, 182, 154),
    dark=(66, 50, 38),
    accent=(84, 64, 48),
    muzzle=(96, 74, 56),
    nose=(46, 36, 30),
    inner_ear=(146, 108, 96),
    hoof=(36, 30, 26),
    tail_light=(216, 204, 178),
)

# Lamb: lighter smooth wool-less coat with pale cream-buff flanks.
YOUNG = CoatPalette(
    dorsal=(186, 168, 138),
    mid=(206, 192, 166),
    flank=(218, 206, 184),
    belly=(232, 224, 206),
    dark=(122, 102, 80),
    accent=(146, 124, 98),
    muzzle=(156, 136, 112),
    nose=(74, 58, 48),
    inner_ear=(188, 148, 136),
    hoof=(58, 48, 42),
    tail_light=(234, 226, 208),
)

FRONT_LEG = Leg(
    "body",
    (-2.1, -2.3, -3.5),
    Box((-1, -3.7, -1), (2, 4, 2), "leg_upper", -0.12),
    (-3.6, 0),
    Box((-0.5, -4, -0.5), (1, 4, 1), "leg_lower", 0.1),
)
BACK_LEG = replace(FRONT_LEG, hip=(-2.1, -2.3, 3.6))
# 0.85 blocks wide and 1.1 high
PARTS = [
    Part("body", (0, 10, 0.5), [Box((-3, -2.5, -5), (6, 5, 10), "body")]),
    # The inflated wool, which lambs do not have yet, and a ruff at the shoulders
    Part(
        "fleece",
        (0, 0, 0),
        [
            Box((-3, -2.5, -5), (6, 5, 10), "fleece", 1.05),
            Box((-2.5, -1.6, -5), (5, 4, 3), "fleece", 0.62),
        ],
        "body",
        only="adult",
    ),
    Part(
        "tail",
        (0, 1.2, 4.9),
        [Box((-1, -3.2, -0.4), (2, 3, 1), "tail", 0.1)],
        "body",
        (-20, 0, 0),
    ),
    Part(
        "udder",
        (0, -3.1, 2.5),
        [Box((-1.2, -1, -1.2), (2, 1, 2), "udder", 0.08)],
        "body",
        only="female",
    ),
    Part(
        "neck",
        (0, 1.2, -4.4),
        [Box((-1.5, -1.8, -1.7), (3, 6, 3), "neck")],
        "body",
        (-28, 0, 0),
    ),
    Part(
        "head",
        (0, 3.8, -0.4),
        [Box((-1.5, -1.5, -3.2), (3, 3, 4), "head", 0.18)],
        "neck",
        (28, 0, 0),
    ),
    Part(
        "muzzle",
        (0, -0.4, -3.1),
        [Box((-1, -0.9, -2), (2, 2, 2), "muzzle", -0.05)],
        "head",
    ),
    *both_sides(
        Part(
            "ear_l",
            (-1.6, 0.7, -0.4),
            [Box((-0.5, -2.8, -0.8), (1, 3, 2), "ear")],
            "head",
            (8, 0, -54),
        )
    ),
    *both_sides(
        Part(
            # Curled back, down behind the ear, and forward
            "horn_l",
            (-1.5, 1.2, -0.2),
            [
                Box((-1.6, -0.5, -0.5), (2, 2, 3), "horn_sheep", 0.05),
                Box((-2.4, -2.8, 1.3), (2, 3, 2), "horn_sheep"),
                Box((-2.6, -3, -1), (1, 2, 3), "horn_sheep", 0.05),
            ],
            "head",
            (14, 0, 6),
            only="male",
        )
    ),
    *four_legs(FRONT_LEG, BACK_LEG),
]
CLIPS = {
    "idle": clip(
        {
            "body": move(0, (0.5, 0.15), 0),
            "head": turn(0, (0.35, (4, 9, 0)), (0.7, (2, -7, 0)), 0),
            "ear_l": turn(0, (0.4, (0, 0, -8)), (0.55, 0), 0),
            "ear_r": turn(0, (0.65, (0, 0, 8)), (0.8, 0), 0),
            "tail": turn(0, (0.25, (0, 0, 8)), (0.5, (0, 0, -8)), (0.75, 0), 0),
        },
        seconds=3.6,
    ),
    "walk": walk(1.4, step=(-20, 22), knees=(-6, -22, -4), sink=(-0.28, 0.05), nod=3),
    "run": clip(
        {
            "body": bound(0.42, 2, 8, -8),
            **gallop((-44, 38), (-38, 42), (42, -38), (38, -42)),
            "neck": swing(-16, -24),
        },
        stride=2.4,
    ),
    "graze": graze(2.6, crouch=0.35, lean=6, neck=(-64, -70), head=(16, 8, 10), look=8),
    "alert": clip(
        {
            "neck": turn(18, 18),
            "head": swing(-10, (-10, 10, 0)),
            **mirrored("ear", turn((0, 0, -14), (0, 0, -14))),
        },
        seconds=2.2,
    ),
    "attack": head_butt(
        0.55,
        crouch=(0, 0.35, 1),
        lunge=(0, 0.65, -3.2),
        body=(6, -12),
        neck=(10, -46),
        head=(-10, -26),
    ),
    "dead": fall(0.6, 0.6, 5.84, neck=-24, leg_fl=-18, leg_bl=20),
    "held": lie(3.2, body=(-5, -4.85), neck=(8, 5), head=((-6, 8, 0), (-8, -6, 0))),
}


def build(out: Output) -> None:
    """Collect the sheep."""
    species = Species(
        "sheep", 128, 0.62, PARTS, CLIPS, ADULT, YOUNG, LivestockCoatPainter
    )
    out.animal(*species.animal())
