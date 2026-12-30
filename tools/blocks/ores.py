"""Paint ore overlay sheets, quartz vein blocks, and ore-bearing loose stone variants."""

from __future__ import annotations

import math
import random
from collections.abc import Callable
from dataclasses import dataclass
from functools import partial

from blocks.litter import loose_stones, loose_stones_top
from canvas import (
    RGB,
    SIZE,
    Grid,
    blank_canvas,
    blend_rgb,
    paint_pixel,
    periodic_field,
    shift,
)
from common import TEXTURES, Output

# Four ore grades with target opaque pixel fractions (ore body + dark recessed edge).
# The brief asks for roughly 8%, 16%, 28%, and 42% visible area.
ORE_GRADES: tuple[tuple[str, float], ...] = (
    ("poor", 0.085),
    ("medium", 0.165),
    ("rich", 0.285),
    ("bountiful", 0.420),
)

# All ten ore overlay identifiers (matching block/ore_<ore>_<grade>.png).
OVERLAY_ORES: tuple[str, ...] = (
    "native_copper",
    "malachite",
    "cassiterite",
    "sphalerite",
    "bismuthinite",
    "silver",
    "gold",
    "hematite",
    "magnetite",
    "coal",
)

# Nine ores that generate surface indicator loose stones.
STONE_ORES: tuple[str, ...] = (
    "native_copper",
    "malachite",
    "cassiterite",
    "sphalerite",
    "bismuthinite",
    "hematite",
    "magnetite",
    "coal",
    "quartz",
)

# Footprints on loose_stones_top matching assets/content/base/blocks/loose-stones.json.
LOOSE_STONE_REGIONS: tuple[tuple[int, int, int, int], ...] = (
    (18, 2, 30, 14),
    (2, 18, 16, 28),
    (6, 4, 14, 12),
    (20, 20, 28, 30),
)


@dataclass(frozen=True)
class OreStyle:
    """Color ramp, dark seating border, morphology, and crystal palette for one ore."""

    rim: RGB
    dark: RGB
    mid: RGB
    light: RGB
    glint: RGB
    accent: RGB | None
    accent_share: float
    # Morphology hint: "chunky", "banded", "needles", "filaments", "pockets", "seams"
    shape: str
    crystal_dark: RGB
    crystal_mid: RGB
    crystal_light: RGB
    crystal_glint: RGB
    # Stone indicator colors (dominant bold spot + bright fleck)
    stone_rim: RGB
    stone_mid: RGB
    stone_hi: RGB


