"""Generate the textures and models of Voxelith's coral reefs and beaches.

Blocks: reef rock in three tones and coral sand. Models: the shelves of the pedestals, fifteen
kinds of corals, sponges and anemones, three shells and a starfish.

All textures are 32x32 pixels with an alpha of 0 or 255, tuned for the haze of warm water
(#4e9298), which swallows red and dims whatever lies deep. Hard bodies are boxes of cards
with darker sides. They are closed on all sides: no floating sheets, no missing walls.
"""

import math
import random
from collections.abc import Callable
from functools import partial
from typing import Any, NamedTuple

import numpy as np
from canvas import (
    blank_canvas,
    blend_rgb,
    clear_border,
    draw_line,
    scale_rgb,
    value_noise,
)
from common import Output
from flora.pack import (
    SHEET,
    angles,
    around,
    box,
    flat_card,
    make_card,
    ring_place,
    rotate_point,
    rotation_matrix,
    save_tex,
    upright,
    window,
)
from PIL import Image, ImageDraw

RGB = tuple[int, int, int]
Palette = tuple[RGB, ...]
Point = tuple[float, float]
Vec3 = tuple[float, float, float]
Uv = tuple[int, int, int, int]
Shade = tuple[float, float]
Card = dict[str, Any]
# Picks the window of a face from its width and height
Cut = Callable[[float, float], Uv]


def palette(codes: str) -> Palette:
    """Read colours from `#rrggbb` codes, usually from the darkest to the lightest."""
    return tuple(
        (int(code[1:3], 16), int(code[3:5], 16), int(code[5:7], 16))
        for code in codes.split()
    )


def tone_index(value: float, count: int) -> int:
    """Choose one of several tones for a brightness from 0 to 1."""
    return max(0, min(count - 1, int(value * count)))


def tone(colours: Palette, value: float) -> RGB:
    """Pick the colour for a brightness from 0 to 1."""
    return colours[tone_index(value, len(colours))]


def save_skin(
    out: Output, colours: np.ndarray, name: str, folder: str = "plant"
) -> None:
    """Save a sheet without any holes."""
    alpha = np.full((32, 32), 255, dtype=np.uint8)
    save_tex(out, np.dstack([colours, alpha]), name, folder=folder)


def save_cutout(
    out: Output, image: np.ndarray, name: str, *, rooted: bool = False
) -> None:
    """Save a shape with a transparent rim, which stays open below whatever has roots."""
    clear_border(image, left=True, right=True, bottom=not rooted)
    save_tex(out, image, name)


def fractal_noise(rng: random.Random, *octaves: tuple[int, float]) -> np.ndarray:
    """Add up noise of several frequencies with their weights, stretched to 0 to 1."""
    total = np.asarray(
        sum(value_noise(rng, frequency) * weight for frequency, weight in octaves)
    )
    return (total - total.min()) / (total.max() - total.min())


def cell_noise(
    rng: random.Random, side: int, jitter: float
) -> tuple[np.ndarray, np.ndarray]:
    """Scatter so many points along each side of a seamless sheet.

    Return the distance to the nearest point, and how much farther away the second one is.
    Both are measured in steps between the points.
    """
    step = 32 / side
    points = [
        [(cell + 0.5 + (rng.random() - 0.5) * jitter) * step % 32 for cell in (x, y)]
        for y in range(side)
        for x in range(side)
    ]
    rows, columns = np.mgrid[0:32, 0:32].astype(float)
    nearest, second = np.full((32, 32), 1e9), np.full((32, 32), 1e9)
    for x, y in points:
        across, down = np.abs(columns - x), np.abs(rows - y)
        distance = np.hypot(
            np.minimum(across, 32 - across), np.minimum(down, 32 - down)
        )
        closer = distance < nearest
        second = np.where(closer, nearest, np.minimum(second, distance))
        nearest = np.where(closer, distance, nearest)
    return (
        np.clip(nearest / step, 0, 1.5),
        np.clip((second - nearest) / step, 0, 1.5),
    )


def limb(
    texture: str,
    foot: Vec3,
    width: float,
    length: float,
    rotate: Vec3,
    cut: Cut,
    *,
    lid: tuple[str, Uv] | None = None,
    shade: Shade,
) -> list[Card]:
    """Grow a square limb from its foot. Without a lid something else covers its end."""
    x, y, z = foot
    low = (x - width / 2, y, z - width / 2)
    high = (x + width / 2, y + length, z + width / 2)
    cards = box(texture, low, high, cut, lid=lid, rotate=rotate, shade=shade)
    return cards if lid else cards[:-1]


def prism(
    texture: str,
    foot: Vec3,
    width: float,
    length: float,
    rotate: Vec3,
    cut: Cut,
    *,
    tip: str | None = None,
    shade: Shade = (0.74, 1.0),
) -> list[Card]:
    """Grow a branch with only three sides, too thin for anyone to count them."""
    x, y, z = foot
    from_axis = width / (2.0 * math.sqrt(3.0))
    low = (x - width / 2, y, z + from_axis)
    high = (x + width / 2, y + length, z + from_axis)
    turn = rotation_matrix(*rotate)
    cards = []
    for side in range(3):
        facing = angles(turn @ rotation_matrix(0.0, side * 120.0, 0.0))
        light = (shade[0] * (1.0 - 0.08 * side), shade[1] * (1.0 - 0.05 * side))
        uv = cut(width, length)
        cards.append(make_card(texture, low, high, uv, foot, facing, False, light))
    if tip:
        half = width / math.sqrt(3)
        low, high = (
            (x - half, y + length, z - half),
            (x + half, y + length, z + half),
        )
        cards.append(make_card(tip, low, high, SHEET, foot, rotate, False, (1.0, 1.0)))
    return cards


# Pixels per unit on a lid that is cut along a polygon
LID_PIXELS = 3


def save_lid(out: Output, colours: np.ndarray, name: str, corners: list[Point]) -> None:
    """Save a sheet that is cut along a polygon around the middle of the block.

    It keeps every pixel that the polygon touches, so no gap opens above its walls.
    """
    fine = Image.new("L", (256, 256))
    outline = [
        (128 + (x - 8) * LID_PIXELS * 8, 128 + (z - 8) * LID_PIXELS * 8)
        for x, z in corners
    ]
    ImageDraw.Draw(fine).polygon(outline, fill=1)
    covered = np.asarray(fine).reshape(32, 8, 32, 8).sum(axis=(1, 3))
    mask = np.where(covered > 8, 255, 0).astype(np.uint8)
    save_tex(out, np.dstack([colours, mask]), name)


def lid(texture: str, y: float, shade: Shade) -> Card:
    """Lay such a sheet on its polygon."""
    return flat_card(texture, 8, y, 8, 32 / LID_PIXELS, SHEET, (0, 0, 0), shade=shade)


def walls(
    texture: str,
    corners: list[Point],
    foot: float,
    height: float,
    rows: int,
    shade: Shade,
) -> list[Card]:
    """Close a polygon with side cards, which show the upper rows of a sheet.

    Sides that face away from the light are a little darker.
    """
    cards = []
    for (x0, z0), (x1, z1) in zip(corners, corners[1:] + corners[:1]):
        width = math.hypot(x1 - x0, z1 - z0)
        yaw = math.degrees(math.atan2(z0 - z1, x1 - x0))
        light = 0.88 + 0.12 * math.cos(math.radians(yaw - 35))
        x, z = (x0 + x1) / 2, (z0 + z1) / 2
        uv = (0, 0, min(32, max(1, round(width * rows / height))), rows)
        turn = (0, yaw, 0)
        sides = (shade[0] * light, shade[1] * light)
        cards.append(
            upright(texture, x, z, width, height, uv, turn, shade=sides, y=foot)
        )
    return cards


# ---------------------------------------------------------------------------
# Rock, sand and pedestals
# ---------------------------------------------------------------------------

REEF_ROCKS = {
    "gray": (palette("#3f3a35 #575148 #6d665c #827a6f #958d80 #a89f90"), 101),
    "rose": (palette("#4a3037 #67414a #80525c #96646d #a9767f #ba8991"), 138),
    "olive": (palette("#3a4227 #505b36 #667344 #7a8853 #8d9c62 #9fae72"), 175),
}
# Pink, ochre and teal algae
CRUSTS = (
    palette("#a85468 #cc7286"),
    palette("#a67c32 #cca24c"),
    palette("#3e8a80 #5ead9f"),
)
SAND = palette("#e1d9c7 #e9e2d2 #f0eadc #f5f1e6 #faf7ef")
SAND_FLECKS = palette("#d7cebb #dcd2c1 #e5d4ca")
NEIGHBOURS = ((1, 0), (-1, 0), (0, 1), (0, -1))


