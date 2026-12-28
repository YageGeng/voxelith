"""Paint the loose sticks and stones on the ground, and the blank that is knapped into tools."""

from __future__ import annotations

from math import hypot, sin

from blocks.terrain import COLORS
from canvas import (
    OPAQUE,
    SIZE,
    blank_canvas,
    blend_rgb,
    color_at,
    flecks,
    grained,
    paint_pixel,
    shift,
    soft_field,
    stamp,
)
from common import TEXTURES, Output


def loose_sticks(rng):
    """Align oak bark grain and crossing shadows with the stacked twig boxes."""
    base = (146, 98, 56)
    rows = grained(base, rng, patch=9, grain=7)
    grooves = (8, 20, -28, -6, 14, 22, -22, -4)
    for y in range(SIZE):
        groove = grooves[y % len(grooves)]
        for x in range(SIZE):
            streak = -10 if (x + (y // 2) * 5) % 11 == 0 else 0
            rows[y, x] = (*shift(color_at(rows, x, y), groove + streak), OPAQUE)

    # Turn the grain on the two upper twigs, stopping at the side UVs in row 24.
    for x0, y0 in ((6, 0), (22, 12)):
        for y in range(y0, 24):
            for dx, shade in enumerate((-18, 16, 22, -24)):
                paint_pixel(rows, x0 + dx, y, shift(base, shade + rng.randint(-8, 8)))

    # Shade only the exposed bark next to each crossing and along the ground.
    for x0, y0, y1 in ((6, 18, 22), (6, 4, 6), (22, 18, 22)):
        for y in range(y0, y1):
            for dx in (-2, -1, 4, 5):
                x = x0 + dx
                paint_pixel(rows, x, y, shift(color_at(rows, x, y), -28))
    for x in range(SIZE):
        rows[-1, x] = (*shift(color_at(rows, x, -1), -22), OPAQUE)
    return rows


def loose_sticks_end(rng):
    """Expose pale heartwood on cut faces while retaining bark on the tip boxes."""
    rows = grained((140, 94, 54), rng, patch=7, grain=7)
    grooves = (6, 16, -24, -6, 10, 18, -18, -4)
    for y in range(SIZE):
        groove = grooves[y % len(grooves)]
        for x in range(SIZE):
            rows[y, x] = (*shift(color_at(rows, x, y), groove), OPAQUE)

    # East and west faces need brighter cuts than the broad south-facing tip.
    # Only the 4x4 ends have room for a bark rim and a darker central pith.
    cut = ("reer", "ehhe", "ehpe", "reer")
    bright = (138, 92, 52), (248, 218, 154)
    warm = (112, 72, 40), (240, 202, 134)
    for x, y, pattern, (rim, heart) in (
        (10, 28, cut, bright),
        (18, 28, cut, bright),
        (26, 28, ("hh",) * 4, bright),
        (4, 28, ("hh",) * 4, bright),
        (20, 26, ("hh",) * 2, bright),
        (6, 24, cut, warm),
        (22, 26, ("hhhh",) * 2, bright),
    ):
        palette = {
            "r": rim,
            "e": blend_rgb(rim, heart, 0.6),
            "h": heart,
            "p": (214, 168, 100),
        }
        stamp(rows, x, y, pattern, palette, rng, jitter=8)

    # Carry the upper twigs' grain across the top of each separate tip.
    for y in range(28, 30):
        for x0 in (6, 22):
            for dx, shade in enumerate((-16, 14, 20, -20)):
                color = shift((146, 98, 56), shade + rng.randint(-6, 6))
                paint_pixel(rows, x0 + dx, y, color)
    return rows


def loose_stones(rng):
    """Darken the andesite sides gently where each stone meets the ground."""
    rows = grained(COLORS["andesite"], rng, patch=8, grain=7)
    flecks(rows, rng, (96, 98, 104), 38, spread=7)
    flecks(rows, rng, (144, 146, 150), 22, spread=6)
    # The four-sixteenth-high model samples only the last eight side rows.
    for y, shade in enumerate((6, 6, 6, 6, 0, -4, -10, -18), start=24):
        for x in range(SIZE):
            rows[y, x] = (*shift(color_at(rows, x, y), shade), OPAQUE)
    return rows


def loose_stones_top(rng):
    """Give each stone its own muted mineral tint and softly rounded edges."""
    rows = grained((138, 140, 144), rng, patch=7, grain=6)
    flecks(rows, rng, (104, 106, 112), 34, spread=6)
    flecks(rows, rng, (152, 154, 158), 20, spread=5)
    # Each footprint covers both steps so their exposed ledges share one colour.
    for x0, y0, x1, y1, tint in (
        (18, 2, 30, 14, (142, 145, 150)),
        (2, 18, 16, 28, (135, 136, 138)),
        (6, 4, 14, 12, (131, 136, 143)),
        (20, 20, 28, 30, (143, 145, 148)),
    ):
        cx, cy = (x0 + x1 - 1) / 2, (y0 + y1 - 1) / 2
        rx, ry = (x1 - x0) / 2, (y1 - y0) / 2
        for y in range(y0, y1):
            for x in range(x0, x1):
                d = hypot((x - cx) / rx, (y - cy) / ry)
                shade = round(max(0, 1 - d) * 8 - max(0, d - 0.85) * 14)
                shade += rng.randint(-6, 6)
                roll = rng.random()
                fleck = -16 if roll < 0.08 else 10 if roll < 0.13 else 0
                paint_pixel(rows, x, y, shift(tint, shade + fleck))
    return rows


def stone_blank(rng):
    """Generate a light freshly split stone plate for knapping.

    The plate covers pixels 6..25 on both axes, two for each voxel. The engine
    multiplies the voxels, grey for the shape and orange for the waste, so the
    texture itself stays bright. Rows 30..31 show on the sides of the plate.
    """
    base = (189, 196, 202)
    field = soft_field(rng, coarse_amp=11, fine_amp=6)
    rows = blank_canvas()
    # Broad shallow conchoidal flake scars catching gentle upper-left light.
    scars = [
        (10.0, 10.0, 5.2, 14),
        (19.5, 11.5, 5.6, -18),
        (13.5, 19.0, 6.0, -16),
        (22.0, 21.0, 4.8, 14),
        (8.0, 22.0, 4.2, -14),
    ]
    for y in range(SIZE):
        for x in range(SIZE):
            shade = field[y][x] + rng.randint(-4, 4)
            for cx, cy, rad, amp in scars:
                dx, dy = x - cx, y - cy
                d = hypot(dx, dy)
                if d < rad:
                    t = d / rad
                    # Upper-left bevel catches faint light; lower-right holds the hollow.
                    tilt = -(dx + dy) / (rad * 2.2)
                    if t > 0.78:
                        shade += round(abs(amp) * 0.68)
                    else:
                        shade += round((amp * 0.78 + tilt * 7.5) * (1.0 - t))
            col = shift(base, shade)
            roll = rng.random()
            if roll < 0.06:
                col = shift(col, -16)
            elif roll < 0.10:
                col = shift(col, 12)
            paint_pixel(rows, x, y, col)

    # Fine hairline cracks with a faint lit shoulder read as incised split stone.
    cracks = [
        [(8, 14), (9, 14), (10, 15), (11, 15), (12, 16), (13, 16)],
        [(18, 7), (18, 8), (19, 9), (19, 10), (20, 11)],
        [(17, 21), (18, 21), (19, 22), (20, 22), (21, 23), (22, 23)],
    ]
    for path in cracks:
        for px, py in path:
            rows[py][px] = (*shift(color_at(rows, px, py), -34), OPAQUE)
            rows[py - 1][px] = (*shift(color_at(rows, px, py - 1), 9), OPAQUE)

    # Rows 30..31 wrap the slab sides: faint strata and grounded bottom darkening.
    for x in range(SIZE):
        strata = round(sin(x * 0.55) * 4)
        rows[30][x] = (*shift(base, strata - 2 + rng.randint(-2, 2)), OPAQUE)
        rows[31][x] = (*shift(base, strata - 12 + rng.randint(-2, 2)), OPAQUE)
    return rows


def build(out: Output) -> None:
    """Collect what lies on the ground."""
    # The seeds of the oldest painters are the bare names.
    out.paint(
        f"{TEXTURES}/block",
        "",
        {
            # Separate cut ends and stone tops follow the face UVs of the ground models.
            "loose_sticks": loose_sticks,
            "loose_sticks_end": loose_sticks_end,
            "loose_stones": loose_stones,
            "loose_stones_top": loose_stones_top,
            "stone_blank": stone_blank,
        },
    )
