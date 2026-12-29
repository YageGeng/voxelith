"""Paint the fire pit, the torch, the wooden chest and the hay bed with its loose straw."""

from __future__ import annotations

import math
import random
from functools import partial

from blocks.doors import DOOR_DARK
from canvas import (
    ITEM_PALETTE,
    OPAQUE,
    RGB,
    SIZE,
    Grid,
    Sprite,
    blank_canvas,
    color_at,
    grained,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
)
from common import TEXTURES, Card, Output
from items.textiles import STRIPE_DARK, WOOL_HIGH, WOOL_SHADE

# Hay bed straw (soft warm bedding, slightly paler than thatch).
BED_STRAW_PALETTE: tuple[RGB, ...] = (
    (174, 148, 84),
    (194, 166, 98),
    (210, 182, 112),
    (156, 130, 72),
    (222, 196, 126),
)
BED_WOOD: RGB = (146, 104, 62)


FIRE_ICON_SPRITES: dict[str, Sprite] = {
    # Both torches share the same wrapped grip and diagonal shaft.
    "torch": (
        1,
        1,
        [
            "          f",
            "         ff  r",
            "       r fyf f",
            "       ffyyyff",
            "       fyhhyf",
            "       ryhhyf",
            "       bfffrr",
            "      =wbbb",
            "      b==b",
            "     wwb",
            "    =wb",
            "   wwb",
            "  wwb",
            "  bb",
        ],
    ),
    "torch_out": (
        1,
        1,
        [
            "",
            "          os",
            "        osddo",
            "        dkdkk",
            "       sdkkk",
            "       dkkdk",
            "       bdkbk",
            "      awbbb",
            "      baab",
            "     wwb",
            "    =wb",
            "   wwb",
            "  wwb",
            "  bb",
        ],
    ),
    # Cross the logs over a stone ring and expose the cut ends in front.
    "fire_pit": (
        1,
        3,
        [
            "   ==w    =wb",
            "   wwww  =wwb",
            " ++ bwww=wwb",
            "+oos b=wwbb+o",
            "oss =wwbwwboos",
            "  ==wwbbwwwbs",
            " =t=bbb bb=t=b",
            "+=a=b +oo =a=b",
            "oobbo+ooossbb",
            " sssoossssoo",
            "     ss  ss",
        ],
    ),
}

BED_ICON_PALETTE: dict[str, RGB] = {
    "s": BED_STRAW_PALETTE[2],
    "S": BED_STRAW_PALETTE[0],
    "p": BED_STRAW_PALETTE[4],
    "w": WOOL_HIGH,
    "m": WOOL_SHADE,
    "d": STRIPE_DARK,
    "b": BED_WOOD,
    "B": DOOR_DARK,
}

BED_ICON_SPRITES: dict[str, Sprite] = {
    "hay_bed": (
        1,
        4,
        [
            " ppp          ",
            "pppSSsssssSSs ",
            "pSSssssSssSss ",
            "ssssSssssSsssS",
            "bBBBBBBBBBBBBb",
            "bB          Bb",
        ],
    ),
    "wool_bed": (
        1,
        4,
        [
            " ppp          ",
            "ppppwwdwwdwww ",
            "pSSpwwdwwdwwwm",
            "ssSmmmdmmdmmmm",
            "bBBBBBBBBBBBBb",
            "bB          Bb",
        ],
    ),
}


def fire_pit(rng):
    """Lay horizontal split bark and charcoal seams along the stacked logs."""
    rows = grained((116, 68, 39), rng, patch=20, grain=11)
    for y in range(SIZE):
        if y in (0, 17, 23, 24, 31):
            rows[y] = [
                (*shift((57, 34, 26), rng.randint(-9, 9)), OPAQUE) for _ in range(SIZE)
            ]
            continue
        for _ in range(3):
            start = rng.randrange(SIZE)
            shade = rng.choice((-43, -22, 32, 55))
            for x in range(start, min(start + rng.randint(3, 12), SIZE)):
                rows[y, x] = (*shift(color_at(rows, x, y), shade), OPAQUE)
    return rows


