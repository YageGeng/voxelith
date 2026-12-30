//! Fell whole trees with an axe, and leave everything alone that did not grow there.
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, ColumnPos, DamageCause, GameMode,
    HeldSlot::Hotbar, SEA_LEVEL, Wear,
};
use voxelith_protocol::{
    BlockBatch, BlockChanged, FellingTime, InventorySnapshot, MiningTarget,
    TreeFelled,
};
use voxelith_server::ChunkMap;
use voxelith_worldgen::GrownTree;

use super::harness::{Harness, TestWorld};

/// A player with an axe in reach of the foot of a tree.
struct Woods {
    h: Harness,
    tree: GrownTree,
}

impl Woods {
    /// Walk to the first tree of a kind that a test can use, starting from a column.
    fn enter(
        log: &str,
        from: IVec2,
        wanted: impl Fn(&Harness, &GrownTree) -> bool,
    ) -> Self {
        let mut save = TestWorld::new();
        save.0.creation.as_mut().expect("a new world").seed = 1;
        let mut h = Harness::enter(save, 1);
        let log = h.id(log);
        let start = Instant::now();
        let tree = (0..40 * 40)
            .map(|i| from + IVec2::new(i % 40, i / 40))
            .flat_map(|at| {
                h.generator().tree_roots(ColumnPos(at)).collect::<Vec<_>>()
            })
            .filter(|(_, wood)| *wood == log)
            .filter_map(|(root, _)| {
                let world = h.generator();
                world.tree_at(root, |column| Some(world.native(column)))
            })
            .find(|tree| tree.cells.len() > 60 && wanted(&h, tree))
            .expect("a tree for this test");
        println!("found {:?} in {:?}", tree.root, start.elapsed());
        let beside = tree.root.0.as_dvec3() + DVec3::new(2.5, 1., 0.5);
        h.move_player(beside);
        let chunks: HashSet<_> =
            tree.cells.iter().map(|(pos, _)| pos.chunk()).collect();
        h.pump_until(
            |h| {
                let map = h.server.world().resource::<ChunkMap>();
                chunks.iter().all(|pos| map.0.contains_key(pos))
            },
            300,
        );
        h.pump(3);
        let mut woods = Self { h, tree };
        // Only what stands counts, and the seasons may have hidden some of it.
        let cells = woods.tree.cells.clone();
        for (pos, block) in cells {
            assert_eq!(woods.h.block(pos), block, "{pos:?}");
        }
        woods.h.player(0).mode = GameMode::Survival;
        woods.h.in_hand(0, "base:stone-axe", 1);
        woods
    }

    /// Any oak close to the spawn.
    fn oak() -> Self {
        Self::enter("base:log-oak", IVec2::new(-10, -10), |_, _| true)
    }

    /// Count the logs of the whole tree.
    fn logs(&self) -> usize {
        let leaves = self.tree.leaves;
        self.tree.cells.iter().filter(|it| it.1 != leaves).count()
    }

    /// Tell which of the cells of the tree still hold it.
    fn standing(&self) -> Vec<BlockPos> {
        let cells = self.tree.cells.iter();
        let left = cells.filter(|(pos, block)| self.h.block(*pos) == *block);
        left.map(|it| it.0).collect()
    }

    /// Strike a block until it is gone, and count the ticks.
    fn strike(&mut self, pos: BlockPos, most: usize) -> usize {
        let block = self.h.block(pos);
        self.h.send(0, MiningTarget::from(Some(pos)));
        let ticks = (1..=most).find(|_| {
            self.h.pump(1);
            self.h.block(pos) != block
        });
        self.h.send(0, MiningTarget::from(None));
        self.h.pump(3);
        ticks.unwrap_or(0)
    }

    /// Find a cell of air right beside the lower trunk.
    fn beside(&self) -> BlockPos {
        let steps = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
        let air = |pos: &BlockPos| self.h.block(*pos) == BlockId::AIR;
        (2..6)
            .flat_map(|y| steps.map(|step| step + IVec3::Y * y))
            .map(|step| BlockPos(self.tree.root.0 + step))
            .find(air)
            .expect("room beside the trunk")
    }

    /// Add up everything of one kind that fell out.
    fn spilled(&self, code: &str) -> usize {
        let fallen = self.h.spilled();
        let fallen = fallen.iter().filter(|it| it.0 == code);
        fallen.map(|it| usize::from(it.1)).sum()
    }

