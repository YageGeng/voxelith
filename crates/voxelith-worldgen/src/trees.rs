//! Place every tree in world space before clipping it to the receiving column.
use glam::{IVec2, IVec3, Vec3Swizzles};
use voxelith_core::{
    BlockId, BlockPos, CELL_COUNT, CHUNK_SIZE, COLUMN_CELLS, SEA_LEVEL,
};

use crate::{
    BlockLayers, Generator, TreeSpecies, Trees, WorldSeed,
    column::{ColumnPass, Surface},
};

/// Inclusive horizontal bounds in world blocks, independent of Bevy.
#[derive(Clone, Copy)]
pub(crate) struct IRect {
    pub min: IVec2,
    pub max: IVec2,
}

#[derive(Clone, Copy)]
pub(crate) struct TreeRoot {
    /// The lowest log, one cell above the dry ground or submerged bed.
    pub pos: IVec3,
    pub species: usize,
    pub seed: u64,
}

impl ColumnPass<'_> {
    /// Resolve each jittered site once in the chunk that owns its root.
    pub(crate) fn roots_in(&self, surfaces: &[Surface]) -> Vec<TreeRoot> {
        let trees = &self.world.rules().trees;
        if trees.species.is_empty() {
            return Vec::new();
        }
        // Preserve tree channels and traversal order while sharing grid clipping.
        self.jittered_sites(trees.spacing, WorldSeed::TREE_JITTER)
            .filter_map(|(p, index)| {
                self.root_at(
                    p,
                    surfaces.get(index).expect("local tree candidate"),
                )
            })
            .collect()
    }

    /// Visit each contributing terrain once (3×3 for the bundled crowns).
    /// Wider packs use the same calculation without a hard radius limit.
    pub(crate) fn roots_near(&self, area: IRect) -> Vec<TreeRoot> {
        let rules = self.world.rules();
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
                let terrain = self.world.terrain(IVec2::new(x, z));
                roots.extend(terrain.roots.iter().copied().filter(|root| {
                    // The global radius selects columns. Cull narrow trees before
                    // growing their trunks, leaves and strands into individual cells.
                    let p = root.pos.xz();
                    (p - p.clamp(area.min, area.max)).abs().max_element()
                        <= self.world.species(root).growth.reach()
                }));
            }
        }
        // Grid traversal does not order jittered positions; earlier leaves win ties.
        roots.sort_unstable_by_key(|root| root.pos.to_array());
        roots
    }

    /// Sample the bed material and select an eligible species before its density roll.
    fn root_at(&self, p: IVec2, surface: &Surface) -> Option<TreeRoot> {
        let rules = self.world.rules();
        if surface.y < 0 {
            return None;
        }
        // Flooding ends at SEA_LEVEL - 1. A carved pool instead retains its
        // original waterline and the soil below the removed surface cells.
        let depth =
            (SEA_LEVEL - 1 - surface.y).max(i32::from(surface.pool_depth));
        let mut original = *surface;
        original.y += i32::from(surface.pool_depth);
        let mut cover =
            [rules.strata.base_rock; BlockLayers::MAX_SOIL_DEPTH as usize];
        let bed = cover.get_mut(..=usize::from(surface.pool_depth))?;
        rules.layers.cover(&original, bed);
        let [x, z] = p.to_array().map(i64::from);
        let y = i64::from(surface.y);
        let draw = rules.seed.at(x, y, z);
        let species = rules.trees.choose(
            surface,
            *bed.first()?,
            depth,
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
            seed: rules.seed.hash(x, y, z, WorldSeed::TREE_SEED),
        })
    }

    /// Clip each world-space tree against the same receiving area used for root discovery.
    pub(super) fn plant(&self, cells: &mut Vec<BlockId>) {
        let rules = self.world.rules();
        let border = rules.border.cells();
        let area = IRect {
            min: self.origin.max(IVec2::splat(border.start)),
            max: (self.origin + IVec2::splat(CHUNK_SIZE - 1))
                .min(IVec2::splat(border.end - 1)),
        };
        let world = self.world;
        TreeColumn { world, area, cells }.draw(self.roots_near(area));
    }
}

