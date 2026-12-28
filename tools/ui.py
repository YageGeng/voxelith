"""Paint the status icons, slot outlines, stars and frost of the interface."""

from __future__ import annotations

import io
import math
import random
from collections.abc import Mapping

import numpy as np
from canvas import OPAQUE, RGB, Grid, blank_canvas, blend_rgb, encode, picture
from common import Output
from PIL import Image

# The dark rim of the warmth icons, and of the icons in panels
WARMTH_OUTLINE: RGB = (14, 22, 28)
PANEL_OUTLINE: RGB = (20, 26, 30)

Icon = tuple[list[str], dict[str, RGB]]

# Status icons beside the health bar: rows of 16 palette keys
WARMTH_ICONS: dict[str, Icon] = {
    # calm upright thermometer with a low slate-blue column.
    "warmth_cold": (
        [
            "......oooo......",
            ".....oGWWGo.....",
            ".....oG..Go.....",
            ".....oG..Go.....",
            ".....oG..Go.....",
            ".....oG..Go.....",
            ".....oG..Go.....",
            ".....oGBBGo.....",
            ".....oGBBGo.....",
            "....oGGBBGGo....",
            "...oGGBbBBGGo...",
            "...oGBbBBbBGo...",
            "...oGGBBBBGGo...",
            "....oGGBBGGo....",
            ".....oooooo.....",
            "................",
        ],
        {
            "o": WARMTH_OUTLINE,
            "G": (184, 207, 217),
            "W": (232, 236, 238),
            "B": (118, 168, 212),
            "b": (76, 122, 168),
        },
    ),
    # crisp water droplet silhouette matching the wetness icon language.
    "warmth_wet": (
        [
            ".......oo.......",
            "......oBBo......",
            "......oWBo......",
            ".....oWBbBo.....",
            ".....oBBbBo.....",
            "....oWBBbbBo....",
            "....oBBbbbBo....",
            "...oWBBbbbBBo...",
            "...oBBbbbbBBo...",
            "...oBBbbbbBBo...",
            "...oBbbbbbBBo...",
            "....oBbbbBBo....",
            "....oBbbbBBo....",
            ".....ooBboo.....",
            ".......oo.......",
            "................",
        ],
        {
            "o": WARMTH_OUTLINE,
            "B": (96, 158, 204),
            "b": (62, 112, 158),
            "W": (198, 230, 248),
        },
    ),
    # Paint an hourglass with cool ice-blue sand so the hypothermia timer reads at a glance.
    "warmth_chill": (
        [
            "..oooooooooooo..",
            "..oWWWWWWWWWWo..",
            "...oGGGGGGGGo...",
            "...oG.II..IGo...",
            "....oG.III.o....",
            "....oG.II.Go....",
            ".....oG..Go.....",
            "......oIIo......",
            "......oI.o......",
            ".....oG..Go.....",
            "....oG.CC.Go....",
            "....oGCCCCCGo...",
            "...oGCCCCCCGo...",
            "...oWWWWWWWWWo..",
            "..oooooooooooo..",
            "................",
        ],
        {
            "o": WARMTH_OUTLINE,
            "W": (224, 194, 130),
            "G": (184, 207, 217),
            "I": (188, 228, 250),
            "C": (118, 182, 228),
        },
    ),
    # symmetrical six-point crystalline snowflake star for active frostbite.
    "warmth_frozen": (
        [
            ".......oo.......",
            "..oo...oW...oo..",
            "..oWo..oC..oWo..",
            "...oW.oCCo.Wo...",
            "....oWoCCoWo....",
            ".ooo.oCCCCo.ooo.",
            ".oWWoCCWWCCoWWo.",
            "ooCCCCWWWWCCCCoo",
            ".oWWoCCWWCCoWWo.",
            ".ooo.oCCCCo.ooo.",
            "....oWoCCoWo....",
            "...oW.oCCo.Wo...",
            "..oWo..oC..oWo..",
            "..oo...oW...oo..",
            ".......oo.......",
            "................",
        ],
        {"o": WARMTH_OUTLINE, "W": (236, 248, 255), "C": (146, 208, 246)},
    ),
    # Poison: a round flask of green brew.
    "warmth_sick": (
        [
            "......oooo......",
            ".....oWggWo.....",
            "......oggo......",
            ".....oGggGo.....",
            "....oGgWWgGo....",
            "...oGWggdggGo...",
            "..oGgGggddggGo..",
            "..oGGgddgggdGo..",
            "..oGGdGGgWWgGo..",
            "..oGGggGGggGGo..",
            "...oGGddGGGGo...",
            "...oGGGddGGGo...",
            "....oGGGGGGGo...",
            ".....ooooooo....",
            "................",
            "................",
        ],
        {
            "o": WARMTH_OUTLINE,
            "g": (176, 210, 112),
            "G": (122, 156, 68),
            "d": (78, 106, 44),
            "W": (222, 238, 184),
        },
    ),
}

