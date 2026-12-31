//! Terrain changes and the objects that rest on the terrain.
use std::collections::BTreeMap;

use bevy::{math::DVec3, prelude::*};
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;
// The wire format needs only shared climate values, independent of terrain generation.
use voxelith_climate::{
    ClimateClock, ClimateGrid, WeatherInstant, WeatherSample,
};
use voxelith_core::{
    Barrel, Blank, BlockId, BlockPos, Bloomery, COLUMN_CELLS, Cast, CellNote,
    CellState, ChunkCells, ChunkPos, ColumnPos, Dome, Embers, Farm, FarmStall,
    ItemId, ItemStack, LocalIndex, PitTop, Retort, SignText, Smoulder,
};

/// One X-fastest climate grid shared by all vertical layers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TypedBuilder)]
pub struct ColumnClimate {
    pub column: ColumnPos,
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
    #[serde(
        serialize_with = "ColumnClimate::serialize_grid",
        deserialize_with = "ColumnClimate::deserialize_grid"
    )]
    pub sea: Box<[u8; COLUMN_CELLS]>,
}

impl ColumnClimate {
    // Keep quantisation and decoding on the same wire scales.
    const TEMPERATURE_STEP: f32 = 0.5;
    const SHARE_SCALE: f32 = 255.0;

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

    /// Read the annual mean temperature at the height of a block, and its rain.
    ///
    /// Both peers judge the climate of a plant by these values.
    pub fn annual_at(&self, pos: BlockPos) -> (f32, f32) {
        let (x, _, z) = pos.local().xyz();
        let mean = ClimateClock::mean_at(self.temperature_at(x, z), pos.0.y);
        (mean, self.rainfall_at(x, z))
    }

    /// Decode normalized moisture at local horizontal coordinates.
    #[expect(
        clippy::indexing_slicing,
        reason = "LocalIndex checks both axes within the fixed grid"
    )]
    pub fn rainfall_at(&self, x: u8, z: u8) -> f32 {
        let index = LocalIndex::column_index(x, z);
        f32::from(self.rainfall[index]) / Self::SHARE_SCALE
    }

    /// Decode the share of the open sea at local horizontal coordinates.
    #[expect(
        clippy::indexing_slicing,
        reason = "LocalIndex checks both axes within the fixed grid"
    )]
    pub fn sea_at(&self, x: u8, z: u8) -> f32 {
        let index = LocalIndex::column_index(x, z);
        f32::from(self.sea[index]) / Self::SHARE_SCALE
    }
}

impl From<(ColumnPos, &ClimateGrid)> for ColumnClimate {
    /// Round to the nearest wire unit and saturate values outside its range.
    #[expect(
        clippy::cast_sign_loss,
        reason = "shares are clamped to the unsigned byte range before conversion"
    )]
    fn from((column, data): (ColumnPos, &ClimateGrid)) -> Self {
        let share = |value: f32| {
            (value * Self::SHARE_SCALE)
                .round()
                .clamp(0., Self::SHARE_SCALE) as u8
        };
        let half_degrees = |t: f32| {
            (t / Self::TEMPERATURE_STEP).round().clamp(-128., 127.) as i8
        };
        Self::builder()
            .column(column)
            .temperature(Box::new(data.temperature.map(half_degrees)))
            .rainfall(Box::new(data.rainfall.map(share)))
            .sea(Box::new(data.sea.map(share)))
            .build()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TypedBuilder)]
pub struct ChunkData {
    pub pos: ChunkPos,
    // ponytail: The cells stay uncompressed, because the only transport is within the
    // process. Compress them once servers are far away.
    // The client must validate them against the session registry before use.
    // The sender's map has unique keys, and LocalIndex validates each cell on decode.
    pub cells: ChunkCells,
    /// What blanks, anvils, moulds and signs hold. Ropes keep their wear to the server.
    #[builder(default)]
    pub notes: BTreeMap<LocalIndex, CellNote>,
    /// The world hours in which players planted the cuttings.
    #[builder(default)]
    pub tended: BTreeMap<LocalIndex, u32>,
    /// What shows of the farmland.
    #[builder(default)]
    pub farms: BTreeMap<LocalIndex, FarmView>,
}

/// Drop all layers of a column, which also arrived together.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnUnload(pub ColumnPos);

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockChanged {
    pub pos: BlockPos,
    /// The complete cell, so a plant can leave without its water.
    pub cell: CellState,
}