ORE_STYLES: dict[str, OreStyle] = {
    "native_copper": OreStyle(
        rim=(54, 24, 16),
        dark=(136, 56, 30),
        mid=(208, 102, 54),
        light=(240, 152, 92),
        glint=(255, 204, 142),
        accent=(76, 154, 128),
        accent_share=0.22,
        shape="chunky",
        crystal_dark=(118, 48, 26),
        crystal_mid=(224, 122, 66),
        crystal_light=(248, 178, 114),
        crystal_glint=(255, 232, 196),
        stone_rim=(64, 28, 18),
        stone_mid=(218, 112, 58),
        stone_hi=(88, 174, 140),
    ),
    "malachite": OreStyle(
        rim=(16, 38, 26),
        dark=(26, 86, 56),
        mid=(48, 142, 94),
        light=(102, 186, 128),
        glint=(168, 222, 176),
        accent=(22, 64, 42),
        accent_share=0.30,
        shape="banded",
        crystal_dark=(22, 76, 48),
        crystal_mid=(56, 166, 108),
        crystal_light=(132, 212, 154),
        crystal_glint=(212, 246, 216),
        stone_rim=(18, 42, 28),
        stone_mid=(48, 154, 98),
        stone_hi=(128, 206, 146),
    ),
    "cassiterite": OreStyle(
        rim=(26, 20, 16),
        dark=(38, 28, 22),
        mid=(72, 50, 36),
        light=(118, 86, 62),
        glint=(216, 188, 144),
        accent=(166, 134, 94),
        accent_share=0.14,
        shape="pockets",
        crystal_dark=(36, 24, 18),
        crystal_mid=(96, 68, 46),
        crystal_light=(168, 132, 94),
        crystal_glint=(244, 224, 188),
        stone_rim=(24, 18, 14),
        stone_mid=(58, 38, 26),
        stone_hi=(204, 168, 118),
    ),
    "sphalerite": OreStyle(
        rim=(46, 28, 14),
        dark=(116, 72, 24),
        mid=(176, 124, 42),
        light=(224, 176, 72),
        glint=(252, 228, 136),
        accent=(86, 52, 20),
        accent_share=0.18,
        shape="chunky",
        crystal_dark=(112, 68, 20),
        crystal_mid=(198, 144, 48),
        crystal_light=(242, 204, 98),
        crystal_glint=(255, 244, 196),
        stone_rim=(52, 32, 14),
        stone_mid=(188, 132, 42),
        stone_hi=(246, 212, 108),
    ),
    "bismuthinite": OreStyle(
        rim=(28, 30, 38),
        dark=(66, 72, 84),
        mid=(118, 124, 138),
        light=(168, 174, 188),
        glint=(222, 226, 238),
        accent=(128, 102, 152),
        accent_share=0.22,
        shape="needles",
        crystal_dark=(78, 96, 118),
        crystal_mid=(146, 112, 154),
        crystal_light=(138, 196, 192),
        crystal_glint=(238, 216, 174),
        stone_rim=(30, 30, 38),
        stone_mid=(96, 104, 122),
        stone_hi=(168, 128, 182),
    ),
    "silver": OreStyle(
        rim=(46, 52, 62),
        dark=(122, 132, 146),
        mid=(186, 196, 208),
        light=(226, 234, 242),
        glint=(252, 254, 255),
        accent=None,
        accent_share=0.0,
        shape="filaments",
        crystal_dark=(118, 128, 142),
        crystal_mid=(198, 208, 220),
        crystal_light=(238, 244, 250),
        crystal_glint=(255, 255, 255),
        stone_rim=(44, 50, 60),
        stone_mid=(194, 204, 216),
        stone_hi=(246, 250, 255),
    ),
    "gold": OreStyle(
        rim=(62, 40, 14),
        dark=(156, 110, 28),
        mid=(218, 172, 52),
        light=(248, 216, 98),
        glint=(255, 246, 188),
        accent=(188, 186, 174),
        accent_share=0.08,
        shape="pockets",
        crystal_dark=(148, 104, 24),
        crystal_mid=(232, 186, 58),
        crystal_light=(252, 228, 126),
        crystal_glint=(255, 252, 220),
        stone_rim=(68, 44, 16),
        stone_mid=(224, 178, 54),
        stone_hi=(255, 234, 142),
    ),
    "hematite": OreStyle(
        rim=(46, 20, 18),
        dark=(104, 38, 32),
        mid=(158, 58, 44),
        light=(198, 92, 68),
        glint=(228, 138, 112),
        accent=(76, 36, 36),
        accent_share=0.18,
        shape="seams",
        crystal_dark=(76, 28, 28),
        crystal_mid=(148, 54, 48),
        crystal_light=(208, 106, 92),
        crystal_glint=(242, 198, 188),
        stone_rim=(48, 20, 18),
        stone_mid=(166, 58, 44),
        stone_hi=(218, 108, 82),
    ),
    "magnetite": OreStyle(
        rim=(16, 20, 30),
        dark=(28, 36, 52),
        mid=(48, 62, 86),
        light=(84, 106, 140),
        glint=(146, 174, 212),
        accent=(36, 46, 66),
        accent_share=0.15,
        shape="chunky",
        crystal_dark=(26, 36, 54),
        crystal_mid=(60, 80, 116),
        crystal_light=(112, 144, 190),
        crystal_glint=(198, 220, 246),
        stone_rim=(16, 20, 30),
        stone_mid=(42, 56, 84),
        stone_hi=(116, 148, 192),
    ),
    "coal": OreStyle(
        rim=(18, 18, 22),
        dark=(26, 27, 32),
        mid=(44, 46, 52),
        light=(78, 82, 90),
        glint=(128, 134, 146),
        accent=(56, 56, 62),
        accent_share=0.12,
        shape="seams",
        crystal_dark=(22, 24, 28),
        crystal_mid=(54, 58, 68),
        crystal_light=(108, 114, 128),
        crystal_glint=(184, 192, 206),
        stone_rim=(16, 16, 20),
        stone_mid=(32, 34, 40),
        stone_hi=(104, 110, 122),
    ),
}

# Subtle bismuth iridescence accents layered over acicular lead-grey needles.
BISMUTH_IRIDESCENCE: tuple[RGB, ...] = (
    (138, 104, 164),
    (84, 148, 148),
    (168, 134, 96),
)

# Palette for quartz loose-stone indicator spots.
QUARTZ_STONE_COLORS: tuple[RGB, RGB, RGB] = (
    (112, 126, 140),
    (226, 234, 242),
    (252, 254, 255),
)


# The middle of an ellipse, its radius, its stretch along both axes, and how far it is turned.
type Blob = tuple[float, float, float, float, float, float, float]
# The color of a pocket of ore at an offset from its middle, if it is not the usual one.
type Shade = Callable[[int, int], RGB | None]