# Nutrition and soil icons of the panels: rows of 16 palette keys
PANEL_ICONS: dict[str, Icon] = {
    # Protein: quiet muted terracotta-rose meat-on-bone / drumstick silhouette.
    "nutrition_protein": (
        [
            "................",
            "......oooo......",
            "....ooMMMMoo....",
            "...oMMHHHHMMo...",
            "..oMMHMMMMMMMo..",
            "..oMMMMMMMMMMo..",
            "..oMMMMMMddMMo..",
            "...oMMMMddddo...",
            "....ooMddooo....",
            "......oBBo......",
            "......oBBo......",
            ".....oBbbBo.....",
            ".....oB..Bo.....",
            "......oooo......",
            "................",
            "................",
        ],
        {
            "o": PANEL_OUTLINE,
            "M": (182, 108, 96),
            "H": (212, 146, 134),
            "d": (140, 76, 66),
            "B": (222, 214, 194),
            "b": (176, 168, 148),
        },
    ),
    # Vegetable: crisp sage-green carrot/leaf silhouette.
    "nutrition_vegetable": (
        [
            "................",
            ".........oo..oo.",
            "........oGooGGo.",
            "........ogGggGo.",
            ".......oooggGo..",
            "......oGGgGoo...",
            ".....oGGGGgo....",
            "....oGGGggo.....",
            "....oGGgggo.....",
            "...oGGgggo......",
            "...oGgggo.......",
            "..oGgggo........",
            "..oGggo.........",
            "...ooo..........",
            "................",
            "................",
        ],
        {"o": PANEL_OUTLINE, "G": (132, 178, 102), "g": (86, 132, 66)},
    ),
    # Grain: golden wheat ear with symmetrical paired kernels.
    "nutrition_grain": (
        [
            "................",
            ".......oo.......",
            "......oWWo......",
            "....ooWwwWoo....",
            "...oWWoWwoWWo...",
            "....ooWwwWoo....",
            "...oWWoWwoWWo...",
            "....ooWwwWoo....",
            "...oWWoWwoWWo...",
            "....ooWwwWoo....",
            "......oWwo......",
            "......oWwo......",
            "......oWwo......",
            "......oWwo......",
            ".......oo.......",
            "................",
        ],
        {"o": PANEL_OUTLINE, "W": (224, 186, 98), "w": (172, 136, 60)},
    ),
    # Fruit: muted plum-berry cluster with tiny green leaf.
    "nutrition_fruit": (
        [
            "................",
            ".......ooo......",
            "......oGGoo.....",
            ".......oo.o.....",
            ".....ooFFoo.....",
            "...ooFFffFFoo...",
            "..oFFfFFFFfFFo..",
            "..oFFfFFFFfFFo..",
            "..oFFFffffFFfo..",
            "...oFFffffFFo...",
            "...oFffFFffFo...",
            "....ooFffFoo....",
            "......oooo......",
            "................",
            "................",
            "................",
        ],
        {
            "o": PANEL_OUTLINE,
            "F": (184, 106, 132),
            "f": (132, 64, 88),
            "G": (122, 162, 92),
        },
    ),
    # Dairy: pale cream milk jug / wedge silhouette.
    "nutrition_dairy": (
        [
            "................",
            ".....oooooo.....",
            "....oCCCCCCo....",
            ".....oCCCCo.....",
            ".....oCccCo.....",
            "....oCCCCCCo....",
            "...oCCccccCCo...",
            "...oCCcCCcCCo...",
            "..oCCCcCCcCCCo..",
            "..oCCCccccCCCo..",
            "..oCCCCCCCCCCo..",
            "..oCCccccccCCo..",
            "...oCccccccCo...",
            "....oooooooo....",
            "................",
            "................",
        ],
        {"o": PANEL_OUTLINE, "C": (228, 224, 210), "c": (186, 180, 164)},
    ),
    # Farm fertility: layered rich soil block with subtle asymmetric mineral flecks (no face).
    "farm_fertility": (
        [
            "................",
            "................",
            ".....oooooo.....",
            "...ooTTTTTToo...",
            "..oTTttTTTTTTo..",
            "..oTTTTTTTTttTo.",
            "..oMMMMMMMMMMMo.",
            "..oMMdMMMMMMmMo.",
            "..oDDDDDDDDDDDo.",
            "..oDDDDdDDDDddo.",
            "..oDDDDDDDddDDo.",
            "...oDDDDDDDDDo..",
            "....ooooooooo...",
            "................",
            "................",
            "................",
        ],
        {
            "o": PANEL_OUTLINE,
            "T": (158, 122, 82),
            "t": (132, 98, 64),
            "M": (116, 80, 50),
            "m": (176, 152, 118),
            "D": (76, 50, 32),
            "d": (102, 72, 48),
        },
    ),
    # Farm moisture: crisp muted water droplet.
    "farm_moisture": (
        [
            "................",
            ".......oo.......",
            "......oBBoo.....",
            "......oBbbBo....",
            ".....oBHbBbBo...",
            "....oBHBbbBbBo..",
            "...oBHBBbbBbBBo.",
            "...oBHBbbbbBBBo.",
            "...oBBBbbbbBBBo.",
            "...oBBBbbbBBBBo.",
            "....oBBBBbBBBo..",
            ".....oBBBBBBoo..",
            "......oooooo....",
            "................",
            "................",
            "................",
        ],
        {
            "o": PANEL_OUTLINE,
            "H": (190, 226, 236),
            "B": (108, 168, 188),
            "b": (72, 126, 146),
        },
    ),
    # Farm growth: slender twin-leaf seedling sprout.
    "farm_growth": (
        [
            "................",
            "................",
            "...ooo....ooo...",
            "..oGGGo..oGGGo..",
            "..oGGggooGGggo..",
            "...oGGgGoGGgo...",
            "....ooGggGoo....",
            "......oGGo......",
            "......oGgo......",
            "......oGgo......",
            "......oGgo......",
            "....oooGGooo....",
            "...oTTTTTTTTTo..",
            "....ooooooooo...",
            "................",
            "................",
        ],
        {
            "o": PANEL_OUTLINE,
            "G": (138, 186, 98),
            "g": (88, 132, 62),
            "T": (128, 96, 68),
        },
    ),
    # Nitrogen: rounded pointed leaf with central vein.
    "farm_nitrogen": (
        [
            "................",
            "...........ooo..",
            ".........ooGGoo.",
            ".......ooGGGggo.",
            "......oGGGGGggo.",
            ".....oGGgGGggo..",
            "....oGGggGgggo..",
            "...oGGggGgggo...",
            "...oGggGgggo....",
            "..oGggGgggoo....",
            "..oGgGggoo......",
            "..oGggoo........",
            "..ooGo..........",
            "..oGo...........",
            "...o............",
            "................",
        ],
        {
            "o": PANEL_OUTLINE,
            "G": (126, 184, 96),
            "g": (76, 128, 56),
        },
    ),
    # Phosphorus: rounded warm-gold 5-petal blossom with crisp stem.
    "farm_phosphorus": (
        [
            "................",
            "......oooo......",
            ".....oPPPPo.....",
            "..oo.oPppPo.oo..",
            ".oPPooPppPooPPo.",
            ".oPppPoEEoPppPo.",
            "..oPPpFYYFpPPo..",
            "..ooPpFYYFpPoo..",
            ".oPPpoFEEFopPPo.",
            ".oPpppooooPppPo.",
            "..oooo.oG.oooo..",
            "......oGG.......",
            "......oG........",
            "......oG........",
            "......oo........",
            "................",
        ],
        {
            "o": PANEL_OUTLINE,
            "P": (228, 174, 92),
            "p": (182, 126, 56),
            "F": (146, 86, 42),
            "E": (118, 66, 34),
            "Y": (244, 218, 132),
            "G": (106, 146, 72),
        },
    ),
    # Potassium: bold forked root system descending cleanly from wide collar.
    "farm_potassium": (
        [
            "................",
            "....oooooooo....",
            "...oRRRRRRRRo...",
            "...oRrrRRrrRo...",
            "....ooRRRRoo....",
            "....oRRrrRRo....",
            "...oRrRRRRrRo...",
            "..oRrRooooRrRo..",
            "..oRro.oo.oRro..",
            ".oRro.oRro.oRro.",
            ".oRo..oRro..oRo.",
            ".oo..oRrrRo..oo.",
            ".....oRo.oRo....",
            ".....oo...oo....",
            "................",
            "................",
        ],
        {
            "o": PANEL_OUTLINE,
            "R": (196, 118, 108),
            "r": (142, 74, 68),
        },
    ),
}