/// Somebody chose the shape of a blank, or worked on it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlankChanged {
    pub pos: BlockPos,
    pub blank: Blank,
}

/// Somebody put metal on an anvil, worked on it or took it away.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnvilChanged {
    pub pos: BlockPos,
    pub stack: Option<ItemStack>,
}

/// Somebody poured metal into a mould or took a piece out of it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CastChanged {
    pub pos: BlockPos,
    pub cast: Cast,
}

/// Somebody changed what is in a barrel, or its lid, or something has run into it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BarrelChanged {
    pub pos: BlockPos,
    pub barrel: Barrel,
}

/// A liquid on its way down gutters and pipes into the barrel below the last of them.
#[derive(Component, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Runnel {
    /// The item that stands for a liter of it.
    pub liquid: ItemId,
    /// Every cell from the source to the end.
    pub way: Vec<BlockPos>,
}

/// Somebody wrote on a sign. Empty text clears it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignChanged {
    pub pos: BlockPos,
    pub text: SignText,
}

/// Somebody planted a cutting, which counts from this hour until the cell changes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlantTended {
    pub pos: BlockPos,
    /// The whole world hour.
    pub hour: u32,
}

/// What players can tell about farmland. Its fertility and its crop are blocks already.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TypedBuilder,
)]
pub struct FarmView {
    /// In whole percent.
    pub moisture: u8,
    /// Why nothing grows here at the moment.
    #[builder(default)]
    pub stall: Option<FarmStall>,
    /// In whole points, by the order of [`voxelith_core::Nutrient`]. Rounded down, so none
    /// looks better than it is for a crop.
    pub nutrients: [u8; 3],
    /// What ash has added to the limit of potassium.
    #[builder(default)]
    pub ash: u8,
    /// The fertilizer that still goes over into the soil. Rounded up, so clients never
    /// expect the server to take more.
    #[builder(default)]
    pub feed: [u8; 3],
    /// How many degrees glass adds here.
    #[builder(default)]
    pub glass: u8,
}

impl From<&Farm> for FarmView {
    /// Round everything, so a client hears only about changes that it can show.
    #[expect(clippy::cast_sign_loss, reason = "none of these are negative")]
    fn from(farm: &Farm) -> Self {
        Self::builder()
            .moisture((farm.moisture * 100.).round() as u8)
            .stall(farm.stall)
            .nutrients(farm.nutrients.map(|level| Farm::points(level) as u8))
            .ash(farm.ash.round() as u8)
            .feed(farm.feed.map(|left| left.ceil() as u8))
            .glass(farm.glass.round() as u8)
            .build()
    }
}

/// Coalesce the changed farmland of a layer, which nobody has to have touched.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FarmBatch {
    pub chunk: ChunkPos,
    pub farms: Vec<(LocalIndex, FarmView)>,
}

/// Coalesce all environmental writes to a layer in one hourly update.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockBatch {
    pub chunk: ChunkPos,
    // Include the inner block even when only the snow or ice around it changes.
    pub changes: Vec<(LocalIndex, CellState)>,
}

/// Somebody felled a tree. The edits that clear its cells follow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeFelled {
    /// Everything of another kind is wood.
    pub leaves: BlockId,
    /// The wood and the leaves that come down, beginning where the axe has struck.
    pub cells: Vec<(BlockPos, BlockId)>,
}

/// Everything that changes the client's terrain, in the order it happened.
///
/// Separate message types would lose their relative order, so a client that is
/// behind could keep an old edit or unload a chunk that was sent again. The client
/// therefore has a single reader, which passes on what others want to know.
#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerrainEvent {
    Climate(ColumnClimate),
    Data(ChunkData),
    /// Nobody can read this layer of a column from its file. It takes the place of the
    /// data, so that the client can tell a gap from a layer that is still on its way.
    Damaged(ChunkPos),
    Unload(ColumnUnload),
    Batch(BlockBatch),
    Edit(BlockChanged),
    Blank(BlankChanged),
    Anvil(AnvilChanged),
    Cast(CastChanged),
    Barrel(BarrelChanged),
    Sign(SignChanged),
    Tended(PlantTended),
    /// Follows the edit that makes new farmland. Any other block there ends it.
    Farms(FarmBatch),
    Felled(TreeFelled),
}

