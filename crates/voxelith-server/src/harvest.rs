//! Resolve seasonal bush forms for simulation and instant interactions.
use std::ops::RangeInclusive;

use voxelith_climate::{CalendarDate, Latitude};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, COLUMN_CELLS, Chunk, Content, ContentError,
    ItemId, LocalIndex,
};

use crate::environment::CellChange;

/// Workers and player edits use the same negotiated IDs.
#[derive(Clone, Copy)]
pub(crate) struct BlueberryBush {
    pub green: BlockId,
    ripe: BlockId,
    pub fruit: ItemId,
}

impl TryFrom<&Content> for BlueberryBush {
    type Error = ContentError;

    /// Resolve both forms and the reward before admitting players.
    fn try_from(content: &Content) -> Result<Self, Self::Error> {
        let block = |code: &str| {
            content
                .blocks
                .id(code)
                .ok_or_else(|| ContentError::MissingBlocks(vec![code.into()]))
        };
        Ok(Self {
            green: block(Self::GREEN_CODE)?,
            ripe: block(Self::RIPE_CODE)?,
            fruit: content.items.id(Self::FRUIT_CODE).ok_or_else(|| {
                ContentError::MissingItems(vec![Self::FRUIT_CODE.into()])
            })?,
        })
    }
}

impl BlueberryBush {
    const GREEN_CODE: &str = "base:berry-bush-blueberry";
    const RIPE_CODE: &str = "base:berry-bush-blueberry-ripe";
    const FRUIT_CODE: &str = "base:blueberry";
    const RIPE_MONTHS: RangeInclusive<u32> = 7..=8;
    // The interaction router rolls the reward only after the edit succeeds.
    pub(crate) const YIELD: RangeInclusive<u16> = 2..=4;

    /// Keep harvest history only while the cell contains either bush form.
    pub(crate) fn contains(&self, block: BlockId) -> bool {
        block == self.green || block == self.ripe
    }

    /// Return the stored harvest year only when the local season permits picking.
    fn ripe_year(date: CalendarDate, z: i32, last: Option<u16>) -> Option<u16> {
        let latitude = Latitude::at(z, Latitude::POLAR_EQUATOR_DISTANCE);
        // Both worker replay and live picks compare the same compact world year.
        let year = date.year as u16;
        (Self::RIPE_MONTHS.contains(&date.local_month(latitude.northern))
            && last != Some(year))
        .then_some(year)
    }

    /// Recheck a visible ripe bush against the live clock before recording the pick.
    pub(crate) fn pick(
        &self,
        chunk: &mut Chunk,
        pos: BlockPos,
        date: CalendarDate,
    ) -> bool {
        let index = pos.local();
        // An hourly job can still be in flight when a new season starts.
        if chunk.get(index) != self.ripe {
            return false;
        }
        let Some(year) = Self::ripe_year(
            date,
            pos.0.z,
            chunk.harvested.get(&index).copied(),
        ) else {
            return false;
        };
        chunk.harvested.insert(index, year);
        true
    }

    /// Scan only layers whose palette can contain a bush, including below roofs.
    pub fn collect_changes(
        &self,
        chunk: &Chunk,
        origin_z: i32,
        date: CalendarDate,
        changes: &mut Vec<CellChange>,
    ) {
        if !chunk.storage.palette().iter().any(|&id| self.contains(id)) {
            return;
        }
        // Decode one horizontal slice at a time to bound worker stack usage.
        let mut cells = [BlockId::AIR; COLUMN_CELLS];
        for y in 0..CHUNK_SIZE as u8 {
            chunk
                .storage
                .decode_into(LocalIndex::from_column(0, y), &mut cells);
            for (cell, &old) in cells.iter().enumerate() {
                if !self.contains(old) {
                    continue;
                }
                let index = LocalIndex::from_column(cell, y);
                let z = origin_z + i32::from(index.xyz().2);
                let last = chunk.harvested.get(&index).copied();
                let new = if Self::ripe_year(date, z, last).is_some() {
                    self.ripe
                } else {
                    self.green
                };
                if old != new {
                    // Neither bush form carries a plant under snow.
                    changes.push(CellChange {
                        index,
                        expected: old.into(),
                        new: new.into(),
                    });
                }
            }
        }
    }
}
