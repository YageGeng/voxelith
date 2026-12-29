//! Read the metals that players melt, cast and forge.
use std::collections::BTreeMap;

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    ContentError, Quotable,
    def::Remap,
    pack::{Known, PackBook, PackFile},
};
use crate::{ItemId, ItemStack};

/// One metal with all of its forms that are no goods yet. Its ingot names it.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Metal {
    pub ingot: ItemId,
    /// What is left when somebody chops something up.
    pub bits: ItemId,
    /// An ingot on its way to something else.
    pub billet: ItemId,
    /// The degrees Celsius from which on it is liquid.
    pub melts: u16,
    /// The least tier of an anvil on which it can be forged.
    pub anvil: u8,
    /// What a crucible takes, and how many units one piece gives.
    pub smelts: Box<[(ItemId, u16)]>,
}

/// Every metal of all packs. Packs can do without any.
#[derive(Debug, Clone, Default)]
pub struct MetalBook(Vec<Metal>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetalFile {
    ingot: String,
    bits: String,
    billet: String,
    melts: u16,
    anvil: u8,
    smelts: BTreeMap<String, u16>,
}

impl Quotable for Metal {
    /// Tell when it melts, when a hammer still moves it, and how much an ingot takes.
    fn quote(&self, field: &str) -> Option<String> {
        let nugget = self.smelts.iter().map(|&(_, units)| units).min()?;
        Some(match field {
            "melts" => self.melts.to_string(),
            "forges" => self.forges().to_string(),
            "nuggets" => (Self::INGOT / nugget).to_string(),
            _ => return None,
        })
    }
}

impl Metal {
    /// The units in one ingot.
    pub const INGOT: u16 = 100;

    /// Tell from how many degrees on a hammer moves it.
    pub fn forges(&self) -> u16 {
        self.melts / 2
    }

    /// Tell how many units one bit has. Every other amount of metal is made of whole bits.
    pub(super) fn bit(&self) -> u16 {
        let mut smelts = self.smelts.iter();
        let bits = smelts.find(|(item, _)| *item == self.bits);
        bits.map_or(Self::INGOT, |&(_, units)| units)
    }

    /// Count the bits in some metal, which rounds down.
    pub fn bits_in(&self, units: u16) -> u16 {
        units / self.bit()
    }

    /// Translate every form.
    fn remapped(&self, ids: &Remap<'_>) -> Option<Self> {
        let mut metal = self.clone();
        let Self {
            ingot,
            bits,
            billet,
            smelts,
            melts: _,
            anvil: _,
        } = &mut metal;
        let smelted = smelts.iter_mut().map(|(item, _)| item);
        for item in [ingot, bits, billet].into_iter().chain(smelted) {
            *item = (ids.item)(*item)?;
        }
        Some(metal)
    }
}

impl PackBook for MetalBook {
    const DIRECTORY: &'static str = "metals";

    /// Add one metal, which shares nothing with the others.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        let raw: MetalFile = file.read()?;
        let item = |key: &str, name: &str| {
            let item = file.item(key, name, known.items)?;
            let free = self.smelting(item).is_none()
                && !self
                    .0
                    .iter()
                    .any(|it| [it.ingot, it.bits, it.billet].contains(&item));
            file.check([(free, key, "another metal has this item")])?;
            Ok::<_, ContentError>(item)
        };
        let smelts = raw.smelts.iter().map(|(name, &units)| {
            let key = format!("smelts.{name}");
            let range = "expected 1 to 100 units";
            file.check([((1..=Metal::INGOT).contains(&units), &key, range)])?;
            Ok((item(&key, name)?, units))
        });
        let smelts = smelts.collect::<Result<Box<[_]>, ContentError>>()?;
        file.check_unique("smelts", smelts.iter().map(|it| it.0))?;
        file.check([
            (!smelts.is_empty(), "smelts", "expected something to melt"),
            (
                (100..=3000).contains(&raw.melts),
                "melts",
                "expected 100 to 3000 degrees",
            ),
        ])?;
        let metal = Metal::builder()
            .ingot(item("ingot", &raw.ingot)?)
            .bits(item("bits", &raw.bits)?)
            .billet(item("billet", &raw.billet)?)
            .melts(raw.melts)
            .anvil(raw.anvil)
            .smelts(smelts)
            .build();
        let single = known.items.def(metal.billet).map(|it| it.max_stack);
        file.check([
            (
                single == Some(1),
                "billet",
                "expected an item without stacks",
            ),
            (
                metal.bits != metal.ingot
                    && metal.ingot != metal.billet
                    && metal.billet != metal.bits,
                "ingot",
                "expected three different items",
            ),
            (
                metal.smelts.iter().any(|it| it.0 == metal.bits),
                "smelts",
                "expected the bits to melt again",
            ),
            (
                metal.smelts.contains(&(metal.ingot, Metal::INGOT)),
                "smelts",
                "expected 100 units for the ingot",
            ),
            (
                metal.smelts.iter().all(|it| it.1 % metal.bit() == 0),
                "smelts",
                "expected everything to consist of whole bits",
            ),
        ])?;
        self.0.push(metal);
        Ok(())
    }

    /// Leave out a metal without one of its forms.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        Self(self.0.iter().filter_map(|it| it.remapped(ids)).collect())
    }
}

impl MetalBook {
    /// List every metal.
    pub fn all(&self) -> &[Metal] {
        &self.0
    }

    /// Find a metal by its ingot.
    pub fn get(&self, ingot: ItemId) -> Option<&Metal> {
        self.0.iter().find(|metal| metal.ingot == ingot)
    }

    /// Find the metal that a stack is made of or holds.
    pub fn of(&self, stack: &ItemStack) -> Option<&Metal> {
        let ingot = stack.melt().map_or(stack.item, |melt| melt.metal);
        self.get(ingot).or_else(|| self.of_billet(stack.item))
    }

    /// Find the metal of a piece that somebody works on.
    pub fn of_billet(&self, billet: ItemId) -> Option<&Metal> {
        self.0.iter().find(|metal| metal.billet == billet)
    }

    /// Tell what one piece of an item gives in a crucible, and how many units of it.
    pub fn smelting(&self, item: ItemId) -> Option<(&Metal, u16)> {
        self.0.iter().find_map(|metal| {
            let mut smelts = metal.smelts.iter();
            let &(_, units) = smelts.find(|(it, _)| *it == item)?;
            Some((metal, units))
        })
    }
}
