"""Paint merchant camp props, settlement furnishings, antique cellar furniture and clear pillar mask."""

from __future__ import annotations

import math
import random

from blocks.ruins import (
    OLD_WOOD_DARK,
    OLD_WOOD_MOSS,
    OLD_WOOD_SEAM,
)
from blocks.workbenches import oak_grain
from canvas import (
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    color_at,
    flecks,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
    stamp,
)
from common import TEXTURES, Card, Output
from pottery import (
    CLAY_FIRED_BASE,
    CLAY_FIRED_DARK,
    CLAY_FIRED_SOOT,
    CLAY_FIRED_WARM,
    VESSEL_LIP_ROWS,
    VESSEL_NECK_ROWS,
    clay_fired,
)

# Warm honey-amber lantern panes framed by dark timber mullions.
LANTERN_WOOD_DARK: RGB = (58, 42, 28)
LANTERN_WOOD_MID: RGB = (92, 66, 42)
LANTERN_WOOD_LIT: RGB = (128, 94, 60)
LANTERN_GLOW_CORE: RGB = (255, 232, 152)
LANTERN_GLOW_MID: RGB = (238, 178, 76)
LANTERN_GLOW_EDGE: RGB = (188, 118, 48)
LANTERN_IRON: RGB = (54, 52, 54)
LANTERN_IRON_LIT: RGB = (96, 92, 88)

# Ochre-red merchant banner cloth, bone trim and square-holed coin emblem.
BANNER_RED_DARK: RGB = (104, 42, 32)
BANNER_RED_MID: RGB = (142, 58, 42)
BANNER_TRIM: RGB = (210, 192, 154)
BANNER_COIN_DARK: RGB = (138, 92, 40)
BANNER_COIN_MID: RGB = (206, 154, 68)
BANNER_COIN_LIT: RGB = (242, 206, 112)
BANNER_POLE_BASE: RGB = (108, 76, 48)
BANNER_POLE_DARK: RGB = (68, 46, 28)
BANNER_POLE_LIT: RGB = (144, 104, 66)

# Shipping crate pine/oak slats (warmer and more rustic than the chest).
CRATE_MID: RGB = (158, 118, 74)
CRATE_DARK: RGB = (108, 76, 44)
CRATE_LIT: RGB = (186, 146, 96)
CRATE_SEAM: RGB = (74, 50, 28)
NAIL_HEAD: RGB = (58, 56, 56)

# Coarse burlap sacks tied with pale hemp twine.
SACK_DARK: RGB = (118, 98, 72)
SACK_MID: RGB = (158, 134, 98)
SACK_LIT: RGB = (186, 162, 122)
SACK_GRAIN: RGB = (204, 178, 116)

# Coopered oak barrel staves with dark iron hoops.
BARREL_STAVE_MID: RGB = (134, 92, 54)
BARREL_STAVE_DARK: RGB = (88, 58, 34)
BARREL_STAVE_LIT: RGB = (166, 120, 74)
BARREL_HOOP_DARK: RGB = (48, 46, 48)
BARREL_HOOP_MID: RGB = (74, 72, 74)
BARREL_HOOP_LIT: RGB = (106, 102, 98)

# Earthy striped canvas for tent awnings and stall aprons.
AWNING_RED_MID: RGB = (148, 68, 52)
AWNING_RED_DARK: RGB = (110, 48, 36)
AWNING_CREAM_MID: RGB = (214, 198, 166)
AWNING_CREAM_DARK: RGB = (178, 160, 128)
AWNING_HEM_DARK: RGB = (84, 56, 40)

# Leaning wagon wheel dimensions (two pixels per sixteenth of a block).
CART_WHEEL_PIXELS = 28
WHEEL_IRON_DARK: RGB = (46, 44, 46)
WHEEL_IRON_LIT: RGB = (84, 80, 78)
WHEEL_WOOD_DARK: RGB = (78, 54, 34)
WHEEL_WOOD_MID: RGB = (122, 86, 54)
WHEEL_WOOD_LIT: RGB = (156, 114, 72)

