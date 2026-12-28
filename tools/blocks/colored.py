"""Paint terracotta, plaster, cloth and glass in the sixteen dyes."""

from __future__ import annotations

from functools import partial
from math import pi, sin, tau

from canvas import (
    OPAQUE,
    SIZE,
    blank_canvas,
    blend_rgb,
    color_at,
    paint_pixel,
    periodic_field,
    shift,
    stratified_points,
)
from common import TEXTURES, Output

# Original 16-colour building palette from the coloured-blocks spec (section 2.1).
DYES = {
    "white": (230, 225, 214),
    "silver": (169, 167, 159),
    "gray": (95, 97, 99),
    "black": (38, 37, 42),
    "brown": (118, 80, 47),
    "red": (169, 58, 50),
    "orange": (214, 122, 44),
    "yellow": (224, 184, 63),
    "lime": (147, 180, 68),
    "green": (76, 115, 56),
    "cyan": (47, 133, 135),
    "sky": (114, 169, 207),
    "blue": (58, 78, 155),
    "purple": (117, 67, 150),
    "magenta": (180, 80, 143),
    "pink": (222, 152, 166),
}

# Unglazed warm kiln-fired terracotta distinct from orange, brown, and red.
PLAIN_TERRACOTTA = (169, 108, 84)

# Cool soda-lime glass rim tone so clear glass frames read apart from warm white.
CLEAR_GLASS_FRAME = (200, 224, 232)

# Minimum linear luminance for coloured glass filters so stacked panes stay legible.
GLASS_MIN_LUMINANCE = 0.21

# Interior glints on each cutout frame stay within the 12-pixel limit.
GLASS_HIGHLIGHTS = (
    (4, 8, 0.72),
    (5, 7, 0.80),
    (6, 6, 0.84),
    (7, 5, 0.80),
    (8, 4, 0.72),
    (5, 10, 0.68),
    (6, 9, 0.74),
    (24, 27, 0.66),
    (25, 26, 0.76),
    (26, 25, 0.66),
)


def _srgb_to_linear(channel):
    """Convert an 8-bit sRGB channel value (0..255) to linear light [0, 1]."""
    value = channel / 255.0
    if value <= 0.04045:
        return value / 12.92
    return ((value + 0.055) / 1.055) ** 2.4


def _linear_to_srgb(value):
    """Convert a linear light value in [0, 1] back to an 8-bit sRGB integer."""
    clamped = max(0.0, min(1.0, value))
    if clamped <= 0.0031308:
        encoded = 12.92 * clamped
    else:
        encoded = 1.055 * (clamped ** (1.0 / 2.4)) - 0.055
    return round(encoded * 255)


def _glass_filter_color(dye_name):
    """Derive an opaque multiplicative glass filter colour with linear luminance >= 0.21."""
    if dye_name is None:
        return (255, 255, 255)
    rgb = DYES[dye_name]
    # Affine sRGB lift maps dark dyes (black..white) evenly across the filter range
    # while keeping white distinct from pure-white clear glass.
    lifted = tuple(round(104 + channel * 0.555) for channel in rgb)
    mean = sum(lifted) / 3.0
    # Restore stained-glass chromaticity around the lifted mean so coloured panes stay vivid.
    vivid = tuple(
        max(60, min(252, round(mean + (channel - mean) * 1.65))) for channel in lifted
    )
    # Guarantee the linear luminance floor by blending toward white in linear light if needed.
    lin = tuple(_srgb_to_linear(channel) for channel in vivid)
    lum = 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]
    if lum < GLASS_MIN_LUMINANCE:
        factor = (GLASS_MIN_LUMINANCE - lum) / (1.0 - lum)
        vivid = tuple(_linear_to_srgb(c * (1.0 - factor) + factor) for c in lin)
    return vivid


def _glass_frame_color(dye_name):
    """Derive the outer bevelled rim base colour for clear or stained glass."""
    if dye_name is None:
        return CLEAR_GLASS_FRAME
    return blend_rgb(DYES[dye_name], (240, 244, 246), 0.14)


def terracotta(name, rng):
    """Generate matte, desaturated earthy terracotta with seamless fine clay grain."""
    if name == "terracotta":
        base = PLAIN_TERRACOTTA
    else:
        dye = DYES[name.removeprefix("terracotta_")]
        # Desaturate toward luminance and shift softly toward warm baked clay.
        lum = 0.299 * dye[0] + 0.587 * dye[1] + 0.114 * dye[2]
        desat = tuple(dye[i] * 0.72 + lum * 0.28 for i in range(3))
        clay = (148, 114, 92)
        red, green, blue = (round(desat[i] * 0.80 + clay[i] * 0.20) for i in range(3))
        base = red, green, blue

    # Low-amplitude periodic mottle plus faint horizontal kiln striations tile without blotches.
    mottle = periodic_field(rng, ((8, 0.50), (4, 0.75), (2, 0.55)))
    phase_a = rng.random() * tau
    phase_b = rng.random() * tau
    rows = blank_canvas()
    for y in range(SIZE):
        band = 1.1 * sin(tau * 3 * y / SIZE + phase_a) + 0.6 * sin(
            tau * 5 * y / SIZE + phase_b
        )
        for x in range(SIZE):
            shade = round(mottle[y][x] * 4.5 + band) + rng.randint(-4, 4)
            rows[y, x] = (*shift(base, shade), OPAQUE)

    # Subtle mineral grog specks reinforce the matte clay surface without repeating dots.
    for _ in range(28):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        rows[y][x] = (*shift(color_at(rows, x, y), rng.randint(-7, -5)), OPAQUE)
    for _ in range(20):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        rows[y][x] = (*shift(color_at(rows, x, y), rng.randint(5, 7)), OPAQUE)
    return rows


