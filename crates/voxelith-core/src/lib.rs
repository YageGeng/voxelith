mod aabb;
// Let the generator, the server and the menus agree on how much a world has to give.
mod abundance;
// Let a hive fill by the same steps, whether or not anybody is near.
mod bees;
// Share the work on a blank between the server, saves and the prediction of a client.
mod blank;
mod block;
// Fill and empty moulds by the same steps in saves, on the server and in the hints.
mod cast;
// Char firewood by one clock, whether or not anybody is there.
mod charcoal;
mod chunk;
// Expose pack loading to both ends of a session.
mod content;
mod coords;
// Tick off the goals of the handbook by the same record on both ends.
mod deeds;
// Let a field dry and grow by the same step, whether or not anybody is there.
mod farm;
mod fauna;
// Keep live and catch-up burning on one clock-independent rule.
mod fire;
// Heat metal by the same steps, live and after an absence.
mod forge;
// Let a herd grow and age by the same rules, whether or not anybody is near.
mod herd;
// Keep predicted actions and authoritative checks on the same implementation.
mod inventory;
// Judge the same kiln on the server and in the hints of a client.
mod kiln;
// Draw, send and save the same picture of the land.
mod map;
// Repair metal by the same rule in the hints and on the server.
mod mend;
// Let metal cool, flow and take shape by the same rules everywhere.
mod metal;
// Agree on the hours for beds and roofs.
mod night;
mod pen;
mod prospect;
mod raycast;
// Judge the same closed spaces on both ends.
mod room;
mod school;
mod shape;
// Check the text of a sign by the same rule in messages, saves and the editor.
mod sign;
// Strike hot metal by the same rules on both ends.
mod smithing;
// Trade by the same rule on the screen and on the server.
mod trade;
// Keep survival rules independent of the server's simulation clock.
mod vitals;
// Share the layers of a cell between blanks, saves and their meshes.
mod voxels;

