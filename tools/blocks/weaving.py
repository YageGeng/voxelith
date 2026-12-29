"""Paint textures for the spinning wheel, loom, wool blanket bed, and seamless wool carpet."""

from __future__ import annotations

import math
import random

from blocks.workbenches import OAK_DARK, OAK_LIT, OAK_MID, oak_grain
from canvas import (
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Card, Output
from items.textiles import (
    STRIPE_DARK,
    STRIPE_MID,
    WOOL_DARK,
    WOOL_HIGH,
    WOOL_MID,
    WOOL_SHADE,
)

# Slightly darker turned rim wood for the spinning wheel hub and spokes.
WHEEL_RIM_DARK: RGB = (74, 46, 24)
WHEEL_RIM_MID: RGB = (118, 78, 40)
WHEEL_RIM_LIT: RGB = (156, 110, 62)

# How many pixels wide the wheel is, which leaves the rest of its sheet empty.
WHEEL_PIXELS = 22


class TextileBlockPainter:
    """Paint wooden workshop surfaces, woven warp threads, blankets, and seamless wool carpet."""

    def spinning_wheel_wood(self, rng: random.Random) -> Grid:
        """Paint warm turned oak timber consistent with the oil press and workbench wood."""
        rows = oak_grain(rng, OAK_MID, OAK_DARK, OAK_LIT)
        for px, py in ((4, 8), (27, 8), (4, 23), (27, 23)):
            paint_pixel(rows, px, py, OAK_DARK)
            paint_pixel(rows, px + 1, py, shift(OAK_LIT, -8))
        return rows

    def spinning_wheel_rim(self, rng: random.Random) -> Grid:
        """Paint slightly darker oiled oak for the wheel rim, axle hub, and foot treadle."""
        rows = oak_grain(rng, WHEEL_RIM_MID, WHEEL_RIM_DARK, WHEEL_RIM_LIT)
        for y in range(SIZE):
            if y in (0, 31):
                for x in range(SIZE):
                    paint_pixel(rows, x, y, shift(WHEEL_RIM_DARK, rng.randint(-4, 4)))
        return rows

    def spinning_wheel_ring(self, rng: random.Random) -> Grid:
        """Paint a round rim on eight spokes, two pixels to a sixteenth of a block."""
        rows = blank_canvas()
        middle = WHEEL_PIXELS / 2
        for y in range(WHEEL_PIXELS):
            for x in range(WHEEL_PIXELS):
                dx, dy = x + 0.5 - middle, y + 0.5 - middle
                far = math.hypot(dx, dy)
                # The spokes run straight and across, so each of them keeps whole pixels.
                spoke = min(abs(dx), abs(dy)) < 1 or abs(abs(dx) - abs(dy)) < 0.9
                if far > middle or not (far > middle - 2.3 or spoke):
                    continue
                # Light falls on the upper edge of the rim, and its inner edge is dark.
                if far > middle - 1:
                    color = WHEEL_RIM_LIT if dy < 0 else WHEEL_RIM_MID
                elif far > middle - 2.3:
                    color = WHEEL_RIM_DARK
                else:
                    color = WHEEL_RIM_MID
                paint_pixel(rows, x, y, shift(color, rng.randint(-6, 6)))
        return rows

    def loom_wood(self, rng: random.Random) -> Grid:
        """Paint sturdy hand-planed oak frame beams with dark peg accents."""
        rows = oak_grain(rng, OAK_MID, OAK_DARK, OAK_LIT)
        for y in (3, 28):
            for x in range(SIZE):
                if x % 8 in (0, 1):
                    paint_pixel(rows, x, y, shift(OAK_DARK, rng.randint(-3, 3)))
        return rows

    def loom_warp(self, rng: random.Random) -> Grid:
        """Paint fine taut vertical cream warp threads with clean cutout gaps."""
        rows = blank_canvas()
        # Sixteen crisp 1px warp threads per tile look refined and airy through the loom.
        for x in range(SIZE):
            if x % 2 == 0:
                continue
            col_a, col_b = (
                (WOOL_HIGH, WOOL_MID) if (x % 4 == 1) else (WOOL_MID, WOOL_SHADE)
            )
            for y in range(SIZE):
                col = col_a if (y + x) % 3 == 0 else col_b
                if y in (0, 31):
                    col = blend_rgb(col, WOOL_DARK, 0.25)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def loom_cloth(self, rng: random.Random) -> Grid:
        """Paint the freshly woven lower wool web stretched inside the loom frame."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                twill = (x + y) % 4
                if twill == 0:
                    col = WOOL_HIGH
                elif twill == 1:
                    col = WOOL_MID
                elif twill == 2:
                    col = WOOL_SHADE
                else:
                    col = blend_rgb(WOOL_MID, WOOL_SHADE, 0.4)
                # Two plain dark weft accent stripes echo the wool blanket.
                if y in (20, 21, 22, 27, 28):
                    col = STRIPE_DARK if y in (21, 27) else STRIPE_MID
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def wool_blanket(self, rng: random.Random) -> Grid:
        """Paint a thick warm wool bed blanket with two plain dark brown cross stripes."""
        field = periodic_field(rng, ((8, 0.6), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            stripe = y in (6, 7, 8, 23, 24, 25)
            for x in range(SIZE):
                # Subtle soft twill weave keeps the cream blanket cozy without busy lines.
                twill = (x + y) % 4
                if twill == 0:
                    col = WOOL_HIGH
                elif twill in (1, 2):
                    col = WOOL_MID
                else:
                    col = blend_rgb(WOOL_MID, WOOL_SHADE, 0.55)
                if stripe:
                    col = STRIPE_DARK if y in (7, 24) else STRIPE_MID
                shade = round(field[y][x] * 5.0) + rng.randint(-3, 3)
                paint_pixel(rows, x, y, shift(col, shade))
        return rows

    def wool_carpet(self, rng: random.Random) -> Grid:
        """Paint a fully seamless low-contrast 32x32 woven wool carpet without any frame."""
        field = periodic_field(rng, ((8, 0.6), (4, 0.45), (2, 0.25)))
        soft_high = blend_rgb(WOOL_MID, WOOL_HIGH, 0.55)
        soft_shade = blend_rgb(WOOL_MID, WOOL_SHADE, 0.48)
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Calm low-contrast basket weave reads softly when tiled across a room.
                cell_x, cell_y = (x // 2) % 2, (y // 2) % 2
                over = (cell_x + cell_y) % 2 == 0
                if over:
                    col = soft_high if (x % 2 == 0) else WOOL_MID
                else:
                    col = WOOL_MID if (y % 2 == 0) else soft_shade
                # Subtle 16x16 woven diamond motif gives quiet hand-loomed rhythm.
                dx = abs(((x + 8) % 16) - 8)
                dy = abs(((y + 8) % 16) - 8)
                manhattan = dx + dy
                if manhattan == 5:
                    col = blend_rgb(col, WOOL_SHADE, 0.35)
                elif manhattan == 0:
                    col = blend_rgb(col, STRIPE_MID, 0.22)
                wave = math.sin(x * math.tau / SIZE) * math.cos(y * math.tau / SIZE)
                shade = round(field[y][x] * 5.0 + wave * 2.5) + rng.randint(-2, 2)
                paint_pixel(rows, x, y, shift(col, shade))
        return rows


def build(out: Output) -> None:
    """Collect block textures for the spinning wheel, loom, wool bed, and wool carpet."""
    painter = TextileBlockPainter()
    out.paint(
        f"{TEXTURES}/block",
        "textiles",
        {
            "spinning_wheel_wood": painter.spinning_wheel_wood,
            "spinning_wheel_rim": painter.spinning_wheel_rim,
            "spinning_wheel_ring": painter.spinning_wheel_ring,
            "loom_wood": painter.loom_wood,
            "loom_warp": painter.loom_warp,
            "loom_cloth": painter.loom_cloth,
            "wool_blanket": painter.wool_blanket,
            "wool_carpet": painter.wool_carpet,
        },
    )
    # Three sheets one behind the other look like solid wood, also from the side.
    ring: list[Card] = [
        {
            "texture": "ring",
            "from": [0, 5, z],
            "to": [11, 16, z],
            "uv": [0, 0, WHEEL_PIXELS, WHEEL_PIXELS],
            "pivot": [5.5, 10.5, z],
            "rotate": [0, 0, 0],
            "shade": [0.85, 1.0],
        }
        for z in (6.1, 6.5, 6.9)
    ]
    out.model("spinning-wheel", {"ring": "block/spinning_wheel_ring"}, ring)