# White outlines on empty garment slots: rows of 24 pixels
SLOT_ICONS: dict[str, list[str]] = {
    "garment_upper": [
        "........................",
        "........................",
        "........................",
        ".......###....###.......",
        "......##.##..##.##......",
        ".....##...####...##.....",
        "....##.....##.....##....",
        "...##......##......##...",
        "..##..#....##....#..##..",
        "..##..#..........#..##..",
        "...####..........####...",
        "......#..........#......",
        "......#..........#......",
        "......#..........#......",
        "......#..........#......",
        "......#..........#......",
        "......#..........#......",
        "......#..........#......",
        "......#..........#......",
        "......############......",
        "........................",
        "........................",
        "........................",
        "........................",
    ],
    "garment_lower": [
        "........................",
        "........................",
        "........................",
        "......############......",
        "......#..........#......",
        "......############......",
        "......#..........#......",
        "......#..........#......",
        "......#....##....#......",
        "......#...#..#...#......",
        "......#...#..#...#......",
        "......#...#..#...#......",
        "......#...#..#...#......",
        "......#...#..#...#......",
        "......#...#..#...#......",
        "......#...#..#...#......",
        "......#...#..#...#......",
        "......#...#..#...#......",
        "......#...#..#...#......",
        "......#...#..#...#......",
        "......#####..#####......",
        "........................",
        "........................",
        "........................",
    ],
    "garment_armor": [
        "........................",
        "........................",
        "........................",
        "......####....####......",
        "......#..#....#..#......",
        "......#..######..#......",
        ".....##..........##.....",
        ".....#............#.....",
        ".....#............#.....",
        ".....#............#.....",
        ".....##############.....",
        ".....#............#.....",
        ".....#............#.....",
        ".....#............#.....",
        ".....#............#.....",
        ".....##############.....",
        ".....#............#.....",
        "......##........##......",
        ".......##......##.......",
        "........########........",
        "........................",
        "........................",
        "........................",
        "........................",
    ],
}
FROST_W = 640
FROST_H = 360

