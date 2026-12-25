//! Bushes that bear fruit once a year, and the climate that they need.
use std::ops::RangeInclusive;

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    BlockRegistry, ContentError, ItemId, ItemRegistry, pack::PackFile,
};
use crate::BlockId;

/// The annual means that a plant can live with, including the bounds.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Habitat {
    /// The coldest and the warmest annual mean in degrees Celsius.
    pub temperature: [f32; 2],
    /// The driest place, as a share of the most rain.
    pub min_rain: f32,
}

/// How a place agrees with a plant, or the first thing that is wrong with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Climate {
    Suitable,
    TooCold,
    TooHot,
    TooDry,
}

impl Habitat {
    /// Judge a place by the annual mean at its height and by its rain.
    pub fn judge(&self, temperature: f32, rain: f32) -> Climate {
        let [coldest, warmest] = self.temperature;
        if temperature < coldest {
            Climate::TooCold
        } else if temperature > warmest {
            Climate::TooHot
        } else if rain < self.min_rain {
            Climate::TooDry
        } else {
            Climate::Suitable
        }
    }
}

/// One kind of berry, known to both forms of its bush.
#[derive(Clone, Debug, PartialEq, TypedBuilder)]
pub struct Berry {
    /// The bush for most of the year, and the one that worlds are generated with.
    pub green: BlockId,
    pub ripe: BlockId,
    pub fruit: ItemId,
    /// How many of them one bush bears.
    pub count: RangeInclusive<u16>,
    /// The local months of the harvest. January is the first month of a northern year,
    /// and July that of a southern one.
    pub months: RangeInclusive<u32>,
    pub habitat: Habitat,
}

/// What the file of a green bush says about its fruit.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BerryFile {
    ripe: String,
    fruit: String,
    count: [u16; 2],
    months: [u32; 2],
    habitat: Habitat,
}

impl BerryFile {
    /// Resolve the fruit and the ripe form of a green bush, which must name it in turn.
    pub(super) fn resolve(
        &self,
        green: BlockId,
        file: &PackFile<'_>,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<Berry, ContentError> {
        let [first, last] = self.months;
        if !(1 <= first && first <= last && last <= 12) {
            return Err(file.invalid(
                "berry.months",
                "expected two months in 1..=12, the earlier one first",
            ));
        }
        let [min, max] = self.count;
        if min == 0 || min > max {
            return Err(file.invalid("berry.count", "expected 1 <= min <= max"));
        }
        let Habitat {
            temperature: [coldest, warmest],
            min_rain,
        } = self.habitat;
        // The comparisons also reject values that are not numbers.
        if !(coldest <= warmest && (0.0..=1.0).contains(&min_rain)) {
            return Err(file.invalid(
                "berry.habitat",
                "expected the lower temperature first and rain in 0..=1",
            ));
        }
        Ok(Berry::builder()
            .green(green)
            .ripe(file.block("berry.ripe", &self.ripe, blocks)?)
            .fruit(file.item("berry.fruit", &self.fruit, items)?)
            .count(min..=max)
            .months(first..=last)
            .habitat(self.habitat)
            .build())
    }
}
