use glam::IVec2;
use voxelith_core::{BlockId, CHUNK_SIZE};

use crate::{
    GenDirection, RockGroup, RockStrata, Stratum, WorldSeed, seed::Field2,
};

impl RockStrata {
    /// Bind each bed to its own noise field once, preserving pack order.
    pub(crate) fn seeded(
        self,
        seed: WorldSeed,
    ) -> RockStrata<(Stratum, Field2)> {
        RockStrata {
            base_rock: self.base_rock,
            groups: self.groups,
            beds: self
                .beds
                .into_iter()
                .enumerate()
                .map(|(i, rule)| {
                    (rule, Field2::new(&seed, WorldSeed::STRATA + i as u32))
                })
                .collect(),
        }
    }
}

impl RockStrata<(Stratum, Field2)> {
    /// Tell rock from everything that covers it.
    pub(crate) fn has(&self, block: BlockId) -> bool {
        block == self.base_rock
            || self.beds.iter().any(|(rule, _)| rule.block == block)
    }

    /// Share exact boundary samples with adjacent columns for long-wavelength beds.
    pub(crate) fn sample(
        &self,
        origin: IVec2,
    ) -> RockStrata<(&Stratum, [f32; 4])> {
        let corners = [IVec2::ZERO, IVec2::X, IVec2::Y, IVec2::ONE]
            .map(|delta| (origin + delta * CHUNK_SIZE).as_dvec2());
        let beds = self
            .beds
            .iter()
            .map(|(rule, field)| {
                let noise = corners.map(|point| {
                    let p = point / f64::from(rule.wavelength);
                    (0.5 + 0.5 * field.sample(p.x, p.y)) as f32
                });
                (rule, noise)
            })
            .collect();
        RockStrata {
            base_rock: self.base_rock,
            groups: self.groups,
            beds,
        }
    }
}

impl RockStrata<(&Stratum, [f32; 4])> {
    const SEDIMENT_LOSS_PER_BLOCK: f32 = 0.5;
    const MIN_THICKNESS: f32 = 2.;

    /// Spend group budgets in pack order, keeping independent directional cursors.
    pub(crate) fn apply(&self, pos: IVec2, surface: i32, line: &mut [BlockId]) {
        let mut top = (surface + 1).cast_unsigned() as usize;
        let mut bottom = 1usize;
        let mut used = [0usize; 3];
        let weights = crate::region::RegionPos::weights(pos, CHUNK_SIZE);
        for (rule, corners) in &self.beds {
            let noise =
                corners.iter().zip(weights).map(|(n, w)| n * w).sum::<f32>();
            let mut thickness = (rule.amplitude * noise + rule.offset).max(0.0);
            let spent =
                used.get_mut(rule.group as usize).expect("known rock group");
            let cap = self
                .groups
                .get(rule.group as usize)
                .expect("known rock group");
            thickness = thickness.min(cap - *spent as f32);
            if rule.group == RockGroup::Sedimentary {
                thickness -= Self::SEDIMENT_LOSS_PER_BLOCK
                    * (surface - voxelith_core::SEA_LEVEL).max(0) as f32;
            }
            if thickness < Self::MIN_THICKNESS {
                continue;
            }
            // Truncate fractional cells only after applying both limits.
            #[expect(
                clippy::cast_sign_loss,
                reason = "negative thicknesses were skipped"
            )]
            let count = thickness.min(line.len() as f32) as usize;
            *spent += count;
            let range = match rule.direction {
                GenDirection::TopDown => {
                    let end = top;
                    top = top.saturating_sub(count);
                    top..end
                },
                GenDirection::BottomUp => {
                    let start = bottom;
                    bottom = (bottom + count).min(line.len());
                    start..bottom
                },
            };
            // Air gaps and earlier strata consume space but cannot be overwritten.
            for id in line.get_mut(range).expect("bounded stratum") {
                if *id == self.base_rock {
                    *id = rule.block;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{WorldSeed, tests::Bundled};
    use voxelith_core::WORLD_HEIGHT;

    struct Fixture {
        strata: RockStrata<(Stratum, Field2)>,
    }

    impl Fixture {
        /// Remove noise variation to measure exact thickness and ordering.
        fn load() -> Self {
            let mut strata = Bundled::load().config.strata;
            for rule in &mut strata.beds {
                rule.amplitude = 0.0;
                rule.offset = 6.0;
            }
            Self {
                strata: strata.seeded(WorldSeed(1)),
            }
        }
    }

    /// Both sides of a negative column seam must sample identical bed noise.
    #[test]
    fn adjacent_strata_share_corners() {
        let f = Fixture::load();
        let west = f.strata.sample(IVec2::NEG_X * CHUNK_SIZE);
        let east = f.strata.sample(IVec2::ZERO);
        for ((_, left), (_, right)) in west.beds.iter().zip(&east.beds) {
            assert_eq!([left[1], left[3]], [right[0], right[2]]);
        }
    }

    /// The second sedimentary layer must fit the remaining cap despite gaps.
    #[test]
    fn strata_only_replace_base_rock_and_respect_group_cap() {
        let mut f = Fixture::load();
        f.strata.groups[RockGroup::Sedimentary as usize] = 9.0;
        let base = f.strata.base_rock;
        let mut line = [base; WORLD_HEIGHT as usize];
        let layers = &f.strata.beds;
        line[158] = BlockId::AIR;
        line[159] = layers[6].0.block;
        f.strata
            .sample(IVec2::ZERO)
            .apply(IVec2::ZERO, 160, &mut line);
        assert_eq!(line[160], layers[0].0.block);
        assert_eq!(line[159], layers[6].0.block);
        assert_eq!(line[158], BlockId::AIR);
        assert_eq!(line[155..158], [layers[0].0.block; 3]);
        assert_eq!(line[149..155], [layers[1].0.block; 6]);
        assert_eq!(line[143..149], [layers[2].0.block; 6]);
        assert_eq!(line[140..143], [layers[3].0.block; 3]);
        assert_eq!(line[134..140], [layers[4].0.block; 6]);
        assert_eq!(line[133], base);
        assert_eq!(line[0], base);
        assert_eq!(line[1..7], [layers[5].0.block; 6]);
        assert_eq!(line[7..13], [layers[6].0.block; 6]);
        assert_eq!(line[13], base);
    }

    /// Skip beds thinner than two while leaving metamorphic thickness unchanged.
    #[test]
    fn sedimentary_thins_above_sea_level() {
        let f = Fixture::load();
        for (rise, count) in [(-10, 6), (0, 6), (4, 4), (8, 2), (9, 0)] {
            let mut line = [f.strata.base_rock; WORLD_HEIGHT as usize];
            f.strata.sample(IVec2::ZERO).apply(
                IVec2::ZERO,
                voxelith_core::SEA_LEVEL + rise,
                &mut line,
            );
            for (i, expected) in [(2, count), (3, count), (4, 6)] {
                assert_eq!(
                    line.iter()
                        .filter(|&&id| id == f.strata.beds[i].0.block)
                        .count(),
                    expected
                );
            }
        }
    }
}
