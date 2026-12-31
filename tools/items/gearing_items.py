"""Paint inventory icons and 3D held textures for gearing components and iron chains."""

from __future__ import annotations

import random

from blocks.power import (
    COG_HI,
    COG_LO,
    COG_MID,
    DARK_OAK_HI,
    DARK_OAK_LO,
    DARK_OAK_MID,
    OAK_DARK,
    OAK_LIT,
    OAK_MID,
)
from canvas import (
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
from items.bronze import BRONZE_RAMPS
from items.iron import IRON_RAMP

# Hardwood gear set palette: pale hornbeam cogs over a darker oiled-oak short axle.
WOODEN_GEARS_PALETTE: dict[str, RGB] = {
    "H": (224, 186, 128),
    "M": COG_MID,
    "S": COG_LO,
    "D": (82, 54, 28),
    "A": DARK_OAK_HI,
    "a": DARK_OAK_MID,
    "x": DARK_OAK_LO,
}

# Tin-bronze gear set palette: gleaming golden-ochre bronze clearly separated from wood.
_TIN_BRONZE = BRONZE_RAMPS["tin_bronze"]
BRONZE_GEARS_PALETTE: dict[str, RGB] = {
    "H": (252, 232, 158),
    "M": _TIN_BRONZE.mid,
    "S": _TIN_BRONZE.shade,
    "D": _TIN_BRONZE.dark,
    "A": (136, 132, 136),
    "a": (86, 82, 84),
    "x": (50, 46, 48),
}

# Open hardwood gearbox housing palette with aged-bronze shaft hole bushings.
GEARBOX_CASE_PALETTE: dict[str, RGB] = {
    "L": (206, 162, 106),
    "o": OAK_MID,
    "d": OAK_DARK,
    "i": (70, 46, 26),
    "B": (232, 192, 112),
    "b": (152, 112, 54),
    "k": (48, 42, 40),
}

# Dark forged-iron chain palette echoing IRON_RAMP: dark body with restrained steel edge glint.
IRON_CHAIN_PALETTE: dict[str, RGB] = {
    "W": (196, 206, 220),
    "S": (128, 134, 146),
    "M": (82, 76, 76),
    "D": IRON_RAMP.shade,
    "k": IRON_RAMP.dark,
}

# Shared 3-gear silhouette on a short horizontal axle with crisp alternating tooth notches.
GEAR_SET_SPRITE: Sprite = (
    1,
    1,
    [
        "  H  H        ",
        " HMHMS        ",
        " SMMDS  H H   ",
        " HHMMS  SMS   ",
        " SDDSD HMMH H ",
        "aHMMMa HMMSaMH",
        "aSMMSaASMMSaSH",
        "xDDDSxxSDDSxSD",
        " HMMH  HMMH S ",
        " SDDSD SDSD   ",
        " HHMMS  D D   ",
        " SMMDS        ",
        " SMMSD        ",
        "  D  D        ",
    ],
)

GEARING_ICONS: dict[str, Sprite] = {
    # Open-top oak frame box: 3/4 view showing side shaft holes, back wall, and hollow cavity.
    "gearbox_case": (
        1,
        1,
        [
            "  LLLLLLLLLL  ",
            " LooooooooooL ",
            " Lo  dddd  oL ",
            "LLo        oLL",
            "LBb        bBL",
            "Lb   iiii   bL",
            "LBB        BBL",
            "LoLddddddddLoL",
            "LooddddddddooL",
            "LooooooooooooL",
            "LddddddddddddL",
            " kddddddddddk ",
        ],
    ),
    # Neat coil of four bold interlocking dark forged-iron links with clear hollow centers.
    "iron_chain": (
        1,
        2,
        [
            "  SWWSS       ",
            " SM   MD  SWW ",
            " MD   SM SM  M",
            " DMMMMDW MD  S",
            "  S  DWMMDM  M",
            " SM   M  SM  D",
            " MD   SM  DWWD",
            " SM  SM   SM  ",
            "  WWSDWWSSMD  ",
            "   SM    SM   ",
            "   DDMMMMDD   ",
        ],
    ),
}


class GearingItemPainter:
    """Paint 3D held textures for wooden/bronze gears, gearbox cases, and iron chains."""

    def wooden_gears(self, rng: random.Random) -> Grid:
        """Paint warm pale hornbeam hardwood with fine cut teeth bands for wooden gear faces."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.2)))
        rows = blank_canvas()
        for y in range(SIZE):
            tooth_band = y % 4 == 0
            for x in range(SIZE):
                val = 0.5 + 0.32 * field[y][x]
                col = blend_rgb(COG_LO, COG_HI, max(0.0, min(1.0, val * 1.15)))
                if tooth_band:
                    col = blend_rgb(col, COG_LO, 0.48)
                elif (x + y // 6) % 7 == 0:
                    col = blend_rgb(col, COG_MID, 0.35)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def wooden_gears_axle(self, rng: random.Random) -> Grid:
        """Paint darker oiled oak grain for the short axle connecting wooden gears."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            grain = y % 5 == 0
            for x in range(SIZE):
                val = 0.5 + 0.3 * field[y][x]
                col = blend_rgb(DARK_OAK_LO, DARK_OAK_HI, max(0.0, min(1.0, val)))
                if grain:
                    col = blend_rgb(col, DARK_OAK_LO, 0.5)
                elif x in (7, 23) and 13 <= y <= 17:
                    col = blend_rgb(col, COG_MID, 0.45)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def bronze_gears(self, rng: random.Random) -> Grid:
        """Paint smooth hammered golden-ochre tin bronze matching the alloy tool ramp."""
        field = periodic_field(rng, ((8, 0.65), (4, 0.4), (2, 0.2)))
        rows = blank_canvas()
        for y in range(SIZE):
            ridge = y % 8 in (1, 2)
            groove = y % 8 == 0
            for x in range(SIZE):
                val = 0.5 + 0.36 * field[y][x]
                col = blend_rgb(
                    _TIN_BRONZE.body_dark,
                    _TIN_BRONZE.body_warm,
                    max(0.0, min(1.0, val * 1.1)),
                )
                if ridge:
                    col = blend_rgb(col, _TIN_BRONZE.hi, 0.36)
                elif groove:
                    col = blend_rgb(col, _TIN_BRONZE.dark, 0.42)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def bronze_gears_axle(self, rng: random.Random) -> Grid:
        """Paint dark brushed forged bronze-iron for the axle inside the bronze gear set."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            streak = y % 4 == 1
            for x in range(SIZE):
                val = 0.5 + 0.3 * field[y][x]
                col = blend_rgb((46, 42, 42), (110, 104, 100), max(0.0, min(1.0, val)))
                if streak:
                    col = blend_rgb(col, (148, 144, 140), 0.28)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def gearbox_case(self, rng: random.Random) -> Grid:
        """Paint sturdy framed oak boards with recessed edge bevels and corner wooden pegs."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.2)))
        rows = blank_canvas()
        for y in range(SIZE):
            plank_seam = y in (0, 15, 31)
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                val = 0.5 + 0.32 * field[y][x]
                col = blend_rgb(OAK_DARK, OAK_LIT, max(0.0, min(1.0, val)))
                if (y + x // 8) % 6 == 0:
                    col = blend_rgb(col, OAK_DARK, 0.32)
                if plank_seam or edge == 0:
                    col = OAK_DARK
                elif edge == 1:
                    col = blend_rgb(col, OAK_LIT, 0.35)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        # Corner wooden dowel pegs reinforce the joinery.
        for px, py in ((4, 4), (26, 4), (4, 26), (26, 26)):
            paint_pixel(rows, px, py, DARK_OAK_LO)
            paint_pixel(rows, px + 1, py, OAK_LIT)
            paint_pixel(rows, px, py + 1, DARK_OAK_LO)
            paint_pixel(rows, px + 1, py + 1, DARK_OAK_MID)
        return rows

    def gearbox_case_end(self, rng: random.Random) -> Grid:
        """Paint oak end-wall framing with aged-bronze trim along the hole-facing edges."""
        rows = self.gearbox_case(rng)
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                if edge in (1, 2, 3):
                    # Uniform bronze framing avoids stretching a painted circle on narrow strips.
                    col = (206, 168, 92) if edge == 2 else (120, 88, 40)
                    paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def iron_chain(self, rng: random.Random) -> Grid:
        """Paint dark hammered forged iron matching IRON_RAMP with subtle cold bevel edges."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.2)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = 0.5 + 0.34 * field[y][x]
                col = blend_rgb(
                    IRON_RAMP.body_dark,
                    IRON_RAMP.body_mid,
                    max(0.0, min(1.0, val * 1.1)),
                )
                if y in (1, 2, SIZE - 3, SIZE - 2):
                    col = blend_rgb(col, IRON_RAMP.edge_mid, 0.38)
                elif y in (0, SIZE - 1):
                    col = IRON_RAMP.dark
                elif (x * 5 + y * 7) % 23 == 0:
                    col = blend_rgb(col, IRON_RAMP.fleck_hi, 0.22)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def iron_chain_hi(self, rng: random.Random) -> Grid:
        """Paint slightly burnished dark forged iron to separate upright interlocking links."""
        field = periodic_field(rng, ((8, 0.65), (4, 0.4), (2, 0.2)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = 0.5 + 0.34 * field[y][x]
                col = blend_rgb(
                    (58, 50, 46),
                    (118, 118, 124),
                    max(0.0, min(1.0, val * 1.05)),
                )
                if y in (1, 2, SIZE - 3, SIZE - 2):
                    col = blend_rgb(col, IRON_RAMP.edge_mid, 0.5)
                elif y in (0, SIZE - 1):
                    col = IRON_RAMP.dark
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows


def build(out: Output) -> None:
    """Emit icons and 3D held textures for wooden/bronze gears, gearbox case, and iron chain."""
    out.icons({"wooden_gears": GEAR_SET_SPRITE}, WOODEN_GEARS_PALETTE)
    out.icons({"bronze_gears": GEAR_SET_SPRITE}, BRONZE_GEARS_PALETTE)
    out.icons({"gearbox_case": GEARING_ICONS["gearbox_case"]}, GEARBOX_CASE_PALETTE)
    out.icons({"iron_chain": GEARING_ICONS["iron_chain"]}, IRON_CHAIN_PALETTE)

    painter = GearingItemPainter()
    out.paint(
        f"{TEXTURES}/item3d",
        "gearing_items",
        {
            "wooden_gears": painter.wooden_gears,
            "wooden_gears_axle": painter.wooden_gears_axle,
            "bronze_gears": painter.bronze_gears,
            "bronze_gears_axle": painter.bronze_gears_axle,
            "gearbox_case": painter.gearbox_case,
            "gearbox_case_end": painter.gearbox_case_end,
            "iron_chain": painter.iron_chain,
            "iron_chain_hi": painter.iron_chain_hi,
        },
    )
