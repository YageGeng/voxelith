"""Shared types of the asset generators, and the collection that gathers their files in memory."""

import io
import json
import random
import struct
import subprocess
from collections.abc import Collection, Mapping
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

import numpy as np
from canvas import RGB, Grid, Painter, Sprite, encode, item_icon
from PIL import Image

Card = dict[str, Any]

# The last chunk of every PNG file: no data, its name and the checksum
PNG_END = b"\0\0\0\0IEND\xaeB`\x82"
# The channels and the rate of every sound, because the game takes no others
SOUND_FORMAT = (1, 44100)
# The base pack below the assets root
PACK = "content/base"
# Its textures, below the assets root as well
TEXTURES = f"{PACK}/textures"
# Where every file is generated, apart from the few that are listed as made by hand
FOLDERS = (f"{PACK}/models", TEXTURES, "ui")


def tidy(value: Any) -> Any:
    """Round floats to three decimals and write whole ones, also -0.0, as integers."""
    if isinstance(value, dict):
        return {key: tidy(item) for key, item in value.items()}
    if isinstance(value, (list, tuple)):
        return [tidy(item) for item in value]
    if isinstance(value, float):
        value = round(value, 3)
        return int(value) if value.is_integer() else value
    return value


def trim(card: Card, sheet: np.ndarray) -> Card:
    """Shrink a card to its visible pixels. Empty borders cost fill rate and enlarge the outline."""
    left, top, right, bottom = card["uv"]
    seen = sheet[top:bottom, left:right, 3] > 0
    columns, rows = np.flatnonzero(seen.any(axis=0)), np.flatnonzero(seen.any(axis=1))
    # Fractions of the old card, counted from its left and lower edges
    x = columns[0] / (right - left), (columns[-1] + 1) / (right - left)
    y = 1 - (rows[-1] + 1) / (bottom - top), 1 - rows[0] / (bottom - top)
    low, high = list(card["from"]), list(card["to"])
    flat = next(axis for axis in range(3) if low[axis] == high[axis])
    # The picture's right and up directions on the untouched card, with their sign
    right_axis, up_axis = {
        0: ((2, -1), (1, 1)),
        1: ((0, 1), (2, -1)),
        2: ((0, 1), (1, 1)),
    }[flat]
    for (axis, sign), (start, end) in ((right_axis, x), (up_axis, y)):
        origin, size = low[axis], high[axis] - low[axis]
        if sign < 0:
            start, end = 1 - end, 1 - start
        low[axis], high[axis] = origin + size * start, origin + size * end
    foot, tip = card["shade"]
    return card | {
        "from": low,
        "to": high,
        "uv": [
            int(left + columns[0]),
            int(top + rows[0]),
            int(left + columns[-1] + 1),
            int(top + rows[-1] + 1),
        ],
        "shade": [foot + (tip - foot) * edge for edge in y],
    }


def model_text(textures: dict[str, str], cards: list[Card]) -> str:
    """Format a card model with one card per line, leaving out flags that are off."""
    lines = (
        json.dumps({key: tidy(val) for key, val in card.items() if val is not False})
        for card in cards
    )
    body = ",\n    ".join(lines)
    return f'{{\n  "textures": {json.dumps(textures)},\n  "cards": [\n    {body}\n  ]\n}}\n'


def same_picture(first: bytes, second: bytes) -> bool:
    """Compare what two PNG files show, since every zlib compresses differently."""
    try:
        seen = []
        for data in (first, second):
            # Pillow does not mind a damaged end.
            if not data.endswith(PNG_END):
                return False
            # Checking for damage uses the image up, so the pixels need another one.
            Image.open(io.BytesIO(data), formats=["PNG"]).verify()
            image = Image.open(io.BytesIO(data), formats=["PNG"])
            # Transparency may be a color outside of the pixels.
            seen.append((image.size, image.convert("RGBA").tobytes()))
        return seen[0] == seen[1]
    except (OSError, SyntaxError, ValueError):
        # Pillow raises any of these for a broken file.
        return False


