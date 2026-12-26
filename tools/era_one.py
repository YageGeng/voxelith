#!/usr/bin/env -S uv run python
"""Generate Era I textures and item icons for Voxelith.

Run from the repository root with:
    PYTHONPATH=tools uv run python tools/era_one.py [content_pack_dir]
Every texture is seeded independently by its own logical name so repeated runs stay
byte-identical. Without an argument, output goes to assets/content/base.
"""

from __future__ import annotations

import math
import random
import sys
from pathlib import Path

from texgen import (
    ITEM_PALETTE,
    SIZE,
    blank_canvas,
    blend_rgb,
    encode,
    item_icon,
    paint_pixel,
    paint_wrap,
    shift,
)

RGB = tuple[int, int, int]
RGBA = tuple[int, int, int, int]
Grid = list[list[RGBA]]

DEFAULT_PACK = Path(__file__).resolve().parents[1] / "assets/content/base"

# ---------------------------------------------------------------------------
# Palettes (muted, handmade Vintage Story tones matching existing wood & soil)
# ---------------------------------------------------------------------------

# Signboard: pale, even planed wood so dark ink stays readable in low light.
SIGN_FACE_BASE: RGB = (224, 203, 168)
SIGN_FACE_GRAIN: RGB = (212, 189, 152)
SIGN_FACE_RIM: RGB = (168, 134, 92)
SIGN_FACE_RIM_DARK: RGB = (128, 96, 62)
SIGN_PEG: RGB = (92, 66, 42)

# Back and side wood of the sign plank (slightly warmer and rougher than the face).
SIGN_BACK_BASE: RGB = (166, 126, 80)
SIGN_BACK_DARK: RGB = (120, 86, 52)
SIGN_EDGE_BASE: RGB = (138, 102, 64)
SIGN_EDGE_DARK: RGB = (96, 68, 42)

# Sign stake: slender weathered bark-stripped sapling with twine lashing.
SIGN_POST_MID: RGB = (118, 86, 56)
SIGN_POST_DARK: RGB = (84, 58, 36)
SIGN_POST_LIT: RGB = (146, 110, 74)
SIGN_POST_DAMP: RGB = (68, 48, 30)

# Scaffold sticks and twine lashings (harmonizes with stick fences).
SCAFFOLD_POST_MID: RGB = (116, 86, 56)
SCAFFOLD_POST_DARK: RGB = (80, 56, 36)
SCAFFOLD_POST_LIT: RGB = (148, 114, 76)
SCAFFOLD_RAIL_MID: RGB = (132, 98, 64)
SCAFFOLD_RAIL_DARK: RGB = (94, 68, 44)
SCAFFOLD_RAIL_LIT: RGB = (164, 126, 86)
SCAFFOLD_DECK_MID: RGB = (146, 112, 74)
SCAFFOLD_DECK_DARK: RGB = (102, 74, 46)
SCAFFOLD_DECK_LIT: RGB = (174, 138, 94)
TWINE_DARK: RGB = (130, 104, 64)
TWINE_MID: RGB = (162, 132, 84)
TWINE_LIT: RGB = (192, 162, 108)

# Farmland tops: darker than matching soil_* with organic cloddy X-aligned furrows.
FARMLAND_SPECS: dict[str, tuple[RGB, RGB, RGB, RGB]] = {
    # (crest, ridge, trough, fleck)
    "farmland_low": (
        (158, 131, 96),
        (140, 114, 82),
        (109, 88, 62),
        (178, 152, 116),
    ),
    "farmland_medium": (
        (120, 78, 50),
        (99, 63, 39),
        (68, 42, 26),
        (138, 95, 62),
    ),
    "farmland_high": (
        (76, 50, 34),
        (58, 36, 23),
        (36, 22, 14),
        (96, 66, 46),
    ),
}

# Item icon palette extends texgen's stone tool palette with pale sign wood.
ICON_PALETTE: dict[str, RGB] = {
    **ITEM_PALETTE,
    "p": (226, 205, 170),  # pale planed sign face
    "q": (198, 172, 132),  # shaded sign face / grain
    "r": (146, 110, 72),  # sign border / post lit
    "t": (106, 76, 48),  # sign post dark
    "i": (56, 42, 30),  # ink line marks on sign icon
}

# 16x16 sprites scaled 2x with (46, 37, 35) outline by texgen.item_icon.
ICON_SPRITES: dict[str, tuple[int, int, list[str]]] = {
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
    # Pale wooden sign board standing on a slender stake with faint ink dashes.
    "sign": (
        1,
        2,
        [
            " rrrrrrrrrrrr",
            "rpqqppppppppr",
            "rppiiqiippqpr",
            "rpppppppppppr",
            "rppiiiiqipppr",
            "rppqppppppppr",
            "rpppppppppppr",
            " rtttrrtttttr",
            "     rt",
            "     rt",
            "     rt",
            "     rt",
        ],
    ),
}


