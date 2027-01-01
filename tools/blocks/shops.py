"""Paint textures for shop signs, wall tool racks, and merchant display shelves."""

from __future__ import annotations

import math
import random
from collections.abc import Mapping, Sequence

import numpy as np
from blocks.workbenches import oak_grain
from canvas import (
    RGB,
    SIZE,
    Grid,
    Painter,
    blank_canvas,
    blend_rgb,
    color_at,
    paint_pixel,
    shift,
    stamp,
)
from common import TEXTURES, Output

# Wrought iron hardware shared by hanging signs, tool racks, and box clasps.
IRON_DARK: RGB = (38, 38, 42)
IRON_MID: RGB = (68, 68, 74)
IRON_LIT: RGB = (112, 114, 120)

# Sign frame timber and pale warm field for high contrast on both slate and oak plank walls.
SIGN_FRAME_DARK: RGB = (64, 46, 30)
SIGN_FRAME_MID: RGB = (104, 76, 50)
SIGN_PANEL_BASE: RGB = (206, 188, 152)
SIGN_PANEL_SHADE: RGB = (186, 166, 130)

# Tool rack and shelf timber palettes (slightly cooler aged oak than crate pine).
RACK_WOOD_MID: RGB = (116, 84, 54)
RACK_WOOD_DARK: RGB = (74, 52, 34)
RACK_WOOD_LIT: RGB = (148, 110, 72)
HANDLE_WOOD_MID: RGB = (148, 108, 66)
HANDLE_WOOD_DARK: RGB = (98, 68, 40)
HANDLE_WOOD_LIT: RGB = (178, 136, 88)
SHELF_WOOD_MID: RGB = (124, 90, 58)
SHELF_WOOD_DARK: RGB = (80, 56, 36)
SHELF_WOOD_LIT: RGB = (156, 118, 78)
SHELF_BACK_MID: RGB = (76, 56, 38)
SHELF_BACK_DARK: RGB = (50, 36, 24)
SHELF_BACK_LIT: RGB = (98, 72, 50)

# Steel saw blade palette.
STEEL_DARK: RGB = (82, 86, 94)
STEEL_MID: RGB = (138, 144, 152)
STEEL_LIT: RGB = (196, 202, 210)

# Shared emblem colors kept low-saturation to match the rest of the base pack.
EMBLEM_OUTLINE: RGB = (46, 36, 28)
EMBLEM_PALETTE: dict[str, RGB] = {
    "k": EMBLEM_OUTLINE,
    # Iron / steel (ore pickaxe, smith anvil)
    "i": (62, 66, 74),
    "s": (124, 132, 142),
    "h": (196, 204, 212),
    # Wood handles
    "w": (132, 90, 52),
    "d": (86, 56, 32),
    # Wheat (farm)
    "g": (182, 144, 62),
    "y": (214, 182, 94),
    "a": (128, 94, 42),
    # Cloth bolt (cloth)
    "b": (52, 74, 118),
    "l": (88, 112, 156),
    "r": (146, 68, 52),
    "c": (222, 208, 178),
    # Terracotta pot (sundries)
    "t": (162, 88, 58),
    "p": (118, 58, 38),
    "m": (194, 122, 84),
    # Relic brass eye medallion
    "o": (164, 122, 52),
    "e": (208, 166, 82),
    "n": (98, 66, 28),
    "q": (228, 222, 204),
}

