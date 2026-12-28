"""Paint the plants of the base pack and build their models.

Dense plants scatter narrow cards on a jittered ring around the centre of the block, never through it.
Every card has its own heading and shows its own slice of a sheet with many thin blades or stems.
Neighbouring blades differ in tone, and the feet stay light, so a meadow reads as one soft mass.
"""

import math
import random

from canvas import blank_canvas, clear_border, paint_pixel, scale_rgb
from common import Output
from flora.pack import (
    flat_card,
    make_card,
    ring_place,
    save_tex,
    upright,
)

# ---------------------------------------------------------------------------
# Pixel helpers for 32x32 sheets, whose pixels are either opaque or clear
# ---------------------------------------------------------------------------


def gray(v):
    """Return a neutral tone that the climate colour will tint."""
    c = int(max(0, min(255, round(v))))
    return (c, c, c)


def paint_scattered_blades(
    seed, count, h_lo, h_hi, seedheads=0, palette=None, droop=0.0
):
    """Paint `count` separate curving blades, each in a tone of its own that brightens upwards."""
    rng = random.Random(seed)
    img = blank_canvas()
    # Six neutral tones set neighbouring blades apart
    grey_tones = [142, 162, 182, 200, 220, 238]
    xs = [1.5 + (i + rng.uniform(0.18, 0.82)) * (29.0 / count) for i in range(count)]
    # Bright blades stand in front of dark ones.
    items = []
    for k, x in enumerate(xs):
        h = rng.triangular(h_lo, h_hi, (h_lo + h_hi) * 0.54)
        bend = rng.uniform(-0.14, 0.14)
        curve = rng.uniform(-0.008, 0.008)
        w = 2 if (h > 13 and rng.random() < 0.52) else 1
        if palette is None:
            tone = grey_tones[(k * 2 + rng.randrange(0, 2)) % len(grey_tones)]
            base_col = (tone, tone, tone)
        else:
            base_col = palette[(k * 2 + rng.randrange(0, 2)) % len(palette)]
        items.append((sum(base_col), k, x, h, bend, curve, w, base_col))
    items.sort(key=lambda t: t[0])

    # Reserve seedheads for the tallest blades
    tallest = {t[1] for t in sorted(items, key=lambda t: -t[3])[:seedheads]}

    for _, k, x, h, bend, curve, w, base_col in items:
        steps = max(6, round(h))
        last_x, last_y = x, 31.0
        for s in range(steps):
            t = s / max(1, steps - 1)
            cx = x + bend * s + curve * s * s
            cy = 31 - s + droop * (max(0.0, t - 0.62) ** 2.0) * 5.0
            lift = 0.84 + 0.18 * (t**0.85) + (0.06 if s >= steps - 3 else 0.0)
            col = scale_rgb(base_col, lift)
            paint_pixel(img, cx, cy, col)
            if w == 2 and t < 0.62:
                # Shaded side pixel gives subtle cylindrical blade roundness without heaviness
                paint_pixel(img, cx + (1 if bend < 0 else -1), cy, scale_rgb(col, 0.90))
            last_x, last_y = cx, cy
        if k in tallest and last_y >= 3:
            # Feathered staggered grass seed panicle (never a blocky vertical bar)
            scol = scale_rgb(base_col, 1.12)
            for dx, dy, f in [
                (0, 0, 1.0),
                (-1, 1, 0.95),
                (1, 2, 1.0),
                (0, 2, 0.92),
                (-1, 3, 0.90),
                (1, 4, 0.96),
            ]:
                paint_pixel(img, last_x + dx, last_y + dy, scale_rgb(scol, f))
    clear_border(img, left=False, right=False, top=True, bottom=False)
    return img


def climb(bx, tx, ty, curve=1.0):
    """Walk up a slanted stem row by row, with the fraction that lies below."""
    steps = 31 - ty
    for i in range(steps + 1):
        t = i / steps
        yield i, t, bx + (tx - bx) * (t**curve), 31 - steps * t


def draw_tiny_leaf(img, cx, cy, length, angle, pal):
    """Draw one pointed leaf of a few pixels from its stem outwards."""
    ca, sa = math.cos(angle), math.sin(angle)
    pa, psa = -sa, ca
    n = max(3, round(length))
    for i in range(n):
        t = i / max(1, n - 1)
        x = cx + ca * i
        y = cy + sa * i
        c = pal[0] if t < 0.3 else (pal[1] if t < 0.72 else pal[2])
        paint_pixel(img, x, y, c)
        if 0.2 <= t <= 0.78 and length >= 3.2:
            paint_pixel(
                img, x + pa * 0.85, y + psa * 0.85, pal[1] if t < 0.55 else pal[2]
            )
            if length >= 4.4:
                paint_pixel(img, x - pa * 0.85, y - psa * 0.85, pal[0])


def draw_small_head(
    img, cx, cy, radius, p_dark, p_mid, p_hi, eye_col, notched=False, seed=0
):
    """Draw one blossom of three to six pixels with an eye."""
    ri = math.ceil(radius) + 1
    for dy in range(-ri, ri + 1):
        for dx in range(-ri, ri + 1):
            d = math.hypot(dx, dy)
            if d > radius + 0.25:
                continue
            if d <= max(0.7, radius * 0.38):
                paint_pixel(img, cx + dx, cy + dy, eye_col)
            else:
                if (
                    notched
                    and d > radius * 0.65
                    and abs(dx) == abs(dy)
                    and ((dx + dy + seed) % 2 == 0)
                ):
                    continue
                lit = (-dx - dy) / (radius + 0.5)
                col = p_hi if lit > 0.28 else (p_dark if lit < -0.28 else p_mid)
                paint_pixel(img, cx + dx, cy + dy, col)


# ---------------------------------------------------------------------------
# Earthy palettes
# ---------------------------------------------------------------------------

HERB_OLIVE = ((78, 102, 46), (104, 132, 56), (132, 160, 70))
HERB_DARK = ((64, 88, 38), (90, 118, 48), (118, 146, 62))
HERB_PALE = ((96, 120, 56), (126, 152, 72), (156, 178, 92))
STRAW_PAL = [
    (146, 128, 66),
    (168, 148, 76),
    (186, 168, 88),
    (206, 188, 108),
    (158, 146, 76),
    (196, 182, 116),
]
WOOD_DARK = ((78, 58, 40), (106, 82, 56), (134, 106, 74))
WOOD_DEAD = ((116, 100, 80), (146, 128, 104), (176, 158, 132))
SAGE_PAL = ((98, 114, 88), (128, 144, 114), (156, 170, 140))
BERRY_LEAF = ((70, 96, 40), (98, 128, 52), (130, 156, 66))
BERRY_BRONZE = ((118, 80, 44), (148, 100, 54), (176, 126, 70))


