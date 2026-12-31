"""Paint the clothes and the armor that the traveler can wear, on the same sheet as the skin.

A coat takes the trunk down to its belt, the skirt around hips and thighs, and the arms down to the
wrists. Trousers take everything from there to the boots. So no garment depends on another one.
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence
from math import sin

from canvas import RGB, Grid
from common import Output
from items.bronze import BRONZE_RAMPS
from items.metal import COPPER_RAMP
from skin import (
    ARM,
    BELT,
    BRACER,
    BRASS,
    LACE,
    LEG,
    STRAP,
    TROUSER_END,
    TRUNK,
    Material,
    Sheet,
    Spot,
    drape,
    in_neckline,
    leather,
    limb_light,
    linen,
    motif,
    paint_skirt,
    scatter,
    skirt_light,
    twill,
)


def straw(x: int, y: int) -> float:
    """Lay stalk beside stalk, each with a tone of its own."""
    return 3.0 * (scatter(x, (y + 2 * x) // 9, 41) - 0.55)


def hide(x: int, y: int) -> float:
    """Let the tone of cured hide drift in large soft spots."""
    spots = sin(x * 0.55 + y * 0.35) + sin(y * 0.6 - x * 0.3)
    return 0.45 * spots + 0.5 * leather(x, y)


def fur(x: int, y: int) -> float:
    """Comb thick tufts downward, light at the tips."""
    return 2.6 * (scatter(x, (y + x % 3) // 2, 43) - 0.5)


FLAX = Material.of((128, 118, 104), (204, 196, 178), (230, 224, 210), linen)
FLAX_CLOTH = Material.of((92, 78, 60), (164, 146, 114), (190, 174, 144), twill)
WOAD = Material.of((40, 54, 78), (82, 106, 138), (112, 138, 166), linen)
REED = Material.of((66, 62, 32), (146, 138, 76), (184, 176, 110), straw)
CORD = Material.of((52, 38, 26), (104, 78, 48), (140, 110, 72), linen)
HIDE = Material.of((70, 44, 30), (142, 98, 66), (172, 126, 88), hide)
FUR = Material.of((88, 80, 78), (164, 156, 148), (206, 198, 188), fur)
WOOD = Material.of((50, 36, 28), (126, 96, 66), (164, 132, 94), leather)
# Warm heavy fulled sheep wool with plain dark brown-charcoal trim for winter garments.
WOOL = Material.of((158, 140, 112), (222, 204, 172), (242, 230, 202), twill)
WOOL_TRIM = Material.of((66, 52, 42), (104, 80, 62), (136, 108, 84), twill)
WOOL_PATCH = Material.of((116, 94, 72), (156, 130, 102), (186, 160, 128), twill)
WOOL_BELT = Material.of((54, 40, 30), (92, 68, 50), (126, 94, 68), leather)

# The last rows of a long coat on half of the front and the back, and on the sides. It is never
# shorter than the coat of the traveler, and opens where the legs part.
LONG_HEM = {
    "north": (34, 34, 34, 34, 34, 34, 34, 27),
    "south": (34, 34, 34, 34, 34, 34, 34, 27),
    "east": (34, 34, 34, 30, 30, 34, 34, 34),
    "west": (34, 34, 34, 30, 30, 34, 34, 34),
}
RAGGED_HEM = {
    "north": (35, 34, 36, 35, 34, 36, 34, 28),
    "south": (34, 36, 35, 34, 36, 35, 34, 28),
    "east": (35, 34, 36, 34, 35, 36, 34, 35),
    "west": (35, 34, 36, 34, 35, 36, 34, 35),
}
# Half of the width that the armor leaves free around the neck in each row, from the middle
ARMOR_NECK = {"north": (5, 5, 4, 3), "south": (4, 3)}

# The last row of the sleeves. Below it the wrist stays bare.
WRIST = BRACER[-1]


class Coat:
    """A coat with sleeves. Every garment fills in the cloth of its own parts."""

    # The caps of the parts, which only show in the gaps of a bent arm
    lining: Material
    hem: Mapping[str, Sequence[int]] = LONG_HEM
    # The last row of the sleeves, if there are any
    wrist: int | None = WRIST

    def beside_neckline(self, spot: Spot) -> bool:
        """Tell the border around the neckline."""
        near = (spot.x - 1, spot.y), (spot.x + 1, spot.y), (spot.x, spot.y - 1)
        return any(
            y >= 0 and in_neckline(Spot(spot.side, x, y, 0, spot.width))
            for x, y in near
        )

    def body(self, spot: Spot, light: float) -> RGB:
        """Paint a texel of the trunk, from the collar to the hem."""
        raise NotImplementedError

    def sleeve(self, spot: Spot, light: float) -> RGB:
        """Paint a texel of an arm, from the shoulder to the wrist."""
        raise NotImplementedError

    def belt(self, spot: Spot, light: float) -> RGB:
        """Paint a texel of the belt."""
        raise NotImplementedError

    def edge(self, spot: Spot, light: float) -> RGB:
        """Paint a texel on the border of the skirt."""
        return self.body(spot, light - 1.2)

    def sew(self) -> Grid:
        """Put all parts on a sheet."""
        sheet = Sheet()

        def trunk(spot: Spot) -> RGB | None:
            """Leave the neckline open, where the undershirt shows."""
            if in_neckline(spot):
                return None
            return self.body(spot, drape(spot) - (spot.y == BELT.start - 1))

        def girdle(spot: Spot) -> RGB | None:
            """Tie the belt."""
            if spot.y not in BELT:
                return None
            light = 0.8 - (spot.y - BELT.start) - 0.8 * spot.across
            return self.belt(spot, light)

        def sleeve(spot: Spot) -> RGB | None:
            """Paint down to the wrist."""
            if self.wrist is None or spot.y > self.wrist:
                return None
            return self.sleeve(spot, limb_light(spot) + 0.7 - 0.04 * spot.y)

        sheet.wrap(TRUNK, trunk, outer=True)
        sheet.wrap(TRUNK[1:], girdle, outer=True)
        paint_skirt(
            sheet,
            lambda spot: self.body(spot, skirt_light(spot)),
            self.hem,
            lambda spot: self.edge(spot, skirt_light(spot)),
        )
        sheet.cap("chest", "up", self.lining, 0.6, outer=True)
        # The sleeves also dye the layer below, which shows in the bend of the elbow.
        for outer in (False, True) if self.wrist is not None else ():
            sheet.wrap(ARM, sleeve, outer)
            sheet.cap("upper_arm_r", "up", self.lining, 0.6, outer)
            sheet.cap("upper_arm_r", "down", self.lining, -1.0, outer)
            sheet.cap("forearm_r", "up", self.lining, 0.0, outer)
        sheet.mirror()
        return sheet.rows


class Trousers:
    """Trousers that begin in the shadow of the coat and end in the boots."""

    lining: Material

    def leg(self, spot: Spot, light: float) -> RGB:
        """Paint a texel of a leg, from the hip down."""
        raise NotImplementedError

    def sew(self) -> Grid:
        """Put all parts on a sheet."""
        sheet = Sheet()

        def hips(spot: Spot) -> RGB | None:
            """Leave the part above to the coat."""
            return self.lining.at(spot, -1.6) if spot.y >= BELT.stop else None

        def leg(spot: Spot) -> RGB | None:
            """Leave the boots as they are."""
            return self.leg(spot, limb_light(spot)) if spot.y <= TROUSER_END else None

        sheet.wrap(TRUNK[1:], hips)
        sheet.wrap(LEG[:2], leg)
        for part, end, light in (
            ("hips", "down", -2.0),
            ("thigh_r", "up", -1.0),
            ("thigh_r", "down", -1.0),
            ("shin_r", "up", 0.0),
        ):
            sheet.cap(part, end, self.lining, light)
        sheet.mirror()
        return sheet.rows


class FlaxShirt(Coat):
    """A pale homespun shirt with a gathered yoke, and woad embroidery on its borders."""

    lining = FLAX
    # The rows of the seam below the yoke and of the wooden buttons in front
    SEAM = 4
    BUTTONS = (6, 10, 14)
    # Two rows of cross-stitch: w woad, everything else flax
    STITCHES = ("w.ww.w.w", ".w..w.w.")

    def stitched(self, spot: Spot, row: int, light: float) -> RGB:
        """Embroider a border."""
        key = motif(self.STITCHES, spot.around % 8, row)
        return (WOAD if key == "w" else FLAX).at(spot, light)

    def body(self, spot: Spot, light: float) -> RGB:
        """Gather the cloth below the yoke, and close it with a row of buttons."""
        if spot.side == "north" and spot.x == 7 and spot.y in self.BUTTONS:
            return CORD.tone(0.0)
        if spot.side == "north" and spot.x in (7, 8) and spot.y < BELT.start:
            return FLAX.at(spot, light + (0.6 if spot.x == 7 else -1.6))
        if spot.side == "north" and self.beside_neckline(spot):
            return WOAD.at(spot, light)
        if spot.y == self.SEAM:
            return FLAX.at(spot, light - 1.6)
        if self.SEAM < spot.y < 9 and spot.around % 3 == 0:
            light -= 0.9
        if spot.across and spot.x == 4:
            light -= 1.0
        if spot.y in (31, 32):
            return self.stitched(spot, spot.y - 31, light)
        return FLAX.at(spot, light)

    def sleeve(self, spot: Spot, light: float) -> RGB:
        """Gather a wide sleeve into a stitched cuff."""
        if spot.y == self.SEAM - 1:
            return FLAX.at(spot, light - 1.4)
        if spot.y in (WRIST - 4, WRIST):
            return FLAX.at(spot, light - 1.8)
        if spot.y >= WRIST - 2:
            return self.stitched(spot, spot.y - WRIST + 2, light + 0.6)
        if spot.y > WRIST - 9 and spot.around % 3 == 0:
            light -= 0.9
        return FLAX.at(spot, light)

    def belt(self, spot: Spot, light: float) -> RGB:
        """Knot a woven sash in front."""
        if spot.side == "north" and spot.x in (9, 10):
            light += 1.4 if spot.x == 9 else -1.2
        return WOAD.at(spot, light)


class ReedCoat(Coat):
    """A rain coat of dry reed: tiers of stalks tied in rows, with ragged ends."""

    lining = REED
    hem = RAGGED_HEM
    # Rows between one tier and the next
    TIER = 7

    def thatch(self, spot: Spot, light: float) -> RGB:
        """Let every tier end raggedly over the shadow of the next one."""
        down = (spot.y + round(2 * scatter(spot.around, 0, 47))) % self.TIER
        return REED.at(spot, light + {0: -2.4, 1: -1.0, 5: 0.6, 6: 1.2}.get(down, 0.0))

    def body(self, spot: Spot, light: float) -> RGB:
        """Lay a braided collar over the thatch."""
        if spot.y == 0 or (spot.side == "north" and spot.y + spot.half in (6, 7)):
            return CORD.at(spot, light + (1.2 if spot.around % 2 else -0.8))
        return self.thatch(spot, light)

    def sleeve(self, spot: Spot, light: float) -> RGB:
        """Bind the straw at the elbow and at the wrist."""
        if spot.y in (12, WRIST - 1, WRIST):
            return CORD.at(spot, light + (0.8 if (spot.around + spot.y) % 2 else -0.8))
        return self.thatch(spot, light)

    def belt(self, spot: Spot, light: float) -> RGB:
        """Twist a rope, with its knot at the side of the front."""
        if spot.side == "north" and spot.x in (4, 5):
            return LACE if spot.x == 4 else CORD.tone(-2.0)
        return CORD.at(spot, light + (0.9 if (spot.around + spot.y) % 3 == 0 else -0.3))


class HideCoat(Coat):
    """A coat of cured hides with fur on its borders and toggles of horn."""

    lining = HIDE
    # The rows of the toggles, and the seams between the hides
    TOGGLES = (7, 11, 15)
    SHOULDER_SEAM = 6

    @staticmethod
    def tuft(spot: Spot, reach: int = 2) -> int:
        """Vary the end of the fur from column to column."""
        return round(reach * scatter(spot.around, 0, 53))

    def body(self, spot: Spot, light: float) -> RGB:
        """Sew the hides together below a fur collar."""
        collar = 3 + (2 if spot.side == "north" and spot.half >= 3 else 0)
        if spot.y < collar + self.tuft(spot) or spot.y >= 31 + self.tuft(spot):
            return FUR.at(spot, light)
        if spot.side == "north" and spot.x in (6, 7, 8, 9) and spot.y < BELT.start:
            if spot.y in self.TOGGLES:
                return LACE if spot.x in (7, 8) else STRAP.tone(-2.0)
            if spot.x in (7, 8):
                return HIDE.at(spot, -2.6 if spot.x == 8 else light + 0.8)
        seam = (spot.across and spot.x == 4) or (spot.side == "south" and spot.x == 7)
        if seam or spot.y == self.SHOULDER_SEAM:
            stitch = (spot.x + spot.y) % 3 == 0
            return HIDE.at(spot, light + (1.4 if stitch else -2.0))
        return HIDE.at(spot, light)

    def sleeve(self, spot: Spot, light: float) -> RGB:
        """Turn the fur out at the wrist."""
        if spot.y < 1 + self.tuft(spot) or spot.y > WRIST - 3 - self.tuft(spot):
            return FUR.at(spot, light)
        if spot.y == 11:
            stitch = spot.around % 3 == 0
            return HIDE.at(spot, light + (1.4 if stitch else -2.0))
        return HIDE.at(spot, light)

    def belt(self, spot: Spot, light: float) -> RGB:
        """Buckle a dark strap."""
        if spot.side == "north" and spot.half == 7:
            return BRASS.tone(light)
        return STRAP.at(spot, light)

    def edge(self, spot: Spot, light: float) -> RGB:
        """Let the fur go all around the skirt."""
        return FUR.at(spot, light)


class HideVest(HideCoat):
    """The same without sleeves, to wear below mail."""

    wrist = None


class FlaxTrousers(Trousers):
    """Trousers of strong unbleached twill with a doubled knee."""

    lining = FLAX_CLOTH
    KNEE = range(9, 18)

    def leg(self, spot: Spot, light: float) -> RGB:
        """Sew a knee piece on the front, a seam on the outside and a turned hem."""
        if spot.side == "east" and spot.x == 4:
            light -= 1.6
        if spot.side == "north" and spot.y in self.KNEE and 1 <= spot.x <= 6:
            border = spot.y in (self.KNEE.start, self.KNEE[-1]) or spot.x in (1, 6)
            light += -1.4 if border else 0.9
        if spot.y >= TROUSER_END - 1:
            light += 0.9 if spot.y == TROUSER_END - 1 else -1.0
        return FLAX_CLOTH.at(spot, light)


class ReedLeggings(Trousers):
    """Leggings of reed bundles, tied above and below the knee."""

    lining = REED
    CORDS = (9, 18)

    def leg(self, spot: Spot, light: float) -> RGB:
        """Bind the stalks with twisted cord, and shade them below it."""
        if spot.y in self.CORDS:
            return CORD.at(spot, light + (1.0 if spot.around % 2 else -0.6))
        if spot.y - 1 in self.CORDS:
            light -= 1.6
        return REED.at(spot, light)


class WoodenArmor:
    """A cuirass of narrow wooden plates in rows, laced over the coat."""

    # The width and the height of a plate
    WIDTH, HEIGHT = 2, 5
    # The light on the rows of a plate, whose lower end lies over the next one
    ROWS = (-2.2, 1.0, 0.6, 0.0, -0.4)

    def plate(self, spot: Spot) -> RGB | None:
        """Give every plate a tone of its own, a lit and a dark edge, and a lace above."""
        neck = ARMOR_NECK.get(spot.side, ())
        if spot.y < len(neck) and spot.half >= 8 - neck[spot.y]:
            return None
        light = drape(spot)
        # A border of leather holds the plates.
        border = spot.y < len(neck) and spot.half >= 7 - neck[spot.y]
        if border or spot.y == 15 or (spot.across and spot.x in (3, 4)):
            return STRAP.at(spot, light + 0.6 - 1.4 * (spot.across and spot.x == 4))
        row, down = divmod(spot.y, self.HEIGHT)
        column, along = divmod(spot.around, self.WIDTH)
        if down == 0 and (column + row) % 2 and along == 0:
            return LACE
        light += 2.2 * (scatter(column, row, 59) - 0.5) + self.ROWS[down]
        return WOOD.tone(light + (0.5 if along == 0 else -0.9))

    def strap(self, x: int, y: int) -> RGB | None:
        """Lay two leather straps over the shoulders."""
        if not 1 <= min(x, 15 - x) <= 3:
            return None
        spot = Spot("up", x, y, x, 16)
        return STRAP.at(spot, 1.0 if min(x, 15 - x) == 2 else -0.6)

    def carve(self) -> Grid:
        """Put the plates on a sheet."""
        sheet = Sheet()
        sheet.wrap(TRUNK[:1], self.plate, outer=True)
        sheet.face("chest", "up", self.strap, outer=True)
        return sheet.rows


class WoolCoat(Coat):
    """A thick winter coat of warm cream wool cloth with dark trim, buttons and a buckled belt."""

    lining = WOOL
    BUTTONS = (6, 10, 14)
    SHOULDER_SEAM = 5

    def body(self, spot: Spot, light: float) -> RGB:
        """Tailor heavy warm wool panels bordered in dark trim with wooden buttons."""
        if spot.side == "north" and self.beside_neckline(spot):
            return WOOL_TRIM.at(spot, light + 0.4)
        if spot.y == 0 and spot.side == "south":
            return WOOL_TRIM.at(spot, light)
        if spot.side == "north" and spot.x in (6, 7, 8, 9) and spot.y < BELT.start:
            if spot.x == 7 and spot.y in self.BUTTONS:
                return WOOD.tone(light + 0.9)
            if spot.x == 7:
                return WOOL_TRIM.at(spot, light + 0.2)
            if spot.x == 8:
                return WOOL.at(spot, light - 1.3)
        if spot.y >= 31:
            return WOOL_TRIM.at(spot, light)
        if spot.y == self.SHOULDER_SEAM or (spot.across and spot.x == 4):
            light -= 0.7
        return WOOL.at(spot, light)

    def sleeve(self, spot: Spot, light: float) -> RGB:
        """Finish thick winter sleeves with deep dark folded cuffs."""
        if spot.y >= WRIST - 3:
            return WOOL_TRIM.at(spot, light + (0.6 if spot.y == WRIST - 3 else -0.4))
        if spot.y == self.SHOULDER_SEAM - 1:
            light -= 0.8
        return WOOL.at(spot, light)

    def belt(self, spot: Spot, light: float) -> RGB:
        """Cinch the thick wool coat with a dark leather belt and brass buckle."""
        if spot.side == "north" and spot.half == 7:
            return BRASS.tone(light)
        return WOOL_BELT.at(spot, light)

    def edge(self, spot: Spot, light: float) -> RGB:
        """Bind the skirt hem with heavy dark wool trim."""
        return WOOL_TRIM.at(spot, light - 0.5)


class WoolTrousers(Trousers):
    """Warm heavy wool winter trousers with warm taupe reinforced knees and dark cuffs."""

    lining = WOOL
    KNEE = range(9, 17)

    def leg(self, spot: Spot, light: float) -> RGB:
        """Paint warm wool legs with subtle seam trim, cloth knee patches and cuffs."""
        if spot.side == "east" and spot.x == 4:
            light -= 1.0
        if spot.side == "north" and spot.y in self.KNEE and 1 <= spot.x <= 6:
            border = spot.y in (self.KNEE.start, self.KNEE[-1]) or spot.x in (1, 6)
            return WOOL_PATCH.at(spot, light + (-0.9 if border else 0.5))
        if spot.y >= TROUSER_END - 2:
            return WOOL_TRIM.at(
                spot, light + (0.5 if spot.y == TROUSER_END - 2 else -0.7)
            )
        return WOOL.at(spot, light)


class CopperScaleArmor:
    """Overlapping rounded copper scales laced onto a cured-hide vest, covering chest, back, and shoulders."""

    # Scale tile size on the 2x skin sheet: 4 texels wide by 4 texels tall.
    WIDTH, HEIGHT = 4, 4

    def _scale_color(self, spot: Spot, row_offset: int = 0) -> RGB:
        """Shade a single overlapping rounded copper scale over dark hide backing."""
        dark, shade, mid, hi = COPPER_RAMP.tones
        row, down = divmod(spot.y + row_offset, self.HEIGHT)
        shift_x = (self.WIDTH // 2) if (row % 2) else 0
        col, along = divmod(spot.around + shift_x, self.WIDTH)
        # Subtle per-scale tonal variation keeps the cuirass handcrafted, not sterile.
        jitter = scatter(col, row, 73)
        dome = hi if jitter > 0.82 else (mid if jitter > 0.25 else shade)
        if down == 0:
            # Shadow seam directly tucked beneath the rounded lip of the scale row above.
            return dark if along in (1, 2) else shade
        if down == 1:
            return mid if along in (1, 2) else shade
        if down == 2:
            # Rounded lower sides reveal the dark hide backing tucked between scales.
            if along in (0, 3):
                return HIDE.at(spot, -1.8)
            return hi if along == 1 else dome
        # Curved lower rim lip casting depth onto the next row.
        if along in (0, 3):
            return dark
        return dome if along == 1 else shade

    def body(self, spot: Spot) -> RGB | None:
        """Paint the copper scale cuirass on the chest with a leather neckline and lower hem."""
        neck = ARMOR_NECK.get(spot.side, ())
        if spot.y < len(neck) and spot.half >= 8 - neck[spot.y]:
            return None
        light = drape(spot)
        border = spot.y < len(neck) and spot.half >= 7 - neck[spot.y]
        if border or spot.y == 15:
            return STRAP.at(spot, light + (0.6 if spot.y == 0 else -0.4))
        if spot.across and spot.x in (3, 4):
            # Side leather lacing strips hold front and back scale panels together.
            return LACE if spot.y % 4 == 2 else STRAP.at(spot, light - 0.6)
        return self._scale_color(spot)

    def shoulder_cap(self, spot: Spot) -> RGB | None:
        """Paint a rounded copper scale pauldron cap over the top of each upper arm."""
        # Rounded profile: longer along the outer arm (east), tapering toward inner arm (west).
        if spot.side == "east":
            end = 5
        elif spot.side in ("north", "south"):
            end = 4 if spot.half >= 1 else 3
        else:
            end = 2
        if spot.y > end:
            return None
        if spot.y == end:
            return STRAP.at(spot, limb_light(spot) - 0.4)
        return self._scale_color(spot, row_offset=1)

    def shoulder_top(self, x: int, y: int) -> RGB | None:
        """Cover the shoulder straps and top plate of the chest with copper scales and hide rim."""
        spot = Spot("up", x, y, x, 16)
        if not 0 <= min(x, 15 - x) <= 4:
            return None
        if min(x, 15 - x) == 4:
            return STRAP.at(spot, 0.4)
        return self._scale_color(spot, row_offset=2)

    def arm_top(self, x: int, y: int) -> RGB | None:
        """Close the top face of the upper-arm scale cap."""
        spot = Spot("up", x, y, x, 8)
        if x in (0, 7) or y in (0, 7):
            return STRAP.at(spot, 0.2)
        return self._scale_color(spot, row_offset=0)

    def forge(self) -> Grid:
        """Assemble the copper scale armor sheet."""
        sheet = Sheet()
        sheet.wrap(TRUNK[:1], self.body, outer=True)
        # Keep the overlapping two rows between chest and hips identical.
        sheet.wrap(
            TRUNK[1:],
            lambda spot: self.body(spot) if spot.y <= 15 else None,
            outer=True,
        )
        sheet.face("chest", "up", self.shoulder_top, outer=True)
        sheet.wrap(ARM[:1], self.shoulder_cap, outer=True)
        sheet.face("upper_arm_r", "up", self.arm_top, outer=True)
        sheet.mirror()
        return sheet.rows


class ChainArmor:
    """Short-sleeved bronze maille hauberk with leather trim at the collar, sleeves, and lower hem."""

    # Last rows of the hauberk skirt (around the hips) and short upper-arm sleeves.
    SKIRT_END = 24
    SLEEVE_END = 10

    def __init__(self, tones: tuple[RGB, RGB, RGB, RGB]) -> None:
        """Initialize with a four-tone bronze ramp: (dark, shade, mid, hi)."""
        self.dark, self.shade, self.mid, self.hi = tones

    def _ring_color(self, spot: Spot, light: float) -> RGB:
        """Weave fine staggered maille links with subtle glint variation and no striping."""
        # Classic high-frequency checker separates wire nodes from recessed hollows without
        # creating vertical, horizontal, or diagonal stripes.
        noise = scatter(spot.around, spot.y, 79)
        is_wire = (spot.around + spot.y) % 2 == 0
        if is_wire:
            if light > -0.15 and noise > 0.72:
                return self.hi
            if light < -1.15 and noise < 0.35:
                return self.shade
            return self.mid
        # Recessed ring hollows sit one to two steps darker than the wire.
        if light > 0.35 and noise > 0.55:
            return self.shade
        return self.dark if (light < -0.25 or noise < 0.50) else self.shade

    def trunk(self, spot: Spot) -> RGB | None:
        """Paint chest and hip skirt in interlocking maille with leather collar and bottom trim."""
        if spot.y > self.SKIRT_END:
            return None
        neck = ARMOR_NECK.get(spot.side, ())
        if spot.y < len(neck) and spot.half >= 8 - neck[spot.y]:
            return None
        light = drape(spot) if spot.y < BELT.start else skirt_light(spot)
        border = spot.y < len(neck) and spot.half >= 7 - neck[spot.y]
        if border or spot.y in (self.SKIRT_END - 1, self.SKIRT_END):
            trim = -0.5 if spot.y == self.SKIRT_END else 0.6
            return STRAP.at(spot, light + trim)
        # Subtle dark belt cinch separates chest and skirt without hiding the chain weave.
        if spot.y == 16:
            return STRAP.at(spot, light - 0.8)
        return self._ring_color(spot, light)

    def sleeve(self, spot: Spot) -> RGB | None:
        """Paint short maille sleeves down to above the elbow with a leather cuff border."""
        if spot.y > self.SLEEVE_END:
            return None
        light = limb_light(spot) + 0.6 - 0.04 * spot.y
        if spot.y == self.SLEEVE_END:
            return STRAP.at(spot, light - 0.2)
        return self._ring_color(spot, light)

    def shoulder_top(self, x: int, y: int) -> RGB | None:
        """Continue maille and leather collar trim over the top of the shoulders."""
        spot = Spot("up", x, y, x, 16)
        if not 0 <= min(x, 15 - x) <= 4:
            return None
        if min(x, 15 - x) == 4:
            return STRAP.at(spot, 0.5)
        return self._ring_color(spot, 0.4)

    def arm_top(self, x: int, y: int) -> RGB | None:
        """Close the top face of the upper-arm maille sleeve."""
        return self._ring_color(Spot("up", x, y, x, 8), 0.4)

    def knit(self) -> Grid:
        """Assemble the chain armor sheet."""
        sheet = Sheet()
        sheet.wrap(TRUNK, self.trunk, outer=True)
        sheet.face("chest", "up", self.shoulder_top, outer=True)
        sheet.wrap(ARM[:1], self.sleeve, outer=True)
        sheet.face("upper_arm_r", "up", self.arm_top, outer=True)
        sheet.mirror()
        return sheet.rows


class LeatherArmor:
    """Hardened tanned-leather cuirass with shoulder pauldrons, riveted straps, belt, and bracers."""

    TANNED = Material.of((66, 28, 16), (144, 68, 36), (186, 102, 58), leather)
    TRIM = Material.of((40, 18, 12), (96, 46, 26), (128, 66, 38), leather)
    STITCH: RGB = (224, 204, 164)
    # Waist tassets stop cleanly above mid-thigh while staying symmetric with the chest overlap.
    SKIRT_END = 22

    def body(self, spot: Spot) -> RGB | None:
        """Paint molded leather cuirass, pale seam stitches, brass rivets, buckled belt, and tassets."""
        if spot.y > self.SKIRT_END:
            return None
        neck = ARMOR_NECK.get(spot.side, ())
        if spot.y < len(neck) and spot.half >= 8 - neck[spot.y]:
            return None
        light = drape(spot) if spot.y < BELT.start else skirt_light(spot)
        border = spot.y < len(neck) and spot.half >= 7 - neck[spot.y]
        if spot.y in BELT:
            # Heavy waist belt with bright brass buckle centered on the front.
            if spot.side == "north" and spot.x in (7, 8):
                return BRASS.tone(1.2 if spot.y == BELT.start else 0.0)
            if spot.side == "north" and spot.x in (6, 9) and spot.y == BELT.start + 1:
                return BRASS.tone(-0.6)
            return self.TRIM.at(spot, light + (0.6 if spot.y == BELT.start else -0.4))
        if border or spot.y == self.SKIRT_END:
            return self.TRIM.at(spot, light + 0.4)
        # Side laced seams join front and back breastplates.
        if spot.across and spot.x in (3, 4):
            if spot.y % 4 == 2:
                return self.STITCH
            return self.TRIM.at(spot, light - 0.6)
        # Vertical molded chest panel seams with rivets and pale saddle stitching.
        if spot.side in ("north", "south") and spot.half == 3 and 2 <= spot.y <= 15:
            if spot.y in (3, 8, 13):
                return BRASS.tone(0.6)
            return self.STITCH if spot.y % 2 == 0 else self.TRIM.at(spot, light - 0.8)
        # Brass rivets across upper chest and lower tasset corners.
        if spot.side in ("north", "south") and (
            (spot.y == 4 and spot.half in (1, 5))
            or (spot.y == 21 and spot.half in (2, 5))
        ):
            return BRASS.tone(0.8)
        # Center front and back split on the tasset flaps below the belt.
        if spot.y > BELT.stop and spot.side in ("north", "south") and spot.half == 7:
            return self.TRIM.at(spot, light - 1.2)
        return self.TANNED.at(spot, light + (0.4 if spot.side == "north" else 0.0))

    def arm(self, spot: Spot) -> RGB | None:
        """Paint riveted leather shoulder pauldron and laced forearm bracer, leaving elbow joint open."""
        # Rounded pauldron cap on upper arm.
        pauldron_end = (
            6 if spot.side == "east" else (5 if spot.side in ("north", "south") else 3)
        )
        if spot.y <= pauldron_end:
            light = limb_light(spot)
            if spot.y == pauldron_end:
                if spot.around % 4 == 2:
                    return BRASS.tone(0.6)
                return self.TRIM.at(spot, light - 0.5)
            if spot.y == 0:
                return self.TRIM.at(spot, light + 0.3)
            return self.TANNED.at(spot, light + 0.4)
        # Laced forearm bracer covering rows 20..26 (never touches elbow overlap rows 14..15).
        if spot.y in BRACER:
            light = limb_light(spot)
            if spot.y in (BRACER.start, BRACER[-1]):
                return self.TRIM.at(spot, light - 0.2)
            if spot.y in (BRACER.start + 2, BRACER[-1] - 2) and spot.around % 3 == 0:
                return BRASS.tone(0.5)
            if spot.side == "west" and spot.x in (3, 4):
                return (
                    self.STITCH if spot.y % 2 == 0 else self.TRIM.at(spot, light - 0.8)
                )
            return self.TANNED.at(spot, light)
        return None

    def shoulder_top(self, x: int, y: int) -> RGB | None:
        """Cover shoulder straps across the top of the chest with trim and rivets."""
        if not 0 <= min(x, 15 - x) <= 4:
            return None
        spot = Spot("up", x, y, x, 16)
        if min(x, 15 - x) == 4:
            return self.TRIM.at(spot, 0.4)
        if min(x, 15 - x) == 2 and y in (2, 5):
            return BRASS.tone(0.6)
        return self.TANNED.at(spot, 0.4)

    def arm_top(self, x: int, y: int) -> RGB | None:
        """Close the top face of the leather pauldron."""
        spot = Spot("up", x, y, x, 8)
        if x in (0, 7) or y in (0, 7):
            return self.TRIM.at(spot, 0.2)
        return self.TANNED.at(spot, 0.4)

    def stitch(self) -> Grid:
        """Assemble the hardened leather armor sheet."""
        sheet = Sheet()
        sheet.wrap(TRUNK, self.body, outer=True)
        sheet.face("chest", "up", self.shoulder_top, outer=True)
        sheet.wrap(ARM, self.arm, outer=True)
        sheet.face("upper_arm_r", "up", self.arm_top, outer=True)
        sheet.mirror()
        return sheet.rows


class Gambeson(Coat):
    """Multi-layer vertically quilted natural flax linen armor coat with standing collar and front lacing."""

    PADDING = Material.of((136, 128, 110), (214, 206, 184), (242, 236, 218), linen)
    TRIM = Material.of((68, 52, 36), (118, 90, 62), (148, 116, 82), leather)
    lining = PADDING
    hem = LONG_HEM

    def _quilted_light(self, spot: Spot, light: float) -> float:
        """Carve soft continuous vertical padded ribs separated by recessed stitch seams."""
        rib = spot.around % 3
        if rib == 0:
            # Subtle recessed quilting groove so ribs read plush rather than striped.
            return light - (1.3 if spot.y % 2 == 0 else 0.9)
        return light + (0.7 if rib == 1 else 0.1)

    def body(self, spot: Spot, light: float) -> RGB:
        """Paint bound standing collar, vertical quilted channels, front crossed lacing, and hem trim."""
        # Standing collar with subtle leather top binding around neck, sides, and back.
        if spot.y == 0 or (spot.side == "north" and self.beside_neckline(spot)):
            return self.TRIM.at(spot, light + 0.2)
        if spot.y == 1:
            return self.PADDING.at(spot, light + 0.6)
        # Reinforced leather trim along the lower thigh hem.
        if spot.y >= 33:
            return self.TRIM.at(spot, light)
        # Front vertical crossed lacing down center chest above the waist belt.
        if spot.side == "north" and spot.x in (6, 7, 8, 9) and 2 <= spot.y < BELT.start:
            if spot.x in (6, 9):
                return self.PADDING.at(spot, light + 0.3)
            if spot.y % 3 == 0:
                return LACE
            return self.TRIM.at(spot, light - 1.5)
        return self.PADDING.at(spot, self._quilted_light(spot, light))

    def sleeve(self, spot: Spot, light: float) -> RGB:
        """Paint vertically quilted sleeves finished with folded bound cuffs."""
        if spot.y >= WRIST - 1:
            return self.TRIM.at(spot, light + (0.4 if spot.y == WRIST - 1 else -0.6))
        if spot.y == 12:
            # Elbow flexion seam breaks up the long sleeve.
            return self.PADDING.at(spot, light - 1.4)
        return self.PADDING.at(spot, self._quilted_light(spot, light))

    def belt(self, spot: Spot, light: float) -> RGB:
        """Cinch the quilted coat with a simple leather waist belt and brass buckle."""
        if spot.side == "north" and spot.half == 7:
            return BRASS.tone(light)
        return self.TRIM.at(spot, light)

    def edge(self, spot: Spot, light: float) -> RGB:
        """Bind the bottom edge of the thigh-length skirt."""
        return self.TRIM.at(spot, light - 0.3)

    def quilt(self) -> Grid:
        """Assemble the quilted gambeson sheet."""
        return self.sew()


def build(out: Output) -> None:
    """Collect the clothes and the armor."""
    for name, rows in {
        "flax_shirt": FlaxShirt().sew(),
        "flax_trousers": FlaxTrousers().sew(),
        "reed_coat": ReedCoat().sew(),
        "reed_leggings": ReedLeggings().sew(),
        "hide_coat": HideCoat().sew(),
        "hide_vest": HideVest().sew(),
        "wool_coat": WoolCoat().sew(),
        "wool_trousers": WoolTrousers().sew(),
        "wooden_armor": WoodenArmor().carve(),
        "copper_scale_armor": CopperScaleArmor().forge(),
        "leather_armor": LeatherArmor().stitch(),
        "gambeson": Gambeson().quilt(),
        **{
            f"{metal}_chain_armor": ChainArmor(ramp.tones).knit()
            for metal, ramp in BRONZE_RAMPS.items()
        },
    }.items():
        out.picture(f"entity/{name}", rows)