def chest(name, rng):
    """Frame planks with dark battens. The sides also show the lid seam and a lock."""
    rows = grained((150, 104, 56), rng, patch=12, grain=9)
    # The box insets every face by one sixteenth, so the frame starts there.
    for y in range(SIZE):
        for x in range(SIZE):
            top = 4 if name == "chest_side" else 2
            frame = x < 5 or x >= SIZE - 5 or y < top + 3 or y >= SIZE - 3
            if name == "chest_top":
                frame |= y >= SIZE - 5
            seam = name == "chest_side" and y in (13, 14)
            if frame or seam or (x + 1) % 8 == 0:
                rows[y][x] = (
                    *shift(color_at(rows, x, y), -62 if seam else -34),
                    OPAQUE,
                )
            if name == "chest_side" and 14 <= x < 18 and 11 <= y < 18:
                rows[y][x] = (*shift((186, 188, 184), rng.randint(-14, 14)), OPAQUE)
    return rows


def torch(name, rng):
    """Align the glowing or spent wick with the projected tip of the shaft."""
    rows = grained((142, 85, 42), rng)
    for y in range(21):
        if y >= 19:
            color = (85, 49, 29)
        elif name == "torch_out":
            color = (58, 53, 51) if y < 16 else (38, 31, 29)
        else:
            color = (255, 237, 119) if y < 16 else (255, 132, 23)
        rows[y] = [(*shift(color, rng.randint(-12, 12)), OPAQUE) for _ in range(SIZE)]
    return rows


