"""Paint the sign and the scaffold, both of sticks and boards tied with twine."""

from __future__ import annotations

import math
import random

from canvas import (
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    blend_rgb,
    paint_pixel,
    paint_wrap,
    shift,
)
from common import TEXTURES, Output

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


ICON_PALETTE: dict[str, RGB] = {
    "p": (226, 205, 170),  # pale planed sign face,
    "q": (198, 172, 132),  # shaded sign face / grain,
    "r": (146, 110, 72),  # sign border / post lit,
    "t": (106, 76, 48),  # sign post dark,
    "i": (56, 42, 30),  # ink line marks on sign icon,
}

ICON_SPRITES: dict[str, Sprite] = {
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


def _grain_noise(rng: random.Random, amp: int) -> int:
    """Sample a small signed integer jitter for hand-painted wood variation."""
    return rng.randint(-amp, amp)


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


def build(out: Output) -> None:
    """Collect the sign and the scaffold."""
    out.paint(
        f"{TEXTURES}/block",
        "era_one",
        {
            "sign_front": sign_front,
            "sign_back": sign_back,
            "sign_edge": sign_edge,
            "sign_post": sign_post,
            "scaffold_post": scaffold_post,
            "scaffold_rail": scaffold_rail,
            "scaffold_deck": scaffold_deck,
        },
    )
    out.icons(ICON_SPRITES, ICON_PALETTE)