# Trait star UI dimensions (matching 24x24 slot/badge icons in assets/ui).
UI_STAR_SIZE = 24
STAR_GOLD_LIGHT: RGB = (228, 194, 102)
STAR_GOLD_MID: RGB = (194, 152, 62)
STAR_GOLD_DARK: RGB = (128, 96, 38)
STAR_OUTLINE_FILL: RGB = (76, 62, 38)
STAR_EMPTY_EDGE: RGB = (118, 114, 104)
STAR_EMPTY_INNER: RGB = (68, 66, 60)


def frost(rng: random.Random) -> Grid:
    """Paint a delicate corner-weighted frost border with no hard inner seam."""
    rows = blank_canvas(FROST_W, FROST_H)
    crystal_map = [[0.0] * FROST_W for _ in range(FROST_H)]
    # Grow fine hoarfrost fronds mostly from corners and narrowly along edges.
    for _ in range(720):
        edge = rng.randrange(4)
        # Bias spawn positions toward the corners so top/bottom centers stay quiet.
        t = rng.random()
        if rng.random() < 0.65:
            t = (t**2.0) * 0.5 if rng.random() < 0.5 else 1.0 - (t**2.0) * 0.5
        if edge == 0:
            x, y = t * (FROST_W - 1), rng.uniform(0, 4)
            angle = math.pi * 0.5 + rng.uniform(-0.65, 0.65)
        elif edge == 1:
            x, y = t * (FROST_W - 1), rng.uniform(FROST_H - 5, FROST_H - 1)
            angle = -math.pi * 0.5 + rng.uniform(-0.65, 0.65)
        elif edge == 2:
            x, y = rng.uniform(0, 5), t * (FROST_H - 1)
            angle = rng.uniform(-0.65, 0.65)
        else:
            x, y = rng.uniform(FROST_W - 6, FROST_W - 1), t * (FROST_H - 1)
            angle = math.pi + rng.uniform(-0.65, 0.65)
        nx = abs(x / (FROST_W - 1) - 0.5) * 2.0
        ny = abs(y / (FROST_H - 1) - 0.5) * 2.0
        corner_w = (nx * ny) ** 0.85
        # Keep edge needles short and graceful; extend gently from corners.
        reach = (10.0 + 82.0 * corner_w) * rng.uniform(0.55, 1.30)
        steps = int(reach)
        for s in range(steps):
            ix, iy = round(x), round(y)
            if 0 <= ix < FROST_W and 0 <= iy < FROST_H:
                frac = s / max(1, steps)
                strength = ((1.0 - frac) ** 1.7) * (0.45 + 0.55 * corner_w)
                crystal_map[iy][ix] = max(crystal_map[iy][ix], strength)
                # Fine feathered side barbs recall real windowpane rime.
                if s % 5 == 2 and frac < 0.85:
                    barb_len = 2.8 + 2.0 * (1.0 - frac)
                    for side in (-1, 1):
                        bx = round(x + math.cos(angle + side * 1.02) * barb_len)
                        by = round(y + math.sin(angle + side * 1.02) * barb_len)
                        if 0 <= bx < FROST_W and 0 <= by < FROST_H:
                            crystal_map[by][bx] = max(
                                crystal_map[by][bx], strength * 0.65
                            )
            x += math.cos(angle)
            y += math.sin(angle)
            angle += rng.uniform(-0.16, 0.16)

    # Pure continuous smooth falloff: zero hard ring or boxy inner edge on dark night scenes.
    for y in range(FROST_H):
        ny = (y / (FROST_H - 1) - 0.5) * 2.0
        ay = abs(ny)
        for x in range(FROST_W):
            nx = (x / (FROST_W - 1) - 0.5) * 2.0
            ax = abs(nx)
            # Pure continuous smooth falloff: zero hard ring or boxy inner edge on dark night scenes.
            edge_soft = (ax**4.2 + ay**4.2) ** 0.5
            corner_soft = (ax * ay) ** 1.45
            haze = min(1.0, edge_soft * 0.34 + corner_soft * 0.34)
            haze = (haze**1.85) * 0.86
            crystal_mask = min(1.0, (ax**3.2 + ay**3.2) * 1.45)
            crystal = crystal_map[y][x] * crystal_mask
            alpha_f = min(0.80, haze + crystal * 0.62)
            if alpha_f > 0.008:
                col = blend_rgb(
                    (168, 212, 240), (242, 249, 255), min(1.0, crystal * 0.95)
                )
                rows[y][x] = (*col, round(alpha_f * OPAQUE))
    return rows


