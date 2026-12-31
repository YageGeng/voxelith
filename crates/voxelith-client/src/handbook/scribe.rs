//! Put what the rules say about items into words, in any installed language.
use std::{collections::BTreeSet, fmt::Display, ops::RangeInclusive};

use voxelith_core::{
    AnimalId, BlockDef, BlockId, BlockRegistry, BlockSupport, Content, Embers,
    FireContent, FishSize, Flow, FoodCategory, FoodDef, Furniture, Gear,
    GuideWriter, HOURS_PER_DAY, Hearth, Ingredient, ItemDef, ItemId, Nutrient,
    Step, ToolKind, Way, Work,
};

use crate::i18n::Words;

/// What stands beside the picture of one way: what to do, and what else matters.
pub(super) struct Caption {
    pub(super) action: String,
    pub(super) details: Vec<String>,
}

/// Write in one language.
pub(super) struct Scribe<'a> {
    pub(super) content: &'a Content,
    pub(super) words: Words<'a>,
    /// The item that the page is about, which stands for every group that it belongs to.
    pub(super) page: Option<ItemId>,
}

impl<'a> Scribe<'a> {
    /// More blocks than this in one line are only counted.
    const NAMES: usize = 4;

    /// Name an item. Every ID on a page comes from the same content.
    pub(super) fn item(&self, id: ItemId) -> &'a str {
        let def = self.content.items.def(id);
        def.map_or("", |def| self.words.item(def))
    }

    /// Name a species for a text about it.
    fn animal(&self, id: AnimalId) -> (&'static str, String) {
        let def = self.content.animals.def(id);
        let name = def.map_or_else(String::new, |def| {
            self.words.text(&def.name_key()).to_owned()
        });
        ("animal", name)
    }

    /// Name a kind of tool, whatever it is made of.
    fn tool(&self, kind: ToolKind) -> &str {
        self.words.text(kind.key())
    }

    /// Pick the item that stands for a group, in the picture as well as in the text: the one
    /// of this page if it belongs to it, or else the plainest that is good enough.
    pub(super) fn example(&self, wanted: Ingredient) -> Option<ItemId> {
        let items = &self.content.items;
        let good = |id: &ItemId| {
            let def = items.def(*id);
            def.is_some_and(|def| wanted.matches(*id, def))
        };
        self.page.filter(good).or_else(|| {
            let all = items.iter().filter(|(id, def)| {
                wanted.matches(*id, def) && !items.is_creative(def)
            });
            all.min_by_key(|(_, def)| def.tool.as_ref().map(|tool| tool.tier))
                .map(|(id, _)| id)
        })
    }

    /// Name whatever a recipe asks for.
    fn ingredient(&self, wanted: Ingredient) -> String {
        match wanted {
            Ingredient::Item(item) => self.item(item).to_owned(),
            Ingredient::Tool(kind, _) => {
                let tool = self.example(wanted);
                tool.map_or_else(|| self.tool(kind), |id| self.item(id))
                    .to_owned()
            },
            Ingredient::Tag(tag) => {
                let name = self.content.items.tag_name(tag).unwrap_or_default();
                self.words.tag(name)
            },
        }
    }

    /// Join names the way the language does.
    fn list(&self, names: Vec<String>) -> String {
        names.join(self.words.text("handbook.comma"))
    }

    /// Name some blocks, each kind once.
    fn blocks(&self, ids: &[BlockId]) -> String {
        let defs = ids.iter().filter_map(|&id| self.content.blocks.def(id));
        let mut names: Vec<String> = Vec::new();
        for def in defs {
            let name = self.words.block(def);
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
        self.words.format("handbook.many", &args)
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
            self.words.text(&key).to_owned()
        };
        let [coldest, warmest] = berry.habitat.temperature;
        vec![
            self.words.format(
                "handbook.season",
                &[
                    ("first", month(berry.months.start())),
                    ("last", month(berry.months.end())),
                ],
            ),
            self.words.format(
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
        Caption {
            action: self.action(way),
            details: self.details(way),
        }
    }

    /// Say in one sentence what to do.
    fn action(&self, way: &Way) -> String {
        let blocks = || ("blocks", self.blocks(&way.blocks));
        let timed = |key: &str, hours: f32| {
            self.words.format(key, &[("hours", hours.to_string())])
        };
        let plain = |key: &str| self.words.text(key).to_owned();
        match &way.step {
            Step::Mine { .. } => match way.inputs.iter().flatten().next() {
                Some(tool) => {
                    let tool = ("tool", self.ingredient(tool.item));
                    self.words.format("handbook.mine_with", &[blocks(), tool])
                },
                None => self.words.format("handbook.mine", &[blocks()]),
            },
            Step::Loot { .. } => {
                self.words.format("handbook.loot", &[blocks()])
            },
            Step::Buy { trader, .. } => self.words.format(
                "handbook.buy",
                &[("trader", self.words.trader(trader).to_owned())],
            ),
            Step::Sell { trader } => self.words.format(
                "handbook.sell",
                &[("trader", self.words.trader(trader).to_owned())],
            ),
            Step::Pick { .. } => {
                self.words.format("handbook.pick", &[blocks()])
            },
            Step::Plant { days: [min, max] } => {
                let days = ("days", Self::range(&(*min..=*max)));
                self.words.format("handbook.plant", &[blocks(), days])
            },
            Step::Sow { days, .. } => {
                let days = ("days", days.to_string());
                self.words.format("handbook.sow", &[blocks(), days])
            },
            Step::Craft => plain("handbook.craft"),
            Step::Work(Work::Knapping) => plain("handbook.knap"),
            Step::Work(Work::Clay) => plain("handbook.mold"),
            Step::Forge => plain("handbook.forge"),
            Step::Reforge => plain("handbook.forges"),
            Step::Smelt { hours } => {
                let time = ("hours", hours.to_string());
                self.words.format("handbook.smelt", &[blocks(), time])
            },
            Step::Bake { hours } => {
                let time = ("hours", hours.to_string());
                self.words.format("handbook.cement", &[blocks(), time])
            },
            Step::Kiln { hours, degrees } => {
                let mut args = vec![blocks(), ("hours", hours.to_string())];
                args.push(("degrees", degrees.to_string()));
                let key = if *degrees > 0 {
                    "handbook.dome_hot"
                } else {
                    "handbook.dome"
                };
                self.words.format(key, &args)
            },
            Step::Coat => plain("handbook.coat"),
            Step::Refine => plain("handbook.refine"),
            Step::Beat => self.words.format("handbook.beat", &[blocks()]),
            Step::Fire { hours } => timed("handbook.fire", *hours),
            Step::Char { hours } => timed("handbook.char", *hours as f32),
            Step::Melt { degrees } => {
                let degrees = ("degrees", degrees.to_string());
                self.words.format("handbook.melt", &[blocks(), degrees])
            },
            Step::Alloy { .. } => {
                self.words.format("handbook.alloy", &[blocks()])
            },
            Step::Cast { units } => {
                let units = [("units", units.to_string())];
                self.words.format("handbook.cast", &units)
            },
            Step::Spill => plain("handbook.spill"),
            Step::Process { seconds, .. } => {
                let seconds = ("seconds", seconds.to_string());
                self.words.format("handbook.process", &[blocks(), seconds])
            },
            Step::Mill { seconds } => {
                let seconds = ("seconds", seconds.to_string());
                self.words.format("handbook.mill", &[blocks(), seconds])
            },
            Step::Cook { hearth, hours } => {
                let key = match hearth {
                    Hearth::Pit => "handbook.cook",
                    Hearth::Oven => "handbook.bake",
                    // Nothing cooks between the coals.
                    Hearth::Forge
                    | Hearth::Bloomery
                    | Hearth::Retort
                    | Hearth::Dome => "handbook.useless",
                };
                timed(key, *hours)
            },
            Step::Fill => plain("handbook.fill_pot"),
            Step::Reduce { hours } => timed("handbook.reduce", *hours),
            Step::Ash { hours } => {
                let time = ("hours", hours.to_string());
                self.words.format("handbook.ash", &[blocks(), time])
            },
            Step::Stew { base, .. } => {
                // Each of the two takes a slot of its own.
                let base = base.chunk_by(PartialEq::eq).filter_map(|same| {
                    let name = self.words.text(same.first()?.key());
                    Some(match same.len() {
                        1 => name.to_owned(),
                        count => format!("{name} ×{count}"),
                    })
                });
                let base = [("base", self.list(base.collect()))];
                self.words.format("handbook.stew", &base)
            },
            Step::Ladle { portions } => {
                let args = [("portions", portions.to_string())];
                self.words.format("handbook.ladle", &args)
            },
            Step::Light => self.words.format("handbook.light", &[blocks()]),
            Step::BurnOut { hours } => timed("handbook.burn_out", *hours),
            Step::Change => self.words.format("handbook.change", &[blocks()]),
            Step::Steep { hours } if *hours > 0. => {
                let time = if *hours >= 48. {
                    let days = f64::from(*hours) / HOURS_PER_DAY;
                    let days = [("days", days.to_string())];
                    self.words.format("barrel.days", &days)
                } else {
                    let hours = [("hours", hours.to_string())];
                    self.words.format("barrel.hours", &hours)
                };
                let time = ("time", time);
                self.words.format("handbook.steep", &[blocks(), time])
            },
            Step::Steep { .. } => {
                self.words.format("handbook.mix", &[blocks()])
            },
            Step::Pour => self.words.format("handbook.pour", &[blocks()]),
            Step::Draw => self.words.format("handbook.draw", &[blocks()]),
            Step::Rot => plain("handbook.rot"),
            Step::Fray { days } => {
                let days = [("days", days.to_string())];
                self.words.format("handbook.fray", &days)
            },
            Step::Fish(_) => plain("handbook.fish"),
            Step::Junk { .. } => plain("handbook.junk"),
            Step::Load => plain("handbook.load_pan"),
            Step::Pan { .. } => plain("handbook.pan"),
            Step::Milk(animal) => {
                self.words.format("handbook.milk", &[self.animal(*animal)])
            },
            Step::Shear(animal) => {
                self.words.format("handbook.shear", &[self.animal(*animal)])
            },
            Step::Lay(animal) => {
                self.words.format("handbook.lay", &[self.animal(*animal)])
            },
            Step::Butcher(animal) => self
                .words
                .format("handbook.butcher", &[self.animal(*animal)]),
        }
    }

    /// List what else matters on one way.
    fn details(&self, way: &Way) -> Vec<String> {
        let output = way.output.as_ref().map(|(_, count)| count);
        let count = |key: &str| {
            let count = ("count", Self::range(output?));
            Some(self.words.format(key, &[count]))
        };
        let season = || {
            let bush = way.blocks.first();
            bush.map_or_else(Vec::new, |&bush| self.season(bush))
        };
        let mut details = Vec::new();
        match &way.step {
            Step::Mine {
                chance,
                faster,
                unless,
            } => {
                if *chance < 1. {
                    details.push(self.chance(*chance));
                } else if output.is_some_and(|count| *count != (1..=1)) {
                    details.extend(count("handbook.count"));
                }
                for (tool, key) in
                    [(faster, "handbook.faster"), (unless, "handbook.unless")]
                {
                    if let Some(kind) = tool {
                        let tool = self.tool(*kind).to_owned();
                        details.push(self.words.format(key, &[("tool", tool)]));
                    }
                }
                details.extend(self.regrowth(&way.blocks));
            },
            Step::Loot { chance } => {
                details.push(self.chance(*chance));
                details.extend(count("handbook.count"));
            },
            Step::Buy { .. } | Step::Sell { .. } => {
                details.push(self.inputs(way));
                details.extend(count("handbook.count"));
                details.push(self.words.text("handbook.haggle").to_owned());
            },
            Step::Pick { .. } => {
                details.extend(count("handbook.count"));
                details.extend(season());
            },
            Step::Plant { .. } => details.extend(season()),
            Step::Sow {
                temperature: [coldest, warmest],
                ..
            } => {
                let args = [
                    ("coldest", coldest.to_string()),
                    ("warmest", warmest.to_string()),
                ];
                details.push(self.words.format("handbook.grows", &args));
                let ripe = way.blocks.first();
                let ripe = ripe.and_then(|&id| self.content.blocks.def(id));
                let crop = ripe.and_then(BlockDef::crop);
                let changes = crop.map(|crop| crop.needs.map(|need| -need));
                details.extend(changes.and_then(|changes| {
                    self.nutrients("handbook.nutrients", changes)
                }));
            },
            Step::Craft
            | Step::Work(_)
            | Step::Forge
            | Step::Reforge
            | Step::Smelt { .. }
            | Step::Bake { .. }
            | Step::Kiln { .. }
            | Step::Coat
            | Step::Refine
            | Step::Beat
            | Step::Mill { .. }
            | Step::Fire { .. } => {
                details.push(self.inputs(way));
            },
            Step::Process { days, .. } => {
                details.push(self.inputs(way));
                details.extend(days.map(|[min, max]| {
                    let days = [("days", Self::range(&(min..=max)))];
                    self.words.format("handbook.process_days", &days)
                }));
            },
            Step::Stew {
                extras, seasonings, ..
            } => {
                let name = |group: &FoodCategory| self.words.text(group.key());
                let mut extras: Vec<_> =
                    extras.iter().map(|it| name(it).to_owned()).collect();
                extras.dedup();
                let extras = [("extras", self.list(extras))];
                details.push(self.words.format("handbook.extras", &extras));
                if !seasonings.is_empty() {
                    let names = seasonings.iter();
                    let names = names.map(|&item| self.ingredient(item));
                    let names = [("names", self.list(names.collect()))];
                    details
                        .push(self.words.format("handbook.seasonings", &names));
                }
            },
            Step::Alloy { shares } => {
                let shares = shares.iter().filter_map(|&(ingot, share)| {
                    let def = self.content.items.def(ingot)?;
                    let [least, most] = share;
                    let name = self.words.ingredient(def);
                    Some(format!("{name} {}%", Self::range(&(least..=most))))
                });
                details.push(self.list(shares.collect()));
            },
            Step::Butcher(_) => {
                details.extend(count("handbook.butcher_count"));
            },
            Step::Fish(size) => details.extend(self.baits(way, *size)),
            Step::Junk { chance } | Step::Pan { chance } => {
                details.push(self.chance(*chance));
            },
            _ => {},
        }
        if !way.also.is_empty() {
            let names = way.also.iter().map(|&(id, count)| match count {
                1 => self.item(id).to_owned(),
                count => format!("{} ×{count}", self.item(id)),
            });
            let names = [("names", self.list(names.collect()))];
            details.push(self.words.format("handbook.also", &names));
        }
        details
    }

    /// Write down a chance as the guides do.
    fn chance(&self, chance: f32) -> String {
        let percent = GuideWriter::chance(chance);
        self.words
            .format("handbook.chance", &[("percent", percent)])
    }

    /// List everything on a hook that a fish of this size likes, also nothing at all.
    fn baits(&self, way: &Way, size: FishSize) -> Option<String> {
        let items = &self.content.items;
        let Some(Ingredient::Item(rod)) =
            way.inputs.iter().flatten().next().map(|input| input.item)
        else {
            return None;
        };
        let Some(Gear::Rod(rod)) = items.def(rod)?.gear() else {
            return None;
        };
        let bare = (rod.bare.appeal(size) > 0)
            .then(|| self.words.text("handbook.bare_hook").to_owned());
        let baits = items
            .iter()
            .filter(|(_, def)| def.bait.is_some_and(|it| it.appeal(size) > 0))
            .map(|(id, _)| self.item(id).to_owned());
        let names = [("names", self.list(baits.chain(bare).collect()))];
        Some(self.words.format("handbook.baits", &names))
    }

    /// Name what goes into the soil or comes out of it, if there is anything.
    fn nutrients(&self, key: &str, changes: [f32; 3]) -> Option<String> {
        let changes = Nutrient::ALL.into_iter().zip(changes);
        let names: Vec<_> = changes
            .filter(|(_, change)| *change != 0.)
            .map(|(it, change)| {
                format!("{} {change:+}", self.words.text(it.key()))
            })
            .collect();
        (!names.is_empty())
            .then(|| self.words.format(key, &[("names", self.list(names))]))
    }

    /// Tell when a plant comes back after it was cut.
    fn regrowth(&self, blocks: &[BlockId]) -> Option<String> {
        let registry = &self.content.blocks;
        let stub = blocks
            .iter()
            .find_map(|&id| registry.def(id)?.plant.as_ref()?.cut_into)?;
        let [min, max] = registry.def(stub)?.regrows()?.days;
        let days = Self::range(&(min..=max));
        Some(self.words.format("handbook.regrows", &[("days", days)]))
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
            if matches!(item, Ingredient::Tool(..)) {
                name
            } else {
                format!("{name} ×{}", Self::amount(way, count))
            }
        });
        self.list(names.collect())
    }

    /// Write how many pieces of an input a way takes. A price is a little different in every
    /// week, on whichever side the coins are.
    pub(super) fn amount(way: &Way, count: u16) -> String {
        match &way.step {
            Step::Buy { price, .. } => Self::range(price),
            _ => count.to_string(),
        }
    }

    /// List what the files say about an item, as far as it makes a difference in the game.
    pub(super) fn facts(&self, id: ItemId) -> Vec<String> {
        let Content { items, blocks, .. } = self.content;
        let Some(def) = items.def(id) else {
            return Vec::new();
        };
        let mut facts = Vec::new();
        if let Some(tool) = &def.tool {
            let args = [("uses", tool.durability.to_string())];
            facts.push(self.words.format("handbook.tool", &args));
            // Recipes take it as well, so its own use needs another place.
            if tool.kind() == ToolKind::Rope {
                facts.push(self.words.text("handbook.leads").to_owned());
            }
            if tool.kind() == ToolKind::Hoe && tool.sweep > 1 {
                let args = [("sweep", tool.sweep.to_string())];
                facts.push(self.words.format("handbook.rows", &args));
            }
        }
        if let Some(strap) = self.content.straps.kind(id) {
            let loss = (strap.loss * 1000.).round() / 10.;
            let args = [
                ("loss", loss.to_string()),
                ("limit", strap.limit.to_string()),
            ];
            facts.push(self.words.format("handbook.strap", &args));
        }
        if let Some(food) = def.food {
            facts.extend(self.food(&food));
        }
        facts.extend(self.words.seasoning(def));
        if let Some(fertilizer) = &def.fertilizer {
            let feed = fertilizer.feed;
            facts.extend(self.nutrients("handbook.fertilizer", feed));
            if fertilizer.ash > 0. {
                let args = [("amount", fertilizer.ash.to_string())];
                facts.push(self.words.format("handbook.potash", &args));
            }
        }
        facts.extend(def.bait.map(|bait| {
            let args = [
                ("speed", bait.speed.to_string()),
                ("small", bait.small.to_string()),
                ("medium", bait.medium.to_string()),
                ("large", bait.large.to_string()),
            ];
            self.words.format("handbook.bait", &args)
        }));
        facts.extend(self.words.shield(def));
        let garment = def.garment.as_ref();
        facts.extend(garment.map(|it| self.words.garment(it, None)));
        if let Some(hours) = def.fuel_hours {
            let args = [("hours", hours.to_string())];
            facts.push(self.words.format("handbook.fuel", &args));
        }
        for (key, name, value) in [
            (
                "handbook.coal",
                "hours",
                def.coal.map(|it| it.hours.to_string()),
            ),
            (
                "handbook.crucible",
                "units",
                def.crucible.map(|it| it.units.to_string()),
            ),
            ("handbook.mould", "uses", def.uses.map(|it| it.to_string())),
        ] {
            let value = value.map(|value| [(name, value)]);
            facts.extend(value.map(|args| self.words.format(key, &args)));
        }
        facts.extend(def.coal.map(|coal| {
            let Embers {
                burns,
                rests,
                blown,
            } = coal.embers;
            let args = [
                ("burns", burns.to_string()),
                ("rests", rests.to_string()),
                ("blown", blown.to_string()),
            ];
            self.words.format("handbook.embers", &args)
        }));
        for (key, bits) in [
            ("handbook.salvage", self.content.recipes.salvage(id)),
            ("handbook.patch", def.patch()),
        ] {
            facts.extend(bits.map(|(bits, count)| {
                let args = [
                    ("bits", self.item(bits).to_owned()),
                    ("count", count.to_string()),
                ];
                self.words.format(key, &args)
            }));
        }
        let block = def.placed().and_then(|id| blocks.def(id));
        facts.extend(block.into_iter().flat_map(|block| self.block(block)));
        let mut lamps = self.content.fire.iter().flat_map(FireContent::lamps);
        if lamps.any(|lamp| lamp.item == id && lamp.rainproof) {
            facts.push(self.words.text("handbook.rainproof").to_owned());
        }
        facts
    }

    /// Tell what a meal or an ingredient is worth, and how long it keeps.
    fn food(&self, food: &FoodDef) -> Vec<String> {
        // A sealed crock multiplies both times.
        let rate = FoodDef::decay(FoodDef::MILD.0, None, food.keeps);
        let hours = |hours: f32| (hours / rate).round().to_string();
        let plain = food.plain();
        let satiety = plain.and_then(|food| food.satiety);
        let args = [
            ("satiety", satiety.unwrap_or_default().to_string()),
            ("fresh", hours(food.fresh_hours)),
            ("rot", hours(food.rot_hours)),
        ];
        // Neither a meal nor an ingredient has a number of its own.
        let key = if food.is_meal() {
            "handbook.meal"
        } else if satiety.is_none() {
            "handbook.cook_only"
        } else {
            "handbook.food"
        };
        let mut facts = vec![self.words.format(key, &args)];
        if let Some(food) = plain {
            let group = self.words.text(food.category.key()).to_owned();
            facts
                .push(self.words.format("handbook.group", &[("group", group)]));
            facts.extend(self.words.stewed("food.stew", &food));
        }
        facts
    }

    /// Tell what a block is good for once it stands.
    fn block(&self, block: &BlockDef) -> Vec<String> {
        let mut facts = Vec::new();
        if let Some(container) = block.container {
            let args = [("slots", container.slots.to_string())];
            facts.push(self.words.format("handbook.slots", &args));
            if container.spoilage < 1. {
                let args = [("spoilage", container.spoilage.to_string())];
                facts.push(self.words.format("handbook.spoilage", &args));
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
                facts.push(self.words.text(key).to_owned());
            }
        }
        if block.bedding() > 0. {
            let args = [("bedding", block.bedding().to_string())];
            facts.push(self.words.format("handbook.bedding", &args));
        }
        if let Some(Flow::Dry(_)) = block.flow() {
            let args = [("length", Flow::LENGTH.to_string())];
            facts.push(self.words.format("handbook.flows", &args));
        }
        if block.is_rope() {
            let args = [("most", BlockRegistry::LONGEST_ROPE.to_string())];
            facts.push(self.words.format("handbook.hangs", &args));
        }
        facts
    }

    /// Say what an item without any use in the rules is still good for.
    pub(super) fn idle(&self, id: ItemId) -> String {
        let def = self.content.items.def(id);
        let gear = def.and_then(ItemDef::gear);
        if let Some(Gear::Spear(weapon)) = gear {
            let args = [
                ("stab", weapon.stab.to_string()),
                ("throw", weapon.thrown.to_string()),
            ];
            return self.words.format("handbook.weapon", &args);
        }
        if let Some(Gear::Sword(sword)) = gear {
            let args = [
                ("stab", sword.stab.to_string()),
                ("pause", sword.seconds.to_string()),
                ("reach", sword.reach.to_string()),
            ];
            return self.words.format("handbook.stabs", &args);
        }
        let tool = def.and_then(|def| def.tool.as_ref());
        if let Some(tool) = tool.filter(|it| it.kind() == ToolKind::Sickle) {
            let args = [("sweep", tool.sweep.to_string())];
            return self.words.format("handbook.reaps", &args);
        }
        // What a station keeps never comes out as something else.
        let mut processes = self.content.processing.all().iter();
        let filled = processes.find(|it| {
            let input = it.input.map(|input| input.item);
            it.outputs.is_empty() && input == Some(Ingredient::Item(id))
        });
        let station = filled
            .and_then(|it| self.content.blocks.def(it.station))
            .filter(|_| def.is_some_and(|def| def.food.is_none()));
        if let Some(station) = station {
            let name = self.words.block(station).to_owned();
            return self.words.format("handbook.fits", &[("block", name)]);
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
            } else if matches!(gear, Some(Gear::Bow { .. })) {
                "handbook.shoots"
            } else if self.flies(def) {
                "handbook.flies"
            } else if self.content.animals.is_bell(id) {
                "handbook.rings"
            } else if def.fertilizer.is_some() {
                "handbook.fertilizes"
            } else if let Some(Gear::Plain(ToolKind::Firestarter)) = gear {
                "handbook.lights"
            } else if let Some(Gear::Rod(_)) = gear {
                "handbook.fishes"
            } else if let Some(Gear::Plain(ToolKind::Prospector)) = gear {
                "handbook.prospects"
            } else if let Some(Gear::Shield(_)) = gear {
                "handbook.protects"
            } else if def.coal.is_some() {
                "handbook.burns"
            } else if self.content.items.is_tongs(def) {
                "handbook.tongs"
            } else if let Some(block) = def.placed() {
                let block = self.content.blocks.def(block);
                let support = block.and_then(|it| it.support.as_ref());
                if support == Some(&BlockSupport::Wall) {
                    "handbook.leans"
                } else {
                    "handbook.places"
                }
            } else if self.content.straps.kind(id).is_some() {
                "handbook.hooks"
            } else if self.content.metals.all().iter().any(|it| it.bits == id) {
                "handbook.mends"
            } else if self.is_for_later(def) {
                "handbook.keeps"
            } else {
                "handbook.useless"
            }
        });
        self.words.text(key).to_owned()
    }

    /// Tell whether the pack promises a use that does not exist yet.
    fn is_for_later(&self, def: &ItemDef) -> bool {
        let tag = self.content.items.tag("later");
        tag.is_some_and(|tag| def.tags.contains(&tag))
    }

    /// Tell whether some bow shoots this.
    fn flies(&self, def: &ItemDef) -> bool {
        self.content.items.iter().any(|(_, it)| {
            matches!(it.gear(), Some(Gear::Bow { bow, .. })
                if def.tags.contains(&bow.arrows))
        })
    }

    /// Collect the names of all blocks and ingredients of a way, for the search.
    pub(super) fn names(&self, way: &Way) -> BTreeSet<String> {
        let registry = &self.content.blocks;
        let blocks = way.blocks.iter().filter_map(|&id| registry.def(id));
        blocks
            .map(|def| self.words.block(def).to_owned())
            .chain(way.inputs.iter().flatten().map(|i| self.ingredient(i.item)))
            .chain(way.outputs().map(|id| self.item(id).to_owned()))
            .collect()
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::i18n::Lang;

    /// A meal names both slots of its base, and every group of extras once.
    #[test]
    fn meals_count_their_base() {
        use FoodCategory::{Grain, Protein, Vegetable};
        let content = crate::tests::Harness::pack();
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
                words: Words {
                    lang: &lang.0,
                    code: locale,
                },
                page: None,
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

    /// Prices change in every week, so the page names both ends of them, whether a player
    /// buys or sells.
    #[test]
    fn every_price_is_a_range() {
        let content = crate::tests::Harness::pack();
        let lang = Lang::bundled();
        let scribe = Scribe {
            content: &content,
            words: Words {
                lang: &lang.0,
                code: "zh_cn",
            },
            page: None,
        };
        let id = |code| content.items.id(code).unwrap();
        let (coin, bread) = (id("base:copper-coin"), id("base:bread"));
        let input = |item, count| {
            let item = Ingredient::Item(item);
            vec![Some(voxelith_core::RecipeInput { item, count })]
        };
        let trader = "base:farm".to_owned();
        let price = 5..=7;
        let buy = Step::Buy {
            trader: trader.clone(),
            price: price.clone(),
        };
        let bought = Way::builder().step(buy).inputs(input(coin, 6));
        let bought = bought.output((bread, 1..=1)).build();
        assert_eq!(Scribe::amount(&bought, 6), "5–7");
        assert_eq!(scribe.way(&bought).details[0], "铜币 ×5–7");
        let sold = Way::builder().step(Step::Sell { trader });
        let sold = sold.inputs(input(bread, 2)).output((coin, price)).build();
        assert_eq!(
            scribe.way(&sold).details[..2],
            ["面包 ×2", "每次得 5–7 个"]
        );
    }

    /// The picture and the text of a way show the same tool, the plainest one that will do,
    /// although better ones come first in the registry. A page about a tool shows its own.
    #[test]
    fn pictures_and_texts_agree_on_the_tool() {
        let content = crate::tests::Harness::pack();
        let lang = Lang::bundled();
        let words = Words {
            lang: &lang.0,
            code: "zh_cn",
        };
        let item = |code: &str| content.items.id(&format!("base:{code}"));
        let scribe = |page| Scribe {
            content: &content,
            words,
            page,
        };
        for (kind, tier, page, code, name) in [
            (ToolKind::Axe, 0, None, "stone-axe", "石斧"),
            (ToolKind::Knife, 1, None, "stone-knife", "石刀"),
            (ToolKind::Pickaxe, 1, None, "stone-pickaxe", "石镐"),
            (
                ToolKind::Pickaxe,
                1,
                Some("log-birch"),
                "stone-pickaxe",
                "石镐",
            ),
            (ToolKind::Axe, 1, Some("copper-axe"), "copper-axe", "铜斧"),
            (ToolKind::Pickaxe, 2, None, "copper-pickaxe", "铜镐"),
            (
                ToolKind::Pickaxe,
                2,
                Some("stone-pickaxe"),
                "copper-pickaxe",
                "铜镐",
            ),
        ] {
            let scribe = scribe(page.map(|code| item(code).unwrap()));
            let wanted = Ingredient::Tool(kind, tier);
            assert_eq!(scribe.example(wanted), item(code), "{kind:?} {tier}");
            assert_eq!(scribe.ingredient(wanted), name);
        }
        // Every recipe that takes a tool of stone says so, with copper tools around.
        let ways = voxelith_core::Ways::from(&*content);
        let planks = item("planks-birch").unwrap();
        let mut texts = ways.sources(planks).map(|way| scribe(None).way(way));
        assert!(texts.any(|text| {
            text.details.iter().any(|line| line.contains("石斧"))
        }));
        // A text about any tool of a kind does not name a material.
        assert_eq!(scribe(None).tool(ToolKind::Axe), "斧");
    }

    /// The page of a food tells how long it really keeps, as the table of the guide does.
    #[test]
    fn sealed_food_keeps_ten_times_as_long() {
        let content = crate::tests::Harness::pack();
        let lang = Lang::bundled();
        let scribe = Scribe {
            content: &content,
            words: Words {
                lang: &lang.0,
                code: "zh_cn",
            },
            page: None,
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

    /// A fish names every bait that it likes, junk its chance, and a bait its numbers.
    #[test]
    fn fishing_tells_what_bites_on_what() {
        let content = crate::tests::Harness::pack();
        let lang = Lang::bundled();
        let scribe = Scribe {
            content: &content,
            words: Words {
                lang: &lang.0,
                code: "zh_cn",
            },
            page: None,
        };
        let ways = voxelith_core::Ways::from(&*content);
        for (code, expected) in [
            ("minnow", "用得上的饵：面团、谷粒、空钩"),
            ("raw-fish", "用得上的饵：面团、谷粒、小鱼、生肉、空钩"),
            ("big-fish", "用得上的饵：面团、小鱼、生肉"),
            ("bone", "几率 0.5%"),
        ] {
            let id = content.items.id(&format!("base:{code}")).unwrap();
            let details: Vec<_> = ways
                .sources(id)
                .filter(|it| {
                    matches!(it.step, Step::Fish(_) | Step::Junk { .. })
                })
                .flat_map(|it| scribe.way(it).details)
                .collect();
            assert_eq!(details, [expected], "{code}");
        }
        let dough = content.items.id("base:dough").unwrap();
        let bait = "拿在副手当鱼饵：速度 ×2，小鱼 3、中鱼 6、大鱼 1";
        assert!(scribe.facts(dough).iter().any(|fact| fact == bait));
    }

    /// Things that no recipe takes still tell what they are good for.
    #[test]
    fn ends_of_a_chain_have_a_use() {
        let content = crate::tests::Harness::pack();
        let lang = Lang::bundled();
        let scribe = Scribe {
            content: &content,
            words: Words {
                lang: &lang.0,
                code: "zh_cn",
            },
            page: None,
        };
        for (code, use_) in [
            ("base:bread", "可以直接吃。"),
            ("base:compost", "可以施在耕地上。"),
            ("base:bow-drill", "可以点火。"),
            ("base:charcoal", "拿来烧锻炉和火塘。"),
            ("base:wooden-tongs", "拿在副手，才能拿起烫的东西。"),
            ("base:fern", "可以放在地上。"),
            ("base:ladder", "对准一面完整的墙放，走到跟前就能爬上爬下。"),
            (
                "base:copper-prospecting-pick",
                "拿在主手挖岩石，看得出哪里有矿。",
            ),
            ("base:arrow", "弓射出去的箭，没断的还能捡回来。"),
            ("base:windmill-sail", "对准风车轮毂按住右键装上去。"),
            ("base:iron-chain", "对准带轮按右键挂上去。"),
            ("base:steel-bits", "在砧上修同一种金属的东西。"),
        ] {
            let id = content.items.id(code).unwrap();
            assert_eq!(scribe.idle(id), use_, "{code}");
        }
        // Nothing in the pack is without any use.
        let ways = voxelith_core::Ways::from(&*content);
        for (id, def) in content.items.iter() {
            let used = ways.uses(id).next().is_some();
            let useless =
                scribe.idle(id) == scribe.words.text("handbook.useless");
            assert!(used || !useless, "{}", def.code);
        }
    }
}