def _rng(name: str) -> random.Random:
    """Create a deterministic generator keyed by the asset's logical name."""
    return random.Random(f"era_one:{name}")


def _grain_noise(rng: random.Random, amp: int) -> int:
    """Sample a small signed integer jitter for hand-painted wood variation."""
    return rng.randint(-amp, amp)


# ---------------------------------------------------------------------------
# Sign textures
# ---------------------------------------------------------------------------


def sign_front(rng: random.Random) -> Grid:
    """Paint the pale planed south face of the sign board (visible rows 2..20)."""
    canvas = blank_canvas()
    # Slight smooth horizontal drift keeps each board plank subtly unique.
    row_shifts = [_grain_noise(rng, 4) for _ in range(SIZE)]
    for y in range(SIZE):
        base = blend_rgb(
            SIGN_FACE_BASE, SIGN_FACE_GRAIN, 0.35 + 0.2 * math.sin(y * 0.55)
        )
        for x in range(SIZE):
            # Subtle horizontal grain streak along X, calmer in the text area.
            wave = math.sin(x * 0.38 + y * 0.12) * 3.0
            jitter = row_shifts[y] + rng.randint(-3, 3) + int(wave)
            color = shift(base, jitter)

            # Frame the visible board (x=0..32, y=2..20) with a gentle chamfer.
            if y in (2, 19) or x in (0, 31):
                color = shift(SIGN_FACE_RIM_DARK, rng.randint(-5, 5))
            elif y in (3, 18) or x in (1, 30):
                color = shift(SIGN_FACE_RIM, rng.randint(-4, 4))
            # Top lip slightly catches sky light; bottom lip sits slightly shaded.
            if y == 3 and 2 <= x <= 29:
                color = shift(SIGN_FACE_BASE, -6 + rng.randint(-3, 3))
            elif y == 18 and 2 <= x <= 29:
                color = shift(SIGN_FACE_RIM, -8 + rng.randint(-3, 3))

            paint_pixel(canvas, x, y, color)

    # Four tiny recessed pegs placed on the outer rim corners, clear of the text area.
    for px, py in ((1, 3), (30, 3), (1, 18), (30, 18)):
        paint_pixel(canvas, px, py, SIGN_PEG)
    return canvas


def sign_back(rng: random.Random) -> Grid:
    """Paint the rougher weathered north face of the sign board with stake shadow."""
    canvas = blank_canvas()
    plank_seam = 11
    for y in range(SIZE):
        is_upper = y < plank_seam
        tone = shift(SIGN_BACK_BASE, 6 if is_upper else -4)
        row_var = rng.randint(-5, 5)
        for x in range(SIZE):
            grain = int(math.sin(x * 0.31 + y * 0.8) * 5) + rng.randint(-5, 5)
            color = shift(tone, row_var + grain)

            # Outer bevel matches the front border thickness.
            if y in (2, 19) or x in (0, 31):
                color = shift(SIGN_BACK_DARK, rng.randint(-6, 6))
            # Faint horizontal plank join across the back.
            elif y == plank_seam:
                color = shift(SIGN_BACK_DARK, -12 + rng.randint(-4, 4))
            elif y == plank_seam + 1:
                color = shift(SIGN_BACK_BASE, 10 + rng.randint(-4, 4))

            # Subtle vertical contact darkening where the stake meets the back.
            if 13 <= x <= 18 and 2 <= y <= 19:
                if x in (13, 18):
                    color = shift(color, -14)
                else:
                    color = shift(color, -7)

            paint_pixel(canvas, x, y, color)

    # Two pairs of pegs holding the two plank courses to the stake.
    for px, py in ((14, 7), (17, 7), (14, 15), (17, 15)):
        paint_pixel(canvas, px, py, SIGN_PEG)
    # Crossed twine lashing hint across the back center.
    for i in range(4):
        paint_pixel(canvas, 14 + i, 9 + i, TWINE_MID)
        paint_pixel(canvas, 17 - i, 9 + i, TWINE_DARK)
    return canvas


def sign_edge(rng: random.Random) -> Grid:
    """Paint the end-grain edges of the sign board."""
    canvas = blank_canvas()
    for y in range(SIZE):
        row_shift = rng.randint(-6, 6)
        for x in range(SIZE):
            grain = int(math.sin(y * 1.1 + x * 0.25) * 6) + rng.randint(-4, 4)
            color = shift(SIGN_EDGE_BASE, row_shift + grain)
            if y % 9 == 0:
                color = shift(SIGN_EDGE_DARK, rng.randint(-4, 4))
            paint_pixel(canvas, x, y, color)
    return canvas


