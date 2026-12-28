"""Paint the berries, their bushes and cuttings, and build the models of the plants.

The bush of the blueberry is in `plants.py`."""

from __future__ import annotations

import math
import random
from math import hypot

from blocks.doors import STICK_DARK, STICK_LIT, STICK_MID
from canvas import (
    ITEM_PALETTE,
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    blend_rgb,
    clear_border,
    draw_line,
    paint_pixel,
    shift,
    stratified_points,
)
from common import TEXTURES, Card, Output
from flora.pack import SHEET, flat_card, upright

# Leave the rounding of the bushes to the model file, which keeps three decimals.
DIGITS = 15

# Berry foliage and fruit palettes (distinct from cool indigo blueberry).
STRAW_LEAF: tuple[RGB, RGB, RGB] = (
    (56, 96, 42),
    (86, 132, 54),
    (122, 164, 70),
)
STRAW_FLOWER: RGB = (242, 238, 226)
STRAW_FLOWER_SHADE: RGB = (206, 204, 192)
STRAW_FLOWER_EYE: RGB = (224, 184, 62)
STRAWBERRY_DEEP: RGB = (138, 26, 30)
STRAWBERRY_MID: RGB = (196, 46, 44)
STRAWBERRY_LIT: RGB = (232, 92, 74)
STRAWBERRY_SEED: RGB = (238, 206, 118)
LINGON_LEAF: tuple[RGB, RGB, RGB] = (
    (42, 78, 48),
    (60, 106, 62),
    (86, 134, 76),
)
LINGON_DEEP: RGB = (118, 22, 34)
LINGON_MID: RGB = (176, 36, 46)
LINGON_LIT: RGB = (226, 96, 92)
ACEROLA_LEAF: tuple[RGB, RGB, RGB] = (
    (66, 116, 40),
    (98, 154, 52),
    (138, 188, 68),
)
ACEROLA_DEEP: RGB = (146, 24, 22)
ACEROLA_MID: RGB = (214, 48, 36)
ACEROLA_LIT: RGB = (246, 118, 86)
BLUEBERRY_CUT_LEAF: tuple[RGB, RGB, RGB] = (
    (70, 96, 40),
    (98, 128, 52),
    (130, 156, 66),
)


BLUEBERRY_ICON_SPRITES: dict[str, Sprite] = {
    "blueberry": (
        2,
        2,
        [
            "  lll    lg",
            "   llgg glg",
            "    ggwwgg",
            "   uuu  uuu",
            "  u*uvvu*uuv",
            "  uuuvvuuuvv",
            "  uuvvvuuvvv",
            "   vvuuuvvv",
            "    u*uvu",
            "    uuuvv",
            "    uuvvv",
            "     vvv",
        ],
    ),
}

ICON_PALETTE: dict[str, RGB] = {
    "1": STRAWBERRY_DEEP,
    "2": STRAWBERRY_MID,
    "3": STRAWBERRY_LIT,
    "y": STRAWBERRY_SEED,
    "4": LINGON_DEEP,
    "5": LINGON_MID,
    "6": LINGON_LIT,
    "7": ACEROLA_DEEP,
    "8": ACEROLA_MID,
    "9": ACEROLA_LIT,
    "e": STRAW_LEAF[1],
    "E": STRAW_LEAF[0],
    "f": LINGON_LEAF[1],
    "F": LINGON_LEAF[0],
    "a": ACEROLA_LEAF[2],
    "A": ACEROLA_LEAF[1],
    "t": STICK_MID,
    "T": STICK_DARK,
    "u": BLUEBERRY_CUT_LEAF[1],
    "U": BLUEBERRY_CUT_LEAF[0],
}

