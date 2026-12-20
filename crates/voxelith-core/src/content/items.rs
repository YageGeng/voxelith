//! Assign block items first, then link drop tables against the full namespace.
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use super::{BlockDef, BlockRegistry, ContentError, ContentLoader, PackLoader};
use crate::{BlockId, Face};

/// One-based runtime ID. Zero is reserved for air and never resolves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ItemId(pub u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    Pickaxe,
    Axe,
    Shovel,
    Knife,
    // Ignition consumes wear separately from mining.
    Firestarter,
}

#[derive(Debug, Clone, Copy, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
pub struct ToolDef {
    pub kind: ToolKind,
    pub tier: u8,
    pub speed: f32,
    pub durability: u16,
}

/// Nutritional groups are descriptive only until diet rules are introduced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FoodCategory {
    Fruit,
    Vegetable,
    Grain,
    Protein,
    Dairy,
}

/// Resolve the decay product once, before any stacks enter simulation.
#[derive(Debug, Clone, Copy, TypedBuilder)]
pub struct FoodDef {
    pub satiety: f32,
    pub category: FoodCategory,
    pub fresh_hours: f32,
    pub rot_hours: f32,
    pub rots_into: ItemId,
}

impl FoodDef {
    // Omitted products always use the base pack, even for third-party foods.
    const DEFAULT_PRODUCT: &str = "base:rot";
    /// Shared duration of one uninterrupted bite on the server and HUD.
    pub const BITE_DURATION: Duration = Duration::from_millis(1500);
}

#[derive(Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct FoodFile {
    satiety: f32,
    category: FoodCategory,
    fresh_hours: f32,
    rot_hours: f32,
    #[builder(default)]
    rots_into: Option<String>,
}

impl FoodFile {
    /// Validate the decay curve and link even forward or cross-pack references.
    fn resolve(
        &self,
        items: &ItemRegistry,
        pack: &str,
        file: &Path,
    ) -> Result<FoodDef, ContentError> {
        for (key, value) in [
            ("food.satiety", self.satiety),
            ("food.fresh_hours", self.fresh_hours),
            ("food.rot_hours", self.rot_hours),
        ] {
            if !value.is_finite() || value < 0. {
                return Err(ContentError::invalid(
                    file,
                    key,
                    "expected a finite nonnegative value",
                ));
            }
        }
        let product = self
            .rots_into
            .as_deref()
            .unwrap_or(FoodDef::DEFAULT_PRODUCT);
        Ok(FoodDef::builder()
            .satiety(self.satiety)
            .category(self.category)
            .fresh_hours(self.fresh_hours)
            .rot_hours(self.rot_hours)
            .rots_into(items.resolve(file, "food.rots_into", pack, product)?)
            .build())
    }
}

#[derive(Debug, Clone, TypedBuilder)]
pub struct ItemDef {
    pub code: String,
    pub texture: PathBuf,
    #[builder(default = 64)]
    pub max_stack: u16,
    #[builder(default)]
    pub tool: Option<ToolDef>,
    #[builder(default)]
    pub food: Option<FoodDef>,
    #[builder(default)]
    pub fuel_hours: Option<f32>,
    #[builder(default)]
    pub cooks_into: Option<ItemId>,
    #[builder(default, setter(strip_option))]
    pub block: Option<BlockId>,
    #[builder(default)]
    pub temporary: bool,
}

impl ItemDef {
    /// Keep placement IDs for sprite items while sharing one cube rule across atlas and mesh creation.
    pub fn cube_block(&self, blocks: &BlockRegistry) -> Option<BlockId> {
        let id = self.block?;
        blocks.def(id)?.item_texture.is_none().then_some(id)
    }
}

#[derive(Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct ItemFile {
    code: String,
    texture: String,
    #[builder(default)]
    max_stack: Option<u16>,
    #[builder(default)]
    tool: Option<ToolDef>,
    #[builder(default)]
    food: Option<FoodFile>,
    #[builder(default)]
    fuel_hours: Option<super::FuelHours>,
    #[builder(default)]
    cooks_into: Option<String>,
    #[serde(default)]
    temporary: bool,
}

