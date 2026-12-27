"""Generate Era II slice 6 art: brown bear, beekeeping, fishing, straw dummy, and trait stars.

Every generated asset is deterministically seeded by its logical name so repeated runs of
`tools/generate.py` produce byte-identical outputs. Reuses shared helpers from `common`,
`hunting`, `husbandry`, and `texgen`.
"""

from __future__ import annotations

import math
import random
from typing import Any

from common import RGB, TEXTURES, Grid, Output, Sprite
from hunting import (
    CoatPainter,
    CoatPalette,
    _clip_seconds,
    _clip_stride,
    _compile_species,
    _make_box,
    _make_part,
)
from husbandry import ANIMAL_SHEET_SIZE, CORD_DARK, CORD_LIGHT, CORD_MID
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
# 1. Shared palettes (Vintage Story inspired: muted, natural, handmade)
# ---------------------------------------------------------------------------

# Straw rope tones for skep hives and bundled straw training dummy.
SKEP_STRAW_DARK: RGB = (122, 92, 42)
SKEP_STRAW_MID: RGB = (176, 140, 68)
SKEP_STRAW_LIGHT: RGB = (212, 178, 98)
SKEP_THREAD: RGB = (76, 54, 30)

# Golden honey and pale beeswax tones.
HONEY_DARK: RGB = (164, 96, 18)
HONEY_MID: RGB = (216, 144, 28)
HONEY_LIGHT: RGB = (244, 194, 62)
HONEY_GLINT: RGB = (252, 228, 128)
COMB_CELL_DARK: RGB = (118, 72, 24)
WAX_DARK: RGB = (190, 166, 98)
WAX_MID: RGB = (224, 204, 132)
WAX_LIGHT: RGB = (242, 230, 174)

# Papery wild hive tones (weathered grey-brown wasp/bee nest paper).
WILD_PAPER_DARK: RGB = (78, 70, 60)
WILD_PAPER_MID: RGB = (120, 108, 92)
WILD_PAPER_LIGHT: RGB = (156, 142, 122)

# Bee markings (tiny readable dark-and-amber silhouettes on hive entrances).
BEE_DARK: RGB = (38, 30, 24)
BEE_GOLD: RGB = (214, 164, 48)
BEE_WING: RGB = (216, 220, 214)

# Burlap sackcloth tones for straw dummy head.
BURLAP_DARK: RGB = (110, 86, 58)
BURLAP_MID: RGB = (156, 126, 88)
BURLAP_LIGHT: RGB = (188, 158, 114)
STITCH_INK: RGB = (58, 42, 30)

# River fish tones (silver-olive fresh, browned roasted, pale dry salted).
FISH_BACK_RAW: RGB = (68, 86, 72)
FISH_MID_RAW: RGB = (134, 148, 134)
FISH_BELLY_RAW: RGB = (206, 210, 198)
FISH_DARK_ROAST: RGB = (82, 46, 24)
FISH_MID_ROAST: RGB = (158, 98, 48)
FISH_LIGHT_ROAST: RGB = (204, 144, 78)
FISH_DRY_SALT: RGB = (164, 158, 142)
FISH_FLESH_SALT: RGB = (214, 206, 186)
SALT_CRYSTAL: RGB = (238, 244, 248)

# Wooden fishing rod and float tones.
ROD_WOOD_DARK: RGB = (86, 56, 30)
ROD_WOOD_MID: RGB = (138, 94, 52)
ROD_WOOD_LIGHT: RGB = (176, 126, 72)

# Trait star UI dimensions (matching 24x24 slot/badge icons in assets/ui).
UI_STAR_SIZE = 24
STAR_GOLD_LIGHT: RGB = (228, 194, 102)
STAR_GOLD_MID: RGB = (194, 152, 62)
STAR_GOLD_DARK: RGB = (128, 96, 38)
STAR_OUTLINE_FILL: RGB = (76, 62, 38)
STAR_EMPTY_EDGE: RGB = (118, 114, 104)
STAR_EMPTY_INNER: RGB = (68, 66, 60)

# ---------------------------------------------------------------------------
# 2. Bear coat painter and European brown bear model
# ---------------------------------------------------------------------------