ICON_SPRITES: dict[str, Sprite] = {
    "strawberry": (
        3,
        2,
        [
            "  Eee eE  ",
            "   eEEe   ",
            "  322221  ",
            " 32y22y21 ",
            " 2222y221 ",
            " 2y222221 ",
            "  22y221  ",
            "  222y11  ",
            "   2211   ",
            "    11    ",
        ],
    ),
    "lingonberry": (
        3,
        3,
        [
            "  ff  TT  ",
            " Ff  Tff  ",
            "    654FF ",
            " 654554   ",
            " 554  654 ",
            "  4  554  ",
            "  654 4   ",
            "  54      ",
        ],
    ),
    "acerola": (
        2,
        2,
        [
            "   aAAa  t  ",
            "    AA  tT  ",
            "  9888 t  t ",
            " 98887t 9887",
            " 88887 98887",
            " 8887  88887",
            "  77   8887 ",
            "        77  ",
        ],
    ),
    "blueberry_cutting": (
        4,
        2,
        [
            "   uuU  ",
            "  uuU   ",
            "   T uU ",
            "   Tuu  ",
            " uUT    ",
            "  UT    ",
            "   T    ",
            "   T    ",
            "   T    ",
            "   T    ",
        ],
    ),
    "strawberry_cutting": (
        3,
        2,
        [
            "   eee    ",
            " eEeEee   ",
            " eE e eE  ",
            "  E e     ",
            "    e ee  ",
            "    EEe   ",
            "    E     ",
            "    E     ",
            "    E     ",
            "    E     ",
        ],
    ),
    "lingonberry_cutting": (
        4,
        2,
        [
            "   FF   ",
            "  fFFf  ",
            "   T    ",
            " fFTFF  ",
            " F T F  ",
            "   T    ",
            "  FT    ",
            "   T    ",
            "   T    ",
            "   T    ",
        ],
    ),
    "acerola_cutting": (
        3,
        2,
        [
            "     aAA  ",
            "    aAA   ",
            "    t     ",
            " aAAt     ",
            "  AAt aA  ",
            "    taA   ",
            "    t     ",
            "    t     ",
            "    t     ",
            "    t     ",
        ],
    ),
}


def blueberry(rng):
    """Generate plump indigo blueberries with waxy pale-blue bloom highlights.

    Up faces occupy pixel rows 10..22 and side faces occupy rows 22..32, cleanly
    separating berry crowns (with dark calyx dimples) from rounded berry sides.
    """
    mid = (74, 102, 190)
    deep = (42, 49, 114)
    bloom = (164, 196, 248)
    rows = blank_canvas()
    # Up-face berry centres in pixel space: 3 lower berries + 1 upper nestled berry.
    top_berries = [
        (12.5, 18.5, 3.2),  # Berry 1: x=5..8, z=8..11 -> px (10..16, 16..22)
        (18.5, 16.5, 3.2),  # Berry 2: x=8..11, z=7..10 -> px (16..22, 14..20)
        (12.5, 12.5, 3.2),  # Berry 3: x=5..8, z=5..8 -> px (10..16, 10..16)
        (14.5, 14.5, 3.2),  # Berry 4: x=6..9, z=6..9 -> px (12..18, 12..18)
    ]
    for y in range(SIZE):
        for x in range(SIZE):
            if y < 22:
                # Shade each berry top with a waxy bloom shoulder and dark outer edge.
                best_d = 9.0
                best_bx = 0.0
                best_by = 0.0
                for cx, cy, rad in top_berries:
                    d = hypot(x - cx, y - cy) / rad
                    if d < best_d:
                        best_d = d
                        best_bx = (x - cx) / rad
                        best_by = (y - cy) / rad
                if best_d < 0.28:
                    # Tiny dark blossom calyx star at berry crown.
                    col = shift((30, 34, 82), rng.randint(-6, 6))
                elif best_bx < -0.05 and best_by < -0.05 and best_d < 0.72:
                    col = shift(blend_rgb(mid, bloom, 0.75), rng.randint(-8, 8))
                else:
                    t = min(1.0, max(0.0, (best_d - 0.35) / 0.65))
                    col = shift(blend_rgb(mid, deep, t * 0.72), rng.randint(-7, 7))
            else:
                # Side faces: upper berry (rows 22..26) and lower cluster (rows 26..32).
                if y < 26:
                    # Upper berry y=3..5 (height 4 px): highlight near top-left, shade below.
                    ly = (y - 22) / 3.0
                    lx = ((x - 12) % 6) / 5.0
                else:
                    # Lower berries y=0..3 (height 6 px): separate adjacent spheres every 6 px.
                    ly = (y - 26) / 5.0
                    lx = ((x - 10) % 6) / 5.0
                d_side = hypot((lx - 0.45) * 1.4, (ly - 0.38) * 1.35)
                if lx < 0.42 and ly < 0.45 and d_side < 0.55:
                    col = shift(blend_rgb(mid, bloom, 0.72), rng.randint(-7, 7))
                elif ly > 0.78 or lx < 0.08 or lx > 0.92:
                    col = shift(deep, rng.randint(-6, 6))
                else:
                    col = shift(
                        blend_rgb(mid, deep, min(1.0, d_side * 0.6)), rng.randint(-7, 7)
                    )
            paint_pixel(rows, x, y, col)
    return rows