def paint_reef_rock(out: Output, tone_name: str) -> None:
    """Paint rough limestone with pits, and crusts of algae that spread over it."""
    colours, seed = REEF_ROCKS[tone_name]
    rng = random.Random(seed)
    lumps = fractal_noise(rng, (4, 0.35), (8, 0.65))
    grain = fractal_noise(rng, (8, 0.45), (16, 0.55))
    _, ridges = cell_noise(rng, 4, 0.90)
    holes, _ = cell_noise(rng, 4, 0.92)
    height = 0.46 * lumps + 0.30 * grain + 0.24 * np.clip(ridges * 1.4, 0, 1)
    pits = (holes + (grain - 0.5) * 0.22) < 0.28
    depths = (holes + (grain - 0.5) * 0.16) < 0.14
    # The lower edge of a pit catches the light.
    edges = np.roll(pits, 1, 0) & ~pits & (lumps > 0.42) & ~depths
    low, high = (float(np.percentile(height, share)) for share in (5, 95))
    height = np.clip((height - low) / (high - low), 0, 1)
    image = blank_canvas(channels=3)
    for y, x in np.ndindex(32, 32):
        index = tone_index(0.24 + float(height[y, x]) * 0.68, len(colours))
        if depths[y, x]:
            index = 0
        elif pits[y, x]:
            index = max(0, index - 2)
        elif edges[y, x]:
            index = min(len(colours) - 1, index + 1)
        image[y, x] = colours[index]

    # Nine crusts on a loose grid, each of six to ten pixels that touch each other
    places = [
        ((column * 10 + rng.randrange(10)) % 32, (row * 10 + rng.randrange(10)) % 32)
        for row in range(3)
        for column in range(3)
    ]
    rng.shuffle(places)
    taken = set()
    for number, start in enumerate(places):
        dark, light = CRUSTS[number % 3]
        size = rng.randint(6, 10)
        border = [start]
        crust = {start}
        while len(crust) < size and border:
            x, y = border.pop(rng.randrange(len(border)))
            for dx, dy in NEIGHBOURS:
                place = ((x + dx) % 32, (y + dy) % 32)
                if place not in crust and not depths[place[1], place[0]]:
                    crust.add(place)
                    border.append(place)
        for x, y in list(crust)[:size]:
            if (x, y) in taken or depths[y, x]:
                continue
            red, green, blue = (int(channel) for channel in image[y, x])
            colour = light if rng.random() < 0.42 else dark
            image[y, x] = blend_rgb((red, green, blue), colour, 0.78)
            taken.add((x, y))
    save_skin(out, image, f"reef_rock_{tone_name}", folder="block")


def paint_coral_sand(out: Output) -> None:
    """Paint pale sand of ground shells and corals with a few darker flecks."""
    rng = random.Random(293)
    waves = fractal_noise(rng, (4, 0.45), (8, 0.55))
    grains = fractal_noise(rng, (8, 0.25), (16, 0.75))
    image = blank_canvas(channels=3)
    for y, x in np.ndindex(32, 32):
        mixed = 0.52 * waves[y, x] + 0.48 * grains[y, x]
        image[y, x] = tone(SAND, 0.16 + mixed * 0.74)
    for _ in range(36):
        fleck = SAND_FLECKS[rng.randrange(len(SAND_FLECKS))]
        image[rng.randrange(32), rng.randrange(32)] = fleck
    save_skin(out, image, "sand_coral", folder="block")


# Thin corals that grow out of the sides of a pedestal: palette and seed
SHELVES = {
    "tan": (palette("#5e462c #846640 #a88658 #c8a876 #e4cea4"), 310),
    "rust": (palette("#562a20 #80402c #a65838 #c6764c #e09e70"), 339),
    "plum": (palette("#442838 #683e54 #8c566e #ac728a #cc9cae"), 368),
}
TUFTS = {
    "reef_tuft": (palette("#7c4d66 #9a647f #b67e98 #cf9fb3"), 399),
    "reef_tuft_ochre": (palette("#947434 #b49046 #d0ad5c #e6ca7a"), 409),
}
# Where a shelf may grow: middle of the wall, lowest and highest place, turn
SHELF_SITES = (
    (8, 12.8, 10.6, 13.8, 0),
    (8, 3.2, 10.6, 13.8, 180),
    (12.8, 8, 7.8, 13.8, 90),
    (3.2, 8, 7.8, 13.8, -90),
    (8, 14.8, 2.2, 8.6, 0),
    (8, 1.2, 2.2, 8.6, 180),
    (14.8, 8, 2, 5.6, 90),
    (1.2, 8, 2, 5.6, -90),
)


def paint_shelf(out: Output, name: str) -> None:
    """Paint half a disc with growth rings and a pale scalloped edge."""
    colours, seed = SHELVES[name]
    rng = random.Random(seed)
    image = blank_canvas()
    phase = rng.random() * math.tau
    for y, x in np.ndindex(32, 32):
        dx, dy = (x - 15.5) / 14.5, (31 - y) / 17.5
        radius, angle = math.hypot(dx, dy), math.atan2(dy, dx)
        edge = 0.90 + 0.09 * math.sin(angle * 5 + phase)
        edge += 0.04 * math.sin(angle * 11 - phase)
        if radius > edge:
            continue
        share = radius / edge
        ring = math.sin(share * 13 + rng.uniform(-0.15, 0.15)) * 0.5 + 0.5
        inner = tone_index(0.18 + share * 0.55 + ring * 0.22, len(colours) - 1)
        image[y, x] = (*colours[-1 if share > 0.86 else inner], 255)
    save_cutout(out, image, f"reef_shelf_{name}", rooted=True)


def paint_tuft(out: Output, name: str) -> None:
    """Paint six short stalks that spread from one place and grow paler to their tips."""
    colours, seed = TUFTS[name]
    rng = random.Random(seed)
    image = blank_canvas()
    for stalk in range(6):
        x = 10.5 + stalk * 2.2 + rng.uniform(-0.4, 0.4)
        end = (x + (x - 16) * 0.34, 31 - rng.uniform(7, 13))
        draw_line(image, (x, 31), end, lambda share: tone(colours, share * 0.95), 1.1)
    save_cutout(out, image, name, rooted=True)


def build_pedestals(out: Output) -> None:
    """Dress the boxes of the pedestal with five or six shelves and one or two tufts."""
    for name in SHELVES:
        paint_shelf(out, name)
    for name in TUFTS:
        paint_tuft(out, name)
    textures = {
        "t": "plant/reef_shelf_tan",
        "r": "plant/reef_shelf_rust",
        "p": "plant/reef_shelf_plum",
        "u": "plant/reef_tuft",
        "o": "plant/reef_tuft_ochre",
    }
    for variant in range(1, 5):
        rng = random.Random(420 + variant * 41)
        cards = []
        kinds = ["t", "r", "t", "r", "p", "t"]
        rng.shuffle(kinds)
        count = rng.randint(5, 6)
        for kind, site in zip(kinds, rng.sample(SHELF_SITES, count)):
            x, z, lowest, highest, turn = site
            y = rng.uniform(lowest, highest)
            width, depth = rng.uniform(7.2, 11.6), rng.uniform(4.8, 7.6)
            aside = rng.uniform(-1.5, 1.5)
            if turn in (0, 180):
                x += aside
            else:
                z += aside
            low, high = (x - width / 2, y, z), (x + width / 2, y, z + depth)
            rotate = (rng.uniform(-7, 8), turn, rng.uniform(-6, 6))
            # A shelf shows the lower half of its sheet, darker towards its edge.
            half = (0, 14, 32, 32)
            cards.append(
                make_card(kind, low, high, half, (x, y, z), rotate, False, (0.96, 0.72))
            )
        for side in rng.sample((0, 90, 180, 270), 2 if variant % 2 == 0 else 1):
            angle = math.radians(side + rng.uniform(-18, 18))
            x, z = around(angle, 7.1)
            # Tufts stand on the two lower boxes of the pedestal.
            y = 6.9 if side in (0, 180) else 9.9
            rotate = (rng.uniform(-8, 8), rng.uniform(0, 180), rng.uniform(-10, 10))
            low, high = (x - 2.6, y - 0.3, z), (x + 2.6, y + 3.8, z)
            kind = "u" if side in (0, 180) else "o"
            cards.append(
                make_card(kind, low, high, SHEET, (x, y, z), rotate, False, (0.84, 1.0))
            )
        out.model(f"reef-pedestal-{variant}", textures, cards)


