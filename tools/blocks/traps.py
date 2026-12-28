"""Paint rock salt, the traps, the pitfall cover and the straw dummy."""

from __future__ import annotations

import math
import random

from blocks.hives import SKEP_STRAW_DARK, SKEP_STRAW_LIGHT, SKEP_STRAW_MID
from canvas import (
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    mottled,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
)
from common import TEXTURES, Output
from items.gear import CORD_DARK, CORD_LIGHT, CORD_MID

# Burlap sackcloth tones for straw dummy head.
BURLAP_DARK: RGB = (110, 86, 58)
BURLAP_MID: RGB = (156, 126, 88)
BURLAP_LIGHT: RGB = (188, 158, 114)
STITCH_INK: RGB = (58, 42, 30)


def rock_salt(rng: random.Random) -> Grid:
    """Paint translucent-feeling pale grey-white halite with delicate peach-pink crystal facets."""
    local = random.Random("rock_salt:0")
    field_big = periodic_field(local, ((8, 0.9), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    # Voronoi-like crystal centers give crisp halite cubic cleavage faces.
    centers = [
        (local.randrange(SIZE), local.randrange(SIZE), local.random())
        for _ in range(14)
    ]
    for y in range(SIZE):
        for x in range(SIZE):
            best = 999.0
            second = 999.0
            best_hue = 0.5
            for cx, cy, ch in centers:
                dx = min(abs(x - cx), SIZE - abs(x - cx))
                dy = min(abs(y - cy), SIZE - abs(y - cy))
                # Chebyshev-weighted distance produces angular cubic halite facets.
                dist = max(dx, dy) * 0.72 + math.hypot(dx, dy) * 0.28
                if dist < best:
                    second = best
                    best = dist
                    best_hue = ch
                elif dist < second:
                    second = dist
            seam = second - best
            if best_hue < 0.34:
                # Pale translucent rose-peach halite vein/facet.
                col = (232, 206, 198)
            elif best_hue < 0.68:
                # Cool smoky quartz-white grey salt matrix.
                col = (212, 210, 212)
            else:
                # Soft milky apricot-ivory crystal sheen.
                col = (236, 224, 216)
            v = field_big[y][x]
            col = (
                max(0, min(255, col[0] + round(v * 14))),
                max(0, min(255, col[1] + round(v * 12))),
                max(0, min(255, col[2] + round(v * 10))),
            )
            if seam < 0.85:
                # Subtle rose-umber crystalline cleavage seam for translucent halite depth.
                col = blend_rgb(col, (176, 158, 152), 0.38)
            elif seam < 1.8 and (x + y) % 2 == 0:
                # Tiny specular glint along freshly cleaved crystal edges.
                col = blend_rgb(col, (250, 246, 242), 0.5)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def trap_reed_slats(rng: random.Random) -> Grid:
    """Paint open-weave reed strips with transparent gaps so trapped animals show inside."""
    rows = blank_canvas()
    for y in range(SIZE):
        # Horizontal woven reed bands separated by real open transparent slats.
        is_h_reed = y % 8 in (1, 2, 3)
        for x in range(SIZE):
            is_v_rib = x % 10 in (2, 3)
            if not is_h_reed and not is_v_rib:
                continue
            if is_h_reed and is_v_rib:
                # Over-under weave shadow.
                over = ((x // 10) + (y // 8)) % 2 == 0
                col = (194, 162, 98) if over else (142, 112, 62)
            elif is_h_reed:
                shade = 10 if (y % 8 == 2) else -12
                col = shift((178, 148, 86), shade)
            else:
                shade = 8 if (x % 10 == 2) else -10
                col = shift((156, 126, 72), shade)
            paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
    return rows


def trap_reed_solid(rng: random.Random) -> Grid:
    """Paint dense woven reed rim and basket lid matching existing basket_side.png tones."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            band = (y // 4 + x // 8) % 2
            col = (182, 152, 92) if band == 0 else (154, 124, 68)
            if y % 4 in (0, 3):
                col = blend_rgb(col, (106, 82, 42), 0.35)
            if x % 8 == 0:
                col = blend_rgb(col, (102, 78, 40), 0.25)
            paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
    return rows


def trap_wood_frame(rng: random.Random) -> Grid:
    """Paint sturdy weathered hazel/oak binding wood for cage-trap posts and props."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            grain = 7 if (x + (y // 5)) % 4 == 0 else -5
            col = shift((118, 86, 54), grain + rng.randint(-5, 5))
            if y in (6, 7, 24, 25) and (x + y) % 2 == 0:
                # Subtle flax twine lashing marks near post ends.
                col = shift((178, 152, 102), rng.randint(-6, 6))
            paint_pixel(rows, x, y, col)
    return rows


def trap_bait(rng: random.Random) -> Grid:
    """Paint scattered pale oat grains and warm root-veg morsels for baited traps."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Subtle organic chaff base without diagonal stripe artifacts.
            col = shift((162, 134, 82), rng.randint(-12, 12))
            paint_pixel(rows, x, y, col)
    for _ in range(70):
        x = rng.randrange(SIZE - 1)
        y = rng.randrange(SIZE - 1)
        seed_col = rng.choice(
            ((222, 194, 114), (206, 168, 92), (196, 112, 52), (138, 102, 58))
        )
        paint_pixel(rows, x, y, shift(seed_col, rng.randint(-8, 8)))
        if rng.random() < 0.65:
            paint_pixel(rows, x + 1, y, shift(seed_col, rng.randint(-10, 6)))
    return rows


def pitfall_cover(rng: random.Random) -> Grid:
    """Paint thin messy crossed twigs and dry grass concealing a pitfall trap."""
    rows = blank_canvas()
    # Sparse dry soil-toned base tufts leaving tiny telling gaps between straws.
    for _ in range(140):
        x = rng.randrange(SIZE)
        y = rng.randrange(SIZE)
        col = shift((156, 132, 78), rng.randint(-14, 14))
        paint_pixel(rows, x, y, col)
        if rng.random() < 0.7 and x + 1 < SIZE:
            paint_pixel(rows, x + 1, y, shift(col, rng.randint(-8, 8)))
    # Thin crossed dry grass blades forming a fragile mat with telling gaps.
    for _ in range(44):
        x = rng.randrange(SIZE)
        y = rng.randrange(SIZE)
        dx = rng.choice((-1, 0, 1))
        dy = rng.choice((-1, 0, 1))
        if dx == 0 and dy == 0:
            dx = 1
        col = rng.choice(
            ((174, 148, 86), (146, 124, 68), (186, 162, 98), (118, 102, 58))
        )
        length = rng.randint(6, 13)
        for i in range(length):
            px = (x + dx * i) % SIZE
            py = (y + dy * i) % SIZE
            paint_pixel(rows, px, py, shift(col, rng.randint(-7, 7)))
    # Slightly thicker barked twigs crisscrossed diagonally across the grass.
    for _ in range(7):
        x = rng.randrange(SIZE)
        y = rng.randrange(SIZE)
        dx = rng.choice((-1, 1))
        dy = rng.choice((-1, 0, 1))
        twig = rng.choice(((104, 76, 48), (124, 92, 58), (84, 60, 38)))
        for i in range(rng.randint(10, 22)):
            px = (x + dx * i) % SIZE
            py = (y + dy * i) % SIZE
            paint_pixel(rows, px, py, shift(twig, rng.randint(-5, 5)))
            if i % 3 == 0:
                paint_pixel(rows, px, (py + 1) % SIZE, shift(twig, -16))
    return rows


def dummy_sack(rng: random.Random) -> Grid:
    """Paint coarse woven burlap straw-stuffed dummy head with two simple stitched eye marks."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Alternating warp/weft linen-burlap weave.
            warp = x % 2 == 0
            weft = y % 2 == 0
            if warp and weft:
                col = blend_rgb(BURLAP_MID, BURLAP_LIGHT, 0.45)
            elif warp or weft:
                col = BURLAP_MID
            else:
                col = BURLAP_DARK
            col = blend_rgb(col, BURLAP_MID, 0.25 + 0.18 * field[y][x])
            # Slight vertical sack creases and dark cord tie cinched near bottom neck.
            if y >= 27:
                col = blend_rgb(CORD_DARK, CORD_MID, 0.35 if y in (28, 29) else 0.05)
            elif y == 26:
                col = blend_rgb(col, STITCH_INK, 0.42)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    # Two simple stitched X marks for eyes (stark, weathered, no cartoon smile).
    for cx, cy in ((10, 12), (21, 12)):
        for d in range(-2, 3):
            paint_pixel(rows, cx + d, cy + d, STITCH_INK)
            paint_pixel(rows, cx + d, cy - d, STITCH_INK)
    return rows


def dummy_straw(rng: random.Random) -> Grid:
    """Paint vertical bundled straw sheaves cinched tightly with two horizontal hemp cord bands."""
    straw_tones = (
        SKEP_STRAW_DARK,
        SKEP_STRAW_MID,
        SKEP_STRAW_LIGHT,
        (192, 162, 82),
    )
    rows = mottled(
        rng, SKEP_STRAW_DARK, SKEP_STRAW_MID, 0.48, 0.28, ((8, 0.65), (4, 0.45)), 6
    )
    # Vertical straw bundle stalks wrapping cleanly across X and Y.
    for _ in range(90):
        x0 = rng.randrange(SIZE)
        y0 = rng.randrange(SIZE)
        col = rng.choice(straw_tones)
        for s in range(rng.randint(8, 16)):
            drift = 1 if (s % 9 == 0 and rng.random() < 0.35) else 0
            paint_wrap(rows, x0 + drift, y0 + s, shift(col, rng.randint(-7, 7)))
    # Two cinched horizontal cord lashings across the bundle waist and chest.
    for band_y in (8, 22):
        for x in range(SIZE):
            twist = CORD_LIGHT if (x % 4 < 2) else CORD_MID
            paint_pixel(rows, x, band_y, shift(CORD_DARK, rng.randint(-4, 4)))
            paint_pixel(rows, x, band_y + 1, shift(twist, rng.randint(-5, 5)))
            paint_pixel(rows, x, band_y + 2, shift(CORD_DARK, rng.randint(-4, 4)))
    return rows


def build(out: Output) -> None:
    """Collect the traps, rock salt and the straw dummy."""
    out.paint(
        f"{TEXTURES}/block",
        "hunting_block",
        {
            "rock_salt": rock_salt,
            "trap_reed_slats": trap_reed_slats,
            "trap_reed_solid": trap_reed_solid,
            "trap_wood_frame": trap_wood_frame,
            "trap_bait": trap_bait,
            "pitfall_cover": pitfall_cover,
        },
    )
    out.paint(
        f"{TEXTURES}/block",
        "ecology_block",
        {
            "dummy_sack": dummy_sack,
            "dummy_straw": dummy_straw,
        },
    )
