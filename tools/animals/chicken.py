"""Slender heritage chicken / junglefowl with hen/rooster combs and tail silhouettes."""

from __future__ import annotations

from animals.coats import CoatPalette
from animals.rig import (
    Box,
    Part,
    Species,
    both_sides,
    bounce,
    clip,
    fall,
    mirrored,
    move,
    swing,
    turn,
)
from common import Output

ADULT = CoatPalette(
    dorsal=(102, 68, 42),
    mid=(140, 98, 60),
    flank=(172, 134, 88),
    belly=(198, 168, 126),
    dark=(62, 42, 28),
    accent=(158, 114, 70),
    muzzle=(166, 120, 74),
    nose=(188, 150, 74),
    comb=(158, 44, 36),
    beak=(192, 152, 72),
    rooster_hackle=(164, 92, 42),
    rooster_tail=(38, 62, 56),
    hoof=(154, 120, 56),
)

YOUNG = CoatPalette(
    dorsal=(168, 134, 74),
    mid=(204, 174, 102),
    flank=(218, 192, 122),
    belly=(232, 214, 156),
    dark=(120, 88, 46),
    accent=(188, 152, 82),
    muzzle=(218, 188, 112),
    nose=(196, 154, 80),
    comb=(186, 112, 92),
    beak=(206, 168, 92),
    rooster_hackle=(204, 174, 102),
    rooster_tail=(154, 118, 66),
    hoof=(176, 140, 74),
)

# About 0.45 blocks wide and 0.6 high
PARTS = [
    Part(
        "body",
        (0, 5.2, 0.2),
        [Box((-2, -1.6, -2.5), (4, 4, 5), "body")],
        rotation=(8, 0, 0),
    ),
    Part(
        "breast",
        (0, 0, -2.3),
        [Box((-1.5, -1.3, -1.2), (3, 3, 2), "body")],
        "body",
        (-12, 0, 0),
    ),
    Part(
        "neck",
        (0, 1.8, -0.5),
        [Box((-1, 0, -1), (2, 3, 2), "hackle")],
        "breast",
        (-4, 0, 0),
    ),
    Part(
        "head",
        (0, 3, -0.2),
        [Box((-1, -0.4, -1.8), (2, 2, 2), "head")],
        "neck",
        (8, 0, 0),
    ),
    Part("beak", (0, 0.3, -1.8), [Box((-0.5, -0.4, -1.6), (1, 1, 2), "beak")], "head"),
    Part(
        "comb_male",
        (0, 1.6, -0.8),
        [
            Box((-0.5, 0, -0.8), (1, 2, 2), "comb"),
            # The wattle
            Box((-0.5, -2.2, -1.1), (1, 1, 1), "comb"),
        ],
        "head",
        only="male",
    ),
    Part(
        "comb_female",
        (0, 1.6, -0.8),
        [Box((-0.5, 0, -0.5), (1, 1, 2), "comb")],
        "head",
        only="female",
    ),
    *both_sides(
        Part(
            "wing_l",
            (-2.1, 1.2, -1.8),
            [Box((-0.8, -2.6, -0.5), (1, 3, 4), "wing")],
            "body",
            (6, 0, 6),
        )
    ),
    Part(
        "tail_female",
        (0, 1.2, 2.5),
        [Box((-1.5, -0.2, 0), (3, 3, 2), "tail")],
        "body",
        (28, 0, 0),
        only="female",
    ),
    Part(
        "tail_male",
        (0, 1.4, 2.4),
        [
            Box((-1, 0, -0.2), (2, 4, 2), "rooster_tail"),
            Box((-0.5, 2.8, 1.2), (1, 2, 2), "rooster_tail"),
        ],
        "body",
        (22, 0, 0),
        only="male",
    ),
    *both_sides(
        Part(
            "leg_l",
            (-1.2, -1.4, 0.4),
            [Box((-0.6, -1.6, -0.6), (1, 2, 1), "leg_upper")],
            "body",
            (-8, 0, 0),
        ),
        Part(
            "shin_l",
            (0, -1.6, 0),
            [
                Box((-0.4, -2.2, -0.4), (1, 2, 1), "chicken_leg"),
                Box((-0.9, -2.2, -1.8), (2, 1, 2), "chicken_leg"),
            ],
            "leg_l",
        ),
    ),
]
CLIPS = {
    "idle": clip(
        {
            "head": turn(
                0, (0.2, (0, 18, 0)), (0.45, (0, 18, 0)), (0.65, (0, -14, 0)), 0
            ),
            "neck": swing(0, -5),
            "tail_female": swing(0, 6),
            "tail_male": swing(0, 5),
        },
        seconds=3,
    ),
    "walk": clip(
        {
            "leg_l": swing(-26, 28),
            "leg_r": swing(28, -26),
            "neck": turn(-10, (0.25, 8), (0.5, -10), (0.75, 8), -10),
            "body": bounce(0, 0.35),
        },
        stride=0.7,
    ),
    "run": clip(
        {
            "body": swing(-16, -20) | move(0.4, (0.5, 1), 0.4),
            "leg_l": swing(-44, 48),
            "leg_r": swing(48, -44),
            **mirrored(
                "wing",
                turn(
                    (0, 0, 62),
                    (0.25, (0, 0, 22)),
                    (0.5, (0, 0, 62)),
                    (0.75, (0, 0, 22)),
                    (0, 0, 62),
                ),
            ),
            "neck": turn(-26, -26),
        },
        stride=1.3,
    ),
    "graze": clip(
        {
            "body": swing(-26, -30),
            "neck": turn(-48, (0.22, -62), (0.35, -44), (0.58, -64), (0.75, -44), -48),
            "head": turn(-22, (0.22, -34), (0.58, -36), -22),
        },
        seconds=1.6,
    ),
    "alert": clip(
        {
            "body": turn(14, 14),
            "neck": turn(14, 14),
            "head": swing((12, 0, 14), (12, 0, -14)),
        },
        seconds=2,
    ),
    "attack": clip(
        {
            "body": move(0, (0.35, (0, 2.2, -1.4)), 0) | turn(0, (0.35, -22), 0),
            **mirrored("wing", turn(0, (0.35, (0, 0, 74)), 0)),
            "neck": turn(0, (0.35, -34), 0),
        },
        seconds=0.5,
        loop=False,
    ),
    "dead": fall(0.5, 0.55, 2, wing_l=(0, 0, 22), neck=-28),
    # Squat with a tucked neck, comb, tail and legs, below 8.5/16 of a block inside the traps
    "held": clip(
        {
            "body": move(-1.6, (0.5, -1.5), -1.6) | swing(-14, -12),
            "neck": move(-1.3, -1.3) | swing(-68, -64),
            "head": swing((28, 10, 0), (24, -10, 0)),
            "tail_male": swing(74, 78),
            "tail_female": swing(42, 46),
            "leg_l": swing(74, 68),
            "leg_r": swing(74, 80),
            **mirrored("wing", swing((0, 0, 6), (0, 0, 2))),
        },
        seconds=2.2,
    ),
}


def build(out: Output) -> None:
    """Collect the chicken."""
    species = Species("chicken", 64, 0.62, PARTS, CLIPS, ADULT, YOUNG)
    out.animal(*species.animal())
