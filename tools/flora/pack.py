"""Shared output of the flora generators: the base pack and its model files."""
import json
from pathlib import Path

import numpy as np
from PIL import Image

PACK = Path(__file__).resolve().parents[2] / "assets/content/base"


def tidy(value):
    """Write whole numbers without a decimal point."""
    if isinstance(value, (list, tuple)):
        return [tidy(item) for item in value]
    if isinstance(value, float) and value.is_integer():
        return int(value)
    return value


def make_card(texture, low, high, uv, pivot, rotate, tint, shade):
    """Describe one card with two decimals, which is finer than a pixel."""
    def rounded(values):
        return [round(float(value), 2) for value in values]

    return {
        "texture": texture,
        "from": rounded(low),
        "to": rounded(high),
        "uv": list(uv),
        "pivot": rounded(pivot),
        "rotate": rounded(rotate),
        "tint": tint,
        "shade": rounded(shade),
    }


def trim(card, sheet):
    """Shrink a card to its visible pixels. Empty borders cost fill rate and enlarge the outline."""
    left, top, right, bottom = card["uv"]
    seen = np.asarray(sheet)[top:bottom, left:right, 3] > 0
    columns, rows = np.flatnonzero(seen.any(axis=0)), np.flatnonzero(seen.any(axis=1))
    # Fractions of the old card, counted from its left and lower edges
    x = columns[0] / (right - left), (columns[-1] + 1) / (right - left)
    y = 1 - (rows[-1] + 1) / (bottom - top), 1 - rows[0] / (bottom - top)
    low, high = list(card["from"]), list(card["to"])
    flat = next(axis for axis in range(3) if low[axis] == high[axis])
    # The picture's right and up directions on the untouched card, with their sign
    right_axis, up_axis = {0: ((2, -1), (1, 1)), 1: ((0, 1), (2, -1)), 2: ((0, 1), (1, 1))}[flat]
    for (axis, sign), (start, end) in ((right_axis, x), (up_axis, y)):
        origin, size = low[axis], high[axis] - low[axis]
        if sign < 0:
            start, end = 1 - end, 1 - start
        low[axis], high[axis] = (round(origin + size * edge, 3) for edge in (start, end))
    foot, tip = card["shade"]
    return card | {
        "from": low,
        "to": high,
        "uv": [int(left + columns[0]), int(top + rows[0]), int(left + columns[-1] + 1), int(top + rows[-1] + 1)],
        "shade": [round(foot + (tip - foot) * edge, 3) for edge in y],
    }


def write_model(name, textures, cards):
    """Save one model with a line per trimmed card, leaving out untinted flags."""
    sheets = {key: Image.open(PACK / f"textures/{file}.png").convert("RGBA") for key, file in textures.items()}
    lines = []
    for card in cards:
        card = trim(card, sheets[card["texture"]])
        fields = {key: tidy(value) for key, value in card.items() if value is not False}
        lines.append("    " + json.dumps(fields))
    text = (
        f'{{\n  "textures": {json.dumps(textures)},\n  "cards": [\n'
        + ",\n".join(lines)
        + "\n  ]\n}\n"
    )
    path = PACK / f"models/{name}.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
