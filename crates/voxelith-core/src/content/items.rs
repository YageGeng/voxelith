//! Assign block items first, then link drop tables against the full namespace.
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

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
}

#[derive(Debug, Clone, Copy, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
pub struct ToolDef {
    pub kind: ToolKind,
    pub tier: u8,
    pub speed: f32,
    pub durability: u16,
}

#[derive(Debug, Clone, TypedBuilder)]
pub struct ItemDef {
    pub code: String,
    pub texture: PathBuf,
    #[builder(default = 64)]
    pub max_stack: u16,
    #[builder(default)]
    pub tool: Option<ToolDef>,
    #[builder(default, setter(strip_option))]
    pub block: Option<BlockId>,
    #[builder(default)]
    pub temporary: bool,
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
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DropFile {
    item: String,
    count: [u16; 2],
    chance: f32,
}

/// Keep the source until standalone items in later packs have IDs.
pub(super) struct PendingBlock {
    pub def: BlockDef,
    pub file: PathBuf,
    pub drops: Option<Vec<DropFile>>,
}

impl PendingBlock {
    /// Resolve explicit drops or synthesize one guaranteed self drop.
    pub fn resolve(
        mut self,
        items: &ItemRegistry,
    ) -> Result<BlockDef, ContentError> {
        let Some(drops) = self.drops else {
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
            let tool = items.def(item).expect("resolved drop item").tool;
            self.def.drops.push(
                DropEntry::builder()
                    .item(item)
                    .count(min..=max)
                    .chance(drop.chance)
                    .durability(tool.map(|tool| tool.durability))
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
                || block != (index + 1 < blocks.len()).then_some(BlockId(id))
                || items.ids.insert(code.clone(), ItemId(id)).is_some()
            {
                return Err(ContentError::InvalidRegistry(format!(
                    "invalid item {code} at ID {id}"
                )));
            }
            def.block = block;
            items.defs.push(def);
        }
        if items.len() + 1 < blocks.len() {
            return Err(ContentError::InvalidRegistry(
                "missing block items".into(),
            ));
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
        build: impl FnOnce(ItemId) -> ItemDef,
    ) -> Result<(), ContentError> {
        let id = u16::try_from(self.defs.len() + 1).map_err(|_overflow| {
            ContentError::invalid(file, "code", "item ID exceeds u16 capacity")
        })?;
        let def = build(ItemId(id));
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
        for block in &self.blocks {
            // The resolved north face already includes the sides/all fallbacks.
            let icon = block
                .def
                .textures
                .get(Face::North as usize)
                .expect("six faces");
            items.insert(&block.file, |id| {
                ItemDef::builder()
                    .code(block.def.code.clone())
                    .texture(icon.clone())
                    .block(BlockId(id.0))
                    .build()
            })?;
        }
        let mut standalone = Vec::new();
        for pack in packs {
            for file in pack.json_files("items", true)? {
                let raw: ItemFile = PackLoader::read_json(&file)?;
                standalone.push((raw.resolve(pack, &file)?, file));
            }
        }
        standalone.sort_by(|a, b| a.0.code.cmp(&b.0.code));
        for (def, file) in standalone {
            items.insert(&file, |_| def)?;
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
            .temporary(self.temporary)
            .build())
    }
}
