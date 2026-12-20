//! Resolve seasonal bush forms and pay out successful server edits.
use std::ops::RangeInclusive;

use bevy::{math::DVec3, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_climate::{CalendarDate, Latitude};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, COLUMN_CELLS, Chunk, Content, ContentError,
    ItemId, ItemStack, LocalIndex,
};
use voxelith_protocol::Harvest;

use crate::{DropSpawn, Edits, Interest, session::Session};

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
    const YIELD: RangeInclusive<u16> = 2..=4;
    const BLOCK_CENTER: DVec3 = DVec3::splat(0.5);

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
        changes: &mut Vec<(LocalIndex, BlockId, BlockId)>,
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
                    changes.push((index, old, new));
                }
            }
        }
    }

    /// Commit each request before validating the next one, even in the same tick.
    pub fn receive(
        mut edits: Edits<'_, '_>,
        sessions: Query<'_, '_, &Session, With<Interest>>,
        mut requests: MessageReader<'_, '_, FromClient<Harvest>>,
        mut drops: MessageWriter<'_, DropSpawn>,
        mut rng: Local<'_, fastrand::Rng>,
    ) {
        for request in requests.read() {
            let ClientId::Client(client) = request.client_id else {
                continue;
            };
            let Ok(session) = sessions.get(client) else {
                continue;
            };
            let pos = request.pos;
            let Some(fruit) = edits.harvest(session.player, pos) else {
                continue;
            };
            // Freshness is independent of the harvesting player's mode.
            let stack =
                ItemStack::fresh(fruit, rng.u16(Self::YIELD), edits.content())
                    .expect("registered blueberry");
            drops.write(
                DropSpawn::builder()
                    .pos(pos.0.as_dvec3() + Self::BLOCK_CENTER)
                    .stack(stack)
                    .velocity(Vec3::Y)
                    .build(),
            );
        }
    }
}
