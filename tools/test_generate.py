"""Self-check of `generate.py`: what its check must catch, and what it must let pass."""

import contextlib
import io
import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from typing import Any
from unittest import mock

import generate
import numpy as np
import soundgen
from blocks.ores import ORE_GRADES, OVERLAY_ORES, OreOverlayPainter
from canvas import blank_canvas, stamp
from common import PACK, TEXTURES, Output, same_sound
from PIL import Image


class GenerateTest(unittest.TestCase):
    """Runs the furniture module, which writes models, textures and icons, in a folder of its own."""

    def setUp(self) -> None:
        """Generate a small and correct assets root, after a check that finds it empty."""
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.assets = Path(folder.name)
        self.pack = self.assets / PACK
        self.pack.mkdir(parents=True)
        (self.pack / "pack.json").write_text("{}")
        code, printed = self.run_furniture("--check")
        self.assertEqual(code, 1)
        textures = self.assets / TEXTURES
        self.assertIn(f"missing: {textures / 'item/torch.png'}\n", printed)
        self.assertFalse(textures.exists())
        self.assertEqual(self.run_furniture()[0], 0)

    def run_furniture(
        self, *options: str, assets: Path | None = None
    ) -> tuple[int, str]:
        """Run the entry point and return its exit code with everything it printed."""
        printed = io.StringIO()
        argv = ["--assets", str(assets or self.assets), *options, "furniture"]
        with contextlib.redirect_stdout(printed), contextlib.redirect_stderr(printed):
            try:
                code = generate.main(argv)
            except SystemExit as stop:
                code = int(stop.code or 0)
        return code, printed.getvalue()

    def test_a_fresh_tree_passes(self) -> None:
        """Checking right after generating finds nothing."""
        self.assertEqual(self.run_furniture("--check"), (0, ""))

    def test_hand_edits_are_caught(self) -> None:
        """An edited model and one changed pixel both fail, and the check leaves them alone."""
        model = self.pack / "models/hay-bed.json"
        model.write_text(model.read_text().replace("0.98", "0.97", 1))
        picture = self.assets / TEXTURES / "block/fire_pit.png"
        with Image.open(io.BytesIO(picture.read_bytes())) as image:
            image.putpixel((3, 4), (1, 2, 3, 255))
            image.save(picture)
        before = model.read_bytes(), picture.read_bytes()

        code, printed = self.run_furniture("--check")
        self.assertEqual(code, 1)
        self.assertIn(f"differs: {model}\n", printed)
        self.assertIn(f"differs: {picture}\n", printed)
        # Both files and the two lines of the hint, but no other file
        self.assertEqual(len(printed.splitlines()), 4)
        self.assertIn(f"tools/generate.py --assets {self.assets} furniture\n", printed)
        self.assertEqual((model.read_bytes(), picture.read_bytes()), before)

        # The command from the hint repairs both.
        self.assertEqual(self.run_furniture()[0], 0)
        self.assertEqual(self.run_furniture("--check"), (0, ""))

    def test_only_the_visible_pixels_count(self) -> None:
        """Another compression or mode passes, but no hidden change, damage or other format."""
        picture = self.assets / TEXTURES / "block/fire_pit.png"
        old = picture.read_bytes()
        image = Image.open(io.BytesIO(old))
        color = image.convert("RGB").getpixel((0, 0))

        def saved(mode: str, kind: str = "PNG", **options: Any) -> bytes:
            """Encode the same picture in another way."""
            data = io.BytesIO()
            image.convert(mode).save(data, kind, **options)
            return data.getvalue()

        for name, data, code in (
            ("recompressed", saved("RGB", compress_level=0), 0),
            ("without alpha", saved("RGB"), 0),
            ("transparent color", saved("RGB", transparency=color), 1),
            ("cut off", old[:-10], 1),
            ("last byte missing", old[:-1], 1),
            ("wrong checksum of the end", old[:-4] + bytes(4), 1),
            ("wrong length of the header", old[:11] + b"\x0c" + old[12:], 1),
            ("another format", saved("RGB", "TIFF"), 1),
        ):
            with self.subTest(name):
                self.assertNotEqual(data, old)
                picture.write_bytes(data)
                self.assertEqual(self.run_furniture("--check")[0], code)
                # Whatever the check rejects, the next run repairs.
                self.assertEqual(self.run_furniture()[0], 0)
                self.assertEqual(self.run_furniture("--check"), (0, ""))
                self.assertEqual(picture.read_bytes() == old, code == 1)

    def test_only_audible_changes_count(self) -> None:
        """Another encoding of a sound passes, but no changed, cut or broken one."""
        samples = soundgen.finish(soundgen.arrow_hit(), 40.0)
        sound = soundgen.encode(samples)
        noise = np.random.default_rng(1).normal(0, 1e-7, len(samples))
        rebuilt = soundgen.encode(samples * (1 + noise).astype(np.float32))
        self.assertNotEqual(sound, rebuilt)
        self.assertTrue(same_sound(sound, rebuilt))

        def converted(*options: str) -> bytes:
            """Keep what is heard, but not the format."""
            command = ["ffmpeg", "-v", "error", "-i", "-", *options, "-f", "ogg", "-"]
            return subprocess.run(
                command, input=sound, stdout=subprocess.PIPE, check=True
            ).stdout

        duller = soundgen.encode(soundgen.one_pole_lp(samples, 15000.0))
        for name, data in (
            ("duller", duller),
            ("quieter", soundgen.encode(samples * np.float32(0.95))),
            ("cut off", sound[: len(sound) // 2]),
            ("empty", b""),
            ("two channels", converted("-ac", "2")),
            ("another rate", converted("-ar", "22050")),
        ):
            with self.subTest(name):
                self.assertFalse(same_sound(data, sound))
                self.assertFalse(same_sound(sound, data))
        self.assertFalse(same_sound(b"", b""))

    def test_a_wrong_folder_is_refused(self) -> None:
        """The pack and its textures are not the assets root, and nothing is written there."""
        before = sorted(self.assets.rglob("*"))
        for folder in (self.pack, self.assets / TEXTURES):
            code, printed = self.run_furniture(assets=folder)
            self.assertEqual(code, 2)
            self.assertIn("--assets takes the assets root", printed)
        self.assertEqual(sorted(self.assets.rglob("*")), before)

    def test_two_authors_of_one_path_are_refused(self) -> None:
        """The order of the modules must never decide what a file holds."""
        out = Output()
        out.add("ui/a.png", b"first")
        with self.assertRaisesRegex(ValueError, "ui/a.png"):
            out.add("ui/a.png", b"second")

    def test_a_ragged_pattern_is_refused(self) -> None:
        """A row of another width is a typing error, wherever the pattern is stamped."""
        with self.assertRaisesRegex(ValueError, "differ in width"):
            stamp(blank_canvas(), 0, 0, ["ab", "a"], {"a": (1, 2, 3), "b": (4, 5, 6)})


class LeftoverTest(unittest.TestCase):
    """Checks a small pack of its own for files without a source and pictures without a use."""

    def setUp(self) -> None:
        """Generate five pictures that content and code name in all the ways the game knows."""
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.assets = self.root / "assets"
        self.pictures = [
            f"{TEXTURES}/block/wool_dark-red.png",
            f"{TEXTURES}/environment/moon.png",
            f"{TEXTURES}/item/loom.png",
            f"{TEXTURES}/misc/crack_0.png",
            "ui/star.png",
        ]
        self.write(f"assets/{PACK}/pack.json", "{}")
        self.write(
            f"assets/{PACK}/blocks/wool.json",
            json.dumps(
                {"variants": ["dark-red"], "faces": [{"all": "block/wool_{variant}"}]}
            ),
        )
        self.write(f"assets/{PACK}/items/any.json", '{"looks": {"item/loom": 1}}')
        self.write(
            "crates/client/src/ui.rs",
            """
            let star = include_bytes!("../../../assets/ui/star.png");
            let crack = format!("base/textures/misc/crack_{stage}.png");
            let sky = root.join("base/textures/environment"); sky.join("moon.png");
            """,
        )
        for patch in (
            mock.patch.object(generate, "REPOSITORY", self.root),
            mock.patch.object(generate, "HANDMADE", {f"{PACK}/models/reed.json"}),
            mock.patch.dict(generate.MODULES, {"tiny": self.build}, clear=True),
        ):
            patch.start()
            self.addCleanup(patch.stop)
        self.write(f"assets/{PACK}/models/reed.json", "{}")
        self.assertEqual(self.run_tiny()[0], 0)

    def write(self, path: str, text: str) -> None:
        """Write a file of the small repository."""
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)

    def build(self, out: Output) -> None:
        """Stand in for the modules that draw assets."""
        for path in self.pictures:
            out.add(path, b"a picture")

    def run_tiny(self, *options: str) -> tuple[int, list[str]]:
        """Run the entry point and return its exit code with the lines that it printed."""
        printed = io.StringIO()
        with contextlib.redirect_stdout(printed):
            code = generate.main(["--assets", str(self.assets), *options])
        return code, printed.getvalue().splitlines()

    def test_named_pictures_and_handmade_files_pass(self) -> None:
        """Variants, keys, `include_bytes!`, `format!` and joined folders all count as a use."""
        self.assertEqual(self.run_tiny("--check"), (0, []))

    def test_files_without_a_source_are_caught(self) -> None:
        """A file that nothing generates fails, even when the content names it."""
        self.write(f"assets/{TEXTURES}/item/loom_old.png", "left behind")
        self.write(f"assets/{PACK}/items/old.json", '["item/loom_old"]')
        code, lines = self.run_tiny("--check")
        self.assertEqual(code, 1)
        orphan = self.assets / TEXTURES / "item/loom_old.png"
        self.assertEqual(lines[0], f"no source: {orphan}")
        # The file and the hint
        self.assertEqual(len(lines), 2)
        # Modules picked by name cannot tell what the others write.
        self.assertEqual(self.run_tiny("--check", "tiny"), (0, []))

    def test_pictures_without_a_use_are_caught(self) -> None:
        """A generated picture fails when nothing names it, however close another name comes."""
        unused = [
            f"{TEXTURES}/block/wool_blue.png",
            f"{TEXTURES}/item/loom_2.png",
            f"{TEXTURES}/misc/crack_x.png",
            "ui/moon.png",
        ]
        self.pictures += unused
        self.assertEqual(self.run_tiny()[0], 0)
        code, lines = self.run_tiny("--check")
        self.assertEqual(code, 1)
        self.assertEqual(
            lines[:-1], [f"unused: {self.assets / path}" for path in unused]
        )


class OreOverlayTest(unittest.TestCase):
    """Checks that plain and crystal ore overlays are independent and share one ore body."""

    def test_plain_and_crystal_share_the_same_body(self) -> None:
        """Every ore pair keeps at least 90% plain-body overlap regardless of paint order."""
        for ore in OVERLAY_ORES:
            for grade, cover in ORE_GRADES:
                with self.subTest(ore=ore, grade=grade):
                    forward = OreOverlayPainter(ore, grade, cover)
                    plain_first = forward.paint(crystal=False)
                    crystal_second = forward.paint(crystal=True)

                    reverse = OreOverlayPainter(ore, grade, cover)
                    crystal_first = reverse.paint(crystal=True)
                    plain_second = reverse.paint(crystal=False)

                    # Each variant depends only on its own seed, never on what ran earlier.
                    np.testing.assert_array_equal(plain_first, plain_second)
                    np.testing.assert_array_equal(crystal_first, crystal_second)
                    self.assertFalse(np.array_equal(plain_first, crystal_second))

                    # Pixels covered by added crystals stay opaque and count toward overlap.
                    plain_opaque = plain_first[..., 3] > 0
                    crystal_opaque = crystal_second[..., 3] > 0
                    overlap = int((plain_opaque & crystal_opaque).sum()) / int(
                        plain_opaque.sum()
                    )
                    self.assertGreaterEqual(overlap, 0.90)


if __name__ == "__main__":
    unittest.main()