# ---------------------------------------------------------------------------
# Branching and soft corals
# ---------------------------------------------------------------------------

# The last colour is the pale tip that still grows.
STAGHORNS = {
    "tan": (palette("#7d613e #96764c #ad8b5b #bfa06e #cfae7e #efe6d4"), 601),
    "blue": (palette("#4a4776 #5d5990 #706ba8 #8480be #9a96d0 #e6e4f2"), 643),
}
# The branches of both stems: stem, pitch added to it, side and size of the turn, length
STAGHORN_FORKS = (
    (0, 20, -1, (42, 62), (7.2, 9.6)),
    (0, -4, 1, (16, 36), (8.8, 11.4)),
    (0, 30, 1, (88, 118), (5.8, 7.8)),
    (1, 16, -1, (34, 58), (6.6, 9.0)),
    (1, 26, 1, (44, 72), (7.8, 10.2)),
)


def paint_staghorn(out: Output, name: str) -> None:
    """Paint a branch with small polyps and a pale upper end, and a triangle as its tip."""
    colours, seed = STAGHORNS[name]
    *body, tip = colours
    polyps = value_noise(random.Random(seed), 16)
    image, cap = blank_canvas(channels=3), blank_canvas()
    for y, x in np.ndindex(32, 32):
        polyp = polyps[y, x]
        if y == 0:
            image[y, x] = blend_rgb(tip, body[-1], 0.15 if polyp < 0.25 else 0.0)
        elif y == 1:
            image[y, x] = blend_rgb(tip, body[-2], 0.45 if polyp > 0.35 else 0.78)
        elif (x + y * 3) % 19 == 0 and polyp < 0.40:
            image[y, x] = body[0]
        elif (x * 2 + y) % 17 == 0 and polyp > 0.68:
            image[y, x] = body[4]
        else:
            image[y, x] = body[1 if polyp < 0.18 else 3 if polyp > 0.84 else 2]
        # The three sides of a branch meet at the corners of this triangle.
        dx, dy = (x - 15.5) / 15.5, (y - 15.5) / 15.5
        if 1.732 * abs(dx) - 1.02 <= dy <= 0.52:
            cap[y, x] = (*tip, 255)
    save_skin(out, image, f"coral_staghorn_{name}")
    save_tex(out, cap, f"coral_staghorn_{name}_tip")


def build_staghorn(out: Output, name: str) -> None:
    """Build a thicket of two stems with five forks, which spread to all sides."""
    paint_staghorn(out, name)
    seed = STAGHORNS[name][1]
    sheet = f"plant/coral_staghorn_{name}"
    textures = {"s": sheet, "t": f"{sheet}_tip"}
    for variant in range(1, 4):
        rng = random.Random(seed + variant * 53)
        yaw = rng.uniform(0, 360)
        pitch = rng.uniform(16, 26)
        across = rng.uniform(145, 200)
        lean = rng.uniform(22, 34)
        turns = ((pitch, yaw, 0), (lean, yaw + across, 0))
        feet = [
            (8 + rng.uniform(-far, far), -0.3, 8 + rng.uniform(-far, far))
            for far in (1, 1.4)
        ]
        widths = rng.uniform(1.6, 1.9), rng.uniform(1.5, 1.8)
        lengths = rng.uniform(4.2, 5.2), rng.uniform(3.4, 4.5)
        cards, ends = [], []
        for foot, width, length, turn, shade in zip(
            feet, widths, lengths, turns, ((0.64, 0.86), (0.62, 0.84))
        ):
            x, y, z = foot
            # The pale tip belongs to the ends of the forks only.
            cut = partial(window, rng, skip=3)
            cards += prism("s", foot, width, length, turn, cut, shade=shade)
            ends.append(rotate_point((x, y + length, z), foot, turn))
        forks = [
            (
                ends[stem],
                turns[stem][0] + steeper,
                turns[stem][1] + side * rng.uniform(*turn),
                rng.uniform(*length),
            )
            for stem, steeper, side, turn, length in STAGHORN_FORKS
        ]
        for (x, y, z), pitch, yaw, length in forks:
            # A fork starts a little inside its stem.
            width = rng.uniform(1.05, 1.28)
            foot = (x, y - 0.35, z)
            rotate = (pitch + rng.uniform(-5, 5), yaw, rng.uniform(-6, 6))
            cut = partial(window, rng, top=True)
            cards += prism("s", foot, width, length, rotate, cut, tip="t")
        out.model(f"coral-staghorn-{name}-{variant}", textures, cards)


FANS = {
    "violet": (palette("#543354 #7e4d7c #a670a4 #c896c6 #e2cae4"), 809),
    "gold": (palette("#764f1c #a8742a #d09b3c #e8bf5e #f6dfa0"), 839),
    "red": (palette("#6c2926 #9d3e34 #c25a4c #da7b68 #eda994"), 863),
}
FAN_RIBS = (-0.98, -0.49, 0.0, 0.49, 0.98)


def paint_fan(out: Output, name: str) -> None:
    """Paint a sea fan over two sheets, which keeps two pixels per unit on a wide card.

    Fine shoots leave five ribs at a slant and fill a round outline with lace.
    """
    colours, seed = FANS[name]
    rng = random.Random(seed)
    image = np.zeros((32, 64, 4), dtype=np.uint8)
    inside = np.zeros((32, 64), bool)
    foot_x, foot_y = 31.5, 30.5
    phase = rng.random() * math.tau
    for y, x in np.ndindex(32, 64):
        wave = math.sin(math.atan2(x - foot_x, foot_y - y) * 5 + phase)
        distance = math.hypot((x - foot_x) / 18.8, (y - 16) / 13)
        crown = distance <= 0.96 + 0.04 * wave and 2 <= y <= 26
        stalk = 22 < y < 31 and abs(x - foot_x) <= max(1.8, (30.5 - y) * 1.5)
        inside[y, x] = 10 <= x < 54 and (crown or stalk)

    def on_rib(angle: float, share: float) -> Point:
        """Find a place on a rib, from the foot to beyond the outline."""
        x = foot_x + math.sin(angle) * share * 19.5
        return x, foot_y - math.cos(angle) * share * 26.5

    def shoot(start: Point, angle: float, length: float, colour: RGB) -> Point:
        """Draw a bent shoot within the outline, and return the place where it may fork."""
        steps = max(2, math.ceil(length * 1.6))
        bend = rng.uniform(-0.22, 0.22)
        for step in range(steps + 1):
            share = step / steps
            heading = angle + math.sin(share * math.pi) * bend
            x = round(start[0] + math.sin(heading) * share * length)
            y = round(start[1] - math.cos(heading) * share * length)
            if 0 <= x < 64 and 0 <= y < 32 and inside[y, x]:
                image[y, x] = (*colour, 255)
        x = start[0] + math.sin(angle) * length * 0.55
        return x, start[1] - math.cos(angle) * length * 0.55

    for rib in FAN_RIBS:
        for place in (2, 4, 6, 8, 10, 12, 13):
            share = min(0.95, (place + rng.uniform(-0.35, 0.35)) / 13)
            colour = colours[3 if share > 0.65 else 2 if share > 0.32 else 1]
            for side in (-1.0, 1.0):
                if rng.random() > 0.90 - share * 0.14:
                    continue
                angle = rib + side * rng.uniform(0.58, 1.06)
                length = rng.uniform(5.0, 8.2) * (0.72 + share * 0.45)
                fork = shoot(on_rib(rib, share), angle, length, colour)
                if rng.random() < 0.64 - share * 0.24:
                    angle -= side * rng.uniform(0.52, 0.92)
                    shoot(fork, angle, rng.uniform(3.0, 5.2), colour)
    for y, x in zip(*np.nonzero(inside)):
        if y < 30 and not all(inside[y + dy, x + dx] for dx, dy in NEIGHBOURS):
            image[y, x] = (*colours[4 if y < 12 else 3], 255)
    for rib in FAN_RIBS:
        before = (foot_x, foot_y)
        for step in range(1, 14):
            share = step / 13
            place = on_rib(rib, share)
            x, y = round(place[0]), round(place[1])
            if 0 <= x < 64 and 0 <= y < 32 and inside[y, x]:
                colour = colours[0 if share < 0.14 else 4 if share < 0.78 else 3]
                radius = 0.72 if share < 0.55 else 0.0
                draw_line(image, before, place, colour, radius)
            before = place
    draw_line(image, (foot_x, 31), (foot_x, 26.5), colours[0], 1.25)
    clear_border(image)
    for part, sheet in zip("lr", np.hsplit(image, 2)):
        save_tex(out, sheet.copy(), f"coral_fan_{name}_{part}")


