//! Read the metals that players melt, cast and forge.
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
};

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    ContentError, ItemRegistry, Quotable,
    def::Remap,
    index::{Book, Entry},
    pack::{Known, PackBook, PackFile, PackLoader},
};
use crate::{Bar, Blend, ItemId};

/// One metal with all of its forms that are no goods yet. Its ingot names it.
///
/// Here is everything that follows from the metal alone. What it does at work stays with the
/// rules of that work: [`crate::Firmness`] and the bits out of a mould in `cast.rs`, its
/// softness under a hammer in `smithing.rs`, and what repairs take in `mend.rs`.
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
    /// What a furnace makes of its ore, and an anvil an ingot. Only metal that no crucible
    /// melts has one.
    #[builder(default)]
    pub bloom: Option<Bloom>,
    /// What a crucible takes, and how many units one piece gives.
    pub smelts: Box<[(ItemId, u16)]>,
    /// The pure metals of an alloy, with the least and the most percent of each.
    #[builder(default)]
    pub alloy: Box<[(ItemId, [u8; 2])]>,
    /// Every blend without a name of its own becomes this metal, which counts as nothing but
    /// this pure one when it melts again.
    #[builder(default)]
    pub spoils: Option<ItemId>,
    /// The units in one bit.
    bit: u16,
    /// The percent of every pure metal that counts when this one melts again. The main one
    /// comes last.
    pure: Box<[(ItemId, u8)]>,
}

/// A lump of metal and slag out of a furnace.
#[derive(Debug, Clone)]
pub struct Bloom {
    pub item: ItemId,
    /// What a bloomery takes. Each piece counts like a bit. Without any, another furnace makes
    /// it.
    pub ores: Box<[ItemId]>,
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
pub type MetalBook = Book<Metal>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetalFile {
    ingot: String,
    bits: String,
    billet: Option<String>,
    melts: u16,
    anvil: Option<u8>,
    bloom: Option<BloomFile>,
    smelts: BTreeMap<String, u16>,
    alloy: Option<BTreeMap<String, [u8; 2]>>,
    spoils: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BloomFile {
    item: String,
    /// Without any, something else than a bloomery has to make it.
    ores: Option<Vec<String>>,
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
            "charge" => self.bloom.as_ref().map(|_| self.charge())?.to_string(),
            _ => return None,
        })
    }
}

impl Metal {
    /// The units in one ingot.
    pub const INGOT: u16 = 100;
    /// The degrees that anything about metal and fire can have.
    pub(in crate::content) const DEGREES: RangeInclusive<u16> = 100..=3000;

    /// Tell whether this is the metal as it comes out of a furnace.
    pub fn is_bloom(&self, item: ItemId) -> bool {
        self.bloom.as_ref().is_some_and(|bloom| bloom.item == item)
    }

    /// Tell whether it comes out of a closed casket instead of a furnace full of ore.
    pub fn is_baked(&self) -> bool {
        self.bloom
            .as_ref()
            .is_some_and(|bloom| bloom.ores.is_empty())
    }

    /// Tell from how many degrees on a hammer moves it.
    pub fn forges(&self) -> u16 {
        self.melts / 2
    }

    /// Tell how many units one bit has. Every other amount of metal is made of whole bits.
    pub fn bit(&self) -> u16 {
        self.bit
    }

    /// Count the pieces of ore that make a bloom, and later an ingot.
    pub fn charge(&self) -> u16 {
        self.bits_in(Self::INGOT)
    }

    /// Count the bits in some metal, which rounds down.
    pub fn bits_in(&self, units: u16) -> u16 {
        units / self.bit
    }

    /// Count the bits that come back for this many voxels, which rounds down.
    pub fn scrap(&self, voxels: u8) -> u16 {
        // No ingot has more voxels.
        let units = u32::from(voxels) * u32::from(Self::INGOT) / Bar::INGOT;
        self.bits_in(units as u16)
    }

    /// Tell whether everything but the ingot is as large as a bit, so that whoever counts the
    /// pieces of a blend need not know which ones they are.
    fn is_even(&self) -> bool {
        let mut loose = self.smelts.iter().filter(|it| it.0 != self.ingot);
        loose.all(|(_, units)| *units == self.bit)
    }

