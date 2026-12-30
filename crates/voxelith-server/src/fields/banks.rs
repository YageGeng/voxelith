//! The water around farmland, seen one slice of a chunk at a time.
use bevy::math::{IVec2, IVec3, Vec3Swizzles};
use voxelith_core::{
    BlockDef, BlockId, BlockPos, CHUNK_SIZE, ChunkPos, ColumnPos, Farm,
    FarmWater, Flow, LocalIndex,
};

use crate::{ChunkMap, environment::Simulation};

/// The water around one horizontal slice of a chunk. Each bit is one of its cells, by row.
pub(super) struct Banks {
    /// The cells with fresh water no more than one, two and three cells away.
    fresh: [Rows; Farm::WATER_REACH as usize],
    salt: Rows,
    /// Outside of memory nobody knows whether there is water.
    unknown: Rows,
}

/// One bit for every cell of a horizontal slice.
type Rows = [u32; CHUNK_SIZE as usize];

impl Banks {
    /// The slice together with everything in reach.
    const WIDTH: usize = CHUNK_SIZE as usize + 2 * Farm::WATER_REACH as usize;

    /// Look at each cell in reach of a slice once.
    pub(super) fn new(
        chunks: &ChunkMap,
        center: ChunkPos,
        y: u8,
        simulation: &Simulation,
    ) -> Self {
        let wet = |id: &BlockId| simulation.water(*id) != FarmWater::Dry;
        let reach = i32::from(Farm::WATER_REACH);
        let [mut fresh, mut salt, mut unknown] = [[0_u64; Self::WIDTH]; 3];
        for side in 0..9 {
            let side = IVec2::new(side % 3 - 1, side / 3 - 1);
            let chunk = ChunkPos(center.0 + side.extend(0).xzy());
            let cells = chunks.0.get(&chunk).map(|chunk| &chunk.cells);
            if cells.is_some_and(|it| !it.storage.palette().iter().any(wet)) {
                continue;
            }
            let [columns, rows] = side.to_array().map(|side| match side {
                -1 => CHUNK_SIZE - reach..CHUNK_SIZE,
                0 => 0..CHUNK_SIZE,
                _ => 0..reach,
            });
            for z in rows {
                let row = side.y * CHUNK_SIZE + z + reach;
                let row = row.cast_unsigned() as usize;
                for x in columns.clone() {
                    let bit = 1 << (side.x * CHUNK_SIZE + x + reach);
                    let [x, z] = [x, z].map(|at| at.cast_unsigned() as u8);
                    let block =
                        cells.map(|it| it.get(LocalIndex::new(x, y, z)));
                    let rows = match block.map(|id| simulation.water(id)) {
                        None => &mut unknown,
                        Some(FarmWater::Fresh(_)) => &mut fresh,
                        Some(FarmWater::Salt) => &mut salt,
                        Some(FarmWater::Dry) => continue,
                    };
                    *rows.get_mut(row).expect("a row in reach") |= bit;
                }
            }
        }
        let reach = usize::from(Farm::WATER_REACH);
        Self {
            fresh: std::array::from_fn(|i| Self::spread(&fresh, i + 1)),
            salt: Self::spread(&salt, reach),
            unknown: Self::spread(&unknown, reach),
        }
    }

    /// Mark all cells of the slice that have a marked one within this distance.
    fn spread(marks: &[u64; Self::WIDTH], distance: usize) -> Rows {
        let reach = usize::from(Farm::WATER_REACH);
        std::array::from_fn(|z| {
            let near = z + reach - distance..=z + reach + distance;
            let near = marks.get(near).expect("rows in reach");
            let row = near.iter().fold(0, |all, row| all | row);
            (reach - distance..=reach + distance)
                .fold(0, |all, shift| all | (row >> shift) as u32)
        })
    }

    /// Find the water that this soil gets, unless a part of its surroundings is missing.
    pub(super) fn water(&self, index: LocalIndex) -> Option<FarmWater> {
        let (x, _, z) = index.xyz();
        let near = |rows: &Rows| {
            rows.get(usize::from(z))
                .is_some_and(|row| row >> x & 1 == 1)
        };
        if near(&self.salt) {
            return Some(FarmWater::Salt);
        }
        if near(&self.unknown) {
            return None;
        }
        let distance = (1..).zip(&self.fresh).find(|(_, rows)| near(rows));
        Some(distance.map_or(FarmWater::Dry, |(it, _)| FarmWater::Fresh(it)))
    }
}

impl ChunkMap {
    /// List every column with a cell of the square around this one, each of them once.
    pub(crate) fn columns_around(pos: BlockPos, reach: u8) -> Vec<ColumnPos> {
        let reach = i32::from(reach);
        let mut columns: Vec<_> = [(-1, -1), (-1, 1), (1, -1), (1, 1)]
            .map(|(x, z)| BlockPos(pos.0 + IVec3::new(x, 0, z) * reach))
            .map(|corner| corner.column())
            .into();
        columns.sort_unstable_by_key(|it| it.to_array());
        columns.dedup();
        columns
    }

    /// Look again at the water around the farmland of a column, before an hour passes.
    ///
    /// Next to chunks that are not in memory the last answer stays.
    pub(crate) fn irrigate(
        &mut self,
        column: ColumnPos,
        simulation: &Simulation,
    ) {
        let mut count = 0;
        for pos in ChunkPos::column_layers(column) {
            let Some(chunk) = self.0.get(&pos) else {
                continue;
            };
            let mut changed = Vec::new();
            // The records lie in the order of their height.
            let mut slice = None;
            for (&index, farm) in &chunk.farms {
                let (_, y, _) = index.xyz();
                let banks = match &mut slice {
                    Some((height, banks)) if *height == y => banks,
                    slice => {
                        let banks = Banks::new(self, pos, y, simulation);
                        &mut slice.insert((y, banks)).1
                    },
                };
                if let Some(water) = banks.water(index)
                    && water != farm.water
                {
                    changed.push((index, water));
                }
            }
            if changed.is_empty() {
                continue;
            }
            count += changed.len();
            let chunk = self.0.get_mut(&pos).expect("resident farmland");
            for (index, water) in changed {
                let farm = chunk.farms.get_mut(&index);
                farm.expect("a record of this moment").water = water;
            }
            chunk.dirty = true;
        }
        if count > 0 {
            tracing::debug!("{count} fields of {column} have other water now");
        }
    }
}

impl Simulation {
    /// Tell what water a block itself holds. Lakes keep theirs below the seasonal ice, and
    /// channels have it from a lake.
    pub(crate) fn water(&self, block: BlockId) -> FarmWater {
        let seasons = &self.model.blocks;
        let blocks = &self.content.blocks;
        let full = || {
            let flow = blocks.def(block).and_then(BlockDef::flow);
            matches!(flow, Some(Flow::Wet(_)))
        };
        if block == seasons.water || block == seasons.ice || full() {
            FarmWater::Fresh(0)
        } else if self.content.blocks.is_fluid(block) {
            FarmWater::Salt
        } else {
            FarmWater::Dry
        }
    }
}
