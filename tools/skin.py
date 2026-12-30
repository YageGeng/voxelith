"""Paint the skin of the traveler: ashen skin, tied chestnut hair and layered travel clothes.

The clothes use few flat tones in even steps, like those of Vintage Story. The weave of a cloth
moves a texel by half a step or less, so it only shows where the light turns from one tone to the next.
"""

from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from math import sin

from canvas import (
    RGB,
    SKIN_SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    paint_pixel,
    skin_face,
)
from common import Output

# The sides of a box in the order in which they lie on the sheet, seen from outside
SIDES = ("east", "north", "west", "south")
FACES = ("up", "down", *SIDES)
OPPOSITE = {"east": "west", "west": "east"}

# The parts of the body from top to bottom with the row where each begins. A lower part reaches
# two rows into the upper one, so both take the same texels there.
Column = tuple[tuple[str, int], ...]
TRUNK: Column = (("chest", 0), ("hips", 14))
# Only the right limbs are painted, and then mirrored. Their outside is east.
ARM: Column = (("upper_arm_r", 0), ("forearm_r", 14))
LEG: Column = (("thigh_r", 0), ("shin_r", 14), ("foot_r", 32))
# The row of the trunk where the legs begin
CROTCH = 28


@dataclass(frozen=True)
class Spot:
    """One texel on the side of a body part, counted from the top of its column of parts."""

    side: str
    x: int
    y: int
    # The way around the whole part, so that weaves run on across the corners
    around: int
    width: int

    @property
    def half(self) -> int:
        """Count the columns from the nearer edge, for motifs that mirror in the middle."""
        return min(self.x, self.width - 1 - self.x)

    @property
    def across(self) -> bool:
        """Tell the two narrow sides of the trunk from its front and back."""
        return self.side in OPPOSITE


Paint = Callable[[Spot], RGB | None]
Weave = Callable[[int, int], float]


def scatter(x: int, y: int, seed: int = 0) -> float:
    """Return a fixed random number from 0 to 1 for a texel."""
    n = (x * 374761393 + y * 668265263 + seed * 1442695041) & 0xFFFFFFFF
    n = ((n ^ (n >> 13)) * 1274126177) & 0xFFFFFFFF
    return ((n ^ (n >> 16)) & 0xFF) / 255