# ---------------------------------------------------------------------------
# Grasses
# ---------------------------------------------------------------------------


def make_grass_textures(out: Output):
    """Paint the blade sheets of every grass."""
    save_tex(
        out,
        paint_scattered_blades(301, 16, 9, 20, seedheads=0, droop=0.45),
        "grass_short_a",
    )
    save_tex(
        out,
        paint_scattered_blades(307, 17, 8, 19, seedheads=0, droop=0.50),
        "grass_short_b",
    )
    save_tex(
        out,
        paint_scattered_blades(401, 14, 13, 27, seedheads=1, droop=0.55),
        "grass_medium_a",
    )
    save_tex(
        out,
        paint_scattered_blades(409, 15, 12, 26, seedheads=0, droop=0.65),
        "grass_medium_b",
    )
    save_tex(
        out,
        paint_scattered_blades(501, 13, 18, 30, seedheads=3, droop=0.8),
        "grass_tall_a",
    )
    save_tex(
        out,
        paint_scattered_blades(509, 14, 17, 30, seedheads=2, droop=0.7),
        "grass_tall_b",
    )
    save_tex(
        out,
        paint_scattered_blades(601, 13, 21, 31, seedheads=3, droop=1.0),
        "grass_double",
    )
    # Dry straw keeps its colour in every climate.
    save_tex(
        out,
        paint_scattered_blades(
            701, 14, 18, 30, seedheads=3, palette=STRAW_PAL, droop=1.1
        ),
        "grass_savanna",
    )
    save_tex(
        out,
        paint_scattered_blades(801, 16, 13, 26, seedheads=1, droop=0.95),
        "bunchgrass",
    )


# ---------------------------------------------------------------------------
# Ferns
# ---------------------------------------------------------------------------


def paint_fine_frond(img, x_center, y_bot, y_top, max_span, curve=0.0, tone_shift=0):
    """Draw one fern frond with narrow leaflets on both sides."""
    height = y_bot - y_top
    for y in range(y_top + 1, y_bot + 1):
        t = (y_bot - y) / max(1, height)
        cx = x_center + curve * (t**1.65)
        v = max(148, min(250, 166 + tone_shift + 66 * t))
        paint_pixel(img, cx, y, gray(v))
    y = y_bot - 2
    row = 0
    while y >= y_top + 2:
        t = (y_bot - y) / max(1, height)
        cx = x_center + curve * (t**1.65)
        env = math.sin(math.pi * (t**0.72))
        span = max(1, round(max_span * env))
        for side in (-1, 1):
            oy = 0 if side == -1 else -1
            for s in range(1, span + 1):
                st = s / max(1, span)
                v = max(148, min(252, 168 + tone_shift + 52 * t + 26 * st))
                paint_pixel(img, cx + side * s, y + oy - round(st * 1.2), gray(v))
                if s <= span - 1 and t < 0.65 and row % 2 == 0 and s <= 2:
                    paint_pixel(
                        img,
                        cx + side * s,
                        y + oy - round(st * 1.2) + 1,
                        gray(v - 18),
                    )
        y -= 2 if (row % 2 == 0 or row > 6) else 3
        row += 1
    paint_pixel(img, x_center + curve, y_top + 1, gray(248))


def make_fern_textures(out: Output):
    """Paint the fronds of both ferns."""
    img = blank_canvas()
    paint_fine_frond(img, 7, 31, 1, 5.8, curve=0.5, tone_shift=8)
    paint_fine_frond(img, 23, 31, 4, 4.8, curve=-0.5, tone_shift=-12)
    for c in (0, 15, 16, 31):
        img[:, c, :] = 0
    img[0, :, :] = 0
    save_tex(out, img, "fern")

    img2 = blank_canvas()
    paint_fine_frond(img2, 8, 31, 1, 6.4, curve=0.8, tone_shift=10)
    paint_fine_frond(img2, 23, 31, 2, 5.5, curve=-0.7, tone_shift=-14)
    for c in (0, 15, 16, 31):
        img2[:, c, :] = 0
    img2[0, :, :] = 0
    save_tex(out, img2, "fern_large")


# ---------------------------------------------------------------------------
# Flowers
# ---------------------------------------------------------------------------


def paint_flower_strip_atlas(seed, stems_spec, leaf_pal, head_fn):
    """Paint a row of thin stems with leaves and small heads, from which every card cuts its own slice."""
    rng = random.Random(seed)
    img = blank_canvas()
    for bx, tx, ty, r in stems_spec:
        for i, t, x, y in climb(bx, tx, ty, 1.15):
            paint_pixel(
                img,
                x,
                y,
                leaf_pal[0] if t < 0.25 else (leaf_pal[1] if t < 0.72 else leaf_pal[2]),
            )
            if 0.14 < t < 0.72 and i % 4 == 0:
                ang = rng.choice([-1, 1]) * rng.uniform(0.55, 1.05) - math.pi / 2.0
                draw_tiny_leaf(img, x, y, rng.uniform(2.8, 4.4), ang, leaf_pal)
    for lx in range(3, 29, 4):
        draw_tiny_leaf(
            img, lx, 31, rng.uniform(4.0, 6.2), rng.uniform(-2.2, -0.9), leaf_pal
        )
    # The heads cover the stems.
    for _, tx, ty, r in stems_spec:
        head_fn(img, tx, ty, r)
    clear_border(img, left=False, right=False, top=True, bottom=False)
    return img


