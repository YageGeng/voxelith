"""Paint the sticks and stones that become tools, the tools themselves and the bow drill."""

from __future__ import annotations

from math import hypot, sin

from canvas import (
    ITEM_PALETTE,
    OPAQUE,
    SIZE,
    Sprite,
    blank_canvas,
    blend_rgb,
    color_at,
    grained,
    paint_pixel,
    shift,
    soft_field,
)
from common import TEXTURES, Output

ICON_SPRITES: dict[str, Sprite] = {
    # The spindle passes through the cord above a notched hearth board.
    "bow_drill": (
        1,
        1,
        [
            "      bb",
            "     a==b",
            "      wb",
            "      wb     w",
            "      wb  w=w",
            "      w=ww  t",
            "    w=wb   t",
            "  www wbt t",
            " ww   twbt",
            "w ttttwb",
            "      wb",
            "      wb",
            "  awwwbbwwwa",
            "   bbbbbbbb",
        ],
    ),
    "stone": (
        3,
        4,
        [
            "    ++++",
            "  +++++oo",
            " ++ooo+ooo",
            "+ooooo+ooos",
            "+ooosoossos",
            "ooosssossss",
            " ossssssss",
            "   sssss",
        ],
    ),
    "stick": (
        2,
        2,
        [
            "          =w",
            "         wb",
            "      w wb",
            "      bwb",
            "      wb",
            "     wbbbww",
            "    wb",
            "    wb",
            "   wb",
            "  wb",
            " wb",
            "wb",
        ],
    ),
    "stone_pickaxe": (
        3,
        1,
        [
            "  ++++",
            "   +ooo w",
            "     +oob",
            "      =oo+",
            "     w==oo+",
            "    wb  so+",
            "         so+",
            "          o+",
            "           +",
        ],
    ),
    "stone_axe": (
        5,
        1,
        [
            "    +++",
            "   +oooo",
            "  +ooossw",
            " +ooos==b",
            " +oos==os",
            " +sswb os",
            "   wb",
        ],
    ),
    "stone_shovel": (
        7,
        1,
        [
            "     ++",
            "   ++++o",
            "  +oo+oo",
            " +oo+oos",
            " +o+oos",
            "  =oss",
            " ==s",
        ],
    ),
    "stone_knife": (
        5,
        1,
        [
            "        +",
            "       +o",
            "      +os",
            "     +oos",
            "    +oos",
            "   +oos",
            "  +oos",
            " +oos",
            " =ss",
            "==",
        ],
    ),
    # Knapped stone heads match their 10x10 knapping grids, one big pixel per cell.
    "stone_axe_head": (
        3,
        4,
        [
            "  ++",
            " ++oo",
            " +ooooos",
            " +o+oooos",
            " +oosooss",
            " +ooososs",
            " +oss",
            "  ss",
        ],
    ),
    "stone_pickaxe_head": (
        3,
        5,
        [
            "    ++",
            "  ++ooss",
            " +ooosooo",
            "+o  os  o+",
            "+        o",
        ],
    ),
    "stone_shovel_head": (
        3,
        4,
        [
            "   ++++",
            "  +o+ooo",
            " +oo+ooos",
            " +oo+ooss",
            " +oo+ooss",
            "  +oooss",
            "   ooss",
            "    os",
            "    ss",
        ],
    ),
    "stone_knife_blade": (
        3,
        3,
        [
            "       +",
            "      +o",
            "      +o",
            "     +oo",
            "     +os",
            "    +oo",
            "    +os",
            "   +os",
            "   +ss",
        ],
    ),
    # Mirrors knapping/stone-hoe-head.json cell for cell (rows 2..8, cols 1..8).
    "stone_hoe_head": (
        3,
        5,
        [
            "   +oos",
            "   +oos",
            "   +oos",
            "   +oos",
            "  +oooss",
            "  +oooss",
            " +++++sss",
        ],
    ),
    # Diagonal handle with narrow flat transverse hoe blade hooking downward.
    "stone_hoe": (
        1,
        1,
        [
            "          +++",
            "         +oo+s",
            "        +o==+os",
            "       +o== +os",
            "      wb    +os",
            "     wb      +o",
            "    wb        +",
            "   wb",
            "  wb",
            " wb",
            "wb",
        ],
    ),
    # Mirrors knapping/stone-hammer-head.json cell for cell (rows 2..7, cols 1..8).
    "stone_hammer_head": (
        3,
        5,
        [
            " +++  +++",
            " +oo++oos",
            " +oooooos",
            " +osoooss",
            " +ossssss",
            " sss  sss",
        ],
    ),
    # Diagonal handle with stout flat-ended grooved stone maul lashed squarely.
    "stone_hammer": (
        1,
        1,
        [
            "      +++",
            "     +oo+s",
            "     +o==os",
            "     +==oo+s",
            "     wb+oo+s",
            "    wb  +oos",
            "   wb    sss",
            "  wb",
            " wb",
            "wb",
        ],
    ),
    # Mirrors knapping/stone-spear-head.json cell for cell (rows 0..9, cols 3..6).
    "stone_spear_head": (
        3,
        3,
        [
            "    +",
            "    +o",
            "   +oo",
            "   +oos",
            "   +oos",
            "   +oos",
            "   +oos",
            "   +oos",
            "    os",
            "    ss",
        ],
    ),
    # Distinctly long, thin single-pixel-core spear shaft with sharp point.
    "stone_spear": (
        1,
        1,
        [
            "             +",
            "            +o",
            "           +os",
            "          +os",
            "         ==s",
            "        wb=",
            "       wb",
            "      wb",
            "     wb",
            "    wb",
            "   wb",
            "  wb",
            " wb",
            "wb",
        ],
    ),
}


