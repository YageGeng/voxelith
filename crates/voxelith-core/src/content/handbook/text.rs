//! The texts of the guides, with every number taken from the rules themselves.
use std::path::PathBuf;

use typed_builder::TypedBuilder;

use super::{Guide, Larder, Quotable};
use crate::{
    Angling, Armor, BlockDef, BlockId, BowDef, Call, CellarFlaw, Charring,
    Content, ContentError, Conveyor, Duct, Exposure, Farm, Flow, FoodDef,
    Forge, Garment, HOURS_PER_DAY, Hive, Individual, Ingredient, ItemDef,
    ItemId, ItemStack, MapTile, Night, Nutrition, Pen, PowerPart, Quality,
    Readings, RecipeInput, Room, Samples, SignText, Stall, Strap, Temper,
    Territory, Translations, UseAction, Vitals, Waypoints, WeaponDef,
};

/// One paragraph of a guide.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paragraph {
    pub heading: bool,
    pub text: String,
}

/// The finished texts of one guide in one language.
#[derive(Clone, Debug, TypedBuilder)]
pub struct GuideText {
    pub title: String,
    pub body: Vec<Paragraph>,
    /// One line for each goal, in the same order.
    pub goals: Vec<String>,
    /// How far each kind of food goes and how long it keeps, below a row of headings.
    pub table: Vec<Vec<String>>,
}

impl GuideText {
    /// The first column of a table that is about a store, and not about the food itself.
    pub const STORES: usize = 4;
    /// Stands in a table where a number makes no sense.
    pub const NOTHING: &str = "—";
}

/// Write guides in one language.
///
/// A text names each value in braces, such as `{bolete.satiety}` or `{kiln.hours}`. What a
/// name before the dot can tell is up to its type, see [`Quotable`]:
///
/// - `{chest}`: the name of an item or a block
/// - `{chest.planks}`: how much of an item or a group goes into it, or comes out of a block
/// - `{flour.makes}`, `{flour.seconds}`: how much one batch gives, and how long it takes
/// - `{copper-bits.from.copper-ingot}`: how much a batch gives that takes an item or a group
/// - `{copper-axe.salvage}`: how many bits a chisel gets out of something of metal
/// - `{tin-bronze-ingot.least.tin-ingot}`, `{tin-bronze-ingot.most.tin-ingot}`: the limits of a
///   metal in an alloy, in percent
/// - `{tin-bronze-ingot.batch.3.tin-ingot}`: how many nuggets of a metal go into so many ingots
///   of an alloy
/// - `{black-bronze-ingot.thrift.gold-ingot}`: how many nuggets of a metal are in the filling
///   of a crucible that saves the most of everything but the main metal
/// - `{crop-carrot-1.chance.carrot-seeds}`: how often a break gives something, or how often one
///   stretch of washing brings it out of a full pan, in percent
/// - `{skep-full.take.honeycomb}`: how much an empty hand takes out of a block
/// - `{berry-bush-acerola.first}`, `{berry-bush-acerola.last}`: the months in which a bush bears fruit
/// - `{trough-hay-1.layers}`, `{trough-hay-1.portions}`: how many layers fit into a store for
///   animals, and what one of them is worth
/// - `{crop-grain-1.nitrogen}`: how much of a nutrient a crop or a fertilizer changes
/// - `{chest.slots}` and other fields: a property from the files of the pack
/// - `{kiln.hours}`, `{pot.hours}`, `{farm.reach}`, `{night.from}`, `{player.satiety}`: rules of
///   the game
/// - `{cellar.limit}`, `{cold.grace}`: how rooms and the cold work
/// - `{armor.least}`, `{mend.lost}`, `{mend.salvage}`: how armor stops blows, and what repairs
///   and a chisel leave of the metal
/// - `{shaft.ratio}`, `{axle.limit}`, `{millstone.least}`: how gears, shafts and machines turn
/// - `{bearing.days}`, `{leather-belt.days}`: how long a part does without any care
/// - `{leather.days.half-tanned-hide}`, `{soaked-hide.hours.raw-hide}`: how long something stays
///   in a barrel before it is something else
/// - `{soaked-hide.liters.raw-hide}`, `{cheese.pieces.salt}`, `{cheese.gives.salt}`: the liquid
///   and the goods of one batch in a barrel, and what comes of it
/// - `{duct.length}`, `{duct.flow}`, `{hide-bellows.puff}`: how gutters and bellows work
/// - `{conveyor.length}`, `{conveyor.pace}`: how many chutes lead on from a hopper, and how many
///   things get through in a second
/// - `{hour.seconds}`, `{night.hunger}`: what depends on the length of a day in this world
/// - `{winter.days}`, `{winter.sheep}`: how long the winter is in this world, and the portions
///   that an animal eats in it
/// - `{count.animals}`, `{count.crops}`: how many kinds there are, all of them in the wild
/// - `{start.spring}`, `{winter.spring}`: the month in which a world of this season begins,
///   and how many months later the winter does
/// - `{key.open_handbook}`: the key that the player has bound to an action
#[derive(TypedBuilder)]
pub struct GuideWriter<'a> {
    content: &'a Content,
    lang: &'a Translations,
    locale: &'a str,
    /// How many real seconds one hour of the game takes.
    hour_seconds: f64,
    /// How many days a winter has in this world.
    winter_days: f64,
    /// Label the key of an action, or nothing if there is no such action.
    key: &'a dyn Fn(&str) -> Option<String>,
    /// Tell the first month of a season that a world can begin in, and the months from
    /// then to the winter.
    start: &'a dyn Fn(&str) -> Option<[u32; 2]>,
}

