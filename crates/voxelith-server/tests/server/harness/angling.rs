//! Water with fish in it, and a line.
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{BlockPos, GameMode, ItemId};
use voxelith_protocol::{Angler, LineRequest};

use super::{Harness, NOON, TestWorld};

impl Harness {
    /// Read what everybody can see of the only line.
    pub fn angler(&self) -> Option<Angler> {
        let world = self.server.world();
        let mut query = world.try_query::<&Angler>().expect("replicated");
        query.iter(world).next().copied()
    }

    /// Ask for a line along the sight of a player.
    pub fn cast(&mut self, player: usize) {
        let cast = self.sight(player);
        self.send(player, cast);
        self.pump(3);
    }

    /// Name the cast that a client asks for with what it sees and holds.
    pub fn sight(&mut self, player: usize) -> LineRequest {
        let pose = *self.pose(player);
        let content = std::sync::Arc::clone(&self.content);
        let any = self.stack("base:fishing-rod", 1);
        let bags = &self.player(player).inventory;
        LineRequest::Cast {
            yaw: pose.yaw,
            pitch: pose.pitch,
            slot: bags.main_hand(),
            // Without a rod a broken client can still send anything.
            rod: bags.held(bags.main_hand()).copied().unwrap_or(any),
            bait: bags.bait(&content.items),
        }
    }

    /// Ask for the end of a line.
    pub fn reel(&mut self, player: usize) {
        self.send(player, LineRequest::Reel);
        self.pump(3);
    }

    /// Dig a pond of this size and depth into the column of the spawn, stand at its edge
    /// with a rod, and look at the water.
    pub fn flood(
        save: TestWorld,
        size: i32,
        depth: i32,
        players: usize,
    ) -> Self {
        let mut h = Self::meadow_in(save, NOON, players, &[], |_| {});
        let corner = h.corner();
        for (x, z) in (0..size).flat_map(|x| (0..size).map(move |z| (x, z))) {
            for y in 0..depth {
                let at = BlockPos(corner + IVec3::new(x, -y, z));
                h.put_up(at, "base:water-fresh");
            }
        }
        for player in 0..players {
            h.in_hand(player, "base:fishing-rod", 1);
            h.bank(player, size);
            h.player(player).mode = GameMode::Survival;
        }
        h
    }

    /// Put a player on the bank to the east of the pond, with the eyes on the water.
    fn bank(&mut self, player: usize, size: i32) {
        let z = 3 + player as i32 * 2;
        let bank = (self.corner() + IVec3::new(size, 1, z)).as_dvec3();
        let west = std::f32::consts::FRAC_PI_2;
        self.face(player, bank + DVec3::new(0.5, 0., 0.5), west);
        self.pose(player).pitch = -0.5;
    }

    /// Dig a flat pond, in which no fish ever shows itself.
    pub fn pond(size: i32) -> Self {
        Self::flood(TestWorld::new(), size, 1, 1)
    }

    /// Name the ground cell in the corner of the column where everything begins.
    pub fn corner(&self) -> IVec3 {
        let ground = BlockPos::from(self.spawn - DVec3::Y * 0.5);
        ground.chunk().origin().0.with_y(ground.0.y)
    }

    /// Wait until something pulls at the only line, and tell what it is.
    pub fn tug(&mut self, ticks: usize) -> Option<ItemId> {
        for _ in 0..ticks {
            if let Some(it) = self.angler().and_then(|it| it.bites) {
                return Some(it);
            }
            self.pump(1);
        }
        None
    }
}