def tool_handle(rng):
    """Generate warm vertical oak wood grain shared across tool hafts and bows."""
    base = (152, 100, 54)
    rows = grained(base, rng, patch=7, grain=6)
    # Vertical wood-fiber ridges run along the handle length (Y axis -> V).
    ridges = (-20, 12, 22, -8, -24, 10, 18, -12)
    for y in range(SIZE):
        for x in range(SIZE):
            ridge = ridges[x % len(ridges)]
            # Subtle wavy grain wobble along the shaft length.
            wobble = round(sin(y * 0.45 + x * 0.7) * 5)
            streak = -12 if (y + (x // 2) * 5) % 13 == 0 else 0
            # Gentle hand-rubbed warmth across the grip zone (y=1..5 -> rows 22..30).
            grip = 6 if 22 <= y <= 29 else (-10 if y >= 30 else 0)
            rgb = shift(color_at(rows, x, y), ridge + wobble + streak + grip)
            rows[y][x] = (*rgb, OPAQUE)
    return rows


def tool_binding(rng):
    """Generate cross-wrapped pale rawhide and plant-fibre lashing cord for tools."""
    cord_light = (232, 186, 114)
    cord_mid = (204, 158, 92)
    cord_dark = (132, 92, 50)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Overlapping diagonal X-lashings create crisp woven cord wraps.
            d1 = (x + y) % 4
            d2 = (x - y) % 4
            if d1 == 0 or d2 == 0:
                base = cord_dark
                jitter = rng.randint(-6, 6)
            elif d1 == 1 or d2 == 2:
                base = cord_light
                jitter = rng.randint(-8, 8)
            else:
                base = cord_mid
                jitter = rng.randint(-7, 7)
            # Darken subtle horizontal wrap grooves every 4 pixels.
            if y % 4 == 3:
                base = blend_rgb(base, cord_dark, 0.38)
            paint_pixel(rows, x, y, shift(base, jitter))
    return rows


def tool_stone(rng):
    """Generate knapped flint-grey stone with conchoidal flake scars for tool heads."""
    base = (138, 148, 156)
    field = soft_field(rng, coarse_amp=16, fine_amp=8)
    rows = blank_canvas()
    # Deterministic flake-scar centres give faceted chipped-stone relief.
    scars = [
        (5, 6, 4.5, -22),
        (15, 8, 5.0, 16),
        (25, 5, 4.0, -18),
        (9, 17, 5.2, 14),
        (21, 16, 4.8, -20),
        (4, 26, 4.2, 12),
        (16, 25, 5.0, -18),
        (27, 26, 4.5, 16),
    ]
    for y in range(SIZE):
        for x in range(SIZE):
            shade = field[y][x] + rng.randint(-5, 5)
            for cx, cy, rad, amp in scars:
                d = hypot(x - cx, y - cy)
                if d < rad:
                    # Darker hollow inside the flake scar, crisp lighter ridge near its rim.
                    t = d / rad
                    if t > 0.72:
                        shade += round(abs(amp) * 0.75)
                    else:
                        shade += round(amp * (1.0 - t))
            rgb = shift(base, shade)
            roll = rng.random()
            if roll < 0.07:
                rgb = shift(rgb, -20)
            elif roll < 0.12:
                rgb = shift(rgb, 15)
            paint_pixel(rows, x, y, rgb)
    return rows


def tool_stone_edge(rng):
    """Generate sharpened, pale-bevelled knapped flint for cutting edges and pick tips."""
    base = (194, 204, 208)
    field = soft_field(rng, coarse_amp=10, fine_amp=6)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Diagonal micro-flaking pressure ripples read as a hand-knapped edge.
            ripple = (
                12 if (x + y * 2) % 5 == 0 else (-11 if (x + y * 2) % 5 == 3 else 0)
            )
            # Subtle cool flint sheen matching ITEM_PALETTE '+' (213, 222, 223).
            shade = field[y][x] + ripple + rng.randint(-5, 5)
            rgb = shift(base, shade)
            if (x * 3 + y) % 11 == 0:
                rgb = blend_rgb(rgb, (218, 226, 228), 0.6)
            elif (x + y * 3) % 13 == 0:
                rgb = blend_rgb(rgb, (124, 134, 144), 0.45)
            paint_pixel(rows, x, y, rgb)
    return rows


def bow_drill_hearth(rng):
    """Generate a warm plank hearth board with a scorched spindle friction pit on top."""
    base = (164, 114, 66)
    rows = grained(base, rng, patch=7, grain=6)
    # Horizontal plank wood grain along the board length (X).
    grooves = (10, 18, -22, -6, 12, 16, -18, -4)
    for y in range(SIZE):
        g = grooves[y % len(grooves)]
        for x in range(SIZE):
            rows[y][x] = (*shift(color_at(rows, x, y), g), OPAQUE)
    # Darken the bottom edge resting on y=0 (side rows 30..31).
    for y in (30, 31):
        delta = -14 if y == 30 else -24
        for x in range(SIZE):
            rows[y][x] = (*shift(color_at(rows, x, y), delta), OPAQUE)
    # Paint the charred spindle pit and V-notch on Up at x=7..8, z=6..8 -> px (14..16, 12..16).
    for y in range(11, 18):
        for x in range(12, 18):
            d = hypot(x - 14.5, y - 14.0)
            if d < 1.6:
                paint_pixel(rows, x, y, shift((44, 32, 26), rng.randint(-6, 6)))
            elif d < 2.8:
                paint_pixel(rows, x, y, shift((86, 54, 34), rng.randint(-7, 7)))
    return rows


def bow_drill_cord(rng):
    """Generate pale twisted plant-fibre bowstring cord matching ITEM_PALETTE 't'."""
    pale = (242, 220, 170)
    mid = (214, 184, 128)
    shadow = (158, 124, 78)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Tight diagonal twist reads as spun cord even on a 1-unit-thick string.
            twist = (x + y) % 3
            col = pale if twist == 0 else (mid if twist == 1 else shadow)
            paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
    return rows


def stick_bark(rng):
    """Generate rustic vertical oak-twig bark with darker knots for the stick model."""
    base = (146, 98, 56)
    rows = grained(base, rng, patch=8, grain=7)
    grooves = (-24, 12, 22, -6, -20, 14, 18, -10)
    for y in range(SIZE):
        for x in range(SIZE):
            g = grooves[x % len(grooves)]
            # Faint transverse bark lenticels and twig scars.
            scar = -14 if (y * 3 + x) % 19 == 0 else 0
            rows[y][x] = (*shift(color_at(rows, x, y), g + scar), OPAQUE)
    # Slightly darken the bottom end of the stick shaft.
    for x in range(SIZE):
        rows[31][x] = (*shift(color_at(rows, x, 31), -18), OPAQUE)
    return rows


def stick_end(rng):
    """Generate oak bark with pale cut heartwood cores at the snapped stick tips."""
    rows = stick_bark(rng)
    heart = (242, 210, 146)
    rim = (132, 86, 48)
    # Top main tip [7..8, 6..7] -> px (14..16, 12..14) and fork tip [9..10, 7..8] -> (18..20, 14..16).
    for x0, y0 in ((14, 12), (18, 14)):
        for dy in range(2):
            for dx in range(2):
                col = heart if (dx == 0 and dy == 0) else blend_rgb(heart, rim, 0.25)
                paint_pixel(rows, x0 + dx, y0 + dy, shift(col, rng.randint(-6, 6)))
    return rows


def stone(rng):
    """Generate a single faceted weathered field stone matching stone.png.

    Up faces span z=5..11 (pixel rows 10..22) and side faces span y=0..5 (rows 22..32),
    allowing soft top mineral mottling and grounded side facets in one tile.
    """
    base = (130, 138, 146)
    field = soft_field(rng, coarse_amp=14, fine_amp=7)
    rows = blank_canvas()
    # Natural fracture scars break up planar faces without harsh contrast.
    scars = [(12, 13, 4.0, 16), (19, 16, 4.5, -18), (15, 19, 3.8, -12)]
    for y in range(SIZE):
        for x in range(SIZE):
            shade = field[y][x] + rng.randint(-5, 5)
            if y < 22:
                d = hypot((x - 15.0) / 7.5, (y - 15.0) / 6.0)
                crown = round(max(0.0, 1.0 - d) * 14 - max(0.0, d - 0.72) * 20)
                for cx, cy, rad, amp in scars:
                    ds = hypot(x - cx, y - cy)
                    if ds < rad:
                        crown += round(amp * (1.0 - ds / rad))
                col = shift((140, 148, 155), shade + crown)
            else:
                vert = 6 if y < 26 else (-2 if y < 29 else (-12 if y == 29 else -22))
                facet = (
                    -16 if (x + y * 2) % 10 == 0 else (10 if (x - y) % 11 == 0 else 0)
                )
                col = shift(base, shade + vert + facet)
            roll = rng.random()
            if roll < 0.08:
                col = shift(col, -20)
            elif roll < 0.14:
                col = shift(col, 14)
            paint_pixel(rows, x, y, col)
    return rows


def build(out: Output) -> None:
    """Collect the surfaces of the tool models and the icons."""
    out.paint(
        f"{TEXTURES}/item3d",
        "item3d",
        {
            "tool_handle": tool_handle,
            "tool_binding": tool_binding,
            "tool_stone": tool_stone,
            "tool_stone_edge": tool_stone_edge,
            "bow_drill_hearth": bow_drill_hearth,
            "bow_drill_cord": bow_drill_cord,
            "stick_bark": stick_bark,
            "stick_end": stick_end,
            "stone": stone,
        },
    )
    out.icons(ICON_SPRITES, ITEM_PALETTE)