def plaster(name, rng):
    """Generate nearly flat, saturated lime plaster with faint tileable trowel sweeps."""
    base = DYES[name.removeprefix("plaster_")]
    # Keep tonal variation very gentle so large plaster walls stay calm and architectural.
    wash = periodic_field(rng, ((8, 0.55), (4, 0.65), (2, 0.35)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            shade = round(wash[y][x] * 3.0) + rng.randint(-2, 2)
            rows[y, x] = (*shift(base, shade), OPAQUE)

    # Distribute shallow curved trowel marks on a 4x4 stratified grid to avoid repeating clumps.
    for cx, cy in stratified_points(rng, 4):
        if rng.random() < 0.22:
            continue
        x0 = round(cx)
        y0 = round(cy)
        length = rng.randint(5, 8)
        curve = rng.choice((-1, 1))
        ridge_lift = rng.randint(4, 6)
        shadow_drop = -rng.randint(3, 5)
        for step in range(length):
            # Shallow one-pixel arch reads as a light plasterer's blade sweep.
            frac = step / max(1, length - 1)
            dy = round(curve * sin(frac * pi) * 0.9)
            px = (x0 + step) % SIZE
            py = (y0 + dy) % SIZE
            rows[py][px] = (*shift(color_at(rows, px, py), ridge_lift), OPAQUE)
            sy = (py + 1) % SIZE
            rows[sy][px] = (*shift(color_at(rows, px, sy), shadow_drop), OPAQUE)
    return rows


def cloth(name, rng):
    """Generate slightly brightened woven cloth with a visible seamless over-under weave."""
    dye = DYES[name.removeprefix("cloth_")]
    base = blend_rgb(dye, (255, 255, 255), 0.09)

    # 8-pixel weave repeat (4px threads) aligns evenly across 32px edges with zero seam.
    across_profile = (-4, 9, 4, -10)
    arch_profile = (-4, 4, 4, -4)
    # Per-thread dye variation runs full tile width/height so adjacent tiles match seamlessly.
    weft_tint = [rng.randint(-3, 3) for _ in range(SIZE // 4)]
    warp_tint = [rng.randint(-3, 3) for _ in range(SIZE // 4)]
    soft_fold = periodic_field(rng, ((8, 0.6), (4, 0.6)))

    rows = blank_canvas()
    for y in range(SIZE):
        by, v = divmod(y, 4)
        for x in range(SIZE):
            bx, u = divmod(x, 4)
            if (bx + by) % 2 == 0:
                # Horizontal weft thread arches over the vertical warp.
                weave = across_profile[v] + arch_profile[u] + weft_tint[by] + 1
            else:
                # Vertical warp thread arches over the horizontal weft.
                weave = across_profile[u] + arch_profile[v] + warp_tint[bx] - 1
            fuzz = round(soft_fold[y][x] * 2.5) + rng.randint(-3, 3)
            rows[y, x] = (*shift(base, weave + fuzz), OPAQUE)
    return rows


def glass_filter(name, rng):
    """Generate a flat, fully opaque multiplicative glass colour filter tile."""
    dye_name = None if name == "glass" else name.removeprefix("glass_")
    color = _glass_filter_color(dye_name)
    rows = blank_canvas()
    rows[:] = (*color, OPAQUE)
    return rows


def _glass_bevel(x, y, *, light, shadow, dark_corner, mixed_corner):
    """Shade one outer rim pixel with light from the upper left."""
    top_left = (x == 0) + (y == 0)
    bottom_right = (x == SIZE - 1) + (y == SIZE - 1)
    if top_left == 2:
        return 18
    if bottom_right == 2:
        return dark_corner
    if top_left and bottom_right:
        return mixed_corner
    return light if top_left else shadow


def glass_frame(name, rng):
    """Generate a binary-alpha cutout glass frame: outer 1px bevelled ring plus 10 glints."""
    dye_name = None if name == "glass_frame" else name.removeprefix("glass_frame_")
    rim = _glass_frame_color(dye_name)
    rows = blank_canvas()

    for y in range(SIZE):
        for x in range(SIZE):
            if x not in (0, SIZE - 1) and y not in (0, SIZE - 1):
                continue
            # Sample noise only along the rim to preserve the frame texture.
            bevel = _glass_bevel(
                x, y, light=12, shadow=-14, dark_corner=-18, mixed_corner=0
            )
            paint_pixel(rows, x, y, shift(rim, bevel + rng.randint(-3, 3)))

    # Stamp crisp diagonal specular glints (10 pixels, strictly within the 12-pixel limit).
    glint_target = (248, 253, 255) if dye_name is None else (255, 255, 255)
    for hx, hy, strength in GLASS_HIGHLIGHTS:
        paint_pixel(rows, hx, hy, blend_rgb(rim, glint_target, strength))
    return rows


def build(out: Output) -> None:
    """Collect every dyed block and the plain ones beside them."""
    painters = {
        "terracotta": partial(terracotta, "terracotta"),
        "glass": partial(glass_filter, "glass"),
        "glass_frame": partial(glass_frame, "glass_frame"),
    }
    for kind, paint in (
        ("terracotta", terracotta),
        ("plaster", plaster),
        ("cloth", cloth),
        ("glass", glass_filter),
        ("glass_frame", glass_frame),
    ):
        painters |= {f"{kind}_{dye}": partial(paint, f"{kind}_{dye}") for dye in DYES}
    out.paint(f"{TEXTURES}/block", "", painters)