    /// Tell the percent of every pure metal that counts when this one melts again.
    ///
    /// Of everything that somebody has added to an alloy it is only the least that this alloy
    /// can do with. So nobody gets more of it out than went in. Without any it is a single
    /// metal.
    fn shares(
        alloy: &[(ItemId, [u8; 2])],
        single: ItemId,
    ) -> Box<[(ItemId, u8)]> {
        let base = alloy.iter().max_by_key(|(_, share)| share);
        let Some(&(base, _)) = base else {
            return [(single, 100)].into();
        };
        let added = alloy.iter().filter(|(metal, _)| *metal != base);
        let mut pure: Vec<_> =
            added.map(|&(metal, [least, _])| (metal, least)).collect();
        let sum: u16 = pure.iter().map(|(_, share)| u16::from(*share)).sum();
        pure.push((base, 100_u16.saturating_sub(sum) as u8));
        pure.into()
    }

    /// Fill a crucible with so many pieces as large as a bit, with as little as possible of
    /// everything but the main metal, which comes last. Whole pieces can miss the shares, and
    /// then there is no such blend.
    fn filling(&self, pieces: u32) -> Option<Vec<(ItemId, u32)>> {
        let (&(main, _), parts) = self.pure.split_last()?;
        let mut rest = pieces;
        let mut filling = Vec::new();
        for &(metal, share) in parts {
            let count = (pieces * u32::from(share)).div_ceil(100);
            rest = rest.checked_sub(count)?;
            filling.push((metal, count));
        }
        filling.push((main, rest));
        self.is_made_of(&filling).then_some(filling)
    }

    /// Count the pieces that go into so many ingots of this alloy, one full crucible after the
    /// other.
    fn batch(&self, ingots: u16, room: u16) -> Option<Vec<(ItemId, u32)>> {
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
    fn thrift(&self, room: u16) -> Option<Vec<(ItemId, u32)>> {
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
}

impl Entry for Metal {
    /// Finds the only metal of an ingot, a bit, a billet, a bloom, its ore or anything else
    /// that melts.
    fn keys(&self) -> impl Iterator<Item = u16> {
        let forms = [self.ingot, self.bits].into_iter().chain(self.billet);
        let smelted = self.smelts.iter().map(|it| it.0);
        let bloom = self.bloom.iter();
        let bloom =
            bloom.flat_map(|it| it.ores.iter().copied().chain([it.item]));
        forms.chain(smelted).chain(bloom).map(|item| item.0)
    }

    /// Translate every form.
    fn remapped(&self, ids: &Remap<'_>) -> Option<Self> {
        let mut metal = self.clone();
        let Self {
            ingot,
            bits,
            billet,
            bloom,
            smelts,
            alloy,
            spoils,
            pure,
            melts: _,
            anvil: _,
            bit: _,
        } = &mut metal;
        let smelted = smelts.iter_mut().map(|(item, _)| item);
        let mixed = alloy.iter_mut().map(|(item, _)| item);
        let mixed = mixed.chain(pure.iter_mut().map(|(item, _)| item));
        let forms = [ingot, bits].into_iter().chain(billet).chain(spoils);
        let bloom = bloom.iter_mut();
        let bloom =
            bloom.flat_map(|it| it.ores.iter_mut().chain([&mut it.item]));
        let forms = forms.chain(bloom);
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
            let item = file.product(key, name, known.items)?;
            let free = self.of(item).is_none();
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
                Metal::DEGREES.contains(&raw.melts),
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
        let ingot = item("ingot", &raw.ingot)?;
        let bloom = raw.bloom.as_ref().map(|bloom| {
            let smelted = bloom.ores.is_some();
            let ores = bloom.ores.iter().flatten().enumerate();
            let ores = ores.map(|(index, name)| {
                let key = format!("bloom.ores[{index}]");
                let ore = file.item(key.clone(), name, known.items)?;
                // Bits can go back into the furnace.
                let free = self.of(ore).is_none();
                let formed = Some(ore) == billet || ore == ingot;
                let def = known.items.def(ore);
                // A click with coal would never tell which of both it is.
                let uniform =
                    def.is_some_and(|it| it.is_uniform() && it.coal.is_none());
                file.check([
                    (free, &key, "another metal has this item"),
                    (!formed && uniform, &key, "expected ore or bits"),
                ])?;
                Ok(ore)
            });
            let ores = ores.collect::<Result<Box<[_]>, ContentError>>()?;
            file.check_unique("bloom.ores", ores.iter().copied())?;
            let item = item("bloom.item", &bloom.item)?;
            file.check_product("bloom.item", item, known.items)?;
            file.check([
                (
                    !smelted || !ores.is_empty(),
                    "bloom.ores",
                    "expected some ore",
                ),
                (
                    !ores.contains(&item)
                        && Some(item) != billet
                        && smelts.iter().all(|it| it.0 != item),
                    "bloom.item",
                    "expected something that nobody melts",
                ),
            ])?;
            Ok::<_, ContentError>(Bloom { item, ores })
        });
        let bloom = bloom.transpose()?;
        file.check([
            (
                bloom.is_none() || raw.billet.is_some(),
                "bloom",
                "expected a metal that a hammer moves",
            ),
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
            (
                raw.anvil.is_none_or(|tier| {
                    let mut blocks = known.blocks.iter();
                    tier > 0 && blocks.any(|(_, it)| it.anvil() >= Some(tier))
                }),
                "anvil",
                "expected a tier that some anvil has",
            ),
        ])?;
        let bits = item("bits", &raw.bits)?;
        // A metal whose bits never melt is refused below, whatever one of them counts.
        let bit = smelts.iter().find(|(item, _)| *item == bits);
        let metal = Metal::builder()
            .ingot(ingot)
            .bits(bits)
            .bit(bit.map_or(Metal::INGOT, |&(_, units)| units))
            .pure(Metal::shares(&alloy, spoils.unwrap_or(ingot)))
            .billet(billet)
            .bloom(bloom)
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
                metal.smelts.iter().all(|it| it.1 % metal.bit == 0),
                "smelts",
                "expected everything to consist of whole bits",
            ),
        ])?;
        self.push(metal);
        Ok(())
    }

    /// Leave out a metal without one of its forms.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        Book::remapped(self, ids)
    }

    /// Read every metal, and then compare them, which takes all of them.
    fn load(
        packs: &[PackLoader],
        known: Known<'_>,
    ) -> Result<Self, ContentError> {
        let mut book = Self::default();
        let files = PackLoader::files(packs, Self::DIRECTORY)?;
        for file in &files {
            book.read(file, known)?;
        }
        book.check(&files, known.items)?;
        book.check_contents(packs, known.items)?;
        Ok(book)
    }
}

