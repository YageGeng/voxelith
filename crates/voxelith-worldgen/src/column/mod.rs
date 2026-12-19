//! Cache the terrain surface and only those holes that a heightmap loses.
mod density;
mod layers;
mod strata;

use glam::{IVec2, IVec3};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, CELL_COUNT, CHUNK_LAYERS, CHUNK_SIZE, ChunkStorage,
    WORLD_HEIGHT,
};

use crate::{
    Generator, climate::ColumnClimate, region::RegionMaps, trees::TreeRoot,
};
use density::Profile;

/// Each horizontal position needs only the climate evaluated at the rock surface.
#[derive(Clone, Copy, TypedBuilder)]
pub(super) struct Surface {
    // Root selection needs climate at this exact elevation before compaction.
    pub(super) y: i32,
    pub(super) temperature: f32,
    pub(super) rainfall: f32,
    pub(super) forest: f32,
    oceanicity: f32,
}

impl Surface {
    /// Reconstruct exact surface conditions from the same deterministic grid.
    fn at(climate: &ColumnClimate, y: i32) -> Self {
        Self::builder()
            .y(y)
            .temperature(climate.temperature_at(y))
            .rainfall(climate.rainfall)
            .forest(climate.forest_at(y))
            .oceanicity(climate.oceanicity)
            .build()
    }
}

/// Keep only exact outcomes in the LRU. Rounding climate before a gate could
/// change the selected soil or tree, so decoration resamples the regional grid.
struct Ground {
    y: i16,
    frozen: bool,
}

/// Air runs below the highest solid cell, sorted by horizontal index then Y.
struct Gap {
    index: u16,
    start: u16,
    end: u16,
}

pub(crate) struct ColumnTerrain {
    ground: Vec<Ground>,
    pub(super) roots: Vec<TreeRoot>,
    gaps: Vec<Gap>,
}

impl ColumnTerrain {
    const SIDE: usize = CHUNK_SIZE as usize;
    const AREA: usize = Self::SIDE * Self::SIDE;
    const HEIGHT: usize = WORLD_HEIGHT as usize;