class BearCoatPainter(CoatPainter):
    """Extend CoatPainter with shaggy silver-tipped brown bear fur and pale-clawed paws."""

    def _sample_face_px(
        self, style: str, face: str, lx: int, ly: int, fw: int, fh: int
    ) -> RGB:
        """Paint shaggy tipped back fur, darker legs, heavy hump, and pale bear claws."""
        t = ly / max(1, fh - 1)

        if style in {"hump", "shoulder", "ruff"}:
            # Classic European brown bear: darker undercoat with grizzled lighter tips on top.
            tuft = ((lx * 31 + (ly // 2) * 17 + (lx // 2) * 11) % 13) / 12.0
            if face == "top":
                base = blend_rgb(
                    self.pal.dorsal, self.pal.tail_light, 0.25 + 0.35 * tuft
                )
                return self._fur_tone(
                    base, lx, ly, fw, fh, vertical=True, variation=13, dappled=True
                )
            if face == "bottom":
                return self._fur_tone(
                    self.pal.dark, lx, ly, fw, fh, vertical=True, variation=8
                )
            if t < 0.32:
                base = blend_rgb(self.pal.tail_light, self.pal.flank, t / 0.32)
                base = blend_rgb(base, self.pal.dorsal, 0.42)
            elif t < 0.72:
                base = blend_rgb(self.pal.dorsal, self.pal.mid, (t - 0.32) / 0.4)
            else:
                base = blend_rgb(self.pal.mid, self.pal.dark, (t - 0.72) / 0.28)
            return self._fur_tone(
                base, lx, ly, fw, fh, vertical=True, variation=12, dappled=True
            )

        if style == "leg_lower":
            # Keep bear shins uniformly shaggy dark brown (no pale hoof band at the ankle).
            base = blend_rgb(self.pal.accent, self.pal.dark, 0.35 + 0.35 * t)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=8)

        if style == "bear_paw":
            # Heavy dark plantigrade paw pad with unmistakable pale curved claws on front edge.
            if face == "bottom":
                return shift(self.pal.nose, self.rng.randint(-4, 4))
            if face == "front":
                # Four distinct pale ivory claws separated by dark toe creases at bottom row.
                if ly == fh - 1 and lx in (0, 1, 2, 3):
                    return shift(self.pal.hoof, self.rng.randint(-5, 5))
                if ly == fh - 2:
                    claw = lx in (0, 2) or (fw >= 4 and lx == fw - 1)
                    if claw:
                        return shift(self.pal.hoof, -12 + self.rng.randint(-4, 4))
                return self._fur_tone(
                    self.pal.dark, lx, ly, fw, fh, vertical=True, variation=7
                )
            if face in {"pos_x", "neg_x"}:
                front_edge = lx == fw - 1 if face == "pos_x" else lx == 0
                if front_edge and ly == fh - 1:
                    return shift(self.pal.hoof, self.rng.randint(-5, 5))
            return self._fur_tone(
                blend_rgb(self.pal.accent, self.pal.dark, 0.45 + 0.35 * t),
                lx,
                ly,
                fw,
                fh,
                vertical=True,
                variation=8,
            )

        if style == "muzzle":
            # Broad paler tan-buff muzzle with a dark brown nose ridge and no cartoon smile.
            if face == "top":
                base = blend_rgb(self.pal.muzzle, self.pal.mid, 0.42)
            elif face == "bottom":
                base = blend_rgb(self.pal.muzzle, self.pal.dark, 0.35)
            else:
                base = self.pal.muzzle
            return self._fur_tone(base, lx, ly, fw, fh, vertical=False, variation=7)

        if style == "head":
            # Small dark natural eyes set deep under a heavy shaggy brow.
            if face == "top":
                base = blend_rgb(self.pal.dorsal, self.pal.flank, 0.35)
            elif face in {"pos_x", "neg_x"}:
                base = blend_rgb(
                    self.pal.mid, self.pal.muzzle, max(0.0, t - 0.65) * 0.7
                )
            else:
                base = self.pal.mid
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=9)

        return super()._sample_face_px(style, face, lx, ly, fw, fh)

    def _apply_details(
        self,
        rects: dict[str, tuple[int, int, int, int]],
        w: int,
        h: int,
        d: int,
        style: str,
    ) -> None:
        """Paint small deep-set bear eyes, broad dark nose leather, and pale claw tips."""
        if style == "head":
            # Set small realistic eyes near the front edge of the broad skull cheeks, not cute.
            fx, fy, fw, fh = rects["front"]
            if fw >= 6 and fh >= 5:
                brow = shift(self.pal.dark, -12)
                for ex in (fx + 1, fx + fw - 2):
                    self._px(ex, fy + 1, brow)
                    self._px(ex, fy + 2, self.pal.eye)
                # Subtle cheek glint strictly 1px inward so eyes do not stare sideways.
                self._px(fx + 2, fy + 2, shift(self.pal.dark, 8))
                self._px(fx + fw - 3, fy + 2, shift(self.pal.dark, 8))
            return

        if style == "muzzle":
            fx, fy, fw, fh = rects["front"]
            if fw >= 4 and fh >= 3:
                # Wide dark leather nose pad with twin nostrils and short subtle cleft.
                for lx in range(1, fw - 1):
                    self._px(fx + lx, fy, self.pal.nose)
                self._px(fx + 1, fy + 1, shift(self.pal.nose, -10))
                self._px(fx + fw - 2, fy + 1, shift(self.pal.nose, -10))
                self._px(fx + fw // 2, fy + fh - 1, shift(self.pal.dark, -16))
            return

        if style == "bear_paw":
            fx, fy, fw, fh = rects["front"]
            if fw >= 4 and fh >= 2:
                # Crisp separation between four pale curved claws so they read from front/3/4.
                dark_gap = shift(self.pal.nose, -4)
                self._px(fx + 1, fy + fh - 1, shift(self.pal.hoof, -26))
                self._px(fx + 2, fy + fh - 1, self.pal.hoof)
                self._px(fx + 0, fy + fh - 1, self.pal.hoof)
                self._px(fx + 3, fy + fh - 1, self.pal.hoof)
                self._px(fx + 1, fy + fh - 2, dark_gap)
                self._px(fx + 3, fy + fh - 2, dark_gap)
            return

        if style == "ear":
            fx, fy, fw, fh = rects["front"]
            if fw >= 2 and fh >= 2:
                self._px(fx, fy, shift(self.pal.dark, -4))
                self._px(fx + 1, fy, shift(self.pal.dark, -4))
                self._px(fx, fy + 1, self.pal.inner_ear)
                self._px(fx + 1, fy + 1, self.pal.inner_ear)
            return

        super()._apply_details(rects, w, h, d, style)


def build_bear() -> tuple[dict[str, Any], Grid, Grid | None]:
    """Build European brown bear model (24 boxes, 128x128 sheet) with all eight clips.

    Hull target: 1.3 wide (20.8 px) x 1.4 high at shoulder (22.4 px), ~2.2 blocks long (35 px).
    Root `body` pivots at the hips so `alert` rears upright cleanly while hind paws stay grounded.
    """
    rear_deg = 66.0
    hip_rel_y, hip_rel_z = -2.0, 0.5
    rad = math.radians(rear_deg)
    # Exact hip Y shift caused by rotating body around +X by rear_deg.
    rear_dy = hip_rel_y - (hip_rel_y * math.cos(rad) - hip_rel_z * math.sin(rad))

    parts = [
        _make_part(
            "body",
            (0.0, 10.5, 11.0),
            [
                # Rounded rear rump sloping lower than shoulder hump.
                _make_box((-5.5, -3.5, -4.5), (11, 10, 9), inflate=0.3, style="body"),
                # Deep barrel midsection bridging rump to front shoulder hump smoothly.
                _make_box((-6.0, -4.5, -12.0), (12, 12, 9), inflate=0.25, style="body"),
            ],
        ),
        _make_part(
            "tail",
            (0.0, 4.2, 4.5),
            [_make_box((-1.5, -1.5, -0.5), (3, 3, 2), style="tail")],
            parent="body",
            rotation=(25.0, 0.0, 0.0),
        ),
        _make_part(
            "shoulder",
            (0.0, 1.5, -11.5),
            [
                # Massive front torso and chest.
                _make_box(
                    (-6.5, -5.5, -7.5), (13, 12, 9), inflate=0.35, style="shoulder"
                ),
                # Integrated European brown bear shoulder hump, which slopes down over the back.
                _make_box((-5.0, 4.0, -7.2), (10, 4, 12), inflate=0.4, style="hump"),
            ],
            parent="body",
        ),
        _make_part(
            "male_ruff",
            (0.0, 0.4, -4.2),
            [
                # Extra shaggy boar mane/collar framing chest and shoulders (adults, male only).
                _make_box((-6.0, -4.8, -3.6), (12, 10, 5), inflate=0.65, style="ruff"),
            ],
            parent="shoulder",
            only="male",
        ),
        _make_part(
            "neck",
            (0.0, 0.6, -7.0),
            [_make_box((-4.5, -3.8, -4.5), (9, 8, 6), inflate=0.15, style="neck")],
            parent="shoulder",
            rotation=(-14.0, 0.0, 0.0),
        ),
        _make_part(
            "head",
            (0.0, 0.6, -3.6),
            # Broad heavy skull; engine keeps `head` unscaled on cubs for natural proportions.
            [_make_box((-4.0, -3.0, -5.5), (8, 6, 6), inflate=0.25, style="head")],
            parent="neck",
            rotation=(14.0, 0.0, 0.0),
        ),
        _make_part(
            "muzzle",
            (0.0, -0.5, -5.2),
            [_make_box((-2.5, -1.5, -3.8), (5, 3, 4), inflate=0.1, style="muzzle")],
            parent="head",
        ),
        _make_part(
            "jaw",
            (0.0, -2.0, -4.8),
            [_make_box((-2.0, -1.0, -3.4), (4, 2, 4), style="jaw")],
            parent="head",
        ),
        _make_part(
            "ear_l",
            (-3.2, 2.8, -2.0),
            [_make_box((-1.0, -0.2, -0.8), (2, 2, 2), inflate=-0.05, style="ear")],
            parent="head",
        ),
        _make_part(
            "ear_r",
            (3.2, 2.8, -2.0),
            [_make_box((-1.0, -0.2, -0.8), (2, 2, 2), inflate=-0.05, style="ear")],
            parent="head",
        ),
        # Front legs: body(10.5) + shoulder(1.5) - 3.5 - 3.5 - 3.5 - 1.5 = 0.0 exact.
        _make_part(
            "leg_fl",
            (-4.8, -3.5, -3.5),
            [_make_box((-2.0, -4.0, -2.0), (4, 5, 4), inflate=0.15, style="leg_upper")],
            parent="shoulder",
        ),
        _make_part(
            "shin_fl",
            (0.0, -3.5, 0.0),
            [
                _make_box(
                    (-2.0, -3.5, -2.0), (4, 4, 4), inflate=-0.05, style="leg_lower"
                )
            ],
            parent="leg_fl",
        ),
        _make_part(
            "paw_fl",
            (0.0, -3.5, -0.5),
            [_make_box((-2.0, -1.5, -3.0), (4, 2, 5), style="bear_paw")],
            parent="shin_fl",
        ),
        _make_part(
            "leg_fr",
            (4.8, -3.5, -3.5),
            [_make_box((-2.0, -4.0, -2.0), (4, 5, 4), inflate=0.15, style="leg_upper")],
            parent="shoulder",
        ),
        _make_part(
            "shin_fr",
            (0.0, -3.5, 0.0),
            [
                _make_box(
                    (-2.0, -3.5, -2.0), (4, 4, 4), inflate=-0.05, style="leg_lower"
                )
            ],
            parent="leg_fr",
        ),
        _make_part(
            "paw_fr",
            (0.0, -3.5, -0.5),
            [_make_box((-2.0, -1.5, -3.0), (4, 2, 5), style="bear_paw")],
            parent="shin_fr",
        ),
        # Hind legs: body(10.5) - 2.0 - 3.5 - 3.5 - 1.5 = 0.0 exact.
        _make_part(
            "leg_bl",
            (-4.5, hip_rel_y, hip_rel_z),
            [_make_box((-2.0, -4.0, -2.5), (4, 5, 5), inflate=0.2, style="leg_upper")],
            parent="body",
        ),
        _make_part(
            "shin_bl",
            (0.0, -3.5, 0.2),
            [
                _make_box(
                    (-2.0, -3.5, -2.0), (4, 4, 4), inflate=-0.05, style="leg_lower"
                )
            ],
            parent="leg_bl",
        ),
        _make_part(
            "paw_bl",
            (0.0, -3.5, -0.5),
            [_make_box((-2.0, -1.5, -3.0), (4, 2, 5), style="bear_paw")],
            parent="shin_bl",
        ),
        _make_part(
            "leg_br",
            (4.5, hip_rel_y, hip_rel_z),
            [_make_box((-2.0, -4.0, -2.5), (4, 5, 5), inflate=0.2, style="leg_upper")],
            parent="body",
        ),
        _make_part(
            "shin_br",
            (0.0, -3.5, 0.2),
            [
                _make_box(
                    (-2.0, -3.5, -2.0), (4, 4, 4), inflate=-0.05, style="leg_lower"
                )
            ],
            parent="leg_br",
        ),
        _make_part(
            "paw_br",
            (0.0, -3.5, -0.5),
            [_make_box((-2.0, -1.5, -3.0), (4, 2, 5), style="bear_paw")],
            parent="shin_br",
        ),
    ]
    # 24 boxes exact: body(2) + tail(1) + shoulder(2) + male_ruff(1) + neck(1) + head(1)
    # + muzzle(1) + jaw(1) + ears(2) + 4*(upper+shin+paw)(12) = 24.

    clips = {
        "idle": _clip_seconds(
            4.2,
            True,
            {
                "shoulder": {
                    "position": [[0, [0, 0, 0]], [0.5, [0, 0.3, 0]], [1, [0, 0, 0]]]
                },
                "neck": {
                    "rotation": [[0, [0, 0, 0]], [0.5, [-4, 0, 0]], [1, [0, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.3, [2, 11, 0]],
                        [0.65, [-2, -10, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "ear_l": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.45, [-6, 0, -4]],
                        [0.55, [0, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "jaw": {
                    "rotation": [[0, [0, 0, 0]], [0.5, [-4, 0, 0]], [1, [0, 0, 0]]]
                },
            },
        ),
        # Rolling ambling pace gait: both legs on the same side swing nearly together with body roll.
        "walk": _clip_stride(
            2.1,
            True,
            {
                "body": {
                    "position": [
                        [0, [0, 0.55, 0]],
                        [0.25, [0, 0.05, 0]],
                        [0.5, [0, 0.55, 0]],
                        [0.75, [0, 0.05, 0]],
                        [1, [0, 0.55, 0]],
                    ],
                    "rotation": [
                        [0, [0, 0, -3.5]],
                        [0.25, [0, 2, 0]],
                        [0.5, [0, 0, 3.5]],
                        [0.75, [0, -2, 0]],
                        [1, [0, 0, -3.5]],
                    ],
                },
                "leg_fl": {
                    "rotation": [[0, [-18, 0, 0]], [0.5, [20, 0, 0]], [1, [-18, 0, 0]]]
                },
                "leg_bl": {
                    "rotation": [
                        [0, [-14, 0, 0]],
                        [0.42, [18, 0, 0]],
                        [0.92, [-14, 0, 0]],
                        [1, [-14, 0, 0]],
                    ]
                },
                "leg_fr": {
                    "rotation": [[0, [20, 0, 0]], [0.5, [-18, 0, 0]], [1, [20, 0, 0]]]
                },
                "leg_br": {
                    "rotation": [
                        [0, [18, 0, 0]],
                        [0.42, [-14, 0, 0]],
                        [0.92, [18, 0, 0]],
                        [1, [18, 0, 0]],
                    ]
                },
                "head": {
                    "rotation": [
                        [0, [0, 4, 3]],
                        [0.5, [0, -4, -3]],
                        [1, [0, 4, 3]],
                    ]
                },
            },
        ),
        # Heavy bounding gallop.
        "run": _clip_stride(
            3.4,
            True,
            {
                "body": {
                    "position": [
                        [0, [0, 0.2, 0]],
                        [0.38, [0, 2.8, 0]],
                        [0.78, [0, 0.0, 0]],
                        [1, [0, 0.2, 0]],
                    ],
                    "rotation": [
                        [0, [12, 0, 0]],
                        [0.42, [-12, 0, 0]],
                        [1, [12, 0, 0]],
                    ],
                },
                "neck": {
                    "rotation": [[0, [-10, 0, 0]], [0.5, [-18, 0, 0]], [1, [-10, 0, 0]]]
                },
                "head": {
                    "rotation": [[0, [6, 0, 0]], [0.5, [14, 0, 0]], [1, [6, 0, 0]]]
                },
                "leg_fl": {
                    "rotation": [[0, [-42, 0, 0]], [0.5, [38, 0, 0]], [1, [-42, 0, 0]]]
                },
                "leg_fr": {
                    "rotation": [[0, [-36, 0, 0]], [0.5, [42, 0, 0]], [1, [-36, 0, 0]]]
                },
                "leg_bl": {
                    "rotation": [[0, [42, 0, 0]], [0.5, [-36, 0, 0]], [1, [42, 0, 0]]]
                },
                "leg_br": {
                    "rotation": [[0, [36, 0, 0]], [0.5, [-42, 0, 0]], [1, [36, 0, 0]]]
                },
                "jaw": {
                    "rotation": [[0, [-10, 0, 0]], [0.5, [-22, 0, 0]], [1, [-10, 0, 0]]]
                },
            },
        ),
        # Sniffs low and digs with a heavy front paw while keeping stance grounded.
        "graze": _clip_seconds(
            3.0,
            True,
            {
                "shoulder": {
                    "rotation": [[0, [-3, 0, 0]], [0.5, [-5, 0, 0]], [1, [-3, 0, 0]]]
                },
                "neck": {
                    "rotation": [[0, [-38, 0, 0]], [0.5, [-46, 0, 0]], [1, [-38, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [14, -8, 0]],
                        [0.35, [8, 10, 0]],
                        [0.7, [10, -6, 0]],
                        [1, [14, -8, 0]],
                    ]
                },
                "leg_fr": {
                    "rotation": [
                        [0, [3, 0, 0]],
                        [0.35, [3, 0, 0]],
                        [0.52, [24, 0, 0]],
                        [0.68, [6, 0, 0]],
                        [0.85, [3, 0, 0]],
                        [1, [3, 0, 0]],
                    ]
                },
                "shin_fr": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.52, [-36, 0, 0]],
                        [0.68, [4, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "leg_fl": {
                    "rotation": [[0, [3, 0, 0]], [0.5, [5, 0, 0]], [1, [3, 0, 0]]]
                },
            },
        ),
        # Unmistakable warning: rears straight UP onto hind legs, front paws hanging, looking around.
        "alert": _clip_seconds(
            2.6,
            True,
            {
                "body": {
                    "rotation": [
                        [0, [rear_deg, 0, 0]],
                        [0.5, [rear_deg + 2.0, 0, 0]],
                        [1, [rear_deg, 0, 0]],
                    ],
                    "position": [[0, [0, rear_dy, 0]], [1, [0, rear_dy, 0]]],
                },
                "leg_bl": {
                    "rotation": [
                        [0, [-rear_deg, 0, 0]],
                        [0.5, [-(rear_deg + 2.0), 0, 0]],
                        [1, [-rear_deg, 0, 0]],
                    ]
                },
                "leg_br": {
                    "rotation": [
                        [0, [-rear_deg, 0, 0]],
                        [0.5, [-(rear_deg + 2.0), 0, 0]],
                        [1, [-rear_deg, 0, 0]],
                    ]
                },
                "leg_fl": {
                    "rotation": [
                        [0, [-48, 0, -14]],
                        [0.5, [-54, 0, -18]],
                        [1, [-48, 0, -14]],
                    ]
                },
                "shin_fl": {
                    "rotation": [[0, [34, 0, 0]], [0.5, [38, 0, 0]], [1, [34, 0, 0]]]
                },
                "paw_fl": {"rotation": [[0, [-36, 0, 0]], [1, [-36, 0, 0]]]},
                "leg_fr": {
                    "rotation": [
                        [0, [-48, 0, 14]],
                        [0.5, [-54, 0, 18]],
                        [1, [-48, 0, 14]],
                    ]
                },
                "shin_fr": {
                    "rotation": [[0, [34, 0, 0]], [0.5, [38, 0, 0]], [1, [34, 0, 0]]]
                },
                "paw_fr": {"rotation": [[0, [-36, 0, 0]], [1, [-36, 0, 0]]]},
                "neck": {"rotation": [[0, [-26, 0, 0]], [1, [-26, 0, 0]]]},
                "head": {
                    "rotation": [
                        [0, [-32, -16, 0]],
                        [0.5, [-32, 16, 0]],
                        [1, [-32, -16, 0]],
                    ]
                },
                "jaw": {
                    "rotation": [
                        [0, [-14, 0, 0]],
                        [0.5, [-26, 0, 0]],
                        [1, [-14, 0, 0]],
                    ]
                },
            },
        ),
        # Powerful sweeping front-paw swipe with slight torso twist and gaping roar.
        "attack": _clip_seconds(
            0.7,
            False,
            {
                "body": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [14, -10, 0]],
                        [0.5, [-8, 16, 0]],
                        [1, [0, 0, 0]],
                    ],
                    "position": [
                        [0, [0, 0, 0]],
                        [0.25, [0, 0.8, 1.0]],
                        [0.48, [0, 1.1, -2.8]],
                        [1, [0, 0, 0]],
                    ],
                },
                "leg_fr": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [76, -10, 26]],
                        [0.48, [52, 24, -22]],
                        [0.72, [20, 8, -6]],
                        [1, [0, 0, 0]],
                    ]
                },
                "shin_fr": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [28, 0, 0]],
                        [0.48, [16, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "paw_fr": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [-24, 0, 0]],
                        [0.48, [-32, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "leg_fl": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [-12, 0, -6]],
                        [0.5, [18, 0, -8]],
                        [1, [0, 0, 0]],
                    ]
                },
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [12, 6, 0]],
                        [0.5, [-10, -10, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "jaw": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [-32, 0, 0]],
                        [0.55, [-20, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
            },
        ),
        "dead": _clip_seconds(
            0.75,
            False,
            {
                "body": {
                    "rotation": [[0, [0, 0, 0]], [0.65, [0, 0, 90]], [1, [0, 0, 90]]],
                    "position": [
                        [0, [0, 0, 0]],
                        [0.65, [0, -3.5, 0]],
                        [1, [0, -3.5, 0]],
                    ],
                },
                "head": {"rotation": [[0, [0, 0, 0]], [1, [-18, 0, 0]]]},
                "jaw": {"rotation": [[0, [0, 0, 0]], [1, [-14, 0, 0]]]},
                "leg_fl": {"rotation": [[0, [0, 0, 0]], [1, [20, 0, 0]]]},
                "leg_bl": {"rotation": [[0, [0, 0, 0]], [1, [-16, 0, 0]]]},
            },
        ),
        # Hibernation curl: resting flush on belly/paws at y=0, head tucked sideways on forepaws.
        "held": _clip_seconds(
            5.0,
            True,
            {
                "body": {
                    "position": [
                        [0, [0, -2.7, 0]],
                        [0.5, [0, -2.4, 0]],
                        [1, [0, -2.7, 0]],
                    ],
                    "rotation": [
                        [0, [-4, 10, 0]],
                        [0.5, [-2, 10, 0]],
                        [1, [-4, 10, 0]],
                    ],
                },
                "shoulder": {"rotation": [[0, [0, -18, 0]], [1, [0, -18, 0]]]},
                "neck": {"rotation": [[0, [-20, -20, 0]], [1, [-20, -20, 0]]]},
                "head": {
                    "rotation": [
                        [0, [4, -18, -14]],
                        [0.5, [6, -18, -14]],
                        [1, [4, -18, -14]],
                    ]
                },
                "leg_fl": {"rotation": [[0, [80, 18, -10]], [1, [80, 18, -10]]]},
                "shin_fl": {"rotation": [[0, [6, 0, 0]], [1, [6, 0, 0]]]},
                "leg_fr": {"rotation": [[0, [84, -26, 12]], [1, [84, -26, 12]]]},
                "shin_fr": {"rotation": [[0, [4, 0, 0]], [1, [4, 0, 0]]]},
                "leg_bl": {"rotation": [[0, [86, 10, -8]], [1, [86, 10, -8]]]},
                "shin_bl": {"rotation": [[0, [-148, 0, 0]], [1, [-148, 0, 0]]]},
                "leg_br": {"rotation": [[0, [86, -10, 8]], [1, [86, -10, 8]]]},
                "shin_br": {"rotation": [[0, [-148, 0, 0]], [1, [-148, 0, 0]]]},
            },
        ),
    }

    # Shaggy dark European brown bear with lighter grizzled tips on back & shoulders, paler muzzle.
    adult_pal = CoatPalette(
        dorsal=(68, 46, 30),
        mid=(92, 62, 40),
        flank=(116, 80, 52),
        belly=(78, 52, 34),
        dark=(44, 30, 20),
        accent=(56, 38, 26),
        muzzle=(144, 110, 78),
        nose=(28, 22, 18),
        inner_ear=(116, 80, 62),
        # Pale curved horn-ivory claws stand out against dark paws.
        hoof=(188, 172, 142),
        tail_light=(138, 104, 72),
    )
    # Bear cub: noticeably lighter warm cinnamon-brown coat, rounder read with unscaled head.
    young_pal = CoatPalette(
        dorsal=(118, 84, 54),
        mid=(142, 104, 68),
        flank=(164, 124, 84),
        belly=(132, 96, 66),
        dark=(78, 54, 36),
        accent=(94, 66, 44),
        muzzle=(186, 154, 118),
        nose=(42, 32, 26),
        inner_ear=(148, 108, 86),
        hoof=(198, 182, 154),
        tail_light=(184, 152, 112),
    )
    return _compile_species(
        "bear",
        ANIMAL_SHEET_SIZE,
        0.54,
        parts,
        clips,
        adult_pal,
        young_pal,
        BearCoatPainter,
    )


# ---------------------------------------------------------------------------
# 3. Block textures (32x32, seamless where repeating)
# ---------------------------------------------------------------------------


class EcologyBlockPainter:
    """Paint 32x32 textures for straw skeps, wild hanging hives, and straw training dummies."""

    @staticmethod
    def _stamp_bee(rows: Grid, x: int, y: int, *, flip: bool = False) -> None:
        """Stamp a crisp 3x2 pixel honeybee with tiny pale wing glint onto a hive entrance."""
        head = x if not flip else x + 2
        tail = x + 2 if not flip else x
        paint_pixel(rows, head, y, BEE_DARK)
        paint_pixel(rows, x + 1, y, BEE_GOLD)
        paint_pixel(rows, tail, y, BEE_DARK)
        paint_pixel(rows, x + 1, y - 1, BEE_WING)

    @staticmethod
    def skep_straw(rng: random.Random) -> Grid:
        """Paint seamless horizontal coiled straw rope sewn with darker vertical thread ties."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
        rows = blank_canvas()
        coil_h = 4
        for y in range(SIZE):
            cy = y % coil_h
            # Round each horizontal straw coil from sunlit upper ridge to dark seam groove.
            if cy == 0:
                coil_t = 0.85
            elif cy == 1:
                coil_t = 0.65
            elif cy == 2:
                coil_t = 0.35
            else:
                coil_t = 0.08
            for x in range(SIZE):
                straw = blend_rgb(SKEP_STRAW_DARK, SKEP_STRAW_LIGHT, coil_t)
                straw = blend_rgb(straw, SKEP_STRAW_MID, 0.32 + 0.18 * field[y][x])
                # Slight individual straw strand twists along the rope.
                twist = 8 if (x + y * 2) % 5 == 0 else (-6 if (x - y) % 6 == 0 else 0)
                col = shift(straw, twist + rng.randint(-5, 5))
                # Staggered vertical dark stitching binds each coil to the one below.
                stitch_x = (x + 4 * ((y // coil_h) % 2)) % 8
                if stitch_x == 0 and cy in (0, 3):
                    col = shift(SKEP_THREAD, rng.randint(-6, 6))
                elif stitch_x == 1 and cy == 3:
                    col = blend_rgb(col, SKEP_THREAD, 0.45)
                paint_pixel(rows, x, y, col)
        return rows

    @staticmethod
    def skep_top(rng: random.Random) -> Grid:
        """Paint concentric coiled straw rope viewed from above with radial binding stitches."""
        field = periodic_field(rng, ((8, 0.6), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                dx, dy = x - 15.5, y - 15.5
                dist = math.hypot(dx, dy)
                ang = math.atan2(dy, dx)
                # Concentric coil wave repeating outward from center crown knot.
                wave = 0.5 + 0.5 * math.sin(dist * 1.65)
                base = blend_rgb(SKEP_STRAW_DARK, SKEP_STRAW_LIGHT, wave)
                base = blend_rgb(base, SKEP_STRAW_MID, 0.25 + 0.18 * field[y][x])
                if dist < 2.2:
                    base = blend_rgb(SKEP_THREAD, SKEP_STRAW_DARK, 0.35)
                else:
                    spoke = abs(math.sin(ang * 4.0))
                    if spoke < 0.08 and wave < 0.4:
                        base = shift(SKEP_THREAD, rng.randint(-4, 4))
                paint_pixel(rows, x, y, shift(base, rng.randint(-5, 5)))
        return rows

    @classmethod
    def skep_door(cls, rng: random.Random) -> Grid:
        """Paint coiled straw skep front with a small arched dark flight hole at bottom center."""
        rows = cls.skep_straw(rng)
        for y in range(21, SIZE):
            for x in range(11, 21):
                dx = (x - 15.5) / 4.2
                dy = (y - 31.0) / 8.5
                dist = math.hypot(dx, dy)
                if dist < 0.92:
                    paint_pixel(rows, x, y, shift((24, 18, 14), rng.randint(-3, 3)))
                elif dist < 1.15:
                    # Darkened worn lip framing the arched entrance hole.
                    paint_pixel(rows, x, y, shift(SKEP_THREAD, rng.randint(-6, 6)))
        return rows

    @classmethod
    def skep_door_bees(cls, rng: random.Random) -> Grid:
        """Paint the skep flight hole with bustling bees around the entrance."""
        rows = cls.skep_door(rng)
        for bx, by, flip in (
            (9, 25, False),
            (20, 23, True),
            (13, 19, False),
            (18, 28, True),
            (7, 17, False),
        ):
            cls._stamp_bee(rows, bx, by, flip=flip)
        return rows

    @classmethod
    def skep_door_honey(cls, rng: random.Random) -> Grid:
        """Paint the skep entrance with bees and golden honey oozing out of hole and seams."""
        rows = cls.skep_door(rng)
        # Rich amber drips oozing down out of the horizontal coil seams.
        for x0, y0, length in ((5, 11, 5), (24, 15, 6), (11, 7, 4), (20, 19, 4)):
            for step in range(length):
                col = (
                    HONEY_LIGHT
                    if step == length - 1
                    else (HONEY_MID if step % 2 == 0 else HONEY_DARK)
                )
                paint_pixel(rows, x0, y0 + step, shift(col, rng.randint(-5, 5)))
                if step < 2:
                    paint_pixel(
                        rows, x0 + 1, y0 + step, shift(HONEY_MID, rng.randint(-5, 5))
                    )
        # Thick golden ooze pooling generously from the mouth of the flight hole.
        for y in range(23, SIZE):
            for x in range(10, 22):
                drip_w = 5.4 if y >= 28 else 3.8
                if abs(x - 15.5) <= drip_w and (y >= 27 or (x + y) % 2 == 0):
                    col = (
                        HONEY_GLINT
                        if (x == 14 and y == 28)
                        else (HONEY_LIGHT if y >= 29 else HONEY_MID)
                    )
                    paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        for bx, by, flip in (
            (7, 23, False),
            (22, 21, True),
            (13, 18, False),
            (18, 26, True),
        ):
            cls._stamp_bee(rows, bx, by, flip=flip)
        return rows

    @staticmethod
    def wild_hive(rng: random.Random) -> Grid:
        """Paint seamless papery grey-brown wild bees' nest with wavy layered scales."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                u = math.tau * x / SIZE
                wave = (
                    y
                    + math.sin(u * 2.0 + field[y][x] * 0.9) * 1.6
                    + math.cos(u * 3.0) * 0.8
                )
                band = (wave % 6.0) / 6.0
                if band < 0.16:
                    col = WILD_PAPER_DARK
                elif band < 0.55:
                    col = blend_rgb(
                        WILD_PAPER_DARK, WILD_PAPER_MID, (band - 0.16) / 0.39
                    )
                else:
                    col = blend_rgb(
                        WILD_PAPER_MID, WILD_PAPER_LIGHT, (band - 0.55) / 0.45
                    )
                col = blend_rgb(col, WILD_PAPER_MID, 0.22 + 0.18 * field[y][x])
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @classmethod
    def wild_hive_hole(cls, rng: random.Random) -> Grid:
        """Paint papery wild hive face with an irregular dark entrance hole and guard bees."""
        rows = cls.wild_hive(rng)
        for y in range(15, 25):
            for x in range(11, 21):
                dx = (x - 15.5) / 4.0
                dy = (y - 19.5) / 4.2
                dist = math.hypot(dx, dy)
                if dist < 0.8:
                    paint_pixel(rows, x, y, shift((24, 20, 18), rng.randint(-3, 3)))
                elif dist < 1.15:
                    paint_pixel(rows, x, y, shift(WILD_PAPER_DARK, rng.randint(-8, 4)))
        for bx, by, flip in ((8, 17, False), (20, 18, True), (14, 12, False)):
            cls._stamp_bee(rows, bx, by, flip=flip)
        return rows

    @staticmethod
    def wild_hive_comb(rng: random.Random) -> Grid:
        """Paint the open underside of a wild hive filled with warm hexagonal honeycomb cells."""
        rows = blank_canvas()
        # Slightly recessed papery outer lip framing the golden comb interior.
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                if edge <= 2:
                    col = blend_rgb(WILD_PAPER_DARK, WILD_PAPER_MID, edge / 3.0)
                    paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
                    continue
                # Staggered hexagonal cell lattice with dark recessed hollows.
                row_idx = y // 5
                hx = (x + (3 if row_idx % 2 else 0)) % 6
                hy = y % 5
                is_wall = hx == 0 or hy == 0 or (hy == 4 and hx in (1, 5))
                if is_wall:
                    col = HONEY_LIGHT if (hx == 1 or hy == 1) else HONEY_MID
                else:
                    # Half the cells filled with glossy honey, the rest deeper hollow wax.
                    filled = ((x // 6) * 13 + row_idx * 7) % 3 != 0
                    col = HONEY_DARK if filled else COMB_CELL_DARK
                    if filled and hx == 3 and hy == 2:
                        col = HONEY_GLINT
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def dummy_sack(rng: random.Random) -> Grid:
        """Paint coarse woven burlap straw-stuffed dummy head with two simple stitched eye marks."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                # Alternating warp/weft linen-burlap weave.
                warp = x % 2 == 0
                weft = y % 2 == 0
                if warp and weft:
                    col = blend_rgb(BURLAP_MID, BURLAP_LIGHT, 0.45)
                elif warp or weft:
                    col = BURLAP_MID
                else:
                    col = BURLAP_DARK
                col = blend_rgb(col, BURLAP_MID, 0.25 + 0.18 * field[y][x])
                # Slight vertical sack creases and dark cord tie cinched near bottom neck.
                if y >= 27:
                    col = blend_rgb(
                        CORD_DARK, CORD_MID, 0.35 if y in (28, 29) else 0.05
                    )
                elif y == 26:
                    col = blend_rgb(col, STITCH_INK, 0.42)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        # Two simple stitched X marks for eyes (stark, weathered, no cartoon smile).
        for cx, cy in ((10, 12), (21, 12)):
            for d in range(-2, 3):
                paint_pixel(rows, cx + d, cy + d, STITCH_INK)
                paint_pixel(rows, cx + d, cy - d, STITCH_INK)
        return rows

    @staticmethod
    def dummy_straw(rng: random.Random) -> Grid:
        """Paint vertical bundled straw sheaves cinched tightly with two horizontal hemp cord bands."""
        field = periodic_field(rng, ((8, 0.65), (4, 0.45)))
        rows = blank_canvas()
        straw_tones = (
            SKEP_STRAW_DARK,
            SKEP_STRAW_MID,
            SKEP_STRAW_LIGHT,
            (192, 162, 82),
        )
        for y in range(SIZE):
            for x in range(SIZE):
                base = blend_rgb(
                    SKEP_STRAW_DARK, SKEP_STRAW_MID, 0.48 + 0.28 * field[y][x]
                )
                paint_pixel(rows, x, y, shift(base, rng.randint(-6, 6)))
        # Vertical straw bundle stalks wrapping cleanly across X and Y.
        for _ in range(90):
            x0 = rng.randrange(SIZE)
            y0 = rng.randrange(SIZE)
            col = rng.choice(straw_tones)
            for s in range(rng.randint(8, 16)):
                drift = 1 if (s % 9 == 0 and rng.random() < 0.35) else 0
                paint_wrap(rows, x0 + drift, y0 + s, shift(col, rng.randint(-7, 7)))
        # Two cinched horizontal cord lashings across the bundle waist and chest.
        for band_y in (8, 22):
            for x in range(SIZE):
                twist = CORD_LIGHT if (x % 4 < 2) else CORD_MID
                paint_pixel(rows, x, band_y, shift(CORD_DARK, rng.randint(-4, 4)))
                paint_pixel(rows, x, band_y + 1, shift(twist, rng.randint(-5, 5)))
                paint_pixel(rows, x, band_y + 2, shift(CORD_DARK, rng.randint(-4, 4)))
        return rows


# ---------------------------------------------------------------------------
# 4. Item 3D textures (32x32)
# ---------------------------------------------------------------------------


class EcologyItemPainter:
    """Paint 32x32 item3d textures for hive products, fish variants, fishing rod, and float."""

    @staticmethod
    def honeycomb(rng: random.Random) -> Grid:
        """Paint warm golden hexagonal honeycomb slab texture."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                row_idx = y // 6
                hx = (x + (3 if row_idx % 2 else 0)) % 6
                hy = y % 6
                wall = hx == 0 or hy == 0 or (hy == 5 and hx in (1, 5))
                if wall:
                    col = WAX_MID if (hx == 1 or hy == 1) else HONEY_LIGHT
                else:
                    col = HONEY_MID if ((x // 6 + row_idx) % 2 == 0) else HONEY_DARK
                    if hx == 2 and hy == 2:
                        col = HONEY_GLINT
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def honey(rng: random.Random) -> Grid:
        """Paint thick translucent-looking rich amber honey surface with warm gloss."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                dist = math.hypot(x - 13.0, y - 12.0) / 16.0
                col = blend_rgb(HONEY_LIGHT, HONEY_DARK, min(1.0, dist * 0.65))
                col = blend_rgb(col, HONEY_MID, 0.35 + 0.25 * field[y][x])
                if dist < 0.25 and x < 15 and y < 14:
                    col = blend_rgb(col, HONEY_GLINT, 0.55 * (1.0 - dist / 0.25))
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    @staticmethod
    def beeswax(rng: random.Random) -> Grid:
        """Paint smooth pale warm-yellow pressed beeswax cake with soft moulded bevel."""
        field = periodic_field(rng, ((8, 0.6), (4, 0.35)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                col = blend_rgb(WAX_DARK, WAX_LIGHT, 0.48 + 0.26 * field[y][x])
                if edge <= 2:
                    col = blend_rgb(col, WAX_DARK, 0.45)
                elif edge == 3 and (x < 18 or y < 18):
                    col = blend_rgb(col, WAX_LIGHT, 0.45)
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        return rows

    @staticmethod
    def _fish_scales(
        rng: random.Random,
        back: RGB,
        mid: RGB,
        belly: RGB,
        *,
        roasted: bool = False,
        salted: bool = False,
    ) -> Grid:
        """Paint side scales of a river fish with dorsal-to-belly countershading."""
        rows = blank_canvas()
        for y in range(SIZE):
            t = y / (SIZE - 1)
            for x in range(SIZE):
                if t < 0.35:
                    base = blend_rgb(back, mid, t / 0.35)
                else:
                    base = blend_rgb(mid, belly, (t - 0.35) / 0.65)
                # Overlapping scale arcs.
                sx = (x + (2 if (y // 3) % 2 else 0)) % 4
                sy = y % 3
                if sx == 0 or sy == 0:
                    base = shift(base, -10)
                elif sx == 2 and sy == 1:
                    base = shift(base, 8)
                # Crisp charred diagonal grill stripes.
                if roasted and (x + y // 2) % 9 in (0, 1):
                    base = blend_rgb(base, (44, 24, 14), 0.72)
                # Pale dry crust with crisp white salt crystals.
                if salted and rng.random() < 0.14:
                    base = SALT_CRYSTAL
                paint_pixel(rows, x, y, shift(base, rng.randint(-4, 4)))
        # Subtle gill line and dark fish eye near left/front edge for 3D legibility.
        for y in range(8, 24):
            paint_pixel(rows, 8, y, shift(back, -18))
        paint_pixel(rows, 4, 12, (28, 26, 24))
        paint_pixel(rows, 5, 12, (28, 26, 24))
        paint_pixel(rows, 4, 11, (220, 224, 222) if not roasted else (140, 116, 86))
        return rows

    @classmethod
    def fish_raw_side(cls, rng: random.Random) -> Grid:
        """Paint fresh silver-olive river fish side scales."""
        return cls._fish_scales(rng, FISH_BACK_RAW, FISH_MID_RAW, FISH_BELLY_RAW)

    @classmethod
    def fish_roasted_side(cls, rng: random.Random) -> Grid:
        """Paint browned roasted river fish side with dark grill marks."""
        return cls._fish_scales(
            rng, FISH_DARK_ROAST, FISH_MID_ROAST, FISH_LIGHT_ROAST, roasted=True
        )

    @classmethod
    def fish_salted_side(cls, rng: random.Random) -> Grid:
        """Paint split, dried, pale salted river fish frosted with salt crystals."""
        return cls._fish_scales(
            rng, FISH_DRY_SALT, FISH_FLESH_SALT, (228, 222, 204), salted=True
        )

    @staticmethod
    def rod_wood(rng: random.Random) -> Grid:
        """Paint flexible peeled hazel/ash wood grain for the fishing rod shaft."""
        field = periodic_field(rng, ((8, 0.65), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                grain = 8 if x % 3 == 0 else (-7 if x % 5 == 0 else 0)
                col = blend_rgb(ROD_WOOD_DARK, ROD_WOOD_LIGHT, 0.48 + 0.3 * field[y][x])
                paint_pixel(rows, x, y, shift(col, grain + rng.randint(-4, 4)))
        return rows


# ---------------------------------------------------------------------------
# 5. Inventory item icons (16x16 sprites scaled 2x to 32x32 with dark outline)
# ---------------------------------------------------------------------------

ECOLOGY_ICON_PALETTE: dict[str, RGB] = {
    # Honeycomb & golden honey.
    "h": HONEY_MID,
    "H": HONEY_LIGHT,
    "G": HONEY_GLINT,
    "d": HONEY_DARK,
    "c": COMB_CELL_DARK,
    # Pale yellow beeswax cake.
    "w": WAX_MID,
    "W": WAX_LIGHT,
    "v": WAX_DARK,
    # Wooden dipper & green leaf accent for honey dollop icon.
    "l": (84, 128, 56),
    "L": (124, 168, 76),
    "k": (58, 90, 40),
    # River fish (raw silver-olive).
    "f": FISH_MID_RAW,
    "F": (182, 194, 182),
    "b": FISH_BACK_RAW,
    "a": FISH_BELLY_RAW,
    # Roasted fish (browned with dark grill marks).
    "r": FISH_MID_ROAST,
    "R": FISH_LIGHT_ROAST,
    "q": FISH_DARK_ROAST,
    # Salted fish (dry split pale with crisp salt crystals).
    "s": FISH_FLESH_SALT,
    "S": (232, 224, 206),
    "t": FISH_DRY_SALT,
    "*": SALT_CRYSTAL,
    # Fishing rod (bent stick, flax cord, bone hook).
    "p": ROD_WOOD_MID,
    "P": ROD_WOOD_LIGHT,
    "u": ROD_WOOD_DARK,
    "n": (214, 206, 188),
    "o": (232, 226, 206),
    "e": (32, 28, 24),
}

ECOLOGY_ICON_SPRITES: dict[str, Sprite] = {
    # Chunk of golden hexagonal honeycomb with dark hollow cells.
    "honeycomb": (
        2,
        3,
        [
            "   WWHHWW",
            "  WchHhcHW",
            " WhcHhcHhcW",
            " WcHhGcHcHW",
            " wHhHcHhHcw",
            " wchHhHcHdw",
            "  vHcdHcHv",
            "   vddddv",
        ],
    ),
    # Smooth glistening rounded golden honey dollop resting on a forest green leaf.
    "honey": (
        2,
        2,
        [
            "    HHh",
            "   HGHhh",
            "  HHhHHhd",
            "  hHHHHhd",
            "  dhhhddd",
            " kLLLLLLlk",
            "kLLlLLlLLlk",
            " kllLLlllk",
            "  kkllkkk",
            "    kkk",
        ],
    ),
    # Moulded pale yellow beeswax cake resting slightly angled.
    "beeswax": (
        2,
        4,
        [
            "   WWWWWW",
            "  WWWWWwWW",
            " WWWWWWWwwv",
            " wWWwWWWWvv",
            " vwwwwwwwvv",
            " vwwwwwwwv",
            "  vvvvvvv",
        ],
    ),
    # Whole silver-olive river fish in crisp side profile with connected forked tail.
    "raw_fish": (
        1,
        4,
        [
            "       bb",
            "     bbbbbb  b",
            "   bbbFFFFFbbb",
            "  beFFFFFFfFbb",
            " bFFfFffFffffb",
            "  aFffFFFfaabb",
            "   aaaaaaaa  b",
            "     aaaa",
        ],
    ),
    # Browned roasted river fish with dark char grill marks across its flank.
    "roasted_fish": (
        1,
        4,
        [
            "       qq",
            "     qqrrqq  q",
            "   qqRrqrRrqqq",
            "  qerRrqrRrRqq",
            " qrRrqrqrqrRrq",
            "  RrrqRrRrrqqq",
            "   RRRRqqRR  q",
            "     qqqq",
        ],
    ),
    # Split dried pale salted fish dusted with crisp blue-white salt crystals.
    "salted_fish": (
        1,
        4,
        [
            "       tt",
            "     ttSS*t  t",
            "   tSS*SS*SStt",
            "  teS*SSS*Sstt",
            " tSSs*SsS*sstt",
            "  sS*ssSS*s*tt",
            "   s*ssSSss  t",
            "     tttt",
        ],
    ),
    # Bent hazel fishing rod arching forward with taut cord line and J-shaped bone hook.
    "fishing_rod": (
        1,
        1,
        [
            "         PPpp",
            "        Pp  un",
            "       Pp    n",
            "      Pp     n",
            "     Pp      n",
            "    Pp       n",
            "   Pp        n",
            "  Pp         n",
            "  p          n",
            " u          on",
            " u         o o",
            "u          oo",
        ],
    ),
}


# ---------------------------------------------------------------------------
# 6. UI Trait Star Icons (24x24, binary alpha, matching assets/ui style)
# ---------------------------------------------------------------------------


class EcologyUiPainter:
    """Paint 24x24 binary-alpha UI star badges for genetic animal trait display."""

    @staticmethod
    def _star_mask(size: int, outer_r: float, inner_r: float) -> list[list[bool]]:
        """Rasterize a crisp 5-pointed star polygon centered in a square grid."""
        cx, cy = (size - 1) / 2.0, (size - 1) / 2.0 + 0.5
        verts: list[tuple[float, float]] = []
        for i in range(10):
            angle = -math.pi / 2.0 + i * (math.pi / 5.0)
            r = outer_r if i % 2 == 0 else inner_r
            verts.append((cx + math.cos(angle) * r, cy + math.sin(angle) * r))

        mask = [[False] * size for _ in range(size)]
        for y in range(size):
            for x in range(size):
                px, py = x + 0.5, y + 0.5
                inside = False
                j = len(verts) - 1
                for i in range(len(verts)):
                    xi, yi = verts[i]
                    xj, yj = verts[j]
                    if ((yi > py) != (yj > py)) and (
                        px < (xj - xi) * (py - yi) / (yj - yi) + xi
                    ):
                        inside = not inside
                    j = i
                mask[y][x] = inside
        return mask

    @classmethod
    def _edge_pixels(cls, mask: list[list[bool]]) -> set[tuple[int, int]]:
        """Return 4-connected border coordinates inside the star mask."""
        size = len(mask)
        edges: set[tuple[int, int]] = set()
        for y in range(size):
            for x in range(size):
                if not mask[y][x]:
                    continue
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                    nx, ny = x + dx, y + dy
                    if not (0 <= nx < size and 0 <= ny < size) or not mask[ny][nx]:
                        edges.add((x, y))
                        break
        return edges

    @classmethod
    def trait_star(cls, _rng: random.Random) -> Grid:
        """Paint a muted gold filled 24x24 star with crisp binary alpha and bevel shading."""
        mask = cls._star_mask(UI_STAR_SIZE, outer_r=9.6, inner_r=4.2)
        edges = cls._edge_pixels(mask)
        rows: Grid = [[(0, 0, 0, 0)] * UI_STAR_SIZE for _ in range(UI_STAR_SIZE)]
        for y in range(UI_STAR_SIZE):
            for x in range(UI_STAR_SIZE):
                if not mask[y][x]:
                    continue
                if (x, y) in edges:
                    rgb = STAR_OUTLINE_FILL
                elif y < 11 and x < 13:
                    rgb = STAR_GOLD_LIGHT
                elif y > 13 or x > 14:
                    rgb = STAR_GOLD_DARK
                else:
                    rgb = STAR_GOLD_MID
                rows[y][x] = (*rgb, OPAQUE)
        return rows

    @classmethod
    def trait_star_empty(cls, _rng: random.Random) -> Grid:
        """Paint a dim outlined 24x24 empty star with crisp binary alpha."""
        mask = cls._star_mask(UI_STAR_SIZE, outer_r=9.6, inner_r=4.2)
        edges = cls._edge_pixels(mask)
        rows: Grid = [[(0, 0, 0, 0)] * UI_STAR_SIZE for _ in range(UI_STAR_SIZE)]
        for y in range(UI_STAR_SIZE):
            for x in range(UI_STAR_SIZE):
                if (x, y) in edges:
                    rows[y][x] = (*STAR_EMPTY_EDGE, OPAQUE)
                elif mask[y][x]:
                    # Leave interior mostly transparent except a faint inner rim hint for readability.
                    near_edge = any(
                        (x + dx, y + dy) in edges
                        for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))
                    )
                    if near_edge:
                        rows[y][x] = (*STAR_EMPTY_INNER, OPAQUE)
        return rows


# ---------------------------------------------------------------------------
# 7. Public entry point for tools/generate.py
# ---------------------------------------------------------------------------


def build(out: Output) -> None:
    """Emit brown bear model/coats, beekeeping/dummy blocks, fishing items/icons, and UI stars."""
    out.animal(*build_bear())

    out.paint(
        f"{TEXTURES}/block",
        "ecology_block",
        {
            "skep_straw": EcologyBlockPainter.skep_straw,
            "skep_top": EcologyBlockPainter.skep_top,
            "skep_door": EcologyBlockPainter.skep_door,
            "skep_door_bees": EcologyBlockPainter.skep_door_bees,
            "skep_door_honey": EcologyBlockPainter.skep_door_honey,
            "wild_hive": EcologyBlockPainter.wild_hive,
            "wild_hive_hole": EcologyBlockPainter.wild_hive_hole,
            "wild_hive_comb": EcologyBlockPainter.wild_hive_comb,
            "dummy_sack": EcologyBlockPainter.dummy_sack,
            "dummy_straw": EcologyBlockPainter.dummy_straw,
        },
    )

    out.paint(
        f"{TEXTURES}/item3d",
        "ecology_item3d",
        {
            "honeycomb": EcologyItemPainter.honeycomb,
            "honey": EcologyItemPainter.honey,
            "beeswax": EcologyItemPainter.beeswax,
            "fish_raw_side": EcologyItemPainter.fish_raw_side,
            "fish_roasted_side": EcologyItemPainter.fish_roasted_side,
            "fish_salted_side": EcologyItemPainter.fish_salted_side,
            "rod_wood": EcologyItemPainter.rod_wood,
        },
    )

    out.icons(ECOLOGY_ICON_SPRITES, ECOLOGY_ICON_PALETTE)

    out.paint(
        "ui",
        "ecology_ui",
        {
            "trait_star": EcologyUiPainter.trait_star,
            "trait_star_empty": EcologyUiPainter.trait_star_empty,
        },
    )
