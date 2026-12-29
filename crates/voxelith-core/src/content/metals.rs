//! Read the metals that players melt, cast and forge.
use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    ContentError, ItemRegistry, Quotable,
    def::Remap,
    pack::{Known, PackBook, PackFile},
};
use crate::{Blend, ItemId};

/// One metal with all of its forms that are no goods yet. Its ingot names it.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Metal {
    pub ingot: ItemId,
    /// What is left when somebody chops something up.
    pub bits: ItemId,
    /// An ingot on its way to something else. Without it no hammer makes anything of the metal.
    #[builder(default)]
    pub billet: Option<ItemId>,
    /// The degrees Celsius from which on it is liquid.
    pub melts: u16,
    /// The least tier of an anvil on which it can be forged.
    #[builder(default)]
    pub anvil: u8,
    /// What a crucible takes, and how many units one piece gives.
    pub smelts: Box<[(ItemId, u16)]>,
    /// The pure metals of an alloy, with the least and the most percent of each.
    #[builder(default)]
    pub alloy: Box<[(ItemId, [u8; 2])]>,
    /// Every blend without a name of its own becomes this metal, which counts as nothing but
    /// this pure one when it melts again.
    #[builder(default)]
    pub spoils: Option<ItemId>,
}

/// What would run out of a crucible, whether it is hot enough or not.
#[derive(Debug, Clone, Copy)]
pub struct Molten<'a> {
    pub metal: &'a Metal,
    /// From so many degrees on all of it is liquid. An alloy only melts more easily once it is
    /// one.
    pub melts: u16,
}