    /// Prepare each profile once so the lattice and local tests share blends.
    fn profiles<'a>(
        world: &'a Generator,
        region: &RegionMaps,
        origin: IVec2,
    ) -> Vec<Profile<'a>> {
        (0..Self::AREA)
            .map(|i| {
                let p = origin
                    + IVec2::new(
                        (i % Self::SIDE) as i32,
                        (i / Self::SIDE) as i32,
                    );
                Profile::new(
                    region.climate(world.seed, p.x, p.y),
                    region.landform(&world.landforms, p),
                )
            })
            .collect()
    }

    /// Trim each vertical scan to its shifted density ceiling before encoding holes.
    pub(super) fn build(world: &Generator, column: IVec2) -> Self {
        let origin = column * CHUNK_SIZE;
        let region = world.region((origin.x, origin.y).into());
        let profiles = Self::profiles(world, &region, origin);
        let lattice =
            density::Lattice::sample(world, &region, origin, &profiles);
        let mut surfaces = Vec::with_capacity(Self::AREA);
        let mut gaps = Vec::new();
        for (index, profile) in profiles.into_iter().enumerate() {
            let solid = lattice.solids(
                index % Self::SIDE,
                index / Self::SIDE,
                &profile,
            );
            let y = solid
                .iter()
                .take(profile.limit)
                .rposition(|&s| s)
                .map_or(-1, |i| i as i32);
            // Encode holes, not a second dense copy of each solid column.
            let mut start = 0;
            for (i, &filled) in solid
                .iter()
                .take((y + 1).cast_unsigned() as usize)
                .enumerate()
            {
                if filled {
                    if start < i {
                        gaps.push(Gap {
                            index: surfaces.len() as u16,
                            start: start as u16,
                            end: i as u16,
                        });
                    }
                    start = i + 1;
                }
            }
            surfaces.push(Surface::at(&profile.climate, y));
        }
        Self::from_surfaces(world, origin, &surfaces, gaps)
    }

    /// Resolve roots before discarding the exact surface climate.
    fn from_surfaces(
        world: &Generator,
        origin: IVec2,
        surfaces: &[Surface],
        gaps: Vec<Gap>,
    ) -> Self {
        let roots = world.trees.roots_in(world, origin, surfaces);
        let ground = surfaces
            .iter()
            .map(|s| Ground {
                y: s.y as i16,
                frozen: s.frozen(),
            })
            .collect();
        Self {
            ground,
            roots,
            gaps,
        }
    }

    /// Include frozen lake ice in height queries while preserving the lakebed.
    pub(super) fn height(&self, local: IVec2) -> i32 {
        let index = (local.y * CHUNK_SIZE + local.x).cast_unsigned() as usize;
        let ground = self.ground.get(index).expect("local horizontal index");
        if ground.frozen {
            Generator::SEA_LEVEL - 1
        } else {
            i32::from(ground.y).max(0)
        }
    }

    /// Decorate one vertical line at a time, then pack dense chunks in storage order.
    #[expect(
        clippy::indexing_slicing,
        reason = "gap bounds and heights come from the fixed density array"
    )]
    pub(super) fn chunks(
        &self,
        world: &Generator,
        origin: IVec2,
    ) -> [ChunkStorage; CHUNK_LAYERS as usize] {
        // Grow by whole chunks only on actual writes, including canopy overhangs.
        let mut cells = Vec::with_capacity(Self::AREA * Self::HEIGHT);
        let mut line = [BlockId::AIR; Self::HEIGHT];
        let region = world.region((origin.x, origin.y).into());
        let mut gaps = self.gaps.iter().peekable();
        for (index, ground) in self.ground.iter().enumerate() {
            let p = origin
                + IVec2::new(
                    (index % Self::SIDE) as i32,
                    (index / Self::SIDE) as i32,
                );
            let y = i32::from(ground.y);
            let top = (y + 1).cast_unsigned() as usize;
            let end = top.max(Generator::SEA_LEVEL as usize);
            let line = &mut line[..end];
            line[..top].fill(world.strata.base_rock);
            line[top..].fill(BlockId::AIR);
            while let Some(gap) =
                gaps.next_if(|g| usize::from(g.index) == index)
            {
                line[usize::from(gap.start)..usize::from(gap.end)]
                    .fill(BlockId::AIR);
            }
            if !world
                .border
                .contains_block(BlockPos(IVec3::new(p.x, 0, p.y)))
            {
                continue;
            }
            let surface = Surface::at(&region.climate(world.seed, p.x, p.y), y);
            world.strata.apply(p, y, line);
            world.layers.cover(&surface, line);
            world.layers.flood(&surface, line);
            if end * Self::AREA > cells.len() {
                cells.resize(
                    end.div_ceil(Self::SIDE) * CELL_COUNT,
                    BlockId::AIR,
                );
            }
            for (row, id) in cells
                .as_chunks_mut::<{ Self::AREA }>()
                .0
                .iter_mut()
                .zip(line.iter())
            {
                row[index] = *id;
            }
        }
        // Resolve tree overlaps before packing, while all layers are directly writable.
        world.trees.plant(world, origin, &mut cells);
        let (chunks, _) = cells.as_chunks::<CELL_COUNT>();
        std::array::from_fn(|i| {
            chunks.get(i).map_or(
                ChunkStorage::Uniform(BlockId::AIR),
                ChunkStorage::from_cells,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, path::Path};

    use glam::{DVec3, IVec3, Vec3Swizzles};
    use voxelith_core::{Aabb, BlockPos, BlockRegistry};

    use super::*;
    use crate::{
        WorldGenConfig,
        trees::{IRect, TreeRoot},
    };

    struct Grove {
        config: WorldGenConfig,
        surface: Surface,
        lone_root: Option<IVec2>,
    }

    impl Grove {
        const BORDER: i32 = CHUNK_SIZE - 1;

        /// Control surface climate independently of the world seed and the ocean mask.
        fn load() -> Self {
            let path = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let registry = BlockRegistry::load(path).unwrap();
            Self {
                config: WorldGenConfig::load(path, &registry).unwrap(),
                lone_root: None,
                surface: Surface::builder()
                    .y(Generator::SEA_LEVEL + 6)
                    .temperature(6.0)
                    .rainfall(0.8)
                    .forest(1.0)
                    .oceanicity(0.0)
                    .build(),
            }
        }

        /// Preload four flat columns sharing the origin, with a clipped outer rim.
        fn world(&self, seed: i64) -> Generator {
            let world = Generator::new(seed, Self::BORDER, self.config.clone());
            for z in -1..=0 {
                for x in -1..=0 {
                    let column = IVec2::new(x, z);
                    world.columns.get_or_build(column, || {
                        let mut surfaces =
                            vec![self.surface; ColumnTerrain::AREA];
                        if let Some(root) = self.lone_root {
                            let local = root - column * CHUNK_SIZE;
                            if local.min_element() >= 0
                                && local.max_element() < CHUNK_SIZE
                            {
                                surfaces[(local.y * CHUNK_SIZE + local.x)
                                    .cast_unsigned()
                                    as usize]
                                    .forest = 1.0;
                            }
                        }
                        ColumnTerrain::from_surfaces(
                            &world,
                            column * CHUNK_SIZE,
                            &surfaces,
                            Vec::new(),
                        )
                    });
                }
            }
            world
        }

        /// Request one joint reference area spanning both sides of each seam.
        fn roots(&self, world: &Generator) -> Vec<TreeRoot> {
            self.config.trees.roots_near(
                world,
                IRect {
                    min: IVec2::splat(-Self::BORDER),
                    max: IVec2::splat(Self::BORDER - 1),
                },
            )
        }
    }

    /// Compare each half against a single world-space rendering, including negative coordinates.
    #[test]
    fn tree_parts_match_across_column_border() {
        let grove = Grove::load();
        for seed in 0..32 {
            let world = grove.world(seed);
            let mut roots = grove.roots(&world);
            roots.sort_by_key(|r| r.pos.to_array());
            let mut expected = HashMap::new();
            let mut crossed = false;
            for root in roots {
                let species = &grove.config.trees.species[root.species];
                for (p, id) in root.blocks(species) {
                    if !world.border.contains_block(BlockPos(p)) {
                        continue;
                    }
                    crossed |= BlockPos(p).chunk().0.xz()
                        != BlockPos(root.pos).chunk().0.xz();
                    // Trunks always win, otherwise the first crown owns the leaf.
                    if id == species.log {
                        expected.insert(p, id);
                    } else {
                        expected.entry(p).or_insert(id);
                    }
                }
            }
            assert!(crossed, "no crossing for seed {seed}");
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
                        let id =
                            expected.get(&p).copied().unwrap_or(BlockId::AIR);
                        assert_eq!(
                            layer.get(BlockPos(p).local()),
                            id,
                            "{seed}: {p}"
                        );
                    }
                }
            }
        }
    }

    /// Force different species to compete for the same leaves on both sides of X=0.
    #[test]
    fn overlapping_trees_resolve_deterministically() {
        let mut grove = Grove::load();
        grove.config.trees.spacing = 3;
        for tree in &mut grove.config.trees.species {
            tree.crown = crate::CrownShape::Round;
            tree.crown_radius = (3, 3);
            tree.trunk = (6, 6);
        }
        let a = grove.world(1);
        let b = grove.world(1);
        let roots = grove.roots(&a);
        assert!(roots.is_sorted_by_key(|r| r.pos.to_array()));
        let mut owners = HashMap::new();
        let mut overlaps = Vec::new();
        for root in &roots {
            let tree = &grove.config.trees.species[root.species];
            for (p, id) in root.blocks(tree) {
                // A layer above the logs isolates the first-leaf-wins rule.
                // The outermost positive cell is now beyond the test world's wall.
                if p.y != root.pos.y + 6
                    || p.z < 0
                    || !a.border.contains_block(BlockPos(p))
                {
                    continue;
                }
                let (first, leaf) =
                    *owners.entry(p).or_insert((root.pos.x, id));
                if first < 0 && root.pos.x >= 0 && leaf != id {
                    overlaps.push((p, leaf));
                }
            }
        }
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
        // Identify the bundled pine by its resolved log, without retaining pack names.
        let pine =
            BlockRegistry::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                .unwrap()
                .id("base:log-pine")
                .unwrap();
        grove.surface.temperature = 9.0;
        let roots = grove.roots(&grove.world(0));
        assert!(!roots.is_empty());
        assert!(
            roots
                .iter()
                .all(|r| grove.config.trees.species[r.species].log != pine)
        );
        grove.surface.temperature = -6.0;
        let roots = grove.roots(&grove.world(0));
        assert!(!roots.is_empty());
        assert!(
            roots
                .iter()
                .all(|r| grove.config.trees.species[r.species].log == pine)
        );
        grove.surface.rainfall = 0.1;
        assert!(grove.roots(&grove.world(0)).is_empty());
        grove.surface.rainfall = 0.8;
        grove.surface.y = Generator::SEA_LEVEL + 1;
        grove.surface.oceanicity = 0.4;
        assert!(grove.roots(&grove.world(0)).is_empty());
        grove.surface.oceanicity = 0.0;
        for y in [Generator::SEA_LEVEL, Generator::SEA_LEVEL - 1] {
            grove.surface.y = y;
            assert!(grove.roots(&grove.world(0)).is_empty());
        }
    }

    /// An ineligible species must contribute no weight to the remaining draw.
    #[test]
    fn tree_weights_exclude_ineligible_species() {
        let mut grove = Grove::load();
        let species = &mut grove.config.trees.species;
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

    /// A trunk or a leaf touching only the head must disqualify the origin.
    #[test]
    fn spawn_body_is_clear() {
        let mut grove = Grove::load();
        grove.config.trees.spacing = 1;
        grove.surface.forest = 0.0;
        let trees = &mut grove.config.trees.species;
        trees.truncate(1);
        trees[0].trunk = (3, 3);
        trees[0].crown_radius = (2, 2);
        let (log, leaf) = (trees[0].log, trees[0].leaves);
        for (root, expected) in
            [(IVec2::ZERO, [log, log]), (IVec2::X, [BlockId::AIR, leaf])]
        {
            grove.lone_root = Some(root);
            let world = grove.world(1);
            let origin = world.generate_column(IVec2::ZERO);
            let occupied = [1, 2].map(|dy| {
                let p = BlockPos(IVec3::Y * (grove.surface.y + dy));
                origin[p.chunk().0.y.cast_unsigned() as usize].get(p.local())
            });
            assert_eq!(occupied, expected);
            let feet = world.spawn_point();
            let pos = feet.floor().as_ivec3();
            assert_ne!(pos.xz(), IVec2::ZERO);
            let chunks = world.generate_column(BlockPos(pos).chunk().0.xz());
            let body = Aabb {
                min: feet - DVec3::new(0.3, 0.0, 0.3),
                max: feet + DVec3::new(0.3, 1.8, 0.3),
            };
            assert!(!body.intersects(|p| {
                chunks[p.chunk().0.y.cast_unsigned() as usize].get(p.local())
                    != BlockId::AIR
            }));
        }
    }

    /// A small underwater world has no eligible candidate even at the last ring.
    #[test]
    fn spawn_falls_back_to_origin() {
        let mut grove = Grove::load();
        grove.surface.y = Generator::SEA_LEVEL - 5;
        let world = grove.world(1);
        assert_eq!(
            world.spawn_point(),
            DVec3::new(0.5, f64::from(grove.surface.y + 1), 0.5)
        );
    }
}
