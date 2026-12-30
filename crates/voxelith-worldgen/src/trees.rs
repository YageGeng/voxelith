//! Place every tree in world space before clipping it to the receiving column.
use glam::{IVec2, IVec3, Vec3Swizzles};
use voxelith_core::{BlockId, BlockPos, CHUNK_SIZE, COLUMN_CELLS, SEA_LEVEL};

use crate::{
    ColumnRules, Generator, TreeSpecies, Trees, WorldSeed,
    column::{ColumnCells, ColumnPass, ColumnSites, Surface, SurfaceSite},
    growth::Tree,
};

/// Inclusive horizontal bounds in world blocks, independent of Bevy.
#[derive(Debug, Clone, Copy)]
pub(crate) struct IRect {
    pub min: IVec2,
    pub max: IVec2,
}

impl IRect {
    /// Tell whether a place lies inside or on the edge.
    pub(crate) fn contains(self, p: IVec2) -> bool {
        p.clamp(self.min, self.max) == p
    }

    /// Tell whether both have a cell in common.
    pub(crate) fn touches(self, other: Self) -> bool {
        self.min.cmple(other.max).all() && other.min.cmple(self.max).all()
    }

    /// List all places, across any number of columns.
    pub(crate) fn cells(self) -> impl Iterator<Item = IVec2> {
        (self.min.y..=self.max.y).flat_map(move |z| {
            (self.min.x..=self.max.x).map(move |x| IVec2::new(x, z))
        })
    }

    /// List the columns with a share of the area.
    pub(crate) fn columns(self) -> impl Iterator<Item = IVec2> {
        let size = IVec2::splat(CHUNK_SIZE);
        Self {
            min: self.min.div_euclid(size),
            max: self.max.div_euclid(size),
        }
        .cells()
    }

