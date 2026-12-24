//! Blocks that share their cell with still water, through the real transport.
use bevy::{math::DVec3, prelude::*};
use voxelith_climate::CalendarConfig;
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, CellState, ChestSlots, GameMode, ItemStack,
    LocalIndex,
};
use voxelith_protocol::{BlockChanged, Correction, MiningTarget, PlayerPose};
use voxelith_server::{ChunkMap, WorldSave};

use super::harness::{Harness, TestWorld};

impl Harness {
    /// Fill a basin of three by three cells, two deep, on a granite floor beside the player.
    ///
    /// Returns the middle of its upper layer.
    fn basin(&mut self, water: &str) -> BlockPos {
        let middle = self.plot();
        for x in -2..=2_i32 {
            for z in -2..=2_i32 {
                for y in -2..=2 {
                    let inside = x.abs().max(z.abs()) < 2;
                    let code = match y {
                        -2 => "base:granite",
                        -1..=0 if inside => water,
                        _ => "core:air",
                    };
                    self.stamp(
                        BlockPos(middle.0 + IVec3::new(x, y, z)),
                        self.id(code),
                    );
                }
            }
        }
        middle
    }

    /// Look up a block of the pack under test.
    fn id(&self, code: &str) -> BlockId {
        self.content.blocks.id(code).expect(code)
    }

    /// Name a cell by the codes of its block and of the thing inside.
    fn holding(&self, block: &str, inner: Option<&str>) -> CellState {
        CellState {
            block: self.id(block),
            inner: inner.map(|code| self.id(code)),
        }
    }

    /// Read the authoritative cell.
    fn at(&self, pos: BlockPos) -> CellState {
        let chunks = self.server.world().resource::<ChunkMap>();
        chunks.cell(pos).expect("resident cell")
    }

    /// Edit a cell with all consequences and let the clients hear of it.
    fn set(&mut self, pos: BlockPos, cell: CellState) {
        assert!(ChunkMap::set_block(self.server.world_mut(), pos, cell));
        self.pump(2);
    }

    /// Place a block by hand and return the cell that results.
    fn put(&mut self, pos: BlockPos, code: &str) -> CellState {
        let block = self.id(code);
        let slot = self.equip(0, block);
        self.place(0, pos, slot);
        self.pump(2);
        self.at(pos)
    }

    /// Break a block at once and return the cell that remains.
    fn dig(&mut self, pos: BlockPos) -> CellState {
        self.player(0).mode = GameMode::Creative;
        self.send(0, MiningTarget(Some(pos)));
        self.pump(3);
        self.send(0, MiningTarget(None));
        self.pump(1);
        self.at(pos)
    }
}

/// Partial blocks stand in the water, full ones replace it, and the rest stays dry.
#[test]
fn placing_into_water_follows_the_block() {
    let mut h = Harness::playing(1);
    let top = h.basin("base:water-salt");
    let bed = BlockPos(top.0 - IVec3::Y);
    for (pos, code, block, inner) in [
        (
            top,
            "base:slab-planks",
            "base:water-salt",
            Some("base:slab-planks"),
        ),
        (top, "base:chest", "base:water-salt", Some("base:chest")),
        (
            bed,
            "base:loose-stones",
            "base:water-salt",
            Some("base:loose-stones"),
        ),
        // Nothing carries a stone in the middle of the water.
        (top, "base:loose-stones", "base:water-salt", None),
        (bed, "base:torch", "base:water-salt", None),
        (bed, "base:fire-pit", "base:water-salt", None),
        (top, "base:granite", "base:granite", None),
    ] {
        h.basin("base:water-salt");
        let result = h.put(pos, code);
        assert_eq!(result, h.holding(block, inner), "{code}");
        // A refused block stays in the hand.
        let placed = result != h.holding("base:water-salt", None);
        assert_eq!(h.player(0).inventory.hotbar[0].is_none(), placed, "{code}");
    }
}

