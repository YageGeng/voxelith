//! Let a few blocks of a mineral stick out of dry ground, before ground cover grows.
use glam::IVec2;
use voxelith_core::{BlockId, CHUNK_SIZE, LocalIndex};

use crate::{
    WorldSeed,
    column::{ColumnCells, ColumnPass, Surface, SurfaceSite},
    config::MineralOutcrop,
};

impl MineralOutcrop<BlockId> {
    /// The blocks in the order in which an outcrop grows: the line that each one belongs to,
    /// the first being the middle, and its height above the ground.
    ///
    /// Each line starts in the ground, so that nothing just lies on top of it.
    const CELLS: [(usize, usize); 8] = [
        (0, 0),
        (0, 1),
        (1, 0),
        (1, 1),
        (0, 2),
        (2, 0),
        (2, 1),
        (3, 0),
    ];
    /// The same for a crust, which lies on the ground.
    const CRUST: [(usize, usize); 4] = [(0, 1), (1, 1), (2, 1), (3, 1)];

    /// List the blocks of the largest outcrop.
    pub(crate) fn cells(crust: bool) -> &'static [(usize, usize)] {
        if crust { &Self::CRUST } else { &Self::CELLS }
    }

    /// Check the climate and keep away from water and beaches.
    fn suits(&self, s: &Surface) -> bool {
        s.rainfall <= self.max_rain
            && s.temperature >= self.min_temp
            && s.water_depth() <= 0
            && !s.is_beach()
    }
}