/// A column owns all vertical conflicts for its cells, even for roots outside it.
struct TreeColumn<'a> {
    world: &'a Generator,
    area: IRect,
    cells: &'a mut Vec<BlockId>,
}

impl TreeColumn<'_> {
    /// Resolve the solid pass first so later logs cannot sever an existing strand.
    fn draw(&mut self, roots: impl IntoIterator<Item = TreeRoot>) {
        let mut chains = Vec::new();
        for root in roots {
            let species = self.world.species(&root);
            let tree = self.world.tree(&root);
            for &(p, id) in &tree.blocks {
                if let Some(index) = self.index(p) {
                    self.place(species, index, id, p.y == root.pos.y);
                }
            }
            let Some(strands) = &species.strands else {
                continue;
            };
            chains.extend(tree.strands.iter().filter_map(|strand| {
                let index = self.index(strand.top)?;
                Some((index, species.leaves, strands.block, strand.length))
            }));
        }
        for (index, leaf, plant, length) in chains {
            if self.cells.get(index + COLUMN_CELLS) != Some(&leaf) {
                continue;
            }
            // Stop at the first obstruction, even if the rest of the column is air.
            for cell in self
                .cells
                .get_mut(..=index)
                .expect("below the supporting leaf")
                .iter_mut()
                .rev()
                .step_by(COLUMN_CELLS)
                .take(length)
            {
                if *cell != BlockId::AIR {
                    break;
                }
                *cell = plant;
            }
        }
    }

    /// Locate a world position in this column's storage, clipping everything outside.
    fn index(&self, p: IVec3) -> Option<usize> {
        let inside = p.xz().cmpge(self.area.min).all()
            && p.xz().cmple(self.area.max).all()
            && BlockPos(p).in_world();
        inside.then(|| {
            p.y.cast_unsigned() as usize * COLUMN_CELLS
                + BlockPos(p).local().column()
        })
    }

    /// Preserve the first canopy and give wood priority over leaves and allowed water.
    fn place(
        &mut self,
        tree: &TreeSpecies,
        index: usize,
        id: BlockId,
        at_bed: bool,
    ) {
        if index >= self.cells.len() {
            self.cells
                .resize((index / CELL_COUNT + 1) * CELL_COUNT, BlockId::AIR);
        }
        let cell = self.cells.get_mut(index).expect("in-column block");
        let rules = self.world.rules();
        let water = [rules.layers.fresh_water, rules.layers.salt_water];
        if *cell != BlockId::AIR
            && (id == tree.leaves
                || !(tree.water_depth > 0 && water.contains(cell)
                    || rules.trees.is_leaf(*cell)))
        {
            return;
        }
        *cell = id;
        if at_bed && id != tree.leaves && tree.growth.stilts.is_some() {
            // A neighbouring foot can cross a step down in the bed. Follow water
            // to the first solid, without tunnelling through that solid into a cave.
            for below in self
                .cells
                .get_mut(..=index)
                .expect("allocated foot")
                .iter_mut()
                .rev()
                .step_by(COLUMN_CELLS)
                .skip(1)
            {
                if !water.contains(below) {
                    break;
                }
                *below = id;
            }
        }
    }
}

impl Trees {
    /// Recognize the leaves of any species.
    pub(crate) fn is_leaf(&self, id: BlockId) -> bool {
        self.species.iter().any(|tree| tree.leaves == id)
    }

