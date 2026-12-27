//! The texts of the guides, with every number taken from the rules themselves.
use std::{fmt::Display, ops::RangeInclusive, path::PathBuf};

use typed_builder::TypedBuilder;

use super::{Guide, Store};
use crate::{
    Angling, Apiary, Brine, Content, ContentError, Crop, Exposure, Farm,
    FarmWater, FireState, FoodDef, Hearth, Hive, Individual, Ingredient,
    ItemDef, Meadow, Night, Nutrient, Nutrition, Pen, Pot, RecipeInput, Room,
    SignText, Spell, StoreKind, Territory, Translations, Vitals, WeaponDef,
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
/// A text names each value in braces, such as `{bolete.satiety}` or `{kiln.hours}`:
///
/// - `{chest}`: the name of an item or a block
/// - `{chest.planks}`: how much of an item or a group goes into it, or comes out of a block
/// - `{flour.makes}`, `{flour.seconds}`: how much one batch gives, and how long it takes
/// - `{crop-grain-1.nitrogen}`: how much of a nutrient a crop or a fertilizer changes
/// - `{chest.slots}` and other fields: a property from the files of the pack
/// - `{kiln.hours}`, `{pot.hours}`, `{farm.reach}`, `{night.from}`, `{player.satiety}`: rules of
///   the game
/// - `{cellar.limit}`, `{cold.grace}`: how rooms and the cold work
/// - `{hour.seconds}`, `{night.hunger}`: what depends on the length of a day in this world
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
    /// Label the key of an action, or nothing if there is no such action.
    key: &'a dyn Fn(&str) -> Option<String>,
    /// Tell the first month of a season that a world can begin in, and the months from
    /// then to the winter.
    start: &'a dyn Fn(&str) -> Option<[u32; 2]>,
}

