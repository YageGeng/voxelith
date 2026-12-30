//! Read the land in which a cave may run, and find out how much rock is around each piece.
use std::sync::Arc;

use glam::{DVec2, IVec2};
use voxelith_core::{BlockPos, CHUNK_SIZE};

use super::{
    Planner,
    grid::Grid,
    shapes::{Dig, Hall},
};
use crate::{
    Generator,
    area::IRect,
    column::{ColumnPass, ColumnTerrain, Tile},
};

/// How high the hollows of one tile may reach, line by line.
struct Limits {
    /// Where the rock below the ground is thick enough, also a little to the side.
    roof: Box<[i32]>,
    /// The same below everything that holds water.
    wet: Box<[i32]>,
}

/// The bare land of one square, of which only those tiles take shape that some piece comes near.
/// Nothing else about a plan takes as long.
pub(super) struct Rock<'a> {
    world: &'a Generator,
    // Every line asks for the same few tiles, so the shared cache is not asked again.
    lands: Grid<Arc<ColumnTerrain>>,
    limits: Grid<Limits>,
}

impl<'a> Rock<'a> {
    /// The rock between a cave and the ground. Neither roots nor old cellars get through.
    pub(super) const ROOF: i32 = 6;
    /// So far to the side there is as much rock as above.
    const ASIDE: i32 = 2;
    /// The rock between a cave and anything wet, in every direction. The ring around the square
    /// is as wide.
    const SEAL: i32 = 8;

    /// Start without any land of a square.
    pub(super) fn new(
        world: &'a Generator,
        square: IVec2,
        spacing: i32,
    ) -> Self {
        const { assert!(Self::SEAL <= Tile::SIZE) };
        Self {
            world,
            lands: Grid::new(square, spacing),
            limits: Grid::new(square, spacing),
        }
    }

    /// Borrow the land around a line, along with the number of the line in it.
    fn land(&mut self, p: IVec2) -> (&ColumnTerrain, usize) {
        let (tile, index) = Tile::of(p);
        let land = self.lands.slot(tile);
        (land.get_or_insert_with(|| self.world.tile(tile)), index)
    }

    /// Find the highest block of the natural ground.
    pub(super) fn natural(&mut self, p: IVec2) -> i32 {
        let (land, index) = self.land(p);
        land.surface(index).y
    }

    /// Read something off a line without its surroundings, for those who only look around.
    fn glance<T>(
        &self,
        p: IVec2,
        read: impl Fn(&ColumnTerrain, usize) -> T,
    ) -> T {
        let (tile, index) = Tile::of(p);
        if let Some(land) = self.lands.get(tile) {
            return read(land, index);
        }
        let column = BlockPos::level(p).column();
        let line = IRect { min: p, max: p };
        read(&ColumnPass::new(self.world, column).build_part(line), 0)
    }

    /// Find the highest block of the natural ground, if nobody digs around here yet.
    pub(super) fn glimpse(&self, p: IVec2) -> i32 {
        self.glance(p, |land, index| land.surface(index).y)
    }

    /// Tell whether a line neither holds water nor may ever hold any.
    pub(super) fn is_dry(&self, p: IVec2) -> bool {
        self.glance(p, |land, index| land.wet_bed(self.world, index).is_none())
    }

    /// Work out once per tile how high a cave may reach below its ground.
    fn limits(&mut self, tile: Tile) -> &Limits {
        if self.limits.get(tile).is_none() {
            let world = self.world;
            let roof = self.lowest(tile, Self::ASIDE, |land, index| {
                land.surface(index).y + 1 - Self::ROOF
            });
            let wet = self.lowest(tile, Self::SEAL, |land, index| {
                let bed = land.wet_bed(world, index);
                bed.map_or(i32::MAX, |bed| bed + 1 - Self::SEAL)
            });
            *self.limits.slot(tile) = Some(Limits { roof, wet });
        }
        self.limits.get(tile).expect("measured tile")
    }

