//! Bushes that ripen once a year, stubs that grow back a few days after a cut, and
//! cuttings that grow up or wither.
use std::cell::OnceCell;

use bevy::math::IVec3;
use voxelith_climate::{GameTime, Latitude};
use voxelith_core::{
    Berry, BlockId, BlockPos, BlockRegistry, CHUNK_LAYERS, CHUNK_SIZE,
    COLUMN_CELLS, CellState, Chunk, ChunkPos, ColumnPos, Face, LocalIndex,
    WildCrop,
};
use voxelith_protocol::ColumnClimate;

use crate::{
    Edits,
    environment::{CellChange, LayerChanges, Simulation},
    world::Half,
};

/// A plant whose looks follow from the time and from the last harvest.
enum Fruit<'a> {
    Berry(&'a Berry),
    Wild(WildCrop),
}

impl<'a> Fruit<'a> {
    /// Recognize a bush or a wild crop in either of its forms.
    fn of(id: BlockId, blocks: &'a BlockRegistry) -> Option<Self> {
        let wild = || {
            let wild = blocks.crop(id)?.wild?;
            [wild.ripe, wild.young].contains(&id).then_some(wild)
        };
        let berry = blocks.berry(id).map(Self::Berry);
        berry.or_else(|| wild().map(Self::Wild))
    }
}

impl Simulation {
    /// Tell whether a bush bears fruit now, which it does once in every local year.
    fn is_ripe(
        &self,
        berry: &Berry,
        z: i32,
        time: GameTime,
        picked: Option<u32>,
    ) -> bool {
        let northern = Latitude::at(z).hemisphere;
        let year =
            |time: GameTime| time.date(&self.calendar).local_year(northern);
        self.in_season(berry, z, time)
            && picked.map(|hour| year(GameTime::from(hour))) != Some(year(time))
    }

    /// Tell whether a bush that nobody has touched bears fruit in this month.
    fn in_season(&self, berry: &Berry, z: i32, time: GameTime) -> bool {
        let date = time.date(&self.calendar);
        let month = date.local_month(Latitude::at(z).hemisphere);
        berry.months.contains(&month)
    }

    /// Tell what a bush looks like that grew up in this hour, and which hour to keep.
    ///
    /// It has missed the season in which it grew up, as if somebody had picked it. This
    /// must not depend on when somebody comes by to see it.
    fn new_bush(
        &self,
        berry: &Berry,
        z: i32,
        time: GameTime,
        hour: u32,
    ) -> (BlockId, Option<u32>) {
        let missed = self.in_season(berry, z, GameTime::from(hour));
        let missed = missed.then_some(hour);
        let ripe = self.is_ripe(berry, z, time, missed);
        (if ripe { berry.ripe } else { berry.green }, missed)
    }