impl GuideWriter<'_> {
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
            .filter(|(_, def)| !items.is_creative(def))
            .filter_map(|(_, def)| Some((def, def.food?)))
            .collect();
        // What a meal gives depends on its ingredients, so all meals come last.
        foods.sort_by_key(|(_, food)| food.is_meal());
        let rows = foods.into_iter().map(|(def, food)| {
            // Nothing to count for food that is good for neither the hand nor the pot.
            let satiety = if food.cook_only {
                food.stew
            } else {
                (!food.is_meal()).then_some(food.satiety)
            };
            let need = Vitals::BASE_DRAIN * 24. * self.hour_seconds;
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
        store: &Store,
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
        Some(f64::from((food.fresh_hours + food.rot_hours) / rate) / 24.)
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
        let number = match (subject, field) {
            ("key", action) => return (self.key)(action),
            ("start", season) => return self.month((self.start)(season)?[0]),
            ("winter", season) => (self.start)(season)?[1].into(),
            ("fire", "cook") => Hearth::Pit.cook_hours().into(),
            ("fire", "fuel") => FireState::MAX_FUEL_HOURS.into(),
            ("fire", "torch") => FireState::TORCH_HOURS.into(),
            ("fire", "rack") => Hearth::Pit.batch().into(),
            ("fire", "drill") => FireState::IGNITE_DURATION.as_secs_f64(),
            ("fire", "ash") => FireState::ASH_HOURS.into(),
            ("fire", "ashes") => FireState::ASH_MAX,
            ("oven", "rack") => Hearth::Oven.batch().into(),
            ("oven", "cook") => Hearth::Oven.cook_hours().into(),
            ("oven", "preheat") => Hearth::Oven.preheat_hours().into(),
            ("brine", "hours") => Brine::HOURS.into(),
            ("brine", "salt") => Brine::YIELD.into(),
            ("farm", field) => Self::farm(field)?,
            ("pot", "slots") => Pot::SLOTS as f64,
            ("pot", "portions") => Pot::PORTIONS.into(),
            ("pot", "hours") => Pot::BASE_HOURS.into(),
            ("pot", "more") => Self::minutes(Pot::PORTION_HOURS.into()),
            ("nutrition", "gain") => Nutrition::PER_SATIETY * 100.,
            ("nutrition", "lost") => Nutrition::LOST_PER_DAY,
            ("nutrition", "goal") => Nutrition::GOAL,
            ("nutrition", "health") => Vitals::NUTRITION_HEALTH.into(),
            ("nutrition", "most") => Vitals::MOST_HEALTH.into(),
            ("player", "health") => Vitals::BASE_HEALTH.into(),
            ("player", "sated") => Self::minutes(Vitals::SATED_HOURS),
            ("night", "from") => Night::EVENING,
            ("night", "until") => Night::LAST_CALL,
            ("night", "morning") => Night::MORNING,
            ("night", "hunger") => {
                let hours = 24. - Night::EVENING + Night::MORNING;
                let loss = Vitals::BASE_DRAIN * hours * self.hour_seconds;
                // Nobody goes to bed on the minute, so more digits would only mislead.
                (loss / 10.).round() * 10.
            },
            ("hour", "seconds") => self.hour_seconds.round(),
            ("player", "satiety") => Vitals::MAX_SATIETY.into(),
            ("player", "bite") => FoodDef::BITE_DURATION.as_secs_f64(),
            ("player", "aim") => WeaponDef::AIM_DURATION.as_secs_f64(),
            ("player", "stab") => WeaponDef::REACH,
            ("room", "limit") => Room::LIMIT.into(),
            ("cellar", "limit") => Room::CELLAR.into(),
            ("cellar", "spoilage") => Room::CELLAR_SPOILAGE.into(),
            ("cellar", "door") => Self::hundredths(Room::DRAFTY_DOOR),
            ("cellar", "worst") => Room::WORST_CELLAR.into(),
            ("cellar", "slowest") => Self::hundredths(FoodDef::SLOWEST),
            ("cold", "grace") => Vitals::CHILL_GRACE_HOURS,
            ("cold", "room") => Exposure::ROOM_MIN.into(),
            ("cold", "fire") => Exposure::FIRE_WARMTH.into(),
            ("cold", "reach") => Exposure::FIRE_REACH,
            ("cold", "wet") => Exposure::WET_CHILL.into(),
            ("pen", "hay") => StoreKind::Hay.portions().into(),
            ("pen", "water") => StoreKind::Water.portions().into(),
            ("pen", "cells") => Pen::CELLS_EACH as f64,
            ("pen", "pasture") => Pen::PASTURE_EACH as f64,
            ("pen", "frost") => Spell::FROST.into(),
            ("pen", "led") => Individual::LED.into(),
            ("pen", "docile") => Individual::DOCILE.into(),
            ("pen", "carried") => Individual::CARRIED.into(),
            ("pen", "tame") => Individual::TAME.into(),
            ("pen", "ill") => Pen::ILLNESS_DAYS.into(),
            ("hive", "flowers") => Meadow::ALONE as f64,
            ("hive", "more") => Meadow::EACH as f64,
            ("hive", "reach") => Apiary::REACH.x.into(),
            ("hive", "decoy") => Apiary::DECOY.x.into(),
            ("hive", "sting") => Apiary::STING.into(),
            ("hive", "swarm") => Hive::SWARM_DAYS,
            ("hive", "honey") => Hive::HONEY_DAYS,
            ("hive", "cold") => Hive::COLD.into(),
            ("hive", "bitter") => Hive::BITTER.into(),
            ("fish", "reach") => Angling::REACH,
            ("fish", "bite") => Angling::BITE.as_secs_f64(),
            ("territory", "wakes") => Territory::WAKES,
            ("sign", "chars") => SignText::MAX_CHARS as f64,
            ("sign", "lines") => SignText::MAX_LINES as f64,
            ("kiln", field) => return self.kiln(pack, field),
            _ => return self.property(pack, &Self::code(pack, subject), field),
        };
        Some(number.to_string())
    }

    /// Turn a part of an hour into whole minutes.
    fn minutes(hours: f64) -> f64 {
        (hours * 60.).round()
    }

    /// Tell a rule of farmland, with every share in percent.
    fn farm(field: &str) -> Option<f64> {
        let beside = |cells| FarmWater::Fresh(cells).moisture();
        let share = match field {
            "reach" => return Some(Farm::WATER_REACH.into()),
            "stages" => return Some(Crop::STAGES as f64),
            "killing" => return Some(Farm::KILLING.into()),
            "lethal" => return Some(Farm::LETHAL.into()),
            "hungry" => return Some(Farm::HUNGRY.into()),
            "warm" => return Some(Farm::WARM.into()),
            "ash" => return Some(Farm::ASH_MAX.into()),
            // Nutrients are shares of a hundred already.
            "renewal" => Farm::RENEWAL * 24. / 100.,
            "starved" => Farm::STARVED,
            "near" => beside(1),
            "middle" => beside(2),
            "far" => beside(3),
            "drying" => Farm::DRYING,
            "thirsty" => Farm::THIRSTY,
            "parched" => Farm::PARCHED,
            _ => return None,
        };
        Some(Self::percent(share))
    }

    /// Drop the noise of the binary digits of a small factor.
    fn hundredths(factor: f32) -> f64 {
        Self::percent(factor) / 100.
    }

    /// Write a share as a percentage without the noise of its binary digits.
    fn percent(share: f32) -> f64 {
        (f64::from(share) * 1000.).round() / 10.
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

    /// Read a property of an item or a block, or else an amount of something.
    fn property(&self, pack: &str, code: &str, field: &str) -> Option<String> {
        let Content { items, blocks, .. } = self.content;
        let item = items.id(code).and_then(|id| items.def(id));
        let block = blocks.id(code).and_then(|id| blocks.def(id));
        let food = || item?.food;
        let berry = || block?.berry();
        let crop = || block?.crop();
        let soil = || block?.fertility();
        let animals = &self.content.animals;
        let animal = || animals.def(animals.id(code)?);
        let kept = || animal()?.husbandry.as_ref();
        let armor = || item?.garment.as_ref()?.armor;
        let sickness = || food()?.sickness;
        let window = || {
            let berry = berry().map(|berry| berry.habitat.temperature);
            berry.or_else(|| Some(crop()?.temperature))
        };
        match field {
            "satiety" => Some(food()?.satiety.to_string()),
            "stew" => Some(food()?.stew?.to_string()),
            "seasoning" => Some(item?.seasoning?.to_string()),
            "fresh" => Some(food()?.fresh_hours.to_string()),
            "rot" => Some(food()?.rot_hours.to_string()),
            "uses" => Some(item?.tool?.durability.to_string()),
            "stab" => Some(item?.weapon?.stab.to_string()),
            "throw" => Some(item?.weapon?.thrown.to_string()),
            "damage" => Some(item?.bow?.damage[1].to_string()),
            "draw" => Some(item?.bow?.draw.as_secs_f32().to_string()),
            "sick" => Some(sickness()?.hours.to_string()),
            "chance" => Some(Self::percent(sickness()?.chance).to_string()),
            "holds" => {
                Some(self.content.traps.of(blocks.id(code)?)?.hours.to_string())
            },
            "health" => Some(animal()?.health.to_string()),
            "sight" => Some(animal()?.sight.to_string()),
            "herd" => Some(Self::range(animal()?.herd.clone())),
            "held" => Some(animal()?.carried_seconds?.to_string()),
            "bite" => Some(animal()?.bite?.damage.to_string()),
            "warns" => Some(animal()?.territory?.warns.to_string()),
            "charges" => Some(animal()?.territory?.charges.to_string()),
            "waits" => Some(animal()?.territory?.seconds.to_string()),
            "follows" => Some(animal()?.territory?.follows.to_string()),
            "appetite" => Some(kept()?.appetite.to_string()),
            "gestation" => Some(kept()?.gestation_days.to_string()),
            "nursing" => Some(kept()?.nursing_days.to_string()),
            "litter" => Some(Self::range(kept()?.litter.clone())),
            "grown" => Some(animal()?.mature_days.to_string()),
            "bowls" => Some(kept()?.milk?.count.to_string()),
            "laying" => Some(kept()?.laying?.hours.to_string()),
            "kick" => Some(kept()?.kick.to_string()),
            "flat" => Some(armor()?.flat.to_string()),
            "share" => Some(Self::percent(armor()?.share).to_string()),
            "lowered" => Some(item?.shield?.lowered.to_string()),
            "raised" => Some(item?.shield?.raised.to_string()),
            "keeps" => Some(Self::hundredths(food()?.keeps).to_string()),
            "portions" => Some(item?.holds?.portions.to_string()),
            "warmth" => Some(item?.garment.as_ref()?.warmth.to_string()),
            "worn" => Some(item?.garment.as_ref()?.life.to_string()),
            "fuel" => Some(item?.fuel_hours?.to_string()),
            "slots" => Some(block?.container?.slots.to_string()),
            "spoilage" => Some(block?.container?.spoilage.to_string()),
            "days" => {
                if let Some(crop) = crop() {
                    return Some(crop.days.to_string());
                }
                let [min, max] = block?.regrows()?.days;
                Some(Self::range(min..=max))
            },
            "first" => self.month(*berry()?.months.start()),
            "last" => self.month(*berry()?.months.end()),
            "coldest" => Some(window()?[0].to_string()),
            "warmest" => Some(window()?[1].to_string()),
            "lasts" => Some(crop()?.wild?.days[0].to_string()),
            "back" => Some(crop()?.wild?.days[1].to_string()),
            "speed" => Some(Self::percent(soil()?.speed()).to_string()),
            "output" => Some(Self::percent(soil()?.output()).to_string()),
            "nutrients" => Some(soil()?.nutrients().to_string()),
            "potash" => Some(item?.fertilizer?.ash.to_string()),
            "seconds" => {
                let output = items.id(code)?;
                let mut all = self.content.processing.all().iter();
                let made = all.find(|process| {
                    process.outputs.iter().any(|(item, _)| *item == output)
                });
                Some(made?.duration.as_secs_f32().to_string())
            },
            "rain" => Some((berry()?.habitat.min_rain * 100.).to_string()),
            "fruits" => Some(Self::range(berry()?.count.clone())),
            "makes" => {
                let output = items.id(code)?;
                let recipes = self.content.recipes.all().iter();
                let processes = self.content.processing.all().iter();
                recipes
                    .flat_map(|it| [Some(it.output), it.byproduct])
                    .flatten()
                    .chain(processes.flat_map(|it| it.outputs.iter().copied()))
                    .find(|(item, _)| *item == output)
                    .map(|(_, count)| count.to_string())
            },
            _ => {
                let nutrient = Nutrient::ALL
                    .iter()
                    .position(|it| it.key().ends_with(&format!(".{field}")));
                if let Some(index) = nutrient {
                    let feeds = || Some(item?.fertilizer?.feed);
                    let amounts = crop().map(|crop| crop.needs);
                    let amount = *amounts.or_else(feeds)?.get(index)?;
                    return Some(amount.abs().to_string());
                }
                // An empty hand takes out what is ready, and a break can give something else.
                if let Some(taken) = field.strip_prefix("take.") {
                    let item = items.id(&Self::code(pack, taken))?;
                    let station = blocks.id(code)?;
                    let processing = &self.content.processing;
                    let process = processing.find(station, None, items)?;
                    let mut outputs = process.outputs.iter();
                    return Some(
                        outputs.find(|it| it.0 == item)?.1.to_string(),
                    );
                }
                self.amount(code, self.ingredient(pack, field))
            },
        }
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
        let drops = &blocks.def(block)?.mining.drops;
        let drop = drops.iter().find(|entry| {
            wanted.contains(&Some(Ingredient::Item(entry.item)))
        })?;
        Some(Self::range(drop.count.clone()))
    }

    /// Write a range as one number if both ends are the same.
    fn range<T: Display + PartialEq>(range: RangeInclusive<T>) -> String {
        let (min, max) = range.into_inner();
        if min == max {
            min.to_string()
        } else {
            format!("{min}–{max}")
        }
    }
}