/// A slab or a chest fills its cell, while plants and stones make room.
#[test]
fn occupied_water_accepts_only_replacements() {
    let mut h = Harness::playing(1);
    let top = h.basin("base:water-fresh");
    let bed = BlockPos(top.0 - IVec3::Y);
    for code in ["base:slab-planks", "base:chest"] {
        let full = h.holding("base:water-fresh", Some(code));
        h.set(top, full);
        assert_eq!(h.put(top, "base:granite"), full);
        assert_eq!(h.put(top, "base:slab-cobblestone"), full);
    }
    let stones = h.holding("base:water-fresh", Some("base:loose-stones"));
    h.set(bed, stones);
    assert_eq!(
        h.put(bed, "base:slab-planks"),
        h.holding("base:water-fresh", Some("base:slab-planks"))
    );
    // A reed loses its upper half together with the lower one.
    h.basin("base:water-fresh");
    h.set(bed, h.id("base:granite").into());
    h.set(top, h.holding("base:water-fresh", Some("base:reed-lower")));
    let tip = BlockPos(top.0 + IVec3::Y);
    h.set(tip, h.id("base:reed-upper").into());
    assert_eq!(h.at(tip), h.id("base:reed-upper").into());
    assert_eq!(
        h.put(top, "base:slab-planks"),
        h.holding("base:water-fresh", Some("base:slab-planks"))
    );
    assert_eq!(h.at(tip), BlockId::AIR.into());
}

/// A slab in the water in which a player stands would trap that player.
#[test]
fn slabs_in_water_respect_the_player() {
    let mut h = Harness::playing(1);
    let top = h.basin("base:water-fresh");
    let bed = BlockPos(top.0 - IVec3::Y);
    h.move_player(bed.0.as_dvec3() + DVec3::new(0.5, 0., 0.5));
    for pos in [bed, top] {
        assert_eq!(
            h.put(pos, "base:slab-planks"),
            h.holding("base:water-fresh", None)
        );
    }
}

/// Taking a block out of the water leaves the water and pays its drops once.
#[test]
fn breaking_in_water_leaves_the_water() {
    let mut h = Harness::playing(1);
    let top = h.basin("base:water-fresh");
    let water = h.holding("base:water-fresh", None);
    for code in ["base:slab-planks", "base:loose-stones", "base:reed-lower"] {
        h.stamp(top, h.holding("base:water-fresh", Some(code)));
        assert_eq!(h.dig(top), water, "{code}");
        let edits = h.received::<BlockChanged>(0);
        assert_eq!(
            edits.last(),
            Some(&BlockChanged {
                pos: top,
                cell: water
            })
        );
    }
    h.set(top, h.holding("base:water-fresh", Some("base:chest")));
    let granite = h.content.items.id("base:granite").expect("granite item");
    let stack = ItemStack::fresh(granite, 7, &h.content).expect("stones");
    let mut slots = ChestSlots::default();
    slots.0[4] = Some(stack);
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    let chunk = chunks.0.get_mut(&top.chunk()).expect("resident chunk");
    chunk.chests.insert(top.local(), slots);
    let before = h.drops().len();
    assert_eq!(h.dig(top), water);
    let spilled = h.drops().get(before..).expect("drop history");
    assert_eq!(spilled.len(), 1);
    assert_eq!(spilled[0].stack, stack);
    let chunks = &h.server.world().resource::<ChunkMap>().0;
    assert!(chunks[&top.chunk()].chests.is_empty());
}

/// Whatever stands in the water falls with its floor, link by link.
#[test]
fn support_loss_empties_the_water() {
    let mut h = Harness::playing(1);
    let top = h.basin("base:water-fresh");
    let bed = BlockPos(top.0 - IVec3::Y);
    let floor = BlockPos(bed.0 - IVec3::Y);
    h.stamp(floor, h.id("base:gravel"));
    let water = h.holding("base:water-fresh", None);
    let stem = h.holding("base:water-fresh", Some("base:milfoil"));
    for pos in [bed, top] {
        h.set(pos, stem);
        assert_eq!(h.at(pos), stem);
    }
    // The upper link goes alone, and the lower one takes the upper with it.
    assert_eq!(h.dig(top), water);
    assert_eq!(h.at(bed), stem);
    h.set(top, stem);
    assert_eq!(h.dig(bed), water);
    assert_eq!(h.at(top), water);
    h.set(bed, stem);
    h.set(top, stem);
    // Water closes the gap in the floor and carries nothing.
    assert_eq!(h.dig(floor), water);
    assert_eq!((h.at(bed), h.at(top)), (water, water));

    h.basin("base:water-fresh");
    h.set(
        bed,
        h.holding("base:water-fresh", Some("base:loose-stones")),
    );
    let before = h.drops().len();
    h.dig(floor);
    assert_eq!(h.at(bed), water);
    assert_eq!(h.drops().len(), before + 1, "the stones drop");
}