    /// Scan only layers whose palette can contain a bush, including below roofs.
    pub(crate) fn ripen(
        &self,
        chunk: &Chunk,
        pos: ChunkPos,
        time: GameTime,
        changes: &mut LayerChanges,
    ) {
        let storage = &chunk.cells.storage;
        let blocks = &self.content.blocks;
        let mut ripen = |index: LocalIndex,
                         cell: CellState,
                         fruit: &Fruit<'_>| {
            let at = pos.block(index);
            let picked = chunk.tended.get(&index).copied();
            let new = match fruit {
                Fruit::Berry(berry) => {
                    let ripe = self.is_ripe(berry, at.0.z, time, picked);
                    if ripe { berry.ripe } else { berry.green }
                },
                Fruit::Wild(crop) => crop.form(at, time.total_hours, picked),
            };
            if cell.occupant() != new {
                changes.turn(index, cell, new);
            }
        };
        // What lies under the snow is ready when that melts.
        for (&index, &plant) in chunk.cells.inner.iter() {
            if let Some(fruit) = Fruit::of(plant, blocks) {
                ripen(index, chunk.cell(index), &fruit);
            }
        }
        // Compare the many cells of a layer with its few bushes and wild crops only.
        let bushes: Vec<_> = storage
            .palette()
            .iter()
            .filter_map(|&id| Some((id, Fruit::of(id, blocks)?)))
            .collect();
        if bushes.is_empty() {
            return;
        }
        // Decode one horizontal slice at a time to bound worker stack usage.
        let mut cells = [BlockId::AIR; COLUMN_CELLS];
        for y in 0..CHUNK_SIZE as u8 {
            storage.decode_into(LocalIndex::from_column(0, y), &mut cells);
            for (cell, &old) in cells.iter().enumerate() {
                let Some((_, fruit)) = bushes.iter().find(|(id, _)| *id == old)
                else {
                    continue;
                };
                // Neither form of these plants carries a plant itself.
                ripen(LocalIndex::from_column(cell, y), old.into(), fruit);
            }
        }
    }

    /// Let the stubs and cuttings of a column grow once they are due and have room above.
    ///
    /// Every one of them has a record of its hour, so no cell needs a scan.
    pub(crate) fn regrow(
        &self,
        column: ColumnPos,
        layers: [&Chunk; CHUNK_LAYERS as usize],
        time: GameTime,
        changes: &mut [LayerChanges; CHUNK_LAYERS as usize],
    ) {
        let blocks = &self.content.blocks;
        let layer = |pos: BlockPos| usize::try_from(pos.chunk().0.y).ok();
        let plants = ChunkPos::column_layers(column).zip(layers).flat_map(
            |(pos, chunk)| {
                chunk.tended.iter().map(move |(&index, &hour)| {
                    (pos.block(index), chunk.cell(index), hour)
                })
            },
        );
        // Clients judge a cutting by the same quantized grid.
        let climate = OnceCell::new();
        let climate = || {
            climate.get_or_init(|| {
                ColumnClimate::from((column, &self.model.climate(column)))
            })
        };
        for (pos, plant, since) in plants {
            let Some(growth) = blocks
                .def(plant.occupant())
                .and_then(|def| def.timed())
                .filter(|growth| time.total_hours >= growth.due(pos, since))
            else {
                continue;
            };
            let into = if growth.is_cutting() {
                let (mean, rain) = climate().annual_at(pos);
                let climate = growth.climate(blocks, mean, rain);
                tracing::debug!("the cutting at {pos:?} is due: {climate:?}");
                growth.outcome(climate)
            } else {
                growth.into
            };
            // The hourly pass that finds it due, or would have found it.
            #[expect(clippy::cast_sign_loss, reason = "hours after the start")]
            let hour = growth.due(pos, since).ceil() as u32;
            let (into, tended) =
                blocks.berry(into).map_or((into, None), |berry| {
                    self.new_bush(berry, pos.0.z, time, hour)
                });
            let grown = (pos, plant, plant.with_occupant(into));
            let upper = blocks.def(into).and_then(|def| def.half(Face::Up));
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
                        && changes
                            .get(layer)
                            .is_some_and(|changes| !changes.contains(index))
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
                        .tended(tended)
                        .build(),
                );
            }
        }
    }
}

impl Edits<'_, '_> {
    /// Pick a ripe bush, and tell which berries a player gets for it.
    pub(crate) fn pick(
        &mut self,
        pos: BlockPos,
        block: BlockId,
    ) -> Option<Berry> {
        let berry = self.content().blocks.berry(block)?;
        // An hourly job can still be in flight when a new season starts.
        if berry.ripe != block {
            return None;
        }
        let berry = berry.clone();
        let time = self.clock.time();
        let picked = self.terrain.chunks.0.get(&pos.chunk())?;
        let picked = picked.tended.get(&pos.local()).copied();
        // Hourly replay follows the same rule for the season and for the last harvest.
        let simulation = &self.environment.simulation;
        if !simulation.is_ripe(&berry, pos.0.z, time, picked) {
            return None;
        }
        self.apply(pos, berry.green.into());
        self.tend(pos);
        Some(berry)
    }

    /// Note that a player picked, cut or planted what stands here now.
    pub(crate) fn tend(&mut self, pos: BlockPos) {
        let hour = self.clock.time().whole_hours();
        tracing::debug!("a player tended the plant at {pos:?} in hour {hour}");
        self.terrain
            .tend(pos, u32::try_from(hour).unwrap_or(u32::MAX));
    }

    /// Find the plant of which a cut leaves a stub, whichever half a player hit.
    ///
    /// The water, snow or ice around the lower half stays.
    pub(crate) fn stub(&self, pos: BlockPos) -> Option<(BlockPos, CellState)> {
        let blocks = &self.content().blocks;
        let cell = self.terrain.cell(pos)?;
        let hit = blocks.target(cell);
        std::iter::once((pos, cell))
            .filter(|(_, cell)| cell.occupant() == hit)
            .chain(match self.terrain.half(pos, hit) {
                Some(Half::Found(at, half)) => Some((at, half)),
                _ => None,
            })
            .find_map(|(root, cell)| {
                let stub =
                    blocks.def(cell.occupant())?.plant.as_ref()?.cut_into?;
                Some((root, cell.with_occupant(stub)))
            })
    }
}