def paint_daisy(out: Output):
    """Paint a spray of daisies and two open heads."""
    daisy_stems = [
        (3, 3, 14, 2.3),
        (7, 6, 7, 2.4),
        (11, 12, 11, 2.2),
        (16, 15, 5, 2.6),
        (20, 21, 12, 2.3),
        (24, 25, 6, 2.4),
        (28, 29, 15, 2.1),
        (10, 9, 19, 1.9),
        (22, 23, 18, 1.9),
    ]

    def daisy_head(im, x, y, r):
        """Draw one daisy with a soft golden eye."""
        draw_small_head(
            im,
            x,
            y,
            r,
            (198, 194, 182),
            (238, 234, 222),
            (252, 250, 244),
            (224, 172, 48),
            notched=False,
            seed=x,
        )
        paint_pixel(im, x, y, (228, 178, 52))

    save_tex(
        out,
        paint_flower_strip_atlas(201, daisy_stems, HERB_OLIVE, daisy_head),
        "daisy_spray",
    )

    dc = blank_canvas()
    draw_small_head(
        dc,
        7.5,
        7.5,
        4.4,
        (196, 192, 180),
        (238, 234, 222),
        (252, 250, 244),
        (238, 234, 222),
        notched=True,
        seed=3,
    )
    for dy in (7, 8):
        for dx in (7, 8):
            paint_pixel(
                dc, dx, dy, (228, 176, 48) if (dx + dy) <= 15 else (196, 138, 30)
            )
    draw_small_head(
        dc,
        23.5,
        7.5,
        3.6,
        (188, 184, 172),
        (230, 226, 214),
        (248, 246, 238),
        (230, 226, 214),
        notched=True,
        seed=7,
    )
    for dy in (7, 8):
        for dx in (23, 24):
            paint_pixel(dc, dx, dy, (224, 168, 44) if dx == 23 else (190, 134, 28))
    clear_border(dc, left=True, right=True, top=True, bottom=True)
    save_tex(out, dc, "daisy_cap")


def paint_dandelion(out: Output):
    """Paint dandelions, a toothed leaf and a blowball."""
    # Dandelion, with a toothed leaf and a blowball on the second sheet
    dand_stems = [
        (4, 3, 13, 2.4),
        (10, 9, 7, 2.6),
        (16, 16, 11, 2.4),
        (22, 22, 6, 2.6),
        (27, 28, 14, 2.2),
    ]
    save_tex(
        out,
        paint_flower_strip_atlas(
            211,
            dand_stems,
            HERB_PALE,
            lambda im, x, y, r: draw_small_head(
                im,
                x,
                y,
                r,
                (200, 138, 20),
                (236, 184, 42),
                (252, 222, 82),
                (178, 112, 14),
                seed=x,
            ),
        ),
        "dandelion_spray",
    )

    dcap = blank_canvas()
    draw_small_head(
        dcap,
        7.5,
        7.5,
        4.2,
        (202, 140, 22),
        (238, 186, 44),
        (252, 224, 86),
        (182, 116, 16),
        seed=2,
    )
    draw_small_head(
        dcap,
        23.5,
        7.5,
        4.0,
        (176, 170, 154),
        (224, 218, 206),
        (246, 242, 234),
        (144, 138, 122),
        notched=True,
        seed=5,
    )
    # Jagged basal leaf [0,16,16,32]
    for y in range(18, 32):
        t = (31 - y) / 13.0
        half = (
            1.4
            + 3.0 * math.sin(math.pi * (t**0.75))
            + (1.1 if y % 3 == 1 and 0.15 < t < 0.85 else -0.6)
        )
        for x in range(round(7.5 - half), round(7.5 + half) + 1):
            if 1 <= x <= 14:
                paint_pixel(
                    dcap,
                    x,
                    y,
                    HERB_OLIVE[2]
                    if abs(x - 7.5) < 0.7
                    else (
                        HERB_OLIVE[0] if abs(x - 7.5) > half - 0.8 else HERB_OLIVE[1]
                    ),
                )
    # Blowball stalk [16,16,32,32]
    for y in range(18, 32):
        paint_pixel(dcap, 23, y, HERB_PALE[1])
    paint_pixel(dcap, 22, 18, HERB_PALE[0])
    paint_pixel(dcap, 24, 18, HERB_PALE[2])
    clear_border(dcap, left=True, right=True, top=True, bottom=False)
    save_tex(out, dcap, "dandelion_cap")


def paint_cornflower(out: Output):
    """Paint a spray of cornflowers."""
    corn_stems = [
        (3, 3, 13, 2.2),
        (8, 7, 6, 2.4),
        (12, 13, 10, 2.3),
        (17, 17, 5, 2.5),
        (21, 22, 12, 2.3),
        (26, 27, 7, 2.4),
        (29, 29, 15, 2.0),
        (14, 14, 19, 1.9),
    ]
    save_tex(
        out,
        paint_flower_strip_atlas(
            223,
            corn_stems,
            HERB_PALE,
            lambda im, x, y, r: draw_small_head(
                im,
                x,
                y,
                r,
                (58, 86, 158),
                (90, 124, 200),
                (128, 160, 226),
                (38, 48, 98),
                notched=True,
                seed=x,
            ),
        ),
        "cornflower",
    )


def paint_poppy(out: Output):
    """Paint a spray of poppies."""
    poppy_stems = [
        (4, 3, 12, 2.4),
        (10, 9, 6, 2.6),
        (16, 16, 10, 2.5),
        (22, 22, 5, 2.6),
        (27, 28, 13, 2.2),
        (12, 12, 18, 1.7),
        (24, 25, 19, 1.7),
    ]
    save_tex(
        out,
        paint_flower_strip_atlas(
            239,
            poppy_stems,
            HERB_OLIVE,
            lambda im, x, y, r: draw_small_head(
                im,
                x,
                y,
                r,
                (158, 40, 28),
                (206, 62, 40),
                (232, 96, 60),
                (38, 28, 26),
                seed=x,
            ),
        ),
        "poppy",
    )


def paint_heather(out: Output):
    """Paint woody stems with small mauve bells."""
    rng = random.Random(251)
    h = blank_canvas()
    mauve = ((126, 78, 122), (162, 108, 152), (196, 144, 184))
    for bx in (4, 8, 12, 16, 20, 24, 28):
        tx = bx + rng.uniform(-2.0, 2.0)
        ty = rng.randint(5, 14)
        for i, t, x, y in climb(bx, tx, ty):
            paint_pixel(h, x, y, WOOD_DARK[0] if t < 0.3 else HERB_DARK[1])
            if t < 0.45 and i % 3 == 0:
                draw_tiny_leaf(h, x, y, 2.8, rng.uniform(-2.3, -0.8), HERB_DARK)
            elif t >= 0.40 and i % 2 == 0:
                paint_pixel(h, x - 1, y, mauve[0] if i % 4 == 0 else mauve[1])
                paint_pixel(h, x + 1, y - 0.4, mauve[2] if t > 0.65 else mauve[1])
                paint_pixel(h, x, y, mauve[1])
    clear_border(h, top=True)
    save_tex(out, h, "heather")


