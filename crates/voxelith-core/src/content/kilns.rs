//! Read how a pit fires raw pottery.
use serde::Deserialize;

use super::{
    BlockRegistry, ContentError, Ingredient, ItemRegistry,
    blocks::FuelHours,
    pack::{PackFile, PackLoader},
};
use crate::{BlockId, ItemDef, ItemId, Kiln, KilnStage};

/// All stages of a kiln in the order of the work, and the block that burns.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KilnFile {
    stages: Vec<StageFile>,
    lit: String,
    hours: FuelHours,
}

/// One material, either a single item or any one of a group.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StageFile {
    block: String,
    item: Option<String>,
    tag: Option<String>,
    count: u16,
}

/// Resolve one file and reserve its blocks for the raw pieces inside.
struct KilnLoader<'a> {
    file: PackFile<'a>,
    blocks: &'a mut BlockRegistry,
    items: &'a ItemRegistry,
}

impl KilnLoader<'_> {
    /// Resolve every stage and the block that burns in the end.
    fn load(mut self) -> Result<Kiln, ContentError> {
        let raw: KilnFile = self.file.read()?;
        let last = raw.stages.len().checked_sub(1).ok_or_else(|| {
            self.file.invalid("stages", "expected at least one stage")
        })?;
        let stages = raw
            .stages
            .iter()
            .enumerate()
            .map(|(index, stage)| {
                self.stage(stage, &format!("stages[{index}]"), index == last)
            })
            .collect::<Result<_, _>>()?;
        Ok(Kiln {
            stages,
            lit: self.block("lit".into(), &raw.lit)?,
            hours: raw.hours.0,
        })
    }

    /// Resolve one stage, whose material has to come out of a single hand.
    fn stage(
        &mut self,
        stage: &StageFile,
        key: &str,
        last: bool,
    ) -> Result<KilnStage, ContentError> {
        let file = &self.file;
        let item = match (&stage.item, &stage.tag) {
            (Some(name), None) => Ingredient::Item(file.item(
                format!("{key}.item"),
                name,
                self.items,
            )?),
            (None, Some(name)) => Ingredient::Tag(file.tag(
                format!("{key}.tag"),
                name,
                self.items,
            )?),
            _ => {
                return Err(
                    file.invalid(key, "expected either an item or a tag")
                );
            },
        };
        let all = |fits: &dyn Fn(&ItemDef) -> bool| {
            let items = self.items.iter();
            let mut found = items.filter(|&(id, def)| item.matches(id, def));
            found.all(|(_, def)| fits(def))
        };
        // Only the last stage remembers its stack. The others give back a new one.
        let plain = matches!(item, Ingredient::Item(_))
            && all(&|def| def.tool.is_none() && def.food.is_none());
        if !last && !plain {
            return Err(file.invalid(
                key,
                "only the last stage may take a tag, a tool or food",
            ));
        }
        if stage.count == 0 || !all(&|def| stage.count <= def.max_stack) {
            return Err(file.invalid(
                format!("{key}.count"),
                "expected a count that fits one nonempty stack",
            ));
        }
        Ok(KilnStage {
            block: self.block(format!("{key}.block"), &stage.block)?,
            item,
            count: stage.count,
        })
    }

    /// Reserve a block for one stage, because it alone tells how far the work has come.
    fn block(
        &mut self,
        key: String,
        name: &str,
    ) -> Result<BlockId, ContentError> {
        let id = self.file.block(key.as_str(), name, self.blocks)?;
        let def = self.blocks.def_mut(id);
        // Placing it by hand would make a kiln without anything to fire.
        let placed = |(_, item): (_, &ItemDef)| item.placed() == Some(id);
        let reason = if self.items.iter().any(placed) {
            "an item can place this block"
        } else if def.kiln {
            "another stage already shows this block"
        } else {
            def.kiln = true;
            return Ok(id);
        };
        Err(self.file.invalid(key, reason))
    }
}

impl Kiln {
    /// Read the only kiln that all packs may have together.
    pub(super) fn load(
        packs: &[PackLoader],
        blocks: &mut BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<Option<Self>, ContentError> {
        let mut kiln = None;
        for pack in packs {
            for file in pack.json_files("kilns")? {
                if kiln.is_some() {
                    return Err(file.invalid(".", "there can be only one kiln"));
                }
                let blocks = &mut *blocks;
                kiln = Some(
                    KilnLoader {
                        file,
                        blocks,
                        items,
                    }
                    .load()?,
                );
            }
        }
        Ok(kiln)
    }

    /// Translate to the server's IDs. Without one of its parts there is no kiln.
    pub(super) fn remapped(
        &self,
        block: impl Fn(BlockId) -> Option<BlockId>,
        item: impl Fn(ItemId) -> Option<ItemId>,
    ) -> Option<Self> {
        let stages = self
            .stages
            .iter()
            .map(|stage| {
                Some(KilnStage {
                    block: block(stage.block)?,
                    item: match stage.item {
                        Ingredient::Item(id) => Ingredient::Item(item(id)?),
                        // Tags keep their local IDs through every negotiation.
                        group => group,
                    },
                    count: stage.count,
                })
            })
            .collect::<Option<_>>()?;
        Some(Self {
            stages,
            lit: block(self.lit)?,
            hours: self.hours,
        })
    }
}
