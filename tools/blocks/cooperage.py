"""Paint cooperage, gutter, clay pipe, tanning, backpack, small bellows and liquid textures."""

from __future__ import annotations

import math
import random
from dataclasses import dataclass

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
from pottery import CLAY_FIRED_BASE, CLAY_FIRED_DARK, CLAY_FIRED_SOOT, CLAY_FIRED_WARM

# Soaked dark oak lining inside the open barrel.
BARREL_INSIDE_DARK: RGB = (46, 30, 20)
BARREL_INSIDE_MID: RGB = (68, 46, 30)
BARREL_INSIDE_LIT: RGB = (88, 60, 40)

# Carved timber gutter palette: slightly weathered oak apart from golden planks.
GUTTER_DARK: RGB = (74, 52, 34)
GUTTER_MID: RGB = (116, 84, 54)
GUTTER_LIT: RGB = (148, 110, 72)
GUTTER_INSIDE_DARK: RGB = (48, 36, 26)
GUTTER_INSIDE_MID: RGB = (72, 54, 38)
GUTTER_INSIDE_LIT: RGB = (92, 70, 50)
IRON_STRAP_DARK: RGB = (46, 44, 46)
IRON_STRAP_LIT: RGB = (108, 104, 100)

# Raw wet pipe clay (muted grey-beige / red-brown clay echoing fire_brick_raw).
PIPE_RAW_DARK: RGB = (118, 98, 84)
PIPE_RAW_MID: RGB = (150, 128, 110)
PIPE_RAW_LIT: RGB = (176, 154, 134)
PIPE_BORE_DARK: RGB = (30, 18, 14)
PIPE_BORE_MID: RGB = (52, 32, 24)

# Oiled oak spigot wood and warm burnished copper fittings.
TAP_WOOD_DARK: RGB = (72, 46, 28)
TAP_WOOD_MID: RGB = (112, 74, 44)
TAP_WOOD_LIT: RGB = (146, 102, 62)
COPPER_DARK: RGB = (132, 70, 38)
COPPER_MID: RGB = (188, 110, 62)
COPPER_LIT: RGB = (232, 162, 102)
COPPER_SPEC: RGB = (248, 200, 144)

# Scraping beam: dark rough-hewn oak frame vs pale burnished heartwood working ridge.
BEAM_DARK: RGB = (64, 44, 28)
BEAM_MID: RGB = (98, 68, 44)
BEAM_LIT: RGB = (128, 92, 60)
BEAM_SMOOTH_DARK: RGB = (162, 132, 92)
BEAM_SMOOTH_MID: RGB = (196, 166, 122)
BEAM_SMOOTH_LIT: RGB = (224, 196, 150)

# Leather backpack: saddle brown body, darker oiled flap, dark bridle straps, soft linen stitch.
PACK_DARK: RGB = (88, 52, 30)
PACK_MID: RGB = (128, 78, 44)
PACK_LIT: RGB = (160, 104, 62)
PACK_FLAP_DARK: RGB = (64, 36, 22)
PACK_FLAP_MID: RGB = (98, 58, 34)
PACK_FLAP_LIT: RGB = (128, 80, 48)
PACK_STRAP_DARK: RGB = (46, 28, 18)
PACK_STRAP_MID: RGB = (74, 46, 28)
PACK_STRAP_LIT: RGB = (102, 66, 42)
PACK_STITCH: RGB = (182, 154, 112)

# Small bellows: refined planed warm wood, russet-red tanned leather pleats, bright copper tuyere.
SMALL_WOOD_DARK: RGB = (104, 66, 40)
SMALL_WOOD_MID: RGB = (150, 100, 60)
SMALL_WOOD_LIT: RGB = (188, 134, 86)
SMALL_HIDE_DEEP: RGB = (66, 26, 22)
SMALL_HIDE_DARK: RGB = (108, 44, 32)
SMALL_HIDE_MID: RGB = (146, 62, 42)
SMALL_HIDE_LIT: RGB = (176, 86, 58)


