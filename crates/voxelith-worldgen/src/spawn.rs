use glam::{DVec3, IVec2, IVec3};
use voxelith_core::{BlockId, BlockPos, CHUNK_SIZE, WORLD_HEIGHT};

use crate::Generator;

impl Generator {
    /// Share the first deterministic search across concurrent joins and respawns.
    pub fn spawn_point(&self) -> DVec3 {
        *self.spawn.get_or_init(|| self.find_spawn())
    }

    /// Walk outwards in square rings, clipped to the radius and the world border.
    fn find_spawn(&self) -> DVec3 {
        const STEP: i32 = 16;
        const RADIUS: i32 = 2048;
        let rings = self.rules().border.0.min(RADIUS) / STEP;
        (0..=rings)
            .flat_map(Self::ring)
            .map(|cell| cell * STEP)
            .filter(|p| p.length_squared() <= RADIUS * RADIUS)
            .find_map(|p| self.spawn_at(p))
            .unwrap_or_else(|| {
                let y = self.surface_height(0, 0) + 1;
                DVec3::new(0.5, f64::from(y), 0.5)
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

    /// Reject submerged terrain before paying for a fully decorated column.
    fn spawn_at(&self, p: IVec2) -> Option<DVec3> {
        let y = self.surface_height(p.x, p.y);
        if y <= voxelith_core::SEA_LEVEL || y + 2 >= WORLD_HEIGHT {
            return None;
        }
        let chunks =
            self.generate_column(p.div_euclid(IVec2::splat(CHUNK_SIZE)));
        let block = |height| {
            let pos = BlockPos(IVec3::new(p.x, height, p.y));
            chunks
                .get(pos.chunk().0.y.cast_unsigned() as usize)
                .expect("spawn within world height")
                .get(pos.local())
        };
        let ground = block(y);
        // Use the resolved pack for both ground and canopy exclusions.
        let layers = &self.rules().layers;
        // A centred 0.6 x 1.8 x 0.6 body intersects exactly the two cells above ground.
        if [
            BlockId::AIR,
            layers.fresh_water,
            layers.salt_water,
            layers.ice,
        ]
        .contains(&ground)
            || self
                .rules()
                .trees
                .species
                .iter()
                .any(|s| ground == s.leaves)
            || block(y + 1) != BlockId::AIR
            || block(y + 2) != BlockId::AIR
        {
            return None;
        }
        Some(IVec3::new(p.x, y + 1, p.y).as_dvec3() + DVec3::new(0.5, 0.0, 0.5))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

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
}
