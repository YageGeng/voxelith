//! Hang and stand dripstone in the caves, and lay crusts on their floors.
use std::collections::HashSet;

use glam::{IVec2, IVec3, Vec3Swizzles};
use voxelith_core::{BlockId, BlockPos, CHUNK_SIZE, COLUMN_CELLS};

use super::{Cave, Hollow};
use crate::{
    WorldSeed,
    column::{ColumnCells, ColumnPass},
    config::{Caves, Dripstone},
    seed::{Field3, PositionSeed},
};

impl Dripstone {
    /// Whoever walks below a stalactite keeps this much air.
    const CLEAR: i32 = 3;
    const LONGEST: u64 = 5;

    /// Draw how long a piece gets where there is this much room, most of them short.
    fn length(draw: &PositionSeed, room: i32) -> i32 {
        let hash = draw.hash(WorldSeed::DRIPSTONE_SIZE);
        let [a, b] = [hash % Self::LONGEST, (hash >> 32) % Self::LONGEST];
        (1 + a.min(b) as i32).min(room)
    }

    /// Pick a piece by its distance from the tip.
    fn piece([base, middle, tip]: [BlockId; 3], from_tip: i32) -> BlockId {
        match from_tip {
            0 => tip,
            1 => middle,
            _ => base,
        }
    }
}

/// Decides what grows in the hollows of one column.
struct Dresser<'a> {
    pass: &'a ColumnPass<'a>,
    cave: &'a Cave,
    /// Where feet stand on the ways for walking, or right beside them. Nothing gets in the way
    /// of anybody there.
    ways: HashSet<IVec3>,
}

impl ColumnPass<'_> {
    /// Dress this column's share of a cave before anything grows on the ground above.
    pub(crate) fn dress_cave(&self, cells: &mut ColumnCells) {
        let column = self.origin / CHUNK_SIZE;
        let Some((rules, noise)) = &self.world.rules().caves else {
            return;
        };
        let Some(cave) = self.world.cave(column) else {
            return;
        };
        let hollows = cave.hollows(column);
        if hollows.is_empty() {
            return;
        }
        let around = |at: &BlockPos| {
            let at = at.0;
            (0..9).map(move |i| at + IVec3::new(i % 3 - 1, 0, i / 3 - 1))
        };
        let ways = cave.ways.iter().flatten().flat_map(around);
        let dresser = Dresser {
            pass: self,
            cave: &cave,
            ways: ways.filter(|&at| BlockPos(at).column() == column).collect(),
        };
        for &(index, hollow) in hollows.iter().filter(|(_, it)| !it.open) {
            let index = usize::from(index);
            dresser.drip(rules, noise, index, hollow, cells);
            dresser.crust(rules, noise, index, hollow, cells);
        }
    }
}

impl Dresser<'_> {
    /// Dripstone and crust come in groups of about this size.
    const GROUPS: f64 = 11.;

    /// Tell how rich a place is in something, from nothing up to twice the average.
    fn richness(noise: &Field3, p: IVec3, layer: f64) -> f64 {
        let q = p.as_dvec3() / Self::GROUPS;
        (1. + 2.5 * noise.sample(q.x, q.y + layer, q.z)).clamp(0., 2.)
    }

    /// Let stalactites and stalagmites grow towards each other.
    fn drip(
        &self,
        rules: &Caves,
        noise: &Field3,
        index: usize,
        hollow: Hollow,
        cells: &mut ColumnCells,
    ) {
        let Some(dripstone) = &rules.dripstone else {
            return;
        };
        let cell = |y: i32| y.cast_unsigned() as usize * COLUMN_CELLS + index;
        let p = self.pass.position(index);
        let ceiling = p.extend(hollow.end).xzy();
        let share = f64::from(dripstone.share(cells.at(cell(hollow.end))));
        // The floor can be lower here than right beside it, where somebody walks.
        let mut feet = (hollow.start - 1..hollow.end).rev();
        let way = feet.find(|&y| self.ways.contains(&p.extend(y).xzy()));
        let height = hollow.end - way.unwrap_or(hollow.start).max(hollow.start);
        // Most rocks have hardly any, so ask them before the noise.
        if share <= 0. || height <= Dripstone::CLEAR {
            return;
        }
        let share = share * Self::richness(noise, ceiling, 0.);
        let seed = &self.pass.world.rules().seed;
        let mut room = height - Dripstone::CLEAR;
        let draw = seed.at(p, hollow.end);
        if draw.unit(WorldSeed::DRIPSTONE) < share {
            let length = Dripstone::length(&draw, room);
            let end = hollow.end;
            for (from_tip, y) in (end - length..end).enumerate() {
                if cells.at(cell(y)) == BlockId::AIR {
                    let block =
                        Dripstone::piece(dripstone.stalactite, from_tip as i32);
                    cells.put(cell(y), block);
                }
            }
            room -= length;
        }
        let floor = cells.at(cell(hollow.start - 1));
        let draw = seed.at(p, hollow.start);
        // Two of them grow below three drops.
        if room > 0
            && way.is_none()
            && dripstone.share(floor) > 0.
            && cells.at(cell(hollow.start)) == BlockId::AIR
            && draw.unit(WorldSeed::DRIPSTONE) < share * 0.6
        {
            let length = Dripstone::length(&draw, room);
            for n in 0..length {
                let block =
                    Dripstone::piece(dripstone.stalagmite, length - 1 - n);
                cells.put(cell(hollow.start + n), block);
            }
        }
    }

    /// Lay a crust on dry ground, above all at the foot of the walls.
    fn crust(
        &self,
        rules: &Caves,
        noise: &Field3,
        index: usize,
        hollow: Hollow,
        cells: &mut ColumnCells,
    ) {
        /// So much less of the open floor has any.
        const OPEN: f64 = 0.2;
        let Some(crust) = rules.crust else {
            return;
        };
        let cell = hollow.start.cast_unsigned() as usize * COLUMN_CELLS + index;
        if cells.at(cell) != BlockId::AIR {
            return;
        }
        let p = self.pass.position(index);
        let feet = p.extend(hollow.start).xzy();
        let walled = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y]
            .map(|side| !self.cave.is_hollow(feet + side.extend(0).xzy()));
        let part = if walled.contains(&true) { 1. } else { OPEN };
        let chance =
            f64::from(crust.chance) * part * Self::richness(noise, feet, 100.);
        let draw = self.pass.world.rules().seed.at(p, hollow.start);
        if draw.unit(WorldSeed::CRUST) < chance {
            cells.put(cell, crust.block);
        }
    }
}
