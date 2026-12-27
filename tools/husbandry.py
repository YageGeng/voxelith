"""Generate husbandry animal models, coats, blocks, icons, item3d textures, armour skin, and UI slot.

Every texture and model is seeded deterministically by its logical name so repeated runs
of `tools/generate.py` produce byte-identical outputs.
"""

from __future__ import annotations

import json
import math
import random
from collections.abc import Callable
from typing import Any

from common import PACK, RGB, TEXTURES, Grid, Output, Sprite
from hunting import (
    CoatPainter,
    CoatPalette,
    _clip_seconds,
    _clip_stride,
    _compile_species,
    _make_box,
    _make_part,
)
from texgen import (
    SIZE,
    blank_canvas,
    blend_rgb,
    encode,
    paint_pixel,
    paint_wrap,
    periodic_field,
    shift,
)
from warm import SKIN_SIZE, WarmUiPainter, _blank_canvas, _face_rect, _set_px

# ---------------------------------------------------------------------------
# 1. Shared constants and husbandry coat painter
# ---------------------------------------------------------------------------

# Square sheet resolution for all three quadrupeds (plenty of room for crisp wool/horns/stripes).
ANIMAL_SHEET_SIZE = 128

# Fresh water calm blue-grey tone matched to assets/content/base/colormaps/water.json (temperate).
WATER_CALM_DARK: RGB = (58, 92, 96)
WATER_CALM_MID: RGB = (74, 114, 116)
WATER_CALM_LIGHT: RGB = (102, 142, 142)

# Hewn timber tones matched to oil_press_wood.png and trap_wood_frame.png.
TIMBER_DARK: RGB = (82, 54, 30)
TIMBER_MID: RGB = (122, 84, 48)
TIMBER_LIGHT: RGB = (158, 114, 68)
TIMBER_HEART: RGB = (178, 134, 84)

# Cord lashing tones for rope, wooden shield rim, and wooden cuirass bindings.
CORD_DARK: RGB = (92, 72, 46)
CORD_MID: RGB = (144, 118, 76)
CORD_LIGHT: RGB = (186, 160, 108)

# Terracotta bowl palette reused from tools/farming.py so milk_bowl matches bowl.png.
BOWL_DARK: RGB = (82, 46, 28)
BOWL_SHADE: RGB = (124, 69, 40)
BOWL_MID: RGB = (176, 103, 57)
BOWL_LIGHT: RGB = (208, 136, 78)

# Egg and milk palettes.
EGG_CREAM: RGB = (232, 224, 206)
EGG_SHADE: RGB = (206, 194, 170)
EGG_SPECK: RGB = (174, 152, 126)
MILK_HI: RGB = (246, 244, 236)
MILK_MID: RGB = (232, 228, 214)
MILK_SHADE: RGB = (208, 202, 186)


class HusbandryCoatPainter(CoatPainter):
    """Extend hunting.CoatPainter with wool fleece, horns, dorsal stripe, beard, udder, and bull tones."""

    def __init__(self, size: int, palette: CoatPalette, seed: str) -> None:
        """Initialize a canvas using the shared CoatPalette and deterministic RNG."""
        super().__init__(size, palette, seed)

    def _sample_face_px(
        self, style: str, face: str, lx: int, ly: int, fw: int, fh: int
    ) -> RGB:
        """Sample specialized husbandry coat/horn/udder styles before falling back to CoatPainter."""
        t = ly / max(1, fh - 1)

        if style == "fleece":
            # Bulky shaggy primitive cream-to-brown curled wool tufts.
            tuft_a = ((lx * 31 + (ly // 2) * 19 + (lx // 2) * 7) % 13) / 12.0
            tuft_b = ((lx * 13 + ly * 29) % 11) / 10.0
            wool = blend_rgb(self.pal.flank, self.pal.tail_light, 0.32 + 0.55 * tuft_a)
            if tuft_b < 0.28:
                wool = blend_rgb(wool, self.pal.dorsal, 0.42)
            # Slight warm shadow toward lower fleece edge and darker brown tips on back.
            if face == "bottom":
                wool = blend_rgb(wool, self.pal.mid, 0.48)
            elif face == "top":
                wool = blend_rgb(wool, self.pal.flank, 0.32)
            elif face in {"pos_x", "neg_x", "front", "back"} and t > 0.72:
                wool = blend_rgb(wool, self.pal.mid, (t - 0.72) / 0.28 * 0.55)
            return shift(wool, self.rng.randint(-8, 8))

        if style == "stripe_body":
            # Lean goat body with crisp dark dorsal spine stripe and pale belly.
            if face == "top":
                center = (fw - 1) / 2.0
                if abs(lx - center) <= 0.85:
                    return shift(self.pal.dark, self.rng.randint(-6, 6))
                base = blend_rgb(self.pal.dorsal, self.pal.mid, 0.55)
                return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=9)
            if face == "bottom":
                return self._fur_tone(
                    self.pal.belly, lx, ly, fw, fh, vertical=True, variation=7
                )
            if face in {"front", "back"}:
                if ly <= 1 and abs(lx - (fw - 1) / 2.0) <= 0.85:
                    return shift(self.pal.dark, self.rng.randint(-5, 5))
                base = blend_rgb(self.pal.dorsal, self.pal.belly, t * 0.82)
                return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=8)
            # Side flanks: countershaded grey-brown dipping into noticeably pale belly.
            if t < 0.22:
                base = blend_rgb(self.pal.dorsal, self.pal.mid, t / 0.22)
            elif t < 0.65:
                base = blend_rgb(self.pal.mid, self.pal.flank, (t - 0.22) / 0.43)
            else:
                base = blend_rgb(self.pal.flank, self.pal.belly, (t - 0.65) / 0.35)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=False, variation=9)

        if style == "bull_neck":
            # Heavy dark charcoal-brown crest and muscular neck specific to aurochs bulls.
            dark_bull = blend_rgb(self.pal.dark, (34, 24, 18), 0.56)
            base = blend_rgb(dark_bull, self.pal.dorsal, 0.22 * t)
            if face == "top":
                base = blend_rgb(dark_bull, (28, 20, 16), 0.35)
            return self._fur_tone(
                base, lx, ly, fw, fh, vertical=True, variation=10, dappled=True
            )

        if style == "muzzle_cow":
            # Broad dark bovine nose framed by a pale aurochs muzzle ring.
            if face == "front":
                border = lx == 0 or lx == fw - 1 or ly == 0 or ly == fh - 1
                base = self.pal.tail_light if border else self.pal.dark
                return shift(base, self.rng.randint(-5, 5))
            if face in {"pos_x", "neg_x", "top", "bottom"}:
                ring = (
                    (face in {"pos_x", "neg_x"} and lx in (0, fw - 1))
                    or (face == "top" and ly == fh - 1)
                    or (face == "bottom" and ly == 0)
                )
                base = self.pal.tail_light if ring else self.pal.muzzle
                return self._fur_tone(base, lx, ly, fw, fh, vertical=False, variation=6)
            return self._fur_tone(
                self.pal.muzzle, lx, ly, fw, fh, vertical=False, variation=5
            )

        if style == "horn_sheep":
            # Thick ridged amber-taupe curled ram horn.
            ridge = 12 if (lx + ly) % 2 == 0 else -10
            base = blend_rgb((128, 108, 82), (176, 152, 118), 0.45 + 0.3 * (1.0 - t))
            return shift(base, ridge + self.rng.randint(-5, 5))

        if style == "horn_goat":
            # Dark slate-charcoal swept-back ridged goat horn.
            ridge = 10 if ly % 2 == 0 else -8
            base = blend_rgb((56, 52, 48), (94, 86, 76), 0.35 + 0.35 * (1.0 - t))
            return shift(base, ridge + self.rng.randint(-5, 5))

        if style == "horn_cow":
            # Classic aurochs pale bone horn with dark charcoal tip at the front end.
            tip_t = (1.0 - ly / max(1, fh - 1)) if face in {"top", "bottom"} else 0.0
            if face in {"pos_x", "neg_x"}:
                tip_t = (
                    lx / max(1, fw - 1)
                    if face == "neg_x"
                    else 1.0 - lx / max(1, fw - 1)
                )
            elif face == "front":
                tip_t = 0.92
            base = blend_rgb((218, 206, 182), (50, 44, 40), max(0.0, tip_t - 0.35))
            return shift(base, self.rng.randint(-6, 6))

        if style == "beard":
            # Coarse hanging chin beard darker at tip.
            base = blend_rgb(self.pal.mid, self.pal.dark, 0.35 + 0.45 * t)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=10)

        if style == "udder":
            # Muted warm dusty-pink bovine/caprine udder (never cartoon bright pink).
            base = blend_rgb((188, 148, 134), (160, 120, 108), t * 0.5)
            return shift(base, self.rng.randint(-5, 5))

        if style == "tail_tuft":
            # Bushy dark switch at the bottom of a cow's long tail.
            base = blend_rgb(self.pal.dark, (36, 26, 22), 0.4 + 0.35 * t)
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=10)

        return super()._sample_face_px(style, face, lx, ly, fw, fh)

    def _apply_details(
        self,
        rects: dict[str, tuple[int, int, int, int]],
        w: int,
        h: int,
        d: int,
        style: str,
    ) -> None:
        """Apply species-appropriate nostrils/muzzle details on cow muzzles and standard eyes."""
        if style == "muzzle_cow":
            fx, fy, fw, fh = rects["front"]
            if fw >= 4 and fh >= 3:
                # Pale muzzle ring around broad dark nose with twin dark nostrils.
                self._px(fx + 1, fy + 1, self.pal.nose)
                self._px(fx + fw - 2, fy + 1, self.pal.nose)
                self._px(fx + 1, fy + 2, shift(self.pal.dark, -10))
                self._px(fx + 2, fy + 2, shift(self.pal.dark, -10))
            return
        super()._apply_details(rects, w, h, d, style)


# ---------------------------------------------------------------------------
# 2. Three husbandry species: sheep, goat, cow
# ---------------------------------------------------------------------------


