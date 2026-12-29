"""Shared parts of the animal generators: limbs, keyframes, gaits, and the finished model."""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, replace
from typing import Any

from animals.coats import CoatPainter, CoatPalette
from canvas import Grid
from common import tidy

Vec = tuple[float, float, float]
# A whole vector, or only its usual axis: the pitch of a turn, the height of a move
Pose = float | Vec
# The keyframes of one part, by what they change
Track = dict[str, list[list[Any]]]
Tracks = dict[str, Track]
Clip = dict[str, Any]

# What the game plays for every species
CLIPS = {"idle", "walk", "run", "graze", "alert", "attack", "dead", "held"}
MOST_BOXES = 24


@dataclass(frozen=True)
class Box:
    """One box of a part, from its lower corner, and the kind of coat on it."""

    at: Vec
    size: tuple[int, int, int]
    style: str
    inflate: float = 0.0

    def mirrored(self) -> Box:
        """Swap the left and the right side."""
        x, y, z = self.at
        return replace(self, at=(-(x + self.size[0]), y, z))


@dataclass(frozen=True)
class Part:
    """Boxes that turn together around a pivot, which is given relative to the parent."""

    name: str
    pivot: Vec
    boxes: Sequence[Box]
    parent: str | None = None
    rotation: Vec = (0.0, 0.0, 0.0)
    # Only on "male", "female", "adult", "young" or "woolly" animals
    only: str | None = None


@dataclass(frozen=True)
class Leg:
    """The left leg of one end: a thigh, a shin from the knee down, and maybe a paw."""

    parent: str
    hip: Vec
    thigh: Box
    # The knee sits right below the hip.
    knee: tuple[float, float]
    shin: Box
    # Degrees that the thigh leans back and the shin leans forward again
    lean: float = 0.0
    ankle: Vec = (0.0, 0.0, 0.0)
    paw: Box | None = None

    def parts(self, end: str) -> list[Part]:
        """Build the leg and its mirror image, for the front (`f`) or the back (`b`)."""
        thigh, shin = f"leg_{end}l", f"shin_{end}l"
        left = [
            Part(thigh, self.hip, [self.thigh], self.parent, (self.lean, 0, 0)),
            Part(shin, (0, *self.knee), [self.shin], thigh, (-self.lean, 0, 0)),
        ]
        if self.paw is not None:
            left.append(Part(f"paw_{end}l", self.ankle, [self.paw], shin))
        return both_sides(*left)


def four_legs(front: Leg, back: Leg) -> list[Part]:
    """Build the legs of a quadruped from its left front and its left back leg."""
    return front.parts("f") + back.parts("b")


def both_sides(*left: Part) -> list[Part]:
    """Return parts of the left side, whose names end in `l`, followed by their mirror images."""
    names = {part.name for part in left}
    right = []
    for part in left:
        (x, y, z), (pitch, yaw, roll) = part.pivot, part.rotation
        right.append(
            replace(
                part,
                name=part.name[:-1] + "r",
                pivot=(-x, y, z),
                boxes=[box.mirrored() for box in part.boxes],
                parent=part.parent[:-1] + "r"
                if part.parent is not None and part.parent in names
                else part.parent,
                rotation=(pitch, -yaw, -roll),
            )
        )
    return [*left, *right]


# ---------------------------------------------------------------------------
# Keyframes
# ---------------------------------------------------------------------------


def keyframes(axis: int, poses: Sequence[Any]) -> list[list[Any]]:
    """Spread poses over a clip: a first one, `(time, pose)` pairs, and a last one."""
    first, *middle, last = poses
    frames = []
    for time, pose in [(0, first), *middle, (1, last)]:
        if not isinstance(pose, tuple):
            pose = tuple(pose if index == axis else 0 for index in range(3))
        frames.append([time, list(pose)])
    return frames


def turn(*poses: Any) -> Track:
    """Rotate a part through these poses. A plain number is a pitch."""
    return {"rotation": keyframes(0, poses)}


def move(*poses: Any) -> Track:
    """Shift a part through these poses. A plain number is a height."""
    return {"position": keyframes(1, poses)}


def swing(first: Pose, second: Pose) -> Track:
    """Rotate from one pose to another and back."""
    return turn(first, (0.5, second), first)


def bounce(low: float, high: float) -> Track:
    """Rise twice in a stride, whenever two feet pass each other."""
    return move(low, (0.25, high), (0.5, low), (0.75, high), low)


def bound(top: float, height: float, rear: float, dive: float) -> Track:
    """Leap once in a stride: highest at `top`, first with the head up, then with it down."""
    return move(0.2, (top, height), (0.85, 0), 0.2) | turn(rear, (0.45, dive), rear)


def mirrored(name: str, left: Track) -> Tracks:
    """Turn the left part `name_l` like this, and the right one as in a mirror."""
    right = {
        "rotation": [
            [time, [pitch, -yaw, -roll]]
            for time, (pitch, yaw, roll) in left["rotation"]
        ]
    }
    return {f"{name}_l": left, f"{name}_r": right}


def trot(forward: float, back: float) -> Tracks:
    """Swing the legs in diagonal pairs."""
    one, other = swing(forward, back), swing(back, forward)
    return {"leg_fl": one, "leg_br": one, "leg_fr": other, "leg_bl": other}


def bend_front_knees(planted: float, lifted: float, landing: float) -> Tracks:
    """Bend each front knee while its leg swings forward in a trot."""
    return {
        "shin_fl": turn(planted, (0.25, lifted), (0.5, landing), planted),
        "shin_fr": turn(landing, (0.5, planted), (0.75, lifted), landing),
    }


