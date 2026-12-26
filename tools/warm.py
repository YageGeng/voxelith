"""Generate textures, item icons and UI sprites for preservation, warmth and garments.

Every image uses its own logical name as seed so repeated runs produce byte-identical PNGs.
"""

from __future__ import annotations

import math
import random

from common import RGB, RGBA, TEXTURES, Grid, Output, Sprite
from pottery import (
    CLAY_FIRED_BASE,
    CLAY_FIRED_DARK,
    CLAY_FIRED_SOOT,
    CLAY_FIRED_WARM,
    SLIP_BAND_DARK,
    SLIP_BAND_LIGHT,
    clay_fired,
)
from texgen import (
    OPAQUE,
    SIZE,
    blank_canvas,
    blend_rgb,
    encode,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
)

# Dimensions of small HUD icons and the stretched frost overlay.
UI_ICON_SIZE = 16
SLOT_ICON_SIZE = 24
FROST_W = 640
FROST_H = 360

# Granary materials sampled from existing planks, reed_chest, thatch and wattle_and_daub.
OAK_DARK: RGB = (92, 56, 26)
OAK_MID: RGB = (138, 92, 46)
OAK_LIGHT: RGB = (176, 128, 72)
PLANK_MID: RGB = (191, 140, 79)
PLANK_DARK: RGB = (136, 85, 24)
PLANK_LIGHT: RGB = (217, 166, 105)
DAUB_DARK: RGB = (156, 138, 112)
DAUB_MID: RGB = (192, 174, 144)
DAUB_LIGHT: RGB = (212, 196, 168)
REED_DARK: RGB = (132, 108, 56)
REED_MID: RGB = (174, 149, 88)
REED_LIGHT: RGB = (210, 185, 118)
GRAIN_GOLD: RGB = (224, 180, 72)
GRAIN_DARK: RGB = (168, 122, 40)
SEED_BUFF: RGB = (182, 172, 142)
SEED_SPECK: RGB = (88, 82, 62)

# Dried clay seal: cooler, paler river-clay buff so it reads dry-sealed, not raw wet blue.
SEAL_DARK: RGB = (114, 116, 112)
SEAL_MID: RGB = (148, 150, 142)
SEAL_LIGHT: RGB = (178, 180, 168)
SEAL_THUMB: RGB = (94, 96, 92)

# Meal fill inside an open crock: hearty porridge-stew with carrot and grain specks.
MEAL_BROTH_DARK: RGB = (146, 112, 66)
MEAL_BROTH_MID: RGB = (186, 150, 96)
MEAL_BROTH_LIGHT: RGB = (216, 184, 126)
MEAL_CARROT: RGB = (218, 108, 42)
MEAL_GRAIN: RGB = (232, 196, 92)
MEAL_HERB: RGB = (96, 122, 58)

# Crock texture vertical band rows on 32x32 sheet (y=0 top, y=31 bottom).
# Pattern is 7 layers high (14 px), mapped from block y=0..7 -> rows 18..31.
CROCK_LIP_ROWS = (18, 19)
CROCK_LEDGE_ROWS = (20, 21)
CROCK_GROOVE_ROW = 22
CROCK_SLIP_ROWS = (24, 25, 26)
CROCK_FOOT_ROW = 29

# Item icon palette (16x16 sprites scaled 2x with texgen.item_icon dark (46,37,35) outline).
WARM_ICON_PALETTE: dict[str, RGB] = {
    # Fired earthenware terracotta (matches pottery.py).
    "t": (176, 103, 57),
    "T": (208, 136, 78),
    "d": (124, 69, 40),
    "s": (82, 46, 28),
    "c": (222, 186, 128),  # cream slip band
    # Crock meal fill (warm broth + carrot + herb).
    "m": (198, 160, 104),
    "M": (232, 200, 138),
    "o": (224, 106, 40),
    "h": (98, 128, 60),
    # Dried clay seal with thumb dimples.
    "a": (154, 158, 152),
    "A": (190, 196, 190),
    "e": (106, 110, 108),
    # Unbleached flax linen fabric.
    "f": (224, 216, 194),
    "F": (244, 238, 222),
    "w": (184, 174, 148),
    "u": (146, 136, 114),
    "k": (110, 96, 76),  # hemp cord / seam
    # Shaggy reed rainwear (dry grass + reeds + dark cord).
    "r": (178, 150, 86),
    "R": (214, 188, 114),
    "y": (234, 212, 136),
    "n": (132, 106, 52),
    "b": (96, 72, 36),
}

# 16x16 item sprites (32x32 after 2x nearest scale + 1px dark outline in sprite space).
WARM_ICON_SPRITES: dict[str, Sprite] = {
    # Empty preserving crock: plump terracotta jar, recessed lid-seat rim, cream slip band.
    "crock": (
        3,
        2,
        [
            "  dddddd  ",
            " dsTTTTsd ",
            " dssTTssd ",
            " dTddddTd ",
            "dttttttttd",
            "dttTTTTttd",
            "dccccccccd",
            "dttttttttd",
            " dttttttd ",
            "  dttttd  ",
            "   dddd   ",
        ],
    ),
    # Open crock with meal: mounded creamy stew, carrot chunks and herb peeking over rim.
    "crock_meal": (
        3,
        2,
        [
            "   MmoM   ",
            "  mMoMmM  ",
            " dTMhmMTd ",
            " dTmmmmTd ",
            "dTddTTddTd",
            "dttttttttd",
            "dccccccccd",
            "dttttttttd",
            " dttttttd ",
            "  dttttd  ",
            "   dddd   ",
        ],
    ),
    # Sealed crock: cool pale-clay domed seal covering top with three pressed dimples.
    "crock_sealed": (
        3,
        2,
        [
            "  AAAAAA  ",
            " AaAeAeAa ",
            "aAeAAAAeAa",
            " aAAAAAAa ",
            "dTaaaaaaTd",
            "dttttttttd",
            "dccccccccd",
            "dttttttttd",
            " dttttttd ",
            "  dttttd  ",
            "   dddd   ",
        ],
    ),
    # Coarse unbleached flax tunic with laced V-neck and subtle horizontal linen slub.
    "flax_shirt": (
        1,
        2,
        [
            "   ffkfkff    ",
            "  FFfFkfFFF   ",
            " fFFfukuFFff  ",
            "fFFfwwwwwfFFf ",
            "ffw fffff wff ",
            "uu  fFFff  uu ",
            "    fwwff     ",
            "    fffff     ",
            "    ffwwf     ",
            "    fFFff     ",
            "    uwuwu     ",
        ],
    ),
    # Flax trousers with hemp drawstring waist and folded cuffs.
    "flax_trousers": (
        3,
        2,
        [
            "  kkkkkk  ",
            " FffwwffF ",
            " ffFwwFff ",
            " fffFFfff ",
            " fff  fff ",
            " fww  wwf ",
            " fff  fff ",
            " ffF  Fff ",
            " wff  ffw ",
            " fff  fff ",
            " uuu  uuu ",
            " www  www ",
        ],
    ),
    # Layered reed coat (mino): wide-shouldered shaggy thatch cape with jagged uneven hem.
    "reed_coat": (
        1,
        1,
        [
            "    bkkkkb    ",
            "   rRRyRRrr   ",
            "  rRyrRrRyRr  ",
            " nrRrrnrrRrrn ",
            "rbnbbbbbbbbnbr",
            "yRrRyRrRyRrRyR",
            "rRrrnrrnrrnrrR",
            "n rRrrRrrRrr n",
            "  RyrRyrRyrR  ",
            "  rnr nrn nr  ",
            "  r nr rnr r  ",
            "   n   r  n   ",
            "       n      ",
        ],
    ),
    # Shaggy tiered reed leggings with hemp knee ties and uneven hanging straw ends.
    "reed_leggings": (
        2,
        1,
        [
            "  bkkkkkkb  ",
            " rRRyrRyRRr ",
            " nRrrnrrRrn ",
            " bbb bb bbb ",
            " rRr    rRr ",
            " yRr    Rry ",
            " nrn    nrn ",
            " bkb    bkb ",
            " Rry    yrR ",
            " rnr    rnr ",
            " n r    r n ",
            " r        n ",
            "   n        ",
        ],
    ),
}


