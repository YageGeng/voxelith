"""Lean primitive goat: grey-brown coat, dark dorsal stripe, pale belly, beard, upright tail."""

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
    swing,
    turn,
)
from common import Output

# Primitive grey-brown wild goat with dark charcoal spine stripe and pale cream belly.
ADULT = CoatPalette(
    dorsal=(106, 94, 78),
    mid=(138, 124, 102),
    flank=(168, 154, 130),
    belly=(218, 210, 192),
    dark=(56, 48, 42),
    accent=(84, 72, 60),
    muzzle=(156, 144, 126),
    nose=(42, 36, 32),
    eye=(36, 30, 22),
    eye_glint=(236, 224, 186),
    inner_ear=(164, 128, 118),
    hoof=(36, 32, 28),
    tail_light=(214, 204, 184),
)

YOUNG = CoatPalette(
    dorsal=(138, 124, 104),
    mid=(168, 154, 130),
    flank=(192, 178, 154),
    belly=(226, 220, 204),
    dark=(84, 72, 58),
    accent=(116, 102, 86),
    muzzle=(182, 168, 148),
    nose=(58, 48, 42),
    inner_ear=(180, 144, 134),
    hoof=(52, 46, 40),
    tail_light=(224, 216, 198),
)

FRONT_LEG = Leg(
    "body",
    (-1.8, -1.72, -3.4),
    Box((-0.6, -4, -0.6), (1, 4, 1), "leg_upper", 0.22),
    (-4, 0),
    Box((-0.5, -4, -0.5), (1, 4, 1), "leg_lower", 0.08),
)
BACK_LEG = replace(FRONT_LEG, hip=(-1.8, -1.72, 3.4))
# 0.75 blocks wide and 1.1 high
PARTS = [
    Part("body", (0, 9.8, 0.3), [Box((-2.5, -2.4, -4.8), (5, 5, 10), "stripe_body")]),
    Part(
        "tail",
        (0, 2.1, 4.9),
        [Box((-0.6, 0, -0.5), (1, 3, 1), "tail", 0.1)],
        "body",
        (24, 0, 0),
    ),
    Part(
        "udder",
        (0, -2.5, 2.2),
        [Box((-1, -1, -1), (2, 1, 2), "udder", 0.05)],
        "body",
        only="female",
    ),
    Part(
        "neck",
        (0, 1.4, -3.9),
        [Box((-1.4, -1.8, -1.6), (3, 7, 3), "neck", -0.1)],
        "body",
        (-20, 0, 0),
    ),
    Part(
        "head",
        (0, 5.1, -0.3),
        [Box((-1.5, -1.5, -3.2), (3, 3, 4), "head", 0.1)],
        "neck",
        (20, 0, 0),
    ),
    Part(
        "muzzle",
        (0, -0.5, -3.1),
        [Box((-1, -0.8, -2.2), (2, 2, 2), "muzzle", -0.05)],
        "head",
    ),
    Part(
        "beard",
        (0, -1.2, -3.4),
        [Box((-0.5, -2.4, -0.5), (1, 3, 1), "beard", 0.06)],
        "head",
        (-6, 0, 0),
        only="adult",
    ),
    *both_sides(
        Part(
            "ear_l",
            (-1.5, 0.7, -0.5),
            [Box((-2.4, -0.4, -0.6), (3, 1, 1), "ear")],
            "head",
            (6, -10, 16),
        )
    ),
    Part(
        "horns_female",
        (0, 1.5, -0.4),
        [
            Box((-1.2, 0, -0.5), (1, 3, 1), "horn_goat"),
            Box((0.2, 0, -0.5), (1, 3, 1), "horn_goat"),
        ],
        "head",
        (36, 0, 0),
        only="female",
    ),
    *both_sides(
        Part(
            # Long scimitars, swept back
            "horn_male_l",
            (-0.9, 1.4, -0.2),
            [
                Box((-0.5, 0, -0.6), (1, 4, 2), "horn_goat", 0.05),
                Box((-0.7, 3.2, 0.8), (1, 5, 1), "horn_goat"),
            ],
            "head",
            (42, 0, 8),
            only="male",
        )
    ),
    *four_legs(FRONT_LEG, BACK_LEG),
]
CLIPS = {
    "idle": clip(
        {
            "head": turn(0, (0.3, (4, 12, 0)), (0.65, (0, -10, 0)), 0),
            "neck": swing(0, -4),
            "tail": turn(0, (0.2, (0, 0, 14)), (0.38, (0, 0, -14)), (0.55, 0), 0),
        },
        seconds=3.2,
    ),
    "walk": walk(1.5, step=(-24, 24), knees=(-6, -26, -4), sink=(-0.32, 0.05), nod=4),
    "run": clip(
        {
            "body": bound(0.42, 2.6, 10, -10),
            **gallop((-48, 42), (-42, 46), (46, -42), (42, -46)),
            "neck": swing(-18, -26),
        },
        stride=2.6,
    ),
    "graze": graze(2.4, crouch=0.45, lean=7, neck=(-68, -74), head=(14, 6, 8), look=10),
    "alert": clip(
        {
            "neck": turn(20, 20),
            "head": swing(-8, (-8, 12, 0)),
            "tail": turn(-14, -14),
        },
        seconds=2,
    ),
    "attack": head_butt(
        0.55,
        crouch=(0, 0.3, 1),
        lunge=(0, 0.72, -3.4),
        body=(8, -14),
        neck=(12, -48),
        head=(-8, -28),
    ),
    "dead": fall(0.6, 0.6, 5.8, neck=-26, leg_fl=-20, leg_bl=22),
    "held": lie(3, body=(-5.24, -5.1), neck=(6, 4), head=((-6, 10, 0), (-8, -8, 0))),
}


def build(out: Output) -> None:
    """Collect the goat."""
    species = Species(
        "goat", 128, 0.58, PARTS, CLIPS, ADULT, YOUNG, LivestockCoatPainter
    )
    out.animal(*species.animal())
