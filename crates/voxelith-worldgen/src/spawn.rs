use glam::{DVec3, IVec2, IVec3};
use voxelith_core::{BlockId, BlockPos, CHUNK_SIZE, SEA_LEVEL, WORLD_HEIGHT};

use crate::Generator;

impl Generator {
    /// Share the first deterministic search across concurrent joins and respawns.
    pub fn spawn_point(&self) -> DVec3 {
        // Stop before generating another column as soon as a candidate is safe.
        *self.spawn.get_or_init(|| {
            self.spawn_candidates()
                .find_map(|p| self.spawn_at(p))
                .unwrap_or_else(|| {
                    // Without land in reach, players start on the open water.
                    let y = self.surface_height(0, 0).max(SEA_LEVEL - 1);
                    DVec3::new(0.5, f64::from(y + 1), 0.5)
                })
        })
    }

    /// Visit only dry sites with enough height to justify generating a column.
    fn spawn_candidates(&self) -> impl Iterator<Item = IVec3> + '_ {
        const STEP: i32 = 16;
        const RADIUS: i32 = 2048;
        let rings = self.rules().border.0.min(RADIUS) / STEP;
        (0..=rings)
            .flat_map(Self::ring)
            .map(|cell| cell * STEP)
            .filter(|p| p.length_squared() <= RADIUS * RADIUS)
            .filter_map(|p| {
                // Reject submerged terrain using the inexpensive height cache.
                let y = self.surface_height(p.x, p.y);
                (y > SEA_LEVEL && y + 2 < WORLD_HEIGHT)
                    .then_some(IVec3::new(p.x, y, p.y))
            })
    }

    /// Visit every cell at this Chebyshev distance from the origin exactly once.
    fn ring(radius: i32) -> impl Iterator<Item = IVec2> {
        // Each side starts on one corner and leaves the next to its successor.
        let sides = [IVec2::Y, IVec2::NEG_X, IVec2::NEG_Y, IVec2::X];
        let corners = [(1, -1), (1, 1), (-1, 1), (-1, -1)];
        let center = (radius == 0).then_some(IVec2::ZERO);
        center
            .into_iter()
            .chain(corners.into_iter().zip(sides).flat_map(
                move |((x, y), side)| {
                    (0..2 * radius).map(move |step| {
                        IVec2::new(x, y) * radius + side * step
                    })
                },
            ))
    }

    /// Generate exactly one decorated column per candidate to check support and clearance.
    fn spawn_at(&self, p: IVec3) -> Option<DVec3> {
        let chunks = self.generate_column(
            IVec2::new(p.x, p.z).div_euclid(IVec2::splat(CHUNK_SIZE)),
        );
        let block = |dy| {
            let pos = BlockPos(p + IVec3::Y * dy);
            chunks
                .get(pos.chunk().0.y.cast_unsigned() as usize)
                .expect("spawn within world height")
                .get(pos.local())
        };
        let ground = block(0);
        // Use the resolved pack for both ground and canopy exclusions.
        let layers = &self.rules().layers;
        // Allow air and replaceable non-fluid decorations in both body cells.
        // Keep the separate ground checks intact, including canopy exclusions.
        let clear = |dy| {
            layers
                .spawn_passable
                .get(usize::from(block(dy).0))
                .copied()
                .unwrap_or(false)
        };
        if [BlockId::AIR, layers.ice].contains(&ground)
            || layers.is_water(ground)
            || self.rules().trees.is_leaf(ground)
            || !clear(1)
            || !clear(2)
        {
            return None;
        }
        Some(p.as_dvec3() + DVec3::new(0.5, 1.0, 0.5))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{Bundled, Grove};
    use glam::Vec3Swizzles;
    use std::collections::HashSet;
    use voxelith_core::{Aabb, WorldBorder};

    /// Loose items share air's clearance while forage, solid blocks and liquids do not.
    #[test]
    fn spawn_clearance_uses_the_resolved_palette() {
        let Bundled { registry, config } = Bundled::load();
        for (code, allowed) in [
            ("core:air", true),
            ("base:loose-stones", true),
            ("base:loose-sticks", true),
            ("base:mushroom-bolete", false),
            ("base:leaves-oak", false),
            ("base:water-fresh", false),
            ("base:water-salt", false),
        ] {
            let id = registry.id(code).unwrap();
            assert_eq!(
                config.layers.spawn_passable[usize::from(id.0)],
                allowed,
                "{code}"
            );
        }
    }

    /// Check the actual candidate so the origin fallback cannot hide a rejected pair.
    #[test]
    fn spawn_accepts_grass_at_feet_and_head() {
        let mut config = Bundled::load().config;
        // Isolate the fallback grassland so no specific community can win first.
        let mut meadow = config.vegetation.communities.last().unwrap().clone();
        meadow.flowers = Box::default();
        meadow.cover.rain = vec![(0., 1.)].try_into().unwrap();
        meadow.cover.forest_penalty = 0.;
        meadow.understory = None;
        let mut grasses = meadow.plants.into_iter().map(|(plant, _)| plant);
        let grass = grasses.find(|plant| plant.upper.is_some()).unwrap();
        let pair = [grass.block, grass.upper.unwrap()];
        meadow.plants =
            Box::new([(grass, crate::config::Weight::Constant(1.))]);
        config.vegetation.communities = Box::new([meadow]);
        let world = Generator::new(7, WorldBorder::DEFAULT_RADIUS, config);
        let ground = IVec3::Y * world.surface_height(0, 0);
        let origin = world.generate_column(IVec2::ZERO);
        let body = [1, 2].map(|dy| {
            let pos = BlockPos(ground + IVec3::Y * dy);
            origin[pos.chunk().0.y.cast_unsigned() as usize].get(pos.local())
        });
        assert_eq!(body, pair);
        assert_eq!(
            world.spawn_at(ground),
            Some(ground.as_dvec3() + DVec3::new(0.5, 1., 0.5))
        );
    }

    /// Count fully generated candidates, excluding the cheaper underwater probes.
    #[test]
    fn vegetation_does_not_extend_spawn_search() {
        let mut config = Bundled::load().config;
        let search = |world: Generator| {
            let mut columns = 0;
            let first = world
                .spawn_candidates()
                .inspect(|_| columns += 1)
                .find_map(|p| world.spawn_at(p))
                .expect("seed 7 has a dry spawn");
            assert_eq!(first, world.spawn_point());
            (columns, first)
        };
        let radius = WorldBorder::DEFAULT_RADIUS;
        let (decorated, spawn) =
            search(Generator::new(7, radius, config.clone()));
        // Empty the entire list so the reference has no community cover.
        config.vegetation.communities = Box::default();
        let (bare, reference) = search(Generator::new(7, radius, config));
        assert_eq!(bare, 1);
        assert!(
            decorated <= bare,
            "{decorated} columns vs {bare} without plants"
        );
        assert_eq!(spawn, reference);
    }

    /// Together the rings cover a full square without gaps or repeats.
    #[test]
    fn rings_cover_the_square_once() {
        let mut seen = HashSet::new();
        for radius in 0..6 {
            for cell in Generator::ring(radius) {
                assert_eq!(cell.abs().max_element(), radius);
                assert!(seen.insert(cell), "repeated {cell}");
            }
        }
        assert_eq!(seen.len(), 11 * 11);
    }

    /// A trunk or a leaf touching only the head must disqualify the origin.
    #[test]
    fn spawn_body_is_clear() {
        let mut grove = Grove::load();
        // Keep the foot cell empty so the leaf alone must reject the head-only case.
        grove.pack.config.vegetation.communities = Box::default();
        grove.pack.config.trees.spacing = 1;
        grove.surface.forest = 0.0;
        let trees = &mut grove.pack.config.trees.species;
        trees.truncate(1);
        // The leaves around the tip start one block above the ground.
        Grove::shrink(&mut trees[0]);
        trees[0].growth.tip = 2.7;
        trees[0].growth.pads.flat = 1.;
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
            // Preserve the fixture's full-cell occupancy check with the box API.
            assert!(!body.intersects(|p, boxes| {
                let id = chunks[p.chunk().0.y.cast_unsigned() as usize]
                    .get(p.local());
                if id != BlockId::AIR {
                    boxes.push(voxelith_core::ShapeBox::FULL.to_aabb(p));
                }
            }));
        }
    }

    /// A world without land starts at the origin, on the water instead of below it.
    #[test]
    fn spawn_falls_back_to_origin() {
        let mut grove = Grove::load();
        grove.surface.y = voxelith_core::SEA_LEVEL - 5;
        let world = grove.world(1);
        let water = f64::from(voxelith_core::SEA_LEVEL);
        assert_eq!(world.spawn_point(), DVec3::new(0.5, water, 0.5));
    }
}