def hay_bed_straw(rng: random.Random) -> Grid:
    """Paint loose, long crisscrossing golden bedding hay distinct from neat thatch."""
    field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
    rows = blank_canvas()
    for y in range(SIZE):
        for x in range(SIZE):
            base = BED_STRAW_PALETTE[(x // 2 + y // 2) % len(BED_STRAW_PALETTE)]
            tone = round(field[y][x] * 12.0) + rng.randint(-7, 7)
            paint_pixel(rows, x, y, shift(base, tone))
    # Long overlapping golden stalks read as soft loose hay rather than speckled noise.
    for _ in range(130):
        sx, sy = rng.randrange(SIZE), rng.randrange(SIZE)
        angle = rng.uniform(0, math.tau)
        length = rng.randint(6, 12)
        col = rng.choice(BED_STRAW_PALETTE)
        ca, sa = math.cos(angle), math.sin(angle)
        for step in range(length):
            shade = -10 if step < 2 else (8 if step > length - 3 else 0)
            paint_wrap(
                rows,
                round(sx + ca * step),
                round(sy + sa * step),
                shift(col, shade + rng.randint(-5, 5)),
            )
    return rows


def hay_bed_pillow(rng: random.Random) -> Grid:
    """Paint a slightly paler, tighter-bunched straw bolster for the head pillow."""
    rows = hay_bed_straw(rng)
    for y in range(SIZE):
        for x in range(SIZE):
            rows[y][x] = (*shift(color_at(rows, x, y), 12), OPAQUE)
    return rows


def hay_bed_frame(rng: random.Random) -> Grid:
    """Paint rustic oak side boards and corner rails for the thin bed base."""
    rows = grained(BED_WOOD, rng, patch=7, grain=5)
    for y in range(SIZE):
        for x in range(SIZE):
            seam = -20 if y in (24, 31) else (10 if y == 25 else 0)
            grain = round(math.sin(x * 0.35 + y * 0.2) * 5.0)
            rows[y][x] = (*shift(color_at(rows, x, y), seam + grain), OPAQUE)
    return rows


def hay_bed_strands(rng: random.Random) -> Grid:
    """Paint slender curved golden straw blades across 3-row bands so cards stay thin and bent."""
    rows = blank_canvas()
    # Ten 3-row horizontal bands (rows 0..2, 3..5, ..., 27..29); each card uses uv height=3
    # stretched over ~0.65 units (~0.22 units per texel = less than half the old stick width),
    # letting a single 1px blade bend gently and taper softly instead of looking like a dowel.
    for band in range(10):
        base_y = band * 3 + 1
        length = rng.randint(18, 30)
        col = rng.choice(BED_STRAW_PALETTE)
        curve = rng.choice((-1, 1))
        for x in range(length):
            t = x / max(1, length - 1)
            # Gentle bow (at most +/- 1 px) breaks the ruler-straight chopstick silhouette.
            offset = curve if t > 0.72 else 0
            if band % 3 == 0 and t < 0.22:
                offset = -curve
            py = base_y + offset
            shade = round(-10.0 + 18.0 * t) + rng.randint(-5, 5)
            paint_pixel(rows, x, py, shift(col, shade))
    return rows


def _hay_bed_cards(*, head: bool) -> list[Card]:
    """Scatter 16 slender curved straw wisps loosely across top and edges of one bed half."""
    rng = random.Random(f"hay-bed-cards:{'head' if head else 'foot'}")
    cards: list[Card] = []

    def stem(
        x0: float,
        y0: float,
        z0: float,
        length: float,
        rot: tuple[float, float, float],
        *,
        band: int,
        flat: bool = False,
        shade: tuple[float, float] = (0.80, 0.98),
    ) -> Card:
        # Each 3px-tall band spans 0.66 units (~0.22 units per pixel), making blades twice as
        # slender as a 0.5-unit single-row card while allowing a gentle natural curve.
        uv_y = (band % 10) * 3
        uv_end = min(SIZE, max(16, round(length * 4.5)))
        if flat:
            return {
                "texture": "strands",
                "from": [x0, y0, z0 - 0.33],
                "to": [x0 + length, y0, z0 + 0.33],
                "uv": [0, uv_y, uv_end, uv_y + 3],
                "pivot": [x0, y0, z0],
                "rotate": list(rot),
                "shade": list(shade),
            }
        return {
            "texture": "strands",
            "from": [x0, y0 - 0.33, z0],
            "to": [x0 + length, y0 + 0.33, z0],
            "uv": [0, uv_y, uv_end, uv_y + 3],
            "pivot": [x0, y0, z0],
            "rotate": list(rot),
            "shade": list(shade),
        }

    # 3 slender wisps per long side — tucked deeper in with short soft overhang (~1.6..3.0 u).
    for i in range(3):
        zw = rng.uniform(2.2, 13.8)
        ze = rng.uniform(2.2, 13.8)
        yw = rng.uniform(3.8, 4.7)
        ye = rng.uniform(3.8, 4.7)
        cards.append(
            stem(
                3.8,
                yw,
                zw,
                rng.uniform(4.2, 5.6),
                (rng.uniform(-10, 10), rng.uniform(122, 232), rng.uniform(-12, 8)),
                band=i * 2,
            )
        )
        cards.append(
            stem(
                12.2,
                ye,
                ze,
                rng.uniform(4.2, 5.6),
                (rng.uniform(-10, 10), rng.uniform(-58, 52), rng.uniform(-12, 8)),
                band=i * 2 + 1,
            )
        )

    # 4 wisps spilling softly over the outer head (-Z) or foot (+Z) rim (slightly drooped).
    end_z = 3.2 if head else 12.8
    for i in range(4):
        x = 3.0 + i * 3.2 + rng.uniform(-0.7, 0.7)
        y = rng.uniform(4.2, 5.5 if head else 4.7)
        base_yaw = rng.uniform(48, 132) if head else rng.uniform(-132, -48)
        cards.append(
            stem(
                x,
                y,
                end_z,
                rng.uniform(4.0, 5.4),
                (rng.uniform(-8, 8), base_yaw, rng.uniform(-10, 6)),
                band=i + 4,
            )
        )

    # 6 wisps resting nearly flat across the mattress top (including across the Z seam).
    for i in range(6):
        x = rng.uniform(3.2, 11.4)
        z = (
            rng.uniform(11.2, 14.8)
            if (head and i == 0)
            else (
                rng.uniform(0.6, 4.0)
                if (not head and i == 0)
                else rng.uniform(2.6, 13.4)
            )
        )
        y = rng.uniform(5.05, 5.14)
        cards.append(
            stem(
                x,
                y,
                z,
                rng.uniform(4.8, 7.6),
                (rng.uniform(-2.5, 3.0), rng.uniform(0, 360), rng.uniform(-3.0, 4.0)),
                band=i + 3,
                flat=True,
                shade=(0.86, 1.0),
            )
        )
    return cards


def build(out: Output) -> None:
    """Collect the furniture and the loose straw of the bed."""
    out.paint(
        f"{TEXTURES}/block",
        "",
        {
            "fire_pit": fire_pit,
            "chest_side": partial(chest, "chest_side"),
            "chest_top": partial(chest, "chest_top"),
            "torch": partial(torch, "torch"),
            "torch_out": partial(torch, "torch_out"),
        },
    )
    out.paint(
        f"{TEXTURES}/block",
        "block",
        {
            "hay_bed_straw": hay_bed_straw,
            "hay_bed_pillow": hay_bed_pillow,
            "hay_bed_frame": hay_bed_frame,
            "hay_bed_strands": hay_bed_strands,
        },
    )
    out.icons(FIRE_ICON_SPRITES, ITEM_PALETTE)
    out.icons(BED_ICON_SPRITES, BED_ICON_PALETTE)
    for name, head in (("hay-bed", False), ("hay-bed-head", True)):
        strands = {"strands": "block/hay_bed_strands"}
        out.model(name, strands, _hay_bed_cards(head=head))
