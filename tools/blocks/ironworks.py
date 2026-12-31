"""Paint textures and assemble animated card models for bloomery ironworks (Era IV slice 2)."""

from __future__ import annotations

import math
import random
from dataclasses import dataclass
from functools import partial

import numpy as np
from blocks.ores import (
    ORE_GRADES,
    OverlayPainter,
    ore_stones_side,
    ore_stones_top,
)
from blocks.power import PIVOT
from canvas import (
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    color_at,
    mottled,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
    stratified_points,
)
from common import PACK, TEXTURES, Card, Output, model_text
from pottery import CHAR_DARK, EMBER_FRAMES

# Fire-clay bed: pale warm grey-white refractory seam beneath coal, distinct from clay_soil and stone.
FIRE_CLAY_BASE: RGB = (200, 194, 180)
FIRE_CLAY_LIT: RGB = (218, 212, 196)
FIRE_CLAY_DARK: RGB = (168, 162, 148)
FIRE_CLAY_BUFF: RGB = (188, 174, 148)
FIRE_CLAY_ROOT: RGB = (62, 56, 50)
FIRE_CLAY_ROOT_HALO: RGB = (142, 134, 120)

# Raw wet fire-brick: damp muted grey-beige clay distinct from blue-grey clay_raw.
RAW_BRICK_BASE: RGB = (162, 154, 138)
RAW_BRICK_DARK: RGB = (128, 120, 106)
RAW_BRICK_LIT: RGB = (186, 178, 162)

# Fired fire-brick: pale yellow-white refractory buff with muted kiln scorch marks.
FIRED_BRICK_BASE: RGB = (214, 198, 166)
FIRED_BRICK_DARK: RGB = (176, 158, 128)
FIRED_BRICK_LIT: RGB = (232, 220, 194)
FIRED_BRICK_SCORCH: RGB = (142, 108, 74)
FIRED_BRICK_CHAR: RGB = (108, 86, 64)

# Bloomery masonry mortar and interior soot lining.
BLOOM_MORTAR: RGB = (150, 138, 120)
BLOOM_SOOT_DARK: RGB = (20, 18, 18)
BLOOM_SOOT_MID: RGB = (44, 40, 38)

# Hide bellows: lighter warm oak paddles contrasting cleanly against rich dark russet leather.
BELLOWS_WOOD_DARK: RGB = (104, 72, 42)
BELLOWS_WOOD_MID: RGB = (152, 112, 66)
BELLOWS_WOOD_LIT: RGB = (190, 148, 96)
BELLOWS_HIDE_DEEP: RGB = (48, 28, 18)
BELLOWS_HIDE_DARK: RGB = (82, 48, 30)
BELLOWS_HIDE_MID: RGB = (114, 68, 44)
BELLOWS_HIDE_LIT: RGB = (146, 94, 62)
BELLOWS_NOZZLE_DARK: RGB = (38, 36, 38)
BELLOWS_NOZZLE_MID: RGB = (70, 68, 70)
BELLOWS_NOZZLE_LIT: RGB = (112, 106, 102)

# Forged dark-grey iron block with muted warm oxide patches (distinct from stone and bright steel).
IRON_DARK: RGB = (50, 50, 54)
IRON_MID: RGB = (84, 84, 88)
IRON_LIT: RGB = (120, 118, 120)
IRON_RIM: RGB = (144, 138, 134)
IRON_OXIDE_DARK: RGB = (92, 54, 36)
IRON_OXIDE_LIT: RGB = (126, 76, 48)


@dataclass(frozen=True)
class CoalOreStyle:
    """Color ramp, dark seating rim, and crystal palette for one new coal ore overlay."""

    rim: RGB
    dark: RGB
    mid: RGB
    light: RGB
    glint: RGB
    accent: RGB
    crystal_dark: RGB
    crystal_mid: RGB
    crystal_light: RGB
    crystal_glint: RGB


# The rim, the middle and the highlight of lignite in loose stones. The other kinds of coal lie
# too deep for any.
LIGNITE_STONES: tuple[RGB, RGB, RGB] = ((36, 22, 14), (114, 74, 42), (168, 122, 74))

COAL_ORE_STYLES: dict[str, CoalOreStyle] = {
    # Lignite (brown coal): warm woody brown, matte fibrous grain, zero metallic blue glare.
    "lignite": CoalOreStyle(
        rim=(34, 21, 13),
        dark=(66, 41, 24),
        mid=(108, 70, 42),
        light=(146, 102, 62),
        glint=(176, 132, 86),
        accent=(46, 28, 16),
        crystal_dark=(62, 38, 22),
        crystal_mid=(118, 78, 46),
        crystal_light=(166, 120, 74),
        crystal_glint=(206, 166, 116),
    ),
    # Anthracite (hard coal): deep glossy jet-black, angular facets, crisp cool-blue glints.
    "anthracite": CoalOreStyle(
        rim=(6, 8, 14),
        dark=(12, 15, 24),
        mid=(24, 31, 48),
        light=(62, 80, 116),
        glint=(168, 198, 242),
        accent=(40, 54, 82),
        crystal_dark=(12, 16, 28),
        crystal_mid=(34, 46, 72),
        crystal_light=(96, 126, 174),
        crystal_glint=(212, 232, 255),
    ),
}


