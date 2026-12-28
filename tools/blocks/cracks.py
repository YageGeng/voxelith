"""Paint the cracks that spread over a block while it is mined."""

from __future__ import annotations

import random

from canvas import (
    OPAQUE,
    SIZE,
    blank_canvas,
)
from common import Output


def crack_stages():
    """Extend connected fissures from a shared impact point without erasing earlier stages."""
    rng = random.Random("destroy_stage")
    tile = blank_canvas()
    tips = [(15, 16, 1, -1), (15, 16, -1, 0), (15, 16, 0, 1)]
    for stage in range(10):
        following = []
        for x, y, dx, dy in tips:
            for _ in range(2 + stage % 2):
                if not (0 <= x < SIZE and 0 <= y < SIZE):
                    break
                tile[y][x] = (39, 32, 30, OPAQUE)
                # Keep a dominant direction but allow a one-pixel lateral jog.
                x += (
                    dx if dx and (not dy or rng.random() < 0.65) else rng.randint(-1, 1)
                )
                y += dy if dy else rng.randint(-1, 1)
            following.append((x, y, dx, dy))
            if stage in (1, 3, 5, 7):
                turn = rng.choice((-1, 1))
                following.append((x, y, -dy * turn, dx * turn))
        tips = following
        yield tile


def build(out: Output) -> None:
    """Collect every stage of the cracks."""
    for stage, rows in enumerate(crack_stages()):
        out.picture(f"misc/destroy_stage_{stage}", rows)
