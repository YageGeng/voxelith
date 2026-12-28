"""Generate first-day reed, cut-stub, basket and reed-chest textures for Voxelith.

Every texture is seeded independently by its own logical name so repeated runs stay
byte-identical. The card models of the reed bundle and the cut stubs are drawn by hand:
edit reed.json, reed-cut-*.json and cattail-cut-*.json in the content pack.
"""

from __future__ import annotations

import random

from canvas import (
    OPAQUE,
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output

# Quiet sun-dried reed palette: calm warm straw-wheat, paler and softer than dry_grass,
# clearly distinct from oak planks and the dark wood chest.
REED_HIGHLIGHT: RGB = (218, 194, 128)
REED_LIGHT: RGB = (202, 178, 114)
REED_MID: RGB = (186, 162, 100)
REED_SHADE: RGB = (164, 140, 82)
REED_WARP_LIT: RGB = (192, 166, 104)
REED_WARP_SHADE: RGB = (168, 144, 86)
REED_UNDER: RGB = (146, 124, 72)
REED_BAND_DARK: RGB = (144, 118, 68)
REED_BAND_LIGHT: RGB = (210, 186, 122)
REED_BINDING: RGB = (134, 108, 64)
REED_GROOVE: RGB = (122, 98, 56)
REED_INNER_LIT: RGB = (184, 160, 102)
REED_INNER_EDGE: RGB = (142, 120, 72)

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

# Pixel rows of the basket (body y=1..7 -> rows 18..29, tucked foot y=0..1 -> 30..31)
# and reed-chest (lid rim y=7..9 -> rows 14..17, body y=0..7 -> rows 18..31).
BASKET_RIM_ROWS = (18, 19)
BASKET_FOOT_ROWS = (30, 31)
CHEST_LID_EDGE_ROWS = (14, 15)
CHEST_LID_SHADOW_ROW = 18

# 24x24 white-plus-alpha silhouette for the empty basket slot (displayed 1:1 in UI).
BASKET_SLOT_SIZE = 24
BASKET_SLOT_ART: tuple[str, ...] = (
    "                        ",
    "                        ",
    "                        ",
    "        ########        ",
    "       ##      ##       ",
    "      ##        ##      ",
    "      #          #      ",
    "     ##          ##     ",
    "     #            #     ",
    "     #            #     ",
    "   ##################   ",
    "   ##################   ",
    "   ##..##..##..##..##   ",
    "   ####..##..##..####   ",
    "    #..##..##..##..#    ",
    "    ###..##..##..###    ",
    "    #..##..##..##..#    ",
    "     ##..##..##..##     ",
    "     ####..##..####     ",
    "      ############      ",
    "       ##########       ",
    "                        ",
    "                        ",
    "                        ",
)

# Item icon palette: slender jointed reed stalks with calm warm straw shading.
REED_ICON_PALETTE: dict[str, RGB] = {
    "p": STALK_PALE,
    "w": STALK_WHEAT,
    "b": STALK_BUFF,
    "o": STALK_OLIVE,
    "n": STALK_NODE,
    "l": STALK_LEAF,
}

# Two uneven slender diagonal stalks with soft joints and one clear arching leaf.
REED_ICON_SPRITES: dict[str, tuple[int, int, list[str]]] = {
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


def woven_reed(rng: random.Random) -> Grid:
    """Paint quiet plain-weave wicker with fixed vertical warps and over-under weft strips."""
    weft_noise = periodic_field(rng, ((8, 0.7), (4, 0.35)))
    course_bias = [rng.randint(-3, 3) for _ in range(SIZE // 2)]
    rows = blank_canvas()
    for y in range(SIZE):
        course = y // 2
        local_y = y % 2
        for x in range(SIZE):
            warp = x // 4
            u = x % 4
            val = weft_noise[y][x]
            weft_over = (warp + course) % 2 == 0
            if weft_over:
                # Lit horizontal strip arches across the hidden vertical stake (brightest at u=1,2).
                if u in (1, 2):
                    col = REED_HIGHLIGHT if local_y == 0 else REED_LIGHT
                else:
                    col = REED_LIGHT if local_y == 0 else REED_MID
            else:
                # Fixed vertical warp stake stands forward with soft recessed weft dips beside it.
                if u == 1:
                    col = REED_WARP_LIT
                elif u == 2:
                    col = REED_WARP_SHADE
                else:
                    col = REED_UNDER
            shade = round(val * 4.5) + course_bias[course] + rng.randint(-3, 3)
            # Soft shadow along the lower edge of over-strips gives gentle roundness without noise.
            if weft_over and local_y == 1:
                shade -= 5
            paint_pixel(rows, x, y, shift(col, shade))
    return rows


def whipped_cord(x: int, y: int, tick: RGB) -> RGB:
    """Pick one of the three colours that wind diagonally around every rim and handle."""
    return (tick, REED_HIGHLIGHT, REED_LIGHT)[(x + y) % 3]


def basket_side(rng: random.Random) -> Grid:
    """Paint over-under wicker basket walls with a coiled rim and grounded tucked foot."""
    rows = woven_reed(rng)
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.52)
    for y in range(SIZE):
        for x in range(SIZE):
            col = rows[y][x][:3]
            if y in BASKET_RIM_ROWS:
                # Continuous diagonal whipped rim wraps cleanly around the open mouth (y=6..7).
                col = whipped_cord(x, y, rim_tick)
                if y == BASKET_RIM_ROWS[1]:
                    col = blend_rgb(col, REED_UNDER, 0.18)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
            elif y == 20:
                paint_pixel(
                    rows,
                    x,
                    y,
                    shift(blend_rgb(col, REED_GROOVE, 0.20), rng.randint(-3, 3)),
                )
            elif y in BASKET_FOOT_ROWS:
                # Tucked foot band reads as a coiled bottom ring seated firmly on the grass.
                foot_col = REED_WARP_SHADE if y == 31 else REED_WARP_LIT
                if (x + y) % 4 == 0:
                    foot_col = blend_rgb(foot_col, REED_UNDER, 0.26)
                paint_pixel(rows, x, y, shift(foot_col, rng.randint(-3, 3)))
    return rows


def basket_top(rng: random.Random) -> Grid:
    """Paint the coiled basket rim around a warmly lit, concentric woven interior floor."""
    field = periodic_field(rng, ((8, 0.65), (4, 0.35)))
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.52)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Walls occupy x/y in [4..5] and [26..27]; hollow floor is [6..25].
            in_floor = 6 <= x < 26 and 6 <= y < 26
            if in_floor:
                edge_dist = min(x - 6, 25 - x, y - 6, 25 - y)
                ring = max(abs(x - 15.5), abs(y - 15.5))
                coil = int(ring) % 2
                base = (
                    REED_INNER_LIT
                    if coil == 0
                    else blend_rgb(REED_INNER_LIT, REED_WARP_SHADE, 0.28)
                )
                if (x + y) % 6 == 0:
                    base = blend_rgb(base, REED_SHADE, 0.14)
                if edge_dist <= 1:
                    t = 0.44 if edge_dist == 0 else 0.20
                    base = blend_rgb(base, REED_INNER_EDGE, t)
                elif edge_dist == 2:
                    base = blend_rgb(base, REED_INNER_EDGE, 0.08)
                shade = round(field[y][x] * 4.0) + rng.randint(-3, 3)
                paint_pixel(rows, x, y, shift(base, shade))
            else:
                col = whipped_cord(x, y, rim_tick)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def basket_handle(rng: random.Random) -> Grid:
    """Paint softly wrapped reed-cord grain for the slender arching basket handle."""
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.56)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = whipped_cord(x, y, rim_tick)
            if y in (6, 7):
                col = blend_rgb(col, REED_HIGHLIGHT, 0.16)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def reed_chest_side(rng: random.Random) -> Grid:
    """Paint over-under wicker reed-chest sides with a whipped lid edge and tuck shadow."""
    rows = woven_reed(rng)
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.52)
    for y in range(SIZE):
        for x in range(SIZE):
            col = rows[y][x][:3]
            if y in CHEST_LID_EDGE_ROWS:
                col = whipped_cord(x, y, rim_tick)
                if y == CHEST_LID_EDGE_ROWS[1]:
                    col = blend_rgb(col, REED_UNDER, 0.22)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
            elif y == CHEST_LID_SHADOW_ROW:
                paint_pixel(
                    rows,
                    x,
                    y,
                    shift(blend_rgb(col, REED_GROOVE, 0.34), rng.randint(-3, 3)),
                )
            elif y == 19:
                paint_pixel(
                    rows,
                    x,
                    y,
                    shift(blend_rgb(col, REED_GROOVE, 0.14), rng.randint(-3, 3)),
                )
            elif y == 31:
                paint_pixel(
                    rows,
                    x,
                    y,
                    shift(blend_rgb(col, REED_WARP_SHADE, 0.38), rng.randint(-3, 3)),
                )
    return rows


