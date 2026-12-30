"""Paint inventory icons and 3D held textures for windmill sails and lime powder."""

from __future__ import annotations

import random

from canvas import RGB, SIZE, Grid, Sprite, blank_canvas, paint_pixel, shift
from common import TEXTURES, Output

# Distinct palette: cool chalky grey-white lime separates clearly from salt, flour, and bone meal.
POWER_ITEM_PALETTE: dict[str, RGB] = {
    # Unbleached sail linen
    "S": (236, 226, 204),
    "s": (214, 202, 174),
    "m": (182, 168, 140),
    "t": (142, 126, 100),
    # Wooden sail battens
    "w": (162, 120, 72),
    "d": (106, 74, 40),
    # Cool matte ash-grey lime powder (neither blue-crystal salt nor warm-tan bone meal)
    "L": (222, 224, 218),
    "l": (194, 198, 190),
    "g": (158, 162, 154),
    "G": (122, 126, 120),
    # Warm pale sedimentary limestone fragments with faint horizontal bedding bands.
    "K": (236, 231, 214),
    "k": (216, 210, 190),
    "b": (188, 180, 158),
    "B": (146, 138, 118),
}

POWER_ITEM_ICONS: dict[str, Sprite] = {
    # Folded cream linen sail bundle tied across two wooden lattice bars.
    "windmill_sail": (
        1,
        2,
        [
            " dwwwwwwwwwwd ",
            "  SSSSSSSSSS  ",
            " SsssmSSsmssS ",
            " SsmssSSssmsS ",
            "  dttttttttd  ",
            "  ssssmmssss  ",
            " SmmssssssmmS ",
            " ssmmtssmmss  ",
            "  dwwwwwwwwd  ",
            "   mmmmmmmm   ",
        ],
    ),
    # Low flat matte pile of pale ash-grey slaked lime powder.
    "lime": (
        1,
        5,
        [
            "     LLLL     ",
            "    LLlLLl    ",
            "   LLllgllL   ",
            "  llLllLllgl  ",
            " gllllgllllgg ",
            "gGllgGllgGlgGg",
            " GGGggggggGGG ",
        ],
    ),
    # Two broken pale grey-white limestone shards showing faint horizontal strata bands.
    "limestone_chunk": (
        1,
        3,
        [
            "  KKKKKK      ",
            " KkkkkkkK     ",
            " Kbbbbbbk     ",
            " KkkkkkkkK  KK",
            " bbbbbbbbK KkK",
            " kkkkkkkB  kbB",
            " BkkkkkB   BB ",
            "  BBBBB       ",
        ],
    ),
}


class PowerItemPainter:
    """Paint 3D held item textures for windmill sails and lime powder."""

    def windmill_sail(self, rng: random.Random) -> Grid:
        """Paint neatly folded linen sailcloth banded with stitching and wooden batten strips."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                if y in (2, 3, 28, 29):
                    col = (162, 120, 72) if y in (2, 28) else (106, 74, 40)
                elif y in (14, 15):
                    col = (142, 126, 100) if x % 2 == 0 else (182, 168, 140)
                else:
                    weave = (x + y) % 2 == 0
                    col = (232, 222, 198) if weave else (206, 194, 168)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def lime(self, rng: random.Random) -> Grid:
        """Paint fine matte cool grey-white lime powder without crystal sparkles."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                speck = rng.choice(
                    ((222, 224, 218), (200, 204, 196), (182, 186, 178), (212, 216, 210))
                )
                paint_pixel(rows, x, y, shift(speck, rng.randint(-3, 3)))
        return rows

    def limestone_chunk(self, rng: random.Random) -> Grid:
        """Paint pale warm-grey sedimentary limestone with faint horizontal bedding streaks."""
        rows = blank_canvas()
        for y in range(SIZE):
            # Faint horizontal bedding lines echo natural limestone strata.
            band = y % 7
            if band == 0:
                base = (188, 180, 158)
            elif band in (2, 3):
                base = (228, 222, 204)
            elif band == 5:
                base = (206, 198, 178)
            else:
                base = (218, 212, 192)
            for x in range(SIZE):
                wave = 4 if ((x // 5 + y) % 4 == 0) else 0
                paint_pixel(rows, x, y, shift(base, wave + rng.randint(-4, 4)))
        return rows


def build(out: Output) -> None:
    """Collect icons and 3D held textures for windmill-sail, lime, and limestone-chunk."""
    painter = PowerItemPainter()
    out.icons(POWER_ITEM_ICONS, POWER_ITEM_PALETTE)
    out.paint(
        f"{TEXTURES}/item3d",
        "power_items",
        {
            "windmill_sail": painter.windmill_sail,
            "lime": painter.lime,
            "limestone_chunk": painter.limestone_chunk,
        },
    )
