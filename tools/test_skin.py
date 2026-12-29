"""Self-check of the traveler and the garments: what the game and the bare hand rely on."""

import unittest

import garments
import numpy as np
from canvas import OPAQUE, Grid, skin_face
from figure import PARTS, PLACES
from skin import FACES, SIDES, SKIN, traveler_skin

COATS = (garments.FlaxShirt, garments.ReedCoat, garments.HideCoat)
TROUSERS = (garments.FlaxTrousers, garments.ReedLeggings)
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


if __name__ == "__main__":
    unittest.main()