    /// Filter before weighting so incompatible species never absorb a valid site's draw.
    fn choose(
        &self,
        surface: &Surface,
        bed: BlockId,
        depth: i32,
        unit: f64,
    ) -> Option<usize> {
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
    use super::*;
    use crate::{LayerBlock, WorldGenConfig, growth::Tree};
    use std::path::Path;
    use voxelith_core::{BlockRegistry, Content, SEA_LEVEL, WorldBorder};

    struct Grove {
        registry: BlockRegistry,
        config: WorldGenConfig,
    }

    impl Grove {
        // Keep an entire test tree inside one chunk, including the bed.
        const ROOT: TreeRoot = TreeRoot {
            pos: IVec3::new(16, 4, 16),
            species: 0,
            seed: 7,
        };

        /// Apply the real overlap policy to a known tree and an obstructed column.
        fn paint(mut self, tree: TreeSpecies, cells: &mut Vec<BlockId>) {
            self.config.trees.species = vec![tree];
            let world =
                Generator::new(1, WorldBorder::DEFAULT_RADIUS, self.config);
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

        /// Resolve the actual species of the bundled pack.
        fn load() -> Self {
            let path = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let registry = Content::load(path).unwrap().blocks;
            let config = WorldGenConfig::load(path, &registry).unwrap();
            Self { registry, config }
        }

        /// Return the first species of a wood, which is the taller one of two.
        fn specimen(&self, wood: &str) -> TreeSpecies {
            let log = self.registry.id(&format!("base:log-{wood}")).unwrap();
            let species = &self.config.trees.species;
            species.iter().find(|tree| tree.log == log).unwrap().clone()
        }
    }

    /// A grass-only whitelist used to erase every root when podzol replaced grass.
    #[test]
    fn podzol_restores_cold_forest_roots() {
        let mut grove = Grove::load();
        // Keep the original seven landforms so adding wetlands cannot shift
        // the control heights, forest values or coordinate hashes.
        grove.config.landforms.retain(|form| form.code != "wetland");
        let podzol = grove.registry.id("base:podzol").unwrap();
        let spruce = grove.registry.id("base:log-spruce").unwrap();
        let mut old = grove.config.clone();
        // In this temperature band the pre-biome pack used grass over fertile soil
        // and only the original oak, birch and pine took part in the draw.
        old.layers
            .layers
            .retain(|l| matches!(l.block, LayerBlock::ByFertility(_)));
        old.trees.species.truncate(3);
        let before = Generator::new(1, WorldBorder::DEFAULT_RADIUS, old);
        let after =
            Generator::new(1, WorldBorder::DEFAULT_RADIUS, grove.config);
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
        let grove = Grove::load();
        let vine = grove.registry.id("base:vine").unwrap();
        let rock = grove.config.strata.base_rock;
        let mut tree = grove.specimen("jungle");
        let rule = tree.strands.as_mut().unwrap();
        rule.chance = 1.;
        rule.length = (4, 4);
        let grown = Tree::new(&tree, &Grove::ROOT);
        let index = |p: IVec3| {
            p.y.cast_unsigned() as usize * COLUMN_CELLS
                + BlockPos(p).local().column()
        };
        let [open, blocked, bare, ..] = &grown.strands[..] else {
            panic!("a giant carries many vines");
        };
        // One rock fills the second cell of a chain, another one the place of a leaf.
        let mut cells = vec![BlockId::AIR; 3 * CELL_COUNT];
        cells[index(blocked.top - IVec3::Y)] = rock;
        cells[index(bare.top + IVec3::Y)] = rock;
        grove.paint(tree, &mut cells);
        let chain = |strand: &crate::growth::Strand| {
            [0, 1, 2, 3].map(|i| cells[index(strand.top - IVec3::Y * i)])
        };
        assert_eq!(chain(open), [vine; 4]);
        assert_eq!(chain(blocked), [vine, rock, BlockId::AIR, BlockId::AIR]);
        assert_eq!(chain(bare), [BlockId::AIR; 4]);
    }

    /// Feet must reach the local bed without overwriting soil or water under the soil.
    #[test]
    fn mangrove_logs_follow_both_water_types_to_the_bed() {
        for salt in [true, false] {
            let grove = Grove::load();
            let tree = grove.specimen("mangrove");
            let wood = [tree.log, tree.branch];
            let mud = grove.registry.id("base:mud").unwrap();
            let water = if salt {
                grove.config.layers.salt_water
            } else {
                grove.config.layers.fresh_water
            };
            let mut cells = vec![BlockId::AIR; CELL_COUNT];
            // The trunk stands on a shelf in one cell of water, with a
            // two-cell depth at every surrounding foot.
            let at = BlockPos(Grove::ROOT.pos).local().column();
            let bottom = 2 * COLUMN_CELLS;
            cells[..5 * COLUMN_CELLS].fill(water);
            cells[bottom..bottom + COLUMN_CELLS].fill(mud);
            cells[3 * COLUMN_CELLS + at] = mud;
            grove.paint(tree, &mut cells);
            let mut feet = 0;
            for i in 0..COLUMN_CELLS {
                assert_eq!(cells[COLUMN_CELLS + i], water);
                assert_eq!(cells[bottom + i], mud);
                let foot = cells[4 * COLUMN_CELLS + i];
                if i == at {
                    assert_eq!(cells[3 * COLUMN_CELLS + i], mud);
                    assert_eq!(foot, wood[0]);
                } else if wood.contains(&foot) {
                    assert_eq!(cells[3 * COLUMN_CELLS + i], foot);
                    feet += 1;
                }
            }
            assert!(feet >= 3, "{feet}");
        }
    }

    /// Dry mud admits willow, while mangroves require water even in a raised pool.
    #[test]
    fn wetland_tree_gates_use_the_carved_depth() {
        let grove = Grove::load();
        let wetland = grove
            .config
            .landforms
            .iter()
            .position(|f| f.code == "wetland")
            .unwrap() as u8;
        let world =
            Generator::new(1, WorldBorder::DEFAULT_RADIUS, grove.config);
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
                .oceanicity(0.)
                .landform(wetland)
                .pool_depth(pool_depth)
                .build();
            let actual = pass.root_at(IVec2::ZERO, &surface).map(|root| {
                assert_eq!(root.pos.y, surface.y + 1);
                world.rules().trees.species[root.species].log
            });
            let expected = wood.map(|code| {
                grove.registry.id(&format!("base:log-{code}")).unwrap()
            });
            assert_eq!(actual, expected, "{temperature}, depth={pool_depth}");
        }
    }

    /// The saline mud gate and the species' depth limit are independent.
    #[test]
    fn species_ground_and_water_depth_gate_roots() {
        let grove = Grove::load();
        let log = grove.registry.id("base:log-mangrove").unwrap();
        let world =
            Generator::new(1, WorldBorder::DEFAULT_RADIUS, grove.config);
        let pass = ColumnPass::new(&world, IVec2::ZERO);
        for (depth, ocean, expected) in [
            (1, 1., true),
            (2, 1., true),
            (3, 1., false),
            (2, 0., false),
            (0, 1., false),
        ] {
            let surface = Surface::builder()
                .y(SEA_LEVEL - 1 - depth)
                .temperature(20.)
                .rainfall(0.5)
                .forest(1.)
                .oceanicity(ocean)
                .build();
            let root = pass.root_at(IVec2::ZERO, &surface);
            assert_eq!(root.is_some(), expected, "{depth}, {ocean}");
            if let Some(root) = root {
                assert_eq!(world.rules().trees.species[root.species].log, log);
                assert_eq!(root.pos.y, surface.y + 1);
            }
        }
    }

    /// Dry acacias can grow in open savanna, up to and including the maximum rainfall.
    #[test]
    fn base_chance_grows_trees_without_forest() {
        let grove = Grove::load();
        // Every climate consumer must see the upper rain limit, even outside tree selection.
        let range = grove.specimen("acacia").climate;
        assert!(range.contains(26., 0.5));
        assert!(!range.contains(26., 0.5_f32.next_up()));
        let acacia = grove.registry.id("base:log-acacia").unwrap();
        let world =
            Generator::new(1, WorldBorder::DEFAULT_RADIUS, grove.config);
        let pass = ColumnPass::new(&world, IVec2::ZERO);
        let mut surface = Surface::builder()
            .y(SEA_LEVEL + 6)
            .temperature(26.)
            .rainfall(0.5)
            .forest(0.)
            .oceanicity(0.)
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
}