def sign_post(rng: random.Random) -> Grid:
    """Paint the slender wooden stake behind the sign, damp at ground level."""
    canvas = blank_canvas()
    for y in range(SIZE):
        # Rows 26..31 sit right at the grass/dirt ground line and darken slightly.
        damp = max(0.0, (y - 24) / 7.0)
        for x in range(SIZE):
            bark = int(math.sin(x * 1.45 + y * 0.18) * 10) + rng.randint(-6, 6)
            base = blend_rgb(SIGN_POST_MID, SIGN_POST_DAMP, damp * 0.65)
            color = shift(base, bark)
            if x % 4 == 0:
                color = shift(SIGN_POST_DARK, rng.randint(-6, 6))
            elif x % 4 == 2 and rng.random() < 0.35:
                color = shift(SIGN_POST_LIT, rng.randint(-5, 5))
            # Twine wrap right behind the plank middle (y=11..13 in image).
            if 10 <= y <= 13:
                stripe = (x + y) % 3
                color = (
                    TWINE_LIT
                    if stripe == 0
                    else TWINE_MID
                    if stripe == 1
                    else TWINE_DARK
                )
            paint_pixel(canvas, x, y, color)
    return canvas


# ---------------------------------------------------------------------------
# Scaffold textures
# ---------------------------------------------------------------------------


def scaffold_post(rng: random.Random) -> Grid:
    """Paint vertical sapling posts with bark ridges and twine wraps at rung levels."""
    canvas = blank_canvas()
    # Tie bands align with rungs: upper y=13..15 (rows 2..6), lower y=4..6 (rows 20..24).
    tie_rows = {2, 3, 4, 5, 6, 20, 21, 22, 23, 24}
    for y in range(SIZE):
        for x in range(SIZE):
            if y in tie_rows:
                # Diagonal twisted twine wrap looks handmade around thin poles.
                phase = (x + y * 2) % 4
                color = (
                    TWINE_LIT
                    if phase == 0
                    else TWINE_MID
                    if phase in (1, 2)
                    else TWINE_DARK
                )
                paint_pixel(canvas, x, y, shift(color, rng.randint(-5, 5)))
                continue
            ridge = int(math.sin(x * 1.6 + math.sin(y * 0.25)) * 10)
            color = shift(SCAFFOLD_POST_MID, ridge + rng.randint(-6, 6))
            if x % 3 == 0 and rng.random() < 0.45:
                color = shift(SCAFFOLD_POST_DARK, rng.randint(-5, 5))
            elif x % 3 == 1 and rng.random() < 0.25:
                color = shift(SCAFFOLD_POST_LIT, rng.randint(-4, 4))
            paint_pixel(canvas, x, y, color)
    # Two subtle branch knots along the posts.
    for kx, ky in ((1, 12), (2, 27), (29, 14), (30, 28)):
        paint_wrap(canvas, kx, ky, SCAFFOLD_POST_DARK)
    return canvas


def scaffold_rail(rng: random.Random) -> Grid:
    """Paint horizontal lashed sapling rails with twine ties near the corners."""
    canvas = blank_canvas()
    # Corner posts sit at cols 2..4 and 28..30 in both X and Z projections.
    tie_cols = {1, 2, 3, 4, 27, 28, 29, 30}
    for y in range(SIZE):
        for x in range(SIZE):
            if x in tie_cols:
                phase = (x * 2 + y) % 4
                color = (
                    TWINE_LIT
                    if phase == 0
                    else TWINE_MID
                    if phase in (1, 2)
                    else TWINE_DARK
                )
                paint_pixel(canvas, x, y, shift(color, rng.randint(-5, 5)))
                continue
            grain = int(math.sin(y * 1.7 + x * 0.14) * 9)
            color = shift(SCAFFOLD_RAIL_MID, grain + rng.randint(-6, 6))
            if y % 2 == 0 and rng.random() < 0.35:
                color = shift(SCAFFOLD_RAIL_DARK, rng.randint(-4, 4))
            elif rng.random() < 0.22:
                color = shift(SCAFFOLD_RAIL_LIT, rng.randint(-5, 5))
            paint_pixel(canvas, x, y, color)
    return canvas


def scaffold_deck(rng: random.Random) -> Grid:
    """Paint slightly lighter worn top walking sticks lashed across the scaffold."""
    canvas = blank_canvas()
    tie_cols = {2, 3, 28, 29}
    for y in range(SIZE):
        # Lightly rounded cylinder shading across each 2-unit (4-px) pole.
        pole_phase = y % 4
        shade_bias = -10 if pole_phase in (0, 3) else 8
        for x in range(SIZE):
            if x in tie_cols:
                stripe = (x + y) % 3
                color = (
                    TWINE_LIT
                    if stripe == 0
                    else TWINE_MID
                    if stripe == 1
                    else TWINE_DARK
                )
                paint_pixel(canvas, x, y, shift(color, rng.randint(-4, 4)))
                continue
            grain = int(math.sin(x * 0.42 + y * 1.1) * 6)
            color = shift(SCAFFOLD_DECK_MID, shade_bias + grain + rng.randint(-5, 5))
            if pole_phase == 1 and rng.random() < 0.35:
                color = shift(SCAFFOLD_DECK_LIT, rng.randint(-4, 4))
            elif pole_phase == 3 and rng.random() < 0.45:
                color = shift(SCAFFOLD_DECK_DARK, rng.randint(-4, 4))
            paint_pixel(canvas, x, y, color)
    return canvas


