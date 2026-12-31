"""Paint textures, icons, and rotating card models for gearboxes, flywheels, pulleys, and strands."""

from __future__ import annotations

import math
import random
from collections.abc import Callable

import numpy as np
from blocks.power import (
    BRONZE_HI,
    BRONZE_LO,
    BRONZE_MID,
    DARK_OAK_HI,
    DARK_OAK_LO,
    DARK_OAK_MID,
    DISK_PX,
    IRON_HI,
    IRON_LO,
    IRON_MID,
    PIVOT,
    POWER_ICON_PALETTE,
    PowerModelBuilder,
    PowerPainter,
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
from common import PACK, TEXTURES, Card, Output, model_text, trim

# Warm oiled russet saddle leather for drive belts (muted, matching cooperage hides).
BELT_LO: RGB = (78, 36, 22)
BELT_MID: RGB = (122, 58, 34)
BELT_HI: RGB = (154, 78, 48)
BELT_STITCH: RGB = (206, 182, 140)

# Distinct patinated bronze casing colors so bronze gearboxes separate instantly from wood ones.
BRONZE_CASE_LO: RGB = (82, 62, 32)
BRONZE_CASE_MID: RGB = (134, 102, 48)
BRONZE_CASE_HI: RGB = (186, 152, 82)
BRONZE_ARROW_DARK: RGB = (48, 36, 20)

# Forged steel highlight for sharp rip-saw teeth and governor arms.
STEEL_EDGE: RGB = (146, 146, 148)

# Inventory icon palette extends the shared power palette with belt leather and steel edge.
GEARING_ICON_PALETTE: dict[str, RGB] = {
    **POWER_ICON_PALETTE,
    "r": BELT_LO,
    "R": BELT_MID,
    "t": BELT_HI,
    "w": BELT_STITCH,
    "s": STEEL_EDGE,
    "a": BRONZE_CASE_LO,
    "A": BRONZE_CASE_MID,
    "Y": BRONZE_CASE_HI,
}

# Sixteen-pixel sprites scaled 2x with dark outline by canvas.item_icon.
GEARING_BLOCK_ICONS: dict[str, Sprite] = {
    # Open oak gearbox frame with visible hornbeam cog teeth, bronze arrow top, and center lever.
    "gearbox": (
        1,
        1,
        [
            "      yy      ",
            "      oo      ",
            "  llllllllll  ",
            "  lBBBBBBBBl  ",
            "  lo  gg  ol  ",
            "  lD gCCg Dl  ",
            "DDlDgCMMCgDlDD",
            "MMlD CMMB DlMM",
            "DDlDgCMMCgDlDD",
            "  lD gCCg Dl  ",
            "  lD  cc  Dl  ",
            "  oooooooooo  ",
            "  dddddddddd  ",
        ],
    ),
    # Bronze-clad gearbox frame with bright bronze corner brackets and oxidized bronze trim.
    "bronze_gearbox": (
        1,
        1,
        [
            "      YY      ",
            "      AA      ",
            " YYBYYYYYYBYY ",
            " YBaBBBBBBaBY ",
            " BBo  yy  oBB ",
            " BAD yAAy DAB ",
            "MMBDyAMMAyDBMM",
            "DMBD AMMB DBMD",
            "MMBDyAMMAyDBMM",
            " BAD yAAy DAB ",
            " BBD  aa  DBB ",
            " YBBBBBBBBBBY ",
            " YaaaaaaaaaaY ",
        ],
    ),
    # One-way freewheel clutch matching clutch silhouette without lever, topped by bronze arrow.
    "freewheel": (
        1,
        1,
        [
            "      yy      ",
            "     yyyy     ",
            "    yy  yy    ",
            "  llllllllll  ",
            "  lBBBBBBBBl  ",
            "   MM    MM   ",
            "  MBBM  MBBM  ",
            "DMyBBgMMgBByMD",
            "DMyBBgCCgBByMD",
            "DMyBBcMMcBByMD",
            "  MBBM  MBBM  ",
            "   DD    DD   ",
            "  dddddddddd  ",
        ],
    ),
    # Governor storm brake with twin iron flyballs flanking a central linkage above iron band.
    "storm_brake": (
        1,
        1,
        [
            "  jj      jj  ",
            " jIIj    jIIj ",
            "  iiIjjjjIii  ",
            "     jIIj     ",
            "   jjIIIIjj   ",
            "  jMBBMMMMBBMj",
            "DMMByMMMMMMyBM",
            "DMMByMMHHMMyBM",
            "DMMByMMMMMMyBM",
            "  DMBBMMMMBBMD",
            "   DDMMMMMMDD ",
            " llllllllllll ",
            " dddddddddddd ",
        ],
    ),
    # Heavy spoked toothless flywheel with iron outer hoop and embedded iron counterweights.
    "flywheel": (
        1,
        1,
        [
            "    jjjjjj    ",
            "  jjIMMMMIjj  ",
            " jIMMMHHMMMIj ",
            " jIM M  M MIj ",
            "jIMM  MM  MMIj",
            "jIM  BHHB  MIj",
            "jIMMMBHHBMMMIj",
            "jIM  BHHB  MIj",
            "jIMM  MM  MMIj",
            " jIM M  M MIj ",
            " jIMMMDDMMMIj ",
            "  jjIMMMMIjj  ",
            "    jjjjjj    ",
        ],
    ),
    # Flanged wooden pulley drum with bronze center bushing and crisp iron traction studs.
    "pulley": (
        1,
        2,
        [
            "  HH      HH  ",
            " DMMDDDDDDMMD ",
            " DHHMMMMMMHHD ",
            " DMjIMMMMIjMD ",
            "DMMBM    MBMMD",
            "DMMBMMjjMMBMMD",
            "DMMBM    MBMMD",
            " DMjIMMMMIjMD ",
            " DHHMMMMMMHHD ",
            " DMMDDDDDDMMD ",
            "  DD      DD  ",
        ],
    ),
    # Symmetrical upside-down oak shaft hanger with wide ceiling plate and bronze collar below.
    "shaft_hanger": (
        1,
        2,
        [
            "DDDDDDDDDDDDDD",
            "llllllllllllll",
            "loooo    ooool",
            "loooo    ooool",
            " looo    oool ",
            " looo    oool ",
            " llooBBBBooll ",
            "  loB    Bol  ",
            "  loB    Bol  ",
            "  loB    Bol  ",
            "   loBBBBol   ",
            "    dddddd    ",
        ],
    ),
}

# Quadrant sheet geometry for the toothless R=22 flywheel (same 2 px/unit scale as large gear).
FLYWHEEL_QUAD_PX = 64
FLYWHEEL_UNIT_SPAN = 32.0
FLYWHEEL_INNER_R = 16.5
FLYWHEEL_OUTER_R = 22.0


class GearingPainter(PowerPainter):
    """Paint textures for gearboxes, freewheels, flywheels, pulleys, belts, chains, and saws."""

    def _arrow_plate(self, rng: random.Random, *, oxidized: bool = False) -> Grid:
        """Paint a bronze nameplate with corner rivets and a crisp arrow pointing north (row 0)."""
        lo, mid, hi = (
            (BRONZE_CASE_LO, BRONZE_CASE_MID, BRONZE_CASE_HI)
            if oxidized
            else (BRONZE_LO, BRONZE_MID, BRONZE_HI)
        )
        field = periodic_field(rng, ((8, 0.6), (4, 0.35)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                val = 0.5 + 0.3 * field[y][x]
                col = blend_rgb(lo, mid, max(0.0, min(1.0, val * 1.1)))
                if edge <= 1:
                    col = lo
                elif edge == 2:
                    col = hi if (y < 16 or x < 16) else mid
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        # Corner rivets keep the plate anchored to the top rail.
        for rx, ry in ((4, 4), (27, 4), (4, 27), (27, 27)):
            paint_pixel(rows, rx, ry, hi)
            paint_pixel(rows, rx + 1, ry + 1, lo)
        # Carved arrow channel pointing strictly north (toward y=0 / z=0).
        for y in range(6, 26):
            for x in range(SIZE):
                dx = abs(x - 15.5)
                in_head = 6 <= y <= 16 and dx <= (y - 5.2) * 0.9
                in_shaft = 15 <= y <= 25 and dx <= 3.0
                if in_head or in_shaft:
                    rim = (
                        (y == 6)
                        or (y == 25)
                        or (15 <= y <= 25 and dx >= 2.1)
                        or (6 <= y <= 15 and dx >= (y - 5.2) * 0.9 - 1.2)
                        or (y == 16 and dx >= 3.0)
                    )
                    if oxidized:
                        col = hi if rim else BRONZE_ARROW_DARK
                    else:
                        col = BRONZE_ARROW_DARK if not rim else blend_rgb(mid, hi, 0.7)
                    paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        return rows

    def arrow_plate(self, rng: random.Random) -> Grid:
        """Paint the standard aged-bronze north-arrow plate for wood gearboxes and freewheels."""
        return self._arrow_plate(rng, oxidized=False)

    def bronze_corner(self, rng: random.Random) -> Grid:
        """Paint riveted oxidized-bronze corner armor plates for bronze gearboxes."""
        field = periodic_field(rng, ((8, 0.65), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                val = 0.5 + 0.34 * field[y][x]
                col = blend_rgb(
                    BRONZE_CASE_LO,
                    BRONZE_CASE_MID,
                    max(0.0, min(1.0, val * 1.15)),
                )
                if edge == 0:
                    col = BRONZE_CASE_LO
                elif edge in (1, 2):
                    col = BRONZE_CASE_HI if (x + y) < 32 else BRONZE_CASE_MID
                elif (x + y * 2) % 10 == 0:
                    col = blend_rgb(col, BRONZE_CASE_HI, 0.25)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        # Corner rivets give a forged cast-bronze housing look.
        for rx, ry in ((5, 5), (25, 5), (5, 25), (25, 25)):
            paint_pixel(rows, rx, ry, BRONZE_CASE_HI)
            paint_pixel(rows, rx + 1, ry, BRONZE_CASE_MID)
            paint_pixel(rows, rx, ry + 1, BRONZE_CASE_MID)
            paint_pixel(rows, rx + 1, ry + 1, BRONZE_CASE_LO)
        return rows

    def bronze_arrow_plate(self, rng: random.Random) -> Grid:
        """Paint the high-contrast oxidized-bronze north-arrow plate for bronze gearboxes."""
        return self._arrow_plate(rng, oxidized=True)

    def gearbox_disk(self, rng: random.Random) -> Grid:
        """Paint the small dark-oak gear disk (R~3.0) used inside gearboxes."""
        return self._round_disk(
            rng,
            radius_px=6.6,
            lo=DARK_OAK_LO,
            mid=DARK_OAK_MID,
            hi=DARK_OAK_HI,
            ring_color=(BRONZE_MID, 4.2, 5.2),
            spokes=4,
        )

    def ratchet_disk(self, rng: random.Random) -> Grid:
        """Paint the one-way ratchet wheel end face with bronze collar and iron catch ring."""
        return self._round_disk(
            rng,
            radius_px=10.2,
            lo=DARK_OAK_LO,
            mid=DARK_OAK_MID,
            hi=DARK_OAK_HI,
            ring_color=(IRON_MID, 8.2, 9.4),
            spokes=6,
        )

    def crank_disk(self, rng: random.Random) -> Grid:
        """Paint the heavy dark-oak/iron-rimmed crank disc for the reciprocating frame saw."""
        return self._round_disk(
            rng,
            radius_px=7.2,
            lo=IRON_LO,
            mid=DARK_OAK_MID,
            hi=DARK_OAK_HI,
            ring_color=(IRON_MID, 5.5, 6.8),
            spokes=4,
        )

    def pulley_face(self, rng: random.Random) -> Grid:
        """Paint the circular oak end face of the R=6 pulley drum with 8 iron studs."""
        # Eight small forged iron rivets ringed near the rim.
        rows = self._round_disk(
            rng,
            radius_px=12.6,
            lo=DARK_OAK_LO,
            mid=DARK_OAK_MID,
            hi=DARK_OAK_HI,
            ring_color=(BRONZE_MID, 4.5, 5.8),
            spokes=4,
        )
        for i in range(8):
            ang = i * math.tau / 8.0
            rx = 15.5 + math.cos(ang) * 9.6
            ry = 15.5 + math.sin(ang) * 9.6
            paint_pixel(rows, rx, ry, IRON_HI)
            paint_pixel(rows, rx + 0.6, ry + 0.6, IRON_LO)
        return rows

    def pulley_rim(self, rng: random.Random) -> Grid:
        """Paint the oiled oak drum face with a central ring of small iron traction studs."""
        rows = self._timber(
            rng, DARK_OAK_LO, DARK_OAK_MID, DARK_OAK_HI, horizontal=True
        )
        # Darker end flange stripes along the top/bottom edges of the drum band.
        for x in range(SIZE):
            for y in (0, 1, SIZE - 2, SIZE - 1):
                paint_pixel(rows, x, y, shift(DARK_OAK_LO, rng.randint(-3, 3)))
            for y in (2, SIZE - 3):
                paint_pixel(rows, x, y, shift(DARK_OAK_HI, rng.randint(-4, 4)))
        # Evenly spaced iron pegs along the center line for visual grip.
        for rx in range(2, SIZE, 8):
            for dx in (0, 1):
                paint_pixel(rows, rx + dx, 15, IRON_HI if dx == 0 else IRON_MID)
                paint_pixel(rows, rx + dx, 16, IRON_MID if dx == 0 else IRON_LO)
        return rows

    def flywheel_rim_tiles(self) -> dict[str, Grid]:
        """Paint one 64x64 quadrant of the heavy R=22 flywheel rim and slice into 32x32 tiles."""
        quad = blank_canvas(FLYWHEEL_QUAD_PX, FLYWHEEL_QUAD_PX)
        scale = FLYWHEEL_QUAD_PX / FLYWHEEL_UNIT_SPAN
        r_outer = FLYWHEEL_OUTER_R
        r_inner = FLYWHEEL_INNER_R
        r_hoop = 20.6
        r_inner_band = 17.3
        for row in range(FLYWHEEL_QUAD_PX):
            for col_i in range(FLYWHEEL_QUAD_PX):
                dx = (col_i + 0.5) / scale
                dy = (FLYWHEEL_QUAD_PX - 1 - row + 0.5) / scale
                r = math.hypot(dx, dy)
                if r < r_inner or r > r_outer:
                    continue
                ang = math.atan2(dy, dx)
                # Four-fold symmetric grain so 90-degree rotations join seamlessly.
                jitter = self._polar_jitter(int(r * 2.0), int(ang * 96.0), span=3)
                if r >= r_hoop:
                    # Heavy forged outer iron tyre.
                    col = (
                        IRON_HI
                        if r < r_hoop + 0.45
                        else (IRON_LO if r > r_outer - 0.45 else IRON_MID)
                    )
                    # Rivet pins along the iron tyre.
                    phase = (ang / math.tau * 16.0) % 1.0
                    if abs(r - 21.3) < 0.35 and 0.45 < phase < 0.55:
                        col = STEEL_EDGE
                elif r <= r_inner_band:
                    col = IRON_LO if r < r_inner + 0.35 else IRON_MID
                else:
                    # Thick oiled oak felloe ring with subtle wood bands.
                    grain = math.sin(r * 1.25 + math.sin(ang * 4.0) * 0.4)
                    if grain > 0.55:
                        col = DARK_OAK_HI
                    elif grain < -0.55:
                        col = DARK_OAK_LO
                    else:
                        col = DARK_OAK_MID
                    # Lap joint line at every 45 deg.
                    joint = (ang / math.tau * 8.0) % 1.0
                    if joint < 0.035 or joint > 0.965:
                        col = blend_rgb(col, DARK_OAK_LO, 0.72)
                    # Recessed iron counterweight inlay at 22.5 and 67.5 deg in each quadrant.
                    cw_phase = ((ang / math.tau * 8.0) + 0.5) % 1.0
                    if 17.8 <= r <= 20.1 and 0.36 <= cw_phase <= 0.64:
                        border = (
                            r < 18.2 or r > 19.7 or cw_phase < 0.40 or cw_phase > 0.60
                        )
                        col = IRON_LO if border else IRON_MID
                        if 18.6 <= r <= 19.3 and (
                            0.43 <= cw_phase <= 0.47 or 0.53 <= cw_phase <= 0.57
                        ):
                            col = STEEL_EDGE
                paint_pixel(quad, col_i, row, shift(col, jitter))
        slices = {
            "bl": quad[32:64, 0:32],
            "br": quad[32:64, 32:64],
            "tl": quad[0:32, 0:32],
            "tr": quad[0:32, 32:64],
        }
        return {
            name: tile for name, tile in slices.items() if np.any(tile[:, :, 3] > 0)
        }

    def belt_face(self, rng: random.Random) -> Grid:
        """Paint the seamless leather belt strap repeating every 8 px (4 units) along V."""
        rows = blank_canvas()
        # Generate an exact 8-row tile and stack it 4 times so z=0..16 is seamless mod 4.
        tile_h = 8
        base = blank_canvas(SIZE, tile_h)
        for y in range(tile_h):
            for x in range(SIZE):
                edge = min(x, SIZE - 1 - x)
                if edge <= 1:
                    col = BELT_LO
                elif edge in (2, 3):
                    col = blend_rgb(BELT_LO, BELT_MID, 0.55)
                else:
                    # Subtle longitudinal hide grain + light crown down the center.
                    center_boost = 1.0 - abs(x - 15.5) / 14.0
                    col = blend_rgb(BELT_MID, BELT_HI, max(0.0, center_boost * 0.42))
                    if (x + y * 3) % 11 == 0:
                        col = blend_rgb(col, BELT_LO, 0.25)
                # Horizontal pale saddle-stitching seam once per 8-row repeat (rows 3..4).
                if y == 3 and 4 <= x <= SIZE - 5 and ((x - 4) % 4 < 2):
                    col = BELT_STITCH
                elif y == 4 and 4 <= x <= SIZE - 5 and ((x - 4) % 4 < 2):
                    col = blend_rgb(BELT_LO, BELT_STITCH, 0.35)
                paint_pixel(base, x, y, shift(col, rng.randint(-3, 3)))
        for k in range(SIZE // tile_h):
            rows[k * tile_h : (k + 1) * tile_h, :] = base
        return rows

    def belt_edge(self, rng: random.Random) -> Grid:
        """Paint the thin side edge of the leather belt repeating every 8 px (4 units) along U."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                local_x = x % 8
                # Top/bottom leather ply highlight with stitch notches every 8 px.
                if y < 6 or y >= SIZE - 6:
                    col = BELT_LO
                else:
                    col = BELT_MID if local_x not in (3, 4) else BELT_LO
                if local_x == 3 and 8 <= y <= SIZE - 9:
                    col = blend_rgb(BELT_STITCH, BELT_MID, 0.45)
                paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        return rows

    def chain_ring(self, rng: random.Random) -> Grid:
        """Paint an iron chain band repeating every 8 px (4 units) along V for wrapped rings."""
        rows = blank_canvas()
        tile_h = 8
        base = blank_canvas(SIZE, tile_h)
        for y in range(tile_h):
            for x in range(SIZE):
                # Alternating broad flat link (rows 0..3) and narrow central link (rows 4..7).
                col = IRON_LO
                if y in (0, 1, 2, 3):
                    # Broad link perimeter with recessed dark slot inside.
                    in_outer = 2 <= x <= 29
                    in_hole = 9 <= x <= 22 and y in (1, 2)
                    if in_outer and not in_hole:
                        col = IRON_HI if y == 0 or x in (3, 28) else IRON_MID
                    elif in_hole:
                        col = (28, 26, 28)
                else:
                    # Central upright link spine seen edge-on.
                    if 11 <= x <= 20:
                        col = (
                            IRON_HI
                            if x in (13, 14)
                            else (IRON_MID if x in (12, 15, 16, 17, 18) else IRON_LO)
                        )
                    elif x in (10, 21):
                        col = (28, 26, 28)
                    else:
                        continue
                paint_pixel(base, x, y, shift(col, rng.randint(-3, 3)))
        for k in range(SIZE // tile_h):
            rows[k * tile_h : (k + 1) * tile_h, :] = base
        return rows

    def saw_blade_vertical(self, rng: random.Random) -> Grid:
        """Paint a straight vertical frame-saw iron blade with cutout teeth pointing south (col 0)."""
        rows = blank_canvas()
        # Remember flat-X card mapping in card.rs: left (col 0) is z1 (south), right (col 31) is z0 (north).
        tooth_period = 8
        for y in range(SIZE):
            phase = y % tooth_period
            # Sharp downward-raked rip teeth jutting toward south (col 0).
            if phase < 2:
                left_edge = 0
            elif phase < 4:
                left_edge = 3
            elif phase < 6:
                left_edge = 6
            else:
                left_edge = 9
            for x in range(left_edge, SIZE):
                if x <= left_edge + 2:
                    col = STEEL_EDGE if phase < 3 else IRON_HI
                elif x >= SIZE - 4:
                    col = IRON_LO if x == SIZE - 1 else IRON_MID
                else:
                    col = IRON_MID if (x + y // 4) % 5 else IRON_HI
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows


class GearingModelBuilder(PowerModelBuilder):
    """Assemble rotating and reciprocating card models for slice 4 gearing blocks."""

    def gearbox_half(self, metal: bool = False) -> tuple[dict[str, str], list[Card]]:
        """Build only the north half (z=0..7.5) shaft, small gear (R~4), and bronze collar.

        The gear is made of bronze instead of wood in a bronze gearbox.
        """
        textures = {
            "axle": "block/power_axle",
            "wood": "block/power_bronze" if metal else "block/power_oak_dark",
            "cog": "block/power_bronze" if metal else "block/power_cog",
            "bronze": "block/power_iron" if metal else "block/power_bronze",
            "disk": "block/gearing_gearbox_disk",
        }
        cards: list[Card] = []
        # Short open-ended north axle strictly within z=0..7.5.
        cards.extend(self._axle_cards(0.0, 7.5))
        # Bronze retaining hoop collar at z=1.2..2.6.
        cards.extend(
            self._box(
                "bronze",
                5.4,
                5.4,
                1.2,
                10.6,
                10.6,
                2.6,
                faces="nsewud",
                shade_top=0.97,
                shade_end=0.92,
            )
        )
        # Small gear drum at z=3.2..6.2 with root radius ~3.1 and 8 hornbeam teeth to R~4.2.
        for z_pos, sh in ((3.2, 0.90), (6.2, 0.94)):
            cards.append(
                self._card(
                    "disk",
                    (0.0, 0.0, z_pos),
                    (16.0, 16.0, z_pos),
                    (0, 0, DISK_PX, DISK_PX),
                    shade=(sh, sh),
                )
            )
        cards.extend(self._cylinder_band("wood", 3.1, 3.2, 6.2, 12, shade=0.89))
        for i in range(8):
            ang = i * 45.0
            cards.extend(
                self._box(
                    "cog",
                    10.9,
                    7.45,
                    3.35,
                    12.2,
                    8.55,
                    6.05,
                    uv=(0, 0, 10, 12),
                    faces="nseud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.98,
                    shade_side=0.94,
                    shade_end=0.91,
                )
            )
        return textures, cards

    def _ratchet_hub(self, z0: float, z1: float, *, with_pawl: bool) -> list[Card]:
        """Build a ratchet disk with asymmetric saw teeth and an optional engaging iron pawl."""
        cards: list[Card] = [
            self._card(
                "disk",
                (0.0, 0.0, z0),
                (16.0, 16.0, z0),
                (0, 0, DISK_PX, DISK_PX),
                shade=(0.90, 0.90),
            ),
            self._card(
                "disk",
                (0.0, 0.0, z1),
                (16.0, 16.0, z1),
                (0, 0, DISK_PX, DISK_PX),
                shade=(0.94, 0.94),
            ),
        ]
        cards.extend(self._cylinder_band("wood", 4.6, z0, z1, 12, shade=0.88))
        # Eight asymmetric ratchet lugs hugging the rim.
        for i in range(8):
            ang = i * 45.0
            cards.extend(
                self._box(
                    "cog",
                    12.3,
                    7.45,
                    z0 + 0.2,
                    13.4,
                    8.55,
                    z1 - 0.2,
                    uv=(0, 0, 10, 10),
                    faces="nseud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.97,
                    shade_side=0.92,
                )
            )
        if with_pawl:
            # Forged-iron pawl bracket sitting against the ratchet rim on the positive X side.
            cards.extend(
                self._box(
                    "iron",
                    12.6,
                    9.0,
                    z0 + 0.35,
                    14.2,
                    11.2,
                    z1 - 0.35,
                    uv=(0, 0, 12, 12),
                    faces="nsewud",
                    shade_top=0.96,
                    shade_side=0.90,
                )
            )
        return cards

    def freewheel(self) -> tuple[dict[str, str], list[Card]]:
        """Build the engaged one-way clutch with through axle, twin ratchet hubs, and pawls."""
        textures = {
            "axle": "block/power_axle",
            "wood": "block/power_oak_dark",
            "cog": "block/power_cog",
            "bronze": "block/power_bronze",
            "iron": "block/power_iron",
            "disk": "block/gearing_ratchet_disk",
        }
        cards = self._axle_cards(0.0, 16.0)
        cards.extend(self._cylinder_band("bronze", 5.2, 4.0, 4.8, 12, shade=0.93))
        cards.extend(self._cylinder_band("bronze", 5.2, 11.2, 12.0, 12, shade=0.93))
        cards.extend(self._ratchet_hub(4.8, 7.6, with_pawl=True))
        cards.extend(self._ratchet_hub(8.4, 11.2, with_pawl=True))
        return textures, cards

    def freewheel_half(self) -> tuple[dict[str, str], list[Card]]:
        """Build only the rotating north half (z=0..7.5) of the disengaged freewheel."""
        textures = {
            "axle": "block/power_axle",
            "wood": "block/power_oak_dark",
            "cog": "block/power_cog",
            "bronze": "block/power_bronze",
            "iron": "block/power_iron",
            "disk": "block/gearing_ratchet_disk",
        }
        cards = self._axle_cards(0.0, 7.5)
        cards.extend(self._cylinder_band("bronze", 5.2, 3.6, 4.4, 12, shade=0.93))
        cards.extend(self._ratchet_hub(4.4, 7.2, with_pawl=True))
        return textures, cards

    def storm_brake(self) -> tuple[dict[str, str], list[Card]]:
        """Build the brake drum with twin splayed iron flyballs kept inside radius 7."""
        textures, cards = self.brake()
        # Mount the centrifugal flyball arms at z=12.2..13.8 so they spin clear of the posts.
        cards.extend(self._cylinder_band("iron", 3.1, 12.1, 13.5, 8, shade=0.93))
        for ang in (0.0, 180.0):
            # Angled iron arm extending from collar out to the heavy ball center at r=5.45.
            cards.extend(
                self._box(
                    "iron",
                    10.6,
                    7.55,
                    12.45,
                    13.0,
                    8.45,
                    13.25,
                    uv=(0, 0, 12, 8),
                    faces="nsewud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.96,
                    shade_side=0.90,
                )
            )
            # Rounded forged-iron governor weight (crossed chamfered body, max radius 6.7 <= 7.0).
            cards.extend(
                self._box(
                    "iron",
                    12.6,
                    7.1,
                    12.0,
                    14.5,
                    8.9,
                    13.8,
                    uv=(0, 0, 16, 16),
                    faces="nsewud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.98,
                    shade_side=0.91,
                    shade_end=0.88,
                )
            )
            cards.extend(
                self._box(
                    "iron",
                    12.9,
                    6.85,
                    12.3,
                    14.2,
                    9.15,
                    13.5,
                    uv=(0, 0, 12, 12),
                    faces="nsewud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.99,
                    shade_side=0.92,
                )
            )
            cards.extend(
                self._box(
                    "iron",
                    12.4,
                    7.35,
                    12.3,
                    14.7,
                    8.65,
                    13.5,
                    uv=(0, 0, 12, 12),
                    faces="nsewud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.98,
                    shade_side=0.92,
                )
            )
        return textures, cards

    def flywheel(self, rim_keys: tuple[str, ...]) -> tuple[dict[str, str], list[Card]]:
        """Build the toothless heavy R=22 flywheel (z=5..11) with 6 spokes and 8 iron weights."""
        textures = {
            "axle": "block/power_axle",
            "wood": "block/power_oak_dark",
            "iron": "block/power_iron",
        }
        for key in rim_keys:
            textures[f"rim_{key}"] = f"block/gearing_flywheel_rim_{key}"
        cards: list[Card] = []
        cards.extend(self._axle_cards(0.0, 16.0))
        # Heavy square hub collar banded in matte forged iron.
        cards.extend(
            self._box(
                "wood",
                3.5,
                3.5,
                4.6,
                12.5,
                12.5,
                11.4,
                faces="nsewud",
                shade_top=0.95,
                shade_end=0.89,
            )
        )
        for z0, z1 in ((4.9, 6.0), (10.0, 11.1)):
            cards.extend(
                self._box(
                    "iron", 3.3, 3.3, z0, 12.7, 12.7, z1, faces="ewud", shade_top=0.96
                )
            )
        # Six thick radial spokes spanning from hub out into the inner felloe ring.
        for i in range(6):
            ang = i * 60.0
            cards.extend(
                self._box(
                    "wood",
                    11.8,
                    6.4,
                    6.2,
                    25.2,
                    9.6,
                    9.8,
                    uv=(0, 0, 32, 12),
                    faces="nsud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.96,
                    shade_end=0.90,
                )
            )
        # Heavy double-sided felloe rim faces tiled across the four 90-degree quadrants.
        tile_bounds = {
            "bl": (8.0, 8.0, 24.0, 24.0),
            "br": (24.0, 8.0, 40.0, 24.0),
            "tl": (8.0, 24.0, 24.0, 40.0),
            "tr": (24.0, 24.0, 40.0, 40.0),
        }
        for z_pos in (5.0, 11.0):
            for roll in (0.0, 90.0, 180.0, 270.0):
                for key in rim_keys:
                    x0, y0, x1, y1 = tile_bounds[key]
                    cards.append(
                        self._card(
                            f"rim_{key}",
                            (x0, y0, z_pos),
                            (x1, y1, z_pos),
                            (0, 0, SIZE, SIZE),
                            pivot=PIVOT,
                            rotate=(0.0, 0.0, roll),
                            shade=(0.94, 0.94),
                        )
                    )
        # Outer forged-iron hoop (R=22.0) and dark inner felloe band (R=16.5).
        cards.extend(
            self._cylinder_band("iron", FLYWHEEL_OUTER_R, 5.0, 11.0, 36, shade=0.91)
        )
        cards.extend(
            self._cylinder_band("iron", FLYWHEEL_INNER_R, 5.0, 11.0, 24, shade=0.85)
        )
        # Eight proud bolted forged-iron counterweight slugs inset into both faces of the rim.
        for i in range(8):
            ang = 22.5 + i * 45.0
            cards.extend(
                self._box(
                    "iron",
                    25.6,
                    6.8,
                    4.7,
                    28.2,
                    9.2,
                    11.3,
                    uv=(0, 0, 12, 12),
                    faces="nsewud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.97,
                    shade_side=0.92,
                    shade_end=0.91,
                )
            )
        return textures, cards

    def pulley(self) -> tuple[dict[str, str], list[Card]]:
        """Build the R=6 oak drum pulley (z=4.5..11.5) with end flanges and iron studs."""
        textures = {
            "axle": "block/power_axle",
            "wood": "block/power_oak_dark",
            "bronze": "block/power_bronze",
            "iron": "block/power_iron",
            "face": "block/gearing_pulley_face",
            "rim": "block/gearing_pulley_rim",
        }
        cards = self._axle_cards(0.0, 16.0)
        # Bronze retaining collars flanking the drum along the shaft.
        cards.extend(
            self._box(
                "bronze", 5.5, 5.5, 3.8, 10.5, 10.5, 4.5, faces="ewud", shade_top=0.96
            )
        )
        cards.extend(
            self._box(
                "bronze", 5.5, 5.5, 11.5, 10.5, 10.5, 12.2, faces="ewud", shade_top=0.96
            )
        )
        # Circular oak end faces at z=4.5 and z=11.5.
        for z_pos, sh in ((4.5, 0.91), (11.5, 0.94)):
            cards.append(
                self._card(
                    "face",
                    (0.0, 0.0, z_pos),
                    (16.0, 16.0, z_pos),
                    (0, 0, DISK_PX, DISK_PX),
                    shade=(sh, sh),
                )
            )
        # Main R=6.0 studded drum surface and slight R=6.35 end flanges.
        cards.extend(
            self._cylinder_band(
                "rim", 6.0, 4.5, 11.5, 16, uv_band=(0, 0, 32, 32), shade=0.92
            )
        )
        for z0, z1 in ((4.45, 5.15), (10.85, 11.55)):
            cards.extend(self._cylinder_band("wood", 6.22, z0, z1, 16, shade=0.88))
        # Eight small proud iron studs ringing the middle of the drum for clear silhouette.
        for i in range(8):
            ang = i * 45.0
            cards.extend(
                self._box(
                    "iron",
                    13.9,
                    7.65,
                    7.65,
                    14.25,
                    8.35,
                    8.35,
                    uv=(0, 0, 8, 8),
                    faces="nseud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.98,
                    shade_side=0.93,
                )
            )
        return textures, cards

    def strand_belt(self) -> tuple[dict[str, str], list[Card]]:
        """Build a 1-block leather belt strand (x=6..10, y=7.7..8.3, z=0..16), repeating every 4."""
        textures = {
            "face": "block/gearing_belt",
            "edge": "block/gearing_belt_edge",
        }
        cards = [
            # Top and bottom faces carry the stitched leather grain along Z (V axis).
            self._card(
                "face",
                (6.0, 8.3, 0.0),
                (10.0, 8.3, 16.0),
                (0, 0, SIZE, SIZE),
                shade=(0.98, 0.98),
            ),
            self._card(
                "face",
                (6.0, 7.7, 0.0),
                (10.0, 7.7, 16.0),
                (0, 0, SIZE, SIZE),
                shade=(0.86, 0.86),
            ),
            # Left and right thin edges keep the belt visible from side views.
            self._card(
                "edge",
                (6.0, 7.7, 0.0),
                (6.0, 8.3, 16.0),
                (0, 0, SIZE, SIZE),
                shade=(0.91, 0.91),
            ),
            self._card(
                "edge",
                (10.0, 7.7, 0.0),
                (10.0, 8.3, 16.0),
                (0, 0, SIZE, SIZE),
                shade=(0.91, 0.91),
            ),
        ]
        return textures, cards

    def strand_chain(self) -> tuple[dict[str, str], list[Card]]:
        """Build a 1-block interlocking iron chain (x=6..10, y=7.2..8.8, z=0..16), period 4."""
        textures = {"iron": "block/power_iron"}
        cards: list[Card] = []
        # Four exact 4-unit repeats: each holds one wide flat link and one tall upright link.
        for k in range(4):
            z0 = k * 4.0
            # Flat wide link (x=6..10, y=7.65..8.35, z=0.02..2.45) with hollow center slot.
            cards.extend(
                self._box(
                    "iron",
                    6.0,
                    7.65,
                    z0 + 0.02,
                    6.8,
                    8.35,
                    z0 + 2.45,
                    uv=(0, 0, 12, 16),
                    faces="nsewud",
                    shade_top=0.98,
                    shade_side=0.91,
                )
            )
            cards.extend(
                self._box(
                    "iron",
                    9.2,
                    7.65,
                    z0 + 0.02,
                    10.0,
                    8.35,
                    z0 + 2.45,
                    uv=(0, 0, 12, 16),
                    faces="nsewud",
                    shade_top=0.98,
                    shade_side=0.91,
                )
            )
            cards.extend(
                self._box(
                    "iron",
                    6.8,
                    7.65,
                    z0 + 0.02,
                    9.2,
                    8.35,
                    z0 + 0.58,
                    uv=(0, 0, 16, 8),
                    faces="nsud",
                    shade_top=0.97,
                    shade_end=0.90,
                )
            )
            cards.extend(
                self._box(
                    "iron",
                    6.8,
                    7.65,
                    z0 + 1.92,
                    9.2,
                    8.35,
                    z0 + 2.45,
                    uv=(0, 0, 16, 8),
                    faces="nsud",
                    shade_top=0.97,
                    shade_end=0.90,
                )
            )
            # Upright tall link (x=7.55..8.45, y=7.2..8.8, z=1.35..3.98) threading through slot.
            cards.extend(
                self._box(
                    "iron",
                    7.55,
                    8.4,
                    z0 + 1.35,
                    8.45,
                    8.8,
                    z0 + 3.98,
                    uv=(0, 0, 10, 16),
                    faces="nsewud",
                    shade_top=0.99,
                    shade_side=0.93,
                )
            )
            cards.extend(
                self._box(
                    "iron",
                    7.55,
                    7.2,
                    z0 + 1.35,
                    8.45,
                    7.6,
                    z0 + 3.98,
                    uv=(0, 0, 10, 16),
                    faces="nsewud",
                    shade_top=0.90,
                    shade_side=0.87,
                )
            )
            cards.extend(
                self._box(
                    "iron",
                    7.55,
                    7.6,
                    z0 + 1.35,
                    8.45,
                    8.4,
                    z0 + 1.85,
                    uv=(0, 0, 10, 10),
                    faces="nsew",
                    shade_side=0.92,
                    shade_end=0.90,
                )
            )
            cards.extend(
                self._box(
                    "iron",
                    7.55,
                    7.6,
                    z0 + 3.45,
                    8.45,
                    8.4,
                    z0 + 3.98,
                    uv=(0, 0, 10, 10),
                    faces="nsew",
                    shade_side=0.92,
                    shade_end=0.90,
                )
            )
        return textures, cards

    def _ring_band(
        self,
        face_tex: str,
        edge_tex: str | None,
        radius: float,
        thickness: float,
        segments: int,
    ) -> list[Card]:
        """Wrap a closed belt/chain band around (8, 8) spanning z=6..10 with period 4 along V."""
        r_out = radius + thickness * 0.5
        r_in = radius - thickness * 0.5
        hw_out = r_out * math.tan(math.pi / segments)
        hw_in = r_in * math.tan(math.pi / segments)
        cards: list[Card] = []
        for i in range(segments):
            ang = i * 360.0 / segments
            # Two adjacent segments cover ~3.96 units (~4), so alternate V halves of one repeat.
            v0, v1 = (0, 4) if i % 2 == 0 else (4, 8)
            cards.append(
                self._card(
                    face_tex,
                    (8.0 + r_out, 8.0 - hw_out, 6.0),
                    (8.0 + r_out, 8.0 + hw_out, 10.0),
                    (0, v0, SIZE, v1),
                    pivot=PIVOT,
                    rotate=(0.0, 0.0, ang),
                    shade=(0.94, 0.94),
                )
            )
            cards.append(
                self._card(
                    face_tex,
                    (8.0 + r_in, 8.0 - hw_in, 6.0),
                    (8.0 + r_in, 8.0 + hw_in, 10.0),
                    (0, v0, SIZE, v1),
                    pivot=PIVOT,
                    rotate=(0.0, 0.0, ang),
                    shade=(0.86, 0.86),
                )
            )
            if edge_tex is not None:
                for z_pos, sh in ((6.0, 0.91), (10.0, 0.91)):
                    cards.append(
                        self._card(
                            edge_tex,
                            (8.0 + r_in, 8.0 - hw_out, z_pos),
                            (8.0 + r_out, 8.0 + hw_out, z_pos),
                            (v0, 0, v1, SIZE),
                            pivot=PIVOT,
                            rotate=(0.0, 0.0, ang),
                            shade=(sh, sh),
                        )
                    )
        return cards

    def ring_belt(self) -> tuple[dict[str, str], list[Card]]:
        """Build the wrapped R=6.3 leather belt loop spanning z=6..10."""
        textures = {
            "face": "block/gearing_belt",
            "edge": "block/gearing_belt_edge",
        }
        return textures, self._ring_band("face", "edge", 6.3, 0.35, 20)

    def ring_chain(self) -> tuple[dict[str, str], list[Card]]:
        """Build the wrapped R=6.3 iron chain loop spanning z=6..10 with proud link knuckles."""
        textures = {
            "face": "block/gearing_chain_ring",
            "iron": "block/power_iron",
        }
        cards = self._ring_band("face", None, 6.3, 0.3, 20)
        # Ten chunky outer link knuckles reinforce the metallic silhouette around the pulley.
        for i in range(10):
            ang = i * 36.0
            cards.extend(
                self._box(
                    "iron",
                    14.05,
                    7.4,
                    7.35,
                    14.85,
                    8.6,
                    8.65,
                    uv=(0, 0, 12, 12),
                    faces="nseud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.97,
                    shade_side=0.91,
                )
            )
        return textures, cards

    def saw_crank(self) -> tuple[dict[str, str], list[Card]]:
        """Build the through shaft, centered R=3.5 crank disk, and eccentric bronze pin."""
        textures = {
            "axle": "block/power_axle",
            "iron": "block/power_iron",
            "bronze": "block/power_bronze",
            "disk": "block/gearing_crank_disk",
        }
        cards = self._axle_cards(0.0, 16.0)
        # Crank disk centered at z=6.6..9.4 with radius ~3.5.
        for z_pos, sh in ((6.6, 0.90), (9.4, 0.94)):
            cards.append(
                self._card(
                    "disk",
                    (0.0, 0.0, z_pos),
                    (16.0, 16.0, z_pos),
                    (0, 0, DISK_PX, DISK_PX),
                    shade=(sh, sh),
                )
            )
        cards.extend(self._cylinder_band("iron", 3.5, 6.6, 9.4, 12, shade=0.91))
        # Eccentric bronze pin driving the frame saw vertically.
        cards.extend(
            self._box(
                "bronze",
                9.5,
                7.25,
                5.2,
                11.0,
                8.75,
                10.8,
                uv=(0, 0, 12, 16),
                faces="nsewud",
                shade_top=0.98,
                shade_side=0.93,
                shade_end=0.91,
            )
        )
        return textures, cards

    def saw_frame(self) -> tuple[dict[str, str], list[Card]]:
        """Build the thin reciprocating saw sash (x=7..9, z=3.5..12.5, y=1..15, teeth south)."""
        textures = {
            "wood": "block/power_oak",
            "dark": "block/power_oak_dark",
            "bronze": "block/power_bronze",
            "blade": "block/gearing_saw_blade",
        }
        cards: list[Card] = []
        # Top and bottom sash tension rails.
        cards.extend(
            self._box(
                "wood",
                7.0,
                13.2,
                3.5,
                9.0,
                15.0,
                12.5,
                faces="nsewud",
                shade_top=0.98,
                shade_side=0.93,
                shade_end=0.90,
            )
        )
        cards.extend(
            self._box(
                "wood",
                7.0,
                1.0,
                3.5,
                9.0,
                2.8,
                12.5,
                faces="nsewud",
                shade_top=0.95,
                shade_side=0.91,
                shade_end=0.88,
            )
        )
        # Front (north) and rear (south) vertical stiles linking the rails.
        cards.extend(
            self._box(
                "dark",
                7.2,
                2.8,
                3.5,
                8.8,
                13.2,
                5.0,
                faces="nsew",
                shade_side=0.92,
                shade_end=0.89,
            )
        )
        cards.extend(
            self._box(
                "dark",
                7.2,
                2.8,
                11.0,
                8.8,
                13.2,
                12.5,
                faces="nsew",
                shade_side=0.92,
                shade_end=0.89,
            )
        )
        # Bronze tension wedges clamping top and bottom blade ends.
        cards.extend(
            self._box(
                "bronze",
                7.1,
                12.7,
                6.8,
                8.9,
                13.3,
                9.2,
                faces="nsewud",
                shade_top=0.97,
                shade_side=0.92,
            )
        )
        cards.extend(
            self._box(
                "bronze",
                7.1,
                2.7,
                6.8,
                8.9,
                3.3,
                9.2,
                faces="nsewud",
                shade_top=0.97,
                shade_side=0.92,
            )
        )
        # Tensioned vertical iron rip-saw blade with south-facing teeth (left edge of flat-X card).
        for x_pos, sh in ((7.85, 0.92), (8.0, 0.98), (8.15, 0.92)):
            cards.append(
                self._card(
                    "blade",
                    (x_pos, 2.7, 6.5),
                    (x_pos, 13.3, 9.5),
                    (0, 0, SIZE, SIZE),
                    shade=(sh, sh),
                )
            )
        return textures, cards

    def emit(
        self,
        out: Output,
        name: str,
        textures: dict[str, str],
        cards: list[Card],
    ) -> None:
        """Emit a model, trimming every card whose texture sheet was built in this run."""
        if all(f"{TEXTURES}/{tex}.png" in out.files for tex in textures.values()):
            out.model(name, textures, cards)
            return
        # Single-module runs borrow opaque power_* sheets from disk; still trim local cutouts.
        local_sheets = {
            key: out.sheet(tex)
            for key, tex in textures.items()
            if f"{TEXTURES}/{tex}.png" in out.files
        }
        trimmed = [
            trim(card, local_sheets[card["texture"]])
            if card["texture"] in local_sheets
            else card
            for card in cards
        ]
        out.add(f"{PACK}/models/{name}.json", model_text(textures, trimmed).encode())


def build(out: Output) -> None:
    """Collect gearing textures, icons, and all twelve animated/sliding card models."""
    painter = GearingPainter()
    flywheel_tiles = painter.flywheel_rim_tiles()
    out.paint(
        f"{TEXTURES}/block",
        "gearing",
        {
            "gearing_arrow_plate": painter.arrow_plate,
            "gearing_bronze_corner": painter.bronze_corner,
            "gearing_bronze_arrow_plate": painter.bronze_arrow_plate,
            "gearing_gearbox_disk": painter.gearbox_disk,
            "gearing_ratchet_disk": painter.ratchet_disk,
            "gearing_crank_disk": painter.crank_disk,
            "gearing_pulley_face": painter.pulley_face,
            "gearing_pulley_rim": painter.pulley_rim,
            "gearing_belt": painter.belt_face,
            "gearing_belt_edge": painter.belt_edge,
            "gearing_chain_ring": painter.chain_ring,
            "gearing_saw_blade": painter.saw_blade_vertical,
        },
    )
    for key, tile in flywheel_tiles.items():
        out.picture(f"block/gearing_flywheel_rim_{key}", tile)
    out.icons(GEARING_BLOCK_ICONS, GEARING_ICON_PALETTE)
    builder = GearingModelBuilder()
    rim_keys = tuple(flywheel_tiles)
    models: dict[str, Callable[[], tuple[dict[str, str], list[Card]]]] = {
        "power/gearbox-half": builder.gearbox_half,
        "power/bronze-gearbox-half": lambda: builder.gearbox_half(metal=True),
        "power/freewheel": builder.freewheel,
        "power/freewheel-half": builder.freewheel_half,
        "power/storm-brake": builder.storm_brake,
        "power/flywheel": lambda: builder.flywheel(rim_keys),
        "power/pulley": builder.pulley,
        "power/strand-belt": builder.strand_belt,
        "power/strand-chain": builder.strand_chain,
        "power/ring-belt": builder.ring_belt,
        "power/ring-chain": builder.ring_chain,
        "power/saw-crank": builder.saw_crank,
        "power/saw-frame": builder.saw_frame,
    }
    for name, make in models.items():
        textures, cards = make()
        builder.emit(out, name, textures, cards)