class OverlayPainter:
    """Grow ore out of a score field until it covers as much of the rock as its grade asks for."""

    def __init__(self, ore: str, grade: str, target_cover: float) -> None:
        """Store what one overlay shows, and how much of it."""
        self.ore = ore
        self.grade = grade
        self.target_cover = target_cover

    @staticmethod
    def _scatter(
        rng: random.Random,
        count: int,
        radius_range: tuple[float, float],
        stretch_ranges: tuple[tuple[float, float], tuple[float, float]],
        min_dist: float,
        angle_range: tuple[float, float],
        shrink: float,
    ) -> list[Blob]:
        """Place wrap-around ellipses by rejection, each a little smaller than the last."""
        blobs: list[Blob] = []
        attempts = 0
        while len(blobs) < count and attempts < 400:
            attempts += 1
            cx = rng.uniform(0.0, SIZE)
            cy = rng.uniform(0.0, SIZE)
            if attempts < 220 and any(
                math.hypot(
                    min(abs(cx - bx), SIZE - abs(cx - bx)),
                    min(abs(cy - by), SIZE - abs(cy - by)),
                )
                < min_dist
                for bx, by, *_ in blobs
            ):
                continue
            r = rng.uniform(*radius_range) - len(blobs) * shrink
            sx = rng.uniform(*stretch_ranges[0])
            sy = rng.uniform(*stretch_ranges[1])
            rot = rng.uniform(*angle_range)
            blobs.append((cx, cy, max(1.2, r), sx, sy, math.cos(rot), math.sin(rot)))
        return blobs

    def _grow(self, raw: list[list[float]]) -> list[list[bool]]:
        """Cut the scores off where the ore and its dark rim cover the target."""
        # Reserve room for the 1-pixel dark seating edge around each contiguous patch.
        rim_factor = {
            "poor": 0.56,
            "medium": 0.62,
            "rich": 0.68,
            "bountiful": 0.74,
        }[self.grade]
        target_body = self.target_cover * rim_factor

        # Sweep threshold using binary search over actual dilated opaque coverage.
        flat = sorted(raw[y][x] for y in range(SIZE) for x in range(SIZE))
        lo, hi = 0, len(flat) - 1
        best_mask: list[list[bool]] = [[False] * SIZE for _ in range(SIZE)]
        best_err = 999.0
        for _ in range(18):
            mid = (lo + hi) // 2
            thr = flat[mid]
            candidate = [[raw[y][x] >= thr for x in range(SIZE)] for y in range(SIZE)]
            candidate = self._prune_singletons(candidate)
            total_cover = self._opaque_fraction(candidate)
            body_cover = sum(
                candidate[y][x] for y in range(SIZE) for x in range(SIZE)
            ) / (SIZE * SIZE)
            err = abs(total_cover - self.target_cover) + 0.25 * abs(
                body_cover - target_body
            )
            if err < best_err:
                best_err = err
                best_mask = candidate
            if total_cover > self.target_cover:
                lo = mid + 1
            else:
                hi = mid - 1
        return best_mask

    def _blob_max(
        self,
        x: int,
        y: int,
        blobs: list[Blob],
    ) -> float:
        """Compute toroidal soft-max closeness to a list of individually rotated ellipses."""
        best = -2.0
        for cx, cy, r, sx, sy, ca, sa in blobs:
            dx = x - cx
            dy = y - cy
            if dx > SIZE / 2:
                dx -= SIZE
            elif dx < -SIZE / 2:
                dx += SIZE
            if dy > SIZE / 2:
                dy -= SIZE
            elif dy < -SIZE / 2:
                dy += SIZE
            rx = (dx * ca + dy * sa) / max(0.7, sx)
            ry = (-dx * sa + dy * ca) / max(0.7, sy)
            val = 1.0 - math.hypot(rx, ry) / max(1.0, r)
            best = max(best, val)
        return best

    @staticmethod
    def _prune_singletons(mask: list[list[bool]]) -> list[list[bool]]:
        """Drop isolated 1-pixel specks so veins stay cohesive and chunky."""
        out = [row[:] for row in mask]
        for y in range(SIZE):
            for x in range(SIZE):
                if not mask[y][x]:
                    continue
                n = sum(
                    mask[(y + dy) % SIZE][(x + dx) % SIZE]
                    for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))
                )
                if n == 0:
                    out[y][x] = False
        return out

    @staticmethod
    def _opaque_fraction(mask: list[list[bool]]) -> float:
        """Measure the fraction of pixels covered by ore body or its 4-neighbour dark edge."""
        total = 0
        for y in range(SIZE):
            for x in range(SIZE):
                if mask[y][x] or any(
                    mask[(y + dy) % SIZE][(x + dx) % SIZE]
                    for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))
                ):
                    total += 1
        return total / (SIZE * SIZE)


