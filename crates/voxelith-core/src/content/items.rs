//! Items follow the blocks, first the inventory form of each block and then all others.
use std::collections::HashMap;
use std::iter;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::Vec3;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use super::{
    BlockModel, BlockRegistry, ContentError, DisplayScale, DisplaySize,
    ItemDisplay, ItemModel,
    blocks::{BlockLinks, Hours},
    model::{ModelFile, Textures},
    pack::{PackFile, PackLoader},
};
use crate::{
    BlockId, Face, Fertilizer, ItemStack, Pot,
    shape::{ModelKind, ShapeFile},
};

/// One-based runtime ID. Zero is reserved for air and never resolves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ItemId(pub u16);

/// An item group shared across packs and independent of negotiated item IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TagId(pub u16);

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    Pickaxe,
    Axe,
    Shovel,
    Knife,
    // Ignition consumes wear separately from mining.
    Firestarter,
    // These two change the blocks that name them, and the last one is a weapon.
    Hoe,
    Hammer,
    Spear,
    // Draws arrows out of the bag of its owner.
    Bow,
    // Catches an animal, which follows whoever holds the other end.
    Rope,
    // Wears down by the blows that it stops.
    Shield,
    // Brings up fish, each of which wears it down.
    Rod,
}

impl ToolKind {
    /// Tell whether a block may ask for this kind of tool to be mined.
    pub(super) fn mines(self) -> bool {
        matches!(self, Self::Pickaxe | Self::Axe | Self::Shovel | Self::Knife)
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolDef {
    pub kind: ToolKind,
    pub tier: u8,
    pub speed: f32,
    pub durability: u16,
}

/// Which part of the body a garment covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GarmentSlot {
    Upper,
    Lower,
    /// Over the clothes, and against blows instead of the cold.
    Armor,
}

impl GarmentSlot {
    /// In the order of the slots in the inventory.
    pub const ALL: [Self; 3] = [Self::Upper, Self::Lower, Self::Armor];
    /// What keeps the body warm, and wears down by the hour.
    pub const CLOTHES: [Self; 2] = [Self::Upper, Self::Lower];

    /// Tell which slot of the inventory it goes into.
    pub fn index(self) -> usize {
        self as usize
    }
}

/// How much of a blow gets through to the body.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Armor {
    /// This much is taken off first.
    pub flat: f32,
    /// And this share of the rest.
    pub share: f32,
}

impl Armor {
    /// Weaken a blow.
    pub fn soften(self, damage: f32) -> f32 {
        (damage - self.flat).max(0.) * (1. - self.share)
    }

    /// Check that some of every hard blow gets through.
    fn is_valid(self) -> bool {
        self.flat.is_finite()
            && self.flat >= 0.
            && (0. ..1.).contains(&self.share)
    }
}

/// How much of a blow from the front a shield stops.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shield {
    /// While it only hangs from the arm.
    pub lowered: f32,
    /// While its owner crouches behind it.
    pub raised: f32,
}

impl Shield {
    /// It covers this much to either side of the view, as a cosine.
    pub const ARC: f64 = 0.5;

    /// Check that crouching is worth it.
    fn is_valid(self) -> bool {
        0. <= self.lowered
            && self.lowered <= self.raised
            && self.raised.is_finite()
    }
}

/// Clothes, which keep a player warm and wear down by the hour. Armour wears down by the
/// blows that hit it.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Garment {
    pub slot: GarmentSlot,
    /// How many degrees it adds while it is in good shape.
    pub warmth: f32,
    /// The game hours on the body, or the blows, that a new one lasts.
    pub life: u16,
    /// Covers the skin of whoever wears it.
    pub texture: PathBuf,
    #[builder(default)]
    pub armor: Option<Armor>,
}

impl Garment {
    /// Below this share of its life a garment gets thin.
    const THIN: f32 = 0.5;
    /// What one portion of material mends, as a part of its whole life.
    const MENDS: u16 = 4;

    /// Tell how many degrees a worn garment still adds.
    pub fn warmth(&self, left: u16) -> f32 {
        let share = f32::from(left) / f32::from(self.life);
        self.warmth * (share / Self::THIN).min(1.)
    }

    /// Patch a garment with one portion of material, unless it is as good as new.
    pub(crate) fn mended(&self, left: u16) -> Option<u16> {
        let patch = self.life.div_ceil(Self::MENDS);
        (left < self.life).then(|| left.saturating_add(patch).min(self.life))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GarmentFile {
    slot: GarmentSlot,
    #[serde(default)]
    warmth: f32,
    /// How long clothes last, and nothing else.
    hours: Option<u16>,
    /// How many blows armour takes, together with what it does to them.
    blows: Option<u16>,
    armor: Option<Armor>,
    texture: String,
}

impl GarmentFile {
    /// Find how long it lasts, unless it mixes up what belongs to clothes and to armour.
    fn life(&self) -> Option<u16> {
        let life = match (self.slot, self.hours, self.blows, self.armor) {
            (GarmentSlot::Armor, None, life, Some(armor)) => {
                life.filter(|_| armor.is_valid() && self.warmth == 0.)
            },
            (GarmentSlot::Upper | GarmentSlot::Lower, life, None, None) => {
                life.filter(|_| self.warmth.is_finite() && self.warmth > 0.)
            },
            _ => None,
        };
        life.filter(|&life| life > 0)
    }
}

/// What an empty vessel becomes when it is filled from a pot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MealVessel {
    pub meal: ItemId,
    /// The most portions that fit in.
    pub portions: u8,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct VesselFile {
    meal: String,
    portions: u8,
}

/// How much health a weapon takes, in the hand and in flight.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeaponDef {
    pub stab: f32,
    #[serde(rename = "throw")]
    pub thrown: f32,
}

impl WeaponDef {
    /// How far a stab reaches from the eye, in blocks.
    pub const REACH: f64 = 3.5;
    /// The shortest time between two stabs of one player.
    pub const STAB_INTERVAL: Duration = Duration::from_millis(800);
    /// How long a player aims before the weapon leaves the hand.
    pub const AIM_DURATION: Duration = Duration::from_millis(600);
    /// How fast a weapon leaves the hand, in blocks per second.
    pub const THROW_SPEED: f32 = 22.;

