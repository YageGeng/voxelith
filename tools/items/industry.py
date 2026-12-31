"""Paint era-IV industry items: 16 dye powders, cement, clinker, metal plates, and plate armor."""

from __future__ import annotations

import math
import random
from dataclasses import dataclass

from blocks.colored import DYES
from canvas import (
    RGB,
    SIZE,
    Grid,
    Painter,
    Sprite,
    blank_canvas,
    blend_rgb,
    flecks,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output
from garments import ARMOR_NECK
from items.iron import IRON_RAMP
from items.metal import METAL_PALETTE, MetalRamp
from items.steel import POWDER_PILE_SPRITE, STEEL_RAMP
from skin import (
    ARM,
    BELT,
    LEG,
    STRAP,
    TRUNK,
    Sheet,
    Spot,
    drape,
    limb_light,
    scatter,
    skirt_light,
)

# Neutral pale stoneware dish palette so warm dyes (brown, orange, red) pop off the rim.
DYE_BOWL_BASE: dict[str, RGB] = {
    "W": (184, 168, 150),
    "w": (146, 130, 114),
    "b": (108, 94, 82),
    "d": (72, 62, 54),
}

# Shallow stoneware dish heaped generously with bright pigment powder.
DYE_BOWL_SPRITE: Sprite = (
    1,
    2,
    [
        "     HHHH     ",
        "    HHMMMH    ",
        "   HHMMMMmH   ",
        "  HMMmMMmMMm  ",
        " HMMMHHMMmMDm ",
        " HMMMMmMMmMDm ",
        "wWMMMMMMMMmmWw",
        "wWDDDDDDDDDDWw",
        " wbbbbbbbbbbw ",
        " wbbddddddbbw ",
        "  wddddddddw  ",
        "   dddddddd   ",
    ],
)

# Cool mid-dark grey Portland cement, clearly darker than lime and lighter than ilmenite.
CEMENT_PALETTE: dict[str, RGB] = {
    "H": (166, 170, 168),
    "M": (132, 136, 134),
    "m": (100, 104, 102),
    "D": (70, 74, 74),
}

# Dark grey-brown sintered kiln clinker nodules.
CLINKER_PALETTE: dict[str, RGB] = {
    "H": (136, 128, 116),
    "M": (96, 86, 76),
    "g": (118, 94, 72),
    "m": (68, 60, 52),
    "D": (42, 38, 34),
}

# Organic asymmetric cluster of four rounded grey-brown kiln clinker pellets.
CLINKER_SPRITE: Sprite = (
    1,
    2,
    [
        "    HHM       ",
        "   HMMmM      ",
        "   mMgmD HHM  ",
        "    DDD HMmMD ",
        "  HHM   mMDmD ",
        " HMgMm   DDD  ",
        " mMMmD  HHM   ",
        "  mDD  HMMmD  ",
        "       mMgmD  ",
        "        DDD   ",
    ],
)

# Angled flat metal plate showing crisp bevelled thickness and four inset corner rivet holes.
PLATE_SPRITE: Sprite = (
    1,
    3,
    [
        "   HHHHHHHHH  ",
        "  HCCCCCCCCCH ",
        "  HCkCCCCCkCH ",
        " HCCCCCCCCCCCH",
        " HCCCCCCCCCCCH",
        " HCkCCCCCCkCCc",
        "cCCCCCCCCCCCck",
        "kccccccccccckk",
        " kkkkkkkkkkkk ",
    ],
)

# Articulated plate armor icon: pauldrons, solid breastplate with center ridge, belt, and tassets.
PLATE_ARMOR_SPRITE: Sprite = (
    1,
    1,
    [
        "  HH      HH  ",
        " HCHc    cHCH ",
        "HCcCH    HCcCH",
        "kccCCCCCCCCcck",
        " c kCCCHcCC c ",
        "   CCCCHcCC   ",
        "   kCCCHcCk   ",
        "   cCCCCCCc   ",
        "   kssBBssk   ",
        "   CCCCHcCC   ",
        "   kccCCcck   ",
        "   CCC  CCC   ",
        "   kck  kck   ",
        "   kkk  kkk   ",
    ],
)

# Metal ramps for forged plates and plate armor, reusing the canonical iron and steel definitions.
PLATE_METALS: tuple[tuple[str, MetalRamp, bool], ...] = (
    ("iron", IRON_RAMP, False),
    ("steel", STEEL_RAMP, True),
)

# Leather strap and brass buckle accents matching existing armor icons.
PLATE_RIVET_PALETTE: dict[str, RGB] = {
    "s": (88, 55, 37),
    "B": (214, 152, 56),
}


@dataclass(frozen=True)
class DyeTone:
    """Four-step pigment palette derived from one canonical block dye color."""

    hi: RGB
    mid: RGB
    shade: RGB
    dark: RGB

    def icon_palette(self) -> dict[str, RGB]:
        """Return the icon lookup table combining the clay dish and pigment ramp."""
        return DYE_BOWL_BASE | {
            "H": self.hi,
            "M": self.mid,
            "m": self.shade,
            "D": self.dark,
        }

    @classmethod
    def from_rgb(cls, name: str, rgb: RGB) -> DyeTone:
        """Build a balanced powder ramp anchored on the canonical block dye RGB."""
        # Lift black slightly so the pigment mound separates cleanly from the dark icon outline.
        if name == "black":
            return cls(
                hi=(98, 96, 108),
                mid=(60, 58, 66),
                shade=(40, 39, 46),
                dark=(24, 24, 30),
            )
        # Keep white warm-chalky so it matches white terracotta/cloth rather than stark quartz.
        if name == "white":
            return cls(
                hi=(248, 244, 236),
                mid=rgb,
                shade=(202, 196, 184),
                dark=(162, 156, 144),
            )
        hi = blend_rgb(rgb, (255, 250, 242), 0.28)
        shade = blend_rgb(rgb, (28, 24, 26), 0.24)
        dark = blend_rgb(rgb, (20, 18, 22), 0.44)
        return cls(hi=hi, mid=rgb, shade=shade, dark=dark)


class IndustryPainter:
    """Paint seamless 3D textures for dye powders, cement, clinker, and riveted metal plates."""

    @staticmethod
    def plate_icon_palette(ramp: MetalRamp, *, steel: bool) -> dict[str, RGB]:
        """Build a calmer plate/armor icon palette so iron stays dark forged grey, not white-striped."""
        if steel:
            return ramp.icon_palette(METAL_PALETTE) | PLATE_RIVET_PALETTE
        # IRON_RAMP.hi is a stark blade-edge glint; tone it down on flat plates and cuirasses.
        return (
            METAL_PALETTE
            | {
                "H": (162, 158, 160),
                "C": ramp.mid,
                "c": ramp.shade,
                "k": ramp.dark,
            }
            | PLATE_RIVET_PALETTE
        )

    def pigment_powder(self, rng: random.Random, tone: DyeTone) -> Grid:
        """Paint fine velvety pigment powder matching its block dye color."""
        choices = (tone.hi, tone.mid, tone.shade, tone.dark)
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                pick = rng.choices(choices, weights=(2, 5, 2, 1))[0]
                paint_pixel(rows, x, y, shift(pick, rng.randint(-4, 4)))
        flecks(rows, rng, tone.hi, 18, spread=4)
        return rows

    def cement_powder(self, rng: random.Random) -> Grid:
        """Paint fine smooth mid-dark grey Portland cement dust."""
        choices = (
            CEMENT_PALETTE["H"],
            CEMENT_PALETTE["M"],
            CEMENT_PALETTE["m"],
            CEMENT_PALETTE["D"],
        )
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                pick = rng.choices(choices, weights=(2, 5, 3, 1))[0]
                paint_pixel(rows, x, y, shift(pick, rng.randint(-4, 4)))
        flecks(rows, rng, CEMENT_PALETTE["H"], 14, spread=3)
        flecks(rows, rng, CEMENT_PALETTE["D"], 14, spread=3)
        return rows

    def clinker_nodule(self, rng: random.Random) -> Grid:
        """Paint dark sintered grey-brown kiln clinker with rough pitted mineral crust."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.55), (2, 0.3)))
        pits = periodic_field(rng, ((4, 0.9), (2, 0.5)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = field[y][x]
                pit = pits[y][x]
                if pit < -0.26:
                    col: RGB = (30, 28, 26)
                elif pit > 0.30:
                    # Slight warm brownish vitreous crust from kiln sintering.
                    col = CLINKER_PALETTE["g"]
                elif val > 0.18:
                    col = blend_rgb(
                        CLINKER_PALETTE["M"], CLINKER_PALETTE["H"], min(1.0, val * 1.4)
                    )
                elif val < -0.18:
                    col = CLINKER_PALETTE["m"]
                else:
                    col = CLINKER_PALETTE["M"]
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        flecks(rows, rng, CLINKER_PALETTE["H"], 12, spread=5)
        flecks(rows, rng, (32, 28, 26), 18, spread=4)
        return rows

    def metal_plate(self, rng: random.Random, ramp: MetalRamp, *, steel: bool) -> Grid:
        """Paint a flat forged metal plate face with restrained bevel and four corner rivet holes."""
        field = periodic_field(rng, ((16, 0.55), (8, 0.45), (4, 0.25)))
        rows = blank_canvas()
        bevel_hi = (
            blend_rgb(ramp.body_warm, ramp.edge_hi, 0.42)
            if steel
            else blend_rgb(ramp.body_mid, ramp.body_warm, 0.65)
        )
        bevel_mid = (
            blend_rgb(ramp.body_mid, ramp.body_warm, 0.45)
            if steel
            else blend_rgb(ramp.body_dark, ramp.body_mid, 0.72)
        )
        rivets = ((5, 5), (26, 5), (5, 26), (26, 26))
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                val = 0.5 + 0.35 * field[y][x]
                sheen = 0.5 + 0.5 * math.sin((x * 0.16 + y * 0.11) + field[y][x] * 0.5)
                tone = max(0.0, min(1.0, 0.40 * val + 0.40 * sheen + 0.20))
                if tone > 0.62:
                    col = blend_rgb(ramp.body_mid, ramp.body_warm, (tone - 0.62) / 0.38)
                else:
                    col = blend_rgb(ramp.body_dark, ramp.body_mid, tone / 0.62)
                if edge == 0:
                    col = ramp.dark
                elif edge == 1:
                    col = bevel_hi if (x <= 1 or y <= 1) else ramp.body_dark
                elif edge == 2:
                    col = bevel_mid if (x == 2 or y == 2) else ramp.body_dark
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))

        # Stamp four countersunk corner rivet holes with restrained metallic catch-lights.
        for rx, ry in rivets:
            for dy in range(-1, 2):
                for dx in range(-1, 2):
                    if abs(dx) == 1 and abs(dy) == 1:
                        continue
                    px, py = rx + dx, ry + dy
                    if dx == 0 and dy == 0:
                        paint_pixel(rows, px, py, ramp.dark)
                    elif dx == -1 or dy == -1:
                        paint_pixel(rows, px, py, ramp.shade)
                    else:
                        paint_pixel(rows, px, py, bevel_hi)
            paint_pixel(rows, rx + 1, ry + 1, bevel_mid)
        return rows


class PlateArmor:
    """Articulated plate armor leaving neck, armpits, elbows, waist hem, knees, and ankles open."""

    # Row boundaries matching the doubled 2x traveler skin layout.
    SKIRT_END = 22
    PAULDRON_OUTER = 6
    PAULDRON_SIDE = 5
    PAULDRON_INNER = 3
    REREBRACE = range(7, 12)
    CUISSE = range(3, 12)
    GREAVE = range(4, 16)

    def __init__(self, ramp: MetalRamp, *, steel: bool) -> None:
        """Initialize calm, cohesive plate armor tones from an existing metal ramp."""
        self.steel = steel
        self.dark = ramp.dark
        self.shade = ramp.shade
        self.mid = ramp.mid
        # Keep iron highlights subdued so forged iron reads solid and darker than bright cool steel.
        if steel:
            self.hi = ramp.body_warm
            self.ridge_hi = ramp.hi
            self.rivet_hi = ramp.hi
            self.body_dark = ramp.body_dark
            self.body_mid = ramp.body_mid
            self.body_warm = ramp.body_warm
        else:
            self.hi = (146, 140, 140)
            self.ridge_hi = (164, 158, 156)
            self.rivet_hi = (178, 174, 174)
            self.body_dark = ramp.body_dark
            self.body_mid = ramp.body_mid
            self.body_warm = (132, 124, 122)

    def plate_tone(self, spot: Spot, light: float) -> RGB:
        """Shade a cohesive sheet of steel or forged iron with subtle texture variation."""
        noise = scatter(spot.around, spot.y, 97 if self.steel else 89)
        score = light + (0.32 if self.steel else 0.42) * (noise - 0.5)
        if score > 0.78:
            return self.hi
        if score > 0.05:
            return self.body_warm if self.steel and score > 0.42 else self.mid
        if score > -0.78:
            return self.body_mid if score > -0.35 else self.shade
        return self.dark

    def rivet(self, light: float) -> RGB:
        """Paint a raised armor rivet clearly visible against its surrounding plate."""
        return self.rivet_hi if light > -1.0 else self.body_warm

    def trunk(self, spot: Spot) -> RGB | None:
        """Paint breastplate, backplate, side straps, waist belt, and articulated fauld lames."""
        if spot.y > self.SKIRT_END:
            return None
        neck = ARMOR_NECK.get(spot.side, ())
        if spot.y < len(neck) and spot.half >= 8 - neck[spot.y]:
            return None
        light = drape(spot) if spot.y < BELT.start else skirt_light(spot)
        neck_rim = spot.y < len(neck) and spot.half >= 7 - neck[spot.y]
        if neck_rim:
            return self.dark if spot.y > 0 else self.ridge_hi

        # Side leather straps with metal rivets hold front and back plates across the ribs.
        if spot.across and spot.x in (3, 4):
            if spot.y in (5, 11, 16, 20):
                return self.rivet(light + 0.5)
            return STRAP.at(spot, light - 0.3)

        # Articulated horizontal plate seams separating gorget, cuirass, and fauld lames.
        if spot.y in (12, 18, 22):
            return self.dark
        if spot.y == 15:
            return STRAP.at(spot, light - 0.2)

        # Faint bevel highlight right beneath each horizontal waist/fauld seam.
        if spot.y in (13, 19) and not spot.across:
            light += 0.32

        # Center vertical keel ridge running cleanly down breastplate and backplate.
        if spot.side in ("north", "south") and spot.y >= 2 and spot.y not in (15, 18):
            if spot.y in (19, 20, 21) and spot.half == 7:
                return None if spot.y == 21 else self.dark
            if spot.x == 7:
                return self.ridge_hi if light > -0.7 else self.hi
            if spot.x == 8:
                return self.shade if light > -0.5 else self.dark

        # Corner and belt rivets anchoring lames and side edges.
        if spot.side in ("north", "south") and (
            (spot.y in (3, 11, 17, 21) and spot.half in (1, 5))
            or (spot.y == 16 and spot.half == 7)
        ):
            return self.rivet(light + 0.6)

        # Waist belt with centered buckle highlights.
        if spot.y == 16:
            if spot.side == "north" and spot.x in (6, 9):
                return self.rivet(light + 0.6)
            return STRAP.at(spot, light + 0.1)

        # Subtle darker vertical bevel framing breastplate and backplate flanks.
        if spot.side in ("north", "south") and spot.half == 0:
            return self.shade if spot.x == 0 else self.dark
        return self.plate_tone(spot, light + (0.28 if spot.side == "north" else -0.05))

    def arm(self, spot: Spot) -> RGB | None:
        """Paint layered shoulder pauldron and upper-arm rerebrace, keeping armpit and elbow free."""
        if spot.side == "east":
            p_end = self.PAULDRON_OUTER
        elif spot.side in ("north", "south"):
            p_end = self.PAULDRON_SIDE
        else:
            p_end = self.PAULDRON_INNER
        light = limb_light(spot)

        if spot.y <= p_end:
            if spot.y == p_end or (spot.y == 3 and spot.side != "west"):
                return self.dark
            if spot.y == 4 and spot.side != "west":
                light += 0.35
            if (
                spot.y in (1, 5)
                and spot.side in ("east", "north", "south")
                and spot.half == 1
            ):
                return self.rivet(light + 0.6)
            return self.plate_tone(spot, light + 0.40)

        # Upper-arm plate cuff leaves gap rows 12..15 above the elbow joint.
        if spot.y in self.REREBRACE:
            if spot.side == "west":
                return STRAP.at(spot, light - 0.4) if spot.y == 9 else None
            if spot.y in (self.REREBRACE.start, self.REREBRACE[-1]):
                return self.dark
            if spot.y == 9 and spot.half == 1:
                return self.rivet(light + 0.5)
            return self.plate_tone(spot, light + 0.25)
        return None

    def thigh(self, spot: Spot) -> RGB | None:
        """Paint clean front thigh cuisse plate leaving hip and knee joints exposed."""
        if spot.y not in self.CUISSE:
            return None
        light = limb_light(spot)
        if spot.side == "north":
            if spot.y in (self.CUISSE.start, self.CUISSE[-1]):
                return self.dark
            if spot.x == 3:
                return self.ridge_hi if light > -1.0 else self.hi
            if spot.x == 4:
                return self.shade if light > -0.6 else self.dark
            if spot.y in (4, 10) and spot.x in (1, 6):
                return self.rivet(light + 0.6)
            return self.plate_tone(spot, light + 0.35)
        if spot.y in (5, 9):
            return (
                self.rivet(light + 0.4)
                if spot.side == "east" and spot.x == 6
                else STRAP.at(spot, light - 0.3)
            )
        return None

    def shin(self, spot: Spot) -> RGB | None:
        """Paint clean front shin greave leaving knee (0..3) and ankle (16..17) open."""
        if spot.y not in self.GREAVE:
            return None
        light = limb_light(spot)
        if spot.side == "north":
            if spot.y in (self.GREAVE.start, self.GREAVE[-1]):
                return self.dark
            if spot.x == 3:
                return self.ridge_hi if light > -1.0 else self.hi
            if spot.x == 4:
                return self.shade if light > -0.6 else self.dark
            if spot.y in (5, 14) and spot.x in (1, 6):
                return self.rivet(light + 0.6)
            return self.plate_tone(spot, light + 0.35)
        if spot.y in (7, 13):
            return (
                self.rivet(light + 0.4)
                if spot.side == "east" and spot.x == 6
                else STRAP.at(spot, light - 0.3)
            )
        return None

    def shoulder_top(self, x: int, y: int) -> RGB | None:
        """Cover shoulder plates across the top of the chest with trim seams and rivets."""
        if not 0 <= min(x, 15 - x) <= 4:
            return None
        spot = Spot("up", x, y, x, 16)
        if min(x, 15 - x) == 4:
            return self.dark
        if min(x, 15 - x) == 2 and y in (2, 5):
            return self.rivet(0.5)
        return self.plate_tone(spot, 0.40)

    def arm_top(self, x: int, y: int) -> RGB | None:
        """Close the top face of the layered shoulder pauldron."""
        spot = Spot("up", x, y, x, 8)
        if x in (0, 5) or y in (0, 7):
            return self.dark
        if x == 2 and y == 3:
            return self.rivet(0.5)
        return self.plate_tone(spot, 0.45)

    def forge(self) -> Grid:
        """Assemble the full plate armor entity texture sheet."""
        sheet = Sheet()
        sheet.wrap(TRUNK, self.trunk, outer=True)
        sheet.face("chest", "up", self.shoulder_top, outer=True)
        sheet.wrap(ARM[:1], self.arm, outer=True)
        sheet.face("upper_arm_r", "up", self.arm_top, outer=True)
        sheet.wrap((LEG[0],), self.thigh, outer=True)
        sheet.wrap((("shin_r", 0),), self.shin, outer=True)
        sheet.mirror()
        return sheet.rows


def build(out: Output) -> None:
    """Emit all dye powders, cement, clinker, metal plates, and plate armor assets."""
    painter = IndustryPainter()
    textures: dict[str, Painter] = {
        "cement": painter.cement_powder,
        "clinker": painter.clinker_nodule,
    }

    for name, rgb in DYES.items():
        tone = DyeTone.from_rgb(name, rgb)
        out.icons({f"dye_{name}": DYE_BOWL_SPRITE}, tone.icon_palette())
        textures[f"dye_{name}"] = lambda rng, t=tone: painter.pigment_powder(rng, t)

    out.icons({"cement": POWDER_PILE_SPRITE}, CEMENT_PALETTE)
    out.icons({"clinker": CLINKER_SPRITE}, CLINKER_PALETTE)

    for metal_name, ramp, is_steel in PLATE_METALS:
        pal = painter.plate_icon_palette(ramp, steel=is_steel)
        out.icons({f"{metal_name}_plate": PLATE_SPRITE}, pal)
        out.icons({f"{metal_name}_plate_armor": PLATE_ARMOR_SPRITE}, pal)
        textures[f"{metal_name}_plate"] = lambda rng, r=ramp, s=is_steel: (
            painter.metal_plate(rng, r, steel=s)
        )
        out.picture(
            f"entity/{metal_name}_plate_armor",
            PlateArmor(ramp, steel=is_steel).forge(),
        )

    out.paint(f"{TEXTURES}/item3d", "industry", textures)
