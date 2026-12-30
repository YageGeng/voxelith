//! All items of a session under their IDs.
use std::{collections::HashMap, iter, sync::Arc};

use super::{
    Crucible, FoodCategory, ItemDef, ItemId, Pan, TagId,
    file::{ItemFile, ItemLoader},
};
use crate::{
    BlockId, BlockRegistry, Face,
    content::{
        CastBook, ContentError, ItemDisplay,
        blocks::BlockLinks,
        pack::{PackFile, PackLoader},
        variants::Template,
    },
};

#[derive(Debug, Clone, Default)]
pub struct ItemRegistry {
    defs: Vec<ItemDef>,
    ids: HashMap<String, ItemId>,
    // All packs contribute to one namespace so their ingredients can mix.
    tags: HashMap<String, TagId>,
}

impl ItemRegistry {
    pub(in crate::content) const DIRECTORY: &str = "items";
    /// The tag of everything that survival players cannot get.
    const CREATIVE: &str = "creative";
    /// The tag of armor that comes from an anvil.
    const METAL_ARMOR: &str = "metal-armor";

    /// Assign the server's one-based IDs while preserving the shared block prefix.
    pub(in crate::content) fn reordered(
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
            let def = self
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
            items.defs.push(def);
        }
        if prefix.next().is_some() {
            return Err(ContentError::InvalidRegistry(
                "missing block items".into(),
            ));
        }
        // The products can appear after their source in the negotiated list.
        let product = |id| {
            let code = &self.def(id).expect("resolved product").code;
            let id = items.ids.get(code).copied();
            id.ok_or_else(|| ContentError::MissingItems(vec![code.clone()]))
        };
        for def in &mut items.defs {
            def.remap(&resolve_block, product)?;
        }
        Ok(items)
    }

    /// Refuse something about an item that shows only once everything else is there, and find
    /// its file again to name it.
    pub(in crate::content) fn blame(
        packs: &[PackLoader],
        code: &str,
        (key, reason): (&str, &str),
    ) -> Result<(), ContentError> {
        for file in PackLoader::files(packs, Self::DIRECTORY)? {
            for (raw, file) in ItemFile::read(file)? {
                if file.code(&raw.code) == code {
                    return Err(file.invalid(key, reason));
                }
            }
        }
        // Only the item of a block has no file here.
        Err(ContentError::InvalidRegistry(format!("{code}: {reason}")))
    }

    /// Let every mould remember how often it can still be filled.
    pub(in crate::content) fn link_moulds(&mut self, castings: &CastBook) {
        for def in &mut self.defs {
            let casting = def.block.and_then(|block| castings.get(block));
            def.uses = casting.map(|casting| casting.uses);
        }
    }

    /// List the raw satiety of every item by ID, with nothing for the unused ID zero.
    pub(in crate::content) fn satiety(&self) -> Arc<[f32]> {
        let feeds = |def: &ItemDef| {
            let food = def.food.and_then(|food| food.plain());
            food.and_then(|food| food.satiety).unwrap_or_default()
        };
        iter::once(0.).chain(self.defs.iter().map(feeds)).collect()
    }

    /// Name the group of plain food. Neither a meal nor anything else has one.
    pub fn food_group(&self, id: ItemId) -> Option<FoodCategory> {
        Some(self.def(id)?.food?.plain()?.category)
    }

    /// Resolve one-based IDs without allocating a dummy air definition.
    pub fn def(&self, id: ItemId) -> Option<&ItemDef> {
        self.defs.get(usize::from(id.0.checked_sub(1)?))
    }

    /// Find the pan that an item is, by its empty form, whatever is in it.
    pub fn pan(&self, item: ItemId) -> Option<(ItemId, &Pan)> {
        let load = self.def(item)?.panful.as_ref();
        let empty = load.map_or(item, |load| load.leaves);
        Some((empty, self.def(empty)?.pan.as_ref()?))
    }

    /// Find the smallest crucible. Whatever fits into it fits into all others, so that numbers
    /// about it hold for each of them.
    pub(in crate::content) fn crucible(&self) -> Option<(ItemId, Crucible)> {
        let all = self.iter();
        all.filter_map(|(id, def)| Some((id, def.crucible?)))
            .min_by_key(|(_, crucible)| crucible.units)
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
            // Nobody could tell what is in a meal that never was in a pot.
            .filter(|(_, def)| !def.food.is_some_and(|food| food.is_meal()))
            .filter(|&(id, _)| !self.is_liquid(id))
            .map(|(id, _)| id)
    }

    /// Check whether players only ever get an item in creative mode.
    pub fn is_creative(&self, item: &ItemDef) -> bool {
        self.is_tagged(item, Self::CREATIVE)
    }

    /// Check whether an item is armor of metal, which takes an anvil to make.
    pub fn is_metal_armor(&self, item: &ItemDef) -> bool {
        self.is_tagged(item, Self::METAL_ARMOR)
    }

    /// Check whether an item carries the tag of this name, which a pack may not have at all.
    pub fn is_tagged(&self, item: &ItemDef, name: &str) -> bool {
        self.tag(name).is_some_and(|tag| item.tags.contains(&tag))
    }

    /// Intern block and standalone item tags in the same deterministic load order.
    pub(super) fn intern_tags(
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

    /// Reserve a unique code and the next dense ID, for which a definition has to follow.
    fn reserve(
        &mut self,
        file: &PackFile<'_>,
        code: String,
    ) -> Result<(), ContentError> {
        let id = u16::try_from(self.ids.len() + 1).map_err(|_overflow| {
            file.invalid("code", "item ID exceeds u16 capacity")
        })?;
        let reason = format!("duplicate item {code}");
        match self.ids.insert(code, ItemId(id)) {
            Some(_) => Err(file.invalid("code", reason)),
            None => Ok(()),
        }
    }

    /// Give every block an item, unless its file says otherwise.
    fn add_blocks(
        &mut self,
        blocks: &BlockRegistry,
        links: &[BlockLinks<'_>],
    ) -> Result<(), ContentError> {
        for ((id, def), links) in blocks.iter().skip(1).zip(links) {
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
            let tags = self.intern_tags(&links.file, &links.block.tags)?;
            self.reserve(&links.file, def.code.clone())?;
            let item = ItemDef::builder()
                .code(def.code.clone())
                .texture(texture.to_owned())
                .grip(def.grip)
                .display(display)
                .tags(tags)
                .fuel_hours(links.block.fuel_hours.map(|hours| hours.0))
                // There is only one place for it on the back.
                .max_stack(if carried { 1 } else { 64 })
                .block(id)
                .build();
            if self.is_tagged(&item, Self::LIQUID) {
                let reason = "a liquid is no block";
                return Err(links.file.invalid("tags", reason));
            }
            self.defs.push(item);
        }
        Ok(())
    }

    /// Number the block items in the order of their blocks and the others by their codes.
    pub(in crate::content) fn load(
        packs: &[PackLoader],
        blocks: &BlockRegistry,
        links: &[BlockLinks<'_>],
    ) -> Result<Self, ContentError> {
        let mut items = Self::default();
        items.add_blocks(blocks, links)?;
        let mut standalone = Vec::new();
        for file in PackLoader::files(packs, Self::DIRECTORY)? {
            for (raw, file) in ItemFile::read(file)? {
                let code = file.define("code", &raw.code)?;
                // A state without an item still owns its code.
                if blocks.id(&code).is_some() {
                    let reason = format!("{code} is a block already");
                    return Err(file.invalid("code", reason));
                }
                standalone.push((code, raw, file));
            }
        }
        standalone.sort_by(|(a, ..), (b, ..)| a.cmp(b));
        // Every item can refer to any other one, so all of them need their IDs first.
        for (code, _, file) in &standalone {
            items.reserve(file, code.clone())?;
        }
        let first = items.defs.len();
        let mut files = Vec::with_capacity(standalone.len());
        for (_, raw, file) in standalone {
            let loader = ItemLoader {
                file: &file,
                blocks,
                items: &mut items,
            };
            let def = loader.load(raw)?;
            items.defs.push(def);
            files.push(file);
        }
        // Only now does every product tell whether it is food itself.
        for ((id, def), file) in items.iter().skip(first).zip(&files) {
            def.check_products(id, file, blocks, &items)?;
        }
        Ok(items)
    }
}
