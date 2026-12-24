//! Strict content pack schemas, local textures and cross-pack colormaps.
mod blocks;
mod card;
mod colormap;
mod items;
mod knapping;
mod lang;
mod model;
mod pack;
mod recipes;
mod registry;
mod variants;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use blocks::{PendingBlock, PendingPair, PendingSupport};
pub use card::{BlockModel, ModelCard};
pub use colormap::{BlockTint, Colormap, ColormapId, SeasonTint, TintSample};
pub use items::{
    DropEntry, FoodCategory, FoodDef, ItemDef, ItemGrip, ItemId, ItemRegistry,
    TagId, ToolDef, ToolKind,
};
pub use knapping::PatternBook;
pub use lang::Translations;
pub(crate) use model::TextureName;
pub use model::{ItemModel, TextureRef};
use pack::PackLoader;
pub(crate) use recipes::RecipeGrid;
pub use recipes::{Ingredient, Recipe, RecipeBook, RecipeShape};
pub use registry::{
    BlockAttachments, BlockDef, BlockOverlay, BlockRegistry, BlockSupport,
    RenderLayer, WaterUse,
};
use thiserror::Error;
use typed_builder::TypedBuilder;

use crate::Face;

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
    #[error("duplicate block code: {0}")]
    DuplicateCode(String),
    #[error(
        "{}: missing texture for {face:?}: {}",
        file.display(),
        texture.as_deref().unwrap_or("no assignment")
    )]
    MissingTexture {
        file: PathBuf,
        face: Face,
        texture: Option<String>,
    },
    #[error("missing blocks: {0:?}")]
    MissingBlocks(Vec<String>),
    #[error("missing items: {0:?}")]
    MissingItems(Vec<String>),
    #[error("invalid block registry: {0}")]
    InvalidRegistry(String),
}

impl ContentError {
    /// Preserve the JSON key when a reference or value fails semantic validation.
    fn invalid(
        file: &Path,
        path: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self::Invalid {
            file: file.to_owned(),
            path: path.into(),
            reason: reason.into(),
        }
    }
}

/// Accumulate pack-wide state across the discovery and resolution passes.
#[derive(TypedBuilder)]
struct ContentLoader {
    #[builder(default)]
    colormap_ids: HashMap<String, ColormapId>,
    #[builder(default)]
    colormaps: Vec<Colormap>,
    #[builder(default)]
    blocks: Vec<PendingBlock>,
    // Lists can name blocks in packs discovered later.
    #[builder(default)]
    supports: Vec<PendingSupport>,
}

/// A single ID space for all references resolved during pack loading.
#[derive(Debug, Clone)]
pub struct Content {
    pub blocks: BlockRegistry,
    pub items: ItemRegistry,
    pub recipes: RecipeBook,
    pub patterns: PatternBook,
}

impl Content {
    /// Load every pack, assigning IDs only after all definitions are resolved.
    pub fn load(content_root: &Path) -> Result<Self, ContentError> {
        let packs = PackLoader::discover(content_root)?;
        let mut content = ContentLoader::builder().build();
        // A block may refer to a map in a later pack, so load all maps first.
        for pack in &packs {
            content.load_colormaps(pack)?;
        }
        for pack in &packs {
            content.load_blocks(pack)?;
        }
        // Preserve file order for duplicate-owner errors before sorting by code.
        let mut pairs = Vec::new();
        for block in &mut content.blocks {
            if let Some(upper) = block.upper.take() {
                pairs.push(PendingPair {
                    file: block.file.clone(),
                    lower: block.def.code.clone(),
                    upper,
                });
            }
        }
        // Only the upper half of a tall plant may stay invisible.
        let uppers: HashSet<&str> =
            pairs.iter().map(|pair| pair.upper.as_str()).collect();
        for block in &content.blocks {
            if block.def.shape.is_plant()
                && block.def.models.is_empty()
                && !uppers.contains(block.def.code.as_str())
            {
                return Err(ContentError::invalid(
                    &block.file,
                    "models",
                    "a plant needs a model unless it is an upper half",
                ));
            }
        }
        // Register every item before resolving cross-pack drops or recipe keys.
        content.blocks.sort_by(|a, b| a.def.code.cmp(&b.def.code));
        let items = content.load_items(&packs)?;
        let defs = content
            .blocks
            .into_iter()
            .map(|block| block.resolve(&items))
            .collect::<Result<_, _>>()?;
        // A list also counts as a declaration when validating an upper half.
        let mut blocks = BlockRegistry::from_ordered(defs, content.colormaps)?;
        for support in content.supports {
            support.resolve(&mut blocks)?;
        }
        // Preserve declaration order for competing lower halves.
        for pair in pairs {
            pair.resolve(&mut blocks)?;
        }
        let recipes = RecipeBook::load(&packs, &items)?;
        let patterns = PatternBook::load(&packs, &blocks, &items)?;
        Ok(Self {
            blocks,
            items,
            recipes,
            patterns,
        })
    }

    /// Check whether an item becomes a blank when it is laid down.
    pub fn becomes_blank(&self, item: &ItemDef) -> bool {
        item.placed()
            .is_some_and(|block| self.blocks.is_blank(block))
    }

    /// Resolve both Welcome tables together so prediction never mixes local and wire IDs.
    pub fn reordered(
        &self,
        block_codes: &[String],
        item_codes: &[String],
    ) -> Result<Self, ContentError> {
        let mut blocks = self.blocks.reordered(block_codes)?;
        let resolve_block = |id| blocks.id(&self.blocks.def(id)?.code);
        let items = self.items.reordered(&blocks, resolve_block, item_codes)?;
        let resolve = |id| items.id(&self.items.def(id)?.code);
        let recipes = self.recipes.remapped(resolve);
        let patterns = self.patterns.remapped(resolve_block, resolve);
        // Local packs may include rewards that the server does not advertise.
        for block in &mut blocks.defs {
            block.drops.retain_mut(|entry| {
                let Some(id) = resolve(entry.item) else {
                    return false;
                };
                entry.item = id;
                true
            });
        }
        Ok(Self {
            blocks,
            items,
            recipes,
            patterns,
        })
    }
}
