"""Paint juice liquids, juice bowl, juice buckets, worn leather belt, iron gears, and steel chain."""

from __future__ import annotations

import random
from dataclasses import dataclass

from blocks.cooperage import LiquidStyle
from canvas import (
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    blend_rgb,
    flecks,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
)
from common import TEXTURES, Output
from items.food import EGG_MILK_ICONS, EGG_MILK_PALETTE
from items.gearing_items import GEAR_SET_SPRITE, GEARING_ICONS
from items.leather import (
    BUCKET_FILLED_ROWS,
    LEATHER_PALETTE,
    LeatherPainter,
    LiquidTone,
)
from items.steel import STEEL_RAMP

# Fresh pressed berry juice: vivid ruby purple-red, lighter and fresher than liquid_fruit_wine.
JUICE_BLOCK_STYLE = LiquidStyle(
    dark=(110, 26, 70),
    mid=(166, 44, 102),
    light=(216, 78, 134),
    ripple_freq_x=1,
    ripple_freq_y=2,
    ripple_band=0.22,
    specks=(((242, 132, 172), 5),),
)

# Spoiled juice: dull grey-brown body with soft pale scum patches and frothy white foam.
SPOILED_JUICE_BLOCK_STYLE = LiquidStyle(
    dark=(84, 68, 60),
    mid=(118, 98, 86),
    light=(148, 128, 114),
    ripple_freq_x=1,
    ripple_freq_y=2,
    ripple_band=0.26,
    specks=(((228, 224, 214), 6), ((68, 54, 48), 8)),
    curds=7,
    curd_color=(240, 236, 226),
    curd_shadow=(106, 90, 80),
)

# Bucket and bowl liquid tones for fresh and spoiled juice.
JUICE_TONES: dict[str, LiquidTone] = {
    "juice": LiquidTone(
        hi=(238, 104, 152),
        mid=(186, 44, 100),
        shade=(116, 20, 64),
        glint=True,
    ),
    "spoiled_juice": LiquidTone(
        hi=(180, 166, 154),
        mid=(124, 104, 92),
        shade=(80, 64, 56),
        flecks=(242, 238, 228),
        swirl=True,
    ),
}

# Worn leather belt: faded dusty brown leather with chalky pale scuffs, cracks, and frayed edges.
WORN_LEATHER_HI: RGB = (196, 172, 146)
WORN_LEATHER_MID: RGB = (144, 106, 78)
WORN_LEATHER_SHADE: RGB = (102, 72, 52)
WORN_LEATHER_CRACK: RGB = (54, 36, 26)
WORN_LEATHER_FUZZ: RGB = (224, 212, 192)

WORN_BELT_PALETTE: dict[str, RGB] = {
    "F": WORN_LEATHER_FUZZ,
    "L": WORN_LEATHER_HI,
    "l": WORN_LEATHER_MID,
    "d": WORN_LEATHER_SHADE,
    "k": WORN_LEATHER_CRACK,
    "B": (204, 158, 104),
    "b": (146, 102, 62),
    "a": (92, 64, 42),
}

# Cast-iron gear set palette: matte dark charcoal-iron, distinct from bronze and brighter steel.
IRON_GEARS_PALETTE: dict[str, RGB] = {
    "H": (168, 174, 182),
    "M": (104, 108, 114),
    "S": (68, 70, 74),
    "D": (40, 42, 46),
    "A": (122, 126, 132),
    "a": (78, 80, 86),
    "x": (44, 44, 50),
}

# Steel chain palette: brighter, cooler blue-grey than forged iron_chain using STEEL_RAMP.
STEEL_CHAIN_PALETTE: dict[str, RGB] = {
    "W": STEEL_RAMP.hi,
    "S": STEEL_RAMP.body_warm,
    "M": STEEL_RAMP.mid,
    "D": STEEL_RAMP.shade,
    "k": STEEL_RAMP.dark,
}

# Worn belt icon keeps leather_belt's readable coil, with cohesive pale scuffs, cracks, and fuzz.
WORN_BELT_SPRITE: Sprite = (
    1,
    3,
    [
        "   LLFLLkll   ",
        "  LlkddddklF  ",
        " Ll        lL ",
        " ld  BaaB  dl ",
        " BaaB      dl ",
        " B  bLLkkllFk ",
        " BaabdddLdkk  ",
        "  kkFkkkdk    ",
    ],
)