/// Corals hold on to the rock of a reef, in any water, and fall together with it.
#[test]
fn corals_fall_with_their_pedestal() {
    let mut h = Harness::playing(1);
    for kind in ["base:water-salt", "base:water-fresh"] {
        let top = h.basin(kind);
        let bed = BlockPos(top.0 - IVec3::Y);
        let floor = BlockPos(bed.0 - IVec3::Y);
        let water = h.holding(kind, None);
        let coral = h.holding(kind, Some("base:coral-table"));
        // Neither granite nor open water carries a coral.
        for pos in [bed, top] {
            assert_eq!(h.put(pos, "base:coral-table"), water);
        }
        h.stamp(floor, h.id("base:reef-rock-rose"));
        assert_eq!(h.put(bed, "base:coral-table"), coral);
        // A hand takes it, but no other block crushes it.
        assert_eq!(h.put(bed, "base:granite"), coral);
        assert_eq!(h.dig(bed), water);
        h.set(bed, h.holding(kind, Some("base:reef-pedestal")));
        assert_eq!(h.put(top, "base:coral-table"), coral);
        let before = h.drops().len();
        // Water closes the gap, and both storeys come down as items.
        assert_eq!(h.dig(floor), water);
        assert_eq!((h.at(bed), h.at(top)), (water, water));
        let drops = h.drops();
        let mut fallen: Vec<_> = drops
            .iter()
            .skip(before)
            .map(|drop| {
                let item = h.content.items.def(drop.stack.item);
                item.expect("dropped item").code.as_str()
            })
            .collect();
        fallen.sort_unstable();
        assert_eq!(fallen, ["base:coral-table", "base:reef-rock-gray"]);
    }
}

/// Still water closes a gap from above or from two sides, and never spreads.
#[test]
fn removed_blocks_let_the_water_back() {
    let mut h = Harness::playing(1);
    let top = h.basin("base:water-fresh");
    let granite: CellState = h.id("base:granite").into();
    let at = |x, y, z| BlockPos(top.0 + IVec3::new(x, y, z));
    let (fresh, salt) = (
        h.holding("base:water-fresh", None),
        h.holding("base:water-salt", None),
    );
    let air: CellState = BlockId::AIR.into();
    // Below the surface, in its middle, at its corner, and one step outside.
    for (pos, expected) in [
        (at(0, -1, 0), fresh),
        (at(0, 0, 0), fresh),
        (at(1, 0, 1), fresh),
        (at(2, 0, 0), air),
        (at(0, 1, 0), air),
    ] {
        h.stamp(pos, granite.block);
        assert_eq!(h.dig(pos), expected, "{pos:?}");
    }
    // The more common water wins, and fresh water wins a draw.
    for (salty, expected) in [(1, fresh), (2, fresh), (3, salt)] {
        h.basin("base:water-fresh");
        for offset in [(1, 0), (-1, 0), (0, 1)].into_iter().take(salty) {
            h.stamp(at(offset.0, 0, offset.1), salt.block);
        }
        h.stamp(top, granite.block);
        assert_eq!(h.dig(top), expected, "{salty} sides of salt water");
    }
    // Ice is water in another season, and a plant in the water changes nothing.
    h.basin("core:air");
    h.stamp(at(1, 0, 0), h.id("base:lake-ice"));
    h.stamp(
        at(-1, 0, 0),
        h.holding("base:water-fresh", Some("base:loose-stones")),
    );
    h.stamp(top, granite.block);
    assert_eq!(h.dig(top), fresh);
}

