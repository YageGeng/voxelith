//! Bushes that ripen once a year, and stubs that grow back a few days after a cut.
use std::ops::RangeInclusive;

use bevy::math::{IVec2, IVec3};
use voxelith_climate::{CalendarDate, GameTime, Latitude};
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS,
    CellState, Chunk, ChunkPos, Content, ContentError, ItemId, LocalIndex,
};

use crate::{
    Edits,
    environment::{CellChange, Simulation},
};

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
            ripe: block(BlockRegistry::RIPE_BUSH)?,
            fruit: content.items.id(Self::FRUIT_CODE).ok_or_else(|| {
                ContentError::MissingItems(vec![Self::FRUIT_CODE.into()])
            })?,
        })
    }
}

impl BlueberryBush {
    const GREEN_CODE: &str = "base:berry-bush-blueberry";
    const FRUIT_CODE: &str = "base:blueberry";
    const RIPE_MONTHS: RangeInclusive<u32> = 7..=8;
    // The interaction router rolls the reward only after the edit succeeds.
    pub(crate) const YIELD: RangeInclusive<u16> = 2..=4;

    /// Recognize either form of the bush.
    pub(crate) fn contains(&self, block: BlockId) -> bool {
        block == self.green || block == self.ripe
    }

    /// Return the stored harvest year only when the local season permits picking.
    fn ripe_year(date: CalendarDate, z: i32, last: Option<u32>) -> Option<u32> {
        let latitude = Latitude::at(z);
        // Both worker replay and live picks compare the same world year.
        (Self::RIPE_MONTHS.contains(&date.local_month(latitude.northern))
            && last != Some(date.year))
        .then_some(date.year)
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
        let storage = &chunk.cells.storage;
        if !storage.palette().iter().any(|&id| self.contains(id)) {
            return;
        }
        // Decode one horizontal slice at a time to bound worker stack usage.
        let mut cells = [BlockId::AIR; COLUMN_CELLS];
        for y in 0..CHUNK_SIZE as u8 {
            storage.decode_into(LocalIndex::from_column(0, y), &mut cells);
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
                    changes.push(
                        CellChange::builder()
                            .index(index)
                            .expected(old.into())
                            .new(new.into())
                            .build(),
                    );
                }
            }
        }
    }
}

impl Simulation {
    /// Let the stubs of a column grow back once they are due and have room above.
    ///
    /// Every stub has a harvest record, so no cell needs a scan.
    pub(crate) fn regrow(
        &self,
        column: IVec2,
        layers: [&Chunk; CHUNK_LAYERS as usize],
        time: GameTime,
        changes: &mut [Vec<CellChange>; CHUNK_LAYERS as usize],
    ) {
        let blocks = &self.content.blocks;
        let layer = |pos: BlockPos| usize::try_from(pos.chunk().0.y).ok();
        let stubs = ChunkPos::column_layers(column).zip(layers).flat_map(
            |(pos, chunk)| {
                chunk.harvested.iter().map(move |(&index, &cut)| {
                    (pos.block(index), chunk.cell(index), cut)
                })
            },
        );
        for (pos, stub, cut) in stubs {
            let Some(growth) = blocks
                .def(stub.occupant())
                .and_then(|def| def.regrows)
                .filter(|growth| time.total_hours >= growth.due(pos, cut))
            else {
                continue;
            };
            let grown = (pos, stub, stub.with_occupant(growth.into));
            let upper = blocks.def(growth.into).and_then(|def| def.upper);
            let upper = upper.map(|upper| {
                let above = BlockPos(pos.0 + IVec3::Y);
                (above, BlockId::AIR.into(), upper.into())
            });
            let halves = || std::iter::once(grown).chain(upper);
            // Both halves appear together, or neither does. Snow or ice that changes the
            // cell in this very hour goes first, and the plant follows an hour later.
            let free = halves().all(|(pos, expected, _): (_, CellState, _)| {
                let index = pos.local();
                layer(pos).is_some_and(|layer| {
                    layers
                        .get(layer)
                        .is_some_and(|chunk| chunk.cell(index) == expected)
                        && changes.get(layer).is_some_and(|changes| {
                            changes.iter().all(|change| change.index != index)
                        })
                })
            });
            if !free {
                continue;
            }
            for (pos, expected, new) in halves() {
                let layer = layer(pos).and_then(|layer| changes.get_mut(layer));
                layer.expect("checked layer").push(
                    CellChange::builder()
                        .index(pos.local())
                        .expected(expected)
                        .new(new)
                        .grown(true)
                        .build(),
                );
            }
        }
    }
}

impl Edits<'_, '_> {
    /// Find the plant of which a cut leaves a stub, whichever half a player hit.
    ///
    /// The water, snow or ice around the lower half stays.
    pub(crate) fn stub(&self, pos: BlockPos) -> Option<(BlockPos, CellState)> {
        let blocks = &self.content().blocks;
        let hit = blocks.target(self.terrain.cell(pos)?);
        let lower = blocks.def(hit)?.lower;
        let root = BlockPos(pos.0 - IVec3::Y * i32::from(lower.is_some()));
        let cell = self.terrain.cell(root)?;
        let plant = lower.unwrap_or(hit);
        let stub = blocks.def(plant)?.cut_into?;
        (cell.occupant() == plant).then(|| (root, cell.with_occupant(stub)))
    }
}