# ---------------------------------------------------------------------------
# Farmland top textures (furrows parallel to X axis, seamlessly tileable)
# ---------------------------------------------------------------------------


def farmland_top(name: str, rng: random.Random) -> Grid:
    """Paint organic X-aligned plowed furrows darker than the matching soil block."""
    crest, ridge, trough, fleck = FARMLAND_SPECS[name]
    canvas = blank_canvas()
    # Gentle multi-frequency variation keeps furrows straight enough to read yet handmade.
    phases = [rng.uniform(0.0, math.tau) for _ in range(4)]
    row_offsets = [rng.uniform(-0.35, 0.35) for _ in range(4)]
    for y in range(SIZE):
        for x in range(SIZE):
            u = x * math.tau / SIZE
            furrow_idx = (y // 8) % 4
            # Very soft drift (<=0.4 px) avoids wavy corrugated-cardboard stripes.
            drift = (
                0.28 * math.sin(u + phases[0])
                + 0.14 * math.sin(u * 2.0 + phases[1] + furrow_idx * 1.7)
                + row_offsets[furrow_idx]
            )
            local = (y + drift) % 8.0
            # Profile: soft trough (0..2.2), rising clod slope, broad ridge (4..6.5), fall.
            if local < 2.0:
                color = trough
            elif local < 3.5:
                color = blend_rgb(trough, ridge, (local - 2.0) / 1.5)
            elif local < 5.0:
                color = blend_rgb(ridge, crest, (local - 3.5) / 1.5)
            elif local < 6.4:
                color = crest
            else:
                color = blend_rgb(crest, trough, (local - 6.4) / 1.6)

            # Break up horizontal banding with subtle organic patch shading along X.
            patch = int(
                (
                    math.sin(u * 3.0 + y * 0.45 + phases[2])
                    + math.cos(u * 5.0 - y * 0.7 + phases[3])
                )
                * 4.5
            )
            paint_pixel(canvas, x, y, shift(color, patch + rng.randint(-7, 7)))

    # Add chunky 1x2 and 2x1 tilled soil clods instead of uniform isolated dots.
    for _ in range(28):
        px = rng.randrange(SIZE)
        py = rng.randrange(SIZE)
        tone = shift(fleck if rng.random() < 0.55 else crest, rng.randint(-9, 7))
        paint_wrap(canvas, px, py, tone)
        if rng.random() < 0.65:
            paint_wrap(canvas, px + 1, py, shift(tone, rng.randint(-6, 4)))
    for _ in range(24):
        px = rng.randrange(SIZE)
        py = rng.randrange(SIZE)
        shade = shift(trough, rng.randint(-7, 3))
        paint_wrap(canvas, px, py, shade)
        if rng.random() < 0.55:
            paint_wrap(canvas, px + 1, py, shift(shade, rng.randint(-4, 4)))
    return canvas


def generate_all(pack_dir: Path) -> None:
    """Write all Era I block textures and 32x32 item icons under pack_dir."""
    block_dir = pack_dir / "textures/block"
    block_dir.mkdir(parents=True, exist_ok=True)
    block_builders = {
        "sign_front": sign_front,
        "sign_back": sign_back,
        "sign_edge": sign_edge,
        "sign_post": sign_post,
        "scaffold_post": scaffold_post,
        "scaffold_rail": scaffold_rail,
        "scaffold_deck": scaffold_deck,
        "farmland_low": lambda rng: farmland_top("farmland_low", rng),
        "farmland_medium": lambda rng: farmland_top("farmland_medium", rng),
        "farmland_high": lambda rng: farmland_top("farmland_high", rng),
    }
    for name, builder in block_builders.items():
        (block_dir / f"{name}.png").write_bytes(encode(builder(_rng(name))))

    icon_dir = pack_dir / "textures/item"
    icon_dir.mkdir(parents=True, exist_ok=True)
    for name in ICON_SPRITES:
        icon = item_icon(name, ICON_SPRITES, ICON_PALETTE)
        (icon_dir / f"{name}.png").write_bytes(encode(icon))


def main() -> None:
    """Parse an optional content pack directory and regenerate Era I art."""
    pack_dir = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else DEFAULT_PACK
    generate_all(pack_dir)


if __name__ == "__main__":
    main()
