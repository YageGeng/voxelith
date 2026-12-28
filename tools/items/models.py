"""Procedurally generate card models for the simple bow and the fishing rod."""

from __future__ import annotations

import math
from dataclasses import dataclass

from common import PACK, Card, Output, model_text

# Bow geometry constants in 1/16 block units.
BOW_CENTER_X = 7.5
BOW_GRIP_Y = 8.0
BOW_GRIP_Z = 4.5
BOW_HALF_SPAN = 14.0  # -6..22 at rest (28 units total)
BOW_GRIP_HALF_HEIGHT = 1.6  # working limb begins at y = 9.6 / 6.4

# Draw stages: (output model name, draw fraction 0..1, target nock Z).
BOW_STAGES: tuple[tuple[str, float, float], ...] = (
    ("simple-bow-rest", 0.0, 9.8),
    ("simple-bow-draw-1", 0.4, 12.2),
    ("simple-bow-draw-2", 0.6, 14.5),
    ("simple-bow-draw-3", 0.8, 16.8),
    ("simple-bow-draw-4", 1.0, 19.0),
)

# Fishing rod geometry constants in 1/16 block units.
ROD_CENTER_X = 7.5
ROD_BASE_Z = 7.5
ROD_TIP_Y = 38.0


@dataclass(frozen=True)
class BowSample:
    """One arc-length sample along the upper limb curve in the YZ plane."""

    y: float
    z: float
    angle_deg: float  # tangent angle from +Y toward +Z