#[derive(Debug, Clone, PartialEq, TypedBuilder)]
pub struct DropEntry {
    pub item: ItemId,
    pub count: RangeInclusive<u16>,
    pub chance: f32,
    /// Resolve full tool wear once so even uncollected drops are complete stacks.
    #[builder(default)]
    pub durability: Option<u16>,
    /// Drop rolls have no registry, so remember which stacks start fresh.
    #[builder(default)]
    pub perishable: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DropFile {
    item: String,
    count: [u16; 2],
    chance: f32,
}

/// Keep the source until standalone items in later packs have IDs.
#[derive(TypedBuilder)]
pub(super) struct PendingBlock {
    pub def: BlockDef,
    pub file: PathBuf,
    #[builder(default)]
    pub drops: Option<Vec<DropFile>>,
    // Retain fuel only until the corresponding item is registered.
    #[builder(default)]
    pub fuel_hours: Option<super::FuelHours>,
}

impl PendingBlock {
    /// Resolve explicit drops or synthesize one guaranteed self drop.
    pub fn resolve(
        mut self,
        items: &ItemRegistry,
    ) -> Result<BlockDef, ContentError> {
        let Some(drops) = self.drops else {
            // A state without an inventory form cannot default to a self drop.
            if self.def.no_item {
                return Ok(self.def);
            }
            self.def.drops.push(
                DropEntry::builder()
                    .item(
                        items
                            .id(&self.def.code)
                            .expect("registered block item"),
                    )
                    .count(1..=1)
                    .chance(1.)
                    .build(),
            );
            return Ok(self.def);
        };
        let namespace =
            self.def.code.split_once(':').expect("qualified block").0;
        for (index, drop) in drops.into_iter().enumerate() {
            let key = |field| format!("drops[{index}].{field}");
            let [min, max] = drop.count;
            if min == 0 || min > max {
                return Err(ContentError::invalid(
                    &self.file,
                    key("count"),
                    "expected 1 <= min <= max",
                ));
            }
            if !(0.0..=1.0).contains(&drop.chance) {
                return Err(ContentError::invalid(
                    &self.file,
                    key("chance"),
                    "expected probability in 0..=1",
                ));
            }
            let item = items.resolve(
                &self.file,
                key("item"),
                namespace,
                &drop.item,
            )?;
            let def = items.def(item).expect("resolved drop item");
            self.def.drops.push(
                DropEntry::builder()
                    .item(item)
                    .count(min..=max)
                    .chance(drop.chance)
                    .durability(def.tool.map(|tool| tool.durability))
                    .perishable(def.food.is_some())
                    .build(),
            );
        }
        Ok(self.def)
    }
}

#[derive(Debug, Clone, Default)]
pub struct ItemRegistry {
    defs: Vec<ItemDef>,
    ids: HashMap<String, ItemId>,
}

impl ItemRegistry {
    /// Assign the server's one-based IDs while preserving the shared block prefix.
    pub(super) fn reordered(
        &self,
        blocks: &BlockRegistry,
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
        let mut items = Self::default();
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
            items.defs.push(def);
        }
        if prefix.next().is_some() {
            return Err(ContentError::InvalidRegistry(
                "missing block items".into(),
            ));
        }
        // Both products can appear after their source in the negotiated list.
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
            }
            def.cooks_into = def.cooks_into.map(remap).transpose()?;
        }
        Ok(items)
    }

    /// Resolve one-based IDs without allocating a dummy air definition.
    pub fn def(&self, id: ItemId) -> Option<&ItemDef> {
        self.defs.get(usize::from(id.0.checked_sub(1)?))
    }

    /// Look up a fully qualified item code.
    pub fn id(&self, code: &str) -> Option<ItemId> {
        self.ids.get(code).copied()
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

    /// Resolve local or explicitly qualified references at their source key.
    pub(super) fn resolve(
        &self,
        file: &Path,
        key: impl Into<String>,
        pack: &str,
        name: &str,
    ) -> Result<ItemId, ContentError> {
        let code = if name.contains(':') {
            name.to_owned()
        } else {
            format!("{pack}:{name}")
        };
        self.id(&code).ok_or_else(|| {
            ContentError::invalid(file, key, format!("unknown item {code}"))
        })
    }

    /// Reserve a unique code before publishing the next dense ID.
    fn insert(
        &mut self,
        file: &Path,
        def: ItemDef,
    ) -> Result<(), ContentError> {
        let id = u16::try_from(self.defs.len() + 1).map_err(|_overflow| {
            ContentError::invalid(file, "code", "item ID exceeds u16 capacity")
        })?;

        if def.code == BlockRegistry::AIR
            || self.ids.insert(def.code.clone(), ItemId(id)).is_some()
        {
            return Err(ContentError::invalid(
                file,
                "code",
                format!("duplicate item or block code {}", def.code),
            ));
        }
        self.defs.push(def);
        Ok(())
    }
}

