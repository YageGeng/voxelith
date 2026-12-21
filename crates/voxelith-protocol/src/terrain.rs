//! Terrain changes and the objects that rest on the terrain.
use std::{collections::BTreeMap, sync::Arc};

use bevy::{math::DVec3, prelude::*};
use serde::{Deserialize, Serialize};
// The wire format needs only shared climate values, independent of terrain generation.
use voxelith_climate::{ClimateGrid, WeatherInstant, WeatherSample};
use voxelith_core::{
    BlockId, BlockPos, COLUMN_CELLS, CellState, ChunkPos, ChunkStorage,
    ItemStack, LocalIndex,
};

/// One X-fastest climate grid shared by all vertical layers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnClimate {
    pub column: IVec2,
    #[serde(
        serialize_with = "ColumnClimate::serialize_grid",
        deserialize_with = "ColumnClimate::deserialize_grid"
    )]
    pub temperature: Box<[i8; COLUMN_CELLS]>,
    #[serde(
        serialize_with = "ColumnClimate::serialize_grid",
        deserialize_with = "ColumnClimate::deserialize_grid"
    )]
    pub rainfall: Box<[u8; COLUMN_CELLS]>,
}

impl ColumnClimate {
    // Keep quantisation and decoding on the same wire scales.
    const TEMPERATURE_STEP: f32 = 0.5;
    const RAINFALL_SCALE: f32 = 255.0;

    /// Encode large arrays as slices because Serde only derives small arrays.
    fn serialize_grid<T: Serialize, S: serde::Serializer>(
        grid: &[T; COLUMN_CELLS],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        grid.as_slice().serialize(serializer)
    }

    /// Reject truncated or oversized grids before exposing them to the client.
    fn deserialize_grid<
        'de,
        T: Deserialize<'de>,
        D: serde::Deserializer<'de>,
    >(
        deserializer: D,
    ) -> Result<Box<[T; COLUMN_CELLS]>, D::Error> {
        Box::<[T]>::deserialize(deserializer)?.try_into().map_err(
            |cells: Box<[T]>| {
                serde::de::Error::invalid_length(
                    cells.len(),
                    &format!("{COLUMN_CELLS} climate cells").as_str(),
                )
            },
        )
    }

    /// Sample both peers from the same quantized grid, including at chunk seams.
    pub fn weather_at(
        &self,
        pos: BlockPos,
        instant: &WeatherInstant<'_>,
    ) -> WeatherSample {
        let (x, _, z) = pos.local().xyz();
        instant.sample(pos, self.temperature_at(x, z), self.rainfall_at(x, z))
    }

    /// Decode half-degree units at local horizontal coordinates.
    #[expect(
        clippy::indexing_slicing,
        reason = "LocalIndex checks both axes within the fixed grid"
    )]
    pub fn temperature_at(&self, x: u8, z: u8) -> f32 {
        let index = LocalIndex::column_index(x, z);
        f32::from(self.temperature[index]) * Self::TEMPERATURE_STEP
    }

    /// Decode normalized moisture at local horizontal coordinates.
    #[expect(
        clippy::indexing_slicing,
        reason = "LocalIndex checks both axes within the fixed grid"
    )]
    pub fn rainfall_at(&self, x: u8, z: u8) -> f32 {
        let index = LocalIndex::column_index(x, z);
        f32::from(self.rainfall[index]) / Self::RAINFALL_SCALE
    }
}

impl From<(IVec2, &ClimateGrid)> for ColumnClimate {
    /// Round to the nearest wire unit and saturate values outside its range.
    #[expect(
        clippy::cast_sign_loss,
        reason = "rainfall is clamped to the unsigned byte range before conversion"
    )]
    fn from((column, data): (IVec2, &ClimateGrid)) -> Self {
        Self {
            column,
            temperature: Box::new(data.temperature.map(|t| {
                (t / Self::TEMPERATURE_STEP).round().clamp(-128., 127.) as i8
            })),
            rainfall: Box::new(data.rainfall.map(|r| {
                (r * Self::RAINFALL_SCALE)
                    .round()
                    .clamp(0., Self::RAINFALL_SCALE) as u8
            })),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkData {
    pub pos: ChunkPos,
    // ponytail: Keep storage uncompressed until M5 adds network transport.
    // The client must validate it against the session registry before use.
    pub storage: Arc<ChunkStorage>,
    // The visible snow alone cannot identify the plant hidden in its cell.
    #[serde(deserialize_with = "ChunkData::deserialize_buried")]
    pub buried: Arc<BTreeMap<LocalIndex, BlockId>>,
}

impl ChunkData {
    /// Read the v11 map directly so repeated cells cannot silently replace a plant.
    fn deserialize_buried<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Arc<BTreeMap<LocalIndex, BlockId>>, D::Error> {
        struct BuriedVisitor;

        impl<'de> serde::de::Visitor<'de> for BuriedVisitor {
            type Value = BTreeMap<LocalIndex, BlockId>;

            /// Describe the wire constraint when the field is not a map.
            fn expecting(
                &self,
                formatter: &mut std::fmt::Formatter<'_>,
            ) -> std::fmt::Result {
                formatter.write_str("one buried plant per chunk cell")
            }

            /// Validate each cell before publishing the snapshot to the client.
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<Self::Value, M::Error> {
                let mut plants = BTreeMap::new();
                while let Some((index, plant)) =
                    map.next_entry::<LocalIndex, BlockId>()?
                {
                    if plants.insert(index, plant).is_some() {
                        return Err(serde::de::Error::custom(format_args!(
                            "duplicate buried plant at cell {}",
                            index.0
                        )));
                    }
                }
                Ok(plants)
            }
        }

        deserializer.deserialize_map(BuriedVisitor).map(Arc::new)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkUnload {
    pub pos: ChunkPos,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockChanged {
    pub pos: BlockPos,
    pub block: BlockId,
}

/// Coalesce all environmental writes to a layer in one hourly update.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockBatch {
    pub chunk: ChunkPos,
    // Include the buried plant even when only the snow depth changes.
    pub changes: Vec<(LocalIndex, CellState)>,
}

/// Everything that changes the client's terrain, in the order it happened.
///
/// Separate message types would lose their relative order, so a client that is
/// behind could keep an old edit or unload a chunk that was sent again.
#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerrainEvent {
    Climate(ColumnClimate),
    Data(ChunkData),
    Unload(ChunkUnload),
    Batch(BlockBatch),
    Edit(BlockChanged),
}

/// Replicate whole fuel minutes and percent cooked, leaving precise timers on the server.
#[derive(
    Component, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct FirePit {
    pub pos: BlockPos,
    /// Round up so zero means the server will reject ignition for lack of fuel.
    pub fuel_minutes: u16,
    pub rack: Option<(ItemStack, u8)>,
}

/// Only the stack and centre are public; motion and timers stay authoritative.
#[derive(
    Component, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct DroppedItem {
    pub stack: ItemStack,
}

/// World-space centre of the quarter-block pickup box.
#[derive(Component, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemPosition(pub DVec3);
