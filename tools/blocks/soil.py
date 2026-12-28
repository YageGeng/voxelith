"""Paint the poor soil, its grassy side and its farmland."""

from __future__ import annotations

import math
import random
from functools import partial

from canvas import (
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    color_at,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
)
from common import TEXTURES, Output

# Poor soil: distinctly greyer, dustier, paler-neutral and stonier than soil_low.
SOIL_POOR_BASE: RGB = (154, 145, 130)
SOIL_POOR_DARK: RGB = (130, 122, 110)
SOIL_POOR_PALE: RGB = (172, 164, 150)
SOIL_POOR_PEBBLE_LIT: RGB = (182, 176, 164)
SOIL_POOR_PEBBLE_MID: RGB = (140, 134, 123)
SOIL_POOR_PEBBLE_DARK: RGB = (112, 106, 97)

# Dry pale olive-straw overhang for grass_side_poor (matches grass_side_low geometry).
GRASS_POOR_BASE: RGB = (146, 151, 96)
GRASS_POOR_DARK: RGB = (116, 120, 74)
GRASS_POOR_LIT: RGB = (170, 172, 116)

# Farmland poor: X-aligned furrows darker than soil_poor, stony and dry.
FARMLAND_POOR_CREST: RGB = (136, 127, 112)
FARMLAND_POOR_RIDGE: RGB = (122, 113, 99)
FARMLAND_POOR_TROUGH: RGB = (97, 90, 78)
FARMLAND_POOR_FLECK: RGB = (154, 147, 134)


def soil_poor(rng: random.Random) -> Grid:
    """Paint dry, greyish, stony poor-fertility soil distinct from soil_low and clay."""
    canvas = blank_canvas()
    field = periodic_field(rng, ((4, 0.65), (8, 0.35)))
    for y in range(SIZE):
        for x in range(SIZE):
            dry = max(0.0, min(1.0, 0.5 + 0.5 * field[y][x]))
            if dry < 0.36:
                col = blend_rgb(SOIL_POOR_DARK, SOIL_POOR_BASE, dry / 0.36)
            elif dry < 0.72:
                col = blend_rgb(SOIL_POOR_BASE, SOIL_POOR_PALE, (dry - 0.36) / 0.36)
            else:
                col = shift(SOIL_POOR_PALE, rng.randint(-6, 5))
            paint_pixel(canvas, x, y, shift(col, rng.randint(-8, 7)))

    # Subtle dry hairline fractures across the compacted dusty surface.
    for _ in range(5):
        cx, cy = rng.randrange(SIZE), rng.randrange(SIZE)
        dx = rng.choice((-1, 1))
        for _ in range(rng.randint(3, 6)):
            paint_wrap(canvas, cx, cy, shift(SOIL_POOR_DARK, -14 + rng.randint(-4, 4)))
            cx += dx
            cy += rng.choice((-1, 0, 1))

    # Scatter earthy grey/quartz gravel chips so poor soil looks exhausted without noise spikes.
    for _ in range(20):
        px, py = rng.randrange(SIZE), rng.randrange(SIZE)
        roll = rng.random()
        if roll < 0.45:
            stone = shift(SOIL_POOR_PEBBLE_LIT, rng.randint(-5, 5))
            shadow = shift(SOIL_POOR_PEBBLE_DARK, rng.randint(-3, 3))
        elif roll < 0.80:
            stone = shift(SOIL_POOR_PEBBLE_MID, rng.randint(-5, 5))
            shadow = shift(SOIL_POOR_DARK, -8)
        else:
            stone = shift(SOIL_POOR_PEBBLE_DARK, rng.randint(-3, 5))
            shadow = shift(SOIL_POOR_PEBBLE_DARK, -10)
        paint_wrap(canvas, px, py, stone)
        if rng.random() < 0.72:
            paint_wrap(canvas, px + 1, py, shift(stone, -8))
            paint_wrap(canvas, px, py + 1, shadow)
    return canvas