def build_fan(out: Output, name: str) -> None:
    """Build one large fan with one or two smaller ones across it."""
    paint_fan(out, name)
    seed = FANS[name][1]
    textures = {part: f"plant/coral_fan_{name}_{part}" for part in "lr"}
    for variant in range(1, 4):
        rng = random.Random(seed + variant * 61)
        height = rng.uniform(15.5, 19.0)
        yaw = rng.uniform(-18, 18)
        fans = [(height, 8.0, 8.0, yaw, rng.uniform(-5, 5))]
        smaller = ((0.72, 1),) if variant == 2 else ((0.72, 1), (0.56, -1))
        for scale, side in smaller:
            x, z = 8 + rng.uniform(-1, 1), 8 + rng.uniform(-1, 1)
            turn = yaw + side * rng.uniform(48, 72)
            pitch = rng.uniform(-7, 7)
            fans.append((height * scale, x, z, turn, pitch))
        cards = []
        for height, x, z, turn, pitch in fans:
            rotate = (pitch, turn, rng.uniform(-4, 4))
            for part, left in (("l", x - height), ("r", x)):
                low, high = (left, 0, z), (left + height, height, z)
                cards.append(
                    make_card(
                        part, low, high, SHEET, (x, 0, z), rotate, False, (0.72, 1)
                    )
                )
        out.model(f"coral-fan-{name}-{variant}", textures, cards)


WHIP = palette("#76261a #a23a22 #c65630 #e2804c #f2b686")


def paint_sea_whip(out: Output, name: str, seed: int, *, forked: bool) -> None:
    """Paint one winding stalk that glows towards its end, on request with a side branch."""
    rng = random.Random(seed)
    image = blank_canvas()
    before = (15.5, 31.0)
    sway = rng.uniform(-3.6, 3.6)
    for step in range(1, 18):
        share = step / 17
        x = 15.5 + math.sin(share * math.pi * 0.9) * sway
        place = (x + math.sin(share * 7 + seed) * 0.7, 31 - share * 29)
        radius = 0.45 if share < 0.35 else 0.0
        draw_line(image, before, place, tone(WHIP, share * 0.96), radius)
        if forked and step == 6:
            side = -1.0 if sway >= 0 else 1.0
            start = place
            for part in range(1, 8):
                share = part / 7
                end = (place[0] + side * (2.5 + share * 4), place[1] - share * 13)
                draw_line(image, start, end, tone(WHIP, 0.45 + share * 0.52))
                start = end
        before = place
    save_cutout(out, image, f"sea_whip_{name}", rooted=True)


def build_sea_whips(out: Output) -> None:
    """Build bundles of five or six long stalks, each crossed from two sheets."""
    paint_sea_whip(out, "a", 1021, forked=True)
    paint_sea_whip(out, "b", 1049, forked=False)
    textures = {"a": "plant/sea_whip_a", "b": "plant/sea_whip_b"}
    for variant, count in enumerate((6, 5, 6), 1):
        rng = random.Random(1060 + variant * 31)
        cards = []
        for stalk in range(count):
            degrees = stalk * (360 / count) + rng.uniform(-16, 16)
            x, z, _ = ring_place(rng, degrees, 8, (0.4, 2))
            height = rng.uniform(20, 29)
            yaw = rng.uniform(0, 180)
            pitch, roll = rng.uniform(-6, 6), rng.uniform(-7, 7)
            texture = "a" if stalk < 2 else "b"
            for turn in (yaw, yaw + 90):
                cards.append(
                    upright(
                        texture,
                        x,
                        z,
                        height * 0.5,
                        height,
                        (8, 0, 24, 32),
                        (pitch, turn, roll),
                        shade=(0.70, 1),
                    )
                )
        out.model(f"sea-whip-{variant}", textures, cards)


# ---------------------------------------------------------------------------
# Sponges
# ---------------------------------------------------------------------------

# Skin, the dark inside and a seed
TUBES = {
    "yellow": (
        palette("#7c5c1c #a47c26 #c69c34 #deb84e #f2d87e"),
        palette("#2a1c0c #4e3612 #76561a"),
        1103,
    ),
    "purple": (
        palette("#4e2642 #70385e #904e7a #ac6a94 #c690b2"),
        palette("#1c0c18 #361a30 #542c48"),
        1151,
    ),
}


def paint_mouth(
    out: Output, name: str, rim: Palette, inside: Palette, seed: int, radius: float
) -> None:
    """Paint the upper end of a sponge: a pale rim around a dark hole."""
    noise = value_noise(random.Random(seed), 16)
    image = blank_canvas(channels=3)
    for y, x in np.ndindex(32, 32):
        distance = math.hypot((x - 15.5) / 14.8, (y - 15.5) / 14.8)
        distance += (noise[y, x] - 0.5) * 0.10
        if distance < radius:
            image[y, x] = tone(inside, distance / radius * 0.85)
        else:
            share = (distance - radius) / (1.05 - radius)
            light = 1 - abs(share - 0.35) * 1.1 + (noise[y, x] - 0.5) * 0.28
            image[y, x] = tone(rim, light)
    save_skin(out, image, name)


def paint_knobbly_skin(out: Output, name: str, colours: Palette, seed: int) -> None:
    """Paint the skin of a sponge with soft knobs, dark pores and a pale upper edge."""
    rng = random.Random(seed)
    holes, _ = cell_noise(rng, 5, 0.90)
    noise = value_noise(rng, 16)
    image = blank_canvas(channels=3)
    for y, x in np.ndindex(32, 32):
        knob = 1 - holes[y, x]
        grain = noise[y, x]
        if y == 0 or (y == 1 and grain > 0.42):
            image[y, x] = blend_rgb(colours[-1], colours[-2], 0.28 if y == 1 else 0.08)
            continue
        light = 0.18 + knob * 0.56 + (grain - 0.5) * 0.22
        pore = knob < 0.22 and grain < 0.45
        image[y, x] = tone(colours, light * (0.58 if pore else 1.0))
    save_skin(out, image, name)


def build_tube_sponge(out: Output, name: str) -> None:
    """Build three or four tubes of different heights that lean away from each other."""
    skin, inside, seed = TUBES[name]
    sheet = f"sponge_tube_{name}"
    paint_knobbly_skin(out, sheet, skin, seed)
    paint_mouth(out, f"{sheet}_top", skin[-3:], inside, seed + 13, 0.60)
    textures = {"s": f"plant/{sheet}", "c": f"plant/{sheet}_top"}
    for variant, count in enumerate((4, 4, 3), 1):
        rng = random.Random(seed + variant * 47)
        cards = []
        heights = sorted((rng.uniform(8, 19.5) for _ in range(count)), reverse=True)
        for tube, height in enumerate(heights):
            degrees = tube * (360 / count) + rng.uniform(-18, 18)
            radius = 0.8 if tube == 0 else rng.uniform(1.8, 3)
            width = rng.uniform(3.6, 5)
            pitch = rng.uniform(4, 14) * (1 if tube % 2 else -1)
            rotate = (pitch, degrees, rng.uniform(-8, 8))
            x, z = around(math.radians(degrees), radius)
            cards += limb(
                "s",
                (x, -0.3, z),
                width,
                height,
                rotate,
                partial(window, rng, top=True),
                lid=("c", SHEET),
                shade=(0.66, 0.96),
            )
        out.model(f"sponge-tube-{name}-{variant}", textures, cards)


BARREL = palette("#4e241c #723426 #924630 #b05c3e #ca7a54")
BARREL_INSIDE = palette("#1c0c0a #361814 #52261c")
# Width, lower and upper end of three tiers
BARREL_TIERS = (
    ((11.6, 0, 4.6), (15.0, 4.6, 13.4), (12.8, 13.4, 17.6)),
    ((10.6, 0, 3.8), (13.6, 3.8, 10.6), (11.8, 10.6, 14.0)),
    ((12.2, 0, 5.2), (15.8, 5.2, 15.6), (13.4, 15.6, 20.6)),
)