    /// List the places in the column that begins here, with their vertical lines.
    pub(crate) fn cells_in(
        self,
        origin: IVec2,
    ) -> impl Iterator<Item = (IVec2, usize)> {
        let min = self.min.max(origin);
        let max = self.max.min(origin + CHUNK_SIZE - 1);
        (min.y..=max.y).flat_map(move |z| {
            (min.x..=max.x).map(move |x| {
                let pos = BlockPos(IVec3::new(x, 0, z));
                (IVec2::new(x, z), pos.local().column())
            })
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TreeRoot {
    /// The lowest log, one cell above the dry ground or submerged bed.
    pub pos: IVec3,
    pub species: usize,
    pub seed: u64,
}

impl Generator {
    /// Visit each contributing terrain once (3×3 for the bundled crowns).
    /// Wider packs use the same calculation without a hard radius limit.
    pub(crate) fn roots_near(&self, area: IRect) -> Vec<TreeRoot> {
        let rules = self.rules();
        let Some(radius) =
            rules.trees.species.iter().map(|s| s.growth.reach()).max()
        else {
            return Vec::new();
        };
        let size = IVec2::splat(CHUNK_SIZE);
        let reach = IVec2::splat(radius);
        let bounds = rules.border.cells();
        let min = (area.min - reach).max(IVec2::splat(bounds.start));
        let max = (area.max + reach).min(IVec2::splat(bounds.end - 1));
        let start = min.div_euclid(size);
        let end = max.div_euclid(size);
        let mut roots = Vec::new();
        for z in start.y..=end.y {
            for x in start.x..=end.x {
                let terrain = self.terrain(IVec2::new(x, z));
                roots.extend(terrain.roots.iter().copied().filter(|root| {
                    // The global radius selects columns. Cull narrow trees before
                    // growing their trunks, leaves and strands into individual cells.
                    let p = root.pos.xz();
                    (p - p.clamp(area.min, area.max)).abs().max_element()
                        <= self.species(root).growth.reach()
                }));
            }
        }
        // Grid traversal does not order jittered positions; earlier leaves win ties.
        roots.sort_unstable_by_key(|root| root.pos.to_array());
        roots
    }
}

impl ColumnPass<'_> {
    /// Resolve each jittered site once in the chunk that owns its root.
    pub(crate) fn roots_in(&self, surfaces: &[Surface]) -> Vec<TreeRoot> {
        let trees = &self.world.rules().trees;
        if trees.species.is_empty() {
            return Vec::new();
        }
        let cave = self.world.opening(self.origin / CHUNK_SIZE);
        // Preserve tree channels and traversal order while sharing grid clipping.
        self.jittered_sites(trees.spacing, WorldSeed::TREE_JITTER)
            .filter(|&(p, _)| {
                !cave.as_ref().is_some_and(|cave| cave.needs_light(p))
            })
            .filter_map(|(p, index)| {
                self.root_at(
                    p,
                    surfaces.get(index).expect("local tree candidate"),
                )
            })
            .collect()
    }

    /// Sample the bed material and select an eligible species before its density roll.
    fn root_at(&self, p: IVec2, surface: &Surface) -> Option<TreeRoot> {
        let rules = self.world.rules();
        if surface.y < 0 || surface.sunk > 0 {
            return None;
        }
        let draw = rules.seed.at(p, surface.y);
        let species = rules.trees.choose(
            surface,
            rules.ground(surface, p),
            draw.unit(WorldSeed::SPECIES),
        )?;
        let tree = rules.trees.species.get(species).expect("selected species");
        let chance = (f64::from(tree.base_chance)
            + f64::from(surface.forest).powi(2))
        .min(1.);
        if draw.unit(WorldSeed::TREE_DENSITY) >= chance {
            return None;
        }
        Some(TreeRoot {
            pos: IVec3::new(p.x, surface.y + 1, p.y),
            species,
            seed: draw.hash(WorldSeed::TREE_SEED),
        })
    }

    /// Clip each world-space tree against the same receiving area used for root discovery.
    pub(super) fn plant(&self, cells: &mut ColumnCells) {
        let rules = self.world.rules();
        let border = rules.border.cells();
        let area = IRect {
            min: self.origin.max(IVec2::splat(border.start)),
            max: (self.origin + IVec2::splat(CHUNK_SIZE - 1))
                .min(IVec2::splat(border.end - 1)),
        };
        let world = self.world;
        TreeColumn { world, area, cells }.draw(world.roots_near(area));
    }
}

impl ColumnPass<'_> {
    /// How far from its trunk a nest hangs at most, and how high above the ground: nobody
    /// hits the head there, and everybody can still reach it.
    const NEST_SPREAD: i32 = 5;
    const NEST_HEIGHT: std::ops::RangeInclusive<i32> = 3..=7;

    /// Hang a nest of wild bees below the lowest leaves of some trees of this column.
    pub(super) fn settle_bees(
        &self,
        sites: &ColumnSites,
        cells: &mut ColumnCells,
    ) {
        let rules = self.world.rules();
        let Some(rule) = &rules.trees.nests else {
            return;
        };
        let surfaces = sites.surfaces();
        for root in &sites.roots {
            let draw = rules.seed.at(root.pos.xz(), root.pos.y);
            if draw.unit(WorldSeed::NEST) >= f64::from(rule.chance) {
                continue;
            }
            let spread = -Self::NEST_SPREAD..=Self::NEST_SPREAD;
            let around = spread.clone().flat_map(|z| {
                spread
                    .clone()
                    .map(move |x| root.pos.xz() + IVec2::new(x, z))
            });
            let places = around.filter_map(|p| {
                // Neighbouring columns never have to know about it.
                let own = p.div_euclid(IVec2::splat(CHUNK_SIZE))
                    == self.origin / CHUNK_SIZE;
                let pos = BlockPos(p.extend(0).xzy());
                let index = own.then(|| pos.local().column())?;
                let surface = surfaces.get(index)?;
                let mild = surface.temperature >= rule.min_temp
                    && surface.rainfall >= rule.min_rain
                    && surface.water_depth() <= 0;
                let site = SurfaceSite::new(surface, index).filter(|_| mild)?;
                let leaves = rules.trees.species.get(root.species)?.leaves;
                let height = Self::NEST_HEIGHT.into_iter().find(|&height| {
                    let at = site.above(height.cast_unsigned() as usize);
                    cells.at(at) == BlockId::AIR
                        && cells.at(at + COLUMN_CELLS) == leaves
                })?;
                Some((height, site.above(height.cast_unsigned() as usize)))
            });
            if let Some((_, cell)) = places.min() {
                cells.put(cell, rule.block);
            }
        }
    }
}

/// The cells that a tree grows into, whoever keeps them.
pub(crate) trait TreeGround {
    /// Locate a cell, clipping everything outside of the area, of the walls and of the world.
    fn index(&self, p: IVec3) -> Option<usize>;

    /// Read what stands in a located cell so far.
    fn block(&mut self, p: IVec3, index: usize) -> BlockId;

    /// Hand a located cell over to the tree.
    fn put(&mut self, index: usize, id: BlockId);
}

/// A column owns all vertical conflicts for its cells, even for roots outside it.
struct TreeColumn<'a> {
    world: &'a Generator,
    area: IRect,
    cells: &'a mut ColumnCells,
}

impl TreeColumn<'_> {
    /// Resolve the solid pass first so later logs cannot sever an existing strand.
    fn draw(&mut self, roots: impl IntoIterator<Item = TreeRoot>) {
        let mut chains = Vec::new();
        for root in roots {
            let species = self.world.species(&root);
            let tree = self.world.tree(&root);
            species.settle(self.world.rules(), &root, &tree, self);
            let Some(strands) = &species.strands else {
                continue;
            };
            chains.extend(tree.strands.iter().filter_map(|strand| {
                let index = self.index(strand.top)?;
                Some((index, species.leaves, strands.block, strand.length))
            }));
        }
        for (index, leaf, plant, length) in chains {
            if self.cells.at(index + COLUMN_CELLS) != leaf {
                continue;
            }
            // Stop at the first obstruction, even if the rest of the column is air.
            for cell in ColumnCells::down(index).take(length) {
                if self.cells.at(cell) != BlockId::AIR {
                    break;
                }
                self.cells.put(cell, plant);
            }
        }
    }
}

