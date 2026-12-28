"""Build European brown bear model (24 boxes, 128x128 sheet) with all eight clips.

Hull target: 1.3 wide (20.8 px) x 1.4 high at shoulder (22.4 px), ~2.2 blocks long (35 px).
Root `body` pivots at the hips so `alert` rears upright cleanly while hind paws stay grounded.
"""

from __future__ import annotations

from animals.coats import CoatPainter, CoatPalette
from animals.rig import (
    Box,
    Leg,
    Part,
    Species,
    both_sides,
    bounce,
    clip,
    fall,
    four_legs,
    gallop,
    move,
    swing,
    turn,
)
from canvas import RGB, Rect, blend_rgb, shift
from common import Output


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
            if face == "up":
                base = blend_rgb(
                    self.pal.dorsal, self.pal.tail_light, 0.25 + 0.35 * tuft
                )
                return self._fur_tone(
                    base, lx, ly, fw, fh, vertical=True, variation=13, dappled=True
                )
            if face == "down":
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
            if face == "down":
                return shift(self.pal.nose, self.rng.randint(-4, 4))
            if face == "north":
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
            if face in {"east", "west"}:
                front_edge = lx == fw - 1 if face == "east" else lx == 0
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
            if face == "up":
                base = blend_rgb(self.pal.muzzle, self.pal.mid, 0.42)
            elif face == "down":
                base = blend_rgb(self.pal.muzzle, self.pal.dark, 0.35)
            else:
                base = self.pal.muzzle
            return self._fur_tone(base, lx, ly, fw, fh, vertical=False, variation=7)

        if style == "head":
            # Small dark natural eyes set deep under a heavy shaggy brow.
            if face == "up":
                base = blend_rgb(self.pal.dorsal, self.pal.flank, 0.35)
            elif face in {"east", "west"}:
                base = blend_rgb(
                    self.pal.mid, self.pal.muzzle, max(0.0, t - 0.65) * 0.7
                )
            else:
                base = self.pal.mid
            return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=9)

        return super()._sample_face_px(style, face, lx, ly, fw, fh)

    def _apply_details(
        self,
        rects: dict[str, Rect],
        w: int,
        h: int,
        d: int,
        style: str,
    ) -> None:
        """Paint small deep-set bear eyes, broad dark nose leather, and pale claw tips."""
        if style == "head":
            # Set small realistic eyes near the front edge of the broad skull cheeks, not cute.
            fx, fy, fw, fh = rects["north"]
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
            fx, fy, fw, fh = rects["north"]
            if fw >= 4 and fh >= 3:
                # Wide dark leather nose pad with twin nostrils and short subtle cleft.
                for lx in range(1, fw - 1):
                    self._px(fx + lx, fy, self.pal.nose)
                self._px(fx + 1, fy + 1, shift(self.pal.nose, -10))
                self._px(fx + fw - 2, fy + 1, shift(self.pal.nose, -10))
                self._px(fx + fw // 2, fy + fh - 1, shift(self.pal.dark, -16))
            return

        if style == "bear_paw":
            fx, fy, fw, fh = rects["north"]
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
            fx, fy, fw, fh = rects["north"]
            if fw >= 2 and fh >= 2:
                self._px(fx, fy, shift(self.pal.dark, -4))
                self._px(fx + 1, fy, shift(self.pal.dark, -4))
                self._px(fx, fy + 1, self.pal.inner_ear)
                self._px(fx + 1, fy + 1, self.pal.inner_ear)
            return

        super()._apply_details(rects, w, h, d, style)


# Shaggy dark European brown bear with lighter grizzled tips on back & shoulders, paler muzzle.
ADULT = CoatPalette(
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
YOUNG = CoatPalette(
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

FRONT_LEG = Leg(
    "shoulder",
    (-4.8, -3.5, -3.5),
    Box((-2, -4, -2), (4, 5, 4), "leg_upper", 0.15),
    (-3.5, 0),
    Box((-2, -3.5, -2), (4, 4, 4), "leg_lower", -0.05),
    ankle=(0, -3.5, -0.5),
    paw=Box((-2, -1.5, -3), (4, 2, 5), "bear_paw"),
)
BACK_LEG = Leg(
    "body",
    (-4.5, -2, 0.5),
    Box((-2, -4, -2.5), (4, 5, 5), "leg_upper", 0.2),
    (-3.5, 0.2),
    Box((-2, -3.5, -2), (4, 4, 4), "leg_lower", -0.05),
    ankle=(0, -3.5, -0.5),
    paw=Box((-2, -1.5, -3), (4, 2, 5), "bear_paw"),
)
# 1.3 blocks wide, 1.4 high at the shoulder and about 2.2 long. The body turns at the hips, so an
# alert bear rears up while its hind paws stay on the ground.
PARTS = [
    Part(
        "body",
        (0, 10.5, 11),
        [
            # The rump, which slopes down, and the deep barrel in front of it
            Box((-5.5, -3.5, -4.5), (11, 10, 9), "body", 0.3),
            Box((-6, -4.5, -12), (12, 12, 9), "body", 0.25),
        ],
    ),
    Part(
        "tail",
        (0, 4.2, 4.5),
        [Box((-1.5, -1.5, -0.5), (3, 3, 2), "tail")],
        "body",
        (25, 0, 0),
    ),
    Part(
        "shoulder",
        (0, 1.5, -11.5),
        [
            # The chest and the hump over the shoulders
            Box((-6.5, -5.5, -7.5), (13, 12, 9), "shoulder", 0.35),
            Box((-5, 4, -7.2), (10, 4, 12), "hump", 0.4),
        ],
        "body",
    ),
    # The mane of a male
    Part(
        "male_ruff",
        (0, 0.4, -4.2),
        [Box((-6, -4.8, -3.6), (12, 10, 5), "ruff", 0.65)],
        "shoulder",
        only="male",
    ),
    Part(
        "neck",
        (0, 0.6, -7),
        [Box((-4.5, -3.8, -4.5), (9, 8, 6), "neck", 0.15)],
        "shoulder",
        (-14, 0, 0),
    ),
    Part(
        "head",
        (0, 0.6, -3.6),
        [Box((-4, -3, -5.5), (8, 6, 6), "head", 0.25)],
        "neck",
        (14, 0, 0),
    ),
    Part(
        "muzzle",
        (0, -0.5, -5.2),
        [Box((-2.5, -1.5, -3.8), (5, 3, 4), "muzzle", 0.1)],
        "head",
    ),
    Part("jaw", (0, -2, -4.8), [Box((-2, -1, -3.4), (4, 2, 4), "jaw")], "head"),
    *both_sides(
        Part(
            "ear_l",
            (-3.2, 2.8, -2),
            [Box((-1, -0.2, -0.8), (2, 2, 2), "ear", -0.05)],
            "head",
        )
    ),
    *four_legs(FRONT_LEG, BACK_LEG),
]
CLIPS = {
    "idle": clip(
        {
            "shoulder": move(0, (0.5, 0.3), 0),
            "neck": swing(0, -4),
            "head": turn(0, (0.3, (2, 11, 0)), (0.65, (-2, -10, 0)), 0),
            "ear_l": turn(0, (0.45, (-6, 0, -4)), (0.55, 0), 0),
            "jaw": swing(0, -4),
        },
        seconds=4.2,
    ),
    # An amble: both legs of a side swing nearly together, and the body rolls
    "walk": clip(
        {
            "body": bounce(0.55, 0.05)
            | turn(
                (0, 0, -3.5),
                (0.25, (0, 2, 0)),
                (0.5, (0, 0, 3.5)),
                (0.75, (0, -2, 0)),
                (0, 0, -3.5),
            ),
            "leg_fl": swing(-18, 20),
            "leg_bl": turn(-14, (0.42, 18), (0.92, -14), -14),
            "leg_fr": swing(20, -18),
            "leg_br": turn(18, (0.42, -14), (0.92, 18), 18),
            "head": swing((0, 4, 3), (0, -4, -3)),
        },
        stride=2.1,
    ),
    "run": clip(
        {
            "body": move(0.2, (0.38, 2.8), (0.78, 0), 0.2) | turn(12, (0.42, -12), 12),
            "neck": swing(-10, -18),
            "head": swing(6, 14),
            **gallop((-42, 38), (-36, 42), (42, -36), (36, -42)),
            "jaw": swing(-10, -22),
        },
        stride=3.4,
    ),
    "graze": clip(
        {
            "shoulder": swing(-3, -5),
            "neck": swing(-38, -46),
            "head": turn(
                (14, -8, 0), (0.35, (8, 10, 0)), (0.7, (10, -6, 0)), (14, -8, 0)
            ),
            # One paw digs while the other three legs stand
            "leg_fr": turn(3, (0.35, 3), (0.52, 24), (0.68, 6), (0.85, 3), 3),
            "shin_fr": turn(0, (0.52, -36), (0.68, 4), 0),
            "leg_fl": swing(3, 5),
        },
        seconds=3,
    ),
    # Rears up on the hind legs and looks around. The move keeps the hips at their height.
    "alert": clip(
        {
            "body": swing(66, 68) | move(-0.73, -0.73),
            "leg_bl": swing(-66, -68),
            "leg_br": swing(-66, -68),
            "leg_fl": swing((-48, 0, -14), (-54, 0, -18)),
            "shin_fl": swing(34, 38),
            "paw_fl": turn(-36, -36),
            "leg_fr": swing((-48, 0, 14), (-54, 0, 18)),
            "shin_fr": swing(34, 38),
            "paw_fr": turn(-36, -36),
            "neck": turn(-26, -26),
            "head": swing((-32, -16, 0), (-32, 16, 0)),
            "jaw": swing(-14, -26),
        },
        seconds=2.6,
    ),
    # A swipe of the right paw with a twist of the body, and a roar
    "attack": clip(
        {
            "body": turn(0, (0.25, (14, -10, 0)), (0.5, (-8, 16, 0)), 0)
            | move(0, (0.25, (0, 0.8, 1)), (0.48, (0, 1.1, -2.8)), 0),
            "leg_fr": turn(
                0, (0.25, (76, -10, 26)), (0.48, (52, 24, -22)), (0.72, (20, 8, -6)), 0
            ),
            "shin_fr": turn(0, (0.25, 28), (0.48, 16), 0),
            "paw_fr": turn(0, (0.25, -24), (0.48, -32), 0),
            "leg_fl": turn(0, (0.25, (-12, 0, -6)), (0.5, (18, 0, -8)), 0),
            "head": turn(0, (0.25, (12, 6, 0)), (0.5, (-10, -10, 0)), 0),
            "jaw": turn(0, (0.25, -32), (0.55, -20), 0),
        },
        seconds=0.7,
        loop=False,
    ),
    "dead": fall(0.75, 0.65, 3.5, head=-18, jaw=-14, leg_fl=20, leg_bl=-16),
    # Curled up in its den, with the head sideways on the paws
    "held": clip(
        {
            "body": move(-2.7, (0.5, -2.4), -2.7) | swing((-4, 10, 0), (-2, 10, 0)),
            "shoulder": turn((0, -18, 0), (0, -18, 0)),
            "neck": turn((-20, -20, 0), (-20, -20, 0)),
            "head": swing((4, -18, -14), (6, -18, -14)),
            "leg_fl": turn((80, 18, -10), (80, 18, -10)),
            "shin_fl": turn(6, 6),
            "leg_fr": turn((84, -26, 12), (84, -26, 12)),
            "shin_fr": turn(4, 4),
            "leg_bl": turn((86, 10, -8), (86, 10, -8)),
            "shin_bl": turn(-148, -148),
            "leg_br": turn((86, -10, 8), (86, -10, 8)),
            "shin_br": turn(-148, -148),
        },
        seconds=5,
    ),
}


def build(out: Output) -> None:
    """Collect the bear."""
    species = Species("bear", 128, 0.54, PARTS, CLIPS, ADULT, YOUNG, BearCoatPainter)
    out.animal(*species.animal())
