"""Paint cut reeds and cattails, the bundle of reed and the root of the cattail.

The models of the bundle and the stubs are made by hand: reed.json, reed-cut-*.json and
cattail-cut-*.json in the content pack."""

from __future__ import annotations

import random

from blocks.baskets import REED_GROOVE
from canvas import (
    OPAQUE,
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    blend_rgb,
    color_at,
    flecks,
    grained,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Card, Output

# Dried reed stalk hues: calm warm straw with soft olive-khaki internode joints.
STALK_PALE: RGB = (224, 204, 140)
STALK_WHEAT: RGB = (200, 178, 112)
STALK_BUFF: RGB = (176, 154, 92)
STALK_OLIVE: RGB = (146, 134, 76)
STALK_NODE: RGB = (148, 126, 72)
STALK_LEAF: RGB = (178, 168, 102)

# Muted pale straw-yellow cut tips matching the living stem widths.
REED_CUT_TIP: RGB = (194, 184, 114)
CATTAIL_CUT_TIP: RGB = (182, 182, 108)
REED_STEM_LIT: RGB = (164, 152, 86)
REED_STEM_MID: RGB = (136, 124, 68)
CATTAIL_STEM_LIT: RGB = (126, 154, 66)
CATTAIL_STEM_MID: RGB = (90, 116, 48)

# Column spans (left_px, right_px, height_px, bevel_dir) aligned to the existing plant sheets.
# heights 6..11 px at 2 px/unit produce jagged 3.0..5.5 unit stubs.
REED_BLADE_STUBS: tuple[tuple[int, int, int, int], ...] = (
    (2, 4, 8, -1),
    (5, 6, 6, 0),
    (7, 10, 10, 1),
    (11, 13, 7, -1),
    (14, 17, 11, 1),
    (18, 19, 6, 0),
    (21, 23, 9, -1),
    (24, 26, 7, 1),
    (28, 30, 8, -1),
)

REED_STEM_COLS: tuple[tuple[int, int], ...] = (
    (7, 11),
    (16, 9),
    (25, 10),
)

CATTAIL_BLADE_STUBS: tuple[tuple[int, int, int, int], ...] = (
    (3, 4, 7, 0),
    (5, 8, 11, 1),
    (9, 10, 8, 0),
    (11, 13, 10, -1),
    (14, 15, 6, 0),
    (16, 18, 11, -1),
    (19, 21, 9, 1),
    (22, 24, 7, -1),
    (25, 26, 8, 0),
    (27, 30, 10, 1),
)

CATTAIL_STEM_COLS: tuple[tuple[int, int], ...] = (
    (7, 11),
    (23, 9),
)

# Cattail root palettes (pale fibrous cream-tan raw, warm amber-charred roasted).
ROOT_RAW_BASE: RGB = (196, 172, 136)
ROOT_RAW_DARK: RGB = (138, 112, 82)
ROOT_RAW_LIT: RGB = (226, 208, 176)
ROOT_RAW_FIBER: RGB = (174, 148, 112)
ROOT_RAW_STEM: RGB = (174, 192, 126)
ROOT_RAW_STEM_PALE: RGB = (212, 222, 176)
ROOT_ROAST_BASE: RGB = (156, 98, 48)
ROOT_ROAST_DARK: RGB = (84, 50, 28)
ROOT_ROAST_LIT: RGB = (206, 144, 74)
ROOT_ROAST_CHAR: RGB = (58, 36, 24)
ROOT_ROAST_STEM: RGB = (114, 108, 62)
ROOT_ROAST_STEM_PALE: RGB = (146, 134, 84)


REED_ICON_PALETTE: dict[str, RGB] = {
    "p": STALK_PALE,
    "w": STALK_WHEAT,
    "b": STALK_BUFF,
    "o": STALK_OLIVE,
    "n": STALK_NODE,
    "l": STALK_LEAF,
}

REED_ICON_SPRITES: dict[str, Sprite] = {
    "reed": (
        1,
        1,
        [
            "             p",
            "            pw",
            "           nb",
            "          pw",
            "         pw  l",
            "        wb  ll",
            "       pn  l",
            "      wb  w",
            "     wb  nb",
            "    pn  pw",
            "   wb  wb",
            "  ob  on",
            " on  o",
            " o",
        ],
    ),
}

ROOT_ICON_PALETTE: dict[str, RGB] = {
    "k": ROOT_RAW_BASE,
    "K": ROOT_RAW_DARK,
    "P": ROOT_RAW_LIT,
    "o": ROOT_ROAST_BASE,
    "O": ROOT_ROAST_DARK,
    "g": ROOT_ROAST_LIT,
    "c": ROOT_ROAST_CHAR,
    "m": ROOT_RAW_STEM,
    "M": ROOT_RAW_STEM_PALE,
    "n": ROOT_ROAST_STEM,
    "N": ROOT_ROAST_STEM_PALE,
}

ROOT_ICON_SPRITES: dict[str, Sprite] = {
    "cattail_root": (
        1,
        1,
        [
            "            M ",
            "           Mm ",
            "          Pm  ",
            "        PPk   ",
            "       Pkk    ",
            "     PkkK     ",
            "    kkK   K   ",
            "   kK         ",
            "  PK   K      ",
            " kK           ",
            "K  K          ",
            "              ",
        ],
    ),
    "roasted_cattail_root": (
        1,
        1,
        [
            "            N ",
            "           Nn ",
            "          gn  ",
            "        ggo   ",
            "       goo    ",
            "     gcoO     ",
            "    ooO   O   ",
            "   oO         ",
            "  gO   O      ",
            " oO           ",
            "O  O          ",
            "              ",
        ],
    ),
}


def item3d_reed(rng: random.Random) -> Grid:
    """Paint horizontal jointed dried reed culm grain for the slender base stalk box."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
    rows = blank_canvas()
    nodes = (9, 21)
    for y in range(SIZE):
        for x in range(SIZE):
            col = blend_rgb(STALK_BUFF, STALK_WHEAT, 0.55 + 0.3 * field[y][x])
            if x in nodes:
                col = STALK_NODE
            elif x - 1 in nodes or x + 1 in nodes:
                col = STALK_PALE
            elif y % 2 == 1:
                col = blend_rgb(col, STALK_OLIVE, 0.22)
            if y == 31:
                col = blend_rgb(col, STALK_NODE, 0.35)
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
    return rows


def item3d_reed_stalks(rng: random.Random) -> Grid:
    """Paint straight horizontal 1 px jointed reed stalks and 2 px dry leaves on a 32x32 sheet."""
    stalk_rows: tuple[tuple[int, int, RGB, RGB, tuple[int, ...]], ...] = (
        (1, 30, STALK_OLIVE, STALK_PALE, (8, 17, 25)),
        (4, 32, STALK_BUFF, STALK_WHEAT, (9, 19, 28)),
        (7, 28, STALK_OLIVE, STALK_WHEAT, (7, 16, 23)),
        (10, 27, STALK_BUFF, STALK_PALE, (10, 20)),
        (13, 28, STALK_OLIVE, STALK_WHEAT, (8, 18)),
        (16, 27, STALK_BUFF, STALK_PALE, (6, 15, 22)),
        (19, 27, STALK_OLIVE, STALK_BUFF, (9, 19)),
    )
    rows = blank_canvas()
    for y, length, root_col, tip_col, nodes in stalk_rows:
        for x in range(length):
            t = x / max(1, length - 1)
            col = blend_rgb(root_col, tip_col, t**0.9)
            if x in nodes:
                col = STALK_NODE
            elif x + 1 in nodes:
                col = blend_rgb(col, STALK_PALE, 0.45)
            elif x in (0, length - 1):
                col = REED_CUT_TIP
            paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))

    # Three narrow 1 px dry leaf blades tapering gently at the tips.
    for y0, length in ((22, 18), (26, 18), (29, 16)):
        for x in range(length):
            t = x / max(1, length - 1)
            base = blend_rgb(STALK_OLIVE, STALK_LEAF, t * 0.85)
            paint_pixel(rows, x, y0, shift(base, rng.randint(-4, 4)))
    return rows


def cut_blade_sheet(
    rng: random.Random,
    stubs: tuple[tuple[int, int, int, int], ...],
    *,
    base_low: int,
    base_high: int,
) -> Grid:
    """Paint greyscale biome-tinted plant stubs with soft pale cut tips along matching columns."""
    rows = blank_canvas()
    for left, right, height, bevel in stubs:
        width = right - left
        for dx in range(width):
            x = left + dx
            # Apply a crisp 1 px diagonal slant on wider stalks so cuts read hand-reaped.
            slant = 0
            if width >= 2 and bevel != 0:
                slant = dx if bevel > 0 else (width - 1 - dx)
                slant = min(slant, 1)
            tip_y = SIZE - height + slant
            for y in range(tip_y, SIZE):
                dist_tip = y - tip_y
                if dist_tip == 0:
                    # Soft pale cut rim keeps focus on the untinted cream flower-stem cuts.
                    tone = 232 + rng.randint(-5, 6)
                elif dist_tip == 1:
                    tone = 198 + rng.randint(-6, 6)
                else:
                    # Gentle vertical shading darker toward soil; highlight left rib for volume.
                    t = min(1.0, (y - tip_y) / max(1, height))
                    rib = (
                        16
                        if (width >= 2 and dx == 0)
                        else (-12 if dx == width - 1 else 0)
                    )
                    tone = (
                        round(base_high * (1.0 - t) + base_low * t)
                        + rib
                        + rng.randint(-6, 6)
                    )
                tone = max(72, min(245, tone))
                rows[y][x] = (tone, tone, tone, OPAQUE)
    return rows


def cut_stem_sheet(
    rng: random.Random,
    cols: tuple[tuple[int, int], ...],
    *,
    width: int,
    lit: RGB,
    mid: RGB,
    cut_tip: RGB,
) -> Grid:
    """Paint untinted cut flower stalks with flat pale straw-yellow tips matching stem width."""
    rows = blank_canvas()
    for center_x, height in cols:
        tip_y = SIZE - height
        for dx in range(width):
            x = center_x + dx
            for y in range(tip_y, SIZE):
                if y == tip_y:
                    # Single-row muted straw-yellow cut avoids a bulbous mushroom/flower cap.
                    col = cut_tip
                else:
                    col = lit if dx == 0 else mid
                    if y >= SIZE - 2:
                        col = blend_rgb(col, REED_GROOVE, 0.22)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def _cattail_root_body(
    rng: random.Random, base: RGB, dark: RGB, lit: RGB, *, charred: bool
) -> Grid:
    """Paint knobby ringed rhizome skin (raw pale cream-tan or smoothly toasted amber)."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
    rows = grained(base, rng, patch=7, grain=5)
    for y in range(SIZE):
        for x in range(SIZE):
            ring = x % 7
            tone = -18 if ring == 0 else (12 if ring == 2 else 0)
            shade = (
                tone
                + round(field[y][x] * 12.0)
                + (10 if y % 8 in (1, 2) else (-10 if y % 8 in (6, 7) else 0))
            )
            col = shift(color_at(rows, x, y), shade)
            if charred and field[y][x] < -0.22:
                col = blend_rgb(
                    col, ROOT_ROAST_CHAR, min(0.75, (-field[y][x] - 0.15) * 1.4)
                )
            paint_pixel(rows, x, y, col)
    flecks(rows, rng, lit, 22, spread=6)
    flecks(rows, rng, dark, 16, spread=5)
    return rows


def _cattail_root_stem(rng: random.Random, base: RGB, pale: RGB) -> Grid:
    """Paint the cut greenish-white (or seared olive-brown) shoot stub at one rhizome end."""
    rows = grained(base, rng, patch=7, grain=5)
    for y in range(SIZE):
        for x in range(SIZE):
            stripe = 14 if x % 4 == 1 else (-10 if x % 4 == 3 else 0)
            col = blend_rgb(color_at(rows, x, y), pale, 0.45 if y < 10 else 0.12)
            paint_pixel(rows, x, y, shift(col, stripe))
    return rows


def _cattail_root_fibers(rng: random.Random, main: RGB, tip: RGB) -> Grid:
    """Paint single-pixel fine rootlet strips matching dry_grass_ends.png layout."""
    rows = blank_canvas()
    for row in range(1, SIZE, 2):
        length = rng.randint(10, 26)
        for x in range(length):
            t = x / max(1, length - 1)
            col = blend_rgb(main, tip, t)
            paint_pixel(rows, x, row, shift(col, rng.randint(-6, 6)))
    return rows


def _cattail_root_cards() -> list[Card]:
    """Radiate 12 slender 1px rootlet cards of varied length flat across the ground around nodes."""
    rng = random.Random("cattail-root-cards")
    cards: list[Card] = []
    # Anchor points follow the bent segmented rhizome (X=2..13, Z=6.5..8.5).
    anchors = (
        (2.8, 7.4, 155.0),
        (3.4, 7.6, -142.0),
        (4.6, 6.4, 112.0),
        (5.8, 6.2, 68.0),
        (6.2, 7.8, -88.0),
        (7.4, 6.6, 128.0),
        (8.6, 7.9, -54.0),
        (9.4, 7.1, 44.0),
        (10.8, 8.0, -118.0),
        (11.6, 7.2, 82.0),
        (12.6, 8.6, -34.0),
        (13.2, 7.4, 22.0),
    )
    for i, (ax, az, yaw) in enumerate(anchors):
        length = rng.uniform(2.4, 5.2)
        row = 1 + (i * 2) % 30
        uv_end = min(SIZE, max(10, round(length * 5)))
        cards.append(
            {
                "texture": "fibers",
                "from": [ax, 0.22 + (i % 3) * 0.08, az - 0.22],
                "to": [ax + length, 0.22 + (i % 3) * 0.08, az + 0.22],
                "uv": [0, row, uv_end, row + 1],
                "pivot": [ax, 0.22 + (i % 3) * 0.08, az],
                "rotate": [
                    rng.uniform(-4, 6),
                    yaw + rng.uniform(-14, 14),
                    rng.uniform(-4, 8),
                ],
                "shade": [0.76, 0.96],
            }
        )
    return cards


def build(out: Output) -> None:
    """Collect the stubs, the bundle of reed and the cattail root."""
    out.paint(
        f"{TEXTURES}/item3d",
        "item3d",
        {
            "reed": item3d_reed,
            "reed_stalks": item3d_reed_stalks,
            "cattail_root": lambda rng: _cattail_root_body(
                rng, ROOT_RAW_BASE, ROOT_RAW_DARK, ROOT_RAW_LIT, charred=False
            ),
            "cattail_root_fibers": lambda rng: _cattail_root_fibers(
                rng, ROOT_RAW_FIBER, ROOT_RAW_LIT
            ),
            "cattail_root_stem": lambda rng: _cattail_root_stem(
                rng, ROOT_RAW_STEM, ROOT_RAW_STEM_PALE
            ),
            "roasted_cattail_root": lambda rng: _cattail_root_body(
                rng, ROOT_ROAST_BASE, ROOT_ROAST_DARK, ROOT_ROAST_LIT, charred=True
            ),
            "roasted_cattail_root_fibers": lambda rng: _cattail_root_fibers(
                rng, ROOT_ROAST_DARK, ROOT_ROAST_BASE
            ),
            "roasted_cattail_root_stem": lambda rng: _cattail_root_stem(
                rng, ROOT_ROAST_STEM, ROOT_ROAST_STEM_PALE
            ),
        },
    )
    out.paint(
        f"{TEXTURES}/plant",
        "plant",
        {
            "reed_cut_blade": lambda rng: cut_blade_sheet(
                rng, REED_BLADE_STUBS, base_low=102, base_high=166
            ),
            "reed_cut_stem": lambda rng: cut_stem_sheet(
                rng,
                REED_STEM_COLS,
                width=1,
                lit=REED_STEM_LIT,
                mid=REED_STEM_MID,
                cut_tip=REED_CUT_TIP,
            ),
            "cattail_cut_blade": lambda rng: cut_blade_sheet(
                rng, CATTAIL_BLADE_STUBS, base_low=96, base_high=158
            ),
            "cattail_cut_stem": lambda rng: cut_stem_sheet(
                rng,
                CATTAIL_STEM_COLS,
                width=2,
                lit=CATTAIL_STEM_LIT,
                mid=CATTAIL_STEM_MID,
                cut_tip=CATTAIL_CUT_TIP,
            ),
        },
    )
    out.icons(REED_ICON_SPRITES, REED_ICON_PALETTE)
    out.icons(ROOT_ICON_SPRITES, ROOT_ICON_PALETTE)
    for name in ("cattail-root", "roasted-cattail-root"):
        fibers = {"fibers": f"item3d/{name.replace('-', '_')}_fibers"}
        out.model(name, fibers, _cattail_root_cards())
