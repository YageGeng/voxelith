"""Paint the skin of the traveler, the player's figure."""

from __future__ import annotations

from functools import partial
from math import atan2, cos, hypot, sin, tau

from canvas import (
    OPAQUE,
    SKIN_SIZE,
    blank_canvas,
    blend_rgb,
    color_at,
    shift,
    skin_face,
)
from common import Output

SKIN_RING_SIDES = ("east", "north", "west", "south")

# Muted natural palette matched to the pack's earth, wood and cloth tones (no pure black/white).
TRAVELER_PALETTE = {
    "skin_lit": (226, 184, 150),
    "skin_mid": (212, 166, 130),
    "skin_warm": (206, 150, 122),
    "skin_shade": (182, 134, 100),
    "skin_deep": (152, 106, 78),
    "hair_hi": (126, 86, 58),
    "hair_mid": (96, 62, 40),
    "hair_low": (72, 46, 30),
    "sclera": (226, 222, 212),
    "sclera_shade": (202, 196, 186),
    "iris_hi": (106, 128, 104),
    "iris": (70, 92, 74),
    "pupil": (44, 42, 40),
    "brow": (76, 49, 34),
    "mouth": (162, 110, 92),
    "mouth_soft": (182, 132, 110),
    "tunic_hi": (118, 134, 106),
    "tunic_mid": (94, 110, 86),
    "tunic_low": (74, 88, 68),
    "tunic_deep": (58, 70, 54),
    "trim_ochre": (166, 144, 106),
    "linen_hi": (216, 208, 186),
    "linen_mid": (196, 186, 162),
    "linen_low": (168, 158, 134),
    "linen_deep": (142, 130, 108),
    "leather_hi": (136, 92, 58),
    "leather_mid": (108, 70, 44),
    "leather_low": (82, 52, 34),
    "leather_dark": (58, 39, 28),
    "brass_hi": (204, 174, 102),
    "brass_mid": (170, 138, 74),
    "brass_low": (124, 98, 52),
    "pants_mid": (96, 90, 80),
    "pants_low": (78, 72, 64),
    "pants_deep": (62, 58, 52),
}


class SkinCanvas:
    """128x128 character skin buffer addressed strictly by (part, layer, side)."""

    def __init__(self):
        """Allocate a fully transparent 128x128 RGBA pixel grid."""
        # Unpainted overlay pixels stay transparent without a separate clearing pass.
        self.rows = blank_canvas(SKIN_SIZE, SKIN_SIZE)

    def set(self, part, layer, side, lx, ly, color):
        """Write an opaque RGB colour into local coordinates of the addressed face."""
        rx, ry, rw, rh = skin_face(part, side, outer=layer == "outer")
        if 0 <= lx < rw and 0 <= ly < rh:
            # Clamp slightly away from pure black/white to honour the muted palette rule.
            clamped = tuple(max(12, min(244, round(c))) for c in color)
            self.rows[ry + ly][rx + lx] = (*clamped, OPAQUE)

    def get(self, part, layer, side, lx, ly):
        """Read the color at local coordinates of the addressed face."""
        rx, ry, _, _ = skin_face(part, side, outer=layer == "outer")
        return color_at(self.rows, rx + lx, ry + ly)

    def rim(self, part, end, lx, ly):
        """Continue the vertical faces of a part onto the rim of its cap, or return None inside."""
        _, _, w, h = skin_face(part, end, outer=False)
        # Count from the back edge of the cap to its front edge, seen from above as well as below.
        down = ly if end == "up" else h - 1 - ly
        row = 0 if end == "up" else skin_face(part, "north", outer=False)[3] - 1
        for touches, side, x in (
            (down == h - 1, "north", lx),
            (down == 0, "south", w - 1 - lx),
            (lx == 0, "east", down),
            (lx == w - 1, "west", h - 1 - down),
        ):
            if touches:
                return self.get(part, "inner", side, x, row)
        return None

    def fill_face(self, part, layer, side, fn):
        """Fill every pixel of one face using fn(lx, ly, rw, rh) -> RGB or None."""
        _, _, rw, rh = skin_face(part, side, outer=layer == "outer")
        for ly in range(rh):
            for lx in range(rw):
                color = fn(lx, ly, rw, rh)
                if color is not None:
                    self.set(part, layer, side, lx, ly, color)

    def ring_layout(self, part, layer):
        """Return the ordered [(side, start_p, width, height)] around east, north, west and south."""
        segments = []
        offset = 0
        for side in SKIN_RING_SIDES:
            _, _, rw, rh = skin_face(part, side, outer=layer == "outer")
            segments.append((side, offset, rw, rh))
            offset += rw
        return segments, offset

    def set_ring(self, part, layer, p, ly, color):
        """Set a pixel by wrap-around perimeter coordinate p and vertical row ly."""
        segments, perimeter = self.ring_layout(part, layer)
        wrapped = p % perimeter
        for side, start, rw, _ in segments:
            if start <= wrapped < start + rw:
                self.set(part, layer, side, wrapped - start, ly, color)
                return

    def fill_ring(self, part, layer, fn):
        """Fill the four vertical faces seamlessly via fn(p, ly, perimeter, side, lx, rw, rh)."""
        segments, perimeter = self.ring_layout(part, layer)
        for side, start, rw, rh in segments:
            for ly in range(rh):
                for lx in range(rw):
                    color = fn(start + lx, ly, perimeter, side, lx, rw, rh)
                    if color is not None:
                        self.set(part, layer, side, lx, ly, color)


