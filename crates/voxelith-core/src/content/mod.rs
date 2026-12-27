//! Strict content pack schemas, local textures and cross-pack colormaps.
mod animals;
mod apiary;
mod berries;
mod blocks;
mod card;
mod colormap;
mod crops;
mod def;
mod display;
mod handbook;
mod items;
mod kilns;
mod lang;
mod looks;
mod meals;
mod model;
mod pack;
mod particles;
mod patterns;
mod processing;
mod recipes;
mod registry;
mod stables;
mod traps;
mod variants;

use std::path::{Path, PathBuf};

pub use animals::{
    AnimalBook, AnimalDef, AnimalId, Bite, Call, Gait, Husbandry, Laying, Milk,
    Territory, Yield,
};
pub use berries::{Berry, Climate, Habitat};
pub use card::{BlockModel, ModelCard};
use colormap::Colormaps;
pub use colormap::{BlockTint, Colormap, ColormapId, SeasonTint, TintSample};
pub use crops::{Crop, WildCrop};
pub use def::{
    BlockArt, BlockCraft, BlockDef, BlockMining, BlockOverlay, BlockPlant,
    BlockState, BlockSupport, Container, Furniture, Partner, Regrowth,
    RenderLayer, WaterUse, WindMode,
};
pub use display::{DisplayScale, DisplaySize, ItemDisplay};
use glam::{DVec3, IVec3};
pub use handbook::{
    Goal, Guide, GuideText, GuideWriter, Handbook, Page, Paragraph, Step, Way,
    Ways,
};
pub use items::{
    Angling, Armor, BowDef, DropEntry, FoodCategory, FoodDef, Garment,
    GarmentSlot, ItemDef, ItemGrip, ItemId, ItemRegistry, MealVessel, Shield,
    Shot, Sickness, TagId, ToolDef, ToolKind, WeaponDef,
};
pub use lang::Translations;
pub use meals::{MealBook, MealRecipe, MixError};
pub(crate) use model::TextureName;
pub use model::{ItemModel, TextureRef};
use pack::PackLoader;
pub use particles::{ParticleColor, Particles};
pub use patterns::PatternBook;
use patterns::PatternLinks;
pub use processing::{Process, ProcessBook};
pub(crate) use recipes::RecipeGrid;
pub use recipes::{Ingredient, Recipe, RecipeBook, RecipeInput, RecipeShape};
pub use registry::{BlockAttachments, BlockRegistry};
pub use stables::{StableBook, StoreKind};
use thiserror::Error;
pub use traps::{Trap, TrapBook};
use typed_builder::TypedBuilder;

use crate::{Aabb, Apiary, Blank, BlockId, BlockPos, CellState, Kiln, Work};

#[derive(Debug, Error)]
pub enum ContentError {
    #[error("{}: {source}", file.display())]
    Io {
        file: PathBuf,
        source: std::io::Error,
    },
    #[error("{} at {path}: {source}", file.display())]
    Json {
        file: PathBuf,
        path: String,
        source: serde_json::Error,
    },
    // Semantic errors need the same field context as serde failures.
    #[error("{} at {path}: {reason}", file.display())]
    Invalid {
        file: PathBuf,
        path: String,
        reason: String,
    },
    #[error("missing blocks: {0:?}")]
    MissingBlocks(Vec<String>),
    #[error("missing items: {0:?}")]
    MissingItems(Vec<String>),
    #[error("invalid block registry: {0}")]
    InvalidRegistry(String),
}

/// A single ID space for all references resolved during pack loading.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Content {
    pub blocks: BlockRegistry,
    pub items: ItemRegistry,
    pub recipes: RecipeBook,
    /// What a pot on a fire pit makes. Packs can do without any.
    #[builder(default)]
    pub meals: MealBook,
    /// What players do at querns, presses and bins. Packs can do without any.
    #[builder(default)]
    pub processing: ProcessBook,
    pub patterns: PatternBook,
    /// Packs can do without any.
    #[builder(default)]
    pub animals: AnimalBook,
    #[builder(default)]
    pub traps: TrapBook,
    /// Troughs, nests and dung. Packs can do without any.
    #[builder(default)]
    pub stables: StableBook,
    /// Packs can do without bees.
    #[builder(default)]
    pub bees: Option<Apiary>,
    /// Packs can do without one, and then raw pottery stays raw.
    #[builder(default)]
    pub kiln: Option<Kiln>,
    /// The guides that packs have written. Pages about items need no file.
    pub handbook: Handbook,
}

impl Content {
    /// Load every pack. Each step may refer to anything of the steps before it.
    pub fn load(content_root: &Path) -> Result<Self, ContentError> {
        let packs = PackLoader::discover(content_root)?;
        let colormaps = Colormaps::load(&packs)?;
        let patterns = PatternLinks::load(&packs)?;
        let (mut blocks, links) =
            BlockRegistry::load(&packs, colormaps, &patterns)?;
        let items = ItemRegistry::load(&packs, &blocks, &links)?;
        for (def, links) in blocks.defs.iter_mut().skip(1).zip(&links) {
            def.mining.drops = links.drops(def, &items)?;
            if let Some(container) = &mut def.container {
                container.sections = links.sections(&items)?;
            }
        }
        blocks.link_berries(&links, &items)?;
        blocks.link_crops(&packs, &items)?;
        blocks.link_food(items.satiety());
        let recipes = RecipeBook::load(&packs, &items)?;
        let meals = MealBook::load(&packs, &items)?;
        let processing = ProcessBook::load(&packs, &blocks, &items)?;
        let patterns = PatternBook::link(patterns, &blocks, &items)?;
        let kiln = Kiln::load(&packs, &mut blocks, &items)?;
        let animals = AnimalBook::load(&packs, &items)?;
        let traps = TrapBook::load(&packs, &blocks)?;
        let stables = StableBook::load(&packs, &blocks)?;
        let bees = Apiary::load(&packs, &blocks)?;
        let handbook = Handbook::load(&packs, &blocks, &items)?;
        Ok(Self::builder()
            .blocks(blocks)
            .items(items)
            .recipes(recipes)
            .meals(meals)
            .processing(processing)
            .patterns(patterns)
            .kiln(kiln)
            .animals(animals)
            .traps(traps)
            .stables(stables)
            .bees(bees)
            .handbook(handbook)
            .build())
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
        let recipes = self.recipes.remapped(resolve);
        let meals = self.meals.remapped(resolve);
        let processing = self.processing.remapped(resolve_block, resolve);
        let patterns = self.patterns.remapped(resolve_block, resolve);
        let animals = self.animals.remapped(resolve);
        let traps = self.traps.remapped(resolve_block);
        let stables = self.stables.remapped(resolve_block);
        let bees = self.bees.as_ref();
        let bees = bees.and_then(|bees| bees.remapped(resolve_block));
        let kiln = self
            .kiln
            .as_ref()
            .and_then(|kiln| kiln.remapped(resolve_block, resolve));
        blocks.remap(&self.blocks, resolve, items.satiety());
        Ok(Self::builder()
            .blocks(blocks)
            .items(items)
            .recipes(recipes)
            .meals(meals)
            .processing(processing)
            .patterns(patterns)
            .kiln(kiln)
            .animals(animals)
            .traps(traps)
            .stables(stables)
            .bees(bees)
            .handbook(self.handbook.clone())
            .build())
    }
}
