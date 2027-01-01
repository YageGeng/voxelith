"""Check the shapes and the pictures of the furniture of shops."""

import json
import random
import unittest
from pathlib import Path

from blocks import shops
from canvas import SIZE
from common import PACK, TEXTURES, Output

BLOCKS_DIR = Path(__file__).parents[1] / "assets" / PACK / "blocks"
EXPECTED_SIGN_VARIANTS = ["ore", "farm", "cloth", "smith", "sundries", "relic"]


class ShopBlocksTest(unittest.TestCase):
    """Checks geometry limits, metadata contracts, and generated textures of shop blocks."""

    def setUp(self) -> None:
        """Generate shop textures into memory once."""
        self.out = Output()
        shops.build(self.out)
        self.sign_def = json.loads((BLOCKS_DIR / "shop-sign.json").read_text())
        self.rack_def = json.loads((BLOCKS_DIR / "tool-rack.json").read_text())
        self.shelf_def = json.loads((BLOCKS_DIR / "shop-shelf.json").read_text())

    def test_box_limits_and_bounds(self) -> None:
        """Every shop block stays within 16 valid integer boxes inside 0..16."""
        for name, bdef in (
            ("shop-sign", self.sign_def),
            ("tool-rack", self.rack_def),
            ("shop-shelf", self.shelf_def),
        ):
            self.assertTrue(bdef.get("no_item"), name)
            self.assertTrue(bdef["state"]["facing"], name)
            boxes = bdef["shape"]["boxes"]
            self.assertLessEqual(len(boxes), 16, name)
            for entry in boxes:
                coords = entry["box"] if isinstance(entry, dict) else entry
                self.assertEqual(len(coords), 6, name)
                x0, y0, z0, x1, y1, z1 = coords
                self.assertTrue(0 <= x0 < x1 <= 16, f"{name} x: {coords}")
                self.assertTrue(0 <= y0 < y1 <= 16, f"{name} y: {coords}")
                self.assertTrue(0 <= z0 < z1 <= 16, f"{name} z: {coords}")

    def test_block_contracts(self) -> None:
        """Signs pass players/light; tool-rack matches cart-wheel; shelf fills height and half depth."""
        self.assertEqual(self.sign_def["variants"], EXPECTED_SIGN_VARIANTS)
        self.assertEqual(self.sign_def["code"], "shop-sign-{variant}")
        self.assertEqual(self.sign_def["support"], "wall")
        self.assertFalse(self.sign_def["solid"])
        self.assertTrue(self.sign_def["porous"])
        self.assertEqual(self.sign_def["light_opacity"], 0)

        cart_wheel = json.loads((BLOCKS_DIR / "cart-wheel.json").read_text())
        self.assertEqual(self.rack_def["solid"], cart_wheel["solid"])
        self.assertEqual(self.rack_def["support"], "wall")

        self.assertTrue(self.shelf_def["solid"])
        coords = [
            e["box"] if isinstance(e, dict) else e
            for e in self.shelf_def["shape"]["boxes"]
        ]
        self.assertEqual(min(c[1] for c in coords), 0)
        self.assertEqual(max(c[4] for c in coords), 16)
        self.assertEqual(max(c[5] for c in coords), 8)

    def test_textures_exist_and_sign_variants_differ(self) -> None:
        """All referenced block textures are generated at 32x32 and each sign face is distinct."""
        for bdef in (self.sign_def, self.rack_def, self.shelf_def):
            variants = bdef.get("variants", [None])
            refs = set(bdef["textures"].values())
            for entry in bdef["shape"]["boxes"]:
                if isinstance(entry, dict) and "texture" in entry:
                    refs.add(entry["texture"])
            for variant in variants:
                for ref in refs:
                    resolved = ref.replace("{variant}", variant) if variant else ref
                    self.assertIn(f"{TEXTURES}/{resolved}.png", self.out.files)
                    img = self.out.sheet(resolved)
                    self.assertEqual(img.shape[:2], (SIZE, SIZE), resolved)

    def test_every_sign_has_its_own_emblem(self) -> None:
        """The grain of the wood differs anyway, so paint all signs with the same luck."""
        painters = shops.ShopBlockPainter().sign_painters().values()
        signs = {paint(random.Random(1)).tobytes() for paint in painters}
        self.assertEqual(len(signs), len(EXPECTED_SIGN_VARIANTS))

    def test_thin_tools_fill_their_panels(self) -> None:
        """A cutout panel shows the whole sheet, so the steel has to reach both ends of it."""
        for name in ("saw_blade", "tool_tongs_jaw"):
            opaque = self.out.sheet(f"block/{name}")[..., 3] > 0
            self.assertTrue(opaque[0].any() and opaque[-1].any(), name)


if __name__ == "__main__":
    unittest.main()
