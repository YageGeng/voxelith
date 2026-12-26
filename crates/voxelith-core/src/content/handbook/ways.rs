//! Every way to get an item or to use it, read off the rules that the game plays by.
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::RangeInclusive,
};

use typed_builder::TypedBuilder;

use crate::{
    BlockDef, BlockId, Content, FireContent, FireState, FoodCategory,
    Ingredient, ItemId, RecipeInput, RecipeShape, ToolKind, Work,
};

/// What a player does, or what happens by itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Mine {
        chance: f32,
        /// The tool that makes it faster, if none is needed and it does not spoil the drop.
        faster: Option<ToolKind>,
        /// The tool that yields other things instead.
        unless: Option<ToolKind>,
    },
    /// Pick the fruit of a bush in these local months.
    Pick {
        months: RangeInclusive<u32>,
    },
    Craft,
    /// Strike a stone or mold clay.
    Work(Work),
    /// Fire a raw piece in a kiln, which takes all materials at once.
    Fire {
        hours: f32,
    },
    /// Roast on the rack of a fire pit.
    Cook,
    /// Boil ingredients of these groups in a pot over a fire pit, and fill a bowl.
    Stew {
        base: [FoodCategory; 2],
        extras: Vec<FoodCategory>,
    },
    /// Fill a larger vessel with several portions from the pot at once.
    Ladle {
        portions: u8,
    },
    /// Hold it into a burning fire pit.
    Light,
    BurnOut {
        hours: f32,
    },
    /// Put a cutting into soil, where it grows into a bush.
    Plant {
        days: [f32; 2],
    },
    /// Put a seed into farmland, where it ripens between these temperatures.
    Sow {
        days: f32,
        temperature: [f32; 2],
    },
    /// Click on blocks with a tool, which turns them into these other ones.
    Change,
    Rot,
}

/// One way from some things to another.
#[derive(Clone, Debug, TypedBuilder)]
pub struct Way {
    pub step: Step,
    /// The blocks in the world that it takes, or the one that comes of it.
    #[builder(default)]
    pub blocks: Vec<BlockId>,
    /// What it takes, in rows of `width` cells.
    #[builder(default)]
    pub inputs: Vec<Option<RecipeInput>>,
    #[builder(default = 3)]
    pub width: usize,
    #[builder(default, setter(strip_option))]
    pub output: Option<(ItemId, RangeInclusive<u16>)>,
}

/// All ways, with an index from each item to where it comes from and what it is for.
#[derive(Clone, Debug, Default)]
pub struct Ways {
    all: Vec<Way>,
    sources: HashMap<ItemId, Vec<usize>>,
    uses: HashMap<ItemId, Vec<usize>>,
}

impl From<&Content> for Ways {
    /// Go through the rules once. Nothing here is a second copy of the pack files.
    fn from(content: &Content) -> Self {
        let mut ways = Self::default();
        ways.craft(content);
        ways.burn(content);
        ways.grow(content);
        ways.change(content);
        ways.mine(content);
        ways.index(content);
        ways
    }
}

impl Ways {
    /// List the ways that end in this item.
    pub fn sources(&self, item: ItemId) -> impl Iterator<Item = &Way> {
        self.of(&self.sources, item)
    }

    /// List the ways that begin with this item.
    pub fn uses(&self, item: ItemId) -> impl Iterator<Item = &Way> {
        self.of(&self.uses, item)
    }