def _blank_canvas(width: int = SIZE, height: int = SIZE) -> list[list[RGBA]]:
    """Return a blank transparent RGBA grid with arbitrary dimensions."""
    return [[(0, 0, 0, 0)] * width for _ in range(height)]


class GranaryPainter:
    """Paint wood-framed, clay-daubed and thatched textures for the one-block granary."""

    @staticmethod
    def frame(rng: random.Random) -> Grid:
        """Paint weathered dark oak posts and sills with faint vertical wood grain."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.3)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                grain = round(math.sin((x + field[y][x] * 2.0) * 1.4) * 7.0)
                col = blend_rgb(OAK_DARK, OAK_MID, 0.5 + 0.35 * field[y][x])
                if x in (0, 31) or y in (0, 31):
                    col = blend_rgb(col, OAK_DARK, 0.45)
                paint_pixel(rows, x, y, shift(col, grain + rng.randint(-4, 4)))
        # Subtle peg dots spaced along sill beams.
        for px, py in ((6, 26), (25, 26), (6, 7), (25, 7)):
            paint_pixel(rows, px, py, OAK_DARK)
            paint_pixel(rows, px + 1, py, shift(OAK_LIGHT, -12))
        return rows

    @staticmethod
    def _draw_door(
        rows: Grid,
        x0: int,
        x1: int,
        y0: int,
        y1: int,
        rng: random.Random,
        *,
        is_grain: bool,
    ) -> None:
        """Draw one miniature hatch door showing either golden grain or speckled seeds."""
        # Recessed dark frame around the hatch opening.
        for y in range(y0 - 1, y1 + 2):
            for x in range(x0 - 1, x1 + 2):
                if x in (x0 - 1, x1 + 1) or y in (y0 - 1, y1 + 1):
                    paint_pixel(rows, x, y, shift(OAK_DARK, rng.randint(-4, 4)))
        # Vertical plank door body with peeking vent window near the upper third.
        for y in range(y0, y1 + 1):
            for x in range(x0, x1 + 1):
                seam = x in (x0 + 3, x0 + 6)
                in_window = y0 + 2 <= y <= y0 + 4 and x0 + 1 <= x <= x1 - 1
                if in_window:
                    if is_grain:
                        tone = GRAIN_GOLD if (x + y * 2) % 3 != 0 else GRAIN_DARK
                        col = shift(tone, rng.randint(-9, 9))
                    else:
                        # Irregular tiny dark seed specks on warm buff linen (avoid diagonal bars).
                        is_seed = (x - x0, y - y0) in {
                            (1, 2),
                            (4, 2),
                            (2, 3),
                            (5, 3),
                            (1, 4),
                            (3, 4),
                        }
                        tone = SEED_SPECK if is_seed else SEED_BUFF
                        col = shift(tone, rng.randint(-6, 6))
                else:
                    base = PLANK_DARK if seam else PLANK_MID
                    if x == x0 or y == y0:
                        base = blend_rgb(base, PLANK_LIGHT, 0.35)
                    col = shift(base, rng.randint(-5, 5))
                paint_pixel(rows, x, y, col)
        # Upper and lower wooden hinge/batten cross-bars.
        for by in (y0 + 1, y1 - 1):
            for x in range(x0, x1 + 1):
                paint_pixel(rows, x, by, shift(OAK_DARK, 10 + rng.randint(-4, 4)))
        # Small wooden turn-button latch on the inner side facing the center mullion.
        lx = x1 - 1 if is_grain else x0 + 1
        ly = (y0 + y1) // 2 + 1
        paint_pixel(rows, lx, ly, OAK_LIGHT)
        paint_pixel(rows, lx, ly + 1, OAK_DARK)

    @classmethod
    def side(cls, rng: random.Random) -> Grid:
        """Paint the granary wall with clay-daubed corners, reed trim and two distinct hatches."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
        rows = blank_canvas()
        # Note: block box is x=[2,14], y=[4,11], z=[2,14] -> UV x in 4..28, y in 10..24.
        for y in range(SIZE):
            for x in range(SIZE):
                col = blend_rgb(DAUB_DARK, DAUB_MID, 0.52 + 0.36 * field[y][x])
                if field[y][x] > 0.25:
                    col = blend_rgb(col, DAUB_LIGHT, 0.25)
                # Subtle horizontal timber planking behind the plaster on upper rows.
                if y in (10, 11, 22, 23):
                    col = blend_rgb(OAK_DARK, OAK_MID, 0.4 + 0.3 * field[y][x])
                # Woven reed reinforcing band right along the lower waist and upper eaves.
                if y in (12, 21):
                    weave = REED_LIGHT if (x + y) % 2 == 0 else REED_DARK
                    col = blend_rgb(weave, REED_MID, 0.35)
                # Center vertical timber mullion splitting grain bin (left) and seed bin (right).
                if x in (15, 16) and 10 <= y <= 23:
                    col = blend_rgb(OAK_DARK, OAK_MID, 0.5 if x == 16 else 0.2)
                # Faint dark edge contact shadow directly under the overhanging eaves.
                if y in (10, 11):
                    col = blend_rgb(col, OAK_DARK, 0.28)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        # Draw left (grain) and right (seed) hatch doors inside the visible y=13..20 window.
        cls._draw_door(rows, 6, 13, 13, 20, rng, is_grain=True)
        cls._draw_door(rows, 18, 25, 13, 20, rng, is_grain=False)
        # Tiny straw flecks embedded in the clay plaster margins.
        for _ in range(18):
            sx = rng.choice((4, 5, 26, 27))
            sy = rng.randint(12, 21)
            paint_pixel(rows, sx, sy, shift(REED_LIGHT, rng.randint(-10, 10)))
        return rows

    @staticmethod
    def thatch(rng: random.Random) -> Grid:
        """Paint staggered golden-ochre roof thatch with drooping reeds and a binding cord."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.55), (2, 0.3)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                col = blend_rgb(REED_DARK, REED_MID, 0.5 + 0.38 * field[y][x])
                paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
        # Vertical overlapping straw bundles with slight irregularity.
        for _ in range(110):
            x0 = rng.randrange(SIZE)
            y0 = rng.randrange(SIZE)
            length = rng.randint(4, 10)
            col = rng.choice((REED_DARK, REED_MID, REED_LIGHT, (224, 198, 128)))
            for step in range(length):
                py = (y0 + step) % SIZE
                drift = 1 if (step == length - 1 and rng.random() < 0.25) else 0
                paint_wrap(rows, x0 + drift, py, shift(col, rng.randint(-7, 7)))
        # Soften the horizontal reed-cord rows so thatch reads natural rather than striped.
        for cy in (7, 15, 23, 31):
            for x in range(SIZE):
                if (x + cy) % 4 != 0:
                    cord = blend_rgb(REED_DARK, OAK_MID, 0.35)
                    paint_pixel(rows, x, cy, shift(cord, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def cap(rng: random.Random) -> Grid:
        """Paint the fired clay-daubed ridge cap that weights down the thatch crown."""
        rows = clay_fired(rng, blend_rgb(CLAY_FIRED_BASE, DAUB_MID, 0.28))
        for y in range(SIZE):
            for x in range(SIZE):
                col = rows[y][x][:3]
                if x in (0, 31) or y in (0, 31):
                    col = blend_rgb(col, CLAY_FIRED_DARK, 0.35)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    @staticmethod
    def clay(rng: random.Random) -> Grid:
        """Paint muted terracotta-daub foot pads for the staddle stilts."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.5)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                col = blend_rgb(DAUB_DARK, CLAY_FIRED_DARK, 0.45 + 0.2 * field[y][x])
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows


