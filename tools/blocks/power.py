"""Paint textures, icons, and rotating card models for wind power and wooden drives."""

from __future__ import annotations

import math
import random
from collections.abc import Callable

import numpy as np
from blocks.terrain import rock
from blocks.workbenches import (
    FLOUR_DUST,
    FLOUR_SHADE,
    OAK_DARK,
    OAK_LIT,
    OAK_MID,
    STONE_DARK,
)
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

# Darker oiled oak matching the spinning wheel rim for axles, rims, hubs, and drums.
DARK_OAK_LO: RGB = (68, 42, 22)
DARK_OAK_MID: RGB = (108, 70, 36)
DARK_OAK_HI: RGB = (144, 98, 52)

# Harder pale hornbeam/ash wood for gear cogs and windmill sail battens so teeth read clearly.
COG_LO: RGB = (114, 80, 44)
COG_MID: RGB = (160, 120, 72)
COG_HI: RGB = (194, 152, 96)

# Restrained aged bronze accents for hoops, collars, and the circular saw blade.
BRONZE_LO: RGB = (98, 70, 36)
BRONZE_MID: RGB = (148, 110, 54)
BRONZE_HI: RGB = (188, 148, 80)

# Matte forged charcoal-iron used sparingly for the brake band and bearing wear pin.
IRON_LO: RGB = (50, 48, 50)
IRON_MID: RGB = (76, 74, 74)
IRON_HI: RGB = (106, 102, 100)

# Unbleached off-white linen sailcloth with warm stitching and muted earthy patches.
SAIL_HI: RGB = (236, 226, 204)
SAIL_MID: RGB = (218, 206, 180)
SAIL_SHADE: RGB = (190, 176, 150)
SAIL_STITCH: RGB = (142, 126, 100)
SAIL_PATCH_A: RGB = (198, 184, 154)
SAIL_PATCH_B: RGB = (176, 160, 130)

# Shared palette for the eight power block inventory icons.
POWER_ICON_PALETTE: dict[str, RGB] = {
    "d": OAK_DARK,
    "o": OAK_MID,
    "l": OAK_LIT,
    "D": DARK_OAK_LO,
    "M": DARK_OAK_MID,
    "H": DARK_OAK_HI,
    "c": COG_LO,
    "C": COG_MID,
    "g": COG_HI,
    "b": BRONZE_LO,
    "B": BRONZE_MID,
    "y": BRONZE_HI,
    # Matte forged charcoal-iron with steel edge highlight for brake bands and levers.
    "i": IRON_LO,
    "I": IRON_MID,
    "j": (132, 130, 128),
    "k": (46, 37, 35),
    "s": SAIL_MID,
    "S": SAIL_HI,
}

# Sixteen-pixel inventory sprites scaled 2x with a dark outline by canvas.item_icon.
POWER_BLOCK_ICONS: dict[str, Sprite] = {
    # Diagonal square oak axle beam showing its end-grain cut face.
    "axle": (
        1,
        1,
        [
            "          DDll ",
            "         DMolld",
            "        DMolld ",
            "       DMolld  ",
            "      DMolld   ",
            "     DMolld    ",
            "    DMolld     ",
            "   DMolld      ",
            "  DMolld       ",
            " DMolld        ",
            " DMood         ",
            " DgCd          ",
            " DCCD          ",
            "  DD           ",
        ],
    ),
    # Standing oak A-frame bearing bracket with a large clear bronze-rimmed shaft hole.
    "bearing": (
        1,
        2,
        [
            "    llllll    ",
            "   loBBBBol   ",
            "  loB    Bol  ",
            "  loB    Bol  ",
            "  loB    Bol  ",
            "  looBBBBool  ",
            " llooDDDDooll ",
            " loooMMMMoool ",
            " looo    oool ",
            "loooo    ooool",
            "loooo    ooool",
            "DDDDD    DDDDD",
        ],
    ),
    # Open 12-edge timber frame enclosing two meshing bronze-rimmed bevel gears at 90 degrees.
    "angle_gear": (
        1,
        1,
        [
            "llllllllllllll",
            "lDDDDDDDDDDDDl",
            "lD cBBBBBBc Dl",
            "lD  gCMMCg  Dl",
            "lD   cMMc   Dl",
            "lD     c  yBDl",
            "lD     gCMBDl ",
            "lD      MMBDl ",
            "lD     gCMBDl ",
            "lD        yBDl",
            "lD          Dl",
            "lDDDDDDDDDDDDl",
            "dddddddddddddd",
        ],
    ),
    # Symmetrical dark-oak 8-tooth pinion gear with bright hornbeam cogs and open axle hub.
    "pinion": (
        1,
        1,
        [
            "    gg  gg    ",
            "    CC  CC    ",
            "  ggMMMMMMgg  ",
            "  CMMBBBBMMC  ",
            "ggMMB HH BMMgg",
            "CCMMB    BMMCC",
            "CCMMB    BMMCC",
            "ggMMB HH BMMgg",
            "  CMMBBBBMMC  ",
            "  DDMMMMMMDD  ",
            "    CC  CC    ",
            "    cc  cc    ",
        ],
    ),
    # Imposing spoked wooden wheel gear with prominent outer cogs and banded hub.
    "large_gear": (
        0,
        1,
        [
            "   g  g  g  g  ",
            "  gCMMMMMMMMCg ",
            " gCMM  MM  MMCg",
            "gCMM   MM   MMg",
            " CM    MM    MC",
            "gM  g  BB  g  M",
            "gMMMMMBHHBMMMMM",
            "gM  g  BB  g  M",
            " CM    MM    MC",
            "gCMM   MM   MMg",
            " cCMM  MM  MMC ",
            "  cDMMMMMMMMDc ",
            "   c  c  c  c  ",
        ],
    ),
    # Dual dog-clutch jaw discs with bright bronze hoops and an upright lever.
    "clutch": (
        1,
        1,
        [
            "          yy   ",
            "          yy   ",
            "         oo    ",
            "         oo    ",
            "   MM    MM    ",
            "  MBBM  MBBM   ",
            "DMyBByMMBByMMD ",
            "DMyBByggBByMMD ",
            "DMyBByMMBByMMD ",
            "  MBBM  MBBM   ",
            "   MM    MM    ",
            " llllllllllll  ",
            " dddddddddddd  ",
        ],
    ),
    # Heavy hooped brake drum wrapped with a highlighted iron band and side lever.
    "brake": (
        1,
        1,
        [
            "           jj  ",
            "          jI   ",
            "         II    ",
            "     jjjjjj    ",
            "   jjIIIIIIjj  ",
            "  jMBBMMMMBBMj ",
            "DMMByMMMMMMyBMD",
            "DMMByMMHHMMyBMD",
            "DMMByMMMMMMyBMD",
            "  DMBBMMMMBBMD ",
            "   DDMMMMMMDD  ",
            " llllllllllll  ",
            " dddddddddddd  ",
        ],
    ),
    # Four-spar symmetrical windmill cross hub with prominent bronze collar boss.
    "windmill_rotor": (
        1,
        1,
        [
            "      gC       ",
            "      gC       ",
            "      gC       ",
            "      lC       ",
            "      lC       ",
            "gggggBByBCCCCC ",
            "CCCCCByHyBggggg",
            "      BByB     ",
            "      Cl       ",
            "      Cl       ",
            "      Cc       ",
            "      Cc       ",
            "      cc       ",
        ],
    ),
}