def paint_barrel(out: Output) -> None:
    """Paint the skin of a barrel sponge with upright ridges and a pale upper edge."""
    rng = random.Random(1201)
    holes, _ = cell_noise(rng, 5, 0.90)
    noise = value_noise(rng, 16)
    image = blank_canvas(channels=3)
    for y, x in np.ndindex(32, 32):
        ridge = math.sin(x * math.tau / 8 + noise[y, x] * 0.9) * 0.5 + 0.5
        light = 0.22 + ridge * 0.42 + (1 - holes[y, x]) * 0.2
        light += (noise[y, x] - 0.5) * 0.16
        image[y, x] = tone(BARREL, light + 0.22 if y < 2 else light)
    save_skin(out, image, "sponge_barrel")
    paint_mouth(out, "sponge_barrel_top", BARREL[-3:], BARREL_INSIDE, 1217, 0.60)


def build_barrels(out: Output) -> None:
    """Build barrels of three tiers, whose wide middle is closed above and below."""
    paint_barrel(out)
    textures = {"s": "plant/sponge_barrel", "c": "plant/sponge_barrel_top"}
    for variant, tiers in enumerate(BARREL_TIERS, 1):
        rng = random.Random(1230 + variant * 37)
        cards = []
        rotate = (0, rng.uniform(-8, 8), 0)
        for tier, (width, foot, top) in enumerate(tiers):
            depth = width * rng.uniform(0.96, 1.04)
            low = (8 - width / 2, foot, 8 - depth / 2)
            high = (8 + width / 2, top, 8 + depth / 2)
            cards += box(
                "s",
                low,
                high,
                partial(window, rng, top=tier == 2),
                lid=("c", SHEET) if tier == 2 else None,
                floor=tier == 1,
                rotate=rotate,
                shade=(0.62 + tier * 0.05, 0.82 + tier * 0.05),
            )
            if tier == 0:
                # The next tier hides this lid and would flicker with it.
                cards.pop()
        out.model(f"sponge-barrel-{variant}", textures, cards)


# ---------------------------------------------------------------------------
# Massive and leafy corals
# ---------------------------------------------------------------------------

TABLE_TRUNK = palette("#4e3c2c #68523a #806648 #967a58")
# The last colour is the pale edge that still grows.
TABLE_PLATES = {
    "a": (palette("#604830 #7e603e #98764c #b28e5c #caa872 #e2d4ae"), 511),
    "b": (palette("#684430 #885a3e #a4704c #be885e #d6a274 #e4d2aa"), 523),
}
TABLE_THICKNESS = 1.3
# Foot of the stem, height of the first plate, and for each plate its sheet, size, distance
# from the stem and turn
TABLES = (
    ((6.8, 7.2), 9.0, (("a", 31, 0.8, 0.5, 15), ("b", 19.5, -2.8, -2.2, 118))),
    ((9.4, 8.4), 11.0, (("b", 36, -0.8, -0.2, 74),)),
    ((7.2, 9.2), 7.8, (("a", 28, 1.4, -1.2, 210), ("b", 21.5, -3.0, 2.4, 32))),
)


def paint_table_stem(out: Output) -> None:
    """Paint the porous stem of a table and the edge of its plates."""
    rng = random.Random(501)
    pores, grain = value_noise(rng, 16), fractal_noise(rng, (4, 0.4), (8, 0.6))
    *body, pale = TABLE_PLATES["a"][0]
    stem, edge = blank_canvas(channels=3), blank_canvas(channels=3)
    for y, x in np.ndindex(32, 32):
        light = 0.20 + 0.55 * grain[y, x] + 0.25 * (1 - y / 32)
        index = tone_index(light, len(TABLE_TRUNK))
        if pores[y, x] < 0.16:
            index = max(0, index - 2)
        elif pores[y, x] > 0.86:
            index = min(len(TABLE_TRUNK) - 1, index + 1)
        stem[y, x] = TABLE_TRUNK[index]
        rib = math.sin(x * 0.9 + pores[y, x] * 1.4) > 0
        edge[y, x] = body[2 if rib else 1] if y else blend_rgb(body[-1], pale, 0.5)
    save_skin(out, stem, "coral_table_stem")
    save_skin(out, edge, "coral_table_edge")


def paint_plate(out: Output, name: str) -> list[Point]:
    """Paint a plate from above and from below, with rings of growth and a wavy outline.

    Return a polygon that stays inside the outline, in pixels from the middle of the sheet.
    """
    colours, seed = TABLE_PLATES[name]
    *body, pale = colours
    rng = random.Random(seed)
    waves = [(3, 0.08), (5, 0.06), (9, 0.04)]
    phases = [rng.random() * math.tau for _ in waves]
    middle_x, middle_y = rng.uniform(-1, 1), rng.uniform(-1, 1)
    grain = fractal_noise(rng, (8, 0.4), (16, 0.6))

    def outline(angle: float) -> float:
        """Measure the plate from its middle in one direction."""
        return 0.88 + sum(
            depth * math.sin(angle * count + phase)
            for (count, depth), phase in zip(waves, phases)
        )

    top, bottom = blank_canvas(), blank_canvas()
    for y, x in np.ndindex(32, 32):
        dx, dy = (x - 15.5 - middle_x) / 14.5, (y - 15.5 - middle_y) / 14.5
        angle = math.atan2(dy, dx)
        share = math.hypot(dx, dy) / outline(angle)
        if share > 1:
            continue
        ring = math.sin(share * 19 + grain[y, x] * 1.4) * 0.5 + 0.5
        ray = math.sin(angle * 22 + grain[y, x] * 0.9) * 0.5 + 0.5
        if share > 0.89:
            above = pale if share > 0.93 or grain[y, x] > 0.38 else body[-1]
            below = scale_rgb(body[2], 0.66)
        else:
            light = 0.14 + share * 0.44 + ring * 0.24 + grain[y, x] * 0.18
            above = tone(tuple(body), light)
            light = 0.12 + share * 0.40 + ray * 0.18 + ring * 0.15
            below = scale_rgb(tone(tuple(body[:-1]), light), 0.60)
        top[y, x], bottom[y, x] = (*above, 255), (*below, 255)
    save_cutout(out, top, f"coral_table_top_{name}")
    save_cutout(out, bottom, f"coral_table_bottom_{name}")
    corners = []
    for corner in range(8):
        angle = math.tau * corner / 8
        # A corner must not reach out of a bay beside it.
        bays = (outline(angle + turn) for turn in (-0.35, -0.2, 0, 0.2, 0.35))
        radius = 14.5 * min(bays) - 0.8
        corners.append(
            (middle_x + math.cos(angle) * radius, middle_y + math.sin(angle) * radius)
        )
    return corners


def plate(
    name: str, outline: list[Point], middle: Vec3, size: float, yaw: float
) -> list[Card]:
    """Close a plate all around between its lower and its upper side."""
    x, y, z = middle
    turn = (0, yaw, 0)
    corners = []
    for across, down in outline:
        corner = (x + across * size / 32, y, z + down * size / 32)
        corner_x, _, corner_z = rotate_point(corner, middle, turn)
        corners.append((corner_x, corner_z))
    top = y + TABLE_THICKNESS
    return [
        flat_card(f"b{name}", x, y, z, size, SHEET, turn, shade=(0.58, 0.64)),
        flat_card(f"t{name}", x, top, z, size, SHEET, turn, shade=(0.98, 1.0)),
        *walls("e", corners, y, TABLE_THICKNESS, 3, (0.68, 0.9)),
    ]


def build_tables(out: Output) -> None:
    """Build thick plates on a short stem. A second plate stands in the first one."""
    paint_table_stem(out)
    outlines = {name: paint_plate(out, name) for name in TABLE_PLATES}
    textures = {
        "s": "plant/coral_table_stem",
        "e": "plant/coral_table_edge",
        "ta": "plant/coral_table_top_a",
        "ba": "plant/coral_table_bottom_a",
        "tb": "plant/coral_table_top_b",
        "bb": "plant/coral_table_bottom_b",
    }
    for variant, ((x, z), y, plates) in enumerate(TABLES, 1):
        rng = random.Random(540 + variant * 31)
        width = rng.uniform(3.4, 4.2)
        lean = (rng.uniform(-3, 3), rng.uniform(0, 90), rng.uniform(-3, 3))
        cut = partial(window, rng)
        cards = limb("s", (x, -0.4, z), width, y + 1, lean, cut, shade=(0.56, 0.78))
        for name, size, dx, dz, yaw in plates:
            middle = (x + dx, y, z + dz)
            cards += plate(name, outlines[name], middle, size, yaw)
            y += TABLE_THICKNESS - 0.1
        out.model(f"coral-table-{variant}", textures, cards)


BRAINS = {
    "olive": (palette("#58623d #838a54 #a4a86b"), 701),
    "rust": (palette("#5d3828 #99583c #be7e52"), 733),
}
# Width and height of the lower tier, then of the dome
BRAIN_TIERS = ((10.6, 4.8, 8.2, 8.4), (11.2, 3.8, 8.4, 7.2), (10.4, 5.4, 8.0, 9.8))


