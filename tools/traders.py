"""Paint the four traders, each a whole skin with the clothes already on it.

They share the sheet, the light and the body parts of the traveler and the cut of the garments, but
every one has a skin, a face, hair and clothes of their own.
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence

from canvas import RGB, Grid, blend_rgb
from common import Output
from garments import CORD, FLAX, HIDE, WOOD, WOOL, Coat, FlaxShirt
from skin import (
    ARM,
    BELT,
    BRASS,
    OCHRE,
    SIDES,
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
    paint_bun,
    paint_hands,
    paint_legs,
    paint_pouch,
    paint_roll,
    paint_skirt,
    paint_under,
    plain,
    scatter,
    twill,
)


def plait(x: int, y: int) -> float:
    """Plait flat straw, two stalks over and two under."""
    return 0.7 if (x // 2 + y) % 2 else -0.5


# Skins, all a little ashen like the one of the traveler
RUDDY = Material.of((110, 78, 70), (182, 144, 124), (206, 174, 154), plain)
SUNBURNT = Material.of((88, 56, 44), (152, 106, 78), (182, 138, 104), plain)
PALE = Material.of((146, 116, 102), (216, 188, 164), (234, 212, 192), plain)
DUSKY = Material.of((52, 36, 36), (112, 82, 72), (142, 110, 96), plain)
# Hair
GREY = Material.of((92, 90, 94), (166, 164, 162), (212, 210, 204), plain)
UMBER = Material.of((36, 26, 22), (82, 58, 42), (116, 88, 62), plain)
RAVEN = Material.of((18, 17, 24), (44, 41, 54), (82, 79, 98), plain)
# Cloth, leather and straw
COARSE = Material.of((30, 28, 34), (66, 62, 68), (92, 88, 92), linen)
UMBRA = Material.of((34, 28, 28), (74, 62, 56), (100, 86, 76), twill)
APRON = Material.of((58, 38, 28), (126, 88, 60), (160, 118, 82), leather)
STRAW = Material.of((118, 92, 50), (196, 166, 98), (226, 202, 140), plait)
MOSS = Material.of((40, 50, 32), (86, 102, 60), (116, 132, 84), linen)
LOAM = Material.of((56, 44, 36), (116, 94, 72), (146, 122, 96), twill)
INDIGO = Material.of((26, 32, 60), (56, 70, 114), (86, 102, 146), twill)
MADDER = Material.of((80, 38, 34), (142, 72, 58), (174, 102, 80), linen)
SLATE = Material.of((36, 46, 48), (78, 94, 94), (108, 124, 120), plain)
RUST = Material.of((88, 38, 26), (162, 80, 48), (194, 114, 74), linen)
SAND = Material.of((84, 70, 54), (150, 128, 98), (178, 158, 128), linen)
COALY = Material.of((22, 20, 22), (58, 50, 48), (88, 78, 72), leather)
RUSSET = Material.of((44, 24, 24), (100, 58, 48), (138, 88, 70), leather)
SOOT: RGB = (46, 42, 44)


def mirrored(halves: Sequence[str]) -> tuple[str, ...]:
    """Complete drawings from their left half, so that both eyes are alike."""
    return tuple(half + half[::-1] for half in halves)


def even(
    east: Sequence[int], north: Sequence[int], south: Sequence[int]
) -> Mapping[str, Sequence[int]]:
    """Hang the hair alike on both sides. The front and the back are given by halves."""
    return {
        "east": tuple(east),
        "north": (*north, *reversed(north)),
        "west": tuple(reversed(east)),
        "south": (*south, *reversed(south)),
    }


def forward(spot: Spot) -> int:
    """Count the columns of a narrow side from the back to the front."""
    return spot.x if spot.side == "east" else spot.width - 1 - spot.x


class Trader:
    """A figure below its clothes. Every trader dresses it."""

    dyes: Dyes
    head: Head
    # What closes the neck
    neck: Material

    def dress(self, sheet: Sheet) -> None:
        """Put the clothes on the right limbs, the trunk and the head."""
        raise NotImplementedError

    def finish(self, sheet: Sheet) -> None:
        """Add what only one of the two sides has."""

    def nape(self, spot: Spot) -> RGB | None:
        """Bare the skin below the hair on the back."""
        below = spot.y - self.head.hang["south"][spot.x]
        if spot.side != "south" or below < 0:
            return None
        return self.dyes.skin.tone(-1.0 - 0.8 * (below == 0) - 0.8 * (spot.y == 13))

    def paint(self) -> Grid:
        """Paint the whole figure."""
        sheet, skin = Sheet(), self.dyes.skin
        self.head.paint(sheet)
        sheet.wrap((("head", 0),), self.nape)
        sheet.wrap(
            (("neck", 0),), lambda spot: self.neck.at(spot, -2.0 if spot.y < 3 else -1)
        )
        for end in ("up", "down"):
            sheet.cap("neck", end, self.neck, -3.0)
        paint_under(sheet, self.dyes)
        paint_legs(sheet, self.dyes)
        # Bare arms take the light of the hands on all sides, with a soft edge only.
        sheet.wrap(ARM, lambda spot: skin.tone(0.4 * limb_light(spot)))
        for part, _ in ARM:
            for end in ("up", "down"):
                sheet.cap(part, end, skin)
        paint_hands(sheet, skin)
        self.dress(sheet)
        sheet.mirror()
        self.finish(sheet)
        return sheet.rows


# --- The ore trader ---------------------------------------------------------------------------


class RolledShirt(Coat):
    """A coarse dark shirt, tucked in, with its sleeves rolled up above the elbow."""

    lining = COARSE
    hem: Mapping[str, Sequence[int]] = dict.fromkeys(
        ("north", "south", "east", "west"), (0,) * 8
    )
    # The last row of the rolled sleeve, right above the elbow
    wrist = 13
    ROLL = range(10, 14)

    def body(self, spot: Spot, light: float) -> RGB:
        """Leave the cloth plain but for a border at the neck and the seams."""
        if spot.side == "north" and self.beside_neckline(spot):
            return COARSE.at(spot, light + 1.2)
        seam = spot.across and spot.x == 4
        return COARSE.at(spot, light - 1.2 * seam)

    def sleeve(self, spot: Spot, light: float) -> RGB:
        """Turn the end of the sleeve over twice."""
        if spot.y in self.ROLL:
            return COARSE.at(
                spot, light + (1.8, 0.6, 1.4, -1.2)[spot.y - self.ROLL.start]
            )
        return COARSE.at(spot, light - 1.6 * (spot.y == self.ROLL.start - 1))

    def belt(self, spot: Spot, light: float) -> RGB:
        """Buckle a dark strap."""
        return STRAP.at(spot, light)


class OreTrader(Trader):
    """A sturdy smith's friend with a full grey beard and a thick apron, black from the coal."""

    dyes = Dyes(RUDDY, COARSE, UMBRA, COALY)
    neck = COARSE
    head = Head(
        skin=RUDDY,
        hair=GREY,
        hang=even(
            (9, 9, 8, 7, 6, 5, 4, 4, 5, 5, 4, 3, 3, 3),
            (3, 3, 2, 2, 3, 2, 2),
            (9, 10, 9, 9, 10, 9, 10),
        ),
        corner=(0, 4),
        face=mirrored(
            (
                ".......",
                "..bbbb.",
                "...bbbd",
                "...wpi.",
                "...uuu.",
            )
        ),
        colors={
            "b": GREY.tone(-0.6),
            "d": RUDDY.tone(-1.2),
            "w": (222, 218, 208),
            "i": (92, 118, 128),
            "p": (30, 30, 36),
            "u": RUDDY.tone(-1.6),
        },
    )
    # The beard on half of the front from row 8 on, and on a side from back to front: b hair, l the
    # light moustache, m the dark of the mouth
    BEARD = (
        "b......",
        "bb.....",
        "bbbllll",
        "bbbllmm",
        "bbbbbbb",
        "bbbbbbb",
    )
    BEARD_SIDE = (
        ".........bb...",
        ".........bb...",
        ".........bbb..",
        ".........bbbbb",
        "........bbbbbb",
        "........bbbbbb",
        ".......bbbbbbb",
        ".......bbbbbbb",
        "........bbbbbb",
    )
    # Half of the bib over the chest, then the apron below. How far it reaches on the narrow sides
    BIB = 4
    APRON_HEM: Mapping[str, Sequence[int]] = {
        "north": (40, 41, 41, 41, 41, 41, 41, 40),
        "south": (0,) * 8,
        "east": (0, 0, 0, 0, 39, 40, 40, 40),
        "west": (40, 40, 40, 39, 0, 0, 0, 0),
    }

    def beard(self, spot: Spot) -> RGB | None:
        """Let the beard stand off the face, combed downward."""
        if spot.side == "south":
            return None
        if spot.side == "north":
            key = motif(mirrored(self.BEARD), spot.x, spot.y - 8)
        else:
            key = motif(self.BEARD_SIDE, forward(spot), spot.y - 5)
        if key == "m":
            return RUDDY.tone(-3.4)
        if key == ".":
            return None
        strand = spot.half if spot.side == "north" else forward(spot)
        streak = 1.6 * (scatter(strand, spot.y // 3, 83) - 0.5)
        return GREY.tone(streak + (1.2 if key == "l" else 0.4) - 0.35 * (spot.y - 9))

    def apron(self, spot: Spot) -> RGB | None:
        """Hang the bib on two straps that cross on the back."""
        light = drape(spot)
        if spot.side == "south":
            on = min(abs(spot.x - spot.y), abs(15 - spot.x - spot.y)) <= 1
            return STRAP.at(spot, light + 0.6) if on and spot.y < 17 else None
        if spot.across:
            edge = 10 - forward(spot)
            if forward(spot) < 4 or spot.y < 10 + edge:
                return None
            return APRON.at(spot, light - 1.2 * (spot.y == 10 + edge))
        if spot.y < self.BIB:
            return STRAP.at(spot, light + 0.6) if spot.half in (2, 3) else None
        # The bib widens below the arms.
        side = max(0, 2 - max(0, spot.y - 9))
        if spot.half < side:
            return None
        if spot.y == self.BIB + 1 and spot.half == 3:
            return BRASS.tone(0.6)
        border = spot.y == self.BIB or spot.half == side and spot.y < 12
        # A pocket for the chalk and the touchstone
        pocket = spot.half >= 5 and 8 <= spot.y <= 13
        rim = pocket and (spot.y in (8, 13) or spot.half == 5)
        return APRON.at(
            spot, light + 0.4 - 1.8 * border - 1.5 * rim + 0.5 * (pocket and not rim)
        )

    def lap(self, spot: Spot) -> RGB:
        """Darken the lower apron toward its hem."""
        light = 0.7 - 0.05 * (spot.y - BELT.stop) - 0.9 * spot.across
        return APRON.at(spot, light - 1.4 * (spot.y == BELT.stop))

    def dress(self, sheet: Sheet) -> None:
        """Put on the shirt, the apron and the belt, and rub coal into the skin."""
        sheet.wrap((("head", 0),), self.beard, outer=True)
        sheet.face(
            "head",
            "down",
            lambda x, y: GREY.tone(-2.0) if y < 6 else None,
            outer=True,
        )
        sheet.lay(RolledShirt().sew())
        sheet.wrap(TRUNK, self.apron, outer=True)
        sheet.face(
            "chest",
            "up",
            lambda x, y: STRAP.tone(0.8) if min(x, 15 - x) in (2, 3) else None,
            outer=True,
        )

        def girdle(spot: Spot) -> RGB | None:
            """Buckle the belt over the apron."""
            if spot.y not in BELT:
                return None
            if spot.side == "north" and spot.half >= 6:
                hole = spot.half == 7 and spot.y == BELT.start + 1
                return STRAP.tone(-3.0) if hole else BRASS.tone(0.4)
            return STRAP.at(spot, 0.8 - (spot.y - BELT.start) - 0.8 * spot.across)

        sheet.wrap(TRUNK[1:], girdle, outer=True)
        paint_skirt(sheet, self.lap, self.APRON_HEM, lambda spot: APRON.at(spot, -1.8))
        paint_pouch(sheet, APRON)

        def grime(spot: Spot) -> RGB | None:
            """Blacken the hands and, up to a ragged line, the wrists."""
            above = 25 + round(3 * scatter(spot.around // 2, 0, 97)) - spot.y
            if above > 2:
                return None
            skin = RUDDY.tone(0.4 * limb_light(spot) if spot.y < 30 else 0.0)
            return blend_rgb(skin, SOOT, 0.2 if above > 0 else 0.38)

        sheet.wrap((ARM[1], ("hand_r", 30)), grime)
        for end in ("up", "down"):
            sheet.face(
                "hand_r",
                end,
                lambda _x, _y: blend_rgb(RUDDY.tone(0.0), SOOT, 0.38),
                outer=False,
            )

    def finish(self, sheet: Sheet) -> None:
        """Burn one mark of a flying spark into the apron."""

        def scorch(x: int, y: int) -> RGB | None:
            """Darken a small ragged spot around a black core."""
            key = motif((".ss.", "sSSs", ".sSs", "..s."), x - 2, y - 4)
            return {"s": APRON.tone(-2.0), "S": APRON.tone(-4.0)}.get(key)

        sheet.face("thigh_l", "north", scorch, outer=True)


# --- The farm trader --------------------------------------------------------------------------


class WorkShirt(FlaxShirt):
    """The flax shirt cut short, with a rope instead of the sash."""

    hem: Mapping[str, Sequence[int]] = {
        "north": (24, 25, 25, 24, 25, 24, 24, 22),
        "south": (25, 24, 25, 25, 24, 25, 25, 24),
        "east": (24, 25, 24, 22, 22, 24, 25, 24),
        "west": (24, 25, 24, 22, 22, 24, 25, 24),
    }

    def belt(self, spot: Spot, light: float) -> RGB:
        """Twist a rope around the waist."""
        return CORD.at(spot, light + (1.0 if (spot.around + spot.y) % 3 == 0 else -0.2))


class FarmTrader(Trader):
    """A sunburnt farmer below a wide straw hat, in a green vest and patched trousers."""

    dyes = Dyes(SUNBURNT, FLAX, LOAM, HIDE)
    neck = SUNBURNT
    head = Head(
        skin=SUNBURNT,
        hair=UMBER,
        hang=even(
            (10, 10, 9, 10, 9, 8, 6, 6, 7, 8, 7, 6, 6, 6),
            (6, 6, 6, 6, 6, 6, 6),
            (10, 11, 10, 11, 11, 10, 11),
        ),
        corner=(0, 6),
        face=mirrored(
            (
                "..bbb..",
                "...wi..",
                "...wi..",
                ".r.....",
                "..b..bb",
                "..bbbbb",
                ".....mm",
            )
        ),
        colors={
            "b": UMBER.tone(0.0),
            "w": (226, 214, 190),
            "i": (52, 62, 40),
            "r": (164, 104, 80),
            "m": (96, 52, 44),
        },
    )
    # The row of the band, and those of the brim: lit from above, its edge and its shaded end
    BAND = 2
    BRIM = (2.0, 1.0, -2.6)

    def hat(self, spot: Spot) -> RGB | None:
        """Plait the crown, tie a band around it and let the brim end in loose stalks."""
        if spot.y == self.BAND:
            return MADDER.tone(-0.6)
        if spot.y < self.BAND:
            return STRAW.at(spot, -0.5 - 0.4 * spot.y)
        row = spot.y - self.BAND - 1
        # Every third stalk of the last row is broken off.
        if row >= len(self.BRIM) or (row == 2 and spot.around % 3 == 1):
            return None
        return STRAW.tone(self.BRIM[row] - 0.7 * (spot.around % 4 == 0))

    def hat_top(self, x: int, y: int) -> RGB:
        """Raise the crown in the middle of the wide brim, with the band around it."""
        ring = min(x, 13 - x, y, 13 - y)
        if ring == 3:
            return MADDER.tone(-0.6 if y > 6 else -1.6)
        if ring < 3:
            return STRAW.tone((2.0, 0.8, 0.0)[ring] - 0.7 * ((x + y) % 4 == 0))
        return STRAW.tone(plait(x, y) - 0.2)

    def vest(self, spot: Spot) -> RGB | None:
        """Leave the vest open over the shirt, tied once with a wooden toggle."""
        light = drape(spot)
        if spot.y >= BELT.stop + 1:
            return None
        if spot.side == "north":
            gap = 5 if spot.y < 6 else 6
            if spot.half > gap - (spot.y < 3):
                if spot.y in (9, 13) and spot.half > gap:
                    return WOOD.tone(0.4 if spot.y == 9 else 0.0)
                return None
            if spot.half == gap - (spot.y < 3) or spot.y == BELT.stop:
                return MOSS.at(spot, light - 1.6)
            if 1 <= spot.half <= 4 and 11 <= spot.y <= 15:
                # A pocket with a light flap
                rim = spot.half in (1, 4) or spot.y == 15
                return MOSS.tone({11: 1.6, 12: -1.8}.get(spot.y, -1.6 * rim))
        if spot.y == BELT.stop:
            return MOSS.at(spot, light - 1.6)
        seam = (spot.across and spot.x == 4) or (spot.side == "south" and spot.x == 7)
        return MOSS.at(spot, light - 1.0 * seam)

    def dress(self, sheet: Sheet) -> None:
        """Put on the shirt, the vest and the hat."""
        sheet.lay(WorkShirt().sew())
        sheet.wrap(
            TRUNK,
            lambda spot: None if spot.y in BELT else self.vest(spot),
            outer=True,
        )
        sheet.face(
            "chest",
            "up",
            lambda x, y: MOSS.tone(0.8) if min(x, 15 - x) < 6 else None,
            outer=True,
        )
        sheet.wrap((("head", 0),), self.hat, outer=True)
        sheet.face("head", "up", self.hat_top, outer=True)
        paint_pouch(sheet, CORD)

    def finish(self, sheet: Sheet) -> None:
        """Sew patches of three cloths on the trousers, none like the other."""
        for part, side, corner, size, cloth in (
            ("thigh_l", "north", (1, 8), (6, 6), MADDER),
            ("thigh_r", "north", (2, 3), (4, 5), FLAX),
            ("shin_r", "north", (1, 2), (5, 4), MOSS),
            ("thigh_r", "south", (2, 6), (5, 5), CORD),
        ):

            def patch(
                x: int, y: int, corner=corner, size=size, cloth=cloth
            ) -> RGB | None:
                """Stitch the border of a patch in turns of light and dark."""
                column, row = x - corner[0], y - corner[1]
                if not (0 <= column < size[0] and 0 <= row < size[1]):
                    return None
                rim = column in (0, size[0] - 1) or row in (0, size[1] - 1)
                stitch = (1.2, -2.0)[(x + y) % 2] if rim else -0.4
                return cloth.at(Spot("north", x, y, x, 8), stitch)

            sheet.face(part, side, patch, outer=False)


# --- The cloth trader -------------------------------------------------------------------------


class IndigoCoat(Coat):
    """A long coat of indigo wool with pale borders."""

    lining = INDIGO
    hem: Mapping[str, Sequence[int]] = {
        "north": (41, 41, 41, 41, 41, 41, 41, 41),
        "south": (41, 41, 41, 41, 41, 41, 41, 41),
        "east": (41, 41, 41, 41, 41, 41, 41, 41),
        "west": (41, 41, 41, 41, 41, 41, 41, 41),
    }
    # The rows of the pale line above the hem and of the cuff
    LINE = 38
    CUFF = 22

    def body(self, spot: Spot, light: float) -> RGB:
        """Run a pale border around the neck, down the front and along the hem."""
        if spot.side == "north" and (self.beside_neckline(spot) or spot.half == 7):
            return WOOL.at(spot, light - (1.4 if spot.x == 8 else 0.4))
        if spot.y == 0 and spot.side != "north":
            return WOOL.at(spot, light - 0.4)
        if spot.y == self.LINE:
            return WOOL.at(spot, light - 1.2)
        if (spot.across and spot.x == 4) or (spot.side == "south" and spot.x == 7):
            light -= 1.2
        return INDIGO.at(spot, light)

    def sleeve(self, spot: Spot, light: float) -> RGB:
        """Turn a wide pale cuff over."""
        if spot.y >= self.CUFF:
            return WOOL.at(
                spot, light - (1.6 if spot.y in (self.CUFF, self.wrist) else 0.2)
            )
        return INDIGO.at(spot, light - 1.4 * (spot.y == self.CUFF - 1))

    def belt(self, spot: Spot, light: float) -> RGB:
        """Wind a pale sash."""
        return WOOL.at(spot, light - 0.8)

    def edge(self, spot: Spot, light: float) -> RGB:
        """Bind the hem."""
        return WOOL.at(spot, light - 0.6)


class ClothTrader(Trader):
    """A weaver with dark hair in a knot, a long indigo coat and a patterned shawl."""

    dyes = Dyes(PALE, WOOL, COARSE, RUSSET)
    neck = PALE
    head = Head(
        skin=PALE,
        hair=RAVEN,
        hang=even(
            (10, 10, 9, 8, 7, 6, 5, 5, 6, 8, 9, 7, 6, 5),
            (7, 5, 4, 3, 3, 2, 2),
            (10, 11, 11, 10, 11, 11, 11),
        ),
        corner=(0, 4),
        face=mirrored(
            (
                "...bbb.",
                ".......",
                "...lll.",
                "..lwpi.",
                "...wii.",
                "..r....",
                ".......",
                ".....mm",
            )
        ),
        colors={
            "b": blend_rgb(RAVEN.tone(0.0), PALE.tone(0.0), 0.3),
            "l": (70, 50, 54),
            "w": (232, 226, 216),
            "i": (104, 84, 116),
            "p": (34, 28, 42),
            "r": (214, 170, 148),
            "m": (156, 88, 84),
        },
    )
    # The shawl from its upper edge, along its length: r madder, c cream, o ochre
    SHAWL = (
        *("cccccc", "cccccc", "rrrrrr", "rrrrrr"),
        *("ooorrr", "ooorrr"),
        *("rrrrrr", "rrrrrr", "cccccc", "cccccc", "r.r.r."),
    )
    SHAWL_DYES: Mapping[str, Material] = {"r": MADDER, "c": WOOL, "o": OCHRE}
    # Its upper edge reaches the left shoulder in this column.
    SHOULDER = 7
    # The coil of the hair on the back, by half: h light and d dark strands, w the pin
    COIL = (
        "....ddd",
        "...dhhh",
        "..dhhdd",
        "..dhdhh",
        "..dhdhh",
        "..dhhdd",
        "...dhhh",
        "....ddd",
    )

    def weave(self, along: int, across: int, light: float) -> RGB | None:
        """Paint a texel of the shawl by its place on the cloth."""
        key = motif(self.SHAWL, along % 6, across)
        return None if key == "." else self.SHAWL_DYES[key].tone(light)

    def shawl(self, spot: Spot) -> RGB | None:
        """Lay the shawl from the left shoulder to the right hip, around the front and the back."""
        if spot.side == "west":
            return None
        # It falls one row for each column, and runs level below the right arm.
        x = {"north": spot.x, "south": 15 - spot.x, "east": 0}[spot.side]
        across = spot.y - (self.SHOULDER - x)
        fold = {0: 0.8, 7: -0.8, 9: -1.0, 10: -1.4}.get(across, 0.0)
        light = (0.0, 0.4)[spot.side == "north"] - 0.06 * spot.y
        return self.weave(spot.around, across, light + fold)

    def coil(self, spot: Spot) -> RGB | None:
        """Wind the hair on the back of the head around a wooden pin."""
        if spot.side != "south":
            return None
        if spot.y == 6 and spot.half in (1, 2, 3):
            return WOOD.tone(1.4 if spot.half == 1 else 0.4)
        key = motif(self.COIL, spot.half, spot.y - 2)
        return {"h": RAVEN.tone(1.5), "d": RAVEN.tone(-1.8)}.get(key)

    def dress(self, sheet: Sheet) -> None:
        """Put on the coat and the shawl, and pin up the hair."""
        sheet.lay(IndigoCoat().sew())
        sheet.wrap(TRUNK, self.shawl, outer=True)
        sheet.face(
            "chest",
            "up",
            lambda x, y: self.weave(y, x - self.SHOULDER, 0.6),
            outer=True,
        )
        paint_bun(sheet, RAVEN)
        sheet.wrap((("head", 0),), self.coil, outer=True)

        def sash(spot: Spot) -> RGB | None:
            """Let both ends of the sash hang from a knot on the left."""
            if spot.side != "north" or spot.x not in (10, 11, 12):
                return None
            if spot.y in BELT:
                return WOOL.tone((0.8, -0.2, -1.6)[spot.y - BELT.start])
            end = {10: 28, 12: 26}.get(spot.x, 0)
            if not BELT.stop <= spot.y <= end:
                return None
            return WOOL.tone(-0.8 if spot.y < end - 1 else -2.2)

        sheet.wrap(TRUNK[1:], sash, outer=True)

        def collar(spot: Spot) -> RGB | None:
            """Stand the collar up around the neck."""
            return WOOL.at(spot, -0.6) if spot.y >= 3 else None

        sheet.wrap((("neck", 0),), collar, outer=True)

        def ring(spot: Spot) -> RGB | None:
            """Hang a brass ring below each ear."""
            if spot.across and forward(spot) == 7 and spot.y in (11, 12):
                return BRASS.tone(1.0 if spot.y == 11 else -0.8)
            return None

        sheet.wrap((("head", 0),), ring)

    def finish(self, sheet: Sheet) -> None:
        """Let the shawl hang over the left shoulder."""
        for side in SIDES:

            def drop(x: int, y: int, side=side) -> RGB | None:
                """Run its pattern around the arm, down to the fringe."""
                shade = {"east": 1.4, "south": 0.6}.get(side, 0.0)
                return self.weave(x, y, 0.4 - shade - 0.12 * y)

            sheet.face("upper_arm_l", side, drop, outer=True)
        sheet.cap("upper_arm_l", "up", MADDER, 0.6, outer=True)


# --- The trader of sundries -------------------------------------------------------------------


class Tunic(Coat):
    """A sand-colored tunic for the road."""

    lining = SAND

    def body(self, spot: Spot, light: float) -> RGB:
        """Leave the cloth plain."""
        return SAND.at(spot, light)

    def sleeve(self, spot: Spot, light: float) -> RGB:
        """Wrap the lower sleeve with a strap."""
        if spot.y >= 19:
            wound = (spot.y + spot.around // 4) % 3 == 0
            return STRAP.at(spot, light + (1.4 if wound else -0.4))
        return SAND.at(spot, light)

    def belt(self, spot: Spot, light: float) -> RGB:
        """Buckle a dark strap."""
        if spot.side == "north" and spot.half == 7:
            return BRASS.tone(light)
        return STRAP.at(spot, light)


class SundriesTrader(Trader):
    """A wanderer in a hood and a cloak, hung with straps and small pockets."""

    dyes = Dyes(DUSKY, SAND, UMBRA, APRON)
    neck = RUST
    head = Head(
        skin=DUSKY,
        hair=RAVEN,
        hang=even(
            (14,) * 14,
            (14, 6, 5, 4, 3, 3, 3),
            (14,) * 7,
        ),
        corner=(0, 5),
        face=mirrored(
            (
                "..bbbb.",
                ".......",
                "...ipi.",
                "...jjj.",
                ".......",
                ".......",
                "....mmm",
            )
        ),
        colors={
            "b": RAVEN.tone(-0.6),
            "i": (190, 146, 82),
            "j": (146, 104, 58),
            "p": (30, 22, 24),
            "m": (74, 46, 46),
        },
    )
    # The last rows of the cloak, which stays open in front
    CLOAK_HEM: Mapping[str, Sequence[int]] = {
        "north": (40, 41, 39, 0, 0, 0, 0, 0),
        "south": (40, 41, 40, 41, 41, 40, 41, 40),
        "east": (40, 41, 40, 41, 40, 41, 40, 40),
        "west": (40, 40, 41, 40, 41, 40, 41, 40),
    }
    # The ragged end of the cape on the arm
    CAPE = (12, 13, 12, 11, 12, 13, 12) * 4
    # A small pocket: f flap, g button, b body, e edge
    POCKET = ("ffff", "efge", "ebbe", "eeee")
    POCKET_LIGHT: Mapping[str, float] = {"f": 1.4, "b": 0.2, "e": -1.4}

    @staticmethod
    def pleat(around: int) -> float:
        """Shade the wide folds of the heavy cloak."""
        return (0.9, 0.3, 0.0, -0.4, -1.4, -0.2)[around % 6]

    def hood(self, spot: Spot) -> RGB | None:
        """Frame the face, with a pale seam along the opening."""
        light = 0.6 - 0.09 * spot.y - 0.5 * spot.across
        if spot.side == "north":
            rim = (3, 2, 2, 2, 2, 2, 2)[spot.half]
            open_ = spot.half >= 2 and spot.y > rim
            if open_:
                return None
            border = spot.half == 1 and spot.y > 1 or spot.y == rim and spot.half > 1
            return SLATE.at(spot, light + (1.4 if border else 0.0))
        seam = 1.0 if spot.side == "south" and spot.x == 6 else 0.0
        drop = 1.2 if spot.y == 13 else 0.0
        return SLATE.at(spot, light + 0.7 * self.pleat(spot.around) - seam - drop)

    def cloak(self, spot: Spot) -> RGB | None:
        """Let the cloak fall open over the chest."""
        light = drape(spot) - 0.2
        if spot.side == "north":
            if spot.half > 2:
                return None
            return SLATE.at(spot, light + (1.4 if spot.half == 2 else 0.2))
        if spot.side == "south" and spot.half == 4 and spot.y < BELT.stop + 1:
            # The straps of the bedroll
            return STRAP.at(spot, light + 0.8)
        return SLATE.at(spot, light + self.pleat(spot.around))

    def hanging(self, spot: Spot) -> RGB:
        """Continue the cloak below the belt."""
        light = drape(spot) + 0.5
        if spot.side == "north":
            return SLATE.at(spot, light + (1.4 if spot.half == 2 else 0.2))
        return SLATE.at(spot, light + self.pleat(spot.around))

    def cape(self, spot: Spot) -> RGB | None:
        """Cover the shoulder and the upper arm down to a ragged end."""
        end = self.CAPE[spot.around]
        if spot.y > end:
            return None
        light = limb_light(spot) + 0.6 + 0.6 * self.pleat(spot.around)
        return SLATE.at(spot, light - 1.8 * (spot.y == end))

    def muffler(self, spot: Spot) -> RGB | None:
        """Pull the scarf up over the chin, inside of the hood."""
        if spot.side == "north" and spot.half >= 2 and spot.y >= 12:
            return RUST.at(spot, 0.8 if spot.y == 12 else -1.0)
        return None

    def scarf(self, spot: Spot) -> RGB | None:
        """Wind the scarf around the shoulders, with one end down the chest."""
        depth = {"north": 2 + spot.half // 3, "south": 3}.get(spot.side, 2)
        light = 0.8 - 0.8 * (spot.y % 3)
        if spot.y <= depth:
            return RUST.at(spot, light)
        if spot.side == "north" and spot.x in (9, 10, 11) and spot.y <= 10:
            if spot.y == 10 and spot.x == 10:
                return None
            cloth = WOOL if spot.y == 8 else RUST
            return cloth.at(spot, 0.4 - 1.0 * (spot.x == 11) - (spot.y > 8))
        return None

    def harness(self, spot: Spot) -> RGB | None:
        """Cross the chest with a strap and sew pockets on it."""
        if spot.side != "north":
            return None
        for left, top in ((4, 5), (4, 11), (9, 12), (10, 20)):
            key = motif(self.POCKET, spot.x - left, spot.y - top)
            if key == "g":
                return BRASS.tone(0.6)
            if key != ".":
                return APRON.at(spot, self.POCKET_LIGHT[key])
        if spot.x in (5, 6, 10) and spot.y < BELT.start:
            return STRAP.at(spot, 0.6)
        return None

    def dress(self, sheet: Sheet) -> None:
        """Layer the tunic, the pockets, the cloak, the scarf and the hood."""
        sheet.lay(Tunic().sew())
        for paint in (self.harness, self.cloak, self.scarf):
            sheet.wrap(TRUNK, paint, outer=True)
        paint_skirt(
            sheet,
            self.hanging,
            self.CLOAK_HEM,
            lambda spot: SLATE.at(spot, 1.0 if spot.side == "north" else -1.6),
        )
        sheet.wrap(ARM[:1], self.cape, outer=True)
        for part in ("chest", "upper_arm_r"):
            sheet.cap(part, "up", SLATE, 0.8, outer=True)
        sheet.face(
            "chest",
            "up",
            lambda x, _: RUST.tone(0.6 - x % 2) if min(x, 15 - x) >= 2 else None,
            outer=True,
        )
        paint_pouch(sheet, APRON)
        paint_roll(sheet, MADDER)
        for paint in (self.hood, self.muffler):
            sheet.wrap((("head", 0),), paint, outer=True)
        sheet.cap("head", "up", SLATE, 0.6, outer=True)


# Every trader by the name in its price list, `traders/<name>.json`.
TRADERS: dict[str, type[Trader]] = {
    "ore": OreTrader,
    "farm": FarmTrader,
    "cloth": ClothTrader,
    "sundries": SundriesTrader,
}


def build(out: Output) -> None:
    """Collect the skins of the traders."""
    for name, trader in TRADERS.items():
        out.picture(f"entity/trader_{name}", trader().paint())
