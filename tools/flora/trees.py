#!/usr/bin/env -S uv run python
"""Paint the leaves, bark and hanging plants of the base pack and build their models.

Leaves at the surface of a crown are balls of clumps and sprays that face in all directions. The
opaque core texture only closes the inside of a crown. Eight species differ in leaf shape, rhythm and
tone. Leaves stay neutral grey, because the climate colours tint them.
"""

import math
import random

import numpy as np
from pack import PACK, make_card, write_model
from PIL import Image

N = 32


def clamp(v, lo=0, hi=255):
    """Round into the byte range."""
    return max(lo, min(hi, round(v)))


def to_euler(mat):
    """Return the angles about X, Y and Z of a rotation that rolls, then pitches, then turns."""
    x = math.asin(max(-1.0, min(1.0, -mat[1, 2])))
    if abs(math.cos(x)) > 1e-6:
        y = math.atan2(mat[0, 2], mat[2, 2])
        z = math.atan2(mat[1, 0], mat[1, 1])
    else:
        y = math.atan2(-mat[2, 0], mat[0, 0])
        z = 0.0
    return [round(math.degrees(v), 3) for v in (x, y, z)]


def grey(v):
    """Return an opaque neutral tone."""
    c = clamp(v, 34, 250)
    return (c, c, c, 255)


def target(x, y, wrap):
    """Wrap a core texel around the sheet, or reject one on the clear rim of a card."""
    if wrap:
        return x % N, y % N
    return (x, y) if 0 < x < N - 1 and 0 < y < N - 1 else None


def stamp_sprite(px, x0, y0, grid, tone, rng, wrap=False, tip_boost=18, dark_drop=26):
    """Stamp an ASCII leaf sprite: '1'=body, '2'=dark rib/edge, '3'=lit tip, '4'=stem."""
    for j, row in enumerate(grid):
        for i, ch in enumerate(row):
            if ch == ".":
                continue
            at = target(x0 + i, y0 + j, wrap)
            if at is None:
                continue
            if ch == "1":
                v = tone + rng.randint(-5, 5)
            elif ch == "2":
                v = tone - dark_drop + rng.randint(-4, 4)
            elif ch == "3":
                v = tone + tip_boost + rng.randint(-4, 4)
            elif ch == "4":
                v = tone - 40 + rng.randint(-3, 3)
            else:
                continue
            px[at] = grey(v)


def rot_sprite(grid, k):
    """Turn a small sprite clockwise by quarter turns."""
    return ["".join(row) for row in np.rot90([list(row) for row in grid], -k)]


def canvas(seed, shade=None, jitter=0):
    """Start a sheet with its own random numbers, clear or filled with slightly uneven shade."""
    rng = random.Random(seed)
    im = Image.new("RGBA", (N, N))
    px = im.load()
    assert px is not None  # A new image always has pixel access
    if shade is not None:
        for y in range(N):
            for x in range(N):
                px[x, y] = grey(shade + rng.randint(-jitter, jitter))
    return rng, im, px


def draw_line(px, x0, y0, x1, y1, color_fn, wrap=False):
    """Draw a line whose colour depends on the way along it."""
    steps = max(1, int(max(abs(x1 - x0), abs(y1 - y0)) * 1.5))
    for s in range(steps + 1):
        t = s / steps
        at = target(round(x0 + (x1 - x0) * t), round(y0 + (y1 - y0) * t), wrap)
        if at is not None:
            px[at] = color_fn(t)


def value_noise(rng, period_x, period_y=None):
    """Return seamless value noise on [0, 1] with its own period on each axis."""
    period_y = period_y or period_x
    grid = [[rng.random() for _ in range(period_x)] for _ in range(period_y)]
    out = np.zeros((N, N), dtype=float)
    for y in range(N):
        fy = (y / N) * period_y
        y0 = math.floor(fy) % period_y
        y1 = (y0 + 1) % period_y
        ty = fy - math.floor(fy)
        ty = ty * ty * (3 - 2 * ty)
        for x in range(N):
            fx = (x / N) * period_x
            x0 = math.floor(fx) % period_x
            x1 = (x0 + 1) % period_x
            tx = fx - math.floor(fx)
            tx = tx * tx * (3 - 2 * tx)
            a = grid[y0][x0] * (1 - tx) + grid[y0][x1] * tx
            b = grid[y1][x0] * (1 - tx) + grid[y1][x1] * tx
            out[y, x] = a * (1 - ty) + b * ty
    return out


def voronoi_plates(rng, n_pts, sx=1.0, sy=1.0, warp_amp=1.0, warp_period=8):
    """Return the distance to the next fissure and the tint of the plate for every pixel."""
    n_warp = value_noise(rng, warp_period)
    n_warp2 = value_noise(rng, warp_period)
    pts = [
        (rng.uniform(0, N), rng.uniform(0, N), rng.uniform(-0.22, 0.22))
        for _ in range(n_pts)
    ]
    gap = np.zeros((N, N), dtype=float)
    tint = np.zeros((N, N), dtype=float)
    for y in range(N):
        for x in range(N):
            wx = (x + (n_warp[y, x] - 0.5) * warp_amp * 2.2) % N
            wy = (y + (n_warp2[y, x] - 0.5) * warp_amp * 2.2) % N
            best1, best2, t1 = 1e9, 1e9, 0.0
            for px0, py0, pt in pts:
                dx = abs(wx - px0)
                dx = min(dx, N - dx) * sx
                dy = abs(wy - py0)
                dy = min(dy, N - dy) * sy
                d = math.hypot(dx, dy)
                if d < best1:
                    best2 = best1
                    best1 = d
                    t1 = pt
                elif d < best2:
                    best2 = d
            gap[y, x] = best2 - best1
            tint[y, x] = t1
    return gap, tint


def spread_centers_for_sheet(rng, count, margin=3):
    """Scatter positions over the whole sheet, mostly around fixed anchors."""
    pts = []
    anchors = [
        (16, 16),
        (9, 9),
        (22, 9),
        (9, 22),
        (22, 22),
        (16, 6),
        (16, 26),
        (6, 16),
        (26, 16),
        (5, 6),
        (26, 6),
        (5, 25),
        (26, 25),
    ]
    for _ in range(count):
        if rng.random() < 0.72:
            ax, ay = rng.choice(anchors)
            x = ax + rng.randint(-4, 4)
            y = ay + rng.randint(-4, 4)
        else:
            x = rng.randint(margin, N - margin - 1)
            y = rng.randint(margin, N - margin - 1)
        pts.append((max(1, min(N - 2, x)), max(1, min(N - 2, y))))
    return pts