def fire_clay_bed(rng: random.Random) -> Grid:
    """Paint pale grey-white refractory fire clay with subtle bedding and fine charcoal root traces."""
    broad = periodic_field(rng, ((8, 0.85), (4, 0.5), (2, 0.2)))
    clods = periodic_field(rng, ((4, 0.85), (2, 0.4)))
    rows = blank_canvas()
    for y in range(SIZE):
        # Very soft horizontal underclay bedding sells sedimentary origin beneath coal seams.
        bed = (
            math.sin(math.tau * y / SIZE * 2.0) * 0.14
            + math.sin(math.tau * y / SIZE * 5.0) * 0.06
        )
        for x in range(SIZE):
            val = broad[y][x] * 0.58 + clods[y][x] * 0.30 + bed
            if val > 0.20:
                col = blend_rgb(
                    FIRE_CLAY_BASE, FIRE_CLAY_LIT, min(1.0, (val - 0.10) * 1.1)
                )
            elif val < -0.16:
                col = blend_rgb(FIRE_CLAY_BASE, FIRE_CLAY_DARK, min(1.0, -val * 0.85))
            else:
                col = blend_rgb(
                    FIRE_CLAY_BASE, FIRE_CLAY_BUFF, max(0.0, val + 0.14) * 0.52
                )
            paint_pixel(rows, x, y, shift(col, round(val * 9.0) + rng.randint(-3, 3)))

    # Subtle compressed clay pillows keep the surface smooth without looking pebbled.
    for cx, cy in stratified_points(rng, 4):
        rx = rng.uniform(2.6, 4.0)
        ry = rng.uniform(1.4, 2.4)
        polarity = rng.choice((-1, 1))
        for dy in range(-3, 4):
            for dx in range(-4, 5):
                d = math.hypot(dx / rx, dy / ry)
                if d < 1.0:
                    px = int(cx + dx) % SIZE
                    py = int(cy + dy) % SIZE
                    delta = round((1.0 - d) * 5.0 * polarity)
                    paint_wrap(rows, px, py, shift(color_at(rows, px, py), delta))

    # Draw 3 delicate sparse charcoal-black fossilized root wisps typical of underclay seams.
    roots = (
        (3.0, 5.0, 0.38, 13, 6),
        (21.0, 12.0, 1.48, 12, 5),
        (9.0, 24.0, -0.22, 11, -1),
    )
    for sx, sy, base_angle, length, branch_step in roots:
        px, py = sx, sy
        angle = base_angle
        for step in range(length):
            angle += rng.uniform(-0.18, 0.18)
            ix, iy = round(px) % SIZE, round(py) % SIZE
            t = step / max(1, length - 1)
            # Taper root opacity softly at both tips so strands read like real fine hairlines.
            strength = 0.86 if 0.12 < t < 0.82 else 0.56
            tx, ty = (ix + 1) % SIZE, iy
            paint_wrap(
                rows,
                tx,
                ty,
                blend_rgb(color_at(rows, tx, ty), FIRE_CLAY_ROOT_HALO, 0.22),
            )
            paint_wrap(
                rows,
                ix,
                iy,
                blend_rgb(
                    color_at(rows, ix, iy),
                    shift(FIRE_CLAY_ROOT, rng.randint(-6, 8)),
                    strength,
                ),
            )
            if step == branch_step:
                bx, by = px, py
                b_ang = angle + rng.choice((-0.68, 0.68))
                for b_step in range(5):
                    bx += math.cos(b_ang) * 0.92
                    by += math.sin(b_ang) * 0.92
                    b_ang += rng.uniform(-0.15, 0.15)
                    bix, biy = round(bx) % SIZE, round(by) % SIZE
                    paint_wrap(
                        rows,
                        bix,
                        biy,
                        blend_rgb(
                            color_at(rows, bix, biy),
                            FIRE_CLAY_ROOT,
                            0.72 - b_step * 0.10,
                        ),
                    )
            px += math.cos(angle) * 0.95
            py += math.sin(angle) * 0.95

    # Tiny warm buff & quartz grog flecks keep it matte and earthy.
    for _ in range(12):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        paint_pixel(rows, x, y, shift(FIRE_CLAY_BUFF, rng.randint(-6, 4)))
    for _ in range(8):
        x, y = rng.randrange(SIZE), rng.randrange(SIZE)
        paint_pixel(rows, x, y, shift(FIRE_CLAY_LIT, rng.randint(2, 8)))
    return rows