# Center of rotation for every animated power model (in sixteenths of a block).
PIVOT: tuple[float, float, float] = (8.0, 8.0, 8.0)

# Pitch radii and tooth geometry matching center distance 32 (44:8 = 5.5:1).
LARGE_TEETH = 44
LARGE_ROOT_R = 25.5
LARGE_TIP_R = 27.5
LARGE_TOOTH_HALF_W = 0.75

PINION_TEETH = 8
PINION_ROOT_R = 3.8
PINION_TIP_R = 6.0
PINION_TOOTH_HALF_W = 0.75

BEVEL_TEETH = 12

# Split into a 64x64 quadrant (four 32x32 tiles) at 2 px/unit to stay within the 32x32 atlas limit.
LARGE_RIM_QUAD_PX = 64
LARGE_RIM_UNIT_SPAN = 32.0
# Sail cloth painted at 96x32 and sliced into three 32x32 tiles (inner, mid, tip).
SAIL_PX_W = 96
SAIL_PX_H = 32
SAIL_TILE_PX = 32
# Saw blade painted as one 32x32 quadrant at 4 px/unit and rotated four times.
SAW_QUAD_PX = 32
DISK_PX = 32


def _rot_x(angle: float) -> np.ndarray:
    """Build a 3x3 rotation matrix around the X axis."""
    c, s = math.cos(angle), math.sin(angle)
    return np.array([[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]])


def _rot_z(angle: float) -> np.ndarray:
    """Build a 3x3 rotation matrix around the Z axis."""
    c, s = math.cos(angle), math.sin(angle)
    return np.array([[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]])


def _mat_to_yxz_deg(matrix: np.ndarray) -> list[float]:
    """Decompose a rotation matrix into card.rs YXZ Euler angles [pitch, yaw, roll] in degrees."""
    # card.rs evaluates Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll) = Ry * Rx * Rz.
    sin_pitch = max(-1.0, min(1.0, -float(matrix[1, 2])))
    pitch = math.asin(sin_pitch)
    if abs(math.cos(pitch)) > 1e-6:
        yaw = math.atan2(float(matrix[0, 2]), float(matrix[2, 2]))
        roll = math.atan2(float(matrix[1, 0]), float(matrix[1, 1]))
    else:
        yaw = math.atan2(-float(matrix[2, 0]), float(matrix[0, 0]))
        roll = 0.0
    return [math.degrees(pitch), math.degrees(yaw), math.degrees(roll)]


def _sail_rotate(theta_deg: float, twist_deg: float) -> list[float]:
    """Compute exact YXZ angles that twist a sail around its mast before placing it at theta_deg."""
    target = _rot_z(math.radians(theta_deg)) @ _rot_x(math.radians(twist_deg))
    return _mat_to_yxz_deg(target)


