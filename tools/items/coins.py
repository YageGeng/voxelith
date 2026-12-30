"""Paint the square-holed copper coin icon and its 3D held-item face and rim textures."""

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
    paint_pixel,
    shift,
)
from common import TEXTURES, Output

# Aged copper coin tones with faint patina hints so coins separate clearly from raw nuggets/bits.
COIN_PALETTE: dict[str, RGB] = {
    "H": (244, 198, 124),  # burnished coin rim highlight
    "C": (208, 142, 74),  # aged copper coin face
    "c": (162, 98, 48),  # shaded coin rim / lip
    "k": (106, 62, 32),  # deep stack crevice shadow
}

COIN_ICON_SPRITES: dict[str, Sprite] = {
    # Three equal-width stacked square-holed cash coins (2x2 space renders as a crisp square hole).
    "copper_coin": (
        1,
        1,
        [
            "   HHHHHHHH   ",
            " HHCCCCCCCCcH ",
            "HCCCCCHHCCCCcH",
            "HCCCCc  cCCCcH",
            "HCCCCc  cCCCcH",
            "HCCCCCccCCCCcH",
            " kcCCCCCCCCck ",
            "  kkkkkkkkkk  ",
            " HCCCCCCCCCck ",
            " kccCCCCCCcck ",
            "  kkkkkkkkkk  ",
            " HCCCCCCCCCck ",
            " kccCCCCCCcck ",
            "  kkkkkkkkkk  ",
        ],
    ),
}

# The faces of the coin in the hand, which is less yellow than the icon.
COIN_FACE_DARK: RGB = (114, 68, 34)
COIN_FACE_MID: RGB = (188, 124, 62)
COIN_FACE_LIT: RGB = (232, 180, 106)
COIN_PATINA: RGB = (112, 148, 128)

# The coin as the sign of all traders, in the yellow threads of their banner.
COIN_EMBLEM: tuple[str, ...] = (
    ".....oooooo.....",
    "...ooLLLLLLoo...",
    "..oLLCCCCCCLLo..",
    ".oLCLCCCCCCLCLo.",
    ".oLCLCCCCCCLCLo.",
    "oLCLCCooooCCLCLo",
    "oLCLCCo..oCCLCLo",
    "oLCLCCo..oCCLCLo",
    "oLCLCCo..oCCLCLo",
    "oLCLCCo..oCCLCLo",
    "oLCLCCooooCCLCLo",
    ".oLCLCCCCCCLCLo.",
    ".oLCLCCCCCCLCLo.",
    "..oLLCCCCCCLLo..",
    "...ooCCCCCCoo...",
    ".....oooooo.....",
)
COIN_EMBLEM_PALETTE: dict[str, RGB] = {
    "o": (138, 92, 40),
    "C": (206, 154, 68),
    "L": (242, 206, 112),
}


class CoinPainter:
    """Paint aged square-holed copper coin textures for held and dropped stacks."""

    def copper_coin_face(self, rng: random.Random) -> Grid:
        """Paint a burnished antique copper surface (the 3D boxes carve out the real square hole)."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                dist = math.hypot(x - 15.5, y - 15.5)
                if dist < 11.0:
                    col = blend_rgb(
                        COIN_FACE_MID, COIN_FACE_LIT, (1.0 - dist / 11.0) * 0.48
                    )
                else:
                    col = blend_rgb(
                        COIN_FACE_MID, COIN_FACE_DARK, min(0.65, (dist - 11.0) / 8.0)
                    )
                if (x + y) % 9 == 0:
                    col = shift(col, 6)
                if rng.random() < 0.045:
                    col = blend_rgb(col, COIN_PATINA, 0.45)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def copper_coin_edge(self, rng: random.Random) -> Grid:
        """Paint horizontal grooves across the coin stack edge so individual coins stay distinct."""
        rows = blank_canvas()
        for y in range(SIZE):
            band = y % 6
            if band == 0:
                base = COIN_FACE_LIT
            elif band in (1, 2):
                base = COIN_FACE_MID
            elif band == 5:
                base = COIN_FACE_DARK
            else:
                base = blend_rgb(COIN_FACE_MID, COIN_FACE_DARK, 0.4)
            for x in range(SIZE):
                col = base
                if rng.random() < 0.03:
                    col = blend_rgb(col, COIN_PATINA, 0.4)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows


def build(out: Output) -> None:
    """Collect the copper coin inventory icon and 3D stack textures."""
    painter = CoinPainter()
    out.icons(COIN_ICON_SPRITES, COIN_PALETTE)
    out.paint(
        f"{TEXTURES}/item3d",
        "coins",
        {
            "copper_coin_face": painter.copper_coin_face,
            "copper_coin_edge": painter.copper_coin_edge,
        },
    )
