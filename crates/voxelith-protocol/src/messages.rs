use bevy::{math::DVec3, prelude::*};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use typed_builder::TypedBuilder;
// The wire format needs only shared climate values, independent of terrain generation.
use voxelith_climate::{
    CalendarConfig, ClimateGrid, GameTime, WeatherInstant, WeatherSample,
};
use voxelith_core::{
    Aabb, BlockId, BlockPos, BlockShape, COLUMN_CELLS, ChunkPos, ChunkStorage,
    GameMode, Inventory, InventoryAction, ItemStack, LocalIndex,
};

#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol_version: u32,
    pub player_name: String,
    /// The server caps this request independently for each connection.
    pub view_radius: u32,
}

/// Request a new column radius from the server.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct ViewDistance(pub u32);

/// Keep replies on a separate wire type so Replicon never resends them as requests.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct ViewDistanceConfirmed(pub u32);

/// Suspend or resume simulation on a pausable server.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct Pause(pub bool);

/// Share meters and the lethal cause without server-side hazard timers.
#[derive(
    Component, Deref, Clone, Copy, Debug, PartialEq, Serialize, Deserialize,
)]
pub struct ReplicatedVitals(pub voxelith_core::Vitals);

/// Request a server-selected spawn only after death.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct Respawn;

/// Notify only the hit player, independently of public meter updates.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct Hurt {
    pub cause: voxelith_core::DamageCause,
}

/// Request one instant action without predicting the reward or replacement.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct Interact {
    pub pos: BlockPos,
    pub slot: u8,
}

/// Carry exactly the pose the server will apply on acceptance.
#[derive(Message, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerMove(pub PlayerPose);

#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct PlaceBlock {
    pub pos: BlockPos,
    /// Capture the predicted hotbar slot because selection travels separately.
    pub slot: u8,
}

#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct InventoryRequest {
    pub seq: u32,
    pub action: InventoryAction,
}

/// Only the stack and centre are public; motion and timers stay authoritative.
#[derive(
    Component, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct DroppedItem {
    pub stack: ItemStack,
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

/// World-space centre of the quarter-block pickup box.
#[derive(Component, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemPosition(pub DVec3);

/// Sent directly to the owner, including after a rejected prediction.
#[derive(
    Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TypedBuilder,
)]
pub struct InventorySnapshot {
    /// Last inventory request applied or rejected by the server.
    pub ack: u32,
    pub revision: u32,
    pub inventory: Inventory,
    pub mode: GameMode,
}

/// The last target in a tick wins. None cancels the current attempt.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct MiningTarget(pub Option<BlockPos>);

/// Start a held action or release it with None. The last input wins.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct HoldUse(pub Option<Hold>);

/// A targeted hold attempts ignition. Food use has no target.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    pub slot: u8,
    pub target: Option<BlockPos>,
}

#[derive(
    Message, Clone, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Welcome {
    pub block_codes: Vec<String>,
    /// Item ID one is the first entry because air has no item.
    pub item_codes: Vec<String>,
    pub game_mode: GameMode,
    // Restore the saved viewing angles along with the feet position.
    pub pose: PlayerPose,
    pub view_radius: u32,
    /// Mirror the saved world's horizontal limit even on a remote client.
    pub border: i32,
    // Supply all inputs for deterministic local weather at admission.
    pub calendar: CalendarConfig,
    pub time: GameTime,
    pub climate_seed: u64,
    pub polar_equator_distance: f64,
}

#[derive(Message, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimeSync {
    pub time: GameTime,
    pub paused: bool,
}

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

#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejected {
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkData {
    pub pos: ChunkPos,
    // ponytail: Keep storage uncompressed until M5 adds network transport.
    // The client must validate it against the session registry before use.
    pub storage: Arc<ChunkStorage>,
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
    pub changes: Vec<(LocalIndex, BlockId)>,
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

#[derive(Message, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Correction {
    pub position: DVec3,
}

#[derive(Component, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerName(pub String);

#[derive(Component, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerPose {
    pub position: DVec3,
    pub yaw: f32,
    pub pitch: f32,
}

// Keep client physics, edit reach and server validation in the same f64 world frame.
impl PlayerPose {
    pub const REACH: f64 = 8.;
    // Infer sprinting from accepted batches using the same cadence and speeds as prediction.
    pub const MOVEMENT_HZ: f64 = 60.;
    pub const SPRINT_SPEED: f64 = 8.;
    pub const WALK_SPEED: f64 = 4.3;
    pub const GROUND_PROBE: f64 = 0.001;
    pub const FLY_SPEED: f64 = 10.;
    pub const MAX_SPEED: f64 = 2. * Self::FLY_SPEED;
    pub const MOVEMENT_SLACK: f64 = 1.;

    /// Measure to the cell centre in world precision, independent of hit shape.
    pub fn can_reach(&self, pos: BlockPos) -> bool {
        let center = pos.0.as_dvec3() + DVec3::splat(0.5);
        self.eye().distance_squared(center) <= Self::REACH.powi(2)
    }

    pub const HALF_WIDTH: f64 = 0.3;
    pub const HEIGHT: f64 = 1.8;
    pub const EYE_HEIGHT: f64 = 1.62;

    /// Build the collision box at a proposed feet position.
    pub fn bounds_at(feet: DVec3) -> Aabb {
        let extent = DVec3::new(Self::HALF_WIDTH, 0., Self::HALF_WIDTH);
        Aabb {
            min: feet - extent,
            max: feet + extent + DVec3::Y * Self::HEIGHT,
        }
    }

    /// Apply the same exposed fluid surface to server breathing and client fog.
    pub fn eye_underwater(&self, is_fluid: impl Fn(BlockPos) -> bool) -> bool {
        let eye = self.eye();
        let cell = eye.floor().as_ivec3();
        // A second fluid cell above fills the gap over the exposed surface.
        is_fluid(BlockPos(cell))
            && (eye.y
                < f64::from(cell.y) + f64::from(BlockShape::FLUID_SURFACE)
                || is_fluid(BlockPos(cell + IVec3::Y)))
    }

    /// Locate the origin for targeting and reach checks.
    pub fn eye(&self) -> DVec3 {
        self.position + DVec3::Y * Self::EYE_HEIGHT
    }
}