@dataclass(frozen=True)
class LiquidStyle:
    """Color ramp and surface accents for a seamlessly tileable 32x32 opaque liquid tile."""

    dark: RGB
    mid: RGB
    light: RGB
    ripple_freq_x: int = 1
    ripple_freq_y: int = 2
    ripple_band: float = 0.24
    specks: tuple[tuple[RGB, int], ...] = ()
    curds: int = 0
    curd_color: RGB = (242, 236, 202)
    curd_shadow: RGB = (196, 186, 128)
    crystals: int = 0
    crystal_color: RGB = (248, 252, 255)
    crystal_edge: RGB = (212, 226, 238)
    jitter: int = 2

    def paint(self, rng: random.Random) -> Grid:
        """Render a crisp, low-noise, seamlessly periodic liquid surface with subtle ripples."""
        field = periodic_field(rng, ((8, 0.75), (4, 0.45)))
        rows = blank_canvas()
        for y in range(SIZE):
            vy = math.tau * y / SIZE
            for x in range(SIZE):
                vx = math.tau * x / SIZE
                # Integer frequencies guarantee exact wrap-around periodicity on both axes.
                wave = (
                    math.sin(
                        self.ripple_freq_y * vy
                        + math.sin(self.ripple_freq_x * vx + 0.7) * 0.9
                        + field[y][x] * 1.1
                    )
                    * 0.50
                    + math.cos(
                        self.ripple_freq_y * vy
                        - self.ripple_freq_x * vx
                        + field[y][x] * 1.6
                    )
                    * 0.24
                    + field[y][x] * 0.40
                )
                # Quantized three-band tones keep ripples crisp and avoid muddy smooth gradients.
                if wave > self.ripple_band:
                    col = (
                        self.light
                        if wave > self.ripple_band + 0.28
                        else blend_rgb(self.mid, self.light, 0.58)
                    )
                elif wave < -self.ripple_band:
                    col = (
                        self.dark
                        if wave < -self.ripple_band - 0.26
                        else blend_rgb(self.mid, self.dark, 0.58)
                    )
                else:
                    col = self.mid
                paint_pixel(
                    rows, x, y, shift(col, rng.randint(-self.jitter, self.jitter))
                )

        # Crisp short horizontal ripple highlights convey calm liquid surface tension.
        for _ in range(5):
            rx = rng.randrange(SIZE)
            ry = rng.randrange(SIZE)
            span = rng.randint(3, 5)
            for dx in range(span):
                px = (rx + dx) % SIZE
                base = color_at(rows, px, ry)
                paint_wrap(rows, px, ry, blend_rgb(base, self.light, 0.65))

        for speck_color, count in self.specks:
            for _ in range(count):
                sx, sy = rng.randrange(SIZE), rng.randrange(SIZE)
                paint_wrap(rows, sx, sy, shift(speck_color, rng.randint(-3, 3)))

        for _ in range(self.crystals):
            cx, cy = rng.randrange(SIZE), rng.randrange(SIZE)
            paint_wrap(rows, cx, cy, self.crystal_color)
            paint_wrap(rows, cx + 1, cy, self.crystal_edge)
            paint_wrap(rows, cx - 1, cy, self.crystal_edge)
            paint_wrap(rows, cx, cy - 1, self.crystal_edge)
            paint_wrap(rows, cx, cy + 1, self.crystal_edge)

        for _ in range(self.curds):
            cx, cy = rng.randrange(SIZE), rng.randrange(SIZE)
            w = rng.randint(2, 3)
            h = rng.randint(1, 2)
            for dy in range(h):
                for dx in range(w):
                    tone = (
                        self.curd_color
                        if dy == 0
                        else blend_rgb(self.curd_color, self.curd_shadow, 0.35)
                    )
                    paint_wrap(rows, cx + dx, cy + dy, shift(tone, rng.randint(-3, 3)))
                paint_wrap(rows, cx + w - 1, cy + h, self.curd_shadow)
        return rows