    /// Find the lowest height around each line of a tile, up to so far away on both axes.
    fn lowest(
        &mut self,
        tile: Tile,
        reach: i32,
        height: impl Fn(&ColumnTerrain, usize) -> i32,
    ) -> Box<[i32]> {
        let area = tile.area();
        let edge = IRect {
            min: area.min - reach,
            max: area.max + reach,
        };
        let heights: Vec<_> = edge
            .cells()
            .map(|p| {
                let (land, index) = self.land(p);
                height(land, index)
            })
            .collect();
        // The least of a square is the least of its rows, so each axis slides on its own. Both
        // times the axes trade places.
        let width = (edge.max.x - edge.min.x + 1).cast_unsigned() as usize;
        let window = 2 * reach.cast_unsigned() as usize + 1;
        let slide = |cells: &[i32]| -> Vec<i32> {
            let first = 0..=width - window;
            let across = first.flat_map(|x| {
                let rows = cells.chunks(width);
                rows.filter_map(move |row| row.get(x..x + window))
            });
            across
                .filter_map(|near| near.iter().copied().min())
                .collect()
        };
        slide(&slide(&heights)).into()
    }
}

impl Planner<'_> {
    /// The least rock above the inner end of a mouth.
    pub(super) const LIP: i32 = 3;
    /// The rock below the deepest hall.
    const BOTTOM: i32 = 8;

    /// Tell whether a piece leaves enough rock on all sides and touches nothing but its joints
    /// with the system so far. Around a mouth, less rock is enough above.
    ///
    /// Most pieces fail, so whatever needs the land of more columns comes last.
    pub(super) fn fits(
        &mut self,
        dig: &Dig,
        joints: &[Hall],
        mouth: Option<DVec2>,
    ) -> bool {
        // The outermost columns of the square, whose first and last blocks are not in the area.
        let inner = IRect {
            min: self.area.min - 1 + CHUNK_SIZE,
            max: self.area.max + 1 - CHUNK_SIZE,
        };
        let apart = dig.iter().all(|(p, it)| {
            let inside = if it.open { inner } else { self.area };
            inside.contains(p)
                && (joints.iter().any(|joint| joint.holds(p))
                    || self.dug.is_apart(p, it))
        });
        if !apart {
            return false;
        }
        let covered = dig.iter().all(|(p, it)| {
            let ground = self.rock.natural(p) + 1;
            let deepest = Self::BOTTOM.max(ground - self.rules.depth);
            // An undercut would open a window in the wall, or take the floor away.
            let around = it.start - Self::LIP..it.end + Self::LIP;
            let (land, index) = self.rock.land(p);
            it.start >= deepest
                && (it.open || it.end <= ground - Self::LIP)
                && !land.has_gap(index, around)
        });
        covered
            && dig.iter().all(|(p, it)| {
                let (tile, index) = Tile::of(p);
                let limits = self.rock.limits(tile);
                let below = |limits: &[i32]| {
                    it.end <= *limits.get(index).expect("local line")
                };
                let near = mouth.is_some_and(|mouth| {
                    p.as_dvec2().distance(mouth) <= Self::OPENING
                });
                below(&limits.wet) && (it.open || near || below(&limits.roof))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Bundled;

    /// The limits of a tile are the lowest ones of all lines around, across every seam.
    #[test]
    fn limits_look_at_every_line_around() {
        let pack = Bundled::load();
        let world = pack.world(1);
        let mut rock = Rock::new(&world, IVec2::ZERO, 8);
        // Any height does, as long as the least one is not always at the same place.
        let height = |p: IVec2| (p.x * 37 + p.y * 101) % 89;
        for tile in [IVec2::ZERO, IVec2::new(3, 4), IVec2::new(31, 31)] {
            let tile = Tile(tile);
            for reach in [Rock::ASIDE, Rock::SEAL] {
                let mut lines = IRect {
                    min: tile.area().min - reach,
                    max: tile.area().max + reach,
                }
                .cells();
                let next = std::cell::RefCell::new(&mut lines);
                let lowest = rock.lowest(tile, reach, |_, _| {
                    height(next.borrow_mut().next().expect("another line"))
                });
                for (p, &low) in tile.area().cells().zip(&lowest) {
                    let around = IRect {
                        min: p - reach,
                        max: p + reach,
                    };
                    let expected = around.cells().map(height).min();
                    assert_eq!(Some(low), expected, "{p} within {reach}");
                }
                assert_eq!(lowest.len(), 64);
            }
        }
    }
}
