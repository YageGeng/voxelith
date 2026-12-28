"""Lean timber wolf: thick ruff, tucked waist, low stalking walk, articulated jaw, bushy tail."""

from __future__ import annotations

from animals.coats import CoatPalette
from animals.rig import (
    Box,
    Leg,
    Part,
    Species,
    both_sides,
    bounce,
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

ADULT = CoatPalette(
    dorsal=(78, 76, 74),
    mid=(126, 122, 116),
    flank=(168, 160, 146),
    belly=(208, 200, 184),
    dark=(48, 46, 44),
    accent=(134, 126, 112),
    muzzle=(178, 170, 156),
    nose=(28, 26, 26),
    # High-value pale amber eyes remain readable against dark night timber coats.
    eye=(252, 218, 86),
    eye_glint=(255, 254, 240),
    inner_ear=(160, 144, 130),
    hoof=(36, 34, 34),
    tail_light=(184, 176, 160),
)

YOUNG = CoatPalette(
    dorsal=(74, 68, 64),
    mid=(104, 96, 90),
    flank=(134, 124, 114),
    belly=(168, 158, 144),
    dark=(44, 40, 38),
    accent=(114, 104, 94),
    muzzle=(142, 132, 120),
    nose=(30, 26, 26),
    eye=(228, 192, 92),
    eye_glint=(252, 248, 228),
    inner_ear=(142, 124, 112),
    hoof=(38, 34, 32),
    tail_light=(150, 140, 126),
)

FRONT_LEG = Leg(
    "ruff",
    (-2, -2, -1),
    Box((-0.8, -3.2, -1), (2, 4, 2), "leg_upper"),
    (-3.2, 0),
    Box((-0.7, -4.2, -0.8), (1, 4, 2), "leg_lower"),
)
BACK_LEG = Leg(
    "waist",
    (-1.8, -1.4, 4.8),
    Box((-0.8, -3.4, -1), (2, 4, 2), "leg_upper"),
    (-3.4, 0.2),
    Box((-0.7, -4.2, -0.8), (1, 4, 2), "leg_lower"),
    lean=8,
)
# About 0.7 blocks wide and 0.85 high
PARTS = [
    Part("body", (0, 8.6, 0), [Box((-2.5, -2.2, -5), (5, 5, 6), "body")]),
    Part("waist", (0, 0.4, 1), [Box((-2, -2, 0), (4, 4, 6), "waist")], "body"),
    Part("ruff", (0, 0.8, -4.4), [Box((-3, -2.6, -2.4), (6, 6, 4), "ruff")], "body"),
    Part(
        "tail",
        (0, 1.2, 5.8),
        [Box((-1, -1, 0), (2, 2, 5), "tail")],
        "waist",
        (26, 0, 0),
    ),
    Part(
        "tail_tip",
        (0, 0, 4.8),
        [Box((-1, -1, 0), (2, 2, 4), "tail_tip")],
        "tail",
        (-12, 0, 0),
    ),
    Part("head", (0, 0.6, -2.4), [Box((-2.5, -1.8, -4), (5, 4, 4), "head")], "ruff"),
    Part(
        "muzzle", (0, -0.4, -3.8), [Box((-1, -0.6, -3.4), (2, 2, 4), "muzzle")], "head"
    ),
    Part("jaw", (0, -1, -3.6), [Box((-1, -0.6, -3), (2, 1, 3), "jaw")], "head"),
    *both_sides(
        Part(
            "ear_l",
            (-1.8, 2.2, -1),
            [Box((-0.6, 0, -0.5), (1, 3, 2), "ear")],
            "head",
            (-6, 0, 10),
        )
    ),
    *four_legs(FRONT_LEG, BACK_LEG),
]
CLIPS = {
    "idle": clip(
        {
            "body": move(0, (0.5, 0.25), 0),
            "head": turn(0, (0.4, (4, 10, 0)), (0.75, (2, -8, 0)), 0),
            "tail": turn(0, (0.3, (0, 12, 0)), (0.7, (0, -12, 0)), 0),
            "tail_tip": turn(0, (0.3, (0, 14, 0)), (0.7, (0, -14, 0)), 0),
        },
        seconds=3.2,
    ),
    # A stalking prowl: the head below the shoulders, the chest low, the tail straight
    "walk": clip(
        {
            "body": bounce(-0.1, 0.25),
            "ruff": turn(-24, -24),
            "head": swing(14, 18),
            "tail": swing(-14, (-10, 8, 0)),
            "leg_fl": swing(-12, 38),
            "leg_br": swing(-24, 28),
            "leg_fr": swing(38, -12),
            "leg_bl": swing(28, -24),
        },
        stride=1.5,
    ),
    "run": clip(
        {
            "body": bound(0.42, 2.8, 10, -12),
            "ruff": turn(-12, -12),
            "head": turn(10, 10),
            "tail": swing(-26, -18),
            **gallop((-48, 44), (-42, 48), (48, -42), (44, -48)),
        },
        stride=2.8,
    ),
    "graze": clip(
        {
            "ruff": swing(-28, -34),
            "head": swing(-18, (-12, 8, 0)),
            "jaw": turn(0, (0.3, -18), (0.6, 0), 0),
            "leg_fl": turn(26, 26),
            "leg_fr": turn(26, 26),
        },
        seconds=2.4,
    ),
    "alert": clip(
        {
            "ruff": turn(16, 16),
            "head": turn(-10, -10),
            **mirrored("ear", turn((-14, 0, -4), (-14, 0, -4))),
            "tail": turn(-42, -42),
            "leg_fl": turn(-14, -14),
            "leg_fr": turn(-14, -14),
        },
        seconds=2.2,
    ),
    "attack": clip(
        {
            "body": move(0, (0.32, (0, 2.4, -3.2)), (0.65, (0, 0.2, -1)), 0)
            | turn(0, (0.3, 16), (0.6, -14), 0),
            "head": turn(0, (0.3, 10), (0.55, -14), 0),
            "jaw": turn(0, (0.28, -36), (0.55, -4), 0),
            "leg_fl": turn(0, (0.32, -58), 0),
            "leg_fr": turn(0, (0.32, -58), 0),
        },
        seconds=0.6,
        loop=False,
    ),
    "dead": fall(0.6, 0.6, 5.6, jaw=-18, tail=-16),
    "held": clip(
        {
            "leg_fl": turn(20, 20),
            "leg_fr": turn(20, 20),
        },
        seconds=1.8,
    ),
}


def build(out: Output) -> None:
    """Collect the wolf."""
    # The large scale keeps the head of a pup, which does not shrink, in proportion to its body.
    species = Species("wolf", 64, 0.72, PARTS, CLIPS, ADULT, YOUNG)
    out.animal(*species.animal())