class OreOverlayPainter(OverlayPainter):
    """Build deterministic seamless ore overlay masks and paint mineral textures."""

    def __init__(self, ore: str, grade: str, target_cover: float) -> None:
        """Store ore styling and grade coverage target for one overlay variant."""
        super().__init__(ore, grade, target_cover)
        self.style = ORE_STYLES[ore]
        # Share the underlying rock pattern seed per ore so grades visually grow in place.
        # Fresh RNG instances are created on every paint() call so plain and crystal
        # variants never share mutable random state.
        self.seed_key = "gold_v2" if ore == "gold" else ore
        self.rng = random.Random()
        self.grade_rng = random.Random()

    def _mask(self) -> list[list[bool]]:
        """Generate a toroidal boolean ore-body mask whose dilated footprint hits target_cover."""
        shape = self.style.shape
        if shape == "filaments":
            raw = self._filament_score()
        elif shape == "needles":
            raw = self._needle_score()
        elif shape == "seams":
            raw = self._seam_score()
        elif shape == "banded":
            raw = self._banded_score()
        elif shape == "pockets":
            raw = self._pocket_score()
        else:
            raw = self._chunky_score()
        return self._grow(raw)

    def _chunky_score(self) -> list[list[float]]:
        """Score irregular clustered mineral lobes without diagonal or grid repetition."""
        base = periodic_field(self.rng, ((16, 0.55), (8, 0.90), (4, 0.50), (2, 0.14)))
        detail = periodic_field(self.rng, ((4, 0.65), (2, 0.35)))
        score = [[0.0] * SIZE for _ in range(SIZE)]
        blobs = self._clustered_blobs(
            count=6, radius_range=(2.8, 5.0), stretch_range=(0.75, 1.45), min_dist=6.5
        )
        for y in range(SIZE):
            for x in range(SIZE):
                b = self._blob_max(x, y, blobs)
                score[y][x] = b * 0.95 + base[y][x] * 0.60 + detail[y][x] * 0.16
        return score

    def _banded_score(self) -> list[list[float]]:
        """Score broad irregular botryoidal malachite pockets suitable for concentric banding."""
        base = periodic_field(self.rng, ((16, 0.65), (8, 0.95), (4, 0.45)))
        score = [[0.0] * SIZE for _ in range(SIZE)]
        blobs = self._clustered_blobs(
            count=5, radius_range=(3.4, 5.6), stretch_range=(0.80, 1.50), min_dist=7.5
        )
        for y in range(SIZE):
            for x in range(SIZE):
                b = self._blob_max(x, y, blobs)
                score[y][x] = b * 0.92 + base[y][x] * 0.62
        return score

    def _seam_score(self) -> list[list[float]]:
        """Score irregular horizontal-ish broken mineral lenses for coal and hematite."""
        base = periodic_field(self.rng, ((16, 0.60), (8, 0.90), (4, 0.50)))
        detail = periodic_field(self.rng, ((4, 0.70), (2, 0.25)))
        # Elongated low-angle lenses read as fractured seams without rigid zig-zag waves.
        lenses = self._clustered_blobs(
            count=5,
            radius_range=(2.6, 4.4),
            stretch_range=(1.45, 2.15),
            min_dist=7.5,
            angle_range=(-0.38, 0.38),
        )
        score = [[0.0] * SIZE for _ in range(SIZE)]
        for y in range(SIZE):
            for x in range(SIZE):
                b = self._blob_max(x, y, lenses)
                score[y][x] = b * 0.96 + base[y][x] * 0.54 + detail[y][x] * 0.18
        return score

    def _pocket_score(self) -> list[list[float]]:
        """Score varied clustered pockets gathered into asymmetric host-rock nests."""
        base = periodic_field(self.rng, ((16, 0.50), (8, 0.90), (4, 0.60), (2, 0.18)))
        # Anchor 3 primary nests and place satellite pockets around each for true clustering.
        anchors = self._clustered_blobs(
            count=3, radius_range=(2.8, 3.8), stretch_range=(0.8, 1.3), min_dist=9.0
        )
        blobs = list(anchors)
        for cx, cy, r, _sx, _sy, _ca, _sa in anchors:
            for _ in range(3):
                ang = self.rng.uniform(0.0, math.tau)
                dist = self.rng.uniform(3.2, 6.2)
                sx = (cx + math.cos(ang) * dist) % SIZE
                sy = (cy + math.sin(ang) * dist) % SIZE
                sr = r * self.rng.uniform(0.55, 0.85)
                rot = self.rng.uniform(0.0, math.pi)
                blobs.append(
                    (
                        sx,
                        sy,
                        sr,
                        self.rng.uniform(0.75, 1.35),
                        self.rng.uniform(0.75, 1.20),
                        math.cos(rot),
                        math.sin(rot),
                    )
                )
        score = [[0.0] * SIZE for _ in range(SIZE)]
        for y in range(SIZE):
            for x in range(SIZE):
                b = self._blob_max(x, y, blobs)
                score[y][x] = b * 1.10 + base[y][x] * 0.44
        return score

    def _needle_score(self) -> list[list[float]]:
        """Score radiating acicular shard bundles clustered organically in 2D space."""
        canvas = [[0.0] * SIZE for _ in range(SIZE)]
        base = periodic_field(self.rng, ((8, 0.60), (4, 0.40)))
        centers = self._clustered_blobs(
            count=5, radius_range=(1.0, 1.0), stretch_range=(1.0, 1.0), min_dist=7.5
        )
        for rank, (cx, cy, _r, _sx, _sy, _ca, _sa) in enumerate(centers):
            base_angle = self.rng.uniform(0.0, math.tau)
            needles = 7
            for i in range(needles):
                ang = (
                    base_angle
                    + (i - needles / 2) * 0.22
                    + self.rng.uniform(-0.08, 0.08)
                )
                length = self.rng.uniform(5.0, 10.5)
                priority = 1.65 - rank * 0.10 - abs(i - needles / 2) * 0.05
                steps = max(5, int(length * 2.5))
                for s in range(steps + 1):
                    t = s / steps
                    px = cx + math.cos(ang) * length * (t - 0.35)
                    py = cy + math.sin(ang) * length * (t - 0.35)
                    strength = priority * (1.0 - 0.36 * t)
                    for oy in (0, 1):
                        for ox in (0, 1):
                            if t > 0.72 and (ox or oy):
                                continue
                            tx = (round(px) + ox) % SIZE
                            ty = (round(py) + oy) % SIZE
                            val = strength - 0.10 * (ox + oy)
                            canvas[ty][tx] = max(canvas[ty][tx], val)
        for y in range(SIZE):
            for x in range(SIZE):
                canvas[y][x] += base[y][x] * 0.20
        return canvas

    def _filament_score(self) -> list[list[float]]:
        """Score winding branching silver wire filaments kept slender across all four grades."""
        canvas = [[0.0] * SIZE for _ in range(SIZE)]
        base = periodic_field(self.rng, ((8, 0.45), (4, 0.25)))
        # Draw 9 meandering slender veins with varied angles so bountiful adds branches, not blobs.
        for v_idx in range(9):
            x = self.rng.uniform(0, SIZE)
            y = self.rng.uniform(0, SIZE)
            ang = self.rng.uniform(0, math.tau)
            priority = 1.95 - v_idx * 0.14
            length = self.rng.randint(18, 28)
            for step in range(length):
                t = step / length
                ang += (
                    self.rng.uniform(-0.28, 0.28) + math.sin(step * 0.5 + v_idx) * 0.18
                )
                x += math.cos(ang) * 0.88
                y += math.sin(ang) * 0.88
                w = priority * (1.0 - 0.18 * abs(t - 0.5))
                ix, iy = round(x) % SIZE, round(y) % SIZE
                for dy in (-1, 0, 1):
                    for dx in (-1, 0, 1):
                        d = math.hypot(dx, dy)
                        if d <= 1.05:
                            val = w - d * 0.46
                            tx, ty = (ix + dx) % SIZE, (iy + dy) % SIZE
                            canvas[ty][tx] = max(canvas[ty][tx], val)
                if step in (5, 11, 17):
                    bx, by = x, y
                    bang = (
                        ang
                        + self.rng.choice((-1.05, 1.05))
                        + self.rng.uniform(-0.2, 0.2)
                    )
                    for bstep in range(8):
                        bx += math.cos(bang) * 0.85
                        by += math.sin(bang) * 0.85
                        bw = w - 0.20 - bstep * 0.04
                        tx, ty = round(bx) % SIZE, round(by) % SIZE
                        canvas[ty][tx] = max(canvas[ty][tx], bw)
        for y in range(SIZE):
            for x in range(SIZE):
                canvas[y][x] += base[y][x] * 0.14
        return canvas

    def _clustered_blobs(
        self,
        count: int,
        radius_range: tuple[float, float],
        stretch_range: tuple[float, float],
        min_dist: float,
        angle_range: tuple[float, float] = (0.0, math.pi),
    ) -> list[Blob]:
        """Scatter wrap-around anisotropic ellipses that avoid linear patterns."""
        return self._scatter(
            self.rng,
            count,
            radius_range,
            (stretch_range, (0.68, 1.08)),
            min_dist,
            angle_range,
            shrink=0.05,
        )

    def paint(self, *, crystal: bool) -> Grid:
        """Render the finished 32x32 transparent RGBA ore overlay."""
        # Re-seed per call so output depends solely on (ore, grade, crystal), never call order.
        self.rng = random.Random(f"ore_overlay:{self.seed_key}")
        self.grade_rng = random.Random(f"ore_overlay:{self.seed_key}:{self.grade}")
        mask = self._mask()
        rows = blank_canvas()
        tone_field = periodic_field(self.rng, ((8, 0.7), (4, 0.6), (2, 0.3)))
        band_field = periodic_field(self.rng, ((8, 0.8), (4, 0.45)))
        st = self.style

        # First pass: dark recessed seating rim around the contiguous ore patches.
        for y in range(SIZE):
            for x in range(SIZE):
                if mask[y][x]:
                    continue
                cardinal = any(
                    mask[(y + dy) % SIZE][(x + dx) % SIZE]
                    for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))
                )
                if cardinal:
                    # Slight shading bias: darker shadow beneath/right, softer recess above/left.
                    below_ore = mask[(y - 1) % SIZE][x] or mask[y][(x - 1) % SIZE]
                    alpha = 228 if below_ore else 188
                    rows[y, x] = (*shift(st.rim, self.grade_rng.randint(-4, 4)), alpha)

        # Second pass: shade the ore interior with top-left bevel lighting and mineral traits.
        for y in range(SIZE):
            for x in range(SIZE):
                if not mask[y][x]:
                    continue
                has_up = mask[(y - 1) % SIZE][x]
                has_left = mask[y][(x - 1) % SIZE]
                has_down = mask[(y + 1) % SIZE][x]
                has_right = mask[y][(x + 1) % SIZE]
                lit_edge = (not has_up) or (not has_left)
                shadow_edge = (not has_down) or (not has_right)
                n_val = tone_field[y][x]

                if self.ore == "malachite":
                    # Integer frequency keeps concentric malachite banding seamless across tile edges.
                    band = (
                        math.sin(
                            math.tau * (x + y) / SIZE * 3.0 + band_field[y][x] * 4.2
                        )
                        + 1.0
                    ) * 0.5
                    if band < 0.28:
                        col = st.accent or st.dark
                    elif band < 0.56:
                        col = st.dark
                    elif band < 0.84:
                        col = st.mid
                    else:
                        col = st.light
                elif self.ore == "bismuthinite":
                    # Acicular metallic grey streaks with subtle violet/teal/bronze iridescence.
                    col = blend_rgb(
                        st.dark, st.light, max(0.0, min(1.0, 0.5 + n_val * 0.7))
                    )
                    if (x * 3 - y * 2) % 7 == 0 and self.grade_rng.random() < 0.55:
                        iri = BISMUTH_IRIDESCENCE[(x + y) % len(BISMUTH_IRIDESCENCE)]
                        col = blend_rgb(col, iri, 0.42)
                elif self.ore == "native_copper":
                    col = blend_rgb(
                        st.mid,
                        st.light if lit_edge else st.dark,
                        0.35 if lit_edge else 0.28,
                    )
                    # Verdigris patina settles in recessed cavities near patch edges.
                    if st.accent and shadow_edge and n_val > 0.08:
                        col = blend_rgb(col, st.accent, 0.85)
                    elif st.accent and n_val > 0.42:
                        col = blend_rgb(col, st.accent, 0.75)
                elif self.ore == "silver":
                    col = st.light if (lit_edge or n_val > 0.15) else st.mid
                    if shadow_edge and not lit_edge:
                        col = st.dark
                elif self.ore == "gold":
                    col = st.light if lit_edge else st.mid
                    if shadow_edge and not lit_edge:
                        col = st.dark
                    # Faint quartz matrix edge on select thick pockets.
                    if st.accent and shadow_edge and n_val < -0.25:
                        col = blend_rgb(col, st.accent, 0.55)
                else:
                    # Granular/faceted shading for cassiterite, sphalerite, hematite, magnetite, coal.
                    if lit_edge and not shadow_edge:
                        col = blend_rgb(st.mid, st.light, 0.65)
                    elif shadow_edge and not lit_edge:
                        col = blend_rgb(st.dark, st.mid, 0.35)
                    else:
                        col = blend_rgb(
                            st.dark, st.light, max(0.0, min(1.0, 0.48 + n_val * 0.52))
                        )
                    if st.accent and n_val > 0.38:
                        col = blend_rgb(col, st.accent, 0.45)

                # Sharp specular glint on top-left interior corners sells metallic/resinous luster.
                if lit_edge and self.grade_rng.random() < (
                    0.28
                    if self.ore
                    in ("cassiterite", "gold", "silver", "magnetite", "coal")
                    else 0.12
                ):
                    col = st.glint
                elif self.ore in ("cassiterite", "coal", "magnetite") and n_val > 0.36:
                    col = blend_rgb(col, st.glint, 0.78)

                paint_pixel(rows, x, y, shift(col, self.grade_rng.randint(-5, 5)))

        if crystal:
            self._add_crystals(rows, mask)
        return rows

    def _add_crystals(self, rows: Grid, mask: list[list[bool]]) -> None:
        """Stamp crisp protruding prismatic crystals anchored onto existing ore clusters."""
        st = self.style
        candidates = [
            (x, y)
            for y in range(SIZE)
            for x in range(SIZE)
            if mask[y][x]
            and sum(
                mask[(y + dy) % SIZE][(x + dx) % SIZE]
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))
            )
            >= 2
        ]
        if not candidates:
            return
        rng = random.Random(f"ore_crystal:{self.ore}:{self.grade}")
        rng.shuffle(candidates)
        count = {"poor": 2, "medium": 3, "rich": 4, "bountiful": 5}[self.grade]
        placed: list[tuple[int, int]] = []
        for cx, cy in candidates:
            if len(placed) >= count:
                break
            # Space crystals apart so they don't pile into one messy lump.
            if any(
                min(abs(cx - px), SIZE - abs(cx - px))
                + min(abs(cy - py), SIZE - abs(cy - py))
                < 9
                for px, py in placed
            ):
                continue
            placed.append((cx, cy))
            tilt = rng.choice((-1, 1))
            # Draw a 4-to-5 pixel faceted crystal prism with dark base contour & bright tip glint.
            # Keep the lit facet directly under the glint and the dark facet one pixel right
            # for both tilt directions so right-leaning crystals match left-leaning silhouettes.
            prism = [
                (0, 0, st.crystal_dark),
                (1, 0, st.crystal_mid),
                (0, -1, st.crystal_mid),
                (1, -1, st.crystal_light),
                (tilt, -2, st.crystal_light),
                (tilt + 1, -2, st.crystal_dark),
                (tilt, -3, st.crystal_glint),
            ]
            # Rim outline beneath the prism so the crystal pops cleanly above the rock.
            for dx, dy, _col in prism:
                px, py = (cx + dx) % SIZE, (cy + dy) % SIZE
                for rx, ry in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                    nx, ny = (px + rx) % SIZE, (py + ry) % SIZE
                    if rows[ny, nx, 3] == 0:
                        rows[ny, nx] = (*st.rim, 224)
            for dx, dy, col in prism:
                px, py = (cx + dx) % SIZE, (cy + dy) % SIZE
                paint_pixel(rows, px, py, col)