/// A gap at the border of a chunk asks the neighbour, which may be missing.
#[test]
fn refilling_reads_across_chunks() {
    let mut h = Harness::playing(1);
    let spawn = h.spawn.floor().as_ivec3();
    let edge = BlockPos(spawn).chunk().0.x * CHUNK_SIZE + CHUNK_SIZE - 1;
    let pos = BlockPos(IVec3::new(edge, spawn.y + 3, spawn.z));
    h.move_player(pos.0.as_dvec3() - DVec3::new(1.5, 2., 0.));
    let fresh = h.holding("base:water-fresh", None);
    let layout = |h: &mut Harness| {
        for offset in [IVec3::ZERO, IVec3::Y, IVec3::NEG_X, IVec3::NEG_Z] {
            h.stamp(BlockPos(pos.0 + offset), BlockId::AIR);
        }
        h.stamp(pos, h.id("base:granite"));
        h.stamp(BlockPos(pos.0 + IVec3::Z), fresh.block);
    };
    let east = BlockPos(pos.0 + IVec3::X);
    assert_ne!(east.chunk(), pos.chunk());
    layout(&mut h);
    h.stamp(east, fresh.block);
    assert_eq!(h.dig(pos), fresh);
    layout(&mut h);
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    chunks.0.remove(&east.chunk()).expect("resident neighbour");
    assert_eq!(h.dig(pos), BlockId::AIR.into());
}

/// Winter closes the lake around plants and stones, but not around a slab.
#[test]
fn ice_surrounds_what_stands_in_the_lake() {
    let ponds: Vec<_> = (1..=4)
        .map(|x| (LocalIndex::new(x, 1, 0), "base:water-fresh"))
        .collect();
    let world = TestWorld::new().lake(
        TestWorld::SUMMER,
        Some(&ponds),
        Some(GameMode::Creative),
    );
    let mut h = Harness::at_lake(world);
    let at = |x, y| TestWorld::SHORE.block(LocalIndex::new(x, y, 0));
    let inner = [
        None,
        Some("base:reed-lower"),
        Some("base:loose-stones"),
        Some("base:slab-planks"),
    ];
    for (x, code) in (1..).zip(inner) {
        h.set(at(x, 1), h.holding("base:water-fresh", code));
    }
    h.set(at(2, 2), h.id("base:reed-upper").into());
    let year = CalendarConfig::default().hours_per_year();
    h.advance_shore_to(TestWorld::WINTER + year);
    for (x, code) in (1..).zip(inner) {
        let open = code == Some("base:slab-planks");
        let medium = if open {
            "base:water-fresh"
        } else {
            "base:lake-ice"
        };
        assert_eq!(
            h.at(at(x, 1)),
            h.holding(medium, code),
            "{code:?} in winter"
        );
    }
    assert_eq!(h.at(at(2, 2)), h.id("base:reed-upper").into());
    // Mining the ice frees the stones, which stay where they are.
    assert_eq!(h.dig(at(3, 1)), h.holding("base:water-fresh", inner[2]));

    h.server
        .world()
        .resource::<WorldSave>()
        .save_chunk(TestWorld::SHORE, h.shore(), &h.content)
        .expect("save frozen shore");
    let h = h.reopen_at(TestWorld::SUMMER + year);
    for (x, code) in (1..).zip(inner) {
        assert_eq!(
            h.at(at(x, 1)),
            h.holding("base:water-fresh", code),
            "{code:?} after the thaw"
        );
    }
    assert_eq!(h.at(at(2, 2)), h.id("base:reed-upper").into());
}

/// A body rests on a slab below the surface, like on any other slab.
#[test]
fn slabs_in_water_carry_the_player() {
    let mut h = Harness::playing(1);
    let top = h.basin("base:water-fresh");
    let bed = BlockPos(top.0 - IVec3::Y);
    h.set(bed, h.holding("base:water-fresh", Some("base:slab-planks")));
    let feet = bed.0.as_dvec3() + DVec3::new(0.5, 0.5, 0.5);
    h.move_player(feet);
    let corrections = |h: &Harness| h.received::<Correction>(0).len();
    h.move_to(feet + DVec3::X * 0.1);
    assert_eq!(corrections(&h), 0);
    // The lower half of the cell belongs to the slab.
    h.move_to(feet - DVec3::Y * 0.3);
    assert_eq!(corrections(&h), 1);
    let world = h.server.world_mut();
    let pose = world.query::<&PlayerPose>().single(world).expect("player");
    assert!((pose.position.y - feet.y).abs() < 1e-9);
}