class SimpleBowBuilder:
    """Build mathematically smooth recurve bow card models with constant limb length."""

    def __init__(self, segments: int = 7) -> None:
        """Initialize the builder with segment count per limb."""
        self.segments = segments
        # Calibrate rest limb arc length so the tip lands cleanly at y = 22.0 (-6..22).
        self.limb_length = self._solve_rest_length()

    def _angle_at(self, u: float, bend_deg: float) -> float:
        """Compute stave tangent angle (deg from +Y toward +Z) at normalized position u in [0, 1]."""
        # Smooth stiff fade near grip, working bend mid-limb, gentle S-curve recurve near tip.
        fade = u * u * (3.0 - 2.0 * u)
        working = bend_deg * (0.24 * u + 0.76 * fade)
        recurve = 0.0
        if u > 0.72:
            t = (u - 0.72) / 0.28
            # Smoothstep ease-in avoids a sharp kink right before the horn tip.
            ease = t * t * (3.0 - 2.0 * t)
            recurve = -24.0 * ease
        return working + recurve

    def _trace(
        self, length: float, bend_deg: float, steps: int = 64
    ) -> list[BowSample]:
        """Integrate the upper limb curve from the grip fade-out to the tip."""
        y = BOW_GRIP_Y + BOW_GRIP_HALF_HEIGHT
        z = BOW_GRIP_Z
        ds = length / steps
        samples = [BowSample(y=y, z=z, angle_deg=self._angle_at(0.0, bend_deg))]
        for i in range(1, steps + 1):
            u_mid = (i - 0.5) / steps
            ang = self._angle_at(u_mid, bend_deg)
            rad = math.radians(ang)
            y += ds * math.cos(rad)
            z += ds * math.sin(rad)
            u = i / steps
            samples.append(BowSample(y=y, z=z, angle_deg=self._angle_at(u, bend_deg)))
        return samples

    def _solve_rest_length(self) -> float:
        """Binary-search arc length so rest upper limb tip reaches y = 22.0."""
        low, high = 10.0, 20.0
        for _ in range(40):
            mid = 0.5 * (low + high)
            tip = self._trace(mid, bend_deg=44.0)[-1]
            if tip.y < BOW_GRIP_Y + BOW_HALF_SPAN:
                low = mid
            else:
                high = mid
        return 0.5 * (low + high)

    def _solve_bend_for_nock(self, draw: float, target_nock_z: float) -> float:
        """Compute realistic limb bend angle increasing smoothly with draw."""
        # At rest, brace height comes purely from string between tips (~z=9.8).
        # Under draw, tips sweep steadily toward +Z as the belly flexes deeper.
        return 44.0 + 44.0 * (draw**0.95)

    def _limb_cards(
        self,
        samples: list[BowSample],
        mirror: int,
    ) -> list[Card]:
        """Emit tapered, overlapped cards along one limb (+1 upper, -1 lower)."""
        cards: list[Card] = []
        n = self.segments
        step = (len(samples) - 1) / n
        for seg in range(n):
            i0 = round(seg * step)
            i1 = round((seg + 1) * step)
            p0, p1 = samples[i0], samples[i1]
            # Mirror across y = BOW_GRIP_Y for lower limb.
            y0 = BOW_GRIP_Y + mirror * (p0.y - BOW_GRIP_Y)
            y1 = BOW_GRIP_Y + mirror * (p1.y - BOW_GRIP_Y)
            z0, z1 = p0.z, p1.z
            dy = y1 - y0
            dz = z1 - z0
            seg_len = math.hypot(dy, dz)
            # Overlap ends so thickened slabs interlock seamlessly around curves.
            overlap = 0.34 if seg < n - 1 else 0.14
            half_len = 0.5 * seg_len + overlap
            cy = 0.5 * (y0 + y1)
            cz = 0.5 * (z0 + z1)
            # Card rotation about +X maps local +Y to (cos a, sin a) in YZ.
            # For lower limb, orient segment outward from grip -> tip (negative dy).
            if mirror > 0:
                rot_x = math.degrees(math.atan2(dz, dy))
            else:
                rot_x = math.degrees(math.atan2(-dz, -dy))

            u_mid = (seg + 0.5) / n
            # Limb front-to-back thickness tapers from ~1.35 at grip to ~0.46 at horn tip.
            depth = 1.38 - 0.92 * (u_mid**0.78)
            shade_lo = 0.78 + 0.16 * (seg / n)
            shade_hi = 0.81 + 0.16 * (seg / n)
            # Pair parallel X-flat cards near grip (wider stave), single centered card past mid-limb.
            if seg == 0:
                offsets = (-0.42, 0.42)
            elif seg == 1:
                offsets = (-0.28, 0.28)
            elif seg == 2:
                offsets = (-0.14, 0.14)
            else:
                offsets = (0.0,)
            # Final segment uses dedicated carved horn tip with string groove notch.
            tex = "tip" if seg == n - 1 else "wood"
            uv = [0, 0, 32, 32] if tex == "tip" else [4, 0, 20, 32]
            for dx in offsets:
                x = BOW_CENTER_X + dx
                cards.append(
                    {
                        "texture": tex,
                        "from": [x, cy - half_len, cz - 0.5 * depth],
                        "to": [x, cy + half_len, cz + 0.5 * depth],
                        "uv": uv,
                        "pivot": [x, cy, cz],
                        "rotate": [rot_x, 0, 0],
                        "shade": [shade_lo, shade_hi],
                    }
                )
        return cards

    def _grip_wrap_cards(self) -> list[Card]:
        """Emit wrapped leather/cord grip collar matching ~1.6 wide by ~1.4 thick."""
        y0, y1 = 6.25, 9.75
        z0, z1 = BOW_GRIP_Z - 0.70, BOW_GRIP_Z + 0.70
        return [
            # Left and right X-flat wrap plates (width 6.70..8.30 = 1.60 with 0.5 card thickness).
            {
                "texture": "wrap",
                "from": [6.95, y0, z0],
                "to": [6.95, y1, z1],
                "uv": [0, 0, 32, 32],
                "pivot": [6.95, BOW_GRIP_Y, BOW_GRIP_Z],
                "rotate": [0, 0, 0],
                "shade": [0.76, 0.84],
            },
            {
                "texture": "wrap",
                "from": [8.05, y0, z0],
                "to": [8.05, y1, z1],
                "uv": [0, 0, 32, 32],
                "pivot": [8.05, BOW_GRIP_Y, BOW_GRIP_Z],
                "rotate": [0, 0, 0],
                "shade": [0.76, 0.84],
            },
            # Front (-Z) and back (+Z) wrap faces so grip reads solidly rounded from all sides.
            {
                "texture": "wrap",
                "from": [6.95, y0, z0 + 0.25],
                "to": [8.05, y1, z0 + 0.25],
                "uv": [0, 0, 32, 32],
                "pivot": [BOW_CENTER_X, BOW_GRIP_Y, z0 + 0.25],
                "rotate": [0, 0, 0],
                "shade": [0.72, 0.80],
            },
            {
                "texture": "wrap",
                "from": [6.95, y0, z1 - 0.25],
                "to": [8.05, y1, z1 - 0.25],
                "uv": [0, 0, 32, 32],
                "pivot": [BOW_CENTER_X, BOW_GRIP_Y, z1 - 0.25],
                "rotate": [0, 0, 0],
                "shade": [0.80, 0.88],
            },
        ]

    def _string_card(
        self, a: tuple[float, float], b: tuple[float, float], width: float = 0.24
    ) -> Card:
        """Emit one taut bowstring card between two (y, z) points."""
        dy = b[0] - a[0]
        dz = b[1] - a[1]
        length = math.hypot(dy, dz)
        cy = 0.5 * (a[0] + b[0])
        cz = 0.5 * (a[1] + b[1])
        rot_x = math.degrees(math.atan2(dz, dy))
        return {
            "texture": "string",
            "from": [BOW_CENTER_X, cy - 0.5 * length, cz - 0.5 * width],
            "to": [BOW_CENTER_X, cy + 0.5 * length, cz + 0.5 * width],
            "uv": [8, 0, 24, 32],
            "pivot": [BOW_CENTER_X, cy, cz],
            "rotate": [rot_x, 0, 0],
            "shade": [0.92, 0.98],
        }

    def _arrow_cards(self, nock_z: float) -> list[Card]:
        """Emit a 20.0-unit arrow extending generously past the bow riser at full draw."""
        arrow_len = 20.0
        rear_z = (
            nock_z - 0.20
        )  # keep string apex strictly max +Z for engine nock anchor
        tip_z = rear_z - arrow_len
        arrow_x = 6.52  # rest cleanly just left of the wrapped grip
        arrow_y = BOW_GRIP_Y + 0.05
        head_start = tip_z
        head_end = tip_z + 2.8
        fletch_start = rear_z - 3.6
        fletch_end = rear_z - 0.20
        return [
            # Wooden shaft (~0.44 tall, running from behind flint head to string nock)
            {
                "texture": "shaft",
                "from": [arrow_x, arrow_y - 0.22, head_end - 0.5],
                "to": [arrow_x, arrow_y + 0.22, rear_z],
                "uv": [0, 8, 32, 24],
                "pivot": [arrow_x, arrow_y, 0.5 * (head_end + rear_z)],
                "rotate": [0, 0, 0],
                "shade": [0.88, 1.0],
            },
            # Vertical X-flat flint broadhead pointing toward -Z (u=31 is -Z)
            {
                "texture": "head",
                "from": [arrow_x, arrow_y - 0.90, head_start],
                "to": [arrow_x, arrow_y + 0.90, head_end],
                "uv": [0, 0, 32, 32],
                "pivot": [arrow_x, arrow_y, 0.5 * (head_start + head_end)],
                "rotate": [0, 0, 0],
                "shade": [0.90, 1.0],
            },
            # Upper feather fletching vane (top half of arrow_fletch, quill along bottom edge)
            {
                "texture": "fletch",
                "from": [arrow_x, arrow_y + 0.10, fletch_start],
                "to": [arrow_x, arrow_y + 0.96, fletch_end],
                "uv": [0, 0, 32, 16],
                "pivot": [arrow_x, arrow_y + 0.10, 0.5 * (fletch_start + fletch_end)],
                "rotate": [0, 0, 0],
                "shade": [0.86, 1.0],
            },
            # Lower feather fletching vane (mirrored bottom half, quill along top edge)
            {
                "texture": "fletch",
                "from": [arrow_x, arrow_y - 0.96, fletch_start],
                "to": [arrow_x, arrow_y - 0.10, fletch_end],
                "uv": [0, 16, 32, 32],
                "pivot": [arrow_x, arrow_y - 0.10, 0.5 * (fletch_start + fletch_end)],
                "rotate": [0, 0, 0],
                "shade": [0.76, 0.90],
            },
        ]

    def build_stage(
        self, draw: float, target_nock_z: float
    ) -> tuple[dict[str, str], list[Card]]:
        """Build one bow model stage and return its textures and cards."""
        # Smoothly reduce step when joining the tip segment so the outer bow arc reads seamlessly.
        bend_deg = self._solve_bend_for_nock(draw, target_nock_z)
        samples = self._trace(self.limb_length, bend_deg)
        # Anchor string tightly inside the carved string groove on the inner (+Z) side of the horn tip.
        groove = samples[-4]
        upper_nock = (groove.y, groove.z + 0.14)
        lower_nock = (BOW_GRIP_Y - (upper_nock[0] - BOW_GRIP_Y), upper_nock[1])

        textures = {
            "wood": "item3d/bow_wood",
            "tip": "item3d/bow_tip",
            "wrap": "item3d/rope",
            "string": "item3d/bow_string",
        }
        cards: list[Card] = []
        cards.extend(self._grip_wrap_cards())
        cards.extend(self._limb_cards(samples, mirror=+1))
        cards.extend(self._limb_cards(samples, mirror=-1))
        if draw <= 0.0:
            # Rest bow: straight taut string vertically between the two horn notches.
            cards.append(self._string_card(lower_nock, upper_nock, width=0.22))
            nock_z = upper_nock[1]
        else:
            textures.update(
                {
                    "shaft": "item3d/arrow_shaft",
                    "head": "item3d/arrow_head",
                    "fletch": "item3d/arrow_fletch",
                }
            )
            nock_z = target_nock_z
            center_nock = (BOW_GRIP_Y, nock_z)
            cards.append(self._string_card(center_nock, upper_nock, width=0.24))
            cards.append(self._string_card(lower_nock, center_nock, width=0.24))
            cards.extend(self._arrow_cards(nock_z))

        return textures, cards