def blueberry_leaf(rng):
    """Generate fresh two-tone botanical green leaves matching blueberry.png."""
    lit = (138, 176, 66)
    mid = (84, 134, 52)
    dark = (58, 98, 40)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Soft central leaf vein and sunlit yellow-green leaf tips.
            vein = abs((x - y) % 6 - 3)
            if vein == 0:
                base = dark
            elif (x + y) % 5 < 2:
                base = lit
            else:
                base = mid
            paint_pixel(rows, x, y, shift(base, rng.randint(-8, 8)))
    return rows


def _draw_oval_leaf(
    rows: Grid,
    cx: float,
    cy: float,
    length: float,
    width: float,
    angle: float,
    pal: tuple[RGB, RGB, RGB],
    *,
    serrated: bool = False,
) -> None:
    """Draw a tiny botanical leaf oriented along angle with dark base and lit tip."""
    ca, sa = math.cos(angle), math.sin(angle)
    bound = math.ceil(max(length, width)) + 1
    for dy in range(-bound, bound + 1):
        for dx in range(-bound, bound + 1):
            u = dx * ca + dy * sa
            v = -dx * sa + dy * ca
            if u < -0.5 or u > length + 0.2:
                continue
            t = max(0.0, min(1.0, u / max(0.5, length)))
            half_w = width * 0.5 * math.sin(math.pi * (t**0.78))
            if serrated and 0.2 < t < 0.85 and int(u * 1.4) % 2 == 0:
                half_w += 0.45
            if abs(v) <= half_w + 0.25:
                col = (
                    pal[0]
                    if (t < 0.28 or abs(v) < 0.25)
                    else (pal[2] if t > 0.65 and v < 0 else pal[1])
                )
                paint_pixel(rows, round(cx + dx), round(cy + dy), col)


def _draw_trifoliate(
    rows: Grid,
    cx: float,
    cy: float,
    scale: float,
    angle: float,
    pal: tuple[RGB, RGB, RGB],
) -> None:
    """Draw a strawberry-style three-leaflet leaf cluster radiating from a petiole."""
    for offset, shrink in ((-1.05, 0.82), (1.05, 0.82), (0.0, 1.0)):
        _draw_oval_leaf(
            rows,
            cx,
            cy,
            length=scale * shrink,
            width=scale * 0.62 * shrink,
            angle=angle + offset,
            pal=pal,
            serrated=True,
        )


def _draw_berry_dot(
    rows: Grid,
    cx: int,
    cy: int,
    radius: float,
    deep: RGB,
    mid: RGB,
    lit: RGB,
    *,
    conical: bool = False,
    seeds: bool = False,
) -> None:
    """Paint a small shaded berry onto a plant card sheet."""
    r = math.ceil(radius) + 1
    for dy in range(-r, r + 2):
        for dx in range(-r, r + 1):
            taper = (1.0 - max(0.0, dy) / (radius * 2.1)) if conical else 1.0
            d = math.hypot(dx / max(0.35, taper), dy * (0.85 if conical else 1.0))
            if d > radius + 0.15:
                continue
            if dx < 0 and dy < 0 and d < radius * 0.72:
                col = lit
            elif dy > radius * 0.35 or dx > radius * 0.55:
                col = deep
            else:
                col = mid
            if seeds and (dx, dy) in ((-1, 0), (1, 0), (0, 1), (-1, 2), (1, 2)):
                col = STRAWBERRY_SEED
            paint_pixel(rows, cx + dx, cy + dy, col)