def _weave_delta(p, y, perimeter, amp=4):
    """Return a gentle periodic woven-fabric tonal offset that wraps seamlessly around a ring."""
    # Alternating 2x2 twill gives subtle hand-loomed wool texture without noisy speckle.
    cell = ((p // 2) + (y // 2)) % 2
    thread = (p % 2) if cell == 0 else (y % 2)
    # Integer harmonic over perimeter guarantees exact continuity across the back-right seam.
    freq = max(2, perimeter // 8)
    wave = (
        sin(tau * freq * p / perimeter + y * 0.35) * 0.45 + cos(tau * y / 10.0) * 0.35
    )
    return round((1 if thread == 0 else -1) * (amp * 0.55) + wave * amp * 0.45)


def _ring_side_bias(p, perimeter, outer_center_p, hi, lo):
    """Smoothly interpolate side lighting around a limb or torso ring with zero corner seams."""
    angle = tau * (p - outer_center_p) / perimeter
    t = 0.5 + 0.5 * cos(angle)
    return round(lo + (hi - lo) * t)


def _hair_shade(angle, y, phase=0.0):
    """Evaluate smooth, tousled chestnut hair tone from a periodic angle in [0, tau)."""
    pal = TRAVELER_PALETTE
    # Low integer angular harmonics create broad painterly locks that wrap cleanly across corners.
    strand = sin(5.0 * angle + phase + 0.35 * sin(y * 0.45))
    fine = cos(8.0 * angle - y * 0.30 + phase)
    t = 0.5 + 0.36 * strand + 0.14 * fine
    if t >= 0.55:
        base = blend_rgb(pal["hair_mid"], pal["hair_hi"], (t - 0.55) / 0.45)
    else:
        base = blend_rgb(pal["hair_low"], pal["hair_mid"], max(0.0, t / 0.55))
    # Light falls from above so lower strands deepen smoothly toward the nape.
    top_light = round((0.42 - y / 15.0) * 14)
    return shift(base, top_light)


def _paint_traveler_head(canvas):
    """Paint the traveler's head inner face/hair and tousled outer hair volume."""
    pal = TRAVELER_PALETTE

    # Continuous hairline depth y along the 64-texel ring: right(0..15), front(16..31),
    # left(32..47), back(48..63). Neighbouring corners share identical depths.
    hairline = [
        int(depth, 16)
        for depth in (
            # right: back-right(0) -> behind ear(0..5) -> arch over ear(6..10) -> sideburn(11..15)
            "ddcba86556678765"
            # front: right temple(16) -> off-center part(20..22) -> swept left bangs(25..31)
            "5443223344554455"
            # left: front-left temple(32) -> sideburn(33..36) -> arch over ear(37..41) -> nape(42..47)
            "56787665568abcdd"
            # back: tapered tousled nape(48..63) exposing warm neck skin on bottom rows
            "ddeedeeeeedeeddd"
        )
    ]

    def head_ring_inner(p, ly, perimeter, side, lx, rw, rh):
        """Fill the inner head ring with seamless hair above the hairline and shaded skin below."""
        cut = hairline[p]
        angle = tau * p / perimeter
        if ly < cut:
            color = _hair_shade(angle, ly, phase=0.6)
            # Soft darker tips right along the hairline edge separate hair from skin.
            if ly == cut - 1:
                color = shift(color, -9)
            return color

        # Base skin with soft top-down lighting and subtle cheek/jaw curvature.
        vert = round((0.45 - ly / 15.0) * 14)
        skin = shift(pal["skin_mid"], vert)
        if ly == cut:
            # Hairline casts a soft warm shadow onto the brow, temples and nape.
            skin = shift(skin, -13)
        elif ly == 15:
            # Bottom jaw/neck edge darkens subtly to meet the head bottom face seamlessly.
            skin = shift(skin, -10)
        return skin

    canvas.fill_ring("head", "inner", head_ring_inner)

    # Paint head top so its perimeter blends continuously into row 0 of all four vertical faces.
    def head_top_inner(lx, ly, rw, rh):
        """Paint sunlit tousled crown hair with an off-center part matching the forehead."""
        dist_edge = min(lx, rw - 1 - lx, ly, rh - 1 - ly)
        # Crown radial angle around the head center flows smoothly to all four edges.
        crown_angle = atan2(ly - 7.5, lx - 7.5)
        crown = shift(_hair_shade(crown_angle, 0, phase=1.1), 10)
        if dist_edge <= 2:
            if ly == dist_edge:
                p_edge = 63 - lx
            elif rh - 1 - ly == dist_edge:
                p_edge = 16 + lx
            elif lx == dist_edge:
                p_edge = ly
            else:
                p_edge = 47 - ly
            edge_col = _hair_shade(tau * p_edge / 64.0, 0, phase=0.6)
            return blend_rgb(edge_col, crown, dist_edge / 3.0)
        # Subtle off-center crown part around (5, 9) aligned with the forehead part.
        d_part = hypot(lx - 5.0, (ly - 9.0) * 0.8)
        if d_part < 1.3:
            return shift(crown, -14)
        if d_part < 4.5:
            return shift(crown, 6)
        return crown

    canvas.fill_face("head", "inner", "up", head_top_inner)

    # Paint softly integrated ears on right and left head sides nestled below the hairline arch.
    ear_rim = blend_rgb(pal["skin_mid"], pal["skin_lit"], 0.45)
    ear_hollow = blend_rgb(pal["skin_mid"], pal["skin_shade"], 0.72)
    for side, ear_x in (("east", 7), ("west", 6)):
        for dy, row_pat in enumerate(("rl ", "rhr", "rhr", " hh")):
            for dx, ch in enumerate(row_pat):
                if ch == " ":
                    continue
                col = (
                    ear_rim
                    if ch == "r"
                    else (pal["skin_mid"] if ch == "l" else ear_hollow)
                )
                canvas.set("head", "inner", side, ear_x + dx, 7 + dy, col)

    # Paint readable, plain friendly facial features on the 16x16 front face.
    face = partial(canvas.set, "head", "inner", "north")
    for lx in range(3, 13):
        if canvas.get("head", "inner", "north", lx, 5)[0] > 140:
            face(lx, 5, blend_rgb(pal["skin_mid"], pal["skin_lit"], 0.7))
    # Gentle warm cheek tint below outer eyes.
    for cx in (2, 3, 12, 13):
        face(cx, 10, blend_rgb(pal["skin_mid"], pal["skin_warm"], 0.55))
        face(cx, 11, blend_rgb(pal["skin_mid"], pal["skin_warm"], 0.30))

    # Expressive arched eyebrows at row 6 (3 texels wide directly above each eye).
    for bx in (3, 4, 5, 10, 11, 12):
        edge = bx in (3, 12)
        col = blend_rgb(pal["brow"], pal["skin_shade"], 0.25) if edge else pal["brow"]
        face(bx, 6, col)

    # Soft upper-eyelid shadow at row 7 for eye depth without harsh outlines.
    for ex in (3, 4, 5, 10, 11, 12):
        face(ex, 7, blend_rgb(pal["skin_mid"], pal["skin_shade"], 0.75))

    # Symmetric forward-looking eyes (3x2 at y=8..9): outer sclera, centered dark pupil, inner hazel iris.
    # Centering the pupil in each 3-texel eye keeps the gaze calm and straight ahead from any distance.
    # Right eye (viewer's left, x=3..5):
    face(3, 8, pal["sclera_shade"])
    face(3, 9, pal["sclera"])
    face(4, 8, pal["pupil"])
    face(4, 9, pal["pupil"])
    face(5, 8, pal["iris_hi"])
    face(5, 9, pal["iris"])
    # Left eye (viewer's right, x=10..12), symmetrically mirrored:
    face(10, 8, pal["iris_hi"])
    face(10, 9, pal["iris"])
    face(11, 8, pal["pupil"])
    face(11, 9, pal["pupil"])
    face(12, 8, pal["sclera_shade"])
    face(12, 9, pal["sclera"])

    # Gentle sculpted nose hint at y=9..10 leaving clean skin above the mouth at y=11.
    face(7, 9, pal["skin_lit"])
    face(8, 9, blend_rgb(pal["skin_mid"], pal["skin_lit"], 0.5))
    face(7, 10, blend_rgb(pal["skin_mid"], pal["skin_shade"], 0.55))
    face(8, 10, blend_rgb(pal["skin_mid"], pal["skin_shade"], 0.75))

    # Plain friendly closed smile at row 12 with subtle lower-lip shadow at row 13.
    face(6, 12, pal["mouth_soft"])
    face(7, 12, pal["mouth"])
    face(8, 12, pal["mouth"])
    face(9, 12, pal["mouth_soft"])
    face(7, 13, blend_rgb(pal["skin_mid"], pal["skin_shade"], 0.40))
    face(8, 13, blend_rgb(pal["skin_mid"], pal["skin_shade"], 0.40))

    # Head bottom: shaded under-jaw/neck skin matching row 15 of front, sides and back.
    def head_bottom_inner(lx, ly, rw, rh):
        """Shade the head underside continuously with the jaw and neck perimeter."""
        if edge := canvas.rim("head", "down", lx, ly):
            return edge
        d_center = hypot(lx - 7.5, ly - 7.5)
        return blend_rgb(pal["skin_deep"], pal["skin_shade"], min(1.0, d_center / 8.0))

    canvas.fill_face("head", "inner", "down", head_bottom_inner)

    # Outer head layer: tousled hair volume (crown tufts, overhanging bangs, temple locks, shaggy nape).
    outer_drop = [
        int(depth, 16)
        for depth in (
            # right: shaggy back hair -> arches high over ear -> temple wisp at front corner
            "ccba864334456545"
            # front: asymmetric tousled fringe overhanging the forehead cleanly above brows
            "5432123445543455"
            # left: temple wisp -> arches over ear -> shaggy back hair
            "545654433468abcc"
            # back: layered tousled locks with slight natural length variation
            "cdcddcdedcddcdcc"
        )
    ]

    def head_ring_outer(p, ly, perimeter, side, lx, rw, rh):
        """Sculpt tousled outer hair locks with binary alpha and soft sunlit tips."""
        cut = outer_drop[p]
        if ly >= cut:
            return None
        if side == "north" and lx in (4, 5) and ly >= 1:
            return None
        angle = tau * p / perimeter
        color = shift(_hair_shade(angle, ly, phase=0.9), 6)
        if ly == cut - 1:
            color = shift(color, -8)
        return color

    canvas.fill_ring("head", "outer", head_ring_outer)

    def head_top_outer(lx, ly, rw, rh):
        """Sculpt layered crown hair volume on the outer top face, leaving the part open."""
        if lx in (4, 5) and 6 <= ly <= 15:
            return None
        if (lx in (0, 15) and ly in (0, 15)) or (lx in (0, 15) and ly in (7, 8)):
            return None
        return shift(canvas.get("head", "inner", "up", lx, ly), 8)

    canvas.fill_face("head", "outer", "up", head_top_outer)


def _paint_traveler_body(canvas):
    """Paint the traveler's weathered wool tunic, linen collar, belt, hem and outer belt pouch."""
    pal = TRAVELER_PALETTE

    def body_ring_inner(p, ly, perimeter, side, lx, rw, rh):
        """Fill torso sides seamlessly with woven wool tunic, leather belt, trim hem and trouser top."""
        weave = _weave_delta(p, ly, perimeter, amp=4)
        # Smooth underarm shadow centered on the narrow right (p=3.5) and left (p=27.5) sides.
        side_ao = 0
        if ly < 9:
            d_side = min(abs(p - 3.5), abs(p - 27.5), abs(p - 51.5))
            side_ao = -round(max(0.0, 1.0 - d_side / 5.5) * 10)

        # Bottom row (y=23) shows trousers peeking below the tunic hem to blend into the legs.
        if ly == 23:
            return shift(pal["pants_mid"], weave // 2 - 6)

        # Worn leather belt wrapping seamlessly across all four torso faces at rows 15..18.
        if 15 <= ly <= 18:
            grain = round(sin(tau * 6 * p / perimeter + ly * 1.3) * 3)
            if ly == 15:
                return shift(pal["leather_hi"], grain - 4)
            if ly == 18:
                return shift(pal["leather_dark"], grain)
            return shift(pal["leather_mid"], grain)

        # Tunic skirt below belt (rows 19..22) with earthy ochre woven trim stripe at row 21.
        if ly >= 19:
            if side == "north" and lx in (7, 8) and ly >= 21:
                return shift(pal["pants_mid"], -4)
            if ly == 19:
                return shift(pal["tunic_low"], weave - 6)
            if ly == 21:
                return shift(pal["trim_ochre"], weave // 2)
            if ly == 22:
                return shift(pal["tunic_deep"], weave // 2)
            pleat = round(sin(tau * 12 * p / perimeter) * 5)
            return shift(pal["tunic_mid"], weave + pleat - 4)

        # Upper wool tunic (rows 0..14) with top-down lighting and seamless gathered waist folds.
        top_light = round((0.55 - ly / 15.0) * 14)
        fold = round(sin(tau * 6 * p / perimeter) * 5) if ly >= 9 else 0
        seam = -9 if (side in ("east", "west") and lx == 4) else 0
        color = shift(pal["tunic_mid"], weave + top_light + fold + side_ao + seam)

        # Back shoulder yoke seam (y=4) and gentle center-back pleat distinguish back from front.
        if side == "south":
            if ly == 4:
                color = shift(color, -12)
            elif ly == 5:
                color = shift(color, 6)
            elif ly > 5 and lx in (7, 8):
                color = shift(color, -8 if lx == 7 else 5)
            if ly == 0 and 4 <= lx <= 11:
                color = shift(pal["linen_low"], weave // 2)
        elif side == "north":
            # Open V-neck with oatmeal linen undertunic and warm neck skin at the collar apex.
            if ly == 0 and 6 <= lx <= 9:
                return pal["skin_mid"]
            if ly == 1 and 7 <= lx <= 8:
                return pal["skin_shade"]
            if (
                (ly == 0 and lx in (4, 5, 10, 11))
                or (ly == 1 and lx in (5, 6, 9, 10))
                or (ly == 2 and 6 <= lx <= 9)
                or (ly == 3 and lx in (7, 8))
            ):
                return shift(pal["linen_mid"], (1 - ly) * 5 + weave // 2)
            # Laced tunic placket running down center front (rows 4..7).
            if 4 <= ly <= 7 and lx in (7, 8):
                if ly in (4, 6):
                    return pal["linen_low"]
                return pal["tunic_deep"]

        return color

    canvas.fill_ring("body", "inner", body_ring_inner)

    # Front aged brass belt buckle (fx=6..9, y=15..18) and back leather belt keeper loop.
    for by in range(15, 19):
        for bx in range(6, 10):
            if bx in (6, 9) or by in (15, 18):
                tone = pal["brass_hi"] if (by == 15 or bx == 6) else pal["brass_low"]
                if bx == 9 and by == 15:
                    tone = pal["brass_mid"]
                canvas.set("body", "inner", "north", bx, by, tone)
            else:
                canvas.set("body", "inner", "north", bx, by, pal["leather_dark"])
    canvas.set("body", "inner", "north", 7, 16, pal["brass_mid"])

    # Back center belt loop (distinct from front buckle).
    for by in range(15, 19):
        canvas.set("body", "inner", "south", 7, by, pal["leather_low"])
        canvas.set("body", "inner", "south", 8, by, pal["leather_dark"])

    # Body top: shoulders match row 0 of front/back/right/left, with neck opening at center.
    def body_top_inner(lx, ly, rw, rh):
        """Fill torso top shoulders and centered neck collar seamlessly with row 0."""
        if edge := canvas.rim("body", "up", lx, ly):
            return edge
        if 5 <= lx <= 10 and 2 <= ly <= 5:
            return pal["skin_shade"]
        if 4 <= lx <= 11 and 1 <= ly <= 6:
            return pal["linen_mid"]
        return shift(pal["tunic_hi"], _weave_delta(lx, ly, 16, amp=3))

    canvas.fill_face("body", "inner", "up", body_top_inner)

    # Body bottom: trousers matching row 23 of all four sides.
    def body_bottom_inner(lx, ly, rw, rh):
        """Fill torso underside seamlessly with trouser top colour."""
        if edge := canvas.rim("body", "down", lx, ly):
            return edge
        return pal["pants_low"]

    canvas.fill_face("body", "inner", "down", body_bottom_inner)

    # Outer body layer: folded oatmeal-lined collar, raised belt buckle & right-hip leather pouch.
    collar_front = (
        (3, 0, "linen_hi"),
        (4, 0, "linen_hi"),
        (5, 0, "linen_mid"),
        (10, 0, "linen_mid"),
        (11, 0, "linen_hi"),
        (12, 0, "linen_hi"),
        (3, 1, "tunic_hi"),
        (4, 1, "linen_mid"),
        (5, 1, "linen_mid"),
        (6, 1, "linen_low"),
        (9, 1, "linen_low"),
        (10, 1, "linen_mid"),
        (11, 1, "linen_mid"),
        (12, 1, "tunic_hi"),
        (4, 2, "tunic_mid"),
        (5, 2, "linen_low"),
        (6, 2, "linen_low"),
        (9, 2, "linen_low"),
        (10, 2, "linen_low"),
        (11, 2, "tunic_mid"),
        (5, 3, "tunic_low"),
        (6, 3, "linen_deep"),
        (9, 3, "linen_deep"),
        (10, 3, "tunic_low"),
    )
    for lx, ly, key in collar_front:
        canvas.set("body", "outer", "north", lx, ly, pal[key])

    for lx in range(3, 13):
        canvas.set("body", "outer", "south", lx, 0, pal["linen_hi"])
        canvas.set(
            "body",
            "outer",
            "south",
            lx,
            1,
            pal["linen_mid"] if 4 <= lx <= 11 else pal["tunic_hi"],
        )
        if 4 <= lx <= 11:
            canvas.set("body", "outer", "south", lx, 2, pal["tunic_mid"])

    for lx in range(3, 13):
        for ly in range(8):
            if (lx in (3, 12) or ly in (0, 7)) and not (6 <= lx <= 9 and ly == 7):
                canvas.set("body", "outer", "up", lx, ly, pal["linen_hi"])

    # Raised brass buckle detail on front outer layer.
    for by in range(15, 19):
        for bx in (6, 9):
            canvas.set(
                "body",
                "outer",
                "north",
                bx,
                by,
                pal["brass_hi"] if bx == 6 else pal["brass_mid"],
            )
    for bx in (7, 8):
        canvas.set("body", "outer", "north", bx, 15, pal["brass_hi"])
        canvas.set("body", "outer", "north", bx, 18, pal["brass_low"])

    # Leather belt pouch wrapping seamlessly across the right-front hip corner:
    # right side lx=5..7 (touching front lx=0) and front lx=0..4, rows 16..21.
    for p_off in range(8):
        p = 5 + p_off
        for ly in range(16, 22):
            if ly == 21 and p_off in (0, 7):
                continue
            if ly == 16:
                col = pal["leather_dark"]
            elif ly == 17:
                col = pal["leather_hi"]
            elif ly == 18:
                col = pal["leather_mid"]
            elif ly == 19:
                col = pal["leather_dark"]
            elif ly == 20:
                col = pal["leather_mid"] if 1 <= p_off <= 6 else pal["leather_low"]
            else:
                col = pal["leather_low"]
            canvas.set_ring("body", "outer", p, ly, col)
    canvas.set("body", "outer", "north", 2, 18, pal["brass_hi"])
    canvas.set("body", "outer", "north", 2, 19, pal["brass_mid"])


def _paint_traveler_arm(canvas, part):
    """Paint a wool sleeve, rolled linen cuff and plain block-shaped hand."""
    pal = TRAVELER_PALETTE
    is_right = part == "right_arm"
    outer_side = "east" if is_right else "west"
    inner_side = "west" if is_right else "east"
    # Center perimeter coordinate of the arm's outward-facing side (right=3.5, left=19.5).
    outer_p = 3.5 if is_right else 19.5

    def arm_ring_inner(p, ly, perimeter, side, lx, rw, rh):
        """Wrap the sleeve and cuff shadow around a solid-color hand."""
        weave = _weave_delta(p, ly, perimeter, amp=4)
        # Smooth wrap-around lighting: outer arm sunlit, inner arm toward torso softly shaded.
        side_bias = _ring_side_bias(p, perimeter, outer_p, hi=7, lo=-10)

        if ly <= 14:
            top_light = round((0.55 - ly / 14.0) * 14)
            # Soft elbow fold around rows 10..11, centered away from side corners.
            elbow = 0
            if side == "south" and ly == 10 and 1 <= lx <= 6:
                elbow = -7
            elif side == "north" and ly == 11 and 1 <= lx <= 6:
                elbow = 5
            if ly == 14:
                return shift(pal["tunic_deep"], weave // 2 + side_bias // 2)
            return shift(pal["tunic_mid"], weave + top_light + side_bias + elbow)

        # Bare wrist and hand (rows 15..23) shaded smoothly across all four vertical faces.
        if ly == 15:
            # Rolled cuff casts a crisp soft shadow onto the wrist right below it.
            return shift(pal["skin_shade"], side_bias // 2 - 8)
        if ly == 16:
            return shift(pal["skin_mid"], side_bias // 2 - 4)

        # Let the faces supply the shading without painted fingers or palm creases.
        return pal["skin_mid"]

    canvas.fill_ring(part, "inner", arm_ring_inner)

    # Arm top: sunlit wool shoulder cap matching row 0 of all four vertical faces.
    def arm_top_inner(lx, ly, rw, rh):
        """Fill shoulder top cap seamlessly with the sleeve top perimeter."""
        if edge := canvas.rim(part, "up", lx, ly):
            return edge
        return shift(pal["tunic_hi"], _weave_delta(lx, ly, 16, amp=3))

    canvas.fill_face(part, "inner", "up", arm_top_inner)

    # The end face continues the same unbroken skin tone as the arm sides.
    canvas.fill_face(part, "inner", "down", lambda *_: pal["skin_mid"])

    # Outer arm layer: rolled oatmeal linen sleeve cuff wrapping seamlessly around rows 12..15.
    def arm_ring_outer(p, ly, perimeter, side, lx, rw, rh):
        """Paint a folded oatmeal-linen cuff with stitched hem and subtle outer button."""
        if not (12 <= ly <= 15):
            return None
        if ly == 15 and side == inner_side and lx in (3, 4):
            return None
        weave = _weave_delta(p, ly, perimeter, amp=3)
        side_bias = _ring_side_bias(p, perimeter, outer_p, hi=6, lo=-8)
        if ly == 12:
            return shift(pal["linen_hi"], weave + side_bias)
        if ly == 13:
            return shift(pal["linen_mid"], weave + side_bias)
        if ly == 14:
            if side == outer_side and lx == 4:
                return pal["leather_mid"]
            return shift(pal["linen_low"], weave + side_bias)
        return shift(pal["linen_deep"], weave // 2 + side_bias)

    canvas.fill_ring(part, "outer", arm_ring_outer)


def _paint_traveler_leg(canvas, part):
    """Paint one leg: charcoal-taupe trousers, worn leather boots and folded outer boot tops."""
    pal = TRAVELER_PALETTE
    is_right = part == "right_leg"
    outer_side = "east" if is_right else "west"
    outer_p = 3.5 if is_right else 19.5

    def leg_ring_inner(p, ly, perimeter, side, lx, rw, rh):
        """Fill leg sides with seamless trousers (0..14) and worn saddle-leather boots (15..23)."""
        weave = _weave_delta(p, ly, perimeter, amp=3)
        # Smooth cosine shading keeps outer legs lit and inner legs softly separated without seams.
        side_bias = _ring_side_bias(p, perimeter, outer_p, hi=6, lo=-10)

        if ly <= 14:
            top_light = round((0.45 - ly / 14.0) * 10)
            knee_y = 9 if is_right else 10
            knee = 0
            if side == "north" and 1 <= lx <= 6:
                if ly == knee_y:
                    knee = 7
                elif ly == knee_y + 1:
                    knee = -8
            elif side == "south" and ly == knee_y and 1 <= lx <= 6:
                knee = -8
            seam = -7 if (side == outer_side and lx == 4) else 0
            if ly == 14:
                return shift(pal["pants_deep"], side_bias // 2)
            return shift(pal["pants_mid"], weave + top_light + side_bias + knee + seam)

        # Worn leather boots (rows 15..23) with periodic leather grain and thick dark sole.
        grain = round(sin(tau * 4 * p / perimeter + ly * 1.1) * 3)
        if ly == 23:
            return shift(pal["leather_dark"], grain - 4)
        if ly == 22:
            return shift(pal["leather_low"], grain - 6)

        col = shift(pal["leather_mid"], grain + side_bias // 2)
        if side == "north":
            if 15 <= ly <= 18 and lx in (3, 4):
                return pal["leather_dark"] if ly % 2 == 1 else pal["trim_ochre"]
            if 19 <= ly <= 21 and 1 <= lx <= 6:
                scuff = 12 if (ly == 20 and 2 <= lx <= 5) else 6
                col = shift(pal["leather_hi"], grain + scuff - 6)
        elif side == "south":
            if 18 <= ly <= 21 and 1 <= lx <= 6:
                col = shift(pal["leather_low"], grain)
        elif ly == 17 and 1 <= lx <= 6:
            col = shift(col, -8)
        return col

    canvas.fill_ring(part, "inner", leg_ring_inner)

    # Leg top: trousers matching row 0 perimeter.
    def leg_top_inner(lx, ly, rw, rh):
        """Fill leg top hip cap seamlessly with trouser colour."""
        if edge := canvas.rim(part, "up", lx, ly):
            return edge
        return pal["pants_mid"]

    canvas.fill_face(part, "inner", "up", leg_top_inner)

    # Leg bottom: worn leather boot sole with recessed arch and perimeter matching row 23.
    def leg_bottom_inner(lx, ly, rw, rh):
        """Fill boot sole underside seamlessly with row 23 and subtle tread relief."""
        if edge := canvas.rim(part, "down", lx, ly):
            return edge
        if ly == 4:
            return shift(pal["leather_dark"], -6)
        return (
            pal["leather_low"]
            if (lx in (2, 5) or ly in (2, 6))
            else pal["leather_dark"]
        )

    canvas.fill_face(part, "inner", "down", leg_bottom_inner)

    # Outer leg layer: folded worn-leather boot tops (rows 13..16) with front lace notch.
    def leg_ring_outer(p, ly, perimeter, side, lx, rw, rh):
        """Paint folded leather boot cuffs with a front tongue notch and outer ankle buckle."""
        if not (13 <= ly <= 16):
            return None
        if side == "north" and lx in (3, 4) and ly == 13:
            return None
        grain = round(sin(tau * 4 * p / perimeter + ly) * 3)
        side_bias = _ring_side_bias(p, perimeter, outer_p, hi=6, lo=-8)
        if ly == 13:
            return shift(pal["leather_hi"], grain + side_bias)
        if ly == 14:
            return shift(pal["leather_mid"], grain + side_bias + 4)
        if ly == 15:
            if side == outer_side and lx == 4:
                return pal["brass_mid"]
            return shift(pal["leather_mid"], grain + side_bias - 4)
        return shift(pal["leather_dark"], grain + side_bias // 2)

    canvas.fill_ring(part, "outer", leg_ring_outer)


def traveler_skin():
    """Generate the 128x128 traveler character skin with deterministic, seam-free painting."""
    canvas = SkinCanvas()
    _paint_traveler_head(canvas)
    _paint_traveler_body(canvas)
    _paint_traveler_arm(canvas, "right_arm")
    _paint_traveler_arm(canvas, "left_arm")
    _paint_traveler_leg(canvas, "right_leg")
    _paint_traveler_leg(canvas, "left_leg")
    return canvas.rows


def build(out: Output) -> None:
    """Collect the skin of the player."""
    out.picture("entity/traveler", traveler_skin())