def reed_chest_top(rng: random.Random) -> Grid:
    """Paint a plain-weave wicker hamper lid framed by a whipped coiled rim."""
    field = periodic_field(rng, ((8, 0.65), (4, 0.35)))
    rim_tick = blend_rgb(REED_BINDING, REED_SHADE, 0.52)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            # Raised crown covers x=[6..25], y=[8..23]; outer lid rim covers x=[4..27], y=[6..25].
            in_crown = 6 <= x < 26 and 8 <= y < 24
            if in_crown:
                edge_dist = min(x - 6, 25 - x, y - 8, 23 - y)
                if edge_dist == 0:
                    col = blend_rgb(REED_WARP_SHADE, REED_BINDING, 0.32)
                elif edge_dist == 1:
                    col = REED_HIGHLIGHT
                elif 14 <= x < 18 and 14 <= y < 18:
                    col = REED_BAND_DARK if y in (15, 16) else REED_BAND_LIGHT
                else:
                    course = y // 2
                    local_y = y % 2
                    warp = x // 4
                    u = x % 4
                    if (warp + course) % 2 == 0:
                        col = (
                            REED_HIGHLIGHT
                            if (u in (1, 2) and local_y == 0)
                            else (REED_LIGHT if local_y == 0 else REED_MID)
                        )
                    elif u == 1:
                        col = REED_WARP_LIT
                    elif u == 2:
                        col = REED_WARP_SHADE
                    else:
                        col = REED_UNDER
            else:
                col = whipped_cord(x, y, rim_tick)
                if x in (6, 25) or y in (8, 23):
                    col = blend_rgb(col, REED_GROOVE, 0.20)
            paint_pixel(
                rows,
                x,
                y,
                shift(col, round(field[y][x] * 4.0) + rng.randint(-3, 3)),
            )
    return rows