def paint_orchid(out: Output):
    """Paint orchids with a few blossoms on each stem."""
    rng = random.Random(263)
    o = blank_canvas()
    pink = ((160, 72, 118), (202, 106, 156), (230, 152, 190))
    for bx in (6, 13, 20, 26):
        draw_tiny_leaf(
            o, bx, 31, rng.uniform(7, 10), rng.uniform(-2.3, -0.8), HERB_OLIVE
        )
        tx = bx + rng.uniform(-2.5, 2.5)
        ty = rng.randint(4, 10)
        for i, t, x, y in climb(bx, tx, ty, 1.1):
            paint_pixel(o, x, y, HERB_OLIVE[1])
            if t >= 0.42 and i % 4 == 0:
                draw_small_head(
                    o,
                    x + (1 if i % 8 == 0 else -1),
                    y,
                    1.9,
                    pink[0],
                    pink[1],
                    pink[2],
                    (224, 192, 92),
                )
    clear_border(o, top=True)
    save_tex(out, o, "orchid")


def paint_lupine(out: Output):
    """Paint the leaves and the spire of a lupine on separate sheets."""
    # Lupine, with its leaves and its spire on separate sheets
    rng = random.Random(277)
    leaf = blank_canvas()
    for cx in (6, 16, 26):
        for ang in (-2.55, -2.15, -1.75, -1.35, -0.95, -0.58):
            draw_tiny_leaf(leaf, cx, 31, rng.uniform(11.5, 16.5), ang, HERB_OLIVE)
    clear_border(leaf, top=True)
    save_tex(out, leaf, "lupine_leaf")

    sp = blank_canvas()
    ind = ((78, 60, 138), (114, 90, 182), (154, 130, 214))
    lip = (208, 196, 224)
    for y in range(16, 32):
        paint_pixel(sp, 15, y, HERB_OLIVE[0] if y > 26 else HERB_OLIVE[1])
        paint_pixel(sp, 16, y, HERB_OLIVE[1] if y > 24 else HERB_OLIVE[2])
    for y in range(2, 18):
        t = (18 - y) / 16.0
        half = max(1, round(3.8 * (1.0 - t * 0.72)))
        for dx in range(-half, half + 1):
            if abs(dx) == half and y % 2 == 0:
                continue
            col = (
                lip
                if (dx == 0 and y % 3 == 0)
                else (ind[2] if dx < 0 else (ind[0] if dx > 1 else ind[1]))
            )
            paint_pixel(sp, 15.5 + dx, y, col)
    clear_border(sp, left=True, right=True, top=True)
    save_tex(out, sp, "lupine_spire")


def paint_cottongrass(out: Output):
    """Paint the blades and the tufts of cottongrass on separate sheets."""
    # Cottongrass, with its blades and its tufts on separate sheets
    save_tex(
        out,
        paint_scattered_blades(289, 13, 14, 26, seedheads=0, droop=0.8),
        "cottongrass_blade",
    )
    ct = blank_canvas()
    for bx, tx, ty in [(5, 4, 10), (13, 12, 5), (20, 21, 9), (27, 28, 12)]:
        for _, _, x, y in climb(bx, tx, ty):
            paint_pixel(ct, x, y, (118, 126, 62))
        draw_small_head(
            ct,
            tx,
            ty,
            2.7,
            (186, 178, 162),
            (228, 224, 212),
            (250, 248, 242),
            (206, 198, 184),
            notched=True,
            seed=tx,
        )
    clear_border(ct, top=True)
    save_tex(out, ct, "cottongrass_tuft")


def make_flower_textures(out: Output):
    """Paint the sprays, heads and leaves of every flower."""
    paint_daisy(out)
    paint_dandelion(out)
    paint_cornflower(out)
    paint_poppy(out)
    paint_heather(out)
    paint_orchid(out)
    paint_lupine(out)
    paint_cottongrass(out)


# ---------------------------------------------------------------------------
# Reeds, cattails, shrubs, lichen, berries and the cactus
# ---------------------------------------------------------------------------


def paint_wetland_blades(out: Output):
    """Paint the blades of reeds and cattails."""
    save_tex(
        out,
        paint_scattered_blades(373, 13, 19, 31, seedheads=0, droop=0.9),
        "reed_blade",
    )
    save_tex(
        out,
        paint_scattered_blades(389, 13, 20, 31, seedheads=0, droop=0.7),
        "cattail_blade",
    )


def paint_reed_plume(out: Output):
    """Paint the plumes of reeds."""
    rp = blank_canvas()
    for bx, tx, ty in [(7, 6, 4), (16, 17, 2), (25, 26, 6)]:
        for i, t, x, y in climb(bx, tx, ty):
            paint_pixel(rp, x, y, STRAW_PAL[0] if t < 0.45 else STRAW_PAL[1])
            if t > 0.68:
                spread = round((1.0 - t) * 7.0 + 1.0)
                for dx in range(-spread, spread + 1):
                    if (dx + i) % 2 == 0:
                        paint_pixel(
                            rp, x + dx, y, STRAW_PAL[3] if t > 0.85 else STRAW_PAL[2]
                        )
    clear_border(rp, top=True)
    save_tex(out, rp, "reed_plume")


