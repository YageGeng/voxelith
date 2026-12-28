"""Paint the coats of animals: fur, plumage and skin, face by face on the unwrapped boxes."""

from __future__ import annotations

import random
from dataclasses import dataclass

from canvas import (
    RGB,
    Grid,
    Rect,
    blank_canvas,
    blend_rgb,
    box_faces,
    paint_pixel,
    shift,
)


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
        self.canvas: Grid = blank_canvas(size, size)

    def _px(self, x: int, y: int, rgb: RGB) -> None:
        """Write one opaque pixel inside the texture bounds."""
        paint_pixel(self.canvas, x, y, rgb)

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
        rects = box_faces(u, v, w, h, d)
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
            if face == "up":
                # Subtle darker spine ridge centered along x.
                cx = abs(lx - (fw - 1) / 2.0) / max(1.0, fw / 2.0)
                base = blend_rgb(self.pal.dorsal, self.pal.mid, min(1.0, cx * 0.9))
                return self._fur_tone(
                    base, lx, ly, fw, fh, vertical=True, variation=10, dappled=True
                )
            if face == "down":
                return self._fur_tone(
                    self.pal.belly, lx, ly, fw, fh, vertical=True, variation=7
                )
            if face in {"north", "south"}:
                base = blend_rgb(self.pal.dorsal, self.pal.belly, t * 0.85)
                if style == "rump" and face == "south" and t > 0.28 and 0 < lx < fw - 1:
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
            if face == "north":
                base = blend_rgb(self.pal.flank, self.pal.belly, 0.4 + 0.4 * t)
            elif face == "up":
                base = self.pal.dark
            return self._fur_tone(
                base, lx, ly, fw, fh, vertical=True, variation=12, dappled=True
            )

        if style == "neck":
            base = (
                self.pal.dorsal
                if face == "south"
                else (self.pal.belly if face == "north" else self.pal.mid)
            )
            if face in {"east", "west"}:
                base = blend_rgb(self.pal.mid, self.pal.belly, 1.0 - t * 0.4)
                if face == "east" and lx < fw // 2:
                    base = blend_rgb(base, self.pal.dorsal, 0.35)
                if face == "west" and lx >= fw // 2:
                    base = blend_rgb(base, self.pal.dorsal, 0.35)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=9)

        if style == "hackle":
            base = blend_rgb(self.pal.rooster_hackle, self.pal.dorsal, t * 0.45)
            return self._fur_tone(
                base, lx, ly, fw, fh, vertical=True, variation=12, dappled=True
            )

        if style == "head":
            base = self.pal.dorsal if face == "up" else self.pal.mid
            if face == "down":
                base = self.pal.belly
            if face == "north":
                base = blend_rgb(self.pal.mid, self.pal.muzzle, max(0.0, t - 0.35))
            # Subtle warm cheek / dark brow shading on sides.
            if face in {"east", "west"} and t > 0.55:
                base = blend_rgb(base, self.pal.belly, 0.45)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=8)

        if style == "muzzle":
            base = self.pal.muzzle
            if face == "up":
                base = blend_rgb(self.pal.mid, self.pal.dark, 0.35)
            if face == "down":
                base = blend_rgb(self.pal.muzzle, self.pal.belly, 0.5)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=False, variation=6)

        if style == "jaw":
            base = blend_rgb(self.pal.muzzle, self.pal.dark, 0.25)
            if face == "up":
                base = (128, 62, 58)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=False, variation=5)

        if style == "ear":
            if face == "north":
                return shift(self.pal.inner_ear, self.rng.randint(-6, 6))
            base = blend_rgb(self.pal.mid, self.pal.dark, 0.2 + 0.3 * (1.0 - t))
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=8)

        if style == "leg_upper":
            base = blend_rgb(self.pal.mid, self.pal.dark, 0.15 + 0.2 * t)
            if face == "down":
                base = self.pal.dark
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=8)

        if style == "leg_lower":
            # Darken toward the ankle and paint crisp hooves/paws at the bottom row.
            if ly == fh - 1 or face == "down":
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
            if face in {"east", "west"} and (lx + ly * 2) % 4 == 0:
                base = blend_rgb(base, self.pal.flank, 0.45)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=False, variation=10)

        if style == "tail":
            if face == "down":
                return shift(self.pal.tail_light, self.rng.randint(-5, 5))
            base = blend_rgb(self.pal.mid, self.pal.dark, t * 0.55)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=9)

        if style == "tail_tip":
            base = blend_rgb(self.pal.dark, (28, 26, 28), 0.55 * t)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=8)

        if style == "tail_white":
            base = (
                self.pal.tail_light
                if face in {"down", "south"}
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
                self.pal.beak, (10 if face == "up" else -6) + self.rng.randint(-4, 4)
            )

        if style == "snout_pig":
            return shift(
                self.pal.muzzle,
                (6 if face == "north" else -4) + self.rng.randint(-5, 5),
            )

        return self._fur_tone(self.pal.mid, lx, ly, fw, fh, vertical=True, variation=8)

    def _apply_details(
        self, rects: dict[str, Rect], w: int, h: int, d: int, style: str
    ) -> None:
        """Paint eyes with crisp specular glints, nostrils, mouth lines, and fawn spots."""
        if style == "head":
            # Compact natural eyes placed near the front (-z) edge of each cheek.
            ex_pos = rects["east"][0] + max(0, d - 2)
            ex_neg = rects["west"][0] + min(d - 1, 1)
            ey = rects["east"][1] + max(0, min(h - 2, max(1, h // 3)))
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
            fx, fy, fw, fh = rects["north"]
            for lx in range(fw):
                self._px(fx + lx, fy, self.pal.nose)
            if fw >= 2 and fh >= 2:
                self._px(fx, fy + 1, shift(self.pal.nose, 18))
                self._px(fx + fw - 1, fy + 1, shift(self.pal.nose, 18))
            # Subtle mouth cleft line along lower edge.
            if fh >= 2:
                self._px(fx + fw // 2, fy + fh - 1, shift(self.pal.dark, -18))

        elif style == "snout_pig":
            fx, fy, fw, fh = rects["north"]
            if fw >= 3 and fh >= 2:
                self._px(fx + 0, fy + 1, (48, 30, 30))
                self._px(fx + fw - 1, fy + 1, (48, 30, 30))
            elif fw >= 2 and fh >= 1:
                self._px(fx, fy, (48, 30, 30))
                self._px(fx + fw - 1, fy, (48, 30, 30))

        elif style == "ear" and w >= 1 and h >= 3:
            fx, fy, fw, fh = rects["north"]
            for ly in range(1, fh - 1):
                for lx in range(fw):
                    self._px(
                        fx + lx,
                        fy + ly,
                        shift(self.pal.inner_ear, 12 if ly == 1 else -4),
                    )

        elif style in {"body", "rump"} and self.pal.spots is not None:
            # Soft pale dappled spots on fawn backs and upper flanks.
            for face in ("up", "east", "west"):
                rx, ry, fw, fh = rects[face]
                max_y = fh if face == "up" else max(2, int(fh * 0.62))
                for _ in range(max(4, (fw * max_y) // 14)):
                    sx = self.rng.randrange(1, max(2, fw - 1))
                    sy = self.rng.randrange(0, max(1, max_y - 1))
                    spot = shift(self.pal.spots, self.rng.randint(-6, 6))
                    self._px(rx + sx, ry + sy, spot)
                    if self.rng.random() < 0.45 and sx + 1 < fw - 1:
                        self._px(rx + sx + 1, ry + sy, shift(spot, -10))