def quartz_vein(rng: random.Random, *, crystal: bool) -> Grid:
    """Paint solid milky-white quartz vein rock with gentle continuous fractures and optional prisms."""
    field = periodic_field(rng, ((16, 0.55), (8, 0.85), (4, 0.50), (2, 0.18)))
    # One hairline runs right across the block and on into the next one, another one stops.
    cracks: set[tuple[int, int]] = set()
    for y in range(SIZE):
        sway = math.sin(math.tau * y / SIZE * 2) * 2 + math.sin(math.tau * y / SIZE * 5)
        cracks.add((round(4 + y + sway) % SIZE, y))
        if 6 < y < 22:
            cracks.add((round(27 - y * 0.6 - sway) % SIZE, y))
    rows = blank_canvas()
    base = (224, 222, 214)
    warm = (204, 198, 188)
    cool = (240, 242, 244)
    crack_dark = (184, 179, 170)
    crack_edge = (248, 248, 246)

    for y in range(SIZE):
        for x in range(SIZE):
            val = field[y][x]
            if val > 0.20:
                col = blend_rgb(base, cool, min(1.0, (val - 0.08) * 1.3))
            elif val < -0.18:
                col = blend_rgb(base, warm, min(1.0, (-val - 0.08) * 1.3))
            else:
                col = base
            band = math.sin(math.tau * (x + y) / SIZE + val * 1.6)
            col = shift(col, round(band * 5.0) + rng.randint(-4, 4))
            if (x, y) in cracks:
                col = shift(crack_dark, rng.randint(-5, 5))
            elif (x - 1, y) in cracks:
                col = blend_rgb(col, crack_edge, 0.45)
            paint_pixel(rows, x, y, col)

    if crystal:
        # Add clusters of faceted translucent quartz prisms with crisp sky-white glints.
        spots = ((7, 9, 1), (19, 14, -1), (25, 25, 1), (11, 24, -1))
        for cx, cy, tilt in spots:
            prism = [
                (-1, 1, (152, 166, 180)),
                (0, 1, (186, 202, 214)),
                (1, 1, (142, 156, 170)),
                (-1, 0, (198, 214, 226)),
                (0, 0, (238, 246, 252)),
                (1, 0, (172, 188, 204)),
                (0, -1, (246, 252, 255)),
                (tilt, -1, (212, 226, 238)),
                (0, -2, (255, 255, 255)),
                (tilt, -2, (164, 182, 198)),
            ]
            for dx, dy, col in prism:
                paint_pixel(rows, (cx + dx) % SIZE, (cy + dy) % SIZE, col)
    return rows