def grass_side_poor(rng: random.Random) -> Grid:
    """Paint the side of poor grassy dirt with sparse pale dry grass overhanging stones."""
    soil = soil_poor(random.Random("farming:soil_poor"))
    phases = [rng.uniform(0.0, math.tau) for _ in range(2)]
    for x in range(SIZE):
        # Irregular thin overhang depth (5..9 px) looks sparser than fertile turf.
        depth = round(
            6.5
            + 1.6 * math.sin(x * math.tau / SIZE * 3.0 + phases[0])
            + 1.1 * math.cos(x * math.tau / SIZE * 7.0 + phases[1])
            + rng.uniform(-0.8, 0.8)
        )
        depth = max(5, min(10, depth))
        for y in range(depth):
            if y == depth - 1:
                col = shift(GRASS_POOR_DARK, rng.randint(-6, 5))
            elif y <= 2 and rng.random() < 0.38:
                col = shift(GRASS_POOR_LIT, rng.randint(-5, 6))
            else:
                col = shift(GRASS_POOR_BASE, rng.randint(-8, 7))
            paint_pixel(soil, x, y, col)
        if depth < SIZE:
            # Soft contact shadow just beneath the sparse turf overhang.
            paint_pixel(soil, x, depth, shift(color_at(soil, x, depth), -14))
    return soil


def farmland_poor(rng: random.Random) -> Grid:
    """Paint dry grey-brown X-aligned plowed furrows studded with pale pebbles."""
    canvas = blank_canvas()
    phases = [rng.uniform(0.0, math.tau) for _ in range(4)]
    row_offsets = [rng.uniform(-0.35, 0.35) for _ in range(4)]
    for y in range(SIZE):
        for x in range(SIZE):
            u = x * math.tau / SIZE
            furrow_idx = (y // 8) % 4
            drift = (
                0.30 * math.sin(u + phases[0])
                + 0.16 * math.sin(u * 2.0 + phases[1] + furrow_idx * 1.7)
                + row_offsets[furrow_idx]
            )
            local = (y + drift) % 8.0
            if local < 2.0:
                col = FARMLAND_POOR_TROUGH
            elif local < 3.5:
                col = blend_rgb(
                    FARMLAND_POOR_TROUGH, FARMLAND_POOR_RIDGE, (local - 2.0) / 1.5
                )
            elif local < 5.0:
                col = blend_rgb(
                    FARMLAND_POOR_RIDGE, FARMLAND_POOR_CREST, (local - 3.5) / 1.5
                )
            elif local < 6.4:
                col = FARMLAND_POOR_CREST
            else:
                col = blend_rgb(
                    FARMLAND_POOR_CREST, FARMLAND_POOR_TROUGH, (local - 6.4) / 1.6
                )
            patch = int(
                (
                    math.sin(u * 3.0 + y * 0.45 + phases[2])
                    + math.cos(u * 5.0 - y * 0.7 + phases[3])
                )
                * 4.0
            )
            paint_pixel(canvas, x, y, shift(col, patch + rng.randint(-7, 7)))

    # Dusty pale clods and muted gravel chips embedded in dry furrows.
    for _ in range(22):
        px, py = rng.randrange(SIZE), rng.randrange(SIZE)
        tone = shift(
            FARMLAND_POOR_FLECK if rng.random() < 0.55 else FARMLAND_POOR_CREST,
            rng.randint(-6, 6),
        )
        paint_wrap(canvas, px, py, tone)
        if rng.random() < 0.65:
            paint_wrap(canvas, px + 1, py, shift(tone, -6))
    for _ in range(12):
        px, py = rng.randrange(SIZE), rng.randrange(SIZE)
        chip = shift(SOIL_POOR_PEBBLE_LIT, rng.randint(-12, -2))
        paint_wrap(canvas, px, py, chip)
        if rng.random() < 0.6:
            paint_wrap(canvas, px + 1, py, shift(chip, -8))
    for _ in range(20):
        px, py = rng.randrange(SIZE), rng.randrange(SIZE)
        shade = shift(FARMLAND_POOR_TROUGH, rng.randint(-7, 3))
        paint_wrap(canvas, px, py, shade)
        if rng.random() < 0.45:
            paint_wrap(canvas, px + 1, py, shift(shade, -4))
    return canvas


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


def build(out: Output) -> None:
    """Collect the poor soil."""
    out.paint(
        f"{TEXTURES}/block",
        "farming",
        {
            "soil_poor": soil_poor,
            "grass_side_poor": grass_side_poor,
            "farmland_poor": farmland_poor,
        },
    )
    out.paint(
        f"{TEXTURES}/block",
        "era_one",
        {name: partial(farmland_top, name) for name in FARMLAND_SPECS},
    )