/// Every metal of all packs. Packs can do without any.
#[derive(Debug, Clone, Default)]
pub struct MetalBook(Vec<Metal>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetalFile {
    ingot: String,
    bits: String,
    billet: Option<String>,
    melts: u16,
    anvil: Option<u8>,
    smelts: BTreeMap<String, u16>,
    alloy: Option<BTreeMap<String, [u8; 2]>>,
    spoils: Option<String>,
}

impl Quotable for Metal {
    /// Tell when it melts, when a hammer still moves it, and how much an ingot takes.
    fn quote(&self, field: &str) -> Option<String> {
        let nugget = self.smelts.iter().map(|&(_, units)| units).min()?;
        Some(match field {
            "melts" => self.melts.to_string(),
            "forges" => self.forges().to_string(),
            "nuggets" => (Self::INGOT / nugget).to_string(),
            "anvil" => self.anvil.to_string(),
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
    pub fn bit(&self) -> u16 {
        let mut smelts = self.smelts.iter();
        let bits = smelts.find(|(item, _)| *item == self.bits);
        bits.map_or(Self::INGOT, |&(_, units)| units)
    }

    /// Count the bits in some metal, which rounds down.
    pub fn bits_in(&self, units: u16) -> u16 {
        units / self.bit()
    }

    /// Tell whether everything but the ingot is as large as a bit, so that whoever counts the
    /// pieces of a blend need not know which ones they are.
    pub(super) fn is_even(&self) -> bool {
        let mut loose = self.smelts.iter().filter(|it| it.0 != self.ingot);
        loose.all(|(_, units)| *units == self.bit())
    }

    /// Tell the percent of every pure metal that counts when this one melts again.
    ///
    /// Of everything that somebody has added to an alloy it is only the least that this alloy
    /// can do with. So nobody gets more of it out than went in.
    fn pure(&self) -> Vec<(ItemId, u8)> {
        let base = self.alloy.iter().max_by_key(|(_, share)| share);
        let Some(&(base, _)) = base else {
            return vec![(self.spoils.unwrap_or(self.ingot), 100)];
        };
        let added = self.alloy.iter().filter(|(metal, _)| *metal != base);
        let mut pure: Vec<_> =
            added.map(|&(metal, [least, _])| (metal, least)).collect();
        let sum: u16 = pure.iter().map(|(_, share)| u16::from(*share)).sum();
        pure.push((base, 100_u16.saturating_sub(sum) as u8));
        pure
    }

    /// Fill a crucible with so many pieces as large as a bit, with as little as possible of
    /// everything but the main metal, which comes last. Whole pieces can miss the shares, and
    /// then there is no such blend.
    fn filling(&self, pieces: u32) -> Option<Vec<(ItemId, u32)>> {
        let mut parts = self.pure();
        let (main, _) = parts.pop()?;
        let mut rest = pieces;
        let mut filling = Vec::new();
        for (metal, share) in parts {
            let count = (pieces * u32::from(share)).div_ceil(100);
            rest = rest.checked_sub(count)?;
            filling.push((metal, count));
        }
        filling.push((main, rest));
        self.is_made_of(&filling).then_some(filling)
    }

    /// Count the pieces that go into so many ingots of this alloy, one full crucible after the
    /// other.
    pub(super) fn batch(
        &self,
        ingots: u16,
        room: u16,
    ) -> Option<Vec<(ItemId, u32)>> {
        let mut left = u32::from(self.bits_in(Self::INGOT)) * u32::from(ingots);
        let most = u32::from(self.bits_in(room));
        let mut sums: Vec<(ItemId, u32)> = Vec::new();
        while left > 0 && most > 0 {
            let pieces = left.min(most);
            left -= pieces;
            for (index, part) in self.filling(pieces)?.into_iter().enumerate() {
                match sums.get_mut(index) {
                    Some((_, sum)) => *sum += part.1,
                    None => sums.push(part),
                }
            }
        }
        (left == 0).then_some(sums)
    }

    /// Find the smallest filling of a crucible that spends the least on everything but the
    /// main metal.
    pub(super) fn thrift(&self, room: u16) -> Option<Vec<(ItemId, u32)>> {
        let fillings = (1..=u32::from(self.bits_in(room)))
            .filter_map(|pieces| self.filling(pieces));
        fillings.reduce(|best, next| {
            let added = |parts: &[(ItemId, u32)]| {
                let all: u32 = parts.iter().map(|it| it.1).sum();
                let main = parts.last().map_or(0, |it| it.1);
                (all - main, all)
            };
            let [(few, all), (added, sum)] = [added(&best), added(&next)];
            // Compare both shares without any rounding.
            if added * all < few * sum { next } else { best }
        })
    }

    /// Tell whether these parts are nothing but this alloy, each in hundredths of a unit.
    fn is_made_of(&self, parts: &[(ItemId, u32)]) -> bool {
        let all: u32 = parts.iter().map(|(_, amount)| amount).sum();
        !self.alloy.is_empty()
            && self.alloy.len() == parts.len()
            && self.alloy.iter().all(|(metal, share)| {
                let [least, most] = share.map(|it| u32::from(it) * all);
                parts.iter().any(|(it, amount)| {
                    it == metal && (least..=most).contains(&(amount * 100))
                })
            })
    }

    /// Translate every form.
    fn remapped(&self, ids: &Remap<'_>) -> Option<Self> {
        let mut metal = self.clone();
        let Self {
            ingot,
            bits,
            billet,
            smelts,
            alloy,
            spoils,
            melts: _,
            anvil: _,
        } = &mut metal;
        let smelted = smelts.iter_mut().map(|(item, _)| item);
        let mixed = alloy.iter_mut().map(|(item, _)| item);
        let forms = [ingot, bits].into_iter().chain(billet).chain(spoils);
        for item in forms.chain(smelted).chain(mixed) {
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
                && !self.0.iter().any(|it| {
                    it.ingot == item
                        || it.bits == item
                        || it.billet == Some(item)
                });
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
        let shares = raw.alloy.iter().flatten();
        let alloy = shares.map(|(name, &share)| {
            let key = format!("alloy.{name}");
            let [least, most] = share;
            let range = "expected the least and the most percent, from 1 to 99";
            let valid = 0 < least && least <= most && most < 100;
            file.check([(valid, &key, range)])?;
            Ok((file.item(key, name, known.items)?, share))
        });
        let alloy = alloy.collect::<Result<Box<[_]>, ContentError>>()?;
        file.check_unique("alloy", alloy.iter().map(|it| it.0))?;
        let spoils = raw.spoils.as_ref();
        let spoils = spoils
            .map(|name| file.item("spoils", name, known.items))
            .transpose()?;
        let billet = raw.billet.as_ref();
        let billet = billet.map(|name| item("billet", name)).transpose()?;
        file.check([
            (
                raw.alloy.is_none() || (2..=Self::KINDS).contains(&alloy.len()),
                "alloy",
                "expected two to four metals",
            ),
            (
                alloy.is_empty() || spoils.is_none(),
                "spoils",
                "expected no alloy of its own",
            ),
            (
                billet.is_some() == raw.anvil.is_some(),
                "anvil",
                "expected an anvil for a billet, and only for that",
            ),
        ])?;
        let metal = Metal::builder()
            .ingot(item("ingot", &raw.ingot)?)
            .bits(item("bits", &raw.bits)?)
            .billet(billet)
            .melts(raw.melts)
            .anvil(raw.anvil.unwrap_or_default())
            .smelts(smelts)
            .alloy(alloy)
            .spoils(spoils)
            .build();
        let single = billet.and_then(|it| known.items.def(it));
        file.check([
            (
                single.is_none_or(|it| it.max_stack == 1),
                "billet",
                "expected an item without stacks",
            ),
            (
                metal.bits != metal.ingot
                    && billet != Some(metal.ingot)
                    && billet != Some(metal.bits),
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
    /// So many metals share a crucible at most.
    const KINDS: usize = Blend::<ItemId>::MOST;

    /// List every metal.
    pub fn all(&self) -> &[Metal] {
        &self.0
    }

    /// Find a metal by its ingot.
    pub fn get(&self, ingot: ItemId) -> Option<&Metal> {
        self.0.iter().find(|metal| metal.ingot == ingot)
    }

    /// Find the metal of an ingot, or of a piece that somebody works on.
    pub fn of_piece(&self, item: ItemId) -> Option<&Metal> {
        self.0
            .iter()
            .find(|it| it.ingot == item || it.billet == Some(item))
    }

    /// Add up the pure metals in a crucible, in hundredths of a unit.
    pub fn pure(&self, blend: &Blend<ItemId>) -> Vec<(ItemId, u32)> {
        let mut sums: Vec<(ItemId, u32)> = Vec::new();
        for part in blend.parts() {
            let shares = self.get(part.metal).map(Metal::pure);
            for (metal, share) in shares.into_iter().flatten() {
                let amount = u32::from(part.units) * u32::from(share);
                match sums.iter_mut().find(|(it, _)| *it == metal) {
                    Some((_, sum)) => *sum += amount,
                    None => sums.push((metal, amount)),
                }
            }
        }
        sums
    }

    /// Tell what comes of everything in a crucible. Several metals always become an alloy, if
    /// only a poor one.
    pub fn molten(&self, blend: &Blend<ItemId>) -> Option<Molten<'_>> {
        let mut parts = blend.parts();
        let first = self.get(parts.next()?.metal)?;
        let mut melts = first.melts;
        let mut single = true;
        for part in parts {
            melts = melts.max(self.get(part.metal)?.melts);
            single = false;
        }
        let metal = if single {
            first
        } else {
            let pure = self.pure(blend);
            let alloy = self.0.iter().find(|metal| metal.is_made_of(&pure));
            alloy.or_else(|| self.0.iter().find(|it| it.spoils.is_some()))?
        };
        Some(Molten { metal, melts })
    }

    /// Refuse alloys that nobody could make, or that nobody could tell apart. The other metals
    /// are known only now.
    pub(super) fn check(
        &self,
        items: &ItemRegistry,
    ) -> Result<(), ContentError> {
        let refuse = |metal: &Metal, flaw: &str| {
            let code = items.def(metal.ingot).map(|def| &def.code);
            let reason = format!("the metal {code:?} {flaw}");
            Err(ContentError::InvalidRegistry(reason))
        };
        let is_pure = |ingot: ItemId| {
            self.get(ingot)
                .is_some_and(|it| it.alloy.is_empty() && it.spoils.is_none())
        };
        for (index, metal) in self.0.iter().enumerate() {
            let mut parts =
                metal.alloy.iter().map(|it| it.0).chain(metal.spoils);
            if !parts.all(is_pure) {
                return refuse(metal, "takes something that is no pure metal");
            }
            let pure = metal.pure().into_iter();
            let pure: Vec<_> =
                pure.map(|(it, share)| (it, u32::from(share))).collect();
            // The least of everything else has to leave a fair share of the main metal.
            if !metal.alloy.is_empty() && !metal.is_made_of(&pure) {
                return refuse(metal, "cannot add up to a whole");
            }
            let kinds = |it: &Metal| {
                it.alloy.iter().map(|it| it.0.0).collect::<BTreeSet<_>>()
            };
            let mut others = self.0.iter().take(index);
            if others.any(|other| {
                !metal.alloy.is_empty() && kinds(other) == kinds(metal)
                    || metal.spoils.is_some() && other.spoils.is_some()
            }) {
                return refuse(metal, "has the place of another one");
            }
        }
        for (_, def) in items.iter() {
            let bits = def.contains.map(|(bits, _)| bits);
            if bits.is_some_and(|it| !self.0.iter().any(|m| m.bits == it)) {
                let code = &def.code;
                let reason = format!(
                    "{code} contains something but the bits of a metal"
                );
                return Err(ContentError::InvalidRegistry(reason));
            }
        }
        let [first, .., _] = self.0.as_slice() else {
            return Ok(());
        };
        // Any two metals can end up in one crucible, whatever comes of them there.
        if let Some(metal) = self.0.iter().find(|it| it.bit() != first.bit()) {
            return refuse(metal, "has bits of another size than the others");
        }
        if self.0.iter().all(|it| it.spoils.is_none()) {
            return refuse(first, "needs another one for blends that fail");
        }
        Ok(())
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