def paint_brain(out: Output, name: str) -> None:
    """Paint a maze of even grooves and ridges.

    A second sheet is cut to the outline of two squares that are turned against each other,
    as the lid of the lower tier.
    """
    colours, seed = BRAINS[name]
    rng = random.Random(seed)
    noise = np.array([[rng.gauss(0, 1) for _ in range(32)] for _ in range(32)])
    # Only waves of nearly the same length are left, so all grooves have the same width.
    waves = np.fft.fftfreq(32, 1 / 32)
    distance = np.hypot(waves[None, :], waves[:, None])
    band = np.exp(-0.5 * ((distance - 8.6) / 1.15) ** 2)
    maze = np.fft.ifft2(np.fft.fft2(noise) * band).real
    maze = (maze - maze.mean()) / maze.std()
    skin, top = blank_canvas(channels=3), blank_canvas()
    for y, x in np.ndindex(32, 32):
        height = maze[y, x]
        colour = colours[0 if height < -0.58 else 1 if height < 0.28 else 2]
        skin[y, x] = colour
        dx, dy = abs(x - 15.5), abs(y - 15.5)
        if max(dx, dy) <= 10.6 or dx + dy <= 14.85:
            top[y, x] = (*colour, 255)
    save_skin(out, skin, f"coral_brain_{name}")
    save_cutout(out, top, f"coral_brain_{name}_lid")


def build_brain(out: Output, name: str) -> None:
    """Build a dome of three boxes, the lower two turned against each other."""
    paint_brain(out, name)
    seed = BRAINS[name][1]
    sheet = f"plant/coral_brain_{name}"
    for variant, (width, height, dome, top) in enumerate(BRAIN_TIERS, 1):
        cut = partial(window, random.Random(seed + variant * 37))
        lower = partial(limb, "s", (8, 0, 8), width, height, cut=cut)
        cards = lower(rotate=(0, 0, 0), shade=(0.64, 0.84))
        cards += lower(rotate=(0, 45, 0), shade=(0.64, 0.84))
        # Half of the lower width spans 10.25 pixels of the lid.
        size = width * 1.561
        cards.append(
            flat_card("l", 8, height, 8, size, SHEET, (0, 0, 0), shade=(0.95, 0.99))
        )
        cards += limb(
            "s",
            (8, height, 8),
            dome,
            top - height,
            (0, 22.5, 0),
            cut,
            lid=("s", cut(dome, dome)),
            shade=(0.72, 0.92),
        )
        textures = {"s": sheet, "l": f"{sheet}_lid"}
        out.model(f"coral-brain-{name}-{variant}", textures, cards)


LETTUCE = palette("#60301c #8a4826 #ae6234 #ce864c #deb282")


def paint_lettuce(out: Output, name: str, seed: int) -> None:
    """Paint one upright leaf with folds and a pale ruffled edge."""
    rng = random.Random(seed)
    image = blank_canvas()
    phase, ruffle = rng.random() * math.tau, rng.random() * math.tau
    # Two empty pixels on all sides make every neighbour of a leaf exist.
    leaf = np.zeros((36, 36), dtype=bool)
    for y in range(2, 32):
        height = (31 - y) / 29
        width = 12.6 * math.sin(min(1.0, height * 0.96 + 0.14) * math.pi * 0.84)
        for x in range(1, 31):
            dx = x - 15.5
            angle = math.atan2(dx, max(1.0, 29.0 - y))
            lobes = 1.35 * math.sin(angle * 7 + ruffle)
            lobes += 0.75 * math.sin(angle * 13 + phase)
            top = 0.9 + 0.08 * math.sin(dx * 0.78 + phase)
            top += 0.04 * math.sin(dx * 1.45 - ruffle)
            broad = abs(dx) <= width + lobes * (0.35 + height * 0.65)
            leaf[y + 2, x + 2] = broad and height <= top
    for y, x in zip(*np.nonzero(leaf[2:34, 2:34])):
        height = (31 - y) / 29
        at_edge, near_edge = (
            not all(leaf[y + 2 + dy * far, x + 2 + dx * far] for dx, dy in NEIGHBOURS)
            for far in (1, 2)
        )
        fold = math.sin((x - 15.5) * 0.88 + height * 3 + phase) * 0.5 + 0.5
        if at_edge and height > 0.28:
            colour = LETTUCE[-1 if fold > 0.28 or (x + y) % 2 == 0 else -2]
        elif (at_edge or near_edge) and height > 0.36 and fold > 0.58:
            colour = LETTUCE[-2]
        else:
            colour = tone(LETTUCE[:-1], 0.08 + height * 0.5 + fold * 0.32)
        image[y, x] = (*colour, 255)
    save_cutout(out, image, f"coral_lettuce_{name}", rooted=True)


def build_lettuces(out: Output) -> None:
    """Build two rings of leaves around each other. The outer ones lean outwards more."""
    paint_lettuce(out, "a", 901)
    paint_lettuce(out, "b", 919)
    textures = {"a": "plant/coral_lettuce_a", "b": "plant/coral_lettuce_b"}
    for variant, inner in enumerate((5, 4, 5), 1):
        rng = random.Random(930 + variant * 29)
        cards = []
        # Leaves, first angle, distance from the middle, lean, size, light at the foot
        rings = (
            (6, 0, (1.8, 2.8), (22, 36), (8.2, 10.6), 0.66),
            (inner, 28, (0.6, 1.4), (8, 19), (9.5, 12.6), 0.74),
        )
        for count, first, radii, lean, sizes, light in rings:
            for leaf in range(count):
                degrees = leaf * (360 / count) + first + rng.uniform(-10, 10)
                x, z, angle = ring_place(rng, degrees, 6, radii)
                size = rng.uniform(*sizes)
                pitch, roll = rng.uniform(*lean), rng.uniform(-11, 11)
                rotate = (pitch, math.degrees(angle) + 90, roll)
                texture = "ab"[leaf % 2]
                shade = (light, 1.0)
                cards.append(
                    upright(texture, x, z, size, size, SHEET, rotate, shade=shade)
                )
        out.model(f"coral-lettuce-{variant}", textures, cards)


LEATHER = palette("#846c4a #a88e62 #c6ae7e #decc9e #f2e6c2")
LEATHER_STALK = palette("#9a8668 #b8a684 #d2c2a0 #e6d8bc")
LEATHER_THICKNESS = 2.0


def paint_leather_sides(out: Output) -> None:
    """Paint one side of the smooth stalk, wider at its foot, and the folded edge of the cap."""
    stalk = blank_canvas()
    noise = value_noise(random.Random(961), 16)
    edge = blank_canvas(channels=3)
    for y, x in np.ndindex(32, 32):
        dx = x - 15.5
        height = 1.0 - y / 31.0
        side = abs(dx) / (15.8 - height * 2.6)
        if side <= 1:
            fold = math.sin(dx * 0.52 + noise[y, x] * 0.9) * 0.07
            light = 0.68 - 0.20 * height**3 + fold + (noise[y, x] - 0.5) * 0.12
            light *= 1.0 - side**2 * 0.22
            stalk[y, x] = (*tone(LEATHER_STALK, light), 255)
        # Five rows of the edge are in use, the middle one bulges.
        bulge = math.sin(min(y, 4) / 4 * math.pi)
        fold = math.sin(x * 1.3 + noise[y, x] * 0.8) * 0.5 + 0.5
        light = 0.64 - 0.105 * min(y, 4) + bulge * 0.20 + fold * 0.16
        edge[y, x] = scale_rgb(tone(LEATHER, light), 0.78 + bulge * 0.22)
    save_tex(out, stalk, "coral_leather_stalk")
    save_skin(out, edge, "coral_leather_edge")


def paint_leather_cap(
    out: Output, variant: int, corners: list[Point], radius: float
) -> None:
    """Paint a cap with soft folds, with pale polyps above and shade below."""
    noise = value_noise(random.Random(977), 16)
    top, bottom = blank_canvas(channels=3), blank_canvas(channels=3)
    for y, x in np.ndindex(32, 32):
        dx, dz = (x - 15.5) / LID_PIXELS, (y - 15.5) / LID_PIXELS
        share = math.hypot(dx, dz) / radius
        fold = math.sin(math.atan2(dz, dx) * 5 + variant) * 0.5 + 0.5
        polyp = noise[y, x] > 0.70 and (x + y) % 2 == 0 and share < 0.88
        light = 0.30 + (1 - share) * 0.28 + fold * 0.24
        top[y, x] = LEATHER[-1] if polyp else tone(LEATHER[:-1], light)
        bottom[y, x] = scale_rgb(
            tone(LEATHER[:-1], 0.2 + share * 0.3 + fold * 0.2), 0.7
        )
    save_lid(out, top, f"coral_leather_top_{variant}", corners)
    save_lid(out, bottom, f"coral_leather_bottom_{variant}", corners)