def _paint_strawberry_sheet(rng: random.Random, *, ripe: bool) -> Grid:
    """Paint low-growing trifoliate strawberry foliage with white blossoms or red berries."""
    rows = blank_canvas()
    for sx, tx, ty in ((8, 5, 18), (15, 16, 13), (22, 26, 17), (12, 8, 22)):
        draw_line(rows, (sx, 31), (tx, ty), STRAW_LEAF[0], density=2.0)
    for _ in range(18):
        cx = rng.uniform(5, 27)
        cy = rng.uniform(11, 29)
        if math.hypot((cx - 15.5) / 14.0, (cy - 22.0) / 12.5) > 1.05:
            continue
        _draw_trifoliate(
            rows, cx, cy, rng.uniform(4.2, 5.6), rng.uniform(-2.6, -0.5), STRAW_LEAF
        )
    if ripe:
        for bx, by in ((7, 21), (13, 17), (19, 22), (24, 18), (11, 25), (18, 27)):
            _draw_berry_dot(
                rows,
                bx,
                by,
                2.25,
                STRAWBERRY_DEEP,
                STRAWBERRY_MID,
                STRAWBERRY_LIT,
                conical=True,
                seeds=True,
            )
            paint_pixel(rows, bx, by - 2, STRAW_LEAF[2])
            paint_pixel(rows, bx - 1, by - 2, STRAW_LEAF[1])
            paint_pixel(rows, bx + 1, by - 2, STRAW_LEAF[1])
    else:
        for fx, fy in ((8, 17), (16, 13), (23, 18), (13, 24), (20, 22)):
            for dx, dy in (
                (0, -2),
                (0, 2),
                (-2, 0),
                (2, 0),
                (-1, -1),
                (1, -1),
                (-1, 1),
                (1, 1),
            ):
                col = STRAW_FLOWER if dy <= 0 else STRAW_FLOWER_SHADE
                paint_pixel(rows, fx + dx, fy + dy, col)
            paint_pixel(rows, fx, fy, STRAW_FLOWER_EYE)
    clear_border(rows, top=True, left=True, right=True)
    return rows


def _paint_lingonberry_sheet(rng: random.Random, *, ripe: bool) -> Grid:
    """Paint dense dark-green evergreen lingonberry twigs with tight crimson clusters."""
    rows = blank_canvas()
    for sx, tx, ty in ((8, 6, 12), (14, 13, 8), (19, 21, 9), (24, 26, 14)):
        draw_line(rows, (sx, 31), (tx, ty), STICK_DARK, density=2.0)
    for _ in range(74):
        cx = rng.uniform(4, 28)
        cy = rng.uniform(7, 29)
        if math.hypot((cx - 15.5) / 14.0, (cy - 19.5) / 13.5) > 1.02:
            continue
        _draw_oval_leaf(
            rows,
            cx,
            cy,
            rng.uniform(3.0, 4.4),
            rng.uniform(2.0, 2.8),
            rng.uniform(-math.pi, math.pi),
            LINGON_LEAF,
        )
    if ripe:
        for sx, sy in (
            (8, 14),
            (15, 11),
            (22, 15),
            (10, 21),
            (17, 19),
            (23, 23),
            (14, 26),
        ):
            for ox, oy in ((0, 0), (2, 1), (-1, 2), (1, 3)):
                _draw_berry_dot(
                    rows,
                    sx + ox,
                    sy + oy,
                    1.15,
                    LINGON_DEEP,
                    LINGON_MID,
                    LINGON_LIT,
                )
    clear_border(rows, top=True, left=True, right=True)
    return rows


