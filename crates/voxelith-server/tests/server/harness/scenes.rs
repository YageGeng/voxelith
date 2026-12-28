//! Places that are ready for a test, and what stands there.
use std::f32::consts::FRAC_PI_2;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{BlockPos, CHUNK_SIZE, Face, Facing, GameMode, SignText};
use voxelith_protocol::{BedNotice, Correction, DroppedItem, WriteSign};
use voxelith_server::ChunkMap;

use super::{HAND, Harness, TestWorld};

impl Harness {
    /// Let the players stand in the open on a floor of granite, with nothing else around.
    pub fn yard(players: usize) -> Self {
        Self::yard_in(TestWorld::new(), players)
    }

    /// Prepare the same floor in a world with rules of its own.
    pub fn yard_in(save: TestWorld, players: usize) -> Self {
        let mut h = Self::enter(save, players);
        h.bare_ground();
        let floor = h.id("base:granite");
        let feet = h.spawn.floor().as_ivec3();
        for x in -6..=6 {
            for z in -6..=6 {
                h.stamp(BlockPos(feet + IVec3::new(x, -1, z)), floor);
            }
        }
        for player in 0..players {
            h.player(player).mode = GameMode::Survival;
        }
        h
    }

    /// Read the code of a cell without the name of the pack.
    pub fn code(&self, pos: BlockPos) -> &str {
        let def = self.content.blocks.def(self.cell(pos).occupant());
        let code = def.expect("known block").code.as_str();
        code.split_once(':').expect("full code").1
    }

    /// Put one block down in front of the first player, who looks in this direction.
    ///
    /// Returns whether it arrived, and checks that the item was charged only then.
    pub fn put_down(
        &mut self,
        code: &str,
        pos: BlockPos,
        facing: Facing,
    ) -> bool {
        let back = Face::from(facing).normal() * -2;
        let feet = pos.0.with_y(self.spawn.floor().as_ivec3().y) + back;
        let position = feet.as_dvec3() + DVec3::new(0.5, 0., 0.5);
        self.face(0, position, -f32::from(facing as u8) * FRAC_PI_2);
        // An older drop could end up in the hand and spoil the count.
        self.clear_ground();
        self.in_hand(0, code, 2);
        let before = self.cell(pos);
        self.place(0, pos, HAND);
        self.pump(2);
        let left = self.player(0).inventory.held(HAND).expect("rest").count;
        let placed = self.cell(pos) != before;
        assert_eq!(left, 2 - u16::from(placed), "{code} at {pos:?}");
        placed
    }

    /// Count the items of one kind that lie on the ground.
    pub fn lying(&mut self, code: &str) -> u16 {
        let item = self.item(code);
        self.ground_items()
            .iter()
            .filter(|(_, stack, _)| stack.item == item)
            .map(|(_, stack, _)| stack.count)
            .sum()
    }

    pub const BED: &str = "base:hay-bed";

    /// Put a bed down across the border between two columns, foot first.
    ///
    /// The bed is also where the only player returns after death.
    pub fn bed_on_seam() -> (Self, [BlockPos; 2]) {
        let mut h = Self::yard(1);
        let home = h.spawn;
        let feet = home.floor().as_ivec3();
        let seam = feet.z - feet.z.rem_euclid(CHUNK_SIZE);
        let foot = feet.with_z(seam) + 2 * IVec3::X;
        let halves = [foot, foot - IVec3::Z].map(BlockPos);
        assert_ne!(halves[0].chunk(), halves[1].chunk());
        for at in halves {
            h.stamp(BlockPos(at.0 - IVec3::Y), h.id("base:planks"));
        }
        assert!(h.put_down(Self::BED, halves[0], Facing::North));
        h.player(0).inventory.hotbar[0] = None;
        h.lie_down(0, halves[0]);
        assert_eq!(h.received::<BedNotice>(0), [BedNotice::TooEarly]);
        (h, halves)
    }

    /// Put a door down whose halves are in two layers above the yard.
    pub fn door_on_seam(&mut self) -> [BlockPos; 2] {
        let home = self.spawn;
        let feet = home.floor().as_ivec3();
        let seam = feet.y + CHUNK_SIZE - 1 - feet.y.rem_euclid(CHUNK_SIZE);
        let lower = BlockPos(feet.with_y(seam) + 2 * IVec3::X);
        let halves = [lower, BlockPos(lower.0 + IVec3::Y)];
        assert_ne!(halves[0].chunk(), halves[1].chunk());
        self.stamp(BlockPos(lower.0 - IVec3::Y), self.id("base:planks"));
        self.spawn = lower.0.as_dvec3() - DVec3::X * 2.;
        assert!(self.put_down("base:door", lower, Facing::North));
        self.player(0).inventory.hotbar[0] = None;
        self.spawn = home;
        halves
    }

    /// Tell whether the layer of a cell is in memory.
    pub fn is_loaded(&self, pos: BlockPos) -> bool {
        let chunks = self.server.world().resource::<ChunkMap>();
        chunks.0.contains_key(&pos.chunk())
    }

    /// Start on an isolated floor, with a clear shaft for validated falls.
    pub fn shaft() -> Self {
        let mut h = Self::playing(1);
        h.bare_ground();
        h
    }

    /// Climb in accepted increments and land at the shaft floor.
    pub fn fall(&mut self, height: i32) {
        for y in 1..=height {
            self.move_to(self.spawn + DVec3::Y * f64::from(y));
        }
        self.move_to(self.spawn);
        assert!(self.received::<Correction>(0).is_empty());
    }

    /// Remove every item that lies around.
    pub fn clear_ground(&mut self) {
        let world = self.server.world_mut();
        let mut items = world.query_filtered::<Entity, With<DroppedItem>>();
        let items: Vec<_> = items.iter(world).collect();
        for item in items {
            world.despawn(item);
        }
    }

    /// Change a cell the way that the game does, so that every answer about rooms follows.
    pub fn erect(&mut self, pos: BlockPos, code: &str) {
        let id = self.id(code);
        let world = self.server.world_mut();
        assert!(ChunkMap::set_block(world, pos, id), "{pos:?} is loaded");
    }

    /// Put walls of one block around a cell, with this many cells of air on each side of it.
    pub fn walls(&mut self, center: BlockPos, air: i32, code: &str) {
        let wall = air + 1;
        for x in -wall..=wall {
            for y in -wall..=wall {
                for z in -wall..=wall {
                    let way = IVec3::new(x, y, z);
                    if way.abs().max_element() == wall {
                        self.erect(BlockPos(center.0 + way), code);
                    }
                }
            }
        }
    }

    /// Stand in the yard in a night of the first winter.
    pub fn winter_night() -> Self {
        let mut h = Self::yard(1);
        h.player(0).mode = GameMode::Creative;
        // Two in the morning in the middle of January.
        h.jump_to(108. * 24. + 5. * 24. + 2.);
        h.player(0).mode = GameMode::Survival;
        h
    }

    /// Wrap a text that has to fit on a sign.
    pub fn text(text: &str) -> SignText {
        SignText::try_from(text.to_owned()).expect("a text that fits")
    }

    /// Send a text without waiting for it.
    pub fn write_on(&mut self, player: usize, pos: BlockPos, text: &str) {
        let text = Self::text(text);
        self.send(player, WriteSign { pos, text });
    }
}
