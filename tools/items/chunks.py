"""Paint inventory icons and 3D held textures for raw ore chunks across all grades."""

from __future__ import annotations

import math
import random

from blocks.ores import (
    BISMUTH_IRIDESCENCE,
    ORE_STYLES,
    OreOverlayPainter,
    quartz_vein,
)
from canvas import (
    OPAQUE,
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    color_at,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output
from items.chunk_shapes import (
    CHUNK_GRADES,
    CHUNK_ORES,
    GREY_HOST_COLORS,
    ORE_ICON_PATCHES,
    OUTLINE_RGBA,
    QUARTZ_HOST_COLORS,
    QUARTZ_HOST_ORES,
    ROCK_MASK_GREY,
    ROCK_MASK_QUARTZ,
)


def ore_tone_map(ore: str) -> dict[str, RGB]:
    """Return the icon color lookup table for one ore, derived from ores.py."""
    st = ORE_STYLES[ore]
    tones: dict[str, RGB] = {
        "r": st.rim,
        "d": st.dark,
        "m": st.mid,
        "l": st.light,
        "g": st.glint,
        "a": st.accent or st.dark,
    }
    if ore == "bismuthinite":
        tones["v"] = BISMUTH_IRIDESCENCE[0]
        tones["t"] = BISMUTH_IRIDESCENCE[1]
    return tones


def chunk_icon(ore: str, grade: str) -> Grid:
    """Paint a 32x32 ore-chunk icon (16x16 logical grid) with angular rock rim and ore growth."""
    is_quartz = ore in QUARTZ_HOST_ORES
    ox, oy, mask = ROCK_MASK_QUARTZ if is_quartz else ROCK_MASK_GREY
    host_colors = QUARTZ_HOST_COLORS if is_quartz else GREY_HOST_COLORS
    tones = ore_tone_map(ore)

    pixels: dict[tuple[int, int], RGB] = {}
    for dy, row in enumerate(mask):
        for dx, key in enumerate(row):
            if key != " ":
                pixels[ox + dx, oy + dy] = host_colors[key]

    # Accumulate ore patches through the requested grade so higher grades grow in place.
    grade_order = [name for name, _ in CHUNK_GRADES]
    limit = grade_order.index(grade)
    for idx in range(limit + 1):
        for dx, dy, tone_key in ORE_ICON_PATCHES[ore][grade_order[idx]]:
            px, py = ox + dx, oy + dy
            if (px, py) in pixels:
                pixels[px, py] = tones[tone_key]

    tile = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            pt = (x // 2, y // 2)
            if pt in pixels:
                tile[y, x] = (*pixels[pt], OPAQUE)
            elif any(
                (pt[0] + dx, pt[1] + dy) in pixels
                for dx, dy in ((0, 1), (0, -1), (1, 0), (-1, 0))
            ):
                tile[y, x] = OUTLINE_RGBA
    return tile


def chunk_host_rock(ore: str, rng: random.Random) -> Grid:
    """Paint the 32x32 seamless rock base for a 3D handheld ore chunk."""
    if ore in QUARTZ_HOST_ORES:
        return quartz_vein(rng, crystal=False)
    field = periodic_field(rng, ((8, 0.75), (4, 0.55), (2, 0.25)))
    rows = blank_canvas()
    dark: RGB = (88, 90, 96)
    mid: RGB = (128, 130, 136)
    light: RGB = (162, 164, 168)
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            if val > 0.18:
                col = blend_rgb(mid, light, min(1.0, (val - 0.1) * 1.35))
            elif val < -0.18:
                col = blend_rgb(mid, dark, min(1.0, (-val - 0.1) * 1.35))
            else:
                col = mid
            # Subtle angular fracture bevel so faces read like broken rock.
            fracture = math.sin((x * 0.45 + y * 0.3) + val * 2.2)
            if abs(fracture) > 0.94:
                col = blend_rgb(col, (68, 70, 76), 0.45)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def _overlay_density(overlay: Grid, x0: int, y0: int, x1: int, y1: int) -> float:
    """Measure opaque fraction inside a sub-rectangle of an ore overlay."""
    region = overlay[y0:y1, x0:x1, 3]
    return float((region > 0).mean())


def _best_shift(overlay: Grid, target: float) -> tuple[int, int]:
    """Find a toroidal roll offset so the chunk's visible UV core matches target ore cover."""
    best_off = (0, 0)
    best_err = 999.0
    # Box models sample X/Z in [8..24] and lower side Y in [16..32].
    for dy in range(0, SIZE, 4):
        for dx in range(0, SIZE, 4):
            rolled = _roll_overlay(overlay, dx, dy)
            side_cov = _overlay_density(rolled, 6, 14, 26, 32)
            top_cov = _overlay_density(rolled, 6, 6, 26, 26)
            err = abs(side_cov - target) * 1.2 + abs(top_cov - target)
            if err < best_err:
                best_err = err
                best_off = (dx, dy)
    return best_off


def _roll_overlay(overlay: Grid, dx: int, dy: int) -> Grid:
    """Toroidally shift an overlay grid by (dx, dy) pixels."""
    shifted = overlay
    if dy:
        shifted = shifted.take([(y - dy) % SIZE for y in range(SIZE)], axis=0)
    if dx:
        shifted = shifted.take([(x - dx) % SIZE for x in range(SIZE)], axis=1)
    return shifted


def chunk_tex(ore: str, grade: str, cover: float, rng: random.Random) -> Grid:
    """Composite a balanced ore overlay from ores.py onto its host rock for 3D chunk models."""
    host = chunk_host_rock(ore, rng)
    overlay = OreOverlayPainter(ore, grade, cover).paint(crystal=False)
    dx, dy = _best_shift(overlay, cover)
    overlay = _roll_overlay(overlay, dx, dy)

    # Soften silver's dark seating rim slightly on 3D quartz so filaments shine cleanly.
    rim_alpha_scale = 0.62 if ore == "silver" else 1.0
    out = host.copy()
    for y in range(SIZE):
        for x in range(SIZE):
            alpha = int(overlay[y, x, 3])
            if alpha == 0:
                continue
            t = (alpha / 255.0) * (rim_alpha_scale if alpha < 255 else 1.0)
            blended = blend_rgb(
                color_at(host, x, y),
                color_at(overlay, x, y),
                t,
            )
            out[y, x] = (*blended, OPAQUE)
    return out


def build(out: Output) -> None:
    """Collect all 36 ore-chunk inventory icons and 36 3D held chunk textures."""
    painters = {}
    for ore in CHUNK_ORES:
        for grade, cover in CHUNK_GRADES:
            name = f"chunk_{ore}_{grade}"
            out.picture(f"item/{name}", chunk_icon(ore, grade))
            painters[name] = lambda rng, o=ore, g=grade, c=cover: chunk_tex(
                o, g, c, rng
            )
    out.paint(f"{TEXTURES}/item3d", "chunks", painters)