    /// List every cell of another tree right beside one of this tree.
    fn neighbours(h: &Harness, tree: &GrownTree) -> Vec<(BlockPos, BlockId)> {
        let own: HashSet<_> = tree.cells.iter().map(|it| it.0).collect();
        let center = tree.root.column();
        (0..9)
            .map(|i| center + IVec2::new(i % 3 - 1, i / 3 - 1))
            .flat_map(|at| h.generator().tree_roots(at).collect::<Vec<_>>())
            .filter(|(root, _)| *root != tree.root)
            .filter_map(|(root, _)| {
                let world = h.generator();
                world.tree_at(root, |column| Some(world.native(column)))
            })
            .flat_map(|other| other.cells)
            .filter(|(pos, _)| {
                (0..27).any(|i| {
                    let step = IVec3::new(i % 3, i / 3 % 3, i / 9) - 1;
                    own.contains(&BlockPos(pos.0 + step))
                })
            })
            .collect()
    }
}

/// The whole tree comes down across the border of its chunk, with neither the crowns that
/// run into it nor the logs that somebody has put beside it.
#[test]
fn an_axe_fells_nothing_but_the_tree() {
    let from = IVec2::new(-10, -10);
    let mut woods = Woods::enter("base:log-oak", from, |h, tree| {
        let columns: HashSet<_> =
            tree.cells.iter().map(|it| it.0.column()).collect();
        let others = Woods::neighbours(h, tree);
        let same = others.iter().filter(|it| it.1 == tree.leaves);
        columns.len() > 1 && same.count() > 10
    });
    let others = Woods::neighbours(&woods.h, &woods.tree);
    let beam = woods.beside();
    woods.h.put_up(beam, "base:log-oak");
    let logs = woods.logs();
    let root = woods.tree.root;
    let ticks = woods.strike(root, 400);
    assert_eq!(woods.standing(), []);
    for (pos, block) in others {
        assert_eq!(woods.h.block(pos), block, "{pos:?}");
    }
    assert_eq!(woods.h.block(beam), woods.h.id("base:log-oak"));
    // The announced time is the one that it takes.
    let seconds = (logs as f32 / 1.45).sqrt();
    let [time] = woods.h.received::<FellingTime>(0) else {
        panic!("one announcement");
    };
    assert_eq!(time.pos, root);
    assert!((time.seconds - seconds).abs() < 1e-3, "{time:?}");
    // The request itself travels for a tick.
    let expected = Harness::ticks(Duration::from_secs_f32(seconds));
    assert!((expected..=expected + 2).contains(&ticks), "{ticks}");
    // Every log wears the axe down once and drops, in a few piles.
    let axe = woods.h.player(0).inventory.hotbar[0].expect("the axe");
    assert_eq!(axe.durability.map(usize::from), Some(100 - logs));
    assert_eq!(woods.spilled("base:log-oak"), logs);
    assert!(woods.spilled("base:stick") > 0);
    assert!(woods.h.drops().len() <= 16, "{:?}", woods.h.spilled());
    let [fallen] = woods.h.received::<TreeFelled>(0) else {
        panic!("one tree");
    };
    assert_eq!(fallen.cells.len(), woods.tree.cells.len());
    // One message for each layer clears the tree, whatever its size.
    let batches = woods.h.received::<BlockBatch>(0);
    let cleared: usize = batches.iter().map(|it| it.changes.len()).sum();
    assert!(cleared >= woods.tree.cells.len(), "{cleared}");
    let single = woods.h.received::<BlockChanged>(0).len();
    assert!(single < 60, "{single}");
    assert_eq!(fallen.cells[0].0, root);
    // Everything falls out of the tree itself, from its top down to its foot.
    let cells: HashSet<_> = woods.tree.cells.iter().map(|it| it.0).collect();
    let places = woods.h.drops().iter().map(|it| BlockPos::from(it.pos));
    let heights: Vec<_> = places
        .inspect(|pos| assert!(cells.contains(pos), "{pos:?}"))
        .map(|pos| pos.0.y)
        .collect();
    let leaves = woods.tree.leaves;
    let wood = woods.tree.cells.iter().filter(|it| it.1 != leaves);
    let top = wood.map(|it| it.0.0.y).max().expect("a trunk");
    assert!(heights.contains(&root.0.y) && heights.contains(&top));
}

/// Hands, other tools, leaves and logs of a player go one by one, as they always have.
#[test]
fn everything_else_goes_block_by_block() {
    let mut woods = Woods::oak();
    let [root, above] =
        [0, 1].map(|y| BlockPos(woods.tree.root.0 + IVec3::Y * y));
    let all = woods.tree.cells.len();
    woods.h.player(0).inventory.hotbar[0] = None;
    assert!((60..=62).contains(&woods.strike(above, 80)));
    assert_eq!(woods.standing().len(), all - 1);
    woods.h.in_hand(0, "base:stone-pickaxe", 1);
    woods.strike(root, 80);
    assert_eq!(woods.standing().len(), all - 2);
    // The same kind of log does not make a beam a part of the tree.
    let beam = woods.beside();
    woods.h.put_up(beam, "base:log-oak");
    woods.h.in_hand(0, "base:stone-axe", 1);
    woods.strike(beam, 40);
    assert_eq!(woods.h.block(beam), BlockId::AIR);
    let leaves = woods.tree.leaves;
    let leaf = woods.tree.cells.iter().find(|it| it.1 == leaves);
    let leaf = leaf.expect("a leaf").0;
    let feet = leaf.0.as_dvec3() + DVec3::new(1.5, -1., 0.5);
    woods.h.move_player(feet);
    woods.strike(leaf, 40);
    assert_eq!(woods.standing().len(), all - 3);
    assert!(woods.h.received::<TreeFelled>(0).is_empty());
    assert!(woods.h.received::<FellingTime>(0).is_empty());
}

