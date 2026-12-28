"""Wild European rabbit / hare: crouched haunches, tall ears, cotton scut, hopping gait."""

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
    dorsal=(120, 102, 82),
    mid=(146, 126, 102),
    flank=(170, 152, 128),
    belly=(214, 206, 190),
    dark=(76, 62, 48),
    accent=(156, 126, 94),
    muzzle=(186, 168, 146),
    nose=(168, 118, 112),
    inner_ear=(188, 136, 126),
    hoof=(94, 80, 66),
    tail_light=(234, 230, 220),
)

YOUNG = CoatPalette(
    dorsal=(142, 132, 118),
    mid=(166, 156, 140),
    flank=(188, 178, 162),
    belly=(222, 216, 204),
    dark=(96, 86, 74),
    accent=(170, 152, 132),
    muzzle=(196, 184, 168),
    nose=(184, 138, 132),
    inner_ear=(198, 152, 142),
    hoof=(110, 98, 86),
    tail_light=(238, 234, 226),
)

# About 0.4 blocks wide and high, with the ears reaching higher
PARTS = [
    Part("body", (0, 4, 0.5), [Box((-2, -1.8, -1.8), (4, 4, 4), "body")]),
    Part(
        "chest",
        (0, 0, -1.6),
        [Box((-1.6, -1.3, -2.2), (3, 3, 3), "body", -0.05)],
        "body",
        (-5, 0, 0),
    ),
    Part(
        "tail",
        (0, 0.3, 2.2),
        [Box((-1, -0.8, 0), (2, 2, 2), "tail_white")],
        "body",
        (20, 0, 0),
    ),
    Part(
        "head",
        (0, 1.4, -1.2),
        [Box((-1.5, -1.2, -2.5), (3, 3, 3), "head", 0.12)],
        "chest",
        (5, 0, 0),
    ),
    Part("nose", (0, -0.3, -2.5), [Box((-1, -0.6, -1), (2, 1, 1), "muzzle")], "head"),
    *both_sides(
        Part(
            "ear_l",
            (-0.9, 1.6, -0.2),
            [Box((-0.5, 0, -0.5), (1, 5, 2), "ear")],
            "head",
            (24, 0, 12),
        )
    ),
    *both_sides(
        Part(
            "hind_l",
            (-2, -0.4, 0.8),
            [Box((-0.8, -2.2, -1), (2, 3, 2), "leg_upper")],
            "body",
            (-12, 0, 0),
        ),
        Part(
            "foot_l",
            (0.2, -2.2, 0.2),
            [Box((-0.6, -1.2, -2.6), (1, 1, 3), "leg_lower")],
            "hind_l",
            (12, 0, 0),
        ),
    ),
    *both_sides(
        Part(
            "front_l",
            (-1.25, -0.9, -1.2),
            [Box((-0.5, -1.6, -0.5), (1, 2, 1), "leg_upper", 0.04)],
            "chest",
            (6, 0, 0),
        ),
        Part(
            "paw_l",
            (0, -1.6, 0),
            [Box((-0.5, -1.3, -0.8), (1, 1, 1), "leg_lower")],
            "front_l",
            (-6, 0, 0),
        ),
    ),
]
CLIPS = {
    "idle": clip(
        {
            "body": move(0, (0.5, 0.2), 0),
            "head": turn(0, (0.4, 3), (0.6, (0, 6, 0)), 0),
            "ear_l": turn(0, (0.35, (-10, 0, 4)), (0.5, 0), 0),
            "ear_r": turn(0, (0.42, (-8, 0, -4)), (0.58, 0), 0),
            "nose": bounce(0, 0.12),
        },
        seconds=2.8,
    ),
    "walk": clip(
        {
            "body": move(0, (0.35, 1.4), (0.7, 0.1), 0)
            | turn(0, (0.25, 12), (0.6, -10), 0),
            **mirrored("hind", turn(0, (0.3, 38), (0.7, -18), 0)),
            **mirrored("front", turn(0, (0.3, -34), (0.65, 22), 0)),
            **mirrored("ear", turn(0, (0.35, 18), 0)),
        },
        stride=0.9,
    ),
    "run": clip(
        {
            "body": move(0, (0.4, 3.6), (0.8, 0.1), 0)
            | turn(0, (0.22, 24), (0.6, -22), 0),
            **mirrored("hind", turn(0, (0.3, 62), (0.75, -34), 0)),
            **mirrored("foot", turn(0, (0.3, 26), 0)),
            **mirrored("front", turn(0, (0.35, -58), (0.75, 34), 0)),
            **mirrored("ear", swing(34, 48)),
        },
        stride=1.8,
    ),
    "graze": clip(
        {
            "body": move(0.4, 0.4),
            "chest": swing(-18, -22),
            "head": turn(
                -26, (0.25, (-34, 4, 0)), (0.5, (-28, -4, 0)), (0.75, (-36, 2, 0)), -26
            ),
            **mirrored("ear", swing(20, 14)),
        },
        seconds=2.2,
    ),
    "alert": clip(
        {
            "body": move(1.4, 1.4) | turn(24, 24),
            **mirrored("hind", turn(-24, -24)),
            **mirrored("front", turn(32, 32)),
            "head": swing(-14, (-18, 8, 0)),
            **mirrored("ear", turn((-28, 0, -6), (-28, 0, -6))),
        },
        seconds=1.8,
    ),
    "attack": clip(
        {
            "body": move(0, (0.35, (0, 1.8, -1.6)), 0) | turn(0, (0.35, 16), 0),
            **mirrored("front", turn(0, (0.35, -46), 0)),
            **mirrored("ear", turn(0, (0.35, 30), 0)),
        },
        seconds=0.55,
        loop=False,
    ),
    "dead": fall(0.55, 0.55, 1.2, ear_l=48, ear_r=38, hind_l=18, hind_r=32),
    # Crouch with pinned ears and tucked legs, to fit inside the traps of 9/16 of a block
    "held": clip(
        {
            "body": move(-0.5, (0.5, -0.3), -0.5) | swing(-6, (-4, 0, 2)),
            "head": move(-0.4, (0.5, -0.3), -0.4) | swing(-10, (-8, 6, 0)),
            **mirrored("ear", swing((74, 0, 10), (78, 0, 10))),
            **mirrored("hind", swing(56, 62)),
            **mirrored("front", swing(-52, -46)),
        },
        seconds=2,
    ),
}


def build(out: Output) -> None:
    """Collect the rabbit."""
    species = Species("rabbit", 64, 0.6, PARTS, CLIPS, ADULT, YOUNG)
    out.animal(*species.animal())
