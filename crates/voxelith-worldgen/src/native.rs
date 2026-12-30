//! Keep what nature itself has put into a column, for those who must not wait for it.
use std::sync::Arc;

use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, BlockPos, COLUMN_CELLS, ColumnPos};

use crate::{Cave, Generator, area::IRect, column::Gap, trees::TreeRoot};

/// The land, the cave and the trees of one column as they were when the world was new.
///
/// The caches of the generator forget what nobody has asked for lately, and planning a cave
/// once more takes longer than a tick. Whoever keeps a column in use keeps this along with it.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""))]
pub struct Native {
    /// The system of the whole square around, wherever it runs.
    #[builder(default)]
    cave: Option<Arc<Cave>>,
    /// All trees with a share in the column, also those that stand in another one.
    pub(crate) roots: Box<[TreeRoot]>,
    /// The highest block of the ground on each line, and that of the water above it.
    tops: Box<[(i16, i16)]>,
    /// The holes below the ground.
    gaps: Arc<[Gap]>,
}

impl Native {
    /// Tell whether a cell of this column belonged to a cave.
    pub fn is_cave(&self, pos: BlockPos) -> bool {
        self.cave.as_ref().is_some_and(|it| it.contains(pos.0))
    }

    /// Name what was in a cell before anything grew there. Rock stands for any kind of ground.
    pub(crate) fn ground(&self, world: &Generator, pos: BlockPos) -> BlockId {
        let rules = world.rules();
        let (index, y) = (pos.local().column(), pos.0.y);
        let &(ground, water) = self.tops.get(index).expect("horizontal cell");
        if y <= ground.into() {
            match Gap::find(&self.gaps, index, y) {
                None => rules.strata.base_rock,
                Some(gap) if gap.is_flooded(y) => rules.layers.fresh_water,
                Some(_) => BlockId::AIR,
            }
        } else if y <= water.into() {
            rules.layers.fresh_water
        } else {
            BlockId::AIR
        }
    }
}

impl Generator {
    /// Collect what a column in use has to know. This can take as long as a whole cave.
    ///
    /// Beyond the border there is only air, where the numbers may not have room for a square.
    pub fn native(&self, column: ColumnPos) -> Arc<Native> {
        if !self.rules().border.contains_column(column) {
            let native = Native::builder().roots(Box::default());
            let tops = vec![(-1, -1); COLUMN_CELLS].into();
            return Arc::new(native.tops(tops).gaps(Arc::default()).build());
        }
        let area = IRect::column(column);
        let terrain = self.column(column);
        let surfaces = self.terrain(column);
        let tops = surfaces.surfaces().iter().map(|surface| {
            let water = surface.y + surface.water_depth();
            (surface.y as i16, water as i16)
        });
        let native = Native::builder()
            .cave(self.cave(column))
            .roots(self.roots_near(area).into())
            .tops(tops.collect())
            .gaps(terrain.gaps())
            .build();
        Arc::new(native)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Bundled;
    use glam::IVec2;

    /// Whoever keeps a column keeps its cave for everybody, however many others come between.
    #[test]
    fn a_kept_cave_is_planned_once() {
        let mut world = Bundled::load().world(3);
        world.caves = crate::LruCache::new(4);
        let squares: Vec<_> = IRect::at(IVec2::ZERO).grown(3).cells().collect();
        let columns = squares.iter().map(|it| ColumnPos(it * 8));
        let kept: Vec<_> =
            columns.clone().map(|column| world.native(column)).collect();
        let mut caves = 0;
        for (column, native) in columns.zip(&kept) {
            let again = world.cave(column);
            assert_eq!(again.is_some(), native.cave.is_some());
            if let Some((again, cave)) = again.zip(native.cave.as_ref()) {
                assert!(Arc::ptr_eq(&again, cave), "{column}");
                caves += 1;
            }
        }
        assert!(caves > 8, "{caves}");
    }

    /// Nobody can ask for land so far away that its numbers have no room, and there is only
    /// air.
    #[test]
    fn nothing_is_known_beyond_the_border() {
        let world = Bundled::load().world(1);
        for column in [
            ColumnPos(IVec2::MAX),
            ColumnPos(IVec2::MIN),
            ColumnPos::new(1_000_000, 0),
        ] {
            world.plan_cave(column);
            let native = world.native(column);
            let pos = BlockPos(glam::IVec3::new(5, 0, 5));
            assert!(!native.is_cave(pos) && native.roots.is_empty());
            assert_eq!(native.ground(&world, pos), BlockId::AIR);
        }
    }
}
