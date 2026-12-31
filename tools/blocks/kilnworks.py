"""Paint textures, icons, and card models for beehive kilns, glass, cement, carpets, and power looms."""

from __future__ import annotations

import math
import random
from functools import partial

import numpy as np
from blocks.colored import DYES, PLAIN_TERRACOTTA
from blocks.gearing import GearingModelBuilder
from blocks.ironworks import (
    BLOOM_SOOT_DARK,
    emit_model,
)
from blocks.power import (
    DARK_OAK_LO,
    DARK_OAK_MID,
    DISK_PX,
    IRON_HI,
    IRON_LO,
    SAIL_HI,
    SAIL_MID,
    SAIL_SHADE,
    SAIL_STITCH,
)
from blocks.terrain import COLORS, LEGACY_COLORS, legacy
from canvas import (
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    blend_rgb,
    color_at,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
)
from common import TEXTURES, Card, Output
from items.textiles import (
    STRIPE_MID,
    WOOL_DARK,
    WOOL_HIGH,
    WOOL_MID,
    WOOL_SHADE,
)
from pottery import (
    CHAR_DARK,
    CLAY_FIRED_BASE,
    CLAY_FIRED_DARK,
    CLAY_FIRED_SOOT,
    CLAY_FIRED_WARM,
    EMBER_FRAMES,
)

# Red brick palette aligned with legacy block/bricks and its warm buff mortar.
BRICK_RED_BASE: RGB = LEGACY_COLORS["bricks"]
BRICK_RED_DARK: RGB = (122, 48, 34)
BRICK_RED_LIT: RGB = (198, 98, 72)

# Damp grey-brown wet clay for unfired brick and roof-tile stacks.
RAW_CLAY_BASE: RGB = (122, 110, 98)
RAW_CLAY_DARK: RGB = (88, 78, 68)
RAW_CLAY_LIT: RGB = (152, 138, 124)

# Unglazed fired terracotta roof-tile tones aligned with plain terracotta.
TILE_FIRED_BASE: RGB = PLAIN_TERRACOTTA
TILE_FIRED_DARK: RGB = (126, 76, 56)
TILE_FIRED_LIT: RGB = (198, 136, 108)

# Limestone and calcined quicklime tones.
LIMESTONE_BASE: RGB = COLORS["limestone"]
LIMESTONE_DARK: RGB = (164, 158, 140)
LIMESTONE_LIT: RGB = (232, 228, 212)
QUICKLIME_BASE: RGB = (236, 234, 224)
QUICKLIME_DARK: RGB = (194, 190, 178)
QUICKLIME_CRACK: RGB = (144, 140, 130)
QUICKLIME_LIT: RGB = (248, 246, 238)

# Glass batch mix (warm sand + white lime) and green soda-lime cake glass.
BATCH_SAND: RGB = (224, 200, 146)
BATCH_SAND_DARK: RGB = (188, 162, 110)
BATCH_LIME: RGB = (242, 240, 232)
CAKE_EDGE: RGB = (76, 124, 110)
CAKE_MID: RGB = (138, 190, 174)
CAKE_LIT: RGB = (196, 230, 218)
CAKE_GLINT: RGB = (242, 250, 246)

# Cement raw meal (damp grey-white) and dark sintered brown-grey clinker nodules.
MEAL_BASE: RGB = (194, 192, 182)
MEAL_DARK: RGB = (154, 152, 142)
MEAL_LIT: RGB = (220, 218, 208)
CLINKER_DARK: RGB = (48, 42, 38)
CLINKER_MID: RGB = (78, 68, 60)
CLINKER_LIT: RGB = (110, 96, 84)
CLINKER_PORE: RGB = (30, 26, 24)

# Glass pane lead/wood sash frame (lifted warm oak so Multiply stays woody, not black).
PANE_FRAME_DARK: RGB = (64, 48, 34)
PANE_FRAME_MID: RGB = (104, 78, 54)
PANE_FRAME_LIT: RGB = (138, 106, 74)
PANE_GLASS_CLEAR: RGB = (232, 244, 246)
PANE_GLASS_SHEEN: RGB = (196, 222, 230)

# Cutout glass jar wall, cork/beeswax seal, and amber preserved contents.
JAR_GLASS_RIM: RGB = (128, 168, 160)
JAR_GLASS_MID: RGB = (184, 218, 212)
JAR_GLASS_LIT: RGB = (232, 246, 244)
JAR_GLASS_GLINT: RGB = (248, 254, 252)
JAR_CORK_DARK: RGB = (126, 88, 52)
JAR_CORK_MID: RGB = (168, 124, 78)
JAR_CORK_LIT: RGB = (200, 156, 104)
JAR_WAX_DARK: RGB = (188, 156, 98)
JAR_WAX_LIT: RGB = (228, 202, 146)
JAR_FILL_DARK: RGB = (132, 68, 36)
JAR_FILL_MID: RGB = (176, 102, 48)
JAR_FILL_LIT: RGB = (212, 142, 66)
JAR_FILL_BERRY: RGB = (96, 38, 44)

# Architectural light-grey concrete and square paving slabs.
CONCRETE_BASE: RGB = (178, 176, 170)
CONCRETE_DARK: RGB = (146, 144, 138)
CONCRETE_LIT: RGB = (202, 200, 194)
CONCRETE_SEAM: RGB = (124, 122, 118)
PAVER_BASE: RGB = (186, 184, 178)
PAVER_DARK: RGB = (152, 150, 144)
PAVER_LIT: RGB = (208, 206, 200)
PAVER_JOINT: RGB = (112, 110, 104)

