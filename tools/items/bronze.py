"""Paint bronze tool, material, pure ingot, and metal armor icons plus 3D held textures."""

from __future__ import annotations

import math
import random

from canvas import (
    RGB,
    SIZE,
    Grid,
    Painter,
    Sprite,
    blank_canvas,
    blend_rgb,
    flecks,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output
from items.metal import (
    METAL_ICON_SPRITES,
    METAL_PALETTE,
    MetalRamp,
    brushed_edge_tex,
    hammered_metal_tex,
)

# Suffixes mirrored directly from the copper tool, head, blade, and material sprites.
BRONZE_TOOL_SUFFIXES: tuple[str, ...] = (
    "pickaxe_head",
    "hammer_head",
    "prospecting_pick_head",
    "axe_head",
    "shovel_head",
    "knife_blade",
    "sword_blade",
    "hoe_head",
    "saw_blade",
    "chisel_head",
    "spear_head",
    "sickle_blade",
    "pickaxe",
    "hammer",
    "prospecting_pick",
    "axe",
    "shovel",
    "knife",
    "shears",
    "sword",
    "hoe",
    "saw",
    "chisel",
    "spear",
    "sickle",
    "ingot",
    "bits",
    "billet",
)


# Four bronze alloys tuned to separate cleanly from each other and orange-red copper at 40 px.
BRONZE_RAMPS: dict[str, MetalRamp] = {
    # Classic warm golden-ochre bronze (distinctly yellower than copper, browner than gold).
    "tin_bronze": MetalRamp(
        hi=(240, 212, 132),
        mid=(204, 162, 82),
        shade=(152, 112, 48),
        dark=(98, 70, 28),
        body_dark=(104, 74, 30),
        body_mid=(172, 132, 62),
        body_warm=(222, 184, 104),
        edge_lo=(146, 108, 46),
        edge_mid=(204, 164, 86),
        edge_hi=(240, 212, 134),
        fleck_hi=(238, 212, 136),
        fleck_lo=(92, 66, 26),
    ),
    # Pale dusty rosy-champagne gold bronze (lighter and cooler-pink than tin bronze).
    "bismuth_bronze": MetalRamp(
        hi=(242, 224, 210),
        mid=(210, 180, 166),
        shade=(162, 130, 120),
        dark=(108, 82, 78),
        body_dark=(116, 88, 82),
        body_mid=(182, 150, 136),
        body_warm=(224, 198, 182),
        edge_lo=(156, 124, 114),
        edge_mid=(208, 178, 164),
        edge_hi=(242, 224, 210),
        fleck_hi=(240, 222, 208),
        fleck_lo=(98, 74, 70),
    ),
    # Deep plum-brown shakudo-like bronze with antique-gold edge highlights for crisp contrast.
    "black_bronze": MetalRamp(
        hi=(196, 160, 96),
        mid=(116, 84, 98),
        shade=(78, 54, 68),
        dark=(50, 34, 44),
        body_dark=(52, 36, 46),
        body_mid=(92, 66, 78),
        body_warm=(156, 126, 88),
        edge_lo=(74, 52, 64),
        edge_mid=(118, 88, 94),
        edge_hi=(196, 160, 96),
        fleck_hi=(198, 164, 102),
        fleck_lo=(44, 30, 38),
    ),
    # Dull olive-greyish-brown slag bronze that reads unmistakably impure and weak.
    "poor_bronze": MetalRamp(
        hi=(162, 154, 134),
        mid=(124, 114, 96),
        shade=(88, 80, 66),
        dark=(58, 52, 42),
        body_dark=(62, 56, 46),
        body_mid=(106, 98, 82),
        body_warm=(144, 136, 118),
        edge_lo=(84, 76, 62),
        edge_mid=(124, 116, 98),
        edge_hi=(162, 154, 134),
        fleck_hi=(158, 150, 130),
        fleck_lo=(52, 46, 38),
    ),
}

# The same alloys on the broad faces of an anvil, a little calmer than on an icon. They stay
# beside the ramps, so whoever tunes an alloy sees both:
# (dark, mid, lit, rim, subtle corner patina).
BRONZE_BLOCK_PALETTES: dict[str, tuple[RGB, RGB, RGB, RGB, RGB]] = {
    "tin_bronze": (
        (102, 72, 30),
        (168, 128, 60),
        (218, 180, 100),
        (238, 210, 130),
        (90, 132, 108),
    ),
    "bismuth_bronze": (
        (114, 86, 80),
        (180, 148, 134),
        (222, 196, 180),
        (240, 222, 208),
        (102, 136, 132),
    ),
    "black_bronze": (
        (50, 34, 44),
        (90, 64, 76),
        (148, 118, 86),
        (190, 154, 96),
        (94, 82, 116),
    ),
    "poor_bronze": (
        (60, 54, 44),
        (104, 96, 80),
        (140, 132, 114),
        (160, 152, 132),
        (96, 104, 84),
    ),
}

# Pure metal ingots matching each respective *_nugget while remaining distinct from one another.
PURE_INGOT_RAMPS: dict[str, MetalRamp] = {
    # Cool mid-light pewter-grey (darker and duller than bright white-silver).
    "tin": MetalRamp(
        hi=(218, 224, 230),
        mid=(166, 174, 184),
        shade=(118, 126, 138),
        dark=(76, 82, 92),
        body_dark=(88, 96, 108),
        body_mid=(158, 166, 176),
        body_warm=(214, 220, 226),
        edge_lo=(116, 124, 136),
        edge_mid=(176, 184, 194),
        edge_hi=(222, 228, 234),
        fleck_hi=(226, 232, 238),
        fleck_lo=(74, 80, 90),
    ),
    # Distinctly cool bluish-teal slate steel (darker and bluer than tin).
    "zinc": MetalRamp(
        hi=(180, 212, 228),
        mid=(118, 152, 174),
        shade=(76, 106, 126),
        dark=(48, 68, 84),
        body_dark=(54, 78, 96),
        body_mid=(112, 144, 166),
        body_warm=(180, 214, 230),
        edge_lo=(72, 102, 122),
        edge_mid=(132, 166, 188),
        edge_hi=(190, 220, 236),
        fleck_hi=(192, 222, 236),
        fleck_lo=(44, 64, 80),
    ),
    # Bright crisp cool-white metallic silver (clearly brighter than pewter tin).
    "silver": MetalRamp(
        hi=(252, 253, 255),
        mid=(218, 226, 236),
        shade=(162, 174, 190),
        dark=(108, 118, 134),
        body_dark=(118, 130, 146),
        body_mid=(202, 212, 224),
        body_warm=(250, 252, 255),
        edge_lo=(160, 172, 188),
        edge_mid=(224, 232, 240),
        edge_hi=(254, 254, 255),
        fleck_hi=(255, 255, 255),
        fleck_lo=(104, 114, 128),
    ),
    # Pure restrained yellow gold (brighter and more saturated yellow than tin bronze).
    "gold": MetalRamp(
        hi=(250, 226, 130),
        mid=(224, 180, 72),
        shade=(174, 128, 38),
        dark=(118, 82, 22),
        body_dark=(138, 98, 28),
        body_mid=(214, 170, 62),
        body_warm=(250, 224, 120),
        edge_lo=(174, 128, 38),
        edge_mid=(228, 186, 78),
        edge_hi=(252, 230, 138),
        fleck_hi=(254, 236, 148),
        fleck_lo=(114, 78, 20),
    ),
}

# Muted iridescent bismuth matching bismuth_nugget (gold crest, rose face, teal bevel). Its
# bodies have a painter of their own.
BISMUTH_ICON: dict[str, RGB] = {
    "H": (232, 206, 144),
    "C": (182, 126, 160),
    "c": (96, 158, 158),
    "k": (68, 70, 94),
}

# Shared armor material palette for hide backing, straps, and copper scales.
ARMOR_BASE_PALETTE: dict[str, RGB] = {
    # Cured hide leather aligned with garments.HIDE and STRAP.
    "L": (176, 130, 90),
    "l": (142, 98, 66),
    "u": (96, 64, 42),
    "s": (70, 44, 30),
    # Hemp/sinew lacing and rivets.
    "t": (198, 170, 118),
    # Copper ramp matching METAL_PALETTE for copper scales and copper scale armor.
    "H": METAL_PALETTE["H"],
    "C": METAL_PALETTE["C"],
    "c": METAL_PALETTE["c"],
    "k": METAL_PALETTE["k"],
}

# Sleeveless cured-hide vest: wide neckline and clean armholes, distinct from sleeved hide_coat.
HIDE_VEST_SPRITE: Sprite = (
    2,
    2,
    [
        "  LL    LL  ",
        "  Llu  ulL  ",
        "  LlLttLlL  ",
        "  llLuuLll  ",
        "  llLttLll  ",
        "  llluulll  ",
        "  llLttLll  ",
        "  ulluuulu  ",
        "  sLLLLLLs  ",
        "  suuuuuus  ",
        "  ssssssss  ",
    ],
)

# Three distinct overlapping rounded copper scales (two behind, one centered in front).
COPPER_SCALES_SPRITE: Sprite = (
    2,
    2,
    [
        " tHH    HHt ",
        " HCCCk kCCCH",
        " HCCCc cCCCH",
        "  kCCtHtCCk ",
        "   kHCCCHk  ",
        "   HCCHCC   ",
        "   HCCccC   ",
        "    kCCck   ",
        "     kk     ",
    ],
)

# Three interlocking oval metal rings with open centers for chain armor crafting.
RINGS_SPRITE: Sprite = (
    2,
    2,
    [
        "  HHHH      ",
        " Hc  CH     ",
        " C   HHHH   ",
        " c  Hc  CH  ",
        "  kkC    c  ",
        "  HHHc   c  ",
        " Hc  Ckkk   ",
        " C   c      ",
        " c   c      ",
        "  kkk       ",
    ],
)

# Sleeveless copper scale hauberk: shoulder straps, continuous staggered scale rows, leather hem.
COPPER_SCALE_ARMOR_SPRITE: Sprite = (
    1,
    1,
    [
        "   LL    LL   ",
        "   lL    Ll   ",
        "  slLuuuuLls  ",
        "  HCCHCCCHCC  ",
        "  kcckccckcc  ",
        "  CHCCCHCCCH  ",
        "  ckccckccck  ",
        "  HCCHCCCHCC  ",
        "  kcckccckcc  ",
        "  CHCCCHCCCH  ",
        "  ckccckccck  ",
        "   kccckcck   ",
        "   LLLLLLLL   ",
        "   ssssssss   ",
    ],
)

# Short-sleeved bronze chain hauberk with subtle staggered ring mesh and leather trim.
CHAIN_ARMOR_SPRITE: Sprite = (
    1,
    1,
    [
        "    sLLLLs    ",
        "  HCHuuuuHCH  ",
        " HcCcCHcCHcCH ",
        " cHcHcHcHcHcC ",
        " kcCHcCHcCHck ",
        "  k cHcHcH k  ",
        "    HcCcCHcC  ",
        "    cHcHcHcH  ",
        "    CHcCHcCH  ",
        "    kcHcHcHk  ",
        "   CcCHcCHcC  ",
        "   kckckckck  ",
        "   LLLLLLLLL  ",
        "   sssssssss  ",
    ],
)


def bismuth_ingot_tex(rng: random.Random, *, edge: bool) -> Grid:
    """Paint hammered iridescent bismuth ingot metal echoing bismuth_nugget without a bullseye."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
    # Restrained earthy iridescence shifting smoothly across gold, rose-magenta, and cool teal.
    palette: tuple[RGB, ...] = (
        (
            (236, 212, 152),
            (196, 138, 170),
            (116, 182, 178),
            (132, 136, 170),
        )
        if edge
        else (
            (204, 174, 108),
            (172, 106, 148),
            (88, 162, 158),
            (92, 96, 128),
        )
    )
    dimples = (
        (6, 7, 3.6, -12),
        (17, 6, 4.0, 10),
        (27, 9, 3.5, -10),
        (11, 18, 4.2, -14),
        (23, 17, 3.8, 10),
        (5, 27, 3.6, 10),
        (18, 26, 4.0, -12),
        (28, 25, 3.4, 8),
    )
    rows = blank_canvas()
    for y in range(SIZE):
        brush = (4 if (y % 4 == 1) else -2) if edge else 0
        for x in range(SIZE):
            val = field[y][x]
            # Organic oblique sheen across the cast bar rather than concentric target squares.
            phase = ((x * 0.045 + y * 0.065) + val * 0.65) % 1.0
            pos = phase * len(palette)
            i0 = int(pos) % len(palette)
            i1 = (i0 + 1) % len(palette)
            col = blend_rgb(palette[i0], palette[i1], pos - int(pos))
            shade = brush + rng.randint(-4, 4)
            if not edge:
                for cx, cy, rad, amp in dimples:
                    dist = math.hypot(x - cx, y - cy)
                    if dist < rad:
                        t = dist / rad
                        shade += round(abs(amp) * 0.45 if t > 0.74 else amp * (1.0 - t))
            paint_pixel(rows, x, y, shift(col, shade))
    if not edge:
        flecks(rows, rng, (242, 228, 188), 14, spread=6)
        flecks(rows, rng, (66, 68, 92), 12, spread=5)
    return rows


def build(out: Output) -> None:
    """Emit all bronze tool/material icons, pure metal ingots, armor materials, and 3D textures."""
    # Shared armor icons that use copper and hide directly.
    out.icons(
        {
            "hide_vest": HIDE_VEST_SPRITE,
            "copper_scales": COPPER_SCALES_SPRITE,
            "copper_scale_armor": COPPER_SCALE_ARMOR_SPRITE,
        },
        ARMOR_BASE_PALETTE,
    )

    # Four bronze alloys: reuse copper sprites via palette swap without duplicating patterns.
    tool_textures: dict[str, Painter] = {}
    for metal, ramp in BRONZE_RAMPS.items():
        sprites: dict[str, Sprite] = {
            f"{metal}_{suffix}": METAL_ICON_SPRITES[f"copper_{suffix}"]
            for suffix in BRONZE_TOOL_SUFFIXES
        }
        out.icons(sprites, ramp.icon_palette(METAL_PALETTE))
        out.icons(
            {
                f"{metal}_rings": RINGS_SPRITE,
                f"{metal}_chain_armor": CHAIN_ARMOR_SPRITE,
            },
            ramp.icon_palette(ARMOR_BASE_PALETTE),
        )
        tool_textures[f"tool_{metal}"] = lambda rng, r=ramp: hammered_metal_tex(rng, r)
        tool_textures[f"tool_{metal}_edge"] = lambda rng, r=ramp: brushed_edge_tex(
            rng, r
        )

    # Pure metal ingots: reuse copper_ingot silhouette with each metal's nugget-matched ramp.
    ingot = METAL_ICON_SPRITES["copper_ingot"]
    out.icons({"bismuth_ingot": ingot}, METAL_PALETTE | BISMUTH_ICON)
    ingot_textures: dict[str, Painter] = {
        "ingot_bismuth": lambda rng: bismuth_ingot_tex(rng, edge=False),
        "ingot_bismuth_edge": lambda rng: bismuth_ingot_tex(rng, edge=True),
    }
    for metal, ramp in PURE_INGOT_RAMPS.items():
        out.icons({f"{metal}_ingot": ingot}, ramp.icon_palette(METAL_PALETTE))
        ingot_textures[f"ingot_{metal}"] = lambda rng, r=ramp: hammered_metal_tex(
            rng, r
        )
        ingot_textures[f"ingot_{metal}_edge"] = lambda rng, r=ramp: brushed_edge_tex(
            rng, r
        )

    out.paint(f"{TEXTURES}/item3d", "bronze", tool_textures | ingot_textures)