# 18x14 bold guild emblems centered inside the sign board face (x=4..27, y=8..27).
SIGN_EMBLEMS: dict[str, tuple[str, ...]] = {
    # Pickaxe: wide curved steel head with diagonal oak shaft.
    "ore": (
        "....kkkkkkkkkk....",
        "...khhsssssshhk...",
        "..kssiiisssiiisk..",
        ".ksik..kwwk..kisk.",
        ".kkk...kwdk...kkk.",
        ".......kwdk.......",
        "......kwdk........",
        "......kwdk........",
        ".....kwdk.........",
        ".....kwdk.........",
        "....kwdk..........",
        "....kwdk..........",
        "...kwdk...........",
        "...kkk............",
    ),
    # Wheat ear: plump alternating golden kernels on a curved stalk.
    "farm": (
        "........kk........",
        ".......kygk.......",
        ".....kkkygkkk.....",
        "....kygkakgyk.....",
        "....kagkakagk.....",
        ".....kkkygkkk.....",
        "....kygkakgyk.....",
        "...kkagkakagkk....",
        "..kygk.kak.kgyk...",
        "..kkk..kak..kkk...",
        ".......kak........",
        "......kak.........",
        "......kak.........",
        ".....kkk..........",
    ),
    # Cloth bolt: indigo rolled fabric with red wrap band and crisp cream spiral end.
    "cloth": (
        "..................",
        "..kkkkkkkkkkkkkk..",
        ".kllbbbbkrbbbbkck.",
        ".kllbbbbkrbbbkkcck",
        "klllbbbbkrbbbkcchk",
        "kbbbbbbbkrbbbkcskk",
        "kbbbbbbbkrbbbkccck",
        "kiiiiiiikrbikcchck",
        "kiiiiiiikrbikkcckk",
        ".kiiiiikkrbikkkkk.",
        "..kkkkkkkkkkkkkk..",
        "..................",
        "..................",
        "..................",
    ),
    # Anvil: iconic pointed horn, flat steel face, pinched waist, heavy base.
    "smith": (
        "..................",
        "....kkkkkkkkkkk...",
        "..kkhhhhhhhhhhhk..",
        "kkhssssssssssssk..",
        "kssiiiiiiiiiiiik..",
        ".kkkiisssssiiiik..",
        ".....kiiiiiiikk...",
        ".....kiiiiiiik....",
        "....kiisssiiiik...",
        "...kiiisssiiiiik..",
        "..kiiiiiiiiiiiiik.",
        "..kkkkkkkkkkkkkkk.",
        "..................",
        "..................",
    ),
    # Clay jug: flared rim, twin loop handles, terracotta belly with pale stripe.
    "sundries": (
        ".....kkkkkkkk.....",
        "....kmmmmmmmmk....",
        ".....kppppppk.....",
        "....kktmmmmtkk....",
        "...kptkttttktpk...",
        "..kptkttttttktpk..",
        "..kptkccccccktpk..",
        "..kptkmmmmmmktpk..",
        "..kptkttttttktpk..",
        "...kkttttttttkk...",
        "....kpttttttpk....",
        "....kppppppppk....",
        ".....kkkkkkkk.....",
        "..................",
    ),
    # Relic eye medallion: old brass ring framing a crisp almond eye with round pupil.
    "relic": (
        ".....kkkkkkkk.....",
        "...kkeeeeeeeeek...",
        "..keonnnnnnnnoek..",
        ".keonnnnkkknnnnek.",
        ".konnkqqeeeqqknok.",
        "konqkqqekkeqqkqonk",
        "konkqqqekkeqqqkonk",
        "konqkqqekkeqqkqonk",
        ".konnkqqeeeqqknok.",
        ".keonnnnkkknnnnek.",
        "..keonnnnnnnnoek..",
        "...kkeeeeeeeeek...",
        ".....kkkkkkkk.....",
        "..................",
    ),
}

# Goods palettes for the 3-tier shop shelf.
BOX_WOOD_MID: RGB = (146, 108, 66)
BOX_WOOD_DARK: RGB = (92, 66, 38)
BOX_WOOD_LIT: RGB = (176, 136, 90)
BOX_DARK_MID: RGB = (92, 72, 56)
BOX_DARK_DARK: RGB = (58, 44, 34)
BOX_DARK_LIT: RGB = (122, 98, 76)
BRASS_CLASP: RGB = (196, 152, 74)

