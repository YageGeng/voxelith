//! Bushes that bear fruit once a year, and the climate that they need.
use std::ops::RangeInclusive;
use std::sync::Arc;

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    BlockDef, BlockRegistry, ContentError, ItemId, ItemRegistry, Quotable,
    blocks::BlockLinks, def::Remap, pack::PackFile,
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
    /// Reject the values of a file that no place could meet, or that are no numbers.
    pub(super) fn check(
        &self,
        file: &PackFile<'_>,
        key: &str,
    ) -> Result<(), ContentError> {
        let [coldest, warmest] = self.temperature;
        file.check([(
            coldest <= warmest && (0.0..=1.0).contains(&self.min_rain),
            key,
            "expected the lower temperature first and rain in 0..=1",
        )])
    }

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

impl Quotable for Berry {
    /// Tell what a bush bears, and where it grows.
    fn quote(&self, field: &str) -> Option<String> {
        let [coldest, warmest] = self.habitat.temperature;
        Some(match field {
            "fruits" => Self::range(self.count.clone()),
            "coldest" => coldest.to_string(),
            "warmest" => warmest.to_string(),
            "rain" => Self::percent(self.habitat.min_rain).to_string(),
            _ => return None,
        })
    }
}

impl Berry {
    /// Translate both forms and the fruit. A bush without all three never ripens.
    pub(super) fn remapped(mut self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            green,
            ripe,
            fruit,
            count: _,
            months: _,
            habitat: _,
        } = &mut self;
        *green = (ids.block)(*green)?;
        *ripe = (ids.block)(*ripe)?;
        *fruit = (ids.item)(*fruit)?;
        Some(self)
    }
}

impl BlockRegistry {
    /// Tell how much every plant feeds, once its fruit, its drops and its stub are linked.
    ///
    /// `raw` has the satiety of each item by ID.
    pub(super) fn link_food(&mut self, raw: Arc<[f32]>) {
        let satiety = |item: ItemId, count: &RangeInclusive<u16>| {
            let mean =
                f32::midpoint((*count.start()).into(), (*count.end()).into());
            raw.get(usize::from(item.0)).map_or(0., |food| food * mean)
        };
        let drops = |def: &BlockDef| -> f32 {
            let drops = def.mining.drops.iter();
            drops
                .map(|drop| satiety(drop.item, &drop.count) * drop.chance)
                .sum()
        };
        let foods: Vec<_> = self
            .iter()
            .map(|(_, def)| {
                let stub = def.plant.as_ref().and_then(|it| it.cut_into);
                let stub = stub.and_then(|stub| self.def(stub));
                let fruit = def.berry();
                drops(def)
                    + stub.map_or(0., drops)
                    + fruit.map_or(0., |it| satiety(it.fruit, &it.count))
            })
            .collect();
        for (def, food) in self.defs.iter_mut().zip(foods) {
            // Whatever feeds counts as a plant, but nothing else becomes one.
            if food > 0. || def.plant.is_some() {
                def.plant_mut().food = food;
            }
        }
        self.satiety = raw;
    }

    /// Join both forms of every berry bush, once the fruits have IDs.
    pub(super) fn link_berries(
        &mut self,
        links: &[BlockLinks<'_>],
        items: &ItemRegistry,
    ) -> Result<(), ContentError> {
        let ids = || (1..=u16::MAX).map(BlockId).zip(links);
        for (id, links) in ids() {
            let plant = links.block.plant.as_ref();
            let Some(berry) = plant.and_then(|plant| plant.berry.as_ref())
            else {
                continue;
            };
            let berry = berry.resolve(id, &links.file, self, items)?;
            // Whichever bush comes second would take over the ripe form of the first.
            for form in [berry.green, berry.ripe] {
                if self.berry(form).is_some() {
                    return Err(links.file.invalid(
                        "plant.berry.ripe",
                        "expected a block that is no bush of another berry",
                    ));
                }
                let plant = self.def_mut(form).plant_mut();
                plant.berry = Some(berry.clone());
            }
        }
        for (id, links) in ids() {
            let plant = links.block.plant.as_ref();
            let green = plant
                .and_then(|plant| plant.picked_into.as_ref())
                .map(|name| links.file.block("plant.picked_into", name, self));
            let green = green.transpose()?;
            let ripe = self.berry(id).filter(|berry| berry.ripe == id);
            if ripe.map(|berry| berry.green) != green {
                let reason = ripe.map_or_else(
                    || "the bush does not ripen into this block".to_owned(),
                    |berry| {
                        let bush = self.def(berry.green).expect("green bush");
                        format!(
                            "expected {}, which ripens into this",
                            bush.code
                        )
                    },
                );
                return Err(links.file.invalid("plant.picked_into", reason));
            }
            let growth = self.def(id).and_then(BlockDef::regrows);
            if let Some(growth) = growth.filter(|g| g.withers_into.is_some())
                && self.berry(growth.into).map(|berry| berry.green)
                    != Some(growth.into)
            {
                return Err(links.file.invalid(
                    "plant.regrows.into",
                    "a cutting grows into a green berry bush",
                ));
            }
        }
        Ok(())
    }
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
        let ([first, last], [min, max]) = (self.months, self.count);
        file.check([
            (
                1 <= first && first <= last && last <= 12,
                "plant.berry.months",
                "expected two months in 1..=12, the earlier one first",
            ),
            (
                1 <= min && min <= max,
                "plant.berry.count",
                "expected 1 <= min <= max",
            ),
        ])?;
        self.habitat.check(file, "plant.berry.habitat")?;
        Ok(Berry::builder()
            .green(green)
            .ripe(file.block("plant.berry.ripe", &self.ripe, blocks)?)
            .fruit(file.product("plant.berry.fruit", &self.fruit, items)?)
            .count(min..=max)
            .months(first..=last)
            .habitat(self.habitat)
            .build())
    }
}