class CoalOrePainter(OverlayPainter):
    """Paint seamless lignite (woody brown) or anthracite (faceted jet-blue) ore overlays."""

    def __init__(self, ore: str, grade: str, target_cover: float) -> None:
        """Store ore identity, grade key, and target opaque coverage fraction."""
        super().__init__(ore, grade, target_cover)
        self.style = COAL_ORE_STYLES[ore]

    def _lignite_score(self, rng: random.Random) -> list[list[float]]:
        """Score irregular woody peat/lignite seams that read distinct from coal lumps."""
        base = periodic_field(rng, ((16, 0.55), (8, 0.95), (4, 0.65)))
        grain = periodic_field(rng, ((4, 0.7), (2, 0.35)))
        # Wide broken horizontal woody seams evoke compressed fossilized timber layers.
        blobs = self._scatter(
            rng,
            count=4,
            radius_range=(2.8, 4.9),
            stretch_ranges=((1.9, 2.8), (0.65, 1.05)),
            min_dist=8.0,
            angle_range=(-0.22, 0.22),
            shrink=0.04,
        )
        score = [[0.0] * SIZE for _ in range(SIZE)]
        for y in range(SIZE):
            for x in range(SIZE):
                best = self._blob_max(x, y, blobs)
                wood_band = (
                    math.sin(math.tau * y / SIZE * 3.0 + base[y][x] * 3.1) * 0.20
                )
                score[y][x] = (
                    best * 0.82 + base[y][x] * 0.62 + grain[y][x] * 0.22 + wood_band
                )
        return score

    def _anthracite_score(self, rng: random.Random) -> list[list[float]]:
        """Score crisp angular faceted blocks evoking hard conchoidal anthracite."""
        base = periodic_field(rng, ((8, 0.65), (4, 0.45)))
        # Fewer, slightly bolder rotated faceted plates read clearly at mining distance.
        blobs = self._scatter(
            rng,
            count=5,
            radius_range=(3.2, 5.0),
            stretch_ranges=((0.85, 1.45), (0.65, 1.05)),
            min_dist=7.5,
            angle_range=(0.25, 1.35),
            shrink=0.04,
        )
        score = [[0.0] * SIZE for _ in range(SIZE)]
        for y in range(SIZE):
            for x in range(SIZE):
                best = -2.0
                for cx, cy, r, sx, sy, ca, sa in blobs:
                    dx = x - cx
                    dy = y - cy
                    if dx > SIZE / 2:
                        dx -= SIZE
                    elif dx < -SIZE / 2:
                        dx += SIZE
                    if dy > SIZE / 2:
                        dy -= SIZE
                    elif dy < -SIZE / 2:
                        dy += SIZE
                    rx = abs((dx * ca + dy * sa) / max(0.7, sx))
                    ry = abs((-dx * sa + dy * ca) / max(0.7, sy))
                    # Hard L1/Linf faceted metric gives sharp straight crystal edges.
                    dist = (0.58 * (rx + ry) + 0.42 * max(rx, ry)) / max(1.0, r)
                    best = max(best, 1.0 - dist)
                score[y][x] = best * 1.12 + base[y][x] * 0.24
        return score

    def _mask(self, rng: random.Random) -> list[list[bool]]:
        """Threshold raw score field so dilated mask matches target_cover."""
        raw = (
            self._lignite_score(rng)
            if self.ore == "lignite"
            else self._anthracite_score(rng)
        )
        return self._grow(raw)

    def paint(self, *, crystal: bool) -> Grid:
        """Render a deterministic 32x32 transparent RGBA coal ore overlay."""
        rng = random.Random(f"ironworks_ore:{self.ore}")
        grade_rng = random.Random(f"ironworks_ore:{self.ore}:{self.grade}")
        mask = self._mask(rng)
        tone = periodic_field(rng, ((8, 0.7), (4, 0.55), (2, 0.3)))
        rows = blank_canvas()
        st = self.style

        # Dark recessed seating border around contiguous patches.
        for y in range(SIZE):
            for x in range(SIZE):
                if mask[y][x]:
                    continue
                if any(
                    mask[(y + dy) % SIZE][(x + dx) % SIZE]
                    for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))
                ):
                    below = mask[(y - 1) % SIZE][x] or mask[y][(x - 1) % SIZE]
                    if self.ore == "lignite":
                        # Softer crumbly brown rim avoids looking like smooth dark chocolate chips.
                        alpha = 202 if below else 160
                    else:
                        alpha = 232 if below else 194
                    rows[y, x] = (*shift(st.rim, grade_rng.randint(-3, 3)), alpha)

        # Shade interior according to mineral structure: woody striations vs sharp glassy facets.
        for y in range(SIZE):
            for x in range(SIZE):
                if not mask[y][x]:
                    continue
                lit_edge = (not mask[(y - 1) % SIZE][x]) or (
                    not mask[y][(x - 1) % SIZE]
                )
                shadow_edge = (not mask[(y + 1) % SIZE][x]) or (
                    not mask[y][(x + 1) % SIZE]
                )
                n_val = tone[y][x]
                if self.ore == "lignite":
                    # Clear horizontal woody grain stripes with crumbly brown tones.
                    grain = (y + round(n_val * 1.4)) % 3
                    if grain == 0:
                        col = blend_rgb(st.dark, st.accent, 0.52)
                    elif grain == 1:
                        col = blend_rgb(st.mid, st.dark, max(0.0, -n_val * 0.45))
                    else:
                        col = blend_rgb(st.mid, st.light, 0.48 + max(0.0, n_val * 0.4))
                    if lit_edge and not shadow_edge:
                        col = blend_rgb(col, st.glint, 0.32)
                    elif shadow_edge and not lit_edge:
                        col = blend_rgb(col, st.dark, 0.42)
                    # Occasional lighter woody splinter pixel keeps matte texture alive.
                    if grain == 2 and (x * 5 + y * 3) % 11 == 0:
                        col = blend_rgb(col, st.glint, 0.48)
                else:
                    # Anthracite: jet-black stepped conchoidal planes with crisp cool-blue highlights.
                    facet = (x + y * 2) % 5
                    if lit_edge and not shadow_edge:
                        col = st.light
                        if not mask[(y - 1) % SIZE][x] and not mask[y][(x - 1) % SIZE]:
                            col = st.glint
                    elif shadow_edge and not lit_edge:
                        col = st.dark
                    elif facet in (0, 1) and n_val > -0.05:
                        col = blend_rgb(st.mid, st.accent, 0.58)
                    elif n_val > 0.34:
                        col = st.light
                    else:
                        col = blend_rgb(
                            st.dark, st.mid, max(0.0, min(1.0, 0.45 + n_val * 0.5))
                        )
                    # Sharp cool specular slash sells glassy hard coal luster.
                    if lit_edge and grade_rng.random() < 0.38:
                        col = st.glint
                    elif facet == 0 and n_val > 0.24:
                        col = blend_rgb(col, st.glint, 0.72)

                paint_pixel(rows, x, y, shift(col, grade_rng.randint(-4, 4)))

        if crystal:
            self._add_crystals(rows, mask)
        return rows

    def _add_crystals(self, rows: Grid, mask: list[list[bool]]) -> None:
        """Stamp crisp protruding mineral shards onto existing ore clusters."""
        st = self.style
        candidates = [
            (x, y)
            for y in range(SIZE)
            for x in range(SIZE)
            if mask[y][x]
            and sum(
                mask[(y + dy) % SIZE][(x + dx) % SIZE]
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))
            )
            >= 2
        ]
        if not candidates:
            return
        rng = random.Random(f"ironworks_crystal:{self.ore}:{self.grade}")
        rng.shuffle(candidates)
        count = {"poor": 2, "medium": 3, "rich": 4, "bountiful": 5}[self.grade]
        placed: list[tuple[int, int]] = []
        for cx, cy in candidates:
            if len(placed) >= count:
                break
            if any(
                min(abs(cx - px), SIZE - abs(cx - px))
                + min(abs(cy - py), SIZE - abs(cy - py))
                < 9
                for px, py in placed
            ):
                continue
            placed.append((cx, cy))
            tilt = rng.choice((-1, 1))
            prism = [
                (0, 0, st.crystal_dark),
                (1, 0, st.crystal_mid),
                (0, -1, st.crystal_mid),
                (1, -1, st.crystal_light),
                (tilt, -2, st.crystal_light),
                (tilt + 1, -2, st.crystal_dark),
                (tilt, -3, st.crystal_glint),
            ]
            for dx, dy, _col in prism:
                px, py = (cx + dx) % SIZE, (cy + dy) % SIZE
                for rx, ry in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                    nx, ny = (px + rx) % SIZE, (py + ry) % SIZE
                    if rows[ny, nx, 3] == 0:
                        rows[ny, nx] = (*st.rim, 224)
            for dx, dy, col in prism:
                px, py = (cx + dx) % SIZE, (cy + dy) % SIZE
                paint_pixel(rows, px, py, col)


