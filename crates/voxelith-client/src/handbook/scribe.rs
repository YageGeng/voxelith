//! Put what the rules say about items into words, in any installed language.
use std::{collections::BTreeSet, fmt::Display, ops::RangeInclusive};

use voxelith_core::{
    AnimalId, BlockDef, BlockId, Content, FoodCategory, FoodDef, Furniture,
    GarmentSlot, Hearth, Ingredient, ItemDef, ItemId, Nutrient, Step, ToolKind,
    Translations, Way, Work,
};

use crate::i18n::Lang;

/// What stands beside the picture of one way: what to do, and what else matters.
pub(super) struct Caption {
    pub(super) action: String,
    pub(super) details: Vec<String>,
}

/// Write in one language.
pub(super) struct Scribe<'a> {
    pub(super) content: &'a Content,
    pub(super) lang: &'a Translations,
    pub(super) locale: &'a str,
}

impl Scribe<'_> {
    /// More blocks than this in one line are only counted.
    const NAMES: usize = 4;

    /// Show a missing key as itself, like every other label.
    pub(super) fn text<'a>(&'a self, key: &'a str) -> &'a str {
        self.lang.get(self.locale, key).unwrap_or(key)
    }

    /// Put values into a text.
    fn format(&self, key: &str, args: &[(&str, String)]) -> String {
        Lang::fill(self.text(key), args)
    }

    /// Name an item. Every ID on a page comes from the same content.
    pub(super) fn item(&self, id: ItemId) -> &str {
        let def = self.content.items.def(id);
        def.map_or("", |def| self.lang.item_name(self.locale, def))
    }

    /// Name a species for a text about it.
    fn animal(&self, id: AnimalId) -> (&'static str, String) {
        let def = self.content.animals.def(id);
        let name = def.map_or_else(String::new, |def| {
            self.text(&def.name_key()).to_owned()
        });
        ("animal", name)
    }

    /// Name a kind of tool, whatever it is made of.
    fn tool(&self, kind: ToolKind) -> &str {
        self.text(match kind {
            ToolKind::Pickaxe => "handbook.pickaxe",
            ToolKind::Axe => "handbook.axe",
            ToolKind::Shovel => "handbook.shovel",
            ToolKind::Knife => "handbook.knife",
            ToolKind::Firestarter => "handbook.firestarter",
            ToolKind::Hoe => "handbook.hoe",
            ToolKind::Hammer => "handbook.hammer",
            ToolKind::Spear => "handbook.spear",
            ToolKind::Bow => "handbook.bow",
            ToolKind::Rope => "handbook.rope",
            ToolKind::Shield => "handbook.shield",
            ToolKind::Rod => "handbook.rod",
        })
    }

    /// Name whatever a recipe asks for.
    fn ingredient(&self, wanted: Ingredient) -> String {
        match wanted {
            Ingredient::Item(item) => self.item(item).to_owned(),
            Ingredient::Tool(kind) => self.tool(kind).to_owned(),
            Ingredient::Tag(tag) => {
                let name = self.content.items.tag_name(tag).unwrap_or_default();
                self.text(&format!("tag.{name}")).to_owned()
            },
        }
    }

    /// Join names the way the language does.
    fn list(&self, names: Vec<String>) -> String {
        names.join(self.text("handbook.comma"))
    }

    /// Name some blocks, each kind once.
    fn blocks(&self, ids: &[BlockId]) -> String {
        let defs = ids.iter().filter_map(|&id| self.content.blocks.def(id));
        let mut names: Vec<String> = Vec::new();
        for def in defs {
            let name = self.lang.block_name(self.locale, def);
            if !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
        }
        let count = names.len();
        if count <= Self::NAMES {
            return self.list(names);
        }
        names.truncate(Self::NAMES);
        let args = [("names", self.list(names)), ("count", count.to_string())];
        self.format("handbook.many", &args)
    }

    /// Write a range as one number if both ends are the same.
    pub(super) fn range<T: Display + PartialEq>(
        range: &RangeInclusive<T>,
    ) -> String {
        let (min, max) = (range.start(), range.end());
        if min == max {
            min.to_string()
        } else {
            format!("{min}–{max}")
        }
    }

    /// Tell when and where a bush bears fruit.
    fn season(&self, bush: BlockId) -> Vec<String> {
        let def = self.content.blocks.def(bush);
        let Some(berry) = def.and_then(BlockDef::berry) else {
            return Vec::new();
        };
        let month = |month: &u32| {
            let key = format!("month.{month}");
            self.text(&key).to_owned()
        };
        let [coldest, warmest] = berry.habitat.temperature;
        vec![
            self.format(
                "handbook.season",
                &[
                    ("first", month(berry.months.start())),
                    ("last", month(berry.months.end())),
                ],
            ),
            self.format(
                "handbook.climate",
                &[
                    ("coldest", coldest.to_string()),
                    ("warmest", warmest.to_string()),
                ],
            ),
        ]
    }

    /// Describe one way in words. The cells beside it show its items.
    pub(super) fn way(&self, way: &Way) -> Caption {
        let blocks = || ("blocks", self.blocks(&way.blocks));
        let hours = |hours: f32| [("hours", hours.to_string())];
        let mut details = Vec::new();
        let action = match &way.step {
            Step::Mine {
                chance,
                faster,
                unless,
            } => {
                let needed = way.inputs.iter().flatten().next();
                let count = way.output.as_ref().map(|(_, count)| count);
                if *chance < 1. {
                    let percent = format!("{:.0}", chance * 100.);
                    let args = [("percent", percent)];
                    details.push(self.format("handbook.chance", &args));
                } else if let Some(count) =
                    count.filter(|count| **count != (1..=1))
                {
                    let args = [("count", Self::range(count))];
                    details.push(self.format("handbook.count", &args));
                }
                for (tool, key) in
                    [(faster, "handbook.faster"), (unless, "handbook.unless")]
                {
                    if let Some(kind) = tool {
                        let tool = self.tool(*kind).to_owned();
                        details.push(self.format(key, &[("tool", tool)]));
                    }
                }
                details.extend(self.regrowth(&way.blocks));
                match needed {
                    Some(tool) => {
                        let tool = self.ingredient(tool.item);
                        let args = [blocks(), ("tool", tool)];
                        self.format("handbook.mine_with", &args)
                    },
                    None => self.format("handbook.mine", &[blocks()]),
                }
            },
            Step::Pick { .. } => {
                if let Some((_, count)) = &way.output {
                    let args = [("count", Self::range(count))];
                    details.push(self.format("handbook.count", &args));
                }
                let bush = way.blocks.first();
                details.extend(bush.into_iter().flat_map(|&b| self.season(b)));
                self.format("handbook.pick", &[blocks()])
            },
            Step::Plant { days: [min, max] } => {
                let bush = way.blocks.first();
                details.extend(bush.into_iter().flat_map(|&b| self.season(b)));
                let days = Self::range(&(*min..=*max));
                self.format("handbook.plant", &[blocks(), ("days", days)])
            },
            Step::Sow {
                days,
                temperature: [coldest, warmest],
            } => {
                let args = [
                    ("coldest", coldest.to_string()),
                    ("warmest", warmest.to_string()),
                ];
                details.push(self.format("handbook.grows", &args));
                let ripe = way.blocks.first();
                let ripe = ripe.and_then(|&id| self.content.blocks.def(id));
                let crop = ripe.and_then(BlockDef::crop);
                let changes = crop.map(|crop| crop.needs.map(|need| -need));
                details.extend(changes.and_then(|changes| {
                    self.nutrients("handbook.nutrients", changes)
                }));
                let days = ("days", days.to_string());
                self.format("handbook.sow", &[blocks(), days])
            },
            Step::Craft => {
                details.push(self.inputs(way));
                self.text("handbook.craft").to_owned()
            },
            Step::Work(work) => {
                details.push(self.inputs(way));
                let key = match work {
                    Work::Knapping => "handbook.knap",
                    Work::Clay => "handbook.mold",
                };
                self.text(key).to_owned()
            },
            Step::Fire { hours: time } => {
                details.push(self.inputs(way));
                self.format("handbook.fire", &hours(*time))
            },
            Step::Process { seconds, days } => {
                details.push(self.inputs(way));
                if let Some([min, max]) = days {
                    let days = [("days", Self::range(&(*min..=*max)))];
                    details.push(self.format("handbook.process_days", &days));
                }
                let seconds = ("seconds", seconds.to_string());
                self.format("handbook.process", &[blocks(), seconds])
            },
            Step::Cook(hearth) => {
                let key = match hearth {
                    Hearth::Pit => "handbook.cook",
                    Hearth::Oven => "handbook.bake",
                };
                self.format(key, &hours(hearth.cook_hours()))
            },
            Step::Fill => self.text("handbook.fill_pot").to_owned(),
            Step::Reduce { hours: time } => {
                self.format("handbook.reduce", &hours(*time))
            },
            Step::Ash { hours: time } => {
                let time = ("hours", time.to_string());
                self.format("handbook.ash", &[blocks(), time])
            },
            Step::Stew {
                base,
                extras,
                seasonings,
            } => {
                let name = |group: &FoodCategory| self.text(group.key());
                let mut extras: Vec<_> =
                    extras.iter().map(|it| name(it).to_owned()).collect();
                extras.dedup();
                let extras = [("extras", self.list(extras))];
                details.push(self.format("handbook.extras", &extras));
                if !seasonings.is_empty() {
                    let names = seasonings.iter();
                    let names = names.map(|&id| self.item(id).to_owned());
                    let names = [("names", self.list(names.collect()))];
                    details.push(self.format("handbook.seasonings", &names));
                }
                // Each of the two takes a slot of its own.
                let base = base.chunk_by(PartialEq::eq).filter_map(|same| {
                    let name = name(same.first()?);
                    Some(match same.len() {
                        1 => name.to_owned(),
                        count => format!("{name} ×{count}"),
                    })
                });
                let base = [("base", self.list(base.collect()))];
                self.format("handbook.stew", &base)
            },
            Step::Ladle { portions } => {
                let args = [("portions", portions.to_string())];
                self.format("handbook.ladle", &args)
            },
            Step::Light => self.format("handbook.light", &[blocks()]),
            Step::BurnOut { hours: time } => {
                self.format("handbook.burn_out", &hours(*time))
            },
            Step::Change => self.format("handbook.change", &[blocks()]),
            Step::Rot => self.text("handbook.rot").to_owned(),
            Step::Milk(animal) => {
                self.format("handbook.milk", &[self.animal(*animal)])
            },
            Step::Fish => self.text("handbook.fish").to_owned(),
            Step::Lay(animal) => {
                self.format("handbook.lay", &[self.animal(*animal)])
            },
            Step::Butcher(animal) => {
                if let Some((_, count)) = &way.output {
                    let args = [("count", Self::range(count))];
                    details.push(self.format("handbook.butcher_count", &args));
                }
                self.format("handbook.butcher", &[self.animal(*animal)])
            },
        };
        if !way.also.is_empty() {
            let names = way.also.iter().map(|&(id, count)| match count {
                1 => self.item(id).to_owned(),
                count => format!("{} ×{count}", self.item(id)),
            });
            let names = [("names", self.list(names.collect()))];
            details.push(self.format("handbook.also", &names));
        }
        Caption { action, details }
    }

    /// Name what goes into the soil or comes out of it, if there is anything.
    fn nutrients(&self, key: &str, changes: [f32; 3]) -> Option<String> {
        let changes = Nutrient::ALL.into_iter().zip(changes);
        let names: Vec<_> = changes
            .filter(|(_, change)| *change != 0.)
            .map(|(it, change)| format!("{} {change:+}", self.text(it.key())))
            .collect();
        (!names.is_empty())
            .then(|| self.format(key, &[("names", self.list(names))]))
    }

    /// Tell when a plant comes back after it was cut.
    fn regrowth(&self, blocks: &[BlockId]) -> Option<String> {
        let registry = &self.content.blocks;
        let stub = blocks
            .iter()
            .find_map(|&id| registry.def(id)?.plant.as_ref()?.cut_into)?;
        let [min, max] = registry.def(stub)?.regrows()?.days;
        let days = Self::range(&(min..=max));
        Some(self.format("handbook.regrows", &[("days", days)]))
    }

    /// Add up everything that a way takes, in the order in which it appears.
    fn inputs(&self, way: &Way) -> String {
        let mut sums: Vec<(Ingredient, u16)> = Vec::new();
        for input in way.inputs.iter().flatten() {
            match sums.iter_mut().find(|(item, _)| *item == input.item) {
                Some((_, sum)) => *sum += input.count,
                None => sums.push((input.item, input.count)),
            }
        }
        let names = sums.into_iter().map(|(item, count)| {
            let name = self.ingredient(item);
            // A tool only wears down.
            if matches!(item, Ingredient::Tool(_)) {
                name
            } else {
                format!("{name} ×{count}")
            }
        });
        self.list(names.collect())
    }

    /// List what the files say about an item, as far as it makes a difference in the game.
    pub(super) fn facts(&self, id: ItemId) -> Vec<String> {
        let Content { items, blocks, .. } = self.content;
        let Some(def) = items.def(id) else {
            return Vec::new();
        };
        let mut facts = Vec::new();
        if let Some(tool) = def.tool {
            let args = [("uses", tool.durability.to_string())];
            facts.push(self.format("handbook.tool", &args));
        }
        if let Some(food) = def.food {
            // A sealed crock multiplies both times.
            let rate = FoodDef::decay(FoodDef::MILD.0, None, food.keeps);
            let hours = |hours: f32| (hours / rate).round().to_string();
            let args = [
                ("satiety", food.satiety.to_string()),
                ("fresh", hours(food.fresh_hours)),
                ("rot", hours(food.rot_hours)),
            ];
            // Neither a meal nor an ingredient has a number of its own.
            let key = if food.is_meal() {
                "handbook.meal"
            } else if food.cook_only {
                "handbook.cook_only"
            } else {
                "handbook.food"
            };
            facts.push(self.format(key, &args));
            if let Some(group) = food.category {
                let group = [("group", self.text(group.key()).to_owned())];
                facts.push(self.format("handbook.group", &group));
            }
            if let Some(stew) = food.stew {
                let stew = [("satiety", stew.to_string())];
                facts.push(self.format("handbook.stewed", &stew));
            }
        }
        if let Some(satiety) = def.seasoning {
            let args = [("satiety", satiety.to_string())];
            facts.push(self.format("handbook.seasoning", &args));
        }
        if let Some(fertilizer) = &def.fertilizer {
            let feed = fertilizer.feed;
            facts.extend(self.nutrients("handbook.fertilizer", feed));
            if fertilizer.ash > 0. {
                let args = [("amount", fertilizer.ash.to_string())];
                facts.push(self.format("handbook.potash", &args));
            }
        }
        if let Some(shield) = def.shield {
            let args = [
                ("lowered", shield.lowered.to_string()),
                ("raised", shield.raised.to_string()),
            ];
            facts.push(self.format("shield.tip", &args));
        }
        if let Some(garment) = &def.garment {
            let armor = garment.armor;
            let share = armor.map_or(0., |it| (it.share * 100.).round());
            let args = [
                ("warmth", garment.warmth.to_string()),
                ("hours", garment.life.to_string()),
                ("flat", armor.map_or(0., |it| it.flat).to_string()),
                ("share", share.to_string()),
            ];
            let key = match garment.slot {
                GarmentSlot::Upper => "handbook.upper",
                GarmentSlot::Lower => "handbook.lower",
                GarmentSlot::Armor => "handbook.armor",
            };
            facts.push(self.format(key, &args));
        }
        if let Some(hours) = def.fuel_hours {
            let args = [("hours", hours.to_string())];
            facts.push(self.format("handbook.fuel", &args));
        }
        let Some(block) = def.placed().and_then(|id| blocks.def(id)) else {
            return facts;
        };
        if let Some(container) = block.container {
            let args = [("slots", container.slots.to_string())];
            facts.push(self.format("handbook.slots", &args));
            if container.spoilage < 1. {
                let args = [("spoilage", container.spoilage.to_string())];
                facts.push(self.format("handbook.spoilage", &args));
            }
        }
        for (holds, key) in [
            (
                block.container.is_some_and(|it| it.carried),
                "handbook.carried",
            ),
            (block.furniture() == Some(Furniture::Bed), "handbook.bed"),
            (block.toggles().is_some(), "handbook.toggles"),
            (block.light_emission > 0, "handbook.shines"),
        ] {
            if holds {
                facts.push(self.text(key).to_owned());
            }
        }
        facts
    }

    /// Say what an item without any use in the rules is still good for.
    pub(super) fn idle(&self, id: ItemId) -> String {
        let def = self.content.items.def(id);
        if let Some(weapon) = def.and_then(|def| def.weapon) {
            let args = [
                ("stab", weapon.stab.to_string()),
                ("throw", weapon.thrown.to_string()),
            ];
            return self.format("handbook.weapon", &args);
        }
        let key = def.map_or("handbook.useless", |def| {
            if def.edible().is_some() {
                "handbook.eats"
            } else if let Some(garment) = &def.garment {
                if garment.armor.is_some() {
                    "handbook.protects"
                } else {
                    "handbook.wears"
                }
            } else if def.bow.is_some() {
                "handbook.shoots"
            } else if self.flies(def) {
                "handbook.flies"
            } else if def.fertilizer.is_some() {
                "handbook.fertilizes"
            } else if def
                .tool
                .is_some_and(|it| it.kind == ToolKind::Firestarter)
            {
                "handbook.lights"
            } else if def.tool.is_some_and(|it| it.kind == ToolKind::Rope) {
                "handbook.leads"
            } else if def.angling.is_some() {
                "handbook.fishes"
            } else if def.shield.is_some() {
                "handbook.protects"
            } else if def.placed().is_some() {
                "handbook.places"
            } else {
                "handbook.useless"
            }
        });
        self.text(key).to_owned()
    }

    /// Tell whether some bow shoots this.
    fn flies(&self, def: &ItemDef) -> bool {
        let mut bows = self.content.items.iter().filter_map(|(_, it)| it.bow);
        bows.any(|bow| def.tags.contains(&bow.arrows))
    }

    /// Collect the names of all blocks and ingredients of a way, for the search.
    pub(super) fn names(&self, way: &Way) -> BTreeSet<String> {
        let registry = &self.content.blocks;
        let blocks = way.blocks.iter().filter_map(|&id| registry.def(id));
        blocks
            .map(|def| self.lang.block_name(self.locale, def).to_owned())
            .chain(way.inputs.iter().flatten().map(|i| self.ingredient(i.item)))
            .chain(way.outputs().map(|id| self.item(id).to_owned()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use voxelith_core::BlockRegistry;

    use super::*;

    /// A meal names both slots of its base, and every group of extras once.
    #[test]
    fn meals_count_their_base() {
        use FoodCategory::{Grain, Protein, Vegetable};
        let content =
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
        let lang = Lang::bundled();
        for (locale, base, action, extras) in [
            (
                "zh_cn",
                [Vegetable; 2],
                "底料用蔬菜 ×2，在火塘上的陶锅里煮好，拿碗来盛",
                "加料可以放蛋白、谷物",
            ),
            (
                "zh_cn",
                [Vegetable, Grain],
                "底料用蔬菜、谷物，在火塘上的陶锅里煮好，拿碗来盛",
                "加料可以放蛋白、谷物",
            ),
            (
                "en_us",
                [Grain; 2],
                "Cook it in a pot over a fire pit with Grain ×2 as the base, \
                 and fill a bowl",
                "Extras can be Protein, Grain",
            ),
        ] {
            let scribe = Scribe {
                content: &content,
                lang: &lang.0,
                locale,
            };
            let extra = vec![Protein, Grain, Grain];
            let step = Step::Stew {
                base,
                extras: extra,
                seasonings: Vec::new(),
            };
            let caption = scribe.way(&Way::builder().step(step).build());
            assert_eq!(caption.action, action);
            assert!(caption.details.iter().any(|line| line == extras));
        }
    }

    /// The page of a food tells how long it really keeps, as the table of the guide does.
    #[test]
    fn sealed_food_keeps_ten_times_as_long() {
        let content =
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
        let lang = Lang::bundled();
        let scribe = Scribe {
            content: &content,
            lang: &lang.0,
            locale: "zh_cn",
        };
        for (code, hours) in [
            ("base:crock-meal", "新鲜 72 小时，再过 48 小时"),
            ("base:crock-sealed", "新鲜 720 小时，再过 480 小时"),
        ] {
            let facts = scribe.facts(content.items.id(code).unwrap());
            let keeps = facts.iter().any(|fact| fact.contains(hours));
            assert!(keeps, "{code}: {facts:?}");
        }
    }

    /// Things that no recipe takes still tell what they are good for.
    #[test]
    fn ends_of_a_chain_have_a_use() {
        let content =
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
        let lang = Lang::bundled();
        let scribe = Scribe {
            content: &content,
            lang: &lang.0,
            locale: "zh_cn",
        };
        for (code, use_) in [
            ("base:bread", "可以直接吃。"),
            ("base:compost", "可以施在耕地上。"),
            ("base:bow-drill", "可以点火。"),
            ("base:fern", "可以放在地上。"),
            ("base:arrow", "弓射出去的箭，没断的还能捡回来。"),
        ] {
            let id = content.items.id(code).unwrap();
            assert_eq!(scribe.idle(id), use_, "{code}");
        }
        // Nothing in the pack is without any use.
        let ways = voxelith_core::Ways::from(&content);
        for (id, def) in content.items.iter() {
            let used = ways.uses(id).next().is_some();
            let useless = scribe.idle(id) == scribe.text("handbook.useless");
            assert!(used || !useless, "{}", def.code);
        }
    }
}
