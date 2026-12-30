//! Tell which cells of the finished world one tree holds against its neighbours.
use std::{collections::HashMap, sync::Arc};

use glam::{IVec2, IVec3, Vec3Swizzles};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, BlockPos, ColumnPos, WORLD_HEIGHT};

use crate::{
    Generator, Native,
    area::IRect,
    trees::{TreeGround, TreeRoot},
};

/// One tree with everything that the world had of it when it was new.
#[derive(Clone, Debug, PartialEq)]
pub struct GrownTree {
    /// The lowest log.
    pub root: BlockPos,
    /// Everything of another kind is wood.
    pub leaves: BlockId,
    /// Sorted from the ground upwards. Whatever hangs from the leaves is not included.
    pub cells: Vec<(BlockPos, BlockId)>,
}

impl Generator {
    /// Recognize the logs and branches of trees, so that nothing else costs a lookup.
    pub fn is_wood(&self, block: BlockId) -> bool {
        let species = &self.rules().trees.species;
        species
            .iter()
            .any(|tree| [tree.log, tree.branch].contains(&block))
    }

    /// Find the tree that has grown in a cell, if there ever was one.
    ///
    /// Neither edits nor seasons count, so callers compare the cells with the live world. They
    /// also hand over what they know of each column. Where they know nothing, the tree keeps all
    /// of its cells, and nobody else grows there.
    pub fn tree_at(
        &self,
        pos: BlockPos,
        natives: impl Fn(ColumnPos) -> Option<Arc<Native>>,
    ) -> Option<GrownTree> {
        if !pos.in_world() || !self.rules().border.contains_block(pos) {
            return None;
        }
        // Another tree can hold a cell of this one, so first find out whose cell this is.
        let place = pos.0.xz();
        let mut line = Claims::new(
            self,
            &natives,
            IRect {
                min: place,
                max: place,
            },
        );
        let roots = line.settle();
        let root = *roots.get(line.owner(pos.0)?)?;
        let tree = self.tree(&root);
        let places = || tree.blocks.iter().map(|(p, _)| p.xz());
        let mut whole = Claims::new(
            self,
            &natives,
            IRect {
                min: places().fold(place, IVec2::min),
                max: places().fold(place, IVec2::max),
            },
        );
        let roots = whole.settle();
        let own = roots.iter().position(|it| it.pos == root.pos)?;
        Some(GrownTree {
            root: BlockPos(root.pos),
            leaves: self.species(&root).leaves,
            cells: whole.cells(own),
        })
    }
}

/// Repeat how the trees share the cells of an area, without the blocks of the ground.
#[derive(TypedBuilder)]
struct Claims<'a> {
    world: &'a Generator,
    area: IRect,
    size: IVec2,
    blocks: Vec<BlockId>,
    /// The number of the tree in the order in which they grow, counted from one.
    owners: Vec<u16>,
    /// The tree that grows just now.
    #[builder(default)]
    current: u16,
    /// What is known of the columns of the area.
    natives: HashMap<ColumnPos, Arc<Native>>,
}

impl<'a> Claims<'a> {
    /// Start with an area of the full height of the world, in which nothing grows yet.
    fn new(
        world: &'a Generator,
        natives: impl Fn(ColumnPos) -> Option<Arc<Native>>,
        area: IRect,
    ) -> Self {
        let size = area.max - area.min + 1;
        let volume =
            (size.element_product() * WORLD_HEIGHT).cast_unsigned() as usize;
        Self::builder()
            .world(world)
            .area(area)
            .size(size)
            .blocks(vec![BlockId::AIR; volume])
            .owners(vec![0; volume])
            .natives(
                area.columns()
                    .filter_map(|column| Some((column, natives(column)?)))
                    .collect(),
            )
            .build()
    }

    /// Let all trees around grow in their order, and return them.
    fn settle(&mut self) -> Vec<TreeRoot> {
        let world = self.world;
        let natives = self.natives.values();
        let all = natives.flat_map(|native| native.roots.iter().copied());
        let mut roots = world.reaching(self.area, all);
        // Trees at a seam are known on both sides of it.
        roots.dedup_by_key(|root| root.pos);
        for (owner, root) in (1..).zip(&roots) {
            self.current = owner;
            let tree = world.tree(root);
            world.species(root).settle(world.rules(), root, &tree, self);
        }
        roots
    }