# Inventory icon palette for the glass pane and glass jar sprites.
GLASS_ICON_PALETTE: dict[str, RGB] = {
    "f": PANE_FRAME_DARK,
    "w": PANE_FRAME_MID,
    "W": PANE_FRAME_LIT,
    "g": PANE_GLASS_CLEAR,
    "s": PANE_GLASS_SHEEN,
    "r": JAR_GLASS_RIM,
    "m": JAR_GLASS_MID,
    "l": JAR_GLASS_LIT,
    "h": JAR_GLASS_GLINT,
    "c": JAR_CORK_DARK,
    "C": JAR_CORK_MID,
    "t": JAR_CORK_LIT,
    "x": JAR_WAX_DARK,
    "X": JAR_WAX_LIT,
    "a": JAR_FILL_DARK,
    "A": JAR_FILL_MID,
    "y": JAR_FILL_LIT,
    "b": JAR_FILL_BERRY,
}

# Sixteen-pixel sprites scaled 2x with dark outlines to match existing block icons.
GLASS_ITEM_ICONS: dict[str, Sprite] = {
    # Framed 2x2 paned window matching the placed pane silhouette and crossbars.
    "glass_pane": (
        1,
        1,
        [
            "WWWWWWWWWWWWWW",
            "WssssWgggsgggW",
            "WssggWggggsggW",
            "WsgggWgsgggggW",
            "WggggWgggsgggW",
            "WggggWgggggggW",
            "WWWWWWWWWWWWWW",
            "WggggWssssgggw",
            "WgsggWssgggggw",
            "WggsgWsggggggw",
            "WggggWggggsggw",
            "WggggWgggsgggw",
            "WggggWgggggggw",
            "ffffffffffffff",
        ],
    ),
    # Squat rounded jar with cork stopper, beeswax collar, and organic amber honey-berry fill.
    "glass_jar": (
        2,
        1,
        [
            "   tCCCCc   ",
            "   tCCCcc   ",
            "  XXxxxxXX  ",
            "  rlhhhhmr  ",
            " rhmggggmhr ",
            "rlhggAAgghmr",
            "rmgAAyAAAgmr",
            "rmgAAAAbAgmr",
            "rmgyAAAaAgmr",
            "rmgAbAAAagmr",
            " rmgaaaaamr ",
            "  rmmmrmmr  ",
            "   rrrrrr   ",
        ],
    ),
}


