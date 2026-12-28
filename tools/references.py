"""Find the textures that the content or the game names, so that a check can list the others."""

import json
import re
from collections.abc import Iterator
from pathlib import Path
from typing import Any

from common import TEXTURES

# A gap in a name, such as `{variant}` in content and `{stage}` in a `format!`
GAP = re.compile(r"\{\w*\}")
# What may fill a gap besides a number
WORD = re.compile(r"[\w-]+")
# How Rust spells the path of a picture in the base pack or in the interface
PICTURE = re.compile(r"\b(textures|assets/ui)/([\w{}/-]+\.png)\"")
# A folder of textures that the code joins with the bare file names below
FOLDER = re.compile(r"\btextures/(\w+)\"")
BARE = re.compile(r"\"([\w{}-]+\.png)\"")


def strings(value: Any) -> Iterator[str]:
    """Walk through every text and every key of a JSON document."""
    if isinstance(value, str):
        yield value
    elif isinstance(value, list):
        for item in value:
            yield from strings(item)
    elif isinstance(value, dict):
        yield from value
        yield from strings(list(value.values()))


class References:
    """The pictures that the shipped content and the game's code name, as paths below the assets.

    Names are taken from whole documents rather than from known fields, so new kinds of content
    count at once. The price is that any text which looks like a texture keeps that texture.
    """

    def __init__(self, assets: Path, crates: Path) -> None:
        """Read every document of the pack, and every source file of the game."""
        self.paths: set[str] = set()
        self.templates: list[re.Pattern[str]] = []
        words: set[str] = set()
        for file in sorted((assets / "content").rglob("*.json")):
            try:
                found = set(strings(json.loads(file.read_text(encoding="utf-8"))))
            except ValueError as error:
                error.add_note(f"in {file}")
                raise
            words |= found
            # A block lists its variants beside the names with the gap.
            self.add({f"{TEXTURES}/{name}.png" for name in found}, found)
        # Tests inside the sources count too, but those of `tests/` paint their own pictures.
        for file in sorted(crates.glob("*/src/**/*.rs")):
            self.add(self.pictures(file.read_text(encoding="utf-8")), words)

    @staticmethod
    def pictures(code: str) -> set[str]:
        """Collect the paths of the pictures that one source file loads."""
        roots = {"textures": TEXTURES, "assets/ui": "ui"}
        found = {f"{roots[root]}/{name}" for root, name in PICTURE.findall(code)}
        for folder in FOLDER.findall(code):
            found |= {f"{TEXTURES}/{folder}/{name}" for name in BARE.findall(code)}
        return found

    def add(self, paths: set[str], words: set[str]) -> None:
        """Remember paths, some with gaps that a number or one of the words fills."""
        gapped = {path for path in paths if GAP.search(path)}
        self.paths |= paths - gapped
        if not gapped:
            # Hardly any file has gaps, and the words of the whole pack take long to join.
            return
        filler = "|".join([r"\d+", *(re.escape(w) for w in words if WORD.fullmatch(w))])
        for path in gapped:
            parts = [re.escape(part) for part in GAP.split(path)]
            self.templates.append(re.compile(f"(?:{filler})".join(parts)))

    def __contains__(self, path: str) -> bool:
        """Tell whether anything names the picture at this path."""
        return path in self.paths or any(t.fullmatch(path) for t in self.templates)