@dataclass(frozen=True)
class WaterItemPainter:
    """Paint textures and sprites for the water-power slice items."""

    leather: LeatherPainter

    def bucket_sprite(
        self, tone: LiquidTone, extra_foam: bool
    ) -> tuple[Sprite, dict[str, RGB]]:
        """Build a filled bucket icon sprite and palette matching leather.py's stave silhouette."""
        rows = list(BUCKET_FILLED_ROWS)
        palette = dict(LEATHER_PALETTE)
        palette["1"] = tone.hi
        palette["2"] = tone.mid
        palette["3"] = tone.shade
        if tone.flecks is not None:
            # Sprinkle white foam clumps across the liquid surface for spoiled juice.
            row4 = list(rows[4])
            row5 = list(rows[5])
            row6 = list(rows[6])
            row5[4] = "4"
            row5[9] = "4"
            row6[6] = "4"
            if extra_foam:
                row4[3] = "4"
                row4[4] = "4"
                row5[9] = "4"
                row5[10] = "4"
                row6[6] = "2"
            rows[4] = "".join(row4)
            rows[5] = "".join(row5)
            rows[6] = "".join(row6)
            palette["4"] = tone.flecks
        return (1, 1, rows), palette

    def block_spoiled_juice(self, rng: random.Random) -> Grid:
        """Paint grey-brown spoiled juice with clustered frothy white foam bubbles."""
        rows = SPOILED_JUICE_BLOCK_STYLE.paint(rng)
        foam_centers = ((5, 6), (22, 11), (13, 24), (27, 26))
        for cx, cy in foam_centers:
            # Cluster tiny hollow-ish bubbles around each pale foam patch.
            for dx, dy in (
                (0, 0),
                (1, 0),
                (0, 1),
                (-1, 0),
                (2, 1),
                (1, -1),
            ):
                col: RGB = (246, 244, 236) if (dx + dy) % 2 == 0 else (220, 214, 204)
                paint_wrap(rows, cx + dx, cy + dy, shift(col, rng.randint(-3, 3)))
            paint_wrap(rows, cx + 1, cy + 1, (164, 152, 140))
        return rows

    def worn_leather_belt(self, rng: random.Random) -> Grid:
        """Paint faded, chalky, cracked, and frayed old leather belt strap."""
        field = periodic_field(rng, ((8, 0.75), (4, 0.5), (2, 0.3)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = field[y][x]
                base = blend_rgb(
                    WORN_LEATHER_SHADE,
                    WORN_LEATHER_HI,
                    max(0.0, min(1.0, 0.48 + 0.38 * val)),
                )
                # Soft chalky whitened wear bloom across broad raised zones.
                if val > 0.28:
                    base = blend_rgb(base, WORN_LEATHER_FUZZ, 0.36)
                # Slightly frayed pale fibers scattered sparingly along worn borders.
                if y in (0, SIZE - 1):
                    base = (
                        WORN_LEATHER_FUZZ
                        if (x + y * 5) % 6 == 0
                        else WORN_LEATHER_CRACK
                    )
                # Worn, broken, bleached edge stitching.
                elif y in (2, SIZE - 3) and x % 5 < 2 and val < 0.22:
                    base = shift(WORN_LEATHER_FUZZ, rng.randint(-8, 2))
                # Stretched and torn buckle-pin holes along the center.
                elif (
                    y in (14, 15, 16, 17)
                    and x % 6 == 3
                    and (y in (15, 16) or x % 12 == 3)
                ):
                    base = WORN_LEATHER_CRACK
                paint_pixel(rows, x, y, shift(base, rng.randint(-4, 4)))

        # Three clean deep dry transverse cracks with subtle pale flaking lips.
        crack_xs = (6, 16, 25)
        for cx in crack_xs:
            x = cx
            length = rng.randint(14, 24)
            y0 = rng.randint(3, SIZE - length - 3)
            for y in range(y0, y0 + length):
                if rng.random() < 0.28:
                    x = (x + rng.choice((-1, 1))) % SIZE
                paint_wrap(rows, x, y, WORN_LEATHER_CRACK)
                paint_wrap(
                    rows,
                    x + 1,
                    y,
                    blend_rgb(WORN_LEATHER_HI, WORN_LEATHER_FUZZ, 0.55),
                )
        flecks(rows, rng, WORN_LEATHER_FUZZ, 12, spread=5)
        return rows

    def worn_leather_belt_buckle(self, rng: random.Random) -> Grid:
        """Paint dull oxidized bronze-copper buckle matching an aged worn belt."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = 0.5 + 0.35 * field[y][x]
                col = blend_rgb(
                    (88, 68, 48),
                    (164, 132, 92),
                    max(0.0, min(1.0, val)),
                )
                if val > 0.72:
                    # Subtle dull pale verdigris-tan oxidation speck.
                    col = blend_rgb(col, (148, 152, 130), 0.32)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    def iron_gears(self, rng: random.Random) -> Grid:
        """Paint matte dark sand-cast iron with subtle tooth-band ridges and fine pitting."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.5), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            ridge = y % 8 in (1, 2)
            groove = y % 8 == 0
            for x in range(SIZE):
                val = 0.5 + 0.34 * field[y][x]
                col = blend_rgb(
                    (50, 52, 56),
                    (124, 128, 134),
                    max(0.0, min(1.0, val)),
                )
                if ridge:
                    col = blend_rgb(col, (172, 178, 186), 0.36)
                elif groove:
                    col = blend_rgb(col, (34, 36, 40), 0.5)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        # Sand-cast iron surface pores distinguish it from smooth bronze or steel.
        flecks(rows, rng, (40, 42, 46), 18, spread=4)
        flecks(rows, rng, (146, 150, 158), 10, spread=4)
        return rows

    def iron_gears_axle(self, rng: random.Random) -> Grid:
        """Paint dark brushed oiled iron for the short axle connecting cast-iron gears."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            streak = y % 4 == 1
            for x in range(SIZE):
                val = 0.5 + 0.3 * field[y][x]
                col = blend_rgb((42, 42, 48), (102, 106, 112), max(0.0, min(1.0, val)))
                if streak:
                    col = blend_rgb(col, (138, 142, 150), 0.28)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def steel_chain(self, rng: random.Random) -> Grid:
        """Paint bright cool blue-grey forged steel links echoing STEEL_RAMP."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45), (2, 0.2)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = 0.5 + 0.34 * field[y][x]
                col = blend_rgb(
                    STEEL_RAMP.body_dark,
                    STEEL_RAMP.body_mid,
                    max(0.0, min(1.0, val * 1.1)),
                )
                if y in (1, 2, SIZE - 3, SIZE - 2):
                    col = blend_rgb(col, STEEL_RAMP.edge_mid, 0.52)
                elif y in (0, SIZE - 1):
                    col = STEEL_RAMP.dark
                elif (x * 5 + y * 7) % 19 == 0:
                    col = blend_rgb(col, STEEL_RAMP.fleck_hi, 0.26)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    def steel_chain_hi(self, rng: random.Random) -> Grid:
        """Paint burnished bright steel so upright interlocking links separate cleanly."""
        field = periodic_field(rng, ((8, 0.65), (4, 0.4), (2, 0.2)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                val = 0.5 + 0.34 * field[y][x]
                col = blend_rgb(
                    STEEL_RAMP.shade,
                    STEEL_RAMP.body_warm,
                    max(0.0, min(1.0, val * 1.05)),
                )
                if y in (1, 2, SIZE - 3, SIZE - 2):
                    col = blend_rgb(col, STEEL_RAMP.edge_hi, 0.55)
                elif y in (0, SIZE - 1):
                    col = STEEL_RAMP.dark
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows


def build(out: Output) -> None:
    """Emit all water-power slice icons, block liquid textures, and 3D held item textures."""
    painter = WaterItemPainter(leather=LeatherPainter())

    # Block liquid textures referenced by liquid-juice.json and liquid-spoiled-juice.json.
    out.paint(
        f"{TEXTURES}/block",
        "water_items",
        {
            "liquid_juice": JUICE_BLOCK_STYLE.paint,
            "liquid_spoiled_juice": painter.block_spoiled_juice,
        },
    )

    # Fresh juice bowl reuses milk_bowl's terracotta silhouette.
    juice_bowl_palette = EGG_MILK_PALETTE | {
        "M": JUICE_TONES["juice"].hi,
        "m": JUICE_TONES["juice"].mid,
        "n": JUICE_TONES["juice"].shade,
    }
    out.icons({"juice_bowl": EGG_MILK_ICONS["milk_bowl"]}, juice_bowl_palette)

    # Bucket icons (no bucket JSON edits here; variants are added separately).
    for name, tone in JUICE_TONES.items():
        sprite, palette = painter.bucket_sprite(
            tone, extra_foam=(name == "spoiled_juice")
        )
        out.icons({f"bucket_{name}": sprite}, palette)

    # Mechanical and maintenance item icons reusing existing silhouettes.
    out.icons({"worn_leather_belt": WORN_BELT_SPRITE}, WORN_BELT_PALETTE)
    out.icons({"iron_gears": GEAR_SET_SPRITE}, IRON_GEARS_PALETTE)
    out.icons({"steel_chain": GEARING_ICONS["iron_chain"]}, STEEL_CHAIN_PALETTE)

    # 3D held item textures.
    out.paint(
        f"{TEXTURES}/item3d",
        "water_items",
        {
            "bucket_juice": lambda rng: painter.leather.liquid(
                rng, JUICE_TONES["juice"]
            ),
            "bucket_spoiled_juice": lambda rng: painter.leather.liquid(
                rng, JUICE_TONES["spoiled_juice"]
            ),
            "worn_leather_belt": painter.worn_leather_belt,
            "worn_leather_belt_buckle": painter.worn_leather_belt_buckle,
            "iron_gears": painter.iron_gears,
            "iron_gears_axle": painter.iron_gears_axle,
            "steel_chain": painter.steel_chain,
            "steel_chain_hi": painter.steel_chain_hi,
        },
    )
