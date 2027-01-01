#!/usr/bin/env -S uv run python
"""Generate the textures, icons, card models and some sounds of Voxelith, or check the shipped ones.

    uv run python tools/generate.py [--assets DIR] [--check] [module ...]

All files are gathered in memory first, so a failing module leaves the assets untouched.
"""

import argparse
import shlex
import sys
from collections.abc import Callable, Sequence
from pathlib import Path

import figure
import garments
import pottery
import settlers
import skin
import sky
import soundgen
import traders
import ui
from animals import bear, chicken, cow, deer, goat, pig, rabbit, sheep, wolf
from blocks import (
    baskets,
    caves,
    colored,
    cooperage,
    cracks,
    doors,
    furniture,
    gearing,
    granary,
    hives,
    ironworks,
    kilnworks,
    litter,
    mining,
    ores,
    pens,
    power,
    ruins,
    shops,
    signs,
    smithing,
    soil,
    steelworks,
    terrain,
    trade,
    traps,
    vessels,
    walls,
    waterworks,
    weaving,
    workbenches,
)
from common import PACK, TEXTURES, Output
from flora import berries, bolete, cactus, plants, reeds, reef, sea, trees, water
from flora.crops import (
    beet,
    carrot,
    corn,
    flax,
    grain,
    potato,
    pumpkin,
    soybean,
    sunflower,
)
from items import (
    bronze,
    chunks,
    coins,
    food,
    gear,
    gearing_items,
    industry,
    iron,
    leather,
    metal,
    minerals,
    models,
    panning,
    power_items,
    produce,
    steel,
    textiles,
    tools,
    water_items,
)
from references import References

# Every module that draws assets, by the name that the command line takes
MODULES: dict[str, Callable[[Output], None]] = {
    module.__name__.rpartition(".")[2]: module.build
    for module in (
        *(terrain, soil, litter, cracks, ores, caves),
        *(trees, plants, berries, bolete, cactus, reeds, water, sea, reef),
        *(beet, carrot, corn, flax, grain, potato, pumpkin, soybean, sunflower),
        *(walls, colored, doors, signs, furniture, baskets, pottery),
        *(
            granary,
            vessels,
            workbenches,
            pens,
            traps,
            hives,
            ruins,
            shops,
            smithing,
            weaving,
            mining,
            trade,
            power,
            gearing,
            ironworks,
            cooperage,
            steelworks,
            waterworks,
            kilnworks,
        ),
        *(
            produce,
            food,
            tools,
            gear,
            models,
            panning,
            minerals,
            chunks,
            metal,
            bronze,
            iron,
            steel,
            leather,
            coins,
            textiles,
            power_items,
            gearing_items,
            water_items,
            industry,
        ),
        *(rabbit, chicken, pig, deer, wolf, sheep, goat, cow, bear),
        *(figure, skin, garments, traders, settlers, sky, ui, soundgen),
    )
}

REPOSITORY = Path(__file__).resolve().parents[1]

# The only files in the generated folders that people edit. A file that a module paints or builds
# has no place here.
HANDMADE = {
    f"{PACK}/models/cattail-cut-1.json",
    f"{PACK}/models/cattail-cut-2.json",
    f"{PACK}/models/dry-grass.json",
    f"{PACK}/models/reed.json",
    f"{PACK}/models/reed-cut-1.json",
    f"{PACK}/models/reed-cut-2.json",
    f"{TEXTURES}/handbook/landform.png",
}


def leftovers(out: Output, assets: Path) -> dict[str, str]:
    """Find files that no module writes and pictures that nothing shows, with what is wrong."""
    found = dict.fromkeys(out.orphans(assets, HANDMADE), "no source")
    named = References(assets, REPOSITORY / "crates")
    for path in sorted((*out.files, *HANDMADE)):
        if path.endswith(".png") and path not in named:
            found[path] = "unused"
    return found


def main(argv: Sequence[str]) -> int:
    """Run the chosen modules, then write or check their files. Return the exit code."""
    # Whole option names only, because the hint below removes --check by its name.
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument(
        "--assets",
        type=Path,
        metavar="DIR",
        default=REPOSITORY / "assets",
        help="the assets root, which holds content/ and ui/ (default: the one of this repository)",
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="write nothing, and fail if files are missing or differ, or, without a list of modules, "
        "if files have no source or pictures no use",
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
        # Some modules alone do not know the files of the others.
        left = {} if args.modules else leftovers(out, args.assets)
        for path, problem in left.items():
            print(f"{problem}: {args.assets / path}")
        if left:
            print(
                "Generating again does not remove these. Delete each file together with its painter, "
                "or name it in the content or the code. HANDMADE in tools/generate.py lists the few "
                "files that are not generated."
            )
        return 1 if stale or left else 0

    for path in stale:
        file = args.assets / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(out.files[path])
    print(f"wrote {len(stale)} of {len(out.files)} files, the others are up to date")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
