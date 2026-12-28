"""Heritage wild-leaning pig: arched shoulder, rooting snout, tusks (male), striped piglet."""

from __future__ import annotations

from dataclasses import replace

from animals.coats import CoatPalette
from animals.rig import (
    Box,
    Leg,
    Part,
    Species,
    both_sides,
    bounce,
    clip,
    fall,
    four_legs,
    gallop,
    mirrored,
    move,
    swing,
    trot,
    turn,
)
from common import Output

ADULT = CoatPalette(
    dorsal=(112, 86, 68),
    mid=(146, 114, 92),
    flank=(172, 138, 114),
    belly=(196, 162, 140),
    dark=(74, 56, 44),
    accent=(138, 108, 86),
    muzzle=(186, 138, 126),
    nose=(138, 92, 86),
    inner_ear=(180, 128, 118),
    hoof=(46, 38, 34),
    tail_light=(138, 106, 84),
)

YOUNG = CoatPalette(
    dorsal=(138, 104, 72),
    mid=(176, 142, 102),
    flank=(196, 166, 128),
    belly=(216, 194, 162),
    dark=(72, 50, 34),
    accent=(154, 120, 84),
    muzzle=(194, 150, 134),
    nose=(150, 104, 94),
    stripes=(76, 54, 36),
    hoof=(54, 44, 38),
)

FRONT_LEG = Leg(
    "shoulder",
    (-2.35, -1.8, -1),
    Box((-1, -2.8, -1), (2, 3, 2), "leg_upper", 0.06),
    (-2.8, 0),
    Box((-0.8, -4, -0.8), (2, 4, 2), "leg_lower", -0.05),
)
BACK_LEG = replace(FRONT_LEG, parent="body", hip=(-2.65, -0.8, 3.8))
# About 0.8 blocks wide and high
PARTS = [
    Part("body", (0, 7.6, 0.5), [Box((-3.5, -2.8, -4.5), (7, 6, 10), "body")]),
    Part(
        "shoulder", (0, 1, -4.2), [Box((-3.2, -3.4, -2.8), (6, 6, 4), "body")], "body"
    ),
    Part(
        "tail",
        (0, 1.4, 5.4),
        [Box((-0.5, -0.6, 0), (1, 1, 3), "tail")],
        "body",
        (36, 0, 0),
    ),
    Part(
        "head",
        (0, 0, -2.6),
        [Box((-2.5, -2.2, -4), (5, 5, 4), "head")],
        "shoulder",
        (-12, 0, 0),
    ),
    Part("snout", (0, -1, -4), [Box((-1.5, -1, -2.4), (3, 2, 3), "snout_pig")], "head"),
    Part(
        "tusks",
        (0, -1, -3.4),
        [
            Box((-1.8, -0.2, -1.4), (1, 2, 1), "tusk"),
            Box((0.8, -0.2, -1.4), (1, 2, 1), "tusk"),
        ],
        "head",
        (-38, 0, 0),
        only="male",
    ),
    *both_sides(
        Part(
            "ear_l",
            (-2.2, 2.2, -1.4),
            [Box((-1, 0, -1), (1, 3, 2), "ear")],
            "head",
            (-24, 0, 26),
        )
    ),
    *four_legs(FRONT_LEG, BACK_LEG),
]
CLIPS = {
    "idle": clip(
        {
            "head": turn(0, (0.45, -6), (0.75, (4, 8, 0)), 0),
            "tail": turn(
                0, (0.25, (0, 22, 0)), (0.5, (0, -22, 0)), (0.75, (0, 12, 0)), 0
            ),
            "ear_l": swing(0, -8),
        },
        seconds=3.2,
    ),
    "walk": clip(
        {
            **trot(-24, 24),
            "body": bounce(0, 0.35),
            "head": swing(-4, 4),
        },
        stride=1.2,
    ),
    "run": clip(
        {
            "body": swing(8, -10) | move(0.4, (0.45, 2), 0.4),
            **gallop((-42, 38), (-36, 42), (42, -38), (36, -42)),
            "tail": swing(28, 12),
        },
        stride=2.2,
    ),
    "graze": clip(
        {
            "head": turn(-36, (0.3, (-44, 12, 0)), (0.65, (-42, -12, 0)), -36),
            "body": move(0.7, 0.7) | swing(-6, -8),
        },
        seconds=2.2,
    ),
    "alert": clip(
        {
            "head": swing(26, (30, 8, 0)),
            **mirrored("ear", turn((-24, 0, -12), (-24, 0, -12))),
            "tail": turn(-42, -42),
        },
        seconds=2,
    ),
    "attack": clip(
        {
            "body": move(0, (0.35, (0, 0.5, -2.5)), 0)
            | turn(0, (0.35, -10), (0.65, 10), 0),
            "head": turn(0, (0.35, -28), (0.6, 24), 0),
        },
        seconds=0.6,
        loop=False,
    ),
    "dead": fall(0.6, 0.6, 3.2, leg_fl=-18, leg_bl=24),
    "held": clip(
        {
            "leg_fl": swing(24, 14),
            "leg_fr": swing(14, 24),
        },
        seconds=1.5,
    ),
}


def build(out: Output) -> None:
    """Collect the pig."""
    species = Species("pig", 64, 0.6, PARTS, CLIPS, ADULT, YOUNG)
    out.animal(*species.animal())