/// Room for the amount of every pure metal in one crucible.
type Sums = [(ItemId, u32); MetalBook::KINDS * MetalBook::KINDS];

impl MetalBook {
    /// So many metals share a crucible at most, and so many make an alloy.
    const KINDS: usize = Blend::<ItemId>::MOST;

    /// Find the metal that an item is a form of. No two of them share one.
    fn of(&self, item: ItemId) -> Option<&Metal> {
        self.first_about(item.0)
    }

    /// Find a metal by its ingot.
    pub fn get(&self, ingot: ItemId) -> Option<&Metal> {
        self.of(ingot).filter(|metal| metal.ingot == ingot)
    }

    /// Find the metal of an ingot, of a bloom, or of a piece that somebody works on.
    pub fn of_piece(&self, item: ItemId) -> Option<&Metal> {
        self.of(item).filter(|it| {
            it.ingot == item || it.billet == Some(item) || it.is_bloom(item)
        })
    }

    /// Find the metal that a furnace gets out of this ore, and the bloom that it makes.
    pub fn blooming(&self, ore: ItemId) -> Option<(&Metal, ItemId)> {
        let metal = self.of(ore)?;
        let bloom = metal.bloom.as_ref()?;
        bloom.ores.contains(&ore).then_some((metal, bloom.item))
    }

    /// Tell what one piece of an item gives in a crucible, and how many units of it.
    pub fn smelting(&self, item: ItemId) -> Option<(&Metal, u16)> {
        let metal = self.of(item)?;
        let mut smelts = metal.smelts.iter();
        let &(_, units) = smelts.find(|(it, _)| *it == item)?;
        Some((metal, units))
    }

    /// Add up the pure metals in a crucible, in hundredths of a unit.
    pub fn pure(&self, blend: &Blend<ItemId>) -> Vec<(ItemId, u32)> {
        self.sum(blend, &mut Self::nothing()).to_vec()
    }

    /// Begin a sum of pure metals.
    fn nothing() -> Sums {
        [(ItemId(0), 0); Self::KINDS * Self::KINDS]
    }