LIQUIDS: dict[str, LiquidStyle] = {
    # Clear light blue-green fresh water.
    "liquid_water": LiquidStyle(
        dark=(56, 114, 122),
        mid=(82, 146, 152),
        light=(126, 184, 188),
        ripple_freq_x=1,
        ripple_freq_y=2,
        ripple_band=0.22,
    ),
    # Cool chalky aqua-white lime water (kept greener-aqua apart from icy borax and warm creamy milk).
    "liquid_lime_water": LiquidStyle(
        dark=(142, 178, 174),
        mid=(174, 206, 200),
        light=(208, 232, 224),
        ripple_freq_x=1,
        ripple_freq_y=2,
        ripple_band=0.25,
        specks=(((228, 240, 234), 10), ((130, 166, 162), 8)),
    ),
    # Nearly colorless icy pale silver-blue borax solution with crisp cold crystal glints.
    "liquid_borax_solution": LiquidStyle(
        dark=(184, 198, 212),
        mid=(210, 222, 234),
        light=(234, 242, 250),
        ripple_freq_x=1,
        ripple_freq_y=2,
        ripple_band=0.28,
        crystals=7,
    ),
    # Flat light chestnut-brown weak tannin tea (distinct from bright golden honey mead).
    "liquid_weak_tannin": LiquidStyle(
        dark=(104, 70, 44),
        mid=(136, 98, 64),
        light=(166, 126, 86),
        ripple_freq_x=1,
        ripple_freq_y=2,
        ripple_band=0.24,
        specks=(((90, 58, 34), 8),),
    ),
    # Deep concentrated red-brown strong tannin tea.
    "liquid_strong_tannin": LiquidStyle(
        dark=(56, 24, 16),
        mid=(90, 42, 26),
        light=(126, 64, 42),
        ripple_freq_x=1,
        ripple_freq_y=2,
        ripple_band=0.24,
        specks=(((46, 18, 12), 6),),
    ),
    # Murky olive-grey-green brine (cloudier and greener than clear blue-green water).
    "liquid_brine": LiquidStyle(
        dark=(74, 96, 84),
        mid=(104, 124, 108),
        light=(142, 162, 146),
        ripple_freq_x=1,
        ripple_freq_y=2,
        ripple_band=0.25,
        specks=(((184, 198, 186), 9), ((64, 84, 72), 8)),
    ),
    # Warm creamy ivory milk (brighter and warmer apart from cool aqua lime water).
    "liquid_milk": LiquidStyle(
        dark=(214, 200, 174),
        mid=(234, 222, 198),
        light=(248, 240, 222),
        ripple_freq_x=1,
        ripple_freq_y=2,
        ripple_band=0.26,
    ),
    # Yellowish curdled sour milk with pale floating curd flecks.
    "liquid_sour_milk": LiquidStyle(
        dark=(178, 166, 106),
        mid=(206, 194, 132),
        light=(226, 218, 162),
        ripple_freq_x=1,
        ripple_freq_y=2,
        ripple_band=0.28,
        curds=10,
        curd_color=(244, 238, 208),
        curd_shadow=(166, 154, 94),
    ),
    # Deep muted berry purple-red fruit wine.
    "liquid_fruit_wine": LiquidStyle(
        dark=(70, 22, 42),
        mid=(108, 36, 62),
        light=(148, 58, 86),
        ripple_freq_x=1,
        ripple_freq_y=2,
        ripple_band=0.24,
        specks=(((168, 76, 104), 5),),
    ),
    # Bright luminous amber-gold mead (clearly warmer & yellower than weak brown tannin).
    "liquid_mead": LiquidStyle(
        dark=(166, 114, 24),
        mid=(210, 158, 42),
        light=(242, 204, 98),
        ripple_freq_x=1,
        ripple_freq_y=2,
        ripple_band=0.23,
        specks=(((252, 224, 136), 6),),
    ),
}