def _paint_acerola_sheet(rng: random.Random, *, ripe: bool) -> Grid:
    """Paint airy slender acerola branches with bright green leaves and glossy cherries."""
    rows = blank_canvas()
    branches = (
        ((15, 31), (10.05, 18.05), (3.95, 7.95)),
        ((16, 31), (15, 14), (14, 3)),
        ((16, 31), (22, 16), (28, 7)),
        ((13, 22), (7, 15), (3, 14)),
        ((19, 20), (25, 14), (29, 13)),
    )
    for p0, p1, p2 in branches:
        draw_line(rows, p0, p1, STICK_MID, density=2.0)
        draw_line(rows, p1, p2, STICK_LIT, density=2.0)
    for _ in range(44):
        bx, by = rng.uniform(3, 29), rng.uniform(3, 26)
        near_branch = any(
            math.hypot(
                bx - (p1[0] * 0.5 + p2[0] * 0.5), by - (p1[1] * 0.5 + p2[1] * 0.5)
            )
            < 7.5
            for _, p1, p2 in branches
        )
        if not near_branch and rng.random() < 0.72:
            continue
        _draw_oval_leaf(
            rows,
            bx,
            by,
            rng.uniform(3.6, 5.2),
            rng.uniform(2.0, 2.8),
            rng.uniform(-math.pi, math.pi),
            ACEROLA_LEAF,
        )
    if ripe:
        for bx, by in (
            (6, 10),
            (14, 6),
            (25, 9),
            (9, 17),
            (19, 14),
            (27, 15),
            (15, 21),
        ):
            _draw_berry_dot(rows, bx, by, 1.7, ACEROLA_DEEP, ACEROLA_MID, ACEROLA_LIT)
            paint_pixel(rows, bx - 1, by - 1, ACEROLA_LIT)
            paint_pixel(rows, bx, by - 2, STICK_DARK)
    clear_border(rows, top=True)
    return rows


def _paint_cutting_sheet(species: str) -> Grid:
    """Paint a single freshly planted slender twig with two or three species-matched leaves."""
    rows = blank_canvas()
    if species == "blueberry":
        draw_line(rows, (15, 31), (16, 12), STICK_DARK, density=2.0)
        draw_line(rows, (16, 20), (20, 15), STICK_MID, density=2.0)
        _draw_oval_leaf(rows, 16, 12, 6.2, 3.2, -1.25, BLUEBERRY_CUT_LEAF)
        _draw_oval_leaf(rows, 20, 15, 5.8, 3.0, -0.35, BLUEBERRY_CUT_LEAF)
        _draw_oval_leaf(rows, 15, 22, 5.6, 2.8, -2.5, BLUEBERRY_CUT_LEAF)
    elif species == "strawberry":
        draw_line(rows, (15, 31), (16, 19), STRAW_LEAF[0], density=2.0)
        draw_line(rows, (15.97, 23), (10.02, 18), STRAW_LEAF[1], density=2.0)
        _draw_trifoliate(rows, 16, 18, 7.2, -1.35, STRAW_LEAF)
        _draw_oval_leaf(rows, 10, 18, 4.8, 3.0, -2.3, STRAW_LEAF, serrated=True)
    elif species == "lingonberry":
        draw_line(rows, (16, 31), (16, 14), STICK_DARK, density=2.0)
        for cx, cy, ang in (
            (16, 14, -1.5),
            (15, 19, -2.55),
            (17, 19, -0.55),
            (16, 24, -2.2),
        ):
            _draw_oval_leaf(rows, cx, cy, 4.4, 3.0, ang, LINGON_LEAF)
    elif species == "acerola":
        draw_line(rows, (15, 31), (17, 10), STICK_MID, density=2.0)
        draw_line(rows, (16, 21), (11, 16), STICK_LIT, density=2.0)
        _draw_oval_leaf(rows, 17, 10, 6.8, 3.2, -1.1, ACEROLA_LEAF)
        _draw_oval_leaf(rows, 11, 16, 6.2, 2.9, -2.45, ACEROLA_LEAF)
        _draw_oval_leaf(rows, 17, 18, 5.8, 2.8, -0.25, ACEROLA_LEAF)
    else:
        raise ValueError(f"no cutting for species {species!r}")
    clear_border(rows, top=True, left=True, right=True)
    return rows