def build_sheep() -> tuple[dict[str, Any], Grid, Grid | None]:
    """Primitive Soay/mouflon fleece sheep: bulky inflated wool, slim dark face, curled ram horns."""
    # Hull: 0.85 wide (13.6 px) x 1.1 high (17.6 px). Feet strictly at y=0.
    parts = [
        _make_part(
            "body",
            (0, 10.0, 0.5),
            [_make_box((-3.0, -2.5, -5.0), (6, 5, 10), style="body")],
        ),
        _make_part(
            "fleece",
            (0, 0.0, 0.0),
            [
                # Inflated shaggy wool coat over torso; omitted on smooth long-legged lambs.
                _make_box((-3.0, -2.5, -5.0), (6, 5, 10), inflate=1.05, style="fleece"),
                # Softened wool ruff framing the front shoulder transition into the slim neck.
                _make_box((-2.5, -1.6, -5.0), (5, 4, 3), inflate=0.62, style="fleece"),
            ],
            parent="body",
            only="adult",
        ),
        _make_part(
            "tail",
            (0, 1.2, 4.9),
            [_make_box((-1.0, -3.2, -0.4), (2, 3, 1), inflate=0.1, style="tail")],
            parent="body",
            rotation=(-20, 0, 0),
        ),
        _make_part(
            "udder",
            (0, -3.1, 2.5),
            [_make_box((-1.2, -1.0, -1.2), (2, 1, 2), inflate=0.08, style="udder")],
            parent="body",
            only="female",
        ),
        _make_part(
            "neck",
            (0, 1.2, -4.4),
            [_make_box((-1.5, -1.8, -1.7), (3, 6, 3), style="neck")],
            parent="body",
            rotation=(-28, 0, 0),
        ),
        _make_part(
            "head",
            (0, 3.8, -0.4),
            [_make_box((-1.5, -1.5, -3.2), (3, 3, 4), inflate=0.18, style="head")],
            parent="neck",
            rotation=(28, 0, 0),
        ),
        _make_part(
            "muzzle",
            (0, -0.4, -3.1),
            [_make_box((-1.0, -0.9, -2.0), (2, 2, 2), inflate=-0.05, style="muzzle")],
            parent="head",
        ),
        _make_part(
            "ear_l",
            (-1.6, 0.7, -0.4),
            [_make_box((-0.5, -2.8, -0.8), (1, 3, 2), style="ear")],
            parent="head",
            rotation=(8, 0, -54),
        ),
        _make_part(
            "ear_r",
            (1.6, 0.7, -0.4),
            [_make_box((-0.5, -2.8, -0.8), (1, 3, 2), style="ear")],
            parent="head",
            rotation=(8, 0, 54),
        ),
        _make_part(
            "horn_l",
            (-1.5, 1.2, -0.2),
            [
                # Thick curled spiral ram horn sweeping back, down behind ear, and forward.
                _make_box(
                    (-1.6, -0.5, -0.5), (2, 2, 3), inflate=0.05, style="horn_sheep"
                ),
                _make_box((-2.4, -2.8, 1.3), (2, 3, 2), style="horn_sheep"),
                _make_box(
                    (-2.6, -3.0, -1.0), (1, 2, 3), inflate=0.05, style="horn_sheep"
                ),
            ],
            parent="head",
            rotation=(14, 0, 6),
            only="male",
        ),
        _make_part(
            "horn_r",
            (1.5, 1.2, -0.2),
            [
                _make_box(
                    (-0.4, -0.5, -0.5), (2, 2, 3), inflate=0.05, style="horn_sheep"
                ),
                _make_box((0.4, -2.8, 1.3), (2, 3, 2), style="horn_sheep"),
                _make_box(
                    (1.6, -3.0, -1.0), (1, 2, 3), inflate=0.05, style="horn_sheep"
                ),
            ],
            parent="head",
            rotation=(14, 0, -6),
            only="male",
        ),
        # Four thin dark legs: body y=10.0, hip y=-2.3 (7.7), knee y=-3.6 (4.1), hoof y=-4.0 -0.1 (0.0).
        _make_part(
            "leg_fl",
            (-2.1, -2.3, -3.5),
            [
                _make_box(
                    (-1.0, -3.7, -1.0), (2, 4, 2), inflate=-0.12, style="leg_upper"
                )
            ],
            parent="body",
        ),
        _make_part(
            "shin_fl",
            (0.0, -3.6, 0.0),
            [_make_box((-0.5, -4.0, -0.5), (1, 4, 1), inflate=0.1, style="leg_lower")],
            parent="leg_fl",
        ),
        _make_part(
            "leg_fr",
            (2.1, -2.3, -3.5),
            [
                _make_box(
                    (-1.0, -3.7, -1.0), (2, 4, 2), inflate=-0.12, style="leg_upper"
                )
            ],
            parent="body",
        ),
        _make_part(
            "shin_fr",
            (0.0, -3.6, 0.0),
            [_make_box((-0.5, -4.0, -0.5), (1, 4, 1), inflate=0.1, style="leg_lower")],
            parent="leg_fr",
        ),
        _make_part(
            "leg_bl",
            (-2.1, -2.3, 3.6),
            [
                _make_box(
                    (-1.0, -3.7, -1.0), (2, 4, 2), inflate=-0.12, style="leg_upper"
                )
            ],
            parent="body",
        ),
        _make_part(
            "shin_bl",
            (0.0, -3.6, 0.0),
            [_make_box((-0.5, -4.0, -0.5), (1, 4, 1), inflate=0.1, style="leg_lower")],
            parent="leg_bl",
        ),
        _make_part(
            "leg_br",
            (2.1, -2.3, 3.6),
            [
                _make_box(
                    (-1.0, -3.7, -1.0), (2, 4, 2), inflate=-0.12, style="leg_upper"
                )
            ],
            parent="body",
        ),
        _make_part(
            "shin_br",
            (0.0, -3.6, 0.0),
            [_make_box((-0.5, -4.0, -0.5), (1, 4, 1), inflate=0.1, style="leg_lower")],
            parent="leg_br",
        ),
    ]
    # 24 boxes exact: 1+2+1+1+1+1+1+2+6+8 = 24.
    clips = {
        "idle": _clip_seconds(
            3.6,
            True,
            {
                "body": {
                    "position": [[0, [0, 0, 0]], [0.5, [0, 0.15, 0]], [1, [0, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.35, [4, 9, 0]],
                        [0.7, [2, -7, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "ear_l": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.4, [0, 0, -8]],
                        [0.55, [0, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "ear_r": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.65, [0, 0, 8]],
                        [0.8, [0, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "tail": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [0, 0, 8]],
                        [0.5, [0, 0, -8]],
                        [0.75, [0, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
            },
        ),
        "walk": _clip_stride(
            1.4,
            True,
            {
                "leg_fl": {
                    "rotation": [[0, [-20, 0, 0]], [0.5, [22, 0, 0]], [1, [-20, 0, 0]]]
                },
                "leg_br": {
                    "rotation": [[0, [-20, 0, 0]], [0.5, [22, 0, 0]], [1, [-20, 0, 0]]]
                },
                "leg_fr": {
                    "rotation": [[0, [22, 0, 0]], [0.5, [-20, 0, 0]], [1, [22, 0, 0]]]
                },
                "leg_bl": {
                    "rotation": [[0, [22, 0, 0]], [0.5, [-20, 0, 0]], [1, [22, 0, 0]]]
                },
                "shin_fl": {
                    "rotation": [
                        [0, [-6, 0, 0]],
                        [0.25, [-22, 0, 0]],
                        [0.5, [-4, 0, 0]],
                        [1, [-6, 0, 0]],
                    ]
                },
                "shin_fr": {
                    "rotation": [
                        [0, [-4, 0, 0]],
                        [0.5, [-6, 0, 0]],
                        [0.75, [-22, 0, 0]],
                        [1, [-4, 0, 0]],
                    ]
                },
                "body": {
                    "position": [
                        [0, [0, -0.28, 0]],
                        [0.25, [0, 0.05, 0]],
                        [0.5, [0, -0.28, 0]],
                        [0.75, [0, 0.05, 0]],
                        [1, [0, -0.28, 0]],
                    ]
                },
                "neck": {
                    "rotation": [[0, [-3, 0, 0]], [0.5, [3, 0, 0]], [1, [-3, 0, 0]]]
                },
            },
        ),
        "run": _clip_stride(
            2.4,
            True,
            {
                "body": {
                    "position": [
                        [0, [0, 0.2, 0]],
                        [0.42, [0, 2.0, 0]],
                        [0.85, [0, 0.0, 0]],
                        [1, [0, 0.2, 0]],
                    ],
                    "rotation": [[0, [8, 0, 0]], [0.45, [-8, 0, 0]], [1, [8, 0, 0]]],
                },
                "leg_fl": {
                    "rotation": [[0, [-44, 0, 0]], [0.5, [38, 0, 0]], [1, [-44, 0, 0]]]
                },
                "leg_fr": {
                    "rotation": [[0, [-38, 0, 0]], [0.5, [42, 0, 0]], [1, [-38, 0, 0]]]
                },
                "leg_bl": {
                    "rotation": [[0, [42, 0, 0]], [0.5, [-38, 0, 0]], [1, [42, 0, 0]]]
                },
                "leg_br": {
                    "rotation": [[0, [38, 0, 0]], [0.5, [-42, 0, 0]], [1, [38, 0, 0]]]
                },
                "neck": {
                    "rotation": [[0, [-16, 0, 0]], [0.5, [-24, 0, 0]], [1, [-16, 0, 0]]]
                },
            },
        ),
        "graze": _clip_seconds(
            2.6,
            True,
            {
                "body": {
                    "position": [[0, [0, 0.35, 0]], [1, [0, 0.35, 0]]],
                    "rotation": [[0, [-6, 0, 0]], [1, [-6, 0, 0]]],
                },
                "leg_fl": {"rotation": [[0, [6, 0, 0]], [1, [6, 0, 0]]]},
                "leg_fr": {"rotation": [[0, [6, 0, 0]], [1, [6, 0, 0]]]},
                "leg_bl": {"rotation": [[0, [6, 0, 0]], [1, [6, 0, 0]]]},
                "leg_br": {"rotation": [[0, [6, 0, 0]], [1, [6, 0, 0]]]},
                "neck": {
                    "rotation": [[0, [-64, 0, 0]], [0.5, [-70, 0, 0]], [1, [-64, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [16, 0, 0]],
                        [0.35, [8, 8, 0]],
                        [0.7, [10, -8, 0]],
                        [1, [16, 0, 0]],
                    ]
                },
            },
        ),
        "alert": _clip_seconds(
            2.2,
            True,
            {
                "neck": {"rotation": [[0, [18, 0, 0]], [1, [18, 0, 0]]]},
                "head": {
                    "rotation": [
                        [0, [-10, 0, 0]],
                        [0.5, [-10, 10, 0]],
                        [1, [-10, 0, 0]],
                    ]
                },
                "ear_l": {"rotation": [[0, [0, 0, -14]], [1, [0, 0, -14]]]},
                "ear_r": {"rotation": [[0, [0, 0, 14]], [1, [0, 0, 14]]]},
            },
        ),
        "attack": _clip_seconds(
            0.55,
            False,
            {
                # Head-butt lunge: crouch back briefly, dip horns forward, snap through.
                "body": {
                    "position": [
                        [0, [0, 0, 0]],
                        [0.25, [0, 0.35, 1.0]],
                        [0.55, [0, 0.65, -3.2]],
                        [1, [0, 0, 0]],
                    ],
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [6, 0, 0]],
                        [0.55, [-12, 0, 0]],
                        [1, [0, 0, 0]],
                    ],
                },
                "neck": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [10, 0, 0]],
                        [0.55, [-46, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [-10, 0, 0]],
                        [0.55, [-26, 0, 0]],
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
                        [0.6, [0, -5.84, 0]],
                        [1, [0, -5.84, 0]],
                    ],
                },
                "neck": {"rotation": [[0, [0, 0, 0]], [1, [-24, 0, 0]]]},
                "leg_fl": {"rotation": [[0, [0, 0, 0]], [1, [-18, 0, 0]]]},
                "leg_bl": {"rotation": [[0, [0, 0, 0]], [1, [20, 0, 0]]]},
            },
        ),
        "held": _clip_seconds(
            3.2,
            True,
            {
                # Calm lying rest pose with legs folded beneath the body.
                "body": {
                    "position": [
                        [0, [0, -5.0, 0]],
                        [0.5, [0, -4.85, 0]],
                        [1, [0, -5.0, 0]],
                    ]
                },
                "neck": {
                    "rotation": [[0, [8, 0, 0]], [0.5, [5, 0, 0]], [1, [8, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [-6, 8, 0]],
                        [0.5, [-8, -6, 0]],
                        [1, [-6, 8, 0]],
                    ]
                },
                "leg_fl": {"rotation": [[0, [84, 0, 0]], [1, [84, 0, 0]]]},
                "shin_fl": {"rotation": [[0, [-152, 0, 0]], [1, [-152, 0, 0]]]},
                "leg_fr": {"rotation": [[0, [84, 0, 0]], [1, [84, 0, 0]]]},
                "shin_fr": {"rotation": [[0, [-152, 0, 0]], [1, [-152, 0, 0]]]},
                "leg_bl": {"rotation": [[0, [80, 0, 0]], [1, [80, 0, 0]]]},
                "shin_bl": {"rotation": [[0, [-148, 0, 0]], [1, [-148, 0, 0]]]},
                "leg_br": {"rotation": [[0, [80, 0, 0]], [1, [80, 0, 0]]]},
                "shin_br": {"rotation": [[0, [-148, 0, 0]], [1, [-148, 0, 0]]]},
            },
        ),
    }
    # Primitive Soay/mouflon: dark brown face/legs, shaggy cream-to-brown fleece coat.
    adult_pal = CoatPalette(
        dorsal=(120, 96, 72),
        mid=(112, 86, 62),
        flank=(172, 152, 122),
        belly=(198, 182, 154),
        dark=(66, 50, 38),
        accent=(84, 64, 48),
        muzzle=(96, 74, 56),
        nose=(46, 36, 30),
        inner_ear=(146, 108, 96),
        hoof=(36, 30, 26),
        tail_light=(216, 204, 178),
    )
    # Lamb: lighter smooth wool-less coat with pale cream-buff flanks.
    young_pal = CoatPalette(
        dorsal=(186, 168, 138),
        mid=(206, 192, 166),
        flank=(218, 206, 184),
        belly=(232, 224, 206),
        dark=(122, 102, 80),
        accent=(146, 124, 98),
        muzzle=(156, 136, 112),
        nose=(74, 58, 48),
        inner_ear=(188, 148, 136),
        hoof=(58, 48, 42),
        tail_light=(234, 226, 208),
    )
    return _compile_species(
        "sheep",
        ANIMAL_SHEET_SIZE,
        0.62,
        parts,
        clips,
        adult_pal,
        young_pal,
        HusbandryCoatPainter,
    )


def build_goat() -> tuple[dict[str, Any], Grid, Grid | None]:
    """Lean primitive goat: grey-brown coat, dark dorsal stripe, pale belly, beard, upright tail."""
    # Hull: 0.75 wide (12.0 px) x 1.1 high (17.6 px). Feet strictly at y=0.
    parts = [
        _make_part(
            "body",
            (0, 9.8, 0.3),
            [_make_box((-2.5, -2.4, -4.8), (5, 5, 10), style="stripe_body")],
        ),
        _make_part(
            "tail",
            (0, 2.1, 4.9),
            [_make_box((-0.6, 0.0, -0.5), (1, 3, 1), inflate=0.1, style="tail")],
            parent="body",
            rotation=(24, 0, 0),
        ),
        _make_part(
            "udder",
            (0, -2.5, 2.2),
            [_make_box((-1.0, -1.0, -1.0), (2, 1, 2), inflate=0.05, style="udder")],
            parent="body",
            only="female",
        ),
        _make_part(
            "neck",
            (0, 1.4, -3.9),
            [_make_box((-1.4, -1.8, -1.6), (3, 7, 3), inflate=-0.1, style="neck")],
            parent="body",
            rotation=(-20, 0, 0),
        ),
        _make_part(
            "head",
            (0, 5.1, -0.3),
            [_make_box((-1.5, -1.5, -3.2), (3, 3, 4), inflate=0.1, style="head")],
            parent="neck",
            rotation=(20, 0, 0),
        ),
        _make_part(
            "muzzle",
            (0, -0.5, -3.1),
            [_make_box((-1.0, -0.8, -2.2), (2, 2, 2), inflate=-0.05, style="muzzle")],
            parent="head",
        ),
        _make_part(
            "beard",
            (0, -1.2, -3.4),
            [_make_box((-0.5, -2.4, -0.5), (1, 3, 1), inflate=0.06, style="beard")],
            parent="head",
            rotation=(-6, 0, 0),
            only="adult",
        ),
        _make_part(
            "ear_l",
            (-1.5, 0.7, -0.5),
            [_make_box((-2.4, -0.4, -0.6), (3, 1, 1), style="ear")],
            parent="head",
            rotation=(6, -10, 16),
        ),
        _make_part(
            "ear_r",
            (1.5, 0.7, -0.5),
            [_make_box((-0.6, -0.4, -0.6), (3, 1, 1), style="ear")],
            parent="head",
            rotation=(6, 10, -16),
        ),
        _make_part(
            "horns_female",
            (0, 1.5, -0.4),
            [
                _make_box((-1.2, 0.0, -0.5), (1, 3, 1), style="horn_goat"),
                _make_box((0.2, 0.0, -0.5), (1, 3, 1), style="horn_goat"),
            ],
            parent="head",
            rotation=(36, 0, 0),
            only="female",
        ),
        _make_part(
            "horn_male_l",
            (-0.9, 1.4, -0.2),
            [
                # Long swept-back scimitar horns: +X tilts +Y back toward +Z.
                _make_box(
                    (-0.5, 0.0, -0.6), (1, 4, 2), inflate=0.05, style="horn_goat"
                ),
                _make_box((-0.7, 3.2, 0.8), (1, 5, 1), style="horn_goat"),
            ],
            parent="head",
            rotation=(42, 0, 8),
            only="male",
        ),
        _make_part(
            "horn_male_r",
            (0.9, 1.4, -0.2),
            [
                _make_box(
                    (-0.5, 0.0, -0.6), (1, 4, 2), inflate=0.05, style="horn_goat"
                ),
                _make_box((-0.3, 3.2, 0.8), (1, 5, 1), style="horn_goat"),
            ],
            parent="head",
            rotation=(42, 0, -8),
            only="male",
        ),
        # Four agile lean legs: body y=9.8, hip y=-1.72 (8.08), knee y=-4.0 (4.08), hoof y=-4.0 -0.08 (0.0).
        _make_part(
            "leg_fl",
            (-1.8, -1.72, -3.4),
            [_make_box((-0.6, -4.0, -0.6), (1, 4, 1), inflate=0.22, style="leg_upper")],
            parent="body",
        ),
        _make_part(
            "shin_fl",
            (0.0, -4.0, 0.0),
            [_make_box((-0.5, -4.0, -0.5), (1, 4, 1), inflate=0.08, style="leg_lower")],
            parent="leg_fl",
        ),
        _make_part(
            "leg_fr",
            (1.8, -1.72, -3.4),
            [_make_box((-0.4, -4.0, -0.6), (1, 4, 1), inflate=0.22, style="leg_upper")],
            parent="body",
        ),
        _make_part(
            "shin_fr",
            (0.0, -4.0, 0.0),
            [_make_box((-0.5, -4.0, -0.5), (1, 4, 1), inflate=0.08, style="leg_lower")],
            parent="leg_fr",
        ),
        _make_part(
            "leg_bl",
            (-1.8, -1.72, 3.4),
            [_make_box((-0.6, -4.0, -0.6), (1, 4, 1), inflate=0.22, style="leg_upper")],
            parent="body",
        ),
        _make_part(
            "shin_bl",
            (0.0, -4.0, 0.0),
            [_make_box((-0.5, -4.0, -0.5), (1, 4, 1), inflate=0.08, style="leg_lower")],
            parent="leg_bl",
        ),
        _make_part(
            "leg_br",
            (1.8, -1.72, 3.4),
            [_make_box((-0.4, -4.0, -0.6), (1, 4, 1), inflate=0.22, style="leg_upper")],
            parent="body",
        ),
        _make_part(
            "shin_br",
            (0.0, -4.0, 0.0),
            [_make_box((-0.5, -4.0, -0.5), (1, 4, 1), inflate=0.08, style="leg_lower")],
            parent="leg_br",
        ),
    ]
    # 23 boxes total: 1+1+1+1+1+1+1+2+2+4+8 = 23 <= 24.
    clips = {
        "idle": _clip_seconds(
            3.2,
            True,
            {
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.3, [4, 12, 0]],
                        [0.65, [0, -10, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "neck": {
                    "rotation": [[0, [0, 0, 0]], [0.5, [-4, 0, 0]], [1, [0, 0, 0]]]
                },
                "tail": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.2, [0, 0, 14]],
                        [0.38, [0, 0, -14]],
                        [0.55, [0, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
            },
        ),
        "walk": _clip_stride(
            1.5,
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
                "shin_fl": {
                    "rotation": [
                        [0, [-6, 0, 0]],
                        [0.25, [-26, 0, 0]],
                        [0.5, [-4, 0, 0]],
                        [1, [-6, 0, 0]],
                    ]
                },
                "shin_fr": {
                    "rotation": [
                        [0, [-4, 0, 0]],
                        [0.5, [-6, 0, 0]],
                        [0.75, [-26, 0, 0]],
                        [1, [-4, 0, 0]],
                    ]
                },
                "body": {
                    "position": [
                        [0, [0, -0.32, 0]],
                        [0.25, [0, 0.05, 0]],
                        [0.5, [0, -0.32, 0]],
                        [0.75, [0, 0.05, 0]],
                        [1, [0, -0.32, 0]],
                    ]
                },
                "neck": {
                    "rotation": [[0, [-4, 0, 0]], [0.5, [4, 0, 0]], [1, [-4, 0, 0]]]
                },
            },
        ),
        "run": _clip_stride(
            2.6,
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
                "leg_fl": {
                    "rotation": [[0, [-48, 0, 0]], [0.5, [42, 0, 0]], [1, [-48, 0, 0]]]
                },
                "leg_fr": {
                    "rotation": [[0, [-42, 0, 0]], [0.5, [46, 0, 0]], [1, [-42, 0, 0]]]
                },
                "leg_bl": {
                    "rotation": [[0, [46, 0, 0]], [0.5, [-42, 0, 0]], [1, [46, 0, 0]]]
                },
                "leg_br": {
                    "rotation": [[0, [42, 0, 0]], [0.5, [-46, 0, 0]], [1, [42, 0, 0]]]
                },
                "neck": {
                    "rotation": [[0, [-18, 0, 0]], [0.5, [-26, 0, 0]], [1, [-18, 0, 0]]]
                },
            },
        ),
        "graze": _clip_seconds(
            2.4,
            True,
            {
                "body": {
                    "position": [[0, [0, 0.45, 0]], [1, [0, 0.45, 0]]],
                    "rotation": [[0, [-7, 0, 0]], [1, [-7, 0, 0]]],
                },
                "leg_fl": {"rotation": [[0, [7, 0, 0]], [1, [7, 0, 0]]]},
                "leg_fr": {"rotation": [[0, [7, 0, 0]], [1, [7, 0, 0]]]},
                "leg_bl": {"rotation": [[0, [7, 0, 0]], [1, [7, 0, 0]]]},
                "leg_br": {"rotation": [[0, [7, 0, 0]], [1, [7, 0, 0]]]},
                "neck": {
                    "rotation": [[0, [-68, 0, 0]], [0.5, [-74, 0, 0]], [1, [-68, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [14, 0, 0]],
                        [0.35, [6, 10, 0]],
                        [0.7, [8, -10, 0]],
                        [1, [14, 0, 0]],
                    ]
                },
            },
        ),
        "alert": _clip_seconds(
            2.0,
            True,
            {
                "neck": {"rotation": [[0, [20, 0, 0]], [1, [20, 0, 0]]]},
                "head": {
                    "rotation": [[0, [-8, 0, 0]], [0.5, [-8, 12, 0]], [1, [-8, 0, 0]]]
                },
                "tail": {"rotation": [[0, [-14, 0, 0]], [1, [-14, 0, 0]]]},
            },
        ),
        "attack": _clip_seconds(
            0.55,
            False,
            {
                "body": {
                    "position": [
                        [0, [0, 0, 0]],
                        [0.25, [0, 0.3, 1.0]],
                        [0.55, [0, 0.72, -3.4]],
                        [1, [0, 0, 0]],
                    ],
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [8, 0, 0]],
                        [0.55, [-14, 0, 0]],
                        [1, [0, 0, 0]],
                    ],
                },
                "neck": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [12, 0, 0]],
                        [0.55, [-48, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [-8, 0, 0]],
                        [0.55, [-28, 0, 0]],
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
                        [0.6, [0, -5.8, 0]],
                        [1, [0, -5.8, 0]],
                    ],
                },
                "neck": {"rotation": [[0, [0, 0, 0]], [1, [-26, 0, 0]]]},
                "leg_fl": {"rotation": [[0, [0, 0, 0]], [1, [-20, 0, 0]]]},
                "leg_bl": {"rotation": [[0, [0, 0, 0]], [1, [22, 0, 0]]]},
            },
        ),
        "held": _clip_seconds(
            3.0,
            True,
            {
                "body": {
                    "position": [
                        [0, [0, -5.24, 0]],
                        [0.5, [0, -5.1, 0]],
                        [1, [0, -5.24, 0]],
                    ]
                },
                "neck": {
                    "rotation": [[0, [6, 0, 0]], [0.5, [4, 0, 0]], [1, [6, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [-6, 10, 0]],
                        [0.5, [-8, -8, 0]],
                        [1, [-6, 10, 0]],
                    ]
                },
                "leg_fl": {"rotation": [[0, [84, 0, 0]], [1, [84, 0, 0]]]},
                "shin_fl": {"rotation": [[0, [-152, 0, 0]], [1, [-152, 0, 0]]]},
                "leg_fr": {"rotation": [[0, [84, 0, 0]], [1, [84, 0, 0]]]},
                "shin_fr": {"rotation": [[0, [-152, 0, 0]], [1, [-152, 0, 0]]]},
                "leg_bl": {"rotation": [[0, [80, 0, 0]], [1, [80, 0, 0]]]},
                "shin_bl": {"rotation": [[0, [-148, 0, 0]], [1, [-148, 0, 0]]]},
                "leg_br": {"rotation": [[0, [80, 0, 0]], [1, [80, 0, 0]]]},
                "shin_br": {"rotation": [[0, [-148, 0, 0]], [1, [-148, 0, 0]]]},
            },
        ),
    }
    # Primitive grey-brown wild goat with dark charcoal spine stripe and pale cream belly.
    adult_pal = CoatPalette(
        dorsal=(106, 94, 78),
        mid=(138, 124, 102),
        flank=(168, 154, 130),
        belly=(218, 210, 192),
        dark=(56, 48, 42),
        accent=(84, 72, 60),
        muzzle=(156, 144, 126),
        nose=(42, 36, 32),
        eye=(36, 30, 22),
        eye_glint=(236, 224, 186),
        inner_ear=(164, 128, 118),
        hoof=(36, 32, 28),
        tail_light=(214, 204, 184),
    )
    young_pal = CoatPalette(
        dorsal=(138, 124, 104),
        mid=(168, 154, 130),
        flank=(192, 178, 154),
        belly=(226, 220, 204),
        dark=(84, 72, 58),
        accent=(116, 102, 86),
        muzzle=(182, 168, 148),
        nose=(58, 48, 42),
        inner_ear=(180, 144, 134),
        hoof=(52, 46, 40),
        tail_light=(224, 216, 198),
    )
    return _compile_species(
        "goat",
        ANIMAL_SHEET_SIZE,
        0.58,
        parts,
        clips,
        adult_pal,
        young_pal,
        HusbandryCoatPainter,
    )


def build_cow() -> tuple[dict[str, Any], Grid, Grid | None]:
    """Primitive aurochs-like red-brown cow: heavy shoulders, pale muzzle ring, dark bull crest."""
    # Hull: 1.2 wide (19.2 px) x 1.5 high (24.0 px), length ~2 blocks (31 px).
    parts = [
        _make_part(
            "body",
            (0, 15.0, 2.0),
            [_make_box((-5.0, -4.5, -5.0), (10, 9, 13), style="body")],
        ),
        _make_part(
            "shoulder",
            (0, 0.8, -5.0),
            [_make_box((-5.5, -5.2, -7.0), (11, 10, 8), style="shoulder")],
            parent="body",
        ),
        _make_part(
            "bull_hump",
            (0, 2.2, -3.5),
            [
                # Dark muscular aurochs hump crest rising over the front shoulders.
                _make_box((-4.2, 0.0, -2.5), (8, 4, 8), inflate=0.2, style="bull_neck"),
            ],
            parent="shoulder",
            only="male",
        ),
        _make_part(
            "tail",
            (0, 3.0, 7.9),
            [_make_box((-0.6, -8.8, -0.5), (1, 9, 1), inflate=0.05, style="tail")],
            parent="body",
            rotation=(-10, 0, 0),
        ),
        _make_part(
            "tail_tuft",
            (0, -8.8, 0.0),
            [_make_box((-1.0, -3.4, -0.9), (2, 4, 2), style="tail_tuft")],
            parent="tail",
        ),
        _make_part(
            "udder",
            (0, -4.5, 4.4),
            [_make_box((-2.0, -1.5, -2.0), (4, 2, 4), inflate=-0.1, style="udder")],
            parent="body",
            only="female",
        ),
        _make_part(
            "neck",
            (0, 0.8, -6.4),
            [_make_box((-2.5, -2.5, -4.8), (5, 6, 7), style="neck")],
            parent="shoulder",
            rotation=(14, 0, 0),
        ),
        _make_part(
            "bull_neck",
            (0, 0.0, 0.0),
            [
                # Thick dark neck sheath that moves cleanly with the bull's neck during graze/attack.
                _make_box(
                    (-2.5, -2.5, -4.8), (5, 6, 7), inflate=0.52, style="bull_neck"
                ),
            ],
            parent="neck",
            only="male",
        ),
        _make_part(
            "head",
            (0, 2.6, -4.2),
            [_make_box((-3.0, -2.8, -5.2), (6, 6, 6), style="head")],
            parent="neck",
            rotation=(-14, 0, 0),
        ),
        _make_part(
            "muzzle",
            (0, -1.2, -5.1),
            [
                _make_box(
                    (-2.0, -1.5, -3.0), (4, 3, 3), inflate=0.05, style="muzzle_cow"
                )
            ],
            parent="head",
        ),
        _make_part(
            "ear_l",
            (-3.0, 1.4, -1.6),
            [_make_box((-3.0, -0.6, -0.8), (3, 2, 2), inflate=-0.1, style="ear")],
            parent="head",
            rotation=(0, 10, 12),
        ),
        _make_part(
            "ear_r",
            (3.0, 1.4, -1.6),
            [_make_box((0.0, -0.6, -0.8), (3, 2, 2), inflate=-0.1, style="ear")],
            parent="head",
            rotation=(0, -10, -12),
        ),
        _make_part(
            "horn_l",
            (-2.6, 2.3, -1.6),
            [
                # Aurochs outward-then-forward curved horns (omitted on calves).
                _make_box(
                    (-3.0, -0.5, -0.5), (3, 1, 1), inflate=0.12, style="horn_cow"
                ),
                _make_box((-3.2, 0.2, -4.3), (1, 1, 4), inflate=0.12, style="horn_cow"),
            ],
            parent="head",
            rotation=(18, -8, 12),
            only="adult",
        ),
        _make_part(
            "horn_r",
            (2.6, 2.3, -1.6),
            [
                _make_box((0.0, -0.5, -0.5), (3, 1, 1), inflate=0.12, style="horn_cow"),
                _make_box((2.2, 0.2, -4.3), (1, 1, 4), inflate=0.12, style="horn_cow"),
            ],
            parent="head",
            rotation=(18, 8, -12),
            only="adult",
        ),
        # Four sturdy legs: front shoulder world y=15.8 -> hip y=-4.8 (11.0); rear body y=15.0 -> hip -4.0 (11.0).
        _make_part(
            "leg_fl",
            (-3.4, -4.8, -4.2),
            [_make_box((-1.5, -5.5, -1.5), (3, 6, 3), style="leg_upper")],
            parent="shoulder",
        ),
        _make_part(
            "shin_fl",
            (0.0, -5.5, 0.0),
            [_make_box((-1.0, -5.5, -1.0), (2, 6, 2), style="leg_lower")],
            parent="leg_fl",
        ),
        _make_part(
            "leg_fr",
            (3.4, -4.8, -4.2),
            [_make_box((-1.5, -5.5, -1.5), (3, 6, 3), style="leg_upper")],
            parent="shoulder",
        ),
        _make_part(
            "shin_fr",
            (0.0, -5.5, 0.0),
            [_make_box((-1.0, -5.5, -1.0), (2, 6, 2), style="leg_lower")],
            parent="leg_fr",
        ),
        _make_part(
            "leg_bl",
            (-3.4, -4.0, 5.2),
            [_make_box((-1.5, -5.5, -1.5), (3, 6, 3), style="leg_upper")],
            parent="body",
        ),
        _make_part(
            "shin_bl",
            (0.0, -5.5, 0.0),
            [_make_box((-1.0, -5.5, -1.0), (2, 6, 2), style="leg_lower")],
            parent="leg_bl",
        ),
        _make_part(
            "leg_br",
            (3.4, -4.0, 5.2),
            [_make_box((-1.5, -5.5, -1.5), (3, 6, 3), style="leg_upper")],
            parent="body",
        ),
        _make_part(
            "shin_br",
            (0.0, -5.5, 0.0),
            [_make_box((-1.0, -5.5, -1.0), (2, 6, 2), style="leg_lower")],
            parent="leg_br",
        ),
    ]
    # 24 boxes exact: 1+1+2+1+1+1+1+1+1+2+4+8 = 24.
    clips = {
        "idle": _clip_seconds(
            4.2,
            True,
            {
                "body": {
                    "position": [[0, [0, 0, 0]], [0.5, [0, 0.18, 0]], [1, [0, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.35, [3, 8, 0]],
                        [0.7, [2, -6, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "tail": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [0, 0, 12]],
                        [0.5, [0, 0, -10]],
                        [0.75, [0, 0, 6]],
                        [1, [0, 0, 0]],
                    ]
                },
                "tail_tuft": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [0, 0, 14]],
                        [0.5, [0, 0, -12]],
                        [0.75, [0, 0, 8]],
                        [1, [0, 0, 0]],
                    ]
                },
            },
        ),
        "walk": _clip_stride(
            2.1,
            True,
            {
                "leg_fl": {
                    "rotation": [[0, [-18, 0, 0]], [0.5, [18, 0, 0]], [1, [-18, 0, 0]]]
                },
                "leg_br": {
                    "rotation": [[0, [-18, 0, 0]], [0.5, [18, 0, 0]], [1, [-18, 0, 0]]]
                },
                "leg_fr": {
                    "rotation": [[0, [18, 0, 0]], [0.5, [-18, 0, 0]], [1, [18, 0, 0]]]
                },
                "leg_bl": {
                    "rotation": [[0, [18, 0, 0]], [0.5, [-18, 0, 0]], [1, [18, 0, 0]]]
                },
                "shin_fl": {
                    "rotation": [
                        [0, [-4, 0, 0]],
                        [0.25, [-18, 0, 0]],
                        [0.5, [-2, 0, 0]],
                        [1, [-4, 0, 0]],
                    ]
                },
                "shin_fr": {
                    "rotation": [
                        [0, [-2, 0, 0]],
                        [0.5, [-4, 0, 0]],
                        [0.75, [-18, 0, 0]],
                        [1, [-2, 0, 0]],
                    ]
                },
                "body": {
                    "position": [
                        [0, [0, -0.22, 0]],
                        [0.25, [0, 0.1, 0]],
                        [0.5, [0, -0.22, 0]],
                        [0.75, [0, 0.1, 0]],
                        [1, [0, -0.22, 0]],
                    ]
                },
                "neck": {
                    "rotation": [[0, [-2, 0, 0]], [0.5, [2, 0, 0]], [1, [-2, 0, 0]]]
                },
            },
        ),
        "run": _clip_stride(
            3.2,
            True,
            {
                "body": {
                    "position": [
                        [0, [0, 0.2, 0]],
                        [0.45, [0, 1.8, 0]],
                        [0.85, [0, 0.0, 0]],
                        [1, [0, 0.2, 0]],
                    ],
                    "rotation": [[0, [6, 0, 0]], [0.45, [-6, 0, 0]], [1, [6, 0, 0]]],
                },
                "leg_fl": {
                    "rotation": [[0, [-34, 0, 0]], [0.5, [32, 0, 0]], [1, [-34, 0, 0]]]
                },
                "leg_fr": {
                    "rotation": [[0, [-28, 0, 0]], [0.5, [36, 0, 0]], [1, [-28, 0, 0]]]
                },
                "leg_bl": {
                    "rotation": [[0, [36, 0, 0]], [0.5, [-28, 0, 0]], [1, [36, 0, 0]]]
                },
                "leg_br": {
                    "rotation": [[0, [32, 0, 0]], [0.5, [-34, 0, 0]], [1, [32, 0, 0]]]
                },
                "tail": {
                    "rotation": [[0, [-36, 0, 0]], [0.5, [-46, 0, 0]], [1, [-36, 0, 0]]]
                },
            },
        ),
        "graze": _clip_seconds(
            3.0,
            True,
            {
                "body": {
                    "position": [[0, [0, 0.65, 0]], [1, [0, 0.65, 0]]],
                    "rotation": [[0, [-5, 0, 0]], [1, [-5, 0, 0]]],
                },
                "leg_fl": {"rotation": [[0, [5, 0, 0]], [1, [5, 0, 0]]]},
                "leg_fr": {"rotation": [[0, [5, 0, 0]], [1, [5, 0, 0]]]},
                "leg_bl": {"rotation": [[0, [5, 0, 0]], [1, [5, 0, 0]]]},
                "leg_br": {"rotation": [[0, [5, 0, 0]], [1, [5, 0, 0]]]},
                "neck": {
                    "rotation": [[0, [-54, 0, 0]], [0.5, [-58, 0, 0]], [1, [-54, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [18, 0, 0]],
                        [0.35, [12, 8, 0]],
                        [0.7, [14, -8, 0]],
                        [1, [18, 0, 0]],
                    ]
                },
            },
        ),
        "alert": _clip_seconds(
            2.6,
            True,
            {
                "neck": {"rotation": [[0, [14, 0, 0]], [1, [14, 0, 0]]]},
                "head": {
                    "rotation": [[0, [-8, 0, 0]], [0.5, [-8, 8, 0]], [1, [-8, 0, 0]]]
                },
                "tail": {"rotation": [[0, [-20, 0, 0]], [1, [-20, 0, 0]]]},
            },
        ),
        "attack": _clip_seconds(
            0.65,
            False,
            {
                "body": {
                    "position": [
                        [0, [0, 0, 0]],
                        [0.25, [0, 0.3, 1.4]],
                        [0.55, [0, 1.45, -3.8]],
                        [1, [0, 0, 0]],
                    ],
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [5, 0, 0]],
                        [0.55, [-10, 0, 0]],
                        [1, [0, 0, 0]],
                    ],
                },
                "neck": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [8, 0, 0]],
                        [0.55, [-38, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
                "head": {
                    "rotation": [
                        [0, [0, 0, 0]],
                        [0.25, [-12, 0, 0]],
                        [0.55, [-22, 0, 0]],
                        [1, [0, 0, 0]],
                    ]
                },
            },
        ),
        "dead": _clip_seconds(
            0.7,
            False,
            {
                "body": {
                    "rotation": [[0, [0, 0, 0]], [0.65, [0, 0, 90]], [1, [0, 0, 90]]],
                    "position": [
                        [0, [0, 0, 0]],
                        [0.65, [0, -8.82, 0]],
                        [1, [0, -8.82, 0]],
                    ],
                },
                "neck": {"rotation": [[0, [0, 0, 0]], [1, [-20, 0, 0]]]},
                "leg_fl": {"rotation": [[0, [0, 0, 0]], [1, [-16, 0, 0]]]},
                "leg_bl": {"rotation": [[0, [0, 0, 0]], [1, [18, 0, 0]]]},
            },
        ),
        "held": _clip_seconds(
            3.6,
            True,
            {
                "body": {
                    "position": [
                        [0, [0, -5.85, 0]],
                        [0.5, [0, -5.7, 0]],
                        [1, [0, -5.85, 0]],
                    ]
                },
                "neck": {
                    "rotation": [[0, [4, 0, 0]], [0.5, [2, 0, 0]], [1, [4, 0, 0]]]
                },
                "head": {
                    "rotation": [
                        [0, [-4, 6, 0]],
                        [0.5, [-6, -6, 0]],
                        [1, [-4, 6, 0]],
                    ]
                },
                "leg_fl": {"rotation": [[0, [84, 0, 0]], [1, [84, 0, 0]]]},
                "shin_fl": {"rotation": [[0, [-152, 0, 0]], [1, [-152, 0, 0]]]},
                "leg_fr": {"rotation": [[0, [84, 0, 0]], [1, [84, 0, 0]]]},
                "shin_fr": {"rotation": [[0, [-152, 0, 0]], [1, [-152, 0, 0]]]},
                "leg_bl": {"rotation": [[0, [80, 0, 0]], [1, [80, 0, 0]]]},
                "shin_bl": {"rotation": [[0, [-148, 0, 0]], [1, [-148, 0, 0]]]},
                "leg_br": {"rotation": [[0, [80, 0, 0]], [1, [80, 0, 0]]]},
                "shin_br": {"rotation": [[0, [-148, 0, 0]], [1, [-148, 0, 0]]]},
            },
        ),
    }
    # Primitive aurochs-inspired red-brown coat with pale muzzle ring.
    adult_pal = CoatPalette(
        dorsal=(96, 54, 34),
        mid=(134, 78, 48),
        flank=(156, 98, 62),
        belly=(176, 134, 98),
        dark=(56, 36, 26),
        accent=(82, 50, 34),
        muzzle=(68, 46, 34),
        nose=(38, 30, 26),
        inner_ear=(164, 114, 98),
        hoof=(34, 28, 24),
        tail_light=(214, 200, 174),
    )
    # Calf: lighter warm tan coat, no horns, no udder, no bull crest.
    young_pal = CoatPalette(
        dorsal=(160, 116, 76),
        mid=(188, 146, 102),
        flank=(206, 168, 126),
        belly=(224, 202, 168),
        dark=(104, 74, 48),
        accent=(140, 104, 70),
        muzzle=(132, 100, 74),
        nose=(56, 44, 36),
        inner_ear=(188, 142, 124),
        hoof=(54, 44, 36),
        tail_light=(226, 214, 192),
    )
    return _compile_species(
        "cow",
        ANIMAL_SHEET_SIZE,
        0.60,
        parts,
        clips,
        adult_pal,
        young_pal,
        HusbandryCoatPainter,
    )


# ---------------------------------------------------------------------------
# 3. Block textures (32x32, matching the resolution of all other blocks)
# ---------------------------------------------------------------------------


class HusbandryBlockPainter:
    """Paint seamless 32x32 textures for troughs, nests, eggs, and dry dung pats."""

    @staticmethod
    def trough_wood(rng: random.Random) -> Grid:
        """Paint horizontal hewn oak plank siding with adze marks and pegged joints."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            plank_seam = y in (0, 15, 16, 31)
            bevel = 10 if y in (1, 17) else (-8 if y in (14, 30) else 0)
            for x in range(SIZE):
                grain = round(math.sin((y + field[y][x] * 2.2) * 1.35) * 6.0)
                adze = -6 if ((x + (y // 4) * 7) % 11 == 0) else 0
                base = blend_rgb(TIMBER_DARK, TIMBER_MID, 0.52 + 0.34 * field[y][x])
                if plank_seam:
                    base = blend_rgb(base, TIMBER_DARK, 0.58)
                paint_pixel(
                    rows, x, y, shift(base, grain + adze + bevel + rng.randint(-4, 4))
                )
        # Wooden dowel pegs anchoring the plank ends cleanly.
        for px, py in ((4, 7), (27, 7), (4, 23), (27, 23)):
            paint_pixel(rows, px, py, TIMBER_DARK)
            paint_pixel(rows, px + 1, py, shift(TIMBER_HEART, -12))
        return rows

    @staticmethod
    def trough_wood_end(rng: random.Random) -> Grid:
        """Paint cut timber end grain and plank rim matching trough_wood warmth."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                border = x in (0, 1, 30, 31) or y in (0, 1, 30, 31)
                dx = (x - 15.5) * 0.92
                dy = (y - 15.5) * 1.08
                dist = math.hypot(dx, dy) + field[y][x] * 1.4
                ring = 1 if int(dist * 0.65) % 2 == 0 else -1
                if border:
                    base = blend_rgb(TIMBER_DARK, TIMBER_MID, 0.45)
                else:
                    base = blend_rgb(
                        TIMBER_MID, TIMBER_HEART, 0.42 + 0.25 * field[y][x]
                    )
                    base = shift(base, ring * 9)
                # Faint drying radial check crack from center.
                if 2 < x < 15 and y == 16 and rng.random() < 0.7:
                    base = blend_rgb(base, TIMBER_DARK, 0.5)
                paint_pixel(rows, x, y, shift(base, rng.randint(-4, 4)))
        return rows

    @staticmethod
    def trough_hay(rng: random.Random) -> Grid:
        """Paint loose golden-olive hay straws tangled seamlessly across top and sides."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.5)))
        straws = (
            (132, 106, 48),
            (164, 136, 62),
            (196, 168, 82),
            (220, 194, 108),
            (148, 128, 66),
        )
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                col = blend_rgb((118, 92, 42), (168, 140, 68), 0.5 + 0.35 * field[y][x])
                paint_pixel(rows, x, y, shift(col, rng.randint(-7, 7)))
        for _ in range(135):
            x0, y0 = rng.randrange(SIZE), rng.randrange(SIZE)
            dx, dy = rng.choice(((1, 0), (1, 1), (1, -1), (0, 1), (2, 1), (2, -1)))
            length = rng.randint(5, 11)
            col = rng.choice(straws)
            for s in range(length):
                px = x0 + (dx * s) // max(1, abs(dx))
                py = y0 + (dy * s) // max(1, abs(dx))
                paint_wrap(rows, px, py, shift(col, rng.randint(-8, 8)))
        return rows

    @staticmethod
    def trough_mash(rng: random.Random) -> Grid:
        """Paint damp crushed grain mash flecked with chopped orange carrot and pale root bits."""
        field = periodic_field(rng, ((8, 0.85), (4, 0.55), (2, 0.3)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                v = field[y][x]
                col = blend_rgb((148, 118, 72), (194, 164, 108), 0.5 + 0.38 * v)
                paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
        # Crushed oat flecks, carrot chunks, and pale parsnip/beet pieces wrapped seamlessly.
        for _ in range(28):
            cx, cy = rng.randrange(SIZE), rng.randrange(SIZE)
            kind = rng.random()
            if kind < 0.38:
                tone = (212, 110, 44)  # chopped carrot
                paint_wrap(rows, cx, cy, shift(tone, rng.randint(-8, 8)))
                paint_wrap(rows, cx + 1, cy, shift(tone, rng.randint(-12, 2)))
            elif kind < 0.65:
                tone = (224, 210, 168)  # pale root chunk
                paint_wrap(rows, cx, cy, shift(tone, rng.randint(-6, 6)))
                paint_wrap(rows, cx, cy + 1, shift(tone, rng.randint(-10, 0)))
            elif kind < 0.82:
                tone = (138, 66, 68)  # beet fleck
                paint_wrap(rows, cx, cy, shift(tone, rng.randint(-8, 8)))
            else:
                tone = (224, 186, 86)  # whole grain berry
                paint_wrap(rows, cx, cy, shift(tone, rng.randint(-8, 8)))
        return rows

    @staticmethod
    def trough_clay(rng: random.Random) -> Grid:
        """Paint smooth muted river-clay trough lining distinct from raw wet blue clay."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                v = field[y][x]
                col = blend_rgb((138, 118, 96), (168, 146, 120), 0.5 + 0.36 * v)
                if rng.random() < 0.04:
                    col = blend_rgb(col, (108, 90, 72), 0.45)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def trough_water(rng: random.Random) -> Grid:
        """Paint opaque calm blue-grey still trough water matching temperate fresh water."""
        field = periodic_field(rng, ((8, 0.55), (4, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            v_ang = math.tau * y / SIZE
            for x in range(SIZE):
                u_ang = math.tau * x / SIZE
                ripple = (
                    math.sin(u_ang + 2 * v_ang) * 0.28
                    + math.cos(2 * u_ang - v_ang) * 0.22
                    + field[y][x] * 0.35
                )
                if ripple > 0.22:
                    col = blend_rgb(
                        WATER_CALM_MID,
                        WATER_CALM_LIGHT,
                        min(0.75, (ripple - 0.22) * 0.85),
                    )
                elif ripple < -0.22:
                    col = blend_rgb(
                        WATER_CALM_MID,
                        WATER_CALM_DARK,
                        min(0.75, (-ripple - 0.22) * 0.85),
                    )
                else:
                    col = WATER_CALM_MID
                paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        return rows

    @staticmethod
    def nest_straw(rng: random.Random) -> Grid:
        """Paint coiled woven golden straw for the interior bowl of a chicken nest."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                dx, dy = x - 15.5, y - 15.5
                dist = math.hypot(dx, dy)
                angle = math.atan2(dy, dx)
                coil = math.sin(dist * 1.45 + math.sin(angle * 3.0) * 0.35)
                depth = min(1.0, dist / 15.0)
                base = blend_rgb((138, 108, 48), (206, 178, 96), 0.42 + 0.32 * coil)
                # Slightly darker recessed bowl center.
                if depth < 0.55:
                    base = blend_rgb(base, (108, 84, 38), (0.55 - depth) * 0.48)
                paint_pixel(rows, x, y, shift(base, rng.randint(-7, 7)))
        return rows

    @staticmethod
    def nest_rim(rng: random.Random) -> Grid:
        """Paint organic twisted horizontal braided straw strands for the outer nest rim."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                base = blend_rgb((154, 126, 62), (186, 158, 78), 0.5)
                if y in (0, 31) or y % 8 == 0:
                    base = blend_rgb(base, (98, 76, 36), 0.36)
                paint_pixel(rows, x, y, shift(base, rng.randint(-7, 7)))
        # Lay staggered diagonal-horizontal straw twists wrapping cleanly around X.
        tones = ((132, 102, 46), (176, 148, 72), (206, 180, 96), (222, 196, 114))
        for _ in range(95):
            x0, y0 = rng.randrange(SIZE), rng.randrange(SIZE)
            slope = rng.choice((-1, 0, 1))
            col = rng.choice(tones)
            for s in range(rng.randint(6, 12)):
                px = x0 + s
                py = y0 + (slope * s) // 4
                paint_wrap(rows, px, py, shift(col, rng.randint(-8, 8)))
        return rows

    @staticmethod
    def egg_shell(rng: random.Random) -> Grid:
        """Paint warm off-white eggshell with very faint tan mineral speckles."""
        field = periodic_field(rng, ((8, 0.7), (4, 0.4)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                col = blend_rgb(EGG_SHADE, EGG_CREAM, 0.65 + 0.25 * field[y][x])
                paint_pixel(rows, x, y, shift(col, rng.randint(-3, 3)))
        for _ in range(34):
            sx, sy = rng.randrange(SIZE), rng.randrange(SIZE)
            paint_pixel(rows, sx, sy, shift(EGG_SPECK, rng.randint(-10, 10)))
        return rows

    @staticmethod
    def dung(rng: random.Random) -> Grid:
        """Paint dry weathered dark-brown dung pat laced with pale chopped straw flecks."""
        field = periodic_field(rng, ((8, 0.9), (4, 0.6), (2, 0.35)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                v = field[y][x]
                base = blend_rgb((72, 52, 34), (108, 80, 52), 0.5 + 0.4 * v)
                paint_pixel(rows, x, y, shift(base, rng.randint(-6, 6)))
        for _ in range(38):
            x0, y0 = rng.randrange(SIZE), rng.randrange(SIZE)
            dx, dy = rng.choice(((1, 0), (1, 1), (0, 1), (1, -1)))
            col = rng.choice(((178, 152, 86), (148, 124, 68), (196, 170, 102)))
            for s in range(rng.randint(2, 4)):
                paint_wrap(
                    rows, x0 + dx * s, y0 + dy * s, shift(col, rng.randint(-8, 8))
                )
        return rows


# ---------------------------------------------------------------------------
# 4. Item 3D textures (32x32) and 16x16 inventory icons
# ---------------------------------------------------------------------------


class HusbandryItemPainter:
    """Paint 32x32 item3d textures for eggs, rope, manure, wooden shield, and milk."""

    @staticmethod
    def egg_shell(rng: random.Random) -> Grid:
        """Reuse warm speckled off-white eggshell texture for held/dropped eggs."""
        return HusbandryBlockPainter.egg_shell(rng)

    @staticmethod
    def roasted_egg(rng: random.Random) -> Grid:
        """Paint fire-toasted ivory-amber eggshell with soft gradual char and ember mottling."""
        rows = HusbandryBlockPainter.egg_shell(rng)
        field = periodic_field(rng, ((8, 0.7), (4, 0.55), (2, 0.35)))
        for y in range(SIZE):
            for x in range(SIZE):
                col = rows[y][x][:3]
                v = field[y][x]
                # Soft warm roasting blush across shell with gentle scattered scorch flecks.
                toast_t = max(0.0, min(0.75, 0.28 + 0.36 * v))
                col = blend_rgb(col, (176, 128, 76), toast_t)
                if rng.random() < 0.08:
                    col = blend_rgb(col, (92, 62, 42), 0.55)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def rope(rng: random.Random) -> Grid:
        """Paint braided diagonal hemp/flax rope strands."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                twist = (x + y) % 6
                if twist in (0, 5):
                    col = CORD_DARK
                elif twist in (1, 4):
                    col = CORD_MID
                else:
                    col = CORD_LIGHT
                # Subtle fiber break lines across strand direction.
                if (x - y) % 7 == 0:
                    col = blend_rgb(col, CORD_DARK, 0.28)
                paint_pixel(rows, x, y, shift(col, rng.randint(-6, 6)))
        return rows

    @staticmethod
    def manure(rng: random.Random) -> Grid:
        """Paint fibrous manure lump texture matching the dung block palette."""
        return HusbandryBlockPainter.dung(rng)

    @staticmethod
    def shield_wood(rng: random.Random) -> Grid:
        """Paint vertical split-plank shield face with weathered oak seams and subtle boss shadow."""
        field = periodic_field(rng, ((8, 0.8), (4, 0.5), (2, 0.25)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                seam = x in (0, 8, 16, 24)
                grain = round(math.sin((x + field[y][x] * 2.0) * 1.4) * 6.0)
                col = blend_rgb(TIMBER_DARK, TIMBER_LIGHT, 0.5 + 0.35 * field[y][x])
                if seam:
                    col = blend_rgb(col, TIMBER_DARK, 0.65)
                elif x in (1, 9, 17, 25):
                    col = shift(col, 10)
                # Subtle darker weathering along lower and outer plank margins.
                edge = min(x, y, SIZE - 1 - x, SIZE - 1 - y)
                if edge <= 2:
                    col = blend_rgb(col, TIMBER_DARK, 0.28)
                paint_pixel(rows, x, y, shift(col, grain + rng.randint(-4, 4)))
        return rows

    @staticmethod
    def shield_back(rng: random.Random) -> Grid:
        """Paint darker inner plank backing with two horizontal wooden bracing battens."""
        rows = blank_canvas()
        field = periodic_field(rng, ((8, 0.7), (4, 0.45)))
        for y in range(SIZE):
            batten = 6 <= y <= 9 or 22 <= y <= 25
            for x in range(SIZE):
                if batten:
                    col = blend_rgb(TIMBER_DARK, TIMBER_MID, 0.52 + 0.3 * field[y][x])
                    if y in (6, 9, 22, 25):
                        col = blend_rgb(col, TIMBER_DARK, 0.45)
                else:
                    col = blend_rgb(
                        (66, 44, 24), (104, 70, 40), 0.5 + 0.3 * field[y][x]
                    )
                    if x in (8, 16, 24):
                        col = blend_rgb(col, (48, 32, 18), 0.6)
                paint_pixel(rows, x, y, shift(col, rng.randint(-4, 4)))
        for px, py in ((6, 7), (25, 7), (6, 23), (25, 23)):
            paint_pixel(rows, px, py, TIMBER_HEART)
        return rows

    @staticmethod
    def shield_rim(rng: random.Random) -> Grid:
        """Paint tight cord-whipped wooden rim wrapping the shield edge."""
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                cord = (x + y) % 4 < 2
                col = blend_rgb(CORD_DARK, CORD_LIGHT, 0.72 if cord else 0.18)
                if y in (0, 31):
                    col = blend_rgb(col, CORD_DARK, 0.42)
                paint_pixel(rows, x, y, shift(col, rng.randint(-5, 5)))
        return rows

    @staticmethod
    def milk(rng: random.Random) -> Grid:
        """Paint calm creamy off-white fresh milk surface."""
        field = periodic_field(rng, ((8, 0.6), (4, 0.35)))
        rows = blank_canvas()
        for y in range(SIZE):
            for x in range(SIZE):
                dist = math.hypot(x - 14.0, y - 13.0) / 16.0
                col = blend_rgb(MILK_HI, MILK_SHADE, min(1.0, dist * 0.55))
                col = blend_rgb(col, MILK_MID, 0.35 + 0.25 * field[y][x])
                paint_pixel(rows, x, y, shift(col, rng.randint(-2, 2)))
        return rows


HUSBANDRY_ICON_PALETTE: dict[str, RGB] = {
    # Terracotta bowl (matches farming.py bowl.png exactly).
    "c": BOWL_MID,
    "C": BOWL_LIGHT,
    "a": BOWL_SHADE,
    "i": BOWL_DARK,
    # Eggshell & roasted egg.
    "e": EGG_CREAM,
    "E": (246, 242, 232),
    "s": EGG_SHADE,
    "p": EGG_SPECK,
    "t": (182, 134, 82),  # toasted egg mid
    "T": (132, 86, 48),  # toasted egg char
    # Fresh creamy milk.
    "m": MILK_MID,
    "M": MILK_HI,
    "n": MILK_SHADE,
    # Hemp rope / cord lashing.
    "r": CORD_MID,
    "R": CORD_LIGHT,
    "d": CORD_DARK,
    # Manure lump + straw flecks.
    "u": (96, 70, 44),
    "U": (66, 46, 28),
    "v": (122, 92, 60),
    "g": (192, 166, 94),
    # Split-wood slats for armour and shield.
    "w": TIMBER_MID,
    "W": TIMBER_LIGHT,
    "b": TIMBER_DARK,
    "h": TIMBER_HEART,
}

HUSBANDRY_ICON_SPRITES: dict[str, Sprite] = {
    # Smooth speckled off-white bird egg.
    "egg": (
        4,
        2,
        [
            "  EEe   ",
            " Eeees  ",
            "Eepees  ",
            "Eeeeess ",
            "Eeeepes ",
            "eeeeses ",
            "eseeess ",
            " seses  ",
            "  sss   ",
        ],
    ),
    # Fire-roasted egg with warm toasted brown mottling and pale underside.
    "roasted_egg": (
        4,
        2,
        [
            "  tEe   ",
            " tTeet  ",
            "eTttTts ",
            "etTttTs ",
            "sttttTs ",
            "stTTtts ",
            "ssTttss ",
            " sTtts  ",
            "  sss   ",
        ],
    ),
    # Exact terracotta bowl silhouette of farming.py filled to the brim with creamy milk.
    "milk_bowl": (
        1,
        3,
        [
            "   MMMMMMMM   ",
            "  CMmMMmMmmC  ",
            " CmmMMMMmmmnC ",
            "CaaMMmmmMmnnaC",
            "CCaannnnnnnaCC",
            " cccccccccccC ",
            "  accccccccCa ",
            "   aacccccaa  ",
            "    aaaaaaa   ",
        ],
    ),
    # Coiled hemp/flax rope bound tightly across the center loop.
    "rope": (
        2,
        2,
        [
            "   rRRRrr   ",
            " rRdRRRRdRr ",
            "rRdr    rdRr",
            "Rd  dRRd  dR",
            "rR dR  Rd Rr",
            "dr Rd  dR rd",
            "rR dR  Rd Rr",
            "Rd  rRRr  dR",
            "rRdr    rdRr",
            " rRddddrRr  ",
            "   drrrrd   ",
        ],
    ),
    # Dry fibrous brown manure pat laced with tiny pale straw flecks.
    "manure": (
        2,
        4,
        [
            "    vuvv    ",
            "  vvuguvvu  ",
            " vuuuuuguuu ",
            "vUguuUuuugUv",
            "UuUUuuuUUuUU",
            " UuUuUguUuU ",
            "  UUUUUUUU  ",
        ],
    ),
    # Split-wood slat cuirass bound horizontally with hemp cord and shoulder straps.
    "wooden_armor": (
        2,
        1,
        [
            "  rR    Rr  ",
            "  bW    Wb  ",
            "  bW    Wb  ",
            " bWwWbbWwWb ",
            " bwWhwwhWwb ",
            " brrrrrrrrb ",
            " bwWhwwhWwb ",
            " bwWhwwhWwb ",
            " bddddddddb ",
            " bwWhwwhWwb ",
            " bWwWhhwWWb ",
            "  bWbwbwWb  ",
        ],
    ),
    # Round-ish plank shield with cord-bound rim and raised wooden boss.
    "wooden_shield": (
        2,
        1,
        [
            "   rRRRRr   ",
            " rRwWbWwWRr ",
            "rRwWbWhWwWRr",
            "RbwWbWwWwbWR",
            "RbwWbhhWwbWR",
            "RbwWWhhWwbWR",
            "RbwWbWwWwbWR",
            "RbwWbWwWwbWR",
            "rRwWbWwWwWRr",
            " rRwWbWwWRr ",
            "  dRrrrrRd  ",
            "   dddddd   ",
        ],
    ),
}


# ---------------------------------------------------------------------------
# 5. Wearable wooden cuirass entity skin (128x128, torso outer layer only)
# ---------------------------------------------------------------------------


def wooden_armor_skin(rng: random.Random) -> Grid:
    """Paint a split-wood slat cuirass on the torso outer layer only (binary alpha)."""
    canvas = _blank_canvas(SKIN_SIZE, SKIN_SIZE)

    for face in ("up", "down", "east", "north", "west", "south"):
        x0, y0, w, h = _face_rect("body", face, outer=True)
        for ly in range(h):
            for lx in range(w):
                if face == "up":
                    # Shoulder straps across the sides only; leave central neck hole transparent.
                    in_strap = (2 <= lx <= 4) or (11 <= lx <= 13)
                    if not in_strap:
                        continue
                    col = blend_rgb(
                        CORD_DARK if ly in (0, h - 1) else TIMBER_MID,
                        TIMBER_LIGHT,
                        0.35 if lx in (3, 12) else 0.0,
                    )
                elif face == "down":
                    # Leave underside open so inner garments show naturally.
                    continue
                else:
                    # Slight shaped neckline on front/back; slight curved waist trim at bottom.
                    if face == "north" and ly <= 3 and 5 <= lx <= 10:
                        continue
                    if face == "south" and ly <= 2 and 5 <= lx <= 10:
                        continue
                    if ly >= 20 and (lx in (0, w - 1)):
                        continue
                    # Cord lashings binding the vertical split-wood slats in two horizontal bands.
                    lashing = ly in (6, 7, 15, 16)
                    if lashing:
                        twist = (lx + ly) % 3 != 0
                        col = shift(
                            CORD_LIGHT if twist else CORD_DARK, rng.randint(-5, 5)
                        )
                    else:
                        slat_idx = lx % 4
                        if slat_idx == 0:
                            col = TIMBER_DARK
                        elif slat_idx == 1:
                            col = TIMBER_LIGHT
                        elif slat_idx == 2:
                            col = TIMBER_MID
                        else:
                            col = blend_rgb(TIMBER_MID, TIMBER_DARK, 0.35)
                        # Slight bevel shadow along top/bottom slat edges.
                        if ly in (0, 21) or (ly == 19 and face in ("east", "west")):
                            col = blend_rgb(col, TIMBER_DARK, 0.45)
                        if ly == 22:
                            continue
                _set_px(canvas, x0 + lx, y0 + ly, shift(col, rng.randint(-4, 4)))
    return canvas


# ---------------------------------------------------------------------------
# 6. UI armour slot outline (24x24, matching garment_upper.png)
# ---------------------------------------------------------------------------


def garment_armor_icon(_rng: random.Random) -> Grid:
    """Paint a 24x24 white cuirass silhouette outline matching garment_upper.png."""
    pattern = [
        "........................",
        "........................",
        "........................",
        "......####....####......",
        "......#..#....#..#......",
        "......#..######..#......",
        ".....##..........##.....",
        ".....#............#.....",
        ".....#............#.....",
        ".....#............#.....",
        ".....##############.....",
        ".....#............#.....",
        ".....#............#.....",
        ".....#............#.....",
        ".....#............#.....",
        ".....##############.....",
        ".....#............#.....",
        "......##........##......",
        ".......##......##.......",
        "........########........",
        "........................",
        "........................",
        "........................",
        "........................",
    ]
    return WarmUiPainter._stamp_slot_outline(pattern)


# ---------------------------------------------------------------------------
# 7. Public entry point for tools/generate.py
# ---------------------------------------------------------------------------


def build(out: Output) -> None:
    """Emit husbandry animal models/coats, block textures, icons, item3d, armor skin, and UI icon."""
    builders: tuple[Callable[[], tuple[dict[str, Any], Grid, Grid | None]], ...] = (
        build_sheep,
        build_goat,
        build_cow,
    )
    for builder in builders:
        model, adult_tex, young_tex = builder()
        species = model["texture"].split("/", 1)[1]
        out.add(
            f"{PACK}/models/animal/{species}.json",
            (json.dumps(model, indent=2) + "\n").encode(),
        )
        out.add(f"{TEXTURES}/animal/{species}.png", encode(adult_tex))
        out.add(f"{TEXTURES}/animal/{species}_young.png", encode(young_tex))

    out.paint(
        f"{TEXTURES}/block",
        "husbandry_block",
        {
            "trough_wood": HusbandryBlockPainter.trough_wood,
            "trough_wood_end": HusbandryBlockPainter.trough_wood_end,
            "trough_hay": HusbandryBlockPainter.trough_hay,
            "trough_mash": HusbandryBlockPainter.trough_mash,
            "trough_clay": HusbandryBlockPainter.trough_clay,
            "trough_water": HusbandryBlockPainter.trough_water,
            "nest_straw": HusbandryBlockPainter.nest_straw,
            "nest_rim": HusbandryBlockPainter.nest_rim,
            "egg_shell": HusbandryBlockPainter.egg_shell,
            "dung": HusbandryBlockPainter.dung,
        },
    )

    out.paint(
        f"{TEXTURES}/item3d",
        "husbandry_item3d",
        {
            "egg_shell": HusbandryItemPainter.egg_shell,
            "roasted_egg": HusbandryItemPainter.roasted_egg,
            "rope": HusbandryItemPainter.rope,
            "manure": HusbandryItemPainter.manure,
            "shield_wood": HusbandryItemPainter.shield_wood,
            "shield_back": HusbandryItemPainter.shield_back,
            "shield_rim": HusbandryItemPainter.shield_rim,
            "milk": HusbandryItemPainter.milk,
        },
    )

    out.icons(HUSBANDRY_ICON_SPRITES, HUSBANDRY_ICON_PALETTE)

    out.add(
        f"{TEXTURES}/entity/wooden_armor.png",
        encode(wooden_armor_skin(random.Random("husbandry_entity:wooden_armor"))),
    )
    out.add(
        "ui/garment_armor.png",
        encode(garment_armor_icon(random.Random("husbandry_ui:garment_armor"))),
    )