impl TreeGround for TreeColumn<'_> {
    /// Locate a world position in this column's storage.
    fn index(&self, p: IVec3) -> Option<usize> {
        let inside = p.xz().cmpge(self.area.min).all()
            && p.xz().cmple(self.area.max).all()
            && BlockPos(p).in_world();
        inside.then(|| {
            p.y.cast_unsigned() as usize * COLUMN_CELLS
                + BlockPos(p).local().column()
        })
    }

    /// Read the finished land with all trees before this one.
    fn block(&mut self, _p: IVec3, index: usize) -> BlockId {
        self.cells.at(index)
    }

    /// Replace the block of the column.
    fn put(&mut self, index: usize, id: BlockId) {
        self.cells.put(index, id);
    }
}

impl TreeSpecies {
    /// Let one tree of this species take its cells.
    ///
    /// The first canopy keeps its cells, while wood has priority over leaves and over water
    /// that the species stands in. Generation and the search for the owner of a cell both
    /// go through here, so they cannot disagree about any of that.
    pub(crate) fn settle(
        &self,
        rules: &ColumnRules,
        root: &TreeRoot,
        tree: &Tree,
        ground: &mut impl TreeGround,
    ) {
        for &(p, id) in &tree.blocks {
            let Some(index) = ground.index(p) else {
                continue;
            };
            let wood = id != self.leaves;
            let old = ground.block(p, index);
            let free = old == BlockId::AIR
                || wood
                    && (self.water_depth > 0 && rules.layers.is_water(old)
                        || rules.trees.is_leaf(old));
            if !free {
                continue;
            }
            ground.put(index, id);
            if !wood || p.y != root.pos.y || self.growth.stilts.is_none() {
                continue;
            }
            // A neighbouring foot can cross a step down in the bed. Follow water
            // to the first solid, without tunnelling through that solid into a cave.
            let mut below = p - IVec3::Y;
            while let Some(index) = ground.index(below)
                && rules.layers.is_water(ground.block(below, index))
            {
                ground.put(index, id);
                below.y -= 1;
            }
        }
    }
}

impl Trees {
    /// Recognize the leaves of any species.
    pub(crate) fn is_leaf(&self, id: BlockId) -> bool {
        self.species.iter().any(|tree| tree.leaves == id)
    }

    /// Tell whether any species has ground to stand on, its own or that of the pack.
    pub(crate) fn may_grow(&self) -> bool {
        self.species
            .iter()
            .any(|tree| !(tree.ground.is_empty() && self.ground.is_empty()))
    }

