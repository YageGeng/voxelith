//! Read the blocks that people and animals share: troughs, nests and what lies around.
use serde::Deserialize;

use super::{
    BlockRegistry, ContentError,
    def::Remap,
    index::BlockIndex,
    pack::{Known, PackBook, PackFile},
};
use crate::{BlockId, Store};

/// What a block holds for animals, or from them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StoreKind {
    /// Dry grass and straw, for whatever chews the cud.
    Hay,
    /// Grain, roots and oil cake.
    Mash,
    Water,
    /// Eggs in a nest.
    Eggs,
    /// What animals leave behind. It has a single level.
    Dung,
}

impl StoreKind {
    /// Tell whether animals eat it.
    pub fn is_feed(self) -> bool {
        matches!(self, Self::Hay | Self::Mash)
    }

    /// Tell whether players fill it for animals, which never climb over it.
    pub fn is_trough(self) -> bool {
        self.is_feed() || self == Self::Water
    }
}

/// All forms of one kind of store, from empty to full.
#[derive(Debug, Clone, PartialEq)]
struct Stable {
    holds: StoreKind,
    /// What one level is worth, see [`Store::portions`].
    portions: f32,
    levels: Box<[BlockId]>,
}

/// Every store of all packs. An empty trough can be the first level of several.
#[derive(Debug, Clone, Default)]
pub struct StableBook {
    stables: Vec<Stable>,
    /// Finds the stores by each of their levels.
    index: BlockIndex,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StableFile {
    holds: StoreKind,
    // Nobody counts the portions of eggs and dung.
    portions: Option<f32>,
    levels: Vec<String>,
}

impl StableFile {
    /// Link the forms, of which no two may be the same.
    fn resolve(
        &self,
        file: &PackFile<'_>,
        blocks: &BlockRegistry,
    ) -> Result<Stable, ContentError> {
        let levels = self.levels.iter().enumerate();
        let levels = levels
            .map(|(i, name)| file.block(format!("levels[{i}]"), name, blocks))
            .collect::<Result<Box<[_]>, _>>()?;
        let least = if self.holds == StoreKind::Dung { 1 } else { 2 };
        let mut rest = &*levels;
        while let Some((first, others)) = rest.split_first() {
            if others.contains(first) {
                let reason = "expected different blocks";
                return Err(file.invalid("levels", reason));
            }
            rest = others;
        }
        if !(least..=16).contains(&levels.len()) {
            let reason = "expected an empty form and up to 15 levels";
            return Err(file.invalid("levels", reason));
        }
        let portions = match self.portions {
            Some(it) if self.holds.is_trough() && it > 0. && it <= 1000. => it,
            None if !self.holds.is_trough() => 1.,
            _ => {
                let reason = "expected up to 1000 for a level of hay, mash or water, and none for anything else";
                return Err(file.invalid("portions", reason));
            },
        };
        Ok(Stable {
            holds: self.holds,
            portions,
            levels,
        })
    }
}

impl PackBook for StableBook {
    const DIRECTORY: &'static str = "stables";

    /// Add one kind of store.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        let raw: StableFile = file.read()?;
        let stable = raw.resolve(file, known.blocks)?;
        // Whoever finds something in a block has to know what it is.
        let mut filled = stable.levels.iter().skip(1);
        if filled.any(|&id| self.at(id).next().is_some()) {
            let reason = "another store has one of these levels";
            return Err(file.invalid("levels", reason));
        }
        self.push(stable);
        Ok(())
    }

    /// Leave out a store without one of its levels.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        let mut book = Self::default();
        let known = self.stables.iter().filter_map(
            |Stable {
                 holds,
                 portions,
                 levels,
             }| {
                let levels = levels.iter().map(|&id| (ids.block)(id));
                Some(Stable {
                    holds: *holds,
                    portions: *portions,
                    levels: levels.collect::<Option<_>>()?,
                })
            },
        );
        known.for_each(|stable| book.push(stable));
        book
    }
}

impl StableBook {
    /// Add a store along with all of its levels.
    fn push(&mut self, stable: Stable) {
        for &level in &stable.levels {
            self.index.add(level, self.stables.len());
        }
        self.stables.push(stable);
    }

    /// List every store that this block is a level of, and which one.
    fn forms(&self, block: BlockId) -> impl Iterator<Item = (&Stable, usize)> {
        let places = self.index.places(block);
        places.filter_map(move |place| {
            let stable = self.stables.get(place)?;
            let level = stable.levels.iter().position(|&id| id == block)?;
            Some((stable, level))
        })
    }

    /// Tell what a block holds or could hold, and how much of it.
    pub fn at(
        &self,
        block: BlockId,
    ) -> impl Iterator<Item = (StoreKind, u8)> + '_ {
        self.forms(block).map(|(it, level)| (it.holds, level as u8))
    }

    /// Tell what is in a block, and how much. An empty one holds nothing yet.
    pub fn filled(&self, block: BlockId) -> Option<(StoreKind, u8)> {
        self.at(block).find(|&(_, level)| level > 0)
    }

    /// Describe what animals get out of a block or put into it, below the open sky. An empty
    /// trough for food is of no use to them, but rain and eggs can come into the others.
    pub fn stock(&self, block: BlockId) -> Option<Store> {
        let forms = self.forms(block).map(|(it, level)| {
            Store::builder()
                .kind(it.holds)
                .level(level as u8)
                .most(it.levels.len() as u8 - 1)
                .portions(it.portions)
                .open(it.holds == StoreKind::Water)
                .build()
        });
        let mut useful = forms.filter(|it| {
            it.level > 0
                || matches!(it.kind, StoreKind::Water | StoreKind::Eggs)
        });
        useful.next()
    }

    /// Tell what one level of a kind is worth in the first of its stores.
    pub fn portions(&self, kind: StoreKind) -> Option<f32> {
        let store = self.stables.iter().find(|it| it.holds == kind)?;
        Some(store.portions)
    }

    /// Find the block with one level more or less of the same.
    pub fn shifted(
        &self,
        block: BlockId,
        kind: StoreKind,
        by: i8,
    ) -> Option<BlockId> {
        let mut forms = self.forms(block).filter(|(it, _)| it.holds == kind);
        forms.find_map(|(it, level)| {
            let next = level.checked_add_signed(by.into())?;
            it.levels.get(next).copied()
        })
    }

    /// Find the only form of what animals leave behind.
    pub fn dung(&self) -> Option<BlockId> {
        let dung =
            self.stables.iter().find(|it| it.holds == StoreKind::Dung)?;
        dung.levels.first().copied()
    }

    /// Tell whether animals can eat out of this block, once somebody fills it.
    pub fn is_manger(&self, block: BlockId) -> bool {
        self.at(block).any(|(kind, _)| kind.is_feed())
    }

    /// Tell whether animals have to walk around this block.
    pub fn is_trough(&self, block: BlockId) -> bool {
        self.at(block).any(|(kind, _)| kind.is_trough())
    }
}
