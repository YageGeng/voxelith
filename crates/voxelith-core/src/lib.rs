mod aabb;
// Let barrels work by the clock alone, whether or not anybody is near.
mod barrel;
// Let the generator, the server and the menus agree on how much a world has to give.
mod abundance;
// Let a hive fill by the same steps, whether or not anybody is near.
mod bees;
// Smelt ore by the same steps, live and after an absence.
mod bloomery;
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
// Fire a whole chamber by the same steps, live and after an absence.
mod dome;
// Dye clothes in the same colors in saves, in recipes and on the screen.
mod dye;
// Let a field dry and grow by the same step, whether or not anybody is there.
mod farm;
mod fauna;
// Keep live and catch-up burning on one clock-independent rule.
mod fire;
// Heat metal by the same steps, live and after an absence.
mod forge;
// Let a herd grow and age by the same rules, whether or not anybody is near.
mod herd;
// Slide things along the same ways on the server and in the hints.
mod hopper;
// Keep predicted actions and authoritative checks on the same implementation.
mod inventory;
// Judge the same kiln on the server and in the hints of a client.
mod kiln;
// Draw, send and save the same picture of the land.
mod map;
// Judge the walls of every furnace by the same plan.
mod masonry;
// Repair metal by the same rule in the hints and on the server.
mod mend;
// Let metal cool, flow and take shape by the same rules everywhere.
mod metal;
// Agree on the hours for beds and roofs.
mod night;
mod pen;
// Turn the same shafts at the same speeds on both ends.
mod power;
mod prospect;
mod raycast;
// Bake steel and coke by the same steps, live and after an absence.
mod retort;
// Judge the same closed spaces on both ends.
mod room;
mod school;
mod shape;
// Check the text of a sign by the same rule in messages, saves and the editor.
mod sign;
// Strike hot metal by the same rules on both ends.
mod smithing;
// Harden steel by the same rules in the hints and on the server.
mod temper;
// Trade by the same rule on the screen and on the server.
mod trade;
// Keep survival rules independent of the server's simulation clock.
mod vitals;
// Share the layers of a cell between blanks, saves and their meshes.
mod voxels;

