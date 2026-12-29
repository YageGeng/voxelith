"""Paint textile item textures (raw wool, yarn, thread, cloth, blanket) and their icons."""

from __future__ import annotations

import math
import random

from canvas import (
    OPAQUE,
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    blend_rgb,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output

# Warm unbleached wool palette matching the sheep fleece tones.
WOOL_HIGH: RGB = (236, 224, 198)
WOOL_MID: RGB = (214, 196, 166)
WOOL_SHADE: RGB = (176, 156, 126)
WOOL_DARK: RGB = (132, 112, 86)

# Cool silver-beige linen palette clearly distinct from warm wool.
LINEN_HIGH: RGB = (220, 222, 214)
LINEN_MID: RGB = (184, 188, 178)
LINEN_SHADE: RGB = (142, 148, 138)
LINEN_DARK: RGB = (98, 104, 96)

# Plain dark umber-charcoal stripes and trims for wool blankets and winter garments.
STRIPE_DARK: RGB = (74, 56, 46)
STRIPE_MID: RGB = (108, 82, 64)

# Shared icon palette for textile items, winter wool garments, and copper shears.
TEXTILE_PALETTE: dict[str, RGB] = {
    # Warm wool
    "W": WOOL_HIGH,
    "w": WOOL_MID,
    "m": WOOL_SHADE,
    "d": WOOL_DARK,
    # Cool linen
    "L": LINEN_HIGH,
    "l": LINEN_MID,
    "s": LINEN_SHADE,
    "c": LINEN_DARK,
    # Dark brown-charcoal stripes, trims, and horn buttons
    "t": STRIPE_MID,
    "k": STRIPE_DARK,
    # Wooden spool & horn buttons
    "b": (158, 112, 66),
    "B": (110, 74, 42),
}

TEXTILE_ICONS: dict[str, Sprite] = {
    # Fluffy cloud-like tuft of warm raw fleece straight off the sheep.
    "wool": (
        1,
        2,
        [
            "   WW   WW    ",
            "  WwwWWWwwW   ",
            " WwWWwWwWWwW  ",
            "WWwwwwWWwwwWW ",
            "WwwmwwwwwwmwW ",
            "WWwwWWwwmwwWW ",
            " wmmwmmwwmmd  ",
            "  dmmwmmmmmdd ",
            "   dmmmdmmdd  ",
            "    dd   dd   ",
        ],
    ),
    # Round wound ball of warm wool yarn with crisp diagonal strands and a loose tail.
    "wool_yarn": (
        2,
        2,
        [
            "    WWWW      ",
            "  WWdWWdWW    ",
            " WwWdwWdwWW   ",
            "WdwWWdwWWdwW  ",
            "WWdwWWdwWdwW  ",
            "wWWdWWdwWWdw  ",
            "mwWdWWdWWdmd  ",
            " dmmwddwmmmd  ",
            "  dmmmmdd  w  ",
            "   dddddd wwd ",
            "         mdd  ",
        ],
    ),
    # Cool grey-beige linen thread wound neatly in horizontal rows on a wooden spool.
    "linen_thread": (
        3,
        1,
        [
            " bbbbbbbb ",
            "BbbbbbbbbB",
            "  LLLLLL  ",
            "  llssll  ",
            "  LLLLll  ",
            "  ssllss  ",
            "  llLLLL  ",
            "  llssll  ",
            "  LLLLll  ",
            "  ssllss  ",
            " bbbbbbbb ",
            "BbbbbbbbbB",
            "BBBBBBBBBB",
        ],
    ),
    # Thick folded bolt of warm wool cloth with a chunky two-layer rounded fold.
    "wool_cloth": (
        1,
        3,
        [
            "   WWWWWWWWW  ",
            "  WwwwwwwwwWW ",
            " WwwmwwwmwwmW ",
            "WwwmwwwmwwwwW ",
            "WmmwwwwwwwmmW ",
            "dmmmmmmmmmmmd ",
            "WwwwwwwwwwmWd ",
            "wmmmmmmmmmmm  ",
            " ddddddddddd  ",
        ],
    ),
    # Thin wide folded stack of cool linen cloth with a crisp turned corner.
    "linen_cloth": (
        1,
        4,
        [
            "  LLLLLLLLLL  ",
            " LlllllllllLL ",
            "LssssssssssL  ",
            " ccccccccccLL ",
            "  LllllllllsL ",
            " Lsssssssssc  ",
            "  ccccccccc   ",
        ],
    ),
    # Rolled warm wool blanket with visible spiral end on the left and two dark stripes.
    "wool_blanket": (
        1,
        3,
        [
            "  WWWWWWWWW   ",
            " WwWwkwwkWWw  ",
            "WmdWkwwkWwwwW ",
            "wdwWkwwkWwwwW ",
            "wmdwkwwkwwwwW ",
            "wdwmkwwkmmmmW ",
            "wmdmkwwkmmmmd ",
            " dmmkwwkmmmd  ",
            "  dddddddddd  ",
        ],
    ),
    # Thick warm cream wool winter coat with dark wool trim, wooden buttons, and belt.
    "wool_coat": (
        1,
        1,
        [
            "   kk  kk     ",
            "  kWWkkWWk    ",
            " WWwWmkWwWW   ",
            "WWwwWtkWwwWW  ",
            "wWwwWmkWwwWw  ",
            "km wWtkWw mk  ",
            "   kbbbbk     ",
            "   WwmkwW     ",
            "   wWmkWw     ",
            "   WmmkmW     ",
            "   kkkkkk     ",
        ],
    ),
    # Warm cream wool winter trousers with dark belt waistband, taupe knee patches, and cuffs.
    "wool_trousers": (
        3,
        2,
        [
            "  kbbbbbbk  ",
            " WwwmkmwwW  ",
            " wwWmmmWww  ",
            " wwwW Wwww  ",
            " wm  k  mw  ",
            " www   www  ",
            " wmw   wmw  ",
            " wmw   wmw  ",
            " wdw   wdw  ",
            " www   www  ",
            " kkk   kkk  ",
            " ddd   ddd  ",
        ],
    ),
}


class TextileSurfacePainter:
    """Paint seamless wool, linen, and blanket textures for 3D held items."""

    def wool_raw(self, rng: random.Random) -> Grid:
        """Paint fluffy curled tufts of unbleached warm sheep fleece."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.65), (2, 0.3)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                curl = math.sin(x * 0.7 + field[y][x] * 3.0) * math.cos(y * 0.65)
                val = 0.5 + 0.38 * field[y][x] + 0.16 * curl
                if val > 0.72:
                    col = WOOL_HIGH
                elif val > 0.42:
                    col = blend_rgb(WOOL_MID, WOOL_HIGH, (val - 0.42) / 0.3)
                elif val > 0.22:
                    col = blend_rgb(WOOL_SHADE, WOOL_MID, (val - 0.22) / 0.2)
                else:
                    col = WOOL_DARK
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    def wool_yarn(self, rng: random.Random) -> Grid:
        """Paint crisp diagonal wrapped wool yarn strands around a ball."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Criss-cross overlapping wind bands clearly read as a ball of yarn.
                band_a = (x + y * 2) % 6
                band_b = (x * 2 - y) % 8
                if band_a == 0 or band_b == 0:
                    col = WOOL_DARK
                elif band_a in (1, 2):
                    col = WOOL_HIGH
                elif band_a in (3, 4):
                    col = WOOL_MID
                else:
                    col = WOOL_SHADE
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def linen_thread(self, rng: random.Random) -> Grid:
        """Paint tight parallel horizontal cool-grey linen thread wraps for a spool."""
        rows = blank_canvas()
        for y in range(SIZE):
            groove = y % 3
            for x in range(SIZE):
                twist = (x + y) % 4 == 0
                if groove == 0:
                    col = LINEN_SHADE
                elif groove == 1:
                    col = LINEN_HIGH if twist else LINEN_MID
                else:
                    col = LINEN_MID if twist else LINEN_SHADE
                if x in (0, SIZE - 1):
                    col = blend_rgb(col, LINEN_DARK, 0.25)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def wool_cloth(self, rng: random.Random) -> Grid:
        """Paint thick warm fulled wool twill cloth."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Heavy 2x2 diagonal twill weave reads thicker than plain linen.
                twill = (x + y) % 4
                if twill == 0:
                    col = WOOL_HIGH
                elif twill == 1:
                    col = WOOL_MID
                elif twill == 2:
                    col = WOOL_SHADE
                else:
                    col = blend_rgb(WOOL_MID, WOOL_SHADE, 0.45)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def linen_cloth(self, rng: random.Random) -> Grid:
        """Paint crisp finer plain-weave cool grey-beige linen cloth."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                warp = (x + y) % 2 == 0
                slub = (y % 7 == 0 and x % 5 < 3) or (x % 9 == 0 and y % 4 < 2)
                if warp:
                    col = LINEN_HIGH if slub else LINEN_MID
                else:
                    col = LINEN_SHADE if not slub else LINEN_MID
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def wool_blanket(self, rng: random.Random) -> Grid:
        """Paint warm wool cloth crossed by two plain dark brown stripes."""
        rows = self.wool_cloth(rng)
        for y in range(SIZE):
            if y in (6, 7, 8, 23, 24, 25):
                col = STRIPE_DARK if y in (7, 24) else STRIPE_MID
                for x in range(SIZE):
                    weave = 6 if (x + y) % 2 == 0 else -6
                    rows[y][x] = (*shift(col, weave + rng.randint(-3, 3)), OPAQUE)
        return rows

    def wool_blanket_end(self, rng: random.Random) -> Grid:
        """Paint the spiral cross-section seen on the ends of a rolled blanket."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                dx, dy = x - 15.5, y - 15.5
                dist = math.hypot(dx, dy)
                ang = math.atan2(dy, dx)
                spiral = (dist * 0.48 + ang / math.tau) % 1.0
                if dist > 14.5 or spiral < 0.22:
                    col = WOOL_DARK
                elif spiral < 0.55:
                    col = WOOL_MID
                else:
                    col = WOOL_HIGH
                if 8.5 < dist < 10.5:
                    col = blend_rgb(col, STRIPE_DARK, 0.55)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows


def build(out: Output) -> None:
    """Collect textile item icons and 3D held textures."""
    painter = TextileSurfacePainter()
    out.icons(TEXTILE_ICONS, TEXTILE_PALETTE)
    out.paint(
        f"{TEXTURES}/item3d",
        "textiles",
        {
            "wool_raw": painter.wool_raw,
            "wool_yarn": painter.wool_yarn,
            "linen_thread": painter.linen_thread,
            "wool_cloth": painter.wool_cloth,
            "linen_cloth": painter.linen_cloth,
            "wool_blanket": painter.wool_blanket,
            "wool_blanket_end": painter.wool_blanket_end,
        },
    )
