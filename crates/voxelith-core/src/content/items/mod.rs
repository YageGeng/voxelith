//! Items follow the blocks, first the inventory form of each block and then all others.
mod angling;
mod drops;
mod file;
mod food;
mod garment;
mod gear;
mod loot;
mod panning;
mod registry;

use std::path::PathBuf;

pub use angling::{Angling, Bait, FishSize, Junk};
pub use drops::DropEntry;
pub(super) use drops::DropFile;
pub use food::{
    FoodCategory, FoodDef, FoodKind, MealVessel, PlainFood, Sickness,
};
pub use garment::{Armor, Garment, GarmentSlot};
pub use gear::{
    BowDef, Force, Gear, Shield, Shot, SwordDef, Thrust, ToolDef, ToolKind,
    WeaponDef,
};
use glam::Vec3;
pub(super) use loot::LootFile;
pub use loot::{Loot, LootEntry};
pub use panning::{Pan, Panful};
pub use registry::ItemRegistry;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use super::{
    BlockRegistry, ContentError, ItemDisplay, ItemModel, Metal, Quotable,
};
use crate::{BlockId, Coal, Dye, Fertilizer, ItemStack, Quality, ShapeBox};

/// One-based runtime ID. Zero is reserved for air and never resolves.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
)]
pub struct ItemId(pub u16);

/// An item group shared across packs and independent of negotiated item IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TagId(pub u16);

/// A handle passes through the block-shaped hand. Other items rest on its surface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemGrip {
    #[default]
    Palm,
    Handle,
}

/// What becomes of something over a fire.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Heat {
    /// What the rack of a fire pit or an oven makes of it.
    pub cooks_into: Option<ItemId>,
    /// What only an oven makes of it.
    pub bakes_into: Option<ItemId>,
    /// What a pot makes of it if nothing else is in there.
    pub boils_into: Option<ItemId>,
}

/// A pot in which metal melts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crucible {
    /// How many units of metal it holds.
    pub units: u16,
    /// The room that the metal fills, in the cell of the model. Without it nobody sees any.
    pub metal: Option<ShapeBox>,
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
    pub food: Option<FoodDef>,
    #[builder(default)]
    pub garment: Option<Garment>,
    #[builder(default)]
    pub fuel_hours: Option<f32>,
    /// What one piece does in a forge or a furnace, which only coal is good for.
    #[builder(default)]
    pub coal: Option<Coal>,
    #[builder(default)]
    pub crucible: Option<Crucible>,
    /// How often this mould can be filled.
    #[builder(default)]
    pub uses: Option<u16>,
    #[builder(default)]
    pub heat: Heat,
    /// Flavors a meal, and feeds this much with each portion without nourishing.
    #[builder(default)]
    pub seasoning: Option<f32>,
    #[builder(default)]
    pub fertilizer: Option<Fertilizer>,
    /// How well it works on the hook of a fishing rod.
    #[builder(default)]
    pub bait: Option<Bait>,
    /// What this empty vessel becomes when a pot fills it.
    #[builder(default)]
    pub holds: Option<MealVessel>,
    /// What this empty pan washes.
    #[builder(default)]
    pub pan: Option<Pan>,
    /// What this full pan has in it.
    #[builder(default)]
    pub panful: Option<Panful>,
    #[builder(default, setter(strip_option))]
    pub block: Option<BlockId>,
    /// The block that a right click lays down, while the item keeps its own look.
    #[builder(default)]
    pub places: Option<BlockId>,
    /// What a hammer makes of one piece of ore. Nothing else tells how much is in there.
    #[builder(default)]
    pub crushes: Option<(ItemId, u16)>,
    /// The bits of metal in a new one, by which players repair it and take it apart.
    #[builder(default)]
    pub contains: Option<(ItemId, u16)>,
    /// The color that one portion of this gives to clothes.
    #[builder(default)]
    pub dye: Option<Dye>,
    /// Whether a dye gives its color to this.
    #[builder(default)]
    pub dyeable: bool,
}

impl Quotable for ItemDef {
    /// Tell in percent how much of its metal something needs for a repair, and how much of it
    /// a chisel gets out again.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "patch" => Self::percent(1. / f32::from(Self::PATCHES)),
            "salvage" => Self::SALVAGED.into(),
            _ => return None,
        })
    }

    /// Tell a property of the item itself, or else of what it is good for.
    fn quote(&self, field: &str) -> Option<String> {
        match field {
            "seasoning" => Some(self.seasoning?.to_string()),
            "fuel" => Some(self.fuel_hours?.to_string()),
            "holds" => Some(self.crucible?.units.to_string()),
            "ingots" => Some((self.crucible?.units / Metal::INGOT).to_string()),
            // Tools and garments count theirs on their own.
            "crushed" => Some(self.crushes?.1.to_string()),
            "patch" => Some(self.patch()?.1.to_string()),
            "uses" if self.uses.is_some() => Some(self.uses?.to_string()),
            "portions" => Some(self.holds?.portions.to_string()),
            _ => self
                .food
                .quote(field)
                .or_else(|| self.coal.quote(field))
                .or_else(|| self.tool.quote(field))
                .or_else(|| self.garment.quote(field))
                .or_else(|| self.fertilizer.quote(field))
                .or_else(|| self.bait.quote(field))
                .or_else(|| self.pan.quote(field))
                .or_else(|| self.panful.quote(field)),
        }
    }
}