class FishingRodBuilder:
    """Build a gracefully tapering, slightly curved hazel/ash fishing rod card model."""

    def __init__(self, segments: int = 10) -> None:
        """Initialize the fishing rod builder."""
        self.segments = segments

    def _trace(self, steps: int = 80) -> list[tuple[float, float]]:
        """Trace shaft centerline from y=5.0 to exactly y=38.0 with gentle forward (-Z) droop."""
        y_start, y_end = 5.0, ROD_TIP_Y
        points: list[tuple[float, float]] = []
        for i in range(steps + 1):
            u = i / steps
            y = y_start + (y_end - y_start) * u
            # Smooth progressive bend forward toward -Z (total ~5.6 units at tip).
            z = ROD_BASE_Z - 5.6 * (u**2.15)
            points.append((y, z))
        return points

    def build_model(self) -> tuple[dict[str, str], list[Card]]:
        """Build the fishing rod card model and return (textures, cards, diagnostics)."""
        textures = {
            "wood": "item3d/rod_wood",
            "wrap": "item3d/rope",
            "ring": "item3d/rod_ring",
        }
        cards: list[Card] = []

        # Hemp-wrapped grip collar around y=0.2..5.2, ~1.6 units wide & deep.
        y0, y1 = 0.25, 5.25
        for x in (ROD_CENTER_X - 0.55, ROD_CENTER_X + 0.55):
            cards.append(
                {
                    "texture": "wrap",
                    "from": [x, y0, ROD_BASE_Z - 0.80],
                    "to": [x, y1, ROD_BASE_Z + 0.80],
                    "uv": [0, 0, 32, 32],
                    "pivot": [x, 2.75, ROD_BASE_Z],
                    "rotate": [0, 0, 0],
                    "shade": [0.76, 0.88],
                }
            )
        for z in (ROD_BASE_Z - 0.55, ROD_BASE_Z + 0.55):
            cards.append(
                {
                    "texture": "wrap",
                    "from": [ROD_CENTER_X - 0.80, y0, z],
                    "to": [ROD_CENTER_X + 0.80, y1, z],
                    "uv": [0, 0, 32, 32],
                    "pivot": [ROD_CENTER_X, 2.75, z],
                    "rotate": [0, 0, 0],
                    "shade": [0.72, 0.86],
                }
            )

        points = self._trace()
        n = self.segments
        step = (len(points) - 1) / n
        ring_positions: list[tuple[float, float, float]] = []

        for seg in range(n):
            p0 = points[round(seg * step)]
            p1 = points[round((seg + 1) * step)]
            y_a, z_a = p0
            y_b, z_b = p1
            dy = y_b - y_a
            dz = z_b - z_a
            seg_len = math.hypot(dy, dz)
            cy = 0.5 * (y_a + y_b)
            cz = 0.5 * (z_a + z_b)
            rot_x = math.degrees(math.atan2(dz, dy))
            overlap = 0.35 if seg < n - 1 else 0.0
            # Keep the tip segment top strictly <= ROD_TIP_Y so it is the unambiguous highest vertex.
            half_len = 0.5 * seg_len + overlap
            u_mid = (seg + 0.5) / n
            # Taper from ~1.30 at grip collar down to ~0.40 at rod tip.
            width = 1.30 - 0.90 * (u_mid**0.72)
            shade_lo = 0.78 + 0.14 * (seg / n)
            shade_hi = 0.82 + 0.14 * (seg / n)

            # On final segment, trim half-length slightly so rotated corner lands cleanly at y=38.0.
            top_adjust = 0.0
            if seg == n - 1:
                corner_raise = 0.5 * width * abs(math.sin(math.radians(rot_x)))
                top_adjust = -corner_raise
            cy_card = cy + top_adjust

            # X-flat card carries Z depth & bend profile.
            cards.append(
                {
                    "texture": "wood",
                    "from": [ROD_CENTER_X, cy_card - half_len, cz - 0.5 * width],
                    "to": [ROD_CENTER_X, cy_card + half_len, cz + 0.5 * width],
                    "uv": [6, 0, 26, 32],
                    "pivot": [ROD_CENTER_X, cy_card, cz],
                    "rotate": [rot_x, 0, 0],
                    "shade": [shade_lo, shade_hi],
                }
            )
            # Crossed Z-flat card gives full 3D branch volume from front/back views.
            cards.append(
                {
                    "texture": "wood",
                    "from": [ROD_CENTER_X - 0.5 * width, cy_card - half_len, cz],
                    "to": [ROD_CENTER_X + 0.5 * width, cy_card + half_len, cz],
                    "uv": [6, 0, 26, 32],
                    "pivot": [ROD_CENTER_X, cy_card, cz],
                    "rotate": [rot_x, 0, 0],
                    "shade": [shade_lo * 0.96, shade_hi * 0.96],
                }
            )
            if seg in (3, 6, 8):
                ring_positions.append((y_b, z_b, rot_x))

        # Three delicate line guide rings lashed tightly to the forward (-Z) underside of the rod.
        for idx, (ry, rz, rrot) in enumerate(ring_positions):
            ring_scale = 1.0 - 0.14 * idx
            # Whipping sits on +Z side (u=0..10), so overlap shaft center slightly for solid join.
            rz_off = rz - 0.58 * ring_scale - 0.08
            h = 1.0 * ring_scale
            w = 1.2 * ring_scale
            cards.append(
                {
                    "texture": "ring",
                    "from": [ROD_CENTER_X, ry - 0.5 * h, rz_off - 0.5 * w],
                    "to": [ROD_CENTER_X, ry + 0.5 * h, rz_off + 0.5 * w],
                    "uv": [0, 0, 32, 32],
                    "pivot": [ROD_CENTER_X, ry, rz_off],
                    "rotate": [rrot, 0, 0],
                    "shade": [0.85, 0.96],
                }
            )

        # Two tiny bark branchlet stubs for authentic peeled hazel-twig character.
        for sy, sz, pitch, side in ((14.2, 7.22, -46.0, 1.0), (23.6, 6.22, 40.0, -1.0)):
            cards.append(
                {
                    "texture": "wood",
                    "from": [ROD_CENTER_X + 0.12 * side, sy - 0.42, sz - 0.22],
                    "to": [ROD_CENTER_X + 0.12 * side, sy + 0.42, sz + 0.22],
                    "uv": [8, 0, 20, 20],
                    "pivot": [ROD_CENTER_X + 0.12 * side, sy, sz],
                    "rotate": [pitch, 10.0 * side, 0],
                    "shade": [0.74, 0.88],
                }
            )

        return textures, cards


def build(out: Output) -> None:
    """Emit all procedurally calculated bow and fishing-rod card models."""
    bow = SimpleBowBuilder(segments=7)
    for name, draw, nock_z in BOW_STAGES:
        textures, cards = bow.build_stage(draw, nock_z)
        out.add(f"{PACK}/models/{name}.json", model_text(textures, cards).encode())

    rod = FishingRodBuilder(segments=10)
    textures, cards = rod.build_model()
    out.add(f"{PACK}/models/fishing-rod.json", model_text(textures, cards).encode())
