"""Paint the clothes and the armor that players wear, on the layout of the traveler skin."""

from __future__ import annotations

import random

from blocks.pens import TIMBER_DARK, TIMBER_LIGHT, TIMBER_MID
from canvas import (
    RGB,
    RGBA,
    SKIN_SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    paint_pixel,
    shift,
    skin_face,
)
from common import TEXTURES, Output
from items.gear import CORD_DARK, CORD_LIGHT

# Traveler skin and boot tones matched by eye to base/textures/entity/traveler.png.
SKIN_BASE: RGB = (212, 166, 130)
SKIN_SHADE: RGB = (186, 140, 108)
BOOT_DARK: RGB = (74, 48, 30)
BOOT_MID: RGB = (104, 68, 42)
BOOT_LIGHT: RGB = (128, 86, 54)

# Linen clothing palette (warm unbleached coarse flax homespun).
LINEN_HI: RGB = (234, 226, 206)
LINEN_MID: RGB = (212, 202, 178)
LINEN_LOW: RGB = (186, 176, 150)
LINEN_SEAM: RGB = (146, 136, 112)
HEMP_CORD: RGB = (116, 94, 64)
HEMP_DARK: RGB = (84, 66, 44)

# Reed rainwear palette (weathered dry grass, cattail stalks and hemp lashings).
MINO_HI: RGB = (218, 192, 120)
MINO_MID: RGB = (182, 152, 86)
MINO_LOW: RGB = (142, 114, 58)
MINO_DARK: RGB = (104, 78, 40)


def fill_rect(
    canvas: list[list[RGBA]], rect: tuple[int, int, int, int], rgb: RGB
) -> None:
    """Fill a skin UV rectangle with a flat opaque color."""
    x0, y0, w, h = rect
    for y in range(y0, y0 + h):
        for x in range(x0, x0 + w):
            paint_pixel(canvas, x, y, rgb)