impl ItemDef {
    /// Something with this share of its life left is about to break.
    const LOW: f32 = 0.15;
    /// The percent of its metal that a chisel gets out of something.
    const SALVAGED: u16 = 70;
    /// So many repairs take as much metal as a new one.
    const PATCHES: u16 = 4;

    /// Tell whether nothing sets one of these apart from another. Then a number is enough to
    /// remember many of them, as a furnace does.
    pub(super) fn is_uniform(&self) -> bool {
        self.crucible.is_none()
            && self.durability().is_none()
            && self.food.is_none()
    }

    /// Tell how long a new one lasts, in uses of a tool or a mould, in the life of a garment or
    /// in the stretches that wash a pan clean.
    pub fn durability(&self) -> Option<u16> {
        self.lasts(Quality::Plain)
    }

    /// Tell the same for one of this quality, which only makes a difference to a tool.
    pub fn lasts(&self, quality: Quality) -> Option<u16> {
        let tool = self.tool.as_ref();
        tool.map(|tool| quality.uses(tool.durability))
            .or_else(|| self.garment.as_ref().map(|garment| garment.life))
            .or_else(|| self.panful.as_ref().map(|load| load.stretches))
            .or(self.uses)
    }

    /// Tell whether the owner should soon make another one, or repair this one.
    pub fn is_low(&self, stack: &ItemStack) -> bool {
        stack
            .durability
            .zip(stack.lasts(self))
            .is_some_and(|(left, max)| {
                f32::from(left) <= f32::from(max) * Self::LOW
            })
    }

    /// Tell which bits a chisel gets out of it, whatever state it is in. The rest is lost.
    pub fn salvage(&self) -> Option<(ItemId, u16)> {
        let (bits, count) = self.contains?;
        // No chisel takes itself apart, nor another one that the same recipe could hold.
        let chisel = self.gear().map(Gear::kind) == Some(ToolKind::Chisel);
        let left = count.saturating_mul(Self::SALVAGED) / 100;
        (!chisel && left > 0).then_some((bits, left))
    }

    /// Tell how many bits one repair takes, if anything like this wears down.
    pub fn patch(&self) -> Option<(ItemId, u16)> {
        let (bits, count) = self.contains?;
        self.durability()?;
        Some((bits, count.div_ceil(Self::PATCHES)))
    }

    /// Find out what a bite of this does, unless it is only good for a pot.
    pub fn edible(&self) -> Option<FoodDef> {
        self.food.filter(|food| {
            food.plain().is_none_or(|food| food.satiety.is_some())
        })
    }

    /// Lend every model of it: the one at rest, those of a bow that is drawn, and the float
    /// of a rod.
    pub fn models(&self) -> impl Iterator<Item = &ItemModel> {
        let drawn = self.gear().map_or(&[][..], Gear::drawn);
        let float = self.gear().and_then(Gear::float);
        self.model.as_deref().into_iter().chain(drawn).chain(float)
    }

    /// Tell what kind of tool it is, with everything that only this kind has.
    pub fn gear(&self) -> Option<&Gear> {
        self.tool.as_ref().map(|tool| &tool.gear)
    }

    /// Translate every ID. A server without one of the products would turn food into
    /// nothing, so it is refused.
    fn remap(
        &mut self,
        blocks: impl Fn(BlockId) -> Option<BlockId>,
        product: impl Fn(ItemId) -> Result<ItemId, ContentError>,
    ) -> Result<(), ContentError> {
        let Self {
            tool,
            food,
            heat:
                Heat {
                    cooks_into,
                    bakes_into,
                    boils_into,
                },
            holds,
            pan,
            panful,
            block,
            places,
            crushes,
            contains,
            code: _,
            texture: _,
            model: _,
            grip: _,
            display: _,
            // Tags keep their local IDs in every registry.
            tags: _,
            max_stack: _,
            garment: _,
            fuel_hours: _,
            coal: _,
            crucible: _,
            uses: _,
            seasoning: _,
            fertilizer: _,
            bait: _,
            dye: _,
            dyeable: _,
        } = self;
        *block = block.and_then(&blocks);
        *places = places.and_then(&blocks);
        if let Some(food) = food {
            food.remap(&product)?;
        }
        if let Some(ToolDef {
            gear,
            tier: _,
            speed: _,
            durability: _,
            sweep: _,
        }) = tool
        {
            gear.remap(&product)?;
        }
        if let Some(MealVessel { meal, portions: _ }) = holds {
            *meal = product(*meal)?;
        }
        if let Some(pan) = pan {
            pan.remap(&product)?;
        }
        if let Some(load) = panful {
            load.remap(&product)?;
        }
        // Without its product a piece of ore just stays whole.
        *crushes = crushes
            .and_then(|(item, count)| Some((product(item).ok()?, count)));
        *contains = contains
            .and_then(|(bits, count)| Some((product(bits).ok()?, count)));
        for into in [cooks_into, bakes_into, boils_into] {
            *into = into.map(&product).transpose()?;
        }
        Ok(())
    }

    /// Tell how much each axis of its model shrinks or grows in the world.
    ///
    /// `native` holds the edges of the model in blocks.
    pub fn display_factors(&self, native: Vec3) -> Vec3 {
        let tool = self.grip == ItemGrip::Handle
            || matches!(self.gear(), Some(Gear::Bow { .. }));
        let usual = if self.block.is_some() {
            ItemDisplay::BLOCK
        } else {
            ItemDisplay::LONGEST
        };
        self.display.factors(native, (!tool).then_some(usual))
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