# Antique cellar planks: warm ash-greige weathered wood, clearly apart from golden planks and brown old_wood.
CELLAR_PLANK_MID: RGB = (138, 134, 124)
CELLAR_PLANK_LIT: RGB = (164, 158, 146)
CELLAR_PLANK_DARK: RGB = (102, 98, 90)
CELLAR_PLANK_SEAM: RGB = (68, 64, 58)
CELLAR_WORM_CORE: RGB = (52, 46, 40)
CELLAR_WORM_RIM: RGB = (168, 162, 148)

# Antique cellar table and chair wood: aged cool walnut-ash distinct from oak workbenches.
OLD_FURN_MID: RGB = (112, 102, 90)
OLD_FURN_DARK: RGB = (72, 64, 56)
OLD_FURN_LIT: RGB = (142, 132, 118)

# Collector's painted vessel pigments: ochre-red, bone-white, and indigo-blue.
VESSEL_OCHRE_RED: RGB = (156, 56, 40)
VESSEL_OCHRE_DARK: RGB = (108, 38, 28)
VESSEL_BONE: RGB = (232, 222, 198)
VESSEL_INDIGO: RGB = (48, 76, 112)
VESSEL_INDIGO_LIT: RGB = (74, 106, 144)

# Crisp square-holed coin emblem stamped across the merchant banner (16x16 pixels centered inside x=4..27, y=6..31).
BANNER_COIN_EMBLEM: tuple[str, ...] = (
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

# 16-pixel geometric frieze repeated twice around the painted vessel belly.
PAINTED_FRIEZE: tuple[str, ...] = (
    "RRRRRRRRRRRRRRRR",
    "W.W.W.W.W.W.W.W.",
    "IIIIWWIIIIWWIIII",
    "IIWWBBWWIIWWBBWW",
    "IWBBIIBBWWBBIIBB",
    "WBBWIIWBBBBWIIWW",
    "IWBBIIBBWWBBIIBB",
    "IIWWBBWWIIWWBBWW",
    "IIIIWWIIIIWWIIII",
    "W.W.W.W.W.W.W.W.",
    "RRRRRRRRRRRRRRRR",
)


class TradeBlockPainter:
    """Paint all block textures for copper-coin trade camps, settlements, and ruin cellars."""

    def clear(self, rng: random.Random) -> Grid:
        """Return a fully transparent 32x32 texture for invisible pillars and cutout bounds."""
        _ = rng
        return blank_canvas()

    def lantern_wood(self, rng: random.Random) -> Grid:
        """Paint dark oiled timber and iron accents for standing and hanging lanterns."""
        rows = oak_grain(rng, LANTERN_WOOD_MID, LANTERN_WOOD_DARK, LANTERN_WOOD_LIT)
        for y in range(SIZE):
            for x in range(SIZE):
                if y in (0, 31) or x in (0, 31):
                    paint_pixel(
                        rows, x, y, shift(LANTERN_WOOD_DARK, rng.randint(-4, 4))
                    )
                elif y in (6, 25) and x % 4 < 2:
                    paint_pixel(rows, x, y, shift(LANTERN_IRON_LIT, rng.randint(-6, 6)))
        return rows

    def lantern_glass(self, rng: random.Random) -> Grid:
        """Paint warm amber glowing lantern paper framed by dark wooden corner bars."""
        glow = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Outer frame and narrow mid-bar mullions read clearly at small sizes.
                border = x < 3 or x >= SIZE - 3 or y < 3 or y >= SIZE - 3
                mullion = y in (15, 16)
                if border or mullion:
                    col = (
                        LANTERN_WOOD_DARK
                        if (x in (0, 31) or y in (0, 31))
                        else LANTERN_WOOD_MID
                    )
                    paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
                    continue
                dist = math.hypot((x - 15.5) / 13.0, (y - 16.0) / 13.0)
                t = max(0.0, min(1.0, 1.0 - dist * 0.92 + glow[y][x] * 0.12))
                if t > 0.62:
                    col = blend_rgb(
                        LANTERN_GLOW_MID, LANTERN_GLOW_CORE, (t - 0.62) / 0.38
                    )
                else:
                    col = blend_rgb(LANTERN_GLOW_EDGE, LANTERN_GLOW_MID, t / 0.62)
                # Subtle warm fiber flecks give hand-oiled paper texture without fuzz.
                if (x + y * 3) % 11 == 0:
                    col = shift(col, -8)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def banner_pole(self, rng: random.Random) -> Grid:
        """Paint a sturdy weathered oak banner mast with dark iron collars."""
        rows = oak_grain(rng, BANNER_POLE_BASE, BANNER_POLE_DARK, BANNER_POLE_LIT)
        for y in range(SIZE):
            if y in (4, 5, 22, 23):
                for x in range(SIZE):
                    col = LANTERN_IRON_LIT if y in (4, 22) else LANTERN_IRON
                    paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def banner_flag(self, rng: random.Random) -> Grid:
        """Paint an ochre-red woven merchant flag aligned to the upper box UV window (x=4..27, y=6..31)."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.2)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                weave = 5 if (x + y) % 2 == 0 else -4
                tone = round(field[y][x] * 7.0) + weave + rng.randint(-3, 3)
                fold = round(math.sin((x - 4) * math.tau / 12.0) * 5.0)
                col = shift(BANNER_RED_MID, tone + fold)
                # Visible cloth box spans x=2..14 (px 4..27) and y=0..13 (px 6..31).
                in_edge = x in (4, 27) or y in (6, 30, 31)
                in_trim = (x in (5, 26) and 7 <= y <= 29) or (
                    y in (7, 29) and 5 <= x <= 26
                )
                if in_edge:
                    col = shift(BANNER_RED_DARK, weave + rng.randint(-3, 3))
                elif in_trim:
                    col = shift(BANNER_TRIM, rng.randint(-5, 5))
                if y == 6:
                    col = shift(BANNER_RED_DARK, -8 + rng.randint(-3, 3))
                if y == 31 and x % 4 in (1, 2):
                    col = shift(BANNER_TRIM, -12 + rng.randint(-4, 4))
                paint_pixel(rows, x, y, col)

        palette = {
            "o": BANNER_COIN_DARK,
            "C": BANNER_COIN_MID,
            "L": BANNER_COIN_LIT,
        }
        ox = (SIZE - len(BANNER_COIN_EMBLEM[0])) // 2
        oy = 10
        for dy, line in enumerate(BANNER_COIN_EMBLEM):
            for dx, ch in enumerate(line):
                if ch != ".":
                    here = color_at(rows, ox + dx, oy + dy + 1)
                    paint_pixel(
                        rows,
                        ox + dx,
                        oy + dy + 1,
                        blend_rgb(here, BANNER_RED_DARK, 0.72),
                    )
        stamp(rows, ox, oy, BANNER_COIN_EMBLEM, palette)
        return rows

    def crate_side(self, rng: random.Random) -> Grid:
        """Paint nailed wooden shipping-crate boards with outer frame battens and diagonal brace."""
        rows = blank_canvas()
        field = periodic_field(rng, ((8, 0.75), (4, 0.45), (2, 0.2)))
        for y in range(SIZE):
            board = y // 8
            board_bias = (-6, 5, -3, 7)[board]
            for x in range(SIZE):
                grain = round(
                    math.sin(y * 0.9 + math.sin(x * 0.25 + board) * 1.4) * 5.0
                )
                col = shift(
                    CRATE_MID,
                    board_bias + grain + round(field[y][x] * 7.0) + rng.randint(-4, 4),
                )
                if y % 8 == 0:
                    col = shift(CRATE_SEAM, rng.randint(-4, 4))
                elif y % 8 == 1:
                    col = shift(col, 10)
                # Diagonal reinforcement batten across the recessed slat field.
                if abs(x - y) <= 2 and 4 <= x <= 27 and 4 <= y <= 27:
                    col = shift(
                        CRATE_LIT,
                        6
                        if x - y == -2
                        else (-10 if x - y == 2 else 0) + rng.randint(-4, 4),
                    )
                elif abs(x - y) == 3 and 4 <= x <= 27 and 4 <= y <= 27:
                    col = shift(col, -20)
                # Thick outer shipping frame battens on all four edges.
                frame = x < 4 or x >= SIZE - 4 or y < 4 or y >= SIZE - 4
                if frame:
                    edge = x in (0, 31) or y in (0, 31)
                    inner = (x in (3, 28) and 3 <= y <= 28) or (
                        y in (3, 28) and 3 <= x <= 28
                    )
                    col = shift(
                        CRATE_DARK if (edge or inner) else CRATE_LIT,
                        -6 if edge else rng.randint(-4, 4),
                    )
                paint_pixel(rows, x, y, col)
        # Iron nails at corners and along the brace ends.
        for nx, ny in (
            (2, 2),
            (29, 2),
            (2, 29),
            (29, 29),
            (2, 15),
            (29, 15),
            (5, 5),
            (26, 26),
        ):
            paint_pixel(rows, nx, ny, NAIL_HEAD)
        return rows

    def crate_top(self, rng: random.Random) -> Grid:
        """Paint the framed plank lid of a shipping crate with corner iron nails."""
        rows = blank_canvas()
        field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        for y in range(SIZE):
            board = y // 8
            board_bias = (5, -5, 4, -6)[board]
            for x in range(SIZE):
                grain = round(math.sin(y * 1.1 + x * 0.16) * 4.0)
                col = shift(
                    CRATE_MID,
                    board_bias + grain + round(field[y][x] * 6.0) + rng.randint(-4, 4),
                )
                if y % 8 == 0:
                    col = shift(CRATE_SEAM, rng.randint(-4, 4))
                elif y % 8 == 1:
                    col = shift(col, 9)
                if x < 4 or x >= SIZE - 4 or y < 4 or y >= SIZE - 4:
                    edge = x in (0, 31) or y in (0, 31)
                    inner = (x in (3, 28) and 3 <= y <= 28) or (
                        y in (3, 28) and 3 <= x <= 28
                    )
                    col = shift(
                        CRATE_DARK if (edge or inner) else CRATE_LIT,
                        -5 if edge else rng.randint(-3, 3),
                    )
                paint_pixel(rows, x, y, col)
        for nx, ny in ((2, 2), (29, 2), (2, 29), (29, 29)):
            paint_pixel(rows, nx, ny, NAIL_HEAD)
        return rows

    def sacks_body(self, rng: random.Random) -> Grid:
        """Paint coarse woven burlap fabric with vertical gathered folds and shaded bottom slump."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.45), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                weave = 6 if (x + y) % 2 == 0 else -5
                # Soft vertical cloth folds give burlap sacks a plump rounded silhouette.
                fold = round(math.sin(x * math.tau / 8.0) * 8.0)
                col = shift(
                    SACK_MID,
                    round(field[y][x] * 9.0) + weave + fold + rng.randint(-4, 4),
                )
                if y > 24:
                    col = blend_rgb(col, SACK_DARK, (y - 24) / 8.0 * 0.55)
                if y % 8 == 0 and (x % 3 == 0):
                    col = shift(col, -10)
                if x in (8, 24) and y > 4:
                    col = shift(col, -12 if y % 2 == 0 else -4)
                paint_pixel(rows, x, y, col)
        flecks(rows, rng, SACK_LIT, 18, spread=6)
        flecks(rows, rng, SACK_DARK, 14, spread=5)
        return rows

    def sacks_top(self, rng: random.Random) -> Grid:
        """Paint gathered sack mouths peeking slightly with pale grain or dark tied folds."""
        rows = self.sacks_body(rng)
        for y in range(SIZE):
            for x in range(SIZE):
                dist = math.hypot(x - 15.5, y - 15.5)
                col = color_at(rows, x, y)
                if dist < 4.5:
                    col = blend_rgb(SACK_GRAIN, SACK_DARK, dist / 9.0)
                elif dist < 7.0:
                    col = blend_rgb(col, SACK_DARK, 0.55)
                elif dist < 10.0:
                    col = shift(col, 10)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def barrel_side(self, rng: random.Random) -> Grid:
        """Paint vertical coopered oak staves encircled by two riveted wrought-iron hoops."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
        rows = blank_canvas()
        stave_bias = (-7, 4, -3, 8, -5, 6, -4, 3)
        for y in range(SIZE):
            # Subtle belly light catch and bottom damp shadow sell curved staves.
            curve = round(math.sin(y * math.pi / (SIZE - 1)) * 10.0) - (
                8 if y > 26 else 0
            )
            for x in range(SIZE):
                stave = x // 4
                sx = x % 4
                col = shift(
                    BARREL_STAVE_MID,
                    stave_bias[stave]
                    + curve
                    + round(field[y][x] * 7.0)
                    + rng.randint(-3, 3),
                )
                if sx == 0:
                    col = shift(BARREL_STAVE_DARK, -12 + rng.randint(-3, 3))
                elif sx == 2:
                    col = shift(col, 8)
                # Two riveted dark wrought-iron hoops aligned to the stepped barrel bands (y=11..12, y=3..4).
                if y in (7, 8, 9, 22, 23, 24):
                    hoop_lit = (
                        BARREL_HOOP_LIT
                        if y in (7, 22)
                        else (BARREL_HOOP_DARK if y in (9, 24) else BARREL_HOOP_MID)
                    )
                    col = shift(hoop_lit, rng.randint(-3, 3))
                    if y in (8, 23) and x % 8 == 3:
                        col = shift(BARREL_HOOP_LIT, 14)
                elif y in (10, 25):
                    col = shift(col, -16)
                paint_pixel(rows, x, y, col)
        return rows

    def barrel_top(self, rng: random.Random) -> Grid:
        """Paint circular coopered oak barrel lid boards inside a dark rim chime."""
        rows = blank_canvas()
        for y in range(SIZE):
            board = y // 8
            bias = (-5, 5, -3, 6)[board]
            for x in range(SIZE):
                dist = math.hypot(x - 15.5, y - 15.5)
                grain = round(math.sin(x * 0.35 + y * 0.8) * 4.0)
                col = shift(BARREL_STAVE_MID, bias + grain + rng.randint(-4, 4))
                if y % 8 == 0:
                    col = shift(BARREL_STAVE_DARK, -10)
                if dist > 13.0:
                    col = shift(BARREL_STAVE_DARK, -12)
                elif dist > 11.2:
                    col = shift(BARREL_STAVE_LIT, 6)
                # Small corked bung recess.
                if math.hypot(x - 21.0, y - 13.0) < 1.8:
                    col = BARREL_STAVE_DARK
                paint_pixel(rows, x, y, col)
        return rows

    def awning_stripe(self, rng: random.Random) -> Grid:
        """Paint seamless muted ochre-red and linen-cream striped tent canvas."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.4), (2, 0.2)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Four bold 8px stripes tile cleanly across adjacent canopy slabs.
                in_red = (x // 8) % 2 == 0
                weave = 5 if (x + y) % 2 == 0 else -4
                base = AWNING_RED_MID if in_red else AWNING_CREAM_MID
                edge = AWNING_RED_DARK if in_red else AWNING_CREAM_DARK
                col = shift(base, round(field[y][x] * 7.0) + weave + rng.randint(-3, 3))
                if x % 8 in (0, 7):
                    col = blend_rgb(col, edge, 0.45)
                # Subtle horizontal stitched seam running across the canvas.
                if y == 16 and x % 2 == 0:
                    col = blend_rgb(col, AWNING_HEM_DARK, 0.35)
                paint_pixel(rows, x, y, col)
        return rows

    def stall_apron(self, rng: random.Random) -> Grid:
        """Paint a striped draped merchant stall cloth aligned to box y=3..12 (rows 8..25)."""
        rows = self.awning_stripe(rng)
        for y in range(SIZE):
            for x in range(SIZE):
                col = color_at(rows, x, y)
                # Clear horizontal stitched fold near top, overhang shadow right below tabletop lip (row 8).
                if y in (8, 9, 10):
                    col = blend_rgb(col, AWNING_HEM_DARK, 0.58 - (y - 8) * 0.16)
                elif y in (22, 23):
                    col = blend_rgb(col, AWNING_HEM_DARK, 0.36)
                elif y >= 24:
                    # Crisp cream-and-umber tassel fringe along the hanging hem (visible right at y=3..4).
                    col = AWNING_CREAM_DARK if (x % 4 < 2) else AWNING_HEM_DARK
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def cart_wheel_ring(self, rng: random.Random) -> Grid:
        """Paint a crisp 28x28 wagon wheel with iron tire, oak felloe, 8 spokes, and hub."""
        rows = blank_canvas()
        middle = CART_WHEEL_PIXELS / 2.0
        for y in range(CART_WHEEL_PIXELS):
            for x in range(CART_WHEEL_PIXELS):
                dx, dy = x + 0.5 - middle, y + 0.5 - middle
                far = math.hypot(dx, dy)
                if far > middle:
                    continue
                is_tire = far > middle - 1.5
                is_felloe = middle - 3.6 < far <= middle - 1.5
                is_hub = far <= 3.1
                is_axle = far <= 1.2
                # Eight radial spokes: four orthogonal and four diagonal.
                spoke = min(abs(dx), abs(dy)) < 1.05 or abs(abs(dx) - abs(dy)) < 1.05
                if not (is_tire or is_felloe or is_hub or spoke):
                    continue
                if is_axle:
                    col = WHEEL_IRON_DARK
                elif is_hub:
                    col = (
                        shift(WHEEL_IRON_LIT, 10)
                        if (far > 2.0 and dy < 1)
                        else WHEEL_WOOD_MID
                    )
                elif is_tire:
                    col = WHEEL_IRON_LIT if dy < -2 else WHEEL_IRON_DARK
                    if (round(math.atan2(dy, dx) * 4.0) % 2 == 0) and abs(
                        far - (middle - 0.8)
                    ) < 0.45:
                        col = shift(col, 14)
                elif is_felloe:
                    col = (
                        WHEEL_WOOD_LIT
                        if (dy < 0 and far > middle - 2.6)
                        else (WHEEL_WOOD_DARK if far < middle - 2.8 else WHEEL_WOOD_MID)
                    )
                else:
                    col = WHEEL_WOOD_LIT if (dx + dy) < 0 else WHEEL_WOOD_MID
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    def old_planks(self, rng: random.Random) -> Grid:
        """Paint weathered ash-grey cellar planks with deep splits, chipped seams, and wormholes."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
        rows = blank_canvas()
        board_bias = (-8, 6, -4, 9)
        for y in range(SIZE):
            board = y // 8
            for x in range(SIZE):
                grain = round(
                    math.sin(y * 1.15 + math.sin(x * 0.28 + board) * 1.5) * 5.0
                )
                t = max(0.0, min(1.0, 0.5 + 0.5 * field[y][x]))
                base = blend_rgb(CELLAR_PLANK_DARK, CELLAR_PLANK_LIT, t * 0.85)
                base = blend_rgb(base, CELLAR_PLANK_MID, 0.45)
                col = shift(base, board_bias[board] + grain + rng.randint(-4, 4))
                # Deep staggered board grooves and weathered end joints.
                if y % 8 == 0 or (x + board * 12) % SIZE == 0:
                    col = shift(CELLAR_PLANK_SEAM, rng.randint(-4, 4))
                elif y % 8 == 1:
                    col = shift(col, 11)
                elif y % 8 == 7:
                    col = shift(col, -9)
                # Sparse pale damp lichen haze along lower edges.
                if y > 26 and field[y][x] > 0.35:
                    col = blend_rgb(col, OLD_WOOD_MOSS, 0.22)
                paint_pixel(rows, x, y, col)

        # Subtle feathered age splits running along the weathered boards without harsh black dashes.
        for sx, sy, length in ((5, 4, 8), (19, 13, 6), (8, 21, 7), (22, 27, 6)):
            for dx in range(length):
                px = (sx + dx) % SIZE
                py = sy + (1 if dx == length // 2 and sy < 28 else 0)
                here = color_at(rows, px, py)
                paint_wrap(rows, px, py, blend_rgb(here, CELLAR_PLANK_SEAM, 0.55))
                paint_wrap(
                    rows, px, py + 1, shift(color_at(rows, px, (py + 1) % SIZE), 5)
                )

        # Sparse irregular wormholes blended softly into the weathered wood grain.
        for hx, hy in ((11, 5), (26, 3), (15, 14), (24, 22), (9, 29)):
            here = color_at(rows, hx, hy)
            paint_wrap(rows, hx, hy, blend_rgb(here, CELLAR_WORM_CORE, 0.72))
            paint_wrap(
                rows,
                hx + 1,
                hy,
                blend_rgb(color_at(rows, (hx + 1) % SIZE, hy), CELLAR_WORM_RIM, 0.45),
            )
        return rows

    def old_furniture_wood(self, rng: random.Random) -> Grid:
        """Paint aged cool-toned cellar furniture timber with subtle grain and wormholes."""
        rows = oak_grain(rng, OLD_FURN_MID, OLD_FURN_DARK, OLD_FURN_LIT)
        for y in range(SIZE):
            for x in range(SIZE):
                col = color_at(rows, x, y)
                if y in (0, 31):
                    col = blend_rgb(col, OLD_WOOD_DARK, 0.35)
                if y == 16:
                    col = blend_rgb(col, OLD_WOOD_SEAM, 0.5)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        # Two tiny wormholes keep the vintage heirloom character consistent with old_planks.
        for hx, hy in ((8, 9), (23, 21), (14, 26)):
            paint_pixel(rows, hx, hy, CELLAR_WORM_CORE)
            paint_pixel(rows, hx + 1, hy, OLD_FURN_LIT)
        return rows

    def painted_vessel_side(self, rng: random.Random) -> Grid:
        """Paint a collector's storage vessel with an ochre-red, bone-white, and indigo frieze."""
        rows = clay_fired(rng, CLAY_FIRED_BASE)
        for y in range(SIZE):
            for x in range(SIZE):
                col = color_at(rows, x, y)
                if y >= 28:
                    t = min(1.0, (y - 27) / 4.0) * 0.38
                    col = blend_rgb(col, CLAY_FIRED_SOOT, t)
                elif y in VESSEL_LIP_ROWS:
                    lift = 10 if y == VESSEL_LIP_ROWS[0] else 3
                    if y == VESSEL_LIP_ROWS[1]:
                        col = (
                            blend_rgb(col, VESSEL_BONE, 0.48)
                            if x % 4 < 2
                            else blend_rgb(col, VESSEL_OCHRE_RED, 0.55)
                        )
                    else:
                        col = shift(blend_rgb(col, CLAY_FIRED_WARM, 0.35), lift)
                elif y in VESSEL_NECK_ROWS:
                    if y == VESSEL_NECK_ROWS[1]:
                        col = blend_rgb(col, VESSEL_OCHRE_RED, 0.72)
                    elif y == VESSEL_NECK_ROWS[2]:
                        col = blend_rgb(col, VESSEL_INDIGO, 0.62)
                    else:
                        col = blend_rgb(col, CLAY_FIRED_DARK, 0.25)
                elif y == 13:
                    col = VESSEL_OCHRE_DARK
                paint_pixel(rows, x, y, col)

        # Stamp the bold 11-row geometric frieze across the broad vessel belly (rows 16..26).
        pigments = {
            "R": VESSEL_OCHRE_RED,
            "W": VESSEL_BONE,
            "I": VESSEL_INDIGO,
            "B": VESSEL_INDIGO_LIT,
            ".": VESSEL_OCHRE_DARK,
        }
        for dy, pattern_row in enumerate(PAINTED_FRIEZE):
            py = 16 + dy
            for x in range(SIZE):
                key = pattern_row[x % len(pattern_row)]
                col = shift(pigments[key], rng.randint(-4, 4))
                # Soft terracotta darkening at the very lower belly edge for rounded volume.
                if dy == len(PAINTED_FRIEZE) - 1:
                    col = blend_rgb(col, VESSEL_OCHRE_DARK, 0.25)
                paint_pixel(rows, x, py, col)
        return rows

    def painted_vessel_top(self, rng: random.Random) -> Grid:
        """Paint the painted vessel rim top with an indigo-and-bone concentric collar."""
        rows = clay_fired(rng, CLAY_FIRED_BASE)
        for y in range(SIZE):
            for x in range(SIZE):
                col = color_at(rows, x, y)
                dist = math.hypot(x - 15.5, y - 15.5)
                if dist < 7.8:
                    depth = max(0.0, 1.0 - dist / 7.8)
                    col = blend_rgb(col, (52, 28, 18), 0.30 + 0.56 * depth)
                elif dist < 9.2:
                    col = VESSEL_BONE if ((x + y) % 3 != 0) else VESSEL_INDIGO
                elif dist < 10.6:
                    col = VESSEL_OCHRE_RED if dist > 9.9 else VESSEL_INDIGO
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows


def build(out: Output) -> None:
    """Collect merchant props, cellar furniture textures, clear mask, and the cart-wheel model."""
    painter = TradeBlockPainter()
    out.paint(
        f"{TEXTURES}/block",
        "trade",
        {
            "clear": painter.clear,
            "lantern_wood": painter.lantern_wood,
            "lantern_glass": painter.lantern_glass,
            "banner_pole": painter.banner_pole,
            "banner_flag": painter.banner_flag,
            "crate_side": painter.crate_side,
            "crate_top": painter.crate_top,
            "sacks_body": painter.sacks_body,
            "sacks_top": painter.sacks_top,
            "barrel_side": painter.barrel_side,
            "barrel_top": painter.barrel_top,
            "awning_stripe": painter.awning_stripe,
            "stall_apron": painter.stall_apron,
            "cart_wheel_ring": painter.cart_wheel_ring,
            "old_planks": painter.old_planks,
            "old_furniture_wood": painter.old_furniture_wood,
            "painted_vessel_side": painter.painted_vessel_side,
            "painted_vessel_top": painter.painted_vessel_top,
        },
    )
    # Five closely layered wheel sheets tilted slightly backward give realistic solid rim depth.
    wheel_cards: list[Card] = [
        {
            "texture": "wheel",
            "from": [1, 0, z],
            "to": [15, 14, z],
            "uv": [0, 0, CART_WHEEL_PIXELS, CART_WHEEL_PIXELS],
            "pivot": [8, 0, 11.4],
            "rotate": [-14, 0, 0],
            "shade": [0.84, 1.0],
        }
        for z in (10.6, 11.0, 11.4, 11.8, 12.2)
    ]
    out.model("cart-wheel", {"wheel": "block/cart_wheel_ring"}, wheel_cards)
