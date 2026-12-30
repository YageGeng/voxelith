//! Work in copper and bronze, from the coals to the mould.
use bevy::math::IVec3;
use voxelith_core::{BlockPos, Cast, GameMode, HeldSlot, ItemStack};
use voxelith_protocol::{Hold, HoldUse};

use super::Harness;

impl Harness {
    /// The slot in which these tests hold their things.
    pub const MAIN: HeldSlot = HeldSlot::Hotbar(0);

    /// Work in this place, under a roof that keeps the rain off the coals.
    pub fn foundry() -> (Self, BlockPos) {
        let mut h = Self::yard(1);
        let forge = h.near(-2, 0, 0);
        h.erect(BlockPos(forge.0 + 3 * IVec3::Y), "base:cobblestone");
        h.erect(forge, "base:forge");
        let tongs = h.stack("base:wooden-tongs", 1);
        h.player(0).inventory.offhand = Some(tongs);
        (h, forge)
    }

    /// Let some hours pass in one step.
    pub fn pass(&mut self, hours: f64) {
        let hour = self.hours() + hours;
        self.player(0).mode = GameMode::Creative;
        self.jump_to(hour - 0.25);
        self.player(0).mode = GameMode::Survival;
        self.pump(2);
    }

    /// Click with a stack in the main hand, and tell what is left of it.
    pub fn click_with(&mut self, pos: BlockPos, code: &str, count: u16) -> u16 {
        self.in_hand(0, code, count);
        self.interact(0, pos, Self::MAIN);
        self.pump(2);
        let left = self.player(0).inventory.hotbar[0].take();
        left.map_or(0, |stack| stack.count)
    }

    /// Click with an empty main hand and return what it holds then.
    pub fn grab(&mut self, pos: BlockPos) -> Option<ItemStack> {
        self.player(0).inventory.hotbar[0] = None;
        self.interact(0, pos, Self::MAIN);
        self.pump(2);
        self.player(0).inventory.hotbar[0].take()
    }

    /// Look at the metal in a mould.
    pub fn poured(&self, pos: BlockPos) -> Option<Cast> {
        self.layer(pos).casts.get(&pos.local()).copied()
    }

    /// Count the metal in a mould.
    pub fn units(&self, pos: BlockPos) -> u16 {
        let melt = self.poured(pos).and_then(|cast| cast.melt);
        melt.map_or(0, |melt| melt.units)
    }

    /// Hold the crucible over a mould.
    pub fn tilt(&mut self, player: usize, pos: BlockPos) {
        let hold = Hold {
            slot: Self::MAIN,
            target: Some(pos),
            press: 1,
        };
        self.send(player, HoldUse::Start(hold));
    }
}
