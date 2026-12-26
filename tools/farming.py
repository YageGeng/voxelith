"""Generate the textures, card models and icons of farming, the cooking pot and its meals.

Every asset has a seed of its own from its name, so repeated runs write the same bytes. The
blocks, items and clayforming patterns that use them hold rules of the game and are written
by hand in the content pack.
"""

from __future__ import annotations

import io
import math
import random

import numpy as np
from common import RGB, TEXTURES, Card, Grid, Output
from PIL import Image
from pottery import (
    CLAY_FIRED_BASE,
    CLAY_FIRED_DARK,
    CLAY_FIRED_SOOT,
    CLAY_FIRED_WARM,
    SLIP_BAND_DARK,
    SLIP_BAND_LIGHT,
)
from texgen import (
    OPAQUE,
    SIZE,
    blank_canvas,
    blend_rgb,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
)

# ---------------------------------------------------------------------------
# Color palettes (Vintage Story inspired: muted, natural, handmade)
# ---------------------------------------------------------------------------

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

# Carrot foliage: cool sage-emerald feathery tops, distinct from warm meadow grass.
CARROT_LEAF_DARK: RGB = (58, 96, 48)
CARROT_LEAF_MID: RGB = (82, 126, 62)
CARROT_LEAF_LIT: RGB = (112, 158, 82)
CARROT_STEM_MID: RGB = (74, 110, 56)
CARROT_LEAF_TIP_RIPE: RGB = (162, 154, 72)
CARROT_ROOT_DARK: RGB = (178, 84, 30)
CARROT_ROOT_MID: RGB = (218, 114, 42)
CARROT_ROOT_LIT: RGB = (242, 148, 66)
CARROT_ROOT_COLLAR: RGB = (168, 132, 60)

# Wild carrot (Queen Anne's lace): lacy cream-white umbels with tiny dark center dot.
UMBEL_CREAM: RGB = (242, 238, 224)
UMBEL_WHITE: RGB = (250, 248, 240)
UMBEL_SHADE: RGB = (206, 204, 186)
UMBEL_EYE: RGB = (82, 48, 56)

# Grain: slender shoots -> pale lime ears -> heavy golden-amber bowing wheat.
GRAIN_SHOOT_MID: RGB = (102, 142, 62)

# Flax: wispy blue-green stalks -> airy sky-blue flowers -> warm buff-tan bolls.
FLAX_BUD: RGB = (136, 166, 120)
FLAX_FLOWER_DARK: RGB = (92, 138, 196)
FLAX_FLOWER_MID: RGB = (132, 178, 228)
FLAX_FLOWER_LIT: RGB = (186, 218, 248)
FLAX_FLOWER_EYE: RGB = (238, 218, 132)
FLAX_BOLL_DARK: RGB = (108, 78, 44)
FLAX_BOLL_MID: RGB = (146, 110, 62)
FLAX_BOLL_LIT: RGB = (182, 144, 88)

# Dead crop: muted ash-brown lodged dry stalks.
DEAD_DARK: RGB = (96, 84, 68)
DEAD_MID: RGB = (134, 118, 96)
DEAD_LIT: RGB = (166, 150, 124)

# Item icon palette (16x16 scaled 2x with texgen.item_icon dark (46,37,35) outline).
FARM_ICON_PALETTE: dict[str, RGB] = {
    # Carrot
    "o": (222, 114, 40),
    "O": (244, 152, 68),
    "r": (172, 78, 26),
    "g": (86, 132, 62),
    "G": (122, 168, 86),
    "d": (58, 94, 44),
    # Carrot seeds (cool grey-olive narrow ribbed seeds)
    "u": (118, 116, 86),
    "U": (152, 148, 112),
    "v": (80, 78, 56),
    # Grain & grain seeds (warm amber wheat berries / pale buff mound)
    "w": (214, 164, 62),
    "W": (242, 204, 108),
    "b": (166, 118, 42),
    "y": (228, 204, 142),
    "Y": (246, 232, 184),
    "z": (176, 148, 92),
    # Straw (straight bright golden sheaf)
    "s": (218, 180, 74),
    "S": (244, 218, 118),
    "t": (166, 128, 46),
    "k": (118, 80, 44),
    # Flax fiber (airy pale linen-ivory silk hank)
    "f": (208, 200, 178),
    "F": (236, 230, 212),
    "e": (162, 152, 130),
    # Flax seeds (glossy rich reddish-chestnut flat teardrops)
    "n": (132, 66, 38),
    "N": (178, 102, 62),
    "m": (84, 38, 22),
    "h": (228, 178, 146),
    # Terracotta bowl & meals
    "c": (176, 103, 57),
    "C": (208, 136, 78),
    "a": (124, 69, 40),
    "i": (82, 46, 28),
    # Stew (rich brown broth + bright carrot chunks + green herbs)
    "j": (114, 62, 34),
    "J": (146, 86, 48),
    # Soup (bright golden clear broth + grain + green)
    "p": (216, 178, 66),
    "P": (244, 216, 112),
    # Porridge (creamy ivory-oat + toasted specks)
    "q": (218, 202, 168),
    "Q": (242, 232, 204),
    # Compote (deep ruby-plum berry stew + pale gloss)
    "l": (132, 36, 62),
    "L": (184, 58, 86),
    "x": (84, 22, 44),
    "X": (226, 134, 154),
}