def same_sound(first: bytes, second: bytes) -> bool:
    """Compare how two sound files play, since every stream has a serial number of its own.

    The same samples encoded with another build of numpy differ by less than -38 dB, while dulling
    a sound just above 15 kHz already changes it by more than -31 dB. An error below -35 dB therefore
    comes from the machine. An encoder with another tuning exceeds that and needs a new encoding.
    """
    # The WAV header keeps the channels and the rate, which the game insists on.
    command = [
        "ffmpeg",
        "-v",
        "quiet",
        "-i",
        "-",
        "-f",
        "wav",
        "-c:a",
        "pcm_f32le",
        "-",
    ]
    played = []
    for data in (first, second):
        done = subprocess.run(command, input=data, stdout=subprocess.PIPE, check=False)
        head, mark, body = done.stdout.partition(b"data")
        if done.returncode or not mark:
            return False
        kind = head.index(b"fmt ") + 8
        channels, rate = struct.unpack_from("<HI", head, kind + 2)
        if (channels, rate) != SOUND_FORMAT:
            return False
        played.append(np.frombuffer(body[4:], np.float32))
    # Versions of ffmpeg keep more or less of the silence behind the last sample.
    length = max(len(samples) for samples in played)
    old, new = (np.pad(samples, (0, length - len(samples))) for samples in played)
    return bool(np.sum((old - new) ** 2) < 10**-3.5 * np.sum(new**2))


# How to compare two files of a kind whose bytes say nothing
SAME = {".png": same_picture, ".ogg": same_sound}


class Output:
    """Every generated file, by its path below the assets root."""

    def __init__(self) -> None:
        """Start without any files."""
        self.files: dict[str, bytes] = {}

    def add(self, path: str, data: bytes) -> None:
        """Collect one file. No path has two authors, or their order would decide."""
        if path in self.files:
            raise ValueError(f"{path} is generated twice")
        self.files[path] = data

    def picture(self, texture: str, rows: Grid) -> None:
        """Collect a finished picture under its name below the textures."""
        self.add(f"{TEXTURES}/{texture}.png", encode(rows))

    def paint(self, folder: str, seed: str, painters: Mapping[str, Painter]) -> None:
        """Paint a table of pictures, each with a seed of its own, so an edit changes only one.

        Without a prefix the name alone is the seed.
        """
        for name, painter in painters.items():
            rows = painter(random.Random(f"{seed}:{name}" if seed else name))
            self.add(f"{folder}/{name}.png", encode(rows))

    def animal(self, model: dict[str, Any], grown: Grid, young: Grid) -> None:
        """Add the model of a species with its coats, named after the texture of the model."""
        species = model["texture"].split("/", 1)[1]
        path = f"{PACK}/models/animal/{species}.json"
        self.add(path, (json.dumps(model, indent=2) + "\n").encode())
        self.picture(f"animal/{species}", grown)
        self.picture(f"animal/{species}_young", young)

    def icons(self, sprites: Mapping[str, Sprite], palette: Mapping[str, RGB]) -> None:
        """Paint the inventory icon of every sprite."""
        for name in sprites:
            self.picture(f"item/{name}", item_icon(name, sprites, palette))

    def sheet(self, texture: str) -> np.ndarray:
        """Decode a texture that this run has already painted."""
        data = self.files[f"{TEXTURES}/{texture}.png"]
        return np.asarray(Image.open(io.BytesIO(data)).convert("RGBA"))

    def model(self, name: str, textures: dict[str, str], cards: list[Card]) -> None:
        """Trim the cards to their pictures and collect the model."""
        sheets = {key: self.sheet(texture) for key, texture in textures.items()}
        cards = [trim(card, sheets[card["texture"]]) for card in cards]
        self.add(f"{PACK}/models/{name}.json", model_text(textures, cards).encode())

    def stale(self, assets: Path) -> dict[str, str]:
        """Find the files on disk that a run would change, and say what is wrong with each."""

        def problem(path: str) -> str | None:
            """Compare one file with the disk."""
            file, data = assets / path, self.files[path]
            if not file.is_file():
                return "missing"
            old, same = file.read_bytes(), SAME.get(file.suffix)
            if old == data or (same and same(old, data)):
                return None
            return "differs"

        # Decoding the sounds runs in processes of their own, so threads help.
        with ThreadPoolExecutor() as pool:
            problems = zip(self.files, pool.map(problem, self.files))
            return {path: found for path, found in problems if found}

    def orphans(self, assets: Path, handmade: Collection[str]) -> list[str]:
        """Find the files on disk that neither a run writes nor anyone made by hand."""
        return [
            path
            for folder in FOLDERS
            for file in sorted((assets / folder).rglob("*"))
            if file.is_file()
            and (path := file.relative_to(assets).as_posix()) not in self.files
            and path not in handmade
        ]