class CrockPainter:
    """Paint terracotta preserving-crock textures, meal interior and finger-pressed clay seal."""

    @staticmethod
    def fired(rng: random.Random) -> Grid:
        """Paint the crock wall in the base terracotta palette with cream slip band and flange."""
        rows = clay_fired(rng, CLAY_FIRED_BASE)
        for y in range(SIZE):
            for x in range(SIZE):
                col = rows[y][x][:3]
                if y >= CROCK_FOOT_ROW:
                    t = min(1.0, (y - CROCK_FOOT_ROW + 1) / 3.0) * 0.38
                    col = blend_rgb(col, CLAY_FIRED_SOOT, t)
                elif y in CROCK_LIP_ROWS:
                    lift = 10 if y == CROCK_LIP_ROWS[0] else 3
                    col = shift(blend_rgb(col, CLAY_FIRED_WARM, 0.34), lift)
                elif y in CROCK_LEDGE_ROWS:
                    col = blend_rgb(col, CLAY_FIRED_DARK, 0.26)
                elif y == CROCK_GROOVE_ROW:
                    col = blend_rgb(col, SLIP_BAND_DARK, 0.42)
                elif y in CROCK_SLIP_ROWS:
                    if y == CROCK_SLIP_ROWS[1]:
                        col = shift(SLIP_BAND_LIGHT, rng.randint(-5, 5))
                    else:
                        col = blend_rgb(SLIP_BAND_DARK, col, 0.35)
                paint_pixel(rows, x, y, col)
        return rows

    @staticmethod
    def top(rng: random.Random) -> Grid:
        """Paint the crock top with bright lid-seat shoulder and dark recessed hollow mouth."""
        rows = clay_fired(rng, CLAY_FIRED_BASE)
        for y in range(SIZE):
            for x in range(SIZE):
                col = rows[y][x][:3]
                dist = math.hypot(x - 15.5, y - 15.5)
                if dist < 5.6:
                    depth = max(0.0, 1.0 - dist / 5.6)
                    col = blend_rgb(col, (52, 30, 20), 0.36 + 0.52 * depth)
                elif dist < 7.8:
                    # Inner recessed lid-seat flange.
                    col = blend_rgb(col, CLAY_FIRED_DARK, 0.28)
                elif dist < 10.6:
                    col = shift(blend_rgb(col, CLAY_FIRED_WARM, 0.30), 8)
                paint_pixel(rows, x, y, col)
        return rows

    @staticmethod
    def meal_fill(rng: random.Random) -> Grid:
        """Paint hearty creamy broth with carrot cubes, golden grain and herb specks."""
        swirl = periodic_field(rng, ((8, 0.9), (4, 0.5), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = swirl[y][x]
                if val > 0.2:
                    col = blend_rgb(MEAL_BROTH_MID, MEAL_BROTH_LIGHT, min(1.0, val))
                elif val < -0.2:
                    col = blend_rgb(MEAL_BROTH_MID, MEAL_BROTH_DARK, min(1.0, -val))
                else:
                    col = MEAL_BROTH_MID
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        # Chunky visible ingredients scattered organically inside the crock mouth.
        for _ in range(18):
            cx = rng.randint(6, 24)
            cy = rng.randint(6, 24)
            kind = rng.random()
            if kind < 0.42:
                tone = MEAL_CARROT
            elif kind < 0.78:
                tone = MEAL_GRAIN
            else:
                tone = MEAL_HERB
            paint_pixel(rows, cx, cy, shift(tone, rng.randint(-8, 8)))
            if kind < 0.42:
                paint_pixel(rows, cx + 1, cy, shift(tone, rng.randint(-12, 0)))
                paint_pixel(rows, cx, cy + 1, shift(tone, rng.randint(-14, -4)))
        return rows

    @staticmethod
    def sealed_cap(rng: random.Random) -> Grid:
        """Paint a dried river-clay lid seal with three visible finger-pressed thumb dimples."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.25)))
        dimples = ((12.0, 13.0), (19.5, 13.5), (15.8, 19.8))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                dist_edge = math.hypot(x - 15.5, y - 15.5)
                col = blend_rgb(SEAL_DARK, SEAL_MID, 0.55 + 0.35 * field[y][x])
                if dist_edge < 6.0:
                    col = blend_rgb(col, SEAL_LIGHT, 0.26)
                elif dist_edge > 8.5:
                    col = blend_rgb(col, SEAL_DARK, 0.32)
                # Finger-pressed thumbprint ovals leave soft darker basins and bright lips.
                for dx, dy in dimples:
                    d = math.hypot((x - dx) / 2.3, (y - dy) / 2.0)
                    if d < 1.0:
                        col = blend_rgb(col, SEAL_THUMB, 0.68 * (1.0 - d * 0.6))
                    elif d < 1.38 and y < dy + 0.5:
                        col = blend_rgb(col, SEAL_LIGHT, 0.38)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows


class WarmUiPainter:
    """Paint the 16x16 warmth status icons, 24x24 garment slot outlines and frost vignette."""

    OUTLINE: RGB = (14, 22, 28)

    @staticmethod
    def _stamp_icon(pattern: list[str], palette: dict[str, RGB]) -> Grid:
        """Convert a 16x16 character sprite into an RGBA pixel grid."""
        rows = _blank_canvas(UI_ICON_SIZE, UI_ICON_SIZE)
        for y, line in enumerate(pattern):
            for x, key in enumerate(line):
                if key in palette:
                    rows[y][x] = (*palette[key], OPAQUE)
        return rows

    @classmethod
    def warmth_cold(cls, _rng: random.Random) -> Grid:
        """Paint a calm upright thermometer with a low slate-blue column."""
        return cls._stamp_icon(
            [
                "......oooo......",
                ".....oGWWGo.....",
                ".....oG..Go.....",
                ".....oG..Go.....",
                ".....oG..Go.....",
                ".....oG..Go.....",
                ".....oG..Go.....",
                ".....oGBBGo.....",
                ".....oGBBGo.....",
                "....oGGBBGGo....",
                "...oGGBbBBGGo...",
                "...oGBbBBbBGo...",
                "...oGGBBBBGG o..".replace(" ", ""),
                "....oGGBBGGo....",
                ".....oooooo.....",
                "................",
            ],
            {
                "o": cls.OUTLINE,
                "G": (184, 207, 217),
                "W": (232, 236, 238),
                "B": (118, 168, 212),
                "b": (76, 122, 168),
            },
        )

    @classmethod
    def warmth_wet(cls, _rng: random.Random) -> Grid:
        """Paint a crisp water droplet silhouette matching the wetness icon language."""
        return cls._stamp_icon(
            [
                ".......oo.......",
                "......oBBo......",
                "......oWBo......",
                ".....oWBbBo.....",
                ".....oBBbBo.....",
                "....oWBBbbBo....",
                "....oBBbbbBo....",
                "...oWBBbbbBBo...",
                "...oBBbbbbBBo...",
                "...oBBbbbbBBo...",
                "...oBbbbbbBBo...",
                "....oBbbbBBo....",
                "....oBbbbBBo....",
                ".....ooBboo.....",
                ".......oo.......",
                "................",
            ],
            {
                "o": cls.OUTLINE,
                "B": (96, 158, 204),
                "b": (62, 112, 158),
                "W": (198, 230, 248),
            },
        )

    @classmethod
    def warmth_chill(cls, _rng: random.Random) -> Grid:
        """Paint an hourglass with cool ice-blue sand so the hypothermia timer reads at a glance."""
        return cls._stamp_icon(
            [
                "..oooooooooooo..",
                "..oWWWWWWWWWWo..",
                "...oGGGGGGGGo...",
                "...oG.II..IGo...",
                "....oG.III.o....",
                "....oG.II.Go....",
                ".....oG..Go.....",
                "......oIIo......",
                "......oI.o......",
                ".....oG..Go.....",
                "....oG.CC.Go....",
                "....oGCCCCCGo...",
                "...oGCCCCCCGo...",
                "...oWWWWWWWWWo..",
                "..oooooooooooo..",
                "................",
            ],
            {
                "o": cls.OUTLINE,
                "W": (224, 194, 130),
                "G": (184, 207, 217),
                "I": (188, 228, 250),
                "C": (118, 182, 228),
            },
        )

    @classmethod
    def warmth_frozen(cls, _rng: random.Random) -> Grid:
        """Paint a symmetrical six-point crystalline snowflake star for active frostbite."""
        return cls._stamp_icon(
            [
                ".......oo.......",
                "..oo...oW...oo..",
                "..oWo..oC..oWo..",
                "...oW.oCCo.Wo...",
                "....oWoCCoWo....",
                ".ooo.oCCCCo.ooo.",
                ".oWWoCCWWCCoWWo.",
                "ooCCCCWWWWCCCCoo",
                ".oWWoCCWWCCoWWo.",
                ".ooo.oCCCCo.ooo.",
                "....oWoCCoWo....",
                "...oW.oCCo.Wo...",
                "..oWo..oC..oWo..",
                "..oo...oW...oo..",
                ".......oo.......",
                "................",
            ],
            {
                "o": cls.OUTLINE,
                "W": (236, 248, 255),
                "C": (146, 208, 246),
            },
        )

    @staticmethod
    def _stamp_slot_outline(pattern: list[str]) -> Grid:
        """Convert a 24x24 white-silhouette sprite matching basket_slot.png."""
        rows = _blank_canvas(SLOT_ICON_SIZE, SLOT_ICON_SIZE)
        for y, line in enumerate(pattern):
            for x, ch in enumerate(line):
                if ch == "#":
                    rows[y][x] = (255, 255, 255, OPAQUE)
        return rows

    @classmethod
    def garment_upper(cls, _rng: random.Random) -> Grid:
        """Paint a 24x24 white tunic outline for the upper garment slot."""
        return cls._stamp_slot_outline(
            [
                "........................",
                "........................",
                "........................",
                ".......###....###.......",
                "......##.##..##.##......",
                ".....##...####...##.....",
                "....##.....##.....##....",
                "...##......##......##...",
                "..##..#....##....#..##..",
                "..##..#..........#..##..",
                "...####..........####...",
                "......#..........#......",
                "......#..........#......",
                "......#..........#......",
                "......#..........#......",
                "......#..........#......",
                "......#..........#......",
                "......#..........#......",
                "......#..........#......",
                "......############......",
                "........................",
                "........................",
                "........................",
                "........................",
            ]
        )

    @classmethod
    def garment_lower(cls, _rng: random.Random) -> Grid:
        """Paint a 24x24 white trousers outline for the lower garment slot."""
        return cls._stamp_slot_outline(
            [
                "........................",
                "........................",
                "........................",
                "......############......",
                "......#..........#......",
                "......############......",
                "......#..........#......",
                "......#..........#......",
                "......#....##....#......",
                "......#...#..#...#......",
                "......#...#..#...#......",
                "......#...#..#...#......",
                "......#...#..#...#......",
                "......#...#..#...#......",
                "......#...#..#...#......",
                "......#...#..#...#......",
                "......#...#..#...#......",
                "......#...#..#...#......",
                "......#...#..#...#......",
                "......#...#..#...#......",
                "......#####..#####......",
                "........................",
                "........................",
                "........................",
            ]
        )

    @staticmethod
    def frost(rng: random.Random) -> Grid:
        """Paint a delicate corner-weighted frost border with no hard inner seam."""
        rows = _blank_canvas(FROST_W, FROST_H)
        crystal_map = [[0.0] * FROST_W for _ in range(FROST_H)]
        # Grow fine hoarfrost fronds mostly from corners and narrowly along edges.
        for _ in range(720):
            edge = rng.randrange(4)
            # Bias spawn positions toward the corners so top/bottom centers stay quiet.
            t = rng.random()
            if rng.random() < 0.65:
                t = (t**2.0) * 0.5 if rng.random() < 0.5 else 1.0 - (t**2.0) * 0.5
            if edge == 0:
                x, y = t * (FROST_W - 1), rng.uniform(0, 4)
                angle = math.pi * 0.5 + rng.uniform(-0.65, 0.65)
            elif edge == 1:
                x, y = t * (FROST_W - 1), rng.uniform(FROST_H - 5, FROST_H - 1)
                angle = -math.pi * 0.5 + rng.uniform(-0.65, 0.65)
            elif edge == 2:
                x, y = rng.uniform(0, 5), t * (FROST_H - 1)
                angle = rng.uniform(-0.65, 0.65)
            else:
                x, y = rng.uniform(FROST_W - 6, FROST_W - 1), t * (FROST_H - 1)
                angle = math.pi + rng.uniform(-0.65, 0.65)
            nx = abs(x / (FROST_W - 1) - 0.5) * 2.0
            ny = abs(y / (FROST_H - 1) - 0.5) * 2.0
            corner_w = (nx * ny) ** 0.85
            # Keep edge needles short and graceful; extend gently from corners.
            reach = (10.0 + 82.0 * corner_w) * rng.uniform(0.55, 1.30)
            steps = int(reach)
            for s in range(steps):
                ix, iy = round(x), round(y)
                if 0 <= ix < FROST_W and 0 <= iy < FROST_H:
                    frac = s / max(1, steps)
                    strength = ((1.0 - frac) ** 1.7) * (0.45 + 0.55 * corner_w)
                    crystal_map[iy][ix] = max(crystal_map[iy][ix], strength)
                    # Fine feathered side barbs recall real windowpane rime.
                    if s % 5 == 2 and frac < 0.85:
                        barb_len = 2.8 + 2.0 * (1.0 - frac)
                        for side in (-1, 1):
                            bx = round(x + math.cos(angle + side * 1.02) * barb_len)
                            by = round(y + math.sin(angle + side * 1.02) * barb_len)
                            if 0 <= bx < FROST_W and 0 <= by < FROST_H:
                                crystal_map[by][bx] = max(
                                    crystal_map[by][bx], strength * 0.65
                                )
                x += math.cos(angle)
                y += math.sin(angle)
                angle += rng.uniform(-0.16, 0.16)

        # Pure continuous smooth falloff: zero hard ring or boxy inner edge on dark night scenes.
        for y in range(FROST_H):
            ny = (y / (FROST_H - 1) - 0.5) * 2.0
            ay = abs(ny)
            for x in range(FROST_W):
                nx = (x / (FROST_W - 1) - 0.5) * 2.0
                ax = abs(nx)
                # Pure continuous smooth falloff: zero hard ring or boxy inner edge on dark night scenes.
                edge_soft = (ax**4.2 + ay**4.2) ** 0.5
                corner_soft = (ax * ay) ** 1.45
                haze = min(1.0, edge_soft * 0.34 + corner_soft * 0.34)
                haze = (haze**1.85) * 0.86
                crystal_mask = min(1.0, (ax**3.2 + ay**3.2) * 1.45)
                crystal = crystal_map[y][x] * crystal_mask
                alpha_f = min(0.80, haze + crystal * 0.62)
                if alpha_f > 0.008:
                    col = blend_rgb(
                        (168, 212, 240), (242, 249, 255), min(1.0, crystal * 0.95)
                    )
                    rows[y][x] = (*col, round(alpha_f * OPAQUE))
        return rows


# Traveler skin and boot tones sampled from base/textures/entity/traveler.png.
SKIN_BASE: RGB = (212, 166, 130)
SKIN_SHADE: RGB = (186, 140, 108)
BOOT_DARK: RGB = (74, 48, 30)
BOOT_MID: RGB = (104, 68, 42)
BOOT_LIGHT: RGB = (128, 86, 54)

# Worn garment sheet dimensions (matches traveler.png).
SKIN_SIZE = 128

# Linen clothing palette (warm unbleached coarse flax homespun).
LINEN_HI: RGB = (234, 226, 206)
LINEN_MID: RGB = (212, 202, 178)
LINEN_LOW: RGB = (186, 176, 150)
LINEN_SEAM: RGB = (146, 136, 112)
HEMP_CORD: RGB = (116, 94, 64)
HEMP_DARK: RGB = (84, 66, 44)

# Reed rainwear palette (weathered dry grass, cattail stalks and hemp lashings).
MINO_HI: RGB = (218, 192, 120)
MINO_MID: RGB = (182, 152, 86)
MINO_LOW: RGB = (142, 114, 58)
MINO_DARK: RGB = (104, 78, 40)

# Avatar UV origins in model pixels (multiplied by 2 on the 128x128 sheet), matching rig.rs.
SKIN_PARTS: dict[str, tuple[tuple[int, int], tuple[int, int], int, int, int]] = {
    "body": ((16, 16), (16, 32), 8, 12, 4),
    "arm_r": ((40, 16), (40, 32), 4, 12, 4),
    "arm_l": ((32, 48), (48, 48), 4, 12, 4),
    "leg_r": ((0, 16), (0, 32), 4, 12, 4),
    "leg_l": ((16, 48), (0, 48), 4, 12, 4),
}


def _face_rect(part: str, face: str, *, outer: bool) -> tuple[int, int, int, int]:
    """Return physical (x0, y0, w, h) pixel rect on a 128x128 skin sheet."""
    base, shell, w, h, d = SKIN_PARTS[part]
    ox, oy = shell if outer else base
    offsets = {
        "up": (d, 0, w, d),
        "down": (d + w, 0, w, d),
        "east": (0, d, d, h),
        "north": (d, d, w, h),
        "west": (d + w, d, d, h),
        "south": (2 * d + w, d, w, h),
    }
    u, v, fw, fh = offsets[face]
    return ((ox + u) * 2, (oy + v) * 2, fw * 2, fh * 2)


def _set_px(
    canvas: list[list[RGBA]], x: int, y: int, rgb: RGB, alpha: int = OPAQUE
) -> None:
    """Write one pixel inside the 128x128 skin canvas bounds."""
    if 0 <= x < SKIN_SIZE and 0 <= y < SKIN_SIZE:
        canvas[y][x] = (*rgb, alpha)


def _fill_rect(
    canvas: list[list[RGBA]], rect: tuple[int, int, int, int], rgb: RGB
) -> None:
    """Fill a skin UV rectangle with a flat opaque color."""
    x0, y0, w, h = rect
    for y in range(y0, y0 + h):
        for x in range(x0, x0 + w):
            _set_px(canvas, x, y, rgb)


def _paint_linen_px(
    x: int, y: int, w: int, h: int, rng: random.Random, *, edge_dark: bool = True
) -> RGB:
    """Sample one pixel of coarse homespun flax linen with gentle warp-and-weft slub."""
    # Gentle uneven slub threads read tactile up close without turning into a harsh grid.
    warp = 3 if x % 2 == 0 else -2
    weft = 3 if (y + (x // 4)) % 3 == 0 else -2
    if (x * 3 + y * 5) % 11 == 0:
        weft -= 3
    col = blend_rgb(LINEN_LOW, LINEN_HI, 0.56 + (warp + weft) / 34.0)
    if (x * 5 + y * 11) % 13 == 0:
        col = blend_rgb(col, LINEN_MID, 0.45)
    # Soft seam shadow along left/right edges gives natural cloth cylindrical volume.
    if edge_dark and (x == 0 or x == w - 1):
        col = blend_rgb(col, LINEN_SEAM, 0.28)
    if y == h - 1:
        col = blend_rgb(col, LINEN_SEAM, 0.22)
    return shift(col, rng.randint(-3, 3))


def _paint_reed_px(
    x: int, y: int, w: int, h: int, rng: random.Random, *, tier_step: int = 8
) -> RGB:
    """Sample one pixel of messy organic dry reeds bound in staggered horizontal tiers."""
    # Slightly waver each tier boundary per column so straw ends never look ruler-straight.
    jitter_y = (x * 7 + (y // max(1, tier_step)) * 11) % 3 - 1
    shifted_y = max(0, y + (jitter_y if y > 1 else 0))
    tier = shifted_y // tier_step
    local_y = shifted_y % tier_step
    # Non-periodic hash varies stalk widths between 1-2 px for handmade Vintage Story texture.
    stalk_hash = ((x + tier * 5) * 37 + tier * 17 + (x // 2) * 13) % 11
    if stalk_hash < 3:
        col = MINO_HI
    elif stalk_hash < 8:
        col = MINO_MID
    elif stalk_hash < 10:
        col = MINO_LOW
    else:
        col = blend_rgb(MINO_LOW, MINO_DARK, 0.42)
    # Occasional dry pale glint on a random vertical blade.
    if (x * 13 + tier * 7) % 19 == 0 and local_y >= 2:
        col = blend_rgb(col, MINO_HI, 0.55)
    # Dark overlap shadow under the uneven tier edge directly above.
    if local_y == 0 and tier > 0:
        col = blend_rgb(col, MINO_DARK, 0.52)
    elif local_y == tier_step - 1:
        col = blend_rgb(col, MINO_HI, 0.16)
    if x == 0 or x == w - 1:
        col = blend_rgb(col, MINO_DARK, 0.18)
    return shift(col, rng.randint(-7, 7))


def _paint_hand_inner(
    canvas: list[list[RGBA]], arm: str, cuff_row: int, rng: random.Random
) -> None:
    """Keep exposed wrist/hand skin and flat solid palm untouched by sleeve details."""
    for face in ("east", "north", "west", "south"):
        x0, y0, w, h = _face_rect(arm, face, outer=False)
        for ly in range(cuff_row, h):
            for lx in range(w):
                shade = -6 if ly == cuff_row else 0
                _set_px(
                    canvas,
                    x0 + lx,
                    y0 + ly,
                    shift(SKIN_BASE, shade + rng.randint(-2, 2)),
                )
    # The hand bottom (palm/end face) must stay one exact flat unmarked color.
    _fill_rect(canvas, _face_rect(arm, "down", outer=False), SKIN_BASE)


def _paint_boot_inner(
    canvas: list[list[RGBA]], leg: str, start_row: int, rng: random.Random
) -> None:
    """Paint traveler-matching leather boots cleanly on the lower segment of each leg."""
    for face in ("east", "north", "west", "south"):
        x0, y0, w, h = _face_rect(leg, face, outer=False)
        for ly in range(start_row, h):
            for lx in range(w):
                col = BOOT_DARK if ly >= h - 2 else BOOT_MID
                if face == "north" and ly in (h - 4, h - 3) and 1 <= lx <= w - 2:
                    col = BOOT_LIGHT
                if ly == start_row:
                    col = BOOT_DARK
                _set_px(canvas, x0 + lx, y0 + ly, shift(col, rng.randint(-4, 4)))
    _fill_rect(canvas, _face_rect(leg, "down", outer=False), BOOT_DARK)


class GarmentSkinPainter:
    """Paint the four 128x128 wearable garment overlay textures matching traveler.png."""

    @classmethod
    def flax_shirt(cls, rng: random.Random) -> Grid:
        """Paint the coarse unbleached flax tunic across torso and arms (mix-match safe)."""
        canvas = _blank_canvas(SKIN_SIZE, SKIN_SIZE)

        # Inner torso: woven unbleached linen with laced V-collar and hemp belt.
        for face in ("up", "down", "east", "north", "west", "south"):
            x0, y0, w, h = _face_rect("body", face, outer=False)
            for ly in range(h):
                for lx in range(w):
                    col = _paint_linen_px(lx, ly, w, h, rng)
                    if face == "north":
                        # Modest V-neck opening showing warm skin throat + hemp lace ties.
                        cx = abs(lx - (w - 1) / 2.0)
                        if ly <= 4 and cx < (3.2 - ly * 0.55):
                            col = shift(
                                SKIN_BASE if ly < 3 else SKIN_SHADE, rng.randint(-2, 2)
                            )
                        elif ly in (2, 4) and cx < 1.8:
                            col = HEMP_CORD
                        elif 5 <= ly <= 8 and lx in (7, 8):
                            col = HEMP_CORD if ly % 2 == 1 else LINEN_SEAM
                    # Simple hemp sash along waist seam (cleanly meets both trouser sets).
                    if face in ("east", "north", "west", "south") and ly in (18, 19):
                        col = shift(
                            HEMP_CORD if ly == 18 else HEMP_DARK, rng.randint(-4, 4)
                        )
                    elif face in ("east", "north", "west", "south") and ly >= 20:
                        col = _paint_linen_px(lx, ly, w, h, rng)
                    _set_px(canvas, x0 + lx, y0 + ly, col)

        # Outer torso: cover traveler's old green collar, buckle and pouch completely!
        for face in ("up", "east", "north", "west", "south"):
            x0, y0, w, h = _face_rect("body", face, outer=True)
            for ly in range(h):
                for lx in range(w):
                    if face == "up":
                        # Clean folded collar lip matching inner shoulders (leaves neck hole).
                        inner_neck = 4 <= lx <= 11 and 2 <= ly <= 5
                        if inner_neck:
                            continue
                        col = _paint_linen_px(lx, ly, w, h, rng, edge_dark=False)
                    elif face == "south":
                        # Only cover traveler's top collar back + soft folded tunic collar.
                        if ly >= 3 and ly < 18:
                            continue
                        col = (
                            _paint_linen_px(lx, ly, w, h, rng)
                            if ly < 3
                            else (
                                shift(
                                    HEMP_CORD if ly == 18 else HEMP_DARK,
                                    rng.randint(-3, 3),
                                )
                                if ly in (18, 19)
                                else _paint_linen_px(lx, ly, w, h, rng)
                            )
                        )
                    elif face == "east":
                        if 16 <= ly <= 21:
                            col = (
                                shift(
                                    HEMP_CORD if ly == 18 else HEMP_DARK,
                                    rng.randint(-3, 3),
                                )
                                if ly in (18, 19)
                                else _paint_linen_px(lx, ly, w, h, rng)
                            )
                        else:
                            continue
                    elif face == "west":
                        if ly in (18, 19):
                            col = shift(
                                HEMP_CORD if ly == 18 else HEMP_DARK, rng.randint(-3, 3)
                            )
                        else:
                            continue
                    else:  # north
                        # Replace old collar (0..10), old buckle (16..21) with crisp woven placket & tie!
                        if ly <= 9:
                            cx = abs(lx - (w - 1) / 2.0)
                            if ly <= 4 and cx < (2.8 - ly * 0.5):
                                continue
                            col = _paint_linen_px(lx, ly, w, h, rng)
                            if 1 <= ly <= 7 and abs(cx - 1.8) < 0.8:
                                col = LINEN_SEAM
                        elif ly in (18, 19):
                            # Simple knotted hemp cord tie at center waist.
                            col = shift(
                                HEMP_CORD if ly == 18 else HEMP_DARK, rng.randint(-4, 4)
                            )
                            if lx in (7, 8):
                                col = shift(LINEN_HI, -12)
                        elif 15 <= ly <= 22:
                            col = _paint_linen_px(lx, ly, w, h, rng)
                        else:
                            continue
                    _set_px(canvas, x0 + lx, y0 + ly, col)

        # Arms: close-up-worthy woven sleeves with turned-back cuffs + bare flat hands.
        for arm in ("arm_r", "arm_l"):
            for face in ("up", "east", "north", "west", "south"):
                x0, y0, w, h = _face_rect(arm, face, outer=False)
                end_y = h if face == "up" else 16
                for ly in range(end_y):
                    for lx in range(w):
                        col = _paint_linen_px(lx, ly, w, h, rng)
                        # Delicate tonal whip-stitch along side seam (reads clean up close).
                        if face in ("east", "west") and lx == w // 2 and ly % 3 == 0:
                            col = blend_rgb(col, LINEN_SEAM, 0.32)
                        if face != "up" and ly == 15:
                            col = blend_rgb(col, LINEN_SEAM, 0.45)
                        _set_px(canvas, x0 + lx, y0 + ly, col)
            _paint_hand_inner(canvas, arm, 16, rng)
            # Outer sleeve cuff completely covers traveler's old brown sleeve cuff (fy=12..15).
            for face in ("east", "north", "west", "south"):
                x0, y0, w, h = _face_rect(arm, face, outer=True)
                for ly in range(12, 16):
                    for lx in range(w):
                        col = blend_rgb(
                            _paint_linen_px(lx, ly, w, h, rng, edge_dark=False),
                            LINEN_HI,
                            0.25 if ly == 12 else 0.0,
                        )
                        if ly == 15:
                            col = blend_rgb(col, LINEN_SEAM, 0.42)
                        elif ly == 13 and lx % 2 == 0:
                            col = blend_rgb(col, HEMP_CORD, 0.32)
                        _set_px(canvas, x0 + lx, y0 + ly, col)

        return canvas

    @staticmethod
    def flax_trousers(rng: random.Random) -> Grid:
        """Paint unbleached woven flax trousers covering legs and torso waist hem."""
        canvas = _blank_canvas(SKIN_SIZE, SKIN_SIZE)

        # Lower edge of torso (waistband + drawstring) covers traveler's belt/hem cleanly.
        for face in ("east", "north", "west", "south"):
            for outer in (False, True):
                x0, y0, w, h = _face_rect("body", face, outer=outer)
                for ly in range(19, h):
                    for lx in range(w):
                        if outer and ly == 19 and face != "north":
                            continue
                        if ly == 19:
                            col = shift(HEMP_CORD, rng.randint(-4, 4))
                            if face == "north" and lx in (7, 8):
                                col = LINEN_HI
                        elif ly == 20:
                            col = shift(HEMP_DARK, rng.randint(-4, 4))
                        else:
                            col = _paint_linen_px(lx, ly, w, h, rng)
                        _set_px(canvas, x0 + lx, y0 + ly, col)
        _fill_rect(canvas, _face_rect("body", "down", outer=False), LINEN_LOW)

        # Legs: woven linen down to traveler's leather boots + folded trouser cuffs.
        for leg in ("leg_r", "leg_l"):
            for face in ("up", "east", "north", "west", "south"):
                x0, y0, w, h = _face_rect(leg, face, outer=False)
                end_y = h if face == "up" else 16
                for ly in range(end_y):
                    for lx in range(w):
                        col = _paint_linen_px(lx, ly, w, h, rng)
                        if face in ("east", "west") and lx == w // 2 and ly % 4 == 0:
                            col = blend_rgb(col, LINEN_SEAM, 0.30)
                        # Subtle darker patch stitch at knee adds handmade warmth.
                        in_patch = face == "north" and 7 <= ly <= 10 and 2 <= lx <= 5
                        if in_patch and (ly in (7, 10) or lx in (2, 5)):
                            col = blend_rgb(col, LINEN_SEAM, 0.35)
                        _set_px(canvas, x0 + lx, y0 + ly, col)
            _paint_boot_inner(canvas, leg, 16, rng)
            # Outer rolled trouser cuff covers traveler's old boot cuff (fy=13..16).
            for face in ("east", "north", "west", "south"):
                x0, y0, w, h = _face_rect(leg, face, outer=True)
                for ly in range(13, 17):
                    for lx in range(w):
                        col = _paint_linen_px(lx, ly, w, h, rng, edge_dark=False)
                        if ly == 13:
                            col = blend_rgb(col, LINEN_HI, 0.25)
                        elif ly == 16:
                            col = blend_rgb(col, LINEN_SEAM, 0.45)
                        _set_px(canvas, x0 + lx, y0 + ly, col)

        return canvas

    @staticmethod
    def reed_coat(rng: random.Random) -> Grid:
        """Paint a shaggy tiered reed-and-straw rain coat (mino) with ragged drooping hems."""
        canvas = _blank_canvas(SKIN_SIZE, SKIN_SIZE)

        # Inner torso: dense overlapping vertical dry-reed tiers bound by dark hemp rope.
        for face in ("up", "down", "east", "north", "west", "south"):
            x0, y0, w, h = _face_rect("body", face, outer=False)
            for ly in range(h):
                for lx in range(w):
                    col = _paint_reed_px(lx, ly, w, h, rng, tier_step=6)
                    if face == "north" and ly <= 3:
                        cx = abs(lx - (w - 1) / 2.0)
                        if cx < (3.4 - ly * 0.65):
                            # Soft V-neck opening under braided shoulder cord.
                            col = shift(
                                SKIN_BASE if ly < 2 else SKIN_SHADE, rng.randint(-2, 2)
                            )
                    if face in ("east", "north", "west", "south") and ly in (1, 8, 17):
                        col = shift(
                            HEMP_DARK if ly == 1 else HEMP_CORD, rng.randint(-5, 5)
                        )
                    _set_px(canvas, x0 + lx, y0 + ly, col)

        # Outer torso: full layered shaggy cape with jagged uneven hem hiding traveler's gear.
        for face in ("up", "east", "north", "west", "south"):
            x0, y0, w, h = _face_rect("body", face, outer=True)
            for ly in range(h):
                for lx in range(w):
                    if face == "up":
                        if 4 <= lx <= 11 and 2 <= ly <= 5:
                            continue
                        col = _paint_reed_px(lx, ly, w, h, rng, tier_step=4)
                        if ly in (0, 7) or lx in (0, 15):
                            col = shift(HEMP_CORD, rng.randint(-5, 5))
                    else:
                        # Staggered vertical thatch tips hang past the hem unevenly.
                        gap = (lx * 7 + (3 if face == "south" else 0)) % 5
                        if ly >= 20 and gap in (1, 3):
                            continue
                        if ly >= 22 and gap == 2:
                            continue
                        col = _paint_reed_px(lx, ly, w, h, rng, tier_step=6)
                        if ly in (1, 8, 17):
                            col = shift(
                                HEMP_DARK if ly == 17 else HEMP_CORD, rng.randint(-5, 5)
                            )
                        if (
                            face == "north"
                            and ly <= 3
                            and abs(lx - (w - 1) / 2.0) < (3.1 - ly * 0.65)
                        ):
                            continue
                    _set_px(canvas, x0 + lx, y0 + ly, col)

        # Arms: tiered reed sleeves with braided cord ties and ragged tips over wrists (1st-person!).
        for arm in ("arm_r", "arm_l"):
            for face in ("up", "east", "north", "west", "south"):
                x0, y0, w, h = _face_rect(arm, face, outer=False)
                end_y = h if face == "up" else 16
                for ly in range(end_y):
                    for lx in range(w):
                        col = _paint_reed_px(lx, ly, w, h, rng, tier_step=5)
                        if face != "up" and ly in (1, 7, 13):
                            col = shift(
                                HEMP_CORD if ly == 7 else HEMP_DARK, rng.randint(-5, 5)
                            )
                        _set_px(canvas, x0 + lx, y0 + ly, col)
            _paint_hand_inner(canvas, arm, 16, rng)
            # Outer shaggy straw fringe completely covers old cuff (12..15) and feathers onto wrist.
            for face in ("east", "north", "west", "south"):
                x0, y0, w, h = _face_rect(arm, face, outer=True)
                for ly in range(h):
                    for lx in range(w):
                        tip_len = 15 + ((lx * 3 + len(face)) % 4)
                        if ly > tip_len:
                            continue
                        # Leave small airy gaps near shoulders so base + shell read layered.
                        if ly in (3, 4, 9) and (lx + ly) % 4 == 0:
                            continue
                        col = _paint_reed_px(lx, ly, w, h, rng, tier_step=5)
                        if ly in (6, 13):
                            col = shift(HEMP_CORD, rng.randint(-5, 5))
                        _set_px(canvas, x0 + lx, y0 + ly, col)

        return canvas

    @staticmethod
    def reed_leggings(rng: random.Random) -> Grid:
        """Paint shaggy tiered reed leggings with hemp waist/knee cords and jagged hems."""
        canvas = _blank_canvas(SKIN_SIZE, SKIN_SIZE)

        # Lower waist skirt/belt on torso bottom edge (meets both linen shirt and reed coat!).
        for face in ("east", "north", "west", "south"):
            for outer in (False, True):
                x0, y0, w, h = _face_rect("body", face, outer=outer)
                for ly in range(19, h):
                    for lx in range(w):
                        if outer and ly == 23 and (lx + len(face)) % 3 == 0:
                            continue
                        if ly == 19:
                            col = shift(HEMP_DARK, rng.randint(-4, 4))
                        elif ly == 20:
                            col = shift(HEMP_CORD, rng.randint(-4, 4))
                        else:
                            col = _paint_reed_px(lx, ly, w, h, rng, tier_step=4)
                        _set_px(canvas, x0 + lx, y0 + ly, col)
        _fill_rect(canvas, _face_rect("body", "down", outer=False), MINO_LOW)

        # Legs: two reed-wrapped tiers with hemp knee cords over traveler's leather boots.
        for leg in ("leg_r", "leg_l"):
            for face in ("up", "east", "north", "west", "south"):
                x0, y0, w, h = _face_rect(leg, face, outer=False)
                end_y = h if face == "up" else 16
                for ly in range(end_y):
                    for lx in range(w):
                        col = _paint_reed_px(lx, ly, w, h, rng, tier_step=6)
                        if face != "up" and ly in (1, 8, 14):
                            col = shift(
                                HEMP_CORD if ly == 8 else HEMP_DARK, rng.randint(-5, 5)
                            )
                        _set_px(canvas, x0 + lx, y0 + ly, col)
            _paint_boot_inner(canvas, leg, 16, rng)
            # Outer shaggy straw fringe covers traveler's old boot cuff (fy=13..16) with jagged tips.
            for face in ("east", "north", "west", "south"):
                x0, y0, w, h = _face_rect(leg, face, outer=True)
                for ly in range(10, 19):
                    for lx in range(w):
                        tip_len = 16 + ((lx * 5 + len(face)) % 3)
                        if ly > tip_len:
                            continue
                        if ly < 13 and (lx + ly) % 3 == 0:
                            continue
                        col = _paint_reed_px(lx, ly, w, h, rng, tier_step=5)
                        if ly == 13:
                            col = shift(HEMP_CORD, rng.randint(-4, 4))
                        _set_px(canvas, x0 + lx, y0 + ly, col)

        return canvas


def build(out: Output) -> None:
    """Collect every preservation, warmth and garment texture, icon and UI sprite."""
    out.paint(
        f"{TEXTURES}/block",
        "warm_block",
        {
            "granary_frame": GranaryPainter.frame,
            "granary_side": GranaryPainter.side,
            "granary_thatch": GranaryPainter.thatch,
            "granary_cap": GranaryPainter.cap,
            "granary_clay": GranaryPainter.clay,
            "crock_fired": CrockPainter.fired,
            "crock_top": CrockPainter.top,
            "crock_meal_fill": CrockPainter.meal_fill,
            "crock_sealed_cap": CrockPainter.sealed_cap,
        },
    )
    out.icons(WARM_ICON_SPRITES, WARM_ICON_PALETTE)
    ui_painters = {
        "warmth_cold": WarmUiPainter.warmth_cold,
        "warmth_wet": WarmUiPainter.warmth_wet,
        "warmth_chill": WarmUiPainter.warmth_chill,
        "warmth_frozen": WarmUiPainter.warmth_frozen,
        "garment_upper": WarmUiPainter.garment_upper,
        "garment_lower": WarmUiPainter.garment_lower,
        "frost": WarmUiPainter.frost,
    }
    for name, painter in ui_painters.items():
        rows = painter(random.Random(f"warm_ui:{name}"))
        out.add(f"ui/{name}.png", encode(rows))
    out.paint(
        f"{TEXTURES}/entity",
        "warm_garment",
        {
            "flax_shirt": GarmentSkinPainter.flax_shirt,
            "flax_trousers": GarmentSkinPainter.flax_trousers,
            "reed_coat": GarmentSkinPainter.reed_coat,
            "reed_leggings": GarmentSkinPainter.reed_leggings,
        },
    )
