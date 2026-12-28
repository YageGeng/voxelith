"""Paint the ribs, crown and underside of the cactus. Its spines are in `plants.py`."""

from __future__ import annotations

from math import atan2, cos, hypot, sin, tau

from canvas import (
    OPAQUE,
    SIZE,
    blank_canvas,
    blend_rgb,
    paint_pixel,
    shift,
)
from common import TEXTURES, Output

# The visible face spans x=2..29 (28px = 4 ribs x 7px).
CACTUS_RIBS = (
    (34, 78, 34),
    (52, 110, 48),
    (74, 140, 60),
    (96, 162, 74),
    (70, 134, 56),
    (48, 102, 44),
    (34, 78, 34),
)


def paint_wrap_y(rows, x, y, color):
    """Write an opaque pixel wrapping vertically so hanging chains tile top-to-bottom."""
    if 0 <= x < SIZE:
        rows[y % SIZE][x] = (*color, OPAQUE)


def cactus_side(rng):
    """Draw four fluted cactus ribs and pale spines aligned to the 1/16 inset side face."""
    # The visible face on box [1,0,1,15,16,15] spans x=2..29 (28px = 4 ribs x 7px).
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            if 2 <= x < 30:
                u = (x - 2) % 7
                base = CACTUS_RIBS[u]
            else:
                # Outer 2px border outside the inset box stays clean dark cactus rind.
                base = (42, 92, 40)
            # Gentle vertical waxy striation blends seamlessly when cacti stack.
            streak = round(4 * sin(tau * y / 16.0 + x))
            rows[y, x] = (*shift(base, streak + rng.randint(-6, 6)), OPAQUE)

    # Place staggered pale spine tufts along each rib crest (u == 3 -> x = 5, 12, 19, 26).
    areole = (44, 68, 36)
    spine_tip = (224, 218, 168)
    spine_base = (176, 174, 124)
    for rib_idx, rx in enumerate((5, 12, 19, 26)):
        y_offset = (rib_idx % 2) * 4
        for idx, base_y in enumerate(range(y_offset, SIZE, 8)):
            sy = (base_y + 2 + ((rib_idx + idx) % 2)) % SIZE
            paint_wrap_y(rows, rx, sy, shift(areole, rng.randint(-4, 4)))
            # Delicate asymmetric spine bristles read as sharp desert needles without looking boxy.
            paint_wrap_y(rows, rx - 1, sy - 1, shift(spine_tip, rng.randint(-8, 8)))
            paint_wrap_y(rows, rx + 1, sy, shift(spine_tip, rng.randint(-8, 8)))
            if (rib_idx + idx) % 2 == 0:
                paint_wrap_y(
                    rows, rx + 1, sy - 1, shift(spine_base, rng.randint(-6, 6))
                )
            else:
                paint_wrap_y(
                    rows, rx - 1, sy + 1, shift(spine_base, rng.randint(-6, 6))
                )
    return rows


def cactus_top(rng):
    """Draw a star-ribbed cactus crown aligned to the 1/16 inset top face."""
    # Match the side's 7px rib cadence along all four edges of [2..30) x [2..30).
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            if not (2 <= x < 30 and 2 <= y < 30):
                rows[y, x] = (*shift((42, 92, 40), rng.randint(-6, 6)), OPAQUE)
                continue
            dx, dy = x - 15.5, y - 15.5
            dist = hypot(dx, dy)
            edge_dist = min(x - 2, 29 - x, y - 2, 29 - y)
            if edge_dist < 3:
                # Outer rim aligns directly with the four vertical ribs on each side face.
                coord = (x - 2) if min(y - 2, 29 - y) <= min(x - 2, 29 - x) else (y - 2)
                base = CACTUS_RIBS[coord % 7]
                tone = -10 if edge_dist == 0 else 4
            elif dist < 4.2:
                # Recessed woolly pale cream-green growing apex at the crown centre.
                base = (154, 178, 112) if dist > 2.2 else (196, 200, 148)
                tone = 0
            else:
                # Eight fluted ridges radiate cleanly from the apex to the rim ribs.
                angle = atan2(dy, dx)
                flute = cos(8.0 * angle)
                base = blend_rgb((46, 98, 42), (98, 164, 76), 0.5 + 0.5 * flute)
                tone = round(10 * (1.0 - dist / 14.0))
            rows[y, x] = (*shift(base, tone + rng.randint(-6, 6)), OPAQUE)

    # Small spine areoles dot the radiating crown ridges and apex rim.
    for ring_r in (5.0, 9.5):
        for k in range(8):
            angle = k * (tau / 8.0)
            px = round(15.5 + ring_r * cos(angle))
            py = round(15.5 + ring_r * sin(angle))
            paint_pixel(rows, px, py, shift((224, 220, 170), rng.randint(-6, 6)))
    return rows


def cactus_bottom(rng):
    """Draw the pale fibrous underside of a cactus inside a dark fluted rind."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            if not (2 <= x < 30 and 2 <= y < 30):
                rows[y, x] = (*shift((42, 92, 40), rng.randint(-6, 6)), OPAQUE)
                continue
            edge_dist = min(x - 2, 29 - x, y - 2, 29 - y)
            dx, dy = x - 15.5, y - 15.5
            dist = hypot(dx, dy)
            if edge_dist < 3:
                # Outer dark green cactus skin matching the vertical side grooves.
                coord = (x - 2) if min(y - 2, 29 - y) <= min(x - 2, 29 - x) else (y - 2)
                groove = -14 if coord % 7 in (0, 6) else 8
                base = shift((56, 116, 50), groove)
            elif 5.2 <= dist <= 7.0:
                # Darker olive vascular ring inside the succulent cut flesh.
                base = (118, 144, 82)
            else:
                # Pale fibrous green-tan inner flesh with subtle radial grain.
                radial = round(8 * sin(12.0 * atan2(dy, dx)))
                base = shift((156, 178, 116), radial)
            rows[y, x] = (*shift(base, rng.randint(-6, 6)), OPAQUE)
    return rows


def build(out: Output) -> None:
    """Collect the faces of the cactus."""
    out.paint(
        f"{TEXTURES}/block",
        "",
        {
            "cactus_side": cactus_side,
            "cactus_top": cactus_top,
            "cactus_bottom": cactus_bottom,
        },
    )