FARM_ICON_SPRITES: dict[str, tuple[int, int, list[str]]] = {
    # Crisp slender diagonal orange carrot with feathery green tuft.
    "carrot": (
        1,
        1,
        [
            "          d  G",
            "           dgG",
            "          gGdg",
            "         ggdg",
            "        OOo",
            "       OOor",
            "      OOor",
            "     OOor",
            "    OOor",
            "   Ooor",
            "  oor",
            " or",
            "r",
        ],
    ),
    # Carrot seeds: loose flat pinch of tiny narrow grey-olive oblong seeds.
    "carrot_seeds": (
        2,
        4,
        [
            "  vU     Uv",
            "   uv   vu",
            "       Uu",
            " Uv   vv   Uv",
            "  u   Uu   u",
            "   Uv    vU",
            "  vv  Uu  vu",
        ],
    ),
    # Grain: three plump golden-amber wheat kernels in a neat loose bundle.
    "grain": (
        2,
        2,
        [
            "       WW",
            "      Wwwb",
            "   WW Wwwb",
            "  WwwbWwb WW",
            "  WwwbbwbWwwb",
            "   bwbbwbWwwb",
            "    bb bWwwb",
            "        Wwb",
            "         bb",
        ],
    ),
    # Grain seeds: compact taller conical heap of pale buff pointed kernels.
    "grain_seeds": (
        2,
        3,
        [
            "     Y",
            "    YyY",
            "   YyzYY",
            "  YyzyYyY",
            " YyzYYyzzY",
            "YyyzyzYyyz",
            "zzzyzzzzyz",
            " zzzzzzzz",
        ],
    ),
    # Straw: sleek, straight, parallel bright-golden stalks bound cleanly at the waist.
    "straw": (
        1,
        4,
        [
            "SSsssssssssSss",
            " sSSSssktSSSss",
            "SSssSSsktSSssS",
            " tttttskttttt ",
            "SSsssSsktSSssS",
            "sSSSsssktSSSss",
            "ttttttttkttttt",
        ],
    ),
    # Flax fiber: soft diagonal twisted skein of pale silver-linen silky strands.
    "flax_fiber": (
        1,
        2,
        [
            "         FFF",
            "       FFeFFf",
            "      FFe Ffe",
            "     FFf  FFe",
            "    eFFfeFFe",
            "    eFffFFe",
            "   FFeFFe",
            "  Ffe eFf",
            " FFf  fFe",
            "fFfe FFe",
            " eFFee",
        ],
    ),
    # Flax seeds: compact glossy pile of dark reddish-chestnut flat teardrops.
    "flax_seeds": (
        3,
        4,
        [
            "   mNnm",
            "  mNhNnm",
            " mNNnnNnm",
            " mNnmhNnm",
            "mNhNnnNNm",
            " mNnnNnm",
            "  mmmmmm",
        ],
    ),
    # Empty terracotta bowl: wide shallow curve with dark hollow interior.
    "bowl": (
        1,
        4,
        [
            "  CCccccccCC",
            " CaaiiiiiiaaC",
            "CaaaiiiiiiaaaC",
            "CCaaiiiiiiaaCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
    # Meal 1: hearty dark-brown vegetable stew with bright orange carrot chunks & herbs.
    "meal_stew": (
        1,
        3,
        [
            "     G  O",
            "  CCjjOjjjCC",
            " CjJOjgjJjOjC",
            "CJjjjjJOOjJjJC",
            "CCjOjJjjgjjjCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
    # Meal 2: bright golden clear soup with pale grain flecks & green herbs.
    "meal_soup": (
        1,
        3,
        [
            "      g",
            "  CCPPpppPCC",
            " CpPgpYYpPpC",
            "CPppOpPpYpgPPC",
            "CCpPpPpPppPpCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
    # Meal 3: creamy ivory-oat porridge with toasted golden grain speckles.
    "meal_porridge": (
        1,
        3,
        [
            "     QQQQ",
            "  CCQqwQQqCC",
            " CqQQqQqwQQqC",
            "CQqQqwQQQqQqQC",
            "CCqQQqqQqwqqCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
    # Meal 4: glossy deep ruby-plum fruit compote with berry pulp highlights.
    "meal_compote": (
        1,
        3,
        [
            "      X",
            "  CCllLllxCC",
            " ClLXLlxlLLlC",
            "CLllxLLlXllLLC",
            "CClLxLllLlxlCC",
            " cccccccccccC",
            "  accccccccCa",
            "   aacccccaa",
            "    aaaaaaa",
        ],
    ),
}


class Canvas:
    """Mutable 32x32 RGBA pixel sheet with crisp binary transparency for plant cards."""

    def __init__(self, size: int = SIZE) -> None:
        """Initialize an empty transparent canvas."""
        self.size = size
        self.pixels = np.zeros((size, size, 4), dtype=np.uint8)

    def px(self, x: float, y: float, rgb: RGB, cols: tuple[int, int] = (0, 32)) -> None:
        """Set the nearest opaque pixel inside the allowed column range."""
        xi, yi = math.floor(x + 0.5), math.floor(y + 0.5)
        if cols[0] <= xi < cols[1] and 0 <= yi < self.size:
            self.pixels[yi, xi] = (
                int(max(0, min(255, rgb[0]))),
                int(max(0, min(255, rgb[1]))),
                int(max(0, min(255, rgb[2]))),
                OPAQUE,
            )

    def line(
        self,
        start: tuple[float, float],
        end: tuple[float, float],
        rgb: RGB,
        cols: tuple[int, int] = (0, 32),
        radius: float = 0.0,
    ) -> None:
        """Draw a crisp 1-pixel or small-radius line segment."""
        steps = max(1, math.ceil(math.dist(start, end) * 2.5))
        reach = range(-math.ceil(radius), math.ceil(radius) + 1)
        for i in range(steps + 1):
            t = i / steps
            x = start[0] + (end[0] - start[0]) * t
            y = start[1] + (end[1] - start[1]) * t
            if radius <= 0.2:
                self.px(x, y, rgb, cols)
                continue
            for dy in reach:
                for dx in reach:
                    if dx * dx + dy * dy <= radius * radius + 0.15:
                        self.px(x + dx, y + dy, rgb, cols)

    def blossom(
        self,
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
                    self.px(cx + dx, cy + dy, eye, cols)
                    continue
                if notched and d > radius * 0.62 and abs(dx) == abs(dy):
                    continue
                shade = (-dx - dy) / (radius + 0.5)
                col = lit if shade > 0.25 else dark if shade < -0.25 else mid
                self.px(cx + dx, cy + dy, col, cols)

    def umbel(
        self,
        cx: float,
        cy: float,
        rx: float,
        ry: float,
        rng: random.Random,
        cols: tuple[int, int] = (0, 32),
    ) -> None:
        """Draw a flat-topped lacy Queen Anne's lace umbel with tiny dark floret center."""
        for dy in range(-math.ceil(ry) - 1, math.ceil(ry) + 2):
            for dx in range(-math.ceil(rx) - 1, math.ceil(rx) + 2):
                norm = (dx / rx) ** 2 + (dy / ry) ** 2
                if norm > 1.08:
                    continue
                # Slight lacy edge notches so the flower never reads as a solid sticker.
                if norm > 0.68 and rng.random() < 0.24:
                    continue
                if abs(dx) <= 0.6 and abs(dy) <= 0.6:
                    col = UMBEL_EYE
                elif dy < 0:
                    col = UMBEL_WHITE if rng.random() < 0.65 else UMBEL_CREAM
                else:
                    col = UMBEL_CREAM if rng.random() < 0.55 else UMBEL_SHADE
                self.px(cx + dx, cy + dy, col, cols)

    def clear_top(self) -> None:
        """Keep the top pixel row clear so tips never clip flat."""
        self.pixels[0, :, :] = 0

    def to_png(self) -> bytes:
        """Encode the RGBA sheet deterministically as PNG bytes."""
        buf = io.BytesIO()
        Image.fromarray(self.pixels, mode="RGBA").save(buf, format="PNG")
        return buf.getvalue()


class CardBuilder:
    """Factory for upright and angled plant cards on 16-unit blocks."""

    @staticmethod
    def card(
        texture: str,
        low: tuple[float, float, float],
        high: tuple[float, float, float],
        uv: tuple[int, int, int, int],
        pivot: tuple[float, float, float],
        rotate: tuple[float, float, float],
        shade: tuple[float, float] = (0.84, 1.0),
    ) -> Card:
        """Create one card dictionary rounded cleanly for JSON output."""

        def r(vals: tuple[float, ...]) -> list[float]:
            return [round(float(v), 2) for v in vals]

        return {
            "texture": texture,
            "from": r(low),
            "to": r(high),
            "uv": list(uv),
            "pivot": r(pivot),
            "rotate": r(rotate),
            "tint": False,
            "shade": r(shade),
        }

    @classmethod
    def upright(
        cls,
        texture: str,
        x: float,
        z: float,
        width: float,
        height: float,
        uv: tuple[int, int, int, int],
        rotate: tuple[float, float, float],
        y: float = 0.0,
        shade: tuple[float, float] = (0.84, 1.0),
    ) -> Card:
        """Stand a vertical card with its bottom center planted at (x, y, z)."""
        return cls.card(
            texture,
            (x - width / 2.0, y, z),
            (x + width / 2.0, y + height, z),
            uv,
            (x, y, z),
            rotate,
            shade,
        )

    @classmethod
    def flat(
        cls,
        texture: str,
        x: float,
        y: float,
        z: float,
        width: float,
        depth: float,
        uv: tuple[int, int, int, int],
        rotate: tuple[float, float, float] = (0.0, 0.0, 0.0),
        shade: tuple[float, float] = (0.94, 1.0),
    ) -> Card:
        """Lay a horizontal card centered at (x, y, z)."""
        return cls.card(
            texture,
            (x - width / 2.0, y, z - depth / 2.0),
            (x + width / 2.0, y, z + depth / 2.0),
            uv,
            (x, y, z),
            rotate,
            shade,
        )


# ---------------------------------------------------------------------------
# 1. Poor soil textures
# ---------------------------------------------------------------------------


class SoilPainter:
    """Paint the poor-fertility dirt, grass-side, and X-aligned farmland textures."""

    @staticmethod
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
                paint_wrap(
                    canvas, cx, cy, shift(SOIL_POOR_DARK, -14 + rng.randint(-4, 4))
                )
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

    @staticmethod
    def grass_side_poor(rng: random.Random) -> Grid:
        """Paint the side of poor grassy dirt with sparse pale dry grass overhanging stones."""
        soil = SoilPainter.soil_poor(random.Random("farming:soil_poor"))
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
                r, g, b, _ = soil[depth][x]
                paint_pixel(soil, x, depth, shift((r, g, b), -14))
        return soil

    @staticmethod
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


# ---------------------------------------------------------------------------
# 2. Seamless flora-style crop & wild crop sheets (32x32, 1 unit = 2 px, binary alpha)
# ---------------------------------------------------------------------------


class CropPainter:
    """Paint lush, seamless, Vintage Story-inspired 32x32 plant sheets matching flora/plants.py.

    Every stem flows continuously into its own leaves, ear, blossom, umbel, or seed boll
    on the same sheet (zero detached joints or pasted boxes). Fine 1-px midribs, nodes,
    and tone variation give rich close-up craft at the exact 1 unit = 2 px density.
    """

    @staticmethod
    def _fine_frond(
        c: Canvas,
        x_center: float,
        y_bot: int,
        y_top: int,
        max_span: float,
        curve: float,
        pal: tuple[RGB, RGB, RGB],
        tip_col: RGB | None = None,
        cols: tuple[int, int] = (0, 32),
    ) -> None:
        """Draw one delicate fern-like carrot frond (modeled on flora/plants.py paint_fine_frond)."""
        height = max(1, y_bot - y_top)
        for y in range(y_top + 1, y_bot + 1):
            t = (y_bot - y) / height
            cx = x_center + curve * (t**1.55)
            col = pal[0] if t < 0.28 else pal[1] if t < 0.74 else pal[2]
            if tip_col is not None and t > 0.86:
                col = tip_col
            c.px(cx, y, col, cols)

        y = y_bot - 3 if height > 12 else y_bot - 2
        row = 0
        while y >= y_top + 2:
            t = (y_bot - y) / height
            cx = x_center + curve * (t**1.55)
            env = math.sin(math.pi * (t**0.72))
            span = max(1, round(max_span * env))
            for side in (-1, 1):
                oy = 0 if side == -1 else -1
                for s in range(1, span + 1):
                    st = s / max(1, span)
                    if tip_col is not None and (t > 0.80 or (t > 0.68 and st > 0.78)):
                        col = tip_col
                    elif st > 0.62 or t > 0.72:
                        col = pal[2]
                    elif t < 0.30 or (side > 0 and st < 0.35):
                        col = pal[0]
                    else:
                        col = pal[1]
                    py = y + oy - round(st * 1.15)
                    c.px(cx + side * s, py, col, cols)
                    # Subtle shaded underside pixel near base for natural feathery depth.
                    if s <= span - 1 and t < 0.58 and row % 2 == 0 and s <= 1:
                        c.px(cx + side * s, py + 1, shift(col, -20), cols)
            y -= 2 if (row % 2 == 0 or row > 6) else 3
            row += 1
        c.px(x_center + curve, y_top + 1, tip_col or shift(pal[2], 14), cols)

    @classmethod
    def carrot_fronds(cls, ripe: bool, rng: random.Random) -> Canvas:
        """Paint two distinct feathery carrot fronds side by side (16px slot each)."""
        c = Canvas()
        # Rich Vintage Story cool-sage emerald carrot greens.
        pal_a = ((52, 86, 40), (78, 122, 54), (112, 156, 74))
        pal_b = ((44, 74, 34), (66, 108, 48), (98, 140, 66))
        tip = CARROT_LEAF_TIP_RIPE if ripe else None
        cls._fine_frond(
            c, 7.5, 31, 2, 5.8, curve=0.8, pal=pal_a, tip_col=tip, cols=(1, 15)
        )
        cls._fine_frond(
            c, 23.5, 31, 5, 5.0, curve=-0.7, pal=pal_b, tip_col=tip, cols=(17, 31)
        )
        c.clear_top()
        return c

    @classmethod
    def carrot_young_sprouts(cls, stage: int, rng: random.Random) -> Canvas:
        """Paint tender early-stage carrot sprout sheets (stage 1 cotyledons, stage 2 tiny fronds)."""
        c = Canvas()
        pal = ((56, 90, 42), (82, 128, 56), (118, 162, 78))
        if stage == 1:
            for cx in (7.5, 23.5):
                cols = (1, 15) if cx < 16 else (17, 31)
                c.line((cx, 31), (cx + rng.uniform(-0.6, 0.6), 24), pal[0], cols)
                c.line((cx, 25), (cx - 3.2, 22), pal[2], cols)
                c.line((cx, 25), (cx + 3.2, 22), pal[1], cols)
                c.px(cx - 4.0, 21.5, shift(pal[2], 12), cols)
                c.px(cx + 4.0, 21.5, pal[2], cols)
        else:
            cls._fine_frond(c, 7.5, 31, 13, 3.8, curve=0.5, pal=pal, cols=(1, 15))
            cls._fine_frond(c, 23.5, 31, 15, 3.4, curve=-0.5, pal=pal, cols=(17, 31))
        c.clear_top()
        return c

    @staticmethod
    def carrot_root_cap(rng: random.Random) -> Canvas:
        """Paint a subtle organic peeking orange root crown (compact 6x5 px shoulder)."""
        c = Canvas()
        cx, cy = 15.5, 28.5
        for dy in range(-3, 4):
            for dx in range(-4, 5):
                d = (dx / 3.8) ** 2 + (dy / 3.0) ** 2
                if d > 1.0:
                    continue
                if dy <= -2 and abs(dx) <= 1:
                    col = CARROT_ROOT_COLLAR
                elif dx < -1.0 or dy < 0:
                    col = CARROT_ROOT_LIT
                elif dx > 1.5 or dy > 1.5:
                    col = CARROT_ROOT_DARK
                else:
                    col = CARROT_ROOT_MID
                c.px(cx + dx, cy + dy, shift(col, rng.randint(-6, 6)))
        c.px(cx, cy - 3, CARROT_STEM_MID)
        return c

    @classmethod
    def grain_strip(
        cls,
        mode: str,
        h_lo: float,
        h_hi: float,
        ear_len: float,
        droop: float,
        rng: random.Random,
    ) -> Canvas:
        """Paint a lush seamless strip of curved grain stalks + leaves + optional ears (like grass-tall)."""
        c = Canvas()
        if mode == "ripe":
            pals = [
                ((156, 120, 52), (192, 154, 68), (222, 186, 92)),
                ((142, 108, 46), (176, 138, 60), (208, 172, 82)),
                ((168, 132, 58), (206, 168, 76), (236, 200, 102)),
            ]
            ear_pal = ((166, 118, 42), (212, 162, 62), (240, 202, 106), (236, 212, 134))
            awns = True
        elif mode == "wild":
            pals = [
                ((132, 122, 72), (168, 156, 94), (204, 190, 122)),
                ((116, 108, 64), (154, 144, 86), (192, 180, 114)),
            ]
            ear_pal = (
                (162, 136, 72),
                (214, 188, 112),
                (246, 228, 166),
                (248, 236, 186),
            )
            awns = True
        elif mode == "unripe5":
            pals = [
                ((60, 96, 38), (88, 132, 52), (124, 166, 72)),
                ((52, 84, 34), (78, 120, 48), (112, 152, 66)),
            ]
            ear_pal = ((118, 142, 62), (166, 186, 92), (198, 214, 120), (186, 204, 114))
            awns = False
        elif mode == "unripe4":
            pals = [
                ((60, 96, 38), (88, 132, 52), (124, 166, 72)),
                ((52, 84, 34), (78, 120, 48), (112, 152, 66)),
            ]
            ear_pal = ((102, 134, 56), (144, 174, 78), (176, 198, 98), (176, 198, 98))
            awns = False
        else:
            pals = [
                ((62, 98, 40), (92, 136, 54), (128, 170, 74)),
                ((54, 86, 36), (82, 124, 50), (118, 158, 68)),
            ]
            ear_pal = ((102, 134, 56), (144, 174, 78), (176, 198, 98), (176, 198, 98))
            awns = False

        # Two clean 16-px stem panels (cols 0..15 and 16..31) keep every stalk & ear intact when sliced.
        stalks = []
        panel_xs = (3.2, 6.2, 9.2, 12.2, 19.2, 22.2, 25.2, 28.2)
        for idx, bx in enumerate(panel_xs):
            bx_j = bx + rng.uniform(-0.6, 0.6)
            h = rng.uniform(h_lo, h_hi)
            bend = rng.uniform(-0.10, 0.10)
            curve = rng.uniform(-0.005, 0.005)
            pal = pals[(idx + rng.randrange(len(pals))) % len(pals)]
            stalks.append(
                (
                    sum(pal[1]),
                    idx,
                    bx_j,
                    h,
                    bend,
                    curve,
                    pal,
                    (1, 15) if idx < 4 else (17, 31),
                )
            )
        # Dark stalks behind, bright sunlit stalks in front (flora/plants.py signature!).
        stalks.sort(key=lambda t: t[0])

        for _, idx, bx, h, bend, curve, pal, cols in stalks:
            steps = max(5, round(h))
            pts: list[tuple[float, float]] = []
            bow_dir = 1.0 if (bend >= 0 if droop < 0.5 else idx % 2 == 0) else -1.0
            for s in range(steps + 1):
                t = s / steps
                sx = (
                    bx
                    + bend * s
                    + curve * s * s
                    + bow_dir * droop * (max(0.0, t - 0.52) ** 2.0) * 10.0
                )
                sy = 31.0 - h * t + droop * (max(0.0, t - 0.58) ** 2.05) * 9.0
                pts.append((sx, sy))
                is_node = s in (7, 14, 21) and s < steps - 3
                col = (
                    shift(pal[0], -16)
                    if is_node
                    else pal[2]
                    if t > 0.72
                    else pal[1]
                    if t > 0.28
                    else pal[0]
                )
                c.px(sx, sy, col, cols)
                if s == max(3, int(steps * rng.uniform(0.28, 0.52))) and h >= 9.0:
                    side = -1 if idx % 2 == 0 else 1
                    blen = rng.uniform(2.6, 4.2)
                    for k in range(1, int(blen) + 1):
                        bt = k / blen
                        c.px(
                            sx + side * k,
                            sy - 2.0 * math.sin(bt * math.pi * 0.7) + bt * 0.8,
                            pal[2] if bt > 0.5 else pal[1],
                            cols,
                        )

            if ear_len > 0 and len(pts) >= 5:
                e_count = max(3, int(ear_len))
                e_pts = pts[len(pts) - e_count :]
                for ei, (ex, ey) in enumerate(e_pts):
                    et = ei / max(1, len(e_pts) - 1)
                    c.px(ex, ey, ear_pal[2] if ei % 2 == 0 else ear_pal[1], cols)
                    if 0.14 <= et <= 0.84:
                        c.px(
                            ex - 0.9,
                            ey,
                            ear_pal[2] if ei % 2 == 1 else ear_pal[1],
                            cols,
                        )
                        c.px(
                            ex + 0.9,
                            ey,
                            ear_pal[0] if ei % 2 == 0 else ear_pal[1],
                            cols,
                        )
                    if awns and ei % 2 == 0 and et > 0.25:
                        c.line(
                            (ex, ey),
                            (
                                ex + bow_dir * rng.uniform(1.0, 1.8),
                                ey - rng.uniform(1.2, 2.2),
                            ),
                            ear_pal[3],
                            cols,
                        )
        c.clear_top()
        return c

    @classmethod
    def flax_strip(cls, stage: int, wild: bool, rng: random.Random) -> Canvas:
        """Paint an airy seamless flax flower/boll strip (modeled on flora/plants.py daisy atlas)."""
        c = Canvas()
        dry = stage == 6 and not wild
        if dry:
            pals = [
                ((126, 112, 82), (160, 144, 108), (190, 174, 134)),
                ((114, 100, 74), (148, 134, 98), (178, 162, 124)),
            ]
        else:
            pals = [
                ((50, 86, 66), (76, 120, 92), (108, 152, 120)),
                ((44, 76, 58), (66, 108, 82), (96, 140, 110)),
            ]

        # Two clean 16-px stem panels (cols 1..14 and 17..30) prevent sliced/floating blooms or bolls!
        panel_specs = [
            (4.0, (1, 15)),
            (8.0, (1, 15)),
            (11.8, (1, 15)),
            (20.0, (17, 31)),
            (24.0, (17, 31)),
            (27.8, (17, 31)),
        ]
        if wild:
            panel_specs = [
                (4.8, (1, 15)),
                (10.5, (1, 15)),
                (21.2, (17, 31)),
                (26.8, (17, 31)),
            ]
        h_range = {
            1: (6.0, 9.0),
            2: (10.5, 14.5),
            3: (16.5, 22.0),
            4: (20.5, 26.5),
            5: (22.0, 29.0),
            6: (22.5, 29.0),
        }[stage]
        if wild:
            h_range = (22.5, 29.5) if stage >= 5 else (14.5, 21.0)

        heads: list[tuple[float, float, str, tuple[int, int]]] = []
        for idx, (bx, cols) in enumerate(panel_specs):
            pal = pals[idx % len(pals)]
            h = rng.uniform(*h_range)
            tx = max(cols[0] + 1.5, min(cols[1] - 2.0, bx + rng.uniform(-1.8, 1.8)))
            ty = 31.0 - h
            steps = max(4, round(h))
            for i in range(steps + 1):
                t = i / steps
                sx = bx + (tx - bx) * (t**1.25)
                sy = 31.0 - h * t
                col = pal[0] if t < 0.25 else pal[1] if t < 0.72 else pal[2]
                c.px(sx, sy, col, cols)
                if not dry and 0.18 < t < 0.80 and i % 4 == 0:
                    side = -1 if (i // 4 + idx) % 2 == 0 else 1
                    c.px(sx + side, sy - 0.8, col, cols)
                    c.px(sx + side * 1.5, sy - 1.8, pal[2], cols)
            if h >= 18.0 and (stage >= 4 or wild) and idx % 2 == 0:
                fx = (bx + tx) * 0.5 + (tx - bx) * 0.25
                fy = 31.0 - h * 0.72
                side = -1 if tx >= bx else 1
                ftx = max(
                    cols[0] + 1.5, min(cols[1] - 2.0, fx + side * rng.uniform(1.8, 2.6))
                )
                fty = fy - rng.uniform(3.0, 4.4)
                c.line((fx, fy), (ftx, fty), pal[2], cols)
                if stage == 4 and not wild:
                    heads.append((ftx, fty, "bud", cols))
                elif stage == 5 or (wild and stage >= 5):
                    heads.append((ftx, fty, "flower", cols))
                elif dry:
                    heads.append((ftx, fty, "boll", cols))

            if stage == 3 or (wild and stage < 5):
                heads.append((tx, ty, "bud", cols))
            elif stage == 4 and not wild:
                heads.append((tx, ty, "flower" if idx in (1, 4) else "bud", cols))
            elif stage == 5 or (wild and stage >= 5):
                heads.append((tx, ty, "flower", cols))
            elif dry:
                heads.append((tx, ty, "boll", cols))

        # Paint heads LAST inside their own panel cols so petals/bolls never bleed across cut edges!
        for idx, (hx, hy, kind, cols) in enumerate(heads):
            if kind == "bud":
                c.px(hx, hy - 1, FLAX_BUD, cols)
                c.px(hx - 1, hy, pals[0][2], cols)
                c.px(hx + 1, hy, pals[0][1], cols)
            elif kind == "flower":
                if wild or idx % 2 == 0:
                    c.blossom(
                        hx,
                        hy,
                        2.1,
                        (72, 114, 180),
                        (118, 168, 228),
                        (186, 220, 250),
                        FLAX_FLOWER_EYE,
                        cols=cols,
                        notched=True,
                    )
                else:
                    c.blossom(
                        hx,
                        hy,
                        2.0,
                        FLAX_FLOWER_DARK,
                        FLAX_FLOWER_MID,
                        FLAX_FLOWER_LIT,
                        FLAX_FLOWER_EYE,
                        cols=cols,
                        notched=True,
                    )
            else:
                c.px(hx, hy - 1, FLAX_BOLL_LIT, cols)
                c.px(hx - 1, hy, FLAX_BOLL_LIT, cols)
                c.px(hx, hy, FLAX_BOLL_MID, cols)
                c.px(hx + 1, hy, FLAX_BOLL_DARK, cols)
                c.px(hx, hy + 1, FLAX_BOLL_DARK, cols)
                c.px(hx - 1, hy + 1, FLAX_BOLL_MID, cols)
        c.clear_top()
        return c

    @classmethod
    def wild_carrot_strip(cls, mature: bool, rng: random.Random) -> Canvas:
        """Paint seamless spindly wild carrot stalks topped with lacy Queen Anne's lace umbels."""
        c = Canvas()
        pal = ((52, 84, 42), (76, 116, 56), (108, 148, 74))
        stems = (
            ((7, 6, 6, 4.8), (16, 15, 4, 5.4), (25, 26, 9, 4.4))
            if mature
            else ((8, 7, 13, 0.0), (17, 18, 11, 0.0), (24, 26, 15, 0.0))
        )
        for bx, tx, ty, r in stems:
            steps = 31 - ty
            for i in range(steps + 1):
                t = i / max(1, steps)
                sx = bx + (tx - bx) * (t**1.2)
                sy = 31.0 - steps * t
                c.px(sx, sy, pal[0] if t < 0.25 else pal[1] if t < 0.72 else pal[2])
                if 0.2 < t < 0.65 and i % 4 == 0:
                    side = -1 if (i // 4) % 2 == 0 else 1
                    c.line((sx, sy), (sx + side * 2.4, sy - 1.4), pal[1])
            if mature:
                c.umbel(tx, ty, r, r * 0.48, rng)
            else:
                c.px(tx, ty - 1, pal[2])
                c.px(tx - 1, ty, pal[1])
                c.px(tx + 1, ty, pal[1])
        c.clear_top()
        return c

    @staticmethod
    def dead_strip(rng: random.Random) -> Canvas:
        """Paint varied withered, bent, snapped ash-brown stalks seamlessly rooted on soil."""
        c = Canvas()
        for bx in (4, 9, 14, 19, 24, 28):
            side = -1 if rng.random() < 0.5 else 1
            reach = rng.uniform(5.5, 9.5) * side
            peak = rng.uniform(7.5, 13.5)
            prev = (float(bx), 31.0)
            for i in range(1, 10):
                t = i / 9.0
                x = bx + reach * t
                y = min(
                    31.0,
                    31.0
                    - peak * math.sin(t * math.pi * 0.86)
                    + (t * t * 3.8 if t > 0.5 else 0.0),
                )
                col = DEAD_LIT if t < 0.35 else DEAD_MID if t < 0.70 else DEAD_DARK
                c.line(prev, (x, y), col)
                prev = (x, y)
        c.clear_top()
        return c


# ---------------------------------------------------------------------------
# 3. Model assembly matching flora/plants.py (rosettes & jittered rings, zero X-crosses)
# ---------------------------------------------------------------------------


class CropModeler:
    """Assemble lush, organic, non-intersecting plant models using flora/plants.py placement.

    Every card slices a narrow region from a seamless 32x32 sheet so stems, leaves, flowers,
    ears, and seed bolls connect with zero floating joints and zero X-crossed clipping slabs.
    """

    @staticmethod
    def _ring_slices(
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
        """Scatter narrow sliced cards tangent around a jittered ring (matching flora/plants.py)."""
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
                CardBuilder.upright(
                    key, x, z, w, h, uv, (rx, yaw, rng.uniform(-4.0, 4.0))
                )
            )
        return cards

    @staticmethod
    def _rosette(
        key: str,
        cx: float,
        cz: float,
        outer_count: int,
        inner_count: int,
        height: float,
        rng: random.Random,
        outer_pitch: tuple[float, float] = (46.0, 62.0),
        inner_pitch: tuple[float, float] = (20.0, 34.0),
        uv_top: int = 2,
    ) -> list[Card]:
        """Arrange delicate fern-like carrot fronds in a real 3D rosette (exact fern-1.json style)."""
        cards: list[Card] = []
        yaw0 = rng.uniform(0, 360)
        slots = ((1, uv_top, 15, 32), (17, uv_top, 31, 32))
        for k in range(outer_count):
            yaw = yaw0 + k * (360.0 / outer_count) + rng.uniform(-18, 18)
            rad = math.radians(yaw)
            uv = slots[k % 2]
            ox, oz = cx + math.cos(rad) * 0.45, cz + math.sin(rad) * 0.45
            h = height * rng.uniform(0.88, 1.12)
            w = rng.uniform(4.4, 5.4)
            cards.append(
                CardBuilder.upright(
                    key,
                    ox,
                    oz,
                    w,
                    h,
                    uv,
                    (rng.uniform(*outer_pitch), yaw, rng.uniform(-3.0, 3.0)),
                )
            )
        for k in range(inner_count):
            yaw = yaw0 + 40.0 + k * (360.0 / max(1, inner_count)) + rng.uniform(-22, 22)
            rad = math.radians(yaw)
            uv = slots[(k + 1) % 2]
            ox, oz = cx + math.cos(rad) * 0.25, cz + math.sin(rad) * 0.25
            h = height * 0.86 * rng.uniform(0.86, 1.10)
            w = rng.uniform(3.8, 4.6)
            cards.append(
                CardBuilder.upright(
                    key,
                    ox,
                    oz,
                    w,
                    h,
                    uv,
                    (rng.uniform(*inner_pitch), yaw, rng.uniform(-3.0, 3.0)),
                )
            )
        return cards

    @classmethod
    def carrot_model(
        cls, stage: int, variant: int
    ) -> tuple[dict[str, str], list[Card]]:
        """Build lush fern-like carrot rosettes, two per block, with subtle root crowns at stage 6."""
        rng = random.Random(f"farming:model:carrot:{stage}:{variant}")
        cards: list[Card] = []
        if stage in (1, 2):
            tex = {"fronds": f"plant/crop_carrot_{stage}"}
            pts = (
                ((5.0, 5.2), (11.0, 10.6)) if stage == 1 else ((4.8, 5.4), (11.0, 10.4))
            )
            uv_top = 20 if stage == 1 else 12
            for px, pz in pts:
                jx, jz = px + rng.uniform(-1.1, 1.1), pz + rng.uniform(-1.1, 1.1)
                cards.extend(
                    cls._rosette(
                        "fronds",
                        jx,
                        jz,
                        3 if stage == 1 else 4,
                        0 if stage == 1 else 1,
                        3.8 if stage == 1 else 5.8,
                        rng,
                        outer_pitch=(22, 38) if stage == 1 else (36, 52),
                        uv_top=uv_top,
                    )
                )
            return tex, cards

        if stage == 3:
            tex = {"fronds": "plant/crop_carrot_fronds"}
            for px, pz in ((5.2, 5.6), (10.8, 10.4)):
                cards.extend(
                    cls._rosette(
                        "fronds",
                        px + rng.uniform(-1.2, 1.2),
                        pz + rng.uniform(-1.2, 1.2),
                        4,
                        2,
                        7.6,
                        rng,
                        outer_pitch=(42, 56),
                        inner_pitch=(18, 30),
                    )
                )
            return tex, cards

        # Stages 4, 5, 6: two lush organic 3D rosettes (14-20 cards total, exact fern-1.json beauty!).
        ripe = stage == 6
        tex = {
            "fronds": "plant/crop_carrot_fronds_ripe"
            if ripe
            else "plant/crop_carrot_fronds"
        }
        if ripe:
            tex["root"] = "plant/crop_carrot_root_cap"
        pts = (
            ((5.2, 5.4), (10.8, 10.6))
            if variant == 1
            else ((10.6, 5.2), (5.4, 10.8))
            if variant == 2
            else ((4.8, 8.6), (11.2, 7.2))
        )
        height = {4: 9.0, 5: 10.6, 6: 11.0}[stage]
        outer_n, inner_n = {4: (4, 2), 5: (5, 3), 6: (5, 3)}[stage]
        for px, pz in pts:
            cx, cz = px + rng.uniform(-1.0, 1.0), pz + rng.uniform(-1.0, 1.0)
            cards.extend(
                cls._rosette(
                    "fronds",
                    cx,
                    cz,
                    outer_n,
                    inner_n,
                    height,
                    rng,
                    outer_pitch=(50, 66) if ripe else (44, 58),
                    inner_pitch=(24, 38) if ripe else (18, 32),
                )
            )
            if ripe:
                # Subtle organic peeking orange shoulder nestled inside the parted rosette center.
                cards.append(
                    CardBuilder.flat(
                        "root",
                        cx,
                        1.08,
                        cz,
                        rng.uniform(2.7, 3.2),
                        rng.uniform(2.7, 3.2),
                        (10, 24, 22, 32),
                        (
                            rng.uniform(-10, 10),
                            rng.uniform(0, 180),
                            rng.uniform(-10, 10),
                        ),
                    )
                )
        return tex, cards

    @classmethod
    def grain_model(cls, stage: int, variant: int) -> tuple[dict[str, str], list[Card]]:
        """Build lush seamless grain models using whole 16-px panels (zero sliced ears, zero X-crosses)."""
        rng = random.Random(f"farming:model:grain:{stage}:{variant}")
        specs = {
            1: (6, 7.6, 4.4, 18, (2.2, 4.8), (-8, 12)),
            2: (7, 7.8, 7.4, 12, (2.2, 5.0), (-8, 14)),
            3: (8, 8.0, 10.6, 6, (2.2, 5.2), (-10, 15)),
            4: (8, 8.0, 13.0, 3, (2.2, 5.4), (-8, 14)),
            5: (9, 8.0, 14.8, 2, (2.2, 5.5), (-8, 14)),
            6: (10, 8.0, 15.8, 1, (2.2, 5.6), (-6, 18)),
        }
        count, w, h, uv_top, radii, pitch = specs[stage]
        return {"sheet": f"plant/crop_grain_{stage}"}, cls._ring_slices(
            "sheet",
            count,
            w,
            h,
            uv_top,
            rng,
            radii=radii,
            pitch_range=pitch,
            panel_mode=True,
        )

    @classmethod
    def flax_model(cls, stage: int, variant: int) -> tuple[dict[str, str], list[Card]]:
        """Build airy seamless flax models using whole 16-px panels (zero floating bolls, zero X-crosses)."""
        rng = random.Random(f"farming:model:flax:{stage}:{variant}")
        specs = {
            1: (6, 7.6, 4.2, 18, (2.0, 4.6), (-8, 12)),
            2: (7, 7.8, 7.0, 14, (2.0, 4.8), (-8, 14)),
            3: (8, 8.0, 10.4, 7, (2.0, 5.0), (-10, 15)),
            4: (8, 8.0, 12.6, 4, (2.0, 5.0), (-10, 16)),
            5: (9, 8.0, 14.4, 2, (2.0, 5.2), (-10, 16)),
            6: (9, 8.0, 14.8, 2, (2.0, 5.2), (-8, 18)),
        }
        count, w, h, uv_top, radii, pitch = specs[stage]
        return {"sheet": f"plant/crop_flax_{stage}"}, cls._ring_slices(
            "sheet",
            count,
            w,
            h,
            uv_top,
            rng,
            radii=radii,
            pitch_range=pitch,
            panel_mode=True,
        )

    @classmethod
    def dead_model(cls, variant: int) -> tuple[dict[str, str], list[Card]]:
        """Build collapsed withered ash-brown dead-crop ring (7 low-leaning cards <= 12)."""
        rng = random.Random(f"farming:model:dead:{variant}")
        return {"sheet": "plant/crop_dead"}, cls._ring_slices(
            "sheet", 7, 6.8, 6.8, 14, rng, radii=(1.8, 4.4), pitch_range=(18, 42)
        )

    @classmethod
    def wild_model(
        cls, species: str, mature: bool, variant: int
    ) -> tuple[dict[str, str], list[Card]]:
        """Build sparse, tall, lush seamless wild crops standing out from meadow grass (<= 16 cards)."""
        suffix = "" if mature else "_young"
        rng = random.Random(f"farming:model:wild:{species}{suffix}:{variant}")
        if species == "carrot":
            # Basal feathery carrot rosette + tall airy Queen Anne's lace umbel stalks!
            tex = {
                "fronds": "plant/crop_carrot_fronds",
                "umbels": f"plant/wild_carrot{suffix}",
            }
            cx, cz = 8.0 + rng.uniform(-1.8, 1.8), 8.0 + rng.uniform(-1.8, 1.8)
            cards = cls._rosette(
                "fronds",
                cx,
                cz,
                4,
                2 if mature else 1,
                7.6 if mature else 6.2,
                rng,
                outer_pitch=(46, 62),
                inner_pitch=(22, 36),
            )
            cards.extend(
                cls._ring_slices(
                    "umbels",
                    5 if mature else 3,
                    7.2,
                    15.2 if mature else 10.0,
                    2 if mature else 8,
                    rng,
                    radii=(1.6, 4.0),
                    pitch_range=(-8, 16),
                )
            )
            return tex, cards
        if species == "grain":
            return {"sheet": f"plant/wild_grain{suffix}"}, cls._ring_slices(
                "sheet",
                6 if mature else 4,
                8.0,
                16.0 if mature else 11.2,
                2 if mature else 8,
                rng,
                radii=(2.0, 5.0),
                pitch_range=(-8, 18),
                panel_mode=True,
            )
        return {"sheet": f"plant/wild_flax{suffix}"}, cls._ring_slices(
            "sheet",
            6 if mature else 4,
            8.0,
            15.4 if mature else 10.8,
            2 if mature else 8,
            rng,
            radii=(2.0, 5.0),
            pitch_range=(-10, 18),
            panel_mode=True,
        )


# ---------------------------------------------------------------------------
# Public generator entry point
# ---------------------------------------------------------------------------


def _build_soil(out: Output) -> None:
    """Emit poor-soil textures matching soil-low and farmland-low."""
    out.paint(
        f"{TEXTURES}/block",
        "farming",
        {
            "soil_poor": SoilPainter.soil_poor,
            "grass_side_poor": SoilPainter.grass_side_poor,
            "farmland_poor": SoilPainter.farmland_poor,
        },
    )


def _build_crops_and_wild(out: Output) -> None:
    """Emit seamless flora-style 32x32 plant sheets, 3-variant stage models, dead & wild crops."""
    sheets = {
        "crop_carrot_1": lambda r: CropPainter.carrot_young_sprouts(1, r),
        "crop_carrot_2": lambda r: CropPainter.carrot_young_sprouts(2, r),
        "crop_carrot_fronds": lambda r: CropPainter.carrot_fronds(False, r),
        "crop_carrot_fronds_ripe": lambda r: CropPainter.carrot_fronds(True, r),
        "crop_carrot_root_cap": CropPainter.carrot_root_cap,
        "crop_grain_1": lambda r: CropPainter.grain_strip(
            "young", 5.5, 9.0, 0.0, 0.0, r
        ),
        "crop_grain_2": lambda r: CropPainter.grain_strip(
            "young", 11.0, 15.5, 0.0, 0.0, r
        ),
        "crop_grain_3": lambda r: CropPainter.grain_strip(
            "young", 17.5, 22.0, 0.0, 0.0, r
        ),
        "crop_grain_4": lambda r: CropPainter.grain_strip(
            "unripe4", 22.0, 26.5, 5.0, 0.0, r
        ),
        "crop_grain_5": lambda r: CropPainter.grain_strip(
            "unripe5", 25.0, 29.5, 7.5, 0.0, r
        ),
        "crop_grain_6": lambda r: CropPainter.grain_strip(
            "ripe", 26.0, 30.2, 9.0, 0.52, r
        ),
        "crop_flax_1": lambda r: CropPainter.flax_strip(1, False, r),
        "crop_flax_2": lambda r: CropPainter.flax_strip(2, False, r),
        "crop_flax_3": lambda r: CropPainter.flax_strip(3, False, r),
        "crop_flax_4": lambda r: CropPainter.flax_strip(4, False, r),
        "crop_flax_5": lambda r: CropPainter.flax_strip(5, False, r),
        "crop_flax_6": lambda r: CropPainter.flax_strip(6, False, r),
        "crop_dead": CropPainter.dead_strip,
        "wild_carrot": lambda r: CropPainter.wild_carrot_strip(True, r),
        "wild_carrot_young": lambda r: CropPainter.wild_carrot_strip(False, r),
        "wild_grain": lambda r: CropPainter.grain_strip(
            "wild", 25.0, 30.5, 8.2, 0.46, r
        ),
        "wild_grain_young": lambda r: CropPainter.grain_strip(
            "young", 15.0, 21.5, 0.0, 0.0, r
        ),
        "wild_flax": lambda r: CropPainter.flax_strip(5, True, r),
        "wild_flax_young": lambda r: CropPainter.flax_strip(3, True, r),
    }
    for name, fn in sheets.items():
        out.add(
            f"{TEXTURES}/plant/{name}.png",
            fn(random.Random(f"farming:{name}")).to_png(),
        )

    for stage in range(1, 7):
        for species, model_fn in (
            ("carrot", CropModeler.carrot_model),
            ("grain", CropModeler.grain_model),
            ("flax", CropModeler.flax_model),
        ):
            names = [f"crop-{species}-{stage}-{v}" for v in (1, 2, 3)]
            for v, mname in enumerate(names, start=1):
                texs, cards = model_fn(stage, v)
                out.model(mname, texs, cards)

    dead_names = [f"crop-dead-{v}" for v in (1, 2, 3)]
    for v, mname in enumerate(dead_names, start=1):
        texs, cards = CropModeler.dead_model(v)
        out.model(mname, texs, cards)

    for species in ("carrot", "grain", "flax"):
        for mature, suffix in ((True, ""), (False, "-young")):
            code = f"wild-{species}{suffix}"
            names = [f"{code}-{v}" for v in (1, 2, 3)]
            for v, mname in enumerate(names, start=1):
                texs, cards = CropModeler.wild_model(species, mature, v)
                out.model(mname, texs, cards)


# ---------------------------------------------------------------------------
# 4. Pottery, liquid surfaces, 3D handheld items, clayforming & 16x16 UI icons
# ---------------------------------------------------------------------------


class PotteryPainter:
    """Paint cooking pot, bowls, 5 pot contents, and 3D item textures matching storage-vessel."""

    @staticmethod
    def cooking_pot_fired(rng: random.Random) -> Grid:
        """Paint fired terracotta pot sides with soot-kissed belly and dark slip shoulder band."""
        canvas = blank_canvas()
        field = periodic_field(rng, ((8, 0.7), (4, 0.3)))
        for y in range(SIZE):
            # Row 16 = y=8 (rim top), row 31 = y=0 (base).
            soot = max(0.0, (y - 25) / 6.0)
            for x in range(SIZE):
                v = 0.5 + 0.5 * field[y][x]
                col = blend_rgb(CLAY_FIRED_DARK, CLAY_FIRED_BASE, min(1.0, v * 1.1))
                if v > 0.72:
                    col = blend_rgb(col, CLAY_FIRED_WARM, (v - 0.72) / 0.28 * 0.65)
                if soot > 0.0:
                    col = blend_rgb(col, CLAY_FIRED_SOOT, soot * 0.55)
                # Rim lip highlight/shadow around y=7..8 (rows 16..18).
                if y == 16:
                    col = shift(CLAY_FIRED_WARM, rng.randint(-5, 6))
                elif y == 18:
                    col = shift(CLAY_FIRED_DARK, rng.randint(-6, 4))
                # Classic storage-vessel slip band on upper belly (rows 21..23).
                elif y == 21:
                    col = shift(SLIP_BAND_DARK, rng.randint(-4, 4))
                elif y == 22:
                    col = (
                        shift(SLIP_BAND_LIGHT, rng.randint(-6, 6))
                        if (x % 4 != 0)
                        else shift(SLIP_BAND_DARK, 0)
                    )
                elif y == 23:
                    col = shift(SLIP_BAND_DARK, rng.randint(-4, 4))
                paint_pixel(canvas, x, y, shift(col, rng.randint(-5, 5)))
        return canvas

    @staticmethod
    def cooking_pot_top(rng: random.Random) -> Grid:
        """Paint warm terracotta top face for the cooking pot rim and lugs."""
        canvas = blank_canvas()
        field = periodic_field(rng, ((8, 0.7), (4, 0.3)))
        for y in range(SIZE):
            for x in range(SIZE):
                t = max(0.0, min(1.0, 0.5 + 0.5 * field[y][x]))
                col = blend_rgb(CLAY_FIRED_BASE, CLAY_FIRED_WARM, t * 0.55)
                paint_pixel(canvas, x, y, shift(col, rng.randint(-6, 5)))
        return canvas

    @staticmethod
    def bowl_fired(rng: random.Random) -> Grid:
        """Paint fired terracotta bowl stack sides with crisp rim shadow bands every 2 units (4 px)."""
        canvas = blank_canvas()
        for y in range(SIZE):
            # Each stacked bowl spans 4 px vertically; bottom row of each gets contact shadow.
            phase = y % 4
            for x in range(SIZE):
                col = CLAY_FIRED_BASE
                if phase == 0:
                    col = shift(CLAY_FIRED_WARM, rng.randint(-4, 5))
                elif phase == 2:
                    col = shift(CLAY_FIRED_DARK, rng.randint(-5, 4))
                elif phase == 3:
                    col = shift(CLAY_FIRED_SOOT, rng.randint(-4, 4))
                # Subtle horizontal pottery wheel groove variation.
                col = shift(
                    col, int(math.sin(x * 0.4 + y * 1.1) * 4) + rng.randint(-4, 4)
                )
                paint_pixel(canvas, x, y, col)
        return canvas

    @staticmethod
    def _liquid_base(
        rng: random.Random,
        edge_col: RGB,
        mid_col: RGB,
        hi_col: RGB,
        swirl: bool = False,
    ) -> Grid:
        """Paint a concentric 32x32 pot liquid surface with subtle rim darkening."""
        canvas = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                dx, dy = (x - 15.5) / 15.5, (y - 15.5) / 15.5
                r = math.hypot(dx, dy)
                t = max(0.0, min(1.0, 1.0 - r * 0.9))
                col = blend_rgb(edge_col, mid_col, t)
                if swirl:
                    ring = math.sin(r * 13.0 + math.atan2(dy, dx) * 1.5)
                    if ring > 0.45:
                        col = blend_rgb(col, hi_col, 0.42)
                elif r < 0.72 and (abs(math.sin(r * 10.0)) > 0.85):
                    col = blend_rgb(col, hi_col, 0.28)
                paint_pixel(canvas, x, y, shift(col, rng.randint(-5, 5)))
        return canvas

    @classmethod
    def pot_water(cls, rng: random.Random) -> Grid:
        """Paint cool slate-teal calm pot water with gentle light shimmer."""
        c = cls._liquid_base(
            rng, (46, 78, 86), (68, 114, 120), (118, 168, 174), swirl=False
        )
        for sx, sy in ((11, 10), (12, 10), (10, 11), (19, 13), (14, 21)):
            paint_pixel(c, sx, sy, (166, 206, 210))
        return c

    @classmethod
    def pot_stew(cls, rng: random.Random) -> Grid:
        """Paint hearty rich brown vegetable stew with orange carrot rounds and sage herbs."""
        c = cls._liquid_base(
            rng, (86, 46, 26), (124, 68, 38), (158, 94, 54), swirl=False
        )
        # Chunky orange carrot rounds sitting right at the surface.
        for cx, cy in ((10, 11), (21, 12), (14, 20), (22, 22), (9, 22)):
            for dy in range(-2, 3):
                for dx in range(-2, 3):
                    if dx * dx + dy * dy <= 4:
                        col = CARROT_ROOT_LIT if dx + dy < 0 else CARROT_ROOT_MID
                        paint_wrap(c, cx + dx, cy + dy, shift(col, rng.randint(-8, 8)))
        # Earthy root/bolete chunks.
        for cx, cy in ((16, 10), (11, 17), (19, 18)):
            for dy in range(-1, 2):
                for dx in range(-1, 2):
                    paint_wrap(
                        c, cx + dx, cy + dy, shift((184, 152, 108), rng.randint(-8, 8))
                    )
        # Scattered green herb flecks.
        for _ in range(14):
            paint_wrap(
                c,
                rng.randint(6, 25),
                rng.randint(6, 25),
                shift(CARROT_LEAF_MID, rng.randint(-10, 12)),
            )
        return c

    @classmethod
    def pot_soup(cls, rng: random.Random) -> Grid:
        """Paint bright clear golden vegetable-grain soup with delicate diced carrot & grain."""
        c = cls._liquid_base(
            rng, (158, 124, 44), (208, 170, 62), (240, 212, 110), swirl=False
        )
        # Pale grain pearls floating softly in golden broth.
        for _ in range(18):
            gx, gy = rng.randint(6, 25), rng.randint(6, 25)
            paint_wrap(c, gx, gy, shift((244, 230, 176), rng.randint(-6, 6)))
            paint_wrap(c, gx + 1, gy, shift((226, 206, 136), rng.randint(-6, 6)))
        # Small orange carrot dices & bright green herb dots.
        for cx, cy in ((11, 12), (20, 15), (15, 22)):
            paint_wrap(c, cx, cy, CARROT_ROOT_LIT)
            paint_wrap(c, cx + 1, cy, CARROT_ROOT_MID)
        for _ in range(10):
            paint_wrap(
                c,
                rng.randint(7, 24),
                rng.randint(7, 24),
                shift(GRAIN_SHOOT_MID, rng.randint(-8, 10)),
            )
        return c

    @classmethod
    def pot_porridge(cls, rng: random.Random) -> Grid:
        """Paint thick creamy oat-ivory porridge with concentric spoon swirl and toasted flecks."""
        c = cls._liquid_base(
            rng, (184, 166, 132), (218, 202, 168), (244, 234, 208), swirl=True
        )
        for _ in range(24):
            px, py = rng.randint(6, 25), rng.randint(6, 25)
            paint_wrap(c, px, py, shift((174, 136, 78), rng.randint(-12, 12)))
        return c

    @classmethod
    def pot_compote(cls, rng: random.Random) -> Grid:
        """Paint glossy deep ruby-plum fruit compote with dark berries and pale shine."""
        c = cls._liquid_base(
            rng, (84, 22, 42), (144, 38, 66), (204, 78, 104), swirl=False
        )
        for cx, cy in ((11, 11), (19, 13), (14, 21), (22, 20)):
            for dy in range(-2, 2):
                for dx in range(-2, 2):
                    if dx * dx + dy * dy <= 3:
                        paint_wrap(c, cx + dx, cy + dy, (68, 36, 84))
            paint_wrap(c, cx - 1, cy - 1, (148, 114, 178))
        for cx, cy in ((16, 16), (9, 18), (21, 10)):
            paint_wrap(c, cx, cy, (232, 132, 152))
            paint_wrap(c, cx + 1, cy, (194, 58, 86))
        return c

    @staticmethod
    def item3d_carrot(rng: random.Random) -> Grid:
        """Paint 3D carrot body orange root texture with horizontal faint rings."""
        canvas = blank_canvas()
        for y in range(SIZE):
            ring = -8 if y % 6 == 0 else 0
            for x in range(SIZE):
                col = (
                    CARROT_ROOT_LIT
                    if x < 12
                    else CARROT_ROOT_DARK
                    if x > 22
                    else CARROT_ROOT_MID
                )
                paint_pixel(canvas, x, y, shift(col, ring + rng.randint(-6, 6)))
        return canvas

    @staticmethod
    def item3d_carrot_top(rng: random.Random) -> Grid:
        """Paint 3D carrot leafy tuft green texture."""
        canvas = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                col = (
                    CARROT_LEAF_LIT
                    if (x + y) % 5 == 0
                    else CARROT_LEAF_DARK
                    if (x * 2 + y) % 7 == 0
                    else CARROT_LEAF_MID
                )
                paint_pixel(canvas, x, y, shift(col, rng.randint(-6, 6)))
        return canvas


class UiIconPainter:
    """Paint crisp 16x16 pixel UI icons with quiet, colorblind-friendly silhouettes."""

    @staticmethod
    def _icon(rows: list[str], pal: dict[str, RGB]) -> bytes:
        """Encode a 16x16 RGBA icon from a character sprite map."""
        assert len(rows) == 16 and all(len(r) == 16 for r in rows), (
            "UI icon must be 16x16"
        )
        img = np.zeros((16, 16, 4), dtype=np.uint8)
        for y, row in enumerate(rows):
            for x, ch in enumerate(row):
                if ch in pal:
                    r, g, b = pal[ch]
                    img[y, x] = (r, g, b, OPAQUE)
        buf = io.BytesIO()
        Image.fromarray(img, mode="RGBA").save(buf, format="PNG")
        return buf.getvalue()

    @classmethod
    def build_all(cls, out: Output) -> None:
        """Emit all 5 nutrition icons and 3 farming crosshair icons under ui/."""
        outline = (20, 26, 30)
        icons: dict[str, tuple[list[str], dict[str, RGB]]] = {
            # Protein: quiet muted terracotta-rose meat-on-bone / drumstick silhouette.
            "nutrition_protein": (
                [
                    "................",
                    "......oooo......",
                    "....ooMMMMoo....",
                    "...oMMHHHHMMo...",
                    "..oMMHMMMMMMMo..",
                    "..oMMMMMMMMMMo..",
                    "..oMMMMMMddMMo..",
                    "...oMMMMddddo...",
                    "....ooMddooo....",
                    "......oBBo......",
                    "......oBBo......",
                    ".....oBbbBo.....",
                    ".....oB..Bo.....",
                    "......oooo......",
                    "................",
                    "................",
                ],
                {
                    "o": outline,
                    "M": (182, 108, 96),
                    "H": (212, 146, 134),
                    "d": (140, 76, 66),
                    "B": (222, 214, 194),
                    "b": (176, 168, 148),
                },
            ),
            # Vegetable: crisp sage-green carrot/leaf silhouette.
            "nutrition_vegetable": (
                [
                    "................",
                    ".........oo..oo.",
                    "........oGooGGo.",
                    "........ogGggGo.",
                    ".......oooggGo..",
                    "......oGGgGoo...",
                    ".....oGGGGgo....",
                    "....oGGGggo.....",
                    "....oGGgggo.....",
                    "...oGGgggo......",
                    "...oGgggo.......",
                    "..oGgggo........",
                    "..oGggo.........",
                    "...ooo..........",
                    "................",
                    "................",
                ],
                {"o": outline, "G": (132, 178, 102), "g": (86, 132, 66)},
            ),
            # Grain: golden wheat ear with symmetrical paired kernels.
            "nutrition_grain": (
                [
                    "................",
                    ".......oo.......",
                    "......oWWo......",
                    "....ooWwwWoo....",
                    "...oWWoWwoWWo...",
                    "....ooWwwWoo....",
                    "...oWWoWwoWWo...",
                    "....ooWwwWoo....",
                    "...oWWoWwoWWo...",
                    "....ooWwwWoo....",
                    "......oWwo......",
                    "......oWwo......",
                    "......oWwo......",
                    "......oWwo......",
                    ".......oo.......",
                    "................",
                ],
                {"o": outline, "W": (224, 186, 98), "w": (172, 136, 60)},
            ),
            # Fruit: muted plum-berry cluster with tiny green leaf.
            "nutrition_fruit": (
                [
                    "................",
                    ".......ooo......",
                    "......oGGoo.....",
                    ".......oo.o.....",
                    ".....ooFFoo.....",
                    "...ooFFffFFoo...",
                    "..oFFfFFFFfFFo..",
                    "..oFFfFFFFfFFo..",
                    "..oFFFffffFFfo..",
                    "...oFFffffFFo...",
                    "...oFffFFffFo...",
                    "....ooFffFoo....",
                    "......oooo......",
                    "................",
                    "................",
                    "................",
                ],
                {
                    "o": outline,
                    "F": (184, 106, 132),
                    "f": (132, 64, 88),
                    "G": (122, 162, 92),
                },
            ),
            # Dairy: pale cream milk jug / wedge silhouette.
            "nutrition_dairy": (
                [
                    "................",
                    ".....oooooo.....",
                    "....oCCCCCCo....",
                    ".....oCCCCo.....",
                    ".....oCccCo.....",
                    "....oCCCCCCo....",
                    "...oCCccccCCo...",
                    "...oCCcCCcCCo...",
                    "..oCCCcCCcCCCo..",
                    "..oCCCccccCCCo..",
                    "..oCCCCCCCCCCo..",
                    "..oCCccccccCCo..",
                    "...oCccccccCo...",
                    "....oooooooo....",
                    "................",
                    "................",
                ],
                {"o": outline, "C": (228, 224, 210), "c": (186, 180, 164)},
            ),
            # Farm fertility: layered rich soil block with subtle asymmetric mineral flecks (no face).
            "farm_fertility": (
                [
                    "................",
                    "................",
                    ".....oooooo.....",
                    "...ooTTTTTToo...",
                    "..oTTttTTTTTTo..",
                    "..oTTTTTTTTttTo.",
                    "..oMMMMMMMMMMMo.",
                    "..oMMdMMMMMMmMo.",
                    "..oDDDDDDDDDDDo.",
                    "..oDDDDdDDDDddo.",
                    "..oDDDDDDDddDDo.",
                    "...oDDDDDDDDDo..",
                    "....ooooooooo...",
                    "................",
                    "................",
                    "................",
                ],
                {
                    "o": outline,
                    "T": (158, 122, 82),
                    "t": (132, 98, 64),
                    "M": (116, 80, 50),
                    "m": (176, 152, 118),
                    "D": (76, 50, 32),
                    "d": (102, 72, 48),
                },
            ),
            # Farm moisture: crisp muted water droplet.
            "farm_moisture": (
                [
                    "................",
                    ".......oo.......",
                    "......oBBoo.....",
                    "......oBbbBo....",
                    ".....oBHbBbBo...",
                    "....oBHBbbBbBo..",
                    "...oBHBBbbBbBBo.",
                    "...oBHBbbbbBBBo.",
                    "...oBBBbbbbBBBo.",
                    "...oBBBbbbBBBBo.",
                    "....oBBBBbBBBo..",
                    ".....oBBBBBBoo..",
                    "......oooooo....",
                    "................",
                    "................",
                    "................",
                ],
                {
                    "o": outline,
                    "H": (190, 226, 236),
                    "B": (108, 168, 188),
                    "b": (72, 126, 146),
                },
            ),
            # Farm growth: slender twin-leaf seedling sprout.
            "farm_growth": (
                [
                    "................",
                    "................",
                    "...ooo....ooo...",
                    "..oGGGo..oGGGo..",
                    "..oGGggooGGggo..",
                    "...oGGgGoGGgo...",
                    "....ooGggGoo....",
                    "......oGGo......",
                    "......oGgo......",
                    "......oGgo......",
                    "......oGgo......",
                    "....oooGGooo....",
                    "...oTTTTTTTTTo..",
                    "....ooooooooo...",
                    "................",
                    "................",
                ],
                {
                    "o": outline,
                    "G": (138, 186, 98),
                    "g": (88, 132, 62),
                    "T": (128, 96, 68),
                },
            ),
        }
        for name, (rows, pal) in icons.items():
            out.add(f"ui/{name}.png", cls._icon(rows, pal))


def _build_pottery_and_items(out: Output) -> None:
    """Emit the textures of pot and bowls, 5 pot contents and 12 item icons."""
    out.paint(
        f"{TEXTURES}/block",
        "farming_pottery",
        {
            "cooking_pot_fired": PotteryPainter.cooking_pot_fired,
            "cooking_pot_top": PotteryPainter.cooking_pot_top,
            "bowl_fired": PotteryPainter.bowl_fired,
            "pot_water": PotteryPainter.pot_water,
            "pot_stew": PotteryPainter.pot_stew,
            "pot_soup": PotteryPainter.pot_soup,
            "pot_porridge": PotteryPainter.pot_porridge,
            "pot_compote": PotteryPainter.pot_compote,
        },
    )
    out.paint(
        f"{TEXTURES}/item3d",
        "farming_item3d",
        {
            "carrot": PotteryPainter.item3d_carrot,
            "carrot_top": PotteryPainter.item3d_carrot_top,
        },
    )
    out.icons(FARM_ICON_SPRITES, FARM_ICON_PALETTE)


def build(out: Output) -> None:
    """Collect all farming assets: soil, crops, wild flora, pottery, items, and UI icons."""
    _build_soil(out)
    _build_crops_and_wild(out)
    _build_pottery_and_items(out)
    UiIconPainter.build_all(out)
