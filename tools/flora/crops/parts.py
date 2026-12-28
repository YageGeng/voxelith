"""Shared parts of the crop generators: leaves, blossoms, card arrangements and the emitter."""

from __future__ import annotations

import math
import random
from collections.abc import Callable, Mapping

import numpy as np
from canvas import RGB
from common import Card, Output
from flora.pack import collect_into, flat_card, px, save_tex, upright, write_model

# The darkening at the foot of a crop card
CROP_SHADE = (0.84, 1.0)
# How many versions of every model the game picks from
VARIANTS = (1, 2, 3)

Model = tuple[dict[str, str], list[Card]]


def broad_leaf(
    c: np.ndarray,
    cx: float,
    cy: float,
    rx: float,
    ry: float,
    pal: tuple[RGB, RGB, RGB],
    vein: RGB,
    cols: tuple[int, int],
) -> None:
    """Draw a large lobed rounded leaf with radiating pale palmate veins."""
    for dy in range(-math.ceil(ry) - 2, math.ceil(ry) + 3):
        for dx in range(-math.ceil(rx) - 2, math.ceil(rx) + 3):
            ang = math.atan2(dy, dx)
            lobe = 1.0 + 0.14 * math.cos(ang * 5.0 - math.pi * 0.5)
            # Classic basal notch where the petiole enters the heart-shaped blade.
            if dy > ry * 0.35 and abs(dx) < rx * 0.28:
                continue
            norm = math.hypot(dx / (rx * lobe), dy / (ry * lobe))
            if norm > 1.0:
                continue
            dist_vein = min(
                abs(dx),
                abs(dx * 0.65 - dy * 0.55),
                abs(dx * 0.65 + dy * 0.55),
            )
            if dist_vein < 0.72 and norm < 0.78:
                col = vein
            elif norm > 0.78 or dy > ry * 0.35:
                col = pal[0]
            elif dy < -ry * 0.15:
                col = pal[2]
            else:
                col = pal[1]
            px(c, cx + dx, cy + dy, col, cols)


def ring_slices(
    key: str,
    count: int,
    width: float,
    height: float,
    uv_top: int,
    rng: random.Random,
    radii: tuple[float, float] = (1.8, 4.4),
    pitch_range: tuple[float, float] = (-6.0, 14.0),
    panel_mode: bool = False,
) -> list[Card]:
    """Scatter narrow sliced cards tangent around a jittered ring."""
    cards: list[Card] = []
    slice_w = max(8, min(20, round(width * 2.0)))
    for i in range(count):
        angle = (math.tau * i / count) + rng.uniform(-0.42, 0.42)
        rad = rng.uniform(*radii)
        x = max(2.2, min(13.8, 8.0 + math.cos(angle) * rad))
        z = max(2.2, min(13.8, 8.0 + math.sin(angle) * rad))
        yaw = math.degrees(angle) + 90.0 + rng.uniform(-24.0, 24.0)
        rx = rng.uniform(*pitch_range)
        if panel_mode:
            # Strictly choose whole 16-px panels so no bloom, boll, or ear is ever sliced in half.
            u0 = 0 if (i + rng.randrange(2)) % 2 == 0 else 16
            uv = (u0, uv_top, u0 + 16, 32)
            w = 8.0 * rng.uniform(0.86, 1.02)
        else:
            u0 = rng.randrange(0, max(1, 32 - slice_w + 1))
            uv = (u0, uv_top, u0 + slice_w, 32)
            w = (slice_w / 2.0) * rng.uniform(0.88, 1.08)
        h = height * rng.uniform(0.80, 1.12)
        cards.append(
            upright(
                key, x, z, w, h, uv, (rx, yaw, rng.uniform(-4.0, 4.0)), shade=CROP_SHADE
            )
        )
    return cards


def blossom(
    image: np.ndarray,
    cx: float,
    cy: float,
    radius: float,
    dark: RGB,
    mid: RGB,
    lit: RGB,
    eye: RGB,
    cols: tuple[int, int] = (0, 32),
    notched: bool = True,
) -> None:
    """Draw a delicate small flower head with subtle petals and center eye."""
    ri = math.ceil(radius) + 1
    for dy in range(-ri, ri + 1):
        for dx in range(-ri, ri + 1):
            d = math.hypot(dx, dy)
            if d > radius + 0.25:
                continue
            if d <= max(0.65, radius * 0.34):
                px(image, cx + dx, cy + dy, eye, cols)
                continue
            if notched and d > radius * 0.62 and abs(dx) == abs(dy):
                continue
            shade = (-dx - dy) / (radius + 0.5)
            col = lit if shade > 0.25 else dark if shade < -0.25 else mid
            px(image, cx + dx, cy + dy, col, cols)


