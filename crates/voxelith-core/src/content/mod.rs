//! Strict content pack schemas, local textures and cross-pack colormaps.
mod animals;
mod apiary;
mod berries;
mod blocks;
mod card;
mod castings;
mod colormap;
mod crops;
mod def;
mod display;
mod handbook;
mod hearths;
mod index;
mod items;
mod kilns;
mod lang;
mod looks;
mod meals;
mod metals;
mod model;
mod motions;
mod pack;
mod particles;
mod patterns;
mod power;
mod processing;
mod recipes;
mod registry;
mod role;
mod smithing;
mod stables;
mod steeping;
mod straps;
mod traders;
mod traps;
mod variants;

use std::path::{MAIN_SEPARATOR, Path, PathBuf};

pub use animals::{
    AnimalBook, AnimalDef, AnimalId, Call, Gait, Habit, Husbandry, Laying,
    Milk, Predator, Prowl, Territory, Wool, Yield,
};
pub use berries::{Berry, Climate, Habitat};
pub use card::{BlockModel, ModelCard};
pub use castings::CastBook;
use colormap::Colormaps;
pub use colormap::{BlockTint, Colormap, ColormapId, SeasonTint, TintSample};
pub use crops::{Crop, WildCrop};
use def::Remap;
pub use def::{
    Bellows, BlockArt, BlockCraft, BlockDef, BlockMining, BlockOverlay,
    BlockPlant, BlockState, BlockSupport, Climb, Container, Duct, Flow,
    Furniture, Partner, Regrowth, RenderLayer, WaterUse, WindMode,
};
pub use display::{DisplayScale, DisplaySize, ItemDisplay};
use glam::{DVec3, IVec3};
pub(crate) use handbook::Quotable;
pub use handbook::{
    Goal, Guide, GuideText, GuideWriter, Handbook, Page, Paragraph, Step, Way,
    Ways,
};
pub use items::{
    Angling, Armor, Bait, BowDef, Crucible, DropEntry, FishSize, FoodCategory,
    FoodDef, FoodKind, Force, Garment, GarmentSlot, Gear, Heat, ItemDef,
    ItemGrip, ItemId, ItemRegistry, Junk, Loot, LootEntry, MealVessel, Pan,
    Panful, PlainFood, Shield, Shot, Sickness, SwordDef, TagId, Thrust,
    ToolDef, ToolKind, WeaponDef,
};
pub use lang::Translations;
pub use meals::{MealBook, MealRecipe, MixError};
pub use metals::{Metal, MetalBook, Molten};
pub(crate) use model::TextureName;
pub use model::{ItemModel, TextureRef};
pub use motions::MotionBook;
use pack::{Known, PackBook, PackLoader};
pub use particles::{ParticleColor, Particles};
pub use patterns::PatternBook;
use patterns::PatternLinks;
pub use power::{Decay, PowerBook, Slide};
pub use processing::{Process, ProcessBook, ProcessId};
pub(crate) use recipes::RecipeGrid;
pub use recipes::{Ingredient, Recipe, RecipeBook, RecipeInput, RecipeShape};
pub use registry::{BlockAttachments, BlockRegistry};
pub use role::BlockRole;
pub use smithing::SmithingBook;
pub use stables::{StableBook, StoreKind};
pub use steeping::{LiquidBook, Steep, SteepBook, Vessel};
pub use straps::{StrapBook, StrapKind};
use thiserror::Error;
pub use traders::{Lead, Trader, TraderBook, Ware, Wares};
pub use traps::{Trap, TrapBook};
use typed_builder::TypedBuilder;

use crate::{
    Aabb, Apiary, Blank, BlockId, BlockPos, CellState, FireContent, ItemStack,
    Kiln, Work,
};

#[derive(Debug, Error)]
pub enum ContentError {
    #[error("{}: {source}", Self::place(file))]
    Io {
        file: PathBuf,
        source: std::io::Error,
    },
    #[error("{} at {path}: {source}", Self::place(file))]
    Json {
        file: PathBuf,
        path: String,
        source: serde_json::Error,
    },
    // Semantic errors need the same field context as serde failures.
    #[error("{} at {path}: {reason}", Self::place(file))]
    Invalid {
        file: PathBuf,
        path: String,
        reason: String,
    },
    #[error("missing blocks: {0:?}")]
    MissingBlocks(Vec<String>),
    #[error("missing items: {0:?}")]
    MissingItems(Vec<String>),
    #[error(
        "no pack on both sides tells how fires burn, with all that it takes"
    )]
    MissingFire,
    #[error("invalid block registry: {0}")]
    InvalidRegistry(String),
}

impl ContentError {
    /// Spell a path with slashes on every system, as packs and their documentation do.
    fn place(file: &Path) -> String {
        file.display().to_string().replace(MAIN_SEPARATOR, "/")
    }
}