pub use aabb::{Aabb, Hull};
pub use abundance::Abundance;
pub use barrel::{Barrel, BarrelAction, BarrelClick, BarrelStop, Brew, Tub};
pub use bees::{Apiary, Hive, HiveStage, Meadow};
pub use blank::{Blank, Pattern, Work};
pub use block::{BlockId, Face, Facing};
pub use bloomery::{
    Bloomery, BloomeryAction, BloomeryDef, BloomeryStop, BloomeryView,
};
pub use cast::{Cast, CastStop, Casting, Firmness, PourStop};
pub use charcoal::{
    CharStage, Charring, Cover, CoverFlaw, PileAction, Smoulder,
};
// Share cell state and saved drops without coupling core storage to Bevy.
pub use chunk::{
    CellNote, CellState, Chunk, ChunkCells, ChunkStorage, CodecError,
    EnvOffset, SavedItem,
};
// Share model geometry and grip metadata without exposing the pack parser.
pub use content::{
    Angling, AnimalBook, AnimalDef, AnimalId, Armor, Bait, Bellows, Berry,
    BlockArt, BlockAttachments, BlockCraft, BlockDef, BlockMining, BlockModel,
    BlockPlant, BlockRegistry, BlockRole, BlockState, BlockSupport, BlockTint,
    BowDef, Call, CastBook, Climate, Climb, Colormap, ColormapId, Container,
    Content, ContentError, Crop, Crucible, Decay, DisplayScale, DisplaySize,
    DropEntry, Duct, FishSize, Flow, FoodCategory, FoodDef, FoodKind, Force,
    Furniture, Gait, Garment, GarmentSlot, Gear, Goal, Guide, GuideText,
    GuideWriter, Habit, Habitat, Handbook, Heat, Husbandry, Ingredient,
    ItemDef, ItemDisplay, ItemGrip, ItemId, ItemModel, ItemRegistry, Junk,
    Laying, Lead, LiquidBook, Loot, LootEntry, MealBook, MealRecipe,
    MealVessel, Metal, MetalBook, Milk, MixError, ModelCard, Molten,
    MotionBook, Page, Pan, Panful, Paragraph, ParticleColor, Particles,
    Partner, PatternBook, PlainFood, PowerBook, Predator, Process, ProcessBook,
    ProcessId, Prowl, Recipe, RecipeBook, RecipeInput, RecipeShape, Regrowth,
    RenderLayer, SeasonTint, Shield, Shot, Sickness, Slide, SmithingBook,
    StableBook, Steep, SteepBook, Step, StoreKind, StrapBook, StrapKind,
    SwordDef, TagId, Territory, TextureRef, Thrust, TintSample, ToolDef,
    ToolKind, Trader, TraderBook, Translations, Trap, TrapBook, Vessel, Ware,
    Wares, WaterUse, Way, Ways, WeaponDef, WildCrop, WindMode, Wool, Yield,
};
pub use coords::{
    BlockPos, CELL_COUNT, CHUNK_BITS, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS,
    ChunkPos, ColumnPos, LocalIndex, SEA_LEVEL, Span, WORLD_HEIGHT,
    WorldBorder,
};
pub use deeds::{Deeds, Feat};
pub use dome::{Chamber, Dome, DomeAction, DomeDef, DomeStop, DomeView};
pub use dye::Dye;
pub use farm::{
    Farm, FarmStall, FarmWater, FarmWeather, Fertility, Fertilizer, Glut,
    Nutrient,
};
pub use fauna::Fauna;
// Share the same negotiated fire IDs and click priorities on both peers.
pub use fire::{
    Ash, Brine, Coals, CookingPot, FireContent, FireEvents, FireState,
    ForgeDef, Hearth, HearthDef, HearthView, KilnFire, Lamp, Lighter,
    PitAction, PitTop, Pot, Rack,
};
pub use forge::{Coal, Embers, Forge, ForgeAction, ForgeStop, ForgeView};
pub use herd::{
    Care, Herd, Individual, Kin, Plight, Pregnancy, Sex, Sire, Traits,
};
pub use hopper::{Conveyor, Outlet, Stash};
// Use the same hand identity in gameplay, requests and prediction.
pub use inventory::{
    Blow, ChestSlots, ClickButton, ContainerMenu, GameMode, HeldSlot,
    Inventory, InventoryAction, ItemStack, Meal, MiningTool, SavedInventory,
    SavedStack, SlotRef, UseAction, Wear,
};
pub use kiln::{Kiln, KilnAction, KilnStage, KilnStep};
pub use map::{
    MapRule, MapSheet, MapTile, OreSign, Reading, Readings, SheetPos, Waypoint,
    WaypointError, WaypointIcon, WaypointName, Waypoints,
};
pub use masonry::{MasonryFlaw, Wall};
pub use mend::{MendStop, Mending};
pub use metal::{Bar, Billet, Blend, Hot, Load, Melt, Quality};
pub use night::Night;
pub use pen::{Neighbour, Outcome, Pen, Spell, Store};
pub use power::{
    Balance, Bed, Bench, Drive, Labor, Machine, PartKind, PowerLand,
    PowerNetwork, PowerNode, PowerPart, Pull, Race, SiteFlaw, Strap,
    StrapAction, StrapStop, Strung, Task, Trouble, WaterFlaw, WaterSite,
    WaterWheel, WindSite, Windmill,
};
// Sample rock by the same rules that the handbook quotes.
pub use prospect::{Amount, Findings, ProspectMode, SampleFit, Samples};
// Export the bounded ray alongside its hit so callers can reuse a query.
pub use raycast::{Ray, RayHit};
pub use retort::{
    Charge, Retort, RetortAction, RetortDef, RetortSpot, RetortStop, RetortView,
};
pub use room::{AirSide, CellarFlaw, Draft, Leak, Room, Rooms, Space, Survey};
pub use school::{Plenty, School};
// Share the same cell geometry with physics and rendering.
pub use shape::{BlockShape, ShapeBox, VoxelFace};
pub use sign::{SignText, SignTextError};
pub use smithing::{
    AnvilAction, AnvilStop, AnvilView, Forgework, HammerBlow, HammerMode,
    Smithing, Workpiece,
};
pub use temper::{Quench, QuenchStop, Temper};
// Let both ends work out the same goods and prices.
pub use trade::{
    Bargain, Dealings, Offer, SavedDealings, Signpost, Stall, TradeSide,
    TradeStop, Visit,
};
// Expose the same vitals types to simulation, saves and replication.
pub use vitals::{
    DamageCause, Exposure, FallTracker, Nourishment, Nutrition, Vitals,
    VitalsInput,
};
pub use voxels::VoxelLayer;

/// Hours in one day of the world. Every rule that counts in days converts through this, and
/// the calendar of the climate crate takes it from here.
pub const HOURS_PER_DAY: f64 = 24.;

/// Count the days that are left of so many hours, rounded up, and at least one: the last day
/// never ends early, because the server looks at slow things once an hour.
#[expect(clippy::cast_sign_loss, reason = "at least one day is left")]
pub fn days_left(hours: f64) -> u32 {
    (hours / HOURS_PER_DAY).ceil().max(1.) as u32
}

/// Wrap an angle in radians into [-π, π), so that a turn takes the short way. Owner-less
/// math that every animated figure shares.
pub fn wrap_angle(angle: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (angle + PI).rem_euclid(TAU) - PI
}

/// Tell what share of the way to a target an exponential approach with this time constant
/// covers in so many seconds, independent of the frame rate.
pub fn approach(seconds: f32, time: f32) -> f32 {
    1. - (-seconds / time).exp()
}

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

    /// Turn the top 53 of some random bits into a fraction in [0, 1). Rounding can never
    /// reach the end.
    pub fn unit(bits: u64) -> f64 {
        (bits >> 11) as f64 / (1_u64 << 53) as f64
    }

    /// Turn the top 24 of some random bits into a fraction in [0, 1) that survives the
    /// conversion to `f32`.
    pub fn unit_f32(bits: u64) -> f32 {
        (bits >> 40) as f32 / (1_u32 << 24) as f32
    }

    /// Pick a whole number between two others with some random bits. Both are possible.
    pub fn within(bits: u64, [min, max]: [i32; 2]) -> i32 {
        let count = u64::from(max.abs_diff(min)) + 1;
        min.min(max) + (bits % count) as i32
    }
}