impl ColumnPass<'_> {
    /// Let all minerals out, the first ones first.
    pub(crate) fn crop_out(
        &self,
        surfaces: &[Surface],
        cells: &mut ColumnCells,
    ) {
        for (index, rule) in (0..).zip(&self.world.rules().layers.outcrops) {
            self.crop_out_mineral(rule, index, surfaces, cells);
        }
    }

    /// Place each outcrop as a whole, or not at all where anything is in its way.
    fn crop_out_mineral(
        &self,
        rule: &MineralOutcrop<BlockId>,
        index: u32,
        surfaces: &[Surface],
        cells: &mut ColumnCells,
    ) {
        let rules = self.world.rules();
        let jitter = WorldSeed::OUTCROP_JITTER.map(|channel| channel + index);
        for (p, _) in self.jittered_sites(rule.spacing, jitter) {
            let draw = rules.seed.at(p, 0);
            if draw.unit(WorldSeed::OUTCROP_DRAW + index) >= rule.chance {
                continue;
            }
            // Neighbouring columns never have to know about it.
            let middle = (p - self.origin)
                .clamp(IVec2::ONE, IVec2::splat(CHUNK_SIZE - 2));
            let size = draw.between(
                WorldSeed::OUTCROP_SIZE + index,
                rule.size.map(i32::from),
            );
            let shape = MineralOutcrop::cells(rule.crust);
            let parts = shape.iter().take(size.cast_unsigned() as usize);
            let mut sides = [IVec2::X, IVec2::Y, IVec2::NEG_X, IVec2::NEG_Y];
            let turn =
                draw.hash(WorldSeed::OUTCROP_TURN + index) % sides.len() as u64;
            sides.rotate_left(turn as usize);
            let [first, second, third, _] = sides;
            let lines = [IVec2::ZERO, first, second, third].map(|way| {
                let at = middle + way;
                let index = LocalIndex::column_index(
                    at.x.cast_unsigned() as u8,
                    at.y.cast_unsigned() as u8,
                );
                SurfaceSite::new(surfaces.get(index)?, index)
            });
            let [Some(center), ..] = &lines else {
                continue;
            };
            // The terrain is missing beyond the border, and a cliff would tear it apart.
            let whole = parts.clone().all(|&(line, height)| {
                lines
                    .get(line)
                    .and_then(Option::as_ref)
                    .is_some_and(|site| {
                        rule.suits(site.surface)
                            && site.surface.y.abs_diff(center.surface.y) <= 1
                            && cells.at(site.ground) != BlockId::AIR
                            && site.vacant(cells)
                            && cells.at(site.above(height.max(1)))
                                == BlockId::AIR
                    })
            });
            if !whole {
                continue;
            }
            for &(line, height) in parts {
                if let Some(Some(site)) = lines.get(line) {
                    cells.put(site.above(height), rule.block);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Grove;
    use voxelith_core::ColumnPos;
    use voxelith_core::{CELL_COUNT, CHUNK_LAYERS, SEA_LEVEL};

    /// Outcrops take whole places on dry ground and leave everything else as it was.
    #[test]
    fn outcrops_need_dry_ground_and_displace_nothing() {
        for rule in &Grove::load().pack.config.layers.outcrops {
            Grove::crop_out(*rule);
        }
    }

    impl Grove {
        /// Let one mineral out in many climates and compare the land with one that has none.
        fn crop_out(mut rule: MineralOutcrop<BlockId>) {
            let mut grove = Self::load();
            let mineral = rule.block;
            (rule.spacing, rule.chance) = (8, 1.);
            (rule.min_temp, rule.max_rain) = (-10., 0.25);
            let grass = grove.pack.config.vegetation.clone();
            grove.surface.forest = 0.;
            let sea = SEA_LEVEL;
            for (rain, temperature, y, seaside, expected) in [
                (0.25, 30., sea + 6, false, true),
                (0.1, -10., sea + 6, false, true),
                // The top of the outcrop belongs to the next chunk.
                (0.1, 10., sea + CHUNK_SIZE - 1, false, true),
                (0.251, 30., sea + 6, false, false),
                (0.1, -10.1, sea + 6, false, false),
                (0.1, 30., sea + 1, true, false),
                (0.1, 30., sea + 2, true, true),
                (0.1, 30., sea - 2, false, false),
            ] {
                let surface = &mut grove.surface;
                (surface.rainfall, surface.temperature) = (rain, temperature);
                (surface.y, surface.seaside) = (y, seaside);
                // Without the ground cover every other change shows.
                for cover in [true, false] {
                    grove.pack.config.vegetation.communities = if cover {
                        grass.communities.clone()
                    } else {
                        Box::default()
                    };
                    grove.pack.config.layers.outcrops = [rule].into();
                    let world = grove.world(3);
                    let repeat = grove.world(3);
                    grove.pack.config.layers.outcrops = Box::default();
                    let bare = grove.world(3);
                    let mut found = 0;
                    for column in
                        [ColumnPos(IVec2::NEG_ONE), ColumnPos(IVec2::ZERO)]
                    {
                        let after = world.generate_column(column);
                        assert!(after == repeat.generate_column(column));
                        let before = bare.generate_column(column);
                        for cell in 0..CELL_COUNT * CHUNK_LAYERS as usize {
                            let [new, old] = [&after, &before].map(|chunks| {
                                let index =
                                    LocalIndex((cell % CELL_COUNT) as u16);
                                chunks[cell / CELL_COUNT].cell(index)
                            });
                            if new == old {
                                continue;
                            }
                            found += 1;
                            let (_, dy, _) =
                                LocalIndex((cell % CELL_COUNT) as u16).xyz();
                            let height = (cell / CELL_COUNT) as i32
                                * CHUNK_SIZE
                                + i32::from(dy);
                            if cover && new != mineral.into() {
                                // Nothing grows above an outcrop any more.
                                assert_eq!(new, BlockId::AIR.into());
                                assert!(height > y);
                                continue;
                            }
                            assert_eq!(new, mineral.into());
                            assert!((y..=y + 2).contains(&height), "{height}");
                            assert!(!rule.crust || height == y + 1, "{height}");
                            let free = old == BlockId::AIR.into();
                            assert!(cover || free == (height > y));
                        }
                    }
                    assert_eq!(found > 0, expected, "{rain} {temperature} {y}");
                }
            }
        }
    }

    /// An outcrop has between the fewest and the most blocks, and each stands on another.
    #[test]
    fn outcrops_grow_out_of_the_ground() {
        assert!(MineralOutcrop::CRUST.iter().all(|(_, height)| *height == 1));
        for count in 1..=MineralOutcrop::CELLS.len() {
            let cells = &MineralOutcrop::CELLS[..count];
            for &(line, height) in cells {
                assert!(height == 0 || cells.contains(&(line, height - 1)));
            }
        }
    }
}