    /// Check that both ways to use the weapon hurt.
    fn hurts(self) -> bool {
        [self.stab, self.thrown]
            .iter()
            .all(|damage| damage.is_finite() && *damage > 0.)
    }
}

/// How a bow shoots, from the shortest draw to the full one.
#[derive(Debug, Clone, Copy, PartialEq, TypedBuilder)]
pub struct BowDef {
    /// Whatever carries this tag flies from its string.
    pub arrows: TagId,
    pub damage: [f32; 2],
    /// Blocks per second.
    pub speed: [f32; 2],
    /// The largest angle in degrees between the sight and the arrow.
    pub spread: [f32; 2],
    /// The time of a full draw. Holding on any longer changes nothing.
    pub draw: Duration,
}

/// What one arrow does that has been drawn for some time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    pub damage: f32,
    pub speed: f32,
    pub spread: f32,
}

impl BowDef {
    /// A shorter pull only lets the string go slack again.
    pub const SHORTEST: Duration = Duration::from_millis(300);
    /// Nobody aims well on the move.
    pub const MOVING_SPREAD: f32 = 2.;

    /// Tell whether something can fly from the string.
    pub fn fits(&self, stack: &ItemStack, items: &ItemRegistry) -> bool {
        let def = items.def(stack.item);
        def.is_some_and(|def| def.tags.contains(&self.arrows))
    }

    /// Tell how far a bow is drawn, from zero to one.
    pub fn power(&self, held: Duration) -> f32 {
        let span = self.draw.saturating_sub(Self::SHORTEST).as_secs_f32();
        let drawn = held.saturating_sub(Self::SHORTEST).as_secs_f32();
        (drawn / span.max(f32::EPSILON)).min(1.)
    }

    /// Let go of the string, which does nothing after a short pull.
    pub fn release(&self, held: Duration) -> Option<Shot> {
        let power = self.power(held);
        let at = |[weak, full]: [f32; 2]| weak + (full - weak) * power;
        (held >= Self::SHORTEST).then(|| Shot {
            damage: at(self.damage),
            speed: at(self.speed),
            spread: at(self.spread),
        })
    }
}

/// What hangs on the line of a fishing rod in the end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Angling {
    pub catch: ItemId,
    /// How long a bite takes on average where the water is full of fish.
    pub seconds: f32,
}

impl Angling {
    /// How far the float flies.
    pub const REACH: f64 = 8.;
    /// Whoever walks farther away than this tears the line out of the water.
    pub const LENGTH: f64 = 12.;
    /// The fish lets go again after this time.
    pub const BITE: Duration = Duration::from_millis(1500);
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnglingFile {
    catch: String,
    seconds: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BowFile {
    arrows: String,
    damage: [f32; 2],
    speed: [f32; 2],
    spread: [f32; 2],
    seconds: f32,
    #[serde(default)]
    drawn: Vec<DrawnFile>,
}

/// How a bow looks at one stage of its draw.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DrawnFile {
    #[serde(deserialize_with = "ShapeFile::deserialize_model")]
    model: Option<ShapeFile>,
    // The string is thinner than any box.
    cards: Option<String>,
    textures: Textures,
}

impl BowFile {
    /// Check that a longer draw only makes the shot better.
    fn is_valid(&self) -> bool {
        let rises = |[weak, full]: [f32; 2]| {
            weak > 0. && weak <= full && full.is_finite()
        };
        let [wide, narrow] = self.spread;
        rises(self.damage)
            && rises(self.speed)
            && 0. <= narrow
            && narrow <= wide
            && wide <= 45.
            && self.seconds > BowDef::SHORTEST.as_secs_f32()
            && self.seconds <= 10.
    }
}

/// What raw food can do to whoever eats it.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sickness {
    pub chance: f32,
    /// How many game hours one piece adds.
    pub hours: f64,
}

/// The groups of food, each of which nourishes a player on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FoodCategory {
    Protein,
    Vegetable,
    Grain,
    Fruit,
    Dairy,
}

impl FoodCategory {
    /// In the order of the discriminants, which is also the order on the screen.
    pub const ALL: [Self; 5] = [
        Self::Protein,
        Self::Vegetable,
        Self::Grain,
        Self::Fruit,
        Self::Dairy,
    ];

    /// Point to the text that names the group.
    pub fn key(self) -> &'static str {
        match self {
            Self::Protein => "food.protein",
            Self::Vegetable => "food.vegetable",
            Self::Grain => "food.grain",
            Self::Fruit => "food.fruit",
            Self::Dairy => "food.dairy",
        }
    }
}

