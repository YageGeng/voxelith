"""Self-check of `generate.py`: what its check must catch, and what it must let pass."""

import contextlib
import io
import tempfile
import unittest
from pathlib import Path
from typing import Any

import generate
from common import PACK, TEXTURES, Output
from PIL import Image


class GenerateTest(unittest.TestCase):
    """Runs the camp module, which writes models, textures and icons, in a folder of its own."""

    def setUp(self) -> None:
        """Generate a small and correct assets root, after a check that finds it empty."""
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.assets = Path(folder.name)
        self.pack = self.assets / PACK
        self.pack.mkdir(parents=True)
        (self.pack / "pack.json").write_text("{}")
        code, printed = self.run_camp("--check")
        self.assertEqual(code, 1)
        self.assertIn(f"missing: {self.assets / 'ui/goal_done.png'}\n", printed)
        self.assertFalse((self.assets / "ui").exists())
        self.assertEqual(self.run_camp()[0], 0)

    def run_camp(self, *options: str, assets: Path | None = None) -> tuple[int, str]:
        """Run the entry point and return its exit code with everything it printed."""
        printed = io.StringIO()
        argv = ["--assets", str(assets or self.assets), *options, "camp"]
        with contextlib.redirect_stdout(printed), contextlib.redirect_stderr(printed):
            try:
                code = generate.main(argv)
            except SystemExit as stop:
                code = int(stop.code or 0)
        return code, printed.getvalue()

    def test_a_fresh_tree_passes(self) -> None:
        """Checking right after generating finds nothing."""
        self.assertEqual(self.run_camp("--check"), (0, ""))

    def test_hand_edits_are_caught(self) -> None:
        """An edited model and one changed pixel both fail, and the check leaves them alone."""
        model = self.pack / "models/hay-bed.json"
        model.write_text(model.read_text().replace("0.98", "0.97", 1))
        picture = self.assets / TEXTURES / "block/mud_bricks.png"
        with Image.open(io.BytesIO(picture.read_bytes())) as image:
            image.putpixel((3, 4), (1, 2, 3, 255))
            image.save(picture)
        before = model.read_bytes(), picture.read_bytes()

        code, printed = self.run_camp("--check")
        self.assertEqual(code, 1)
        self.assertIn(f"differs: {model}\n", printed)
        self.assertIn(f"differs: {picture}\n", printed)
        # Both files and the two lines of the hint, but no other file
        self.assertEqual(len(printed.splitlines()), 4)
        self.assertIn(f"tools/generate.py --assets {self.assets} camp\n", printed)
        self.assertEqual((model.read_bytes(), picture.read_bytes()), before)

        # The command from the hint repairs both.
        self.assertEqual(self.run_camp()[0], 0)
        self.assertEqual(self.run_camp("--check"), (0, ""))

    def test_only_the_visible_pixels_count(self) -> None:
        """Another compression or mode passes, but no hidden change, damage or other format."""
        picture = self.assets / TEXTURES / "block/mud_bricks.png"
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
            ("opaque alpha", saved("RGBA"), 0),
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
                self.assertEqual(self.run_camp("--check")[0], code)
                # Whatever the check rejects, the next run repairs.
                self.assertEqual(self.run_camp()[0], 0)
                self.assertEqual(self.run_camp("--check"), (0, ""))
                self.assertEqual(picture.read_bytes() == old, code == 1)

    def test_a_wrong_folder_is_refused(self) -> None:
        """The pack and its textures are not the assets root, and nothing is written there."""
        before = sorted(self.assets.rglob("*"))
        for folder in (self.pack, self.assets / TEXTURES):
            code, printed = self.run_camp(assets=folder)
            self.assertEqual(code, 2)
            self.assertIn("--assets takes the assets root", printed)
        self.assertEqual(sorted(self.assets.rglob("*")), before)

    def test_two_authors_of_one_path_are_refused(self) -> None:
        """The order of the modules must never decide what a file holds."""
        out = Output()
        out.add("ui/a.png", b"first")
        with self.assertRaisesRegex(ValueError, "ui/a.png"):
            out.add("ui/a.png", b"second")


if __name__ == "__main__":
    unittest.main()