JAR_CLAY_MID: RGB = (158, 92, 62)
JAR_CLAY_DARK: RGB = (104, 56, 38)
JAR_CLAY_LIT: RGB = (188, 122, 86)
JAR_SAGE_MID: RGB = (104, 126, 108)
JAR_SAGE_DARK: RGB = (64, 82, 68)
JAR_SAGE_LIT: RGB = (138, 160, 140)
JAR_BAND: RGB = (212, 196, 164)

ROLL_INDIGO: tuple[RGB, RGB, RGB] = ((42, 58, 96), (66, 86, 132), (102, 124, 168))
ROLL_MADDER: tuple[RGB, RGB, RGB] = ((96, 42, 36), (144, 68, 56), (176, 100, 82))
ROLL_OCHRE: tuple[RGB, RGB, RGB] = ((122, 94, 46), (174, 138, 72), (204, 172, 104))


def spread(rows: Grid, corner: tuple[int, int], size: tuple[int, int]) -> Grid:
    """Stretch a part of a drawing over the whole sheet, which the panel of a cutout shows."""
    (left, top), (width, height) = corner, size
    whole = np.arange(SIZE)
    return rows[np.ix_(top + whole * height // SIZE, left + whole * width // SIZE)]


class ShopBlockPainter:
    """Paint all block textures for shop signs, wall tool racks, and display shelves."""

    def shop_iron(self, rng: random.Random) -> Grid:
        """Paint hammered dark wrought iron for brackets, chains, hammer head, and tongs."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                mottle = round(math.sin(x * 0.7 + y * 0.9) * 5.0) + rng.randint(-4, 4)
                base = IRON_LIT if (x % 8 == 1 and y % 8 == 1) else IRON_MID
                if x in (0, 31) or y in (0, 31):
                    base = IRON_DARK
                paint_pixel(rows, x, y, shift(base, mottle))
        return rows

    def shop_sign_wood(self, rng: random.Random) -> Grid:
        """Paint weathered dark oak edges for the hanging signboard."""
        rows = oak_grain(rng, SIGN_FRAME_MID, SIGN_FRAME_DARK, RACK_WOOD_LIT)
        for y in range(SIZE):
            for x in range(SIZE):
                if x in (0, 31) or y in (0, 31):
                    paint_pixel(rows, x, y, shift(SIGN_FRAME_DARK, rng.randint(-4, 4)))
        return rows

    def _paint_sign_face(self, rng: random.Random, emblem: Sequence[str]) -> Grid:
        """Paint a framed hanging signboard face aligned to box [7, 2, 2, 9, 12, 14]."""
        rows = self.shop_sign_wood(rng)
        # East and west faces both map z=2..14 -> x=4..27 and y=2..12 -> y=8..27.
        x0, x1, y0, y1 = 4, 27, 8, 27
        for y in range(y0, y1 + 1):
            grain = round(math.sin(y * 0.85) * 3.0)
            for x in range(x0, x1 + 1):
                if x in (x0, x1) or y in (y0, y1):
                    col = shift(SIGN_FRAME_DARK, rng.randint(-4, 4))
                elif x in (x0 + 1, x1 - 1) or y in (y0 + 1, y1 - 1):
                    col = shift(SIGN_FRAME_MID, rng.randint(-4, 4))
                else:
                    t = 0.0 if (y < y1 - 3 and x > x0 + 2) else 0.45
                    base = blend_rgb(SIGN_PANEL_BASE, SIGN_PANEL_SHADE, t)
                    col = shift(base, grain + rng.randint(-3, 3))
                paint_pixel(rows, x, y, col)

        # Tiny forged corner rivets on the inner frame corners.
        for rx, ry in (
            (x0 + 2, y0 + 2),
            (x1 - 2, y0 + 2),
            (x0 + 2, y1 - 2),
            (x1 - 2, y1 - 2),
        ):
            paint_pixel(rows, rx, ry, IRON_DARK)

        # Center the 18x14 emblem cleanly inside the 20x16 pale panel.
        ox = x0 + 3
        oy = y0 + 3
        # Subtle warm drop shadow behind non-transparent pixels for distant readability.
        for dy, line in enumerate(emblem):
            for dx, ch in enumerate(line):
                if ch != ".":
                    here = color_at(rows, ox + dx, oy + dy + 1)
                    paint_pixel(
                        rows,
                        ox + dx,
                        oy + dy + 1,
                        blend_rgb(here, SIGN_FRAME_DARK, 0.25),
                    )
        stamp(rows, ox, oy, emblem, EMBLEM_PALETTE)
        return rows

    def sign_painters(self) -> Mapping[str, Painter]:
        """Return one deterministic painter per shop-sign variant."""
        return {
            f"shop_sign_{name}": (
                lambda rng, pattern=pattern: self._paint_sign_face(rng, pattern)
            )
            for name, pattern in SIGN_EMBLEMS.items()
        }

    def tool_rack_wood(self, rng: random.Random) -> Grid:
        """Paint horizontal aged oak planks for the wall-mounted tool rack."""
        rows = oak_grain(rng, RACK_WOOD_MID, RACK_WOOD_DARK, RACK_WOOD_LIT)
        for y in range(SIZE):
            for x in range(SIZE):
                if y in (6, 12, 22, 26) or x in (2, 29):
                    paint_pixel(rows, x, y, shift(RACK_WOOD_DARK, rng.randint(-4, 4)))
        # Iron mounting pins at rail ends.
        for px, py in ((4, 8), (27, 8), (4, 24), (27, 24)):
            paint_pixel(rows, px, py, IRON_DARK)
            paint_pixel(rows, px, py + 1, IRON_LIT)
        return rows

    def tool_handle(self, rng: random.Random) -> Grid:
        """Paint smooth oiled ash wood for hammer and saw handles."""
        return oak_grain(rng, HANDLE_WOOD_MID, HANDLE_WOOD_DARK, HANDLE_WOOD_LIT)

    def tool_hammer_head(self, rng: random.Random) -> Grid:
        """Paint a forged iron hammer head with bright striking cheeks and center wedge."""
        rows = self.shop_iron(rng)
        # Hammer head spans x=2..6 (px 4..11), y=11..13 (px 6..9).
        for y in range(6, 10):
            for x in range(4, 12):
                if x in (4, 11):
                    col = shift(STEEL_LIT, rng.randint(-3, 3))
                elif x in (5, 10):
                    col = shift(STEEL_MID, rng.randint(-3, 3))
                elif y == 6 and x in (7, 8):
                    col = HANDLE_WOOD_MID
                else:
                    col = shift(IRON_DARK, rng.randint(-3, 3))
                paint_pixel(rows, x, y, col)
        return rows

    def tool_tongs_pivot(self, rng: random.Random) -> Grid:
        """Paint forged iron tongs hinge with a dark rim and bright steel rivet."""
        rows = self.shop_iron(rng)
        # Tongs pivot box spans x=7..10 (px 14..19), y=10..12 (px 8..11).
        for y in range(8, 12):
            for x in range(14, 20):
                if x in (14, 19) or y in (8, 11):
                    paint_pixel(rows, x, y, shift(IRON_DARK, rng.randint(-3, 3)))
        for ry in (9, 10):
            for rx in (16, 17):
                paint_pixel(rows, rx, ry, IRON_LIT)
        return rows

    def tool_tongs_jaw(self, rng: random.Random) -> Grid:
        """Paint curved pincer jaws with transparent margins so no stray edges bleed onto side faces."""
        rows = blank_canvas()
        # Drawn at the size of the box, whose thin sides show the whole sheet.
        jaw_pixels = {
            (14, 6),
            (14, 7),
            (15, 5),
            (15, 6),
            (15, 7),
            (16, 4),
            (16, 5),
            (19, 6),
            (19, 7),
            (18, 5),
            (18, 6),
            (18, 7),
            (17, 4),
            (17, 5),
        }
        for x, y in jaw_pixels:
            col = IRON_LIT if y == 4 or x in (15, 18) else IRON_MID
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return spread(rows, (14, 4), (6, 4))

    def tool_saw_handle(self, rng: random.Random) -> Grid:
        """Paint an oiled oak handsaw grip with brass rivets and dark inner bevel."""
        rows = oak_grain(rng, HANDLE_WOOD_MID, HANDLE_WOOD_DARK, HANDLE_WOOD_LIT)
        # Front face of saw handle [11, 10, 1, 14, 13, 3] maps to x=22..27, y=6..11.
        for y in range(6, 12):
            for x in range(22, 28):
                if x in (22, 27) or y in (6, 11):
                    paint_pixel(rows, x, y, shift(HANDLE_WOOD_DARK, rng.randint(-3, 3)))
                elif (x, y) in ((23, 9), (26, 9), (24, 10)):
                    paint_pixel(rows, x, y, BRASS_CLASP)
                elif x in (24, 25) and y in (7, 8):
                    paint_pixel(rows, x, y, HANDLE_WOOD_DARK)
        return rows

    def saw_blade(self, rng: random.Random) -> Grid:
        """Paint a cutout steel handsaw blade with crisp serrated teeth along the left edge."""
        rows = blank_canvas()
        # Drawn at the size of the box, whose thin sides show the whole sheet.
        for y in range(SIZE):
            for x in range(SIZE):
                # Carve real cutout teeth along column 22 on the blade body (y=12..27).
                in_blade = 22 <= x <= 27 and 12 <= y <= 27
                if not in_blade:
                    # Leave outside pixels transparent so cutout silhouette reads cleanly.
                    continue
                if x == 22 and (y % 3 == 1):
                    continue
                bevel = -10 if x == 23 else (12 if x == 27 else 0)
                if y >= 26:
                    bevel -= 12
                sheen = round(math.sin((y - 12) * 0.65) * 9.0)
                base = STEEL_LIT if x == 26 else (STEEL_DARK if x == 22 else STEEL_MID)
                paint_pixel(rows, x, y, shift(base, bevel + sheen + rng.randint(-3, 3)))
        return spread(rows, (22, 12), (6, 16))

    def shelf_wood(self, rng: random.Random) -> Grid:
        """Paint warm sturdy oak frame boards for the three-tier display shelf."""
        rows = oak_grain(rng, SHELF_WOOD_MID, SHELF_WOOD_DARK, SHELF_WOOD_LIT)
        for y in range(SIZE):
            for x in range(SIZE):
                # Darken board lips along each shelf level (0..1, 5..6, 10..11, 15..16).
                if y in (0, 1, 10, 11, 20, 21, 30, 31):
                    shade = 8 if y % 10 == 0 else -10
                    paint_pixel(
                        rows,
                        x,
                        y,
                        shift(color_at(rows, x, y), shade + rng.randint(-3, 3)),
                    )
        return rows

    def shelf_back(self, rng: random.Random) -> Grid:
        """Paint darker vertical tongue-and-groove backing so shelf goods pop clearly."""
        rows = oak_grain(rng, SHELF_BACK_MID, SHELF_BACK_DARK, SHELF_BACK_LIT)
        for y in range(SIZE):
            for x in range(SIZE):
                if x % 8 == 0:
                    paint_pixel(rows, x, y, shift(SHELF_BACK_DARK, -8))
                # Soft drop shadow below each horizontal shelf overhang.
                if y in (2, 3, 12, 13, 22, 23):
                    paint_pixel(
                        rows,
                        x,
                        y,
                        shift(color_at(rows, x, y), -12 if y % 2 == 0 else -5),
                    )
        return rows

    def _draw_box_rect(
        self,
        rows: Grid,
        rng: random.Random,
        rect: tuple[int, int, int, int],
        mid: RGB,
        dark: RGB,
        lit: RGB,
    ) -> None:
        """Paint a framed wooden storage box with a brass clasp inside a pixel rectangle."""
        x0, y0, x1, y1 = rect
        for y in range(y0, y1):
            for x in range(x0, x1):
                border = x in (x0, x1 - 1) or y in (y0, y1 - 1)
                if border:
                    col = shift(dark, rng.randint(-3, 3))
                elif y == y0 + 1:
                    col = shift(lit, rng.randint(-3, 3))
                else:
                    col = shift(
                        mid, round(math.sin(y * 1.1) * 4.0) + rng.randint(-3, 3)
                    )
                paint_pixel(rows, x, y, col)
        # Centered brass clasp right below the lid edge.
        cx = (x0 + x1) // 2
        if y1 - y0 >= 4:
            paint_pixel(rows, cx, y0 + 1, BRASS_CLASP)
            paint_pixel(rows, cx - 1, y0 + 1, shift(BRASS_CLASP, -24))

    def shelf_box_wood(self, rng: random.Random) -> Grid:
        """Paint small warm pine trinket boxes aligned to shelf bottom-left and top-middle."""
        rows = oak_grain(rng, BOX_WOOD_MID, BOX_WOOD_DARK, BOX_WOOD_LIT)
        self._draw_box_rect(
            rows, rng, (4, 24, 14, 30), BOX_WOOD_MID, BOX_WOOD_DARK, BOX_WOOD_LIT
        )
        self._draw_box_rect(
            rows, rng, (12, 6, 20, 10), BOX_WOOD_MID, BOX_WOOD_DARK, BOX_WOOD_LIT
        )
        return rows

    def shelf_box_dark(self, rng: random.Random) -> Grid:
        """Paint a dark walnut clasp box aligned to the middle-right shelf slot."""
        rows = oak_grain(rng, BOX_DARK_MID, BOX_DARK_DARK, BOX_DARK_LIT)
        self._draw_box_rect(
            rows, rng, (18, 14, 28, 20), BOX_DARK_MID, BOX_DARK_DARK, BOX_DARK_LIT
        )
        return rows

    def _paint_jar(
        self,
        rng: random.Random,
        mid: RGB,
        dark: RGB,
        lit: RGB,
        body_rect: tuple[int, int, int, int],
        has_top_opening: bool = False,
    ) -> Grid:
        """Paint a glazed or terracotta jar with a pale band and optional painted top opening."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                shade = round(math.sin(x * math.tau / 16.0) * 6.0) + rng.randint(-4, 4)
                base = lit if y % 12 < 3 else (dark if y % 12 > 9 else mid)
                paint_pixel(rows, x, y, shift(base, shade))
        x0, y0, x1, y1 = body_rect
        band_y = (y0 + y1) // 2
        for x in range(x0, x1):
            paint_pixel(rows, x, band_y, shift(JAR_BAND, rng.randint(-4, 4)))
            paint_pixel(rows, x, y1 - 1, dark)
            paint_pixel(rows, x, y0, lit)
        if has_top_opening:
            # Box [2, 11, 2, 5, 14, 5] maps up face to x=4..9, y=4..9.
            for ty in range(5, 9):
                for tx in range(5, 9):
                    paint_pixel(rows, tx, ty, (38, 28, 22))
        return rows

    def shelf_jar_clay(self, rng: random.Random) -> Grid:
        """Paint a terracotta storage jar with pale slip stripe for the bottom shelf."""
        rows = self._paint_jar(
            rng, JAR_CLAY_MID, JAR_CLAY_DARK, JAR_CLAY_LIT, (18, 24, 26, 30)
        )
        # Subtle shadow beneath the flared neck and rounded shoulder highlight.
        for x in range(18, 26):
            paint_pixel(rows, x, 24, JAR_CLAY_DARK)
            paint_pixel(rows, x, 25, JAR_CLAY_LIT)
        return rows

    def shelf_jar_sage(self, rng: random.Random) -> Grid:
        """Paint a sage-glazed pottery jar with rim lip and pale shoulder band (no shared hole)."""
        rows = self._paint_jar(
            rng,
            JAR_SAGE_MID,
            JAR_SAGE_DARK,
            JAR_SAGE_LIT,
            (4, 4, 10, 10),
            has_top_opening=False,
        )
        for x in range(4, 10):
            paint_pixel(rows, x, 4, JAR_SAGE_LIT)
            paint_pixel(rows, x, 5, JAR_SAGE_DARK)
            paint_pixel(rows, x, 9, JAR_SAGE_DARK)
        return rows

    def _paint_cloth_roll(
        self,
        rng: random.Random,
        ramp: tuple[RGB, RGB, RGB],
        front_rect: tuple[int, int, int, int],
    ) -> Grid:
        """Paint a woven cloth bolt with a spiral end centered on its front face rectangle."""
        dark, mid, lit = ramp
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                weave = 5 if (x + y) % 2 == 0 else -4
                col = shift(mid, weave + rng.randint(-3, 3))
                # Pale binding twine stripe across the bolt sides.
                if y in (6, 14, 22, 30):
                    col = shift(JAR_BAND, -18 + rng.randint(-3, 3))
                paint_pixel(rows, x, y, col)
        x0, y0, x1, y1 = front_rect
        cx = (x0 + x1 - 1) / 2.0
        cy = (y0 + y1 - 1) / 2.0
        for y in range(y0, y1):
            for x in range(x0, x1):
                dist = math.hypot((x - cx) * 0.85, (y - cy) * 1.15)
                if dist < 1.0:
                    col = dark
                elif dist < 2.0:
                    col = lit
                elif dist < 3.0:
                    col = dark
                else:
                    col = mid if (x + y) % 2 == 0 else lit
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def shelf_cloth_indigo(self, rng: random.Random) -> Grid:
        """Paint an indigo wool cloth roll for the middle shelf."""
        return self._paint_cloth_roll(rng, ROLL_INDIGO, (4, 16, 12, 20))

    def shelf_cloth_madder(self, rng: random.Random) -> Grid:
        """Paint a madder-red cloth roll stacked on the middle shelf."""
        return self._paint_cloth_roll(rng, ROLL_MADDER, (6, 12, 14, 16))

    def shelf_cloth_ochre(self, rng: random.Random) -> Grid:
        """Paint an ochre-linen cloth roll for the top shelf."""
        return self._paint_cloth_roll(rng, ROLL_OCHRE, (22, 6, 28, 10))


def build(out: Output) -> None:
    """Collect all shop sign, tool rack, and display shelf textures."""
    painter = ShopBlockPainter()
    painters: dict[str, Painter] = {
        "shop_iron": painter.shop_iron,
        "shop_sign_wood": painter.shop_sign_wood,
        "tool_rack_wood": painter.tool_rack_wood,
        "tool_handle": painter.tool_handle,
        "tool_hammer_head": painter.tool_hammer_head,
        "tool_tongs_pivot": painter.tool_tongs_pivot,
        "tool_tongs_jaw": painter.tool_tongs_jaw,
        "tool_saw_handle": painter.tool_saw_handle,
        "saw_blade": painter.saw_blade,
        "shelf_wood": painter.shelf_wood,
        "shelf_back": painter.shelf_back,
        "shelf_box_wood": painter.shelf_box_wood,
        "shelf_box_dark": painter.shelf_box_dark,
        "shelf_jar_clay": painter.shelf_jar_clay,
        "shelf_jar_sage": painter.shelf_jar_sage,
        "shelf_cloth_indigo": painter.shelf_cloth_indigo,
        "shelf_cloth_madder": painter.shelf_cloth_madder,
        "shelf_cloth_ochre": painter.shelf_cloth_ochre,
        **painter.sign_painters(),
    }
    out.paint(f"{TEXTURES}/block", "shops", painters)