def paint_cattail_head(out: Output):
    """Paint the brown heads of cattails below their pale spikes."""
    # Cattail heads below their pale spikes
    h = blank_canvas()
    stem = ((88, 112, 48), (116, 142, 60), (142, 168, 76))
    vel = ((60, 34, 20), (96, 56, 30), (134, 82, 44), (76, 44, 24))
    spk = ((152, 138, 88), (200, 186, 128))
    for xc, ht, hb, st in ((7, 7, 16, 2), (23, 10, 19, 5)):
        for y in range(hb, 32):
            h[y, xc] = (*(stem[1] if y < 26 else stem[0]), 255)
            h[y, xc + 1] = (*(stem[2] if y < 22 else stem[1]), 255)
        for y in range(ht, hb + 1):
            cap = y == ht or y == hb
            for dx in range(-1, 3) if cap else range(-2, 3):
                c = (
                    vel[0]
                    if dx <= -2
                    else (
                        vel[3]
                        if dx >= 2
                        else (
                            vel[2]
                            if (dx in (0, 1) and ht + 1 <= y <= hb - 2 and y % 3 != 0)
                            else vel[1]
                        )
                    )
                )
                h[y, xc + dx] = (*c, 255)
        for y in range(st, ht):
            h[y, xc] = (*(spk[1] if y <= st + 2 else spk[0]), 255)
            if y >= st + 1:
                h[y, xc + 1] = (*(spk[0] if y == ht - 1 else spk[1]), 255)
    for col in (0, 15, 16, 31):
        h[:, col, :] = 0
    h[0, :, :] = 0
    save_tex(out, h, "cattail_head")


def paint_lichen(out: Output):
    """Paint overlapping patches of lichen from above."""
    rng = random.Random(307)
    li = blank_canvas()
    pal = ((126, 138, 108), (158, 170, 138), (190, 198, 168))
    for _ in range(9):
        cx, cy, r = rng.uniform(8, 24), rng.uniform(8, 24), rng.uniform(3.2, 5.2)
        for dy in range(-6, 7):
            for dx in range(-6, 7):
                d = math.hypot(dx, dy)
                if d <= r * (1.0 + 0.22 * math.sin(math.atan2(dy, dx) * 5.0 + cx)):
                    paint_pixel(
                        li,
                        cx + dx,
                        cy + dy,
                        pal[0]
                        if d > r * 0.72
                        else (pal[2] if (-dx - dy) > 1 else pal[1]),
                    )
    clear_border(li, left=True, right=True, top=True, bottom=True)
    save_tex(out, li, "lichen")


def paint_sagebrush(out: Output):
    """Paint crooked stems with silvery leaves."""
    rng = random.Random(317)
    sb = blank_canvas()
    for bx in (5, 10, 16, 22, 27):
        tx = bx + rng.uniform(-3.0, 3.0)
        ty = rng.randint(5, 12)
        for i, t, x, y in climb(bx, tx, ty):
            x += math.sin(t * 4.5 + bx) * 0.8
            paint_pixel(sb, x, y, WOOD_DEAD[0] if t < 0.45 else WOOD_DEAD[1])
            if t > 0.25 and i % 2 == 0:
                draw_tiny_leaf(
                    sb, x, y, rng.uniform(3.4, 5.2), rng.uniform(-2.7, -0.4), SAGE_PAL
                )
    for _ in range(28):
        draw_tiny_leaf(
            sb,
            rng.uniform(4, 28),
            rng.uniform(6, 21),
            rng.uniform(3.2, 4.8),
            rng.uniform(-2.8, -0.3),
            SAGE_PAL,
        )
    clear_border(sb, top=True)
    save_tex(out, sb, "sagebrush")


def paint_dwarf_shrub(out: Output):
    """Paint a low shrub in neutral tones."""
    rng = random.Random(331)
    sd = blank_canvas()
    for bx in (5, 10, 16, 22, 27):
        tx = bx + rng.uniform(-3.0, 3.0)
        ty = rng.randint(6, 13)
        for i, t, x, y in climb(bx, tx, ty):
            paint_pixel(sd, x, y, gray(158))
            if t > 0.18 and i % 2 == 0:
                draw_tiny_leaf(
                    sd,
                    x,
                    y,
                    rng.uniform(3.6, 5.4),
                    rng.uniform(-2.8, -0.3),
                    (gray(172), gray(208), gray(246)),
                )
    for _ in range(26):
        draw_tiny_leaf(
            sd,
            rng.uniform(4, 28),
            rng.uniform(7, 23),
            rng.uniform(3.2, 4.6),
            rng.uniform(-math.pi, math.pi),
            (gray(176), gray(212), gray(246)),
        )
    clear_border(sd, top=True)
    save_tex(out, sd, "shrub_dwarf")


def paint_dead_bush(out: Output):
    """Paint bare forked twigs."""
    db = blank_canvas()

    def draw_twig(x0, y0, x1, y1, c0, c1):
        """Draw a crooked twig that keeps forking."""
        steps = max(4, int(math.hypot(x1 - x0, y1 - y0) * 1.4))
        for i in range(steps + 1):
            t = i / steps
            x = x0 + (x1 - x0) * t + math.sin(t * 4.5 + x1) * 0.5
            y = y0 + (y1 - y0) * t
            paint_pixel(db, x, y, c0 if t < 0.5 else c1)

    # Forked stems
    draw_twig(15, 31, 13, 18, WOOD_DEAD[0], WOOD_DEAD[1])
    draw_twig(13, 18, 4, 7, WOOD_DEAD[1], WOOD_DEAD[2])
    draw_twig(13, 18, 12, 6, WOOD_DEAD[1], WOOD_DEAD[2])
    draw_twig(8, 12, 3, 16, WOOD_DEAD[1], WOOD_DEAD[2])
    draw_twig(16, 31, 19, 17, WOOD_DEAD[0], WOOD_DEAD[1])
    draw_twig(19, 17, 28, 8, WOOD_DEAD[1], WOOD_DEAD[2])
    draw_twig(19, 17, 21, 5, WOOD_DEAD[1], WOOD_DEAD[2])
    draw_twig(24, 12, 29, 17, WOOD_DEAD[1], WOOD_DEAD[2])
    draw_twig(14, 24, 6, 19, WOOD_DEAD[0], WOOD_DEAD[2])
    draw_twig(18, 25, 26, 21, WOOD_DEAD[0], WOOD_DEAD[2])
    clear_border(db, top=True)
    save_tex(out, db, "dead_bush")


