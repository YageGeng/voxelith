"""Paint the smith and the relic hunter, who live in villages and hamlets.

They reuse the skeleton, sheet layout, lighting helpers, and base ``Trader`` class from
``skin.py``, ``garments.py``, and ``traders.py`` without altering any existing trader sheet.
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence

from canvas import RGB, blend_rgb
from common import Output
from garments import FLAX, WOOD, Coat
from skin import (
    ARM,
    BELT,
    BRACER,
    BRASS,
    STRAP,
    TRUNK,
    Dyes,
    Head,
    Material,
    Sheet,
    Spot,
    drape,
    leather,
    limb_light,
    linen,
    motif,
    paint_pouch,
    paint_skirt,
    plain,
    scatter,
    twill,
)
from traders import COALY, RAVEN, SOOT, UMBRA, Trader, even, forward, mirrored

# Skin tones distinct from the four existing traders.
SMITH_SKIN = Material.of((66, 40, 30), (124, 78, 56), (158, 106, 78), plain)
AGED_SKIN = Material.of((120, 96, 82), (186, 158, 136), (210, 184, 162), plain)
# Hair and beard ramps.
SALT_PEPPER = Material.of((74, 74, 78), (144, 142, 138), (206, 204, 198), plain)
# Smith palette: washed brick shirt, charcoal-black hide apron, raw linen sweatband, forged steel.
BRICK = Material.of((72, 28, 24), (138, 60, 48), (168, 86, 70), linen)
CHAR_APRON = Material.of((16, 15, 17), (40, 37, 38), (66, 62, 62), leather)
SWEATBAND = Material.of((112, 96, 76), (182, 164, 134), (208, 192, 164), linen)
STEEL = Material.of((70, 74, 80), (136, 142, 150), (196, 202, 210), plain)
# Relic trader palette: faded forest-green coat, worn felt hat, antique copper, ochre scarf, map tube.
FOREST = Material.of((20, 32, 24), (48, 70, 54), (76, 100, 80), twill)
FELT = Material.of((32, 26, 24), (68, 60, 52), (98, 88, 76), twill)
SCARF = Material.of((94, 66, 22), (174, 130, 54), (206, 164, 84), linen)
COPPER = Material.of((92, 48, 24), (176, 106, 54), (220, 156, 88), plain)
MAP_TUBE = Material.of((52, 32, 20), (114, 74, 42), (150, 104, 64), leather)
PARCHMENT: RGB = (218, 206, 174)


# --- The smith trader -------------------------------------------------------------------------


class BrickShirt(Coat):
    """A washed brick-red coarse linen shirt with sleeves rolled above the elbow."""

    lining = BRICK
    hem: Mapping[str, Sequence[int]] = dict.fromkeys(
        ("north", "south", "east", "west"), (0,) * 8
    )
    # Match OreTrader's rolled sleeve length so elbows and forearms remain bare.
    wrist = 13
    ROLL = range(10, 14)

    def body(self, spot: Spot, light: float) -> RGB:
        """Keep the weave plain except for a crisp neckline trim and side seam."""
        if spot.side == "north" and self.beside_neckline(spot):
            return BRICK.at(spot, light + 1.1)
        seam = spot.across and spot.x == 4
        return BRICK.at(spot, light - 1.1 * seam)

    def sleeve(self, spot: Spot, light: float) -> RGB:
        """Roll the linen cuff twice just above the elbow."""
        if spot.y in self.ROLL:
            step = (1.7, 0.5, 1.3, -1.3)[spot.y - self.ROLL.start]
            return BRICK.at(spot, light + step)
        return BRICK.at(spot, light - 1.5 * (spot.y == self.ROLL.start - 1))

    def belt(self, spot: Spot, light: float) -> RGB:
        """Tie a plain dark strap beneath the apron."""
        return STRAP.at(spot, light)


class SmithTrader(Trader):
    """A blacksmith in her forties with dark-brown skin, a short bun, sweatband, and black apron."""

    dyes = Dyes(SMITH_SKIN, BRICK, UMBRA, COALY)
    neck = SMITH_SKIN
    head = Head(
        skin=SMITH_SKIN,
        hair=RAVEN,
        hang=even(
            (7, 7, 6, 5, 4, 3, 3, 3, 4, 4, 3, 3, 3, 3),
            (3, 3, 3, 2, 2, 2, 2),
            (7, 8, 7, 7, 8, 7, 8),
        ),
        corner=(0, 6),
        face=mirrored(
            (
                "..bbb..",
                ".......",
                "..lwpi.",
                "...wi..",
                ".sa..d.",
                ".......",
                "....mmm",
            )
        ),
        colors={
            "b": RAVEN.tone(-0.4),
            "l": (36, 22, 18),
            "w": (224, 218, 206),
            "i": (76, 52, 36),
            "p": (24, 18, 18),
            "d": SMITH_SKIN.tone(-1.0),
            "s": blend_rgb(SMITH_SKIN.tone(0.0), SOOT, 0.24),
            "a": blend_rgb(SMITH_SKIN.tone(0.0), SOOT, 0.32),
            "m": (96, 50, 44),
        },
    )
    # Fuller rounded hair knot resting at the nape, pinned with a thin iron hairpin.
    BUN_COIL = (
        "...dddd",
        "..dhhhd",
        "..dhddh",
        "..dhhhh",
        "...dhdd",
        "....ddd",
    )
    # Apron dimensions match OreTrader's knee-length silhouette while using charcoal hide.
    BIB = 4
    APRON_HEM: Mapping[str, Sequence[int]] = {
        "north": (40, 41, 41, 41, 41, 41, 41, 40),
        "south": (0,) * 8,
        "east": (0, 0, 0, 0, 39, 40, 40, 40),
        "west": (40, 40, 40, 39, 0, 0, 0, 0),
    }

    def sweatband(self, spot: Spot) -> RGB | None:
        """Tie a coarse faded-linen sweatband cleanly around the forehead above the brows."""
        if spot.y not in (3, 4):
            return None
        # Slight horizontal weave band with shaded bottom edge and knot tail at the nape.
        shade = 0.8 if spot.y == 3 else -0.8
        if spot.side == "south" and spot.x in (6, 7, 8, 9):
            return SWEATBAND.at(spot, shade - 0.6)
        return SWEATBAND.at(spot, shade - 0.4 * spot.across)

    def nape_bun(self, spot: Spot) -> RGB | None:
        """Gather her black hair into a tight short bun at the back of the head."""
        if spot.side != "south":
            return None
        # Diagonal thin wooden hairpin tucked through the lower edge of the knot.
        if (spot.x, spot.y) in ((9, 5), (8, 6), (7, 7), (6, 8)):
            return WOOD.tone(1.0 if spot.x >= 8 else 0.0)
        key = motif(self.BUN_COIL, spot.half, spot.y - 4)
        return {"h": RAVEN.tone(1.5), "d": RAVEN.tone(-2.0)}.get(key)

    def apron(self, spot: Spot) -> RGB | None:
        """Drape the thick charcoal-black leather apron over the brick-red shirt."""
        light = drape(spot)
        if spot.side == "south":
            crossed = min(abs(spot.x - spot.y), abs(15 - spot.x - spot.y)) <= 1
            return STRAP.at(spot, light + 0.7) if crossed and spot.y < 17 else None
        if spot.across:
            edge = 10 - forward(spot)
            if forward(spot) < 4 or spot.y < 10 + edge:
                return None
            return CHAR_APRON.at(spot, light - 1.1 * (spot.y == 10 + edge))
        if spot.y < self.BIB:
            return STRAP.at(spot, light + 0.7) if spot.half in (2, 3) else None
        side = max(0, 2 - max(0, spot.y - 9))
        if spot.half < side:
            return None
        if spot.y == self.BIB + 1 and spot.half == 3:
            return BRASS.tone(0.8)
        border = spot.y == self.BIB or (spot.half == side and spot.y < 12)
        pocket = spot.half >= 5 and 8 <= spot.y <= 13
        rim = pocket and (spot.y in (8, 13) or spot.half == 5)
        return CHAR_APRON.at(
            spot, light + 0.4 - 1.4 * border - 1.2 * rim + 0.6 * (pocket and not rim)
        )

    def lap(self, spot: Spot) -> RGB:
        """Shade the lower charcoal apron with subtle soot accumulation toward the knees."""
        light = 0.6 - 0.05 * (spot.y - BELT.stop) - 0.8 * spot.across
        col = CHAR_APRON.at(spot, light - 1.2 * (spot.y == BELT.stop))
        if spot.y >= 34:
            soot_amt = min(0.42, (spot.y - 33) * 0.06)
            return blend_rgb(col, SOOT, soot_amt)
        return col

    def bracers(self, spot: Spot) -> RGB | None:
        """Strap protective riveted leather bracers around both bare forearms."""
        if spot.y not in BRACER:
            return None
        light = limb_light(spot)
        if spot.y in (BRACER.start, BRACER[-1]):
            return STRAP.at(spot, light - 0.4)
        if (
            spot.side == "east"
            and spot.y in (BRACER.start + 2, BRACER[-1] - 2)
            and spot.x in (2, 5)
        ):
            return BRASS.tone(0.6)
        return STRAP.at(spot, light + 0.5)

    def dress(self, sheet: Sheet) -> None:
        """Dress the smith in shirt, bracers, apron, belt, sweatband, bun, and soot."""
        sheet.wrap((("head", 0),), self.sweatband, outer=True)
        sheet.wrap((("head", 0),), self.nape_bun, outer=True)
        sheet.lay(BrickShirt().sew())
        sheet.wrap(ARM[1:], self.bracers, outer=True)
        sheet.wrap(TRUNK, self.apron, outer=True)
        sheet.face(
            "chest",
            "up",
            lambda x, _y: STRAP.tone(0.8) if min(x, 15 - x) in (2, 3) else None,
            outer=True,
        )

        def girdle(spot: Spot) -> RGB | None:
            """Buckle the heavy belt over the charcoal apron."""
            if spot.y not in BELT:
                return None
            if spot.side == "north" and spot.half >= 6:
                hole = spot.half == 7 and spot.y == BELT.start + 1
                return STRAP.tone(-3.0) if hole else BRASS.tone(0.5)
            return STRAP.at(spot, 0.8 - (spot.y - BELT.start) - 0.8 * spot.across)

        sheet.wrap(TRUNK[1:], girdle, outer=True)
        paint_skirt(
            sheet, self.lap, self.APRON_HEM, lambda spot: CHAR_APRON.at(spot, -1.6)
        )
        paint_pouch(sheet, CHAR_APRON)

        def hand_soot(spot: Spot) -> RGB | None:
            """Dust the hands and lower wrists with forge charcoal."""
            above = 27 + round(2 * scatter(spot.around // 2, 0, 131)) - spot.y
            if above > 1:
                return None
            base = SMITH_SKIN.tone(0.3 * limb_light(spot) if spot.y < 30 else 0.0)
            return blend_rgb(base, SOOT, 0.25 if above > 0 else 0.48)

        sheet.wrap((ARM[1], ("hand_r", 30)), hand_soot)
        for end in ("up", "down"):
            sheet.face(
                "hand_r",
                end,
                lambda _x, _y: blend_rgb(SMITH_SKIN.tone(0.0), SOOT, 0.45),
                outer=False,
            )

    def finish(self, sheet: Sheet) -> None:
        """Tuck a small wood-handled steel chisel upright inside the front belt."""

        def chisel(spot: Spot) -> RGB | None:
            """Draw the chisel handle above the belt and its steel blade below."""
            if spot.side != "north" or spot.x not in (11, 12):
                return None
            if 12 <= spot.y <= 15:
                return WOOD.tone(1.3 if spot.x == 11 else -0.6)
            if spot.y == 16:
                return BRASS.tone(0.9 if spot.x == 11 else -0.4)
            if spot.y == 17:
                # Tucked behind the top rim of the belt.
                return None
            if 20 <= spot.y <= 24:
                bevel = 1.9 if spot.y == 24 else (0.8 if spot.x == 11 else -0.9)
                return STEEL.tone(bevel)
            return None

        sheet.wrap(TRUNK, chisel, outer=True)


# --- The relic trader -------------------------------------------------------------------------


class ForestCoat(Coat):
    """A faded dark-green long coat with brass buttons and turned-back worn cuffs."""

    lining = FOREST
    hem: Mapping[str, Sequence[int]] = {
        "north": (41, 41, 41, 41, 41, 41, 41, 41),
        "south": (41, 41, 41, 41, 41, 41, 41, 41),
        "east": (41, 41, 41, 41, 41, 41, 41, 41),
        "west": (41, 41, 41, 41, 41, 41, 41, 41),
    }
    CUFF = 23
    BUTTONS = (7, 11, 15, 22, 26, 30, 34)

    def body(self, spot: Spot, light: float) -> RGB:
        """Tailor a long vertical placket fastened with weathered copper-brass buttons."""
        if spot.side == "north" and self.beside_neckline(spot):
            return FLAX.at(spot, light - 0.6)
        if spot.side == "north" and spot.x == 8:
            return FOREST.at(spot, light - 1.5)
        if spot.side == "north" and spot.x == 7:
            if spot.y in self.BUTTONS:
                return COPPER.tone(1.0)
            return FOREST.at(spot, light + 0.5)
        if (spot.across and spot.x == 4) or (spot.side == "south" and spot.x == 7):
            light -= 1.0
        if spot.y >= 39:
            return FOREST.at(spot, light - 1.2)
        return FOREST.at(spot, light)

    def sleeve(self, spot: Spot, light: float) -> RGB:
        """Fold over a narrow dark cuff accented with a tiny brass button."""
        if spot.y >= self.CUFF:
            if spot.y == self.CUFF + 1 and spot.side == "east" and spot.x == 4:
                return COPPER.tone(0.8)
            return FOREST.at(
                spot, light - (1.4 if spot.y in (self.CUFF, self.wrist) else 0.3)
            )
        return FOREST.at(spot, light - 1.2 * (spot.y == self.CUFF - 1))

    def belt(self, spot: Spot, light: float) -> RGB:
        """Buckle a slim aged-leather belt with a copper clasp."""
        if spot.side == "north" and spot.half == 7:
            return COPPER.tone(light + 0.4)
        return STRAP.at(spot, light)


class RelicTrader(Trader):
    """A tall-looking old relic hunter in a felt hat, monocle, green coat, and ochre scarf."""

    dyes = Dyes(AGED_SKIN, FLAX, UMBRA, COALY)
    neck = FLAX
    head = Head(
        skin=AGED_SKIN,
        hair=SALT_PEPPER,
        hang=even(
            (8, 8, 7, 6, 5, 4, 4, 4, 4, 4, 4, 4, 4, 4),
            (4, 4, 4, 4, 4, 4, 4),
            (8, 9, 8, 9, 9, 8, 9),
        ),
        corner=(0, 6),
        face=mirrored(
            (
                "..bbb..",
                ".......",
                "...wpi.",
                "....i..",
                "..d....",
                ".......",
                ".......",
            )
        ),
        colors={
            "b": SALT_PEPPER.tone(0.4),
            "w": (224, 220, 210),
            "i": (86, 102, 108),
            "p": (28, 28, 32),
            "d": AGED_SKIN.tone(-1.2),
        },
    )
    # Narrow tapered salt-and-pepper beard starting below the monocle (half front from row 10).
    BEARD = (
        "....lll",
        "b...mmm",
        "bb.bbbb",
        ".bbbbbb",
    )
    BEARD_SIDE = (
        ".........b....",
        "..........b...",
        "..........bb..",
        "...........bbb",
        "...........bbb",
        "............bb",
    )
    # Monocle outer copper ring around viewer's left eye (x=3..5, y=8..9 on head north).
    # Chain trails down the outer cheek side so it never crosses the mustache.
    # Leaves all w/p/i eye pixels transparent on outer layer so eye stays completely visible.
    MONOCLE_RING = (
        ".ccc.",
        "c...c",
        "c...c",
        ".ccc.",
        "d....",
        "d....",
        "d....",
    )
    HAT_BAND = 2

    def felt_hat(self, spot: Spot) -> RGB | None:
        """Shape a rounded worn felt crown with a copper band and narrow drooping brim."""
        if spot.y == self.HAT_BAND:
            return COPPER.tone(-0.4 if not spot.across else -1.1)
        if spot.y < self.HAT_BAND:
            return FELT.at(spot, 0.2 - 0.5 * spot.y)
        if spot.y == 3:
            # Narrow brim edge catching overhead light.
            return FELT.at(spot, 1.4 - 0.6 * spot.across)
        if spot.y == 4:
            # Shaded brim underside, slightly notched at outer corners to look rounded.
            if spot.across and spot.x in (0, 13):
                return None
            if not spot.across and spot.half == 0:
                return None
            return FELT.at(spot, -1.8)
        return None

    def felt_hat_top(self, x: int, y: int) -> RGB:
        """Shape a weathered domed felt crown with a soft center crease and darker brim edge."""
        dx = abs(x - 6.5)
        dy = abs(y - 6.5)
        dist = max(dx, dy) + 0.35 * min(dx, dy)
        crease = -0.9 if (abs(x - 6.5) <= 0.6 and 3 <= y <= 10) else 0.0
        if dist < 4.5:
            return FELT.at(Spot("up", x, y, x, 14), 1.3 - 0.25 * dist + crease)
        if dist < 5.5:
            return FELT.at(Spot("up", x, y, x, 14), -0.3)
        return FELT.at(Spot("up", x, y, x, 14), -1.4)

    def beard(self, spot: Spot) -> RGB | None:
        """Comb a narrow salt-and-pepper beard downward from the cheeks past the chin."""
        if spot.side == "south":
            return None
        if spot.side == "north":
            key = motif(mirrored(self.BEARD), spot.x, spot.y - 10)
        else:
            key = motif(self.BEARD_SIDE, forward(spot), spot.y - 8)
        if key == "m":
            return AGED_SKIN.tone(-3.2)
        if key == ".":
            return None
        strand = spot.half if spot.side == "north" else forward(spot)
        streak = 1.6 * (scatter(strand, spot.y // 2, 149) - 0.5)
        lift = 1.4 if key == "l" else 0.2
        return SALT_PEPPER.tone(streak + lift - 0.22 * (spot.y - 10))

    def monocle(self, spot: Spot) -> RGB | None:
        """Frame the right eye with an antique copper monocle and thin trailing chain."""
        if spot.side != "north":
            return None
        # Eye pixels on right eye sit at x=3,4,5 and y=8,9; frame strictly around them.
        key = motif(self.MONOCLE_RING, spot.x - 2, spot.y - 7)
        if key == "c":
            return COPPER.tone(1.2 if spot.y <= 8 else -0.2)
        if key == "d":
            return COPPER.tone(-1.2)
        return None

    def beard_tip(self, spot: Spot) -> RGB | None:
        """Extend the long tapered beard down across the neck and upper chest."""
        if spot.side != "north":
            return None
        if spot.y <= 3 and spot.half >= 1:
            streak = 1.5 * (scatter(spot.x, spot.y, 157) - 0.5)
            return SALT_PEPPER.tone(streak + 0.3 - 0.3 * spot.y)
        if spot.y == 4 and spot.half >= 2:
            return SALT_PEPPER.tone(-0.4)
        return None

    def chest_beard(self, spot: Spot) -> RGB | None:
        """Carry the pointed grizzled beard tip gracefully over the top of the scarf."""
        if spot.side != "north":
            return None
        if spot.y in (0, 1) and spot.half >= 5:
            streak = 1.4 * (scatter(spot.x, spot.y, 163) - 0.5)
            return SALT_PEPPER.tone(streak + 0.5 - 0.4 * spot.y)
        if spot.y in (2, 3) and spot.half >= 6:
            return SALT_PEPPER.tone(-0.2 - 0.4 * (spot.y - 2))
        return None

    def scarf(self, spot: Spot) -> RGB | None:
        """Wrap a frayed ochre-yellow scarf around the neck with a long worn tail down the chest."""
        depth = 2
        if spot.y <= depth:
            rib = 0.8 if (spot.y + spot.around // 3) % 2 == 0 else -0.7
            return SCARF.at(spot, rib - 0.4 * spot.across)
        # Long frayed ochre scarf end hanging down viewer's left chest side.
        if spot.side == "north" and spot.x in (9, 10, 11) and spot.y <= 14:
            if spot.y == 14 and spot.x == 10:
                return None
            if spot.y == 13 and spot.x == 11:
                return None
            wear = -1.1 if spot.y >= 12 else 0.0
            stripe = 1.1 if spot.y in (9, 10) else 0.0
            return SCARF.at(spot, 0.5 - 0.8 * (spot.x == 11) + wear + stripe)
        return None

    def map_tube_and_strap(self, spot: Spot) -> RGB | None:
        """Sling a thick cylindrical leather map tube diagonally across the back."""
        if spot.side == "north":
            # Narrow cross-strap running diagonally from right shoulder to left hip satchel.
            diag = spot.x - round(spot.y * 0.5)
            if diag in (3, 4) and 1 <= spot.y <= 18:
                return STRAP.at(spot, 0.7 if diag == 3 else -0.5)
            return None
        if spot.side == "south":
            # Chunky cylindrical leather map tube with brass end-caps and rolled parchment.
            center = 3.2 + spot.y * 0.54
            dist = spot.x - center
            if 1 <= spot.y <= 16 and abs(dist) <= 2.35:
                cyl = 1.2 - 0.85 * abs(dist) - (0.7 if dist < -0.5 else 0.0)
                if spot.y in (1, 2):
                    return PARCHMENT if abs(dist) < 1.25 else COPPER.tone(0.8)
                if spot.y in (3, 4, 14, 15, 16):
                    return COPPER.tone(cyl + 0.3)
                # Diagonal leather strap band wrapped around the tube middle.
                if spot.y in (8, 9):
                    return STRAP.at(spot, cyl - 0.4)
                return MAP_TUBE.at(spot, cyl)
        return None

    def dress(self, sheet: Sheet) -> None:
        """Put on the long green coat, ochre scarf, map tube, satchel, beard, hat, and monocle."""
        sheet.lay(ForestCoat().sew())
        sheet.wrap(TRUNK, self.map_tube_and_strap, outer=True)
        sheet.wrap(TRUNK, self.scarf, outer=True)
        sheet.wrap(TRUNK[:1], self.chest_beard, outer=True)
        sheet.face(
            "chest",
            "up",
            lambda x, _y: SCARF.tone(0.6 - x % 2) if min(x, 15 - x) >= 2 else None,
            outer=True,
        )
        # Small leather satchel hanging from the belt.
        paint_pouch(sheet, MAP_TUBE)
        sheet.wrap(
            (("neck", 0),),
            lambda spot: SCARF.at(spot, -0.4 if spot.y < 3 else 0.4),
            outer=True,
        )
        sheet.wrap((("neck", 0),), self.beard_tip, outer=True)
        sheet.wrap((("head", 0),), self.beard, outer=True)
        sheet.face(
            "head",
            "down",
            lambda _x, y: SALT_PEPPER.tone(-1.8) if y < 6 else None,
            outer=True,
        )
        sheet.wrap((("head", 0),), self.monocle, outer=True)
        sheet.wrap((("head", 0),), self.felt_hat, outer=True)
        sheet.face("head", "up", self.felt_hat_top, outer=True)


# Each by the name in its price list, `traders/<name>.json`.
SETTLERS: dict[str, type[Trader]] = {
    "smith": SmithTrader,
    "relic": RelicTrader,
}


def build(out: Output) -> None:
    """Collect the skins of the smith and relic traders."""
    for name, trader in SETTLERS.items():
        out.picture(f"entity/trader_{name}", trader().paint())
