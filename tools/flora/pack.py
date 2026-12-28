"""Shared parts of the flora generators: 32x32 sheets, cards and the model files of the base pack."""

import json
import math

import numpy as np
from canvas import blank_canvas, paint_pixel
from common import PACK, Output

# The window of a card that shows its whole sheet
SHEET = (0, 0, 32, 32)


def rotation_matrix(rx: float, ry: float, rz: float) -> np.ndarray:
    """Compute the engine rotation matrix: roll Z, then pitch X, then yaw Y (degrees)."""
    ax, ay, az = (math.radians(v) for v in (rx, ry, rz))
    mx = np.array(
        [
            [1.0, 0.0, 0.0],
            [0.0, math.cos(ax), -math.sin(ax)],
            [0.0, math.sin(ax), math.cos(ax)],
        ]
    )
    my = np.array(
        [
            [math.cos(ay), 0.0, math.sin(ay)],
            [0.0, 1.0, 0.0],
            [-math.sin(ay), 0.0, math.cos(ay)],
        ]
    )
    mz = np.array(
        [
            [math.cos(az), -math.sin(az), 0.0],
            [math.sin(az), math.cos(az), 0.0],
            [0.0, 0.0, 1.0],
        ]
    )
    return my @ mx @ mz


def angles(matrix):
    """Find the pitch, yaw and roll in degrees that `rotation_matrix` turns into this matrix."""
    pitch = math.degrees(math.asin(max(-1.0, min(1.0, -matrix[1, 2]))))
    if abs(matrix[1, 2]) < 0.9999:
        yaw = math.degrees(math.atan2(matrix[0, 2], matrix[2, 2]))
        return pitch, yaw, math.degrees(math.atan2(matrix[1, 0], matrix[1, 1]))
    # Straight up or down, yaw and roll turn around the same axis.
    return pitch, math.degrees(math.atan2(-matrix[2, 0], matrix[0, 0])), 0.0


def rotate_point(
    pt: tuple[float, float, float],
    pivot: tuple[float, float, float],
    rotate: tuple[float, float, float],
) -> tuple[float, float, float]:
    """Rotate one 3D point around pivot using the engine rotation order."""
    p = np.asarray(pivot, dtype=float)
    out = rotation_matrix(*rotate) @ (np.asarray(pt, dtype=float) - p) + p
    return (float(out[0]), float(out[1]), float(out[2]))


def make_card(texture, low, high, uv, pivot, rotate, tint, shade, digits=2):
    """Describe one card. Two decimals are finer than a pixel."""

    def rounded(values):
        return [round(float(value), digits) for value in values]

    return {
        "texture": texture,
        "from": rounded(low),
        "to": rounded(high),
        "uv": list(uv),
        "pivot": rounded(pivot),
        "rotate": rounded(rotate),
        "tint": tint,
        "shade": rounded(shade),
    }


def save_tex(out: Output, img, name, folder="plant"):
    """Save a finished sheet after checking its size and hard transparency."""
    assert img.shape == (32, 32, 4), f"{name}: bad shape {img.shape}"
    alphas = set(np.unique(img[..., 3]).tolist())
    assert alphas.issubset({0, 255}), f"{name}: non-binary alpha {alphas}"
    out.picture(f"{folder}/{name}", img)


def upright(
    texture,
    x,
    z,
    width,
    height,
    uv,
    rotate,
    tint=False,
    shade=(0.86, 1.0),
    y=0,
    digits=2,
):
    """Describe a card that stands on the ground and turns about the middle of its foot."""
    return make_card(
        texture,
        (x - width / 2, y, z),
        (x + width / 2, y + height, z),
        uv,
        (x, y, z),
        rotate,
        tint,
        shade,
        digits,
    )


def flat_card(
    texture,
    x,
    y,
    z,
    size,
    uv,
    rotate,
    tint=False,
    shade=(0.94, 1.0),
    depth=None,
    digits=2,
):
    """Describe a lying card around its centre, square unless it has a depth of its own."""
    half, deep = size / 2, (depth or size) / 2
    return make_card(
        texture,
        (x - half, y, z - deep),
        (x + half, y, z + deep),
        uv,
        (x, y, z),
        rotate,
        tint,
        shade,
        digits,
    )


def window(rng, width, height, top=False, skip=0):
    """Cut a random part out of a sheet at two pixels per unit, or from its upper edge.

    A face larger than the sheet shows all of it below the skipped rows.
    """
    w, h = (
        min(most, max(1, round(size * 2)))
        for size, most in ((width, 32), (height, 32 - skip))
    )
    x, y = rng.randrange(33 - w), 0 if top else skip + rng.randrange(33 - skip - h)
    return x, y, x + w, y + h