def _berry_fruit_tex(
    rng: random.Random,
    deep: RGB,
    mid: RGB,
    lit: RGB,
    *,
    seeds: bool = False,
) -> Grid:
    """Paint a plump rounded berry texture with naturally scattered achenes when requested."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            u = ((x % 16) - 7.5) / 7.5
            v = ((y % 16) - 7.5) / 7.5
            d = math.hypot(u, v)
            if u < -0.1 and v < -0.1 and d < 0.72:
                col = blend_rgb(mid, lit, 0.72)
            elif d > 0.72 or v > 0.5:
                col = blend_rgb(mid, deep, min(1.0, (d - 0.35) * 1.1))
            else:
                col = mid
            paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
    if seeds:
        # Irregular stratified single-pixel achenes avoid artificial diagonal stripes.
        for sx, sy in stratified_points(rng, 5):
            px, py = round(sx) % SIZE, round(sy) % SIZE
            paint_pixel(rows, px, py, shift(STRAWBERRY_SEED, rng.randint(-12, 8)))
    return rows


def _leaf_item_tex(rng: random.Random, pal: tuple[RGB, RGB, RGB]) -> Grid:
    """Paint two-tone foliage texture for 3D berry item calyxes and sprigs."""
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            vein = abs((x - y) % 6 - 3)
            base = pal[0] if vein == 0 else (pal[2] if (x + y) % 5 < 2 else pal[1])
            paint_pixel(rows, x, y, shift(base, rng.randint(-7, 7)))
    return rows


def _bush_cards(species: str, variant: int) -> list[Card]:
    """Build deterministic card layouts tailored to each berry species silhouette."""
    rng = random.Random(f"bush:{species}:{variant}")
    cards: list[Card] = []
    if species == "strawberry":
        for i in range(6):
            yaw = i * 60.0 + rng.uniform(-16.0, 16.0)
            tilt = rng.uniform(32.0, 48.0)
            rad = rng.uniform(2.0, 3.6)
            cx = 8.0 + math.sin(math.radians(yaw)) * rad
            cz = 8.0 + math.cos(math.radians(yaw)) * rad
            cards.append(
                upright(
                    "leaves",
                    cx,
                    cz,
                    rng.uniform(10.5, 13.0),
                    rng.uniform(6.0, 7.8),
                    SHEET,
                    (tilt, yaw, rng.uniform(-8.0, 8.0)),
                    shade=(0.82, 0.98),
                    digits=DIGITS,
                )
            )
        cards.append(
            flat_card(
                "leaves",
                8.0,
                rng.uniform(3.4, 4.4),
                8.0,
                11.5,
                SHEET,
                (8.0, variant * 43.0, 0.0),
                shade=(0.92, 1.0),
                digits=DIGITS,
            )
        )
        return cards
    if species == "lingonberry":
        for i in range(7):
            yaw = i * (360.0 / 7.0) + rng.uniform(-14.0, 14.0)
            tilt = rng.uniform(10.0, 24.0)
            rad = rng.uniform(2.2, 3.8)
            cx = 8.0 + math.sin(math.radians(yaw)) * rad
            cz = 8.0 + math.cos(math.radians(yaw)) * rad
            cards.append(
                upright(
                    "leaves",
                    cx,
                    cz,
                    rng.uniform(10.0, 12.2),
                    rng.uniform(7.5, 9.2),
                    SHEET,
                    (tilt, yaw, rng.uniform(-6.0, 6.0)),
                    shade=(0.8, 0.98),
                    digits=DIGITS,
                )
            )
        cards.append(
            flat_card(
                "leaves",
                7.8,
                rng.uniform(6.8, 7.8),
                8.2,
                11.0,
                SHEET,
                (10.0, variant * 37.0, 0.0),
                shade=(0.92, 1.0),
                digits=DIGITS,
            )
        )
        cards.append(
            flat_card(
                "leaves",
                8.3,
                rng.uniform(5.2, 6.2),
                7.6,
                11.8,
                SHEET,
                (-9.0, 95.0 + variant * 29.0, 0.0),
                shade=(0.92, 1.0),
                digits=DIGITS,
            )
        )
        return cards
    if species != "acerola":
        raise ValueError(f"no bush for species {species!r}")
    # Acerola: tall loose warm-climate shrub (height 14..16).
    for i in range(8):
        yaw = i * 45.0 + rng.uniform(-18.0, 18.0)
        tilt = rng.uniform(-12.0, 20.0)
        rad = rng.uniform(1.4, 3.2)
        cx = 8.0 + math.sin(math.radians(yaw)) * rad
        cz = 8.0 + math.cos(math.radians(yaw)) * rad
        cards.append(
            upright(
                "leaves",
                cx,
                cz,
                rng.uniform(12.0, 14.5),
                rng.uniform(14.0, 16.0),
                SHEET,
                (tilt, yaw, rng.uniform(-8.0, 8.0)),
                shade=(0.82, 1.0),
                digits=DIGITS,
            )
        )
    cards.append(
        flat_card(
            "leaves",
            8.0,
            rng.uniform(12.4, 13.8),
            8.0,
            13.0,
            SHEET,
            (12.0, variant * 51.0, 0.0),
            shade=(0.92, 1.0),
            digits=DIGITS,
        )
    )
    return cards


def _cutting_cards(species: str, variant: int) -> list[Card]:
    """Build two slender crossed cards representing a newly planted cutting."""
    rng = random.Random(f"cutting:{species}:{variant}")
    height = {"blueberry": 7.0, "strawberry": 5.8, "lingonberry": 6.2, "acerola": 8.0}[
        species
    ]
    yaw = variant * 57.0 + rng.uniform(-12.0, 12.0)
    lean = rng.uniform(-6.0, 8.0)
    return [
        upright(
            "cutting",
            8.0,
            8.0,
            8.0,
            height,
            SHEET,
            (lean, yaw, 0.0),
            shade=(0.86, 1.0),
            digits=DIGITS,
        ),
        upright(
            "cutting",
            8.0,
            8.0,
            7.4,
            height * 0.92,
            SHEET,
            (-lean * 0.7, yaw + 86.0, 0.0),
            shade=(0.84, 0.98),
            digits=DIGITS,
        ),
    ]


def build(out: Output) -> None:
    """Collect the berries, bushes and cuttings."""
    out.paint(
        f"{TEXTURES}/item3d",
        "item3d",
        {
            "blueberry": blueberry,
            "blueberry_leaf": blueberry_leaf,
            "strawberry": lambda rng: _berry_fruit_tex(
                rng, STRAWBERRY_DEEP, STRAWBERRY_MID, STRAWBERRY_LIT, seeds=True
            ),
            "strawberry_leaf": lambda rng: _leaf_item_tex(rng, STRAW_LEAF),
            "lingonberry": lambda rng: _berry_fruit_tex(
                rng, LINGON_DEEP, LINGON_MID, LINGON_LIT
            ),
            "lingonberry_leaf": lambda rng: _leaf_item_tex(rng, LINGON_LEAF),
            "acerola": lambda rng: _berry_fruit_tex(
                rng, ACEROLA_DEEP, ACEROLA_MID, ACEROLA_LIT
            ),
            "acerola_leaf": lambda rng: _leaf_item_tex(rng, ACEROLA_LEAF),
        },
    )
    out.paint(
        f"{TEXTURES}/plant",
        "plant",
        {
            "strawberry_leaf": lambda rng: _paint_strawberry_sheet(rng, ripe=False),
            "strawberry_leaf_ripe": lambda rng: _paint_strawberry_sheet(rng, ripe=True),
            "lingonberry_leaf": lambda rng: _paint_lingonberry_sheet(rng, ripe=False),
            "lingonberry_leaf_ripe": lambda rng: _paint_lingonberry_sheet(
                rng, ripe=True
            ),
            "acerola_leaf": lambda rng: _paint_acerola_sheet(rng, ripe=False),
            "acerola_leaf_ripe": lambda rng: _paint_acerola_sheet(rng, ripe=True),
            "blueberry_cutting": lambda _rng: _paint_cutting_sheet("blueberry"),
            "strawberry_cutting": lambda _rng: _paint_cutting_sheet("strawberry"),
            "lingonberry_cutting": lambda _rng: _paint_cutting_sheet("lingonberry"),
            "acerola_cutting": lambda _rng: _paint_cutting_sheet("acerola"),
        },
    )
    out.icons(BLUEBERRY_ICON_SPRITES, ITEM_PALETTE)
    out.icons(ICON_SPRITES, ICON_PALETTE)
    for species in ("strawberry", "lingonberry", "acerola"):
        for variant in (1, 2, 3):
            # Both states share their cards, so ripening moves no leaf.
            cards = _bush_cards(species, variant)
            for state, sheet in (("", "leaf"), ("-ripe", "leaf_ripe")):
                leaves = {"leaves": f"plant/{species}_{sheet}"}
                out.model(f"berry-bush-{species}{state}-{variant}", leaves, cards)
    for species in ("blueberry", "strawberry", "lingonberry", "acerola"):
        for variant in (1, 2):
            cutting = {"cutting": f"plant/{species}_cutting"}
            cards = _cutting_cards(species, variant)
            out.model(f"{species}-cutting-{variant}", cutting, cards)