def ore_stone_colors(ore: str) -> tuple[RGB, RGB, RGB]:
    """Return bold (rim, mid, highlight) colors for an ore-bearing loose stone."""
    if ore == "quartz":
        return QUARTZ_STONE_COLORS
    st = ORE_STYLES[ore]
    return st.stone_rim, st.stone_mid, st.stone_hi


def ore_stone_shade(ore: str, dx: int, dy: int) -> RGB | None:
    """Return the tarnish at one side of a pocket of ore that has any."""
    if ore == "native_copper" and dx >= 1 and dy >= 0:
        return (84, 168, 134)
    if ore == "bismuthinite" and dx >= 1:
        return (108, 168, 166)
    return None


def ore_stones_side(colors: tuple[RGB, RGB, RGB], rng: random.Random) -> Grid:
    """Paint loose stone sides embedded with clear ore patches in the lower 8-pixel band."""
    rows = loose_stones(random.Random("loose_stones"))
    rim, mid, hi = colors
    # The loose-stones boxes sample rows 24..31 on vertical faces.
    centers = ((4, 26), (11, 28), (19, 26), (26, 28))
    for cx, cy in centers:
        px = cx + rng.randint(-1, 1)
        py = cy + rng.randint(-1, 0)
        for dy in (-1, 0, 1):
            for dx in (-2, -1, 0, 1, 2):
                tx = (px + dx) % SIZE
                ty = max(24, min(31, py + dy))
                dist = abs(dx) * 0.65 + abs(dy)
                if dist <= 1.1:
                    col = hi if (dx <= 0 and dy <= 0 and rng.random() < 0.65) else mid
                elif dist <= 1.9:
                    col = rim if dy >= 0 else mid
                else:
                    continue
                paint_pixel(rows, tx, ty, shift(col, rng.randint(-5, 5)))
    return rows