/// A single ID space for all references resolved during pack loading.
///
/// The builder asks for every field, although packs can do without most of them. A new kind
/// of content therefore does not compile until both the loader and
/// [`reordered`](Content::reordered) fill it in.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Content {
    pub blocks: BlockRegistry,
    pub items: ItemRegistry,
    pub recipes: RecipeBook,
    /// What a pot on a fire pit makes. Packs can do without any.
    pub meals: MealBook,
    /// What players melt, cast and forge. Packs can do without any.
    pub metals: MetalBook,
    /// What hammers make of ingots. Packs can do without any.
    pub smithing: SmithingBook,
    /// What comes out of moulds. Packs can do without any.
    pub castings: CastBook,
    /// What players do at querns, presses and bins. Packs can do without any.
    pub processing: ProcessBook,
    /// What carries liquids, and where they come from. Packs can do without any.
    pub liquids: LiquidBook,
    /// What comes of things in a barrel. Packs can do without any.
    pub steeping: SteepBook,
    /// Shafts, gears, windmills and machines. Packs can do without any.
    pub power: PowerBook,
    /// Belts and chains. Packs can do without any.
    pub straps: StrapBook,
    pub patterns: PatternBook,
    pub animals: AnimalBook,
    pub traps: TrapBook,
    /// Troughs, nests and dung. Packs can do without any.
    pub stables: StableBook,
    /// Who trades with players. Packs can do without any.
    pub traders: TraderBook,
    /// Packs can do without bees.
    #[builder(default)]
    pub bees: Option<Apiary>,
    /// Packs can do without one, and then raw pottery stays raw.
    #[builder(default)]
    pub kiln: Option<Kiln>,
    /// Packs can do without one, but nobody can play with them alone.
    #[builder(default)]
    pub fire: Option<FireContent>,
    /// The guides that packs have written. Pages about items need no file.
    pub handbook: Handbook,
    /// How the traveller moves. Peers may have different ones.
    pub motions: MotionBook,
    /// Equal on two peers whose packs say the same about everything that both of them
    /// decide.
    pub fingerprint: u64,
}

impl Content {
    /// Load every pack. Each step may refer to anything of the steps before it.
    pub fn load(content_root: &Path) -> Result<Self, ContentError> {
        let packs = PackLoader::discover(content_root)?;
        let colormaps = Colormaps::load(&packs)?;
        let patterns = PatternLinks::load(&packs)?;
        let (mut blocks, links) =
            BlockRegistry::load(&packs, colormaps, &patterns)?;
        let mut items = ItemRegistry::load(&packs, &blocks, &links)?;
        for (def, links) in blocks.defs.iter_mut().skip(1).zip(&links) {
            def.mining.drops = links.drops(def, &items)?;
            def.mining.loot = links.loot(&items)?;
            if let Some(container) = &mut def.container {
                container.sections = links.sections(&items)?;
            }
        }
        blocks.link_berries(&links, &items)?;
        blocks.link_crops(&packs, &items)?;
        blocks.link_food(items.satiety());
        let patterns = PatternBook::link(patterns, &blocks, &items)?;
        let known = Known {
            blocks: &blocks,
            links: &links,
            items: &items,
        };
        let kiln = <Option<Kiln>>::load(&packs, known)?;
        if let Some(kiln) = &kiln {
            blocks.link_kiln(kiln);
        }
        let known = Known {
            blocks: &blocks,
            links: &links,
            items: &items,
        };
        let fire = <Option<FireContent>>::load(&packs, known)?;
        let recipes = RecipeBook::load(&packs, known)?;
        let meals = MealBook::load(&packs, known)?;
        meals.check_seasonings(&items)?;
        let metals = MetalBook::load(&packs, known)?;
        let smithing = SmithingBook::load(&packs, &items, &metals)?;
        let castings = CastBook::load(&packs, known, &patterns, &metals)?;
        let processing = ProcessBook::load(&packs, known)?;
        let liquids = LiquidBook::load(&packs, known)?;
        let steeping = SteepBook::load(&packs, known)?;
        let power = PowerBook::load(&packs, known, &processing)?;
        let straps = StrapBook::load(&packs, known)?;
        let animals = AnimalBook::load(&packs, known)?;
        let traps = TrapBook::load(&packs, known)?;
        let stables = StableBook::load(&packs, known)?;
        let traders = TraderBook::load(&packs, known)?;
        let bees = <Option<Apiary>>::load(&packs, known)?;
        let handbook = Handbook::load(&packs, known)?;
        let motions = MotionBook::load(&packs, known)?;
        items.link_moulds(&castings);
        let content = Self::builder()
            .blocks(blocks)
            .items(items)
            .recipes(recipes)
            .meals(meals)
            .metals(metals)
            .smithing(smithing)
            .castings(castings)
            .processing(processing)
            .liquids(liquids)
            .steeping(steeping)
            .power(power)
            .straps(straps)
            .patterns(patterns)
            .fire(fire.map(|fire| fire.with_kiln(kiln.as_ref())))
            .kiln(kiln)
            .animals(animals)
            .traps(traps)
            .stables(stables)
            .traders(traders)
            .bees(bees)
            .handbook(handbook)
            .motions(motions)
            .fingerprint(PackLoader::fingerprint(&packs))
            .build();
        content.check_roles(&packs)?;
        content.check_liquids()?;
        Ok(content)
    }