def paint_cactus_spines(out: Output):
    """Paint a fringe of spines along both edges."""
    # A fringe of cactus spines along both edges
    sp = blank_canvas()
    sc = ((172, 156, 118), (212, 198, 160), (242, 234, 204))
    for ay in (4, 11, 18, 25, 30):
        for side, ax in ((-1, 1), (1, 30)):
            paint_pixel(sp, ax, ay, sc[0])
            paint_pixel(sp, ax - side, ay - 1, sc[1])
            paint_pixel(sp, ax - side * 2, ay - 2, sc[2])
            paint_pixel(sp, ax - side, ay + 1, sc[1])
            paint_pixel(sp, ax - side * 2, ay + 2, sc[2])
            paint_pixel(sp, ax - side, ay, sc[2])
            paint_pixel(sp, ax + side, ay, sc[2])
    for ay in (8, 15, 22, 28):
        paint_pixel(sp, 15, ay, sc[0])
        paint_pixel(sp, 16, ay - 1, sc[2])
        paint_pixel(sp, 14, ay - 1, sc[1])
        paint_pixel(sp, 17, ay + 1, sc[2])
    save_tex(out, sp, "cactus_spine")


def paint_lily_pad(out: Output):
    """Paint a pad from above and its bud."""
    # Lily pad and its bud
    lp = blank_canvas()
    for y in range(1, 31):
        for x in range(1, 31):
            dx, dy = x - 15.5, y - 15.5
            d = math.hypot(dx, dy)
            ang = math.atan2(dy, dx)
            if abs(ang) < 0.36 and d > 2.2:
                continue
            r = 12.8 + 0.55 * math.sin(ang * 7.0)
            if d <= r:
                vein = abs(math.sin(ang * 4.5)) < 0.1 and 2.0 < d < r - 1.5
                paint_pixel(
                    lp,
                    x,
                    y,
                    gray(
                        178
                        if d > r - 1.6
                        else (232 if vein else (210 if (-dx - dy) > 0 else 192))
                    ),
                )
    clear_border(lp, left=True, right=True, top=True, bottom=True)
    save_tex(out, lp, "lily_pad")

    lb = blank_canvas()
    draw_small_head(
        lb,
        15.5,
        15.5,
        5.2,
        (206, 178, 182),
        (242, 224, 222),
        (252, 248, 242),
        (222, 184, 72),
        notched=True,
        seed=3,
    )
    clear_border(lb, left=True, right=True, top=True, bottom=True)
    save_tex(out, lb, "lily_bud")


def paint_blueberry(out: Output):
    """Paint the leaves of a blueberry bush, with and without berries."""
    rng = random.Random(401)
    bl = blank_canvas()
    for bx, tx, ty in [(7, 5, 11), (13, 12, 6), (19, 20, 6), (25, 27, 11)]:
        for _, t, x, y in climb(bx, tx, ty):
            paint_pixel(bl, x, y, WOOD_DARK[0] if t < 0.5 else WOOD_DARK[1])
    for _ in range(96):
        cx = rng.uniform(3, 29)
        cy = rng.uniform(3, 29)
        if math.hypot((cx - 15.5) / 14.5, (cy - 17.5) / 15.5) > 1.05:
            continue
        pal = BERRY_BRONZE if rng.random() < 0.14 else BERRY_LEAF
        draw_tiny_leaf(
            bl, cx, cy, rng.uniform(3.2, 4.8), rng.uniform(-math.pi, math.pi), pal
        )
    clear_border(bl, top=True)
    save_tex(out, bl, "blueberry_leaf")

    # The ripe bush shows the same leaves with berries on them.
    bl_ripe = bl.copy()
    bd, bm, bh = (30, 38, 86), (66, 82, 152), (136, 158, 232)
    for sx, sy in [
        (7, 10),
        (13, 6),
        (20, 8),
        (25, 13),
        (8, 18),
        (15, 15),
        (22, 19),
        (12, 24),
        (20, 25),
    ]:
        for ox, oy in ((0, 0), (2, 1), (-1, 2)):
            x, y = sx + ox, sy + oy
            paint_pixel(bl_ripe, x, y, bd)
            paint_pixel(bl_ripe, x + 1, y, bm)
            paint_pixel(bl_ripe, x, y - 1, bm)
            paint_pixel(bl_ripe, x + 1, y - 1, bh)
    clear_border(bl_ripe, top=True)
    save_tex(out, bl_ripe, "blueberry_leaf_ripe")


def make_wetland_and_shrub_textures(out: Output):
    """Paint reeds, bushes, water plants and lichen."""
    paint_wetland_blades(out)
    paint_reed_plume(out)
    paint_cattail_head(out)
    paint_lichen(out)
    paint_sagebrush(out)
    paint_dwarf_shrub(out)
    paint_dead_bush(out)
    paint_cactus_spines(out)
    paint_lily_pad(out)
    paint_blueberry(out)


# ---------------------------------------------------------------------------
# Models
# ---------------------------------------------------------------------------


def stalk(texture, x, z, width, height, uv, lean, yaw, shade):
    """Cross two cards into one thick stalk."""
    return [
        upright(texture, x, z, width, height, uv, (lean, turn, 0), shade=shade)
        for turn in (yaw, yaw + 90)
    ]


def scatter(
    texture,
    n,
    width,
    height,
    seed,
    ring,
    lean=13,
    tint=False,
    shade=(0.86, 1.0),
    pixels=None,
):
    """Stand `n` cards on a jittered ring, each with its own heading and slice of the sheet."""
    rng = random.Random(seed)
    cards = []
    start = rng.random() * 360.0
    pixels = pixels or min(32, round(width * 2))
    for i in range(n):
        x, z, _ = ring_place(rng, start + 360.0 * i / n, 22, ring)
        left = rng.randrange(0, max(1, 32 - pixels + 1))
        yaw = rng.uniform(0, 180)
        tilt = rng.uniform(-lean, lean)
        cards.append(
            upright(
                texture,
                x,
                z,
                width,
                height * rng.uniform(0.86, 1.12),
                (left, 0, min(32, left + pixels), 32),
                (tilt, yaw, 0),
                tint,
                shade,
            )
        )
    return cards


def scatter_fronds(texture, n, width, height, seed, ring, pitch, uv, tint=True):
    """Spread `n` fronds outwards from a small ring of roots."""
    rng = random.Random(seed)
    cards = []
    start = rng.random() * 360.0
    for i in range(n):
        yaw = start + 360.0 * i / n + rng.uniform(-16, 16)
        radius = rng.uniform(*ring)
        angle = math.radians(yaw)
        tall = height * rng.uniform(0.88, 1.08)
        cards.append(
            upright(
                texture,
                8.0 + math.sin(angle) * radius,
                8.0 + math.cos(angle) * radius,
                width,
                tall,
                uv,
                (rng.uniform(*pitch), yaw, rng.uniform(-4, 4)),
                tint,
                (0.84, 1.0),
            )
        )
    return cards