def star_mask(size: int, outer_r: float, inner_r: float) -> list[list[bool]]:
    """Rasterize a crisp 5-pointed star polygon centered in a square grid."""
    cx, cy = (size - 1) / 2.0, (size - 1) / 2.0 + 0.5
    verts: list[tuple[float, float]] = []
    for i in range(10):
        angle = -math.pi / 2.0 + i * (math.pi / 5.0)
        r = outer_r if i % 2 == 0 else inner_r
        verts.append((cx + math.cos(angle) * r, cy + math.sin(angle) * r))

    mask = [[False] * size for _ in range(size)]
    for y in range(size):
        for x in range(size):
            px, py = x + 0.5, y + 0.5
            inside = False
            j = len(verts) - 1
            for i in range(len(verts)):
                xi, yi = verts[i]
                xj, yj = verts[j]
                if ((yi > py) != (yj > py)) and (
                    px < (xj - xi) * (py - yi) / (yj - yi) + xi
                ):
                    inside = not inside
                j = i
            mask[y][x] = inside
    return mask


def edge_pixels(mask: list[list[bool]]) -> set[tuple[int, int]]:
    """Return 4-connected border coordinates inside the star mask."""
    size = len(mask)
    edges: set[tuple[int, int]] = set()
    for y in range(size):
        for x in range(size):
            if not mask[y][x]:
                continue
            for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                nx, ny = x + dx, y + dy
                if not (0 <= nx < size and 0 <= ny < size) or not mask[ny][nx]:
                    edges.add((x, y))
                    break
    return edges