    /// Look up one side of the index.
    fn of<'a>(
        &'a self,
        index: &'a HashMap<ItemId, Vec<usize>>,
        item: ItemId,
    ) -> impl Iterator<Item = &'a Way> {
        let found = index.get(&item).into_iter().flatten();
        found.filter_map(|&way| self.all.get(way))
    }

    /// Take over recipes, stone blanks and clay.
    fn craft(&mut self, content: &Content) {
        for recipe in content.recipes.all() {
            let (inputs, width) = match &recipe.shape {
                RecipeShape::Shaped { cells, width, .. } => {
                    (cells.clone(), usize::from(*width))
                },
                RecipeShape::Shapeless(inputs) => {
                    (inputs.iter().copied().map(Some).collect(), 3)
                },
            };
            let (item, count) = recipe.output;
            self.all.push(
                Way::builder()
                    .step(Step::Craft)
                    .inputs(inputs)
                    .width(width)
                    .output((item, count..=count))
                    .build(),
            );
        }
        for (material, def) in content.items.iter() {
            let blank = def.placed();
            for pattern in blank.iter().flat_map(|id| content.patterns.of(*id))
            {
                let cost = RecipeInput {
                    item: Ingredient::Item(material),
                    count: pattern.cost(),
                };
                self.all.push(
                    Way::builder()
                        .step(Step::Work(pattern.work))
                        .inputs(vec![Some(cost)])
                        .output((pattern.output, 1..=1))
                        .build(),
                );
            }
        }
    }

    /// Follow everything that goes into a fire.
    fn burn(&mut self, content: &Content) {
        let one = |item| Some(Ingredient::Item(item).into());
        for (raw, def) in content.items.iter() {
            if let Some(cooked) = def.cooks_into {
                self.all.push(
                    Way::builder()
                        .step(Step::Cook)
                        .inputs(vec![one(raw)])
                        .output((cooked, 1..=1))
                        .build(),
                );
            }
            let fired = def
                .block
                .and_then(|block| {
                    content.blocks.def(block)?.craft.as_ref()?.fires_into
                })
                .and_then(|block| {
                    let whole = content.item_of(block).map(|it| (it, 1..=1));
                    // Several small pieces lie in one block, which has no item.
                    let drops = &content.blocks.def(block)?.mining.drops;
                    whole.or_else(|| {
                        drops.first().map(|it| (it.item, it.count.clone()))
                    })
                });
            if let (Some(kiln), Some(fired)) = (&content.kiln, fired) {
                let covers = kiln.stages.iter().map(|stage| {
                    Some(RecipeInput {
                        item: stage.item,
                        count: stage.count,
                    })
                });
                self.all.push(
                    Way::builder()
                        .step(Step::Fire { hours: kiln.hours })
                        .inputs([one(raw)].into_iter().chain(covers).collect())
                        .width(kiln.stages.len() + 1)
                        .output(fired)
                        .build(),
                );
            }
        }
        // A pack without a fire pit has no torches either.
        let Ok(fire) = FireContent::try_from(content) else {
            return;
        };
        for meal in content.meals.all() {
            let food = content.items.def(meal.output).and_then(|it| it.food);
            let (Some(pot), Some(food)) = (fire.pot, food) else {
                continue;
            };
            let step = Step::Stew {
                base: meal.base,
                extras: meal.extras.clone(),
            };
            self.all.push(
                Way::builder()
                    .step(step)
                    .inputs(vec![one(pot.filled), one(food.rots_into)])
                    .output((meal.output, 1..=1))
                    .build(),
            );
        }
        for (vessel, def) in content.items.iter() {
            let (Some(pot), Some(held)) = (fire.pot, def.holds) else {
                continue;
            };
            let step = Step::Ladle {
                portions: held.portions,
            };
            self.all.push(
                Way::builder()
                    .step(step)
                    .inputs(vec![one(pot.filled), one(vessel)])
                    .output((held.meal, 1..=1))
                    .build(),
            );
        }
        for item in [fire.stick, fire.spent_item] {
            self.all.push(
                Way::builder()
                    .step(Step::Light)
                    .inputs(vec![one(item)])
                    .output((fire.torch_item, 1..=1))
                    .build(),
            );
        }
        self.all.push(
            Way::builder()
                .step(Step::BurnOut {
                    hours: FireState::TORCH_HOURS,
                })
                .inputs(vec![one(fire.torch_item)])
                .output((fire.spent_item, 1..=1))
                .build(),
        );
    }

    /// Follow fruit from the cutting to the bush, and food to its end.
    fn grow(&mut self, content: &Content) {
        for (id, def) in content.blocks.iter() {
            if let Some(berry) = def.berry().filter(|b| b.green == id) {
                let step = Step::Pick {
                    months: berry.months.clone(),
                };
                self.all.push(
                    Way::builder()
                        .step(step)
                        .blocks(vec![berry.ripe])
                        .output((berry.fruit, berry.count.clone()))
                        .build(),
                );
            }
            if let Some(crop) = def.crop().filter(|it| it.stage(id) == Some(0))
            {
                let step = Step::Sow {
                    days: crop.days,
                    temperature: crop.temperature,
                };
                self.all.push(
                    Way::builder()
                        .step(step)
                        .blocks(
                            crop.stages.last().copied().into_iter().collect(),
                        )
                        .inputs(vec![Some(Ingredient::Item(crop.seed).into())])
                        .build(),
                );
            }
            // A stub grows as well, but there is no item to plant.
            if let (Some(growth), Some(cutting)) =
                (def.regrows(), content.item_of(id))
            {
                self.all.push(
                    Way::builder()
                        .step(Step::Plant { days: growth.days })
                        .blocks(vec![growth.into])
                        .inputs(vec![Some(Ingredient::Item(cutting).into())])
                        .build(),
                );
            }
        }
        let mut rotten: Vec<(ItemId, Vec<_>)> = Vec::new();
        for (id, def) in content.items.iter() {
            let Some(food) = def.food else {
                continue;
            };
            let input = Some(Ingredient::Item(id).into());
            match rotten.iter_mut().find(|(rot, _)| *rot == food.rots_into) {
                Some((_, foods)) => foods.push(input),
                None => rotten.push((food.rots_into, vec![input])),
            }
        }
        for (rot, foods) in rotten {
            self.all.push(
                Way::builder()
                    .step(Step::Rot)
                    .width(6)
                    .inputs(foods)
                    .output((rot, 1..=1))
                    .build(),
            );
        }
    }

    /// Collect what each kind of tool makes of blocks in the world.
    fn change(&mut self, content: &Content) {
        let mut made: BTreeMap<_, Vec<BlockId>> = BTreeMap::new();
        let defs = content.blocks.iter();
        for &(tool, into) in defs.flat_map(|(_, def)| def.worked()) {
            let blocks = made.entry(tool).or_default();
            if !blocks.contains(&into) {
                blocks.push(into);
            }
        }
        self.all.extend(made.into_iter().map(|(tool, blocks)| {
            Way::builder()
                .step(Step::Change)
                .blocks(blocks)
                .inputs(vec![Some(Ingredient::Tool(tool).into())])
                .build()
        }));
    }

    /// Take over the drops of every block, one way for all blocks that work alike.
    fn mine(&mut self, content: &Content) {
        // What a player has made gives itself back. That is no way to get it.
        let made: BTreeSet<u16> = self
            .all
            .iter()
            .filter_map(|way| Some(way.output.as_ref()?.0.0))
            .collect();
        let start = self.all.len();
        for (id, def) in content.blocks.iter() {
            // An unfinished piece only returns its material.
            if def.work().is_some() || def.is_kiln() {
                continue;
            }
            for entry in &def.mining.drops {
                let Some(item) = content.items.def(entry.item) else {
                    continue;
                };
                let own = item.block.is_some() && made.contains(&entry.item.0);
                if own || content.items.is_creative(item) {
                    continue;
                }
                let needed = entry
                    .tool
                    .or(def.mining.tool.filter(|_| def.mining.tier > 0));
                let step = Step::Mine {
                    chance: entry.chance,
                    // A knife cuts bushes faster, but then they give no sticks.
                    faster: def.mining.tool.filter(|tool| {
                        needed.is_none() && entry.unless != Some(*tool)
                    }),
                    unless: entry.unless,
                };
                let inputs: Vec<_> = needed
                    .map(|tool| Some(Ingredient::Tool(tool).into()))
                    .into_iter()
                    .collect();
                let output = (entry.item, entry.count.clone());
                let mined = self.all.get_mut(start..).unwrap_or_default();
                let same = mined.iter_mut().find(|way| {
                    way.step == step
                        && way.inputs == inputs
                        && way.output.as_ref() == Some(&output)
                });
                match same {
                    Some(way) => way.blocks.push(id),
                    None => self.all.push(
                        Way::builder()
                            .step(step)
                            .blocks(vec![id])
                            .inputs(inputs)
                            .output(output)
                            .build(),
                    ),
                }
            }
        }
        self.drop_echoes(content, start);
    }

    /// Forget that a placed item gives itself back, if anything else gives it as well.
    fn drop_echoes(&mut self, content: &Content, start: usize) {
        let own = |way: &Way| {
            let (item, _) = way.output.as_ref()?;
            let block = content.items.def(*item)?.block?;
            (way.blocks == [block]).then_some(*item)
        };
        let mined = self.all.split_off(start);
        let given: BTreeSet<u16> = mined
            .iter()
            .filter(|way| own(way).is_none())
            .filter_map(|way| Some(way.output.as_ref()?.0.0))
            .collect();
        let echo = |way: &Way| own(way).is_some_and(|i| given.contains(&i.0));
        self.all.extend(mined.into_iter().filter(|way| !echo(way)));
    }

    /// Sort every way under the items at both of its ends.
    fn index(&mut self, content: &Content) {
        for (index, way) in self.all.iter().enumerate() {
            let output = way.output.as_ref().map(|(item, _)| *item);
            if let Some(item) = output {
                self.sources.entry(item).or_default().push(index);
            }
            // Food tells by itself how long it keeps.
            if way.step == Step::Rot {
                continue;
            }
            for (id, def) in content.items.iter() {
                let taken = || {
                    let mut inputs = way.inputs.iter().flatten();
                    inputs.any(|input| input.item.matches(id, def))
                };
                let mined = || {
                    matches!(way.step, Step::Mine { .. } | Step::Pick { .. })
                        && def
                            .block
                            .is_some_and(|own| way.blocks.contains(&own))
                };
                // Extras are too many to list a meal with each of them.
                let stewed = || {
                    let food = def.food.filter(|food| food.stew.is_some());
                    let group = food.and_then(|food| food.category);
                    matches!((&way.step, group), (Step::Stew { base, .. }, Some(group))
                        if base.contains(&group))
                };
                if output != Some(id) && (mined() || taken() || stewed()) {
                    self.uses.entry(id).or_default().push(index);
                }
            }
        }
    }

    /// List the keys of all names that the ways need besides those of the items.
    pub(super) fn name_keys(&self, content: &Content) -> BTreeSet<String> {
        let blocks = self
            .all
            .iter()
            .flat_map(|way| &way.blocks)
            .filter_map(|&id| content.blocks.def(id))
            .map(|def| format!("block.{}", def.family().replace(':', ".")));
        let inputs =
            self.all.iter().flat_map(|way| way.inputs.iter().flatten());
        let tags = inputs.filter_map(|input| match input.item {
            Ingredient::Tag(tag) => content.items.tag_name(tag),
            Ingredient::Item(_) | Ingredient::Tool(_) => None,
        });
        // The halves of a container are named after what goes in there.
        let containers = content.blocks.iter();
        let sections = containers
            .filter_map(|(_, def)| def.container?.sections)
            .flatten()
            .filter_map(|tag| content.items.tag_name(tag));
        blocks
            .chain(tags.chain(sections).map(|tag| format!("tag.{tag}")))
            .collect()
    }
}

impl Content {
    /// Name the item that a block is in a bag, whatever its present look.
    fn item_of(&self, block: BlockId) -> Option<ItemId> {
        self.items.id(self.blocks.def(block).map(BlockDef::family)?)
    }
}
