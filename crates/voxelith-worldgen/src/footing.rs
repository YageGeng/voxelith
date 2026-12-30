//! Find out whether the land can carry a building.
use std::ops::RangeInclusive;

use glam::Vec3Swizzles;
use voxelith_core::{BlockPos, CHUNK_SIZE};

use crate::{Generator, area::IRect, column::Surface};

/// What a building asks of the land that it stands on.
pub(crate) struct Footing {
    /// The most that the ground may rise from one end to the other.
    pub rise: i32,
    /// The deepest water in which it may stand.
    pub depth: i32,
    /// No tree may stand nearer than this, not even beside the building.
    pub clearing: i32,
}

/// The lowest and the highest ground so far.
struct Heights([i32; 2]);

impl Heights {
    /// Start without any ground.
    const NONE: Self = Self([i32::MAX, i32::MIN]);

    /// Add the ground of one place, and tell whether all of it still lies this close together.
    fn add(&mut self, y: i32, rise: i32) -> bool {
        let Self([low, high]) = self;
        (*low, *high) = ((*low).min(y), (*high).max(y));
        *high - *low <= rise
    }
}

impl Footing {
    /// Check all of the land below a building, and return the heights of its ground.
    ///
    /// Everything comes from the seed and the bare terrain, so all columns agree about it.
    pub(crate) fn find(
        &self,
        world: &Generator,
        area: IRect,
    ) -> Option<RangeInclusive<i32>> {
        let around = area.grown(self.clearing);
        let border = world.rules().border;
        let mut corners = [around.min, around.max].into_iter();
        if !corners.all(|p| border.contains_block(BlockPos(p.extend(0).xzy())))
            || !self.is_promising(world, area)
        {
            return None;
        }
        self.inspect(world, area)
    }

    /// Look at the finished ground and at the trees on it.
    fn inspect(
        &self,
        world: &Generator,
        area: IRect,
    ) -> Option<RangeInclusive<i32>> {
        let around = area.grown(self.clearing);
        let mut heights = Heights::NONE;
        for column in around.columns() {
            let sites = world.terrain(column);
            let mut roots = sites.roots.iter();
            if roots.any(|root| around.contains(root.pos.xz())) {
                return None;
            }
            for (_, index) in area.cells_in(column * CHUNK_SIZE) {
                let surface = sites.surfaces().get(index)?;
                // Walls would stand in the mouth of a cave.
                if surface.sunk > 0
                    || surface.water_depth() > self.depth
                    || !heights.add(surface.y, self.rise)
                {
                    return None;
                }
            }
        }
        let Heights([low, high]) = heights;
        Some(low..=high)
    }

    /// Rule out most bad land by its shape alone. The rest of the terrain may have to wait
    /// until somebody has laid out a whole cave.
    ///
    /// This never refuses what [`Self::inspect`] would accept.
    fn is_promising(&self, world: &Generator, area: IRect) -> bool {
        let mut heights = Heights::NONE;
        // Nobody has carved the pools here yet. They never even out the land, because their
        // banks are as high as the ground was before.
        let mut suits = |surface: &Surface| {
            surface.water_depth() <= self.depth
                && heights.add(surface.y, self.rise)
        };
        area.columns().all(|column| {
            let relief = world.relief(column);
            let mut cells = area.cells_in(column * CHUNK_SIZE);
            cells.all(|(_, index)| suits(relief.surface(index)))
        })
    }
}

#[cfg(test)]
mod tests {
    use glam::IVec2;

    use super::*;
    use crate::tests::Bundled;

    /// The first look at the shape of the land spares a lot of work, but it never refuses a
    /// place where a building could stand, not even beside a pool.
    #[test]
    fn the_first_look_refuses_only_bad_land() {
        let mut pack = Bundled::load();
        // Trees and caves only refuse more, and wetlands have the pools.
        pack.config.trees.species.clear();
        pack.config.caves = None;
        pack.config.land_cover = 1.;
        // Between those two the ground of the pools rises and falls a little.
        let forms = &mut pack.config.landforms;
        forms.retain(|it| ["wetland", "flatlands"].contains(&&*it.code));
        let [mut good, mut bad, mut pools] = [0; 3];
        for seed in 1..=2 {
            let world = pack.world(seed);
            for p in IRect::at(IVec2::ZERO).grown(60).cells() {
                let area = IRect::at(p * 9).grown(3);
                for (rise, depth) in [(0, 0), (1, 0), (0, 2), (1, 2)] {
                    let footing = Footing {
                        rise,
                        depth,
                        clearing: 0,
                    };
                    if footing.inspect(&world, area).is_none() {
                        bad += u32::from(!footing.is_promising(&world, area));
                        continue;
                    }
                    good += 1;
                    assert!(footing.is_promising(&world, area), "{area:?}");
                    let mut depths = area.cells().map(|p| {
                        let pos = BlockPos(p.extend(0).xzy());
                        let sites = world.terrain(pos.column());
                        sites.surfaces()[pos.local().column()].pool_depth
                    });
                    pools += u32::from(depths.any(|depth| depth > 0));
                }
            }
        }
        assert!(
            good > 100 && bad > 100 && pools > 20,
            "{good} {bad} {pools}"
        );
    }
}