# Plants that are one ring of cards: their sheets, which the variants use in turn, the number of
# variants, a seed and the options of `scatter`
RINGS = {
    "grass-short": (
        ("grass_short_a", "grass_short_b"),
        4,
        100,
        {"n": 4, "width": 11.0, "height": 16.0, "ring": (2.6, 6.2), "tint": True},
    ),
    "grass-medium": (
        ("grass_medium_a", "grass_medium_b"),
        4,
        200,
        {"n": 4, "width": 10.5, "height": 16.5, "ring": (2.6, 6.4), "tint": True},
    ),
    "grass-tall": (
        ("grass_tall_a", "grass_tall_b"),
        4,
        300,
        {"n": 6, "width": 9.5, "height": 20.5, "ring": (2.6, 6.4), "tint": True},
    ),
    "grass-double": (
        ("grass_double",),
        2,
        400,
        {"n": 6, "width": 10.0, "height": 30.5, "ring": (2.6, 6.4), "tint": True},
    ),
    "grass-savanna": (
        ("grass_savanna",),
        2,
        500,
        {"n": 4, "width": 11.0, "height": 31.0, "ring": (2.6, 6.2)},
    ),
    "bunchgrass": (
        ("bunchgrass",),
        2,
        600,
        {
            "n": 4,
            "width": 11.0,
            "height": 14.5,
            "ring": (1.8, 4.2),
            "lean": 22,
            "tint": True,
        },
    ),
    "cornflower": (
        ("cornflower",),
        3,
        1100,
        {
            "n": 8,
            "width": 10.0,
            "height": 14.2,
            "ring": (2.2, 5.4),
            "lean": 15,
            "pixels": 20,
        },
    ),
    "poppy": (
        ("poppy",),
        3,
        1200,
        {
            "n": 8,
            "width": 10.0,
            "height": 14.5,
            "ring": (2.2, 5.2),
            "lean": 15,
            "pixels": 20,
        },
    ),
    "heather": (
        ("heather",),
        2,
        1300,
        {
            "n": 8,
            "width": 10.2,
            "height": 11.0,
            "ring": (2.2, 5.2),
            "lean": 18,
            "pixels": 20,
        },
    ),
    "orchid": (
        ("orchid",),
        2,
        1400,
        {
            "n": 7,
            "width": 10.0,
            "height": 15.5,
            "ring": (2.0, 4.8),
            "lean": 15,
            "pixels": 20,
        },
    ),
    "sagebrush": (
        ("sagebrush",),
        2,
        1700,
        {
            "n": 9,
            "width": 11.5,
            "height": 12.6,
            "ring": (2.0, 5.2),
            "lean": 26,
            "pixels": 24,
        },
    ),
    "shrub-dwarf": (
        ("shrub_dwarf",),
        2,
        1800,
        {
            "n": 9,
            "width": 12.0,
            "height": 11.8,
            "ring": (2.0, 5.2),
            "lean": 26,
            "tint": True,
            "pixels": 24,
        },
    ),
    "dead-bush": (
        ("dead_bush",),
        2,
        1900,
        {
            "n": 8,
            "width": 11.5,
            "height": 14.5,
            "ring": (1.8, 4.6),
            "lean": 22,
            "pixels": 24,
        },
    ),
}