def build_leathers(out: Output) -> None:
    """Build fleshy mushrooms: a stalk of four leaning sides and a thick folded cap."""
    paint_leather_sides(out)
    # Half of the width at the foot, and how much less of it is left below the cap
    half = 2.15
    lean_in = 0.55
    foot = -0.3
    for variant in range(1, 4):
        rng = random.Random(990 + variant * 43)
        radius = rng.uniform(4.3, 4.7)
        height = rng.uniform(5.6, 7.2)
        lean = math.degrees(math.atan2(lean_in, height))
        length = math.hypot(lean_in, height)
        yaw = rng.uniform(0, 90)
        cards = []
        for side, turn in enumerate((yaw, yaw + 90, yaw - 180, yaw - 90)):
            x, z = around(math.radians(90 - turn), half)
            rotate = (-lean, turn, 0)
            light = 0.88 + 0.12 * (side % 2)
            shade = (0.72 * light, 0.94 * light)
            cards.append(
                upright("s", x, z, 2 * half, length, SHEET, rotate, shade=shade, y=foot)
            )
        corners = []
        for corner in range(10):
            angle = math.radians(corner * 36 + yaw)
            reach = radius * (1.0 + 0.12 * math.sin(angle * 4 + variant * 2))
            corners.append(around(angle, reach))
        paint_leather_cap(out, variant, corners, radius)
        y = height - 0.55
        cards.append(lid("b", y, (0.66, 0.72)))
        cards.append(lid("t", y + LEATHER_THICKNESS, (0.96, 1.0)))
        cards += walls("e", corners, y, LEATHER_THICKNESS, 5, (0.78, 0.98))
        textures = {
            "s": "plant/coral_leather_stalk",
            "e": "plant/coral_leather_edge",
            "t": f"plant/coral_leather_top_{variant}",
            "b": f"plant/coral_leather_bottom_{variant}",
        }
        out.model(f"coral-leather-{variant}", textures, cards)


# ---------------------------------------------------------------------------
# Anemones
# ---------------------------------------------------------------------------

ANEMONE_FOOT = palette("#3c3626 #524a34 #685e42 #7c7252")
ANEMONE_MOUTH = palette("#2b261a #3e3726 #524933")
ANEMONE_ARM = palette("#3e522c #5c783a #7c9a4a #9eb860")
ANEMONE_TIP = palette("#de6e8e #f69ebc")


def paint_anemone(out: Output) -> None:
    """Paint the ribbed column with its mouth, and two sheets with a fan of tentacles."""
    noise = value_noise(random.Random(1301), 16)
    image = blank_canvas(channels=3)
    for y, x in np.ndindex(32, 32):
        rib = (math.sin(x * 0.9 + noise[y, x] * 0.6) * 0.5 + 0.5) * 0.28
        light = 0.18 + (1 - y / 31) * 0.42 + rib + (noise[y, x] - 0.5) * 0.12
        image[y, x] = tone(ANEMONE_FOOT, light)
    save_skin(out, image, "anemone_foot")
    paint_mouth(out, "anemone_mouth", ANEMONE_FOOT[-3:], ANEMONE_MOUTH, 1313, 0.45)
    for name, seed in (("a", 1327), ("b", 1349)):
        rng = random.Random(seed)
        arms = blank_canvas()
        for arm in range(5):
            x = 6.5 + arm * 4.5 + rng.uniform(-0.6, 0.6)
            spread = (arm - 2) * 5.2 + rng.uniform(-0.8, 0.8)
            reach = rng.uniform(19.5, 27.5)
            before = (x, 31.0)
            for step in range(1, 14):
                share = step / 13
                height = reach * math.sin(share * math.pi * 0.54)
                place = (x + spread * share**1.15, 31 - height)
                if share > 0.75:
                    colour, radius = ANEMONE_TIP[1 if share > 0.87 else 0], 1.4
                else:
                    colour, radius = tone(ANEMONE_ARM, share * 0.95), 1.3
                draw_line(arms, before, place, colour, radius)
                before = place
        save_cutout(out, arms, f"anemone_arms_{name}", rooted=True)


def build_anemones(out: Output) -> None:
    """Build a low column with arms in its middle and more that hang over its rim."""
    paint_anemone(out)
    textures = {
        "f": "plant/anemone_foot",
        "m": "plant/anemone_mouth",
        "a": "plant/anemone_arms_a",
        "b": "plant/anemone_arms_b",
    }
    # Sheets of arms, first angle, distance from the middle, depth of the root, lean, size,
    # light at the root
    rings = (
        (7, 0, 0.47, 0.35, (72, 86), (9.0, 10.8), 0.76),
        (4, 25, 0.18, 0.20, (22, 38), (7.6, 9.2), 0.82),
    )
    for variant in range(1, 4):
        rng = random.Random(1360 + variant * 31)
        top = rng.uniform(1.55, 1.95)
        width = rng.uniform(4.2, 4.6)
        low = (8 - width / 2, -0.2, 8 - width / 2)
        high = (8 + width / 2, top, 8 + width / 2)
        cut = partial(window, rng)
        mouth = ("m", SHEET)
        cards = box("f", low, high, cut, lid=mouth, shade=(0.58, 0.82))
        for count, first, distance, root, lean, sizes, light in rings:
            for arm in range(count):
                degrees = arm * (360 / count) + first + rng.uniform(-7, 7)
                x, z = around(math.radians(degrees), width * distance)
                y = top - root
                size = rng.uniform(*sizes)
                rotate = (rng.uniform(*lean), degrees + 90, rng.uniform(-7, 7))
                texture = "ab"[arm % 2]
                shade = (light, 1)
                cards.append(
                    upright(texture, x, z, size, size, SHEET, rotate, shade=shade, y=y)
                )
        out.model(f"anemone-{variant}", textures, cards)


# ---------------------------------------------------------------------------
# Shells and starfish
# ---------------------------------------------------------------------------


class Shell(NamedTuple):
    """The shape and the drawing of one shell."""

    colours: Palette
    # Half of the size on the ground
    width: float
    length: float
    ribs: int
    # Size, foot and height of each tier
    tiers: tuple[tuple[float, float, float], ...]
    # Where the round edge ends, in degrees below the widest place
    sweep: int
    # Corners of the hinge from the edge on, as shares of the width and the length
    hinge: tuple[Point, ...]


scallop = partial(
    Shell,
    tiers=((1.0, 0.0, 0.8), (0.62, 0.7, 0.7)),
    sweep=5,
    hinge=((0.30, 0.62), (0.56, 0.68), (0.50, 1.0)),
)
cockle = partial(
    Shell,
    tiers=((1.0, 0.0, 1.4), (0.78, 1.3, 0.8), (0.46, 2.0, 0.7)),
    sweep=25,
    hinge=((0.36, 0.92),),
)
SHELLS = {
    "scallop_1": scallop(
        palette("#985244 #c07660 #de9e84 #f2ceba #faece0"), 3.2, 3.0, 9
    ),
    "scallop_2": scallop(
        palette("#925e48 #ba8468 #daae92 #eed4be #f8eee2"), 3.4, 2.9, 11
    ),
    "cockle_1": cockle(palette("#5a3b29 #8c6344 #bf9c78 #e4d4ba #f6eedf"), 2.7, 2.5, 9),
    "cockle_2": cockle(
        palette("#68382b #9a6046 #c89a78 #e8d6ba #f8f0e2"), 2.9, 2.6, 11
    ),
}


def shell_corners(shell: Shell, tier: int) -> list[Point]:
    """Lay the outline of one tier: a round edge that narrows to a straight hinge."""
    # The eye follows the edge on the ground, so the upper ones need fewer corners.
    steps, hinge = (4, ((0.36, 0.92),)) if tier else (8, shell.hinge)
    corners = []
    for step in range(steps + 1):
        angle = math.radians(step * (180 + 2 * shell.sweep) / steps - shell.sweep)
        corners.append((math.cos(angle), -math.sin(angle)))
    corners += [(-x, z) for x, z in hinge]
    corners += reversed(hinge)
    size = shell.tiers[tier][0]
    # Smaller tiers move towards the hinge, where a shell is thickest.
    middle = 8 + (1 - size) * 0.9
    return [
        (8 + x * shell.width * size, middle + z * shell.length * size)
        for x, z in corners
    ]


