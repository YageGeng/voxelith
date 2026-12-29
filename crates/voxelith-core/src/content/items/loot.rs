//! What somebody has left in a container that nobody can open without breaking it.
use std::ops::RangeInclusive;

use fastrand::Rng;
use serde::Deserialize;

use super::{Angling, ItemId};
use crate::{Content, ItemStack};

/// One thing that can come out, in competition with all the others.
#[derive(Debug, Clone, PartialEq)]
pub struct LootEntry {
    pub item: ItemId,
    pub count: RangeInclusive<u16>,
    pub weight: u16,
}

/// What comes out of a block when it breaks, besides its drops.
///
/// Nothing comes out twice, while every line of a drop table is rolled on its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Loot {
    /// The fewest and the most entries that come out.
    pub draws: RangeInclusive<u8>,
    pub entries: Box<[LootEntry]>,
}

impl Loot {
    /// The most draws and entries. Both bound the work of [`Self::chances`].
    pub(in crate::content) const MOST_DRAWS: u8 = 4;
    pub(in crate::content) const MOST_ENTRIES: usize = 16;
    /// How much of its use a tool or a garment has left after all the years.
    const LEFT: RangeInclusive<f32> = 0.3..=0.8;

    /// Take out some of the things, each of them at most once.
    pub fn draw(&self, rng: &mut Rng, content: &Content) -> Vec<ItemStack> {
        let mut rest: Vec<_> = self.entries.iter().collect();
        let draws = rng.u8(self.draws.clone());
        let drawn = (0..draws).filter_map(|_| {
            let shares = rest.iter().map(|entry| entry.weight);
            let picked = Angling::pick(shares.enumerate(), rng)?;
            let entry = rest.remove(picked);
            let count = rng.u16(entry.count.clone());
            // Food starts to age only now, because nothing got at it before.
            let mut stack = ItemStack::fresh(entry.item, count, content)?;
            stack.durability =
                stack.durability.map(|uses| Self::worn(uses, rng));
            Some(stack)
        });
        drawn.collect()
    }

    /// Wear a new thing down, but never so far that it is useless.
    #[expect(clippy::cast_sign_loss, reason = "a share is never negative")]
    fn worn(uses: u16, rng: &mut Rng) -> u16 {
        let (least, most) = Self::LEFT.into_inner();
        let left = least + (most - least) * rng.f32();
        ((f32::from(uses) * left).round() as u16).max(1)
    }

    /// Tell how likely each entry is to come out of one block.
    pub fn chances(&self) -> Vec<f32> {
        let mut chances = vec![0.; self.entries.len()];
        let share = 1. / self.draws.len() as f32;
        for draws in self.draws.clone() {
            self.follow(draws, share, 0, &mut chances);
        }
        chances
    }

    /// Add up every order in which the draws can go on, with one bit for each entry that
    /// is gone already.
    fn follow(&self, draws: u8, chance: f32, gone: u16, chances: &mut [f32]) {
        let Some(draws) = draws.checked_sub(1) else {
            return;
        };
        let left = || {
            let entries = self.entries.iter().enumerate();
            entries.filter(|(index, _)| gone >> index & 1 == 0)
        };
        let sum: f32 = left().map(|(_, it)| f32::from(it.weight)).sum();
        for (index, entry) in left() {
            let chance = chance * f32::from(entry.weight) / sum;
            if let Some(total) = chances.get_mut(index) {
                *total += chance;
            }
            self.follow(draws, chance, gone | 1 << index, chances);
        }
    }
}

/// The loot of a block file, whose items wait for their IDs.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::content) struct LootFile {
    pub(in crate::content) draws: [u8; 2],
    pub(in crate::content) entries: Vec<LootEntryFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::content) struct LootEntryFile {
    pub(in crate::content) item: String,
    pub(in crate::content) count: [u16; 2],
    pub(in crate::content) weight: u16,
}