class KilnworksPainter:
    """Paint textures for beehive kilns, glass panes/jars, cement/pavement, carpets, and looms."""

    def bricks_cracked(self, rng: random.Random) -> Grid:
        """Paint soot-blackened failed red brick with a wide fissure and chipped corners."""
        # Start from the exact legacy brick grid so mortar courses line up with intact walls.
        rows = legacy("bricks", random.Random("bricks"))
        soot = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
        for y in range(SIZE):
            for x in range(SIZE):
                cur = color_at(rows, x, y)
                # Keep edge slightly softer while heavily charring the center around the fissure.
                dist_edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                edge_fade = min(1.0, (dist_edge + 2) / 5.0)
                char_mix = (0.34 + 0.24 * edge_fade) + max(0.0, soot[y][x]) * 0.24
                col = blend_rgb(cur, BLOOM_SOOT_DARK, min(0.76, char_mix))
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))

        # Diagonal jagged through-crack splitting the entire face from top to bottom.
        crack_path: list[tuple[int, int]] = []
        cx = 10.0
        for y in range(SIZE):
            cx += 0.38 + rng.uniform(-0.42, 0.48)
            ix = max(3, min(SIZE - 4, round(cx)))
            crack_path.append((ix, y))
            for dx in (-2, -1, 0, 1, 2):
                px = (ix + dx) % SIZE
                if dx in (-1, 0):
                    paint_wrap(rows, px, y, (14, 12, 12))
                elif dx == 1 and y % 2 == 0:
                    paint_wrap(rows, px, y, (30, 22, 20))
                elif dx == -2:
                    # Pale fractured lip catches light against the charred wall.
                    paint_wrap(rows, px, y, shift((156, 108, 92), rng.randint(-8, 8)))
                elif dx == 2:
                    paint_wrap(rows, px, y, shift((118, 72, 58), rng.randint(-8, 8)))

        # Forked secondary cracks branch out to both sides of the wall face.
        for sx, sy, step_x, steps in (
            (crack_path[9][0], 9, 1, 12),
            (crack_path[21][0], 21, -1, 11),
        ):
            bx, by = sx, sy
            for i in range(steps):
                bx = (bx + step_x) % SIZE
                if i % 2 == 0:
                    by = (by + rng.choice((-1, 1))) % SIZE
                paint_wrap(rows, bx, by, (14, 12, 12))
                paint_wrap(rows, bx, (by - 1) % SIZE, (138, 94, 78))

        # Two bold spalled corner notches read immediately as broken masonry from afar.
        chips = (
            (
                (0, 0),
                (1, 0),
                (2, 0),
                (3, 0),
                (4, 0),
                (0, 1),
                (1, 1),
                (2, 1),
                (3, 1),
                (0, 2),
                (1, 2),
                (2, 2),
                (0, 3),
                (1, 3),
            ),
            (
                (27, 27),
                (28, 27),
                (29, 27),
                (30, 27),
                (31, 27),
                (26, 28),
                (27, 28),
                (28, 28),
                (29, 28),
                (30, 28),
                (31, 28),
                (27, 29),
                (28, 29),
                (29, 29),
                (30, 29),
                (31, 29),
                (28, 30),
                (29, 30),
                (30, 30),
                (31, 30),
                (29, 31),
                (30, 31),
                (31, 31),
            ),
        )
        for chip in chips:
            chip_set = set(chip)
            for cx_p, cy_p in chip:
                # Highlight inner rim pixels bordering intact brick to show missing depth.
                is_rim = any(
                    (cx_p + dx, cy_p + dy) not in chip_set
                    for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))
                    if 0 <= cx_p + dx < SIZE and 0 <= cy_p + dy < SIZE
                )
                col = (158, 140, 120) if is_rim else (18, 14, 14)
                paint_pixel(rows, cx_p, cy_p, shift(col, rng.randint(-4, 4)))
        return rows

    def _single_moulded_face(
        self,
        rng: random.Random,
        base: RGB,
        dark: RGB,
        lit: RGB,
        *,
        scorch: RGB | None = None,
        grooves: int = 0,
    ) -> Grid:
        """Paint one bevelled clay brick or tile face with optional kiln blush and nesting grooves."""
        field = periodic_field(rng, ((8, 0.75), (4, 0.5), (2, 0.22)))
        scorch_field = periodic_field(rng, ((16, 0.7), (8, 0.75), (4, 0.35)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = field[y][x]
                col = (
                    blend_rgb(base, lit, min(1.0, val * 0.72))
                    if val > 0.04
                    else blend_rgb(base, dark, min(1.0, -val * 0.72))
                )
                if scorch is not None:
                    blush = max(0.0, (x + y - 34) / 30.0) * 0.42
                    heat = max(0.0, scorch_field[y][x] - 0.18) * 0.65 + blush
                    if heat > 0.22:
                        col = blend_rgb(col, scorch, min(0.68, heat * 0.78))
                else:
                    # Damp sheen streaks suggest freshly moulded wet clay.
                    if (x + y * 2) % 13 == 0 and val > -0.1:
                        col = blend_rgb(col, lit, 0.32)
                if grooves > 0 and (y % grooves == 0):
                    col = blend_rgb(col, dark, 0.52)
                elif grooves > 0 and (y % grooves == 1):
                    col = blend_rgb(col, lit, 0.24)
                if x == 0 or y == 0:
                    col = blend_rgb(col, lit, 0.34)
                elif x == SIZE - 1 or y == SIZE - 1:
                    col = blend_rgb(col, dark, 0.48)
                elif x == 1 or y == 1:
                    col = blend_rgb(col, lit, 0.14)
                elif x == SIZE - 2 or y == SIZE - 2:
                    col = blend_rgb(col, dark, 0.22)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        # Sparse fine grog flecks keep clay matte and grounded.
        for _ in range(14):
            gx, gy = rng.randint(2, SIZE - 3), rng.randint(2, SIZE - 3)
            paint_pixel(rows, gx, gy, shift(dark, -6))
        return rows

    def brick_single_raw(self, rng: random.Random) -> Grid:
        """Paint damp wet clay grey-brown brick for raw brick stacks."""
        return self._single_moulded_face(
            rng, RAW_CLAY_BASE, RAW_CLAY_DARK, RAW_CLAY_LIT
        )

    def brick_single_fired(self, rng: random.Random) -> Grid:
        """Paint kiln-fired red brick matching block/bricks for finished brick stacks."""
        return self._single_moulded_face(
            rng,
            BRICK_RED_BASE,
            BRICK_RED_DARK,
            BRICK_RED_LIT,
            scorch=(106, 48, 36),
        )

    def tile_single_raw(self, rng: random.Random) -> Grid:
        """Paint wet grey-brown clay roof tiles with crisp horizontal nested-tile grooves."""
        return self._single_moulded_face(
            rng, RAW_CLAY_BASE, RAW_CLAY_DARK, RAW_CLAY_LIT, grooves=3
        )

    def tile_single_fired(self, rng: random.Random) -> Grid:
        """Paint unglazed terracotta roof tiles matching plain terracotta with crisp grooves."""
        return self._single_moulded_face(
            rng,
            TILE_FIRED_BASE,
            TILE_FIRED_DARK,
            TILE_FIRED_LIT,
            scorch=(112, 62, 46),
            grooves=3,
        )

    def limestone_heap(self, rng: random.Random) -> Grid:
        """Paint pale warm-grey limestone rubble with bedding seams and chunk shadows."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            strata = -10 if y in (7, 17, 26) else 0
            for x in range(SIZE):
                val = field[y][x]
                col = (
                    blend_rgb(LIMESTONE_BASE, LIMESTONE_LIT, min(1.0, val * 0.7))
                    if val > 0.04
                    else blend_rgb(
                        LIMESTONE_BASE, LIMESTONE_DARK, min(1.0, -val * 0.75)
                    )
                )
                if x == 0 or y == 0:
                    col = blend_rgb(col, LIMESTONE_LIT, 0.30)
                elif x == SIZE - 1 or y == SIZE - 1:
                    col = blend_rgb(col, LIMESTONE_DARK, 0.44)
                paint_pixel(rows, x, y, shift(col, strata + rng.randint(-5, 5)))
        # Sparse fossil/calcite flecks separate chunks clearly.
        for _ in range(18):
            paint_pixel(rows, rng.randrange(SIZE), rng.randrange(SIZE), LIMESTONE_LIT)
        for _ in range(18):
            paint_pixel(rows, rng.randrange(SIZE), rng.randrange(SIZE), LIMESTONE_DARK)
        return rows

    def quicklime_heap(self, rng: random.Random) -> Grid:
        """Paint powdery chalk-white calcined quicklime criss-crossed with dry shrinkage cracks."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.55), (2, 0.3)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = field[y][x]
                col = (
                    blend_rgb(QUICKLIME_BASE, QUICKLIME_LIT, min(1.0, val * 0.85))
                    if val > 0.02
                    else blend_rgb(
                        QUICKLIME_BASE, QUICKLIME_DARK, min(1.0, -val * 0.85)
                    )
                )
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        # Short angular cracking fissures convey porous friable burnt lime.
        for sx, sy, steps, dx_bias in (
            (5, 4, 14, 1),
            (18, 2, 16, -1),
            (9, 18, 13, 1),
            (22, 19, 11, -1),
        ):
            px, py = sx, sy
            for i in range(steps):
                paint_wrap(rows, px, py, QUICKLIME_CRACK)
                paint_wrap(rows, px + 1, py, QUICKLIME_LIT)
                if i % 2 == 0:
                    px += dx_bias
                else:
                    py += 1
        for _ in range(36):
            paint_pixel(
                rows,
                rng.randrange(SIZE),
                rng.randrange(SIZE),
                shift(
                    QUICKLIME_LIT if rng.random() < 0.6 else QUICKLIME_DARK,
                    rng.randint(-4, 4),
                ),
            )
        return rows

    def glass_pan(self, rng: random.Random) -> Grid:
        """Paint low fired terracotta pan walls aligned to the 5-unit tray projection (rows 22..31)."""
        rows = blank_canvas()
        field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
        for y in range(SIZE):
            soot = max(0.0, (y - 26) / 6.0)
            for x in range(SIZE):
                v = 0.5 + 0.45 * field[y][x]
                col = blend_rgb(
                    CLAY_FIRED_DARK, CLAY_FIRED_BASE, max(0.0, min(1.0, v * 1.1))
                )
                if v > 0.72:
                    col = blend_rgb(col, CLAY_FIRED_WARM, 0.45)
                # Rim highlight at y=22 matches the upper lip of a 5-unit-tall tray.
                if y == 22 or y == 0:
                    col = blend_rgb(col, CLAY_FIRED_WARM, 0.55)
                elif y == 23:
                    col = blend_rgb(col, CLAY_FIRED_DARK, 0.35)
                elif y == 31:
                    col = blend_rgb(col, CLAY_FIRED_DARK, 0.48)
                if soot > 0.0:
                    col = blend_rgb(col, CLAY_FIRED_SOOT, soot * 0.52)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def glass_batch_mix(self, rng: random.Random) -> Grid:
        """Paint warm granular sand marbled with streaks and flecks of bright white lime."""
        swirl = periodic_field(rng, ((8, 0.85), (4, 0.6), (2, 0.35)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = swirl[y][x]
                if val > 0.20:
                    col = blend_rgb(
                        BATCH_SAND, BATCH_LIME, min(0.92, (val - 0.14) * 2.2)
                    )
                elif val < -0.18:
                    col = blend_rgb(BATCH_SAND, BATCH_SAND_DARK, min(0.85, -val * 1.3))
                else:
                    col = BATCH_SAND
                paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
        # Crisp white lime speckles keep the sand/lime blend readable from afar.
        for _ in range(42):
            paint_pixel(
                rows,
                rng.randrange(SIZE),
                rng.randrange(SIZE),
                shift(BATCH_LIME, rng.randint(-5, 3)),
            )
        return rows

    def glass_cake(self, rng: random.Random) -> Grid:
        """Paint a glossy sea-green soda-lime glass cake with bubbles and crisp light sheen."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                val = 0.5 + 0.35 * field[y][x]
                col = blend_rgb(CAKE_MID, CAKE_LIT, max(0.0, min(1.0, val * 0.9)))
                if edge <= 1:
                    col = CAKE_EDGE
                elif edge <= 3:
                    col = blend_rgb(CAKE_EDGE, CAKE_MID, 0.52)
                # Bold diagonal glossy sheen bands read unmistakably as smooth cast glass.
                diag = x + y
                if diag in (11, 12, 13, 14, 18, 40, 41):
                    col = blend_rgb(
                        col, CAKE_GLINT, 0.88 if diag in (12, 13, 40) else 0.52
                    )
                elif (x + y * 2) % 13 == 0:
                    col = blend_rgb(col, CAKE_EDGE, 0.18)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        # Small pale trapped air bubbles hint at translucent depth inside the solid slab.
        for bx, by in ((7, 20), (14, 15), (22, 10), (19, 24), (25, 22)):
            paint_pixel(rows, bx, by, CAKE_GLINT)
            paint_pixel(rows, bx + 1, by + 1, CAKE_EDGE)
        return rows

    def cement_meal(self, rng: random.Random) -> Grid:
        """Paint damp cool grey-white clay-lime meal packed in lumpy mounds."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.55), (2, 0.3)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = field[y][x]
                col = (
                    blend_rgb(MEAL_BASE, MEAL_LIT, min(1.0, val * 0.78))
                    if val > 0.04
                    else blend_rgb(MEAL_BASE, MEAL_DARK, min(1.0, -val * 0.85))
                )
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        for _ in range(32):
            gx, gy = rng.randrange(SIZE), rng.randrange(SIZE)
            paint_pixel(rows, gx, gy, MEAL_DARK if rng.random() < 0.5 else MEAL_LIT)
        return rows

    def clinker_heap(self, rng: random.Random) -> Grid:
        """Paint dark grey-brown sintered cement clinker nodules with pitted pores."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.6), (2, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = field[y][x]
                if val > 0.16:
                    col = blend_rgb(
                        CLINKER_MID, CLINKER_LIT, min(1.0, (val - 0.12) * 1.4)
                    )
                elif val < -0.18:
                    col = blend_rgb(CLINKER_MID, CLINKER_DARK, min(1.0, -val * 1.2))
                else:
                    col = CLINKER_MID
                if x == 0 or y == 0:
                    col = blend_rgb(col, CLINKER_LIT, 0.25)
                elif x == SIZE - 1 or y == SIZE - 1:
                    col = blend_rgb(col, CLINKER_DARK, 0.42)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        # Tiny dark vitrified slag pits break up every nodule face.
        for _ in range(38):
            px, py = rng.randrange(SIZE), rng.randrange(SIZE)
            paint_pixel(rows, px, py, CLINKER_PORE)
        for _ in range(12):
            px, py = rng.randrange(SIZE), rng.randrange(SIZE)
            paint_pixel(rows, px, py, shift(CLINKER_LIT, 12))
        return rows

    def kiln_hearth_embers(self, rng: random.Random) -> Grid:
        """Paint a 16-frame glowing red-hot coal bed strip for the lit kiln hearth."""
        lumps = periodic_field(rng, ((4, 0.9), (2, 0.65)))
        drift = periodic_field(rng, ((8, 0.85), (4, 0.45)))
        frames = []
        for frame in range(EMBER_FRAMES):
            phase = math.tau * frame / EMBER_FRAMES
            tile = blank_canvas()
            for y in range(SIZE):
                for x in range(SIZE):
                    wave = 0.5 + 0.5 * math.sin(phase + drift[y][x] * 4.0 + x * 0.26)
                    heat = 0.24 + 0.42 * lumps[y][x] + 0.34 * wave
                    # Richer crimson-orange coal glow sets kiln hearths apart from bright steel bloomeries.
                    if heat > 0.86:
                        col: RGB = (255, 192, 82)
                    elif heat > 0.66:
                        col = (242, 94, 24)
                    elif heat > 0.44:
                        col = (186, 40, 14)
                    elif heat > 0.26:
                        col = (102, 22, 12)
                    else:
                        col = shift(CHAR_DARK, round((lumps[y][x] + 1.0) * 6.0))
                    paint_pixel(tile, x, y, col)
            frames.append(tile)
        return np.concatenate(frames)

    def glass_pane(self, rng: random.Random) -> Grid:
        """Paint a 2x2 paned window face designed for multiply-mode translucency and seamless tiling."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                outer = x in (0, SIZE - 1) or y in (0, SIZE - 1)
                mullion = x in (15, 16) or y in (15, 16)
                if outer or mullion:
                    # One-pixel outer edge pairs across neighbouring panes into a matching 2px bar.
                    if x in (0, 15) or y in (0, 15):
                        col = (
                            PANE_FRAME_LIT
                            if (x == 0 or y == 0 or x == 15 or y == 15)
                            else PANE_FRAME_MID
                        )
                    elif x in (SIZE - 1, 16) or y in (SIZE - 1, 16):
                        col = PANE_FRAME_DARK
                    else:
                        col = PANE_FRAME_MID
                    paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
                    continue
                # Lightly tinted near-white glass stays clear under AlphaMode::Multiply.
                lx, ly = x % 16, y % 16
                if lx + ly in (5, 6, 9, 20):
                    col = PANE_GLASS_SHEEN
                else:
                    col = PANE_GLASS_CLEAR
                paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        # Tiny corner join pins on the central crossbar.
        for rx, ry in ((15, 15), (16, 16)):
            paint_pixel(rows, rx, ry, PANE_FRAME_DARK)
        return rows

    def glass_pane_edge(self, rng: random.Random) -> Grid:
        """Paint dark wooden/lead sash edge grain matching the outer border of glass_pane."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                if x in (0, SIZE - 1) or y in (0, SIZE - 1):
                    col = PANE_FRAME_DARK
                elif (x + y) % 5 == 0:
                    col = PANE_FRAME_LIT
                else:
                    col = PANE_FRAME_MID
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def glass_jar_wall(self, rng: random.Random) -> Grid:
        """Paint a cohesive cutout greenish glass wall aligned to the snug belly box."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Map glass bands to the belly's projected rows (y=14..27) and sides (x=4..27).
                in_x = 4 <= x <= 27
                in_y = 14 <= y <= 27
                if not (in_x and in_y):
                    # Keep outer margin softly framed for top/bottom faces.
                    if x in (4, 27) or y in (4, 27):
                        paint_pixel(rows, x, y, JAR_GLASS_RIM)
                    continue
                edge = min(x - 4, 27 - x, y - 14, 27 - y)
                if edge == 0:
                    paint_pixel(rows, x, y, shift(JAR_GLASS_RIM, rng.randint(-2, 2)))
                elif edge == 1:
                    col = JAR_GLASS_LIT if (x < 16 or y < 18) else JAR_GLASS_MID
                    paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
                elif x in (7, 8) and 16 <= y <= 24:
                    # Curved glass specular reflection streak on the left belly.
                    paint_pixel(
                        rows, x, y, JAR_GLASS_GLINT if x == 7 else JAR_GLASS_LIT
                    )
                elif x == 24 and 17 <= y <= 23 and y % 2 == 0:
                    paint_pixel(rows, x, y, JAR_GLASS_LIT)
                elif (x + y) % 5 == 0 and y >= 24:
                    paint_pixel(rows, x, y, JAR_GLASS_MID)
        return rows

    def glass_jar_rim(self, rng: random.Random) -> Grid:
        """Paint opaque greenish-grey blown glass for the jar foot, shoulder lip, and neck."""
        field = periodic_field(rng, ((8, 0.6), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = 0.5 + 0.36 * field[y][x]
                col = blend_rgb(JAR_GLASS_RIM, JAR_GLASS_LIT, max(0.0, min(1.0, val)))
                if y in (0, SIZE - 1) or x in (0, SIZE - 1):
                    col = JAR_GLASS_RIM
                elif x in (8, 9) or y == 2:
                    col = JAR_GLASS_GLINT
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def glass_jar_lid(self, rng: random.Random) -> Grid:
        """Paint warm cork stopper sides banded below by a golden beeswax seal rim."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Wax seal band sits at projected row 8..10 (block y=11..12) beneath cork (y=12..14).
                if y >= 8:
                    col = JAR_WAX_LIT if (y == 8 or (x + y) % 5 == 0) else JAR_WAX_DARK
                else:
                    pore = (x * 7 + y * 13) % 11 == 0
                    col = (
                        JAR_CORK_DARK
                        if pore
                        else (JAR_CORK_LIT if (x + y) % 4 == 0 else JAR_CORK_MID)
                    )
                if x in (0, SIZE - 1):
                    col = blend_rgb(col, JAR_CORK_DARK, 0.42)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def glass_jar_contents(self, rng: random.Random) -> Grid:
        """Paint preserved amber honey-berry food visible through the cutout jar belly."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.5)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = field[y][x]
                if val > 0.16:
                    col = JAR_FILL_LIT
                elif val < -0.18:
                    col = JAR_FILL_DARK
                else:
                    col = JAR_FILL_MID
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        # Small dark preserved berries/slices suspended in the warm amber fill.
        for bx, by in ((9, 10), (19, 8), (14, 18), (23, 21), (8, 22)):
            for dy in (-1, 0, 1):
                for dx in (-1, 0, 1):
                    if abs(dx) + abs(dy) <= 1:
                        paint_wrap(
                            rows,
                            bx + dx,
                            by + dy,
                            shift(JAR_FILL_BERRY, rng.randint(-6, 6)),
                        )
            paint_wrap(rows, bx - 1, by - 1, shift(JAR_FILL_LIT, 8))
        return rows

    def concrete(self, rng: random.Random) -> Grid:
        """Paint architectural light-grey poured concrete with fine grit and formwork seams."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = field[y][x]
                col = (
                    blend_rgb(CONCRETE_BASE, CONCRETE_LIT, min(1.0, val * 0.55))
                    if val > 0.04
                    else blend_rgb(CONCRETE_BASE, CONCRETE_DARK, min(1.0, -val * 0.6))
                )
                # Subtle horizontal board-formwork lift seams at top and mid-height.
                if y in (0, 16) or x == 0:
                    col = blend_rgb(col, CONCRETE_SEAM, 0.62)
                elif y in (1, 17):
                    col = blend_rgb(col, CONCRETE_LIT, 0.35)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        # Subtle recessed tie-rod form holes on each poured panel.
        for hx, hy in ((7, 8), (24, 8), (7, 24), (24, 24)):
            paint_pixel(rows, hx, hy, blend_rgb(CONCRETE_BASE, CONCRETE_SEAM, 0.65))
            paint_pixel(
                rows, hx + 1, hy + 1, blend_rgb(CONCRETE_BASE, CONCRETE_LIT, 0.45)
            )
        # Fine crushed aggregate speckles.
        for _ in range(38):
            paint_pixel(
                rows,
                rng.randrange(SIZE),
                rng.randrange(SIZE),
                CONCRETE_DARK if rng.random() < 0.55 else CONCRETE_LIT,
            )
        return rows

    def pavement_top(self, rng: random.Random) -> Grid:
        """Paint neat light-grey square paving slabs with crisp joints and fine gravel flecks."""
        field = periodic_field(rng, ((8, 0.65), (4, 0.45)))
        rows = blank_canvas()
        # 2x2 grid of 16x16 square pavers keeps road slabs legible and calm when tiled.
        tile_bias = [[rng.randint(-6, 6) for _ in range(2)] for _ in range(2)]
        for y in range(SIZE):
            ty, ly = divmod(y, 16)
            for x in range(SIZE):
                tx, lx = divmod(x, 16)
                if lx == 0 or ly == 0:
                    col = shift(PAVER_JOINT, rng.randint(-4, 4))
                elif lx == 1 or ly == 1:
                    col = shift(PAVER_LIT, tile_bias[ty][tx] + rng.randint(-3, 3))
                elif lx == 15 or ly == 15:
                    col = shift(PAVER_DARK, tile_bias[ty][tx] + rng.randint(-3, 3))
                else:
                    val = field[y][x]
                    col = blend_rgb(
                        PAVER_BASE, PAVER_LIT if val > 0 else PAVER_DARK, abs(val) * 0.4
                    )
                    col = shift(col, tile_bias[ty][tx] + rng.randint(-3, 3))
                paint_pixel(rows, x, y, col)
        # Scattered fine stone grit keeps the dressed pavers natural.
        for _ in range(30):
            px, py = rng.randrange(SIZE), rng.randrange(SIZE)
            if px % 16 != 0 and py % 16 != 0:
                paint_pixel(
                    rows, px, py, PAVER_DARK if rng.random() < 0.5 else PAVER_LIT
                )
        return rows

    def pavement_side(self, rng: random.Random) -> Grid:
        """Paint a dressed paving-slab cap sitting over a poured concrete sub-base."""
        rows = self.concrete(rng)
        for y in range(9):
            for x in range(SIZE):
                if y == 8 or x in (0, 16):
                    col = PAVER_JOINT
                elif y == 0 or x in (1, 17):
                    col = PAVER_LIT
                elif y == 7:
                    col = PAVER_DARK
                else:
                    col = PAVER_BASE
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def carpet_dyed(self, rng: random.Random, dye_name: str) -> Grid:
        """Paint a seamless dyed wool carpet reusing the wool_carpet basket weave and diamond motif."""
        base = DYES[dye_name]
        # Gently soften extreme dye saturation toward neutral wool warmth so large floors stay calm.
        lum = 0.299 * base[0] + 0.587 * base[1] + 0.114 * base[2]
        mid: RGB = (
            round(base[0] * 0.88 + lum * 0.12),
            round(base[1] * 0.88 + lum * 0.12),
            round(base[2] * 0.88 + lum * 0.12),
        )
        soft_high = blend_rgb(mid, (246, 242, 232), 0.24)
        soft_shade = blend_rgb(mid, (24, 22, 20), 0.20)
        accent = blend_rgb(mid, STRIPE_MID, 0.28)
        field = periodic_field(rng, ((8, 0.6), (4, 0.45), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                over = ((x // 2) % 2 + (y // 2) % 2) % 2 == 0
                if over:
                    col = soft_high if (x % 2 == 0) else mid
                else:
                    col = mid if (y % 2 == 0) else soft_shade
                dx = abs(((x + 8) % 16) - 8)
                dy = abs(((y + 8) % 16) - 8)
                manhattan = dx + dy
                if manhattan == 5:
                    col = blend_rgb(col, soft_shade, 0.35)
                elif manhattan == 0:
                    col = blend_rgb(col, accent, 0.45)
                wave = math.sin(x * math.tau / SIZE) * math.cos(y * math.tau / SIZE)
                shade = round(field[y][x] * 5.0 + wave * 2.5) + rng.randint(-2, 2)
                paint_pixel(rows, x, y, shift(col, shade))
        return rows

    def power_loom_warp_roll(self, rng: random.Random) -> Grid:
        """Paint tightly wound unbleached cream warp threads wrapped around the back beam."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Dense lengthwise wound threads with wooden end-flange caps at left/right edges.
                if x <= 1 or x >= SIZE - 2:
                    col = DARK_OAK_LO if x in (0, SIZE - 1) else DARK_OAK_MID
                elif x % 2 == 0:
                    col = WOOL_HIGH if (y % 5 != 0) else WOOL_MID
                else:
                    col = WOOL_MID if (y % 3 != 0) else WOOL_SHADE
                if y in (0, SIZE - 1):
                    col = blend_rgb(col, WOOL_DARK, 0.32)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def power_loom_cloth_roll(self, rng: random.Random) -> Grid:
        """Paint freshly woven pale linen cloth rolled on the front cloth beam."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                if x <= 1 or x >= SIZE - 2:
                    col = DARK_OAK_LO if x in (0, SIZE - 1) else DARK_OAK_MID
                else:
                    weave = (x + y) % 2 == 0
                    col = (
                        SAIL_HI
                        if (weave and y % 4 != 0)
                        else (SAIL_MID if weave else SAIL_SHADE)
                    )
                    # Subtle selvedge stitch stripe reinforces the light linen cloth silhouette.
                    if y in (6, 25):
                        col = blend_rgb(col, SAIL_STITCH, 0.45)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def power_loom_warp(self, rng: random.Random) -> Grid:
        """Paint crisp cutout taut parallel warp threads stretched from back to front."""
        rows = blank_canvas()
        for x in range(SIZE):
            if x % 2 == 0:
                continue
            col_a, col_b = (
                (SAIL_HI, SAIL_MID) if (x % 4 == 1) else (WOOL_HIGH, WOOL_MID)
            )
            for y in range(SIZE):
                col = col_a if (x + y) % 3 == 0 else col_b
                if y in (0, SIZE - 1):
                    col = blend_rgb(col, WOOL_DARK, 0.28)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def power_loom_reed(self, rng: random.Random) -> Grid:
        """Paint cutout vertical bronze/iron reed dents framing open gaps inside the batten."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Solid top and bottom comb rails holding bright metallic dents.
                if y <= 3 or y >= SIZE - 4:
                    col = IRON_HI if y in (1, 2, SIZE - 3) else IRON_LO
                    paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
                elif x % 3 == 1:
                    col = (212, 184, 118) if (y % 6 < 3) else (158, 124, 68)
                    paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows


class LoomModelBuilder(GearingModelBuilder):
    """Assemble the rotating twin-crank shaft and sliding batten models for power-loom."""

    def loom_crank(self) -> tuple[dict[str, str], list[Card]]:
        """Build Z-axis through shaft with two in-phase crank discs clear of bearings and batten."""
        textures = {
            "axle": "block/power_axle",
            "iron": "block/power_iron",
            "bronze": "block/power_bronze",
            "disk": "block/gearing_crank_disk",
        }
        cards = self._axle_cards(0.0, 16.0)
        # Crank wheels sit right inside the bearings (x=3.2..4.2 and 11.8..12.8 after 90 deg yaw).
        for z0, z1 in ((3.2, 4.3), (11.7, 12.8)):
            for z_pos, sh in ((z0, 0.90), (z1, 0.94)):
                cards.append(
                    self._card(
                        "disk",
                        (5.4, 5.4, z_pos),
                        (10.6, 10.6, z_pos),
                        (9, 9, DISK_PX - 9, DISK_PX - 9),
                        shade=(sh, sh),
                    )
                )
            cards.extend(self._cylinder_band("iron", 2.6, z0, z1, 12, shade=0.91))
        # Twin eccentric bronze pins drive linkage arms cleanly beneath the batten.
        for z0, z1 in ((3.0, 5.0), (11.0, 13.0)):
            cards.extend(
                self._box(
                    "bronze",
                    9.4,
                    7.4,
                    z0,
                    10.6,
                    8.6,
                    z1,
                    uv=(0, 0, 12, 16),
                    faces="nsewud",
                    shade_top=0.98,
                    shade_side=0.93,
                    shade_end=0.91,
                )
            )
        return textures, cards

    def loom_batten(self) -> tuple[dict[str, str], list[Card]]:
        """Build the beater box sitting cleanly above the axle (y=10.2..13.9, Z travel +-3)."""
        textures = {
            "wood": "block/power_oak",
            "dark": "block/power_oak_dark",
            "bronze": "block/power_bronze",
            "reed": "block/power_loom_reed",
            "linen": "block/power_loom_cloth_roll",
        }
        cards: list[Card] = []
        # Hanging cheek arms sit cleanly inside crank discs, dropping just onto the race beam.
        for x0, x1 in ((3.3, 4.3), (11.7, 12.7)):
            cards.extend(
                self._box(
                    "dark",
                    x0,
                    10.1,
                    7.3,
                    x1,
                    13.9,
                    8.7,
                    faces="nsewud",
                    shade_top=0.96,
                    shade_side=0.92,
                    shade_end=0.89,
                )
            )
        # Upper reed cap clamping the top edge of the reed comb.
        cards.extend(
            self._box(
                "wood",
                3.2,
                12.8,
                7.2,
                12.8,
                13.8,
                8.8,
                faces="nsewud",
                shade_top=0.98,
                shade_side=0.93,
                shade_end=0.90,
            )
        )
        # Lower shuttle race riding just above y=10 axle clearance, projecting forward for shuttle.
        cards.extend(
            self._box(
                "wood",
                3.2,
                10.1,
                6.8,
                12.8,
                11.1,
                8.8,
                faces="nsewud",
                shade_top=0.97,
                shade_side=0.92,
                shade_end=0.89,
            )
        )
        # Bronze strap brackets reinforcing both ends of the beater frame.
        for x0, x1 in ((4.1, 4.6), (11.4, 11.9)):
            cards.extend(
                self._box(
                    "bronze",
                    x0,
                    12.7,
                    7.1,
                    x1,
                    13.9,
                    8.9,
                    faces="nsewud",
                    shade_top=0.97,
                    shade_side=0.92,
                )
            )
        # Bright brass/iron cutout reed comb visible straight across the loom window.
        for z_pos, sh in ((7.85, 0.92), (8.0, 0.98), (8.15, 0.92)):
            cards.append(
                self._card(
                    "reed",
                    (4.3, 11.1, z_pos),
                    (11.7, 12.8, z_pos),
                    (0, 0, SIZE, SIZE),
                    shade=(sh, sh),
                )
            )
        # Boat-shaped dark oak shuttle with bright linen pirn resting on the forward race ledge.
        cards.extend(
            self._box(
                "dark",
                5.4,
                11.1,
                6.85,
                9.8,
                11.9,
                7.75,
                faces="nsewud",
                shade_top=0.96,
                shade_side=0.92,
            )
        )
        for x0, x1 in ((4.6, 5.4), (9.8, 10.6)):
            cards.extend(
                self._box(
                    "dark",
                    x0,
                    11.2,
                    7.0,
                    x1,
                    11.75,
                    7.6,
                    faces="nsewud",
                    shade_top=0.95,
                    shade_side=0.90,
                )
            )
        cards.extend(
            self._box(
                "linen",
                6.5,
                11.3,
                6.95,
                8.7,
                11.98,
                7.65,
                faces="nsewud",
                shade_top=0.99,
                shade_side=0.95,
            )
        )
        return textures, cards


def build(out: Output) -> None:
    """Collect kilnworks block textures, glass icons, and power-loom animated card models."""
    painter = KilnworksPainter()
    painters = {
        "bricks_cracked": painter.bricks_cracked,
        "brick_single_raw": painter.brick_single_raw,
        "brick_single_fired": painter.brick_single_fired,
        "tile_single_raw": painter.tile_single_raw,
        "tile_single_fired": painter.tile_single_fired,
        "limestone_heap": painter.limestone_heap,
        "quicklime_heap": painter.quicklime_heap,
        "glass_pan": painter.glass_pan,
        "glass_batch_mix": painter.glass_batch_mix,
        "glass_cake": painter.glass_cake,
        "cement_meal": painter.cement_meal,
        "clinker_heap": painter.clinker_heap,
        "kiln_hearth_embers": painter.kiln_hearth_embers,
        "glass_pane": painter.glass_pane,
        "glass_pane_edge": painter.glass_pane_edge,
        "glass_jar_wall": painter.glass_jar_wall,
        "glass_jar_rim": painter.glass_jar_rim,
        "glass_jar_lid": painter.glass_jar_lid,
        "glass_jar_contents": painter.glass_jar_contents,
        "concrete": painter.concrete,
        "pavement_top": painter.pavement_top,
        "pavement_side": painter.pavement_side,
        "power_loom_warp_roll": painter.power_loom_warp_roll,
        "power_loom_cloth_roll": painter.power_loom_cloth_roll,
        "power_loom_warp": painter.power_loom_warp,
        "power_loom_reed": painter.power_loom_reed,
    }
    for dye in DYES:
        painters[f"carpet_{dye}"] = partial(painter.carpet_dyed, dye_name=dye)

    out.paint(f"{TEXTURES}/block", "kilnworks", painters)
    out.icons(GLASS_ITEM_ICONS, GLASS_ICON_PALETTE)

    builder = LoomModelBuilder()
    crank_tex, crank_cards = builder.loom_crank()
    emit_model(out, "power/loom-crank", crank_tex, crank_cards)
    batten_tex, batten_cards = builder.loom_batten()
    emit_model(out, "power/loom-batten", batten_tex, batten_cards)