def linen(x: int, y: int) -> float:
    """Weave thread over thread, with a darker slub here and there."""
    slub = scatter(x // 2, y, 5) < 0.1
    return (0.25 if (x + y) % 2 else -0.25) - slub


def twill(x: int, y: int) -> float:
    """Weave narrow diagonal ribs."""
    return (0.45, 0.1, -0.45, 0.0)[(x + y) % 4] - (scatter(x, y, 7) < 0.06)


def leather(x: int, y: int) -> float:
    """Wear long scuffs into the hide, all from top to bottom."""
    return 1.2 * (scatter(x, (y + 3 * x) // 7, 11) - 0.5) + 0.3 * sin(x + y / 2)


def plain(_x: int, _y: int) -> float:
    """Leave a smooth surface."""
    return 0.0


@dataclass(frozen=True)
class Material:
    """The tones of a material from its deepest shadow to its light, and its texture."""

    tones: tuple[RGB, ...]
    weave: Weave

    # The place of the base color among the tones
    BASE = 4

    @classmethod
    def of(cls, shade: RGB, base: RGB, light: RGB, weave: Weave) -> Material:
        """Fill in even steps: four from the shadow to the base, and two on to the light."""
        dark = (blend_rgb(shade, base, step / cls.BASE) for step in range(cls.BASE))
        bright = (blend_rgb(base, light, step / 2) for step in range(3))
        return cls((*dark, *bright), weave)

    def tone(self, light: float) -> RGB:
        """Pick a tone by its number of steps from the base."""
        last = len(self.tones) - 1
        return self.tones[max(0, min(last, round(self.BASE + light)))]

    def at(self, spot: Spot, light: float = 0.0) -> RGB:
        """Color a texel in this light."""
        return self.tone(light + self.weave(spot.around, spot.y))


SKIN = Material.of((132, 130, 150), (196, 197, 210), (218, 219, 228), plain)
HAIR = Material.of((36, 21, 22), (98, 60, 42), (158, 104, 68), plain)
COAT = Material.of((130, 108, 82), (208, 192, 158), (228, 215, 186), linen)
PATCH = Material.of((62, 44, 40), (114, 84, 68), (144, 110, 88), linen)
UNDER = Material.of((22, 34, 42), (46, 70, 80), (72, 100, 108), linen)
OCHRE = Material.of((70, 42, 24), (146, 98, 50), (184, 134, 76), leather)
STRAP = Material.of((40, 25, 21), (88, 55, 37), (124, 84, 56), leather)
ROLL = Material.of((44, 56, 56), (98, 118, 108), (132, 150, 136), linen)
TROUSERS = Material.of((30, 38, 58), (64, 82, 110), (94, 114, 142), twill)
LACE: RGB = (176, 148, 104)
BRASS = Material.of((112, 68, 26), (214, 152, 56), (246, 206, 110), plain)


@dataclass(frozen=True)
class Dyes:
    """What a figure is made of below its coat. The defaults are those of the traveler."""

    skin: Material = SKIN
    under: Material = UNDER
    trousers: Material = TROUSERS
    boots: Material = OCHRE


class Sheet:
    """A skin sheet that is painted part by part and side by side."""

    def __init__(self) -> None:
        """Start with an empty sheet."""
        self.rows: Grid = blank_canvas(SKIN_SIZE, SKIN_SIZE)

    def face(
        self, part: str, side: str, paint: Callable[[int, int], RGB | None], outer: bool
    ) -> None:
        """Paint one face, leaving the texels without a color as they are."""
        left, top, width, height = skin_face(part, side, outer=outer)
        for y in range(height):
            for x in range(width):
                color = paint(x, y)
                if color is not None:
                    paint_pixel(self.rows, left + x, top + y, color)

    def wrap(self, column: Column, paint: Paint, outer: bool = False) -> None:
        """Paint around the parts of a column."""
        for part, start in column:
            around = 0
            for side in SIDES:
                width = skin_face(part, side, outer=outer)[2]

                def texel(
                    x: int, y: int, side=side, around=around, width=width, start=start
                ) -> RGB | None:
                    """Find the place of the texel on the whole column."""
                    return paint(Spot(side, x, start + y, around + x, width))

                self.face(part, side, texel, outer)
                around += width

    def lay(self, rows: Grid) -> None:
        """Put the opaque texels of another sheet on top, such as those of a garment."""
        cloth = rows[..., 3] > 0
        self.rows[cloth] = rows[cloth]

    def mirror(self) -> None:
        """Copy every limb from the right to the left."""
        for part, _ in (*ARM, ("hand_r", 0), *LEG):
            for side in FACES:
                for outer in (False, True):
                    x, y, w, h = skin_face(part, side, outer=outer)
                    source = self.rows[y : y + h, x : x + w]
                    twin, other = part[:-1] + "l", OPPOSITE.get(side, side)
                    x, y, w, h = skin_face(twin, other, outer=outer)
                    self.rows[y : y + h, x : x + w] = source[:, ::-1]

    def cap(
        self,
        part: str,
        end: str,
        material: Material,
        light: float = 0.0,
        outer: bool = False,
    ) -> None:
        """Close the top or the bottom of a part with one material."""
        self.face(
            part, end, lambda x, y: material.at(Spot(end, x, y, x, 0), light), outer
        )


def folds(around: int, y: int) -> float:
    """Let soft folds run down a cloth, slowly drifting to one side."""
    return 0.4 * sin((around + y / 5) * 1.3) + 0.25 * sin(around * 0.7 + y / 3)


def drape(spot: Spot) -> float:
    """Light the clothes of the trunk from above and in front, falling off toward the arms."""
    light = 1.0 - 0.06 * spot.y + 0.6 * folds(spot.around, spot.y)
    if spot.across:
        return light - 1.0
    light -= {0: 1.0, 1: 0.5, 2: 0.2}.get(spot.half, 0.0)
    return light - (0.3 if spot.side == "south" else 0.0)


def limb_light(spot: Spot) -> float:
    """Light an arm or a leg: the outside bright, the inside dark, the edges darker still."""
    side = {"east": 0.3, "north": 0.5, "south": -0.3, "west": -1.0}[spot.side]
    edge = {0: 0.6, 1: 0.2}.get(spot.half, 0.0)
    # A dark line keeps the legs apart.
    if (spot.side, spot.x) in (("north", spot.width - 1), ("south", 0)):
        edge += 0.9
    return side - edge + 0.5 * folds(spot.around, spot.y)


def motif(pattern: Sequence[str], x: int, y: int) -> str:
    """Read a key of a small drawing. Outside of it everything is a dot, which means nothing."""
    inside = 0 <= y < len(pattern) and 0 <= x < len(pattern[y])
    return pattern[y][x] if inside else "."


# --- The head ---------------------------------------------------------------------------------

# How far the hair hangs down on each side of the head, in rows, seen from outside
HANG = {
    "east": (14, 13, 14, 12, 13, 10, 6, 6, 7, 9, 7, 9, 12, 14),
    "north": (14, 12, 5, 4, 5, 4, 3, 4, 2, 2, 3, 4, 11, 13),
    "west": (13, 11, 8, 7, 9, 7, 6, 6, 10, 13, 12, 14, 13, 14),
    "south": (13, 14, 12, 14, 13, 14, 12, 13, 14, 12, 14, 13, 14, 12),
}
# Neighbouring columns with the same letter are one lock.
LOCKS = {
    "east": "aaabbccddeeffg",
    "north": "gghhhiijjkkkll",
    "west": "lnnooppqqrrsss",
    "south": "sttuuvvwwxxyya",
}
# The hair falls to both sides from this column of the crown.
PARTING = 8
# The braid, whose two strands cross in turn: d dark, m middle, l light, h highlight. Below the cord
# its end is loose.
BRAID = ("hhld", "hlmd", "dlhh", "dmlh")
BRAID_LIGHT = {"d": -2.2, "m": -0.2, "l": 0.9, "h": 1.9}
BRAID_CORD = range(12, 14)
# The row of the cord around the knot, right above the crown
BUN_CORD = 3
# How far the thick locks of the fringe hang down, from the temple to the parting
FRINGE = (5, 4, 5, 4, 4, 3, 3, 2)
# The face: b brows, i irises, p pupils, w the glint in them, m the mouth
FACE_CORNER = (3, 5)
FACE = (
    "bbb..bbb",
    "........",
    "iwp..wpi",
    "iii..iii",
    "........",
    "........",
    "..mmmm..",
)
FACE_COLORS: Mapping[str, RGB] = {
    "b": (50, 72, 80),
    "i": (118, 230, 196),
    "p": (20, 24, 34),
    "w": (222, 246, 236),
    "m": (84, 104, 114),
}
# Light on the skin around the features, in steps: the bridge of the nose, cheekbones and the chin
RELIEF = (
    "......hh......",
    "......hh......",
    "......hh......",
    "..hhh.hh.hhh..",
    "...h..dd..h...",
    "..............",
    ".....dddd.....",
    "dd...hhhh...dd",
)
RELIEF_TOP = 6
RELIEF_LIGHT = {"h": 1.0, "d": -1.0, ".": 0.0}
# The ear of the east side, from its corner. The other one is mirrored.
EAR_CORNER = (5, 6)
EAR = (".hh.", "hhdm", "hddm", "hhdm", ".hhm", "..mm")
EAR_LIGHT = {"h": 1.0, "m": -1.8, "d": -3.2}


def lock_light(side: str, x: int, y: int) -> float:
    """Light a lock of hair: a gleam around the crown, a dark groove beside every lock."""
    locks = LOCKS[side]
    lock = ord(locks[x])
    light = 2.2 * (scatter(lock, (y + lock) // 6, 31) - 0.5) - 0.06 * y
    if locks[x : x + 2] != 2 * locks[x]:
        light -= 1.4
    if y <= 1 + lock % 2:
        light += 1.1
    return light


@dataclass(frozen=True)
class Head:
    """The skin and the hair of a head. The defaults are those of the traveler."""

    skin: Material = SKIN
    hair: Material = HAIR
    hang: Mapping[str, Sequence[int]] = field(default_factory=lambda: HANG)
    # The features with their colors, from this corner of the front
    face: Sequence[str] = FACE
    colors: Mapping[str, RGB] = field(default_factory=lambda: FACE_COLORS)
    corner: tuple[int, int] = FACE_CORNER
    relief: Sequence[str] = RELIEF

    def below(self, spot: Spot) -> RGB:
        """Paint the skin and the dark hair below the outer locks."""
        side, x, y = spot.side, spot.x, spot.y
        hang = self.hang[side][x]
        if y < hang - 1 or side == "south":
            return self.hair.tone(lock_light(side, x, y) - 1.8)
        light = 0.0 if side == "north" else -0.2 - 0.08 * y
        # The hair and the jaw throw soft shadows.
        light -= 1.3 if y <= hang else 0.0
        light -= {12: 0.4, 13: 1.4}.get(y, 0.0)
        if side == "north":
            light += RELIEF_LIGHT[motif(self.relief, x, y - RELIEF_TOP)]
            key = motif(self.face, x - self.corner[0], y - self.corner[1])
            if key != ".":
                return self.colors[key]
        else:
            column = x if side == "east" else spot.width - 1 - x
            ear = motif(EAR, column - EAR_CORNER[0], y - EAR_CORNER[1])
            light = EAR_LIGHT.get(ear, light)
        return self.skin.tone(light)

    def locks(self, spot: Spot) -> RGB | None:
        """Cut the outer locks into a fringe, strands beside the face and ragged ends."""
        side, x, y = spot.side, spot.x, spot.y
        if y >= self.hang[side][x]:
            return None
        return self.hair.tone(lock_light(side, x, y))

    def crown(self, x: int, y: int) -> RGB:
        """Comb the hair from the parting to both sides."""
        away = abs(x - PARTING)
        if away == 0 and 3 < y < 12:
            return self.hair.tone(-3.0)
        lock, place = divmod(y + (away + 1) // 3, 3)
        light = 0.9 - 0.15 * away + 1.4 * (scatter(lock, away // 4, 37) - 0.5)
        return self.hair.tone(light - (0.9 if place == 0 else 0.0))

    def paint(self, sheet: Sheet) -> None:
        """Paint the face, the ears and two layers of hair."""
        sheet.wrap((("head", 0),), self.below)
        sheet.wrap((("head", 0),), self.locks, outer=True)
        sheet.cap("head", "up", self.hair, -3.0)
        sheet.face("head", "up", self.crown, outer=True)
        sheet.cap("head", "down", self.skin, -3.0)


def paint_bun(sheet: Sheet, hair: Material = HAIR) -> None:
    """Wind the hair into a knot on the crown."""

    def bun(spot: Spot) -> RGB:
        """Turn the strands above a cord."""
        if spot.y == BUN_CORD:
            return STRAP.tone(-3.0)
        turn = (spot.around + 2 * spot.y) % 6 < 2
        return hair.tone(1.4 - 0.7 * spot.y - (1.4 if turn else 0.0))

    sheet.wrap((("bun", 0),), bun)
    sheet.cap("bun", "up", hair, 1.2)
    sheet.cap("bun", "down", hair, -2.5)


def paint_locks(sheet: Sheet) -> None:
    """Paint the braid, the loose locks and the fringe that stand off the head."""

    def braid(spot: Spot) -> RGB | None:
        """Let two strands cross in turn down to a cord, and leave the end loose."""
        if spot.y in BRAID_CORD:
            return BRASS.tone(0.0 if spot.half else -1.6)
        if spot.y > BRAID_CORD.stop and scatter(spot.around, 0, 61) < 0.4:
            return None
        key = motif(BRAID, spot.x, spot.y % len(BRAID))
        return HAIR.tone(BRAID_LIGHT[key] if spot.side == "south" else -0.6)

    def lock(spot: Spot) -> RGB | None:
        """Hang a loose lock with a light front edge and a thin end."""
        height = skin_face("lock_r", "north", outer=False)[3]
        if spot.y == height - 1 and spot.around % 3:
            return None
        streak = 1.6 * (scatter(spot.around, spot.y // 4, 67) - 0.5)
        return HAIR.tone(0.9 + streak - 0.12 * spot.y)

    def fringe(spot: Spot) -> RGB | None:
        """Sweep thick locks over the brow, longer toward the temple."""
        long = {"north": FRINGE[spot.x % 8], "east": 5, "south": 3, "west": 3}
        if spot.y >= long[spot.side]:
            return None
        streak = 1.8 * (scatter(spot.around // 2, spot.y // 3, 71) - 0.5)
        return HAIR.tone(0.8 + streak - 0.9 * (spot.x % 2) - 0.1 * spot.y)

    for piece, paint in {
        "braid": braid,
        "lock_r": lock,
        "lock_l": lock,
        "fringe": fringe,
    }.items():
        sheet.wrap(((piece, 0),), paint)
        sheet.cap(piece, "up", HAIR, 1.2)
        sheet.cap(piece, "down", HAIR, -2.5)


def paint_neck(sheet: Sheet) -> None:
    """Paint the high collar of the undershirt, with the ends of the hair over it."""

    def collar(spot: Spot) -> RGB:
        """Darken the collar under the chin."""
        return UNDER.at(spot, -2.6 if spot.y <= 2 else -1.2)

    def nape(spot: Spot) -> RGB | None:
        """Let the longest locks reach over the collar."""
        ends = (5, 4, 6, 5, 4, 6, 5, 4)
        if spot.side == "south" and spot.y < ends[spot.x]:
            return HAIR.tone(-1.2 + 0.8 * (spot.x % 2))
        return None

    sheet.wrap((("neck", 0),), collar)
    sheet.wrap((("neck", 0),), nape, outer=True)
    sheet.cap("neck", "up", UNDER, -3.0)
    sheet.cap("neck", "down", UNDER, -3.0)


# --- The trunk --------------------------------------------------------------------------------

# The left half of the yoke, whose tongues of darker cloth spread from the neck over the shoulders.
# u the open neckline, p patch, s its shaded edge, g golden stitch, c clasp
YOKE_FRONT = (
    "psppsuuu",
    "psppspuu",
    "gs.pspsu",
    "...ps.pc",
    "...gs.pc",
    "......ps",
    "......gs",
)
YOKE_BACK = (
    "pspspppp",
    "psppspps",
    "ps.ps.ps",
    "gs.ps.ps",
    "...gs.ps",
    "......ps",
    "......gs",
)
YOKE_SIDE = ("psppspps", "gs.ps.gs", "...gs...")
YOKE = {
    "north": YOKE_FRONT,
    "south": YOKE_BACK,
    "east": YOKE_SIDE,
    "west": YOKE_SIDE,
}
# Rows of the trunk with a strap across the front opening, and the rows of the belt
STRAPS = (8, 11, 14)
BELT = range(17, 20)
# The last row of the skirt below the belt, on half of the front and the back and on the sides.
# The coat is open in front, slit at the sides, and vented in the back.
HEM = {
    "north": (31, 33, 34, 32, 30, 32, 29, 19),
    "south": (32, 34, 33, 31, 33, 32, 31, 27),
    "east": (32, 31, 28, 25, 25, 29, 33, 32),
    "west": (32, 31, 28, 25, 25, 29, 33, 32),
}
# The pouch on the belt: f flap, b body, e edge, g button
POUCH = ("ffffff", "ffffff", "effffe", "eeggee", "bbbbbb", "eeeeee")
POUCH_LIGHT = {"f": 1.0, "b": 0.2, "e": -2.0}
# The rolled blanket: the columns of its straps from both ends, and the windings of an end
ROLL_STRAPS = (2,)
ROLL_END = ("rrrr", "rddr", "rdrr", "rrrr")
# The buckle in the middle of the belt: G lit and g shaded brass
BUCKLE = ("GGGg", "G..g", "Gggg")

# A patch on the back, from its corner: x and o stitches around the cloth p
MEND_CORNER = (10, 10)
MEND = ("oxox", "xppo", "oppx", "xoxo")
MEND_LIGHT = {"p": -0.2, "x": -2.0, "o": 1.4}


def in_neckline(spot: Spot) -> bool:
    """Tell where the undershirt shows in front, for every coat."""
    return spot.side == "north" and motif(YOKE_FRONT, spot.half, spot.y) == "u"


def yoke(spot: Spot) -> RGB | None:
    """Paint the sewn tongues around the neck."""
    pattern = YOKE[spot.side]
    key = motif(pattern, spot.x if spot.across else spot.half, spot.y)
    light = drape(spot)
    return {
        "p": PATCH.at(spot, light),
        "s": PATCH.at(spot, light - 1.8),
        "g": BRASS.tone(-0.8),
        "c": BRASS.tone(1.0 if spot.y == 3 else -1.0),
    }.get(key)


def shoulder(x: int, y: int) -> RGB:
    """Continue the tongues of the yoke over the top of the shoulders."""
    return PATCH.at(Spot("up", x, y, x, 0), -1.0 if y % 3 == 2 else 0.9)


def skirt_light(spot: Spot) -> float:
    """Shade the cloth right below the belt and let folds run down from there."""
    fold = (0.4, 0.0, -0.5, 0.0)[spot.around % 4]
    return drape(spot) + fold + 0.5 - (1.6 if spot.y == BELT.stop else 0.0)


def paint_skirt(
    sheet: Sheet, paint: Paint, hem: Mapping[str, Sequence[int]], edge: Paint
) -> None:
    """Hang the cloth below the belt over the hips and both thighs, down to a ragged hem."""

    def last(side: str, x: int, width: int) -> int:
        """Find the last row of a column."""
        rows = hem[side]
        return rows[x] if len(rows) == width else rows[min(x, width - 1 - x)]

    def cloth(spot: Spot) -> RGB | None:
        """Cut the cloth at the hem and border it."""
        end = last(spot.side, spot.x, spot.width)
        if not BELT.stop <= spot.y <= end:
            return None
        beside = [
            last(spot.side, x, spot.width)
            for x in (spot.x - 1, spot.x + 1)
            if 0 <= x < spot.width
        ]
        border = (spot.y == end and end >= CROTCH) or spot.y > min(beside)
        return (edge if border else paint)(spot)

    def over_thigh(spot: Spot) -> RGB | None:
        """Continue the trunk on the right leg, whose inner side stays free."""
        if spot.side == "west":
            return None
        # Seen from behind, the right leg is the right half of the back.
        x = spot.x + 8 * (spot.side == "south")
        width = 8 if spot.across else 16
        around = {"east": 0, "north": 8, "south": 32}[spot.side] + x
        return cloth(Spot(spot.side, x, spot.y, around, width))

    sheet.wrap((("hips", 14),), cloth, outer=True)
    sheet.wrap((("thigh_r", CROTCH),), over_thigh, outer=True)


def paint_belt(sheet: Sheet) -> None:
    """Lay a leather belt around the waist, with a buckle in front."""

    def belt(spot: Spot) -> RGB | None:
        """Paint the three rows of the belt."""
        if spot.y not in BELT:
            return None
        row = spot.y - BELT.start
        if spot.side == "north" and (key := motif(BUCKLE, spot.x - 6, row)) != ".":
            return BRASS.tone(0.8 if key == "G" else -1.6)
        return STRAP.at(spot, (1.0, 0.0, -1.6)[row] - (0.6 if spot.across else 0.0))

    sheet.wrap((("hips", 14),), belt, outer=True)


def paint_under(sheet: Sheet, dyes: Dyes) -> None:
    """Paint the undershirt and the trousers on the trunk."""

    def under(spot: Spot) -> RGB:
        """Paint what lies on the skin."""
        if spot.y >= BELT.stop:
            return dyes.trousers.at(spot, -1.4)
        return dyes.under.at(spot, 0.2 - 0.3 * spot.y)

    sheet.wrap(TRUNK, under)
    for part, end, material in (
        ("chest", "up", dyes.under),
        ("chest", "down", dyes.under),
        ("hips", "up", dyes.under),
        ("hips", "down", dyes.trousers),
    ):
        sheet.cap(part, end, material, -2.0)


def paint_coat(sheet: Sheet) -> None:
    """Paint the coat of the traveler with its belt and skirt."""

    def coat(spot: Spot) -> RGB | None:
        """Sew the yoke, the straps and the seams on the cloth, and leave the front open."""
        light = drape(spot) - (0.9 if spot.y >= BELT.start - 1 else 0.0)
        if in_neckline(spot):
            return None
        if color := yoke(spot):
            return color
        # The tongues throw a shadow on the cloth.
        if yoke(Spot(spot.side, spot.x, spot.y - 1, spot.around, spot.width)):
            light -= 1.0
        if spot.side == "north" and 5 <= spot.x <= 11 and spot.y in STRAPS:
            buckle = {10: BRASS.tone(1.0), 11: BRASS.tone(-1.6)}
            return buckle.get(spot.x, STRAP.at(spot, 0.4))
        if spot.side == "north" and spot.x == 8:
            return None
        if spot.side == "north" and spot.x in (7, 9):
            light += 0.8 if spot.x == 7 else -1.0
        if spot.side == "south":
            key = motif(MEND, spot.x - MEND_CORNER[0], spot.y - MEND_CORNER[1])
            if key != ".":
                return PATCH.at(spot, MEND_LIGHT[key])
            if spot.half == 7:
                light += 0.6 if spot.x == 7 else -1.4
        if spot.across and spot.x == 4:
            light -= 1.0
        return COAT.at(spot, light)

    sheet.wrap(TRUNK, coat, outer=True)
    paint_belt(sheet)
    paint_skirt(
        sheet,
        lambda spot: COAT.at(spot, skirt_light(spot)),
        HEM,
        lambda spot: PATCH.at(spot, skirt_light(spot)),
    )
    sheet.face("chest", "up", shoulder, outer=True)


def paint_pouch(sheet: Sheet, material: Material = OCHRE) -> None:
    """Paint the pouch that hangs on the belt over every coat."""

    def pouch(spot: Spot) -> RGB:
        """Close the pouch with a flap and a button."""
        key = motif(POUCH, spot.x, spot.y) if spot.side == "north" else "f"
        if key == "g":
            return BRASS.tone(0.5)
        side = 0.0 if spot.side == "north" else -1.2
        return material.at(spot, POUCH_LIGHT[key] + side - 0.2 * spot.y)

    sheet.wrap((("pouch", 0),), pouch)
    sheet.cap("pouch", "up", material, 0.4)
    sheet.cap("pouch", "down", material, -2.5)


def paint_roll(sheet: Sheet, material: Material = ROLL) -> None:
    """Paint the rolled blanket that hangs on the back of the belt."""
    # What the letters in the end of the roll stand for
    windings = {"r": material, "d": STRAP}

    def roll(spot: Spot) -> RGB:
        """Tie the blanket with two straps, and show its windings at both ends."""
        if spot.across:
            return windings[motif(ROLL_END, spot.x, spot.y)].at(spot, 0.0)
        if spot.half in ROLL_STRAPS:
            return STRAP.at(spot, 0.8 - 0.5 * spot.y)
        return material.at(spot, (1.4, 0.6, -0.4, -1.8)[spot.y] + folds(spot.x, 0))

    def roll_top(x: int, y: int) -> RGB:
        """Run the straps on over the top."""
        strap = min(x, 11 - x) in ROLL_STRAPS
        return (STRAP if strap else material).at(Spot("up", x, y, x, 12), 1.2)

    sheet.wrap((("roll", 0),), roll)
    sheet.face("roll", "up", roll_top, outer=False)
    sheet.cap("roll", "down", material, -2.5)


# --- The limbs --------------------------------------------------------------------------------

# The tongues of the yoke run on over the shoulder. The patterns begin at the back of the outside.
YOKE_SLEEVE = {
    "east": ("ppsppspp", "ps.ps.ps", "gs.ps.gs", "...gs..."),
    "north": ("ppsppp", "ps.pss", "gs.gs."),
    "south": ("pppspp", "ssp.sp", ".sg.sg"),
    "west": ("pppppppp", "ssssssss"),
}
# The last row of the coat sleeve around the arm, then the rows of the bracer
SLEEVE = (10, 11, 10, 9, 10, 11, 10, 9, 10, 11, 9, 10, 11, 10) * 2
BRACER = range(20, 27)
# The last row of the trousers, and the patch on one knee with its stitches
TROUSER_END = 20
KNEE_CORNER = (1, 7)
KNEE = ("xoxoxo", "oppppx", "xppppo", "oppppx", "xppppo", "oxoxox")
KNEE_LIGHT = {"p": 0.8, "x": -1.4, "o": 2.0}
# Boots: the folded top, the laces that cross on the tongue in the middle, and the shoe
BOOT_FOLD = range(21, 24)
TONGUE = (3, 4)
SOLE = 35
SHOE = 32


def paint_hands(sheet: Sheet, skin: Material = SKIN) -> None:
    """Paint plain hands. The first person sees them from all sides, so they have one color."""
    sheet.wrap((("hand_r", 0),), lambda _: skin.tone(0.0))
    for end in ("up", "down"):
        sheet.cap("hand_r", end, skin)


def paint_arms(sheet: Sheet) -> None:
    """Paint a short coat sleeve over a long one, and a bracer."""

    def under(spot: Spot) -> RGB:
        """Paint the long sleeve on the skin, down to a line of bare wrist."""
        if spot.y >= BRACER.stop:
            return SKIN.tone(-1.6 if spot.y == BRACER.stop else 0.0)
        shadow = spot.y == SLEEVE[spot.around] + 1
        return UNDER.at(spot, limb_light(spot) - 1.6 * shadow)

    def sleeve(spot: Spot) -> RGB | None:
        """Lay the short sleeve of the coat over it, with the yoke on the shoulder."""
        light = limb_light(spot) + 0.8 - 0.05 * spot.y
        end = SLEEVE[spot.around]
        key = motif(YOKE_SLEEVE[spot.side], spot.x, spot.y)
        if key != ".":
            return {
                "p": PATCH.at(spot, light),
                "s": PATCH.at(spot, light - 1.8),
                "g": BRASS.tone(-0.8),
            }[key]
        if spot.y > end:
            return None
        return (PATCH if spot.y == end else COAT).at(spot, light)

    def bracer(spot: Spot) -> RGB | None:
        """Lace leather around the forearm, on the outside."""
        if spot.y not in BRACER:
            return None
        light = limb_light(spot)
        if spot.y in (BRACER.start, BRACER[-1]):
            return STRAP.at(spot, light)
        if spot.side == "east" and spot.x in (3, 4):
            laced = spot.x - 3 == spot.y % 2
            return LACE if laced else STRAP.tone(-2.0)
        return OCHRE.at(spot, light + 0.7 - 0.2 * (spot.y - BRACER.start - 1))

    sheet.wrap(ARM, under)
    sheet.wrap(ARM[:1], sleeve, outer=True)
    sheet.wrap(ARM[1:], bracer, outer=True)
    sheet.face("upper_arm_r", "up", shoulder, outer=True)
    sheet.cap("upper_arm_r", "up", UNDER)
    sheet.cap("upper_arm_r", "down", UNDER, -1.0)
    sheet.cap("forearm_r", "up", UNDER)
    sheet.cap("forearm_r", "down", SKIN)


def paint_legs(sheet: Sheet, dyes: Dyes) -> None:
    """Paint the trousers and the laced boots."""

    def leg(spot: Spot) -> RGB:
        """Layer trousers, boot and sole."""
        light = limb_light(spot)
        if spot.y <= TROUSER_END:
            worn = 0.7 if spot.side == "north" and 11 <= spot.y <= 17 else 0.0
            seam = 1.6 if spot.side == "east" and spot.x == 4 else 0.0
            return dyes.trousers.at(spot, light + worn - seam)
        if spot.y == SOLE:
            return STRAP.tone(-4.0)
        if spot.side == "north" and spot.x in TONGUE and spot.y < SHOE:
            laced = spot.x - TONGUE[0] == spot.y // 2 % 2
            return LACE if laced else STRAP.tone(-2.0)
        if spot.y >= SHOE:
            # The toe and the heel are of darker leather.
            toe = spot.side == "north" or (spot.across and spot.x in (0, 1, 6, 7))
            if toe or spot.side == "south":
                return STRAP.at(spot, light + (0.8 if spot.y == SHOE else 0.0))
        # The hide is pale beside the laces and darkens toward the ankle.
        beside = spot.side == "north" and spot.x in (2, 5)
        return dyes.boots.at(spot, light + 0.6 + 0.8 * beside - 0.12 * (spot.y - 22))

    def fold(spot: Spot) -> RGB | None:
        """Turn the top of the boot over."""
        if spot.y not in BOOT_FOLD:
            return None
        row = spot.y - BOOT_FOLD.start
        return STRAP.at(spot, limb_light(spot) + (1.6, 0.8, -1.4)[row])

    sheet.wrap(LEG, leg)
    sheet.wrap(LEG[1:2], fold, outer=True)
    sheet.cap("thigh_r", "up", dyes.trousers, -1.0)
    sheet.cap("thigh_r", "down", dyes.trousers, -1.0)
    sheet.cap("shin_r", "up", dyes.trousers)
    sheet.cap("shin_r", "down", dyes.boots, -1.0)
    sheet.cap("foot_r", "up", dyes.boots, -1.0)
    sheet.cap("foot_r", "down", STRAP, -4.0)


def paint_knee(sheet: Sheet) -> None:
    """Sew a patch on the left knee alone."""

    def patch(x: int, y: int) -> RGB | None:
        """Stitch the border of the patch."""
        key = motif(KNEE, x - KNEE_CORNER[0], y - KNEE_CORNER[1])
        spot = Spot("north", x, y, x, 8)
        light = KNEE_LIGHT.get(key)
        return None if light is None else UNDER.at(spot, light)

    sheet.face("thigh_l", "north", patch, outer=False)


def traveler_skin() -> Grid:
    """Paint the whole traveler."""
    sheet, dyes = Sheet(), Dyes()
    Head().paint(sheet)
    paint_bun(sheet)
    paint_locks(sheet)
    paint_neck(sheet)
    paint_under(sheet, dyes)
    paint_coat(sheet)
    paint_pouch(sheet)
    paint_roll(sheet)
    paint_arms(sheet)
    paint_hands(sheet)
    paint_legs(sheet, dyes)
    sheet.mirror()
    paint_knee(sheet)
    return sheet.rows


def build(out: Output) -> None:
    """Collect the skin of the player."""
    out.picture("entity/traveler", traveler_skin())