    /// Filter before weighting so incompatible species never absorb a valid site's draw.
    fn choose(
        &self,
        surface: &Surface,
        bed: BlockId,
        unit: f64,
    ) -> Option<usize> {
        let depth = surface.water_depth();
        let eligible = self
            .species
            .iter()
            .enumerate()
            .filter(|(_, tree)| {
                // Keep the original elevation limit for dry upland trees. A
                // species with explicit substrates can grow on a low wetland rim.
                let ground = if tree.ground.is_empty() {
                    (surface.y > SEA_LEVEL || depth > 0)
                        && self.ground.contains(&bed)
                } else {
                    tree.ground.contains(&bed)
                };
                ground
                    && depth <= i32::from(tree.water_depth)
                    && (depth > 0 || tree.growth.stilts.is_none())
                    && surface.forest >= tree.min_forest
                    // Both rainfall bounds belong to the shared climate range.
                    && tree
                        .climate
                        .contains(surface.temperature, surface.rainfall)
            })
            .map(|(i, tree)| (i, tree.weight));
        WorldSeed::weighted_pick(unit, eligible)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::*;
    use crate::{
        LayerBlock,
        tests::{Bundled, Grove},
    };
    use voxelith_core::{CELL_COUNT, LocalIndex, SEA_LEVEL, WorldBorder};

    impl Bundled {
        // Keep an entire test tree inside one chunk, including the bed.
        const ROOT: TreeRoot = TreeRoot {
            pos: IVec3::new(16, 4, 16),
            species: 0,
            seed: 7,
        };

        /// Apply the real overlap policy to a known tree and an obstructed column.
        fn paint(mut self, tree: TreeSpecies, cells: &mut ColumnCells) {
            self.config.trees.species = vec![tree];
            let world = self.world(1);
            let area = IRect {
                min: IVec2::ZERO,
                max: IVec2::splat(CHUNK_SIZE - 1),
            };
            TreeColumn {
                world: &world,
                area,
                cells,
            }
            .draw([Self::ROOT]);
        }

        /// Return the first species of a wood, which is the taller one of two.
        fn specimen(&self, wood: &str) -> TreeSpecies {
            let log = self.id(&format!("log-{wood}"));
            let species = &self.config.trees.species;
            species.iter().find(|tree| tree.log == log).unwrap().clone()
        }
    }

    impl Grove {
        /// Paint trees of the only species in root order, without column borders.
        fn painting(&self, roots: &[TreeRoot]) -> HashMap<IVec3, BlockId> {
            let mut cells = HashMap::new();
            let species = &self.pack.config.trees.species[0];
            let mut strands = Vec::new();
            for root in roots {
                let tree = Tree::new(species, root);
                for (p, id) in tree.blocks {
                    // Wood replaces leaves, otherwise the first tree owns the cell.
                    let cell = cells.entry(p).or_insert(id);
                    if *cell == species.leaves {
                        *cell = id;
                    }
                }
                strands.extend(tree.strands);
            }
            for strand in strands {
                if cells.get(&(strand.top + IVec3::Y)) != Some(&species.leaves)
                {
                    continue;
                }
                for i in 0..strand.length as i32 {
                    let p = strand.top - IVec3::Y * i;
                    if cells.contains_key(&p) {
                        break;
                    }
                    cells.insert(p, species.strands.as_ref().unwrap().block);
                }
            }
            cells
        }
    }

    /// A grass-only whitelist used to erase every root when podzol replaced grass.
    #[test]
    fn podzol_restores_cold_forest_roots() {
        let mut pack = Bundled::load();
        // Keep the original seven landforms so adding wetlands cannot shift
        // the control heights, forest values or coordinate hashes.
        pack.config.landforms.retain(|form| form.code != "wetland");
        let podzol = pack.registry.id("base:podzol").unwrap();
        let spruce = pack.registry.id("base:log-spruce").unwrap();
        let mut old = pack.config.clone();
        // In this temperature band the pre-biome pack used grass over fertile soil
        // and only the original oak, birch and pine took part in the draw. Clay, where
        // nothing grows, would replace some of that grass but never podzol.
        old.deposits.clear();
        old.layers
            .layers
            .retain(|l| matches!(l.block, LayerBlock::ByFertility(_)));
        old.trees.species.truncate(3);
        let before = Generator::new(1, WorldBorder::DEFAULT_RADIUS, old);
        let after = Generator::new(1, WorldBorder::DEFAULT_RADIUS, pack.config);
        let mut positions = [Vec::new(), Vec::new()];
        let mut spruces = 0;
        for (xs, zs) in [(16..20, -304..-302), (24..26, -304..-300)] {
            for z in zs {
                for x in xs.clone() {
                    let column = IVec2::new(x, z);
                    let origin = column * CHUNK_SIZE;
                    let region = after.region((origin.x, origin.y).into());
                    let chunks = after.generate_column(column);
                    for dz in 0..CHUNK_SIZE {
                        for dx in 0..CHUNK_SIZE {
                            let p = origin + IVec2::new(dx, dz);
                            let y = after.surface_height(p.x, p.y);
                            let c = region.climate(p.x, p.y);
                            assert!(
                                c.temperature_at(y) <= 4.0
                                    && c.forest_at(y) >= 0.5
                            );
                            let ground = BlockPos(IVec3::new(p.x, y, p.y));
                            assert_eq!(
                                chunks[ground.chunk().0.y.cast_unsigned()
                                    as usize]
                                    .get(ground.local()),
                                podzol,
                                "{p}"
                            );
                        }
                    }
                    let original = before.terrain(column);
                    let current = after.terrain(column);
                    positions[0].extend(original.roots.iter().map(|r| r.pos));
                    positions[1].extend(current.roots.iter().map(|r| r.pos));
                    spruces += current
                        .roots
                        .iter()
                        .filter(|r| {
                            after.rules().trees.species[r.species].log == spruce
                        })
                        .count();
                }
            }
        }
        let counts = positions.each_ref().map(Vec::len);
        eprintln!(
            "16 cold forest columns, grass vs podzol roots: {counts:?}, spruce: {spruces}"
        );
        assert!(spruces > 0);
        assert_eq!(positions[1], positions[0]);
    }

    /// A solid ceiling cannot replace a leaf anchor, and a gap below a rock stays empty.
    #[test]
    fn strands_stop_at_the_first_obstruction() {
        let pack = Bundled::load();
        let vine = pack.registry.id("base:vine").unwrap();
        let rock = pack.config.strata.base_rock;
        let mut tree = pack.specimen("jungle");
        let rule = tree.strands.as_mut().unwrap();
        rule.chance = 1.;
        rule.length = (4, 4);
        let grown = Tree::new(&tree, &Bundled::ROOT);
        let index = |p: IVec3| {
            p.y.cast_unsigned() as usize * COLUMN_CELLS
                + BlockPos(p).local().column()
        };
        let [open, blocked, bare, ..] = &grown.strands[..] else {
            panic!("a giant carries many vines");
        };
        // One rock fills the second cell of a chain, another one the place of a leaf.
        let mut cells = ColumnCells::from(Vec::new());
        cells.put(index(blocked.top - IVec3::Y), rock);
        cells.put(index(bare.top + IVec3::Y), rock);
        pack.paint(tree, &mut cells);
        let chain = |strand: &crate::growth::Strand| {
            [0, 1, 2, 3].map(|i| cells.at(index(strand.top - IVec3::Y * i)))
        };
        assert_eq!(chain(open), [vine; 4]);
        assert_eq!(chain(blocked), [vine, rock, BlockId::AIR, BlockId::AIR]);
        assert_eq!(chain(bare), [BlockId::AIR; 4]);
    }

    /// Feet must reach the local bed without overwriting soil or water under the soil.
    #[test]
    fn mangrove_logs_follow_both_water_types_to_the_bed() {
        for salt in [true, false] {
            let pack = Bundled::load();
            let tree = pack.specimen("mangrove");
            let wood = [tree.log, tree.branch];
            let mud = pack.registry.id("base:mud").unwrap();
            let water = if salt {
                pack.config.layers.salt_water
            } else {
                pack.config.layers.fresh_water
            };
            let mut cells = vec![BlockId::AIR; CELL_COUNT];
            // The trunk stands on a shelf in one cell of water, with a
            // two-cell depth at every surrounding foot.
            let at = BlockPos(Bundled::ROOT.pos).local().column();
            let bottom = 2 * COLUMN_CELLS;
            cells[..5 * COLUMN_CELLS].fill(water);
            cells[bottom..bottom + COLUMN_CELLS].fill(mud);
            cells[3 * COLUMN_CELLS + at] = mud;
            let mut cells = ColumnCells::from(cells);
            pack.paint(tree, &mut cells);
            let mut feet = 0;
            for i in 0..COLUMN_CELLS {
                assert_eq!(cells.at(COLUMN_CELLS + i), water);
                assert_eq!(cells.at(bottom + i), mud);
                let foot = cells.at(4 * COLUMN_CELLS + i);
                if i == at {
                    assert_eq!(cells.at(3 * COLUMN_CELLS + i), mud);
                    assert_eq!(foot, wood[0]);
                } else if wood.contains(&foot) {
                    assert_eq!(cells.at(3 * COLUMN_CELLS + i), foot);
                    feet += 1;
                }
            }
            assert!(feet >= 3, "{feet}");
        }
    }

    /// Dry mud admits willow, while mangroves require water even in a raised pool.
    #[test]
    fn wetland_tree_gates_use_the_carved_depth() {
        let pack = Bundled::load();
        let wetland = pack
            .config
            .landforms
            .iter()
            .position(|f| f.code == "wetland")
            .unwrap() as u8;
        let world = Generator::new(1, WorldBorder::DEFAULT_RADIUS, pack.config);
        let pass = ColumnPass::new(&world, IVec2::ZERO);
        for (temperature, pool_depth, wood) in [
            (4., 0, Some("spruce")),
            (4., 1, None),
            (15., 0, Some("willow")),
            (15., 1, None),
            (25., 0, None),
            (25., 1, Some("mangrove")),
            (25., 2, Some("mangrove")),
        ] {
            let surface = Surface::builder()
                .y(SEA_LEVEL + 2 - i32::from(pool_depth))
                .temperature(temperature)
                .rainfall(0.8)
                .forest(1.)
                .landform(wetland)
                .pool_depth(pool_depth)
                .build();
            let actual = pass.root_at(IVec2::ZERO, &surface).map(|root| {
                assert_eq!(root.pos.y, surface.y + 1);
                world.rules().trees.species[root.species].log
            });
            let expected = wood.map(|code| {
                pack.registry.id(&format!("base:log-{code}")).unwrap()
            });
            assert_eq!(actual, expected, "{temperature}, depth={pool_depth}");
        }
    }

    /// The saline mud gate and the species' depth limit are independent.
    #[test]
    fn species_ground_and_water_depth_gate_roots() {
        let pack = Bundled::load();
        let log = pack.registry.id("base:log-mangrove").unwrap();
        let world = Generator::new(1, WorldBorder::DEFAULT_RADIUS, pack.config);
        let pass = ColumnPass::new(&world, IVec2::ZERO);
        for (depth, seaside, expected) in [
            (1, true, true),
            (2, true, true),
            (3, true, false),
            (2, false, false),
            (0, true, false),
        ] {
            let surface = Surface::builder()
                .y(SEA_LEVEL - 1 - depth)
                .temperature(20.)
                .rainfall(0.5)
                .forest(1.)
                .seaside(seaside)
                .build();
            let root = pass.root_at(IVec2::ZERO, &surface);
            assert_eq!(root.is_some(), expected, "{depth}, {seaside}");
            if let Some(root) = root {
                assert_eq!(world.rules().trees.species[root.species].log, log);
                assert_eq!(root.pos.y, surface.y + 1);
            }
        }
    }

    /// Dry acacias can grow in open savanna, up to and including the maximum rainfall.
    #[test]
    fn base_chance_grows_trees_without_forest() {
        let mut pack = Bundled::load();
        // Nothing grows on clay, which would lower every chance a little.
        pack.config.deposits.clear();
        // Every climate consumer must see the upper rain limit, even outside tree selection.
        let range = pack.specimen("acacia").climate;
        assert!(range.contains(26., 0.5));
        assert!(!range.contains(26., 0.5_f32.next_up()));
        let acacia = pack.registry.id("base:log-acacia").unwrap();
        let world = Generator::new(1, WorldBorder::DEFAULT_RADIUS, pack.config);
        let pass = ColumnPass::new(&world, IVec2::ZERO);
        let mut surface = Surface::builder()
            .y(SEA_LEVEL + 6)
            .temperature(26.)
            .rainfall(0.5)
            .forest(0.)
            .build();
        for (rain, forest, expected) in [
            (0.5, 0., 0.03),
            (0.5, 0.5, 0.28),
            (0.5, 1., 1.),
            (0.501, 0., 0.),
        ] {
            surface.rainfall = rain;
            surface.forest = forest;
            let mut count = 0;
            for x in 0..10_000 {
                if let Some(root) = pass.root_at(IVec2::new(x, 0), &surface) {
                    assert_eq!(
                        world.rules().trees.species[root.species].log,
                        acacia
                    );
                    count += 1;
                }
            }
            let fraction = f64::from(count) / 10_000.;
            assert!(
                (fraction - expected).abs() < 0.01,
                "{rain}, {forest}, {fraction}"
            );
        }
    }

    /// A distant giant in the palette must not widen the search for tiny crowns.
    #[test]
    fn candidate_roots_use_their_own_reach() {
        let mut grove = Grove::load();
        grove.pack.config.trees.spacing = 1;
        // Only small trees can grow here, but the giant still affects discovery.
        for tree in &mut grove.pack.config.trees.species {
            if !tree.growth.thick {
                Grove::shrink(tree);
                assert_eq!(tree.growth.reach(), 3);
            }
        }
        let world = grove.world(7);
        let roots = world.roots_near(IRect {
            min: IVec2::ZERO,
            max: IVec2::ZERO,
        });
        assert_eq!(roots.len(), 7 * 7);
        assert!(roots.iter().all(|r| r.pos.xz().abs().max_element() <= 3));
    }

    /// Compare each half against a single world-space rendering, including negative coordinates.
    #[test]
    fn tree_parts_match_across_column_border() {
        let mut grove = Grove::load();
        // Isolate the tree rasterizer so the reference can still check every air cell.
        grove.pack.config.ores = None;
        grove.pack.config.layers.scatter = None;
        grove.pack.config.layers.forage = None;
        grove.pack.config.trees.nests = None;
        // The tree-only reference has no ground cover beneath the crowns.
        grove.pack.config.vegetation.communities = Box::default();
        // Let every species grow on this dry ground, one at a time.
        let species = std::mem::take(&mut grove.pack.config.trees.species);
        for (kind, mut tree) in species.into_iter().enumerate() {
            tree.climate.min_temp = f32::NEG_INFINITY;
            tree.climate.max_temp = f32::INFINITY;
            tree.climate.min_rain = 0.;
            tree.climate.max_rain = 1.;
            tree.min_forest = 0.;
            tree.ground = Box::default();
            // Trees on stilts never grow on dry ground.
            tree.growth.stilts = None;
            grove.pack.config.trees.species = vec![tree];
            for seed in 0..4 {
                let world = grove.world(seed);
                let mut roots = grove.roots(&world);
                assert!(!roots.is_empty());
                roots.sort_by_key(|root| root.pos.to_array());
                let mut expected = grove.painting(&roots);
                expected.retain(|&p, _| {
                    world.rules().border.contains_block(BlockPos(p))
                });
                let crossed = roots.iter().any(|root| {
                    let tree =
                        Tree::new(&grove.pack.config.trees.species[0], root);
                    tree.blocks.iter().any(|&(p, _)| {
                        BlockPos(p).column() != BlockPos(root.pos).column()
                    })
                });
                assert!(crossed, "no crossing for {kind}, seed {seed}");
                // Compare air too, including the clipped rim, to catch extra or wrapped branches.
                let top = expected.keys().map(|p| p.y).max().unwrap();
                for column in
                    [IVec2::ZERO, IVec2::NEG_X, IVec2::NEG_Y, IVec2::NEG_ONE]
                {
                    let chunks = world.generate_column(column);
                    let origin = column * CHUNK_SIZE;
                    for y in grove.surface.y + 1..=top {
                        let layer =
                            &chunks[(y / CHUNK_SIZE).cast_unsigned() as usize];
                        for i in 0..CHUNK_SIZE.pow(2) {
                            let p = IVec3::new(
                                origin.x + i % CHUNK_SIZE,
                                y,
                                origin.y + i / CHUNK_SIZE,
                            );
                            let id = expected
                                .get(&p)
                                .copied()
                                .unwrap_or(BlockId::AIR);
                            assert_eq!(
                                layer.get(BlockPos(p).local()),
                                id,
                                "species {kind}, seed {seed}: {p}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Force different species to compete for the same leaves on both sides of X=0.
    #[test]
    fn overlapping_trees_resolve_deterministically() {
        let mut grove = Grove::load();
        grove.pack.config.trees.spacing = 3;
        let a = grove.world(1);
        let b = grove.world(1);
        let roots = grove.roots(&a);
        assert!(roots.is_sorted_by_key(|r| r.pos.to_array()));
        // A leaf of the first tree must win against a later one of another kind.
        let mut owners = HashMap::new();
        let mut wood = HashSet::new();
        let mut overlaps = Vec::new();
        for root in &roots {
            let kind = &grove.pack.config.trees.species[root.species];
            for (p, id) in Tree::new(kind, root).blocks {
                // The outermost positive cell is beyond the test world's wall.
                if p.z < 0 || !a.rules().border.contains_block(BlockPos(p)) {
                    continue;
                }
                if id != kind.leaves {
                    wood.insert(p);
                    continue;
                }
                let (first, leaf) =
                    *owners.entry(p).or_insert((root.pos.x, id));
                if first < 0 && root.pos.x >= 0 && leaf != id {
                    overlaps.push((p, leaf));
                }
            }
        }
        overlaps.retain(|(p, _)| !wood.contains(p));
        let left = IVec2::NEG_X;
        let right = IVec2::ZERO;
        let forward = [a.generate_column(left), a.generate_column(right)];
        let reverse = [b.generate_column(right), b.generate_column(left)];
        for side in [0, 1] {
            assert!(forward[side] == reverse[1 - side]);
            assert!(
                overlaps.iter().any(|(p, _)| usize::from(p.x >= 0) == side)
            );
        }
        for (p, leaf) in overlaps {
            let chunk = &forward[usize::from(p.x >= 0)]
                [(p.y / CHUNK_SIZE).cast_unsigned() as usize];
            assert_eq!(chunk.get(BlockPos(p).local()), leaf);
        }
    }

    /// Separate climate rejection from beach, grass and sea-level checks.
    #[test]
    fn trees_respect_climate() {
        let mut grove = Grove::load();
        // Keep snow and tundra from changing the substrate in the pine-only band.
        grove.pack.config.layers.layers.retain(|layer| {
            matches!(layer.block, crate::LayerBlock::ByFertility(_))
        });
        // Identify the bundled pine by its resolved log, without retaining pack names.
        let pine = grove.pack.id("log-pine");
        grove.surface.temperature = 9.0;
        let roots = grove.roots(&grove.world(0));
        assert!(!roots.is_empty());
        assert!(
            roots
                .iter()
                .all(|r| grove.pack.config.trees.species[r.species].log != pine)
        );
        // Spruce also grows at -6 C. Exercise pine below the spruce minimum.
        grove.surface.temperature = -15.0;
        let roots = grove.roots(&grove.world(0));
        assert!(!roots.is_empty());
        assert!(
            roots
                .iter()
                .all(|r| grove.pack.config.trees.species[r.species].log == pine)
        );
        grove.surface.rainfall = 0.1;
        assert!(grove.roots(&grove.world(0)).is_empty());
        grove.surface.rainfall = 0.8;
        grove.surface.y = voxelith_core::SEA_LEVEL + 1;
        grove.surface.seaside = true;
        assert!(grove.roots(&grove.world(0)).is_empty());
        grove.surface.seaside = false;
        for y in [voxelith_core::SEA_LEVEL, voxelith_core::SEA_LEVEL - 1] {
            grove.surface.y = y;
            assert!(grove.roots(&grove.world(0)).is_empty());
        }
    }

    /// An ineligible species must contribute no weight to the remaining draw.
    #[test]
    fn tree_weights_exclude_ineligible_species() {
        let mut grove = Grove::load();
        let species = &mut grove.pack.config.trees.species;
        species[0].weight = 1.0;
        species[1].weight = 3.0;
        species[2].weight = 100.0;
        species[2].min_forest = 0.9;
        grove.surface.forest = 0.8;
        let mut counts = [0; 3];
        for seed in 0..32 {
            for root in grove.roots(&grove.world(seed)) {
                counts[root.species] += 1;
            }
        }
        let [light, heavy, excluded] = counts;
        assert_eq!(excluded, 0);
        assert!((2.5..3.5).contains(&(f64::from(heavy) / f64::from(light))));
    }

    /// Keep candidates fixed while checking both ends of the quadratic probability curve.
    #[test]
    fn forest_density_shapes_count() {
        let mut grove = Grove::load();
        let [sparse, dense, full] = [0.2, 0.9, 1.0].map(|forest| {
            grove.surface.forest = forest;
            (0..32)
                .map(|seed| grove.roots(&grove.world(seed)).len())
                .sum::<usize>()
        });
        assert!(sparse < dense);
        assert!((0.02..0.07).contains(&(sparse as f64 / full as f64)));
        assert!((0.77..0.85).contains(&(dense as f64 / full as f64)));
    }

    /// Wild bees hang below leaves in warm and rainy woods, high enough to walk below and low
    /// enough to reach, and change nothing else in the world.
    #[test]
    fn nests_hang_in_warm_woods() {
        let mut pack = Bundled::load();
        let nest = pack.id("wild-beehive");
        let rule = pack.config.trees.nests.expect("nests");
        let mut found = 0;
        for seed in 0..6 {
            let mut often = rule;
            often.chance = 0.3;
            pack.config.trees.nests = Some(often);
            let world = pack.world(seed);
            pack.config.trees.nests = None;
            let bare = pack.world(seed);
            let spawn = world.spawn_point().floor().as_ivec3();
            let center = BlockPos(spawn).column();
            for step in 0..9 {
                let column = center + IVec2::new(step % 3, step / 3) * 9;
                let after = world.generate_column(column);
                let before = bare.generate_column(column);
                let terrain = world.terrain(column);
                for (y, (layer, old)) in after.iter().zip(&before).enumerate() {
                    for index in (0..CELL_COUNT as u16).map(LocalIndex) {
                        let block = layer.get(index);
                        if block != nest {
                            assert_eq!(block, old.get(index));
                            continue;
                        }
                        found += 1;
                        assert_eq!(old.get(index), BlockId::AIR);
                        let (_, cell, _) = index.xyz();
                        let height = y as i32 * CHUNK_SIZE + i32::from(cell);
                        let surface = terrain.surfaces()[index.column()];
                        assert!((3..=7).contains(&(height - surface.y)));
                        assert!(surface.temperature >= rule.min_temp);
                        assert!(surface.rainfall >= rule.min_rain);
                        // The leaves can be in the next layer.
                        let above = BlockPos(IVec3::new(0, height + 1, 0));
                        let up = LocalIndex::from_column(
                            index.column(),
                            above.local().xyz().1,
                        );
                        let layer = above.chunk().0.y.cast_unsigned() as usize;
                        let leaf = before[layer].get(up);
                        assert!(pack.config.trees.is_leaf(leaf));
                    }
                }
            }
        }
        assert!(found >= 8, "{found}");
    }

    /// Count how far wild bees are from the places where worlds begin.
    #[test]
    #[ignore = "a survey of many worlds"]
    fn survey_nests() {
        let pack = Bundled::load();
        let nest = pack.id("wild-beehive");
        let mut near = Vec::new();
        for seed in 0..16 {
            let world = pack.world(seed);
            let spawn = world.spawn_point().floor().as_ivec3();
            let center = BlockPos(spawn).column();
            let mut best = f32::INFINITY;
            let mut count = 0;
            for step in 0..33 * 33 {
                let column = center + IVec2::new(step % 33, step / 33) - 16;
                for (y, layer) in
                    world.generate_column(column).iter().enumerate()
                {
                    let chunk = IVec3::new(column.x, y as i32, column.y);
                    let chunk = voxelith_core::ChunkPos(chunk);
                    for (index, _) in layer.find(|id| id == nest) {
                        let away = chunk.block(index).0 - spawn;
                        best = best.min(away.xz().as_vec2().length());
                        count += 1;
                    }
                }
            }
            near.push((best, count));
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        println!("{near:?}");
    }
}
