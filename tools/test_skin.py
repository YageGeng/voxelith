"""Self-check of the traveler, the garments and the traders: what the game and the bare hand rely on."""

import json
import unittest
from pathlib import Path

import garments
import numpy as np
from canvas import OPAQUE, Grid, skin_face
from common import PACK
from figure import PARTS, PLACES
from settlers import SETTLERS
from skin import FACES, SIDES, SKIN, traveler_skin
from traders import TRADERS

COATS = (garments.FlaxShirt, garments.ReedCoat, garments.HideCoat, garments.WoolCoat)
TROUSERS = (garments.FlaxTrousers, garments.ReedLeggings, garments.WoolTrousers)
# Every part that reaches two rows into the one above it
JOINTS = {
    "hips": "chest",
    "forearm_l": "upper_arm_l",
    "forearm_r": "upper_arm_r",
    "shin_l": "thigh_l",
    "shin_r": "thigh_r",
}


class SkinTest(unittest.TestCase):
    """Reads the finished sheets part by part."""

    def setUp(self) -> None:
        """Paint everything once."""
        self.skin = traveler_skin()
        self.coats = [coat().sew() for coat in COATS]
        self.trousers = [trousers().sew() for trousers in TROUSERS]
        self.armor = garments.WoodenArmor().carve()
        self.metal_armors = [
            garments.CopperScaleArmor().forge(),
            *(
                garments.ChainArmor(ramp.tones).knit()
                for ramp in garments.BRONZE_RAMPS.values()
            ),
        ]
        self.garments = [*self.coats, *self.trousers, self.armor, *self.metal_armors]

    @staticmethod
    def face(sheet: Grid, part: str, side: str, outer: bool = False) -> Grid:
        """Cut one face out of a sheet."""
        x, y, width, height = skin_face(part, side, outer=outer)
        return sheet[y : y + height, x : x + width]

    def test_no_texel_is_half_transparent(self) -> None:
        """The game takes opaque and empty texels only, and a skin without holes."""
        for sheet in (self.skin, *self.garments):
            self.assertLessEqual(set(np.unique(sheet[..., 3])), {0, OPAQUE})
        for part in PARTS:
            for side in FACES:
                self.assertTrue(self.face(self.skin, part.name, side)[..., 3].all())

    def test_hands_have_one_color(self) -> None:
        """The first person sees the bare hand from every side."""
        for part in ("hand_l", "hand_r"):
            for side in FACES:
                hand = self.face(self.skin, part, side)
                self.assertTrue((hand[..., :3] == SKIN.tone(0.0)).all())

    def test_joints_match(self) -> None:
        """Both parts show the same texels where one reaches into the other."""
        for sheet in (self.skin, *self.garments):
            for lower, upper in JOINTS.items():
                for side in SIDES:
                    above = self.face(sheet, upper, side)[-2:]
                    below = self.face(sheet, lower, side)[:2]
                    np.testing.assert_array_equal(above, below, f"{lower} {side}")

    def test_garments_leave_the_face_and_the_hands_free(self) -> None:
        """No garment paints the head, the neck, a hand or a solid piece like the pouch."""
        dressed = ("chest", "hips", "upper_arm", "forearm", "thigh", "shin")
        for sheet in self.garments:
            for part, outer in PLACES:
                if not part.startswith(dressed):
                    for side in FACES:
                        self.assertFalse(self.face(sheet, part, side, outer).any())

    def test_coats_hide_the_coat_of_the_traveler(self) -> None:
        """Nothing of the belt, the pouch or the ragged hem looks out below another coat."""
        for sheet in self.coats:
            for part, _ in filter(lambda place: place[1], PLACES):
                if part.startswith(("head", "neck", "shin")):
                    continue
                for side in FACES:
                    old = self.face(self.skin, part, side, outer=True)[..., 3]
                    new = self.face(sheet, part, side, outer=True)[..., 3]
                    self.assertFalse(((old > 0) & (new == 0)).any(), f"{part} {side}")

    def test_coats_and_trousers_share_no_texel(self) -> None:
        """The order of dressing does not matter, and trousers replace all of the old ones."""
        for trousers in self.trousers:
            for coat in self.coats:
                both = (coat[..., 3] > 0) & (trousers[..., 3] > 0)
                self.assertFalse(both.any())
            for part in ("thigh_l", "thigh_r"):
                for side in FACES:
                    self.assertTrue(self.face(trousers, part, side)[..., 3].all())


class TraderTest(unittest.TestCase):
    """Reads the finished sheets of the traders."""

    def setUp(self) -> None:
        """Paint them all once."""
        self.traders = {
            name: trader().paint() for name, trader in (TRADERS | SETTLERS).items()
        }

    def test_every_price_list_has_a_skin(self) -> None:
        """Whoever trades in the game wears the sheet of the same name, and nobody else has one."""
        lists = Path(__file__).parents[1].glob(f"assets/{PACK}/traders/*.json")
        traders = [json.loads(path.read_text()) for path in lists]
        skins = {trader["code"]: trader["skin"] for trader in traders}
        self.assertEqual(
            skins, {name: f"entity/trader_{name}" for name in TRADERS | SETTLERS}
        )

    def test_the_skin_has_no_holes(self) -> None:
        """The game refuses a skin with an empty texel, or with a half transparent one anywhere."""
        for name, sheet in self.traders.items():
            self.assertLessEqual(set(np.unique(sheet[..., 3])), {0, OPAQUE}, name)
            for part in PARTS:
                for side in FACES:
                    skin = SkinTest.face(sheet, part.name, side)
                    self.assertTrue(skin[..., 3].all(), f"{name} {part.name} {side}")

    def test_joints_match(self) -> None:
        """Both layers go on from an upper part to the lower one."""
        for name, sheet in self.traders.items():
            for lower, upper in JOINTS.items():
                for side in SIDES:
                    for outer in (False, True):
                        above = SkinTest.face(sheet, upper, side, outer)[-2:]
                        below = SkinTest.face(sheet, lower, side, outer)[:2]
                        what = f"{name} {lower} {side} {outer}"
                        np.testing.assert_array_equal(above, below, what)

    def test_faces_are_even_and_in_sight(self) -> None:
        """Both halves of a face are alike, and no hat, hair or beard covers the eyes."""
        for name, trader in (TRADERS | SETTLERS).items():
            sheet = self.traders[name]
            face = SkinTest.face(sheet, "head", "north")
            cover = SkinTest.face(sheet, "head", "north", outer=True)
            # The locks of the hair may differ, and so may what they hide.
            seen = (cover[..., 3] == 0) & (cover[:, ::-1, 3] == 0)
            np.testing.assert_array_equal(face[seen], face[:, ::-1][seen], name)
            left, top = trader.head.corner
            eyes = [
                (left + x, top + y)
                for y, row in enumerate(trader.head.face)
                for x, key in enumerate(row)
                if key in "wpi"
            ]
            self.assertTrue(eyes)
            for x, y in eyes:
                self.assertEqual(cover[y, x, 3], 0, f"{name} {x} {y}")

    def test_nobody_shares_a_skin(self) -> None:
        """Every trader has a hand and a face unlike the others and the traveler."""
        sheets = [traveler_skin(), *self.traders.values()]
        for part, side in (("hand_r", "east"), ("head", "north")):
            looks = {SkinTest.face(sheet, part, side).tobytes() for sheet in sheets}
            self.assertEqual(len(looks), len(sheets), part)


if __name__ == "__main__":
    unittest.main()
