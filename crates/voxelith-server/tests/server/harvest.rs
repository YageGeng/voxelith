//! Ripe bushes: one harvest a year, shared by all players and saved with the chunk. Their
//! cuttings grow into new ones where the climate suits them.
use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, Chunk, Climate, Content, GameMode, HeldSlot::Hotbar,
};
use voxelith_protocol::{
    BlockBatch, BlockChanged, ChunkData, ColumnClimate, MiningTarget,
    PlantTended,
};

use super::harness::{Harness, TestWorld};

impl Harness {
    /// The hour at which the saved bush ripens, in July of year two.
    const JULY: f64 = (18 * 4 * 24) as f64;

    /// Publish a saved green bush in summer with all clients in reach.
    fn berry_patch(count: usize) -> (Self, BlockPos) {
        let world = TestWorld::new();
        let content = Content::load(&world.0.content_root).expect("base pack");
        let pos = Self::target(world.files().expect("new world").spawn());
        // A non-default calendar catches hard-coded nine-day months.
        world.set_metadata("/rules/calendar/days_per_month", 4);
        world.set_hour(Self::JULY);
        let green = content.blocks.id("base:berry-bush-blueberry");
        let mut chunk = Chunk::uniform(BlockId::AIR);
        chunk.set_environment(pos.local(), green.expect("green bush"));
        world.write_chunk(pos.chunk(), &chunk, &content);
        let h = Self::enter(world, count);
        assert_eq!(h.block(pos), h.id("base:berry-bush-blueberry-ripe"));
        assert!(!h.layer(pos).dirty);
        (h, pos)
    }
}

/// The first interaction row broadcasts one edit and pays only for a reachable ripe target.
#[test]
fn interact_harvests_ripe_bush() {
    let (mut h, pos) = Harness::berry_patch(1);
    let far = BlockPos(pos.0 + IVec3::X * 12);
    h.stamp(far, h.id("base:berry-bush-blueberry-ripe"));
    h.interact(0, far, Hotbar(0));
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    let block = h.id("base:berry-bush-blueberry");
    assert_eq!(h.block(pos), block);
    let chunk = h.layer(pos);
    assert_eq!(chunk.tended.get(&pos.local()), Some(&1728));
    assert!(chunk.dirty);
    assert_eq!(
        h.received::<BlockChanged>(0),
        [BlockChanged {
            pos,
            cell: block.into()
        }]
    );
    assert_eq!(h.drops().len(), 1);
    let stack = h.drops()[0].stack;
    assert_eq!(stack.item, h.item("base:blueberry"));
    assert!((2..=4).contains(&stack.count));
    assert_eq!(stack.spoil, Some(0));
}

