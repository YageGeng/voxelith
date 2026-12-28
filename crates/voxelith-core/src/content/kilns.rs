//! Read how a pit fires raw pottery.
use serde::Deserialize;

use super::{
    BlockRegistry, ContentError, Ingredient,
    blocks::Hours,
    def::Remap,
    pack::{Known, PackBook, PackFile},
};
use crate::{BlockId, ItemDef, Kiln, KilnStage};

/// All stages of a kiln in the order of the work, and the block that burns.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KilnFile {
    stages: Vec<StageFile>,
    lit: String,
    hours: Hours,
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

/// Resolve one file, and remember which blocks the stages before have taken.
struct KilnLoader<'a> {
    file: &'a PackFile<'a>,
    known: Known<'a>,
    taken: Vec<BlockId>,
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
        let (file, items) = (self.file, self.known.items);
        let item = match (&stage.item, &stage.tag) {
            (Some(name), None) => Ingredient::Item(file.item(
                format!("{key}.item"),
                name,
                items,
            )?),
            (None, Some(name)) => {
                Ingredient::Tag(file.tag(format!("{key}.tag"), name, items)?)
            },
            _ => {
                return Err(
                    file.invalid(key, "expected either an item or a tag")
                );
            },
        };
        let found: Vec<_> = items
            .iter()
            .filter(|&(id, def)| item.matches(id, def))
            .map(|(_, def)| def)
            .collect();
        // Only the last stage remembers its stack. The others give back a new one.
        let plain = matches!(item, Ingredient::Item(_))
            && found
                .iter()
                .all(|def| def.tool.is_none() && def.food.is_none());
        if !last && !plain {
            return Err(file.invalid(
                key,
                "only the last stage may take a tag, a tool or food",
            ));
        }
        if !item.stacks(stage.count, items) {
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
        let Known { blocks, items, .. } = self.known;
        let id = self.file.block(key.as_str(), name, blocks)?;
        let def = blocks.def(id).expect("resolved block");
        // Placing it by hand would make a kiln without anything to fire.
        let placed = |(_, item): (_, &ItemDef)| item.placed() == Some(id);
        let reason = if items.iter().any(placed) {
            "an item can place this block"
        } else if def.soil().is_some() {
            // It would hold a plant and a raw piece in the same place.
            "a kiln cannot have soil"
        } else if self.taken.contains(&id) {
            "another stage already shows this block"
        } else {
            self.taken.push(id);
            return Ok(id);
        };
        Err(self.file.invalid(key, reason))
    }
}

impl PackBook for Option<Kiln> {
    const DIRECTORY: &'static str = "kilns";

    /// Read the only kiln that all packs may have together.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        if self.is_some() {
            return Err(file.invalid(".", "there can be only one kiln"));
        }
        let loader = KilnLoader {
            file,
            known,
            taken: Vec::new(),
        };
        *self = Some(loader.load()?);
        Ok(())
    }

    /// Without one of its parts there is no kiln.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        let Kiln { stages, lit, hours } = self.as_ref()?;
        let stages = stages.iter().map(|KilnStage { block, item, count }| {
            Some(KilnStage {
                block: (ids.block)(*block)?,
                item: item.remapped(ids)?,
                count: *count,
            })
        });
        Some(Kiln {
            stages: stages.collect::<Option<_>>()?,
            lit: (ids.block)(*lit)?,
            hours: *hours,
        })
    }
}

impl BlockRegistry {
    /// Reserve the blocks of a kiln for the raw pieces inside.
    pub(super) fn link_kiln(&mut self, kiln: &Kiln) {
        let stages = kiln.stages.iter().map(|stage| stage.block);
        for id in stages.chain([kiln.lit]) {
            self.def_mut(id).craft_mut().kiln = true;
        }
    }
}