    /// Add up the pure metals in a crucible without any allocation, because every frame looks
    /// into the crucible in a hand.
    fn sum<'a>(
        &self,
        blend: &Blend<ItemId>,
        sums: &'a mut Sums,
    ) -> &'a [(ItemId, u32)] {
        let mut count = 0;
        for part in blend.parts() {
            let pure = self.get(part.metal).map_or(&[][..], |it| &it.pure);
            for &(metal, share) in pure {
                let amount = u32::from(part.units) * u32::from(share);
                // The first free place comes right behind the known metals.
                let place =
                    sums.iter().take(count).position(|it| it.0 == metal);
                let place = place.unwrap_or(count);
                count = count.max(place + 1);
                if let Some((known, sum)) = sums.get_mut(place) {
                    *known = metal;
                    *sum += amount;
                }
            }
        }
        sums.get(..count).unwrap_or_default()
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
            let mut sums = Self::nothing();
            let pure = self.sum(blend, &mut sums);
            let alloy = self.entries.iter().find(|it| it.is_made_of(pure));
            let poor = || self.entries.iter().find(|it| it.spoils.is_some());
            alloy.or_else(poor)?
        };
        Some(Molten { metal, melts })
    }

    /// Find an alloy whose parts players can count in nuggets, which takes pieces of one size.
    fn counted(&self, alloy: ItemId) -> Option<&Metal> {
        let metal = self.get(alloy)?;
        let mut parts = metal.alloy.iter();
        let even = |&(it, _): &_| self.get(it).is_some_and(Metal::is_even);
        parts.all(even).then_some(metal)
    }

    /// Count the nuggets of one metal in so many ingots of an alloy, melted one full crucible
    /// after the other.
    pub(super) fn in_batch(
        &self,
        [alloy, part]: [ItemId; 2],
        ingots: u16,
        room: u16,
    ) -> Option<u32> {
        let batch = self.counted(alloy)?.batch(ingots, room)?;
        Some(batch.iter().find(|it| it.0 == part)?.1)
    }

    /// Count the nuggets of one metal in the filling of a crucible that spends the least on
    /// whatever is added to the main one.
    pub(super) fn in_thrift(
        &self,
        [alloy, part]: [ItemId; 2],
        room: u16,
    ) -> Option<u32> {
        let filling = self.counted(alloy)?.thrift(room)?;
        Some(filling.iter().find(|it| it.0 == part)?.1)
    }

    /// Refuse alloys that nobody could make, or that nobody could tell apart. Each metal has
    /// the file at the same place.
    fn check(
        &self,
        files: &[PackFile<'_>],
        items: &ItemRegistry,
    ) -> Result<(), ContentError> {
        let is_pure = |ingot: ItemId| {
            self.get(ingot)
                .is_some_and(|it| it.alloy.is_empty() && it.spoils.is_none())
        };
        let kinds = |it: &Metal| {
            it.alloy.iter().map(|it| it.0.0).collect::<BTreeSet<_>>()
        };
        let first = self.entries.first().map(|metal| metal.bit);
        let several = self.entries.len() > 1;
        for (index, (metal, file)) in self.entries.iter().zip(files).enumerate()
        {
            let pure = metal.pure.iter();
            let pure: Vec<_> =
                pure.map(|&(it, share)| (it, u32::from(share))).collect();
            let others = || self.entries.iter().take(index);
            // The other metal can be the wrong one, so the reason names it.
            let mut alloyed = metal.alloy.iter().map(|it| it.0);
            let mixed = alloyed.find(|&it| !is_pure(it));
            let spoiled = metal.spoils.filter(|&it| !is_pure(it));
            for (key, item) in [("alloy", mixed), ("spoils", spoiled)] {
                if let Some(def) = item.and_then(|item| items.def(item)) {
                    let reason = format!("{} is no pure metal", def.code);
                    return Err(file.invalid(key, reason));
                }
            }
            file.check([
                // The least of everything else has to leave a fair share of the main metal.
                (
                    metal.alloy.is_empty() || metal.is_made_of(&pure),
                    "alloy",
                    "the shares cannot add up to a whole",
                ),
                (
                    metal.alloy.is_empty()
                        || others().all(|it| kinds(it) != kinds(metal)),
                    "alloy",
                    "has the place of another one with the same metals",
                ),
                (
                    metal.spoils.is_none()
                        || others().all(|it| it.spoils.is_none()),
                    "spoils",
                    "has the place of another one for blends that fail",
                ),
                // Any two metals can end up in one crucible, whatever comes of them there.
                (
                    first == Some(metal.bit),
                    "smelts",
                    "has bits of another size than the other metals",
                ),
                (
                    !several || self.entries.iter().any(|it| it.spoils.is_some()),
                    "spoils",
                    "expected one of several metals to stand for blends that fail",
                ),
            ])?;
        }
        Ok(())
    }

    /// Refuse items that contain anything but the bits of a metal.
    fn check_contents(
        &self,
        packs: &[PackLoader],
        items: &ItemRegistry,
    ) -> Result<(), ContentError> {
        let bits = |item| self.of(item).is_some_and(|it| it.bits == item);
        for (_, def) in items.iter() {
            if def.contains.is_some_and(|(item, _)| !bits(item)) {
                let reason = "expected the bits of a metal";
                return ItemRegistry::blame(
                    packs,
                    &def.code,
                    ("contains.item", reason),
                );
            }
        }
        Ok(())
    }
}