/// A removed bush must not leave a harvest restriction on its former cell.
#[test]
fn mining_a_picked_bush_clears_its_hour() {
    let (mut h, pos) = Harness::berry_patch(1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert!(h.layer(pos).tended.contains_key(&pos.local()));
    // Instant mining isolates the edit from automatic berry pickup changing the held item.
    h.player(0).mode = GameMode::Creative;
    h.send(0, MiningTarget(Some(pos)));
    h.pump(2);
    assert_eq!(h.block(pos), BlockId::AIR);
    assert!(!h.layer(pos).tended.contains_key(&pos.local()));
}

/// Both clients flush before the next server tick, so only the first can win.
#[test]
fn two_players_harvest_same_bush_once() {
    let (mut h, pos) = Harness::berry_patch(2);
    h.interact(0, pos, Hotbar(0));
    h.interact(1, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.drops().len(), 1);
    for client in 0..2 {
        assert_eq!(h.received::<BlockChanged>(client).len(), 1);
    }
}

/// Reloading from disk during the same season must not regenerate the berries.
#[test]
fn harvests_persist() {
    let (mut h, pos) = Harness::berry_patch(1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    let h = h.restart();
    let chunk = h.layer(pos);
    assert_eq!(chunk.tended.get(&pos.local()), Some(&1728));
    assert_eq!(chunk.get(pos.local()), h.id("base:berry-bush-blueberry"));
    assert!(!chunk.dirty);
}

/// Hourly jobs publish a batch for a new bush while leaving a picked one green.
#[test]
fn hourly_bush_refresh_respects_harvest() {
    let (mut h, pos) = Harness::berry_patch(1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    let other = BlockPos(pos.0 + IVec3::X);
    let green = h.id("base:berry-bush-blueberry");
    let ripe = h.id("base:berry-bush-blueberry-ripe");
    h.stamp(other, green);
    h.jump_to(Harness::JULY + 1.);
    h.pump_until(
        |h| {
            h.received::<BlockBatch>(0).iter().any(|batch| {
                batch.chunk == other.chunk()
                    // A ripe bush has no buried plant in its cell.
                    && batch.changes.contains(&(other.local(), ripe.into()))
            })
        },
        200,
    );
    assert_eq!(h.block(pos), green);
    assert_eq!(h.block(other), ripe);
}

/// A knife takes two cuttings from either form, and anything else at most one stick.
#[test]
fn a_knife_takes_cuttings() {
    let mut h = Harness::playing(1);
    let pos = h.plot();
    let soil = h.id("base:soil-medium");
    h.stamp(BlockPos(pos.0 - IVec3::Y), soil);
    let mut sticks = 0;
    for round in 0..12 {
        for (tool, cuttings) in [("base:stone-knife", 2), ("base:stone-axe", 0)]
        {
            let form = ["", "-ripe"][round % 2];
            let bush = h.id(&format!("base:berry-bush-strawberry{form}"));
            h.stamp(pos, bush);
            // Nothing else may enter the hand and interrupt the work.
            h.clear_ground();
            h.in_hand(0, tool, 1);
            let before = h.drops().len();
            h.break_down(pos);
            h.pump(1);
            let drops = h.spilled().split_off(before);
            if cuttings > 0 {
                assert_eq!(drops, [("base:strawberry-cutting", cuttings)]);
            } else {
                assert!(drops.iter().all(|drop| *drop == ("base:stick", 1)));
                sticks += drops.len();
            }
        }
    }
    assert!((1..12).contains(&sticks), "{sticks} sticks");
}

impl Harness {
    /// Name the four cuttings, in the order in which the tests plant them.
    const CUTTINGS: [&str; 4] =
        ["strawberry", "blueberry", "lingonberry", "acerola"];

    /// Plant one cutting of each kind in a row, and return the cells with the hour.
    fn plant_cuttings(&mut self) -> ([BlockPos; 4], u32) {
        let base = self.plot();
        let cells = [-1, 0, 1, 2].map(|z| BlockPos(base.0 + IVec3::Z * z));
        for (pos, kind) in cells.into_iter().zip(Self::CUTTINGS) {
            let soil = self.id("base:soil-low-grass");
            self.stamp(pos, BlockId::AIR);
            self.stamp(BlockPos(pos.0 - IVec3::Y), soil);
            let cutting = self.id(&format!("base:{kind}-cutting"));
            let slot = self.equip(0, cutting);
            self.place(0, pos, slot);
            self.pump(2);
            assert_eq!(self.block(pos), cutting);
        }
        let clock = self
            .server
            .world()
            .resource::<voxelith_server::WorldClock>();
        #[expect(clippy::cast_sign_loss, reason = "the clock starts at zero")]
        let hour = clock.time().total_hours.floor() as u32;
        for pos in cells {
            let layer = self.layer(pos);
            assert_eq!(layer.tended.get(&pos.local()), Some(&hour));
            assert!(layer.dirty);
        }
        (cells, hour)
    }

    /// Foretell from the public climate grid what each cutting turns into.
    fn foretold(&self, cells: [BlockPos; 4]) -> [(Climate, BlockId); 4] {
        let blocks = &self.content.blocks;
        let mut kinds =
            cells.into_iter().zip(Self::CUTTINGS).map(|(pos, kind)| {
                let column = pos.chunk().0.xz();
                let grid = self.generator().column_climate(column);
                let grid = ColumnClimate::from((column, &grid));
                let (mean, rain) = grid.annual_at(pos);
                let cutting = self.id(&format!("base:{kind}-cutting"));
                let growth = blocks
                    .def(cutting)
                    .and_then(|def| def.regrows())
                    .expect("a cutting");
                let climate = growth.climate(blocks, mean, rain);
                (climate, growth.outcome(climate))
            });
        std::array::from_fn(|_| kinds.next().expect("four kinds"))
    }

    /// Require that nothing but the hour in which a bush grew up in its season is left.
    #[track_caller]
    fn assert_bush_hour(&self, pos: BlockPos, planted: u32) {
        let Some(&grown) = self.layer(pos).tended.get(&pos.local()) else {
            return;
        };
        assert!(self.content.blocks.berry(self.block(pos)).is_some());
        assert!((planted + 240..=planted + 336).contains(&grown));
    }
}

/// Cuttings take root in soil only, and their fate shows after ten to fourteen days.
#[test]
fn cuttings_grow_up_or_wither() {
    let mut h = Harness::playing(1);
    let pos = h.plot();
    // Rock and sand are no soil.
    for ground in ["base:granite", "base:sand"] {
        h.stamp(BlockPos(pos.0 - IVec3::Y), h.id(ground));
        h.stamp(pos, BlockId::AIR);
        let slot = h.equip(0, h.id("base:blueberry-cutting"));
        h.place(0, pos, slot);
        h.pump(2);
        assert_eq!(h.block(pos), BlockId::AIR, "{ground}");
    }
    let (cells, hour) = h.plant_cuttings();
    // A client foretells the same days from the hour that it hears.
    let told: Vec<_> = h.received::<PlantTended>(0).to_vec();
    assert_eq!(told, cells.map(|pos| PlantTended { pos, hour }));
    let fates = h.foretold(cells);
    // The temperate start of the world suits only some of them.
    assert!(
        fates
            .iter()
            .any(|(climate, _)| *climate == Climate::Suitable)
    );
    assert!(
        fates
            .iter()
            .any(|(climate, _)| *climate != Climate::Suitable)
    );

    h.player(0).mode = GameMode::Creative;
    h.jump_to(f64::from(hour) + 239.);
    h.pump(40);
    for (pos, kind) in cells.into_iter().zip(Harness::CUTTINGS) {
        assert_eq!(h.block(pos), h.id(&format!("base:{kind}-cutting")));
    }
    h.jump_to(f64::from(hour) + 337.);
    h.pump_until(
        |h| {
            cells
                .into_iter()
                .zip(fates)
                .all(|(p, (_, id))| h.block(p) == id)
        },
        200,
    );
    for pos in cells {
        h.assert_bush_hour(pos, hour);
        assert!(h.layer(pos).dirty);
    }
}

/// The days also pass in a closed world, and a newcomer hears when each was planted.
#[test]
fn cuttings_grow_while_the_world_is_closed() {
    let mut h = Harness::enter(TestWorld::new(), 1);
    h.player(0).mode = GameMode::Creative;
    let (cells, hour) = h.plant_cuttings();
    let mut h = h.restart();
    for pos in cells {
        let mut sent = h.received::<ChunkData>(0).iter();
        let sent = sent.rfind(|data| data.pos == pos.chunk());
        let tended = &sent.expect("streamed layer").tended;
        assert_eq!(tended.get(&pos.local()), Some(&hour));
    }
    // Write the departure before the hour changes on disk.
    h.clients.clear();
    h.pump(5);
    let h = h.reopen_at(f64::from(hour) + 337.);
    for (pos, (_, block)) in cells.into_iter().zip(h.foretold(cells)) {
        assert_eq!(h.block(pos), block);
        h.assert_bush_hour(pos, hour);
    }
}

/// Only a cutting shows how long it still takes, so nobody hears about other plants.
#[test]
fn only_cuttings_tell_their_hour() {
    let mut h = Harness::playing(1);
    let (cells, hour) = h.plant_cuttings();
    let told = h.received::<PlantTended>(0).len();
    assert_eq!(told, cells.len());
    let stub = BlockPos(cells[0].0 - IVec3::Z);
    let ground = BlockPos(stub.0 - IVec3::Y);
    h.stamp(ground, h.id("base:soil-medium"));
    h.stamp(stub, h.id("base:reed-lower"));
    h.stamp(BlockPos(stub.0 + IVec3::Y), h.id("base:reed-upper"));
    h.in_hand(0, "base:stone-knife", 1);
    h.break_down(stub);
    assert_eq!(h.block(stub), h.id("base:reed-cut"));
    let kept = h.layer(stub).tended.get(&stub.local());
    assert_eq!(kept, Some(&hour));
    assert_eq!(h.received::<PlantTended>(0).len(), told);
    let h = h.restart();
    let sent = h.received::<ChunkData>(0).iter();
    let hours: usize = sent.map(|data| data.tended.len()).sum();
    assert_eq!(hours, cells.len());
}

/// A cutting that somebody pulls out takes its hour along.
#[test]
fn a_new_cutting_starts_from_its_own_hour() {
    let mut h = Harness::playing(1);
    let (cells, hour) = h.plant_cuttings();
    let pos = cells[0];
    h.player(0).inventory.hotbar[0] = None;
    let before = h.drops().len();
    h.break_down(pos);
    h.pump(1);
    assert_eq!(h.spilled()[before..], [("base:strawberry-cutting", 1)]);
    assert_eq!(h.layer(pos).tended.get(&pos.local()), None);
    // Nobody starves on the way.
    h.player(0).mode = GameMode::Creative;
    h.jump_to(f64::from(hour) + 100.);
    let slot = h.equip(0, h.id("base:strawberry-cutting"));
    h.place(0, pos, slot);
    h.pump(2);
    let later = h.layer(pos).tended.get(&pos.local());
    assert_eq!(later, Some(&(hour + 100)));
}