# Leaf textures

OAK_LOBE_A = [
    "..3..",
    ".313.",
    "11211",
    ".121.",
    "11211",
    "..2..",
]
OAK_LOBE_B = [
    ".33.",
    "3113",
    "1221",
    ".121",
    "..2.",
]
OAK_SMALL = [
    ".3.",
    "311",
    "121",
    ".2.",
]

BIRCH_LEAF_A = [
    "..3.",
    ".31.",
    "1121",
    ".12.",
    "..4.",
]
BIRCH_LEAF_B = [
    ".3.",
    "311",
    "121",
    ".2.",
]
BIRCH_TINY = [
    ".3.",
    "121",
    ".2.",
]

JUNGLE_LEAF_L = [
    "..3..",
    ".311.",
    ".121.",
    "11211",
    "11211",
    ".121.",
    ".222.",
    "..4..",
]
JUNGLE_LEAF_M = [
    ".3..",
    "311.",
    "1211",
    "121.",
    ".22.",
]
JUNGLE_LEAF_S = [
    ".3.",
    "311",
    "121",
    ".2.",
]

MANGROVE_OVAL_A = [
    ".33.",
    "3111",
    "1121",
    "1121",
    "2122",
    ".22.",
]
MANGROVE_OVAL_B = [
    ".33.",
    "1311",
    "1211",
    "2122",
    ".22.",
]
MANGROVE_SMALL = [
    ".3.",
    "311",
    "122",
    ".2.",
]

# Slightly curved, tapering willow leaves
WILLOW_BLADE_A = [
    ".4..",
    ".21.",
    "121.",
    "113.",
    ".13.",
    "..3.",
]
WILLOW_BLADE_B = [
    "..4.",
    ".12.",
    ".121",
    ".311",
    ".31.",
    ".3..",
]
WILLOW_BLADE_C = [
    ".4.",
    "121",
    "111",
    ".13",
    ".3.",
]


def gen_oak():
    """Lobed oak leaves in overlapping clusters."""
    rng, cube, px = canvas(101, 68, 6)
    for tone, n in zip((88, 112, 136, 158), (44, 42, 26, 10)):
        for _ in range(n):
            sp = rot_sprite(
                rng.choice((OAK_LOBE_A, OAK_LOBE_B, OAK_SMALL)), rng.randrange(4)
            )
            stamp_sprite(
                px,
                rng.randrange(N),
                rng.randrange(N),
                sp,
                tone,
                rng,
                wrap=True,
                tip_boost=16,
                dark_drop=24,
            )

    rng, sheet, px = canvas(102)
    for tone, n in zip((118, 152, 186, 218), (36, 36, 26, 12)):
        for cx, cy in spread_centers_for_sheet(rng, n):
            sp = rot_sprite(
                rng.choice((OAK_LOBE_A, OAK_LOBE_A, OAK_LOBE_B, OAK_SMALL)),
                rng.randrange(4),
            )
            stamp_sprite(px, cx - 2, cy - 2, sp, tone, rng, tip_boost=18, dark_drop=26)

    rng, spray, px = canvas(103)
    branches = [
        (16, 30, 15, 8),
        (16, 25, 5, 13),
        (16, 24, 27, 11),
        (15, 17, 7, 5),
        (16, 16, 25, 6),
    ]
    for x0, y0, x1, y1 in branches:
        draw_line(px, x0, y0, x1, y1, lambda t: grey(100 + 26 * t))
    tips = [
        (15, 8),
        (6, 12),
        (26, 10),
        (7, 5),
        (24, 5),
        (11, 15),
        (21, 14),
        (16, 17),
        (10, 21),
        (22, 20),
        (16, 24),
    ]
    for tone, picks in zip((122, 156, 192, 224), (16, 18, 15, 9)):
        for _ in range(picks):
            tx, ty = rng.choice(tips)
            sp = rot_sprite(
                rng.choice((OAK_LOBE_A, OAK_LOBE_B, OAK_SMALL)), rng.randrange(4)
            )
            stamp_sprite(
                px,
                tx + rng.randint(-4, 3) - 1,
                ty + rng.randint(-3, 3) - 1,
                sp,
                tone,
                rng,
                tip_boost=18,
                dark_drop=26,
            )
    return cube, sheet, spray


def gen_birch():
    """Small birch leaves on fine dark twigs."""
    rng, cube, px = canvas(201, 78, 6)
    for _ in range(8):
        x0, y0 = rng.randrange(N), rng.randrange(N)
        draw_line(
            px,
            x0,
            y0,
            x0 + rng.randint(-7, 7),
            y0 + rng.randint(-7, 7),
            lambda _: grey(72),
            wrap=True,
        )
    for tone, n in zip((98, 124, 150, 174), (48, 44, 30, 12)):
        for _ in range(n):
            sp = rot_sprite(
                rng.choice((BIRCH_LEAF_A, BIRCH_LEAF_B, BIRCH_TINY)), rng.randrange(4)
            )
            stamp_sprite(
                px,
                rng.randrange(N),
                rng.randrange(N),
                sp,
                tone,
                rng,
                wrap=True,
                tip_boost=16,
                dark_drop=20,
            )

    rng, sheet, px = canvas(202)
    for x0, y0, x1, y1 in (
        (16, 16, 4, 5),
        (16, 16, 27, 6),
        (16, 16, 5, 26),
        (16, 16, 26, 25),
        (16, 16, 16, 3),
    ):
        draw_line(px, x0, y0, x1, y1, lambda t: grey(102 + 18 * t))
    for tone, n in zip((134, 166, 200, 228), (40, 40, 32, 16)):
        for cx, cy in spread_centers_for_sheet(rng, n):
            sp = rot_sprite(
                rng.choice((BIRCH_LEAF_A, BIRCH_LEAF_B, BIRCH_TINY)), rng.randrange(4)
            )
            stamp_sprite(px, cx - 1, cy - 1, sp, tone, rng, tip_boost=18, dark_drop=22)

    rng, spray, px = canvas(203)
    twigs = [
        (16, 30, 15, 3),
        (16, 24, 5, 11),
        (16, 22, 27, 10),
        (15, 13, 8, 4),
        (16, 13, 25, 4),
    ]
    for x0, y0, x1, y1 in twigs:
        draw_line(px, x0, y0, x1, y1, lambda t: grey(94 + 24 * t))
        for s in (0.25, 0.50, 0.76, 1.0):
            bx = int(x0 + (x1 - x0) * s)
            by = int(y0 + (y1 - y0) * s)
            for side in (-1, 1):
                sp = rot_sprite(
                    rng.choice((BIRCH_LEAF_A, BIRCH_LEAF_B, BIRCH_TINY)),
                    rng.randrange(4),
                )
                tone = clamp(148 + 66 * s + rng.randint(-16, 20), 126, 232)
                stamp_sprite(
                    px,
                    bx + side * rng.randint(1, 3) - 1,
                    by + rng.randint(-2, 2) - 1,
                    sp,
                    tone,
                    rng,
                    tip_boost=16,
                    dark_drop=20,
                )
    return cube, sheet, spray