pub use aabb::{Aabb, Hull};
pub use abundance::Abundance;
pub use bees::{Apiary, Hive, HiveStage, Meadow};
pub use blank::{Blank, Pattern, Work};
pub use block::{BlockId, Face, Facing};
pub use cast::{Cast, CastStop, Casting, Firmness, PourStop};
pub use charcoal::{
    CharStage, Charring, Cover, CoverFlaw, PileAction, Smoulder,
};
// Share cell state and saved drops without coupling core storage to Bevy.
pub use chunk::{
    CellState, Chunk, ChunkCells, ChunkStorage, CodecError, EnvOffset,
    SavedItem,
};
// Share model geometry and grip metadata without exposing the pack parser.
pub use content::{
    Angling, AnimalBook, AnimalDef, AnimalId, Armor, Bait, Berry, BlockArt,
    BlockAttachments, BlockCraft, BlockDef, BlockMining, BlockModel,
    BlockPlant, BlockRegistry, BlockRole, BlockState, BlockSupport, BlockTint,
    BowDef, Call, CastBook, Climate, Climb, Colormap, ColormapId, Container,
    Content, ContentError, Crop, Crucible, DisplayScale, DisplaySize,
    DropEntry, FishSize, Flow, FoodCategory, FoodDef, FoodKind, Force,
    Furniture, Gait, Garment, GarmentSlot, Gear, Goal, Guide, GuideText,
    GuideWriter, Habit, Habitat, Handbook, Heat, Husbandry, Ingredient,
    ItemDef, ItemDisplay, ItemGrip, ItemId, ItemModel, ItemRegistry, Junk,
    Laying, Loot, LootEntry, MealBook, MealRecipe, MealVessel, Metal,
    MetalBook, Milk, MixError, ModelCard, Molten, MotionBook, Page, Pan,
    Panful, Paragraph, ParticleColor, Particles, Partner, PatternBook,
    PlainFood, Predator, Process, ProcessBook, ProcessId, Prowl, Recipe,
    RecipeBook, RecipeInput, RecipeShape, Regrowth, RenderLayer, SeasonTint,
    Shield, Shot, Sickness, SmithingBook, StableBook, Step, StoreKind,
    SwordDef, TagId, Territory, TextureRef, Thrust, TintSample, ToolDef,
    ToolKind, Trader, TraderBook, Translations, Trap, TrapBook, Ware, Wares,
    WaterUse, Way, Ways, WeaponDef, WildCrop, WindMode, Wool, Yield,
};
pub use coords::{
    BlockPos, CELL_COUNT, CHUNK_BITS, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS,
    ChunkPos, LocalIndex, SEA_LEVEL, Span, WORLD_HEIGHT, WorldBorder,
};
pub use deeds::{Deeds, Feat};
pub use farm::{
    Farm, FarmStall, FarmWater, FarmWeather, Fertility, Fertilizer, Glut,
    Nutrient,
};
pub use fauna::Fauna;
// Share the same negotiated fire IDs and click priorities on both peers.
pub use fire::{
    Ash, Brine, CookingPot, FireContent, FireEvents, FireState, ForgeDef,
    Hearth, HearthDef, HearthView, KilnFire, Lamp, Lighter, PitAction, PitTop,
    Pot, Rack,
};
pub use forge::{Forge, ForgeAction, ForgeStop, ForgeView};
pub use herd::{
    Care, Herd, Individual, Kin, Plight, Pregnancy, Sex, Sire, Traits,
};
// Use the same hand identity in gameplay, requests and prediction.
pub use inventory::{
    Blow, ChestSlots, ClickButton, ContainerMenu, GameMode, HeldSlot,
    Inventory, InventoryAction, ItemStack, Meal, MiningTool, SavedInventory,
    SavedStack, SlotRef, UseAction, Wear,
};
pub use kiln::{Kiln, KilnAction, KilnStage, KilnStep};
pub use map::{
    MapRule, MapSheet, MapTile, OreSign, Reading, Readings, Waypoint,
    WaypointError, WaypointIcon, WaypointName, Waypoints,
};
pub use mend::{MendStop, Mending};
pub use metal::{Bar, Billet, Blend, Hot, Load, Melt, Quality};
pub use night::Night;
pub use pen::{Neighbour, Outcome, Pen, Spell, Store};
// Sample rock by the same rules that the handbook quotes.
pub use prospect::{Amount, Findings, ProspectMode, SampleFit, Samples};
// Export the bounded ray alongside its hit so callers can reuse a query.
pub use raycast::{Ray, RayHit};
pub use room::{AirSide, CellarFlaw, Draft, Leak, Room, Rooms, Space, Survey};
pub use school::{Plenty, School};
// Share the same cell geometry with physics and rendering.
pub use shape::{BlockShape, ShapeBox, VoxelFace};
pub use sign::{SignText, SignTextError};
pub use smithing::{
    AnvilAction, AnvilStop, AnvilView, Forgework, HammerBlow, HammerMode,
    Smithing, Workpiece,
};
// Let both ends work out the same goods and prices.
pub use trade::{
    Bargain, Dealings, Offer, SavedDealings, Stall, TradeSide, TradeStop, Visit,
};
// Expose the same vitals types to simulation, saves and replication.
pub use vitals::{
    DamageCause, Exposure, FallTracker, Nourishment, Nutrition, Vitals,
    VitalsInput,
};
pub use voxels::VoxelLayer;

/// Clamp and ease a unit fraction. This owner-less cubic is pure math shared
/// by terrain and tinting (f32) and the clock and sun (f64).
pub fn smoothstep<T: num_traits::Float>(x: T) -> T {
    let t = x.clamp(T::zero(), T::one());
    let two = T::one() + T::one();
    t * t * (two + T::one() - two * t)
}

/// Ease a unit fraction with zero first and second derivatives at the endpoints.
pub fn smootherstep(x: f64) -> f64 {
    let x = x.clamp(0., 1.);
    x * x * x * (x * (6. * x - 15.) + 10.)
}

/// SplitMix64 state for sequential weather draws and independent terrain channels.
pub struct SplitMix64(pub u64);

impl SplitMix64 {
    /// Advance by one Weyl increment and return the mixed output, keeping the raw state.
    #[inline]
    pub fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}