def lignite_shade(dx: int, dy: int) -> RGB | None:
    """Darken the lower side of a pocket of lignite."""
    return COAL_ORE_STYLES["lignite"].dark if dy == 1 and dx >= 0 else None


def fire_brick_raw(rng: random.Random) -> Grid:
    """Paint wet unfired refractory brick in muted damp grey-beige clay with bevelled edges."""
    field = periodic_field(rng, ((8, 0.75), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            col = (
                blend_rgb(RAW_BRICK_BASE, RAW_BRICK_LIT, min(1.0, val * 0.7))
                if val > 0.05
                else blend_rgb(RAW_BRICK_BASE, RAW_BRICK_DARK, min(1.0, -val * 0.7))
            )
            # Soft damp sheen streaks suggest wet hand-moulded clay.
            if (x + y * 2) % 13 == 0 and val > -0.1:
                col = blend_rgb(col, RAW_BRICK_LIT, 0.35)
            # Crisp 1px moulded brick rim reads clearly in stacked 3D form.
            if x == 0 or y == 0:
                col = blend_rgb(col, RAW_BRICK_LIT, 0.32)
            elif x == SIZE - 1 or y == SIZE - 1:
                col = blend_rgb(col, RAW_BRICK_DARK, 0.45)
            elif x == 1 or y == 1:
                col = blend_rgb(col, RAW_BRICK_LIT, 0.14)
            elif x == SIZE - 2 or y == SIZE - 2:
                col = blend_rgb(col, RAW_BRICK_DARK, 0.22)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    # Sparse grog specks ground the wet fire clay texture.
    for _ in range(12):
        x, y = rng.randint(2, SIZE - 3), rng.randint(2, SIZE - 3)
        paint_pixel(rows, x, y, shift(RAW_BRICK_DARK, -8))
    return rows


def fire_brick_fired(rng: random.Random) -> Grid:
    """Paint kiln-fired pale yellow-white refractory brick with subtle warm scorch marks."""
    field = periodic_field(rng, ((8, 0.75), (4, 0.5), (2, 0.2)))
    scorch_field = periodic_field(rng, ((16, 0.7), (8, 0.8), (4, 0.35)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            col = (
                blend_rgb(FIRED_BRICK_BASE, FIRED_BRICK_LIT, min(1.0, val * 0.75))
                if val > 0.04
                else blend_rgb(
                    FIRED_BRICK_BASE, FIRED_BRICK_DARK, min(1.0, -val * 0.72)
                )
            )
            # Warm toasted kiln blush near one corner/band sells real pit-kiln firing.
            edge_heat = max(0.0, (x + y - 34) / 28.0) * 0.55
            scorch = max(0.0, scorch_field[y][x] - 0.16) * 0.85 + edge_heat
            if scorch > 0.52:
                col = blend_rgb(col, FIRED_BRICK_CHAR, min(0.75, (scorch - 0.4) * 1.1))
            elif scorch > 0.20:
                col = blend_rgb(col, FIRED_BRICK_SCORCH, min(0.68, scorch * 0.9))
            # Crisp bevel highlights separate each brick in the stacked pile.
            if x == 0 or y == 0:
                col = blend_rgb(col, FIRED_BRICK_LIT, 0.38)
            elif x == SIZE - 1 or y == SIZE - 1:
                col = blend_rgb(col, FIRED_BRICK_DARK, 0.48)
            elif x == SIZE - 2 or y == SIZE - 2:
                col = blend_rgb(col, FIRED_BRICK_DARK, 0.2)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    # Restrained fine chamotte/quartz grog grains across the fired ceramic face.
    for _ in range(10):
        x, y = rng.randint(2, SIZE - 3), rng.randint(2, SIZE - 3)
        paint_pixel(
            rows,
            x,
            y,
            blend_rgb(
                color_at(rows, x, y),
                FIRED_BRICK_LIT if rng.random() < 0.6 else FIRED_BRICK_SCORCH,
                0.55,
            ),
        )
    return rows


def bloomery_brick(rng: random.Random) -> Grid:
    """Paint running-bond pale refractory firebrick masonry with subtle mortar and kiln blush."""
    field = periodic_field(rng, ((8, 0.75), (4, 0.45), (2, 0.2)))
    rows = blank_canvas()
    course_h = 8
    brick_w = 16
    for y in range(SIZE):
        course = y // course_h
        ly = y % course_h
        # Slight horizontal offset every alternate course for authentic running bond.
        x_shift = (brick_w // 2) if (course % 2 == 1) else 0
        # Gentle soot grounding along the lowest edge.
        base_soot = max(0.0, (y - 24) / 14.0) * 0.34
        for x in range(SIZE):
            bx = (x + x_shift) // brick_w
            lx = (x + x_shift) % brick_w
            # Deterministic subtle per-brick tint variation keeps masonry lively and natural.
            b_hash = ((course * 37 + bx * 17) % 9) - 4
            if ly == course_h - 1 or lx == brick_w - 1:
                col = shift(BLOOM_MORTAR, rng.randint(-4, 4))
            else:
                val = field[y][x]
                col = blend_rgb(
                    FIRED_BRICK_DARK,
                    FIRED_BRICK_LIT,
                    max(0.0, min(1.0, 0.56 + val * 0.28 + b_hash * 0.045)),
                )
                # Occasional warm toasted brick mimics high-temperature bloomery lining.
                if (course + bx) % 5 == 0:
                    col = blend_rgb(col, FIRED_BRICK_SCORCH, 0.26)
                elif (course * 3 + bx) % 7 == 0:
                    col = blend_rgb(col, FIRED_BRICK_BASE, 0.35)
                # Crisp top-left bevel and lower shadow edge inside each brick.
                if ly == 0 or lx == 0:
                    col = blend_rgb(col, FIRED_BRICK_LIT, 0.32)
                elif ly == course_h - 2 or lx == brick_w - 2:
                    col = blend_rgb(col, FIRED_BRICK_DARK, 0.28)
                col = shift(col, rng.randint(-3, 3))
            if base_soot > 0.0:
                col = blend_rgb(col, BLOOM_SOOT_MID, base_soot)
            paint_pixel(rows, x, y, col)
    return rows


def bloomery_soot(rng: random.Random) -> Grid:
    """Paint dark soot-blackened refractory interior cavity and chimney bore."""

    def touch(col: RGB, _x: int, _y: int) -> RGB:
        """Scatter sparse muted ash specks over deep charcoal soot."""
        if rng.random() < 0.02:
            return (68, 62, 56)
        return col

    return mottled(
        rng,
        BLOOM_SOOT_DARK,
        BLOOM_SOOT_MID,
        0.38,
        0.36,
        ((8, 0.7), (4, 0.5), (2, 0.25)),
        4,
        touch,
    )


def bloomery_embers(rng: random.Random) -> Grid:
    """Generate a 16-frame intense orange-red bloomery hearth glow strip."""
    lumps = periodic_field(rng, ((4, 0.9), (2, 0.65)))
    drift = periodic_field(rng, ((8, 0.85), (4, 0.45)))
    frames = []
    for frame in range(EMBER_FRAMES):
        phase = math.tau * frame / EMBER_FRAMES
        tile = blank_canvas()
        for y in range(SIZE):
            # Hotter golden-orange core near the lower arch bed, deeper red-black near the lintel.
            floor_boost = max(0.0, (y - 6) / 26.0) * 0.44
            for x in range(SIZE):
                wave = 0.5 + 0.5 * math.sin(phase + drift[y][x] * 4.0 + x * 0.28)
                heat = 0.20 + floor_boost + 0.36 * lumps[y][x] + 0.28 * wave
                if heat > 0.86:
                    col: RGB = (255, 224, 112)
                elif heat > 0.66:
                    col = (248, 134, 28)
                elif heat > 0.44:
                    col = (204, 58, 16)
                elif heat > 0.28:
                    col = (118, 28, 14)
                else:
                    col = shift(CHAR_DARK, round((lumps[y][x] + 1.0) * 6.0))
                paint_pixel(tile, x, y, col)
        frames.append(tile)
    return np.concatenate(frames)


def bellows_wood(rng: random.Random) -> Grid:
    """Paint thick warm oak bellows paddles with clean grain and edge iron tacks."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.2)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = 0.5 + 0.36 * field[y][x]
            col = blend_rgb(
                BELLOWS_WOOD_DARK, BELLOWS_WOOD_MID, max(0.0, min(1.0, val * 1.12))
            )
            band = (x + (y // 8)) % 6
            if band == 0:
                col = blend_rgb(col, BELLOWS_WOOD_DARK, 0.36)
            elif band == 3:
                col = blend_rgb(col, BELLOWS_WOOD_LIT, 0.26)
            if x in (0, SIZE - 1) or y in (0, SIZE - 1):
                col = blend_rgb(col, BELLOWS_WOOD_DARK, 0.38)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    # Small brass/iron tack studs along the wooden edges fasten the leather pleats.
    for px in (4, 12, 20, 28):
        for py in (2, 29):
            paint_pixel(rows, px, py, BELLOWS_NOZZLE_LIT)
            paint_pixel(rows, px, py + 1, BELLOWS_NOZZLE_DARK)
    return rows


def bellows_hide(rng: random.Random) -> Grid:
    """Paint accordion-pleated tanned russet leather with crisp horizontal fold creases."""
    field = periodic_field(rng, ((8, 0.65), (4, 0.45), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        pleat_y = y % 8
        for x in range(SIZE):
            val = field[y][x]
            if pleat_y in (0, 7):
                col = BELLOWS_HIDE_DEEP
            elif pleat_y == 1:
                col = BELLOWS_HIDE_DARK
            elif pleat_y in (3, 4):
                col = blend_rgb(BELLOWS_HIDE_MID, BELLOWS_HIDE_LIT, 0.45 + val * 0.25)
            else:
                col = blend_rgb(BELLOWS_HIDE_DARK, BELLOWS_HIDE_MID, 0.55 + val * 0.28)
            paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
    return rows


def bellows_nozzle(rng: random.Random) -> Grid:
    """Paint blackened forged iron tuyere nozzle with brushed rim and soot shading."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            val = 0.5 + 0.35 * field[y][x]
            col = blend_rgb(
                BELLOWS_NOZZLE_DARK, BELLOWS_NOZZLE_MID, max(0.0, min(1.0, val * 1.15))
            )
            if y in (0, 1) or x in (0, 1):
                col = blend_rgb(col, BELLOWS_NOZZLE_LIT, 0.35)
            elif y in (SIZE - 2, SIZE - 1):
                col = blend_rgb(col, BELLOWS_NOZZLE_DARK, 0.45)
            if (x + y * 2) % 10 == 0:
                col = blend_rgb(col, BELLOWS_NOZZLE_LIT, 0.22)
            paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
    return rows


def forged_iron_block(rng: random.Random) -> Grid:
    """Paint solid hammered dark-grey iron with planished dimples, bevel rim, and warm oxide spots."""
    field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.2)))
    oxide = periodic_field(rng, ((8, 0.85), (4, 0.5)))
    rows = blank_canvas()
    # Staggered broad hammer-peen craters match smithing.py copper/bronze metal blocks.
    dimples = (
        (5, 6, 4.0, -12),
        (15, 5, 4.2, 10),
        (25, 7, 3.8, -10),
        (9, 15, 4.4, -14),
        (21, 14, 4.0, 11),
        (29, 17, 3.6, -11),
        (4, 25, 4.0, 10),
        (15, 24, 4.2, -13),
        (26, 26, 4.0, 11),
    )
    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            col = (
                blend_rgb(IRON_MID, IRON_LIT, min(1.0, val * 0.78))
                if val > 0.05
                else blend_rgb(IRON_MID, IRON_DARK, min(1.0, -val * 0.74))
            )
            shade = rng.randint(-3, 3)
            for cx, cy, rad, amp in dimples:
                d = math.hypot(x - cx, y - cy)
                if d < rad:
                    t = d / rad
                    shade += round(abs(amp) * 0.42 if t > 0.74 else amp * (1.0 - t))
            # Subtle warm mill-scale / rust oxide patches tucked organically in recesses.
            ox_val = oxide[y][x]
            if ox_val > 0.34:
                ox_col = blend_rgb(
                    IRON_OXIDE_DARK, IRON_OXIDE_LIT, min(1.0, (ox_val - 0.34) * 3.0)
                )
                col = blend_rgb(col, ox_col, min(0.58, (ox_val - 0.3) * 1.4))
            # Crisp metallic bevel border prevents iron anvils from looking like carved stone.
            if x == 0 or y == 0:
                col = blend_rgb(col, IRON_RIM, 0.34)
            elif x == SIZE - 1 or y == SIZE - 1:
                col = blend_rgb(col, IRON_DARK, 0.38)
            paint_pixel(rows, x, y, shift(col, shade))
    # Restrained dark warm oxide accents in corner seams.
    for px, py in ((2, 29), (3, 29), (28, 2), (29, 3), (3, 3), (29, 28)):
        paint_pixel(
            rows, px, py, blend_rgb(color_at(rows, px, py), IRON_OXIDE_LIT, 0.42)
        )
    return rows


class CardBuilder:
    """Assemble moving models of shaded cards, which turn around the middle of the cell."""

    @staticmethod
    def _card(
        texture: str,
        low: tuple[float, float, float],
        high: tuple[float, float, float],
        uv: tuple[int, int, int, int],
        *,
        pivot: tuple[float, float, float] = PIVOT,
        rotate: tuple[float, float, float] = (0.0, 0.0, 0.0),
        shade: tuple[float, float] = (0.93, 0.93),
    ) -> Card:
        """Create one double-sided shaded model card."""
        return {
            "texture": texture,
            "from": list(low),
            "to": list(high),
            "uv": list(uv),
            "pivot": list(pivot),
            "rotate": list(rotate),
            "shade": list(shade),
        }

    def _box(
        self,
        texture: str,
        x0: float,
        y0: float,
        z0: float,
        x1: float,
        y1: float,
        z1: float,
        *,
        pivot: tuple[float, float, float] = PIVOT,
        uv: tuple[int, int, int, int] = (0, 0, 32, 32),
        faces: str = "nsewud",
        rotate: tuple[float, float, float] = (0.0, 0.0, 0.0),
        shade_top: float = 0.98,
        shade_side: float = 0.93,
        shade_end: float = 0.88,
    ) -> list[Card]:
        """Emit up to six flat cards forming a box, rotated around pivot."""
        out: list[Card] = []
        if "n" in faces:
            out.append(
                self._card(
                    texture,
                    (x0, y0, z0),
                    (x1, y1, z0),
                    uv,
                    pivot=pivot,
                    rotate=rotate,
                    shade=(shade_end, shade_end),
                )
            )
        if "s" in faces:
            out.append(
                self._card(
                    texture,
                    (x0, y0, z1),
                    (x1, y1, z1),
                    uv,
                    pivot=pivot,
                    rotate=rotate,
                    shade=(shade_end, shade_end),
                )
            )
        if "w" in faces:
            out.append(
                self._card(
                    texture,
                    (x0, y0, z0),
                    (x0, y1, z1),
                    uv,
                    pivot=pivot,
                    rotate=rotate,
                    shade=(shade_side, shade_side),
                )
            )
        if "e" in faces:
            out.append(
                self._card(
                    texture,
                    (x1, y0, z0),
                    (x1, y1, z1),
                    uv,
                    pivot=pivot,
                    rotate=rotate,
                    shade=(shade_side, shade_side),
                )
            )
        if "u" in faces:
            out.append(
                self._card(
                    texture,
                    (x0, y1, z0),
                    (x1, y1, z1),
                    uv,
                    pivot=pivot,
                    rotate=rotate,
                    shade=(shade_top, shade_top),
                )
            )
        if "d" in faces:
            out.append(
                self._card(
                    texture,
                    (x0, y0, z0),
                    (x1, y0, z1),
                    uv,
                    pivot=pivot,
                    rotate=rotate,
                    shade=(shade_end, shade_end),
                )
            )
        return out


class HelveModelBuilder(CardBuilder):
    """Assemble the rotating cam shaft and pivoting hammer arm models for the helve hammer."""

    def cam(self) -> tuple[dict[str, str], list[Card]]:
        """Build the Z-axis 3-tooth helve cam shaft (4x4 axle z=0..16, lugs z=6..10 reaching R=8)."""
        pivot = (8.0, 8.0, 8.0)
        textures = {
            "axle": "block/power_axle",
            "wood": "block/power_oak_dark",
            "cog": "block/power_cog",
            "bronze": "block/power_bronze",
            "iron": "block/iron",
        }
        cards: list[Card] = []
        # Open-ended 4x4 square shaft along Z matching axle.json.
        cards.extend(
            self._box(
                "axle", 6.0, 6.0, 0.0, 10.0, 10.0, 16.0, pivot=pivot, faces="ewud"
            )
        )
        # Reinforced wooden cam collar at z=5.6..10.4 with bronze binding hoops.
        cards.extend(
            self._box(
                "wood",
                5.0,
                5.0,
                5.6,
                11.0,
                11.0,
                10.4,
                pivot=pivot,
                shade_top=0.95,
                shade_side=0.91,
                shade_end=0.87,
            )
        )
        cards.extend(
            self._box(
                "bronze",
                4.8,
                4.8,
                5.7,
                11.2,
                11.2,
                6.35,
                pivot=pivot,
                faces="ewud",
                shade_top=0.97,
            )
        )
        cards.extend(
            self._box(
                "bronze",
                4.8,
                4.8,
                9.65,
                11.2,
                11.2,
                10.3,
                pivot=pivot,
                faces="ewud",
                shade_top=0.97,
            )
        )
        # Three hornbeam cam wipers spaced 120 degrees apart, tip radius 8.0 (x=16.0) at z=6..10.
        for angle in (0.0, 120.0, 240.0):
            cards.extend(
                self._box(
                    "cog",
                    10.8,
                    6.8,
                    6.0,
                    15.5,
                    9.2,
                    10.0,
                    pivot=pivot,
                    uv=(0, 0, 24, 16),
                    faces="nseud",
                    rotate=(0.0, 0.0, angle),
                    shade_top=0.98,
                    shade_side=0.93,
                    shade_end=0.89,
                )
            )
            # Forged iron wear cap at radius 7.5..8.0 protects the wooden cam tooth tip.
            cards.extend(
                self._box(
                    "iron",
                    15.5,
                    6.85,
                    6.1,
                    16.0,
                    9.15,
                    9.9,
                    pivot=pivot,
                    uv=(0, 0, 16, 16),
                    faces="nseud",
                    rotate=(0.0, 0.0, angle),
                    shade_top=0.96,
                    shade_side=0.91,
                    shade_end=0.87,
                )
            )
        return textures, cards

    def arm(self) -> tuple[dict[str, str], list[Card]]:
        """Build the north-facing helve hammer beam and bronze head resting at impact position."""
        pivot = (8.0, 17.0, 14.0)
        textures = {
            "oak": "block/power_oak",
            "wood": "block/power_oak_dark",
            "bronze": "block/tin_bronze",
            "hoop": "block/power_bronze",
            "iron": "block/iron",
        }
        cards: list[Card] = []
        # Long oak helve beam: x=6..10 (4 wide), y=15.5..18.5 (3 tall), z=-12..15.
        cards.extend(
            self._box(
                "oak",
                6.0,
                15.5,
                -12.0,
                10.0,
                18.5,
                15.0,
                pivot=pivot,
                shade_top=0.98,
                shade_side=0.93,
                shade_end=0.88,
            )
        )
        # Rear pivot trunnion pin resting directly on the y=16 pillow caps (x=2.2..13.8).
        cards.extend(
            self._box(
                "iron",
                2.2,
                16.0,
                13.0,
                13.8,
                18.0,
                15.0,
                pivot=pivot,
                uv=(0, 0, 24, 12),
                shade_top=0.95,
                shade_side=0.90,
                shade_end=0.86,
            )
        )
        # Reinforced bronze collar flanking the rear pivot joint on the beam.
        cards.extend(
            self._box(
                "hoop",
                5.6,
                15.1,
                12.4,
                10.4,
                18.9,
                15.3,
                pivot=pivot,
                uv=(0, 0, 32, 16),
                faces="nsud",
                shade_top=0.97,
                shade_end=0.90,
            )
        )
        # Forged iron strike shoe underneath where the rotating cam teeth lift the beam.
        cards.extend(
            self._box(
                "iron",
                5.8,
                15.15,
                4.5,
                10.2,
                15.5,
                11.5,
                pivot=pivot,
                uv=(0, 0, 24, 16),
                faces="nseud",
                shade_top=0.92,
                shade_side=0.88,
                shade_end=0.85,
            )
        )
        # Heavy forged bronze hammer head centered at z=-8 (above the anvil center).
        # Bottom face sits strictly at y=14.0, top at y=21.0, width x=4..12, depth z=-11..-5.
        cards.extend(
            self._box(
                "bronze",
                4.0,
                14.0,
                -11.0,
                12.0,
                21.0,
                -5.0,
                pivot=pivot,
                shade_top=0.99,
                shade_side=0.93,
                shade_end=0.89,
            )
        )
        # Iron binding collars clamp the bronze head solidly to the helve beam front and back.
        for z0, z1 in ((-5.0, -3.7), (-11.9, -11.0)):
            cards.extend(
                self._box(
                    "iron",
                    5.6,
                    15.1,
                    z0,
                    10.4,
                    18.9,
                    z1,
                    pivot=pivot,
                    uv=(0, 0, 24, 16),
                    faces="ewud",
                    shade_top=0.96,
                    shade_side=0.90,
                )
            )
        # Vertical iron wedge strap wrapping over the top and cheeks of the bronze head.
        cards.extend(
            self._box(
                "iron",
                3.85,
                15.2,
                -8.7,
                12.15,
                21.2,
                -7.3,
                pivot=pivot,
                uv=(0, 0, 16, 24),
                faces="nsewud",
                shade_top=0.97,
                shade_side=0.91,
                shade_end=0.88,
            )
        )
        # Dark oak nose wedge peg locking the beam tip forward of the head.
        cards.extend(
            self._box(
                "wood",
                6.8,
                16.2,
                -12.5,
                9.2,
                17.8,
                -12.0,
                pivot=pivot,
                uv=(0, 0, 16, 12),
                faces="nwud",
                shade_top=0.94,
                shade_end=0.87,
            )
        )
        return textures, cards


def emit_model(
    out: Output, name: str, textures: dict[str, str], cards: list[Card]
) -> None:
    """Emit a card model, trimming via Output when all sheets are present in this run."""
    if all(f"{TEXTURES}/{tex}.png" in out.files for tex in textures.values()):
        out.model(name, textures, cards)
    else:
        # All referenced power/metal block sheets are opaque 32x32 tiles, so untrimmed UVs match.
        out.add(f"{PACK}/models/{name}.json", model_text(textures, cards).encode())


def build(out: Output) -> None:
    """Collect all bloomery ironworks textures and the two animated helve hammer models."""
    painters = {
        "fire_clay_bed": fire_clay_bed,
        "ore_stones_lignite": partial(ore_stones_side, LIGNITE_STONES),
        "ore_stones_lignite_top": partial(
            ore_stones_top, LIGNITE_STONES, lignite_shade
        ),
        "fire_brick_raw": fire_brick_raw,
        "fire_brick_fired": fire_brick_fired,
        "bloomery_brick": bloomery_brick,
        "bloomery_soot": bloomery_soot,
        "bloomery_embers": bloomery_embers,
        "bellows_wood": bellows_wood,
        "bellows_hide": bellows_hide,
        "bellows_nozzle": bellows_nozzle,
        "iron": forged_iron_block,
    }
    for ore in COAL_ORE_STYLES:
        for grade, cover in ORE_GRADES:
            painter = CoalOrePainter(ore, grade, cover)
            painters[f"ore_{ore}_{grade}"] = partial(
                lambda _rng, p: p.paint(crystal=False), p=painter
            )
            painters[f"ore_{ore}_{grade}_crystal"] = partial(
                lambda _rng, p: p.paint(crystal=True), p=painter
            )
    out.paint(f"{TEXTURES}/block", "ironworks", painters)

    builder = HelveModelBuilder()
    for name, make in (
        ("power/helve-cam", builder.cam),
        ("power/helve-arm", builder.arm),
    ):
        textures, cards = make()
        emit_model(out, name, textures, cards)