    /// Find the place in the order of growth of the tree that holds a cell.
    fn owner(&self, p: IVec3) -> Option<usize> {
        let owner = *self.owners.get(self.index(p)?)?;
        usize::from(owner).checked_sub(1)
    }

    /// List what one tree holds, from the ground upwards.
    fn cells(&self, own: usize) -> Vec<(BlockPos, BlockId)> {
        let [width, depth] = self.size.to_array();
        let owned = self.owners.iter().zip(&self.blocks).enumerate();
        owned
            .filter(|(_, (owner, _))| usize::from(**owner) == own + 1)
            .map(|(index, (_, &id))| {
                let index = index as i32;
                let (row, x) = (index / width, index % width);
                let local = IVec3::new(x, row / depth, row % depth);
                let corner = self.area.min.extend(0).xzy();
                (BlockPos(corner + local), id)
            })
            .collect()
    }
}

impl TreeGround for Claims<'_> {
    /// Locate a cell in the area.
    fn index(&self, p: IVec3) -> Option<usize> {
        let local = p.xz() - self.area.min;
        let inside = local.cmpge(IVec2::ZERO).all()
            && local.cmplt(self.size).all()
            && BlockPos(p).in_world()
            && self.world.rules().border.contains_block(BlockPos(p));
        inside.then(|| {
            ((p.y * self.size.y + local.y) * self.size.x + local.x)
                .cast_unsigned() as usize
        })
    }

    /// Read what stands in a cell so far. Rock stands for any kind of ground.
    fn block(&mut self, p: IVec3, index: usize) -> BlockId {
        let block = self.blocks.get(index).copied().unwrap_or(BlockId::AIR);
        if block != BlockId::AIR {
            return block;
        }
        let pos = BlockPos(p);
        let native = self.natives.get(&pos.column());
        native.map_or(BlockId::AIR, |it| it.ground(self.world, pos))
    }

    /// Remember the tree along with its block.
    fn put(&mut self, index: usize, id: BlockId) {
        *self.blocks.get_mut(index).expect("claimed cell") = id;
        *self.owners.get_mut(index).expect("claimed cell") = self.current;
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, time::Instant};

    use voxelith_core::{
        CHUNK_SIZE, COLUMN_CELLS, ChunkCells, LocalIndex, SEA_LEVEL,
    };

    use super::*;
    use crate::{
        column::{ColumnTerrain, Surface},
        tests::{Bundled, Grove},
    };

    /// The finished blocks around a place, column by column.
    struct Land<'a> {
        world: &'a Generator,
        columns: HashMap<ColumnPos, Vec<ChunkCells>>,
        natives: RefCell<HashMap<ColumnPos, Arc<Native>>>,
    }

    impl<'a> Land<'a> {
        /// Generate columns only once somebody looks at them.
        fn new(world: &'a Generator) -> Self {
            Self {
                world,
                columns: HashMap::new(),
                natives: RefCell::default(),
            }
        }

        /// Find the tree of a cell while all columns around are in use.
        fn tree_at(&self, pos: BlockPos) -> Option<GrownTree> {
            self.world.tree_at(pos, |column| {
                let mut natives = self.natives.borrow_mut();
                let native = natives.entry(column);
                let native =
                    native.or_insert_with(|| self.world.native(column));
                Some(Arc::clone(native))
            })
        }

        /// Read a block of the new world.
        fn block(&mut self, pos: BlockPos) -> BlockId {
            let column = pos.column();
            let layers = self.columns.entry(column).or_insert_with(|| {
                self.world.generate_column(column).into_iter().collect()
            });
            layers[pos.chunk().0.y.cast_unsigned() as usize].get(pos.local())
        }

        /// Check from both sides that the trees rooted in a column share out all of their
        /// blocks, and count the cells that they lose to others.
        fn check(&mut self, column: ColumnPos) -> usize {
            let trees = &self.world.rules().trees;
            let mut lost = 0;
            for root in &self.world.terrain(column).roots {
                let grown = self.world.tree(root);
                let whole = self.tree_at(BlockPos(root.pos));
                // Any stride that shares no factor with the rows meets all parts of a tree.
                for &(p, id) in grown.blocks.iter().step_by(13) {
                    let pos = BlockPos(p);
                    if !self.world.rules().border.contains_block(pos) {
                        continue;
                    }
                    let live = self.block(pos);
                    let owner = self.tree_at(pos);
                    let is_tree = trees.species.iter().any(|it| {
                        [it.log, it.branch, it.leaves].contains(&live)
                    });
                    let Some(owner) = owner else {
                        assert!(!is_tree, "nobody owns {live:?} at {p}");
                        continue;
                    };
                    assert!(owner.cells.contains(&(pos, live)), "{p}");
                    if owner.root.0 == root.pos {
                        assert_eq!(live, id, "{p}");
                        assert_eq!(Some(&owner), whole.as_ref(), "{p}");
                    } else {
                        lost += 1;
                    }
                }
                for &(pos, id) in whole.iter().flat_map(|tree| &tree.cells) {
                    assert_eq!(self.block(pos), id, "{pos:?}");
                }
            }
            lost
        }
    }

    /// Where crowns of one kind run into each other, only the world knows whose leaf is whose.
    #[test]
    fn crowded_trees_share_every_cell() {
        let mut grove = Grove::load();
        grove.pack.config.trees.spacing = 5;
        for tree in &mut grove.pack.config.trees.species {
            // Short trees cross as much as tall ones, and there are fewer cells to check.
            tree.growth.height = tree.growth.height.min((6, 7));
        }
        let world = grove.world(3);
        let mut land = Land::new(&world);
        assert!(land.check(ColumnPos(IVec2::NEG_ONE)) > 20);
    }

    /// Hills, cliffs and ponds clip trees, which the lookup has to know.
    #[test]
    fn trees_match_real_ground() {
        let pack = Bundled::load();
        let mut lost = 0;
        for seed in 1..=3 {
            let world = pack.world(seed);
            let spawn = world.spawn_point().floor().as_ivec3();
            let center = BlockPos(spawn).column();
            let mut land = Land::new(&world);
            for step in 0..4 {
                let away = IVec2::new(step % 2, step / 2) * 20 - 10;
                lost += land.check(center + away);
            }
        }
        assert!(lost > 0);
    }

    impl Bundled {
        /// Preload four columns of shallow sea over an uneven bed, right up to the walls, in
        /// which only mangroves grow.
        fn swamp(mut self, spacing: i32) -> Generator {
            let log = self.id("log-mangrove");
            let trees = &mut self.config.trees;
            trees.species.retain(|tree| tree.log == log);
            trees.spacing = spacing;
            let world = Generator::new(1, CHUNK_SIZE - 1, self.config);
            for column in [
                ColumnPos(IVec2::ZERO),
                ColumnPos(IVec2::NEG_X),
                ColumnPos(IVec2::NEG_Y),
                ColumnPos(IVec2::NEG_ONE),
            ] {
                world.reliefs.get_or_build(column, || {
                    let bed = |index| {
                        let (x, _, z) = LocalIndex::from_column(index, 0).xyz();
                        let deep = (x / 2 + z / 2) % 2 == 0;
                        Surface::builder()
                            .y(SEA_LEVEL - if deep { 6 } else { 2 })
                            .temperature(20.)
                            .rainfall(0.5)
                            .forest(1.)
                            .seaside(true)
                            .build()
                    };
                    let surfaces = (0..COLUMN_CELLS).map(bed).collect();
                    ColumnTerrain::new(surfaces, Vec::new())
                });
            }
            world
        }
    }

    /// Whoever strikes a tree finds the same one as long as the columns with its cells are in
    /// use, however few there are and whatever the generator has forgotten meanwhile.
    #[test]
    fn columns_in_use_are_enough_to_find_a_tree() {
        let pack = Bundled::load();
        let world = pack.world(1);
        let center = BlockPos(world.spawn_point().floor().as_ivec3()).column();
        let land = Land::new(&world);
        // Nobody has ever asked this one for any land, and so it could only generate it.
        let idle = pack.world(1);
        let mut across = 0;
        for (root, _) in (0..36)
            .map(|i| center + IVec2::new(i % 6, i / 6) * 3)
            .flat_map(|column| world.tree_roots(column))
        {
            let whole = land.tree_at(root).expect("a tree");
            let own: HashMap<_, _> = whole
                .cells
                .iter()
                .map(|(pos, _)| (pos.column(), world.native(pos.column())))
                .collect();
            across += u32::from(own.len() > 1);
            let known = |column: ColumnPos| own.get(&column).map(Arc::clone);
            assert_eq!(idle.tree_at(root, known), Some(whole), "{root:?}");
            // Without any column nobody knows the tree.
            assert_eq!(idle.tree_at(root, |_| None), None);
            for &column in own.keys() {
                assert!(idle.reliefs.ready(column).is_none(), "{column}");
            }
        }
        assert!(across > 5, "{across}");
    }

    /// The feet of mangroves reach down to a bed that lies deeper than their trunk.
    #[test]
    fn stilts_own_their_feet() {
        let spacing = Bundled::load().config.trees.spacing;
        let world = Bundled::load().swamp(spacing);
        let mut land = Land::new(&world);
        let mut feet = 0;
        for (root, _) in world.tree_roots(ColumnPos::default()) {
            let tree = land.tree_at(root).expect("a mangrove");
            let deep = tree.cells.iter().filter(|it| it.0.0.y < root.0.y);
            feet += deep.count();
        }
        assert!(feet > 10, "{feet}");
        land.check(ColumnPos::default());
    }

    /// Crowded mangroves share out every cell of the land alike, whether their feet and
    /// crowns cross into another column, run into each other or end at a wall.
    #[test]
    fn mangroves_agree_across_columns_and_walls() {
        let world = Bundled::load().swamp(6);
        let border = world.rules().border;
        let mut land = Land::new(&world);
        let (mut lost, mut sunk, mut cut) = (0, 0, 0);
        for column in [
            ColumnPos(IVec2::ZERO),
            ColumnPos(IVec2::NEG_X),
            ColumnPos(IVec2::NEG_Y),
            ColumnPos(IVec2::NEG_ONE),
        ] {
            lost += land.check(column);
            for (root, _) in world.tree_roots(column) {
                let tree = land.tree_at(root).expect("a mangrove");
                let abroad = |p: &BlockPos| p.column() != column;
                let feet = tree.cells.iter().filter(|(p, id)| {
                    *id != tree.leaves && p.0.y < root.0.y && abroad(p)
                });
                sunk += feet.count();
                let edge = tree.cells.iter().any(|(p, _)| {
                    !border.contains_block(BlockPos(p.0 + IVec3::X))
                });
                cut += u32::from(edge);
            }
        }
        // All three really occur here.
        assert!(lost > 50 && sunk > 5 && cut > 2, "{lost}, {sunk}, {cut}");
    }

    /// Measure the lookup where the trees are largest, with and without the caches.
    #[test]
    #[ignore = "a measurement"]
    fn time_giants() {
        let pack = Bundled::load();
        let world = pack.world(1);
        let jungle = pack.id("log-jungle");
        let land = Land::new(&world);
        let mut giants: Vec<_> = (0..12_000)
            .map(|i| ColumnPos::new(i % 12 * 9, i / 12 * 3 - 1500))
            .flat_map(|column| world.tree_roots(column).collect::<Vec<_>>())
            .filter(|(_, log)| *log == jungle)
            .take(1500)
            .filter_map(|(pos, _)| {
                let tree = land.tree_at(pos)?;
                Some((tree.cells.len(), pos))
            })
            .collect();
        giants.sort_unstable_by_key(|(cells, _)| std::cmp::Reverse(*cells));
        for &(cells, pos) in giants.iter().take(5) {
            let cold = pack.world(1);
            let cold = Land::new(&cold);
            let [first, second] = [0, 1].map(|_| {
                let start = Instant::now();
                cold.tree_at(pos).expect("a giant");
                start.elapsed()
            });
            let tree = land.tree_at(pos).expect("a giant");
            let wood = tree.cells.iter().filter(|it| it.1 != tree.leaves);
            println!(
                "{pos:?} in {}: {cells} cells, {} wood, cold {first:?}, warm {second:?}",
                pos.0 / CHUNK_SIZE,
                wood.count()
            );
        }
    }
}