def stamp_pine_tuft(px, cx, cy, length, angle0, n_needles, tone, rng, wrap=False):
    """Draw a fan of long needles around one bud."""
    for i in range(n_needles):
        ang = (
            angle0
            + (i - (n_needles - 1) / 2) * rng.uniform(0.30, 0.44)
            + rng.uniform(-0.08, 0.08)
        )
        L = length + rng.uniform(-1.2, 1.6)
        for s in range(int(L) + 1):
            t = s / max(1.0, L)
            at = target(
                round(cx + math.cos(ang) * s),
                round(cy + math.sin(ang) * s),
                wrap,
            )
            if at is None:
                break
            px[at] = grey(tone - 24 * (1 - t) + 22 * t + rng.randint(-4, 4))
    at = target(int(cx), int(cy), wrap)
    if at is not None:
        px[at] = grey(tone - 34)


def gen_pine():
    """Tufts of long pine needles around their buds."""
    rng, cube, px = canvas(301, 62, 5)
    for tone, n in zip((78, 102, 126, 148), (24, 24, 18, 8)):
        for _ in range(n):
            stamp_pine_tuft(
                px,
                rng.randrange(N),
                rng.randrange(N),
                rng.uniform(4.5, 7.2),
                rng.random() * math.tau,
                rng.randint(5, 7),
                tone,
                rng,
                wrap=True,
            )

    rng, sheet, px = canvas(302)
    for x0, y0, x1, y1 in (
        (16, 16, 5, 6),
        (16, 16, 26, 7),
        (16, 16, 6, 25),
        (16, 16, 25, 24),
    ):
        draw_line(px, x0, y0, x1, y1, lambda t: grey(88 + 14 * t))
    for tone, n in zip((118, 152, 186, 218), (18, 20, 16, 9)):
        for cx, cy in spread_centers_for_sheet(rng, n):
            a = math.atan2(cy - 15.5, cx - 15.5) + rng.uniform(-0.7, 0.7)
            stamp_pine_tuft(
                px, cx, cy, rng.uniform(4.5, 6.8), a, rng.randint(5, 8), tone, rng
            )

    rng, spray, px = canvas(303)
    shoots = [
        (16, 30, 14, 6),
        (16, 24, 4, 12),
        (16, 23, 27, 10),
        (15, 16, 8, 4),
        (16, 16, 25, 6),
    ]
    for x0, y0, x1, y1 in shoots:
        draw_line(px, x0, y0, x1, y1, lambda t: grey(84 + 18 * t))
        base_ang = math.atan2(y1 - y0, x1 - x0)
        for s in (0.42, 0.76, 1.0):
            cx = x0 + (x1 - x0) * s
            cy = y0 + (y1 - y0) * s
            stamp_pine_tuft(
                px,
                cx,
                cy,
                rng.uniform(5.0, 7.0),
                base_ang + rng.uniform(-0.2, 0.2),
                rng.randint(5, 7),
                132 + 86 * s,
                rng,
            )
    return cube, sheet, spray


def draw_spruce_bough(px, x0, y0, length, dx_drift, tone, rng, wrap=False, width=2.8):
    """Draw one hanging twig with short needles on both sides."""
    for s in range(int(length) + 1):
        t = s / max(1.0, length)
        cx = x0 + dx_drift * s
        cy = y0 + s
        span = max(1, round(width * (1.05 - 0.55 * t) + (0.6 if s % 2 == 0 else -0.2)))
        for k in range(-span, span + 1):
            at = target(round(cx + k), round(cy - abs(k) * 0.52), wrap)
            if at is None:
                continue
            if k == 0:
                v = tone - 28 + rng.randint(-4, 4)
            else:
                v = (
                    tone
                    + (16 if abs(k) == span else 0)
                    + 14 * t
                    - (6 if abs(k) == 1 else 0)
                    + rng.randint(-4, 4)
                )
            px[at] = grey(v)


def gen_spruce():
    """Drooping spruce boughs with short needles."""
    rng, cube, px = canvas(401, 56, 5)
    for tone, n in zip((72, 92, 114, 134), (28, 28, 18, 8)):
        for _ in range(n):
            draw_spruce_bough(
                px,
                rng.randrange(N),
                rng.randrange(N),
                rng.uniform(6, 11),
                rng.choice((-0.28, -0.14, 0.14, 0.28)),
                tone,
                rng,
                wrap=True,
                width=rng.uniform(2.2, 3.2),
            )

    rng, sheet, px = canvas(402)
    for tone, n, yrange in (
        (116, 16, (1, 18)),
        (146, 18, (2, 21)),
        (178, 14, (4, 23)),
        (208, 9, (8, 24)),
    ):
        for _ in range(n):
            bx = rng.uniform(2, 29)
            by = rng.uniform(*yrange)
            drift = (bx - 15.5) / 30.0 + rng.uniform(-0.22, 0.22)
            draw_spruce_bough(
                px,
                bx,
                by,
                rng.uniform(6, 10.5),
                drift,
                tone,
                rng,
                width=rng.uniform(2.0, 2.8),
            )

    rng, spray, px = canvas(403)
    # The boughs leave notches between them, like fingers
    boughs = [
        (13, 2, 23, 0.10, 2.6, 146),
        (14, 4, 18, -0.62, 2.3, 158),
        (14, 6, 17, 0.64, 2.2, 162),
        (9, 10, 14, -0.45, 2.1, 182),
        (20, 11, 15, 0.42, 2.2, 186),
        (13, 15, 13, -0.22, 2.0, 206),
        (16, 17, 12, 0.34, 1.9, 214),
        (6, 18, 10, -0.18, 1.8, 198),
        (25, 15, 10, 0.20, 1.8, 202),
    ]
    for x0, y0, L, drift, w, tone in boughs:
        draw_spruce_bough(px, x0, y0, L, drift, tone, rng, width=w)
    return cube, sheet, spray