def ore_stones_top(
    colors: tuple[RGB, RGB, RGB], shade: Shade, rng: random.Random
) -> Grid:
    """Paint loose stone tops with high-contrast ore veins clearly readable from 5+ blocks."""
    rows = loose_stones_top(random.Random("loose_stones_top"))
    rim, mid, hi = colors
    # Place bold seated ore pockets right on each of the 4 actual stone top footprints.
    for idx, (x0, y0, x1, y1) in enumerate(LOOSE_STONE_REGIONS):
        w = x1 - x0
        h = y1 - y0
        pockets = 2 if w >= 12 else 1
        for p in range(pockets):
            cx = x0 + round(w * (0.34 + 0.34 * p)) + rng.randint(-1, 1)
            cy = y0 + round(h * (0.38 + 0.22 * ((idx + p) % 2))) + rng.randint(-1, 1)
            rx = 2.4 if w >= 12 else 2.0
            ry = 2.0 if h >= 10 else 1.7
            # Draw dark rim around each pocket first so bright ores pop on pale stone and dark on grey.
            for dy in range(-3, 4):
                for dx in range(-4, 5):
                    d = math.hypot(dx / rx, dy / ry)
                    tx, ty = (
                        x0 + max(0, min(w - 1, cx - x0 + dx)),
                        y0 + max(0, min(h - 1, cy - y0 + dy)),
                    )
                    if 1.0 < d <= 1.48:
                        paint_pixel(rows, tx, ty, shift(rim, rng.randint(-4, 4)))
            for dy in range(-2, 3):
                for dx in range(-3, 4):
                    d = math.hypot(dx / rx, dy / ry)
                    if d <= 1.0:
                        tx, ty = (
                            x0 + max(0, min(w - 1, cx - x0 + dx)),
                            y0 + max(0, min(h - 1, cy - y0 + dy)),
                        )
                        # Top-left bright glint makes ore read vividly at distance.
                        if (dx <= -1 and dy <= 0) or (dx == 0 and dy == -1):
                            col = hi
                        else:
                            col = shade(dx, dy) or mid
                        paint_pixel(rows, tx, ty, shift(col, rng.randint(-5, 5)))
    return rows


def build(out: Output) -> None:
    """Collect all ore overlays, quartz veins, and ore-bearing loose stone textures."""
    painters = {}
    for ore in OVERLAY_ORES:
        for grade, cover in ORE_GRADES:
            painter = OreOverlayPainter(ore, grade, cover)
            painters[f"ore_{ore}_{grade}"] = lambda _rng, p=painter: p.paint(
                crystal=False
            )
            painters[f"ore_{ore}_{grade}_crystal"] = lambda _rng, p=painter: p.paint(
                crystal=True
            )

    painters["quartz_vein"] = partial(quartz_vein, crystal=False)
    painters["quartz_vein_crystal"] = partial(quartz_vein, crystal=True)

    for ore in STONE_ORES:
        painters[f"ore_stones_{ore}"] = partial(ore_stones_side, ore_stone_colors(ore))
        painters[f"ore_stones_{ore}_top"] = partial(
            ore_stones_top, ore_stone_colors(ore), partial(ore_stone_shade, ore)
        )

    out.paint(f"{TEXTURES}/block", "ores", painters)