/// A gap in the trunk parts the tree, and only the side of the axe comes down.
#[test]
fn a_gap_parts_the_tree() {
    for upper in [false, true] {
        let mut woods = Woods::oak();
        let root = woods.tree.root.0;
        let gap = root.y + 2;
        for (pos, _) in woods.tree.cells.clone() {
            if pos.0.y == gap {
                woods.h.stamp(pos, BlockId::AIR);
            }
        }
        let logs = woods.tree.cells.iter().filter(|(pos, block)| {
            let side = if upper { pos.0.y > gap } else { pos.0.y < gap };
            side && *block != woods.tree.leaves
        });
        let logs = logs.count();
        let notch = if upper {
            let above = woods.tree.cells.iter().find(|it| it.0.0.y > gap);
            above.expect("the upper trunk").0
        } else {
            woods.tree.root
        };
        assert!(woods.strike(notch, 400) > 0);
        assert!(
            woods.standing().iter().all(|pos| {
                if upper { pos.0.y < gap } else { pos.0.y > gap }
            })
        );
        assert!(!woods.standing().is_empty());
        assert_eq!(woods.spilled("base:log-oak"), logs, "upper: {upper}");
        assert_eq!(woods.h.received::<TreeFelled>(0).len(), 1);
    }
}

/// Whoever closes the gap meanwhile only makes the axe work for the whole tree.
#[test]
fn a_closed_gap_takes_the_whole_time() {
    let mut woods = Woods::oak();
    let root = woods.tree.root;
    let gap = woods.tree.cells.clone().into_iter();
    let gap: Vec<_> = gap.filter(|it| it.0.0.y == root.0.y + 2).collect();
    for &(pos, _) in &gap {
        woods.h.stamp(pos, BlockId::AIR);
    }
    woods.h.send(0, MiningTarget::from(Some(root)));
    woods.h.pump(5);
    for &(pos, block) in &gap {
        woods.h.stamp(pos, block);
    }
    let whole = (woods.logs() as f32 / 1.45).sqrt();
    let ticks = Harness::ticks(Duration::from_secs_f32(whole));
    woods.h.pump(ticks - 8);
    // The cracks have to know as well.
    let times = woods.h.received::<FellingTime>(0);
    let last = times.last().expect("an announcement").seconds;
    assert!((last - whole).abs() < 1e-3, "{last}");
    assert_eq!(woods.standing().len(), woods.tree.cells.len());
    woods.h.pump(8);
    assert_eq!(woods.standing(), []);
}

/// An axe that is almost gone still brings the tree down, and breaks.
#[test]
fn the_last_uses_fell_a_tree() {
    let mut woods = Woods::oak();
    let mut axe = woods.h.stack("base:stone-axe", 1);
    axe.durability = Some(5);
    woods.h.player(0).inventory.hotbar[0] = Some(axe);
    let root = woods.tree.root;
    assert!(woods.strike(root, 400) > 0);
    assert_eq!(woods.standing(), []);
    assert_eq!(woods.h.player(0).inventory.held(Hotbar(0)), None);
    let replies = woods.h.received::<InventorySnapshot>(0);
    assert!(
        replies
            .iter()
            .any(|it| it.worn == Some(Wear::Broken(axe.item)))
    );
}

/// Creative players need no time, pay nothing and get nothing.
#[test]
fn creative_axes_fell_at_once() {
    let mut woods = Woods::oak();
    woods.h.player(0).mode = GameMode::Creative;
    let root = woods.tree.root;
    assert!((1..=2).contains(&woods.strike(root, 5)));
    assert_eq!(woods.standing(), []);
    assert!(woods.h.drops().is_empty());
    assert_eq!(woods.h.received::<TreeFelled>(0).len(), 1);
    assert!(woods.h.received::<FellingTime>(0).is_empty());
    let axe = woods.h.player(0).inventory.hotbar[0].expect("the axe");
    assert_eq!(axe.durability, Some(100));
}

