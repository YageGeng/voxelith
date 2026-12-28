"""What sheep, goats and cows share: coats with wool, horns and udders, and calm movements."""

from __future__ import annotations

from animals.coats import CoatPainter
from animals.rig import (
    Clip,
    Track,
    Vec,
    bend_front_knees,
    bounce,
    clip,
    move,
    stand,
    swing,
    trot,
    turn,
)
from canvas import RGB, Rect, blend_rgb, shift


class LivestockCoatPainter(CoatPainter):
    """Add wool, horns, a dorsal stripe, beards, udders and the dark neck of bulls."""

    def _sample_face_px(
        self, style: str, face: str, lx: int, ly: int, fw: int, fh: int
    ) -> RGB:
        """Sample the styles of livestock before falling back to CoatPainter."""
        t = ly / max(1, fh - 1)

        if style == "fleece":
            # Bulky shaggy primitive cream-to-brown curled wool tufts.
            tuft_a = ((lx * 31 + (ly // 2) * 19 + (lx // 2) * 7) % 13) / 12.0
            tuft_b = ((lx * 13 + ly * 29) % 11) / 10.0
            wool = blend_rgb(self.pal.flank, self.pal.tail_light, 0.32 + 0.55 * tuft_a)
            if tuft_b < 0.28:
                wool = blend_rgb(wool, self.pal.dorsal, 0.42)
            # Slight warm shadow toward lower fleece edge and darker brown tips on back.
            if face == "down":
                wool = blend_rgb(wool, self.pal.mid, 0.48)
            elif face == "up":
                wool = blend_rgb(wool, self.pal.flank, 0.32)
            elif face in {"east", "west", "north", "south"} and t > 0.72:
                wool = blend_rgb(wool, self.pal.mid, (t - 0.72) / 0.28 * 0.55)
            return shift(wool, self.rng.randint(-8, 8))

        if style == "stripe_body":
            # Lean goat body with crisp dark dorsal spine stripe and pale belly.
            if face == "up":
                center = (fw - 1) / 2.0
                if abs(lx - center) <= 0.85:
                    return shift(self.pal.dark, self.rng.randint(-6, 6))
                base = blend_rgb(self.pal.dorsal, self.pal.mid, 0.55)
                return self._fur_tone(base, lx, ly, fw, fh, vertical=True, variation=9)
            if face == "down":
                return self._fur_tone(
                    self.pal.belly, lx, ly, fw, fh, vertical=True, variation=7
                )
            if face in {"north", "south"}:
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
            if face == "up":
                base = blend_rgb(dark_bull, (28, 20, 16), 0.35)
            return self._fur_tone(
                base, lx, ly, fw, fh, vertical=True, variation=10, dappled=True
            )

        if style == "muzzle_cow":
            # Broad dark bovine nose framed by a pale aurochs muzzle ring.
            if face == "north":
                border = lx == 0 or lx == fw - 1 or ly == 0 or ly == fh - 1
                base = self.pal.tail_light if border else self.pal.dark
                return shift(base, self.rng.randint(-5, 5))
            if face in {"east", "west", "up", "down"}:
                ring = (
                    (face in {"east", "west"} and lx in (0, fw - 1))
                    or (face == "up" and ly == fh - 1)
                    or (face == "down" and ly == 0)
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
            tip_t = (1.0 - ly / max(1, fh - 1)) if face in {"up", "down"} else 0.0
            if face in {"east", "west"}:
                tip_t = (
                    lx / max(1, fw - 1) if face == "west" else 1.0 - lx / max(1, fw - 1)
                )
            elif face == "north":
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
        rects: dict[str, Rect],
        w: int,
        h: int,
        d: int,
        style: str,
    ) -> None:
        """Apply species-appropriate nostrils/muzzle details on cow muzzles and standard eyes."""
        if style == "muzzle_cow":
            fx, fy, fw, fh = rects["north"]
            if fw >= 4 and fh >= 3:
                # Pale muzzle ring around broad dark nose with twin dark nostrils.
                self._px(fx + 1, fy + 1, self.pal.nose)
                self._px(fx + fw - 2, fy + 1, self.pal.nose)
                self._px(fx + 1, fy + 2, shift(self.pal.dark, -10))
                self._px(fx + 2, fy + 2, shift(self.pal.dark, -10))
            return
        super()._apply_details(rects, w, h, d, style)


def walk(
    stride: float,
    *,
    step: tuple[float, float],
    knees: tuple[float, float, float],
    sink: tuple[float, float],
    nod: float,
) -> Clip:
    """Trot with bent front knees, a sinking body and a nodding neck."""
    legs = trot(*step) | bend_front_knees(*knees)
    return clip(
        {**legs, "body": bounce(*sink), "neck": swing(-nod, nod)}, stride=stride
    )


def graze(
    seconds: float,
    *,
    crouch: float,
    lean: float,
    neck: tuple[float, float],
    head: tuple[float, float, float],
    look: float,
) -> Clip:
    """Lean down to the grass with all feet on the ground, and look to both sides."""
    first, left, right = head
    return clip(
        {
            "body": move(crouch, crouch) | turn(-lean, -lean),
            **stand(lean),
            "neck": swing(*neck),
            "head": turn(
                first, (0.35, (left, look, 0)), (0.7, (right, -look, 0)), first
            ),
        },
        seconds=seconds,
    )


def head_butt(
    seconds: float,
    *,
    crouch: Vec,
    lunge: Vec,
    body: tuple[float, float],
    neck: tuple[float, float],
    head: tuple[float, float],
) -> Clip:
    """Step back for a moment, dip the horns, and snap forward."""

    def snap(back: float, forward: float) -> Track:
        """Turn one part together with the two steps of the body."""
        return turn(0, (0.25, back), (0.55, forward), 0)

    return clip(
        {
            "body": move(0, (0.25, crouch), (0.55, lunge), 0) | snap(*body),
            "neck": snap(*neck),
            "head": snap(*head),
        },
        seconds=seconds,
        loop=False,
    )


def lie(
    seconds: float,
    *,
    body: tuple[float, float],
    neck: tuple[float, float],
    head: tuple[Vec, Vec],
) -> Clip:
    """Rest on the belly with the legs folded, breathing slowly."""
    low, high = body
    folded = {
        "leg_fl": 84,
        "shin_fl": -152,
        "leg_fr": 84,
        "shin_fr": -152,
        "leg_bl": 80,
        "shin_bl": -148,
        "leg_br": 80,
        "shin_br": -148,
    }
    return clip(
        {
            "body": move(low, (0.5, high), low),
            "neck": swing(*neck),
            "head": swing(*head),
            **{part: turn(pitch, pitch) for part, pitch in folded.items()},
        },
        seconds=seconds,
    )