def gallop(
    fl: tuple[float, float],
    fr: tuple[float, float],
    bl: tuple[float, float],
    br: tuple[float, float],
) -> Tracks:
    """Swing every leg by angles of its own, so that a run looks less even than a trot."""
    legs = {"leg_fl": fl, "leg_fr": fr, "leg_bl": bl, "leg_br": br}
    return {leg: swing(*angles) for leg, angles in legs.items()}


def stand(pitch: float) -> Tracks:
    """Keep all four feet on the ground under a body that leans by the opposite angle."""
    legs = ("leg_fl", "leg_fr", "leg_bl", "leg_br")
    return {leg: turn(pitch, pitch) for leg in legs}


def clip(
    tracks: Tracks,
    *,
    seconds: float | None = None,
    stride: float | None = None,
    loop: bool = True,
) -> Clip:
    """Describe an animation that runs by time, or by the distance walked."""
    if (seconds is None) == (stride is None):
        raise ValueError("a clip needs either a time or a stride")
    pace = {"stride": stride} if seconds is None else {"seconds": seconds}
    return {**pace, "loop": loop, "tracks": tracks}


def fall(seconds: float, down: float, depth: float, **limp: Pose) -> Clip:
    """Drop onto the side until the time `down`, while the named parts go limp."""
    side = (0, 0, 90)
    body = turn(0, (down, side), side) | move(0, (down, -depth), -depth)
    parts = {part: turn(0, pose) for part, pose in limp.items()}
    return clip({"body": body, **parts}, seconds=seconds, loop=False)


# ---------------------------------------------------------------------------
# The finished model
# ---------------------------------------------------------------------------


def pack_boxes(sizes: Sequence[tuple[int, int, int]], sheet: int) -> list[list[int]]:
    """Lay the unwrapped boxes on shelves of a square sheet, and return their corners."""
    places = [[0, 0] for _ in sizes]
    x = y = shelf = 0
    # The tallest first, so every shelf is well used.
    order = [(d + h, 2 * (w + d), -index) for index, (w, h, d) in enumerate(sizes)]
    for height, width, index in sorted(order, reverse=True):
        if x + width > sheet:
            x, y, shelf = 0, y + shelf, 0
        if width > sheet or y + height > sheet:
            raise ValueError(f"box {-index} does not fit on a sheet of {sheet} pixels")
        places[-index] = [x, y]
        x, shelf = x + width, max(shelf, height)
    return places


@dataclass(frozen=True)
class Species:
    """Everything that sets one animal apart. The sheet is a square with this side."""

    name: str
    sheet: int
    young_scale: float
    parts: Sequence[Part]
    clips: dict[str, Clip]
    adult: CoatPalette
    young: CoatPalette
    painter: type[CoatPainter] = CoatPainter

    def check(self) -> None:
        """Refuse a model that the engine would refuse, or play wrongly."""
        names = [part.name for part in self.parts]
        if len(set(names)) != len(names):
            raise ValueError(f"{self.name}: two parts have the same name")
        boxes = sum(len(part.boxes) for part in self.parts)
        if boxes > MOST_BOXES:
            raise ValueError(f"{self.name}: {boxes} boxes, but {MOST_BOXES} at most")
        for part in self.parts:
            if part.parent is not None and part.parent not in names:
                raise ValueError(f"{self.name}: no part {part.parent} for {part.name}")
            if part.only not in {None, "male", "female", "young", "adult", "woolly"}:
                raise ValueError(f"{self.name}: {part.name} is only for {part.only}")
        if missing := CLIPS - self.clips.keys():
            raise ValueError(f"{self.name}: missing clips {sorted(missing)}")
        for name, played in self.clips.items():
            for part, track in played["tracks"].items():
                if part not in names:
                    raise ValueError(f"{self.name}: {name} moves the unknown {part}")
                for frames in track.values():
                    if played["loop"] and frames[0][1] != frames[-1][1]:
                        raise ValueError(f"{self.name}: {name} jumps at {part}")

    def animal(self) -> tuple[dict[str, Any], Grid, Grid]:
        """Return the model, and the coats of adult and young animals."""
        self.check()
        boxes = [box for part in self.parts for box in part.boxes]
        places = pack_boxes([box.size for box in boxes], self.sheet)
        corners = iter(places)
        parts = []
        for part in self.parts:
            entry: dict[str, Any] = {
                "name": part.name,
                "pivot": part.pivot,
                "rotation": part.rotation,
                "boxes": [
                    {
                        "from": box.at,
                        "size": box.size,
                        "inflate": box.inflate,
                        "uv": next(corners),
                    }
                    for box in part.boxes
                ],
            }
            if part.parent is not None:
                entry["parent"] = part.parent
            if part.only is not None:
                entry["only"] = part.only
            parts.append(entry)
        model = {
            "texture": f"animal/{self.name}",
            "young_scale": self.young_scale,
            "parts": parts,
            "clips": self.clips,
            "young_texture": f"animal/{self.name}_young",
        }
        coats = []
        for age, palette in (("adult", self.adult), ("young", self.young)):
            coat = self.painter(self.sheet, palette, f"animal:{self.name}:{age}")
            for (u, v), box in zip(places, boxes):
                coat.paint_box(u, v, *box.size, box.style)
            coats.append(coat.canvas)
        return tidy(model), coats[0], coats[1]
