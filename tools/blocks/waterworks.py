"""Paint textures, icons, and animated card models for waterworks, iron drives, wear, and machines."""

from __future__ import annotations

import math
import random
from collections.abc import Callable

import numpy as np
from blocks.gearing import (
    BELT_STITCH,
    GearingModelBuilder,
    GearingPainter,
)
from blocks.power import (
    BEVEL_TEETH,
    BRONZE_HI,
    BRONZE_LO,
    BRONZE_MID,
    COG_HI,
    COG_LO,
    COG_MID,
    DARK_OAK_HI,
    DARK_OAK_LO,
    DARK_OAK_MID,
    DISK_PX,
    LARGE_RIM_QUAD_PX,
    LARGE_RIM_UNIT_SPAN,
    LARGE_ROOT_R,
    LARGE_TEETH,
    LARGE_TIP_R,
    LARGE_TOOTH_HALF_W,
    PINION_ROOT_R,
    PINION_TEETH,
    PINION_TIP_R,
    PINION_TOOTH_HALF_W,
    PIVOT,
    SAIL_HI,
    SAIL_MID,
    SAIL_PATCH_A,
    SAIL_PATCH_B,
    SAIL_PX_H,
    SAIL_PX_W,
    SAIL_SHADE,
    SAIL_STITCH,
    SAIL_TILE_PX,
    _mat_to_yxz_deg,
    _rot_x,
    _rot_z,
)
from blocks.steelworks import STEEL_DARK, STEEL_GLINT, STEEL_LIT, STEEL_MID
from blocks.workbenches import OAK_DARK, OAK_LIT, OAK_MID
from canvas import (
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    blend_rgb,
    color_at,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Card, Output

# Water-darkened oak for the wheel structure and silted blackened timber for fouled wheels.
WHEEL_WOOD_LO: RGB = (52, 34, 20)
WHEEL_WOOD_MID: RGB = (86, 58, 34)
WHEEL_WOOD_HI: RGB = (118, 82, 48)
WHEEL_SILT_LO: RGB = (30, 26, 20)
WHEEL_SILT_MID: RGB = (48, 42, 32)
WHEEL_SILT_HI: RGB = (68, 60, 44)
ALGAE_DARK: RGB = (40, 62, 32)
ALGAE_MID: RGB = (62, 92, 44)
ALGAE_LIT: RGB = (88, 120, 56)
MUD_DARK: RGB = (54, 42, 30)
MUD_MID: RGB = (76, 60, 42)

# Falling water curtain colors matching channel_water with crisp white crest foam.
WATER_DEEP: RGB = (56, 112, 134)
WATER_MID: RGB = (84, 150, 170)
WATER_LIT: RGB = (130, 192, 204)
WATER_FOAM: RGB = (224, 238, 240)
WATER_FOAM_HI: RGB = (244, 250, 252)

# Cast iron palette: cool dark slate-iron with bright machined teeth, distinct from wood & bronze.
CAST_LO: RGB = (38, 40, 46)
CAST_MID: RGB = (64, 68, 76)
CAST_HI: RGB = (102, 108, 118)
MACHINED_LO: RGB = (92, 98, 108)
MACHINED_MID: RGB = (138, 144, 154)
MACHINED_HI: RGB = (188, 194, 204)

# Oil-darkened bearing journal tint for fresh well-maintained bearings.
OIL_DARK: RGB = (24, 22, 22)
OIL_MID: RGB = (44, 40, 38)
OIL_SHEEN: RGB = (78, 72, 66)

# Dry neglected wood, chalky worn bearing face, and vivid reddish-brown rust powder.
DRY_WOOD_LO: RGB = (92, 76, 56)
DRY_WOOD_MID: RGB = (128, 108, 82)
DRY_WOOD_HI: RGB = (158, 136, 106)
CHALK_FACE: RGB = (224, 220, 210)
CHALK_EDGE: RGB = (196, 190, 178)
RUST_DARK: RGB = (116, 48, 22)
RUST_MID: RGB = (162, 72, 34)
RUST_LIT: RGB = (198, 98, 46)

# Weathered greyed sailcloth and winter snow drift colors.
WORN_SAIL_HI: RGB = (188, 184, 174)
WORN_SAIL_MID: RGB = (160, 156, 146)
WORN_SAIL_SHADE: RGB = (130, 126, 116)
WORN_PATCH_A: RGB = (122, 112, 98)
WORN_PATCH_B: RGB = (148, 138, 120)
SNOW_HI: RGB = (244, 248, 252)
SNOW_MID: RGB = (220, 228, 238)
SNOW_SHADE: RGB = (184, 198, 214)

# Bleached, cracked, frayed leather belt tones.
WORN_BELT_LO: RGB = (112, 92, 74)
WORN_BELT_MID: RGB = (152, 130, 108)
WORN_BELT_HI: RGB = (186, 168, 146)
WORN_BELT_CRACK: RGB = (74, 58, 46)

# Wet pump timber, water-stained rim wood, and burnished chute slide bed.
PUMP_WET_LO: RGB = (46, 36, 26)
PUMP_WET_MID: RGB = (74, 58, 42)
PUMP_WET_HI: RGB = (98, 80, 60)
WATER_STAIN: RGB = (62, 106, 112)
CHUTE_POLISH_MID: RGB = (166, 136, 98)
CHUTE_POLISH_HI: RGB = (204, 176, 134)

# Water wheel outer/inner rim geometry (max cylinder vertex <= 23.24 < 24.0 = 1.5 blocks).
WHEEL_OUTER_R = 22.6
WHEEL_INNER_R = 18.2
WHEEL_QUAD_PX = 64
WHEEL_UNIT_SPAN = 32.0
WHEEL_SPOKES = 6
WHEEL_BUCKETS = 12

# Shared inventory icon palette for the water wheel and seven iron transmission items.
WATERWORKS_ICON_PALETTE: dict[str, RGB] = {
    "d": WHEEL_WOOD_LO,
    "w": WHEEL_WOOD_MID,
    "W": WHEEL_WOOD_HI,
    "c": CAST_LO,
    "C": CAST_MID,
    "h": CAST_HI,
    "m": MACHINED_LO,
    "M": MACHINED_MID,
    "S": MACHINED_HI,
    "b": BRONZE_LO,
    "B": BRONZE_MID,
    "y": BRONZE_HI,
    "k": (46, 37, 35),
}

# Sixteen-pixel inventory sprites scaled 2x with dark outline by canvas.item_icon.
WATERWORKS_BLOCK_ICONS: dict[str, Sprite] = {
    # Spoked wooden water wheel with outer buckets, iron hub, and rim hoops.
    "water_wheel": (
        0,
        1,
        [
            "    WW   WW    ",
            "  WwwSSCSSwwW  ",
            " WwCd  w  dCwW ",
            "WwC w  W  w CwW",
            "wS  dw W wd  Sw",
            "wC   dMMMd   Cw",
            "wCWWwCMhMCwWWCw",
            "wC   dMMMd   Cw",
            "wS  dw W wd  Sw",
            "dwC w  W  w Cwd",
            " dwCd  w  dCwd ",
            "  dddCCCSSddd  ",
            "    dd   dd    ",
        ],
    ),
    # Diagonal forged wrought-iron round shaft with raised shaft collars.
    "iron_axle": (
        1,
        1,
        [
            "          ccSS ",
            "         cMhSSc",
            "        cMhSSc ",
            "       SChSSc  ",
            "      SMSSSc   ",
            "     cChSSc    ",
            "    cMhSSc     ",
            "   cMhSSc      ",
            "  SChSSc       ",
            " SMSSSc        ",
            " cChcc         ",
            " cMmc          ",
            " cmmc          ",
            "  cc           ",
        ],
    ),
    # Cast-iron pillow bearing bracket with clear oiled journal opening.
    "iron_bearing": (
        1,
        2,
        [
            "    SSSSSS    ",
            "   ShMMMMhS   ",
            "  ShM    MhS  ",
            "  ShM    MhS  ",
            "  ShM    MhS  ",
            "  ShhMMMMhhS  ",
            " ChhhcccchhhC ",
            " ChhCCCCCCChC ",
            " Chhh    hhhC ",
            "Chhhh    hhhhC",
            "Chhhh    hhhhC",
            "ccccc    ccccc",
        ],
    ),
    # Inverted cast-iron ceiling shaft hanger matching oak hanger silhouette.
    "iron_hanger": (
        1,
        2,
        [
            "cccccccccccccc",
            "SSSSSSSSSSSSSS",
            "Chhhh    hhhhC",
            "Chhhh    hhhhC",
            " Chhh    hhhC ",
            " Chhh    hhhC ",
            " ChhhMMMMhhhC ",
            "  ShM    MhS  ",
            "  ShM    MhS  ",
            "  ShM    MhS  ",
            "   ShMMMMhS   ",
            "    cccccc    ",
        ],
    ),
    # Open cast-iron frame housing two bright-machined meshing bevel gears.
    "iron_angle_gear": (
        1,
        1,
        [
            "SSSSSSSSSSSSSS",
            "SccccccccccccS",
            "Sc mMMMMMMm cS",
            "Sc  SMCCMS  cS",
            "Sc   mCCm   cS",
            "Sc     m  SMcS",
            "Sc     SMCMcS ",
            "Sc      CCMcS ",
            "Sc     SMCMcS ",
            "Sc        SMcS",
            "Sc          cS",
            "SccccccccccccS",
            "cccccccccccccc",
        ],
    ),
    # Heavy spoked cast-iron large gear with bright machined rim teeth and steel hub.
    "iron_large_gear": (
        0,
        1,
        [
            "   S  S  S  S  ",
            "  SMCCCCCCCCMS ",
            " SMCC  CC  CCMS",
            "SMCC   CC   CCS",
            " MC    CC    CM",
            "SC  S  MM  S  C",
            "SCCCCCMSMSCCCCC",
            "SC  S  MM  S  C",
            " MC    CC    CM",
            "SMCC   CC   CCS",
            " mMCC  CC  CCm ",
            "  mcCCCCCCCCcm ",
            "   m  m  m  m  ",
        ],
    ),
    # Compact cast-iron 8-tooth pinion with bright machined teeth and flanged hub.
    "iron_pinion": (
        1,
        1,
        [
            "    SS  SS    ",
            "    MM  MM    ",
            "  SSCCCCCCSS  ",
            "  MCCMMMMCCM  ",
            "SSCCm hh mCCSS",
            "MMCCm    mCCMM",
            "MMCCm    mCCMM",
            "SSCCm hh mCCSS",
            "  MCCMMMMCCM  ",
            "  ccCCCCCCcc  ",
            "    MM  MM    ",
            "    mm  mm    ",
        ],
    ),
    # Cast-iron gearbox casing with bright machined gear teeth, steel top arrow, and lever.
    "iron_gearbox": (
        1,
        1,
        [
            "      SS      ",
            "      hh      ",
            "  SSSSSSSSSS  ",
            "  ShMMMMMMhS  ",
            "  hC  SS  Ch  ",
            "  hc SMMm ch  ",
            "CCchSMCCMSchCC",
            "hhch CMMS chhh",
            "CCchSMCCMSchCC",
            "  hc SMMm ch  ",
            "  hc  mm  ch  ",
            "  hhhhhhhhhh  ",
            "  cccccccccc  ",
        ],
    ),
}


class WaterworksPainter(GearingPainter):
    """Paint textures for water wheels, stream, cast-iron drives, wear, pumps, press, hopper, chute."""

    def _cast_metal(
        self,
        rng: random.Random,
        lo: RGB,
        mid: RGB,
        hi: RGB,
        *,
        bevel: bool = True,
        rivets: tuple[tuple[int, int], ...] = (),
        stipple: int = 4,
    ) -> Grid:
        """Paint cool sand-cast iron with subtle stippling and optional bright machined bevels."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.48), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = 0.5 + 0.34 * field[y][x]
                col = blend_rgb(lo, mid, max(0.0, min(1.0, val * 1.18)))
                if bevel:
                    edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                    if edge == 0:
                        col = lo
                    elif edge == 1 and (x < 16 or y < 16):
                        col = blend_rgb(mid, hi, 0.65)
                    elif edge == 1:
                        col = blend_rgb(lo, mid, 0.45)
                if (x + y * 3) % 11 == 0 and field[y][x] > 0.05:
                    col = blend_rgb(col, hi, 0.22)
                paint_pixel(rows, x, y, shift(col, rng.randint(-stipple, stipple)))
        for rx, ry in rivets:
            paint_pixel(rows, rx, ry, hi)
            paint_pixel(rows, rx + 1, ry, mid)
            paint_pixel(rows, rx, ry + 1, mid)
            paint_pixel(rows, rx + 1, ry + 1, lo)
        return rows

    def wheel_wood(self, rng: random.Random) -> Grid:
        """Paint dark water-wet oak timber for water wheel spokes, buckets, and framing."""
        rows = self._timber(
            rng,
            WHEEL_WOOD_LO,
            WHEEL_WOOD_MID,
            WHEEL_WOOD_HI,
            horizontal=True,
            pegs=((5, 6), (25, 24)),
        )
        # Subtle damp darkening bands suggest soaked wood.
        for y in range(SIZE):
            if y in (0, SIZE - 1):
                for x in range(SIZE):
                    paint_pixel(
                        rows, x, y, blend_rgb(color_at(rows, x, y), WHEEL_WOOD_LO, 0.45)
                    )
        return rows

    def wheel_wood_silt(self, rng: random.Random) -> Grid:
        """Paint blackened waterlogged timber streaked with dark mud and algae patches."""
        rows = self._timber(
            rng,
            WHEEL_SILT_LO,
            WHEEL_SILT_MID,
            WHEEL_SILT_HI,
            horizontal=True,
        )
        moss = periodic_field(rng, ((8, 0.75), (4, 0.45)))
        for y in range(SIZE):
            for x in range(SIZE):
                col = color_at(rows, x, y)
                m = moss[y][x]
                if m > 0.26:
                    col = blend_rgb(col, ALGAE_DARK, 0.62)
                    if m > 0.44:
                        col = blend_rgb(col, ALGAE_MID, 0.48)
                elif m < -0.22:
                    col = blend_rgb(col, MUD_DARK, 0.55)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def wheel_iron(self, rng: random.Random) -> Grid:
        """Paint dark wet forged iron for the water wheel hub bands and rim hoops."""
        rows = self._cast_metal(
            rng,
            (32, 34, 38),
            (58, 60, 66),
            (98, 102, 110),
            bevel=False,
            rivets=((4, 15), (12, 15), (20, 15), (28, 15)),
        )
        for x in range(SIZE):
            paint_pixel(rows, x, 0, shift((30, 32, 36), rng.randint(-2, 2)))
            paint_pixel(rows, x, 1, shift((94, 98, 106), rng.randint(-2, 2)))
            paint_pixel(rows, x, SIZE - 1, shift((28, 30, 34), rng.randint(-2, 2)))
        return rows

    def wheel_rim_tiles(self, *, silted: bool = False) -> dict[str, Grid]:
        """Paint one 64x64 quadrant of the water wheel rim (R=18.2..23.0) and slice into 32x32 tiles."""
        quad = blank_canvas(WHEEL_QUAD_PX, WHEEL_QUAD_PX)
        scale = WHEEL_QUAD_PX / WHEEL_UNIT_SPAN
        r_outer = WHEEL_OUTER_R
        r_inner = WHEEL_INNER_R
        r_hoop = 22.0
        r_in_hoop = 19.0
        lo, mid, hi = (
            (WHEEL_SILT_LO, WHEEL_SILT_MID, WHEEL_SILT_HI)
            if silted
            else (WHEEL_WOOD_LO, WHEEL_WOOD_MID, WHEEL_WOOD_HI)
        )
        for row in range(WHEEL_QUAD_PX):
            for col_i in range(WHEEL_QUAD_PX):
                dx = (col_i + 0.5) / scale
                dy = (WHEEL_QUAD_PX - 1 - row + 0.5) / scale
                r = math.hypot(dx, dy)
                if r < r_inner or r > r_outer:
                    continue
                ang = math.atan2(dy, dx)
                jitter = self._polar_jitter(int(r * 2.0), int(ang * 96.0), span=3)
                if r >= r_hoop or r <= r_in_hoop:
                    # Dark wet forged-iron rim tyre straps with crisp rivet pins.
                    iron_col = (58, 60, 66)
                    if r > r_outer - 0.35 or r < r_inner + 0.35:
                        iron_col = (30, 32, 36)
                    elif abs(r - r_hoop) < 0.35 or abs(r - r_in_hoop) < 0.35:
                        iron_col = (104, 108, 118)
                    phase = (ang / math.tau * 12.0) % 1.0
                    if abs(r - (r_hoop + 0.35)) < 0.24 and 0.46 < phase < 0.54:
                        iron_col = (128, 134, 144)
                    col = iron_col
                    if silted and math.sin(ang * 7.0 + r) > 0.35:
                        col = blend_rgb(col, MUD_MID, 0.55)
                else:
                    grain = math.sin(r * 1.3 + math.sin(ang * 4.0) * 0.4)
                    if grain > 0.55:
                        col = hi
                    elif grain < -0.55:
                        col = lo
                    else:
                        col = mid
                    # Six felloe lap-joint lines (one and a half segments per quadrant).
                    joint = (ang / math.tau * WHEEL_SPOKES) % 1.0
                    if joint < 0.04 or joint > 0.96:
                        col = blend_rgb(col, lo, 0.78)
                    if 0.08 < joint < 0.12 and abs(r - 20.5) < 0.42:
                        col = (116, 120, 130) if not silted else MUD_DARK
                    if silted:
                        algae = math.sin(ang * 11.0 + r * 0.9)
                        if algae > 0.35:
                            col = blend_rgb(col, ALGAE_MID, 0.62)
                        elif algae < -0.45:
                            col = blend_rgb(col, MUD_DARK, 0.6)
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

    def wheel_algae(self, rng: random.Random) -> Grid:
        """Paint hanging green waterweed strands and mud clumps on a transparent cutout sheet."""
        rows = blank_canvas()
        # Clumps hanging down from top edge (y=0) with varied lengths and organic jagged ends.
        strands = (
            (3, 2, 22),
            (6, 2, 16),
            (9, 1, 28),
            (12, 3, 20),
            (16, 2, 30),
            (19, 2, 18),
            (22, 1, 26),
            (25, 3, 21),
            (28, 2, 15),
        )
        for sx, width, length in strands:
            sway = 0.0
            for y in range(length):
                sway += rng.uniform(-0.35, 0.35)
                cx = round(sx + sway)
                # Taper strands gently toward the bottom tip.
                w = max(1, width - (1 if y > length * 0.65 else 0))
                for dx in range(w):
                    px = cx + dx
                    if 0 <= px < SIZE:
                        if y < 5 and rng.random() < 0.55:
                            col = MUD_DARK if dx == 0 else MUD_MID
                        elif y > length - 4:
                            col = ALGAE_LIT
                        elif (px + y) % 3 == 0:
                            col = ALGAE_MID
                        else:
                            col = ALGAE_DARK
                        paint_pixel(rows, px, y, shift(col, rng.randint(-5, 5)))
        # Thick dark mud shelf along very top where algae anchors to bucket corners.
        for x in range(1, SIZE - 1):
            depth = 2 + (x * 3) % 3
            for y in range(depth):
                if rng.random() < 0.85:
                    paint_pixel(
                        rows,
                        x,
                        y,
                        shift(MUD_DARK if y == 0 else MUD_MID, rng.randint(-4, 4)),
                    )
        return rows

    def _stream_tile(
        self,
        rng: random.Random,
        *,
        mode: str,
    ) -> Grid:
        """Paint one 32x32 cutout falling-water tile ('top', 'fall', or 'spray')."""
        rows = blank_canvas()
        for y in range(SIZE):
            t = y / (SIZE - 1)
            for x in range(SIZE):
                edge = min(x, SIZE - 1 - x)
                # Organic lacy cutout edges so the sheet reads as rushing translucent water.
                wave = math.sin(x * 0.72 + y * 0.34) + math.cos(x * 1.15 - y * 0.42)
                if mode == "top":
                    if edge < 1 + (1 if y % 4 < 2 else 0):
                        continue
                    foam_band = y < 5 or (y < 9 and (x + y) % 3 == 0)
                    slit = y > 10 and (x % 6 == 2 and (y + x) % 5 == 0)
                elif mode == "fall":
                    if edge < 1 or (edge == 1 and wave < -0.6):
                        continue
                    foam_band = (x % 7 in (2, 3) and (y + x * 2) % 7 < 2) or (
                        edge <= 2 and y % 4 == 0
                    )
                    slit = (x % 8 == 0 and (y + x) % 7 == 0) or (
                        edge <= 2 and wave < -0.95
                    )
                else:
                    # Spray flares wider and breaks up into falling foam ribbons and droplets.
                    spread = 1.0 - t * 0.45
                    if edge < 1 and t < 0.35:
                        continue
                    if t > 0.42 and wave + rng.uniform(-0.35, 0.35) < (t - 0.35) * 2.1:
                        continue
                    foam_band = t > 0.38 or (edge <= 3 and y % 3 == 0)
                    slit = spread < 0.72 and (x + y * 2) % 5 == 0
                if slit:
                    continue
                if foam_band:
                    col = WATER_FOAM_HI if (x + y) % 3 == 0 else WATER_FOAM
                elif (x + (y // 3)) % 5 == 0:
                    col = WATER_LIT
                elif (x * 2 + y // 4) % 7 == 0:
                    col = WATER_DEEP
                else:
                    col = WATER_MID
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def wheel_stream_top(self, rng: random.Random) -> Grid:
        """Paint the foamy crest of the water stream spilling from the aqueduct."""
        return self._stream_tile(rng, mode="top")

    def wheel_stream_fall(self, rng: random.Random) -> Grid:
        """Paint the main vertical cutout curtain of falling water with foam streaks."""
        return self._stream_tile(rng, mode="fall")

    def wheel_stream_spray(self, rng: random.Random) -> Grid:
        """Paint the flaring bottom splash curtain breaking into foam and droplets."""
        return self._stream_tile(rng, mode="spray")

    def iron_cast(self, rng: random.Random) -> Grid:
        """Paint dark cool slate cast iron for housings, frames, rims, and gearboxes."""
        return self._cast_metal(
            rng,
            CAST_LO,
            CAST_MID,
            CAST_HI,
            bevel=True,
            rivets=((4, 4), (26, 4), (4, 26), (26, 26)),
        )

    def iron_machined(self, rng: random.Random) -> Grid:
        """Paint bright brushed machined iron/steel for gear tooth faces and collars."""
        field = periodic_field(rng, ((8, 0.65), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = 0.5 + 0.34 * field[y][x]
                col = blend_rgb(
                    MACHINED_LO, MACHINED_MID, max(0.0, min(1.0, val * 1.15))
                )
                if y % 6 == 1:
                    col = blend_rgb(col, MACHINED_HI, 0.52)
                elif y % 6 == 5:
                    col = blend_rgb(col, MACHINED_LO, 0.38)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def iron_axle(self, rng: random.Random) -> Grid:
        """Paint wrought forged round-bar iron shaft grain with cool lengthwise sheen."""
        field = periodic_field(rng, ((8, 0.65), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            # Subtle crown sheen sells a rounded forged iron rod.
            crown = 1.0 - abs(y - 15.5) / 16.0
            for x in range(SIZE):
                val = crown * 0.62 + (0.5 + 0.3 * field[y][x]) * 0.38
                col = blend_rgb(CAST_MID, MACHINED_HI, max(0.0, min(1.0, val)))
                if y in (0, 1, SIZE - 2, SIZE - 1):
                    col = CAST_LO
                elif x in (7, 8, 23, 24) and y % 8 == 0:
                    col = MACHINED_HI
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def iron_bearing_face(self, rng: random.Random) -> Grid:
        """Paint fresh cast-iron bearing seat with a dark glossy oiled journal border."""
        rows = self._cast_metal(rng, CAST_LO, CAST_MID, CAST_HI, bevel=False)
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                if edge <= 2:
                    col = OIL_SHEEN if edge == 1 and (x + y) % 5 < 2 else OIL_DARK
                    paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
                elif edge <= 4:
                    col = OIL_MID if (x + y) % 3 else OIL_SHEEN
                    paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        return rows

    def iron_arrow_plate(self, rng: random.Random) -> Grid:
        """Paint a riveted cast-iron nameplate with a high-contrast bright-machined north arrow."""
        rows = self._cast_metal(
            rng,
            CAST_LO,
            CAST_MID,
            CAST_HI,
            bevel=True,
            rivets=((3, 3), (27, 3), (3, 27), (27, 27)),
        )
        for y in range(6, 26):
            for x in range(SIZE):
                dx = abs(x - 15.5)
                in_head = 6 <= y <= 16 and dx <= (y - 5.2) * 0.9
                in_shaft = 15 <= y <= 25 and dx <= 3.0
                if in_head or in_shaft:
                    rim = (
                        y in (6, 25)
                        or (15 <= y <= 25 and dx >= 2.1)
                        or (6 <= y <= 15 and dx >= (y - 5.2) * 0.9 - 1.2)
                        or (y == 16 and dx >= 3.0)
                    )
                    col = MACHINED_HI if rim else MACHINED_MID
                    paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        return rows

    def iron_gear_rim_tiles(self) -> dict[str, Grid]:
        """Paint one 64x64 quadrant of the cast-iron 44-tooth gear rim and slice into 32x32 tiles."""
        quad = blank_canvas(LARGE_RIM_QUAD_PX, LARGE_RIM_QUAD_PX)
        scale = LARGE_RIM_QUAD_PX / LARGE_RIM_UNIT_SPAN
        r_outer = LARGE_ROOT_R
        r_mid = 23.3
        r_inner = 21.0
        for row in range(LARGE_RIM_QUAD_PX):
            for col_i in range(LARGE_RIM_QUAD_PX):
                dx = (col_i + 0.5) / scale
                dy = (LARGE_RIM_QUAD_PX - 1 - row + 0.5) / scale
                r = math.hypot(dx, dy)
                if r < r_inner or r > r_outer:
                    continue
                ang = math.atan2(dy, dx)
                jitter = self._polar_jitter(int(r * 2.0), int(ang * 96.0), span=3)
                if r > r_outer - 0.85 or r < r_inner + 0.75:
                    # Bright machined outer/inner lip rings catch light sharply.
                    col = MACHINED_HI if r > r_outer - 0.5 else MACHINED_MID
                elif abs(r - r_mid) < 0.4:
                    col = CAST_LO
                else:
                    col = CAST_HI if math.sin(r * 1.4) > 0.55 else CAST_MID
                    phase = (ang / math.tau * 8.0) % 1.0
                    if abs(r - 22.2) < 0.45 and 0.44 < phase < 0.56:
                        col = MACHINED_HI
                    if phase < 0.03 or phase > 0.97:
                        col = CAST_LO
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

    def iron_pinion_disk(self, rng: random.Random) -> Grid:
        """Paint the cast-iron backing disk for the 8-tooth iron pinion gear."""
        return self._round_disk(
            rng,
            radius_px=7.8,
            lo=CAST_LO,
            mid=CAST_MID,
            hi=CAST_HI,
            ring_color=(MACHINED_HI, 5.3, 6.4),
            spokes=4,
        )

    def iron_bevel_disk(self, rng: random.Random) -> Grid:
        """Paint the cast-iron backing disk for the 12-tooth iron bevel gear."""
        return self._round_disk(
            rng,
            radius_px=10.8,
            lo=CAST_LO,
            mid=CAST_MID,
            hi=CAST_HI,
            ring_color=(MACHINED_HI, 7.6, 8.9),
            spokes=6,
        )

    def iron_gearbox_disk(self, rng: random.Random) -> Grid:
        """Paint the small cast-iron disk used inside iron gearboxes."""
        return self._round_disk(
            rng,
            radius_px=6.6,
            lo=CAST_LO,
            mid=CAST_MID,
            hi=CAST_HI,
            ring_color=(MACHINED_HI, 4.2, 5.4),
            spokes=4,
        )

    def steel_metal(self, rng: random.Random) -> Grid:
        """Paint bright cool blue-grey forged steel for dense steel drive chains."""
        return self._cast_metal(
            rng,
            STEEL_DARK,
            STEEL_MID,
            STEEL_GLINT,
            bevel=True,
            stipple=3,
        )

    def steel_chain_ring(self, rng: random.Random) -> Grid:
        """Paint a cool blue-grey fine steel chain repeating every 4 px along V (2x denser)."""
        rows = blank_canvas()
        tile_h = 4
        base = blank_canvas(SIZE, tile_h)
        for y in range(tile_h):
            for x in range(SIZE):
                if y in (0, 1):
                    in_outer = 3 <= x <= 28
                    in_hole = 10 <= x <= 21 and y == 1
                    if in_outer and not in_hole:
                        col = STEEL_GLINT if y == 0 or x in (4, 27) else STEEL_LIT
                    elif in_hole:
                        col = (34, 38, 46)
                    else:
                        continue
                else:
                    if 12 <= x <= 19:
                        col = STEEL_GLINT if x in (14, 15) else STEEL_MID
                    elif x in (11, 20):
                        col = (34, 38, 46)
                    else:
                        continue
                paint_pixel(base, x, y, shift(col, rng.randint(-2, 2)))
        for k in range(SIZE // tile_h):
            rows[k * tile_h : (k + 1) * tile_h, :] = base
        return rows

    def wood_dry(self, rng: random.Random) -> Grid:
        """Paint pale weathered dry cracked oak timber for neglected un-oiled bearings."""
        rows = self._timber(rng, DRY_WOOD_LO, DRY_WOOD_MID, DRY_WOOD_HI)
        # Crisp dark drying checks/cracks clearly separate dry wood from oiled oak.
        cracks = (
            ((6, 0), (7, 11), (6, 20)),
            ((19, 6), (20, 18), (19, 31)),
            ((27, 2), (26, 13)),
        )
        for chain in cracks:
            for i in range(len(chain) - 1):
                x0, y0 = chain[i]
                x1, y1 = chain[i + 1]
                steps = max(1, abs(y1 - y0))
                for s in range(steps + 1):
                    t = s / steps
                    px = round(x0 + (x1 - x0) * t)
                    py = round(y0 + (y1 - y0) * t)
                    paint_pixel(rows, px, py, (56, 48, 38))
                    if px + 1 < SIZE:
                        paint_pixel(rows, px + 1, py, DRY_WOOD_HI)
        return rows

    def _dry_bearing_overlay(self, rows: Grid, rng: random.Random) -> Grid:
        """Paint chalky whitened bearing lip encrusted with vivid reddish-brown rust dust."""
        dust = periodic_field(rng, ((4, 0.8), (2, 0.4)))
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                if edge <= 5:
                    d = dust[y][x]
                    if edge <= 2:
                        col = (
                            RUST_LIT
                            if d > 0.25
                            else (RUST_MID if d > -0.15 else CHALK_FACE)
                        )
                    elif d > 0.16:
                        col = RUST_MID if d < 0.36 else RUST_DARK
                    else:
                        col = blend_rgb(
                            CHALK_FACE, CHALK_EDGE, max(0.0, edge - 2) * 0.25
                        )
                    paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        # Rust powder streaks dripping below the bearing seat.
        for sx in (6, 13, 21, 26):
            drip_len = rng.randint(6, 13)
            for dy in range(drip_len):
                py = 6 + dy
                if rng.random() < 0.82:
                    paint_pixel(
                        rows,
                        sx,
                        py,
                        shift(RUST_MID if dy < 5 else RUST_DARK, rng.randint(-4, 4)),
                    )
        return rows

    def bearing_dry_face(self, rng: random.Random) -> Grid:
        """Paint dry cracked wood bearing face whitened by wear and stained with rust powder."""
        return self._dry_bearing_overlay(self.wood_dry(rng), rng)

    def iron_dry(self, rng: random.Random) -> Grid:
        """Paint dulled oxidized cast iron dusted with reddish-brown rust patches."""
        rows = self._cast_metal(
            rng,
            (58, 56, 56),
            (88, 84, 82),
            (126, 120, 114),
            bevel=True,
            rivets=((4, 4), (26, 4), (4, 26), (26, 26)),
        )
        rust = periodic_field(rng, ((8, 0.8), (4, 0.5)))
        for y in range(SIZE):
            for x in range(SIZE):
                r = rust[y][x]
                if r > 0.14:
                    col = color_at(rows, x, y)
                    paint_pixel(
                        rows,
                        x,
                        y,
                        blend_rgb(
                            col,
                            RUST_MID if r > 0.34 else RUST_DARK,
                            min(0.82, r * 1.45),
                        ),
                    )
        return rows

    def iron_bearing_dry_face(self, rng: random.Random) -> Grid:
        """Paint dry rusted iron bearing face with pale chalky wear ring and rust powder."""
        return self._dry_bearing_overlay(self.iron_dry(rng), rng)

    def _sail_variant_canvas(self, rng: random.Random, *, variant: str) -> Grid:
        """Paint the full 96x32 sailcloth sheet for 'worn' or 'snowy' sails."""
        rows = blank_canvas(SAIL_PX_W, SAIL_PX_H)

        def inside_sail(px: int, py: int) -> bool:
            """Tell whether a pixel is on the cloth, and not beyond its edge or in a hole."""
            r = 10.0 + (px + 0.5) / SAIL_PX_W * 46.0
            y_rel = 15.0 - (py + 0.5) / SAIL_PX_H * 14.0
            if y_rel > max(1.5, r - 2.2):
                return False
            if variant == "worn":
                # Ragged torn notches bitten out of the trailing edge and outer tip.
                if py < 6 and 28 <= px <= 40:
                    return False
                if py < 9 and 76 <= px <= 88:
                    return False
                if px >= SAIL_PX_W - 6 and 11 <= py <= 18:
                    return False
                if 50 <= px <= 57 and 12 <= py <= 18:
                    # Mid-sail rectangular hole showing wind damage.
                    return False
            return True

        hi, mid, sh = (
            (WORN_SAIL_HI, WORN_SAIL_MID, WORN_SAIL_SHADE)
            if variant == "worn"
            else (SAIL_HI, SAIL_MID, SAIL_SHADE)
        )
        for y in range(SAIL_PX_H):
            for x in range(SAIL_PX_W):
                if not inside_sail(x, y):
                    continue
                weave = (x + y) % 2 == 0
                col = mid if weave else sh
                if weave and (x % 11 == 0 and y % 5 < 2):
                    col = hi
                if variant == "worn":
                    # Larger mismatched sewn patches signal repeated repair.
                    if 14 <= x <= 29 and 9 <= y <= 21:
                        col = WORN_PATCH_A
                        if x in (14, 29) or y in (9, 21):
                            col = (64, 58, 50) if (x + y) % 2 == 0 else WORN_SAIL_SHADE
                    elif 60 <= x <= 74 and 14 <= y <= 27:
                        col = WORN_PATCH_B
                        if x in (60, 74) or y in (14, 27):
                            col = (64, 58, 50) if (x + y) % 2 == 0 else WORN_SAIL_SHADE
                    elif 34 <= x <= 44 and 20 <= y <= 29:
                        col = blend_rgb(mid, WORN_PATCH_A, 0.55)
                else:
                    if 20 <= x <= 32 and 7 <= y <= 16:
                        col = SAIL_PATCH_A
                    elif 62 <= x <= 71 and 18 <= y <= 26:
                        col = SAIL_PATCH_B
                if x % 24 == 0 and x > 0:
                    col = blend_rgb(col, SAIL_STITCH, 0.55 if y % 2 == 0 else 0.22)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))

        # Wooden lattice bars over the sail canvas.
        bar_lo, bar_mid, bar_hi = (
            (DRY_WOOD_LO, DRY_WOOD_MID, DRY_WOOD_HI)
            if variant == "worn"
            else (COG_LO, COG_MID, COG_HI)
        )
        for ry in (0, 10, 21, SAIL_PX_H - 2):
            for y in range(ry, min(SAIL_PX_H, ry + 2)):
                for x in range(SAIL_PX_W):
                    if not inside_sail(x, y):
                        continue
                    paint_pixel(
                        rows,
                        x,
                        y,
                        shift(bar_hi if y == ry else bar_lo, rng.randint(-3, 3)),
                    )
        for rx in range(0, SAIL_PX_W, 16):
            for x in range(rx, min(SAIL_PX_W, rx + 2)):
                for y in range(SAIL_PX_H):
                    if not inside_sail(x, y):
                        continue
                    paint_pixel(
                        rows,
                        x,
                        y,
                        shift(bar_mid if x == rx else bar_lo, rng.randint(-3, 3)),
                    )

        if variant == "snowy":
            # Thick drifted snow banks piled along the mast edge, ribs, and broad patches.
            snow_drifts = (
                (0, 28, 17, 32),
                (30, 56, 12, 32),
                (58, 95, 16, 32),
                (12, 42, 4, 15),
                (64, 92, 3, 13),
            )
            for x0, x1, y0, y1 in snow_drifts:
                for y in range(y0, min(SAIL_PX_H, y1)):
                    for x in range(x0, min(SAIL_PX_W, x1)):
                        if not inside_sail(x, y):
                            continue
                        edge_wave = round(
                            math.sin(x * 0.45) * 2.0 + math.cos(x * 0.22) * 1.4
                        )
                        if y < y0 + 2 + edge_wave:
                            continue
                        if y <= y0 + 4 + edge_wave:
                            col = SNOW_SHADE
                        elif (x + y * 2) % 9 == 0:
                            col = SNOW_MID
                        else:
                            col = SNOW_HI
                        paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def sail_worn_tiles(self) -> dict[str, Grid]:
        """Slice the worn tattered sailcloth canvas into three 32x32 tiles."""
        full = self._sail_variant_canvas(
            random.Random("waterworks:sail_worn"), variant="worn"
        )
        return {
            "inner": full[:, 0:SAIL_TILE_PX],
            "mid": full[:, SAIL_TILE_PX : SAIL_TILE_PX * 2],
            "tip": full[:, SAIL_TILE_PX * 2 : SAIL_TILE_PX * 3],
        }

    def sail_snowy_tiles(self) -> dict[str, Grid]:
        """Slice the snow-drifted sailcloth canvas into three 32x32 tiles."""
        full = self._sail_variant_canvas(
            random.Random("waterworks:sail_snowy"), variant="snowy"
        )
        return {
            "inner": full[:, 0:SAIL_TILE_PX],
            "mid": full[:, SAIL_TILE_PX : SAIL_TILE_PX * 2],
            "tip": full[:, SAIL_TILE_PX * 2 : SAIL_TILE_PX * 3],
        }

    def belt_worn(self, rng: random.Random) -> Grid:
        """Paint a frayed, pale, cracked old leather belt repeating every 8 px along V."""
        rows = blank_canvas()
        tile_h = 8
        base = blank_canvas(SIZE, tile_h)
        for y in range(tile_h):
            for x in range(SIZE):
                edge = min(x, SIZE - 1 - x)
                # Cutout fraying notches chewed into the belt outer edges.
                if edge == 0 and y in (1, 2, 5):
                    continue
                if edge == 1 and y == 2 and x < 4:
                    continue
                if edge <= 1:
                    col = WORN_BELT_LO
                elif edge == 2:
                    col = WORN_BELT_HI if y % 2 == 0 else WORN_BELT_MID
                else:
                    col = blend_rgb(
                        WORN_BELT_MID, WORN_BELT_HI, 0.35 + (x % 5 == 0) * 0.25
                    )
                # Transverse dry cracks split across the pale worn belt.
                if y == 4 and 4 <= x <= 20 or y == 1 and 14 <= x <= 27:
                    col = WORN_BELT_CRACK
                elif y == 6 and 6 <= x <= 25 and x % 4 < 2:
                    col = blend_rgb(BELT_STITCH, WORN_BELT_HI, 0.55)
                paint_pixel(base, x, y, shift(col, rng.randint(-4, 4)))
        for k in range(SIZE // tile_h):
            rows[k * tile_h : (k + 1) * tile_h, :] = base
        return rows

    def belt_worn_edge(self, rng: random.Random) -> Grid:
        """Paint the frayed cracked edge of an old leather belt repeating every 8 px along U."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                lx = x % 8
                if y < 6 or y >= SIZE - 6:
                    if lx in (2, 5):
                        continue
                    col = WORN_BELT_LO
                else:
                    col = WORN_BELT_CRACK if lx == 3 else WORN_BELT_MID
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def pump_wood(self, rng: random.Random) -> Grid:
        """Paint vertical water-seasoned oak staves for the open Archimedes screw pump."""
        return self._timber(
            rng,
            DARK_OAK_LO,
            DARK_OAK_MID,
            DARK_OAK_HI,
            pegs=((5, 4), (25, 4), (5, 26), (25, 26)),
        )

    def pump_wet_wood(self, rng: random.Random) -> Grid:
        """Paint dark wet-soaked timber with subtle teal water stains for the pouring pump top."""
        rows = self._timber(rng, PUMP_WET_LO, PUMP_WET_MID, PUMP_WET_HI)
        tide = periodic_field(rng, ((8, 0.7), (4, 0.45)))
        for y in range(SIZE):
            for x in range(SIZE):
                col = color_at(rows, x, y)
                if y < 12 or tide[y][x] > 0.2:
                    col = blend_rgb(col, WATER_STAIN, 0.34 if y < 10 else 0.2)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def pump_blade(self, rng: random.Random) -> Grid:
        """Paint damp dark-oak helix blade edged with dark wet iron."""
        rows = self._timber(
            rng, PUMP_WET_LO, WHEEL_WOOD_MID, WHEEL_WOOD_HI, horizontal=True
        )
        for x in range(SIZE):
            paint_pixel(rows, x, 0, shift(CAST_HI, rng.randint(-2, 2)))
            paint_pixel(rows, x, 1, shift(CAST_MID, rng.randint(-2, 2)))
            paint_pixel(rows, x, SIZE - 1, shift(CAST_LO, rng.randint(-2, 2)))
        return rows

    def press_barrel(self, rng: random.Random) -> Grid:
        """Paint vertical oak press barrel staves bound by twin dark forged-iron hoops."""
        rows = self._timber(rng, DARK_OAK_LO, OAK_MID, OAK_LIT)
        for y in range(SIZE):
            for x in range(SIZE):
                if x % 8 == 0:
                    paint_pixel(rows, x, y, shift(DARK_OAK_LO, rng.randint(-2, 2)))
                if y in (4, 5, 6, 7, 23, 24, 25, 26):
                    col = (
                        CAST_HI
                        if y in (4, 23)
                        else (CAST_LO if y in (7, 26) else CAST_MID)
                    )
                    if x in (4, 12, 20, 28) and y in (5, 24):
                        col = MACHINED_HI
                    paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        return rows

    def press_screw(self, rng: random.Random) -> Grid:
        """Paint coarse spiral-carved oiled hardwood grain for the heavy press screw."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                stripe = (x + y * 2) % 8
                if stripe in (0, 1):
                    col = DARK_OAK_LO
                elif stripe in (3, 4):
                    col = COG_MID
                elif stripe == 5:
                    col = COG_HI
                else:
                    col = DARK_OAK_MID
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def hopper_wood(self, rng: random.Random) -> Grid:
        """Paint sturdy oak hopper wall planks banded along top and corners with forged iron."""
        rows = self._timber(rng, OAK_DARK, OAK_MID, OAK_LIT, horizontal=True)
        for y in range(SIZE):
            for x in range(SIZE):
                col = color_at(rows, x, y)
                if y < 5 or y >= SIZE - 4:
                    col = (
                        CAST_HI
                        if y in (0, SIZE - 4)
                        else (CAST_LO if y in (4, SIZE - 1) else CAST_MID)
                    )
                    if x in (4, 12, 20, 28) and y in (2, SIZE - 2):
                        col = MACHINED_HI
                elif x < 3 or x >= SIZE - 3:
                    col = CAST_HI if x in (0, SIZE - 3) else CAST_MID
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def chute_bed(self, rng: random.Random) -> Grid:
        """Paint longitudinal wooden chute floor with a bright worn polished slide track."""
        rows = self._timber(rng, DARK_OAK_LO, OAK_MID, OAK_LIT, horizontal=False)
        for y in range(SIZE):
            for x in range(SIZE):
                dist = abs(x - 15.5)
                if dist < 5.5:
                    col = CHUTE_POLISH_HI if dist < 2.6 else CHUTE_POLISH_MID
                    if (y + x * 3) % 7 == 0:
                        col = blend_rgb(col, OAK_MID, 0.32)
                    paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
                elif x in (8, 23):
                    paint_pixel(rows, x, y, shift(DARK_OAK_LO, rng.randint(-2, 2)))
        return rows


class WaterworksModelBuilder(GearingModelBuilder):
    """Assemble card models for water wheels, stream, iron drives, steel chain, wear, and machines."""

    def _helix_card(
        self,
        texture: str,
        r0: float,
        r1: float,
        z_mid: float,
        half_w: float,
        theta_deg: float,
        pitch_deg: float,
        *,
        z_offset: float = 0.0,
        uv: tuple[int, int, int, int] = (0, 0, 32, 16),
        shade: tuple[float, float] = (0.94, 0.94),
    ) -> Card:
        """Build one tangent-tilted flat blade patch along a Z-axis right-handed helix.

        Using pivot=(8, 8, z_mid) tilts each patch in place instead of swinging it around z=8.
        """
        rot = _mat_to_yxz_deg(
            _rot_z(math.radians(theta_deg)) @ _rot_x(math.radians(pitch_deg))
        )
        return self._card(
            texture,
            (8.0 + r0, 8.0 - half_w, z_mid + z_offset),
            (8.0 + r1, 8.0 + half_w, z_mid + z_offset),
            uv,
            pivot=(8.0, 8.0, z_mid),
            rotate=rot,
            shade=shade,
        )

    def water_wheel(
        self, rim_keys: tuple[str, ...], *, silted: bool = False
    ) -> tuple[dict[str, str], list[Card]]:
        """Build the 3-block-diameter (R=23.0 <= 23.2), 12-unit-wide spoked wooden water wheel."""
        prefix = "wheel_rim_silt" if silted else "wheel_rim"
        textures = {
            "axle": "block/wheel_iron",
            "wood": "block/wheel_wood_silt" if silted else "block/wheel_wood",
            "iron": "block/wheel_iron",
        }
        if silted:
            textures["algae"] = "block/wheel_algae"
        for key in rim_keys:
            textures[f"rim_{key}"] = f"block/{prefix}_{key}"

        cards: list[Card] = []
        # Full through axle (z=0..16, iron-wrapped square shaft).
        cards.extend(self._axle_cards(0.0, 16.0))
        # Central wooden hub collar banded with twin dark forged-iron hoops.
        cards.extend(
            self._box(
                "wood",
                3.8,
                3.8,
                2.0,
                12.2,
                12.2,
                14.0,
                faces="nsewud",
                shade_top=0.95,
                shade_end=0.89,
            )
        )
        for z0, z1 in ((2.1, 3.2), (12.8, 13.9)):
            cards.extend(
                self._box(
                    "iron",
                    3.6,
                    3.6,
                    z0,
                    12.4,
                    12.4,
                    z1,
                    faces="ewud",
                    shade_top=0.96,
                    shade_side=0.90,
                )
            )
        # Front (z=2.0..4.0) and back (z=12.0..14.0) double-sided wooden wheel rims.
        tile_bounds = {
            "bl": (8.0, 8.0, 24.0, 24.0),
            "br": (24.0, 8.0, 40.0, 24.0),
            "tl": (8.0, 24.0, 24.0, 40.0),
            "tr": (24.0, 24.0, 40.0, 40.0),
        }
        for rim_z0, rim_z1 in ((2.0, 4.0), (12.0, 14.0)):
            for z_pos, sh in ((rim_z0, 0.90), (rim_z1, 0.94)):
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
                                shade=(sh, sh),
                            )
                        )
            cards.extend(
                self._cylinder_band(
                    "iron", WHEEL_OUTER_R, rim_z0, rim_z1, 16, shade=0.90
                )
            )
            cards.extend(
                self._cylinder_band(
                    "wood", WHEEL_INNER_R, rim_z0, rim_z1, 12, shade=0.86
                )
            )
        # Six thick radial spokes supporting both front and rear rims.
        for i in range(WHEEL_SPOKES):
            ang = i * 360.0 / WHEEL_SPOKES
            for z0, z1 in ((2.3, 3.8), (12.2, 13.7)):
                cards.extend(
                    self._box(
                        "wood",
                        12.0,
                        6.8,
                        z0,
                        26.4,
                        9.2,
                        z1,
                        uv=(0, 0, 32, 10),
                        faces="nsud",
                        rotate=(0.0, 0.0, ang),
                        shade_top=0.96,
                        shade_end=0.91,
                    )
                )
        # Twelve thick wooden buckets spanning between the two rims (z=3.8..12.2).
        for i in range(WHEEL_BUCKETS):
            ang = i * 360.0 / WHEEL_BUCKETS
            # Radial sole/paddle board seated into inner rim (r=18.15..22.35).
            cards.extend(
                self._box(
                    "wood",
                    26.15,
                    7.4,
                    3.8,
                    30.35,
                    8.6,
                    12.2,
                    uv=(0, 0, 24, 16),
                    faces="nseud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.96,
                    shade_side=0.91,
                )
            )
            # Outer lip board curving each paddle into a deep water bucket.
            cards.extend(
                self._box(
                    "wood",
                    29.4,
                    8.6,
                    3.8,
                    30.45,
                    10.6,
                    12.2,
                    uv=(0, 0, 24, 12),
                    faces="nsud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.97,
                    shade_end=0.90,
                )
            )
            if silted:
                # Lush hanging green algae curtains and mud drapes wedged between buckets.
                for z_alg in (4.2, 8.0, 11.8):
                    cards.append(
                        self._card(
                            "algae",
                            (25.2, 3.6, z_alg),
                            (30.2, 8.4, z_alg),
                            (0, 0, SIZE, SIZE),
                            pivot=PIVOT,
                            rotate=(0.0, 0.0, ang + 15.0),
                            shade=(0.86, 0.96),
                        )
                    )
        return textures, cards

    def wheel_stream(self) -> tuple[dict[str, str], list[Card]]:
        """Build a 10-unit-wide falling water curtain (y=8 down to y=-24) flaring with foam."""
        textures = {
            "top": "block/wheel_stream_top",
            "fall": "block/wheel_stream_fall",
            "spray": "block/wheel_stream_spray",
        }
        cards: list[Card] = [
            # Crest spilling horizontally from the aqueduct lip into the drop.
            self._card(
                "top",
                (3.5, 8.0, 0.5),
                (12.5, 8.0, 9.0),
                (0, 0, SIZE, SIZE),
                shade=(0.98, 0.98),
            ),
            self._card(
                "top",
                (3.5, 6.8, 1.5),
                (12.5, 6.8, 10.2),
                (0, 0, SIZE, SIZE),
                shade=(0.93, 0.93),
            ),
            # Front and rear layered falling curtains curving smoothly downward.
            self._card(
                "fall",
                (3.0, -4.0, 9.2),
                (13.0, 7.6, 9.2),
                (0, 0, SIZE, SIZE),
                shade=(0.92, 0.98),
            ),
            self._card(
                "fall",
                (3.2, -4.0, 10.6),
                (12.8, 6.8, 10.6),
                (0, 0, SIZE, SIZE),
                shade=(0.88, 0.95),
            ),
            # Thin side water veils so the curtain has volume when viewed sideways.
            self._card(
                "fall",
                (3.2, -4.0, 8.8),
                (3.2, 7.2, 10.8),
                (0, 0, SIZE, SIZE),
                shade=(0.88, 0.94),
            ),
            self._card(
                "fall",
                (12.8, -4.0, 8.8),
                (12.8, 7.2, 10.8),
                (0, 0, SIZE, SIZE),
                shade=(0.88, 0.94),
            ),
            # Mid lower sheet flaring wider as water breaks apart.
            self._card(
                "fall",
                (2.4, -14.5, 9.6),
                (13.6, -3.5, 9.6),
                (0, 0, SIZE, SIZE),
                shade=(0.90, 0.95),
            ),
            self._card(
                "fall",
                (2.6, -14.5, 11.4),
                (13.4, -3.5, 11.4),
                (0, 0, SIZE, SIZE),
                shade=(0.86, 0.92),
            ),
            # Flared bottom splash & foam curtain down to y=-24.
            self._card(
                "spray",
                (1.8, -24.0, 9.8),
                (14.2, -13.5, 9.8),
                (0, 0, SIZE, SIZE),
                shade=(0.96, 0.92),
            ),
            self._card(
                "spray",
                (2.0, -24.0, 12.0),
                (14.0, -13.5, 12.0),
                (0, 0, SIZE, SIZE),
                shade=(0.90, 0.88),
            ),
            # Slight angled splash sheets catching light from the side.
            self._card(
                "spray",
                (2.2, -24.0, 8.8),
                (13.8, -14.0, 8.8),
                (0, 0, SIZE, SIZE),
                pivot=(8.0, -14.0, 8.8),
                rotate=(12.0, 0.0, 0.0),
                shade=(0.95, 0.91),
            ),
            self._card(
                "spray",
                (2.2, -24.0, 12.4),
                (13.8, -14.0, 12.4),
                (0, 0, SIZE, SIZE),
                pivot=(8.0, -14.0, 12.4),
                rotate=(-10.0, 0.0, 0.0),
                shade=(0.92, 0.89),
            ),
        ]
        return textures, cards

    def _iron_axle_cards(
        self, z0: float, z1: float, *, with_collars: bool = True
    ) -> list[Card]:
        """Build a rounded 8-sided forged-iron rod shaft (R=2.0 inside 4x4 hole) with collars."""
        cards = self._cylinder_band(
            "axle", 2.0, z0, z1, 8, uv_band=(0, 0, 32, 16), shade=0.93
        )
        if with_collars:
            for c0, c1 in ((2.0, 2.8), (13.2, 14.0)):
                if c0 >= z0 and c1 <= z1:
                    cards.extend(
                        self._cylinder_band(
                            "machined",
                            2.35,
                            c0,
                            c1,
                            8,
                            uv_band=(0, 0, 32, 8),
                            shade=0.98,
                        )
                    )
        return cards

    def iron_axle(self) -> tuple[dict[str, str], list[Card]]:
        """Build the round forged wrought-iron axle bar with raised machined shaft collars."""
        textures = {
            "axle": "block/iron_axle",
            "machined": "block/iron_machined",
        }
        return textures, self._iron_axle_cards(0.0, 16.0, with_collars=True)

    def iron_bevel(self) -> tuple[dict[str, str], list[Card]]:
        """Build the cast-iron 12-tooth bevel gear matching wooden bevel dimensions and phase."""
        textures = {
            "axle": "block/iron_axle",
            "cast": "block/iron_cast",
            "machined": "block/iron_machined",
            "disk": "block/iron_bevel_disk",
        }
        cards = self._iron_axle_cards(0.0, 2.2, with_collars=False)
        cards.append(
            self._card(
                "disk",
                (0.0, 0.0, 1.8),
                (16.0, 16.0, 1.8),
                (0, 0, DISK_PX, DISK_PX),
                shade=(0.91, 0.91),
            )
        )
        cards.append(
            self._card(
                "disk",
                (0.0, 0.0, 3.4),
                (16.0, 16.0, 3.4),
                (0, 0, DISK_PX, DISK_PX),
                shade=(0.95, 0.95),
            )
        )
        cards.extend(self._cylinder_band("machined", 5.2, 1.8, 3.4, 12, shade=0.94))
        for i in range(BEVEL_TEETH):
            ang = i * 360.0 / BEVEL_TEETH
            cards.extend(
                self._box(
                    "machined",
                    11.1,
                    7.45,
                    3.4,
                    13.5,
                    8.55,
                    5.5,
                    uv=(0, 0, 12, 12),
                    faces="sewud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.99,
                    shade_side=0.94,
                    shade_end=0.96,
                )
            )
        return textures, cards

    def iron_large_gear(
        self, rim_keys: tuple[str, ...]
    ) -> tuple[dict[str, str], list[Card]]:
        """Build the cast-iron 44-tooth large gear matching wooden pitch radius and tooth phase."""
        textures = {
            "axle": "block/iron_axle",
            "cast": "block/iron_cast",
            "machined": "block/iron_machined",
        }
        for key in rim_keys:
            textures[f"rim_{key}"] = f"block/iron_gear_rim_{key}"
        cards: list[Card] = []
        cards.extend(self._iron_axle_cards(0.0, 16.0, with_collars=False))
        cards.extend(
            self._box(
                "cast",
                4.0,
                4.0,
                5.2,
                12.0,
                12.0,
                10.8,
                faces="nsewud",
                shade_top=0.96,
                shade_end=0.91,
            )
        )
        cards.extend(
            self._box(
                "machined",
                3.85,
                3.85,
                5.6,
                12.15,
                12.15,
                6.5,
                faces="ewud",
                shade_top=0.99,
            )
        )
        cards.extend(
            self._box(
                "machined",
                3.85,
                3.85,
                9.5,
                12.15,
                12.15,
                10.4,
                faces="ewud",
                shade_top=0.99,
            )
        )
        for i in range(8):
            ang = i * 45.0
            cards.extend(
                self._box(
                    "cast",
                    11.8,
                    6.85,
                    6.7,
                    29.5,
                    9.15,
                    9.3,
                    uv=(0, 0, 32, 8),
                    faces="nsud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.97,
                    shade_end=0.92,
                )
            )
        tile_bounds = {
            "bl": (8.0, 8.0, 24.0, 24.0),
            "br": (24.0, 8.0, 40.0, 24.0),
            "tl": (8.0, 24.0, 24.0, 40.0),
            "tr": (24.0, 24.0, 40.0, 40.0),
        }
        for z_pos in (6.0, 10.0):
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
                            shade=(0.95, 0.95),
                        )
                    )
        cards.extend(
            self._cylinder_band("cast", LARGE_ROOT_R, 6.0, 10.0, 44, shade=0.90)
        )
        cards.extend(self._cylinder_band("cast", 21.0, 6.0, 10.0, 22, shade=0.87))
        r_start = LARGE_ROOT_R - 0.1
        for i in range(LARGE_TEETH):
            ang = i * 360.0 / LARGE_TEETH
            cards.extend(
                self._box(
                    "machined",
                    8.0 + r_start,
                    8.0 - LARGE_TOOTH_HALF_W,
                    6.15,
                    8.0 + LARGE_TIP_R,
                    8.0 + LARGE_TOOTH_HALF_W,
                    9.85,
                    uv=(0, 0, 12, 12),
                    faces="nseud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.99,
                    shade_side=0.95,
                    shade_end=0.93,
                )
            )
        return textures, cards

    def iron_pinion(self) -> tuple[dict[str, str], list[Card]]:
        """Build the cast-iron 8-tooth pinion matching wooden pinion radius and +22.5 deg phase."""
        textures = {
            "axle": "block/iron_axle",
            "cast": "block/iron_cast",
            "machined": "block/iron_machined",
            "disk": "block/iron_pinion_disk",
        }
        cards = self._iron_axle_cards(0.0, 16.0, with_collars=False)
        cards.append(
            self._card(
                "disk",
                (0.0, 0.0, 5.0),
                (16.0, 16.0, 5.0),
                (0, 0, DISK_PX, DISK_PX),
                shade=(0.94, 0.94),
            )
        )
        cards.append(
            self._card(
                "disk",
                (0.0, 0.0, 11.0),
                (16.0, 16.0, 11.0),
                (0, 0, DISK_PX, DISK_PX),
                shade=(0.94, 0.94),
            )
        )
        cards.extend(
            self._cylinder_band("cast", PINION_ROOT_R, 5.0, 11.0, 16, shade=0.90)
        )
        cards.extend(
            self._box(
                "machined", 5.7, 5.7, 4.3, 10.3, 10.3, 5.0, faces="ewud", shade_top=0.98
            )
        )
        cards.extend(
            self._box(
                "machined",
                5.7,
                5.7,
                11.0,
                10.3,
                10.3,
                11.7,
                faces="ewud",
                shade_top=0.98,
            )
        )
        for i in range(PINION_TEETH):
            ang = 22.5 + i * 360.0 / PINION_TEETH
            cards.extend(
                self._box(
                    "machined",
                    8.0 + PINION_ROOT_R - 0.1,
                    8.0 - PINION_TOOTH_HALF_W,
                    5.15,
                    8.0 + PINION_TIP_R,
                    8.0 + PINION_TOOTH_HALF_W,
                    10.85,
                    uv=(0, 0, 12, 16),
                    faces="nseud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.99,
                    shade_side=0.95,
                    shade_end=0.93,
                )
            )
        return textures, cards

    def iron_gearbox_half(self) -> tuple[dict[str, str], list[Card]]:
        """Build the north-half rotating shaft and 8-tooth gear for iron gearboxes."""
        textures = {
            "axle": "block/iron_axle",
            "cast": "block/iron_cast",
            "machined": "block/iron_machined",
            "disk": "block/iron_gearbox_disk",
        }
        cards = self._iron_axle_cards(0.0, 7.5, with_collars=False)
        cards.extend(
            self._box(
                "machined",
                5.4,
                5.4,
                1.2,
                10.6,
                10.6,
                2.6,
                faces="nsewud",
                shade_top=0.99,
                shade_end=0.94,
            )
        )
        for z_pos, sh in ((3.2, 0.91), (6.2, 0.96)):
            cards.append(
                self._card(
                    "disk",
                    (0.0, 0.0, z_pos),
                    (16.0, 16.0, z_pos),
                    (0, 0, DISK_PX, DISK_PX),
                    shade=(sh, sh),
                )
            )
        cards.extend(self._cylinder_band("cast", 3.1, 3.2, 6.2, 12, shade=0.90))
        for i in range(8):
            ang = i * 45.0
            cards.extend(
                self._box(
                    "machined",
                    10.9,
                    7.45,
                    3.35,
                    12.2,
                    8.55,
                    6.05,
                    uv=(0, 0, 10, 12),
                    faces="nseud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.99,
                    shade_side=0.95,
                    shade_end=0.92,
                )
            )
        return textures, cards

    def strand_steel(self) -> tuple[dict[str, str], list[Card]]:
        """Build a fine cool blue-grey steel chain strand (x=6..10, y=7.2..8.8, z=0..16, period 2)."""
        textures = {"steel": "block/steel_metal"}
        cards: list[Card] = []
        # Eight interlocking fine steel links across 16 units (2x denser than iron chain, still period 4).
        for k in range(8):
            z0 = k * 2.0
            # Flat wide link (z0+0.02..z0+1.28)
            cards.extend(
                self._box(
                    "steel",
                    6.1,
                    7.72,
                    z0 + 0.02,
                    6.65,
                    8.28,
                    z0 + 1.28,
                    uv=(0, 0, 8, 12),
                    faces="ewud",
                    shade_top=0.99,
                )
            )
            cards.extend(
                self._box(
                    "steel",
                    9.35,
                    7.72,
                    z0 + 0.02,
                    9.9,
                    8.28,
                    z0 + 1.28,
                    uv=(0, 0, 8, 12),
                    faces="ewud",
                    shade_top=0.99,
                )
            )
            cards.extend(
                self._box(
                    "steel",
                    6.65,
                    7.72,
                    z0 + 0.02,
                    9.35,
                    8.28,
                    z0 + 0.36,
                    uv=(0, 0, 14, 6),
                    faces="nsud",
                    shade_top=0.98,
                )
            )
            cards.extend(
                self._box(
                    "steel",
                    6.65,
                    7.72,
                    z0 + 0.94,
                    9.35,
                    8.28,
                    z0 + 1.28,
                    uv=(0, 0, 14, 6),
                    faces="nsud",
                    shade_top=0.98,
                )
            )
            # Upright narrow link (z0+0.78..z0+1.98)
            cards.extend(
                self._box(
                    "steel",
                    7.62,
                    8.42,
                    z0 + 0.78,
                    8.38,
                    8.78,
                    z0 + 1.98,
                    uv=(0, 0, 8, 12),
                    faces="ewud",
                    shade_top=1.0,
                )
            )
            cards.extend(
                self._box(
                    "steel",
                    7.62,
                    7.22,
                    z0 + 0.78,
                    8.38,
                    7.58,
                    z0 + 1.98,
                    uv=(0, 0, 8, 12),
                    faces="ewud",
                    shade_top=0.92,
                )
            )
            cards.extend(
                self._box(
                    "steel",
                    7.62,
                    7.58,
                    z0 + 0.78,
                    8.38,
                    8.42,
                    z0 + 1.08,
                    uv=(0, 0, 8, 8),
                    faces="nsew",
                    shade_side=0.95,
                )
            )
            cards.extend(
                self._box(
                    "steel",
                    7.62,
                    7.58,
                    z0 + 1.68,
                    8.38,
                    8.42,
                    z0 + 1.98,
                    uv=(0, 0, 8, 8),
                    faces="nsew",
                    shade_side=0.95,
                )
            )
        return textures, cards

    def ring_steel(self) -> tuple[dict[str, str], list[Card]]:
        """Build the wrapped R=6.3 fine steel chain loop spanning z=6..10."""
        textures = {
            "face": "block/steel_chain_ring",
            "steel": "block/steel_metal",
        }
        cards = self._ring_band("face", None, 6.3, 0.28, 24)
        for i in range(16):
            ang = i * 22.5
            cards.extend(
                self._box(
                    "steel",
                    14.08,
                    7.55,
                    7.45,
                    14.72,
                    8.45,
                    8.55,
                    uv=(0, 0, 10, 10),
                    faces="nseud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.99,
                    shade_side=0.94,
                )
            )
        return textures, cards

    def windmill_variant(
        self, sail_count: int, variant: str
    ) -> tuple[dict[str, str], list[Card]]:
        """Build the hub of a windmill with other sails, worn or below snow."""
        textures, cards = self._windmill(sail_count)
        # The hub of a windmill shows no cogs.
        del textures["cog"]
        if variant == "worn":
            textures |= {"wood": "block/wood_dry", "oak": "block/wood_dry"}
        for part in ("inner", "mid", "tip"):
            textures[f"sail_{part}"] = f"block/sail_{variant}_{part}"
        return textures, cards

    def worn_belt(
        self, belt: tuple[dict[str, str], list[Card]]
    ) -> tuple[dict[str, str], list[Card]]:
        """Fray the leather of a belt, whose shape stays the same."""
        _, cards = belt
        return {"face": "block/belt_worn", "edge": "block/belt_worn_edge"}, cards

    def pump_screw(self) -> tuple[dict[str, str], list[Card]]:
        """Build a 1-block Z-axis Archimedes screw completing exactly 1 full turn (z=0..16)."""
        textures = {
            "axle": "block/pump_wood",
            "blade": "block/pump_blade",
            "iron": "block/wheel_iron",
        }
        cards: list[Card] = []
        # Continuous central shaft along Z=0..16 with tight iron end collars at z=0 and z=16.
        cards.extend(
            self._cylinder_band(
                "axle", 1.6, 0.0, 16.0, 12, uv_band=(0, 0, 16, 32), shade=0.92
            )
        )
        cards.extend(
            self._cylinder_band(
                "iron", 1.68, 0.0, 0.9, 12, uv_band=(0, 0, 16, 8), shade=0.95
            )
        )
        cards.extend(
            self._cylinder_band(
                "iron", 1.68, 15.1, 16.0, 12, uv_band=(0, 0, 16, 8), shade=0.95
            )
        )

        steps = 24
        dtheta = math.tau / steps
        dz = 16.0 / steps
        lead_per_rad = 16.0 / math.tau
        # Two radial rings mimic true helicoid pitch twist from hub (r=1.55) to rim (r=5.6).
        rings = (
            (1.55, 3.65, 2.6),
            (3.55, 5.60, 4.58),
        )
        for i in range(steps):
            theta_deg = (i + 0.5) * 360.0 / steps
            z_mid = (i + 0.5) * dz
            for r0, r1, r_mid in rings:
                arc = r_mid * dtheta
                pitch_deg = math.degrees(math.atan2(lead_per_rad, r_mid))
                half_w = 0.62 * math.hypot(arc, dz)
                # Double-sided spaced upper/lower faces give sturdy blade thickness.
                for z_off, sh in ((-0.26, 0.88), (0.26, 0.97)):
                    cards.append(
                        self._helix_card(
                            "blade",
                            r0,
                            r1,
                            z_mid,
                            half_w,
                            theta_deg,
                            pitch_deg,
                            z_offset=z_off,
                            uv=(0, 0, 32, 16),
                            shade=(sh, sh),
                        )
                    )
            # Outer iron rim edge seals the leading edge of each helix segment.
            outer_pitch = math.degrees(math.atan2(lead_per_rad, 5.6))
            outer_half = 0.62 * math.hypot(5.6 * dtheta, dz)
            rot_edge = _mat_to_yxz_deg(
                _rot_z(math.radians(theta_deg)) @ _rot_x(math.radians(outer_pitch))
            )
            cards.append(
                self._card(
                    "iron",
                    (13.6, 8.0 - outer_half, z_mid - 0.30),
                    (13.6, 8.0 + outer_half, z_mid + 0.30),
                    (0, 0, 16, 12),
                    pivot=(8.0, 8.0, z_mid),
                    rotate=rot_edge,
                    shade=(0.94, 0.94),
                )
            )
        return textures, cards

    def press_screw(self) -> tuple[dict[str, str], list[Card]]:
        """Build the Z-axis heavy wooden press screw (z=0 top drive) and iron-strapped pressing plate."""
        textures = {
            "axle": "block/power_axle",
            "screw": "block/press_screw",
            "wood": "block/power_oak_dark",
            "iron": "block/iron_cast",
            "machined": "block/iron_machined",
        }
        cards: list[Card] = []
        # Top square drive shaft stub meeting overhead power shaft at z=0.
        cards.extend(self._axle_cards(0.0, 2.4))
        # Thick carved wooden screw core along z=2.2..11.8.
        cards.extend(
            self._cylinder_band(
                "screw", 1.85, 2.2, 11.8, 8, uv_band=(0, 0, 24, 32), shade=0.92
            )
        )
        # Bold helical wood screw thread (4 full turns over z=2.8..10.4).
        turns = 4
        steps = turns * 12
        z_start, z_end = 2.8, 10.4
        dz = (z_end - z_start) / steps
        dtheta = math.tau / 12.0
        lead_per_rad = (z_end - z_start) / (turns * math.tau)
        pitch_deg = math.degrees(math.atan2(lead_per_rad, 2.45))
        half_w = 0.62 * math.hypot(2.45 * dtheta, dz)
        for i in range(steps):
            theta_deg = (i + 0.5) * 30.0
            z_mid = z_start + (i + 0.5) * dz
            for z_off, sh in ((-0.26, 0.87), (0.26, 0.97)):
                cards.append(
                    self._helix_card(
                        "screw",
                        1.75,
                        3.1,
                        z_mid,
                        half_w,
                        theta_deg,
                        pitch_deg,
                        z_offset=z_off,
                        uv=(0, 0, 16, 10),
                        shade=(sh, sh),
                    )
                )
            rot_edge = _mat_to_yxz_deg(
                _rot_z(math.radians(theta_deg)) @ _rot_x(math.radians(pitch_deg))
            )
            cards.append(
                self._card(
                    "wood",
                    (11.1, 8.0 - half_w, z_mid - 0.30),
                    (11.1, 8.0 + half_w, z_mid + 0.30),
                    (0, 0, 16, 8),
                    pivot=(8.0, 8.0, z_mid),
                    rotate=rot_edge,
                    shade=(0.92, 0.92),
                )
            )
        # Forged-iron thrust collar boss above the pressing plate.
        cards.extend(self._cylinder_band("iron", 2.7, 10.6, 12.0, 8, shade=0.93))
        # Thick circular wooden pressing plate (R=3.95, fits inside press barrel walls [4..12]).
        for z_pos, sh in ((12.0, 0.95), (13.6, 0.88)):
            cards.append(
                self._card(
                    "iron" if z_pos == 12.0 else "wood",
                    (4.1, 4.1, z_pos),
                    (11.9, 11.9, z_pos),
                    (0, 0, SIZE, SIZE),
                    shade=(sh, sh),
                )
            )
        cards.extend(self._cylinder_band("iron", 3.9, 12.0, 13.6, 12, shade=0.91))
        # Crossed bright iron stiffening bars bolted across the top of the pressing plate.
        for ang in (0.0, 90.0):
            cards.extend(
                self._box(
                    "machined",
                    4.1,
                    7.45,
                    11.8,
                    11.9,
                    8.55,
                    12.1,
                    uv=(0, 0, 24, 8),
                    faces="nsu",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.98,
                )
            )
        return textures, cards

    def bellows_crank(self) -> tuple[dict[str, str], list[Card]]:
        """Build the E-W (drawn along Z) through crank shaft and eccentric pin for mill-bellows."""
        textures = {
            "axle": "block/iron_axle",
            "iron": "block/iron_cast",
            "machined": "block/iron_machined",
            "bronze": "block/power_bronze",
            "disk": "block/iron_gearbox_disk",
        }
        cards = self._iron_axle_cards(0.0, 16.0, with_collars=False)
        for z_pos, sh in ((6.6, 0.90), (9.4, 0.95)):
            cards.append(
                self._card(
                    "disk",
                    (0.0, 0.0, z_pos),
                    (16.0, 16.0, z_pos),
                    (0, 0, DISK_PX, DISK_PX),
                    shade=(sh, sh),
                )
            )
        cards.extend(self._cylinder_band("iron", 3.2, 6.6, 9.4, 12, shade=0.91))
        # Eccentric bronze wrist pin driving the vertical pushrod of bellows-board.
        cards.extend(
            self._box(
                "bronze",
                9.4,
                7.2,
                5.4,
                11.0,
                8.8,
                10.6,
                uv=(0, 0, 12, 16),
                faces="nsewud",
                shade_top=0.98,
                shade_side=0.93,
                shade_end=0.91,
            )
        )
        return textures, cards

    def bellows_board(self) -> tuple[dict[str, str], list[Card]]:
        """Build the moving upper bellows paddle and russet leather pleats at mid-stroke (+-2 travel)."""
        textures = {
            "wood": "block/bellows_wood",
            "hide": "block/bellows_hide",
            "iron": "block/iron_cast",
            "bronze": "block/power_bronze",
        }
        cards: list[Card] = []
        # Heavy upper oak paddle positioned at y=12..14 (travel +-2 => 10..12 low, 14..16 high).
        cards.extend(
            self._box(
                "wood",
                3.2,
                12.0,
                2.5,
                12.8,
                14.0,
                14.8,
                faces="nsewud",
                shade_top=0.99,
                shade_side=0.93,
                shade_end=0.89,
            )
        )
        # Forged iron counterweight strap across top of moving paddle.
        cards.extend(
            self._box(
                "iron",
                3.1,
                12.2,
                7.2,
                12.9,
                14.2,
                8.8,
                uv=(0, 0, 24, 10),
                faces="nsewud",
                shade_top=0.97,
                shade_side=0.91,
            )
        )
        # Vertical bronze-tipped pushrod dropping from paddle center down onto the eccentric crank.
        cards.extend(
            self._box(
                "iron",
                7.4,
                8.2,
                7.4,
                8.6,
                12.0,
                8.6,
                uv=(0, 0, 10, 24),
                faces="nsew",
                shade_side=0.94,
                shade_end=0.90,
            )
        )
        cards.extend(
            self._box(
                "bronze",
                7.1,
                7.9,
                7.1,
                8.9,
                8.8,
                8.9,
                uv=(0, 0, 10, 10),
                faces="nsewud",
                shade_top=0.98,
                shade_side=0.92,
            )
        )
        # Accordion-pleated leather rear chamber attached under the lid (overlaps fixed lower box at +2).
        cards.extend(
            self._box(
                "hide",
                3.8,
                4.8,
                9.8,
                12.2,
                12.0,
                14.2,
                uv=(0, 0, 32, 32),
                faces="nsewd",
                shade_side=0.90,
                shade_end=0.87,
            )
        )
        # Flaring middle pleat lip for crisp accordion silhouette.
        cards.extend(
            self._box(
                "hide",
                3.4,
                8.2,
                9.4,
                12.6,
                9.8,
                14.5,
                uv=(0, 0, 32, 16),
                faces="nsewud",
                shade_top=0.93,
                shade_side=0.90,
            )
        )
        # Front bellows neck connecting lid into wind chest at z=3..5.
        cards.extend(
            self._box(
                "hide",
                4.4,
                6.2,
                3.2,
                11.6,
                12.0,
                5.2,
                uv=(0, 0, 24, 24),
                faces="nsew",
                shade_side=0.90,
                shade_end=0.87,
            )
        )
        return textures, cards


def build(out: Output) -> None:
    """Collect waterworks textures, 8 block icons, and all animated card models."""
    painter = WaterworksPainter()
    wheel_rim_tiles = painter.wheel_rim_tiles(silted=False)
    wheel_rim_silt_tiles = painter.wheel_rim_tiles(silted=True)
    iron_gear_rim_tiles = painter.iron_gear_rim_tiles()
    sail_worn_tiles = painter.sail_worn_tiles()
    sail_snowy_tiles = painter.sail_snowy_tiles()

    out.paint(
        f"{TEXTURES}/block",
        "waterworks",
        {
            "wheel_wood": painter.wheel_wood,
            "wheel_wood_silt": painter.wheel_wood_silt,
            "wheel_iron": painter.wheel_iron,
            "wheel_algae": painter.wheel_algae,
            "wheel_stream_top": painter.wheel_stream_top,
            "wheel_stream_fall": painter.wheel_stream_fall,
            "wheel_stream_spray": painter.wheel_stream_spray,
            "iron_cast": painter.iron_cast,
            "iron_machined": painter.iron_machined,
            "iron_axle": painter.iron_axle,
            "iron_bearing_face": painter.iron_bearing_face,
            "iron_arrow_plate": painter.iron_arrow_plate,
            "iron_pinion_disk": painter.iron_pinion_disk,
            "iron_bevel_disk": painter.iron_bevel_disk,
            "iron_gearbox_disk": painter.iron_gearbox_disk,
            "steel_metal": painter.steel_metal,
            "steel_chain_ring": painter.steel_chain_ring,
            "wood_dry": painter.wood_dry,
            "bearing_dry_face": painter.bearing_dry_face,
            "iron_dry": painter.iron_dry,
            "iron_bearing_dry_face": painter.iron_bearing_dry_face,
            "belt_worn": painter.belt_worn,
            "belt_worn_edge": painter.belt_worn_edge,
            "pump_wood": painter.pump_wood,
            "pump_wet_wood": painter.pump_wet_wood,
            "pump_blade": painter.pump_blade,
            "press_barrel": painter.press_barrel,
            "press_screw": painter.press_screw,
            "hopper_wood": painter.hopper_wood,
            "chute_bed": painter.chute_bed,
        },
    )
    for key, tile in wheel_rim_tiles.items():
        out.picture(f"block/wheel_rim_{key}", tile)
    for key, tile in wheel_rim_silt_tiles.items():
        out.picture(f"block/wheel_rim_silt_{key}", tile)
    for key, tile in iron_gear_rim_tiles.items():
        out.picture(f"block/iron_gear_rim_{key}", tile)
    for key, tile in sail_worn_tiles.items():
        out.picture(f"block/sail_worn_{key}", tile)
    for key, tile in sail_snowy_tiles.items():
        out.picture(f"block/sail_snowy_{key}", tile)

    out.icons(WATERWORKS_BLOCK_ICONS, WATERWORKS_ICON_PALETTE)

    builder = WaterworksModelBuilder()
    wheel_keys = tuple(wheel_rim_tiles)
    wheel_silt_keys = tuple(wheel_rim_silt_tiles)
    iron_keys = tuple(iron_gear_rim_tiles)
    models: dict[str, Callable[[], tuple[dict[str, str], list[Card]]]] = {
        "power/water-wheel": lambda: builder.water_wheel(wheel_keys, silted=False),
        "power/water-wheel-silted": lambda: builder.water_wheel(
            wheel_silt_keys, silted=True
        ),
        "power/wheel-stream": builder.wheel_stream,
        "power/iron-axle": builder.iron_axle,
        "power/iron-bevel": builder.iron_bevel,
        "power/iron-large-gear": lambda: builder.iron_large_gear(iron_keys),
        "power/iron-pinion": builder.iron_pinion,
        "power/iron-gearbox-half": builder.iron_gearbox_half,
        "power/strand-steel": builder.strand_steel,
        "power/ring-steel": builder.ring_steel,
        "power/sails-4-worn": lambda: builder.windmill_variant(4, "worn"),
        "power/sails-8-worn": lambda: builder.windmill_variant(8, "worn"),
        "power/sails-4-snowy": lambda: builder.windmill_variant(4, "snowy"),
        "power/sails-8-snowy": lambda: builder.windmill_variant(8, "snowy"),
        "power/strand-belt-worn": lambda: builder.worn_belt(builder.strand_belt()),
        "power/ring-belt-worn": lambda: builder.worn_belt(builder.ring_belt()),
        "power/pump-screw": builder.pump_screw,
        "power/press-screw": builder.press_screw,
        "power/bellows-crank": builder.bellows_crank,
        "power/bellows-board": builder.bellows_board,
    }
    for name, make in models.items():
        textures, cards = make()
        builder.emit(out, name, textures, cards)
