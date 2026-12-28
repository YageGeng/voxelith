"""Paint the bolete as it grows, in the hand and roasted."""

from __future__ import annotations

from math import hypot

from canvas import (
    ITEM_PALETTE,
    SIZE,
    Sprite,
    blank_canvas,
    blend_rgb,
    paint_pixel,
    shift,
    soft_field,
)
from common import TEXTURES, Output

ICON_SPRITES: dict[str, Sprite] = {
    "bolete": (
        2,
        2,
        [
            "    wwww",
            "  w==wwwcc",
            " ww=wwccccb",
            " wwwwcccccb",
            "wcccccccbbbb",
            "bbaaaaaaaabb",
            "    taaa",
            "    ttta",
            "   ttttaa",
            "   ttttaa",
            "   tttaaa",
            "    aaaa",
        ],
    ),
    # Toasted cap with dark grill marks and a browned stem.
    "roasted_bolete": (
        2,
        2,
        [
            "    aaaa",
            "  a=wbbwca",
            " wwcbwwcbc=",
            " wcbwwcbcwb",
            "ccbbccbbccbb",
            "bbwwwwwwwwbb",
            "    =wwb",
            "    =awb",
            "   a=awwb",
            "   aawwwb",
            "   wwwwbb",
            "    bbbb",
        ],
    ),
}


def mushroom_bolete(rng):
    """Mottle the entire stepped cap in chestnut tones without horizontal bands."""
    field = soft_field(rng, coarse_amp=12, fine_amp=7)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            shade = field[y][x] + rng.randint(-5, 5)
            roll = rng.random()
            speck = -15 if roll < 0.05 else 12 if roll < 0.09 else 0
            paint_pixel(rows, x, y, shift((154, 78, 36), shade + speck))
    return rows


def mushroom_bolete_stem(rng):
    """Map pale stem fibres and the buff pore layer to the three lower boxes."""
    cream = (238, 216, 172)
    buff = (204, 166, 108)
    rows = blank_canvas()
    fibers = [rng.randint(-6, 6) for _ in range(SIZE)]
    for y in range(SIZE):
        for x in range(SIZE):
            # The stem's upper ledge shares its UV region with the cap underside.
            if y < 20:
                if 10 <= x < 22 and y >= 10:
                    rgb = shift(cream, fibers[x] + rng.randint(-6, 6))
                else:
                    pore = (x + y) % 2 == 0 and rng.random() < 0.42
                    rgb = shift((170, 134, 80) if pore else buff, rng.randint(-8, 8))
            elif y < 24:
                # The pore cushion brightens towards the rim below the cap.
                base = blend_rgb(buff, (236, 204, 144), (y - 20) / 3)
                pore = -14 if rng.random() < 0.22 else 0
                rgb = shift(base, pore + rng.randint(-6, 6))
            elif y < 26:
                rgb = shift((190, 160, 118), fibers[x] + rng.randint(-6, 6))
            elif y < 30:
                # Round the neck with a warm gradient over the vertical fibres.
                edge = min(1.0, abs(x - 15.5) / 7.5 * 0.55)
                base = blend_rgb((246, 228, 190), cream, edge)
                speck = -14 if rng.random() < 0.07 else 0
                rgb = shift(base, fibers[x] + speck + rng.randint(-5, 5))
            else:
                base = blend_rgb(cream, (198, 164, 116), (y - 29) / 2.5)
                rgb = shift(base, fibers[x] + rng.randint(-6, 5))
            paint_pixel(rows, x, y, rgb)
    return rows


def bolete_cap(rng):
    """Generate warm mottled chestnut cap colour for the handheld bolete mushroom."""
    field = soft_field(rng, coarse_amp=12, fine_amp=6)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            shade = field[y][x] + rng.randint(-5, 5)
            # Subtle warm chestnut-tan lift towards the top centre of the cap.
            if y < 22:
                d = hypot(x - 14.5, y - 14.5) / 8.0
                shade += round(max(0.0, 1.0 - d) * 12)
            roll = rng.random()
            speck = -14 if roll < 0.05 else (12 if roll < 0.09 else 0)
            paint_pixel(rows, x, y, shift((156, 78, 36), shade + speck))
    return rows