class PowerPainter:
    """Paint medieval oak, hornbeam cog, bronze, sail linen, saw, and millstone textures."""

    def _timber(
        self,
        rng: random.Random,
        lo: RGB,
        mid: RGB,
        hi: RGB,
        *,
        horizontal: bool = False,
        pegs: tuple[tuple[int, int], ...] = (),
    ) -> Grid:
        """Paint crisp hand-hewn timber grain with optional wooden dowel pegs."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.2)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                along = x if horizontal else y
                across = y if horizontal else x
                val = 0.5 + 0.34 * field[y][x]
                col = blend_rgb(lo, mid, max(0.0, min(1.0, val * 1.15)))
                band = (across + (along // 8)) % 6
                if band == 0:
                    col = blend_rgb(col, lo, 0.38)
                elif band == 3:
                    col = blend_rgb(col, hi, 0.24)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        for px, py in pegs:
            paint_pixel(rows, px, py, lo)
            paint_pixel(rows, px + 1, py, shift(hi, -10))
            paint_pixel(rows, px, py + 1, lo)
            paint_pixel(rows, px + 1, py + 1, shift(mid, -12))
        return rows

    def oak(self, rng: random.Random) -> Grid:
        """Paint primary warm oak timber for static frames, bearings, and tables."""
        return self._timber(
            rng,
            OAK_DARK,
            OAK_MID,
            OAK_LIT,
            pegs=((4, 6), (26, 6), (4, 24), (26, 24)),
        )

    def oak_dark(self, rng: random.Random) -> Grid:
        """Paint darker oiled oak for shafts, hubs, rims, clutch discs, and levers."""
        return self._timber(
            rng,
            DARK_OAK_LO,
            DARK_OAK_MID,
            DARK_OAK_HI,
            pegs=((6, 8), (24, 22)),
        )

    def cog_wood(self, rng: random.Random) -> Grid:
        """Paint paler hard hornbeam/ash wood for gear teeth and sail battens."""
        return self._timber(rng, COG_LO, COG_MID, COG_HI, horizontal=True)

    def axle_wood(self, rng: random.Random) -> Grid:
        """Paint lengthwise shaft grain with subtle bronze-free dowel marks."""
        rows = self._timber(
            rng,
            DARK_OAK_LO,
            DARK_OAK_MID,
            DARK_OAK_HI,
            horizontal=True,
            pegs=((7, 14), (23, 16)),
        )
        # Subtle bevel highlight along the outer edges of the beam face.
        for x in range(SIZE):
            paint_pixel(rows, x, 0, shift(DARK_OAK_LO, rng.randint(-3, 3)))
            paint_pixel(rows, x, SIZE - 1, shift(DARK_OAK_HI, rng.randint(-4, 4)))
        return rows

    def bronze(self, rng: random.Random) -> Grid:
        """Paint muted aged bronze for small banding hoops, collars, and rivets."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = 0.5 + 0.35 * field[y][x]
                col = blend_rgb(BRONZE_LO, BRONZE_MID, max(0.0, min(1.0, val * 1.15)))
                if y % 8 in (1, 2):
                    col = blend_rgb(col, BRONZE_HI, 0.35)
                elif y % 8 == 0:
                    col = blend_rgb(col, BRONZE_LO, 0.42)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        for rx in (4, 12, 20, 28):
            paint_pixel(rows, rx, 15, BRONZE_HI)
            paint_pixel(rows, rx, 16, BRONZE_LO)
        return rows

    def iron(self, rng: random.Random) -> Grid:
        """Paint matte forged iron for brake friction bands and wear shoes."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = 0.5 + 0.35 * field[y][x]
                col = blend_rgb(IRON_LO, IRON_MID, max(0.0, min(1.0, val * 1.2)))
                if (x + y * 2) % 9 == 0:
                    col = blend_rgb(col, IRON_HI, 0.25)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def bearing_face(self, rng: random.Random) -> Grid:
        """Paint oak bearing face with a framed bronze bushing border for axle holes."""
        rows = self.oak(rng)
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                if edge <= 2:
                    col = BRONZE_HI if edge == 1 else BRONZE_LO
                    paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def _polar_jitter(self, r_key: int, a_key: int, span: int = 3) -> int:
        """Compute deterministic polar-symmetric jitter so rotated quadrant seams match identically."""
        hashed = (r_key * 73856093) ^ (a_key * 19349663)
        return (hashed % (span * 2 + 1)) - span

    def large_gear_rim_tiles(self) -> dict[str, Grid]:
        """Paint the first quadrant of the 44-tooth gear rim (64x64) and slice into non-empty 32x32 tiles."""
        quad = blank_canvas(LARGE_RIM_QUAD_PX, LARGE_RIM_QUAD_PX)
        scale = LARGE_RIM_QUAD_PX / LARGE_RIM_UNIT_SPAN  # 2.0 px per 1/16 block
        r_outer = LARGE_ROOT_R  # 25.5 units
        r_mid = 23.3
        r_inner = 21.0
        for row in range(LARGE_RIM_QUAD_PX):
            for col_i in range(LARGE_RIM_QUAD_PX):
                # World offsets from hub center (8, 8): +X right, +Y up.
                dx = (col_i + 0.5) / scale
                dy = (LARGE_RIM_QUAD_PX - 1 - row + 0.5) / scale
                r = math.hypot(dx, dy)
                if r < r_inner or r > r_outer:
                    continue
                ang = math.atan2(dy, dx)
                # Four-fold symmetric grain so 90-degree rotations join seamlessly.
                grain = math.sin(r * 1.15 + math.sin(ang * 4.0) * 0.45)
                if grain > 0.62:
                    col = blend_rgb(DARK_OAK_MID, DARK_OAK_HI, 0.72)
                elif grain < -0.62:
                    col = blend_rgb(DARK_OAK_MID, DARK_OAK_LO, 0.62)
                else:
                    col = DARK_OAK_MID
                # Staggered lap joints across 8 felloe segments (2 segments per 90-degree quadrant).
                joint_phase = (ang / math.tau * 8.0) % 1.0
                if r > r_mid:
                    joint_near = joint_phase < 0.035 or joint_phase > 0.965
                else:
                    shifted = (joint_phase + 0.5) % 1.0
                    joint_near = shifted < 0.035 or shifted > 0.965
                if abs(r - r_mid) < 0.325 or joint_near:
                    col = blend_rgb(col, DARK_OAK_LO, 0.72)
                if r > r_outer - 0.7 or r < r_inner + 0.7:
                    col = DARK_OAK_LO
                peg_r = r_outer - 1.5 if r > r_mid else r_inner + 1.5
                peg_phase = joint_phase if r > r_mid else (joint_phase + 0.5) % 1.0
                if abs(r - peg_r) < 0.55 and 0.07 < peg_phase < 0.12:
                    col = COG_MID
                jitter = self._polar_jitter(int(r * 2.0), int(ang * 96.0), span=3)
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

    def _round_disk(
        self,
        rng: random.Random,
        radius_px: float,
        lo: RGB,
        mid: RGB,
        hi: RGB,
        *,
        ring_color: tuple[RGB, float, float] | None = None,
        hole_px: float = 0.0,
        spokes: int = 0,
    ) -> Grid:
        """Paint a crisp pixel-art circular disc centered on a 32x32 sheet."""
        rows = blank_canvas(DISK_PX, DISK_PX)
        center = DISK_PX / 2.0
        for y in range(DISK_PX):
            for x in range(DISK_PX):
                dx, dy = x + 0.5 - center, y + 0.5 - center
                r = math.hypot(dx, dy)
                if r > radius_px or r < hole_px:
                    continue
                ang = math.atan2(dy, dx)
                grain = math.sin(r * 1.4 + math.cos(ang * 3.0) * 0.4)
                if r > radius_px - 1.2:
                    col = lo
                elif grain > 0.5:
                    col = hi
                elif grain < -0.5:
                    col = lo
                else:
                    col = mid
                if ring_color is not None:
                    r_col, r_lo, r_hi = ring_color
                    if r_lo <= r <= r_hi:
                        col = r_col
                if spokes > 0 and r < radius_px - 1.5:
                    spoke_wave = abs(math.sin(ang * spokes * 0.5))
                    if spoke_wave < 0.22:
                        col = blend_rgb(col, lo, 0.35)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def pinion_disk(self, rng: random.Random) -> Grid:
        """Paint the dark-oak body disk for the 8-tooth pinion gear with a bronze ring."""
        # 32 px covers [-8, 8] -> 2 px per unit; root radius 3.85 => 7.7 px.
        return self._round_disk(
            rng,
            radius_px=7.8,
            lo=DARK_OAK_LO,
            mid=DARK_OAK_MID,
            hi=DARK_OAK_HI,
            ring_color=(BRONZE_MID, 5.2, 6.2),
            spokes=4,
        )

    def bevel_disk(self, rng: random.Random) -> Grid:
        """Paint the backing cone disc for the 12-tooth bevel gear."""
        return self._round_disk(
            rng,
            radius_px=10.8,
            lo=DARK_OAK_LO,
            mid=DARK_OAK_MID,
            hi=DARK_OAK_HI,
            ring_color=(BRONZE_MID, 7.6, 8.8),
            spokes=6,
        )

    def clutch_disk(self, rng: random.Random) -> Grid:
        """Paint the banded dog-clutch jaw disc face."""
        return self._round_disk(
            rng,
            radius_px=10.5,
            lo=DARK_OAK_LO,
            mid=DARK_OAK_MID,
            hi=DARK_OAK_HI,
            ring_color=(BRONZE_MID, 8.6, 9.7),
            spokes=4,
        )

    def brake_disk(self, rng: random.Random) -> Grid:
        """Paint the oak end face of the friction brake drum with iron band rim."""
        return self._round_disk(
            rng,
            radius_px=10.2,
            lo=DARK_OAK_LO,
            mid=DARK_OAK_MID,
            hi=DARK_OAK_HI,
            ring_color=(IRON_MID, 8.5, 9.6),
            spokes=6,
        )

    def millstone_top(self, rng: random.Random) -> Grid:
        """Paint the circular dressed top face of the power millstone runner stone."""
        base = rock("andesite", rng)
        rows = blank_canvas(DISK_PX, DISK_PX)
        center = DISK_PX / 2.0
        radius_px = 13.0  # 32 px covers [-8, 8] -> diameter 13 units
        for y in range(DISK_PX):
            for x in range(DISK_PX):
                dx, dy = x + 0.5 - center, y + 0.5 - center
                r = math.hypot(dx, dy)
                if r > radius_px:
                    continue
                ang = math.atan2(dy, dx)
                col = color_at(base, x, y)
                if r < 3.6:
                    col = shift(STONE_DARK, -26)
                elif r < 5.2:
                    col = blend_rgb(col, BRONZE_MID, 0.5)
                elif r < 11.4:
                    furrow = math.sin(ang * 10.0 + r * 0.45)
                    if furrow < -0.62:
                        col = shift(col, -20)
                    elif furrow > 0.68:
                        col = blend_rgb(col, FLOUR_SHADE, 0.35)
                elif r > radius_px - 1.2:
                    col = shift(STONE_DARK, -12)
                if 10.0 < r < 12.2 and (x + y) % 3 == 0:
                    col = blend_rgb(col, FLOUR_DUST, 0.25)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def millstone_side(self, rng: random.Random) -> Grid:
        """Paint dressed stone millstone rim with a subtle iron hoop and flour dust."""
        rows = rock("andesite", rng)
        for y in range(SIZE):
            for x in range(SIZE):
                col = color_at(rows, x, y)
                if y in (12, 13, 19, 20):
                    col = blend_rgb(col, IRON_MID, 0.45)
                elif y >= 26:
                    dust = 0.55 if (x * 5 + y) % 4 < 2 else 0.22
                    col = blend_rgb(col, FLOUR_DUST, dust)
                elif y % 5 == 0 and x % 3 == 0:
                    col = shift(col, -12)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def sail_cloth(self, rng: random.Random) -> Grid:
        """Paint stretched cream linen windmill sailcloth with wood lattice, seams, and patches."""
        rows = blank_canvas(SAIL_PX_W, SAIL_PX_H)

        # Bevel the inner trailing corner so 8-sail blades never clip adjacent masts near the hub.
        # Sail spans R=10..56 (46 units -> 96 px) and chord y_rel=1..15 (14 units -> 32 px).
        def inside_sail(px: int, py: int) -> bool:
            r = 10.0 + (px + 0.5) / SAIL_PX_W * 46.0
            # Texture row 0 is top (high chord y_rel=15), row 31 is mast edge (y_rel=1).
            y_rel = 15.0 - (py + 0.5) / SAIL_PX_H * 14.0
            return y_rel <= max(1.5, r - 2.2)

        for y in range(SAIL_PX_H):
            for x in range(SAIL_PX_W):
                if not inside_sail(x, y):
                    continue
                # Subtle woven linen canvas grid.
                weave = (x + y) % 2 == 0
                slub = (x % 11 == 0 and y % 5 < 2) or (y % 9 == 0 and x % 4 < 2)
                col = (
                    SAIL_HI if (weave and slub) else (SAIL_MID if weave else SAIL_SHADE)
                )
                # Two subtle earthy repair patches so sails feel lived-in and handmade.
                if 20 <= x <= 32 and 7 <= y <= 16:
                    col = SAIL_PATCH_A
                    if x in (20, 32) or y in (7, 16):
                        col = SAIL_STITCH if (x + y) % 2 == 0 else SAIL_SHADE
                elif 62 <= x <= 71 and 18 <= y <= 26:
                    col = SAIL_PATCH_B
                    if x in (62, 71) or y in (18, 26):
                        col = SAIL_STITCH if (x + y) % 2 == 0 else SAIL_SHADE
                # Subtle horizontal seam lines between cloth panels.
                if x % 24 == 0 and x > 0:
                    col = blend_rgb(col, SAIL_STITCH, 0.55 if y % 2 == 0 else 0.22)
                # Outer border hemmed with rope stitching.
                if (
                    x in (0, 1, SAIL_PX_W - 2, SAIL_PX_W - 1)
                    or y in (0, 1, SAIL_PX_H - 2, SAIL_PX_H - 1)
                    or (y > 0 and not inside_sail(x, y - 2))
                ):
                    col = (
                        SAIL_STITCH
                        if (x + y) % 3 == 0
                        else blend_rgb(col, COG_LO, 0.35)
                    )
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))

        # Crisp wooden lattice bars overlaid along span (y) and ribs (x).
        for ry in (0, 10, 21, SAIL_PX_H - 2):
            for y in range(ry, min(SAIL_PX_H, ry + 2)):
                for x in range(SAIL_PX_W):
                    if not inside_sail(x, y):
                        continue
                    wood = COG_HI if y == ry else COG_LO
                    if x % 16 in (0, 1):
                        wood = DARK_OAK_LO
                    paint_pixel(rows, x, y, shift(wood, rng.randint(-3, 3)))
        for rx in range(0, SAIL_PX_W, 16):
            for x in range(rx, min(SAIL_PX_W, rx + 2)):
                for y in range(SAIL_PX_H):
                    if not inside_sail(x, y):
                        continue
                    wood = COG_MID if x == rx else COG_LO
                    paint_pixel(rows, x, y, shift(wood, rng.randint(-3, 3)))
        # Wooden spar edge along the diagonal inner bevel so the cutout looks framed.
        for y in range(SAIL_PX_H):
            for x in range(SAIL_PX_W):
                if inside_sail(x, y) and y >= 2 and not inside_sail(x, y - 2):
                    paint_pixel(rows, x, y, shift(COG_MID, rng.randint(-3, 3)))
        # Outer trailing edge bar for clean silhouette.
        for y in range(SAIL_PX_H):
            paint_pixel(rows, SAIL_PX_W - 1, y, COG_LO)
            paint_pixel(rows, SAIL_PX_W - 2, y, COG_MID)
        return rows

    def sail_cloth_tiles(self) -> dict[str, Grid]:
        """Paint the full 96x32 sailcloth canvas and slice into three continuous 32x32 tiles."""
        full = self.sail_cloth(random.Random("power:power_sail_cloth"))
        return {
            "inner": full[:, 0:SAIL_TILE_PX],
            "mid": full[:, SAIL_TILE_PX : SAIL_TILE_PX * 2],
            "tip": full[:, SAIL_TILE_PX * 2 : SAIL_TILE_PX * 3],
        }

    def saw_blade_quadrant(self, rng: random.Random) -> Grid:
        """Paint one 32x32 quadrant of the 24-tooth aged-bronze saw blade (6 teeth per 90 deg)."""
        del rng
        rows = blank_canvas(SAW_QUAD_PX, SAW_QUAD_PX)
        # 32 px covers [0, 8] units -> 4 px per unit; outer tip R=7.0 -> 28 px.
        teeth_per_quad = 6
        r_body = 24.0
        r_tip = 28.0
        bolt_x = math.cos(math.pi / 4.0) * 15.5
        bolt_y = math.sin(math.pi / 4.0) * 15.5
        for row in range(SAW_QUAD_PX):
            for col_i in range(SAW_QUAD_PX):
                # +X right, +Y up from hub center (8, 8).
                dx = col_i + 0.5
                dy = SAW_QUAD_PX - 1 - row + 0.5
                r = math.hypot(dx, dy)
                if r > r_tip:
                    continue
                ang = math.atan2(dy, dx)
                phase = (ang / (math.pi / 2.0) * teeth_per_quad) % 1.0
                tooth_r = r_body + (r_tip - r_body) * max(0.0, 1.0 - phase / 0.55)
                if r > tooth_r:
                    continue
                if r > r_body - 0.6:
                    col = BRONZE_HI if phase < 0.25 else BRONZE_MID
                elif r < 9.0:
                    col = DARK_OAK_MID if r < 6.5 else BRONZE_LO
                elif r < 11.5:
                    col = BRONZE_LO
                else:
                    ring = math.sin(r * 1.15)
                    col = (
                        BRONZE_MID
                        if ring > -0.2
                        else blend_rgb(BRONZE_LO, BRONZE_MID, 0.5)
                    )
                    # Center one rivet at 45 deg inside each quadrant so seams stay clear.
                    if math.hypot(dx - bolt_x, dy - bolt_y) < 1.3:
                        col = BRONZE_HI
                jitter = self._polar_jitter(int(r), int(ang * 96.0), span=3)
                paint_pixel(rows, col_i, row, shift(col, jitter))
        return rows


class PowerModelBuilder:
    """Assemble Z-axis rotating card models for every moving power component."""

    def _card(
        self,
        texture: str,
        low: tuple[float, float, float],
        high: tuple[float, float, float],
        uv: tuple[int, int, int, int],
        *,
        pivot: tuple[float, float, float] = PIVOT,
        rotate: tuple[float, float, float] | list[float] = (0.0, 0.0, 0.0),
        shade: tuple[float, float] = (0.94, 0.94),
    ) -> Card:
        """Create one double-sided non-directionally shaded model card."""
        return {
            "texture": texture,
            "from": list(low),
            "to": list(high),
            "uv": list(uv),
            "pivot": list(pivot),
            "rotate": list(rotate),
            "shade": list(shade),
        }

    def _box(
        self,
        texture: str,
        x0: float,
        y0: float,
        z0: float,
        x1: float,
        y1: float,
        z1: float,
        *,
        uv: tuple[int, int, int, int] = (0, 0, 32, 32),
        faces: str = "nsewud",
        pivot: tuple[float, float, float] = PIVOT,
        rotate: tuple[float, float, float] | list[float] = (0.0, 0.0, 0.0),
        shade_top: float = 0.98,
        shade_side: float = 0.93,
        shade_end: float = 0.89,
    ) -> list[Card]:
        """Build up to six flat cards forming a closed or open box, optionally rotated."""
        out: list[Card] = []
        if "n" in faces:
            out.append(
                self._card(
                    texture,
                    (x0, y0, z0),
                    (x1, y1, z0),
                    uv,
                    pivot=pivot,
                    rotate=rotate,
                    shade=(shade_end, shade_end),
                )
            )
        if "s" in faces:
            out.append(
                self._card(
                    texture,
                    (x0, y0, z1),
                    (x1, y1, z1),
                    uv,
                    pivot=pivot,
                    rotate=rotate,
                    shade=(shade_end, shade_end),
                )
            )
        if "w" in faces:
            out.append(
                self._card(
                    texture,
                    (x0, y0, z0),
                    (x0, y1, z1),
                    uv,
                    pivot=pivot,
                    rotate=rotate,
                    shade=(shade_side, shade_side),
                )
            )
        if "e" in faces:
            out.append(
                self._card(
                    texture,
                    (x1, y0, z0),
                    (x1, y1, z1),
                    uv,
                    pivot=pivot,
                    rotate=rotate,
                    shade=(shade_side, shade_side),
                )
            )
        if "u" in faces:
            out.append(
                self._card(
                    texture,
                    (x0, y1, z0),
                    (x1, y1, z1),
                    uv,
                    pivot=pivot,
                    rotate=rotate,
                    shade=(shade_top, shade_top),
                )
            )
        if "d" in faces:
            out.append(
                self._card(
                    texture,
                    (x0, y0, z0),
                    (x1, y0, z1),
                    uv,
                    pivot=pivot,
                    rotate=rotate,
                    shade=(shade_side, shade_side),
                )
            )
        return out

    def _cylinder_band(
        self,
        texture: str,
        radius: float,
        z0: float,
        z1: float,
        segments: int,
        *,
        uv_band: tuple[int, int, int, int] = (0, 0, 32, 8),
        shade: float = 0.90,
        phase_deg: float = 0.0,
    ) -> list[Card]:
        """Build a polygonal cylindrical band around (8, 8) along Z from z0 to z1."""
        # Chord width spans vertex to vertex so adjacent facets meet tightly without gaps.
        half_w = radius * math.tan(math.pi / segments)
        cards: list[Card] = []
        for i in range(segments):
            ang = phase_deg + i * 360.0 / segments
            cards.append(
                self._card(
                    texture,
                    (8.0 + radius, 8.0 - half_w, z0),
                    (8.0 + radius, 8.0 + half_w, z1),
                    uv_band,
                    pivot=PIVOT,
                    rotate=(0.0, 0.0, ang),
                    shade=(shade, shade),
                )
            )
        return cards

    def _axle_cards(self, z0: float, z1: float, texture: str = "axle") -> list[Card]:
        """Return an open-ended 4x4 square shaft along Z centered at (8, 8)."""
        return self._box(texture, 6.0, 6.0, z0, 10.0, 10.0, z1, faces="ewud")

    def axle(self) -> tuple[dict[str, str], list[Card]]:
        """Build the plain 4x4 open-ended oak axle from z=0 to z=16."""
        return {"axle": "block/power_axle"}, self._axle_cards(0.0, 16.0)

    def bevel(self) -> tuple[dict[str, str], list[Card]]:
        """Build the 12-tooth bevel gear hugging the north face (z=0..6)."""
        textures = {
            "axle": "block/power_axle",
            "wood": "block/power_oak_dark",
            "cog": "block/power_cog",
            "bronze": "block/power_bronze",
            "disk": "block/power_bevel_disk",
        }
        cards: list[Card] = []
        # Short north axle stub leaving the north end open.
        cards.extend(self._axle_cards(0.0, 2.2))
        # Conical backing disk at z=1.8..3.4 (R=5.3).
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
                shade=(0.94, 0.94),
            )
        )
        cards.extend(self._cylinder_band("bronze", 5.2, 1.8, 3.4, 12, shade=0.92))
        # 12 bevel teeth centered strictly at 0, 30, 60, ... degrees, reaching z=5.5, tip R=5.5.
        for i in range(BEVEL_TEETH):
            ang = i * 360.0 / BEVEL_TEETH
            cards.extend(
                self._box(
                    "cog",
                    11.1,
                    7.45,
                    3.4,
                    13.5,
                    8.55,
                    5.5,
                    uv=(0, 0, 12, 12),
                    faces="sewud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.98,
                    shade_side=0.92,
                    shade_end=0.95,
                )
            )
        return textures, cards

    def large_gear(
        self, rim_keys: tuple[str, ...]
    ) -> tuple[dict[str, str], list[Card]]:
        """Build the 44-tooth timber large gear (tip R=27.5, root R=25.5, pitch R=27.08)."""
        textures = {
            "axle": "block/power_axle",
            "wood": "block/power_oak_dark",
            "cog": "block/power_cog",
            "bronze": "block/power_bronze",
        }
        for key in rim_keys:
            textures[f"rim_{key}"] = f"block/power_large_gear_rim_{key}"
        cards: list[Card] = []
        # Full through axle (z=0..16, open ends).
        cards.extend(self._axle_cards(0.0, 16.0))
        # Central reinforced square hub collar with bronze hoop bands.
        cards.extend(
            self._box(
                "wood",
                4.0,
                4.0,
                5.2,
                12.0,
                12.0,
                10.8,
                faces="nsewud",
                shade_top=0.95,
                shade_end=0.90,
            )
        )
        cards.extend(
            self._box(
                "bronze",
                3.85,
                3.85,
                5.6,
                12.15,
                12.15,
                6.5,
                faces="ewud",
                shade_top=0.97,
            )
        )
        cards.extend(
            self._box(
                "bronze",
                3.85,
                3.85,
                9.5,
                12.15,
                12.15,
                10.4,
                faces="ewud",
                shade_top=0.97,
            )
        )
        # Eight heavy radial oak spokes spanning from hub collar to inner rim.
        for i in range(8):
            ang = i * 45.0
            cards.extend(
                self._box(
                    "wood",
                    11.8,
                    6.85,
                    6.7,
                    29.5,
                    9.15,
                    9.3,
                    uv=(0, 0, 32, 8),
                    faces="nsud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.96,
                    shade_end=0.92,
                )
            )
        # Double-felloe oak rim front/back assembled from 32x32 quadrant tiles rotated 0/90/180/270.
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
                            shade=(0.93, 0.93),
                        )
                    )
        # Smooth outer root band (44 segments) and inner felloe band (22 segments).
        cards.extend(
            self._cylinder_band("wood", LARGE_ROOT_R, 6.0, 10.0, 44, shade=0.89)
        )
        cards.extend(self._cylinder_band("wood", 21.0, 6.0, 10.0, 22, shade=0.87))
        # 44 hard hornbeam cog teeth centered at 0, 8.1818, 16.3636, ... degrees.
        # Slightly inset along Z (6.15..9.85) so they avoid z-fighting with the rim faces.
        r_start = LARGE_ROOT_R - 0.1
        r_end = LARGE_TIP_R
        for i in range(LARGE_TEETH):
            ang = i * 360.0 / LARGE_TEETH
            cards.extend(
                self._box(
                    "cog",
                    8.0 + r_start,
                    8.0 - LARGE_TOOTH_HALF_W,
                    6.15,
                    8.0 + r_end,
                    8.0 + LARGE_TOOTH_HALF_W,
                    9.85,
                    uv=(0, 0, 12, 12),
                    faces="nseud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.98,
                    shade_side=0.94,
                    shade_end=0.92,
                )
            )
        return textures, cards

    def pinion(self) -> tuple[dict[str, str], list[Card]]:
        """Build the 8-tooth pinion gear (pitch R=4.92, tip R=6.0, root R=3.8, phase +22.5 deg)."""
        textures = {
            "axle": "block/power_axle",
            "wood": "block/power_oak_dark",
            "cog": "block/power_cog",
            "bronze": "block/power_bronze",
            "disk": "block/power_pinion_disk",
        }
        cards: list[Card] = []
        # Full through axle (z=0..16, open ends).
        cards.extend(self._axle_cards(0.0, 16.0))
        # Body disks at z=5.0 and z=11.0 (R=3.9).
        cards.append(
            self._card(
                "disk",
                (0.0, 0.0, 5.0),
                (16.0, 16.0, 5.0),
                (0, 0, DISK_PX, DISK_PX),
                shade=(0.93, 0.93),
            )
        )
        cards.append(
            self._card(
                "disk",
                (0.0, 0.0, 11.0),
                (16.0, 16.0, 11.0),
                (0, 0, DISK_PX, DISK_PX),
                shade=(0.93, 0.93),
            )
        )
        cards.extend(
            self._cylinder_band("wood", PINION_ROOT_R, 5.0, 11.0, 16, shade=0.89)
        )
        # Narrow bronze collars hugging the shaft on either side of the pinion body.
        cards.extend(
            self._box(
                "bronze", 5.7, 5.7, 4.3, 10.3, 10.3, 5.0, faces="ewud", shade_top=0.96
            )
        )
        cards.extend(
            self._box(
                "bronze", 5.7, 5.7, 11.0, 10.3, 10.3, 11.7, faces="ewud", shade_top=0.96
            )
        )
        # 8 teeth centered at 22.5, 67.5, ... so 0/90/180/270 deg are tooth valleys.
        for i in range(PINION_TEETH):
            ang = 22.5 + i * 360.0 / PINION_TEETH
            cards.extend(
                self._box(
                    "cog",
                    8.0 + PINION_ROOT_R - 0.1,
                    8.0 - PINION_TOOTH_HALF_W,
                    5.15,
                    8.0 + PINION_TIP_R,
                    8.0 + PINION_TOOTH_HALF_W,
                    10.85,
                    uv=(0, 0, 12, 16),
                    faces="nseud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.98,
                    shade_side=0.94,
                    shade_end=0.92,
                )
            )
        return textures, cards

    def _clutch_half(
        self, z_back: float, z_face: float, jaw_dir: float, phase_deg: float
    ) -> list[Card]:
        """Build one dog-clutch disc with four protruding mating jaws."""
        z_lo, z_hi = min(z_back, z_face), max(z_back, z_face)
        j0, j1 = sorted((z_face, z_face + jaw_dir * 1.15))
        cards: list[Card] = [
            self._card(
                "disk",
                (0.0, 0.0, z_lo),
                (16.0, 16.0, z_lo),
                (0, 0, DISK_PX, DISK_PX),
                shade=(0.91, 0.91),
            ),
            self._card(
                "disk",
                (0.0, 0.0, z_hi),
                (16.0, 16.0, z_hi),
                (0, 0, DISK_PX, DISK_PX),
                shade=(0.94, 0.94),
            ),
        ]
        cards.extend(self._cylinder_band("bronze", 5.25, z_lo, z_hi, 12, shade=0.93))
        for i in range(4):
            ang = phase_deg + i * 90.0
            cards.extend(
                self._box(
                    "cog",
                    10.6,
                    7.1,
                    j0,
                    12.6,
                    8.9,
                    j1,
                    uv=(0, 0, 10, 10),
                    faces="nsewud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.98,
                    shade_end=0.92,
                )
            )
        return cards

    def clutch(self) -> tuple[dict[str, str], list[Card]]:
        """Build the engaged dog clutch with both interleaved discs and through shaft."""
        textures = {
            "axle": "block/power_axle",
            "cog": "block/power_cog",
            "bronze": "block/power_bronze",
            "disk": "block/power_clutch_disk",
        }
        cards = self._axle_cards(0.0, 16.0)
        cards.extend(self._clutch_half(4.0, 7.2, +1.0, 0.0))
        cards.extend(self._clutch_half(12.0, 8.8, -1.0, 45.0))
        return textures, cards

    def clutch_open(self) -> tuple[dict[str, str], list[Card]]:
        """Build only the rotating north half (z=0..7) of the disengaged dog clutch."""
        textures = {
            "axle": "block/power_axle",
            "cog": "block/power_cog",
            "bronze": "block/power_bronze",
            "disk": "block/power_clutch_disk",
        }
        cards = self._axle_cards(0.0, 4.0)
        cards.extend(self._clutch_half(3.8, 5.85, +1.0, 0.0))
        return textures, cards

    def brake(self) -> tuple[dict[str, str], list[Card]]:
        """Build the through shaft with a heavy hooped friction brake drum (R~5.0, z=5..11)."""
        textures = {
            "axle": "block/power_axle",
            "wood": "block/power_oak_dark",
            "iron": "block/power_iron",
            "disk": "block/power_brake_disk",
        }
        cards = self._axle_cards(0.0, 16.0)
        cards.append(
            self._card(
                "disk",
                (0.0, 0.0, 5.0),
                (16.0, 16.0, 5.0),
                (0, 0, DISK_PX, DISK_PX),
                shade=(0.91, 0.91),
            )
        )
        cards.append(
            self._card(
                "disk",
                (0.0, 0.0, 11.0),
                (16.0, 16.0, 11.0),
                (0, 0, DISK_PX, DISK_PX),
                shade=(0.91, 0.91),
            )
        )
        cards.extend(self._cylinder_band("wood", 5.0, 5.0, 11.0, 12, shade=0.89))
        cards.extend(self._cylinder_band("iron", 5.15, 5.3, 6.2, 12, shade=0.94))
        cards.extend(self._cylinder_band("iron", 5.15, 9.8, 10.7, 12, shade=0.94))
        return textures, cards

    def _windmill(self, sail_count: int) -> tuple[dict[str, str], list[Card]]:
        """Build the windmill hub (z=0..14), four or eight spars, and twisted linen sails."""
        textures = {
            "axle": "block/power_axle",
            "wood": "block/power_oak_dark",
            "oak": "block/power_oak",
            "cog": "block/power_cog",
            "bronze": "block/power_bronze",
            "sail_inner": "block/power_sail_cloth_inner",
            "sail_mid": "block/power_sail_cloth_mid",
            "sail_tip": "block/power_sail_cloth_tip",
        }
        cards: list[Card] = []
        # Rear hub shaft connecting to the drive axle at z=0.
        cards.extend(self._axle_cards(0.0, 6.0))
        # Tapered stepped timber hub boss (z=5.5..14.0) with bronze collars.
        cards.extend(
            self._box(
                "wood",
                3.5,
                3.5,
                5.5,
                12.5,
                12.5,
                9.5,
                faces="nsewud",
                shade_top=0.95,
                shade_end=0.90,
            )
        )
        cards.extend(
            self._box(
                "bronze", 3.3, 3.3, 8.6, 12.7, 12.7, 9.6, faces="ewud", shade_top=0.97
            )
        )
        cards.extend(
            self._box(
                "wood",
                2.8,
                2.8,
                9.5,
                13.2,
                13.2,
                13.5,
                faces="nsewud",
                shade_top=0.96,
                shade_end=0.91,
            )
        )
        cards.extend(
            self._box(
                "bronze",
                4.2,
                4.2,
                13.5,
                11.8,
                11.8,
                14.3,
                faces="sewud",
                shade_top=0.98,
                shade_end=0.95,
            )
        )
        # Main four cross spars (0, 90, 180, 270) plus optional diagonal spars for 8 sails.
        angles = [0.0, 90.0, 180.0, 270.0]
        if sail_count == 8:
            angles = [i * 45.0 for i in range(8)]
        for ang in angles:
            # Inner mast beam running out from hub (R=3..56).
            cards.extend(
                self._box(
                    "oak",
                    11.0,
                    6.9,
                    10.6,
                    64.0,
                    9.1,
                    13.2,
                    uv=(0, 0, 32, 8),
                    faces="nsewud",
                    rotate=(0.0, 0.0, ang),
                    shade_top=0.97,
                    shade_side=0.93,
                    shade_end=0.90,
                )
            )
            if sail_count > 0:
                # Three stitched 32x32 cloth tiles per sail share the exact same pivot and 12-deg twist.
                rot = _sail_rotate(ang, 12.0)
                seg_len = 46.0 / 3.0
                segments = (
                    ("sail_inner", 18.0, 18.0 + seg_len),
                    ("sail_mid", 18.0 + seg_len, 18.0 + seg_len * 2.0),
                    ("sail_tip", 18.0 + seg_len * 2.0, 64.0),
                )
                for z_off, sh in ((11.75, 0.94), (12.05, 0.97)):
                    for tex_key, x0, x1 in segments:
                        cards.append(
                            self._card(
                                tex_key,
                                (x0, 9.0, z_off),
                                (x1, 23.0, z_off),
                                (0, 0, SAIL_TILE_PX, SAIL_PX_H),
                                pivot=PIVOT,
                                rotate=rot,
                                shade=(sh, sh),
                            )
                        )
        return textures, cards

    def hub(self) -> tuple[dict[str, str], list[Card]]:
        """Build the bare windmill hub and four un-clothed masts."""
        return self._windmill(0)

    def sails_4(self) -> tuple[dict[str, str], list[Card]]:
        """Build the four-sail windmill rotor assembly."""
        return self._windmill(4)

    def sails_8(self) -> tuple[dict[str, str], list[Card]]:
        """Build the eight-sail windmill rotor assembly."""
        return self._windmill(8)

    def runner(self) -> tuple[dict[str, str], list[Card]]:
        """Build the millstone runner stone (z=5..10, D=13) and top drive shaft (z=0..5)."""
        textures = {
            "axle": "block/power_axle",
            "bronze": "block/power_bronze",
            "top": "block/power_millstone_top",
            "side": "block/power_millstone_side",
        }
        cards: list[Card] = []
        # Vertical axle stub (north end z=0 ends up at top when mounted upright).
        cards.extend(self._axle_cards(0.0, 5.0))
        # Bronze rynd collar binding shaft to runner stone top.
        cards.extend(
            self._box(
                "bronze", 5.2, 5.2, 4.1, 10.8, 10.8, 5.1, faces="newud", shade_top=0.97
            )
        )
        # Upper and lower dressed stone circular faces (diameter 13).
        cards.append(
            self._card(
                "top",
                (0.0, 0.0, 5.0),
                (16.0, 16.0, 5.0),
                (0, 0, DISK_PX, DISK_PX),
                shade=(0.96, 0.96),
            )
        )
        cards.append(
            self._card(
                "top",
                (0.0, 0.0, 10.0),
                (16.0, 16.0, 10.0),
                (0, 0, DISK_PX, DISK_PX),
                shade=(0.88, 0.88),
            )
        )
        # 16-sided stone drum wall (R=6.5, z=5..10).
        cards.extend(
            self._cylinder_band(
                "side", 6.5, 5.0, 10.0, 16, uv_band=(0, 0, 16, 16), shade=0.91
            )
        )
        return textures, cards

    def saw_blade(self) -> tuple[dict[str, str], list[Card]]:
        """Build the aged-bronze circular saw blade (R=7 at z=8) from four rotated 32x32 quadrants."""
        textures = {
            "axle": "block/power_axle",
            "bronze": "block/power_bronze",
            "blade": "block/power_saw_blade_q",
        }
        cards = self._axle_cards(0.0, 16.0)
        # Hub clamping flanges hugging the blade at z=7.0..7.7 and 8.3..9.0.
        cards.extend(
            self._box(
                "bronze", 5.4, 5.4, 6.9, 10.6, 10.6, 7.65, faces="newud", shade_top=0.96
            )
        )
        cards.extend(
            self._box(
                "bronze", 5.4, 5.4, 8.35, 10.6, 10.6, 9.1, faces="sewud", shade_top=0.96
            )
        )
        # Three closely stacked layers of four 90-degree quadrant tiles give realistic thickness.
        for z_pos, sh in ((7.75, 0.91), (8.0, 0.96), (8.25, 0.91)):
            for roll in (0.0, 90.0, 180.0, 270.0):
                cards.append(
                    self._card(
                        "blade",
                        (8.0, 8.0, z_pos),
                        (16.0, 16.0, z_pos),
                        (0, 0, SAW_QUAD_PX, SAW_QUAD_PX),
                        pivot=PIVOT,
                        rotate=(0.0, 0.0, roll),
                        shade=(sh, sh),
                    )
                )
        return textures, cards


def build(out: Output) -> None:
    """Collect power block textures, block icons, and all twelve animated card models."""
    painter = PowerPainter()
    rim_tiles = painter.large_gear_rim_tiles()
    sail_tiles = painter.sail_cloth_tiles()
    out.paint(
        f"{TEXTURES}/block",
        "power",
        {
            "power_oak": painter.oak,
            "power_oak_dark": painter.oak_dark,
            "power_cog": painter.cog_wood,
            "power_axle": painter.axle_wood,
            "power_bronze": painter.bronze,
            "power_iron": painter.iron,
            "power_bearing_face": painter.bearing_face,
            "power_pinion_disk": painter.pinion_disk,
            "power_bevel_disk": painter.bevel_disk,
            "power_clutch_disk": painter.clutch_disk,
            "power_brake_disk": painter.brake_disk,
            "power_millstone_top": painter.millstone_top,
            "power_millstone_side": painter.millstone_side,
            "power_saw_blade_q": painter.saw_blade_quadrant,
        },
    )
    for key, tile in rim_tiles.items():
        out.picture(f"block/power_large_gear_rim_{key}", tile)
    for key, tile in sail_tiles.items():
        out.picture(f"block/power_sail_cloth_{key}", tile)
    out.icons(POWER_BLOCK_ICONS, POWER_ICON_PALETTE)
    builder = PowerModelBuilder()
    rim_keys = tuple(rim_tiles)
    models: dict[str, Callable[[], tuple[dict[str, str], list[Card]]]] = {
        "power/axle": builder.axle,
        "power/bevel": builder.bevel,
        "power/large-gear": lambda: builder.large_gear(rim_keys),
        "power/pinion": builder.pinion,
        "power/clutch": builder.clutch,
        "power/clutch-open": builder.clutch_open,
        "power/brake": builder.brake,
        "power/hub": builder.hub,
        "power/sails-4": builder.sails_4,
        "power/sails-8": builder.sails_8,
        "power/runner": builder.runner,
        "power/saw-blade": builder.saw_blade,
    }
    for name, make in models.items():
        textures, cards = make()
        out.model(name, textures, cards)
