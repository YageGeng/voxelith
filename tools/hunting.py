"""Generate animal models, coat textures, hunting blocks, item icons, item3d sheets, and hide coat.

Every texture and model is seeded deterministically by its logical name so repeated runs
of `tools/generate.py` produce byte-identical outputs.
"""

from __future__ import annotations

import json
import math
import random
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

from common import PACK, RGB, TEXTURES, Grid, Output, Sprite
from texgen import (
    OPAQUE,
    SIZE,
    blank_canvas,
    blend_rgb,
    encode,
    paint_pixel,
    periodic_field,
    shift,
)
from warm import SKIN_BASE, SKIN_SHADE, SKIN_SIZE, _face_rect, _set_px

# ---------------------------------------------------------------------------
# 1. Animal UV packing, model validation, and JSON formatting helpers
# ---------------------------------------------------------------------------

# Pixel offsets inside a box UV unwrap block of size (w, h, d) starting at (u, v).
FaceRect = tuple[int, int, int, int]


def _box_unwrap_rects(u: int, v: int, w: int, h: int, d: int) -> dict[str, FaceRect]:
    """Return the six (x, y, fw, fh) face rectangles matching the engine UV contract."""
    return {
        "top": (u + d, v, w, d),
        "bottom": (u + d + w, v, w, d),
        "pos_x": (u, v + d, d, h),
        "front": (u + d, v + d, w, h),
        "neg_x": (u + d + w, v + d, d, h),
        "back": (u + 2 * d + w, v + d, w, h),
    }


def _pack_box_uvs(
    boxes: list[tuple[str, tuple[int, int, int]]], sheet_size: int
) -> dict[int, tuple[int, int]]:
    """Shelf-pack integer box unwraps onto a square power-of-two sheet without overlap."""
    indexed = []
    for idx, (_part_name, (w, h, d)) in enumerate(boxes):
        uw = 2 * (w + d)
        uh = d + h
        indexed.append((idx, uw, uh))
    # Sort tallest first for tight, predictable shelf utilization.
    indexed.sort(key=lambda item: (-item[2], -item[1], item[0]))

    x = 0
    y = 0
    row_h = 0
    placed: dict[int, tuple[int, int]] = {}
    for idx, uw, uh in indexed:
        if x + uw > sheet_size:
            x = 0
            y += row_h
            row_h = 0
        if uw > sheet_size or y + uh > sheet_size:
            raise ValueError(
                f"UV sheet {sheet_size}x{sheet_size} overflow at box {idx} ({uw}x{uh})"
            )
        placed[idx] = (x, y)
        x += uw
        row_h = max(row_h, uh)
    return placed


def _round_num(value: float) -> int | float:
    """Round floats to three decimals and emit exact integers as JSON ints."""
    rounded = round(float(value), 3)
    if rounded == 0.0:
        return 0
    if rounded.is_integer():
        return int(rounded)
    return rounded


def _round_vec(vec: list[float] | tuple[float, ...]) -> list[int | float]:
    """Normalize a coordinate or rotation vector for clean deterministic JSON."""
    return [_round_num(v) for v in vec]


def _make_box(
    frm: tuple[float, float, float],
    size: tuple[int, int, int],
    *,
    inflate: float = 0.0,
    style: str = "body",
) -> dict[str, Any]:
    """Describe one integer-sized box before UV assignment and texture painting."""
    return {
        "from": _round_vec(frm),
        "size": [int(s) for s in size],
        "inflate": _round_num(inflate),
        "_style": style,
    }


def _make_part(
    name: str,
    pivot: tuple[float, float, float],
    boxes: list[dict[str, Any]],
    *,
    parent: str | None = None,
    rotation: tuple[float, float, float] = (0.0, 0.0, 0.0),
    only: str | None = None,
) -> dict[str, Any]:
    """Construct one articulated part entry in the engine animal model schema."""
    part: dict[str, Any] = {
        "name": name,
        "pivot": _round_vec(pivot),
        "rotation": _round_vec(rotation),
        "boxes": boxes,
    }
    if parent is not None:
        part["parent"] = parent
    if only is not None:
        part["only"] = only
    return part


def _clip_seconds(
    seconds: float,
    loop: bool,
    tracks: dict[str, dict[str, list[list[Any]]]],
) -> dict[str, Any]:
    """Build a time-driven animation clip with normalized 0..1 keyframes."""
    return {
        "seconds": _round_num(seconds),
        "loop": loop,
        "tracks": {
            part: {
                kind: [[_round_num(t), _round_vec(v)] for t, v in frames]
                for kind, frames in track.items()
            }
            for part, track in tracks.items()
        },
    }


def _clip_stride(
    stride: float,
    loop: bool,
    tracks: dict[str, dict[str, list[list[Any]]]],
) -> dict[str, Any]:
    """Build a distance-driven locomotion animation clip with 0..1 keyframes."""
    return {
        "stride": _round_num(stride),
        "loop": loop,
        "tracks": {
            part: {
                kind: [[_round_num(t), _round_vec(v)] for t, v in frames]
                for kind, frames in track.items()
            }
            for part, track in tracks.items()
        },
    }


def _validate_animal_model(model: dict[str, Any], sheet_size: int) -> None:
    """Verify part uniqueness, parent links, UV bounds, box budget, and clip loops."""
    part_names: set[str] = set()
    box_count = 0
    for part in model["parts"]:
        name = part["name"]
        if name in part_names:
            raise ValueError(f"{model['texture']}: duplicate part '{name}'")
        part_names.add(name)
        only = part.get("only")
        if only is not None and only not in {"male", "female", "young", "adult"}:
            raise ValueError(f"{model['texture']}: invalid only='{only}' on '{name}'")
        for box in part["boxes"]:
            box_count += 1
            w, h, d = box["size"]
            u, v = box["uv"]
            if not all(isinstance(s, int) and s > 0 for s in (w, h, d)):
                raise ValueError(f"{model['texture']}: non-integer size in '{name}'")
            if u < 0 or v < 0 or u + 2 * (w + d) > sheet_size or v + d + h > sheet_size:
                raise ValueError(f"{model['texture']}: UV overflow in '{name}'")
    if box_count > 24:
        raise ValueError(f"{model['texture']}: {box_count} boxes exceeds budget of 24")
    for part in model["parts"]:
        parent = part.get("parent")
        if parent is not None and parent not in part_names:
            raise ValueError(f"{model['texture']}: missing parent '{parent}'")

    required = {"idle", "walk", "run", "graze", "alert", "attack", "dead", "held"}
    missing = required - set(model["clips"].keys())
    if missing:
        raise ValueError(f"{model['texture']}: missing clips {sorted(missing)}")
    for clip_name, clip in model["clips"].items():
        if ("seconds" in clip) == ("stride" in clip):
            raise ValueError(
                f"{model['texture']}: clip '{clip_name}' needs exactly one of seconds/stride"
            )
        for part_name, track in clip["tracks"].items():
            if part_name not in part_names:
                raise ValueError(
                    f"{model['texture']}: clip '{clip_name}' references unknown part '{part_name}'"
                )
            for kind, frames in track.items():
                if frames[0][0] != 0 or frames[-1][0] != 1:
                    raise ValueError(
                        f"{model['texture']}: {clip_name}.{part_name}.{kind} must span 0..1"
                    )
                if clip["loop"] and frames[0][1] != frames[-1][1]:
                    raise ValueError(
                        f"{model['texture']}: looping {clip_name}.{part_name}.{kind} endpoints differ"
                    )


# ---------------------------------------------------------------------------
# 2. Procedural coat & fur painter (directional streaks, shading, eyes, glints)
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class CoatPalette:
    """Natural Vintage Story fur, plumage, or hide palette with countershading."""

    dorsal: RGB
    mid: RGB
    flank: RGB
    belly: RGB
    dark: RGB
    accent: RGB
    muzzle: RGB
    nose: RGB
    eye: RGB = (28, 22, 18)
    eye_glint: RGB = (238, 232, 220)
    inner_ear: RGB = (182, 134, 122)
    hoof: RGB = (58, 48, 42)
    tail_light: RGB = (224, 218, 206)
    comb: RGB = (158, 46, 38)
    beak: RGB = (188, 150, 74)
    rooster_hackle: RGB = (154, 88, 42)
    rooster_tail: RGB = (42, 64, 58)
    spots: RGB | None = None
    stripes: RGB | None = None