impl TerrainEvent {
    /// Estimate the bytes on the wire, by which both sides share out their work.
    pub fn size(&self) -> usize {
        // Everything but the cells is small and rare, so a rough count of entries will do.
        let entries = match self {
            Self::Climate(_) => 3 * COLUMN_CELLS / Self::ENTRY,
            Self::Data(data) => {
                let note = |note: &CellNote| match note {
                    CellNote::Anvil(_) => Self::METAL,
                    CellNote::Cast(_) => Self::CAST,
                    CellNote::Barrel(_) => Self::BARREL,
                    CellNote::Blank(_)
                    | CellNote::Rope(_)
                    | CellNote::Strap(_)
                    | CellNote::Sign(_) => 1,
                };
                data.cells.inner.len()
                    + data.notes.values().map(note).sum::<usize>()
                    + data.tended.len()
                    + data.farms.len()
                    + data.cells.storage.size() / Self::ENTRY
            },
            Self::Batch(batch) => batch.changes.len(),
            Self::Farms(batch) => batch.farms.len(),
            Self::Felled(tree) => tree.cells.len(),
            Self::Damaged(_)
            | Self::Unload(_)
            | Self::Edit(_)
            | Self::Blank(_)
            | Self::Sign(_)
            | Self::Tended(_) => 0,
            Self::Anvil(change) => change.stack.map_or(0, |_| Self::METAL),
            Self::Cast(_) => Self::CAST,
            Self::Barrel(_) => Self::BARREL,
        };
        (entries + 1) * Self::ENTRY
    }

    /// The bytes of a place together with something small in it.
    const ENTRY: usize = 8;
    /// So many entries take as many bytes as a piece in work, with all of its voxels.
    const METAL: usize = 7;
    /// The same for a mould with metal in it.
    const CAST: usize = 2;
    /// The same for a barrel with liquid and goods.
    const BARREL: usize = 4;
}

/// Replicate whole fuel minutes and rounded cooking times, leaving precise timers on the
/// server.
#[derive(
    Component,
    Clone,
    Copy,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    TypedBuilder,
)]
pub struct FirePit {
    pub pos: BlockPos,
    /// Round up so zero means the server will reject ignition for lack of fuel.
    pub fuel_minutes: u16,
    /// The rack or the pot, whose contents tell the clients what cooks in it.
    #[builder(default)]
    pub top: Option<PitTop>,
    /// Whole portions of ash.
    #[builder(default)]
    pub ash: u8,
    /// How hot an oven is, in percent. Nothing bakes below 100.
    #[builder(default)]
    pub heat: Option<u8>,
    /// What lies in a forge.
    #[builder(default)]
    pub forge: Option<ForgeWork>,
    /// What is in a furnace, with as much of its time as people see.
    #[builder(default)]
    pub bloomery: Option<Bloomery>,
    /// Whether that furnace has its chimney.
    #[builder(default)]
    pub chimney: bool,
    /// What is in a furnace for steel. The minutes above tell how long its fuel lasts.
    #[builder(default)]
    pub retort: Option<Retort>,
    /// The fire of a walled kiln, whose load stands around it. The minutes above are the fuel.
    #[builder(default)]
    pub dome: Option<Dome>,
    /// How far a burning pile of firewood has come, by which clients judge it on their own.
    #[builder(default)]
    pub pile: Option<Smoulder>,
}

/// A forge as its players see it, whether it burns or cools down.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TypedBuilder,
)]
pub struct ForgeWork {
    #[builder(default)]
    pub work: Option<ItemStack>,
    /// Rounded, so that it changes only now and then.
    pub degrees: u16,
    /// How hot these coals get.
    #[builder(default)]
    pub embers: Embers,
    /// Whether bellows blow right now.
    #[builder(default)]
    pub blown: bool,
    /// Whether water would harden the piece if somebody took it out now.
    #[builder(default)]
    pub dips: bool,
    /// Whether a hardened piece loses stress when it cools down from here on, or already does
    /// so in dead coals.
    #[builder(default)]
    pub eases: bool,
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

/// Where a thrown weapon points, in flight and once it sticks in a block.
#[derive(Component, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemHeading(pub Vec3);

impl ItemPosition {
    /// Half the edge of the pickup box, shared by collision and rendering.
    pub const HALF: f64 = 0.125;
}