def paint_shell(out: Output, name: str) -> None:
    """Paint ribs that spread from the hinge, crossed by bands of growth."""
    shell = SHELLS[name]
    top, side = blank_canvas(channels=3), blank_canvas(channels=3)
    for y, x in np.ndindex(32, 32):
        dx, dz = (x - 15.5) / LID_PIXELS, shell.length - (y - 15.5) / LID_PIXELS
        distance = math.hypot(dx, dz) / (2 * shell.length)
        rib = math.cos(math.atan2(dx, max(dz, 0.2)) * shell.ribs * 2) > 0
        band = math.sin(distance * 17) * 0.10
        light = 0.24 + distance * 0.42 + band + (0.20 if rib else -0.04)
        top[y, x] = tone(shell.colours, light)
        side[y, x] = tone(shell.colours, (0.66 if x % 2 else 0.36) - (y > 0) * 0.10)
    for tier in range(len(shell.tiers)):
        save_lid(out, top, f"shell_{name}_{tier}", shell_corners(shell, tier))
    save_skin(out, side, f"shell_{name}_side")


def build_shell(out: Output, name: str) -> None:
    """Build a closed shell of two or three tiers that lies on its flat side."""
    paint_shell(out, name)
    shell = SHELLS[name]
    sheet = f"plant/shell_{name}"
    cards = []
    textures = {"s": f"{sheet}_side"}
    for tier, (_, foot, height) in enumerate(shell.tiers):
        rows = round(height * LID_PIXELS)
        light = 0.04 * tier
        corners = shell_corners(shell, tier)
        shade = (0.74 + light, 0.92 + light)
        cards += walls("s", corners, foot, height, rows, shade)
        cards.append(lid(str(tier), foot + height, (0.95, 1.0)))
        textures[str(tier)] = f"{sheet}_{tier}"
    kind, variant = name.split("_")
    out.model(f"seashell-{kind}-{variant}", textures, cards)


CONCH = palette("#72543a #997654 #be9a70 #dabf96 #ecd9b8")
CONCH_LIP = palette("#b86270 #dc8892 #f0b2b2 #fad8d2")
# The largest whorl, three smaller ones up to the tip, and the canal at the other end:
# middle, width, depth, height, turn, light at the foot, and which side lies inside the
# next part
CONCH_PARTS = (
    (8.0, 9.2, 4.2, 4.0, 3.5, 0, 0.70, None),
    (7.8, 6.4, 3.2, 2.6, 2.7, 14, 0.75, 0),
    (7.3, 4.6, 2.2, 2.0, 1.9, 30, 0.80, 0),
    (6.5, 3.3, 1.2, 1.5, 1.1, 46, 0.85, 0),
    (8.0, 11.7, 2.2, 2.0, 1.8, -8, 0.70, 1),
)


def paint_conch(out: Output) -> None:
    """Paint the spiral bands of the shell and its rosy lip."""
    noise = value_noise(random.Random(1451), 16)
    image, lip = blank_canvas(channels=3), blank_canvas()
    for y, x in np.ndindex(32, 32):
        band = (math.sin((y + x * 0.45) * 0.62) * 0.5 + 0.5) * 0.48
        rib = (math.sin(x * math.tau / 5 + noise[y, x] * 0.5) * 0.5 + 0.5) * 0.22
        image[y, x] = tone(CONCH, 0.16 + band + rib + (noise[y, x] - 0.5) * 0.16)
        distance = math.hypot((x - 15.5) / 5.7, (y - 15) / 3.2)
        if distance <= 1.04:
            light = 0.06 + (1 - min(1.0, distance)) * 0.92
            lip[y, x] = (*tone(CONCH_LIP, light), 255)
    save_skin(out, image, "shell_conch")
    save_tex(out, lip, "shell_conch_lip")


def build_conches(out: Output) -> None:
    """Build whorls that overlap each other, with a canal and a flared lip."""
    paint_conch(out)
    textures = {"s": "plant/shell_conch", "l": "plant/shell_conch_lip"}
    for variant in (1, 2):
        rng = random.Random(1480 + variant * 23)
        cards = []
        for x, z, width, depth, height, turn, light, hidden in CONCH_PARTS:
            low = (x - width / 2, 0, z - depth / 2)
            high = (x + width / 2, height, z + depth / 2)
            faces = box(
                "s",
                low,
                high,
                partial(window, rng),
                rotate=(0, turn + variant * 4, 0),
                shade=(light, 0.96),
            )
            if hidden is not None:
                del faces[hidden]
            cards += faces
        low, high = (9.95, 0, 7.2), (9.95, 2.8, 12)
        middle, lean = (9.95, 0, 9.6), (0, 10, -24)
        lip = (10, 12, 22, 19)
        cards.append(make_card("l", low, high, lip, middle, lean, False, (0.9, 1)))
        out.model(f"seashell-conch-{variant}", textures, cards)


# Palette with the spines last, radius of the arms and of the bays between them, height
STARFISH = (
    (palette("#983e20 #c2582a #de7a3a #f09e56 #f8e8ce"), 4.6, 1.7, 0.8),
    (palette("#923426 #ba482e #d8683e #ec8e5c #f6e2c6"), 4.9, 1.6, 0.9),
)


def paint_starfish(
    out: Output, variant: int, star: list[Point], disc: list[Point]
) -> None:
    """Paint a star with a row of pale spines on each arm, its raised middle and its sides."""
    (*body, spine), arm, _, _ = STARFISH[variant - 1]
    rng = random.Random(1560 + variant * 29)
    top, side = blank_canvas(channels=3), blank_canvas(channels=3)
    first = math.atan2(star[0][1] - 8, star[0][0] - 8)
    for y, x in np.ndindex(32, 32):
        dx, dz = (x - 15.5) / LID_PIXELS, (y - 15.5) / LID_PIXELS
        distance = math.hypot(dx, dz)
        # Every place belongs to the nearest of the five arms.
        turn = (math.atan2(dz, dx) - first + math.pi / 5) % (math.tau / 5)
        beside = abs(math.sin(turn - math.pi / 5)) * distance
        row = distance > 1.9 and beside < 0.24 and round(distance * 1.5) % 2 == 0
        if row or (distance < 1.6 and rng.random() < 0.16):
            top[y, x] = spine
        else:
            top[y, x] = tone(tuple(body), 0.22 + (1 - distance / arm) * 0.68)
        side[y, x] = body[1 if y else 2]
    save_lid(out, top, f"starfish_{variant}", star)
    save_lid(out, top, f"starfish_{variant}_disc", disc)
    save_skin(out, side, f"starfish_{variant}_side")


def build_starfish(out: Output) -> None:
    """Build flat stars with ten walls and a raised disc in the middle."""
    for variant, (_, arm, bay, height) in enumerate(STARFISH, 1):
        first = random.Random(1590 + variant).uniform(0, math.tau)
        star = [
            around(first + corner * math.pi / 5, bay if corner % 2 else arm)
            for corner in range(10)
        ]
        disc = [around(first + corner * math.tau / 5, 1.5) for corner in range(5)]
        paint_starfish(out, variant, star, disc)
        cards = walls("s", star, 0, height, 2, (0.72, 0.92))
        cards.append(lid("t", height, (0.95, 1)))
        cards += walls("s", disc, height - 0.1, 0.6, 2, (0.8, 0.96))
        cards.append(lid("d", height + 0.5, (1, 1)))
        sheet = f"plant/starfish_{variant}"
        textures = {"t": sheet, "d": f"{sheet}_disc", "s": f"{sheet}_side"}
        out.model(f"starfish-{variant}", textures, cards)


def build(out: Output) -> None:
    """Paint every sheet and write every model of the reefs and beaches."""
    for name in REEF_ROCKS:
        paint_reef_rock(out, name)
    paint_coral_sand(out)
    build_pedestals(out)
    for name in STAGHORNS:
        build_staghorn(out, name)
    for name in FANS:
        build_fan(out, name)
    build_sea_whips(out)
    for name in TUBES:
        build_tube_sponge(out, name)
    build_barrels(out)
    build_tables(out)
    for name in BRAINS:
        build_brain(out, name)
    build_lettuces(out)
    build_leathers(out)
    build_anemones(out)
    for name in SHELLS:
        build_shell(out, name)
    build_conches(out)
    build_starfish(out)