def bolete_stem(rng):
    """Generate pale cream fibres and buff spongy pores for the 8-high handheld bolete.

    Side UVs map the pore cushion (y=3..4) to rows 24..26, stem neck (y=2..3) to
    rows 26..28, and bulbous stem base (y=0..2) to rows 28..32.
    """
    cream = (238, 216, 172)
    cream_hi = (246, 228, 192)
    buff = (204, 166, 108)
    pore_dark = (168, 132, 78)
    base_tan = (196, 162, 114)
    fibers = [rng.randint(-6, 6) for _ in range(SIZE)]
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            if y < 24:
                # Stem-base Up ledge (10..20, 10..20) gets clean cream; outer rim gets pores.
                if 10 <= x < 20 and 10 <= y < 20:
                    rgb = shift(cream, fibers[x] + rng.randint(-6, 6))
                else:
                    pore = (x + y) % 2 == 0 and rng.random() < 0.42
                    rgb = shift(pore_dark if pore else buff, rng.randint(-8, 8))
            elif y < 26:
                # Buff spongy pore cushion tucked directly beneath the chestnut cap.
                base = blend_rgb(buff, (232, 200, 142), (y - 24) / 1.5)
                pore = -14 if rng.random() < 0.25 else 0
                rgb = shift(base, pore + rng.randint(-6, 6))
            elif y < 28:
                # Soft under-cap shadow across the pinched stem neck (y=2..3).
                rgb = shift((194, 164, 122), fibers[x] + rng.randint(-6, 6))
            elif y < 30:
                edge = min(1.0, abs(x - 14.5) / 6.0 * 0.55)
                base = blend_rgb(cream_hi, cream, edge)
                rgb = shift(base, fibers[x] + rng.randint(-5, 5))
            else:
                base = blend_rgb(cream, base_tan, (y - 29) / 2.2)
                rgb = shift(base, fibers[x] + rng.randint(-6, 5))
            paint_pixel(rows, x, y, rgb)
    return rows


def roasted_bolete_cap(rng):
    """Generate a darkened, caramelized cap with subtle sear lines and glossy highlights."""
    field = soft_field(rng, coarse_amp=10, fine_amp=5)
    base = (114, 56, 26)
    char = (56, 28, 16)
    caramel = (158, 92, 44)
    gloss = (232, 186, 126)
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            shade = field[y][x] + rng.randint(-4, 4)
            col = shift(base, shade)
            if y < 22:
                d = hypot(x - 14.5, y - 14.5) / 7.5
                # Caramelized warm brown dome darkening gently towards the charred brim.
                if d < 0.65:
                    col = blend_rgb(col, caramel, (0.65 - d) * 0.45)
                elif d > 0.85:
                    col = blend_rgb(col, char, min(0.55, (d - 0.85) * 1.4))
                # Two crisp, spaced sear grill stripes across the top (not a tight grid).
                diag = x + y
                if diag in (26, 32):
                    col = blend_rgb(col, char, 0.72)
                elif diag in (27, 33):
                    col = blend_rgb(col, char, 0.28)
                # Soft curved glossy sheen along the upper-left roasted shoulder.
                if (x, y) in ((13, 13), (14, 12), (12, 14)):
                    col = shift(gloss, rng.randint(-5, 5))
                elif (x, y) in ((14, 13), (13, 14), (15, 12), (12, 15)):
                    col = blend_rgb(col, gloss, 0.48)
            else:
                # The brim starts at row 22, below all cap highlights.
                rim_dark = 0.35 if y >= 23 else 0.12
                col = blend_rgb(col, char, rim_dark)
            paint_pixel(rows, x, y, col)
    return rows


def roasted_bolete_stem(rng):
    """Generate a browned, caramelized stem and seared pore cushion for roasted bolete."""
    toasted = (176, 118, 62)
    toasted_hi = (208, 150, 88)
    sear_dark = (104, 60, 32)
    pore_brown = (146, 92, 46)
    fibers = [rng.randint(-6, 6) for _ in range(SIZE)]
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            if y < 24:
                if 10 <= x < 20 and 10 <= y < 20:
                    rgb = shift(toasted, fibers[x] + rng.randint(-6, 6))
                else:
                    pore = (x + y) % 2 == 0 and rng.random() < 0.45
                    rgb = shift(sear_dark if pore else pore_brown, rng.randint(-7, 7))
            elif y < 26:
                # Seared caramelized pore cushion.
                pore = -14 if rng.random() < 0.28 else 0
                rgb = shift(pore_brown, pore + rng.randint(-6, 6))
            elif y < 28:
                rgb = shift(sear_dark, fibers[x] + rng.randint(-6, 6))
            elif y < 30:
                edge = min(1.0, abs(x - 14.5) / 6.0 * 0.6)
                base = blend_rgb(toasted_hi, toasted, edge)
                rgb = shift(base, fibers[x] + rng.randint(-5, 5))
            else:
                base = blend_rgb(toasted, sear_dark, (y - 29) / 2.2)
                rgb = shift(base, fibers[x] + rng.randint(-6, 5))
            paint_pixel(rows, x, y, rgb)
    return rows


def build(out: Output) -> None:
    """Collect the bolete."""
    out.paint(
        f"{TEXTURES}/block",
        "",
        {
            "mushroom_bolete": mushroom_bolete,
            "mushroom_bolete_stem": mushroom_bolete_stem,
        },
    )
    out.paint(
        f"{TEXTURES}/item3d",
        "item3d",
        {
            "bolete_cap": bolete_cap,
            "bolete_stem": bolete_stem,
            "roasted_bolete_cap": roasted_bolete_cap,
            "roasted_bolete_stem": roasted_bolete_stem,
        },
    )
    out.icons(ICON_SPRITES, ITEM_PALETTE)