/// Resolve the decay product once, before any stacks enter simulation.
#[derive(Debug, Clone, Copy, TypedBuilder)]
pub struct FoodDef {
    pub satiety: f32,
    /// A meal has none, because each of its ingredients brings its own.
    #[builder(default)]
    pub category: Option<FoodCategory>,
    /// How much one piece feeds as part of a meal. Nothing else goes into a pot.
    #[builder(default)]
    pub stew: Option<f32>,
    /// Nobody can eat it before it has been in a pot or over a fire.
    #[builder(default)]
    pub cook_only: bool,
    #[builder(default)]
    pub sickness: Option<Sickness>,
    pub fresh_hours: f32,
    pub rot_hours: f32,
    pub rots_into: ItemId,
    /// Multiplies the speed at which it spoils, wherever it is.
    #[builder(default = 1.)]
    pub keeps: f32,
    /// What is left after the first bite of something sealed.
    #[builder(default)]
    pub opens_into: Option<ItemId>,
    /// The empty vessel of what is no meal, such as milk.
    #[builder(default)]
    pub leaves: Option<ItemId>,
}

impl FoodDef {
    // Omitted products always use the base pack, even for third-party foods.
    const DEFAULT_PRODUCT: &str = "base:rot";
    /// Shared duration of one uninterrupted bite on the server and HUD.
    pub const BITE_DURATION: Duration = Duration::from_millis(1500);

    /// Tell a meal, whose stack names what went into it, from any other food.
    pub fn is_meal(&self) -> bool {
        self.category.is_none()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FoodFile {
    satiety: f32,
    category: Option<FoodCategory>,
    stew: Option<f32>,
    #[serde(default)]
    cook_only: bool,
    sickness: Option<Sickness>,
    fresh_hours: f32,
    rot_hours: f32,
    rots_into: Option<String>,
    keeps: Option<f32>,
    opens_into: Option<String>,
    leaves: Option<String>,
}

impl FoodFile {
    /// Validate the decay curve and link even forward or cross-pack references.
    fn resolve(
        &self,
        items: &ItemRegistry,
        file: &PackFile<'_>,
    ) -> Result<FoodDef, ContentError> {
        for (key, value) in [
            ("food.satiety", self.satiety),
            ("food.fresh_hours", self.fresh_hours),
            ("food.rot_hours", self.rot_hours),
            ("food.stew", self.stew.unwrap_or_default()),
        ] {
            if !value.is_finite() || value < 0. {
                return Err(
                    file.invalid(key, "expected a finite nonnegative value")
                );
            }
        }
        if self.category.is_none() && (self.satiety > 0. || self.stew.is_some())
        {
            return Err(file.invalid(
                "food.category",
                "only a meal, which gets its value from its ingredients, has none",
            ));
        }
        if self.sickness.is_some_and(|it| {
            !(0. ..=1.).contains(&it.chance)
                || !it.hours.is_finite()
                || it.hours <= 0.
        }) {
            let reason = "expected a share and positive hours";
            return Err(file.invalid("food.sickness", reason));
        }
        let keeps = self.keeps.unwrap_or(1.);
        if !(keeps > 0. && keeps <= 1.) {
            return Err(
                file.invalid("food.keeps", "expected more than 0 and up to 1")
            );
        }
        if self.opens_into.is_some() && self.category.is_some() {
            return Err(
                file.invalid("food.opens_into", "only a meal can be sealed")
            );
        }
        if self.leaves.is_some()
            && (self.category.is_none() || self.stew.is_some())
        {
            let reason =
                "a meal has its vessel already, and a pot would keep it";
            return Err(file.invalid("food.leaves", reason));
        }
        let link = |key: &str, name: &Option<String>| {
            let name = name.as_deref();
            name.map(|name| file.item(format!("food.{key}"), name, items))
                .transpose()
        };
        let product = self
            .rots_into
            .as_deref()
            .unwrap_or(FoodDef::DEFAULT_PRODUCT);
        Ok(FoodDef::builder()
            .satiety(self.satiety)
            .category(self.category)
            .stew(self.stew)
            .cook_only(self.cook_only)
            .sickness(self.sickness)
            .fresh_hours(self.fresh_hours)
            .rot_hours(self.rot_hours)
            .rots_into(file.item("food.rots_into", product, items)?)
            .keeps(keeps)
            .opens_into(link("opens_into", &self.opens_into)?)
            .leaves(link("leaves", &self.leaves)?)
            .build())
    }
}

/// A handle passes through the block-shaped hand. Other items rest on its surface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemGrip {
    #[default]
    Palm,
    Handle,
}

#[derive(Debug, Clone, TypedBuilder)]
pub struct ItemDef {
    pub code: String,
    pub texture: PathBuf,
    // Keep the six model textures out of the common block-item allocation.
    #[builder(default)]
    pub model: Option<Box<ItemModel>>,
    #[builder(default)]
    pub grip: ItemGrip,
    /// How large it appears outside of the inventory.
    #[builder(default)]
    pub display: ItemDisplay,
    /// Resolve names once so recipe previews need only compare small IDs.
    #[builder(default)]
    pub tags: Box<[TagId]>,
    #[builder(default = 64)]
    pub max_stack: u16,
    #[builder(default)]
    pub tool: Option<ToolDef>,
    #[builder(default)]
    pub weapon: Option<WeaponDef>,
    #[builder(default)]
    pub shield: Option<Shield>,
    #[builder(default)]
    pub bow: Option<BowDef>,
    /// What a bow looks like while it is drawn, from slack to full.
    #[builder(default)]
    pub drawn: Box<[ItemModel]>,
    #[builder(default)]
    pub angling: Option<Angling>,
    #[builder(default)]
    pub food: Option<FoodDef>,
    #[builder(default)]
    pub garment: Option<Garment>,
    #[builder(default)]
    pub fuel_hours: Option<f32>,
    /// What the rack of a fire pit or an oven makes of it.
    #[builder(default)]
    pub cooks_into: Option<ItemId>,
    /// What only an oven makes of it.
    #[builder(default)]
    pub bakes_into: Option<ItemId>,
    /// What a pot makes of it if nothing else is in there.
    #[builder(default)]
    pub boils_into: Option<ItemId>,
    /// Flavors a meal, and feeds this much with each portion without nourishing.
    #[builder(default)]
    pub seasoning: Option<f32>,
    #[builder(default)]
    pub fertilizer: Option<Fertilizer>,
    /// What this empty vessel becomes when a pot fills it.
    #[builder(default)]
    pub holds: Option<MealVessel>,
    #[builder(default, setter(strip_option))]
    pub block: Option<BlockId>,
    /// The block that a right click lays down, while the item keeps its own look.
    #[builder(default)]
    pub places: Option<BlockId>,
}

impl ItemDef {
    /// Something with this share of its life left is about to break.
    const LOW: f32 = 0.15;