class CooperagePainter:
    """Paint all block textures for barrels, gutters, clay pipes, tanning, backpack and bellows."""

    @staticmethod
    def _planks(
        rng: random.Random,
        dark: RGB,
        mid: RGB,
        lit: RGB,
        seam: RGB,
        *,
        vertical: bool,
        strip: int = 8,
    ) -> Grid:
        """Paint crisp wood staves or boards with staggered grain and clear plank seams."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        biases = (-6, 5, -3, 6, -4, 4, -5, 3)
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                across = x if vertical else y
                along = y if vertical else x
                plank = (across // strip) % len(biases)
                pos = across % strip
                grain = (
                    4
                    if (along // 4 + plank) % 5 == 0
                    else (-4 if (across + along // 6) % 7 == 0 else 0)
                )
                tone = (
                    biases[plank]
                    + grain
                    + round(field[y][x] * 5.0)
                    + rng.randint(-2, 2)
                )
                if pos == 0:
                    col = shift(seam, rng.randint(-2, 2))
                elif pos == 2:
                    col = shift(lit, tone - 2)
                elif pos == strip - 1:
                    col = shift(dark, tone + 2)
                else:
                    col = shift(mid, tone)
                paint_pixel(rows, x, y, col)
        return rows

    @staticmethod
    def _pipe_end(rng: random.Random, dark: RGB, mid: RGB, lit: RGB, bore: RGB) -> Grid:
        """Paint a crisp circular clay pipe socket rim surrounding a deep dark hollow bore."""
        field = periodic_field(rng, ((8, 0.6), (4, 0.35)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                dx = x - 15.5
                dy = y - 15.5
                dist = math.hypot(dx, dy)
                n = round(field[y][x] * 4.0) + rng.randint(-2, 2)
                if dist < 8.4:
                    depth = max(0.0, 1.0 - dist / 8.4)
                    col = blend_rgb(PIPE_BORE_MID, bore, 0.35 + depth * 0.65)
                elif dist < 10.0:
                    # Shaded inner lip bevel gives unmistakable depth to the bore.
                    col = shift(dark, -10 + n)
                elif dist < 13.8:
                    bevel = 10 if (dx + dy) < -2.0 else (-8 if (dx + dy) > 4.0 else 0)
                    col = shift(
                        lit if dist < 12.2 and (dx + dy) < 0 else mid, bevel + n
                    )
                else:
                    col = shift(dark, -6 + n)
                paint_pixel(rows, x, y, col)
        return rows

    @staticmethod
    def _pipe_bundle_end(
        rng: random.Random, dark: RGB, mid: RGB, lit: RGB, bore: RGB
    ) -> Grid:
        """Paint four crisp circular clay pipe mouths aligned to the 2x2 horizontal bundle."""
        field = periodic_field(rng, ((8, 0.5), (4, 0.3)))
        rows = blank_canvas()
        # Block boxes sit at x in [0..8] and [8..16], y in [0..6] and [6..12] (top-down px y=8..32).
        centers = ((7.5, 25.5), (23.5, 25.5), (7.5, 13.5), (23.5, 13.5))
        for y in range(SIZE):
            for x in range(SIZE):
                best_d = 999.0
                best_dx = 0.0
                best_dy = 0.0
                for cx, cy in centers:
                    d = math.hypot(x - cx, y - cy)
                    if d < best_d:
                        best_d = d
                        best_dx = x - cx
                        best_dy = y - cy
                n = round(field[y][x] * 3.0) + rng.randint(-2, 2)
                if best_d < 3.4:
                    depth = max(0.0, 1.0 - best_d / 3.4)
                    col = blend_rgb(PIPE_BORE_MID, bore, 0.4 + depth * 0.6)
                elif best_d < 4.5:
                    col = shift(dark, -12 + n)
                elif best_d < 6.4:
                    bevel = (
                        9
                        if (best_dx + best_dy) < -1.0
                        else (-7 if (best_dx + best_dy) > 2.5 else 0)
                    )
                    col = shift(
                        lit if best_d < 5.6 and (best_dx + best_dy) < 0 else mid,
                        bevel + n,
                    )
                else:
                    col = shift(dark, -8 + n)
                paint_pixel(rows, x, y, col)
        return rows

    def barrel_inside(self, rng: random.Random) -> Grid:
        """Paint dark water-soaked vertical coopered oak staves for the open barrel interior."""
        rows = self._planks(
            rng,
            BARREL_INSIDE_DARK,
            BARREL_INSIDE_MID,
            BARREL_INSIDE_LIT,
            (32, 20, 14),
            vertical=True,
            strip=4,
        )
        # Damp tide darkening near the bottom of the staves.
        for y in range(SIZE):
            damp = max(0.0, (y - 14) / 22.0) * 0.36
            if damp <= 0.0:
                continue
            for x in range(SIZE):
                col = color_at(rows, x, y)
                paint_pixel(rows, x, y, blend_rgb(col, BARREL_INSIDE_DARK, damp))
        return rows

    def gutter_side(self, rng: random.Random) -> Grid:
        """Paint carved horizontal oak gutter sides with dark iron strap brackets and rivets."""
        rows = self._planks(
            rng,
            GUTTER_DARK,
            GUTTER_MID,
            GUTTER_LIT,
            (54, 38, 24),
            vertical=False,
            strip=8,
        )
        # Subtle damp moss/water stain near the underside and crisp iron banding near block ends.
        for y in range(SIZE):
            for x in range(SIZE):
                col = color_at(rows, x, y)
                if y in (12, 13, 20, 21):
                    col = blend_rgb(col, GUTTER_DARK, 0.25)
                if x in (1, 2, 29, 30) and 12 <= y <= 23:
                    strap = IRON_STRAP_LIT if x in (1, 29) else IRON_STRAP_DARK
                    if x in (2, 30) and y in (15, 20):
                        strap = IRON_STRAP_LIT
                    col = shift(strap, rng.randint(-2, 2))
                elif y >= 24:
                    col = blend_rgb(col, GUTTER_INSIDE_DARK, 0.22)
                paint_pixel(rows, x, y, col)
        return rows

    def gutter_top(self, rng: random.Random) -> Grid:
        """Paint seamless carved oak rim planks so connected gutter runs flow without cross-seams."""
        return self._planks(
            rng,
            GUTTER_DARK,
            GUTTER_MID,
            GUTTER_LIT,
            (58, 40, 26),
            vertical=False,
            strip=8,
        )

    def gutter_inside(self, rng: random.Random) -> Grid:
        """Paint wet darkened trough floor wood with longitudinal grain along the channel."""
        return self._planks(
            rng,
            GUTTER_INSIDE_DARK,
            GUTTER_INSIDE_MID,
            GUTTER_INSIDE_LIT,
            (32, 24, 18),
            vertical=True,
            strip=8,
        )

    def clay_pipe_side(self, rng: random.Random) -> Grid:
        """Paint kiln-fired terracotta pipe exterior with subtle wheel rings and kiln blush."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            ring = 5 if y % 6 == 0 else (-5 if y % 6 == 3 else 0)
            # Subtle underside lip shadow below the upper socket collar (y=13..16 -> px 0..5).
            collar_shade = -18 if y == 6 else (-8 if y == 7 else (8 if y == 0 else 0))
            for x in range(SIZE):
                v = field[y][x]
                col = blend_rgb(
                    CLAY_FIRED_DARK,
                    CLAY_FIRED_WARM,
                    max(0.0, min(1.0, 0.48 + v * 0.34)),
                )
                col = blend_rgb(col, CLAY_FIRED_BASE, 0.38)
                col = shift(col, ring + collar_shade + rng.randint(-3, 3))
                if y >= 27:
                    col = blend_rgb(col, CLAY_FIRED_SOOT, (y - 26) / 14.0)
                paint_pixel(rows, x, y, col)
        return rows

    def clay_pipe_top(self, rng: random.Random) -> Grid:
        """Paint the fired terracotta pipe bell rim surrounding its dark hollow bore."""
        return self._pipe_end(
            rng, CLAY_FIRED_DARK, CLAY_FIRED_BASE, CLAY_FIRED_WARM, PIPE_BORE_DARK
        )

    def clay_pipe_inside(self, rng: random.Random) -> Grid:
        """Paint deep soot-shaded terracotta interior bore seen down the vertical pipe."""
        field = periodic_field(rng, ((8, 0.6), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                d = math.hypot(x - 15.5, y - 15.5) / 16.0
                col = blend_rgb(
                    PIPE_BORE_DARK,
                    PIPE_BORE_MID,
                    max(0.0, min(1.0, d * 0.8 + field[y][x] * 0.12)),
                )
                paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        return rows

    def clay_pipe_raw_side(self, rng: random.Random) -> Grid:
        """Paint wet unfired grey-beige/red-brown clay exterior for drying pipe bundles."""
        field = periodic_field(rng, ((8, 0.75), (4, 0.45)))
        rows = blank_canvas()
        for y in range(SIZE):
            ring = 4 if y % 6 == 0 else (-4 if y % 6 == 3 else 0)
            for x in range(SIZE):
                v = field[y][x]
                col = blend_rgb(
                    PIPE_RAW_DARK, PIPE_RAW_LIT, max(0.0, min(1.0, 0.48 + v * 0.36))
                )
                col = blend_rgb(col, PIPE_RAW_MID, 0.35)
                if (x + y * 2) % 14 == 0 and v > 0.0:
                    col = blend_rgb(col, PIPE_RAW_LIT, 0.35)
                if y in (0, 31) or x in (0, 31):
                    col = blend_rgb(col, PIPE_RAW_DARK, 0.25)
                paint_pixel(rows, x, y, shift(col, ring + rng.randint(-2, 2)))
        return rows

    def clay_pipe_bundle_end(self, rng: random.Random) -> Grid:
        """Paint four kiln-fired terracotta pipe mouths for the 2x2 stacked bundle ends."""
        return self._pipe_bundle_end(
            rng, CLAY_FIRED_DARK, CLAY_FIRED_BASE, CLAY_FIRED_WARM, PIPE_BORE_DARK
        )

    def clay_pipe_raw_end(self, rng: random.Random) -> Grid:
        """Paint four wet unfired clay pipe mouths for the 2x2 drying bundle ends."""
        return self._pipe_bundle_end(
            rng, PIPE_RAW_DARK, PIPE_RAW_MID, PIPE_RAW_LIT, (34, 26, 22)
        )

    def tap_wood(self, rng: random.Random) -> Grid:
        """Paint dark oiled oak wood for the barrel spigot body, flange and spout."""
        rows = self._planks(
            rng,
            TAP_WOOD_DARK,
            TAP_WOOD_MID,
            TAP_WOOD_LIT,
            (50, 32, 18),
            vertical=False,
            strip=16,
        )
        for y in range(SIZE):
            for x in range(SIZE):
                if x in (0, 31) or y in (0, 31):
                    paint_pixel(rows, x, y, shift(TAP_WOOD_DARK, rng.randint(-2, 2)))
        return rows

    def tap_copper(self, rng: random.Random) -> Grid:
        """Paint warm bright copper collar and valve handle hardware apart from dark oak."""
        field = periodic_field(rng, ((8, 0.65), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                col = blend_rgb(
                    COPPER_DARK,
                    COPPER_LIT,
                    max(0.0, min(1.0, 0.55 + field[y][x] * 0.3)),
                )
                col = blend_rgb(col, COPPER_MID, 0.35)
                if (x + y) % 12 in (0, 1) and field[y][x] > 0.0:
                    col = blend_rgb(col, COPPER_SPEC, 0.42)
                if x in (0, 31) or y in (0, 31):
                    col = blend_rgb(col, COPPER_DARK, 0.35)
                elif x in (1, 2) or y in (1, 2):
                    col = blend_rgb(col, COPPER_SPEC, 0.3)
                paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        return rows

    def scraping_wood(self, rng: random.Random) -> Grid:
        """Paint sturdy rough-hewn dark oak timber with restrained grain for the beam frame."""
        return self._planks(
            rng,
            BEAM_DARK,
            BEAM_MID,
            BEAM_LIT,
            (54, 36, 22),
            vertical=True,
            strip=16,
        )

    def scraping_smooth(self, rng: random.Random) -> Grid:
        """Paint pale burnished heartwood worn glassy-smooth along the scraping beam crown."""
        field = periodic_field(rng, ((8, 0.65), (4, 0.35)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Centered polished sheen stripe sells the rounded scraped working ridge.
                center = 1.0 - abs(x - 15.5) / 16.0
                grain = 4 if (x + y // 6) % 5 == 0 else (-3 if x % 7 == 0 else 0)
                t = max(0.0, min(1.0, 0.35 + center * 0.48 + field[y][x] * 0.22))
                col = blend_rgb(BEAM_SMOOTH_DARK, BEAM_SMOOTH_LIT, t)
                col = blend_rgb(col, BEAM_SMOOTH_MID, 0.28)
                if x in (0, 31):
                    col = blend_rgb(col, BEAM_SMOOTH_DARK, 0.45)
                paint_pixel(rows, x, y, shift(col, grain + rng.randint(-2, 2)))
        return rows

    def backpack_leather(self, rng: random.Random) -> Grid:
        """Paint warm saddle-tanned leather with subtle grain and perimeter linen stitching."""
        field = periodic_field(rng, ((8, 0.75), (4, 0.45), (2, 0.2)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                v = field[y][x]
                col = blend_rgb(
                    PACK_DARK, PACK_LIT, max(0.0, min(1.0, 0.48 + v * 0.36))
                )
                col = blend_rgb(col, PACK_MID, 0.35)
                # Subtle saddle darkening around edges gives plump rounded volume to boxes.
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                if edge == 0:
                    col = blend_rgb(col, PACK_DARK, 0.48)
                elif edge == 1:
                    col = blend_rgb(col, PACK_DARK, 0.22)
                paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        # Crisp stitched seam tucked 2 px inside the borders.
        for i in range(3, SIZE - 3):
            if i % 4 < 2:
                paint_pixel(rows, i, 2, PACK_STITCH)
                paint_pixel(rows, i, SIZE - 3, PACK_STITCH)
                paint_pixel(rows, 2, i, PACK_STITCH)
                paint_pixel(rows, SIZE - 3, i, PACK_STITCH)
        return rows

    def backpack_flap(self, rng: random.Random) -> Grid:
        """Paint darker oiled leather for the backpack's overhanging top flap and pouch lids."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                v = field[y][x]
                col = blend_rgb(
                    PACK_FLAP_DARK, PACK_FLAP_LIT, max(0.0, min(1.0, 0.46 + v * 0.34))
                )
                col = blend_rgb(col, PACK_FLAP_MID, 0.38)
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                if edge == 0:
                    col = blend_rgb(col, PACK_FLAP_DARK, 0.55)
                elif y == SIZE - 2:
                    col = blend_rgb(col, PACK_FLAP_LIT, 0.25)
                paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        for i in range(3, SIZE - 3):
            if i % 4 < 2:
                paint_pixel(rows, i, SIZE - 4, PACK_STITCH)
                paint_pixel(rows, 3, i, PACK_STITCH)
                paint_pixel(rows, SIZE - 4, i, PACK_STITCH)
        return rows

    def backpack_strap(self, rng: random.Random) -> Grid:
        """Paint dark bridle leather strapping with burnished edge lines."""
        field = periodic_field(rng, ((8, 0.6), (4, 0.35)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                v = field[y][x]
                col = blend_rgb(
                    PACK_STRAP_DARK, PACK_STRAP_LIT, max(0.0, min(1.0, 0.45 + v * 0.3))
                )
                col = blend_rgb(col, PACK_STRAP_MID, 0.4)
                if x in (0, 31) or y in (0, 31):
                    col = PACK_STRAP_DARK
                elif x in (2, 29):
                    col = blend_rgb(col, PACK_STRAP_LIT, 0.35)
                paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        # Tiny punched belt holes along the center line read cleanly even at small sizes.
        for hy in (6, 12, 18, 24):
            paint_pixel(rows, 15, hy, (26, 16, 10))
            paint_pixel(rows, 16, hy, (26, 16, 10))
        return rows

    def small_bellows_wood(self, rng: random.Random) -> Grid:
        """Paint refined planed warm timber paddles with delicate grain and subtle copper rivets."""
        rows = self._planks(
            rng,
            SMALL_WOOD_DARK,
            SMALL_WOOD_MID,
            SMALL_WOOD_LIT,
            (84, 52, 32),
            vertical=True,
            strip=16,
        )
        # Compact 1px-core copper studs aligned along the paddle ribs without slicing steps.
        for rx in (7, 15, 23):
            for ry in (5, 13, 21, 29):
                paint_pixel(rows, rx, ry, COPPER_SPEC)
                paint_pixel(rows, rx, ry + 1, COPPER_DARK)
        return rows

    def small_bellows_hide(self, rng: random.Random) -> Grid:
        """Paint finely tanned russet-red leather accordion pleats with crisp stitched creases."""
        field = periodic_field(rng, ((8, 0.6), (4, 0.35)))
        rows = blank_canvas()
        for y in range(SIZE):
            pleat = y % 8
            for x in range(SIZE):
                v = field[y][x]
                if pleat in (0, 7):
                    col = SMALL_HIDE_DEEP
                elif pleat == 1:
                    col = SMALL_HIDE_DARK
                elif pleat in (3, 4):
                    col = blend_rgb(SMALL_HIDE_MID, SMALL_HIDE_LIT, 0.45 + v * 0.22)
                else:
                    col = blend_rgb(SMALL_HIDE_DARK, SMALL_HIDE_MID, 0.52 + v * 0.2)
                if pleat == 2 and x % 4 == 1:
                    col = blend_rgb(col, COPPER_LIT, 0.22)
                paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        return rows

    def small_bellows_nozzle(self, rng: random.Random) -> Grid:
        """Paint a bright burnished copper tuyere nozzle distinct from the wooden paddles."""
        field = periodic_field(rng, ((8, 0.6), (4, 0.35)))
        rows = blank_canvas()
        for y in range(SIZE):
            stripe = 14 if y % 8 in (2, 3) else (-12 if y % 8 == 7 else 0)
            for x in range(SIZE):
                col = blend_rgb(
                    COPPER_MID,
                    COPPER_SPEC,
                    max(0.0, min(1.0, 0.42 + field[y][x] * 0.28)),
                )
                col = shift(col, stripe + rng.randint(-2, 2))
                if x in (0, 31) or y in (0, 31):
                    col = blend_rgb(col, COPPER_DARK, 0.38)
                paint_pixel(rows, x, y, col)
        return rows


def build(out: Output) -> None:
    """Collect cooperage, tanning, backpack, small bellows and liquid surface textures."""
    painter = CooperagePainter()
    painters = {
        "barrel_inside": painter.barrel_inside,
        "gutter_side": painter.gutter_side,
        "gutter_top": painter.gutter_top,
        "gutter_inside": painter.gutter_inside,
        "clay_pipe_side": painter.clay_pipe_side,
        "clay_pipe_top": painter.clay_pipe_top,
        "clay_pipe_inside": painter.clay_pipe_inside,
        "clay_pipe_bundle_end": painter.clay_pipe_bundle_end,
        "clay_pipe_raw_side": painter.clay_pipe_raw_side,
        "clay_pipe_raw_end": painter.clay_pipe_raw_end,
        "tap_wood": painter.tap_wood,
        "tap_copper": painter.tap_copper,
        "scraping_wood": painter.scraping_wood,
        "scraping_smooth": painter.scraping_smooth,
        "backpack_leather": painter.backpack_leather,
        "backpack_flap": painter.backpack_flap,
        "backpack_strap": painter.backpack_strap,
        "small_bellows_wood": painter.small_bellows_wood,
        "small_bellows_hide": painter.small_bellows_hide,
        "small_bellows_nozzle": painter.small_bellows_nozzle,
        **{name: style.paint for name, style in LIQUIDS.items()},
    }
    out.paint(f"{TEXTURES}/block", "cooperage", painters)