def build_models(out: Output):
    """Arrange the cards of every variant."""
    sheet = (0, 0, 32, 32)
    for name, (textures, variants, seed, options) in RINGS.items():
        for v in range(1, variants + 1):
            texture = textures[(v - 1) % len(textures)]
            out.model(
                f"{name}-{v}",
                {"sheet": f"plant/{texture}"},
                scatter("sheet", seed=seed + v * 17, **options),
            )

    # Ferns cover forest floors, so a few outer and inner fronds have to do.
    outer, inner = (0, 0, 16, 32), (16, 0, 32, 32)
    for v in range(1, 4):
        out.model(
            f"fern-{v}",
            {"fronds": "plant/fern"},
            scatter_fronds(
                "fronds", 5, 8.8, 17.5, 700 + v * 17, (1.6, 3.0), (52, 66), outer
            )
            + scatter_fronds(
                "fronds", 2, 7.6, 13.5, 750 + v * 17, (1.0, 2.2), (20, 38), inner
            ),
        )
    for v in range(1, 3):
        out.model(
            f"fern-large-{v}",
            {"fronds": "plant/fern_large"},
            scatter_fronds(
                "fronds", 6, 10.2, 27.0, 800 + v * 17, (2.0, 3.8), (46, 64), outer
            )
            + scatter_fronds(
                "fronds", 3, 9.0, 22.0, 850 + v * 17, (1.2, 2.6), (18, 36), inner
            ),
        )

    # Small flowers carry a few open heads on top of their stems.
    left_cap, right_cap = (0, 0, 16, 16), (16, 0, 32, 16)
    for v in range(1, 4):
        cards = scatter("stems", 7, 10.5, 14.2, 910 + v * 19, (2.2, 5.2), 16, pixels=20)
        rng = random.Random(900 + v * 19)
        for _ in range(3):
            x, y, z = (
                8 + rng.uniform(-4.6, 4.6),
                rng.uniform(9.5, 13.5),
                8 + rng.uniform(-4.6, 4.6),
            )
            cap = left_cap if rng.random() < 0.6 else right_cap
            cards.append(
                flat_card(
                    "caps",
                    x,
                    y,
                    z,
                    3.4,
                    cap,
                    (rng.uniform(10, 26), rng.uniform(0, 360), 0),
                )
            )
        out.model(
            f"daisy-{v}",
            {"stems": "plant/daisy_spray", "caps": "plant/daisy_cap"},
            cards,
        )
    for v in range(1, 4):
        cards = scatter_fronds(
            "caps",
            4,
            6.4,
            7.8,
            1000 + v * 13,
            (1.4, 2.8),
            (68, 76),
            (0, 16, 16, 32),
            tint=False,
        )
        cards += scatter(
            "stems", 4, 10.5, 10.6, 1020 + v * 13, (1.8, 4.0), 14, pixels=20
        )
        cards.append(
            flat_card(
                "caps",
                6.2 + v * 0.7,
                9.2,
                8.6 - v * 0.5,
                3.6,
                left_cap,
                (16, 35 * v, 0),
                shade=(0.95, 1.0),
            )
        )
        # The last variant shows a blowball instead of a second flower.
        height, cap = (10.8, right_cap) if v == 3 else (7.8, left_cap)
        cards.append(
            flat_card(
                "caps",
                9.8 - v * 0.5,
                height,
                7.0 + v * 0.6,
                3.6,
                cap,
                (20, 140 + v * 25, 0),
                shade=(0.95, 1.0),
            )
        )
        out.model(
            f"dandelion-{v}",
            {"stems": "plant/dandelion_spray", "caps": "plant/dandelion_cap"},
            cards,
        )
    for v in range(1, 3):
        cards = scatter(
            "leaves", 6, 11.0, 16.0, 1500 + v * 17, (2.0, 4.8), 18, pixels=22
        )
        for x, z, height, lean, yaw in (
            (5.8, 7.2, 28.0 + v * 1.5, 7, 18),
            (10.2, 6.4, 26.5 + v * 2, 9, 125),
            (8.2, 10.6, 24.0, 8, 242),
        ):
            cards += stalk(
                "spires", x, z, 7.2, height, (8, 0, 24, 32), lean, yaw, (0.86, 1.0)
            )
        out.model(
            f"lupine-{v}",
            {"leaves": "plant/lupine_leaf", "spires": "plant/lupine_spire"},
            cards,
        )
    for v in range(1, 3):
        cards = scatter("blades", 5, 9.5, 16.5, 1600 + v * 17, (2.4, 5.6), tint=True)
        cards += scatter(
            "tufts", 4, 9.5, 18.0, 1650 + v * 17, (2.0, 4.6), 12, pixels=20
        )
        out.model(
            f"cottongrass-{v}",
            {"blades": "plant/cottongrass_blade", "tufts": "plant/cottongrass_tuft"},
            cards,
        )

    # Lichen lies on the ground in thin layers.
    for v in range(1, 3):
        out.model(
            f"lichen-{v}",
            {"mat": "plant/lichen"},
            [
                flat_card(
                    "mat",
                    7.8,
                    0.35,
                    8.2,
                    12.0,
                    sheet,
                    (0, v * 37, 0),
                    shade=(0.92, 1.0),
                ),
                flat_card(
                    "mat",
                    5.6,
                    0.65,
                    9.8,
                    9.5,
                    sheet,
                    (0, 75 + v * 25, 0),
                    shade=(0.96, 1.0),
                ),
                flat_card("mat", 10.6, 0.55, 5.8, 9.0, sheet, (0, 195 + v * 20, 0)),
            ],
        )

    # Fringes of spines float closely in front of the four sides of the cactus.
    out.model(
        "cactus-1",
        {"spines": "plant/cactus_spine"},
        [
            make_card(
                "spines",
                (0.4, 0, z),
                (15.6, 16, z),
                sheet,
                (8, 0, 8),
                (0, yaw, 0),
                False,
                (0.9, 1.0),
            )
            for yaw in (0, 90)
            for z in (15.2, 0.8)
        ],
    )

    # Wetland plants
    for v in range(1, 3):
        cards = scatter("blades", 9, 10.0, 30.5, 2000 + v * 17, (2.4, 5.8), tint=True)
        cards += scatter(
            "plumes", 3, 10.0, 33.0, 2050 + v * 17, (2.0, 4.4), 10, pixels=20
        )
        out.model(
            f"reed-{v}",
            {"blades": "plant/reed_blade", "plumes": "plant/reed_plume"},
            cards,
        )
    for v in range(1, 3):
        cards = scatter("blades", 8, 10.2, 29.5, 2100 + v * 17, (2.4, 5.8), tint=True)
        for x, z, height, uv, lean, yaw in (
            (5.8, 7.2, 33.5, (0, 0, 16, 32), 5, 16 + v * 22),
            (10.0, 6.2, 30.5, (16, 0, 32, 32), 6, 134 + v * 18),
            (8.6, 10.4, 27.5, (0, 0, 16, 32), 7, 250 + v * 20),
        ):
            cards += stalk("heads", x, z, 7.6, height, uv, lean, yaw, (0.88, 1.0))
        out.model(
            f"cattail-{v}",
            {"blades": "plant/cattail_blade", "heads": "plant/cattail_head"},
            cards,
        )
    out.model(
        "lily-pad-1",
        {"pad": "plant/lily_pad"},
        [flat_card("pad", 8, 1.0, 8, 14.0, sheet, (0, 0, 0), True)],
    )
    out.model(
        "lily-pad-2",
        {"pad": "plant/lily_pad", "bud": "plant/lily_bud"},
        [
            flat_card("pad", 8, 1.0, 8, 14.5, sheet, (0, 40, 0), True),
            flat_card("bud", 6.5, 1.4, 7.2, 5.0, sheet, (10, 18, 0), shade=(0.96, 1.0)),
            flat_card(
                "bud", 6.5, 1.6, 7.2, 5.0, sheet, (-10, 108, 0), shade=(0.96, 1.0)
            ),
        ],
    )

    # Both states of a blueberry bush share their cards, so ripening moves no leaf.
    for v in range(1, 4):
        cards = scatter(
            "leaves",
            7,
            13.8,
            14.8,
            2200 + v * 19,
            (2.0, 4.8),
            22,
            shade=(0.84, 1.0),
            pixels=28,
        )
        cards.append(
            flat_card("leaves", 7.6, 12.6, 8.2, 13.5, sheet, (10, 22 + v * 31, 0))
        )
        cards.append(
            flat_card(
                "leaves",
                8.4,
                9.8,
                7.6,
                14.2,
                sheet,
                (-10, 112 + v * 19, 0),
                shade=(0.90, 1.0),
            )
        )
        out.model(
            f"berry-bush-blueberry-{v}", {"leaves": "plant/blueberry_leaf"}, cards
        )
        out.model(
            f"berry-bush-blueberry-ripe-{v}",
            {"leaves": "plant/blueberry_leaf_ripe"},
            cards,
        )


def build(out: Output) -> None:
    """Rebuild every plant texture and model in place."""
    make_grass_textures(out)
    make_fern_textures(out)
    make_flower_textures(out)
    make_wetland_and_shrub_textures(out)
    build_models(out)