def box(
    side,
    low,
    high,
    cut,
    *,
    lid=None,
    floor=False,
    rotate=(0.0, 0.0, 0.0),
    shade,
):
    """Close a box with cards: four sides, a lid, and a floor where a diver looks below it.

    `cut(width, height)` returns the window of a face, and `lid` may name another texture
    with its own window. The sides are darker than the lid, since cards ignore the sun.
    """
    (x0, y0, z0), (x1, y1, z1) = low, high
    width, height, depth = x1 - x0, y1 - y0, z1 - z0
    foot = ((x0 + x1) / 2, y0, (z0 + z1) / 2)
    across = tuple(0.92 * light for light in shade)

    def face(texture, start, end, uv, light):
        return make_card(texture, start, end, uv, foot, rotate, False, light)

    cards = [
        face(side, (x0, y0, z1), high, cut(width, height), shade),
        face(side, low, (x1, y1, z0), cut(width, height), shade),
        face(side, low, (x0, y1, z1), cut(depth, height), across),
        face(side, (x1, y0, z0), high, cut(depth, height), across),
    ]
    texture, uv = lid or (side, cut(width, depth))
    cards.append(face(texture, (x0, y1, z0), high, uv, (1.0, 1.0)))
    if floor:
        cards.append(face(texture, low, (x1, y0, z1), uv, (0.5, 0.5)))
    return cards


def around(angle, radius):
    """Go from the middle of a block into one direction, given in radians."""
    return 8.0 + math.cos(angle) * radius, 8.0 + math.sin(angle) * radius


def ring_place(rng, degrees, jitter, radii):
    """Pick a place around the middle of a block, and return it with its angle in radians."""
    angle = math.radians(degrees + rng.uniform(-jitter, jitter))
    return *around(angle, rng.uniform(*radii)), angle


# Slot 0 spans cols [0..14] with exact centre col 7; slot 1 spans [16..30] with centre col 23.
STEM_SLOTS = ((0, 15, 7), (16, 31, 23))
STEM_CARD_WIDTH = 7.5  # 15 pixels at exactly 2 pixels per unit


def draw_stem(img, slot, palette, spacing, crown, tip_row):
    """Paint the bare stem of a stalk: dark at its knots, and light in the crown of a tip.

    Return its centre, the columns of its slot and its highest row, for the leaves.
    """
    left, right, centre = STEM_SLOTS[slot]
    top = 0 if tip_row is None else tip_row
    light = top if tip_row is None else top + crown
    for y in range(top, 32):
        tone = 0 if y % spacing == 0 else 2 if y < light else 1
        paint_pixel(img, centre, y, palette[tone], (left, right))
    return centre, (left, right), top


def close_joints(img, slot, rgb, tip_row):
    """Leave only the stem in the rows that meet the next link."""
    left, right, centre = STEM_SLOTS[slot]
    for row in (0, 31) if tip_row is None else (31,):
        img[row, left:right] = 0
        paint_pixel(img, centre, row, rgb)


def paint_stem_sheets(out: Output, name, paint, seeds, tips):
    """Paint the four stalks of a stem on two sheets, and once more as tips that end in `tips`."""
    for part, seed, rows in zip(("stem", "tip"), seeds, ((None,) * 4, tips)):
        for sheet, stalks in (("a", (0, 1)), ("b", (2, 3))):
            img = blank_canvas()
            for stalk in stalks:
                paint(img, stalk, seed, rows[stalk])
            save_tex(out, img, f"{name}_{part}_{sheet}")


def crossed(x, z, strips, width, yaw, shade):
    """Cross two upright strips `(texture, uv)`, so that a thin stalk looks round from all sides."""
    return [
        upright(texture, x, z, width, 16.0, uv, (0.0, turn, 0.0), shade=shade)
        for (texture, uv), turn in zip(strips, (yaw, yaw + 90.0))
    ]


def stalk_pair(x, z, key_a, slot_a, key_b, slot_b, yaw, shade):
    """Cross two stalks from the slots of stem sheets."""
    strips = []
    for key, slot in ((key_a, slot_a), (key_b, slot_b)):
        left, right, _ = STEM_SLOTS[slot]
        strips.append((key, (left, 0, right, 32)))
    return crossed(x, z, strips, STEM_CARD_WIDTH, yaw, shade)


def check_stem(out: Output, name, most=8):
    """Verify that every link of a stem continues in the next link and in its tip.

    The content tests check every model, but not whether the links meet.
    """
    for v in range(1, 4):
        mid, tip = (
            json.loads(out.files[f"{PACK}/models/{part}-{v}.json"])
            for part in (name, f"{name}-tip")
        )
        # A tip repeats the strips of its link and may add more leaves after them.
        assert len(mid["cards"]) <= len(tip["cards"]), f"{name}-{v}: a strip has no tip"
        for part in (mid, tip):
            assert 1 <= len(part["cards"]) <= most, f"{name}-{v}: too many cards"
        sheets = {key: out.sheet(file) for key, file in mid["textures"].items()}
        for card in tip["cards"]:
            assert card["to"][1] <= 14.5, f"{name}-tip-{v}: higher than its cell"
        for link, end in zip(mid["cards"], tip["cards"]):
            assert (link["from"][1], link["to"][1]) == (0, 16), (
                f"{name}-{v}: a link must fill the height of its cell"
            )
            assert end["from"][1] == 0 and end["to"][1] >= 6, (
                f"{name}-tip-{v}: a tip must stand on its link"
            )
            assert link["pivot"] == end["pivot"] and link["rotate"] == end["rotate"], (
                f"{name}-{v}: a tip turns away from its link"
            )
            # The first and the last row of pixels meet in the next cell.
            left, top, right, bottom = link["uv"]
            rows = sheets[link["texture"]][[0, 31], left:right, 3]
            assert (top, bottom) == (0, 32) and (rows == 255).any(axis=1).all(), (
                f"{name}-{v}: the texture breaks at the joint"
            )
