use glam::{DVec3, IVec2, IVec3};
use voxelith_core::{BlockId, BlockPos, CHUNK_SIZE, WORLD_HEIGHT};

use crate::Generator;

impl Generator {
    /// Share the first deterministic search across concurrent joins and respawns.
    pub fn spawn_point(&self) -> DVec3 {
        *self.spawn.get_or_init(|| self.find_spawn())
    }

    /// Follow a square spiral clipped to the search radius and the world border.
    fn find_spawn(&self) -> DVec3 {
        const STEP: i32 = 16;
        const RADIUS: i32 = 2048;
        if let Some(feet) = self.spawn_at(IVec2::ZERO) {
            return feet;
        }
        for ring in 1..=self.rules().border.0.min(RADIUS) / STEP {
            // Start one step east of the previous ring's last point.
            let mut p = IVec2::new(ring, 1 - ring) * STEP;
            for dir in [IVec2::Y, IVec2::NEG_X, IVec2::NEG_Y, IVec2::X] {
                for _ in 0..2 * ring {
                    if p.length_squared() <= RADIUS * RADIUS
                        && let Some(feet) = self.spawn_at(p)
                    {
                        return feet;
                    }
                    p += dir * STEP;
                }
            }
        }
        DVec3::new(0.5, f64::from(self.surface_height(0, 0) + 1), 0.5)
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