    /// Tell how long a new one lasts, in uses of a tool or in the life of a garment.
    pub fn durability(&self) -> Option<u16> {
        let tool = self.tool.map(|tool| tool.durability);
        tool.or_else(|| self.garment.as_ref().map(|garment| garment.life))
    }

    /// Tell whether the owner should soon make another one.
    pub fn is_low(&self, left: u16) -> bool {
        self.durability()
            .is_some_and(|max| f32::from(left) <= f32::from(max) * Self::LOW)
    }

    /// Find out what a bite of this does, unless it is only good for a pot.
    pub fn edible(&self) -> Option<FoodDef> {
        self.food.filter(|food| !food.cook_only)
    }

    /// Tell how much each axis of its model shrinks or grows in the world.
    ///
    /// `native` holds the edges of the model in blocks.
    pub fn display_factors(&self, native: Vec3) -> Vec3 {
        let tool = self.grip == ItemGrip::Handle || self.bow.is_some();
        self.display.factors(native, tool)
    }

    /// Name the block that this item puts into the world.
    pub fn placed(&self) -> Option<BlockId> {
        self.block.or(self.places)
    }

    /// Return the block used to bake an icon unless a sprite overrides it. World geometry is unchanged.
    pub fn icon_block(&self, blocks: &BlockRegistry) -> Option<BlockId> {
        let id = self.block?;
        blocks.def(id)?.art.item_texture.is_none().then_some(id)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemFile {
    code: String,
    texture: String,
    // Model textures are independent of the required flat inventory icon.
    #[serde(default, deserialize_with = "ShapeFile::deserialize_model")]
    model: Option<ShapeFile>,
    // Boxes stay straight. Turned cards add what sticks out, such as loose stalks.
    cards: Option<String>,
    textures: Option<Textures>,
    #[serde(default)]
    grip: ItemGrip,
    // Without a size, tools keep that of their model and all others are equally long.
    display_size: Option<DisplaySize>,
    #[serde(default)]
    display_scale: DisplayScale,
    // Existing item files need no declaration when they belong to no group.
    #[serde(default)]
    tags: Vec<String>,
    max_stack: Option<u16>,
    tool: Option<ToolDef>,
    weapon: Option<WeaponDef>,
    shield: Option<Shield>,
    bow: Option<BowFile>,
    angling: Option<AnglingFile>,
    food: Option<FoodFile>,
    garment: Option<GarmentFile>,
    fuel_hours: Option<Hours>,
    cooks_into: Option<String>,
    bakes_into: Option<String>,
    boils_into: Option<String>,
    seasoning: Option<f32>,
    fertilizer: Option<Fertilizer>,
    holds: Option<VesselFile>,
    places: Option<String>,
}

/// One line of a drop table, rolled independently of the others.
#[derive(Debug, Clone, PartialEq, TypedBuilder)]
pub struct DropEntry {
    pub item: ItemId,
    pub count: RangeInclusive<u16>,
    pub chance: f32,
    /// Only mining with this kind of tool yields the item.
    #[builder(default)]
    pub tool: Option<ToolKind>,
    /// Mining with this kind of tool yields other things instead.
    #[builder(default)]
    pub unless: Option<ToolKind>,
    /// The seed that a harvest gives back, however rich the soil is.
    #[builder(default)]
    pub seed: bool,
}

impl DropEntry {
    /// Check whether a block that was mined with this tool yields the item at all.
    pub fn applies(&self, tool: Option<ToolKind>) -> bool {
        (self.tool.is_none() || self.tool == tool)
            && (self.unless.is_none() || self.unless != tool)
    }

    /// Drop exactly one item every time.
    pub fn one(item: ItemId) -> Self {
        Self::builder().item(item).count(1..=1).chance(1.).build()
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DropFile {
    pub(super) item: String,
    pub(super) count: [u16; 2],
    pub(super) chance: f32,
    pub(super) tool: Option<ToolKind>,
    pub(super) unless: Option<ToolKind>,
    #[serde(default)]
    pub(super) seed: bool,
}

/// What an item file says about other items, until all of them have IDs.
#[derive(TypedBuilder)]
struct ItemLinks<'a> {
    file: PackFile<'a>,
    #[builder(default)]
    food: Option<FoodFile>,
    /// By a fire pit, by an oven and by a pot.
    #[builder(default)]
    heated: [Option<String>; 3],
    #[builder(default)]
    holds: Option<VesselFile>,
    #[builder(default)]
    angling: Option<AnglingFile>,
}

#[derive(Debug, Clone, Default)]
pub struct ItemRegistry {
    defs: Vec<ItemDef>,
    ids: HashMap<String, ItemId>,
    // All packs contribute to one namespace so their ingredients can mix.
    tags: HashMap<String, TagId>,
}

impl ItemRegistry {
    /// The tag of everything that survival players cannot get.
    const CREATIVE: &str = "creative";

    /// Assign the server's one-based IDs while preserving the shared block prefix.
    pub(super) fn reordered(
        &self,
        blocks: &BlockRegistry,
        resolve_block: impl Fn(BlockId) -> Option<BlockId>,
        codes: &[String],
    ) -> Result<Self, ContentError> {
        let missing: Vec<_> = codes
            .iter()
            .filter(|code| self.id(code).is_none())
            .cloned()
            .collect();
        if !missing.is_empty() {
            return Err(ContentError::MissingItems(missing));
        }
        // Cloned item definitions and recipes still refer to the local tag IDs.
        let mut items = Self {
            tags: self.tags.clone(),
            ..Self::default()
        };
        // State-only blocks do not occupy slots in the dense block-item prefix.
        let mut prefix = blocks.iter().filter(|(_, def)| !def.no_item);
        for (index, code) in codes.iter().enumerate() {
            let id = u16::try_from(index + 1).map_err(|_overflow| {
                ContentError::InvalidRegistry("too many items".into())
            })?;
            let mut def = self
                .id(code)
                .and_then(|id| self.def(id))
                .expect("checked item code")
                .clone();
            // A local-only block cannot silently become a standalone server item.
            let block = blocks.id(code);
            if block.is_some() != def.block.is_some()
                || block != prefix.next().map(|(id, _)| id)
                || items.ids.insert(code.clone(), ItemId(id)).is_some()
            {
                return Err(ContentError::InvalidRegistry(format!(
                    "invalid item {code} at ID {id}"
                )));
            }
            def.block = block;
            def.places = def.places.and_then(&resolve_block);
            items.defs.push(def);
        }
        if prefix.next().is_some() {
            return Err(ContentError::InvalidRegistry(
                "missing block items".into(),
            ));
        }
        // The products can appear after their source in the negotiated list.
        let remap =
            |id| {
                let code = &self.def(id).expect("resolved product").code;
                items.ids.get(code).copied().ok_or_else(|| {
                    ContentError::MissingItems(vec![code.clone()])
                })
            };
        for def in &mut items.defs {
            if let Some(food) = &mut def.food {
                food.rots_into = remap(food.rots_into)?;
                food.opens_into = food.opens_into.map(remap).transpose()?;
                food.leaves = food.leaves.map(remap).transpose()?;
            }
            for product in [
                &mut def.cooks_into,
                &mut def.bakes_into,
                &mut def.boils_into,
            ] {
                *product = product.map(remap).transpose()?;
            }
            if let Some(vessel) = &mut def.holds {
                vessel.meal = remap(vessel.meal)?;
            }
            if let Some(angling) = &mut def.angling {
                angling.catch = remap(angling.catch)?;
            }
        }
        Ok(items)
    }

    /// List the raw satiety of every item by ID, with nothing for the unused ID zero.
    pub(super) fn satiety(&self) -> Arc<[f32]> {
        let feeds =
            |def: &ItemDef| def.edible().map_or(0., |food| food.satiety);
        iter::once(0.).chain(self.defs.iter().map(feeds)).collect()
    }

    /// Resolve one-based IDs without allocating a dummy air definition.
    pub fn def(&self, id: ItemId) -> Option<&ItemDef> {
        self.defs.get(usize::from(id.0.checked_sub(1)?))
    }

    /// Look up a fully qualified item code.
    pub fn id(&self, code: &str) -> Option<ItemId> {
        self.ids.get(code).copied()
    }

    /// Look up a shared tag without implicitly declaring it from a recipe.
    pub fn tag(&self, name: &str) -> Option<TagId> {
        self.tags.get(name).copied()
    }

    /// Name a tag again for a text about it.
    pub fn tag_name(&self, tag: TagId) -> Option<&str> {
        let mut names = self.tags.iter();
        names
            .find(|(_, id)| **id == tag)
            .map(|(name, _)| name.as_str())
    }

    /// List what creative players can take: every block, and whatever comes from nowhere
    /// else.
    pub fn catalog(&self) -> impl Iterator<Item = ItemId> {
        self.iter()
            .filter(|(_, def)| def.block.is_some() || self.is_creative(def))
            .map(|(id, _)| id)
    }

    /// Check whether players only ever get an item in creative mode.
    pub fn is_creative(&self, item: &ItemDef) -> bool {
        self.tag(Self::CREATIVE)
            .is_some_and(|tag| item.tags.contains(&tag))
    }

    /// Intern block and standalone item tags in the same deterministic load order.
    fn intern_tags(
        &mut self,
        file: &PackFile<'_>,
        names: &[String],
    ) -> Result<Box<[TagId]>, ContentError> {
        names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                if let Some(tag) = self.tag(name) {
                    return Ok(tag);
                }
                // Tag zero is usable because there is no reserved air tag.
                let id =
                    u16::try_from(self.tags.len()).map_err(|_overflow| {
                        file.invalid(
                            format!("tags[{index}]"),
                            "tag ID exceeds u16 capacity",
                        )
                    })?;
                let tag = TagId(id);
                self.tags.insert(name.clone(), tag);
                Ok(tag)
            })
            .collect()
    }

    /// Count usable items only.
    pub fn len(&self) -> usize {
        self.defs.len()
    }

    /// Report whether the pack contains any usable item.
    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    /// Advertise the one-based runtime order without an air placeholder.
    pub fn codes(&self) -> Vec<String> {
        self.defs.iter().map(|def| def.code.clone()).collect()
    }

    /// Iterate in runtime ID order, skipping the reserved air slot.
    pub fn iter(&self) -> impl Iterator<Item = (ItemId, &ItemDef)> {
        (1..=u16::MAX).map(ItemId).zip(&self.defs)
    }

    /// Reserve a unique code before publishing the next dense ID.
    fn insert(
        &mut self,
        file: &PackFile<'_>,
        def: ItemDef,
    ) -> Result<ItemId, ContentError> {
        let id = u16::try_from(self.defs.len() + 1).map_err(|_overflow| {
            file.invalid("code", "item ID exceeds u16 capacity")
        })?;
        let id = ItemId(id);
        if self.ids.insert(def.code.clone(), id).is_some() {
            return Err(
                file.invalid("code", format!("duplicate item {}", def.code))
            );
        }
        self.defs.push(def);
        Ok(id)
    }

    /// Finish a definition whose references had to wait for other IDs.
    fn def_mut(&mut self, id: ItemId) -> &mut ItemDef {
        self.defs
            .get_mut(usize::from(id.0) - 1)
            .expect("registered item")
    }
}

impl ItemRegistry {
    /// Number the block items in the order of their blocks and the others by their codes.
    pub(super) fn load(
        packs: &[PackLoader],
        blocks: &BlockRegistry,
        block_links: &[BlockLinks<'_>],
    ) -> Result<Self, ContentError> {
        let mut items = Self::default();
        for ((id, def), links) in blocks.iter().skip(1).zip(block_links) {
            // A typo must not hide in a block that has no item yet.
            let display = ItemDisplay::resolve(
                links.block.display_size,
                links.block.display_scale,
                &links.file,
            )?;
            if def.no_item {
                continue;
            }
            // The north face supplies only a fallback path for model items.
            // Even an explicit sprite only replaces the inventory icon.
            let texture =
                def.art.item_texture.as_deref().unwrap_or_else(|| {
                    def.art
                        .textures
                        .get(Face::North as usize)
                        .expect("six faces")
                        .path()
                });
            let carried = def.container.is_some_and(|it| it.carried);
            // Only a real inventory form can declare a recipe tag.
            let tags = items.intern_tags(&links.file, &links.block.tags)?;
            items.insert(
                &links.file,
                ItemDef::builder()
                    .code(def.code.clone())
                    .texture(texture.to_owned())
                    .grip(def.grip)
                    .display(display)
                    .tags(tags)
                    .fuel_hours(links.block.fuel_hours.map(|hours| hours.0))
                    // There is only one place for it on the back.
                    .max_stack(if carried { 1 } else { 64 })
                    .block(id)
                    .build(),
            )?;
        }
        let mut standalone = Vec::new();
        for pack in packs {
            for file in pack.json_files("items")? {
                let mut raw: ItemFile = file.read()?;
                let (food, holds) = (raw.food.take(), raw.holds.take());
                let angling = raw.angling.take();
                let heated = [
                    raw.cooks_into.take(),
                    raw.bakes_into.take(),
                    raw.boils_into.take(),
                ];
                let def = raw.resolve(&file, blocks, &mut items)?;
                // A state without an item still owns its code.
                if blocks.id(&def.code).is_some() {
                    return Err(file.invalid(
                        "code",
                        format!("{} is a block already", def.code),
                    ));
                }
                let links = ItemLinks::builder()
                    .file(file)
                    .food(food)
                    .heated(heated)
                    .holds(holds)
                    .angling(angling)
                    .build();
                standalone.push((def, links));
            }
        }
        standalone.sort_by(|(a, _), (b, _)| a.code.cmp(&b.code));
        let links = standalone
            .into_iter()
            .map(|(def, links)| Ok((items.insert(&links.file, def)?, links)))
            .collect::<Result<Vec<_>, ContentError>>()?;
        for (id, ItemLinks { file, food, .. }) in &links {
            if let Some(food) = food {
                items.def_mut(*id).food = Some(food.resolve(&items, file)?);
            }
        }
        // Only now does every product tell whether it is food itself.
        for (id, links) in &links {
            links.finish(*id, blocks, &mut items)?;
        }
        Ok(items)
    }
}

impl ItemLinks<'_> {
    /// Check what the food becomes once every product is known.
    fn finish(
        &self,
        id: ItemId,
        blocks: &BlockRegistry,
        items: &mut ItemRegistry,
    ) -> Result<(), ContentError> {
        let source = items.def(id).expect("registered item");
        // Conversion replaces a whole stack without wear.
        if let Some(food) = source.food {
            let product = items.def(food.rots_into).expect("linked product");
            let conflict = [
                (
                    product.durability().is_some(),
                    "rot product cannot be a tool or a garment",
                ),
                (product.food.is_some(), "rot product cannot be food"),
                (
                    // Food rots wherever it is, also in a basket.
                    product
                        .block
                        .and_then(|block| blocks.def(block))
                        .and_then(|def| def.container)
                        .is_some_and(|container| container.carried),
                    "rot product cannot go on the back",
                ),
                (
                    product.max_stack < source.max_stack,
                    "rot product must hold a full stack of the source food",
                ),
            ];
            if let Some((_, reason)) =
                conflict.into_iter().find(|(broken, _)| *broken)
            {
                return Err(self.file.invalid("food.rots_into", reason));
            }
        }
        let heated = self.heated.iter().any(Option::is_some);
        if source.food.is_some_and(|food| {
            food.cook_only
                && food.satiety > 0.
                && food.stew.is_none()
                && !heated
        }) {
            let reason = "expected a value for food that has to be cooked";
            return Err(self.file.invalid("food.stew", reason));
        }
        if source.food.is_some() && source.seasoning.is_some() {
            let reason = "food goes into a pot as itself";
            return Err(self.file.invalid("seasoning", reason));
        }
        let is_meal = |id| {
            let food = items.def(id).and_then(|def| def.food);
            food.filter(FoodDef::is_meal)
        };
        // The first bite breaks a seal, or the other portions would go on keeping longer. It
        // never turns one vessel into another.
        if let Some(food) = source.food.filter(FoodDef::is_meal)
            && food
                .opens_into
                .map_or(Some(food), is_meal)
                .is_none_or(|open| {
                    open.keeps < 1. || open.rots_into != food.rots_into
                })
        {
            let reason = "expected an open meal in the same vessel";
            return Err(self.file.invalid("food.opens_into", reason));
        }
        if let Some(VesselFile { meal, portions }) = &self.holds {
            let meal = self.file.item("holds.meal", meal, items)?;
            // The empty vessel has to come back in the end.
            if is_meal(meal).is_none_or(|food| food.rots_into != id) {
                let reason = "expected a meal that rots into this vessel";
                return Err(self.file.invalid("holds.meal", reason));
            }
            let portions = *portions;
            if !(1..=Pot::PORTIONS).contains(&portions.into()) {
                let reason = "expected portions that one pot can fill";
                return Err(self.file.invalid("holds.portions", reason));
            }
            items.def_mut(id).holds = Some(MealVessel { meal, portions });
        }
        if let Some(AnglingFile { catch, seconds }) = &self.angling {
            let catch = self.file.item("angling.catch", catch, items)?;
            let rod = items.def(id).and_then(|def| def.tool);
            if rod.is_none_or(|it| it.kind != ToolKind::Rod)
                || !(0.1..=600.).contains(seconds)
            {
                let reason = "expected a rod, and 0.1 to 600 seconds";
                return Err(self.file.invalid("angling", reason));
            }
            let seconds = *seconds;
            items.def_mut(id).angling = Some(Angling { catch, seconds });
        }
        let [roast, bake, boil] = &self.heated;
        type Product = fn(&mut ItemDef) -> &mut Option<ItemId>;
        let heated: [(_, _, Product); 3] = [
            ("cooks_into", roast, |def| &mut def.cooks_into),
            ("bakes_into", bake, |def| &mut def.bakes_into),
            ("boils_into", boil, |def| &mut def.boils_into),
        ];
        for (key, name, field) in heated {
            let Some(name) = name else { continue };
            let product = self.file.item(key, name, items)?;
            let made = items.def(product).expect("linked product");
            // Nothing but food comes off a rack, while a pot can boil down to anything.
            if key != "boils_into" && made.food.is_none() {
                return Err(self.file.invalid(key, "expected a food product"));
            }
            // It leaves the pot all at once.
            if key == "boils_into"
                && usize::from(made.max_stack)
                    < Pot::SLOTS * usize::from(Pot::PORTIONS)
            {
                let reason =
                    "expected a product of which a full pot is one stack";
                return Err(self.file.invalid(key, reason));
            }
            *field(items.def_mut(id)) = Some(product);
        }
        Ok(())
    }
}

impl ItemFile {
    /// Validate tools, resolve icons and share the block items' tag namespace.
    fn resolve(
        mut self,
        file: &PackFile<'_>,
        blocks: &BlockRegistry,
        items: &mut ItemRegistry,
    ) -> Result<ItemDef, ContentError> {
        // Only an omitted limit may inherit the tool default.
        let max_stack = self.max_stack.unwrap_or(
            if self.tool.is_some() || self.garment.is_some() {
                1
            } else {
                64
            },
        );
        let garment = self.garment.as_ref();
        let conflict = [
            (
                self.tool.is_some() && max_stack != 1,
                "max_stack",
                "tools require a stack limit of 1",
            ),
            (
                garment.is_some() && (max_stack != 1 || self.tool.is_some()),
                "garment",
                "clothes are no tools and do not stack",
            ),
            (
                garment.is_some_and(|it| it.life().is_none()),
                "garment",
                "expected warm clothes with hours, or armor with blows",
            ),
            (
                self.shield.is_some_and(|it| {
                    !it.is_valid()
                        || self
                            .tool
                            .is_none_or(|it| it.kind != ToolKind::Shield)
                }),
                "shield",
                "expected a tool of this kind that stops more when it is raised",
            ),
            (max_stack == 0, "max_stack", "expected positive stack limit"),
            // The drawing hand reaches for the string of a bow in its usual size.
            (
                self.bow.is_some() && self.display_size.is_some(),
                "display_size",
                "a bow always has the size of its model",
            ),
            (
                self.bow.is_some()
                    && self.display_scale != DisplayScale::default(),
                "display_scale",
                "a bow always has the size of its model",
            ),
            (
                self.cards.is_some() && self.model.is_none(),
                "cards",
                "expected a model for cards",
            ),
            (
                self.tool.is_some_and(|tool| {
                    !tool.speed.is_finite() || tool.speed <= 0.
                }),
                "tool.speed",
                "expected positive finite speed",
            ),
            (
                self.tool.is_some_and(|tool| tool.durability == 0),
                "tool.durability",
                "expected positive durability",
            ),
            (
                self.seasoning.is_some_and(|it| !it.is_finite() || it < 0.),
                "seasoning",
                "expected a finite nonnegative value",
            ),
            (
                self.fertilizer.is_some_and(|it| !it.is_useful()),
                "fertilizer",
                "expected finite nonnegative values that fit on farmland",
            ),
            (
                self.weapon.is_some() && self.tool.is_none(),
                "weapon",
                "a weapon wears down, so it has to be a tool",
            ),
            (
                self.weapon.is_some_and(|weapon| !weapon.hurts()),
                "weapon",
                "expected positive finite damage",
            ),
            (
                self.bow.as_ref().is_some_and(|bow| {
                    self.tool.is_none()
                        || self.weapon.is_some()
                        || !bow.is_valid()
                }),
                "bow",
                "expected a tool that shoots better the longer it is drawn",
            ),
        ];
        if let Some((_, key, reason)) =
            conflict.into_iter().find(|(broken, ..)| *broken)
        {
            return Err(file.invalid(key, reason));
        }
        let drawn = self.bow.iter_mut().flat_map(|bow| bow.drawn.drain(..));
        let resolve = |shape, textures: &Textures, cards: Option<String>| {
            let kind = ModelKind::Item;
            let mut model =
                ModelFile { file, kind }.resolve(shape, textures)?;
            model.cards = cards
                .map(|name| BlockModel::load(&file.model("cards", &name)?))
                .transpose()?;
            Ok::<_, ContentError>(model)
        };
        let drawn = drawn
            .enumerate()
            .map(|(stage, it)| {
                let shape = it.model.ok_or_else(|| {
                    let key = format!("bow.drawn[{stage}].model");
                    file.invalid(key, "expected a model for every stage")
                })?;
                resolve(shape, &it.textures, it.cards)
            })
            .collect::<Result<_, _>>()?;
        // Keep malformed model pairs from silently degrading to a sprite.
        let model = match (self.model, self.textures) {
            // Empty block shapes are valid, but a declared item model must render geometry.
            (Some(shape), _) if shape.shape.boxes().is_empty() => {
                return Err(
                    file.invalid("model.boxes", "expected at least one box")
                );
            },
            (Some(shape), Some(textures)) => {
                Some(Box::new(resolve(shape, &textures, self.cards)?))
            },
            (Some(_), None) => {
                return Err(file
                    .invalid("textures", "expected face textures for model"));
            },
            (None, Some(_)) => {
                return Err(
                    file.invalid("model", "expected a model for textures")
                );
            },
            (None, None) => None,
        };
        Ok(ItemDef::builder()
            .code(file.code(&self.code))
            .texture(file.texture("texture", &self.texture)?)
            .model(model)
            .grip(self.grip)
            .display(ItemDisplay::resolve(
                self.display_size,
                self.display_scale,
                file,
            )?)
            .tags(items.intern_tags(file, &self.tags)?)
            .max_stack(max_stack)
            .tool(self.tool)
            .weapon(self.weapon)
            .shield(self.shield)
            .drawn(drawn)
            .bow(
                self.bow
                    .map(|bow| {
                        let tag = std::slice::from_ref(&bow.arrows);
                        let tags = items.intern_tags(file, tag)?;
                        Ok::<_, ContentError>(
                            BowDef::builder()
                                .arrows(*tags.first().expect("one tag"))
                                .damage(bow.damage)
                                .speed(bow.speed)
                                .spread(bow.spread)
                                .draw(Duration::from_secs_f32(bow.seconds))
                                .build(),
                        )
                    })
                    .transpose()?,
            )
            .garment(
                self.garment
                    .map(|it| {
                        let texture =
                            file.texture("garment.texture", &it.texture)?;
                        Ok::<_, ContentError>(
                            Garment::builder()
                                .slot(it.slot)
                                .warmth(it.warmth)
                                .life(it.life().expect("checked above"))
                                .texture(texture)
                                .armor(it.armor)
                                .build(),
                        )
                    })
                    .transpose()?,
            )
            .fuel_hours(self.fuel_hours.map(|hours| hours.0))
            .seasoning(self.seasoning)
            .fertilizer(self.fertilizer)
            .places(
                self.places
                    .map(|name| file.block("places", &name, blocks))
                    .transpose()?,
            )
            .build())
    }
}
