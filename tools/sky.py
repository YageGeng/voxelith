"""Paint the sun, the phases of the moon and the density of the clouds."""

from __future__ import annotations

import random

import numpy as np
from canvas import (
    OPAQUE,
    SIZE,
    blank_canvas,
    blend_rgb,
    shift,
    wrapped_lattice,
)
from common import Output


def celestial(name):
    """Paint a square sun or a cratered moon on black for additive blending."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            u, v = x - SIZE // 2, y - SIZE // 2
            # Center the disc between pixels and leave room for the halo.
            radius = max(abs(u + 0.5), abs(v + 0.5))
            if name == "sun":
                glow = max(0, 1 - (radius - 4) / 12) ** 3
                rgb = (
                    (255, 254, 226)
                    if radius < 4
                    else blend_rgb((0, 0, 0), (172, 126, 55), glow)
                )
            elif radius < 5:
                lit = (
                    name == "moon_full"
                    or (name == "moon_first_quarter" and u >= 0)
                    or (name == "moon_third_quarter" and u < 0)
                )
                crater = (
                    (-4 <= u <= -2 and -3 <= v <= -1)
                    or (0 <= u <= 2 and 1 <= v <= 2)
                    or (2 <= u <= 3 and -4 <= v <= -3)
                )
                rgb = shift((218, 229, 255), -45 if crater else 0)
                if not lit:
                    rgb = (rgb[0] // 6, rgb[1] // 6, rgb[2] // 6)
            else:
                rgb = (0, 0, 0)
            rows[y, x] = (*rgb, OPAQUE)
    return rows


def clouds():
    """Blend periodic noise grids into a continuous 256-square density tile."""
    rng = random.Random("clouds")
    field = wrapped_lattice(rng, 256, [(16, 1), (8, 0.65), (4, 0.4), (2, 0.25)])
    # Put the clear-weather threshold at the 70th percentile, retaining
    # continuous values below it so rain can gradually fill the gaps.
    values = np.array(field)
    threshold = np.sort(values, axis=None)[int(0.7 * values.size)]
    rows = blank_canvas(256, 256)
    rows[..., :3] = np.clip(np.rint(127.5 + 96 * (values - threshold)), 0, 255)[
        ..., None
    ]
    rows[..., 3] = OPAQUE
    return rows


def build(out: Output) -> None:
    """Collect the sun, the moon and the clouds."""
    for name in (
        "sun",
        "moon_new",
        "moon_first_quarter",
        "moon_full",
        "moon_third_quarter",
    ):
        out.picture(f"environment/{name}", celestial(name))
    out.picture("environment/clouds", clouds())