/// Nobody can fell half a tree at the edge of the loaded world, whenever the rest leaves.
#[test]
fn a_tree_out_of_memory_stays() {
    for late in [false, true] {
        let from = IVec2::new(-10, -10);
        let mut woods = Woods::enter("base:log-oak", from, |_, tree| {
            let home = tree.root.column();
            tree.cells.iter().any(|it| it.0.column() != home)
        });
        let root = woods.tree.root;
        let cells = woods.tree.cells.iter();
        let far = cells.map(|it| it.0.chunk());
        let far = far.clone().find(|at| at.column() != root.column());
        let far = far.expect("a second column");
        let map = |woods: &mut Woods| {
            let world = woods.h.server.world_mut();
            world.remove_resource::<ChunkMap>().expect("the map")
        };
        woods.h.send(0, MiningTarget::from(Some(root)));
        if late {
            woods.h.pump(20);
        }
        let mut chunks = map(&mut woods);
        let layer = chunks.0.remove(&far).expect("resident layer");
        woods.h.server.insert_resource(chunks);
        woods.h.pump(300);
        let mut chunks = map(&mut woods);
        chunks.0.insert(far, layer);
        woods.h.server.insert_resource(chunks);
        assert_eq!(woods.standing().len(), woods.tree.cells.len());
        assert!(woods.h.drops().is_empty(), "late: {late}");
    }
}

/// Water closes over the stilts of a mangrove, and no hole stays in it.
#[test]
fn water_fills_the_place_of_a_mangrove() {
    let from = IVec2::new(0, 420);
    let mut woods = Woods::enter("base:log-mangrove", from, |_, tree| {
        // Some foot has to reach deeper than the trunk, below the level of the sea.
        let root = tree.root.0.y;
        root < SEA_LEVEL && tree.cells.iter().any(|it| it.0.0.y < root)
    });
    let root = woods.tree.root;
    assert!(woods.strike(root, 400) > 0);
    let mut flooded = 0;
    for &(pos, _) in &woods.tree.cells {
        let block = woods.h.block(pos);
        let wet = woods.h.content.blocks.is_fluid(block);
        assert_eq!(wet, pos.0.y < SEA_LEVEL, "{pos:?}");
        flooded += usize::from(wet);
    }
    assert!(flooded > 4, "{flooded}");
}

/// A nest falls with the leaf that holds it, and the bees know who did that. Snow goes with
/// the leaves that carry it.
#[test]
fn nests_and_snow_come_down_as_well() {
    let mut woods = Woods::oak();
    let leaves = woods.tree.leaves;
    let own = woods.tree.cells.clone();
    let mut under = own.iter().filter(|it| it.1 == leaves).filter_map(|it| {
        let below = BlockPos(it.0.0 - IVec3::Y);
        (woods.h.block(below) == BlockId::AIR).then_some(below)
    });
    let nest = under.next().expect("room below a leaf");
    drop(under);
    let over = own.iter().rev().map(|it| BlockPos(it.0.0 + IVec3::Y));
    let snow = over
        .clone()
        .find(|pos| woods.h.block(*pos) == BlockId::AIR)
        .expect("room above a leaf");
    woods.h.put_up(nest, "base:wild-beehive");
    woods.h.stamp(snow, woods.h.id("base:snow-layer-3"));
    let root = woods.tree.root;
    assert!(woods.strike(root, 400) > 0);
    assert_eq!(woods.h.block(nest), BlockId::AIR);
    assert_eq!(woods.h.block(snow), BlockId::AIR);
    assert!(woods.spilled("base:honeycomb") >= 2);
    assert_eq!(woods.h.hits(DamageCause::Bees), 1);
}

/// Measure the two ticks that carry the work, for the largest tree of the rain forest.
#[test]
#[ignore = "a measurement"]
fn time_a_giant() {
    let from = IVec2::new(1441, 18057).div_euclid(IVec2::splat(CHUNK_SIZE));
    let mut woods = Woods::enter("base:log-jungle", from, |_, tree| {
        tree.cells.len() > 1000
    });
    let time = |woods: &mut Woods| {
        let start = Instant::now();
        woods.h.server.update();
        start.elapsed()
    };
    let idle = (0..20).map(|_| time(&mut woods)).max();
    let root = woods.tree.root;
    woods.h.send(0, MiningTarget::from(Some(root)));
    for client in &mut woods.h.clients {
        client.update();
    }
    let begin = time(&mut woods);
    let mut most = begin;
    let mut ticks = 0;
    while woods.h.block(root) != BlockId::AIR {
        most = time(&mut woods);
        ticks += 1;
    }
    println!(
        "{} cells, {} logs: idle at most {idle:?}, begin {begin:?}, fall {most:?} after {ticks} ticks, then {:?}",
        woods.tree.cells.len(),
        woods.logs(),
        time(&mut woods),
    );
}
