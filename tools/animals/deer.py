"""Slender woodland deer: long graceful legs, angled neck, cupped ears, stag antlers, spotted fawn."""

from __future__ import annotations

from animals.coats import CoatPalette
from animals.rig import (
    Box,
    Leg,
    Part,
    Species,
    bend_front_knees,
    both_sides,
    bounce,
    bound,
    clip,
    fall,
    four_legs,
    mirrored,
    move,
    swing,
    trot,
    turn,
)
from common import Output

ADULT = CoatPalette(
    dorsal=(126, 86, 52),
    mid=(158, 114, 72),
    flank=(178, 138, 94),
    belly=(218, 206, 182),
    dark=(82, 56, 36),
    accent=(146, 108, 72),
    muzzle=(186, 158, 128),
    nose=(46, 38, 34),
    inner_ear=(194, 156, 136),
    hoof=(42, 36, 32),
    tail_light=(234, 228, 214),
)

YOUNG = CoatPalette(
    dorsal=(148, 106, 62),
    mid=(176, 132, 82),
    flank=(194, 154, 106),
    belly=(224, 214, 192),
    dark=(104, 72, 42),
    accent=(166, 124, 80),
    muzzle=(198, 174, 146),
    nose=(56, 46, 40),
    inner_ear=(204, 166, 146),
    hoof=(54, 46, 40),
    tail_light=(236, 232, 220),
    spots=(236, 226, 202),
)

FRONT_LEG = Leg(
    "body",
    (-2, -1.8, -4.6),
    Box((-1, -5.2, -1), (2, 6, 2), "leg_upper"),
    (-5.2, 0),
    Box((-0.8, -6, -0.8), (1, 6, 1), "leg_lower"),
)
BACK_LEG = Leg(
    "rump",
    (-2.1, -1.6, 4.4),
    Box((-1, -5.6, -1.2), (2, 6, 2), "leg_upper"),
    (-5.6, 0.2),
    Box((-0.8, -6, -0.8), (1, 6, 1), "leg_lower"),
    lean=8,
)
# About 0.8 blocks wide and 1.4 high at the crown, with the antlers above
PARTS = [
    Part("body", (0, 13, -0.5), [Box((-3, -2.6, -6), (6, 6, 8), "body")]),
    Part("rump", (0, 0.2, 2), [Box((-2.8, -2.4, 0), (6, 6, 6), "rump")], "body"),
    Part(
        "tail",
        (0, 1.8, 5.8),
        [Box((-1, -2.6, -0.2), (2, 3, 2), "tail_white")],
        "rump",
        (22, 0, 0),
    ),
    Part(
        "neck",
        (0, 1.6, -5.2),
        [Box((-1.5, -0.8, -2), (3, 9, 4), "neck")],
        "body",
        (-24, 0, 0),
    ),
    Part(
        "head",
        (0, 8.2, -0.4),
        [Box((-2, -1.6, -4.4), (4, 4, 5), "head")],
        "neck",
        (24, 0, 0),
    ),
    Part(
        "muzzle", (0, -0.6, -4.2), [Box((-1, -0.8, -3.2), (2, 2, 3), "muzzle")], "head"
    ),
    *both_sides(
        Part(
            "ear_l",
            (-1.8, 2, 0),
            [Box((-0.6, 0, -1), (1, 4, 2), "ear")],
            "head",
            (-18, 0, 32),
        )
    ),
    Part(
        "antlers",
        (0, 2.2, -0.2),
        [
            # The main beams, the brow tines and the crown tines
            Box((-2.5, 0, -0.5), (1, 6, 1), "antler"),
            Box((1.5, 0, -0.5), (1, 6, 1), "antler"),
            Box((-2.6, 2, -2.5), (1, 1, 2), "antler"),
            Box((1.6, 2, -2.5), (1, 1, 2), "antler"),
            Box((-3.8, 5, -0.2), (1, 5, 1), "antler"),
            Box((2.8, 5, -0.2), (1, 5, 1), "antler"),
        ],
        "head",
        (14, 0, 0),
        only="male",
    ),
    *four_legs(FRONT_LEG, BACK_LEG),
]
CLIPS = {
    "idle": clip(
        {
            "neck": swing(0, -5),
            "head": turn(0, (0.35, (4, 10, 0)), (0.7, (2, -8, 0)), 0),
            "ear_l": turn(0, (0.4, (-10, 0, -6)), (0.55, 0), 0),
            "ear_r": turn(0, (0.65, (-10, 0, 6)), (0.8, 0), 0),
            "tail": turn(0, (0.2, (0, 0, 14)), (0.35, (0, 0, -14)), (0.5, 0), 0),
        },
        seconds=3.6,
    ),
    "walk": clip(
        {
            **trot(-22, 24),
            **bend_front_knees(6, 26, 4),
            "neck": swing(-4, 4),
            "body": bounce(0, 0.5),
        },
        stride=1.8,
    ),
    "run": clip(
        {
            "body": bound(0.42, 2.6, 10, -10),
            "neck": swing(-24, -34),
            "head": swing(16, 24),
            "tail": swing(-98, -112),
            "leg_fl": swing(-52, 42),
            "leg_fr": swing(-46, 48),
            "shin_fl": swing(24, 52),
            "shin_fr": swing(28, 48),
            "leg_bl": swing(52, -44),
            "leg_br": swing(48, -48),
        },
        stride=3.4,
    ),
    "graze": clip(
        {
            "body": move(0.7, 0.7) | turn(-8, -8),
            "neck": swing(-86, -92),
            "head": turn(14, (0.35, (4, 6, 0)), (0.7, (6, -6, 0)), 14),
            "tail": swing(0, (0, 0, 12)),
        },
        seconds=2.8,
    ),
    "alert": clip(
        {
            "neck": turn(22, 22),
            "head": swing(-10, (-10, 4, 0)),
            **mirrored("ear", turn((-18, 0, -14), (-18, 0, -14))),
            "tail": turn(-68, -68),
        },
        seconds=2.4,
    ),
    "attack": clip(
        {
            "body": move(0, (0.35, (0, 0.8, -3)), 0),
            "neck": turn(0, (0.35, -58), (0.65, -18), 0),
            "head": turn(0, (0.35, -16), (0.65, 22), 0),
        },
        seconds=0.6,
        loop=False,
    ),
    "dead": fall(0.65, 0.6, 8.6, neck=-28, leg_fl=-16, leg_bl=14),
    "held": clip(
        {
            "leg_fl": turn(24, 24),
            "leg_fr": turn(24, 24),
            "leg_bl": turn(-20, -20),
            "leg_br": turn(-20, -20),
        },
        seconds=2,
    ),
}


def build(out: Output) -> None:
    """Collect the deer."""
    species = Species("deer", 128, 0.6, PARTS, CLIPS, ADULT, YOUNG)
    out.animal(*species.animal())
