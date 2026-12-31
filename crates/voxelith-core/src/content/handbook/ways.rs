//! Every way to get an item or to use it, read off the rules that the game plays by.
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::RangeInclusive,
};

use typed_builder::TypedBuilder;

use crate::{
    AnimalId, Bar, BlockDef, BlockId, Charring, Content, FireContent, FishSize,
    FoodCategory, GameMode, Gear, Hearth, Ingredient, ItemId, RecipeInput,
    RecipeShape, Smoulder, ToolKind, Translations, Vessel, Ware, Work,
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
    /// Break a vessel that somebody has left behind, which may hold this.
    Loot {
        chance: f32,
    },
    /// Get it from a trader for coins, in a week in which this one has it.
    Buy {
        trader: String,
        /// The least and the most coins, while the input names the usual number.
        price: RangeInclusive<u16>,
    },
    /// Give it to a trader for coins, in a week in which this one takes it.
    Sell {
        trader: String,
    },
    /// Pick the fruit of a bush in these local months.
    Pick {
        months: RangeInclusive<u32>,
    },
    Craft,
    /// Strike a stone or mold clay.
    Work(Work),
    /// Hammer a hot ingot on an anvil.
    Forge,
    /// Go on with a piece that is not finished yet.
    Reforge,
    /// Smelt ore in a furnace.
    Smelt {
        hours: f32,
    },
    /// Bake it in the closed casket of a furnace of refractory bricks.
    Bake {
        hours: f32,
    },
    /// Fire it in a walled kiln that gets at least so hot, if a pit does not.
    Kiln {
        hours: f32,
        degrees: u16,
    },
    /// Lay a coat of clay on it, for the water.
    Coat,
    /// Hammer the slag out of a bloom on an anvil.
    Refine,
    /// Let a helve hammer do that, on an anvil in front of it.
    Beat,
    /// Fire a raw piece in a kiln, which takes all materials at once.
    Fire {
        hours: f32,
    },
    /// Let firewood smoulder where no air reaches it, a full pile at a time.
    Char {
        hours: f64,
    },
    /// Melt metal in a crucible over the coals of a forge.
    Melt {
        degrees: u16,
    },
    /// Put pure metals into a crucible, each between two shares in percent, and pour them out
    /// as an alloy.
    Alloy {
        shares: Box<[(ItemId, [u8; 2])]>,
    },
    /// Pour metal into this mould, and wait until it is hard.
    Cast {
        units: u16,
    },
    /// Knock a mould off the ground before the piece in it is finished.
    Spill,
    /// Work on it at a block for a while, and then come back after some days if it needs any.
    Process {
        seconds: f32,
        days: Option<[f32; 2]>,
    },
    /// Put it into a machine, which takes so many seconds for a batch at its rated speed.
    Mill {
        seconds: f32,
    },
    /// Roast on the rack of a fire pit, or bake in an oven.
    Cook {
        hearth: Hearth,
        hours: f32,
    },
    /// Fill a pot from a body of water.
    Fill,
    /// Hunt an animal and butcher it with a knife. A thin or a young one yields less.
    Butcher(AnimalId),
    /// Fill an empty vessel with the milk of a mother in a pen.
    Milk(AnimalId),
    /// Take the wool off a grown animal that belongs to people.
    Shear(AnimalId),
    /// Feed the hens, which lay it into a nest.
    Lay(AnimalId),
    /// Cast a line and pull it in when a fish of this size bites.
    Fish(FishSize),
    /// Bring this up instead of a fish now and then.
    Junk {
        chance: f32,
    },
    /// Fill an empty pan with something to wash.
    Load,
    /// Wash a full pan in shallow water, where one stretch brings this up so often.
    Pan {
        chance: f32,
    },
    /// Boil down whatever is in the pot until only this is left.
    Reduce {
        hours: f32,
    },
    /// Burn fuel for so long in a fire pit or an oven.
    Ash {
        hours: f32,
    },
    /// Boil ingredients of these groups in a pot over a fire pit, and fill a bowl.
    Stew {
        base: [FoodCategory; 2],
        extras: Vec<FoodCategory>,
        seasonings: Vec<Ingredient>,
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
    /// Leave it in the liquid of a closed barrel for so long, or only stir it in.
    Steep {
        hours: f32,
    },
    /// Empty a vessel into a barrel.
    Pour,
    /// Fill a vessel out of a barrel.
    Draw,
    Rot,
    /// Leave it on two pulleys for so many days.
    Fray {
        days: u32,
    },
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
    /// What else comes of it at the same time.
    #[builder(default)]
    pub also: Vec<(ItemId, u16)>,
}

impl Way {
    /// Tell whether this way only borrows an item, such as a crock for pickling.
    fn returns(&self, item: ItemId) -> bool {
        let mut inputs = self.inputs.iter().flatten();
        inputs.any(|input| input.item == Ingredient::Item(item))
    }

    /// List all items that this way ends in.
    pub fn outputs(&self) -> impl Iterator<Item = ItemId> {
        let main = self.output.iter().map(|(item, _)| *item);
        main.chain(self.also.iter().map(|(item, _)| *item))
    }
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
        ways.forge(content);
        ways.process(content);
        ways.steep(content);
        ways.burn(content);
        ways.cast(content);
        ways.grow(content);
        ways.hunt(content);
        ways.wash(content);
        ways.change(content);
        ways.mine(content);
        ways.loot(content);
        ways.trade(content);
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

    /// List every way, most of which belong to several items.
    pub fn all(&self) -> &[Way] {
        &self.all
    }

    /// List the places in [`all`](Self::all) of every way that ends in this item or begins with
    /// it.
    pub fn places(&self, item: ItemId) -> impl Iterator<Item = usize> {
        let ends = [&self.sources, &self.uses].into_iter();
        ends.filter_map(move |side| side.get(&item))
            .flatten()
            .copied()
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
            // Every thing of metal tells by itself what a chisel gets out of it.
            if recipe.salvages {
                continue;
            }
            // One entry stands for everything that takes the same coat.
            if let Some(group) = recipe.coats {
                let inputs = vec![Some(group), recipe.shape.inputs().last()];
                let same =
                    |it: &Way| it.step == Step::Coat && it.inputs == inputs;
                if !self.all.iter().any(same) {
                    let way = Way::builder().step(Step::Coat).inputs(inputs);
                    self.all.push(way.build());
                }
                continue;
            }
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
                    .also(recipe.byproduct.into_iter().collect())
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

    /// Take over what a hammer makes of ingots, and what becomes of a piece in work.
    fn forge(&mut self, content: &Content) {
        for metal in content.metals.all() {
            let Some(billet) = metal.billet else {
                continue;
            };
            let blocks = content.blocks.iter().map(|(id, _)| id);
            let anvils = blocks.filter(|&id| {
                let anvil = content.anvil(id, None);
                anvil.is_some_and(|anvil| metal.yields_to(anvil.tier))
            });
            let anvils: Vec<_> = anvils.collect();
            if anvils.is_empty() {
                continue;
            }
            let hammer = Ingredient::Tool(ToolKind::Hammer, metal.anvil);
            let hammer = RecipeInput::from(hammer);
            let shapes = content.smithing.of(metal.ingot).map(|shape| {
                let whole = u32::from(shape.ingots) * Bar::INGOT;
                let scrap = metal.scrap((whole - shape.goal.count()) as u8);
                let helves = shape.helve.then(|| {
                    let hammers = content.power.hammers_for(metal).collect();
                    Way::builder()
                        .step(Step::Beat)
                        .blocks(hammers)
                        .inputs(vec![Some(
                            Ingredient::Item(metal.ingot).into(),
                        )])
                        .output((shape.output, shape.count..=shape.count))
                        .build()
                });
                let helves = helves.filter(|way| !way.blocks.is_empty());
                ((shape.output, shape.count), scrap, shape.ingots, helves)
            });
            for ((item, count), scrap, ingots, helves) in
                shapes.chain([((billet, 1), 0, 1, None)])
            {
                let ingot = RecipeInput {
                    item: Ingredient::Item(metal.ingot),
                    count: ingots.into(),
                };
                let inputs = [ingot, hammer];
                let scrap = (scrap > 0).then_some((metal.bits, scrap));
                self.all.push(
                    Way::builder()
                        .step(Step::Forge)
                        .blocks(anvils.clone())
                        .inputs(inputs.map(Some).to_vec())
                        .output((item, count..=count))
                        .also(scrap.into_iter().collect())
                        .build(),
                );
                self.all.extend(helves);
            }
            if let Some(bloom) = &metal.bloom {
                let bloom = Ingredient::Item(bloom.item).into();
                let hands = (Step::Refine, anvils.clone());
                let helves = content.power.hammers_for(metal);
                let helves = (Step::Beat, helves.collect());
                for (step, blocks) in [hands, helves] {
                    let tool = (step == Step::Refine).then_some(hammer);
                    if blocks.is_empty() {
                        continue;
                    }
                    let inputs = [Some(bloom), tool].into_iter().flatten();
                    self.all.push(
                        Way::builder()
                            .step(step)
                            .blocks(blocks)
                            .inputs(inputs.map(Some).collect())
                            .output((metal.ingot, 1..=1))
                            .build(),
                    );
                }
            }
            let billet = Ingredient::Item(billet).into();
            self.all.push(
                Way::builder()
                    .step(Step::Reforge)
                    .blocks(anvils)
                    .inputs(vec![Some(billet), Some(hammer)])
                    .build(),
            );
        }
    }

    /// Take over what stations make of things, at once or after some days.
    fn process(&mut self, content: &Content) {
        for process in content.processing.all() {
            // Taking something out is the end of the way that put it in.
            let Some(input) = process.input else {
                continue;
            };
            let filled = process.becomes.and_then(|id| content.blocks.def(id));
            let growth = filled.and_then(|it| it.becomes);
            let ready = growth.and_then(|growth| {
                let mut all = content.processing.all().iter();
                all.find(|it| it.station == growth.into && it.input.is_none())
            });
            let seconds = process.duration.as_secs_f32();
            let step = Step::Process {
                seconds,
                days: growth.map(|growth| growth.days),
            };
            let machines = content.power.machines_for(process);
            let machines = machines.map(|(block, machine)| {
                let seconds = seconds / machine.speed(machine.rated_rpm);
                (Step::Mill { seconds }, block)
            });
            // Hands do nothing at the machine itself.
            let own = content.power.machine(process.station).is_some();
            let hands = (!own).then_some((step, process.station));
            let places: Vec<_> = hands.into_iter().chain(machines).collect();
            let tool = process.tool.map(RecipeInput::from);
            let mut add = |input: RecipeInput, source| {
                let last = ready.map_or(&[][..], |ready| &ready.outputs);
                let made = process.made_of(source, &content.items);
                let mut outputs = last.iter().copied().chain(made);
                let Some((item, count)) = outputs.next() else {
                    return;
                };
                let also: Vec<_> = outputs.collect();
                self.all.extend(places.iter().map(|(step, block)| {
                    // A machine brings its own tool.
                    let hands = !matches!(step, Step::Mill { .. });
                    let tool = tool.filter(|_| hands).map(Some);
                    Way::builder()
                        .step(step.clone())
                        .blocks(vec![*block])
                        .inputs([Some(input)].into_iter().chain(tool).collect())
                        .output((item, count..=count))
                        .also(also.clone())
                        .build()
                }));
            };
            if !process.crushes {
                add(input, None);
                continue;
            }
            // Each piece of a group gives something else.
            for (id, def) in content.items.iter() {
                if input.item.matches(id, def) {
                    add(Ingredient::Item(id).into(), Some(id));
                }
            }
        }
    }

    /// Follow every liquid out of the water or a vessel into a barrel, through whatever comes
    /// of it there, and back into a vessel.
    fn steep(&mut self, content: &Content) {
        let barrels = content.blocks.iter();
        let barrels = barrels.filter(|(_, def)| def.barrel().is_some());
        let barrels: Vec<_> = barrels.map(|(id, _)| id).collect();
        let some = |item, count| {
            let item = Ingredient::Item(item);
            Some(RecipeInput { item, count })
        };
        for vessel in content.liquids.all() {
            let &Vessel {
                liquid,
                empty,
                full,
                liters,
                source,
                waters: _,
            } = vessel;
            let way = |step| Way::builder().step(step);
            if source.is_some() {
                self.all.push(
                    way(Step::Fill)
                        .inputs(vec![some(empty, 1)])
                        .output((full, 1..=1))
                        .build(),
                );
            }
            if barrels.is_empty() {
                continue;
            }
            self.all.push(
                way(Step::Pour)
                    .blocks(barrels.clone())
                    .inputs(vec![some(full, 1)])
                    .output((liquid, liters..=liters))
                    .also(vec![(empty, 1)])
                    .build(),
            );
            self.all.push(
                way(Step::Draw)
                    .blocks(barrels.clone())
                    .inputs(vec![some(empty, 1), some(liquid, liters)])
                    .output((full, 1..=1))
                    .build(),
            );
        }
        let steeping = content.steeping.all().iter();
        let steeping = steeping.filter(|_| !barrels.is_empty());
        self.all.extend(steeping.map(|steep| {
            let (liquid, liters) = steep.liquid;
            let (made, count) = steep.output;
            let inputs = [some(liquid, liters), steep.goods].into_iter();
            Way::builder()
                .step(Step::Steep { hours: steep.hours })
                .blocks(barrels.clone())
                .inputs(inputs.flatten().map(Some).collect())
                .output((made, count..=count))
                .build()
        }));
    }

    /// Follow everything that goes into a fire.
    fn burn(&mut self, content: &Content) {
        let one = |item| Some(Ingredient::Item(item).into());
        let hearths = content.fire.iter().flat_map(|fire| {
            let kinds = [Hearth::Pit, Hearth::Oven].into_iter();
            kinds.filter_map(|kind| Some((kind, fire.def(kind)?)))
        });
        for (raw, def) in content.items.iter() {
            for (hearth, rack) in hearths.clone() {
                let Some(cooked) = hearth.product(def) else {
                    continue;
                };
                self.all.push(
                    Way::builder()
                        .step(Step::Cook {
                            hearth,
                            hours: rack.cook_hours,
                        })
                        .blocks(vec![rack.cold])
                        .inputs(vec![one(raw)])
                        .output((cooked, 1..=1))
                        .build(),
                );
            }
            let raw_block = def.block.and_then(|it| content.blocks.def(it));
            let heat = raw_block.and_then(|it| it.fires());
            let fired = heat.and_then(|(block, _)| {
                let whole = content.item_of(block).map(|it| (it, 1..=1));
                // Several small pieces lie in one block, which has no item.
                let drops = &content.blocks.def(block)?.mining.drops;
                whole.or_else(|| {
                    drops.first().map(|it| (it.item, it.count.clone()))
                })
            });
            let degrees = heat.map_or(0, |(_, needs)| needs);
            if let Some(dome) = content.fire.and_then(|it| it.dome)
                && let Some(output) = fired.clone()
            {
                self.all.push(
                    Way::builder()
                        .step(Step::Kiln {
                            hours: dome.hours,
                            degrees,
                        })
                        .blocks(vec![dome.cold])
                        .inputs(vec![one(raw)])
                        .output(output)
                        .build(),
                );
            }
            let clay = raw_block.is_some_and(|it| it.fires_in_pit().is_some());
            let pit = content.kiln.as_ref().filter(|_| clay);
            if let (Some(kiln), Some(fired)) = (pit, fired) {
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
        let Some(fire) = &content.fire else {
            return;
        };
        self.pots(content, fire);
        let hearths: Vec<_> = hearths.map(|(_, rack)| rack.cold).collect();
        if let Some(ash) = fire.ash.item {
            let hours = fire.ash.hours;
            self.all.push(
                Way::builder()
                    .step(Step::Ash { hours })
                    .blocks(hearths.clone())
                    .output((ash, 1..=1))
                    .build(),
            );
        }
        let torch = fire.torch;
        for item in torch.stick.into_iter().chain([torch.spent_item]) {
            self.all.push(
                Way::builder()
                    .step(Step::Light)
                    .blocks(hearths.clone())
                    .inputs(vec![one(item)])
                    .output((torch.item, 1..=1))
                    .build(),
            );
        }
        for lamp in fire.lamps() {
            self.all.push(
                Way::builder()
                    .step(Step::BurnOut { hours: lamp.hours })
                    .inputs(vec![one(lamp.item)])
                    .output((lamp.spent_item, 1..=1))
                    .build(),
            );
        }
    }

    /// Follow metal from the ore through the crucible into the moulds, and wood into the coals.
    fn cast(&mut self, content: &Content) {
        let Some(fire) = &content.fire else {
            return;
        };
        let one = |item| Some(Ingredient::Item(item).into());
        if let Some(charring) = fire.charring {
            let full = Charring::FULL.into();
            let pile = RecipeInput {
                item: Ingredient::Item(charring.firewood),
                count: full,
            };
            self.all.push(
                Way::builder()
                    .step(Step::Char {
                        hours: Smoulder::BEST,
                    })
                    .inputs(vec![Some(pile)])
                    .output((charring.charcoal, Smoulder::FULL_YIELD))
                    .build(),
            );
        }
        self.smelt(content, fire);
        self.bake(fire);
        let Some(forge) = fire.forge else {
            return;
        };
        let hottest = content.hottest();
        let Some((crucible, _)) = content.items.crucible() else {
            return;
        };
        for metal in content.metals.all() {
            if !metal.alloy.is_empty() {
                let pure = metal.alloy.iter();
                let pure = pure.filter_map(|(it, _)| content.metals.get(*it));
                let pure = pure.map(|metal| one(metal.bits));
                self.all.push(
                    Way::builder()
                        .step(Step::Alloy {
                            shares: metal.alloy.clone(),
                        })
                        .blocks(vec![forge.cold])
                        .inputs(
                            [one(crucible)].into_iter().chain(pure).collect(),
                        )
                        .output((metal.ingot, 1..=1))
                        .build(),
                );
            }
            if metal.melts > hottest {
                continue;
            }
            // Nothing comes out of the crucible but into a mould.
            for &(raw, _) in metal.smelts.iter() {
                self.all.push(
                    Way::builder()
                        .step(Step::Melt {
                            degrees: metal.melts,
                        })
                        .blocks(vec![forge.cold])
                        .inputs(vec![one(crucible), one(raw)])
                        .build(),
                );
            }
            for casting in content.castings.all() {
                let Some(output) = casting.output(metal.ingot) else {
                    continue;
                };
                let mould = content.item_of(casting.mould);
                self.all.push(
                    Way::builder()
                        .step(Step::Cast {
                            units: casting.units,
                        })
                        .inputs(vec![one(crucible), mould.and_then(one)])
                        .output((output, 1..=1))
                        .build(),
                );
                // Before the piece is hard, all of its metal comes out in bits.
                let most = metal.bits_in(casting.units);
                self.all.push(
                    Way::builder()
                        .step(Step::Spill)
                        .inputs(vec![one(crucible), mould.and_then(one)])
                        .output((metal.bits, 1..=most))
                        .build(),
                );
            }
        }
    }

    /// Follow ore into a furnace, with every kind of coal that is hot enough for it.
    fn smelt(&mut self, content: &Content, fire: &FireContent) {
        let Some(def) = fire.bloomery else {
            return;
        };
        let coals = content.items.iter().filter(|(_, item)| {
            item.coal.is_some_and(|coal| coal.embers.burns >= def.needs)
        });
        let coals: Vec<_> = coals.map(|(id, _)| id).collect();
        for metal in content.metals.all() {
            let Some(bloom) = &metal.bloom else {
                continue;
            };
            let ores = bloom
                .ores
                .iter()
                .flat_map(|&ore| coals.iter().map(move |&coal| (ore, coal)));
            self.all.extend(ores.map(|(ore, coal)| {
                let ore = RecipeInput {
                    item: Ingredient::Item(ore),
                    count: metal.charge(),
                };
                let coal = Ingredient::Item(coal).into();
                Way::builder()
                    .step(Step::Smelt { hours: def.hours })
                    .blocks(vec![def.cold])
                    .inputs(vec![Some(ore), Some(coal)])
                    .output((bloom.item, 1..=1))
                    .build()
            }));
        }
    }

    /// Follow iron and coal into the casket of a furnace.
    fn bake(&mut self, fire: &FireContent) {
        let Some(def) = fire.retort else {
            return;
        };
        self.all.extend(def.charges.iter().flatten().map(|charge| {
            let (item, count) = charge.input;
            let item = Ingredient::Item(item);
            let input = RecipeInput { item, count };
            let carbon = RecipeInput {
                item: def.carbon,
                count: charge.carbon,
            };
            let carbon = (charge.carbon > 0).then_some(Some(carbon));
            let (output, made) = charge.output;
            Way::builder()
                .step(Step::Bake {
                    hours: charge.hours,
                })
                .blocks(vec![def.casket])
                .inputs([Some(input)].into_iter().chain(carbon).collect())
                .output((output, made..=made))
                .build()
        }));
    }

    /// Follow a pot from the water to the meal, or to what is left when it boils dry.
    fn pots(&mut self, content: &Content, fire: &FireContent) {
        let Some(pot) = fire.pot else {
            return;
        };
        let one = |item| Some(Ingredient::Item(item).into());
        let brine = pot.brine;
        if let Some(brine) = brine {
            self.all.push(
                Way::builder()
                    .step(Step::Fill)
                    .inputs(vec![one(pot.empty)])
                    .output((brine.pot, 1..=1))
                    .build(),
            );
            self.all.push(
                Way::builder()
                    .step(Step::Reduce { hours: brine.hours })
                    .blocks(vec![fire.pit.cold])
                    .inputs(vec![one(brine.pot)])
                    .output((brine.salt, brine.count..=brine.count))
                    .build(),
            );
        }
        for (raw, def) in content.items.iter() {
            let Some(left) = def.heat.boils_into else {
                continue;
            };
            self.all.push(
                Way::builder()
                    .step(Step::Reduce { hours: pot.hours })
                    .blocks(vec![fire.pit.cold])
                    .inputs(vec![one(pot.filled), one(raw)])
                    .output((left, 1..=1))
                    .build(),
            );
        }
        for meal in content.meals.all() {
            let food = content.items.def(meal.output).and_then(|it| it.food);
            let Some(food) = food else {
                continue;
            };
            let step = Step::Stew {
                base: meal.base,
                extras: meal.extras.clone(),
                seasonings: meal.seasonings.clone(),
            };
            let bowl = [Some(pot.filled), meal.requires, Some(food.rots_into)];
            self.all.push(
                Way::builder()
                    .step(step)
                    .blocks(vec![fire.pit.cold])
                    .inputs(bowl.into_iter().flatten().map(one).collect())
                    .output((meal.output, 1..=1))
                    .build(),
            );
        }
        for (vessel, def) in content.items.iter() {
            let Some(held) = def.holds else {
                continue;
            };
            let kept = content.meals.all().iter();
            let kept = kept
                .filter_map(|meal| meal.preserved_in(vessel, &content.items));
            for filled in kept.chain([held.meal]) {
                let step = Step::Ladle {
                    portions: held.portions,
                };
                self.all.push(
                    Way::builder()
                        .step(step)
                        .inputs(vec![one(pot.filled), one(vessel)])
                        .output((filled, 1..=1))
                        .build(),
                );
            }
        }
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
        for (item, days, worn) in content.straps.fraying() {
            self.all.push(
                Way::builder()
                    .step(Step::Fray { days })
                    .inputs(vec![Some(Ingredient::Item(item).into())])
                    .output((worn, 1..=1))
                    .build(),
            );
        }
    }

    /// Take over what each animal yields.
    fn hunt(&mut self, content: &Content) {
        for (rod, def) in content.items.iter() {
            let Some(Gear::Rod(line)) = def.gear() else {
                continue;
            };
            let way = |step, item| {
                Way::builder()
                    .step(step)
                    .inputs(vec![Some(Ingredient::Item(rod).into())])
                    .output((item, 1..=1))
                    .build()
            };
            let fish = FishSize::ALL;
            self.all.extend(
                fish.map(|size| way(Step::Fish(size), line.catch(size))),
            );
            let junk = &line.junk;
            // Without a chance the shares mean nothing.
            if junk.chance <= 0. {
                continue;
            }
            let shares = junk.items.iter().map(|&(_, it)| f32::from(it));
            let sum: f32 = shares.sum();
            self.all.extend(junk.items.iter().map(|&(item, share)| {
                let chance = junk.chance * f32::from(share) / sum;
                way(Step::Junk { chance }, item)
            }));
        }
        for (id, def) in content.animals.iter() {
            self.all.extend(def.yields.iter().map(|it| {
                Way::builder()
                    .step(Step::Butcher(id))
                    .inputs(vec![Some(
                        Ingredient::Tool(ToolKind::Knife, 0).into(),
                    )])
                    .output((it.item, it.range()))
                    .build()
            }));
            let kept = def.husbandry.as_ref();
            self.all.extend(kept.and_then(|it| it.milk).map(|milk| {
                Way::builder()
                    .step(Step::Milk(id))
                    .inputs(vec![Some(Ingredient::Item(milk.vessel).into())])
                    .output((milk.filled, 1..=1))
                    .build()
            }));
            self.all.extend(kept.and_then(|it| it.wool).map(|wool| {
                let [least, most] = wool.count;
                let shears = Ingredient::Tool(ToolKind::Shears, 0);
                Way::builder()
                    .step(Step::Shear(id))
                    .inputs(vec![Some(shears.into())])
                    .output((wool.item, least..=most))
                    .build()
            }));
            self.all.extend(kept.and_then(|it| it.laying).map(|laying| {
                Way::builder()
                    .step(Step::Lay(id))
                    .output((laying.item, 1..=1))
                    .build()
            }));
        }
    }

    /// Follow what goes into a pan, and what the water leaves of it.
    fn wash(&mut self, content: &Content) {
        let one = |item| Some(Ingredient::Item(item).into());
        for (id, def) in content.items.iter() {
            let loads = def.pan.iter().flat_map(|pan| &pan.loads);
            self.all.extend(loads.map(|&(raw, full)| {
                Way::builder()
                    .step(Step::Load)
                    .inputs(vec![one(id), one(raw)])
                    .output((full, 1..=1))
                    .build()
            }));
            let finds = def.panful.iter().flat_map(|load| &load.finds);
            self.all.extend(finds.map(|&(item, chance)| {
                Way::builder()
                    .step(Step::Pan { chance })
                    .inputs(vec![one(id)])
                    .output((item, 1..=1))
                    .build()
            }));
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
                .inputs(vec![Some(Ingredient::Tool(tool, 0).into())])
                .build()
        }));
    }

    /// Take over the drops of every block, one way for all blocks that work alike.
    fn mine(&mut self, content: &Content) {
        // What a player has made gives itself back. That is no way to get it.
        let made: BTreeSet<u16> = self
            .all
            .iter()
            .flat_map(Way::outputs)
            .map(|item| item.0)
            .collect();
        let start = self.all.len();
        // Nobody gets anything out of a block that is too hard for every tool there is. The
        // pick of a prospector leaves nothing of rock and ore.
        let breaks = |def: &BlockDef| {
            let mines =
                |held| def.mining_seconds(held, GameMode::Survival).is_some();
            mines(None)
                || content.items.iter().any(|(_, item)| {
                    let kind = item.gear().map(Gear::kind);
                    kind != Some(ToolKind::Prospector) && mines(Some(item))
                })
        };
        for (id, def) in content.blocks.iter() {
            // An unfinished piece only returns its material, and a station what went in.
            let mut processes = content.processing.all().iter();
            let station =
                processes.any(|it| it.is_at(id) || it.becomes == Some(id));
            // So does a pile of firewood.
            let charring = content.fire.as_ref().and_then(|it| it.charring);
            let pile = charring.is_some_and(|it| it.is_pile(id));
            if def.work().is_some()
                || def.is_kiln()
                || station
                || pile
                || !breaks(def)
            {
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
                // Hard rock names the tier as well, so that no page promises too much.
                let tier = |tool| {
                    let digs = def.mining.tool == Some(tool);
                    if digs { def.mining.tier } else { 0 }
                };
                let inputs: Vec<_> = needed
                    .map(|tool| Some(Ingredient::Tool(tool, tier(tool)).into()))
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

    /// Take over what lies in the vessels, one way for each kind of vessel.
    fn loot(&mut self, content: &Content) {
        for (id, def) in content.blocks.iter() {
            let Some(loot) = &def.mining.loot else {
                continue;
            };
            let entries = loot.entries.iter().zip(loot.chances());
            self.all.extend(entries.map(|(entry, chance)| {
                Way::builder()
                    .step(Step::Loot { chance })
                    .blocks(vec![id])
                    .output((entry.item, entry.count.clone()))
                    .build()
            }));
        }
    }

    /// Take over the price lists of all traders, one way for each ware.
    fn trade(&mut self, content: &Content) {
        for trader in content.traders.iter() {
            let input = |item, count| {
                let item = Ingredient::Item(item);
                vec![Some(RecipeInput { item, count })]
            };
            let price = |ware: &Ware| ware.haggled(0.)..=ware.haggled(1.);
            // A player buys what the trader sells, and the other way round.
            let bought = trader.sells.all.iter().map(|ware| {
                Way::builder()
                    .step(Step::Buy {
                        trader: trader.code.clone(),
                        price: price(ware),
                    })
                    .inputs(input(trader.coin, ware.price))
                    .output((ware.item, ware.count..=ware.count))
                    .build()
            });
            let sold = trader.buys.all.iter().map(|ware| {
                Way::builder()
                    .step(Step::Sell {
                        trader: trader.code.clone(),
                    })
                    .inputs(input(ware.item, ware.count))
                    .output((trader.coin, price(ware)))
                    .build()
            });
            self.all.extend(bought.chain(sold));
        }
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
            let outputs = way.outputs().filter(|&item| !way.returns(item));
            let outputs: Vec<_> = outputs.collect();
            for &item in &outputs {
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
                // The other steps name the block that comes of them.
                let at_block = || {
                    matches!(
                        way.step,
                        Step::Mine { .. }
                            | Step::Pick { .. }
                            | Step::Process { .. }
                            | Step::Mill { .. }
                            | Step::Cook { .. }
                            | Step::Melt { .. }
                            | Step::Alloy { .. }
                            | Step::Forge
                            | Step::Reforge
                            | Step::Smelt { .. }
                            | Step::Bake { .. }
                            | Step::Kiln { .. }
                            | Step::Refine
                            | Step::Beat
                            | Step::Ash { .. }
                            | Step::Reduce { .. }
                            | Step::Stew { .. }
                            | Step::Light
                            | Step::Steep { .. }
                            | Step::Pour
                            | Step::Draw
                    ) && def.block.is_some_and(|own| way.blocks.contains(&own))
                };
                // Extras are too many to list a meal with each of them.
                let stewed = || {
                    if let Step::Stew { seasonings, .. } = &way.step
                        && seasonings.iter().any(|it| it.matches(id, def))
                    {
                        return true;
                    }
                    let food = def.food.and_then(|food| food.plain());
                    let food = food.filter(|food| food.stew.is_some());
                    let group = food.map(|food| food.category);
                    matches!((&way.step, group), (Step::Stew { base, .. }, Some(group))
                        if base.contains(&group))
                };
                // No furnace burns without its chimney.
                let chimney = content.fire.and_then(|it| it.bloomery);
                let chimney = chimney.map(|it| it.chimney);
                let retort = content.fire.and_then(|it| it.retort);
                let below = def.block.is_some()
                    && def.block == chimney
                    && matches!(way.step, Step::Smelt { .. });
                // Nor does the other one without its grate, its door and its walls.
                let dome = content.fire.and_then(|it| it.dome);
                let around = def.block.is_some_and(|it| match way.step {
                    Step::Bake { .. } => {
                        retort.is_some_and(|retort| retort.is_part(it))
                    },
                    Step::Kiln { .. } => {
                        dome.is_some_and(|dome| dome.is_part(it))
                    },
                    _ => false,
                });
                if !outputs.contains(&id)
                    && (at_block() || taken() || stewed() || below || around)
                {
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
            .map(|def| Translations::key("block", def.family()));
        let inputs =
            self.all.iter().flat_map(|way| way.inputs.iter().flatten());
        let seasonings = self.all.iter().flat_map(|way| match &way.step {
            Step::Stew { seasonings, .. } => &seasonings[..],
            _ => &[],
        });
        let named = inputs.map(|input| input.item).chain(seasonings.copied());
        let tags = named.filter_map(|item| match item {
            Ingredient::Tag(tag) => content.items.tag_name(tag),
            Ingredient::Item(_) | Ingredient::Tool(..) => None,
        });
        // The halves of a container are named after what goes in there.
        let containers = content.blocks.iter();
        let sections = containers
            .filter_map(|(_, def)| def.container?.sections)
            .flatten()
            .filter_map(|tag| content.items.tag_name(tag));
        let animals = content.animals.iter();
        let animals = animals.map(|(_, def)| def.name_key());
        let traders = content.traders.iter();
        let traders = traders.map(|it| Translations::key("trader", &it.code));
        blocks
            .chain(traders)
            .chain(tags.chain(sections).map(|tag| format!("tag.{tag}")))
            .chain(animals)
            .collect()
    }
}

impl Content {
    /// Name the item that a block is in a bag, whatever its present look.
    fn item_of(&self, block: BlockId) -> Option<ItemId> {
        self.items.id(self.blocks.def(block).map(BlockDef::family)?)
    }
}