impl GuideWriter<'_> {
    /// Write down a chance in percent, with as few digits as tell it apart from never and
    /// from always.
    pub fn chance(chance: f32) -> String {
        let percent = chance * 100.;
        let close = |text: &String| {
            let shown: f32 = text.parse().unwrap_or_default();
            (shown - percent).abs() <= percent * 0.02
                && (shown < 100. || chance >= 1.)
        };
        let short = (0..4).map(|digits| format!("{percent:.digits$}"));
        let short = short.into_iter().find(close);
        short.unwrap_or_else(|| percent.to_string())
    }

    /// Marks a paragraph as a heading.
    const HEADING: &str = "# ";

    /// Write every guide, or name the first text with a wrong value.
    pub fn write(&self) -> Result<Vec<GuideText>, ContentError> {
        self.each().collect()
    }

    /// Write one guide after the other, so that a wrong value only costs its own guide.
    ///
    /// A server may lack things that the guides of a local pack write about.
    pub fn each(
        &self,
    ) -> impl Iterator<Item = Result<GuideText, ContentError>> {
        let guides = self.content.handbook.guides.iter();
        guides.map(|guide| self.guide(guide))
    }

    /// Fill in the texts of one guide.
    fn guide(&self, guide: &Guide) -> Result<GuideText, ContentError> {
        let text = self.fill(guide, "text")?;
        let body = text
            .lines()
            .filter(|line| !line.is_empty())
            .map(|line| {
                let heading = line.strip_prefix(Self::HEADING);
                Paragraph {
                    heading: heading.is_some(),
                    text: heading.unwrap_or(line).to_owned(),
                }
            })
            .collect();
        let goals = guide.goals.iter();
        let goals = goals.map(|goal| self.fill(guide, &goal.key()));
        Ok(GuideText::builder()
            .title(self.fill(guide, "title")?)
            .body(body)
            .goals(goals.collect::<Result<_, _>>()?)
            .table(self.table(guide)?)
            .build())
    }

    /// Work out what a guide compares, for all food that players can get.
    fn table(&self, guide: &Guide) -> Result<Vec<Vec<String>>, ContentError> {
        if guide.table.is_empty() {
            return Ok(Vec::new());
        }
        let fixed: [_; GuideText::STORES] = ["food", "satiety", "day", "stack"];
        let mut head: Vec<_> = fixed
            .into_iter()
            .map(|name| {
                let key = format!("table.{name}");
                self.lang.get(self.locale, &key).unwrap_or(&key).to_owned()
            })
            .collect();
        for store in &guide.table {
            head.push(self.fill(guide, &store.key())?);
        }
        let items = &self.content.items;
        let mut foods: Vec<_> = items
            .iter()
            // Nobody ever sees the liters in a barrel, and a bucket is not for eating.
            .filter(|&(id, def)| {
                let whole = self.content.liquids.full(id).is_none()
                    || def.edible().is_some();
                whole && !items.is_liquid(id) && !items.is_creative(def)
            })
            .filter_map(|(_, def)| Some((def, def.food?)))
            .collect();
        // What a meal gives depends on its ingredients, so all meals come last.
        foods.sort_by_key(|(_, food)| food.is_meal());
        let rows = foods.into_iter().map(|(def, food)| {
            // Nothing to count for food that is good for neither the hand nor the pot.
            let plain = food.plain();
            let satiety = plain.and_then(|it| it.satiety.or(it.stew));
            let need = Vitals::BASE_DRAIN * HOURS_PER_DAY * self.hour_seconds;
            let days = satiety.map(|satiety| f64::from(satiety) / need);
            let mut row = vec![
                self.lang.item_name(self.locale, def).to_owned(),
                Self::rounded(satiety.map(f64::from)),
                // Nobody lives on food that fills nobody.
                Self::rounded(
                    days.filter(|days| *days > 0.).map(|days| 1. / days),
                ),
                Self::rounded(days.map(|days| days * f64::from(def.max_stack))),
            ];
            for store in &guide.table {
                row.push(Self::rounded(self.keeps(store, def, &food)));
            }
            row
        });
        Ok([head].into_iter().chain(rows).collect())
    }

    /// Tell for how many mild days a food can lie in a store before it is rotten, or
    /// nothing if it does not go in there.
    fn keeps(
        &self,
        store: &Larder,
        def: &ItemDef,
        food: &FoodDef,
    ) -> Option<f64> {
        let blocks = &self.content.blocks;
        let block = blocks.def(blocks.id(&store.container)?)?;
        let container = block.container?;
        let mut slots = 0..usize::from(container.slots);
        if !slots.any(|slot| container.takes(slot, def)) {
            return None;
        }
        let cellar = store.cellar.then_some(Room::CELLAR_SPOILAGE);
        let factor = container.spoilage * food.keeps;
        let rate = FoodDef::decay(FoodDef::MILD.0, cellar, factor);
        Some(
            f64::from((food.fresh_hours + food.rot_hours) / rate)
                / HOURS_PER_DAY,
        )
    }

    /// Write a number as short as it still helps, or a dash without any.
    fn rounded(number: Option<f64>) -> String {
        let Some(number) = number else {
            return GuideText::NOTHING.to_owned();
        };
        let digits = if number < 10. { 10. } else { 1. };
        ((number * digits).round() / digits).to_string()
    }

    /// Replace every value in one text. A missing text shows its key.
    fn fill(&self, guide: &Guide, name: &str) -> Result<String, ContentError> {
        let key = guide.key(name);
        let mut rest = self.lang.get(self.locale, &key).unwrap_or(&key);
        let (pack, _) = guide.code.split_once(':').unwrap_or_default();
        let mut text = String::with_capacity(rest.len());
        while let Some((before, after)) = rest.split_once('{') {
            let value = after.split_once('}').and_then(|(name, after)| {
                rest = after;
                self.value(pack, name)
            });
            let Some(value) = value else {
                let name = after.split('}').next().unwrap_or_default();
                // English fills in for what another language lacks.
                let locale = if self.lang.defines(self.locale, &key) {
                    self.locale
                } else {
                    Translations::FALLBACK
                };
                return Err(ContentError::Invalid {
                    file: PathBuf::from(format!("{pack}/lang/{locale}.json")),
                    path: key.clone(),
                    reason: format!("unknown value {{{name}}}"),
                });
            };
            text.push_str(before);
            text.push_str(&value);
        }
        text.push_str(rest);
        Ok(text)
    }

    /// Look up one value by its name in the braces.
    fn value(&self, pack: &str, name: &str) -> Option<String> {
        let Some((subject, field)) = name.split_once('.') else {
            return self.name(&Self::code(pack, name));
        };
        let Content {
            animals,
            blocks,
            fire,
            ..
        } = self.content;
        let quoted = fire.and_then(|fire| match subject {
            "fire" => fire.quote(field),
            "oven" => fire.oven.quote(field),
            "forge" => fire.forge.quote(field),
            "bloomery" => fire.bloomery.quote(field),
            "retort" => fire.retort.quote(field),
            "dome" => fire.dome.quote(field),
            "pot" => fire.pot.quote(field),
            "brine" => fire.pot?.brine.quote(field),
            _ => None,
        });
        if quoted.is_some() {
            return quoted;
        }
        let number = match (subject, field) {
            ("key", action) => return (self.key)(action),
            ("start", season) => return self.month((self.start)(season)?[0]),
            ("kiln", field) => return self.kiln(pack, field),
            // These depend on the length of a day in this world.
            ("winter", "days") => Some(self.winter_days),
            ("winter", name) => match (self.start)(name) {
                Some([_, months]) => Some(months.into()),
                None => {
                    let id = animals.id(&Self::code(pack, name))?;
                    let kept = animals.def(id)?.husbandry.as_ref()?;
                    Some(f64::from(kept.appetite) * self.winter_days)
                },
            },
            ("count", "animals") => Some(animals.iter().count() as f64),
            ("count", "crops") => {
                let known = blocks.iter().filter_map(|(id, def)| {
                    let crop = def.crop()?;
                    crop.wild.filter(|wild| wild.ripe == id)
                });
                Some(known.count() as f64)
            },
            ("hour", "seconds") => Some(self.hour_seconds.round()),
            ("night", "hunger") => {
                let hours = 24. - Night::EVENING + Night::MORNING;
                let loss = Vitals::BASE_DRAIN * hours * self.hour_seconds;
                // Nobody goes to bed on the minute, so more digits would only mislead.
                Some((loss / 10.).round() * 10.)
            },
            ("night", field) => Night::rule(field),
            ("farm", field) => Farm::rule(field),
            ("nutrition", field) => Nutrition::rule(field),
            ("player", field) => Vitals::rule(field)
                .or_else(|| FoodDef::rule(field))
                .or_else(|| WeaponDef::rule(field))
                .or_else(|| UseAction::rule(field)),
            ("clothes", field) => Garment::rule(field),
            ("charcoal", field) if Charring::rule(field).is_some() => {
                Charring::rule(field)
            },
            ("tongs", field) => Forge::<ItemStack>::rule(field),
            ("bow", field) => BowDef::rule(field),
            ("howl", field) => Call::rule(field),
            ("room", field) => Room::rule(field),
            ("cellar", field) => CellarFlaw::rule(field),
            ("cold", field) => Exposure::rule(field),
            ("pen", field) => Pen::rule(field),
            ("hive", field) => match self.content.bees.quote(field) {
                None => Hive::rule(field),
                quoted => return quoted,
            },
            ("fish", field) => Angling::rule(field),
            ("bell", field) => Individual::rule(field),
            ("channel", field) => Flow::rule(field),
            ("duct", field) => Duct::rule(field),
            ("conveyor", field) => Conveyor::rule(field),
            ("shaft", field) => PowerPart::rule(field),
            ("strap", field) => Strap::rule(field),
            ("territory", field) => Territory::rule(field),
            ("sign", field) => SignText::rule(field),
            ("quality", field) => Quality::rule(field),
            ("temper", field) => Temper::rule(field),
            ("trade", field) => Stall::rule(field),
            ("mend", "lost") => Some(ItemStack::LOST.into()),
            ("mend", field) => ItemDef::rule(field),
            ("armor", field) => Armor::rule(field),
            ("map", field) => {
                MapTile::rule(field).or_else(|| Waypoints::rule(field))
            },
            ("prospect", field) => {
                Samples::rule(field).or_else(|| Readings::rule(field))
            },
            _ => None,
        };
        // Things can share their name with a rule, such as the sign.
        number
            .map(|number| number.to_string())
            .or_else(|| self.property(pack, &Self::code(pack, subject), field))
    }

    /// Complete a code that leaves out the pack of the guide.
    fn code(pack: &str, name: &str) -> String {
        if name.contains(':') {
            name.to_owned()
        } else {
            format!("{pack}:{name}")
        }
    }

    /// Name an item, or a block that has none.
    fn name(&self, code: &str) -> Option<String> {
        let Content { items, blocks, .. } = self.content;
        let name = match items.id(code).and_then(|id| items.def(id)) {
            Some(def) => self.lang.item_name(self.locale, def),
            None => self
                .lang
                .block_name(self.locale, blocks.def(blocks.id(code)?)?),
        };
        Some(name.to_owned())
    }

    /// Name a month.
    fn month(&self, month: u32) -> Option<String> {
        let name = self.lang.get(self.locale, &format!("month.{month}"));
        name.map(str::to_owned)
    }

    /// Tell how long a kiln burns, or how much of a material covers it.
    fn kiln(&self, pack: &str, field: &str) -> Option<String> {
        let kiln = self.content.kiln.as_ref()?;
        if field == "hours" {
            return Some(kiln.hours.to_string());
        }
        let wanted = self.ingredient(pack, field);
        let mut stages = kiln.stages.iter();
        let stage = stages.find(|stage| wanted.contains(&Some(stage.item)))?;
        Some(stage.count.to_string())
    }

    /// Find both an item and a group, because some of them share a name.
    fn ingredient(&self, pack: &str, name: &str) -> [Option<Ingredient>; 2] {
        let items = &self.content.items;
        let item = items.id(&Self::code(pack, name)).map(Ingredient::Item);
        [item, items.tag(name).map(Ingredient::Tag)]
    }

    /// Ask everything with this code for a property, or else work out an amount.
    fn property(&self, pack: &str, code: &str, field: &str) -> Option<String> {
        let Content {
            items,
            blocks,
            animals,
            traps,
            processing,
            recipes,
            stables,
            metals,
            smithing,
            ..
        } = self.content;
        let (item, block) = (items.id(code), blocks.id(code));
        let quoted = item
            .and_then(|id| items.def(id)?.quote(field))
            .or_else(|| blocks.def(block?)?.quote(field))
            .or_else(|| self.content.castings.get(block?)?.quote(field))
            .or_else(|| self.content.power.part(block?)?.quote(field))
            .or_else(|| metals.get(item?)?.quote(field))
            .or_else(|| self.content.liquids.full(item?)?.quote(field))
            .or_else(|| self.content.straps.kind(item?)?.quote(field))
            .or_else(|| {
                let power = &self.content.power;
                let days = power.wears(block?)?.days.to_string();
                (field == "days").then_some(days)
            })
            .or_else(|| traps.of(block?)?.quote(field))
            .or_else(|| animals.def(animals.id(code)?)?.quote(field));
        if quoted.is_some() {
            return quoted;
        }
        let berry = || blocks.def(block?)?.berry();
        match field {
            "salvage" => Some(recipes.salvage(item?)?.1.to_string()),
            "first" => self.month(*berry()?.months.start()),
            "last" => self.month(*berry()?.months.end()),
            "seconds" => {
                let mut all = processing.all().iter();
                let made = all.find(|process| {
                    process.outputs.iter().any(|(it, _)| Some(*it) == item)
                });
                Some(made?.duration.as_secs_f32().to_string())
            },
            "makes" => {
                let processes = processing.all().iter();
                recipes
                    .all()
                    .iter()
                    .flat_map(|it| [Some(it.output), it.byproduct])
                    .flatten()
                    .chain(processes.flat_map(|it| it.outputs.iter().copied()))
                    .chain(
                        smithing.all().iter().map(|it| (it.output, it.count)),
                    )
                    .find(|(it, _)| Some(*it) == item)
                    .map(|(_, count)| count.to_string())
            },
            "ingots" => {
                let mut shapes = smithing.all().iter();
                let shape = shapes.find(|it| Some(it.output) == item)?;
                Some(shape.ingots.to_string())
            },
            "layers" => Some(stables.stock(block?)?.most.to_string()),
            "portions" => Some(stables.stock(block?)?.portions.to_string()),
            _ => match field.split_once('.') {
                Some((relation, name)) => {
                    self.relation(pack, (item, block), (relation, name))
                },
                None => self.amount(code, self.ingredient(pack, field)),
            },
        }
    }

    /// Tell how an item or a block stands to another item, which the field names behind the
    /// kind of their relation.
    fn relation(
        &self,
        pack: &str,
        (item, block): (Option<ItemId>, Option<BlockId>),
        (relation, name): (&str, &str),
    ) -> Option<String> {
        let Content {
            items,
            blocks,
            metals,
            processing,
            recipes,
            ..
        } = self.content;
        // Only a batch says how large it is before it names the other item.
        let (ingots, name) = match relation {
            "batch" => name.split_once('.')?,
            _ => ("", name),
        };
        let other = || items.id(&Self::code(pack, name));
        let share = |end: usize| {
            let (metal, mut shares) =
                (other()?, metals.get(item?)?.alloy.iter());
            let (_, share) = shares.find(|it| it.0 == metal)?;
            share.get(end).map(u8::to_string)
        };
        match relation {
            // Several recipes for the same thing can give different amounts.
            "from" => {
                let wanted = self.ingredient(pack, name);
                let takes = |it: RecipeInput| wanted.contains(&Some(it.item));
                let recipe = recipes.all().iter().find(|it| {
                    Some(it.output.0) == item && it.shape.inputs().any(takes)
                })?;
                Some(recipe.output.1.to_string())
            },
            "least" => share(0),
            "most" => share(1),
            "batch" => {
                let (_, crucible) = items.crucible()?;
                let ingots = ingots.parse().ok()?;
                let pair = [item?, other()?];
                let count = metals.in_batch(pair, ingots, crucible.units)?;
                Some(count.to_string())
            },
            "thrift" => {
                let (_, crucible) = items.crucible()?;
                let count =
                    metals.in_thrift([item?, other()?], crucible.units)?;
                Some(count.to_string())
            },
            // A pan brings it up now and then, and a break gives at least the first of it.
            "chance" => {
                let given = other()?;
                let load = item
                    .and_then(|it| items.def(it)?.panful.as_ref())
                    .and_then(|load| load.chance(given));
                let dropped = || {
                    let mut drops = blocks.def(block?)?.mining.drops.iter();
                    Some(drops.find(|it| it.item == given)?.chance)
                };
                load.or_else(dropped).map(Self::chance)
            },
            // An empty hand takes out what is ready, and a break can give something else.
            "take" => {
                let taken = other()?;
                let process = processing.find(block?, None, items)?;
                let mut outputs = process.outputs.iter();
                let (_, count) = outputs.find(|it| it.0 == taken)?;
                Some(count.to_string())
            },
            _ => self.steeped(item?, relation, self.ingredient(pack, name)),
        }
    }

    /// Tell how an item comes out of a barrel into which something else goes, or which some
    /// liquid turns into by itself.
    fn steeped(
        &self,
        made: ItemId,
        relation: &str,
        goods: [Option<Ingredient>; 2],
    ) -> Option<String> {
        let steep = self.content.steeping.all().iter().find(|it| {
            let liquid = Ingredient::Item(it.liquid.0);
            let goes_in = it.goods.map_or(liquid, |goods| goods.item);
            it.output.0 == made && goods.contains(&Some(goes_in))
        })?;
        Some(match relation {
            "liters" => steep.liquid.1.to_string(),
            "pieces" => steep.goods?.count.to_string(),
            "gives" => steep.output.1.to_string(),
            _ => return steep.quote(relation),
        })
    }

    /// Tell how much of something an item takes, or how much of it a block drops or an
    /// animal yields.
    fn amount(
        &self,
        code: &str,
        wanted: [Option<Ingredient>; 2],
    ) -> Option<String> {
        let Content {
            items,
            blocks,
            recipes,
            patterns,
            ..
        } = self.content;
        let count = |inputs: &mut dyn Iterator<Item = RecipeInput>| {
            let same =
                inputs.filter(|input| wanted.contains(&Some(input.item)));
            let sum: u16 = same.map(|input| input.count).sum();
            (sum > 0).then(|| sum.to_string())
        };
        let processes = || self.content.processing.all().iter();
        if let Some(output) = items.id(code) {
            // Whatever mends a garment takes the garment itself.
            let own = Ingredient::Item(output);
            let crafted = recipes
                .all()
                .iter()
                .filter(|recipe| {
                    recipe.output.0 == output
                        && recipe.shape.inputs().all(|it| it.item != own)
                })
                .find_map(|recipe| count(&mut recipe.shape.inputs()));
            let worked = || {
                let Some(Ingredient::Item(material)) = wanted[0] else {
                    return None;
                };
                let blank = items.def(material)?.placed()?;
                Some(patterns.get(blank, output)?.cost().to_string())
            };
            let processed = || {
                processes()
                    .filter(|it| it.outputs.iter().any(|it| it.0 == output))
                    .find_map(|it| count(&mut it.input.into_iter()))
            };
            if let Some(amount) = crafted.or_else(processed).or_else(worked) {
                return Some(amount);
            }
        }
        let animals = &self.content.animals;
        if let Some(animal) = animals.id(code).and_then(|id| animals.def(id)) {
            let mut yields = animal.yields.iter();
            let given = yields
                .find(|it| wanted.contains(&Some(Ingredient::Item(it.item))))?;
            return Some(given.count.to_string());
        }
        let block = blocks.id(code)?;
        // Whatever fills a station counts before what falls out of it again.
        let filled = processes()
            .filter(|it| it.becomes == Some(block))
            .find_map(|it| count(&mut it.input.into_iter()));
        if filled.is_some() {
            return filled;
        }
        // Several drops of the same item add up. Those with a chance may all be missing, and
        // the seed that comes back is no part of a harvest.
        let drops = &blocks.def(block)?.mining.drops;
        let ranges = drops.iter().filter_map(|entry| {
            let same = !entry.seed
                && wanted.contains(&Some(Ingredient::Item(entry.item)));
            let least = entry.count.start() * u16::from(entry.chance >= 1.);
            same.then_some((least, *entry.count.end()))
        });
        let (least, most) = ranges
            .reduce(|a, b| (a.0 + b.0, a.1 + b.1))
            .filter(|it| it.1 > 0)?;
        Some(BlockDef::range(least..=most))
    }
}
