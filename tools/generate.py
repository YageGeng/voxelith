#!/usr/bin/env -S uv run python
"""Generate the textures, icons and card models of Voxelith, or check the shipped ones.

    uv run python tools/generate.py [--assets DIR] [--check] [module ...]

All files are gathered in memory first, so a failing module leaves the assets untouched.
"""

import argparse
import shlex
import sys
from collections.abc import Callable, Sequence
from pathlib import Path

import camp
import ecology
import era_one
import farming
import firstday
import hunting
import husbandry
import pottery
import process
import texgen
import warm
from common import PACK, Output
from flora import plants, reef, sea, trees, water

MODULES: dict[str, Callable[[Output], None]] = {
    "texgen": texgen.build,
    "trees": trees.build,
    "plants": plants.build,
    "water": water.build,
    "sea": sea.build,
    "reef": reef.build,
    "pottery": pottery.build,
    "firstday": firstday.build,
    "camp": camp.build,
    "era_one": era_one.build,
    "farming": farming.build,
    "warm": warm.build,
    "process": process.build,
    "hunting": hunting.build,
    "husbandry": husbandry.build,
    "ecology": ecology.build,
}


def main(argv: Sequence[str]) -> int:
    """Run the chosen modules, then write or check their files. Return the exit code."""
    # Whole option names only, because the hint below removes --check by its name.
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument(
        "--assets",
        type=Path,
        metavar="DIR",
        default=Path(__file__).resolve().parents[1] / "assets",
        help="the assets root, which holds content/ and ui/ (default: the one of this repository)",
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="write nothing, list missing and differing files, and fail if there are any",
    )
    parser.add_argument(
        "modules",
        nargs="*",
        metavar="module",
        choices=MODULES,
        help=f"only these modules (default: all of {', '.join(MODULES)})",
    )
    args = parser.parse_args(argv)
    if not (args.assets / PACK / "pack.json").is_file():
        parser.error(
            f"{args.assets} has no {PACK}/pack.json. --assets takes the assets root, "
            "the folder above content/, and neither a content pack nor its textures"
        )

    out = Output()
    for name, build in MODULES.items():
        if not args.modules or name in args.modules:
            build(out)
    stale = out.stale(args.assets)

    if args.check:
        for path, problem in stale.items():
            print(f"{problem}: {args.assets / path}")
        if stale:
            fix = [arg for arg in argv if arg != "--check"]
            print(
                "These files are generated. Change their module under tools/, then run:\n"
                f"  {shlex.join(['uv', 'run', 'python', 'tools/generate.py', *fix])}"
            )
        return 1 if stale else 0

    for path in stale:
        file = args.assets / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(out.files[path])
    print(f"wrote {len(stale)} of {len(out.files)} files, the others are up to date")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