    /// Append the boxes that a player can aim at in this cell, and name the block that owns
    /// them. A stab stops at the same boxes, whether or not a body could pass.
    ///
    /// The shape of a blank depends on the work so far.
    pub fn selection_boxes(
        &self,
        pos: BlockPos,
        blank: Option<Blank>,
        cell: impl Fn(BlockPos) -> Option<CellState>,
        out: &mut Vec<Aabb>,
    ) -> BlockPos {
        let blocks = &self.blocks;
        let target = |at| Some(blocks.target(cell(at)?));
        // Clay grows out of the shape that its block has in the content pack.
        if let Some(blank) = blank
            && let Some(block) = target(pos)
            && let Some(pattern) = self.patterns.get(block, blank.output)
        {
            out.push(pattern.bounds(&blank).to_aabb(pos));
            return pos;
        }
        let definition = |at| {
            let id = target(at).filter(|&id| id != BlockId::AIR)?;
            blocks.def(id)
        };
        let Some(def) = definition(pos) else {
            return pos;
        };
        // A horizontal ray can enter a pad without visiting the cell that stores it.
        // Only a floating shape may be selected through the liquid beneath it.
        let (owner, shape, offset) = if def.fluid {
            let above = BlockPos(pos.0 + IVec3::Y);
            let Some(plant) = definition(above) else {
                return pos;
            };
            let offset = plant.shape.fluid_offset(|| true);
            if offset == 0. {
                return pos;
            }
            (above, &plant.shape, offset)
        } else {
            let offset = def.shape.fluid_offset(|| {
                cell(BlockPos(pos.0 - IVec3::Y))
                    .is_some_and(|below| blocks.is_fluid(below.block))
            });
            (pos, &def.shape, offset)
        };
        // Clip horizontal plant offsets before applying the vertical waterline shift.
        let shift = DVec3::Y * f64::from(offset);
        out.extend(shape.selection_aabbs(owner).map(|b| b.translated(shift)));
        owner
    }

    /// Append the box around the metal on an anvil, which a player aims at as well.
    pub fn metal_box(
        &self,
        pos: BlockPos,
        metal: Option<&ItemStack>,
        cell: impl Fn(BlockPos) -> Option<CellState>,
        out: &mut Vec<Aabb>,
    ) {
        let bounds = metal.and_then(|stack| {
            let block = self.blocks.def(self.blocks.target(cell(pos)?))?;
            let piece = self.workpiece(stack)?;
            piece.bar().bounds(block.working_face())
        });
        out.extend(bounds.map(|bounds| bounds.to_aabb(pos)));
    }

    /// Tell what a player can store in an item that goes on the back, and nowhere else.
    pub fn carrier(&self, item: ItemId) -> Option<Container> {
        let block = self.blocks.def(self.items.def(item)?.block?)?;
        block.container.filter(|container| container.carried)
    }

    /// Tell what can be made of an item that becomes a blank when it is laid down.
    pub fn becomes_blank(&self, item: &ItemDef) -> Option<Work> {
        self.blocks.work(item.placed()?)
    }

    /// Resolve both Welcome tables together so prediction never mixes local and wire IDs.
    pub fn reordered(
        &self,
        block_codes: &[String],
        item_codes: &[String],
    ) -> Result<Self, ContentError> {
        // Blocks refer to items and items to blocks. Items only need the block IDs, so the
        // blocks wait for them with their own references.
        let mut blocks = self.blocks.select(block_codes)?;
        let resolve_block = |id| blocks.id(&self.blocks.def(id)?.code);
        let items = self.items.reordered(&blocks, resolve_block, item_codes)?;
        let resolve = |id| items.id(&self.items.def(id)?.code);
        let ids = Remap {
            block: &resolve_block,
            item: &resolve,
        };
        let kiln = self.kiln.remapped(&ids);
        let fire = self.fire.remapped(&ids);
        let content = Self::builder()
            .recipes(self.recipes.remapped(&ids))
            .meals(self.meals.remapped(&ids))
            .metals(self.metals.remapped(&ids))
            .smithing(self.smithing.remapped(&ids))
            .castings(self.castings.remapped(&ids))
            .processing(self.processing.remapped(&ids))
            .liquids(self.liquids.remapped(&ids))
            .steeping(self.steeping.remapped(&ids))
            .power(self.power.remapped(&ids))
            .straps(self.straps.remapped(&ids))
            .patterns(self.patterns.remapped(&ids))
            .fire(fire.map(|fire| fire.with_kiln(kiln.as_ref())))
            .kiln(kiln)
            .animals(self.animals.remapped(&ids))
            .traps(self.traps.remapped(&ids))
            .stables(self.stables.remapped(&ids))
            .traders(self.traders.remapped(&ids))
            .bees(self.bees.remapped(&ids))
            .handbook(self.handbook.remapped(&ids))
            .motions(self.motions.remapped(&ids))
            .fingerprint(self.fingerprint);
        blocks.remap(&self.blocks, resolve, items.satiety());
        Ok(content.blocks(blocks).items(items).build())
    }
}