impl ContentLoader {
    /// Use sorted block order for the shared prefix and sorted codes for standalone items.
    pub(super) fn load_items(
        &self,
        packs: &[PackLoader],
    ) -> Result<ItemRegistry, ContentError> {
        let mut items = ItemRegistry::default();
        for (index, block) in self.blocks.iter().enumerate() {
            // Block IDs retain their full order even when a state has no item.
            if block.def.no_item {
                continue;
            }
            let block_id = u16::try_from(index + 1).map_err(|_overflow| {
                ContentError::invalid(
                    &block.file,
                    "code",
                    "block ID exceeds u16 capacity",
                )
            })?;
            // Only ordinary cubes inherit the resolved north face as their icon.
            let icon = block.def.item_texture.as_deref().unwrap_or_else(|| {
                block
                    .def
                    .textures
                    .get(Face::North as usize)
                    .expect("six faces")
                    .path()
            });
            items.insert(
                &block.file,
                ItemDef::builder()
                    .code(block.def.code.clone())
                    .texture(icon.to_owned())
                    .fuel_hours(block.fuel_hours.map(|hours| hours.0))
                    .block(BlockId(block_id))
                    .build(),
            )?;
        }
        let mut standalone = Vec::new();
        for pack in packs {
            for file in pack.json_files("items", true)? {
                let mut raw: ItemFile = PackLoader::read_json(&file)?;
                // Food references can only be linked once all standalone IDs exist.
                let food = raw.food.take();
                let cooking = raw.cooks_into.take();
                standalone.push((
                    raw.resolve(pack, &file)?,
                    file,
                    food,
                    cooking,
                    &pack.id,
                ));
            }
        }
        standalone.sort_by(|a, b| a.0.code.cmp(&b.0.code));
        let mut pending = Vec::new();
        let mut cooking = Vec::new();
        for (def, file, food, product, pack) in standalone {
            let index = items.defs.len();
            if self
                .blocks
                .binary_search_by(|block| block.def.code.cmp(&def.code))
                .is_ok()
            {
                return Err(ContentError::invalid(
                    &file,
                    "code",
                    format!("duplicate item or block code {}", def.code),
                ));
            }
            items.insert(&file, def)?;
            if let Some(product) = product {
                cooking.push((index, file.clone(), product, pack));
            }
            if let Some(food) = food {
                pending.push((index, file, food, pack));
            }
        }
        for (index, file, food, pack) in &pending {
            let resolved = food.resolve(&items, pack, file)?;
            items.defs.get_mut(*index).expect("inserted food").food =
                Some(resolved);
        }
        // Only now can a forward reference be checked for edible output.
        for (index, file, product, pack) in cooking {
            let id = items.resolve(&file, "cooks_into", pack, &product)?;
            if items.def(id).is_none_or(|item| item.food.is_none()) {
                return Err(ContentError::invalid(
                    &file,
                    "cooks_into",
                    "expected a food product",
                ));
            }
            items
                .defs
                .get_mut(index)
                .expect("registered item")
                .cooks_into = Some(id);
        }
        // Check after linking every food so forward references cannot hide a
        // perishable product. Conversion replaces a whole stack without wear.
        for (index, file, _, _) in pending {
            let source = items.defs.get(index).expect("inserted food");
            let food = source.food.expect("linked food");
            let product = items.def(food.rots_into).expect("linked product");
            let reason = if product.tool.is_some() {
                "rot product cannot be a tool"
            } else if product.food.is_some() {
                "rot product cannot be food"
            } else if product.max_stack < source.max_stack {
                "rot product must hold a full stack of the source food"
            } else {
                continue;
            };
            return Err(ContentError::invalid(&file, "food.rots_into", reason));
        }
        Ok(items)
    }
}

impl ItemFile {
    /// Validate tool properties and resolve icons with the block texture policy.
    fn resolve(
        self,
        pack: &PackLoader,
        file: &Path,
    ) -> Result<ItemDef, ContentError> {
        let max_stack = if let Some(tool) = self.tool {
            // Only an omitted limit may inherit the tool default.
            if self.max_stack.is_some_and(|limit| limit != 1) {
                return Err(ContentError::invalid(
                    file,
                    "max_stack",
                    "tools require a stack limit of 1",
                ));
            }
            if !tool.speed.is_finite() || tool.speed <= 0. {
                return Err(ContentError::invalid(
                    file,
                    "tool.speed",
                    "expected positive finite speed",
                ));
            }
            if tool.durability == 0 {
                return Err(ContentError::invalid(
                    file,
                    "tool.durability",
                    "expected positive durability",
                ));
            }
            1
        } else {
            self.max_stack.unwrap_or(64)
        };
        if max_stack == 0 {
            return Err(ContentError::invalid(
                file,
                "max_stack",
                "expected positive stack limit",
            ));
        }
        let texture = pack.texture(&self.texture).ok_or_else(|| {
            ContentError::invalid(
                file,
                "texture",
                format!("missing texture {}", self.texture),
            )
        })?;
        Ok(ItemDef::builder()
            .code(format!("{}:{}", pack.id, self.code))
            .texture(texture)
            .max_stack(max_stack)
            .tool(self.tool)
            .fuel_hours(self.fuel_hours.map(|hours| hours.0))
            .temporary(self.temporary)
            .build())
    }
}