def linen(
    x: int, y: int, w: int, h: int, rng: random.Random, *, edge_dark: bool = True
) -> RGB:
    """Sample one pixel of coarse homespun flax linen with gentle warp-and-weft slub."""
    # Gentle uneven slub threads read tactile up close without turning into a harsh grid.
    warp = 3 if x % 2 == 0 else -2
    weft = 3 if (y + (x // 4)) % 3 == 0 else -2
    if (x * 3 + y * 5) % 11 == 0:
        weft -= 3
    col = blend_rgb(LINEN_LOW, LINEN_HI, 0.56 + (warp + weft) / 34.0)
    if (x * 5 + y * 11) % 13 == 0:
        col = blend_rgb(col, LINEN_MID, 0.45)
    # Soft seam shadow along left/right edges gives natural cloth cylindrical volume.
    if edge_dark and (x == 0 or x == w - 1):
        col = blend_rgb(col, LINEN_SEAM, 0.28)
    if y == h - 1:
        col = blend_rgb(col, LINEN_SEAM, 0.22)
    return shift(col, rng.randint(-3, 3))


def reed(
    x: int, y: int, w: int, h: int, rng: random.Random, *, tier_step: int = 8
) -> RGB:
    """Sample one pixel of messy organic dry reeds bound in staggered horizontal tiers."""
    # Slightly waver each tier boundary per column so straw ends never look ruler-straight.
    jitter_y = (x * 7 + (y // max(1, tier_step)) * 11) % 3 - 1
    shifted_y = max(0, y + (jitter_y if y > 1 else 0))
    tier = shifted_y // tier_step
    local_y = shifted_y % tier_step
    # Non-periodic hash varies stalk widths between 1-2 px for handmade Vintage Story texture.
    stalk_hash = ((x + tier * 5) * 37 + tier * 17 + (x // 2) * 13) % 11
    if stalk_hash < 3:
        col = MINO_HI
    elif stalk_hash < 8:
        col = MINO_MID
    elif stalk_hash < 10:
        col = MINO_LOW
    else:
        col = blend_rgb(MINO_LOW, MINO_DARK, 0.42)
    # Occasional dry pale glint on a random vertical blade.
    if (x * 13 + tier * 7) % 19 == 0 and local_y >= 2:
        col = blend_rgb(col, MINO_HI, 0.55)
    # Dark overlap shadow under the uneven tier edge directly above.
    if local_y == 0 and tier > 0:
        col = blend_rgb(col, MINO_DARK, 0.52)
    elif local_y == tier_step - 1:
        col = blend_rgb(col, MINO_HI, 0.16)
    if x == 0 or x == w - 1:
        col = blend_rgb(col, MINO_DARK, 0.18)
    return shift(col, rng.randint(-7, 7))


def paint_hands(
    canvas: list[list[RGBA]], arm: str, cuff_row: int, rng: random.Random
) -> None:
    """Keep exposed wrist/hand skin and flat solid palm untouched by sleeve details."""
    for face in ("east", "north", "west", "south"):
        x0, y0, w, h = skin_face(arm, face, outer=False)
        for ly in range(cuff_row, h):
            for lx in range(w):
                shade = -6 if ly == cuff_row else 0
                paint_pixel(
                    canvas,
                    x0 + lx,
                    y0 + ly,
                    shift(SKIN_BASE, shade + rng.randint(-2, 2)),
                )
    # The hand bottom (palm/end face) must stay one exact flat unmarked color.
    fill_rect(canvas, skin_face(arm, "down", outer=False), SKIN_BASE)


def paint_boots(
    canvas: list[list[RGBA]], leg: str, start_row: int, rng: random.Random
) -> None:
    """Paint traveler-matching leather boots cleanly on the lower segment of each leg."""
    for face in ("east", "north", "west", "south"):
        x0, y0, w, h = skin_face(leg, face, outer=False)
        for ly in range(start_row, h):
            for lx in range(w):
                col = BOOT_DARK if ly >= h - 2 else BOOT_MID
                if face == "north" and ly in (h - 4, h - 3) and 1 <= lx <= w - 2:
                    col = BOOT_LIGHT
                if ly == start_row:
                    col = BOOT_DARK
                paint_pixel(canvas, x0 + lx, y0 + ly, shift(col, rng.randint(-4, 4)))
    fill_rect(canvas, skin_face(leg, "down", outer=False), BOOT_DARK)


def flax_shirt(rng: random.Random) -> Grid:
    """Paint the coarse unbleached flax tunic across torso and arms (mix-match safe)."""
    canvas = blank_canvas(SKIN_SIZE, SKIN_SIZE)

    # Inner torso: woven unbleached linen with laced V-collar and hemp belt.
    for face in ("up", "down", "east", "north", "west", "south"):
        x0, y0, w, h = skin_face("body", face, outer=False)
        for ly in range(h):
            for lx in range(w):
                col = linen(lx, ly, w, h, rng)
                if face == "north":
                    # Modest V-neck opening showing warm skin throat + hemp lace ties.
                    cx = abs(lx - (w - 1) / 2.0)
                    if ly <= 4 and cx < (3.2 - ly * 0.55):
                        col = shift(
                            SKIN_BASE if ly < 3 else SKIN_SHADE, rng.randint(-2, 2)
                        )
                    elif ly in (2, 4) and cx < 1.8:
                        col = HEMP_CORD
                    elif 5 <= ly <= 8 and lx in (7, 8):
                        col = HEMP_CORD if ly % 2 == 1 else LINEN_SEAM
                # Simple hemp sash along waist seam (cleanly meets both trouser sets).
                if face in ("east", "north", "west", "south") and ly in (18, 19):
                    col = shift(
                        HEMP_CORD if ly == 18 else HEMP_DARK, rng.randint(-4, 4)
                    )
                elif face in ("east", "north", "west", "south") and ly >= 20:
                    col = linen(lx, ly, w, h, rng)
                paint_pixel(canvas, x0 + lx, y0 + ly, col)

    # Outer torso: cover traveler's old green collar, buckle and pouch completely!
    for face in ("up", "east", "north", "west", "south"):
        x0, y0, w, h = skin_face("body", face, outer=True)
        for ly in range(h):
            for lx in range(w):
                if face == "up":
                    # Clean folded collar lip matching inner shoulders (leaves neck hole).
                    inner_neck = 4 <= lx <= 11 and 2 <= ly <= 5
                    if inner_neck:
                        continue
                    col = linen(lx, ly, w, h, rng, edge_dark=False)
                elif face == "south":
                    # Only cover traveler's top collar back + soft folded tunic collar.
                    if ly >= 3 and ly < 18:
                        continue
                    col = (
                        linen(lx, ly, w, h, rng)
                        if ly < 3
                        else (
                            shift(
                                HEMP_CORD if ly == 18 else HEMP_DARK,
                                rng.randint(-3, 3),
                            )
                            if ly in (18, 19)
                            else linen(lx, ly, w, h, rng)
                        )
                    )
                elif face == "east":
                    if 16 <= ly <= 21:
                        col = (
                            shift(
                                HEMP_CORD if ly == 18 else HEMP_DARK,
                                rng.randint(-3, 3),
                            )
                            if ly in (18, 19)
                            else linen(lx, ly, w, h, rng)
                        )
                    else:
                        continue
                elif face == "west":
                    if ly in (18, 19):
                        col = shift(
                            HEMP_CORD if ly == 18 else HEMP_DARK, rng.randint(-3, 3)
                        )
                    else:
                        continue
                else:  # north
                    # Replace old collar (0..10), old buckle (16..21) with crisp woven placket & tie!
                    if ly <= 9:
                        cx = abs(lx - (w - 1) / 2.0)
                        if ly <= 4 and cx < (2.8 - ly * 0.5):
                            continue
                        col = linen(lx, ly, w, h, rng)
                        if 1 <= ly <= 7 and abs(cx - 1.8) < 0.8:
                            col = LINEN_SEAM
                    elif ly in (18, 19):
                        # Simple knotted hemp cord tie at center waist.
                        col = shift(
                            HEMP_CORD if ly == 18 else HEMP_DARK, rng.randint(-4, 4)
                        )
                        if lx in (7, 8):
                            col = shift(LINEN_HI, -12)
                    elif 15 <= ly <= 22:
                        col = linen(lx, ly, w, h, rng)
                    else:
                        continue
                paint_pixel(canvas, x0 + lx, y0 + ly, col)

    # Arms: close-up-worthy woven sleeves with turned-back cuffs + bare flat hands.
    for arm in ("right_arm", "left_arm"):
        for face in ("up", "east", "north", "west", "south"):
            x0, y0, w, h = skin_face(arm, face, outer=False)
            end_y = h if face == "up" else 16
            for ly in range(end_y):
                for lx in range(w):
                    col = linen(lx, ly, w, h, rng)
                    # Delicate tonal whip-stitch along side seam (reads clean up close).
                    if face in ("east", "west") and lx == w // 2 and ly % 3 == 0:
                        col = blend_rgb(col, LINEN_SEAM, 0.32)
                    if face != "up" and ly == 15:
                        col = blend_rgb(col, LINEN_SEAM, 0.45)
                    paint_pixel(canvas, x0 + lx, y0 + ly, col)
        paint_hands(canvas, arm, 16, rng)
        # Outer sleeve cuff completely covers traveler's old brown sleeve cuff (fy=12..15).
        for face in ("east", "north", "west", "south"):
            x0, y0, w, h = skin_face(arm, face, outer=True)
            for ly in range(12, 16):
                for lx in range(w):
                    col = blend_rgb(
                        linen(lx, ly, w, h, rng, edge_dark=False),
                        LINEN_HI,
                        0.25 if ly == 12 else 0.0,
                    )
                    if ly == 15:
                        col = blend_rgb(col, LINEN_SEAM, 0.42)
                    elif ly == 13 and lx % 2 == 0:
                        col = blend_rgb(col, HEMP_CORD, 0.32)
                    paint_pixel(canvas, x0 + lx, y0 + ly, col)

    return canvas


def flax_trousers(rng: random.Random) -> Grid:
    """Paint unbleached woven flax trousers covering legs and torso waist hem."""
    canvas = blank_canvas(SKIN_SIZE, SKIN_SIZE)

    # Lower edge of torso (waistband + drawstring) covers traveler's belt/hem cleanly.
    for face in ("east", "north", "west", "south"):
        for outer in (False, True):
            x0, y0, w, h = skin_face("body", face, outer=outer)
            for ly in range(19, h):
                for lx in range(w):
                    if outer and ly == 19 and face != "north":
                        continue
                    if ly == 19:
                        col = shift(HEMP_CORD, rng.randint(-4, 4))
                        if face == "north" and lx in (7, 8):
                            col = LINEN_HI
                    elif ly == 20:
                        col = shift(HEMP_DARK, rng.randint(-4, 4))
                    else:
                        col = linen(lx, ly, w, h, rng)
                    paint_pixel(canvas, x0 + lx, y0 + ly, col)
    fill_rect(canvas, skin_face("body", "down", outer=False), LINEN_LOW)

    # Legs: woven linen down to traveler's leather boots + folded trouser cuffs.
    for leg in ("right_leg", "left_leg"):
        for face in ("up", "east", "north", "west", "south"):
            x0, y0, w, h = skin_face(leg, face, outer=False)
            end_y = h if face == "up" else 16
            for ly in range(end_y):
                for lx in range(w):
                    col = linen(lx, ly, w, h, rng)
                    if face in ("east", "west") and lx == w // 2 and ly % 4 == 0:
                        col = blend_rgb(col, LINEN_SEAM, 0.30)
                    # Subtle darker patch stitch at knee adds handmade warmth.
                    in_patch = face == "north" and 7 <= ly <= 10 and 2 <= lx <= 5
                    if in_patch and (ly in (7, 10) or lx in (2, 5)):
                        col = blend_rgb(col, LINEN_SEAM, 0.35)
                    paint_pixel(canvas, x0 + lx, y0 + ly, col)
        paint_boots(canvas, leg, 16, rng)
        # Outer rolled trouser cuff covers traveler's old boot cuff (fy=13..16).
        for face in ("east", "north", "west", "south"):
            x0, y0, w, h = skin_face(leg, face, outer=True)
            for ly in range(13, 17):
                for lx in range(w):
                    col = linen(lx, ly, w, h, rng, edge_dark=False)
                    if ly == 13:
                        col = blend_rgb(col, LINEN_HI, 0.25)
                    elif ly == 16:
                        col = blend_rgb(col, LINEN_SEAM, 0.45)
                    paint_pixel(canvas, x0 + lx, y0 + ly, col)

    return canvas


def reed_coat(rng: random.Random) -> Grid:
    """Paint a shaggy tiered reed-and-straw rain coat (mino) with ragged drooping hems."""
    canvas = blank_canvas(SKIN_SIZE, SKIN_SIZE)

    # Inner torso: dense overlapping vertical dry-reed tiers bound by dark hemp rope.
    for face in ("up", "down", "east", "north", "west", "south"):
        x0, y0, w, h = skin_face("body", face, outer=False)
        for ly in range(h):
            for lx in range(w):
                col = reed(lx, ly, w, h, rng, tier_step=6)
                if face == "north" and ly <= 3:
                    cx = abs(lx - (w - 1) / 2.0)
                    if cx < (3.4 - ly * 0.65):
                        # Soft V-neck opening under braided shoulder cord.
                        col = shift(
                            SKIN_BASE if ly < 2 else SKIN_SHADE, rng.randint(-2, 2)
                        )
                if face in ("east", "north", "west", "south") and ly in (1, 8, 17):
                    col = shift(HEMP_DARK if ly == 1 else HEMP_CORD, rng.randint(-5, 5))
                paint_pixel(canvas, x0 + lx, y0 + ly, col)

    # Outer torso: full layered shaggy cape with jagged uneven hem hiding traveler's gear.
    for face in ("up", "east", "north", "west", "south"):
        x0, y0, w, h = skin_face("body", face, outer=True)
        for ly in range(h):
            for lx in range(w):
                if face == "up":
                    if 4 <= lx <= 11 and 2 <= ly <= 5:
                        continue
                    col = reed(lx, ly, w, h, rng, tier_step=4)
                    if ly in (0, 7) or lx in (0, 15):
                        col = shift(HEMP_CORD, rng.randint(-5, 5))
                else:
                    # Staggered vertical thatch tips hang past the hem unevenly.
                    gap = (lx * 7 + (3 if face == "south" else 0)) % 5
                    if ly >= 20 and gap in (1, 3):
                        continue
                    if ly >= 22 and gap == 2:
                        continue
                    col = reed(lx, ly, w, h, rng, tier_step=6)
                    if ly in (1, 8, 17):
                        col = shift(
                            HEMP_DARK if ly == 17 else HEMP_CORD, rng.randint(-5, 5)
                        )
                    if (
                        face == "north"
                        and ly <= 3
                        and abs(lx - (w - 1) / 2.0) < (3.1 - ly * 0.65)
                    ):
                        continue
                paint_pixel(canvas, x0 + lx, y0 + ly, col)

    # Arms: tiered reed sleeves with braided cord ties and ragged tips over wrists (1st-person!).
    for arm in ("right_arm", "left_arm"):
        for face in ("up", "east", "north", "west", "south"):
            x0, y0, w, h = skin_face(arm, face, outer=False)
            end_y = h if face == "up" else 16
            for ly in range(end_y):
                for lx in range(w):
                    col = reed(lx, ly, w, h, rng, tier_step=5)
                    if face != "up" and ly in (1, 7, 13):
                        col = shift(
                            HEMP_CORD if ly == 7 else HEMP_DARK, rng.randint(-5, 5)
                        )
                    paint_pixel(canvas, x0 + lx, y0 + ly, col)
        paint_hands(canvas, arm, 16, rng)
        # Outer shaggy straw fringe completely covers old cuff (12..15) and feathers onto wrist.
        for face in ("east", "north", "west", "south"):
            x0, y0, w, h = skin_face(arm, face, outer=True)
            for ly in range(h):
                for lx in range(w):
                    tip_len = 15 + ((lx * 3 + len(face)) % 4)
                    if ly > tip_len:
                        continue
                    # Leave small airy gaps near shoulders so base + shell read layered.
                    if ly in (3, 4, 9) and (lx + ly) % 4 == 0:
                        continue
                    col = reed(lx, ly, w, h, rng, tier_step=5)
                    if ly in (6, 13):
                        col = shift(HEMP_CORD, rng.randint(-5, 5))
                    paint_pixel(canvas, x0 + lx, y0 + ly, col)

    return canvas


def reed_leggings(rng: random.Random) -> Grid:
    """Paint shaggy tiered reed leggings with hemp waist/knee cords and jagged hems."""
    canvas = blank_canvas(SKIN_SIZE, SKIN_SIZE)

    # Lower waist skirt/belt on torso bottom edge (meets both linen shirt and reed coat!).
    for face in ("east", "north", "west", "south"):
        for outer in (False, True):
            x0, y0, w, h = skin_face("body", face, outer=outer)
            for ly in range(19, h):
                for lx in range(w):
                    if outer and ly == 23 and (lx + len(face)) % 3 == 0:
                        continue
                    if ly == 19:
                        col = shift(HEMP_DARK, rng.randint(-4, 4))
                    elif ly == 20:
                        col = shift(HEMP_CORD, rng.randint(-4, 4))
                    else:
                        col = reed(lx, ly, w, h, rng, tier_step=4)
                    paint_pixel(canvas, x0 + lx, y0 + ly, col)
    fill_rect(canvas, skin_face("body", "down", outer=False), MINO_LOW)

    # Legs: two reed-wrapped tiers with hemp knee cords over traveler's leather boots.
    for leg in ("right_leg", "left_leg"):
        for face in ("up", "east", "north", "west", "south"):
            x0, y0, w, h = skin_face(leg, face, outer=False)
            end_y = h if face == "up" else 16
            for ly in range(end_y):
                for lx in range(w):
                    col = reed(lx, ly, w, h, rng, tier_step=6)
                    if face != "up" and ly in (1, 8, 14):
                        col = shift(
                            HEMP_CORD if ly == 8 else HEMP_DARK, rng.randint(-5, 5)
                        )
                    paint_pixel(canvas, x0 + lx, y0 + ly, col)
        paint_boots(canvas, leg, 16, rng)
        # Outer shaggy straw fringe covers traveler's old boot cuff (fy=13..16) with jagged tips.
        for face in ("east", "north", "west", "south"):
            x0, y0, w, h = skin_face(leg, face, outer=True)
            for ly in range(10, 19):
                for lx in range(w):
                    tip_len = 16 + ((lx * 5 + len(face)) % 3)
                    if ly > tip_len:
                        continue
                    if ly < 13 and (lx + ly) % 3 == 0:
                        continue
                    col = reed(lx, ly, w, h, rng, tier_step=5)
                    if ly == 13:
                        col = shift(HEMP_CORD, rng.randint(-4, 4))
                    paint_pixel(canvas, x0 + lx, y0 + ly, col)

    return canvas


def hide_coat(rng: random.Random) -> Grid:
    """Paint rough-stitched cured animal hide coat with fur trim and hemp lacing."""
    canvas = [[(0, 0, 0, 0)] * SKIN_SIZE for _ in range(SKIN_SIZE)]
    hide_hi: RGB = (162, 118, 78)
    hide_mid: RGB = (130, 92, 58)
    hide_low: RGB = (98, 68, 42)
    hide_seam: RGB = (68, 46, 28)
    fur_hi: RGB = (204, 188, 162)
    fur_low: RGB = (146, 128, 102)
    lace: RGB = (190, 168, 124)

    def paint_hide(x: int, y: int, w: int, h: int, *, fur_edge: bool = False) -> RGB:
        """Color one texel of the coat, with tufts of fur along the open edges."""
        if fur_edge:
            tuft = (x * 7 + y * 5) % 3
            return shift(fur_hi if tuft != 0 else fur_low, rng.randint(-8, 8))
        patch = ((x // 2) * 17 + (y // 2) * 13) % 7
        col = hide_hi if patch < 2 else (hide_mid if patch < 5 else hide_low)
        if x in (0, w - 1) or y == h - 1:
            col = blend_rgb(col, hide_seam, 0.35)
        return shift(col, rng.randint(-6, 6))

    # Inner torso with V-neck fur collar and waist lacing.
    for face in ("up", "down", "east", "north", "west", "south"):
        x0, y0, w, h = skin_face("body", face, outer=False)
        for ly in range(h):
            for lx in range(w):
                fur = face in ("east", "north", "west", "south") and (
                    ly <= 1 or ly >= h - 2
                )
                col = paint_hide(lx, ly, w, h, fur_edge=fur)
                if face == "north" and ly <= 4:
                    cx = abs(lx - (w - 1) / 2.0)
                    if cx < (3.0 - ly * 0.6):
                        col = shift(
                            SKIN_BASE if ly < 2 else SKIN_SHADE, rng.randint(-2, 2)
                        )
                if face == "north" and 5 <= ly <= 14 and lx in (7, 8) and ly % 2 == 0:
                    col = shift(lace, rng.randint(-4, 4))
                if face in ("east", "north", "west", "south") and ly in (16, 17):
                    col = shift(hide_seam if ly == 17 else lace, rng.randint(-4, 4))
                paint_pixel(canvas, x0 + lx, y0 + ly, col)

    # Outer torso mantle with ragged hide fringe and shaggy fur shoulder collar.
    for face in ("up", "east", "north", "west", "south"):
        x0, y0, w, h = skin_face("body", face, outer=True)
        for ly in range(h):
            for lx in range(w):
                if face == "up":
                    if 4 <= lx <= 11 and 2 <= ly <= 5:
                        continue
                    col = paint_hide(lx, ly, w, h, fur_edge=True)
                else:
                    gap = (lx * 5 + (2 if face == "south" else 0)) % 4
                    if ly >= 21 and gap == 1:
                        continue
                    if ly >= 23 and gap in (0, 2):
                        continue
                    fur = ly <= 2 or ly >= 19
                    col = paint_hide(lx, ly, w, h, fur_edge=fur)
                    if (
                        face == "north"
                        and ly <= 4
                        and abs(lx - (w - 1) / 2.0) < (2.8 - ly * 0.6)
                    ):
                        continue
                    if ly in (16, 17):
                        col = shift(hide_seam if ly == 17 else lace, rng.randint(-4, 4))
                    # Stitched side seams holding pelt panels together.
                    if face in ("east", "west") and lx in (3, 4) and ly % 3 == 0:
                        col = shift(lace, rng.randint(-5, 5))
                paint_pixel(canvas, x0 + lx, y0 + ly, col)

    # Sleeves: leather forearm wraps with pale fur cuffs and exposed traveler hands.
    for arm in ("right_arm", "left_arm"):
        for face in ("up", "east", "north", "west", "south"):
            x0, y0, w, h = skin_face(arm, face, outer=False)
            end_y = h if face == "up" else 16
            for ly in range(end_y):
                for lx in range(w):
                    fur = face != "up" and (ly <= 1 or ly >= 14)
                    col = paint_hide(lx, ly, w, h, fur_edge=fur)
                    if face != "up" and ly in (8, 9):
                        col = shift(hide_seam if ly == 9 else lace, rng.randint(-4, 4))
                    paint_pixel(canvas, x0 + lx, y0 + ly, col)
        for face in ("east", "north", "west", "south"):
            x0, y0, w, h = skin_face(arm, face, outer=False)
            for ly in range(16, h):
                for lx in range(w):
                    paint_pixel(
                        canvas,
                        x0 + lx,
                        y0 + ly,
                        shift(SKIN_BASE, -6 if ly == 16 else 0),
                    )
        dx, dy, dw, dh = skin_face(arm, "down", outer=False)
        for ly in range(dh):
            for lx in range(dw):
                paint_pixel(canvas, dx + lx, dy + ly, SKIN_BASE)
        for face in ("east", "north", "west", "south"):
            x0, y0, w, h = skin_face(arm, face, outer=True)
            for ly in range(h):
                if ly > 15:
                    continue
                for lx in range(w):
                    if ly <= 1 or ly >= 13:
                        paint_pixel(
                            canvas,
                            x0 + lx,
                            y0 + ly,
                            paint_hide(lx, ly, w, h, fur_edge=True),
                        )
    return canvas


def wooden_armor(rng: random.Random) -> Grid:
    """Paint a split-wood slat cuirass on the torso outer layer only (binary alpha)."""
    canvas = blank_canvas(SKIN_SIZE, SKIN_SIZE)

    for face in ("up", "down", "east", "north", "west", "south"):
        x0, y0, w, h = skin_face("body", face, outer=True)
        for ly in range(h):
            for lx in range(w):
                if face == "up":
                    # Shoulder straps across the sides only; leave central neck hole transparent.
                    in_strap = (2 <= lx <= 4) or (11 <= lx <= 13)
                    if not in_strap:
                        continue
                    col = blend_rgb(
                        CORD_DARK if ly in (0, h - 1) else TIMBER_MID,
                        TIMBER_LIGHT,
                        0.35 if lx in (3, 12) else 0.0,
                    )
                elif face == "down":
                    # Leave underside open so inner garments show naturally.
                    continue
                else:
                    # Slight shaped neckline on front/back; slight curved waist trim at bottom.
                    if face == "north" and ly <= 3 and 5 <= lx <= 10:
                        continue
                    if face == "south" and ly <= 2 and 5 <= lx <= 10:
                        continue
                    if ly >= 20 and (lx in (0, w - 1)):
                        continue
                    # Cord lashings binding the vertical split-wood slats in two horizontal bands.
                    lashing = ly in (6, 7, 15, 16)
                    if lashing:
                        twist = (lx + ly) % 3 != 0
                        col = shift(
                            CORD_LIGHT if twist else CORD_DARK, rng.randint(-5, 5)
                        )
                    else:
                        slat_idx = lx % 4
                        if slat_idx == 0:
                            col = TIMBER_DARK
                        elif slat_idx == 1:
                            col = TIMBER_LIGHT
                        elif slat_idx == 2:
                            col = TIMBER_MID
                        else:
                            col = blend_rgb(TIMBER_MID, TIMBER_DARK, 0.35)
                        # Slight bevel shadow along top/bottom slat edges.
                        if ly in (0, 21) or (ly == 19 and face in ("east", "west")):
                            col = blend_rgb(col, TIMBER_DARK, 0.45)
                        if ly == 22:
                            continue
                paint_pixel(canvas, x0 + lx, y0 + ly, shift(col, rng.randint(-4, 4)))
    return canvas


def build(out: Output) -> None:
    """Collect the clothes and the armor."""
    out.paint(
        f"{TEXTURES}/entity",
        "warm_garment",
        {
            "flax_shirt": flax_shirt,
            "flax_trousers": flax_trousers,
            "reed_coat": reed_coat,
            "reed_leggings": reed_leggings,
        },
    )
    out.paint(
        f"{TEXTURES}/entity",
        "hunting_entity",
        {
            "hide_coat": hide_coat,
        },
    )
    out.paint(
        f"{TEXTURES}/entity",
        "husbandry_entity",
        {
            "wooden_armor": wooden_armor,
        },
    )
