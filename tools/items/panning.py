"""Paint icons and 3D box textures for the wooden pan, metal nuggets, quartz shard and flint."""

from __future__ import annotations

import math
import random

from canvas import (
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    blend_rgb,
    flecks,
    grained,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output

# Shared low-saturation earthy palette for panning icons (16x16 logical grid -> 32x32 PNG).
PAN_PALETTE: dict[str, RGB] = {
    # Wooden pan rim, hollowed interior and shadow bevel.
    "W": (182, 134, 82),
    "w": (146, 102, 58),
    "b": (106, 70, 38),
    "d": (74, 48, 26),
    # Sand fill
    "S": (228, 204, 146),
    "s": (196, 170, 114),
    "z": (166, 140, 88),
    # Gravel fill
    "G": (176, 172, 164),
    "g": (132, 128, 122),
    "q": (92, 90, 86),
    # Bony soil fill + bone chip
    "D": (126, 106, 86),
    "m": (90, 74, 60),
    "B": (226, 218, 194),
    "p": (186, 176, 150),
    # Copper nugget + verdigris patina
    "C": (212, 128, 76),
    "c": (168, 86, 48),
    "k": (118, 56, 32),
    "v": (92, 156, 132),
    "V": (130, 186, 162),
    # Tin nugget (cool pewter-silver)
    "T": (214, 220, 226),
    "t": (158, 166, 176),
    "u": (106, 114, 126),
    # Gold nugget (warm restrained gold)
    "Y": (244, 212, 106),
    "y": (208, 162, 56),
    "o": (148, 106, 32),
    # Quartz shard (milky translucent crystal)
    "Q": (242, 246, 250),
    "I": (206, 218, 228),
    "i": (154, 170, 186),
    # Flint (dark charcoal conchoidal flake with pale cutting edge)
    "F": (150, 158, 166),
    "f": (84, 90, 98),
    "x": (52, 56, 62),
    "h": (202, 208, 214),
}

PAN_ICON_SPRITES: dict[str, Sprite] = {
    "wooden_pan": (
        1,
        3,
        [
            "   WWWWWWWW   ",
            " WWbbddddbbWW ",
            "WbbddddddddbbW",
            "Wbddddddddddbw",
            "Wddddddddddddw",
            "wbbddddddddbbw",
            " wbbbbbbbbbbw ",
            "  wbbbbbbbbw  ",
            "   wwwwwwww   ",
        ],
    ),
    "wooden_pan_sand": (
        1,
        3,
        [
            "   WWWWWWWW   ",
            " WWsssSSsssWW ",
            "WbsSSzSSSSsSbw",
            "WssSzSSSSzSSsw",
            "wSSSSsSSsSSszw",
            "wbbzsssssszbbw",
            " wbbbbbbbbbbw ",
            "  wbbbbbbbbw  ",
            "   wwwwwwww   ",
        ],
    ),
    "wooden_pan_gravel": (
        1,
        3,
        [
            "   WWWWWWWW   ",
            " WWgGGqGGggWW ",
            "WbqGgGqGGGqGbw",
            "WGqGgGGGgGgqGw",
            "wgGqqGGqGGgGgw",
            "wbbqggggggqbbw",
            " wbbbbbbbbbbw ",
            "  wbbbbbbbbw  ",
            "   wwwwwwww   ",
        ],
    ),
    "wooden_pan_bones": (
        1,
        3,
        [
            "   WWWWWWWW   ",
            " WWmDDmmDDDWW ",
            "WbmDppDmDDmDbw",
            "WDDDBBpDDmDDDw",
            "wmDmmBpmDDmmdw",
            "wbbmmmmmmmmbbw",
            " wbbbbbbbbbbw ",
            "  wbbbbbbbbw  ",
            "   wwwwwwww   ",
        ],
    ),
    # Chunky irregular raw copper lump dotted with verdigris green-teal oxidation.
    "copper_nugget": (
        2,
        4,
        [
            "    CCVV    ",
            "  CCCCvvCC  ",
            " cCCCcVCcCk ",
            "cCCvVCCccCck",
            "cCcVvcCCcckk",
            " kccCccCCck ",
            "  kkcccCkk  ",
            "    kkkk    ",
        ],
    ),
    # Smooth flattened twin-pebble silvery tin lump.
    "tin_nugget": (
        2,
        4,
        [
            "    TTT     ",
            "   TTTTt    ",
            "  TTtTTtu   ",
            " tTTttTTTT  ",
            " tTttTTtTTu ",
            "  utttTTtu  ",
            "   uuuuuu   ",
        ],
    ),
    # Jagged warm alluvial gold nugget with bright angular glint.
    "gold_nugget": (
        3,
        3,
        [
            "    YY    ",
            "   YYYyo  ",
            "  YYyyYo  ",
            " yYyYYYYo ",
            "yYYYYyyYo ",
            " yyyYYyoo ",
            "  oYyyoo  ",
            "   ooo    ",
        ],
    ),
    # Tall slender hexagonal milky-white quartz crystal spire with side point.
    "quartz_shard": (
        3,
        1,
        [
            "     Q    ",
            "    QQI   ",
            "    QQi   ",
            "   QQQIi  ",
            "   QIIQi  ",
            "  QQQIQi  ",
            "  QIQIQii ",
            " QIQIIQii ",
            " QIIQQiIi ",
            " QIiQIiii ",
            "  IIiIii  ",
            "   iiii   ",
        ],
    ),
    # Sharp triangular knapped dark charcoal-slate flint flake with pale cutting bevel.
    "flint": (
        2,
        2,
        [
            "      h    ",
            "     hFh   ",
            "    hFFf   ",
            "   hFFffx  ",
            "   hFffxx  ",
            "  hFFffxx  ",
            "  hFffxxx  ",
            " hFFfxxxx  ",
            " hFxxxxxx  ",
            "  ffxxxx   ",
            "   xxxx    ",
        ],
    ),
}


def wooden_pan_tex(rng: random.Random, *, inside: bool) -> Grid:
    """Paint carved shallow wooden pan grain (lighter rim/exterior, darker damp interior)."""
    base = (102, 70, 42) if inside else (158, 114, 68)
    rows = grained(base, rng, patch=7, grain=6)
    for y in range(SIZE):
        for x in range(SIZE):
            if inside:
                # Subtle circular wear rings in the bottom of the panning dish.
                dist = math.hypot(x - 15.5, y - 15.5)
                swirl = round(math.sin(dist * 1.4) * 5.0)
                damp = -10 if dist < 9.0 else 0
                paint_pixel(rows, x, y, shift(base, swirl + damp + rng.randint(-5, 5)))
            else:
                # Fine horizontal hoop grain along the carved rim wall.
                ring = round(math.sin(y * 0.9 + x * 0.15) * 6.0)
                rim_hi = 14 if y in (24, 25, 26) else (-12 if y >= 30 else 0)
                paint_pixel(rows, x, y, shift(base, ring + rim_hi + rng.randint(-4, 4)))
    return rows


def nugget_tex(
    rng: random.Random,
    dark: RGB,
    mid: RGB,
    light: RGB,
    accent: RGB | None = None,
) -> Grid:
    """Paint a faceted 3D nugget/mineral texture with optional surface patina flecks."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.55), (2, 0.3)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            if val > 0.25:
                col = blend_rgb(mid, light, min(1.0, (val - 0.15) * 1.4))
            elif val < -0.2:
                col = blend_rgb(mid, dark, min(1.0, (-val - 0.1) * 1.4))
            else:
                col = mid
            paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
    if accent is not None:
        # Place visible verdigris patina right inside the small nugget UV crop (10..22, 10..28).
        patina_centers = ((13, 14), (17, 18), (15, 24), (19, 13), (12, 22))
        for cx, cy in patina_centers:
            for dy in range(-1, 2):
                for dx in range(-1, 2):
                    if abs(dx) + abs(dy) <= 1 or rng.random() < 0.35:
                        paint_pixel(
                            rows,
                            (cx + dx) % SIZE,
                            (cy + dy) % SIZE,
                            shift(accent, rng.randint(-10, 14)),
                        )
    flecks(rows, rng, light, 20, spread=8)
    flecks(rows, rng, dark, 18, spread=7)
    return rows


def quartz_tex(rng: random.Random) -> Grid:
    """Paint crisp faceted milky-white quartz crystal planes."""
    base = (224, 232, 238)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Diagonal cleavage planes sell angular crystal structure.
            plane = (x + y * 2) % 10
            if plane < 3:
                col = (244, 248, 252)
            elif plane < 7:
                col = base
            else:
                col = (176, 190, 204)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def flint_tex(rng: random.Random) -> Grid:
    """Paint dark conchoidal flint stone with soft pale chipped edge facets."""
    rows = nugget_tex(rng, (46, 50, 56), (76, 82, 90), (118, 126, 134))
    # Subtle pale bevel along outer facet edges rather than zebra stripes.
    for cx, cy in ((13, 13), (18, 20), (14, 26)):
        for dx, dy in ((0, 0), (1, 0), (0, 1)):
            paint_pixel(
                rows, cx + dx, cy + dy, shift((162, 170, 178), rng.randint(-8, 8))
            )
    return rows


def build(out: Output) -> None:
    """Collect wooden pan, metal nuggets, quartz shard and flint textures and icons."""
    out.icons(PAN_ICON_SPRITES, PAN_PALETTE)
    out.paint(
        f"{TEXTURES}/item3d",
        "panning",
        {
            "wooden_pan": lambda rng: wooden_pan_tex(rng, inside=False),
            "wooden_pan_inside": lambda rng: wooden_pan_tex(rng, inside=True),
            "copper_nugget": lambda rng: nugget_tex(
                rng,
                (118, 56, 32),
                (184, 98, 54),
                (224, 144, 88),
                accent=(96, 162, 138),
            ),
            "tin_nugget": lambda rng: nugget_tex(
                rng,
                (106, 114, 126),
                (164, 172, 182),
                (222, 228, 234),
            ),
            "gold_nugget": lambda rng: nugget_tex(
                rng,
                (148, 106, 32),
                (212, 168, 60),
                (248, 220, 118),
            ),
            "quartz_shard": quartz_tex,
            "flint": flint_tex,
        },
    )