def draw_acacia_pinna(px, x0, y0, x1, y1, tone, rng, wrap=False):
    """Draw one stalk with paired leaflets."""
    draw_line(px, x0, y0, x1, y1, lambda t: grey(tone - 30 + 10 * t), wrap=wrap)
    dx, dy = x1 - x0, y1 - y0
    L = max(1.0, math.hypot(dx, dy))
    nx, ny = -dy / L, dx / L
    steps = max(3, int(L // 1.9))
    for i in range(1, steps + 1):
        t = i / (steps + 0.3)
        bx = x0 + dx * t
        by = y0 + dy * t
        for side in (-1, 1):
            for o in (1, 2):
                lx = round(bx + nx * side * o + (dx / L) * (0.4 if o == 2 else 0))
                ly = round(by + ny * side * o + (dy / L) * (0.4 if o == 2 else 0))
                at = target(lx, ly, wrap)
                if at is None:
                    continue
                v = (
                    tone
                    + (16 if o == 2 else 0)
                    + (10 if t > 0.7 else 0)
                    + rng.randint(-5, 5)
                )
                px[at] = grey(v)


def gen_acacia():
    """Stalks with tiny paired leaflets."""
    rng, cube, px = canvas(501, 60, 5)
    for tone, n in zip((78, 98, 120, 140), (26, 26, 20, 10)):
        for _ in range(n):
            x0, y0 = rng.randrange(N), rng.randrange(N)
            ang = rng.random() * math.tau
            L = rng.uniform(6, 10)
            draw_acacia_pinna(
                px,
                x0,
                y0,
                x0 + math.cos(ang) * L,
                y0 + math.sin(ang) * L,
                tone,
                rng,
                wrap=True,
            )

    rng, sheet, px = canvas(502)
    for tone, n in zip((126, 156, 186, 216), (16, 18, 14, 8)):
        for x0, y0 in spread_centers_for_sheet(rng, n):
            ang = rng.random() * math.tau
            L = rng.uniform(6, 9.5)
            draw_acacia_pinna(
                px, x0, y0, x0 + math.cos(ang) * L, y0 + math.sin(ang) * L, tone, rng
            )

    rng, spray, px = canvas(503)
    branches = [
        (16, 29, 15, 10),
        (16, 22, 3, 11),
        (16, 22, 29, 9),
        (16, 15, 6, 4),
        (16, 15, 27, 5),
        (15, 12, 11, 2),
        (16, 12, 22, 3),
        (10, 16, 2, 19),
        (22, 16, 30, 18),
        (14, 21, 5, 24),
        (18, 21, 26, 24),
    ]
    for i, (x0, y0, x1, y1) in enumerate(branches):
        tone = 136 + (i % 4) * 22
        draw_acacia_pinna(px, x0, y0, x1, y1, tone, rng)
    return cube, sheet, spray


def gen_jungle():
    """Broad pointed tropical leaves."""
    rng, cube, px = canvas(601, 66, 6)
    for tone, n in zip((88, 114, 140, 164), (30, 28, 20, 10)):
        for _ in range(n):
            sp = rot_sprite(
                rng.choice((JUNGLE_LEAF_L, JUNGLE_LEAF_M, JUNGLE_LEAF_S)),
                rng.randrange(4),
            )
            stamp_sprite(
                px,
                rng.randrange(N),
                rng.randrange(N),
                sp,
                tone,
                rng,
                wrap=True,
                tip_boost=18,
                dark_drop=22,
            )

    rng, sheet, px = canvas(602)
    for tone, n in zip((118, 152, 186, 218), (28, 28, 22, 12)):
        for cx, cy in spread_centers_for_sheet(rng, n):
            sp = rot_sprite(
                rng.choice(
                    (JUNGLE_LEAF_L, JUNGLE_LEAF_M, JUNGLE_LEAF_M, JUNGLE_LEAF_S)
                ),
                rng.randrange(4),
            )
            stamp_sprite(px, cx - 2, cy - 3, sp, tone, rng, tip_boost=20, dark_drop=24)

    rng, spray, px = canvas(603)
    draw_line(px, 16, 30, 15, 10, lambda t: grey(94 + 18 * t))
    # An uneven rosette: position, leaf, quarter turns and tone
    placements = [
        (11, 2, JUNGLE_LEAF_L, 0, 218),
        (18, 4, JUNGLE_LEAF_L, 1, 206),
        (4, 5, JUNGLE_LEAF_L, 3, 192),
        (22, 11, JUNGLE_LEAF_L, 1, 180),
        (2, 13, JUNGLE_LEAF_M, 3, 174),
        (9, 10, JUNGLE_LEAF_L, 0, 200),
        (15, 11, JUNGLE_LEAF_M, 0, 194),
        (12, 15, JUNGLE_LEAF_L, 2, 154),
        (5, 18, JUNGLE_LEAF_M, 3, 156),
        (20, 17, JUNGLE_LEAF_M, 1, 162),
        (8, 22, JUNGLE_LEAF_M, 2, 138),
        (17, 21, JUNGLE_LEAF_S, 2, 146),
        (14, 19, JUNGLE_LEAF_M, 0, 168),
        (16, 7, JUNGLE_LEAF_S, 0, 226),
        (6, 9, JUNGLE_LEAF_S, 3, 190),
        (25, 7, JUNGLE_LEAF_S, 1, 196),
        (12, 6, JUNGLE_LEAF_S, 0, 228),
        (8, 14, JUNGLE_LEAF_L, 3, 170),
        (17, 13, JUNGLE_LEAF_L, 1, 176),
        (13, 21, JUNGLE_LEAF_M, 2, 148),
        (19, 19, JUNGLE_LEAF_S, 1, 160),
    ]
    for ox, oy, sp, r, tone in placements:
        stamp_sprite(
            px, ox, oy, rot_sprite(sp, r), tone, rng, tip_boost=18, dark_drop=24
        )
    return cube, sheet, spray


def draw_curved_willow_shoot(px, x0, y0, length, curve_amp, tone, rng):
    """Draw one curving willow whip with leaves on both sides."""
    phase = rng.random() * math.tau
    freq = rng.uniform(1.6, 2.5)
    for s in range(int(length) + 1):
        t = s / max(1.0, length)
        X = round(x0 + math.sin(t * freq + phase) * curve_amp)
        Y = y0 + s
        if target(X, Y, False) is None:
            continue
        px[X, Y] = grey(tone - 26 + 14 * t)
        if s % 3 == 1 and s < length - 3:
            side = -1 if ((s // 3) % 2 == 0) else 1
            sp = rng.choice((WILLOW_BLADE_A, WILLOW_BLADE_B, WILLOW_BLADE_C))
            lx = X + (0 if side > 0 else -2)
            btone = tone + rng.randint(-12, 16) + int(16 * t)
            stamp_sprite(px, lx, Y, sp, btone, rng, tip_boost=18, dark_drop=20)


def gen_willow():
    """Curtains of curving willow whips with tapering leaves."""
    rng, cube, px = canvas(701, 74, 6)
    for tone, n in zip((96, 118, 142, 164), (24, 26, 20, 10)):
        for _ in range(n):
            sp = rot_sprite(
                rng.choice((WILLOW_BLADE_A, WILLOW_BLADE_B, WILLOW_BLADE_C)),
                rng.choice((0, 0, 0, 1, 3)),
            )
            stamp_sprite(
                px,
                rng.randrange(N),
                rng.randrange(N),
                sp,
                tone,
                rng,
                wrap=True,
                tip_boost=16,
                dark_drop=20,
            )

    rng, sheet, px = canvas(702)
    for x, y0, L, tone in (
        (4, 2, 24, 142),
        (9, 1, 27, 168),
        (14, 3, 25, 192),
        (19, 1, 28, 174),
        (24, 2, 25, 152),
        (28, 5, 20, 138),
    ):
        draw_curved_willow_shoot(px, x, y0, L, rng.uniform(-2.6, 2.6), tone, rng)
    # Loose leaves close the gaps between the whips
    for tone, n in zip((134, 166, 198, 222), (16, 18, 14, 8)):
        for cx, cy in spread_centers_for_sheet(rng, n):
            sp = rng.choice((WILLOW_BLADE_A, WILLOW_BLADE_B, WILLOW_BLADE_C))
            stamp_sprite(px, cx - 1, cy - 2, sp, tone, rng, tip_boost=18, dark_drop=20)

    rng, spray, px = canvas(703)
    for x, y0, L, curve, tone in (
        (6, 3, 22, -2.2, 150),
        (11, 1, 27, 2.4, 176),
        (16, 1, 29, -1.8, 206),
        (20, 2, 26, 2.0, 192),
        (25, 4, 21, 1.5, 158),
    ):
        draw_curved_willow_shoot(px, x, y0, L, curve, tone, rng)
    return cube, sheet, spray


def gen_mangrove():
    """Thick oval mangrove leaves."""
    rng, cube, px = canvas(801, 64, 5)
    for tone, n in zip((86, 110, 136, 160), (36, 36, 26, 10)):
        for _ in range(n):
            sp = rot_sprite(
                rng.choice((MANGROVE_OVAL_A, MANGROVE_OVAL_B, MANGROVE_SMALL)),
                rng.randrange(4),
            )
            stamp_sprite(
                px,
                rng.randrange(N),
                rng.randrange(N),
                sp,
                tone,
                rng,
                wrap=True,
                tip_boost=22,
                dark_drop=24,
            )

    rng, sheet, px = canvas(802)
    for tone, n in zip((118, 152, 186, 218), (30, 32, 24, 12)):
        for cx, cy in spread_centers_for_sheet(rng, n):
            sp = rot_sprite(
                rng.choice((MANGROVE_OVAL_A, MANGROVE_OVAL_B, MANGROVE_SMALL)),
                rng.randrange(4),
            )
            stamp_sprite(px, cx - 2, cy - 2, sp, tone, rng, tip_boost=24, dark_drop=24)

    rng, spray, px = canvas(803)
    for x0, y0, x1, y1 in (
        (16, 30, 15, 9),
        (16, 22, 6, 10),
        (16, 22, 26, 10),
        (15, 15, 9, 5),
        (16, 15, 23, 6),
    ):
        draw_line(px, x0, y0, x1, y1, lambda t: grey(92 + 16 * t))
    clusters = [
        (15, 6),
        (6, 9),
        (25, 9),
        (9, 4),
        (22, 5),
        (11, 15),
        (21, 15),
        (16, 18),
        (11, 22),
        (21, 22),
    ]
    for tone, count in zip((126, 160, 194, 224), (12, 14, 12, 8)):
        for _ in range(count):
            cx, cy = rng.choice(clusters)
            sp = rot_sprite(
                rng.choice((MANGROVE_OVAL_A, MANGROVE_OVAL_B, MANGROVE_SMALL)),
                rng.randrange(4),
            )
            stamp_sprite(
                px,
                cx + rng.randint(-3, 2) - 1,
                cy + rng.randint(-2, 2) - 1,
                sp,
                tone,
                rng,
                tip_boost=22,
                dark_drop=24,
            )
    return cube, sheet, spray


# Leaf models


def cut_clump(sheet, seed):
    """Cut a full sheet into a ragged clump, so that no card shows a straight border."""
    rng = random.Random(seed)
    lobes = [rng.uniform(0.0, 0.16) for _ in range(5)]
    phases = [rng.uniform(0, math.tau) for _ in range(5)]
    pixels = np.array(sheet)
    for y in range(N):
        for x in range(N):
            dx, dy = x - 15.5, y - 15.5
            angle = math.atan2(dy, dx)
            waves = sum(
                lobes[i] * math.sin((i + 2) * angle + phases[i]) for i in range(5)
            )
            if math.hypot(dx, dy) > 13.2 * (1 + waves) + rng.uniform(-1.1, 1.1):
                pixels[y, x] = 0
    return Image.fromarray(pixels)


# How strongly the cards of a species face sideways or upwards
GROWTH = {"ball": (1.0, 1.0), "flat": (0.6, 1.3), "droop": (1.3, 0.45)}


def leaf_ball(species, variant, growth, count=6):
    """Arrange clumps and sprays in all directions around the middle of a block."""
    # A text seed stays the same in every run, unlike the built-in hash.
    rng = random.Random(f"{species}{variant}")
    spin = rng.uniform(0, math.tau)
    sideways, upwards = GROWTH[growth]
    cards = []
    for i in range(count):
        # Even directions over half a sphere are enough, because a card shows both sides.
        height = (i + rng.uniform(0.25, 0.75)) / count
        heading = spin + i * 2.39996 + rng.uniform(-0.3, 0.3)
        width = math.sqrt(1 - height * height)
        normal = np.array(
            [width * math.cos(heading), height, width * math.sin(heading)]
        )
        normal *= (sideways, upwards, sideways)
        normal /= np.linalg.norm(normal)
        # Stand the picture as upright as the card allows.
        up = np.array([0, 1, 0]) - normal * normal[1]
        if np.linalg.norm(up) <= 0.15:
            up = np.array([math.cos(heading), 0, math.sin(heading)])
        up = up - normal * (up @ normal)
        up /= np.linalg.norm(up)
        frame = np.stack([np.cross(up, normal), up, normal], 1)
        roll = rng.uniform(0, 360) if growth == "ball" else rng.uniform(-35, 35)
        pitch, yaw, spin_z = to_euler(frame)
        half = rng.uniform(18.5, 22.5) / 2
        x, y, z = (round(8 + rng.uniform(-3.2, 3.2), 2) for _ in range(3))
        cards.append(
            make_card(
                "spray" if i % 3 == 2 else "clump",
                (x - half, y - half, z),
                (x + half, y + half, z),
                (0, 0, N, N),
                (x, y, z),
                (pitch, yaw, (spin_z + roll + 180) % 360 - 180),
                tint=True,
                shade=(0.92, 1.0),
            )
        )
    return cards


# Bark textures


def rgb_lerp(a, b, t):
    """Blend two colours."""
    t = max(0.0, min(1.0, t))
    return tuple(clamp(a[i] + (b[i] - a[i]) * t) for i in range(3))


def make_log_top(
    seed, outer_rgb, sap_rgb, heart_rgb, bark_thick=3, ring_count=5.0, crack=True
):
    """Paint the cut end of a log with uneven rings inside its bark."""
    rng = random.Random(seed)
    im = Image.new("RGBA", (N, N))
    px = im.load()
    assert px is not None  # A new image always has pixel access
    n_wob = value_noise(rng, 4)
    n_fine = value_noise(rng, 8)
    cx = 15.5 + rng.uniform(-0.8, 0.8)
    cy = 15.5 + rng.uniform(-0.8, 0.8)
    crack_a = rng.random() * math.tau
    for y in range(N):
        for x in range(N):
            dx = abs(x - cx) / 16.0
            dy = abs(y - cy) / 16.0
            dist_sq = max(dx, dy)
            dist_eu = math.hypot(dx, dy)
            d = max(0.0, dist_sq * 0.72 + dist_eu * 0.28 + (n_wob[y, x] - 0.5) * 0.08)
            edge_dist = (1.0 - dist_sq) * 16.0
            if edge_dist < bark_thick * (0.78 + 0.42 * n_fine[y, x]):
                c = rgb_lerp(
                    outer_rgb,
                    tuple(v * 0.72 for v in outer_rgb),
                    0.35 + 0.5 * n_fine[y, x],
                )
                px[x, y] = c + (255,)
                continue
            r_norm = min(1.0, d / (1.0 - bark_thick / 16.0))
            ring = 0.5 + 0.5 * math.sin(
                (r_norm * ring_count + n_wob[y, x] * 0.55) * math.tau
            )
            wood = rgb_lerp(heart_rgb, sap_rgb, r_norm**0.75)
            wood = rgb_lerp(
                wood,
                tuple(v * 0.74 for v in wood),
                (1.0 - ring) * 0.48 + (n_fine[y, x] - 0.5) * 0.14,
            )
            ang = math.atan2(y - cy, x - cx)
            if dist_eu < 0.075:
                wood = tuple(clamp(v * 0.62) for v in heart_rgb)
            elif (
                crack
                and abs(math.sin(ang - crack_a)) < 0.07
                and dist_eu < 0.52
                and math.cos(ang - crack_a) > 0
            ):
                wood = tuple(clamp(v * 0.55) for v in heart_rgb)
            px[x, y] = wood + (255,)
    return im


def blend_bark_plate(
    g, pt_val, fiber_val, n_break, n_fine, dark, mid, light, thresh, soft_factor=0.65
):
    """Shade one pixel of a bark plate, darker towards the fissures around it."""
    local_thresh = thresh * (0.42 + 0.90 * n_break)
    if g < local_thresh:
        depth = 1.0 - max(0.0, g / max(0.05, local_thresh))
        base = rgb_lerp(mid, dark, depth * soft_factor + max(0.0, -fiber_val) * 0.35)
    else:
        t = max(
            0.0,
            min(1.0, 0.44 + pt_val * 1.45 + fiber_val * 0.58 + (n_fine - 0.5) * 0.22),
        )
        base = rgb_lerp(mid, light, t)
        if g < local_thresh + 0.75:
            base = rgb_lerp(base, dark, 0.16 * (1.0 - (g - local_thresh) / 0.75))
    return base


def make_bark_plates(
    seed, plates, stretch, warp, grain, tones, crack, soft, accent, top
):
    """Paint furrowed bark plates with one accent colour, and the matching log end."""
    rng = random.Random(seed)
    gap, pt = voronoi_plates(rng, plates, *stretch, warp)
    fib = value_noise(rng, 16, grain) - 0.5
    n_b, n_f = value_noise(rng, 8), value_noise(rng, 16)
    im = Image.new("RGBA", (N, N))
    px = im.load()
    assert px is not None  # A new image always has pixel access
    colour, strength, shows = accent
    for y in range(N):
        for x in range(N):
            c = blend_bark_plate(
                gap[y, x],
                pt[y, x],
                fib[y, x],
                n_b[y, x],
                n_f[y, x],
                *tones,
                crack,
                soft,
            )
            if shows(gap[y, x], n_b[y, x], n_f[y, x]):
                c = rgb_lerp(c, colour, strength)
            px[x, y] = c + (255,)
    return im, make_log_top(seed + 1, *top)


# Seed, plates, stretch, warp, grain, dark to light tones, crack width and softness,
# accent colour with its strength and place, then bark, sapwood, heartwood and rings of the log end
PLATE_BARK = {
    "oak": (
        1101,
        22,
        (2.15, 0.52),
        0.85,
        4,
        ((48, 36, 26), (98, 76, 54), (138, 114, 86)),
        1.02,
        0.78,
        ((108, 118, 84), 0.42, lambda gap, b, f: b > 0.78 and f > 0.64),
        ((82, 62, 44), (178, 146, 102), (124, 92, 58), 3, 5.2),
    ),
    "pine": (
        1301,
        20,
        (1.40, 0.78),
        0.88,
        4,
        ((58, 34, 24), (138, 74, 44), (178, 106, 62)),
        0.95,
        0.72,
        ((202, 136, 86), 0.42, lambda gap, b, f: gap > 2.3 and f > 0.56),
        ((132, 68, 40), (206, 162, 108), (156, 104, 62), 3, 5.6),
    ),
    "spruce": (
        1401,
        28,
        (1.18, 0.92),
        0.75,
        6,
        ((46, 36, 32), (80, 65, 55), (114, 90, 74)),
        0.78,
        0.68,
        ((150, 132, 106), 0.48, lambda gap, b, f: b > 0.88 and f > 0.72),
        ((74, 58, 48), (190, 162, 122), (144, 114, 78), 3, 6.5),
    ),
    "acacia": (
        1501,
        22,
        (1.80, 0.62),
        0.95,
        4,
        ((58, 50, 40), (118, 108, 92), (158, 146, 126)),
        0.88,
        0.62,
        ((138, 114, 82), 0.28, lambda gap, b, f: gap < 1.25 and b > 0.55),
        ((108, 96, 82), (192, 146, 98), (156, 88, 52), 3, 4.8),
    ),
    "willow": (
        1701,
        24,
        (2.25, 0.48),
        1.10,
        4,
        ((52, 48, 40), (100, 94, 80), (140, 134, 116)),
        0.86,
        0.64,
        ((100, 110, 80), 0.42, lambda gap, b, f: b < 0.30 and f > 0.56),
        ((88, 84, 72), (188, 174, 148), (146, 126, 102), 3, 5.0),
    ),
    "mangrove": (
        1801,
        24,
        (2.10, 0.55),
        0.95,
        4,
        ((54, 34, 28), (102, 66, 52), (138, 80, 56)),
        0.84,
        0.60,
        ((156, 148, 134), 0.52, lambda gap, b, f: b > 0.78 and f > 0.68 and gap > 0.9),
        ((86, 56, 46), (168, 114, 88), (124, 58, 44), 3, 5.8),
    ),
}


def make_bark_birch():
    """Pale papery birch bark with dark lenticels."""
    rng = random.Random(1201)
    n1 = value_noise(rng, 4)
    n2 = value_noise(rng, 8)
    fib = value_noise(rng, 16, 8) - 0.5
    im = Image.new("RGBA", (N, N))
    px = im.load()
    assert px is not None  # A new image always has pixel access
    cream, warm, ash, char = (
        (224, 218, 206),
        (204, 195, 180),
        (162, 152, 138),
        (44, 38, 34),
    )
    for y in range(N):
        band = (
            math.sin(y / N * math.tau * 5.0) * 0.16
            + math.sin(y / N * math.tau * 11.0 + 1.1) * 0.10
        )
        for x in range(N):
            t = max(
                0.0,
                min(
                    1.0,
                    0.35
                    + band
                    + (n1[y, x] - 0.5) * 0.34
                    + (n2[y, x] - 0.5) * 0.22
                    + fib[y, x] * 0.12,
                ),
            )
            c = rgb_lerp(cream, warm, t)
            if n2[y, x] > 0.78 and abs(band) > 0.12:
                c = rgb_lerp(c, ash, 0.34)
            px[x, y] = c + (255,)
    lenticels = [
        (3, 4, 7, 1, True),
        (18, 9, 5, 1, False),
        (27, 14, 8, 2, True),
        (9, 18, 4, 1, False),
        (22, 23, 6, 1, False),
        (2, 27, 9, 2, True),
        (14, 29, 4, 1, False),
        (26, 3, 5, 1, False),
        (12, 13, 6, 1, False),
    ]
    for lx, ly, w, h, knot in lenticels:
        for dy in range(h):
            for dx in range(w):
                X, Y = (lx + dx) % N, (ly + dy) % N
                edge = dx == 0 or dx == w - 1
                px[X, Y] = rgb_lerp(
                    char, ash, 0.32 if edge else 0.08 + rng.random() * 0.12
                ) + (255,)
        if knot:
            for dx in range(1, w - 1):
                px[(lx + dx) % N, (ly - 1) % N] = rgb_lerp(
                    cream, (236, 231, 222), 0.7
                ) + (255,)
                px[(lx + dx) % N, (ly + h) % N] = rgb_lerp(ash, warm, 0.55) + (255,)
            px[(lx + w // 2) % N, (ly + h) % N] = (72, 62, 54, 255)
    top = make_log_top(
        1202,
        (206, 198, 184),
        (218, 200, 166),
        (176, 152, 114),
        bark_thick=2,
        ring_count=5.8,
        crack=False,
    )
    tpx = top.load()
    for _ in range(10):
        side = rng.randrange(4)
        p = rng.randrange(N)
        tpx[[(p, 0), (p, N - 1), (0, p), (N - 1, p)][side]] = (62, 54, 48, 255)
    return im, top


def make_bark_jungle():
    """Mottled grey-tan kapok bark with moss and lichen."""
    rng = random.Random(1601)
    gap, pt = voronoi_plates(rng, 24, sx=1.40, sy=0.78, warp_amp=1.05, warp_period=8)
    fib = value_noise(rng, 16, 4) - 0.5
    n1 = value_noise(rng, 4)
    n2 = value_noise(rng, 8)
    n3 = value_noise(rng, 16)
    im = Image.new("RGBA", (N, N))
    px = im.load()
    assert px is not None  # A new image always has pixel access
    dark, mid, light = (78, 70, 56), (128, 118, 98), (168, 158, 136)
    moss, lichen = (94, 118, 66), (148, 160, 132)
    for y in range(N):
        for x in range(N):
            c = blend_bark_plate(
                gap[y, x],
                pt[y, x],
                fib[y, x],
                n2[y, x],
                n3[y, x],
                dark,
                mid,
                light,
                thresh=0.64,
                soft_factor=0.48,
            )
            if n1[y, x] > 0.62 and n2[y, x] > 0.52:
                c = rgb_lerp(c, moss, min(0.68, (n1[y, x] - 0.56) * 1.7))
            elif n1[y, x] < 0.30 and n2[y, x] > 0.60:
                c = rgb_lerp(c, lichen, 0.48)
            px[x, y] = c + (255,)
    return im, make_log_top(
        1602,
        (112, 102, 82),
        (188, 148, 106),
        (144, 102, 68),
        bark_thick=2,
        ring_count=4.5,
    )


# Hanging plants

VINE_LEAF_L = [
    ".4.",
    "121",
    "121",
    "131",
    ".3.",
]
VINE_LEAF_R = [
    ".4..",
    "121.",
    "1213",
    ".33.",
]


def paint_vines():
    """Paint three leafy vines side by side that repeat from block to block."""
    rng, im, px = canvas(2101)
    strips = [
        (5, 1.4, 1.0, 0.0, (0, 10)),
        (16, 1.5, 2.0, 1.4, (11, 21)),
        (26, 1.2, 1.0, 2.8, (22, 31)),
    ]
    for cx, amp, freq, phase, (xmin, xmax) in strips:
        for y in range(N):
            t = y / N * math.tau * freq + phase
            sx = round(cx + math.sin(t) * amp)
            sx = max(xmin + 1, min(xmax - 1, sx))
            px[sx, y] = grey(108 + rng.randint(-6, 6))
            if y % 4 == (int(phase * 2) % 4):
                side = -1 if ((y // 4) % 2 == 0) else 1
                sp = VINE_LEAF_L if rng.random() < 0.65 else VINE_LEAF_R
                lx = sx + (0 if side > 0 else -3)
                lx = max(xmin, min(xmax - 3, lx))
                tone = rng.randint(158, 208)
                for j, r in enumerate(sp):
                    for i, ch in enumerate(r):
                        if ch == ".":
                            continue
                        X, Y = lx + i, (y + j) % N
                        if xmin <= X <= xmax:
                            v = (
                                tone
                                + (
                                    26
                                    if ch == "3"
                                    else (
                                        -26 if ch == "2" else (-40 if ch == "4" else 0)
                                    )
                                )
                                + rng.randint(-4, 4)
                            )
                            px[X, Y] = grey(v)
    return im


def paint_willow_strands():
    """Paint three thin willow twigs side by side that repeat from block to block."""
    rng, im, px = canvas(2201)
    strips = [
        (5, 1.0, 1.0, 0.0, (0, 10)),
        (16, 1.1, 1.0, 1.8, (11, 21)),
        (26, 1.0, 1.0, 3.6, (22, 31)),
    ]
    for cx, amp, freq, phase, (xmin, xmax) in strips:
        for y in range(N):
            sx = round(cx + math.sin(y / N * math.tau * freq + phase) * amp)
            sx = max(xmin + 1, min(xmax - 1, sx))
            px[sx, y] = grey(120 + rng.randint(-6, 6))
            if y % 4 == (int(phase * 2) % 4):
                side = -1 if ((y // 4) % 2 == 0) else 1
                tone = rng.randint(168, 216)
                for k in range(5):
                    lx = sx + side
                    if xmin <= lx <= xmax:
                        Y = (y + k) % N
                        v = tone + (24 if k == 4 else (4 * k - 12)) + rng.randint(-4, 4)
                        px[lx, Y] = grey(v)
                    if k in (1, 2):
                        lx2 = sx + side * 2
                        if xmin <= lx2 <= xmax:
                            Y = (y + k) % N
                            px[lx2, Y] = grey(tone + 10 + rng.randint(-4, 4))
    return im


# Offset from the centre and heading of each strip, for three variants
VINES = [
    [(0, 0, 14), (2, -2, 72), (-2, 2, 134)],
    [(-1, 1, 32), (2, 1, 98), (-2, -2, 158)],
    [(1, -1, 0), (-2, 1, 58), (2, 2, 120)],
]
WILLOW_STRANDS = [
    [(0, 0, 22), (2, -2, 112)],
    [(-1, 1, 8), (2, 1, 74), (-2, -2, 138)],
    [(1, -1, 40), (-2, 2, 128)],
]


def hanging_cards(variant, layout, width, foot):
    """Hang upright strips through the whole block, so that chains have no gaps."""
    strips = [[0, 0, 10, 32], [11, 0, 21, 32], [22, 0, 32, 32]]
    return [
        make_card(
            "strip",
            (8 + x - width / 2, 0, 8 + z),
            (8 + x + width / 2, 16, 8 + z),
            strips[(variant + index) % 3],
            (8 + x, 8, 8 + z),
            (0, yaw, 0),
            tint=True,
            shade=(foot, 1.0),
        )
        for index, (x, z, yaw) in enumerate(layout)
    ]


# Painter and way of growing
SPECIES = {
    "oak": (gen_oak, "ball"),
    "birch": (gen_birch, "ball"),
    "pine": (gen_pine, "ball"),
    "spruce": (gen_spruce, "droop"),
    "acacia": (gen_acacia, "flat"),
    "jungle": (gen_jungle, "ball"),
    "willow": (gen_willow, "droop"),
    "mangrove": (gen_mangrove, "ball"),
}


def main():
    """Rebuild every leaf, bark and hanging plant in place."""
    textures = PACK / "textures"
    for folder in ("leaves", "block", "plant"):
        (textures / folder).mkdir(parents=True, exist_ok=True)
    for species, (paint, growth) in SPECIES.items():
        core, sheet, spray = paint()
        images = {"cube": core, "clump": cut_clump(sheet, species), "spray": spray}
        for kind, image in images.items():
            image.save(textures / f"leaves/{species}_{kind}.png")
        sheets = {kind: f"leaves/{species}_{kind}" for kind in ("clump", "spray")}
        for variant in range(1, 5):
            write_model(
                f"leaves-{species}-{variant}",
                sheets,
                leaf_ball(species, variant, growth),
            )
    bark = {species: make_bark_plates(*look) for species, look in PLATE_BARK.items()}
    bark |= {"birch": make_bark_birch(), "jungle": make_bark_jungle()}
    for species, images in bark.items():
        for face, image in zip(("side", "top"), images):
            image.convert("RGB").save(textures / f"block/log_{species}_{face}.png")
    for name, image, layouts, width, foot in (
        ("vine", paint_vines(), VINES, 5.5, 0.84),
        ("willow-strand", paint_willow_strands(), WILLOW_STRANDS, 5.0, 0.88),
    ):
        sheet = f"plant/{name.replace('-', '_')}"
        image.save(textures / f"{sheet}.png")
        for variant, layout in enumerate(layouts):
            cards = hanging_cards(variant, layout, width, foot)
            write_model(f"{name}-{variant + 1}", {"strip": sheet}, cards)


if __name__ == "__main__":
    main()