def trait_star(_rng: random.Random) -> Grid:
    """Paint a muted gold filled 24x24 star with crisp binary alpha and bevel shading."""
    mask = star_mask(UI_STAR_SIZE, outer_r=9.6, inner_r=4.2)
    edges = edge_pixels(mask)
    rows: Grid = [[(0, 0, 0, 0)] * UI_STAR_SIZE for _ in range(UI_STAR_SIZE)]
    for y in range(UI_STAR_SIZE):
        for x in range(UI_STAR_SIZE):
            if not mask[y][x]:
                continue
            if (x, y) in edges:
                rgb = STAR_OUTLINE_FILL
            elif y < 11 and x < 13:
                rgb = STAR_GOLD_LIGHT
            elif y > 13 or x > 14:
                rgb = STAR_GOLD_DARK
            else:
                rgb = STAR_GOLD_MID
            rows[y][x] = (*rgb, OPAQUE)
    return rows


def trait_star_empty(_rng: random.Random) -> Grid:
    """Paint a dim outlined 24x24 empty star with crisp binary alpha."""
    mask = star_mask(UI_STAR_SIZE, outer_r=9.6, inner_r=4.2)
    edges = edge_pixels(mask)
    rows: Grid = [[(0, 0, 0, 0)] * UI_STAR_SIZE for _ in range(UI_STAR_SIZE)]
    for y in range(UI_STAR_SIZE):
        for x in range(UI_STAR_SIZE):
            if (x, y) in edges:
                rows[y][x] = (*STAR_EMPTY_EDGE, OPAQUE)
            elif mask[y][x]:
                # Leave interior mostly transparent except a faint inner rim hint for readability.
                near_edge = any(
                    (x + dx, y + dy) in edges
                    for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))
                )
                if near_edge:
                    rows[y][x] = (*STAR_EMPTY_INNER, OPAQUE)
    return rows


def panel_png(pattern: list[str], palette: Mapping[str, RGB]) -> bytes:
    """Encode an icon with Pillow, whose compression the shipped panel icons have."""
    data = io.BytesIO()
    rows = np.asarray(picture(pattern, palette), dtype=np.uint8)
    Image.fromarray(rows, mode="RGBA").save(data, format="PNG")
    return data.getvalue()


def build(out: Output) -> None:
    """Collect the pictures of the interface."""
    for name, (pattern, palette) in WARMTH_ICONS.items():
        out.add(f"ui/{name}.png", encode(picture(pattern, palette)))
    for name, (pattern, palette) in PANEL_ICONS.items():
        out.add(f"ui/{name}.png", panel_png(pattern, palette))
    for name, pattern in SLOT_ICONS.items():
        out.add(f"ui/{name}.png", encode(picture(pattern, {"#": (255, 255, 255)})))
    out.paint("ui", "warm_ui", {"frost": frost})
    out.paint(
        "ui",
        "ecology_ui",
        {"trait_star": trait_star, "trait_star_empty": trait_star_empty},
    )