class CoatPainter:
    """Paint rich directional fur, feather, and detail pixels directly into UV rectangles."""

    def __init__(self, size: int, palette: CoatPalette, seed: str) -> None:
        """Prepare an empty transparent RGBA canvas and deterministic RNG."""
        self.size = size
        self.pal = palette
        self.rng = random.Random(seed)
        self.canvas: Grid = [[(0, 0, 0, 0)] * size for _ in range(size)]

    def _px(self, x: int, y: int, rgb: RGB) -> None:
        """Write one opaque pixel inside the texture bounds."""
        if 0 <= x < self.size and 0 <= y < self.size:
            self.canvas[y][x] = (*rgb, OPAQUE)

    def _fur_tone(
        self,
        base: RGB,
        lx: int,
        ly: int,
        fw: int,
        fh: int,
        *,
        vertical: bool = True,
        variation: int = 9,
        dappled: bool = False,
    ) -> RGB:
        """Sample mottled animal coat color with directional hair/feather streaks."""
        # Hash-based streak groups give natural tufted hairs without flat fills or pure noise.
        axis_a = lx if vertical else ly
        axis_b = ly if vertical else lx
        strand = ((axis_a * 37 + (axis_b // 2) * 19) % 13) / 12.0 - 0.5
        tuft = ((axis_a * 17 + axis_b * 11 + (axis_a // 2) * 23) % 9) / 8.0 - 0.5
        delta = round(strand * variation * 1.15 + tuft * variation * 0.7)
        col = shift(base, delta)
        if dappled and ((lx * 29 + ly * 43) % 17 == 0):
            col = blend_rgb(col, self.pal.dark, 0.32)
        if (lx * 13 + ly * 31) % 23 == 0:
            col = blend_rgb(col, self.pal.flank, 0.25)
        return shift(col, self.rng.randint(-4, 4))

    def paint_box(self, u: int, v: int, w: int, h: int, d: int, style: str) -> None:
        """Paint all six faces of one animal box according to its anatomical style."""
        rects = _box_unwrap_rects(u, v, w, h, d)
        for face, (x0, y0, fw, fh) in rects.items():
            for ly in range(fh):
                for lx in range(fw):
                    col = self._sample_face_px(style, face, lx, ly, fw, fh)
                    self._px(x0 + lx, y0 + ly, col)
        # Apply crisp anatomical overlays (eyes with glint, nostrils, ear hollows, spots).
        self._apply_details(rects, w, h, d, style)

    def _sample_face_px(
        self, style: str, face: str, lx: int, ly: int, fw: int, fh: int
    ) -> RGB:
        """Choose shaded natural fur, skin, feather, horn, or bone tone per face pixel."""
        t = ly / max(1, fh - 1)
        if style in {"body", "rump", "shoulder", "waist"}:
            if face == "top":
                # Subtle darker spine ridge centered along x.
                cx = abs(lx - (fw - 1) / 2.0) / max(1.0, fw / 2.0)
                base = blend_rgb(self.pal.dorsal, self.pal.mid, min(1.0, cx * 0.9))
                return self._fur_tone(
                    base, lx, ly, fw, fh, vertical=True, variation=10, dappled=True
                )
            if face == "bottom":
                return self._fur_tone(
                    self.pal.belly, lx, ly, fw, fh, vertical=True, variation=7
                )
            if face in {"front", "back"}:
                base = blend_rgb(self.pal.dorsal, self.pal.belly, t * 0.85)
                if style == "rump" and face == "back" and t > 0.28 and 0 < lx < fw - 1:
                    base = blend_rgb(base, self.pal.tail_light, 0.52)
                return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=9)
            # Side flanks: warm countershading from dorsal down to paler belly.
            if t < 0.28:
                base = blend_rgb(self.pal.dorsal, self.pal.mid, t / 0.28)
            elif t < 0.72:
                base = blend_rgb(self.pal.mid, self.pal.flank, (t - 0.28) / 0.44)
            else:
                base = blend_rgb(self.pal.flank, self.pal.belly, (t - 0.72) / 0.28)
            striped = ly in range(1, fh - 1) and ly % 2 == 0 and t < 0.65
            if self.pal.stripes is not None and striped:
                base = blend_rgb(base, self.pal.stripes, 0.65)
            return self._fur_tone(
                base, lx, ly, fw, fh, vertical=False, variation=10, dappled=True
            )

        if style == "ruff":
            base = blend_rgb(self.pal.dark, self.pal.flank, 0.35 + 0.55 * t)
            if face == "front":
                base = blend_rgb(self.pal.flank, self.pal.belly, 0.4 + 0.4 * t)
            elif face == "top":
                base = self.pal.dark
            return self._fur_tone(
                base, lx, ly, fw, fh, vertical=True, variation=12, dappled=True
            )

        if style == "neck":
            base = (
                self.pal.dorsal
                if face == "back"
                else (self.pal.belly if face == "front" else self.pal.mid)
            )
            if face in {"pos_x", "neg_x"}:
                base = blend_rgb(self.pal.mid, self.pal.belly, 1.0 - t * 0.4)
                if face == "pos_x" and lx < fw // 2:
                    base = blend_rgb(base, self.pal.dorsal, 0.35)
                if face == "neg_x" and lx >= fw // 2:
                    base = blend_rgb(base, self.pal.dorsal, 0.35)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=9)

        if style == "hackle":
            base = blend_rgb(self.pal.rooster_hackle, self.pal.dorsal, t * 0.45)
            return self._fur_tone(
                base, lx, ly, fw, fh, vertical=True, variation=12, dappled=True
            )

        if style == "head":
            base = self.pal.dorsal if face == "top" else self.pal.mid
            if face == "bottom":
                base = self.pal.belly
            if face == "front":
                base = blend_rgb(self.pal.mid, self.pal.muzzle, max(0.0, t - 0.35))
            # Subtle warm cheek / dark brow shading on sides.
            if face in {"pos_x", "neg_x"} and t > 0.55:
                base = blend_rgb(base, self.pal.belly, 0.45)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=8)

        if style == "muzzle":
            base = self.pal.muzzle
            if face == "top":
                base = blend_rgb(self.pal.mid, self.pal.dark, 0.35)
            if face == "bottom":
                base = blend_rgb(self.pal.muzzle, self.pal.belly, 0.5)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=False, variation=6)

        if style == "jaw":
            base = blend_rgb(self.pal.muzzle, self.pal.dark, 0.25)
            if face == "top":
                base = (128, 62, 58)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=False, variation=5)

        if style == "ear":
            if face == "front":
                return shift(self.pal.inner_ear, self.rng.randint(-6, 6))
            base = blend_rgb(self.pal.mid, self.pal.dark, 0.2 + 0.3 * (1.0 - t))
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=8)

        if style == "leg_upper":
            base = blend_rgb(self.pal.mid, self.pal.dark, 0.15 + 0.2 * t)
            if face == "bottom":
                base = self.pal.dark
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=8)

        if style == "leg_lower":
            # Darken toward the ankle and paint crisp hooves/paws at the bottom row.
            if ly == fh - 1 or face == "bottom":
                return shift(self.pal.hoof, self.rng.randint(-5, 5))
            if ly == fh - 2:
                return shift(
                    blend_rgb(self.pal.dark, self.pal.hoof, 0.55),
                    self.rng.randint(-5, 5),
                )
            base = blend_rgb(self.pal.accent, self.pal.dark, t * 0.6)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=7)

        if style == "chicken_leg":
            # Scaly warm ochre-yellow tarsus and toes.
            scale = 8 if (ly % 2 == 0) else -6
            return shift(self.pal.beak, scale + self.rng.randint(-4, 4))

        if style == "wing":
            # Layered scalloped covert & primary feathers.
            row_band = (ly % 2) * 0.3
            base = blend_rgb(
                self.pal.mid, self.pal.dark, row_band + (0.35 if t > 0.68 else 0.0)
            )
            if face in {"pos_x", "neg_x"} and (lx + ly * 2) % 4 == 0:
                base = blend_rgb(base, self.pal.flank, 0.45)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=False, variation=10)

        if style == "tail":
            if face == "bottom":
                return shift(self.pal.tail_light, self.rng.randint(-5, 5))
            base = blend_rgb(self.pal.mid, self.pal.dark, t * 0.55)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=9)

        if style == "tail_tip":
            base = blend_rgb(self.pal.dark, (28, 26, 28), 0.55 * t)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=8)

        if style == "tail_white":
            base = (
                self.pal.tail_light
                if face in {"bottom", "back"}
                else blend_rgb(self.pal.flank, self.pal.tail_light, 0.6)
            )
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=7)

        if style == "rooster_tail":
            sheen = 10 if (lx + ly) % 3 == 0 else -6
            base = blend_rgb(self.pal.rooster_tail, (26, 36, 36), t * 0.4)
            return shift(base, sheen + self.rng.randint(-4, 4))

        if style == "antler":
            # Weathered bone-ivory rack slightly darker near the skull burr.
            base = blend_rgb((152, 132, 104), (218, 206, 182), max(0.0, 1.0 - t * 0.85))
            return shift(base, self.rng.randint(-7, 7))

        if style == "tusk":
            return shift(
                (226, 218, 198) if ly == 0 else (186, 174, 150), self.rng.randint(-4, 4)
            )

        if style == "comb":
            return shift(
                self.pal.comb, (8 if ly == 0 else -6) + self.rng.randint(-5, 5)
            )

        if style == "beak":
            return shift(
                self.pal.beak, (10 if face == "top" else -6) + self.rng.randint(-4, 4)
            )

        if style == "snout_pig":
            return shift(
                self.pal.muzzle,
                (6 if face == "front" else -4) + self.rng.randint(-5, 5),
            )

        return self._fur_tone(self.pal.mid, lx, ly, fw, fh, vertical=True, variation=8)

    def _apply_details(
        self, rects: dict[str, FaceRect], w: int, h: int, d: int, style: str
    ) -> None:
        """Paint eyes with crisp specular glints, nostrils, mouth lines, and fawn spots."""
        if style == "head":
            # Compact natural eyes placed near the front (-z) edge of each cheek.
            ex_pos = rects["pos_x"][0] + max(0, d - 2)
            ex_neg = rects["neg_x"][0] + min(d - 1, 1)
            ey = rects["pos_x"][1] + max(0, min(h - 2, max(1, h // 3)))
            if d >= 4 and h >= 4:
                # Larger species (deer, pig, wolf): crisp 1px dark eye with glint above-rear.
                self._px(ex_pos, ey, self.pal.eye)
                self._px(ex_pos - 1, ey, self.pal.eye_glint)
                self._px(ex_neg, ey, self.pal.eye)
                self._px(ex_neg + 1, ey, self.pal.eye_glint)
                # Subtle dark brow line above eye.
                self._px(ex_pos, ey - 1, shift(self.pal.dark, -8))
                self._px(ex_neg, ey - 1, shift(self.pal.dark, -8))
            else:
                # Small species (rabbit, chicken): clean 1px dark bead eye with rear glint.
                self._px(ex_pos, ey, self.pal.eye)
                self._px(ex_neg, ey, self.pal.eye)
                if d >= 2:
                    self._px(ex_pos - 1, ey, self.pal.eye_glint)
                    self._px(ex_neg + 1, ey, self.pal.eye_glint)

        elif style == "muzzle":
            fx, fy, fw, fh = rects["front"]
            for lx in range(fw):
                self._px(fx + lx, fy, self.pal.nose)
            if fw >= 2 and fh >= 2:
                self._px(fx, fy + 1, shift(self.pal.nose, 18))
                self._px(fx + fw - 1, fy + 1, shift(self.pal.nose, 18))
            # Subtle mouth cleft line along lower edge.
            if fh >= 2:
                self._px(fx + fw // 2, fy + fh - 1, shift(self.pal.dark, -18))

        elif style == "snout_pig":
            fx, fy, fw, fh = rects["front"]
            if fw >= 3 and fh >= 2:
                self._px(fx + 0, fy + 1, (48, 30, 30))
                self._px(fx + fw - 1, fy + 1, (48, 30, 30))
            elif fw >= 2 and fh >= 1:
                self._px(fx, fy, (48, 30, 30))
                self._px(fx + fw - 1, fy, (48, 30, 30))

        elif style == "ear" and w >= 1 and h >= 3:
            fx, fy, fw, fh = rects["front"]
            for ly in range(1, fh - 1):
                for lx in range(fw):
                    self._px(
                        fx + lx,
                        fy + ly,
                        shift(self.pal.inner_ear, 12 if ly == 1 else -4),
                    )

        elif style in {"body", "rump"} and self.pal.spots is not None:
            # Soft pale dappled spots on fawn backs and upper flanks.
            for face in ("top", "pos_x", "neg_x"):
                rx, ry, fw, fh = rects[face]
                max_y = fh if face == "top" else max(2, int(fh * 0.62))
                for _ in range(max(4, (fw * max_y) // 14)):
                    sx = self.rng.randrange(1, max(2, fw - 1))
                    sy = self.rng.randrange(0, max(1, max_y - 1))
                    spot = shift(self.pal.spots, self.rng.randint(-6, 6))
                    self._px(rx + sx, ry + sy, spot)
                    if self.rng.random() < 0.45 and sx + 1 < fw - 1:
                        self._px(rx + sx + 1, ry + sy, shift(spot, -10))


# ---------------------------------------------------------------------------
# 3. Species definitions (Vintage Story proportions, articulated 2-segment legs)
# ---------------------------------------------------------------------------


def _compile_species(
    species: str,
    sheet_size: int,
    young_scale: float,
    parts: list[dict[str, Any]],
    clips: dict[str, dict[str, Any]],
    adult_palette: CoatPalette,
    young_palette: CoatPalette | None = None,
    painter: type[CoatPainter] = CoatPainter,
) -> tuple[dict[str, Any], Grid, Grid | None]:
    """Pack UVs, strip internal paint tags, validate model, and paint adult/young sheets."""
    box_refs: list[tuple[str, tuple[int, int, int]]] = []
    box_dicts: list[dict[str, Any]] = []
    for part in parts:
        for box in part["boxes"]:
            box_refs.append((part["name"], tuple(box["size"])))
            box_dicts.append(box)
    uv_map = _pack_box_uvs(box_refs, sheet_size)
    paint_jobs: list[tuple[int, int, int, int, int, str]] = []
    for idx, box in enumerate(box_dicts):
        u, v = uv_map[idx]
        w, h, d = box["size"]
        style = box.pop("_style")
        box["uv"] = [u, v]
        paint_jobs.append((u, v, w, h, d, style))

    model: dict[str, Any] = {
        "texture": f"animal/{species}",
        "young_scale": _round_num(young_scale),
        "parts": parts,
        "clips": clips,
    }
    if young_palette is not None:
        model["young_texture"] = f"animal/{species}_young"

    _validate_animal_model(model, sheet_size)

    adult = painter(sheet_size, adult_palette, f"animal:{species}:adult")
    for job in paint_jobs:
        adult.paint_box(*job)

    young_canvas = None
    if young_palette is not None:
        young = painter(sheet_size, young_palette, f"animal:{species}:young")
        for job in paint_jobs:
            young.paint_box(*job)
        young_canvas = young.canvas

    return model, adult.canvas, young_canvas


def build_rabbit() -> tuple[dict[str, Any], Grid, Grid | None]:
    """Wild European rabbit / hare: crouched haunches, tall ears, cotton scut, hopping gait."""
    # Target size: ~0.4 x 0.4 blocks (~6.4 x 6.4 px body, ears reaching higher).
    parts = [
        _make_part(
            "body",
            (0, 4.0, 0.5),
            [_make_box((-2.0, -1.8, -1.8), (4, 4, 4), style="body")],
        ),
        _make_part(
            "chest",
            (0, 0.0, -1.6),
            [_make_box((-1.6, -1.3, -2.2), (3, 3, 3), inflate=-0.05, style="body")],
            parent="body",
            rotation=(-5, 0, 0),
        ),
        _make_part(
            "tail",
            (0, 0.3, 2.2),
            [_make_box((-1.0, -0.8, 0.0), (2, 2, 2), style="tail_white")],
            parent="body",
            rotation=(20, 0, 0),
        ),
        _make_part(
            "head",
            (0, 1.4, -1.2),
            [_make_box((-1.5, -1.2, -2.5), (3, 3, 3), inflate=0.12, style="head")],
            parent="chest",
            rotation=(5, 0, 0),
        ),
        _make_part(
            "nose",
            (0, -0.3, -2.5),
            [_make_box((-1.0, -0.6, -1.0), (2, 1, 1), style="muzzle")],
            parent="head",
        ),
        _make_part(
            "ear_l",
            (-0.9, 1.6, -0.2),
            [_make_box((-0.5, 0.0, -0.5), (1, 5, 2), style="ear")],
            parent="head",
            rotation=(24, 0, 12),
        ),
        _make_part(
            "ear_r",
            (0.9, 1.6, -0.2),
            [_make_box((-0.5, 0.0, -0.5), (1, 5, 2), style="ear")],
            parent="head",
            rotation=(24, 0, -12),
        ),
        _make_part(
            "hind_l",
            (-2.0, -0.4, 0.8),
            [_make_box((-0.8, -2.2, -1.0), (2, 3, 2), style="leg_upper")],
            parent="body",
            rotation=(-12, 0, 0),
        ),
        _make_part(
            "foot_l",
            (0.2, -2.2, 0.2),
            [_make_box((-0.6, -1.2, -2.6), (1, 1, 3), style="leg_lower")],
            parent="hind_l",
            rotation=(12, 0, 0),
        ),
        _make_part(
            "hind_r",
            (2.0, -0.4, 0.8),
            [_make_box((-1.2, -2.2, -1.0), (2, 3, 2), style="leg_upper")],
            parent="body",
            rotation=(-12, 0, 0),
        ),
        _make_part(
            "foot_r",
            (-0.2, -2.2, 0.2),
            [_make_box((-0.4, -1.2, -2.6), (1, 1, 3), style="leg_lower")],
            parent="hind_r",
            rotation=(12, 0, 0),
        ),
        _make_part(
            "front_l",
            (-1.25, -0.9, -1.2),
            [_make_box((-0.5, -1.6, -0.5), (1, 2, 1), inflate=0.04, style="leg_upper")],
            parent="chest",
            rotation=(6, 0, 0),
        ),
        _make_part(
            "paw_l",
            (0.0, -1.6, 0.0),
            [_make_box((-0.5, -1.3, -0.8), (1, 1, 1), style="leg_lower")],
            parent="front_l",
            rotation=(-6, 0, 0),
        ),
        _make_part(
            "front_r",
            (1.25, -0.9, -1.2),
            [_make_box((-0.5, -1.6, -0.5), (1, 2, 1), inflate=0.04, style="leg_upper")],
            parent="chest",
            rotation=(6, 0, 0),
        ),
        _make_part(
            "paw_r",
            (0.0, -1.6, 0.0),
            [_make_box((-0.5, -1.3, -0.8), (1, 1, 1), style="leg_lower")],
            parent="front_r",
            rotation=(-6, 0, 0),
        ),
    ]
    # 15 boxes total. Feet bottom: hind y=3.8-0.4-2.2-1.2=0.0, front y=3.8-0.9-1.6-1.3=0.0.
    clips = {
        "idle": _clip_seconds(
            2.8,
            True,
            {
                "body": {
                    "position": [[0, [0, 0, 0]], [0.5, [0, 0.2, 0]], [1, [0, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.4, [3, 0, 0]],
                        [0.6, [0, 6, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "ear_l": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.35, [-10, 0, 4]],
                        [0.5, [0, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "ear_r": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.42, [-8, 0, -4]],
                        [0.58, [0, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "nose": {
                    "position": [
                        [0, [0, 0, 0]],
                        [0.25, [0, 0.12, 0]],
                        [0.5, [0, 0, 0]],
                        [0.75, [0, 0.12, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
            },
        ),
        "walk": _clip_stride(
            0.9,
            True,
            {
                "body": {
                    "position": [
                        [0, [0, 0, 0]],
                        [0.35, [0, 1.4, 0]],
                        [0.7, [0, 0.1, 0]],
                        [1, [0, 0, 0]],
                    ],
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [12, 0, 0]],
                        [0.6, [-10, 0, 0]],
                        [1, [0, 0, 0]],
                    ],
                },
                "hind_l": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.3, [38, 0, 0]],
                        [0.7, [-18, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "hind_r": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.3, [38, 0, 0]],
                        [0.7, [-18, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "front_l": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.3, [-34, 0, 0]],
                        [0.65, [22, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "front_r": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.3, [-34, 0, 0]],
                        [0.65, [22, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "ear_l": {
                    "rotation": [[0, [0, 0, 0]], [0.35, [18, 0, 0]], [1, [0, 0, 0]]]
                },
                "ear_r": {
                    "rotation": [[0, [0, 0, 0]], [0.35, [18, 0, 0]], [1, [0, 0, 0]]]
                },
            },
        ),
        "run": _clip_stride(
            1.8,
            True,
            {
                "body": {
                    "position": [
                        [0, [0, 0, 0]],
                        [0.4, [0, 3.6, 0]],
                        [0.8, [0, 0.1, 0]],
                        [1, [0, 0, 0]],
                    ],
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.22, [24, 0, 0]],
                        [0.6, [-22, 0, 0]],
                        [1, [0, 0, 0]],
                    ],
                },
                "hind_l": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.3, [62, 0, 0]],
                        [0.75, [-34, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "hind_r": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.3, [62, 0, 0]],
                        [0.75, [-34, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "foot_l": {
                    "rotation": [[0, [0, 0, 0]], [0.3, [26, 0, 0]], [1, [0, 0, 0]]]
                },
                "foot_r": {
                    "rotation": [[0, [0, 0, 0]], [0.3, [26, 0, 0]], [1, [0, 0, 0]]]
                },
                "front_l": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.35, [-58, 0, 0]],
                        [0.75, [34, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "front_r": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.35, [-58, 0, 0]],
                        [0.75, [34, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "ear_l": {
                    "rotation": [[0, [34, 0, 0]], [0.5, [48, 0, 0]], [1, [34, 0, 0]]]
                },
                "ear_r": {
                    "rotation": [[0, [34, 0, 0]], [0.5, [48, 0, 0]], [1, [34, 0, 0]]]
                },
            },
        ),
        "graze": _clip_seconds(
            2.2,
            True,
            {
                "body": {"position": [[0, [0, 0.4, 0]], [1, [0, 0.4, 0]]]},
                "chest": {
                    "rotation": [[0, [-18, 0, 0]], [0.5, [-22, 0, 0]], [1, [-18, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [-26, 0, 0]],
                        [0.25, [-34, 4, 0]],
                        [0.5, [-28, -4, 0]],
                        [0.75, [-36, 2, 0]],
                        [1, [-26, 0, 0]],
                    ]
                },
                "ear_l": {
                    "rotation": [[0, [20, 0, 0]], [0.5, [14, 0, 0]], [1, [20, 0, 0]]]
                },
                "ear_r": {
                    "rotation": [[0, [20, 0, 0]], [0.5, [14, 0, 0]], [1, [20, 0, 0]]]
                },
            },
        ),
        "alert": _clip_seconds(
            1.8,
            True,
            {
                "body": {
                    "position": [[0, [0, 1.4, 0]], [1, [0, 1.4, 0]]],
                    "rotation": [[0, [24, 0, 0]], [1, [24, 0, 0]]],
                },
                "hind_l": {"rotation": [[0, [-24, 0, 0]], [1, [-24, 0, 0]]]},
                "hind_r": {"rotation": [[0, [-24, 0, 0]], [1, [-24, 0, 0]]]},
                "front_l": {"rotation": [[0, [32, 0, 0]], [1, [32, 0, 0]]]},
                "front_r": {"rotation": [[0, [32, 0, 0]], [1, [32, 0, 0]]]},
                "head": {
                    "rotation": [[0, [-14, 0, 0]], [0.5, [-18, 8, 0]], [1, [-14, 0, 0]]]
                },
                "ear_l": {"rotation": [[0, [-28, 0, -6]], [1, [-28, 0, -6]]]},
                "ear_r": {"rotation": [[0, [-28, 0, 6]], [1, [-28, 0, 6]]]},
            },
        ),
        "attack": _clip_seconds(
            0.55,
            False,
            {
                "body": {
                    "position": [
                        [0, [0, 0, 0]],
                        [0.35, [0, 1.8, -1.6]],
                        [1, [0, 0, 0]],
                    ],
                    "rotation": [[0, [0, 0, 0]], [0.35, [16, 0, 0]], [1, [0, 0, 0]]],
                },
                "front_l": {
                    "rotation": [[0, [0, 0, 0]], [0.35, [-46, 0, 0]], [1, [0, 0, 0]]]
                },
                "front_r": {
                    "rotation": [[0, [0, 0, 0]], [0.35, [-46, 0, 0]], [1, [0, 0, 0]]]
                },
                "ear_l": {
                    "rotation": [[0, [0, 0, 0]], [0.35, [30, 0, 0]], [1, [0, 0, 0]]]
                },
                "ear_r": {
                    "rotation": [[0, [0, 0, 0]], [0.35, [30, 0, 0]], [1, [0, 0, 0]]]
                },
            },
        ),
        "dead": _clip_seconds(
            0.55,
            False,
            {
                "body": {
                    "rotation": [[0, [0, 0, 0]], [0.55, [0, 0, 90]], [1, [0, 0, 90]]],
                    "position": [
                        [0, [0, 0, 0]],
                        [0.55, [0, -1.2, 0]],
                        [1, [0, -1.2, 0]],
                    ],
                },
                "ear_l": {"rotation": [[0, [0, 0, 0]], [1, [48, 0, 0]]]},
                "ear_r": {"rotation": [[0, [0, 0, 0]], [1, [38, 0, 0]]]},
                "hind_l": {"rotation": [[0, [0, 0, 0]], [1, [18, 0, 0]]]},
                "hind_r": {"rotation": [[0, [0, 0, 0]], [1, [32, 0, 0]]]},
            },
        ),
        "held": _clip_seconds(
            2.0,
            True,
            {
                # Crouch low with pinned ears and tucked legs to fit inside 9/16 traps.
                "body": {
                    "position": [
                        [0, [0, -0.5, 0]],
                        [0.5, [0, -0.3, 0]],
                        [1, [0, -0.5, 0]],
                    ],
                    "rotation": [[0, [-6, 0, 0]], [0.5, [-4, 0, 2]], [1, [-6, 0, 0]]],
                },
                "head": {
                    "position": [
                        [0, [0, -0.4, 0]],
                        [0.5, [0, -0.3, 0]],
                        [1, [0, -0.4, 0]],
                    ],
                    "rotation": [[0, [-10, 0, 0]], [0.5, [-8, 6, 0]], [1, [-10, 0, 0]]],
                },
                "ear_l": {
                    "rotation": [[0, [74, 0, 10]], [0.5, [78, 0, 10]], [1, [74, 0, 10]]]
                },
                "ear_r": {
                    "rotation": [
                        [0, [74, 0, -10]],
                        [0.5, [78, 0, -10]],
                        [1, [74, 0, -10]],
                    ]
                },
                "hind_l": {
                    "rotation": [[0, [56, 0, 0]], [0.5, [62, 0, 0]], [1, [56, 0, 0]]]
                },
                "hind_r": {
                    "rotation": [[0, [56, 0, 0]], [0.5, [62, 0, 0]], [1, [56, 0, 0]]]
                },
                "front_l": {
                    "rotation": [[0, [-52, 0, 0]], [0.5, [-46, 0, 0]], [1, [-52, 0, 0]]]
                },
                "front_r": {
                    "rotation": [[0, [-52, 0, 0]], [0.5, [-46, 0, 0]], [1, [-52, 0, 0]]]
                },
            },
        ),
    }
    adult_pal = CoatPalette(
        dorsal=(120, 102, 82),
        mid=(146, 126, 102),
        flank=(170, 152, 128),
        belly=(214, 206, 190),
        dark=(76, 62, 48),
        accent=(156, 126, 94),
        muzzle=(186, 168, 146),
        nose=(168, 118, 112),
        inner_ear=(188, 136, 126),
        hoof=(94, 80, 66),
        tail_light=(234, 230, 220),
    )
    young_pal = CoatPalette(
        dorsal=(142, 132, 118),
        mid=(166, 156, 140),
        flank=(188, 178, 162),
        belly=(222, 216, 204),
        dark=(96, 86, 74),
        accent=(170, 152, 132),
        muzzle=(196, 184, 168),
        nose=(184, 138, 132),
        inner_ear=(198, 152, 142),
        hoof=(110, 98, 86),
        tail_light=(238, 234, 226),
    )
    return _compile_species("rabbit", 64, 0.6, parts, clips, adult_pal, young_pal)


def build_chicken() -> tuple[dict[str, Any], Grid, Grid | None]:
    """Slender heritage chicken / junglefowl with hen/rooster combs and tail silhouettes."""
    # Target size: ~0.45 x 0.6 blocks (~7.2 x 9.6 px).
    parts = [
        _make_part(
            "body",
            (0, 5.2, 0.2),
            [_make_box((-2.0, -1.6, -2.5), (4, 4, 5), style="body")],
            rotation=(8, 0, 0),
        ),
        _make_part(
            "breast",
            (0, 0.0, -2.3),
            [_make_box((-1.5, -1.3, -1.2), (3, 3, 2), style="body")],
            parent="body",
            rotation=(-12, 0, 0),
        ),
        _make_part(
            "neck",
            (0, 1.8, -0.5),
            [_make_box((-1.0, 0.0, -1.0), (2, 3, 2), style="hackle")],
            parent="breast",
            rotation=(-4, 0, 0),
        ),
        _make_part(
            "head",
            (0, 3.0, -0.2),
            [_make_box((-1.0, -0.4, -1.8), (2, 2, 2), style="head")],
            parent="neck",
            rotation=(8, 0, 0),
        ),
        _make_part(
            "beak",
            (0, 0.3, -1.8),
            [_make_box((-0.5, -0.4, -1.6), (1, 1, 2), style="beak")],
            parent="head",
        ),
        _make_part(
            "comb_male",
            (0, 1.6, -0.8),
            [
                _make_box((-0.5, 0.0, -0.8), (1, 2, 2), style="comb"),
                _make_box((-0.5, -2.2, -1.1), (1, 1, 1), style="comb"),  # wattle
            ],
            parent="head",
            only="male",
        ),
        _make_part(
            "comb_female",
            (0, 1.6, -0.8),
            [_make_box((-0.5, 0.0, -0.5), (1, 1, 2), style="comb")],
            parent="head",
            only="female",
        ),
        _make_part(
            "wing_l",
            (-2.1, 1.2, -1.8),
            [_make_box((-0.8, -2.6, -0.5), (1, 3, 4), style="wing")],
            parent="body",
            rotation=(6, 0, 6),
        ),
        _make_part(
            "wing_r",
            (2.1, 1.2, -1.8),
            [_make_box((-0.2, -2.6, -0.5), (1, 3, 4), style="wing")],
            parent="body",
            rotation=(6, 0, -6),
        ),
        _make_part(
            "tail_female",
            (0, 1.2, 2.5),
            [_make_box((-1.5, -0.2, 0.0), (3, 3, 2), style="tail")],
            parent="body",
            rotation=(28, 0, 0),
            only="female",
        ),
        _make_part(
            "tail_male",
            (0, 1.4, 2.4),
            [
                _make_box((-1.0, 0.0, -0.2), (2, 4, 2), style="rooster_tail"),
                _make_box((-0.5, 2.8, 1.2), (1, 2, 2), style="rooster_tail"),
            ],
            parent="body",
            rotation=(22, 0, 0),
            only="male",
        ),
        _make_part(
            "leg_l",
            (-1.2, -1.4, 0.4),
            [_make_box((-0.6, -1.6, -0.6), (1, 2, 1), style="leg_upper")],
            parent="body",
            rotation=(-8, 0, 0),
        ),
        _make_part(
            "shin_l",
            (0.0, -1.6, 0.0),
            [
                _make_box((-0.4, -2.2, -0.4), (1, 2, 1), style="chicken_leg"),
                _make_box((-0.9, -2.2, -1.8), (2, 1, 2), style="chicken_leg"),
            ],
            parent="leg_l",
        ),
        _make_part(
            "leg_r",
            (1.2, -1.4, 0.4),
            [_make_box((-0.4, -1.6, -0.6), (1, 2, 1), style="leg_upper")],
            parent="body",
            rotation=(-8, 0, 0),
        ),
        _make_part(
            "shin_r",
            (0.0, -1.6, 0.0),
            [
                _make_box((-0.6, -2.2, -0.4), (1, 2, 1), style="chicken_leg"),
                _make_box((-1.1, -2.2, -1.8), (2, 1, 2), style="chicken_leg"),
            ],
            parent="leg_r",
        ),
    ]
    # 18 boxes total. Feet bottom: y = 5.2 - 1.4 - 1.6 - 2.2 = 0.0.
    clips = {
        "idle": _clip_seconds(
            3.0,
            True,
            {
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.2, [0, 18, 0]],
                        [0.45, [0, 18, 0]],
                        [0.65, [0, -14, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "neck": {
                    "rotation": [[0, [0, 0, 0]], [0.5, [-5, 0, 0]], [1, [0, 0, 0]]]
                },
                "tail_female": {
                    "rotation": [[0, [0, 0, 0]], [0.5, [6, 0, 0]], [1, [0, 0, 0]]]
                },
                "tail_male": {
                    "rotation": [[0, [0, 0, 0]], [0.5, [5, 0, 0]], [1, [0, 0, 0]]]
                },
            },
        ),
        "walk": _clip_stride(
            0.7,
            True,
            {
                "leg_l": {
                    "rotation": [[0, [-26, 0, 0]], [0.5, [28, 0, 0]], [1, [-26, 0, 0]]]
                },
                "leg_r": {
                    "rotation": [[0, [28, 0, 0]], [0.5, [-26, 0, 0]], [1, [28, 0, 0]]]
                },
                "neck": {
                    "rotation": [
                        [0, [-10, 0, 0]],
                        [0.25, [8, 0, 0]],
                        [0.5, [-10, 0, 0]],
                        [0.75, [8, 0, 0]],
                        [1, [-10, 0, 0]],
                    ]
                },
                "body": {
                    "position": [
                        [0, [0, 0, 0]],
                        [0.25, [0, 0.35, 0]],
                        [0.5, [0, 0, 0]],
                        [0.75, [0, 0.35, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
            },
        ),
        "run": _clip_stride(
            1.3,
            True,
            {
                "body": {
                    "rotation": [
                        [0, [-16, 0, 0]],
                        [0.5, [-20, 0, 0]],
                        [1, [-16, 0, 0]],
                    ],
                    "position": [
                        [0, [0, 0.4, 0]],
                        [0.5, [0, 1.0, 0]],
                        [1, [0, 0.4, 0]],
                    ],
                },
                "leg_l": {
                    "rotation": [[0, [-44, 0, 0]], [0.5, [48, 0, 0]], [1, [-44, 0, 0]]]
                },
                "leg_r": {
                    "rotation": [[0, [48, 0, 0]], [0.5, [-44, 0, 0]], [1, [48, 0, 0]]]
                },
                "wing_l": {
                    "rotation": [
                        [0, [0, 0, 62]],
                        [0.25, [0, 0, 22]],
                        [0.5, [0, 0, 62]],
                        [0.75, [0, 0, 22]],
                        [1, [0, 0, 62]],
                    ]
                },
                "wing_r": {
                    "rotation": [
                        [0, [0, 0, -62]],
                        [0.25, [0, 0, -22]],
                        [0.5, [0, 0, -62]],
                        [0.75, [0, 0, -22]],
                        [1, [0, 0, -62]],
                    ]
                },
                "neck": {"rotation": [[0, [-26, 0, 0]], [1, [-26, 0, 0]]]},
            },
        ),
        "graze": _clip_seconds(
            1.6,
            True,
            {
                "body": {
                    "rotation": [[0, [-26, 0, 0]], [0.5, [-30, 0, 0]], [1, [-26, 0, 0]]]
                },
                "neck": {
                    "rotation": [
                        [0, [-48, 0, 0]],
                        [0.22, [-62, 0, 0]],
                        [0.35, [-44, 0, 0]],
                        [0.58, [-64, 0, 0]],
                        [0.75, [-44, 0, 0]],
                        [1, [-48, 0, 0]],
                    ]
                },
                "head": {
                    "rotation": [
                        [0, [-22, 0, 0]],
                        [0.22, [-34, 0, 0]],
                        [0.58, [-36, 0, 0]],
                        [1, [-22, 0, 0]],
                    ]
                },
            },
        ),
        "alert": _clip_seconds(
            2.0,
            True,
            {
                "body": {"rotation": [[0, [14, 0, 0]], [1, [14, 0, 0]]]},
                "neck": {"rotation": [[0, [14, 0, 0]], [1, [14, 0, 0]]]},
                "head": {
                    "rotation": [
                        [0, [12, 0, 14]],
                        [0.5, [12, 0, -14]],
                        [1, [12, 0, 14]],
                    ]
                },
            },
        ),
        "attack": _clip_seconds(
            0.5,
            False,
            {
                "body": {
                    "position": [
                        [0, [0, 0, 0]],
                        [0.35, [0, 2.2, -1.4]],
                        [1, [0, 0, 0]],
                    ],
                    "rotation": [[0, [0, 0, 0]], [0.35, [-22, 0, 0]], [1, [0, 0, 0]]],
                },
                "wing_l": {
                    "rotation": [[0, [0, 0, 0]], [0.35, [0, 0, 74]], [1, [0, 0, 0]]]
                },
                "wing_r": {
                    "rotation": [[0, [0, 0, 0]], [0.35, [0, 0, -74]], [1, [0, 0, 0]]]
                },
                "neck": {
                    "rotation": [[0, [0, 0, 0]], [0.35, [-34, 0, 0]], [1, [0, 0, 0]]]
                },
            },
        ),
        "dead": _clip_seconds(
            0.5,
            False,
            {
                "body": {
                    "rotation": [[0, [0, 0, 0]], [0.55, [0, 0, 90]], [1, [0, 0, 90]]],
                    "position": [
                        [0, [0, 0, 0]],
                        [0.55, [0, -2.0, 0]],
                        [1, [0, -2.0, 0]],
                    ],
                },
                "wing_l": {"rotation": [[0, [0, 0, 0]], [1, [0, 0, 22]]]},
                "neck": {"rotation": [[0, [0, 0, 0]], [1, [-28, 0, 0]]]},
            },
        ),
        "held": _clip_seconds(
            2.2,
            True,
            {
                # Squat low with tucked neck, comb, tail, and legs so adults stay under 8.5/16 inside traps.
                "body": {
                    "position": [
                        [0, [0, -1.6, 0]],
                        [0.5, [0, -1.5, 0]],
                        [1, [0, -1.6, 0]],
                    ],
                    "rotation": [
                        [0, [-14, 0, 0]],
                        [0.5, [-12, 0, 0]],
                        [1, [-14, 0, 0]],
                    ],
                },
                "neck": {
                    "position": [[0, [0, -1.3, 0]], [1, [0, -1.3, 0]]],
                    "rotation": [
                        [0, [-68, 0, 0]],
                        [0.5, [-64, 0, 0]],
                        [1, [-68, 0, 0]],
                    ],
                },
                "head": {
                    "rotation": [
                        [0, [28, 10, 0]],
                        [0.5, [24, -10, 0]],
                        [1, [28, 10, 0]],
                    ]
                },
                "tail_male": {
                    "rotation": [[0, [74, 0, 0]], [0.5, [78, 0, 0]], [1, [74, 0, 0]]]
                },
                "tail_female": {
                    "rotation": [[0, [42, 0, 0]], [0.5, [46, 0, 0]], [1, [42, 0, 0]]]
                },
                "leg_l": {
                    "rotation": [[0, [74, 0, 0]], [0.5, [68, 0, 0]], [1, [74, 0, 0]]]
                },
                "leg_r": {
                    "rotation": [[0, [74, 0, 0]], [0.5, [80, 0, 0]], [1, [74, 0, 0]]]
                },
                "wing_l": {
                    "rotation": [[0, [0, 0, 6]], [0.5, [0, 0, 2]], [1, [0, 0, 6]]]
                },
                "wing_r": {
                    "rotation": [[0, [0, 0, -6]], [0.5, [0, 0, -2]], [1, [0, 0, -6]]]
                },
            },
        ),
    }
    adult_pal = CoatPalette(
        dorsal=(102, 68, 42),
        mid=(140, 98, 60),
        flank=(172, 134, 88),
        belly=(198, 168, 126),
        dark=(62, 42, 28),
        accent=(158, 114, 70),
        muzzle=(166, 120, 74),
        nose=(188, 150, 74),
        comb=(158, 44, 36),
        beak=(192, 152, 72),
        rooster_hackle=(164, 92, 42),
        rooster_tail=(38, 62, 56),
        hoof=(154, 120, 56),
    )
    young_pal = CoatPalette(
        dorsal=(168, 134, 74),
        mid=(204, 174, 102),
        flank=(218, 192, 122),
        belly=(232, 214, 156),
        dark=(120, 88, 46),
        accent=(188, 152, 82),
        muzzle=(218, 188, 112),
        nose=(196, 154, 80),
        comb=(186, 112, 92),
        beak=(206, 168, 92),
        rooster_hackle=(204, 174, 102),
        rooster_tail=(154, 118, 66),
        hoof=(176, 140, 74),
    )
    return _compile_species("chicken", 64, 0.62, parts, clips, adult_pal, young_pal)


def build_pig() -> tuple[dict[str, Any], Grid, Grid | None]:
    """Heritage wild-leaning pig: arched shoulder, rooting snout, tusks (male), striped piglet."""
    # Target size: ~0.8 x 0.8 blocks (~12.8 x 12.8 px).
    parts = [
        _make_part(
            "body",
            (0, 7.6, 0.5),
            [_make_box((-3.5, -2.8, -4.5), (7, 6, 10), style="body")],
        ),
        _make_part(
            "shoulder",
            (0, 1.0, -4.2),
            [_make_box((-3.2, -3.4, -2.8), (6, 6, 4), style="body")],
            parent="body",
        ),
        _make_part(
            "tail",
            (0, 1.4, 5.4),
            [_make_box((-0.5, -0.6, 0.0), (1, 1, 3), style="tail")],
            parent="body",
            rotation=(36, 0, 0),
        ),
        _make_part(
            "head",
            (0, 0.0, -2.6),
            [_make_box((-2.5, -2.2, -4.0), (5, 5, 4), style="head")],
            parent="shoulder",
            rotation=(-12, 0, 0),
        ),
        _make_part(
            "snout",
            (0, -1.0, -4.0),
            [_make_box((-1.5, -1.0, -2.4), (3, 2, 3), style="snout_pig")],
            parent="head",
        ),
        _make_part(
            "tusks",
            (0, -1.0, -3.4),
            [
                _make_box((-1.8, -0.2, -1.4), (1, 2, 1), style="tusk"),
                _make_box((0.8, -0.2, -1.4), (1, 2, 1), style="tusk"),
            ],
            parent="head",
            rotation=(-38, 0, 0),
            only="male",
        ),
        _make_part(
            "ear_l",
            (-2.2, 2.2, -1.4),
            [_make_box((-1.0, 0.0, -1.0), (1, 3, 2), style="ear")],
            parent="head",
            rotation=(-24, 0, 26),
        ),
        _make_part(
            "ear_r",
            (2.2, 2.2, -1.4),
            [_make_box((0.0, 0.0, -1.0), (1, 3, 2), style="ear")],
            parent="head",
            rotation=(-24, 0, -26),
        ),
        _make_part(
            "leg_fl",
            (-2.35, -1.8, -1.0),
            [_make_box((-1.0, -2.8, -1.0), (2, 3, 2), inflate=0.06, style="leg_upper")],
            parent="shoulder",
        ),
        _make_part(
            "shin_fl",
            (0.0, -2.8, 0.0),
            [
                _make_box(
                    (-0.8, -4.0, -0.8), (2, 4, 2), inflate=-0.05, style="leg_lower"
                )
            ],
            parent="leg_fl",
        ),
        _make_part(
            "leg_fr",
            (2.35, -1.8, -1.0),
            [_make_box((-1.0, -2.8, -1.0), (2, 3, 2), inflate=0.06, style="leg_upper")],
            parent="shoulder",
        ),
        _make_part(
            "shin_fr",
            (0.0, -2.8, 0.0),
            [
                _make_box(
                    (-1.2, -4.0, -0.8), (2, 4, 2), inflate=-0.05, style="leg_lower"
                )
            ],
            parent="leg_fr",
        ),
        _make_part(
            "leg_bl",
            (-2.65, -0.8, 3.8),
            [_make_box((-1.0, -2.8, -1.0), (2, 3, 2), inflate=0.06, style="leg_upper")],
            parent="body",
        ),
        _make_part(
            "shin_bl",
            (0.0, -2.8, 0.0),
            [
                _make_box(
                    (-0.8, -4.0, -0.8), (2, 4, 2), inflate=-0.05, style="leg_lower"
                )
            ],
            parent="leg_bl",
        ),
        _make_part(
            "leg_br",
            (2.65, -0.8, 3.8),
            [_make_box((-1.0, -2.8, -1.0), (2, 3, 2), inflate=0.06, style="leg_upper")],
            parent="body",
        ),
        _make_part(
            "shin_br",
            (0.0, -2.8, 0.0),
            [
                _make_box(
                    (-1.2, -4.0, -0.8), (2, 4, 2), inflate=-0.05, style="leg_lower"
                )
            ],
            parent="leg_br",
        ),
    ]
    # 17 boxes total. Feet bottom: front y=7.6+1.0-1.8-2.8-4.0=0.0, back y=7.6-0.8-2.8-4.0=0.0.
    clips = {
        "idle": _clip_seconds(
            3.2,
            True,
            {
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.45, [-6, 0, 0]],
                        [0.75, [4, 8, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "tail": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [0, 22, 0]],
                        [0.5, [0, -22, 0]],
                        [0.75, [0, 12, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "ear_l": {
                    "rotation": [[0, [0, 0, 0]], [0.5, [-8, 0, 0]], [1, [0, 0, 0]]]
                },
            },
        ),
        "walk": _clip_stride(
            1.2,
            True,
            {
                "leg_fl": {
                    "rotation": [[0, [-24, 0, 0]], [0.5, [24, 0, 0]], [1, [-24, 0, 0]]]
                },
                "leg_br": {
                    "rotation": [[0, [-24, 0, 0]], [0.5, [24, 0, 0]], [1, [-24, 0, 0]]]
                },
                "leg_fr": {
                    "rotation": [[0, [24, 0, 0]], [0.5, [-24, 0, 0]], [1, [24, 0, 0]]]
                },
                "leg_bl": {
                    "rotation": [[0, [24, 0, 0]], [0.5, [-24, 0, 0]], [1, [24, 0, 0]]]
                },
                "body": {
                    "position": [
                        [0, [0, 0, 0]],
                        [0.25, [0, 0.35, 0]],
                        [0.5, [0, 0, 0]],
                        [0.75, [0, 0.35, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "head": {
                    "rotation": [[0, [-4, 0, 0]], [0.5, [4, 0, 0]], [1, [-4, 0, 0]]]
                },
            },
        ),
        "run": _clip_stride(
            2.2,
            True,
            {
                "body": {
                    "rotation": [[0, [8, 0, 0]], [0.5, [-10, 0, 0]], [1, [8, 0, 0]]],
                    "position": [
                        [0, [0, 0.4, 0]],
                        [0.45, [0, 2.0, 0]],
                        [1, [0, 0.4, 0]],
                    ],
                },
                "leg_fl": {
                    "rotation": [[0, [-42, 0, 0]], [0.5, [38, 0, 0]], [1, [-42, 0, 0]]]
                },
                "leg_fr": {
                    "rotation": [[0, [-36, 0, 0]], [0.5, [42, 0, 0]], [1, [-36, 0, 0]]]
                },
                "leg_bl": {
                    "rotation": [[0, [42, 0, 0]], [0.5, [-38, 0, 0]], [1, [42, 0, 0]]]
                },
                "leg_br": {
                    "rotation": [[0, [36, 0, 0]], [0.5, [-42, 0, 0]], [1, [36, 0, 0]]]
                },
                "tail": {
                    "rotation": [[0, [28, 0, 0]], [0.5, [12, 0, 0]], [1, [28, 0, 0]]]
                },
            },
        ),
        "graze": _clip_seconds(
            2.2,
            True,
            {
                "head": {
                    "rotation": [
                        [0, [-36, 0, 0]],
                        [0.3, [-44, 12, 0]],
                        [0.65, [-42, -12, 0]],
                        [1, [-36, 0, 0]],
                    ]
                },
                "body": {
                    "position": [[0, [0, 0.7, 0]], [1, [0, 0.7, 0]]],
                    "rotation": [[0, [-6, 0, 0]], [0.5, [-8, 0, 0]], [1, [-6, 0, 0]]],
                },
            },
        ),
        "alert": _clip_seconds(
            2.0,
            True,
            {
                "head": {
                    "rotation": [[0, [26, 0, 0]], [0.5, [30, 8, 0]], [1, [26, 0, 0]]]
                },
                "ear_l": {"rotation": [[0, [-24, 0, -12]], [1, [-24, 0, -12]]]},
                "ear_r": {"rotation": [[0, [-24, 0, 12]], [1, [-24, 0, 12]]]},
                "tail": {"rotation": [[0, [-42, 0, 0]], [1, [-42, 0, 0]]]},
            },
        ),
        "attack": _clip_seconds(
            0.6,
            False,
            {
                "body": {
                    "position": [
                        [0, [0, 0, 0]],
                        [0.35, [0, 0.5, -2.5]],
                        [1, [0, 0, 0]],
                    ],
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.35, [-10, 0, 0]],
                        [0.65, [10, 0, 0]],
                        [1, [0, 0, 0]],
                    ],
                },
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.35, [-28, 0, 0]],
                        [0.6, [24, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
            },
        ),
        "dead": _clip_seconds(
            0.6,
            False,
            {
                "body": {
                    "rotation": [[0, [0, 0, 0]], [0.6, [0, 0, 90]], [1, [0, 0, 90]]],
                    "position": [
                        [0, [0, 0, 0]],
                        [0.6, [0, -3.2, 0]],
                        [1, [0, -3.2, 0]],
                    ],
                },
                "leg_fl": {"rotation": [[0, [0, 0, 0]], [1, [-18, 0, 0]]]},
                "leg_bl": {"rotation": [[0, [0, 0, 0]], [1, [24, 0, 0]]]},
            },
        ),
        "held": _clip_seconds(
            1.5,
            True,
            {
                "leg_fl": {
                    "rotation": [[0, [24, 0, 0]], [0.5, [14, 0, 0]], [1, [24, 0, 0]]]
                },
                "leg_fr": {
                    "rotation": [[0, [14, 0, 0]], [0.5, [24, 0, 0]], [1, [14, 0, 0]]]
                },
            },
        ),
    }
    adult_pal = CoatPalette(
        dorsal=(112, 86, 68),
        mid=(146, 114, 92),
        flank=(172, 138, 114),
        belly=(196, 162, 140),
        dark=(74, 56, 44),
        accent=(138, 108, 86),
        muzzle=(186, 138, 126),
        nose=(138, 92, 86),
        inner_ear=(180, 128, 118),
        hoof=(46, 38, 34),
        tail_light=(138, 106, 84),
    )
    young_pal = CoatPalette(
        dorsal=(138, 104, 72),
        mid=(176, 142, 102),
        flank=(196, 166, 128),
        belly=(216, 194, 162),
        dark=(72, 50, 34),
        accent=(154, 120, 84),
        muzzle=(194, 150, 134),
        nose=(150, 104, 94),
        stripes=(76, 54, 36),
        hoof=(54, 44, 38),
    )
    return _compile_species("pig", 64, 0.6, parts, clips, adult_pal, young_pal)


def build_deer() -> tuple[dict[str, Any], Grid, Grid | None]:
    """Slender woodland deer: long graceful legs, angled neck, cupped ears, stag antlers, spotted fawn."""
    # Target size: ~0.8 x 1.4 blocks (~12.8 x 22.4 px to crown; antlers rise above on stags).
    parts = [
        _make_part(
            "body",
            (0, 13.0, -0.5),
            [_make_box((-3.0, -2.6, -6.0), (6, 6, 8), style="body")],
        ),
        _make_part(
            "rump",
            (0, 0.2, 2.0),
            [_make_box((-2.8, -2.4, 0.0), (6, 6, 6), style="rump")],
            parent="body",
        ),
        _make_part(
            "tail",
            (0, 1.8, 5.8),
            [_make_box((-1.0, -2.6, -0.2), (2, 3, 2), style="tail_white")],
            parent="rump",
            rotation=(22, 0, 0),
        ),
        _make_part(
            "neck",
            (0, 1.6, -5.2),
            [_make_box((-1.5, -0.8, -2.0), (3, 9, 4), style="neck")],
            parent="body",
            rotation=(-24, 0, 0),
        ),
        _make_part(
            "head",
            (0, 8.2, -0.4),
            [_make_box((-2.0, -1.6, -4.4), (4, 4, 5), style="head")],
            parent="neck",
            rotation=(24, 0, 0),
        ),
        _make_part(
            "muzzle",
            (0, -0.6, -4.2),
            [_make_box((-1.0, -0.8, -3.2), (2, 2, 3), style="muzzle")],
            parent="head",
        ),
        _make_part(
            "ear_l",
            (-1.8, 2.0, 0.0),
            [_make_box((-0.6, 0.0, -1.0), (1, 4, 2), style="ear")],
            parent="head",
            rotation=(-18, 0, 32),
        ),
        _make_part(
            "ear_r",
            (1.8, 2.0, 0.0),
            [_make_box((-0.4, 0.0, -1.0), (1, 4, 2), style="ear")],
            parent="head",
            rotation=(-18, 0, -32),
        ),
        _make_part(
            "antlers",
            (0, 2.2, -0.2),
            [
                # Sweeping main beams branching outward and upward.
                _make_box((-2.5, 0.0, -0.5), (1, 6, 1), style="antler"),
                _make_box((1.5, 0.0, -0.5), (1, 6, 1), style="antler"),
                # Forward brow tines.
                _make_box((-2.6, 2.0, -2.5), (1, 1, 2), style="antler"),
                _make_box((1.6, 2.0, -2.5), (1, 1, 2), style="antler"),
                # Slender upper crown tines.
                _make_box((-3.8, 5.0, -0.2), (1, 5, 1), style="antler"),
                _make_box((2.8, 5.0, -0.2), (1, 5, 1), style="antler"),
            ],
            parent="head",
            rotation=(14, 0, 0),
            only="male",
        ),
        _make_part(
            "leg_fl",
            (-2.0, -1.8, -4.6),
            [_make_box((-1.0, -5.2, -1.0), (2, 6, 2), style="leg_upper")],
            parent="body",
        ),
        _make_part(
            "shin_fl",
            (0.0, -5.2, 0.0),
            [_make_box((-0.8, -6.0, -0.8), (1, 6, 1), style="leg_lower")],
            parent="leg_fl",
        ),
        _make_part(
            "leg_fr",
            (2.0, -1.8, -4.6),
            [_make_box((-1.0, -5.2, -1.0), (2, 6, 2), style="leg_upper")],
            parent="body",
        ),
        _make_part(
            "shin_fr",
            (0.0, -5.2, 0.0),
            [_make_box((-0.2, -6.0, -0.8), (1, 6, 1), style="leg_lower")],
            parent="leg_fr",
        ),
        _make_part(
            "leg_bl",
            (-2.1, -1.6, 4.4),
            [_make_box((-1.0, -5.6, -1.2), (2, 6, 2), style="leg_upper")],
            parent="rump",
            rotation=(8, 0, 0),
        ),
        _make_part(
            "shin_bl",
            (0.0, -5.6, 0.2),
            [_make_box((-0.8, -6.0, -0.8), (1, 6, 1), style="leg_lower")],
            parent="leg_bl",
            rotation=(-8, 0, 0),
        ),
        _make_part(
            "leg_br",
            (2.1, -1.6, 4.4),
            [_make_box((-1.0, -5.6, -1.2), (2, 6, 2), style="leg_upper")],
            parent="rump",
            rotation=(8, 0, 0),
        ),
        _make_part(
            "shin_br",
            (0.0, -5.6, 0.2),
            [_make_box((-0.2, -6.0, -0.8), (1, 6, 1), style="leg_lower")],
            parent="leg_br",
            rotation=(-8, 0, 0),
        ),
    ]
    # 22 boxes total (strictly <= 24).
    # Feet bottom: front y = 13.0 - 1.8 - 5.2 - 6.0 = 0.0, back y = 13.0 + 0.2 - 1.6 - 5.6 - 6.0 = 0.0.
    clips = {
        "idle": _clip_seconds(
            3.6,
            True,
            {
                "neck": {
                    "rotation": [[0, [0, 0, 0]], [0.5, [-5, 0, 0]], [1, [0, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.35, [4, 10, 0]],
                        [0.7, [2, -8, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "ear_l": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.4, [-10, 0, -6]],
                        [0.55, [0, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "ear_r": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.65, [-10, 0, 6]],
                        [0.8, [0, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "tail": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.2, [0, 0, 14]],
                        [0.35, [0, 0, -14]],
                        [0.5, [0, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
            },
        ),
        "walk": _clip_stride(
            1.8,
            True,
            {
                "leg_fl": {
                    "rotation": [[0, [-22, 0, 0]], [0.5, [24, 0, 0]], [1, [-22, 0, 0]]]
                },
                "leg_br": {
                    "rotation": [[0, [-22, 0, 0]], [0.5, [24, 0, 0]], [1, [-22, 0, 0]]]
                },
                "leg_fr": {
                    "rotation": [[0, [24, 0, 0]], [0.5, [-22, 0, 0]], [1, [24, 0, 0]]]
                },
                "leg_bl": {
                    "rotation": [[0, [24, 0, 0]], [0.5, [-22, 0, 0]], [1, [24, 0, 0]]]
                },
                "shin_fl": {
                    "rotation": [
                        [0, [6, 0, 0]],
                        [0.25, [26, 0, 0]],
                        [0.5, [4, 0, 0]],
                        [1, [6, 0, 0]],
                    ]
                },
                "shin_fr": {
                    "rotation": [
                        [0, [4, 0, 0]],
                        [0.5, [6, 0, 0]],
                        [0.75, [26, 0, 0]],
                        [1, [4, 0, 0]],
                    ]
                },
                "neck": {
                    "rotation": [[0, [-4, 0, 0]], [0.5, [4, 0, 0]], [1, [-4, 0, 0]]]
                },
                "body": {
                    "position": [
                        [0, [0, 0, 0]],
                        [0.25, [0, 0.5, 0]],
                        [0.5, [0, 0, 0]],
                        [0.75, [0, 0.5, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
            },
        ),
        "run": _clip_stride(
            3.4,
            True,
            {
                "body": {
                    "position": [
                        [0, [0, 0.2, 0]],
                        [0.42, [0, 2.6, 0]],
                        [0.85, [0, 0.0, 0]],
                        [1, [0, 0.2, 0]],
                    ],
                    "rotation": [[0, [10, 0, 0]], [0.45, [-10, 0, 0]], [1, [10, 0, 0]]],
                },
                "neck": {
                    "rotation": [[0, [-24, 0, 0]], [0.5, [-34, 0, 0]], [1, [-24, 0, 0]]]
                },
                "head": {
                    "rotation": [[0, [16, 0, 0]], [0.5, [24, 0, 0]], [1, [16, 0, 0]]]
                },
                "tail": {
                    "rotation": [
                        [0, [-98, 0, 0]],
                        [0.5, [-112, 0, 0]],
                        [1, [-98, 0, 0]],
                    ]
                },
                "leg_fl": {
                    "rotation": [[0, [-52, 0, 0]], [0.5, [42, 0, 0]], [1, [-52, 0, 0]]]
                },
                "leg_fr": {
                    "rotation": [[0, [-46, 0, 0]], [0.5, [48, 0, 0]], [1, [-46, 0, 0]]]
                },
                "shin_fl": {
                    "rotation": [[0, [24, 0, 0]], [0.5, [52, 0, 0]], [1, [24, 0, 0]]]
                },
                "shin_fr": {
                    "rotation": [[0, [28, 0, 0]], [0.5, [48, 0, 0]], [1, [28, 0, 0]]]
                },
                "leg_bl": {
                    "rotation": [[0, [52, 0, 0]], [0.5, [-44, 0, 0]], [1, [52, 0, 0]]]
                },
                "leg_br": {
                    "rotation": [[0, [48, 0, 0]], [0.5, [-48, 0, 0]], [1, [48, 0, 0]]]
                },
            },
        ),
        "graze": _clip_seconds(
            2.8,
            True,
            {
                "body": {
                    "position": [[0, [0, 0.7, 0]], [1, [0, 0.7, 0]]],
                    "rotation": [[0, [-8, 0, 0]], [1, [-8, 0, 0]]],
                },
                "neck": {
                    "rotation": [[0, [-86, 0, 0]], [0.5, [-92, 0, 0]], [1, [-86, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [14, 0, 0]],
                        [0.35, [4, 6, 0]],
                        [0.7, [6, -6, 0]],
                        [1, [14, 0, 0]],
                    ]
                },
                "tail": {
                    "rotation": [[0, [0, 0, 0]], [0.5, [0, 0, 12]], [1, [0, 0, 0]]]
                },
            },
        ),
        "alert": _clip_seconds(
            2.4,
            True,
            {
                "neck": {"rotation": [[0, [22, 0, 0]], [1, [22, 0, 0]]]},
                "head": {
                    "rotation": [[0, [-10, 0, 0]], [0.5, [-10, 4, 0]], [1, [-10, 0, 0]]]
                },
                "ear_l": {"rotation": [[0, [-18, 0, -14]], [1, [-18, 0, -14]]]},
                "ear_r": {"rotation": [[0, [-18, 0, 14]], [1, [-18, 0, 14]]]},
                "tail": {"rotation": [[0, [-68, 0, 0]], [1, [-68, 0, 0]]]},
            },
        ),
        "attack": _clip_seconds(
            0.6,
            False,
            {
                "body": {
                    "position": [[0, [0, 0, 0]], [0.35, [0, 0.8, -3.0]], [1, [0, 0, 0]]]
                },
                "neck": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.35, [-58, 0, 0]],
                        [0.65, [-18, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.35, [-16, 0, 0]],
                        [0.65, [22, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
            },
        ),
        "dead": _clip_seconds(
            0.65,
            False,
            {
                "body": {
                    "rotation": [[0, [0, 0, 0]], [0.6, [0, 0, 90]], [1, [0, 0, 90]]],
                    "position": [
                        [0, [0, 0, 0]],
                        [0.6, [0, -8.6, 0]],
                        [1, [0, -8.6, 0]],
                    ],
                },
                "neck": {"rotation": [[0, [0, 0, 0]], [1, [-28, 0, 0]]]},
                "leg_fl": {"rotation": [[0, [0, 0, 0]], [1, [-16, 0, 0]]]},
                "leg_bl": {"rotation": [[0, [0, 0, 0]], [1, [14, 0, 0]]]},
            },
        ),
        "held": _clip_seconds(
            2.0,
            True,
            {
                "leg_fl": {"rotation": [[0, [24, 0, 0]], [1, [24, 0, 0]]]},
                "leg_fr": {"rotation": [[0, [24, 0, 0]], [1, [24, 0, 0]]]},
                "leg_bl": {"rotation": [[0, [-20, 0, 0]], [1, [-20, 0, 0]]]},
                "leg_br": {"rotation": [[0, [-20, 0, 0]], [1, [-20, 0, 0]]]},
            },
        ),
    }
    adult_pal = CoatPalette(
        dorsal=(126, 86, 52),
        mid=(158, 114, 72),
        flank=(178, 138, 94),
        belly=(218, 206, 182),
        dark=(82, 56, 36),
        accent=(146, 108, 72),
        muzzle=(186, 158, 128),
        nose=(46, 38, 34),
        inner_ear=(194, 156, 136),
        hoof=(42, 36, 32),
        tail_light=(234, 228, 214),
    )
    young_pal = CoatPalette(
        dorsal=(148, 106, 62),
        mid=(176, 132, 82),
        flank=(194, 154, 106),
        belly=(224, 214, 192),
        dark=(104, 72, 42),
        accent=(166, 124, 80),
        muzzle=(198, 174, 146),
        nose=(56, 46, 40),
        inner_ear=(204, 166, 146),
        hoof=(54, 46, 40),
        tail_light=(236, 232, 220),
        spots=(236, 226, 202),
    )
    return _compile_species("deer", 128, 0.6, parts, clips, adult_pal, young_pal)


def build_wolf() -> tuple[dict[str, Any], Grid, Grid | None]:
    """Lean timber wolf: thick ruff, tucked waist, low stalking walk, articulated jaw, bushy tail."""
    # Target size: ~0.7 x 0.85 blocks (~11.2 x 13.6 px).
    parts = [
        _make_part(
            "body",
            (0, 8.6, 0.0),
            [_make_box((-2.5, -2.2, -5.0), (5, 5, 6), style="body")],
        ),
        _make_part(
            "waist",
            (0, 0.4, 1.0),
            [_make_box((-2.0, -2.0, 0.0), (4, 4, 6), style="waist")],
            parent="body",
        ),
        _make_part(
            "ruff",
            (0, 0.8, -4.4),
            [_make_box((-3.0, -2.6, -2.4), (6, 6, 4), style="ruff")],
            parent="body",
        ),
        _make_part(
            "tail",
            (0, 1.2, 5.8),
            [_make_box((-1.0, -1.0, 0.0), (2, 2, 5), style="tail")],
            parent="waist",
            rotation=(26, 0, 0),
        ),
        _make_part(
            "tail_tip",
            (0, 0.0, 4.8),
            [_make_box((-1.0, -1.0, 0.0), (2, 2, 4), style="tail_tip")],
            parent="tail",
            rotation=(-12, 0, 0),
        ),
        _make_part(
            "head",
            (0, 0.6, -2.4),
            [_make_box((-2.5, -1.8, -4.0), (5, 4, 4), style="head")],
            parent="ruff",
        ),
        _make_part(
            "muzzle",
            (0, -0.4, -3.8),
            [_make_box((-1.0, -0.6, -3.4), (2, 2, 4), style="muzzle")],
            parent="head",
        ),
        _make_part(
            "jaw",
            (0, -1.0, -3.6),
            [_make_box((-1.0, -0.6, -3.0), (2, 1, 3), style="jaw")],
            parent="head",
        ),
        _make_part(
            "ear_l",
            (-1.8, 2.2, -1.0),
            [_make_box((-0.6, 0.0, -0.5), (1, 3, 2), style="ear")],
            parent="head",
            rotation=(-6, 0, 10),
        ),
        _make_part(
            "ear_r",
            (1.8, 2.2, -1.0),
            [_make_box((-0.4, 0.0, -0.5), (1, 3, 2), style="ear")],
            parent="head",
            rotation=(-6, 0, -10),
        ),
        _make_part(
            "leg_fl",
            (-2.0, -2.0, -1.0),
            [_make_box((-0.8, -3.2, -1.0), (2, 4, 2), style="leg_upper")],
            parent="ruff",
        ),
        _make_part(
            "shin_fl",
            (0.0, -3.2, 0.0),
            [_make_box((-0.7, -4.2, -0.8), (1, 4, 2), style="leg_lower")],
            parent="leg_fl",
        ),
        _make_part(
            "leg_fr",
            (2.0, -2.0, -1.0),
            [_make_box((-1.2, -3.2, -1.0), (2, 4, 2), style="leg_upper")],
            parent="ruff",
        ),
        _make_part(
            "shin_fr",
            (0.0, -3.2, 0.0),
            [_make_box((-0.3, -4.2, -0.8), (1, 4, 2), style="leg_lower")],
            parent="leg_fr",
        ),
        _make_part(
            "leg_bl",
            (-1.8, -1.4, 4.8),
            [_make_box((-0.8, -3.4, -1.0), (2, 4, 2), style="leg_upper")],
            parent="waist",
            rotation=(8, 0, 0),
        ),
        _make_part(
            "shin_bl",
            (0.0, -3.4, 0.2),
            [_make_box((-0.7, -4.2, -0.8), (1, 4, 2), style="leg_lower")],
            parent="leg_bl",
            rotation=(-8, 0, 0),
        ),
        _make_part(
            "leg_br",
            (1.8, -1.4, 4.8),
            [_make_box((-1.2, -3.4, -1.0), (2, 4, 2), style="leg_upper")],
            parent="waist",
            rotation=(8, 0, 0),
        ),
        _make_part(
            "shin_br",
            (0.0, -3.4, 0.2),
            [_make_box((-0.3, -4.2, -0.8), (1, 4, 2), style="leg_lower")],
            parent="leg_br",
            rotation=(-8, 0, 0),
        ),
    ]
    # 18 boxes total.
    # Feet bottom: front y = 8.6+0.8-2.0-3.2-4.2 = 0.0, back y = 8.6+0.4-1.4-3.4-4.2 = 0.0.
    clips = {
        "idle": _clip_seconds(
            3.2,
            True,
            {
                "body": {
                    "position": [[0, [0, 0, 0]], [0.5, [0, 0.25, 0]], [1, [0, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.4, [4, 10, 0]],
                        [0.75, [2, -8, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "tail": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.3, [0, 12, 0]],
                        [0.7, [0, -12, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "tail_tip": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.3, [0, 14, 0]],
                        [0.7, [0, -14, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
            },
        ),
        # Stalking prowl: head dipped low below shoulder line, crouched chest, straight low tail.
        "walk": _clip_stride(
            1.5,
            True,
            {
                "body": {
                    "position": [
                        [0, [0, -0.1, 0]],
                        [0.25, [0, 0.25, 0]],
                        [0.5, [0, -0.1, 0]],
                        [0.75, [0, 0.25, 0]],
                        [1, [0, -0.1, 0]],
                    ]
                },
                "ruff": {"rotation": [[0, [-24, 0, 0]], [1, [-24, 0, 0]]]},
                "head": {
                    "rotation": [[0, [14, 0, 0]], [0.5, [18, 0, 0]], [1, [14, 0, 0]]]
                },
                "tail": {
                    "rotation": [[0, [-14, 0, 0]], [0.5, [-10, 8, 0]], [1, [-14, 0, 0]]]
                },
                "leg_fl": {
                    "rotation": [[0, [-12, 0, 0]], [0.5, [38, 0, 0]], [1, [-12, 0, 0]]]
                },
                "leg_br": {
                    "rotation": [[0, [-24, 0, 0]], [0.5, [28, 0, 0]], [1, [-24, 0, 0]]]
                },
                "leg_fr": {
                    "rotation": [[0, [38, 0, 0]], [0.5, [-12, 0, 0]], [1, [38, 0, 0]]]
                },
                "leg_bl": {
                    "rotation": [[0, [28, 0, 0]], [0.5, [-24, 0, 0]], [1, [28, 0, 0]]]
                },
            },
        ),
        "run": _clip_stride(
            2.8,
            True,
            {
                "body": {
                    "position": [
                        [0, [0, 0.2, 0]],
                        [0.42, [0, 2.8, 0]],
                        [0.85, [0, 0.0, 0]],
                        [1, [0, 0.2, 0]],
                    ],
                    "rotation": [[0, [10, 0, 0]], [0.45, [-12, 0, 0]], [1, [10, 0, 0]]],
                },
                "ruff": {"rotation": [[0, [-12, 0, 0]], [1, [-12, 0, 0]]]},
                "head": {"rotation": [[0, [10, 0, 0]], [1, [10, 0, 0]]]},
                "tail": {
                    "rotation": [[0, [-26, 0, 0]], [0.5, [-18, 0, 0]], [1, [-26, 0, 0]]]
                },
                "leg_fl": {
                    "rotation": [[0, [-48, 0, 0]], [0.5, [44, 0, 0]], [1, [-48, 0, 0]]]
                },
                "leg_fr": {
                    "rotation": [[0, [-42, 0, 0]], [0.5, [48, 0, 0]], [1, [-42, 0, 0]]]
                },
                "leg_bl": {
                    "rotation": [[0, [48, 0, 0]], [0.5, [-42, 0, 0]], [1, [48, 0, 0]]]
                },
                "leg_br": {
                    "rotation": [[0, [44, 0, 0]], [0.5, [-48, 0, 0]], [1, [44, 0, 0]]]
                },
            },
        ),
        "graze": _clip_seconds(
            2.4,
            True,
            {
                "ruff": {
                    "rotation": [[0, [-28, 0, 0]], [0.5, [-34, 0, 0]], [1, [-28, 0, 0]]]
                },
                "head": {
                    "rotation": [[0, [-18, 0, 0]], [0.5, [-12, 8, 0]], [1, [-18, 0, 0]]]
                },
                "jaw": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.3, [-18, 0, 0]],
                        [0.6, [0, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "leg_fl": {"rotation": [[0, [26, 0, 0]], [1, [26, 0, 0]]]},
                "leg_fr": {"rotation": [[0, [26, 0, 0]], [1, [26, 0, 0]]]},
            },
        ),
        "alert": _clip_seconds(
            2.2,
            True,
            {
                "ruff": {"rotation": [[0, [16, 0, 0]], [1, [16, 0, 0]]]},
                "head": {"rotation": [[0, [-10, 0, 0]], [1, [-10, 0, 0]]]},
                "ear_l": {"rotation": [[0, [-14, 0, -4]], [1, [-14, 0, -4]]]},
                "ear_r": {"rotation": [[0, [-14, 0, 4]], [1, [-14, 0, 4]]]},
                "tail": {"rotation": [[0, [-42, 0, 0]], [1, [-42, 0, 0]]]},
                "leg_fl": {"rotation": [[0, [-14, 0, 0]], [1, [-14, 0, 0]]]},
                "leg_fr": {"rotation": [[0, [-14, 0, 0]], [1, [-14, 0, 0]]]},
            },
        ),
        "attack": _clip_seconds(
            0.6,
            False,
            {
                "body": {
                    "position": [
                        [0, [0, 0, 0]],
                        [0.32, [0, 2.4, -3.2]],
                        [0.65, [0, 0.2, -1.0]],
                        [1, [0, 0, 0]],
                    ],
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.3, [16, 0, 0]],
                        [0.6, [-14, 0, 0]],
                        [1, [0, 0, 0]],
                    ],
                },
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.3, [10, 0, 0]],
                        [0.55, [-14, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "jaw": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.28, [-36, 0, 0]],
                        [0.55, [-4, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "leg_fl": {
                    "rotation": [[0, [0, 0, 0]], [0.32, [-58, 0, 0]], [1, [0, 0, 0]]]
                },
                "leg_fr": {
                    "rotation": [[0, [0, 0, 0]], [0.32, [-58, 0, 0]], [1, [0, 0, 0]]]
                },
            },
        ),
        "dead": _clip_seconds(
            0.6,
            False,
            {
                "body": {
                    "rotation": [[0, [0, 0, 0]], [0.6, [0, 0, 90]], [1, [0, 0, 90]]],
                    "position": [
                        [0, [0, 0, 0]],
                        [0.6, [0, -5.6, 0]],
                        [1, [0, -5.6, 0]],
                    ],
                },
                "jaw": {"rotation": [[0, [0, 0, 0]], [1, [-18, 0, 0]]]},
                "tail": {"rotation": [[0, [0, 0, 0]], [1, [-16, 0, 0]]]},
            },
        ),
        "held": _clip_seconds(
            1.8,
            True,
            {
                "leg_fl": {"rotation": [[0, [20, 0, 0]], [1, [20, 0, 0]]]},
                "leg_fr": {"rotation": [[0, [20, 0, 0]], [1, [20, 0, 0]]]},
            },
        ),
    }
    adult_pal = CoatPalette(
        dorsal=(78, 76, 74),
        mid=(126, 122, 116),
        flank=(168, 160, 146),
        belly=(208, 200, 184),
        dark=(48, 46, 44),
        accent=(134, 126, 112),
        muzzle=(178, 170, 156),
        nose=(28, 26, 26),
        # High-value pale amber eyes remain readable against dark night timber coats.
        eye=(252, 218, 86),
        eye_glint=(255, 254, 240),
        inner_ear=(160, 144, 130),
        hoof=(36, 34, 34),
        tail_light=(184, 176, 160),
    )
    young_pal = CoatPalette(
        dorsal=(74, 68, 64),
        mid=(104, 96, 90),
        flank=(134, 124, 114),
        belly=(168, 158, 144),
        dark=(44, 40, 38),
        accent=(114, 104, 94),
        muzzle=(142, 132, 120),
        nose=(30, 26, 26),
        eye=(228, 192, 92),
        eye_glint=(252, 248, 228),
        inner_ear=(142, 124, 112),
        hoof=(38, 34, 32),
        tail_light=(150, 140, 126),
    )
    # 0.72 keeps the unscaled pup head better proportioned to its body.
    return _compile_species("wolf", 64, 0.72, parts, clips, adult_pal, young_pal)


# ---------------------------------------------------------------------------
# 4. Block textures (rock salt variants, traps, pitfall cover)
# ---------------------------------------------------------------------------


class HuntingBlockPainter:
    """Paint 32x32 textures for rock salt outcrops, traps, bait, and pitfall covers."""

    @staticmethod
    def rock_salt(rng: random.Random) -> Grid:
        """Paint translucent-feeling pale grey-white halite with delicate peach-pink crystal facets."""
        local = random.Random("rock_salt:0")
        field_big = periodic_field(local, ((8, 0.9), (4, 0.5), (2, 0.25)))
        rows = blank_canvas()
        # Voronoi-like crystal centers give crisp halite cubic cleavage faces.
        centers = [
            (local.randrange(SIZE), local.randrange(SIZE), local.random())
            for _ in range(14)
        ]
        for y in range(SIZE):
            for x in range(SIZE):
                best = 999.0
                second = 999.0
                best_hue = 0.5
                for cx, cy, ch in centers:
                    dx = min(abs(x - cx), SIZE - abs(x - cx))
                    dy = min(abs(y - cy), SIZE - abs(y - cy))
                    # Chebyshev-weighted distance produces angular cubic halite facets.
                    dist = max(dx, dy) * 0.72 + math.hypot(dx, dy) * 0.28
                    if dist < best:
                        second = best
                        best = dist
                        best_hue = ch
                    elif dist < second:
                        second = dist
                seam = second - best
                if best_hue < 0.34:
                    # Pale translucent rose-peach halite vein/facet.
                    col = (232, 206, 198)
                elif best_hue < 0.68:
                    # Cool smoky quartz-white grey salt matrix.
                    col = (212, 210, 212)
                else:
                    # Soft milky apricot-ivory crystal sheen.
                    col = (236, 224, 216)
                v = field_big[y][x]
                col = (
                    max(0, min(255, col[0] + round(v * 14))),
                    max(0, min(255, col[1] + round(v * 12))),
                    max(0, min(255, col[2] + round(v * 10))),
                )
                if seam < 0.85:
                    # Subtle rose-umber crystalline cleavage seam for translucent halite depth.
                    col = blend_rgb(col, (176, 158, 152), 0.38)
                elif seam < 1.8 and (x + y) % 2 == 0:
                    # Tiny specular glint along freshly cleaved crystal edges.
                    col = blend_rgb(col, (250, 246, 242), 0.5)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    @staticmethod
    def trap_reed_slats(rng: random.Random) -> Grid:
        """Paint open-weave reed strips with transparent gaps so trapped animals show inside."""
        rows = blank_canvas()
        for y in range(SIZE):
            # Horizontal woven reed bands separated by real open transparent slats.
            is_h_reed = y % 8 in (1, 2, 3)
            for x in range(SIZE):
                is_v_rib = x % 10 in (2, 3)
                if not is_h_reed and not is_v_rib:
                    continue
                if is_h_reed and is_v_rib:
                    # Over-under weave shadow.
                    over = ((x // 10) + (y // 8)) % 2 == 0
                    col = (194, 162, 98) if over else (142, 112, 62)
                elif is_h_reed:
                    shade = 10 if (y % 8 == 2) else -12
                    col = shift((178, 148, 86), shade)
                else:
                    shade = 8 if (x % 10 == 2) else -10
                    col = shift((156, 126, 72), shade)
                paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
        return rows

    @staticmethod
    def trap_reed_solid(rng: random.Random) -> Grid:
        """Paint dense woven reed rim and basket lid matching existing basket_side.png tones."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                band = (y // 4 + x // 8) % 2
                col = (182, 152, 92) if band == 0 else (154, 124, 68)
                if y % 4 in (0, 3):
                    col = blend_rgb(col, (106, 82, 42), 0.35)
                if x % 8 == 0:
                    col = blend_rgb(col, (102, 78, 40), 0.25)
                paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
        return rows

    @staticmethod
    def trap_wood_frame(rng: random.Random) -> Grid:
        """Paint sturdy weathered hazel/oak binding wood for cage-trap posts and props."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                grain = 7 if (x + (y // 5)) % 4 == 0 else -5
                col = shift((118, 86, 54), grain + rng.randint(-5, 5))
                if y in (6, 7, 24, 25) and (x + y) % 2 == 0:
                    # Subtle flax twine lashing marks near post ends.
                    col = shift((178, 152, 102), rng.randint(-6, 6))
                paint_pixel(rows, x, y, col)
        return rows

    @staticmethod
    def trap_bait(rng: random.Random) -> Grid:
        """Paint scattered pale oat grains and warm root-veg morsels for baited traps."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Subtle organic chaff base without diagonal stripe artifacts.
                col = shift((162, 134, 82), rng.randint(-12, 12))
                paint_pixel(rows, x, y, col)
        for _ in range(70):
            x = rng.randrange(SIZE - 1)
            y = rng.randrange(SIZE - 1)
            seed_col = rng.choice(
                ((222, 194, 114), (206, 168, 92), (196, 112, 52), (138, 102, 58))
            )
            paint_pixel(rows, x, y, shift(seed_col, rng.randint(-8, 8)))
            if rng.random() < 0.65:
                paint_pixel(rows, x + 1, y, shift(seed_col, rng.randint(-10, 6)))
        return rows

    @staticmethod
    def pitfall_cover(rng: random.Random) -> Grid:
        """Paint thin messy crossed twigs and dry grass concealing a pitfall trap."""
        rows = blank_canvas()
        # Sparse dry soil-toned base tufts leaving tiny telling gaps between straws.
        for _ in range(140):
            x = rng.randrange(SIZE)
            y = rng.randrange(SIZE)
            col = shift((156, 132, 78), rng.randint(-14, 14))
            paint_pixel(rows, x, y, col)
            if rng.random() < 0.7 and x + 1 < SIZE:
                paint_pixel(rows, x + 1, y, shift(col, rng.randint(-8, 8)))
        # Thin crossed dry grass blades forming a fragile mat with telling gaps.
        for _ in range(44):
            x = rng.randrange(SIZE)
            y = rng.randrange(SIZE)
            dx = rng.choice((-1, 0, 1))
            dy = rng.choice((-1, 0, 1))
            if dx == 0 and dy == 0:
                dx = 1
            col = rng.choice(
                ((174, 148, 86), (146, 124, 68), (186, 162, 98), (118, 102, 58))
            )
            length = rng.randint(6, 13)
            for i in range(length):
                px = (x + dx * i) % SIZE
                py = (y + dy * i) % SIZE
                paint_pixel(rows, px, py, shift(col, rng.randint(-7, 7)))
        # Slightly thicker barked twigs crisscrossed diagonally across the grass.
        for _ in range(7):
            x = rng.randrange(SIZE)
            y = rng.randrange(SIZE)
            dx = rng.choice((-1, 1))
            dy = rng.choice((-1, 0, 1))
            twig = rng.choice(((104, 76, 48), (124, 92, 58), (84, 60, 38)))
            for i in range(rng.randint(10, 22)):
                px = (x + dx * i) % SIZE
                py = (y + dy * i) % SIZE
                paint_pixel(rows, px, py, shift(twig, rng.randint(-5, 5)))
                if i % 3 == 0:
                    paint_pixel(rows, px, (py + 1) % SIZE, shift(twig, -16))
        return rows


# ---------------------------------------------------------------------------
# 5. Item 3D textures (32x32) and 16x16->32x32 inventory icon sprites
# ---------------------------------------------------------------------------


class HuntingItemPainter:
    """Paint 32x32 item3d textures for hunting drops, ammo, bows, and roasted meat."""

    @staticmethod
    def raw_hide(rng: random.Random) -> Grid:
        """Paint weathered raw animal pelt with coarse fur grain and pale flesh rim."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                if edge <= 2:
                    col = (192, 152, 126)
                else:
                    streak = ((x * 23 + (y // 2) * 13) % 9) - 4
                    col = shift((138, 98, 66), streak * 3 + rng.randint(-5, 5))
                paint_pixel(rows, x, y, col)
        return rows

    @staticmethod
    def fat(rng: random.Random) -> Grid:
        """Paint creamy pale tallow-fat slab with subtle buttery mottling."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                v = field[y][x]
                col = blend_rgb((222, 206, 166), (246, 238, 214), 0.5 + 0.4 * v)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    @staticmethod
    def bone(rng: random.Random) -> Grid:
        """Paint sun-bleached ivory bone with faint lengthwise marrow grain."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                grain = 4 if (x % 5 == 0) else -2
                col = (224, 214, 192)
                if x < 3 or x > 28:
                    col = blend_rgb(col, (176, 164, 140), 0.4)
                paint_pixel(rows, x, y, shift(col, grain + rng.randint(-4, 4)))
        return rows

    @staticmethod
    def feather(rng: random.Random) -> Grid:
        """Paint speckled brown-cream wild bird plume with central pale rachis."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                if abs(x - 16) <= 1:
                    col = (228, 218, 198)
                else:
                    barb = 8 if ((x + y * 2) % 4 == 0) else -6
                    base = (158, 128, 92) if y < 20 else (208, 194, 168)
                    col = shift(base, barb)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        return rows

    @staticmethod
    def antler(rng: random.Random) -> Grid:
        """Paint rugged weathered stag antler with longitudinal bone grooves."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                ridge = 10 if (x % 3 == 0) else -8
                base = blend_rgb((138, 114, 86), (206, 192, 164), y / (SIZE - 1))
                paint_pixel(rows, x, y, shift(base, ridge + rng.randint(-5, 5)))
        return rows

    @staticmethod
    def bone_meal(rng: random.Random) -> Grid:
        """Paint chalky warm-ivory ground bone meal distinct from cool blue-white salt."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                speck = rng.choice(
                    ((234, 226, 206), (218, 208, 186), (202, 190, 166), (242, 236, 220))
                )
                paint_pixel(rows, x, y, shift(speck, rng.randint(-4, 4)))
        return rows

    @staticmethod
    def roasted_meat(rng: random.Random) -> Grid:
        """Paint fire-seared amber-mahogany roast meat with caramelized char flecks."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.5)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                v = field[y][x]
                if v > 0.45:
                    col = (192, 132, 82)
                elif v < -0.28:
                    col = (72, 34, 24)
                else:
                    col = (132, 64, 40)
                if rng.random() < 0.08:
                    col = (46, 24, 18)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def bow_wood(rng: random.Random) -> Grid:
        """Paint flexible oiled dark yew/walnut bow stave wood."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                grain = 7 if (x + y // 6) % 3 == 0 else -5
                col = shift((116, 76, 42), grain + rng.randint(-4, 4))
                paint_pixel(rows, x, y, col)
        return rows

    @staticmethod
    def bow_string(rng: random.Random) -> Grid:
        """Paint muted pale flax bowstring cord that reads thinner than bright white against foliage."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                twist = 6 if (x + y) % 3 == 0 else -5
                paint_pixel(
                    rows,
                    x,
                    y,
                    shift((154, 146, 132), twist + rng.randint(-3, 3)),
                )
        return rows

    @staticmethod
    def hide_coat_tex(rng: random.Random) -> Grid:
        """Paint rough-stitched cured animal hide coat with fur trim and hemp lacing."""
        canvas = [[(0, 0, 0, 0)] * SKIN_SIZE for _ in range(SKIN_SIZE)]
        hide_hi: RGB = (162, 118, 78)
        hide_mid: RGB = (130, 92, 58)
        hide_low: RGB = (98, 68, 42)
        hide_seam: RGB = (68, 46, 28)
        fur_hi: RGB = (204, 188, 162)
        fur_low: RGB = (146, 128, 102)
        lace: RGB = (190, 168, 124)

        def paint_hide(
            x: int, y: int, w: int, h: int, *, fur_edge: bool = False
        ) -> RGB:
            """Color one texel of the coat, with tufts of fur along the open edges."""
            if fur_edge:
                tuft = (x * 7 + y * 5) % 3
                return shift(fur_hi if tuft != 0 else fur_low, rng.randint(-8, 8))
            patch = ((x // 2) * 17 + (y // 2) * 13) % 7
            col = hide_hi if patch < 2 else (hide_mid if patch < 5 else hide_low)
            if x in (0, w - 1) or y == h - 1:
                col = blend_rgb(col, hide_seam, 0.35)
            return shift(col, rng.randint(-6, 6))

        # Inner torso with V-neck fur collar and waist lacing.
        for face in ("up", "down", "east", "north", "west", "south"):
            x0, y0, w, h = _face_rect("body", face, outer=False)
            for ly in range(h):
                for lx in range(w):
                    fur = face in ("east", "north", "west", "south") and (
                        ly <= 1 or ly >= h - 2
                    )
                    col = paint_hide(lx, ly, w, h, fur_edge=fur)
                    if face == "north" and ly <= 4:
                        cx = abs(lx - (w - 1) / 2.0)
                        if cx < (3.0 - ly * 0.6):
                            col = shift(
                                SKIN_BASE if ly < 2 else SKIN_SHADE, rng.randint(-2, 2)
                            )
                    if (
                        face == "north"
                        and 5 <= ly <= 14
                        and lx in (7, 8)
                        and ly % 2 == 0
                    ):
                        col = shift(lace, rng.randint(-4, 4))
                    if face in ("east", "north", "west", "south") and ly in (16, 17):
                        col = shift(hide_seam if ly == 17 else lace, rng.randint(-4, 4))
                    _set_px(canvas, x0 + lx, y0 + ly, col)

        # Outer torso mantle with ragged hide fringe and shaggy fur shoulder collar.
        for face in ("up", "east", "north", "west", "south"):
            x0, y0, w, h = _face_rect("body", face, outer=True)
            for ly in range(h):
                for lx in range(w):
                    if face == "up":
                        if 4 <= lx <= 11 and 2 <= ly <= 5:
                            continue
                        col = paint_hide(lx, ly, w, h, fur_edge=True)
                    else:
                        gap = (lx * 5 + (2 if face == "south" else 0)) % 4
                        if ly >= 21 and gap == 1:
                            continue
                        if ly >= 23 and gap in (0, 2):
                            continue
                        fur = ly <= 2 or ly >= 19
                        col = paint_hide(lx, ly, w, h, fur_edge=fur)
                        if (
                            face == "north"
                            and ly <= 4
                            and abs(lx - (w - 1) / 2.0) < (2.8 - ly * 0.6)
                        ):
                            continue
                        if ly in (16, 17):
                            col = shift(
                                hide_seam if ly == 17 else lace, rng.randint(-4, 4)
                            )
                        # Stitched side seams holding pelt panels together.
                        if face in ("east", "west") and lx in (3, 4) and ly % 3 == 0:
                            col = shift(lace, rng.randint(-5, 5))
                    _set_px(canvas, x0 + lx, y0 + ly, col)

        # Sleeves: leather forearm wraps with pale fur cuffs and exposed traveler hands.
        for arm in ("arm_r", "arm_l"):
            for face in ("up", "east", "north", "west", "south"):
                x0, y0, w, h = _face_rect(arm, face, outer=False)
                end_y = h if face == "up" else 16
                for ly in range(end_y):
                    for lx in range(w):
                        fur = face != "up" and (ly <= 1 or ly >= 14)
                        col = paint_hide(lx, ly, w, h, fur_edge=fur)
                        if face != "up" and ly in (8, 9):
                            col = shift(
                                hide_seam if ly == 9 else lace, rng.randint(-4, 4)
                            )
                        _set_px(canvas, x0 + lx, y0 + ly, col)
            for face in ("east", "north", "west", "south"):
                x0, y0, w, h = _face_rect(arm, face, outer=False)
                for ly in range(16, h):
                    for lx in range(w):
                        _set_px(
                            canvas,
                            x0 + lx,
                            y0 + ly,
                            shift(SKIN_BASE, -6 if ly == 16 else 0),
                        )
            dx, dy, dw, dh = _face_rect(arm, "down", outer=False)
            for ly in range(dh):
                for lx in range(dw):
                    _set_px(canvas, dx + lx, dy + ly, SKIN_BASE)
            for face in ("east", "north", "west", "south"):
                x0, y0, w, h = _face_rect(arm, face, outer=True)
                for ly in range(h):
                    if ly > 15:
                        continue
                    for lx in range(w):
                        if ly <= 1 or ly >= 13:
                            _set_px(
                                canvas,
                                x0 + lx,
                                y0 + ly,
                                paint_hide(lx, ly, w, h, fur_edge=True),
                            )
        return canvas


HUNTING_ICON_PALETTE: dict[str, RGB] = {
    "d": (86, 58, 34),  # dark hide / wood
    "m": (132, 92, 56),  # mid hide / wood
    "l": (170, 128, 84),  # lit hide / wood
    "f": (208, 192, 162),  # pale fur trim / bone highlight
    "b": (228, 220, 198),  # ivory bone / feather shaft
    "g": (176, 164, 140),  # shaded bone / flint
    "t": (244, 236, 206),  # tallow fat bright
    "y": (214, 194, 148),  # tallow fat shade
    "s": (222, 210, 178),  # bowstring / cord
    "k": (96, 100, 106),  # arrow flint tip
    "w": (246, 248, 248),  # flint glint / crisp highlight
    "r": (136, 58, 38),  # roasted meat mid
    "c": (76, 34, 24),  # roasted meat char
    "h": (192, 124, 72),  # roasted meat highlight
    "a": (152, 128, 96),  # antler mid
    "A": (212, 198, 170),  # antler tip
    "p": (162, 132, 96),  # feather mid
    "P": (110, 84, 56),  # feather bar
}

HUNTING_ICON_SPRITES: dict[str, Sprite] = {
    "raw_hide": (
        1,
        2,
        [
            "  fl      lf  ",
            " flmmlmmmlmmf ",
            " lmmmddddmmml ",
            "  lmmddmmmml  ",
            "  fmmmmmmmmf  ",
            "  lmmddddmml  ",
            "  lmmmmmmmml  ",
            " flmmddmmmmlf ",
            "  fllmmmmlff  ",
            "  fl      lf  ",
        ],
    ),
    "fat": (
        2,
        2,
        [
            "    ttt     ",
            "  tttttty   ",
            " tttwtttyy  ",
            " tttttyyyyy ",
            " ttttyyyyyt ",
            "  tyyyyyyy  ",
            "  yyyyyyy   ",
            "    yyy     ",
        ],
    ),
    "bone": (
        1,
        1,
        [
            "          bb ",
            "         bbbg",
            "         bbgg",
            "        bbg  ",
            "       bbg   ",
            "      bbg    ",
            "     bbg     ",
            "    bbg      ",
            "   bbg       ",
            " ggbb        ",
            " gbbb        ",
            "  bb         ",
        ],
    ),
    "feather": (
        2,
        1,
        [
            "         pbb",
            "        ppb ",
            "       pPb  ",
            "      ppbb  ",
            "     pPPb   ",
            "    ppPb    ",
            "   pPbb     ",
            "   ppb      ",
            "  ppb       ",
            "  b         ",
            " b          ",
            "b           ",
        ],
    ),
    "antler": (
        1,
        1,
        [
            "A         A  ",
            " A   A   A   ",
            " a   a  Aa   ",
            " aa  a  a    ",
            "  aa aa a    ",
            "   aaaaa     ",
            "    aaa      ",
            "     aa      ",
            "     aa      ",
            "      d      ",
            "     ddd     ",
        ],
    ),
    "bone_meal": (
        2,
        4,
        [
            "     bb     ",
            "   bbbbbb   ",
            "  bbbggbbb  ",
            " bbbgbbgbbb ",
            "bbbbbgbbbbbb",
            "bggbbbbbbggb",
            " gggggggggg ",
        ],
    ),
    "roasted_meat": (
        2,
        3,
        [
            "   hhhrrr   ",
            "  hhrrrrrc  ",
            " hhrrrccrrc ",
            " hrrrrrcrrc ",
            " crrrrrrrcc ",
            "  ccrrcccc  ",
            "   cccccc   ",
        ],
    ),
    "arrow": (
        1,
        1,
        [
            "           wk",
            "          wkk",
            "         llkk",
            "        lm   ",
            "       lm    ",
            "      lm     ",
            "     lm      ",
            "    lm       ",
            "   pm        ",
            "  ppP        ",
            " pP          ",
            "p            ",
        ],
    ),
    "simple_bow": (
        2,
        1,
        [
            "     lm     ",
            "   ll  d    ",
            "  lm    s   ",
            " lm     s   ",
            " ld     s   ",
            " ld     s   ",
            " ld     s   ",
            " ld     s   ",
            " lm     s   ",
            "  lm    s   ",
            "   ll  d    ",
            "     lm     ",
        ],
    ),
    "simple_bow_half": (
        2,
        1,
        [
            "     lm     ",
            "   ll s     ",
            "  lm   s    ",
            " lm     s   ",
            " ld      s  ",
            " ld      s  ",
            " ld      s  ",
            " ld      s  ",
            " lm     s   ",
            "  lm   s    ",
            "   ll s     ",
            "     lm     ",
        ],
    ),
    "simple_bow_full": (
        1,
        1,
        [
            "      lm    ",
            "    ll s    ",
            "  lm    s   ",
            " lm      s  ",
            " ld       s ",
            " ld        s",
            " ld        s",
            " ld       s ",
            " lm      s  ",
            "  lm    s   ",
            "    ll s    ",
            "      lm    ",
        ],
    ),
    "hide_coat": (
        1,
        1,
        [
            "   ff  ff   ",
            " llffmmffll ",
            "lllmmmmmmlll",
            "dl mmsmmm ld",
            "dl mmsmmm ld",
            "ff mmmmmM ff".replace("M", "m"),
            "   mmmmmm   ",
            "   ffllff   ",
            "   f f f    ",
        ],
    ),
}


# ---------------------------------------------------------------------------
# 6. Public entry point for tools/generate.py
# ---------------------------------------------------------------------------


def _paint_warmth_sick() -> Grid:
    """Paint a 16x16 sick/poisoned flask icon matching warmth_cold.png and warmth_wet.png."""
    pattern = [
        "......oooo......",
        ".....oWggWo.....",
        "......oggo......",
        ".....oGggGo.....",
        "....oGgWWgGo....",
        "...oGWggdggGo...",
        "..oGgGggddggGo..",
        "..oGGgddgggdGo..",
        "..oGGdGGgWWgGo..",
        "..oGGggGGggGGo..",
        "...oGGddGGGGo...",
        "...oGGGddGGGo...",
        "....oGGGGGGGo...",
        ".....ooooooo....",
        "................",
        "................",
    ]
    # Note: keep every row exactly 16 characters matching UI_ICON_SIZE.
    palette: dict[str, RGB] = {
        "o": (14, 22, 28),
        "g": (176, 210, 112),
        "G": (122, 156, 68),
        "d": (78, 106, 44),
        "W": (222, 238, 184),
    }
    rows = [[(0, 0, 0, 0)] * 16 for _ in range(16)]
    for y, line in enumerate(pattern):
        for x, key in enumerate(line[:16]):
            if key in palette:
                rows[y][x] = (*palette[key], OPAQUE)
    return rows


def build(out: Output) -> None:
    """Emit all M6a animal models/textures, hunting blocks, item icons, item3d, and hide coat."""
    # Animals
    builders: tuple[Callable[[], tuple[dict[str, Any], Grid, Grid | None]], ...] = (
        build_rabbit,
        build_chicken,
        build_pig,
        build_deer,
        build_wolf,
    )
    for builder in builders:
        model, adult_tex, young_tex = builder()
        species = model["texture"].split("/", 1)[1]
        out.add(
            f"{PACK}/models/animal/{species}.json",
            (json.dumps(model, indent=2) + "\n").encode(),
        )
        out.add(f"{TEXTURES}/animal/{species}.png", encode(adult_tex))
        if young_tex is not None:
            out.add(f"{TEXTURES}/animal/{species}_young.png", encode(young_tex))

    # Block textures
    out.paint(
        f"{TEXTURES}/block",
        "hunting_block",
        {
            "rock_salt": HuntingBlockPainter.rock_salt,
            "trap_reed_slats": HuntingBlockPainter.trap_reed_slats,
            "trap_reed_solid": HuntingBlockPainter.trap_reed_solid,
            "trap_wood_frame": HuntingBlockPainter.trap_wood_frame,
            "trap_bait": HuntingBlockPainter.trap_bait,
            "pitfall_cover": HuntingBlockPainter.pitfall_cover,
        },
    )

    # Item 3D textures
    out.paint(
        f"{TEXTURES}/item3d",
        "hunting_item3d",
        {
            "raw_hide": HuntingItemPainter.raw_hide,
            "fat": HuntingItemPainter.fat,
            "bone": HuntingItemPainter.bone,
            "feather": HuntingItemPainter.feather,
            "antler": HuntingItemPainter.antler,
            "bone_meal": HuntingItemPainter.bone_meal,
            "roasted_meat": HuntingItemPainter.roasted_meat,
            "bow_wood": HuntingItemPainter.bow_wood,
            "bow_string": HuntingItemPainter.bow_string,
        },
    )

    # Flat inventory icons (16x16 scaled 2x with dark warm outline)
    out.icons(HUNTING_ICON_SPRITES, HUNTING_ICON_PALETTE)

    # Hide coat wearable entity skin (128x128 matching reed_coat.png layout)
    out.add(
        f"{TEXTURES}/entity/hide_coat.png",
        encode(
            HuntingItemPainter.hide_coat_tex(random.Random("hunting_entity:hide_coat"))
        ),
    )

    # HUD poison/illness status icon (16x16 matching warmth_cold.png / warmth_wet.png)
    out.add("ui/warmth_sick.png", encode(_paint_warmth_sick()))