def basket_slot_icon(_: random.Random) -> Grid:
    """Paint the 24x24 white-plus-alpha empty basket slot silhouette (displayed 1:1)."""
    rows = [[(255, 255, 255, 0)] * BASKET_SLOT_SIZE for _ in range(BASKET_SLOT_SIZE)]
    for y, line in enumerate(BASKET_SLOT_ART):
        for x, ch in enumerate(line):
            if ch == "#":
                rows[y][x] = (255, 255, 255, OPAQUE)
            elif ch == ".":
                rows[y][x] = (255, 255, 255, 110)
    return rows


def reed_chest_clasp(rng: random.Random) -> Grid:
    """Paint a warm dark-twine cord loop and pale wooden toggle on the hamper front."""
    cord = blend_rgb(REED_BINDING, REED_GROOVE, 0.28)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            col = cord if (x + y) % 3 == 0 else REED_BINDING
            if y in (17, 18) and 14 <= x < 18:
                col = REED_HIGHLIGHT if y == 17 else REED_BAND_LIGHT
            elif x in (14, 17):
                col = blend_rgb(col, REED_GROOVE, 0.28)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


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


BLOCK_GENERATORS = {
    "basket_side": basket_side,
    "basket_top": basket_top,
    "basket_handle": basket_handle,
    "reed_chest_side": reed_chest_side,
    "reed_chest_top": reed_chest_top,
    "reed_chest_clasp": reed_chest_clasp,
}

ITEM3D_GENERATORS = {
    "reed": item3d_reed,
    "reed_stalks": item3d_reed_stalks,
}

PLANT_GENERATORS = {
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
}

GUI_GENERATORS = {
    "basket_slot": basket_slot_icon,
}


def build(out: Output) -> None:
    """Collect all first-day PNG textures and icons."""
    out.paint(f"{TEXTURES}/block", "block", BLOCK_GENERATORS)
    out.paint(f"{TEXTURES}/item3d", "item3d", ITEM3D_GENERATORS)
    out.paint(f"{TEXTURES}/plant", "plant", PLANT_GENERATORS)
    # The interface itself belongs to the client, not to a content pack.
    out.paint("ui", "gui", GUI_GENERATORS)
    out.icons(REED_ICON_SPRITES, REED_ICON_PALETTE)