def oval_leaf(
    c: np.ndarray,
    cx: float,
    cy: float,
    rx: float,
    ry: float,
    angle_rad: float,
    dark: RGB,
    mid: RGB,
    lit: RGB,
    vein: RGB | None,
    cols: tuple[int, int],
    pointed: bool = True,
) -> None:
    """Draw a rotated leaf blade with midrib shading and crisp binary alpha."""
    ca, sa = math.cos(angle_rad), math.sin(angle_rad)
    reach = math.ceil(max(rx, ry)) + 2
    for dy in range(-reach, reach + 1):
        for dx in range(-reach, reach + 1):
            lx = (dx * ca + dy * sa) / rx
            ly = (-dx * sa + dy * ca) / ry
            # Optional tapered tip along +lx.
            taper = 1.0 - 0.35 * max(0.0, lx) if pointed else 1.0
            if lx * lx + (ly / max(0.25, taper)) ** 2 > 1.0:
                continue
            if vein is not None and abs(ly) < 0.16 and -0.8 <= lx <= 0.72:
                col = vein
            elif ly < -0.18 or lx > 0.35:
                col = lit
            elif ly > 0.25 or lx < -0.45:
                col = dark
            else:
                col = mid
            px(c, cx + dx, cy + dy, col, cols)


def fruit_volume(
    side_key: str,
    top_key: str,
    stem_key: str | None,
    cx: float,
    cz: float,
    radius: float,
    height: float,
    sides: int = 6,
    top_size: float | None = None,
) -> list[Card]:
    """Build a closed 3D ribbed pumpkin volume from angled facet cards + top cap + stem."""
    cards: list[Card] = []
    # Overlap edges slightly (~15%) around the hexagon so zero gaps show from any angle.
    facet_w = 2.0 * radius * math.tan(math.pi / sides) * 1.18
    for k in range(sides):
        ang = math.tau * k / sides + 0.18
        px = cx + math.sin(ang) * radius
        pz = cz + math.cos(ang) * radius
        yaw = math.degrees(ang)
        cards.append(
            upright(
                side_key,
                px,
                pz,
                facet_w,
                height,
                (0, 2, 32, 32),
                (-6.0, yaw, 0.0),
                y=0.0,
                shade=(0.72, 1.0),
            )
        )
    cap_w = top_size or (radius * 2.15)
    cards.append(
        flat_card(
            top_key,
            cx,
            height - 0.22,
            cz,
            cap_w,
            depth=cap_w,
            uv=(0, 0, 32, 32),
            rotate=(0.0, 15.0, 0.0),
            shade=(0.94, 1.0),
        )
    )
    if stem_key is not None:
        cards.append(
            upright(
                stem_key,
                cx,
                cz,
                2.6,
                3.0,
                (10, 8, 24, 32),
                (6.0, 32.0, 0.0),
                y=height - 0.35,
                shade=(0.82, 1.0),
            )
        )
    return cards


def radial_bush(
    key: str,
    count: int,
    width: float,
    height: float,
    uv_top: int,
    rng: random.Random,
    radii: tuple[float, float] = (1.6, 4.4),
    pitch_range: tuple[float, float] = (10.0, 28.0),
) -> list[Card]:
    """Fan whole 16-px panel cards radially outward 360 deg (round top-down, zero X-cross)."""
    cards: list[Card] = []
    yaw0 = rng.uniform(0, 360)
    slots = ((1, uv_top, 15, 32), (17, uv_top, 31, 32))
    for k in range(count):
        yaw = yaw0 + k * (360.0 / count) + rng.uniform(-22, 22)
        rad = math.radians(yaw)
        dist = rng.uniform(*radii)
        x = max(2.2, min(13.8, 8.0 + math.sin(rad) * dist))
        z = max(2.2, min(13.8, 8.0 + math.cos(rad) * dist))
        h = height * rng.uniform(0.84, 1.12)
        w = width * rng.uniform(0.88, 1.08)
        cards.append(
            upright(
                key,
                x,
                z,
                w,
                h,
                slots[(k + rng.randrange(2)) % 2],
                (rng.uniform(*pitch_range), yaw, rng.uniform(-5, 5)),
                shade=CROP_SHADE,
            )
        )
    return cards


def collect_crop(
    out: Output,
    seed: str,
    crop: str,
    sheets: Mapping[str, Callable[[random.Random], np.ndarray]],
    planted: Callable[[int, int], Model],
    wild: Callable[[bool, int], Model],
) -> None:
    """Collect the sheets of a crop, its six stages and its wild plant, young and mature."""
    collect_into(out)
    for name, paint in sheets.items():
        save_tex(paint(random.Random(f"{seed}:{name}")), name)
    for variant in VARIANTS:
        for stage in range(1, 7):
            write_model(f"crop-{crop}-{stage}-{variant}", *planted(stage, variant))
        for suffix, mature in (("", True), ("-young", False)):
            write_model(f"wild-{crop}{suffix}-{variant}", *wild(mature, variant))
