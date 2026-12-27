//! Tell what the thing under the crosshair needs next.
use voxelith_core::{
    Apiary, BlockId, BlockPos, Brine, Climate, Face, Hearth, HiveStage,
    Ingredient, ItemId, KilnStep, Meadow, PitTop, Pot, Rack, Room, Sex,
    StoreKind, Work,
};
use voxelith_protocol::{AnimalCare, FirePit};

use crate::{
    ClientInventory,
    animals::{Arms, Sighted},
    blanks::LiveBlank,
    hud::SelectionPanel,
    i18n::{ItemNames, Locale},
    interaction::Aim,
    rooms::{Keeping, Place},
};

impl Aim {
    /// Describe what needs some work for as long as the crosshair stays on it.
    pub(super) fn label(
        &self,
        names: &ItemNames<'_>,
        player: &ClientInventory,
    ) -> Option<String> {
        let parts = match *self {
            Self::Pit {
                kind, lit, replica, ..
            } => Self::hearth(kind, lit, replica, names)?,
            Self::Station { block, days, .. } => {
                Self::station(block, days, names, player)?
            },
            Self::Hive { block, meadow, .. } => {
                Self::hive(block, meadow, names)?
            },
            Self::Kiln {
                block,
                step,
                replica,
                ..
            } => Self::kiln(block, step, replica, names)?,
            Self::Blank { live, .. } => Self::blank(live, names, player)?,
            Self::Cutting {
                block,
                climate,
                days,
            } => Self::cutting(block, climate, days, names)?,
            Self::Container { block, keeping, .. } => {
                Self::container(block, keeping, names)?
            },
            Self::Wild { name, ripe, .. } => {
                let def = names.content.0.blocks.def(name)?;
                let key = if ripe { "wild.ripe" } else { "wild.young" };
                let name = names.locale.block(def).to_owned();
                vec![name, names.locale.text(key).to_owned()]
            },
            Self::Animal { sighted, near } => {
                Self::animal(sighted, near, names)?
            },
            Self::Column(block)
            | Self::Sign { block, .. }
            | Self::Trap { block, .. } => {
                let def = names.content.0.blocks.def(block)?;
                let name = names.locale.block(def).to_owned();
                let key = match self {
                    Self::Sign { .. } => "sign.use",
                    Self::Trap { .. } => "trap.use",
                    _ => "column.use",
                };
                vec![name, names.locale.text(key).to_owned()]
            },
            _ => return None,
        };
        Some(parts.join(SelectionPanel::SEPARATOR))
    }

    /// Name an animal, and tell what a carcass within reach is good for.
    fn animal(
        sighted: Sighted,
        near: bool,
        ItemNames { content, locale }: &ItemNames<'_>,
    ) -> Option<Vec<String>> {
        let def = content.0.animals.def(sighted.species)?;
        let mut parts = vec![locale.text(&def.name_key()).to_owned()];
        if !sighted.grown {
            parts.push(locale.text("wildlife.young").to_owned());
        } else if def.husbandry.is_some() && !sighted.dead {
            let sex = match sighted.sex {
                Sex::Female => "wildlife.female",
                Sex::Male => "wildlife.male",
            };
            parts.push(locale.text(sex).to_owned());
        }
        if let Some(care) = sighted.care.filter(|_| !sighted.dead) {
            parts.extend(Self::care(care, near, locale));
        }
        if sighted.dead {
            parts.push(locale.text("wildlife.carcass").to_owned());
            if near {
                parts.push(locale.text("wildlife.butcher").to_owned());
            }
        }
        Some(parts)
    }

    /// Tell how an animal fares that belongs to people, with what it lacks first.
    fn care(care: AnimalCare, near: bool, locale: &Locale<'_>) -> Vec<String> {
        let mut parts = Vec::new();
        if !care.kept {
            return parts;
        }
        let count = [("count", care.generation.to_string())];
        parts.push(locale.format("care.generation", &count));
        let percent = [("percent", care.weight.to_string())];
        parts.push(locale.format("care.weight", &percent));
        for (tells, key) in [
            (!care.fed, "care.hungry"),
            (!care.watered, "care.thirsty"),
            (care.ill, "care.ill"),
            (care.crowded, "care.crowded"),
            (care.foul, "care.foul"),
            (care.expecting, "care.expecting"),
            (care.milk, "care.milk"),
            (care.led && near, "care.led"),
        ] {
            if tells {
                parts.push(locale.text(key).to_owned());
            }
        }
        parts
    }

    /// Tell what a hive still lacks, or what a wild nest is good for.
    fn hive(
        block: BlockId,
        meadow: Option<Meadow>,
        ItemNames { content, locale }: &ItemNames<'_>,
    ) -> Option<Vec<String>> {
        let content = &content.0;
        let bees = content.bees.as_ref()?;
        let mut parts =
            vec![locale.block(content.blocks.def(block)?).to_owned()];
        if block == bees.wild {
            parts.push(locale.text("hive.wild").to_owned());
            return Some(parts);
        }
        // Nobody can tell before all the land around has arrived.
        let Some(meadow) = meadow else {
            return Some(parts);
        };
        let empty = bees.stage(block) == Some(HiveStage::Empty);
        if empty && meadow.colonies == 0 {
            let reach = [("reach", Apiary::REACH.x.to_string())];
            parts.push(locale.format("hive.alone", &reach));
            return Some(parts);
        }
        let flowers = [
            ("count", meadow.flowers.to_string()),
            ("need", meadow.need().to_string()),
        ];
        let key = if meadow.flowers < meadow.need() {
            "hive.few_flowers"
        } else if empty {
            "hive.swarms"
        } else {
            "hive.gathers"
        };
        parts.push(locale.format(key, &flowers));
        Some(parts)
    }

    /// Name a container and how fast food spoils there. A room that is no cellar tells why.
    fn container(
        block: BlockId,
        keeping: Option<Keeping>,
        ItemNames { content, locale }: &ItemNames<'_>,
    ) -> Option<Vec<String>> {
        let blocks = &content.0.blocks;
        let mut parts = vec![locale.block(blocks.def(block)?).to_owned()];
        let Some(keeping) = keeping else {
            return Some(parts);
        };
        let at = |pos: BlockPos| {
            let [x, y, z] = pos.0.to_array();
            ("at", format!("({x}, {y}, {z})"))
        };
        parts.extend(match keeping.place {
            Place::Elsewhere => None,
            Place::Cellar => Some(locale.text("cellar.yes").to_owned()),
            Place::Draft(gap) => {
                Some(locale.format("cellar.draft", &[at(gap)]))
            },
            Place::Large => {
                let limit = [("limit", Room::CELLAR.to_string())];
                Some(locale.format("cellar.large", &limit))
            },
            Place::Sunlight(window) => {
                Some(locale.format("cellar.sunlight", &[at(window)]))
            },
            Place::Wall(face, block, pos) => {
                let side = locale.text(match face {
                    Face::Up => "side.up",
                    Face::Down => "side.down",
                    Face::North => "side.north",
                    Face::South => "side.south",
                    Face::East => "side.east",
                    Face::West => "side.west",
                });
                let args = [
                    ("side", side.to_owned()),
                    ("block", locale.block(blocks.def(block)?).to_owned()),
                    at(pos),
                ];
                Some(locale.format("cellar.wall", &args))
            },
        });
        parts.push(keeping.rate.words(locale));
        Some(parts)
    }

    /// Show the fuel and the food over the fire. Finished food replaces both.
    fn hearth(
        kind: Hearth,
        lit: bool,
        replica: Option<FirePit>,
        ItemNames { content, locale }: &ItemNames<'_>,
    ) -> Option<Vec<String>> {
        let title = match kind {
            Hearth::Pit => "block.base.fire-pit",
            Hearth::Oven => "block.base.oven",
        };
        let mut parts = vec![locale.text(title).to_owned()];
        // The title stays bare until the replica arrives.
        let Some(FirePit {
            fuel_minutes,
            top,
            ash,
            heat,
            ..
        }) = replica
        else {
            return Some(parts);
        };
        match top {
            Some(PitTop::Rack(Rack { stack, .. }))
                if kind.product(content.0.items.def(stack.item)?).is_none() =>
            {
                // Food can also rot in there, and then nobody should call it done.
                let food = content.0.items.def(stack.item)?.food.is_some();
                parts.push(if food {
                    locale.text("pit.cooked").to_owned()
                } else {
                    locale.stack(&stack, &content.0)?
                });
                return Some(parts);
            },
            Some(PitTop::Pot(Pot::Meal(meal))) => {
                let count = [("count", meal.count.to_string())];
                parts.push(locale.stack(&meal, &content.0)?);
                parts.push(locale.format("pot.left", &count));
                parts.push(locale.text("pot.serve").to_owned());
                return Some(parts);
            },
            Some(PitTop::Pot(Pot::Dry(left))) => {
                let count = left.count.to_string();
                parts.push(locale.stack(&left, &content.0)?);
                parts.push(locale.format("pot.pieces", &[("count", count)]));
                parts.push(locale.text("pot.take").to_owned());
                return Some(parts);
            },
            Some(PitTop::Pot(Pot::Empty)) => {
                parts.push(locale.text("pot.empty").to_owned());
                return Some(parts);
            },
            _ => {},
        }
        if fuel_minutes > 0 {
            parts.push(locale.format("pit.fuel", &Self::hours(fuel_minutes)));
        }
        if let Some(heat) = heat.filter(|_| lit) {
            let percent = [("percent", heat.to_string())];
            parts.push(if heat < 100 {
                locale.format("oven.heating", &percent)
            } else {
                locale.text("oven.hot").to_owned()
            });
        }
        match top {
            Some(PitTop::Pot(Pot::Brine { cooked_hours })) => {
                let done = cooked_hours / f64::from(Brine::HOURS) * 100.;
                let percent = [("percent", format!("{done:.0}"))];
                parts.push(locale.format("pot.reducing", &percent));
                if !lit {
                    parts.push(locale.text("pot.cold").to_owned());
                }
            },
            None if !lit && ash > 0 => {
                let count = [("count", ash.to_string())];
                parts.push(locale.format("pit.ash", &count));
            },
            Some(PitTop::Rack(rack)) => {
                let percent = rack.percent(kind, &content.0.items);
                let percent = [("percent", percent.to_string())];
                parts.push(locale.format("pit.cooking", &percent));
            },
            Some(PitTop::Pot(Pot::Raw {
                slots,
                cooked_hours,
            })) => match content.0.meals.mix(&slots, &content.0) {
                Ok(meal) => {
                    parts.push(locale.stack(&meal, &content.0)?);
                    let hours = f64::from(Pot::time(&slots));
                    let done = (cooked_hours / hours * 100.).floor();
                    let percent = [("percent", format!("{done:.0}"))];
                    parts.push(locale.format("pot.cooking", &percent));
                    if !lit {
                        parts.push(locale.text("pot.cold").to_owned());
                    }
                },
                Err(error) => parts.push(locale.mix_error(error).to_owned()),
            },
            _ => {},
        }
        Some(parts)
    }

    /// Tell what a station waits for, or what it makes of the stack in the main hand.
    fn station(
        block: BlockId,
        days: Option<u32>,
        ItemNames { content, locale }: &ItemNames<'_>,
        player: &ClientInventory,
    ) -> Option<Vec<String>> {
        let content = &content.0;
        let mut parts =
            vec![locale.block(content.blocks.def(block)?).to_owned()];
        // Of a trough everybody wants to know how long it lasts.
        if let Some((kind, level)) = content.stables.filled(block)
            && kind.is_trough()
        {
            let portions = f32::from(level) * kind.portions();
            let portions = [("count", portions.to_string())];
            let key = if kind == StoreKind::Water {
                "trough.water"
            } else {
                "trough.feed"
            };
            parts.push(locale.format(key, &portions));
        }
        if let Some(days) = days {
            let days = [("days", days.to_string())];
            parts.push(locale.format("station.waits", &days));
            return Some(parts);
        }
        let list = |items: &[(ItemId, u16)]| {
            let names = items.iter().filter_map(|&(item, count)| {
                let name = locale.item(content.items.def(item)?);
                Some(format!("{name} ×{count}"))
            });
            names.collect::<Vec<_>>().join(" + ")
        };
        let taken = content.processing.find(block, None, &content.items);
        if let Some(process) = taken {
            let made = [("made", list(&process.outputs))];
            parts.push(locale.format("station.take", &made));
            return Some(parts);
        }
        let inventory = &player.inventory;
        let held = inventory.held(inventory.main_hand());
        let process = held.and_then(|held| {
            let items = &content.items;
            content.processing.find(block, Some(held), items)
        });
        if let Some((process, held)) = process.zip(held)
            && let Some(input) = process.input
        {
            let args = [
                ("input", list(&[(held.item, input.count)])),
                ("made", list(&process.outputs)),
            ];
            // Filling a bin gives nothing yet.
            parts.push(if process.outputs.is_empty() {
                locale.format("station.fill", &args)
            } else {
                locale.format("station.make", &args)
            });
            return Some(parts);
        }
        let mut wanted: Vec<_> = content
            .processing
            .at(block)
            .filter_map(|process| {
                Some(match process.input?.item {
                    Ingredient::Item(item) => {
                        locale.item(content.items.def(item)?).to_owned()
                    },
                    Ingredient::Tag(tag) => {
                        let tag = content.items.tag_name(tag)?;
                        locale.text(&format!("tag.{tag}")).to_owned()
                    },
                    Ingredient::Tool(_) => return None,
                })
            })
            .collect();
        wanted.dedup();
        // Nothing more goes into a full trough.
        if wanted.is_empty() {
            return Some(parts);
        }
        let wanted = wanted.join(locale.text("handbook.comma"));
        parts.push(locale.format("station.wants", &[("items", wanted)]));
        Some(parts)
    }

    /// Round game minutes up to a tenth of an hour, so a live fire never shows zero.
    fn hours(minutes: u16) -> [(&'static str, String); 1] {
        let hours = (f32::from(minutes) / 6.).ceil() / 10.;
        [("hours", format!("{hours:.1}"))]
    }

    /// Tell what a raw piece or a kiln needs next, or how long it still burns.
    fn kiln(
        block: BlockId,
        step: KilnStep,
        replica: Option<FirePit>,
        ItemNames { content, locale }: &ItemNames<'_>,
    ) -> Option<Vec<String>> {
        let blocks = &content.0.blocks;
        let mut parts = vec![locale.block(blocks.def(block)?).to_owned()];
        match step {
            KilnStep::Pit => parts.push(locale.text("kiln.pit").to_owned()),
            KilnStep::Cover(stage) => {
                // Only the pack knows the words to count its material with.
                let code = &blocks.def(stage.block)?.code;
                let key = format!("kiln.{}", code.replacen(':', ".", 1));
                let count = [("count", stage.count.to_string())];
                parts.push(locale.format(&key, &count));
            },
            KilnStep::Fire => parts.push(locale.text("kiln.light").to_owned()),
            KilnStep::Wait => {
                // The title stays bare until the replica arrives.
                parts.extend(replica.map(|fire| {
                    let hours = Self::hours(fire.fuel_minutes);
                    locale.format("kiln.left", &hours)
                }));
            },
        }
        Some(parts)
    }

    /// Tell whether a cutting likes the place, or else why it will die.
    fn cutting(
        block: BlockId,
        climate: Climate,
        days: u32,
        ItemNames { content, locale }: &ItemNames<'_>,
    ) -> Option<Vec<String>> {
        let days = [("days", days.to_string())];
        let mut parts =
            vec![locale.block(content.0.blocks.def(block)?).to_owned()];
        let reason = match climate {
            Climate::Suitable => {
                parts.push(locale.format("cutting.grows", &days));
                return Some(parts);
            },
            Climate::TooCold => "cutting.too_cold",
            Climate::TooHot => "cutting.too_hot",
            Climate::TooDry => "cutting.too_dry",
        };
        parts.push(locale.text(reason).to_owned());
        parts.push(locale.format("cutting.withers", &days));
        Some(parts)
    }

    /// Count the voxels that are left to do, and ask for what the main hand has to hold.
    fn blank(
        live: LiveBlank,
        ItemNames { content, locale }: &ItemNames<'_>,
        player: &ClientInventory,
    ) -> Option<Vec<String>> {
        if live.progress.is_none() {
            let name = locale.block(content.0.blocks.def(live.block)?);
            let choose = locale.text("knapping.choose");
            return Some(vec![name.to_owned(), choose.to_owned()]);
        }
        let (blank, pattern) = live.pattern(&content.0)?;
        let output = content.0.items.def(blank.output)?;
        let mut parts = vec![locale.item(output).to_owned()];
        let (left, hand) = match pattern.work {
            Work::Knapping => ("knapping.left", "knapping.hammer"),
            Work::Clay => {
                let layer = (u16::from(blank.layer) + 1).to_string();
                let layers = pattern.layers.len().to_string();
                let progress = [("layer", layer), ("layers", layers)];
                parts.push(locale.format("clay.layer", &progress));
                ("clay.left", "clay.hand")
            },
        };
        let count = pattern.todo(&blank).count().to_string();
        parts.push(locale.format(left, &[("count", count)]));
        if !player.inventory.can_work(&content.0, pattern.work) {
            parts.push(locale.text(hand).to_owned());
        }
        Some(parts)
    }
}

impl Arms {
    /// Tell what the arms are full with, for how long, and how to get rid of it.
    pub(super) fn label(
        &self,
        ItemNames { content, locale }: &ItemNames<'_>,
    ) -> Option<String> {
        let carrying = self.0.as_ref()?;
        let animals = &content.0.animals;
        let species = animals.id(&carrying.look.species);
        // Without the species in the pack, its code still tells more than nothing.
        let name = species.and_then(|id| animals.def(id)).map_or_else(
            || carrying.look.species.clone(),
            |def| locale.text(&def.name_key()).to_owned(),
        );
        let parts = [
            locale.format("carry.animal", &[("animal", name)]),
            locale.format(
                "carry.seconds",
                &[("seconds", carrying.seconds.to_string())],
            ),
            locale.text("carry.set_down").to_owned(),
        ];
        Some(parts.join(SelectionPanel::SEPARATOR))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::prelude::*;
    use voxelith_core::{BlockPos, ItemStack, Plenty};
    use voxelith_protocol::Angler;

    use super::*;
    use crate::{ClientContent, fishing::OwnLine, hud::SelectionText};

    impl SelectionPanel {
        /// Read the label on the screen.
        fn shown(app: &mut App) -> String {
            let world = app.world_mut();
            let mut label =
                world.query_filtered::<&Text, With<SelectionText>>();
            Self::words(label.single(world).expect("one label"))
        }

        /// Read a label as one line, wherever it breaks.
        fn words(text: &Text) -> String {
            text.0.replace('\n', Self::SEPARATOR)
        }
    }

    /// Check real selection text, including the slot timeout and unchanged-frame writes.
    #[test]
    fn pit_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let world = app.world_mut();
        let mut label =
            world.query_filtered::<Ref<'_, Text>, With<SelectionText>>();
        let mut visibility =
            world.query_filtered::<&Visibility, With<SelectionPanel>>();
        let content = &world.resource::<ClientContent>().0;
        let raw = ItemStack::fresh(
            content.items.id("base:bolete").unwrap(),
            1,
            content,
        )
        .unwrap();
        let cooked = ItemStack::fresh(
            content.items.id("base:roasted-bolete").unwrap(),
            1,
            content,
        )
        .unwrap();
        let pos = BlockPos(IVec3::ZERO);
        let rack = |stack, cooked_hours| {
            Some(PitTop::Rack(Rack {
                stack,
                cooked_hours,
            }))
        };
        for (fuel_minutes, top, expected) in [
            (150, rack(raw, 0.15), "火塘 · 燃料 2.5 小时 · 烤制 60%"),
            (150, rack(cooked, 0.), "火塘 · 已烤熟"),
            (0, rack(cooked, 0.), "火塘 · 已烤熟"),
            (60, None, "火塘 · 燃料 1.0 小时"),
            (1, None, "火塘 · 燃料 0.1 小时"),
            (0, None, "火塘"),
        ] {
            app.insert_resource(Aim::Pit {
                pos,
                kind: Hearth::Pit,
                lit: true,
                replica: Some(
                    FirePit::builder()
                        .pos(pos)
                        .fuel_minutes(fuel_minutes)
                        .top(top)
                        .build(),
                ),
            });
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_secs(3));
            app.update();
            assert_eq!(
                SelectionPanel::words(&label.single(app.world()).unwrap()),
                expected
            );
            assert_eq!(
                *visibility.single(app.world()).unwrap(),
                Visibility::Visible
            );
            app.world_mut().clear_trackers();
            app.update();
            assert!(!label.single(app.world()).unwrap().is_changed());
        }
        app.insert_resource(Aim::Other);
        app.update();
        assert_eq!(
            *visibility.single(app.world()).unwrap(),
            Visibility::Hidden
        );
    }

    /// A pot tells what it makes and how far that is, or why nothing happens in it.
    #[test]
    fn pot_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = app.world().resource::<ClientContent>().0.clone();
        let raw = |slots: [(&str, u16); 4], cooked_hours| Pot::Raw {
            slots: slots.map(|(code, count)| {
                let item = content.items.id(&format!("base:{code}"))?;
                ItemStack::fresh(item, count, &content)
            }),
            cooked_hours,
        };
        let none = ("", 0);
        let grain = [("grain", 4), ("grain", 4), ("carrot", 4)];
        let [a, b, c] = grain;
        let porridge = raw([a, b, c, ("blueberry", 4)], 0.65);
        let Pot::Raw { slots, .. } = porridge else {
            unreachable!()
        };
        let mut meal = content.meals.mix(&slots, &content).unwrap();
        meal.count = 3;
        let pos = BlockPos(IVec3::ZERO);
        for (lit, fuel_minutes, pot, zh, en) in [
            (
                true,
                60,
                porridge,
                "火塘 · 燃料 1.0 小时 · 蓝莓胡萝卜粥 · 炖煮 50%",
                "Fire Pit · Fuel 1.0 h · Blueberry and Carrot Porridge · \
                 Cooking 50%",
            ),
            (
                false,
                0,
                porridge,
                "火塘 · 蓝莓胡萝卜粥 · 炖煮 50% · 火没有烧着",
                "Fire Pit · Blueberry and Carrot Porridge · Cooking 50% · \
                 The fire is out",
            ),
            // Every jam has sugar in it, so nobody has to say so.
            (
                false,
                0,
                raw(
                    [("blueberry", 1), ("blueberry", 1), ("sugar", 1), none],
                    0.5,
                ),
                "火塘 · 蓝莓果酱 · 炖煮 50% · 火没有烧着",
                "Fire Pit · Blueberry Jam · Cooking 50% · The fire is out",
            ),
            (
                true,
                0,
                raw([("carrot", 1), none, none, none], 0.),
                "火塘 · 放入两份底料",
                "Fire Pit · Add two base ingredients",
            ),
            (
                true,
                0,
                raw([("carrot", 1), ("blueberry", 1), none, none], 0.),
                "火塘 · 这两种底料配不到一起",
                "Fire Pit · These two do not make a base",
            ),
            (
                true,
                60,
                Pot::Meal(meal),
                "火塘 · 蓝莓胡萝卜粥 · 剩 3 份 · 用空碗来盛",
                "Fire Pit · Blueberry and Carrot Porridge · 3 left · Fill an \
                 empty bowl",
            ),
            (
                true,
                60,
                Pot::Empty,
                "火塘 · 锅是空的",
                "Fire Pit · The pot is empty",
            ),
        ] {
            app.insert_resource(Aim::Pit {
                pos,
                kind: Hearth::Pit,
                lit,
                replica: Some(
                    FirePit::builder()
                        .pos(pos)
                        .fuel_minutes(fuel_minutes)
                        .top(Some(PitTop::Pot(pot)))
                        .build(),
                ),
            });
            for (language, expected) in [("zh_cn", zh), ("en_us", en)] {
                let world = app.world_mut();
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                app.update();
                let world = app.world_mut();
                let mut label =
                    world.query_filtered::<&Text, With<SelectionText>>();
                assert_eq!(
                    SelectionPanel::words(label.single(world).unwrap()),
                    expected
                );
            }
        }
    }

    /// An oven tells its heat, a cold pit its ash, and a pot what is left of its water.
    #[test]
    fn hearth_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = app.world().resource::<ClientContent>().0.clone();
        let stack = |code: &str, count| {
            let item = content.items.id(&format!("base:{code}")).unwrap();
            ItemStack::fresh(item, count, &content).unwrap()
        };
        let pos = BlockPos(IVec3::ZERO);
        let loaf = Some(PitTop::Rack(Rack {
            stack: stack("dough", 4),
            cooked_hours: 0.25,
        }));
        let brine =
            |cooked_hours| Some(PitTop::Pot(Pot::Brine { cooked_hours }));
        let salt = Some(PitTop::Pot(Pot::Dry(stack("salt", 2))));
        use Hearth::{Oven, Pit};
        for (kind, lit, fuel_minutes, top, ash, heat, expected) in [
            (
                Oven,
                true,
                60,
                None,
                0,
                Some(40),
                "烤炉 · 燃料 1.0 小时 · 预热 40%",
            ),
            (
                Oven,
                true,
                60,
                loaf,
                0,
                Some(100),
                "烤炉 · 燃料 1.0 小时 · 炉子热了 · 烤制 50%",
            ),
            (
                Oven,
                false,
                0,
                None,
                3,
                Some(20),
                "烤炉 · 草木灰 3 份，空着手取",
            ),
            (Pit, false, 0, None, 1, None, "火塘 · 草木灰 1 份，空着手取"),
            (Pit, true, 60, None, 1, None, "火塘 · 燃料 1.0 小时"),
            (
                Pit,
                true,
                60,
                brine(0.5),
                0,
                None,
                "火塘 · 燃料 1.0 小时 · 熬干 50%",
            ),
            (
                Pit,
                false,
                0,
                brine(0.5),
                0,
                None,
                "火塘 · 熬干 50% · 火没有烧着",
            ),
            (
                Pit,
                false,
                0,
                salt,
                0,
                None,
                "火塘 · 盐 · 2 份 · 空着手取走",
            ),
        ] {
            app.insert_resource(Aim::Pit {
                pos,
                kind,
                lit,
                replica: Some(
                    FirePit::builder()
                        .pos(pos)
                        .fuel_minutes(fuel_minutes)
                        .top(top)
                        .ash(ash)
                        .heat(heat)
                        .build(),
                ),
            });
            let world = app.world_mut();
            world.resource_mut::<crate::Settings>().language = "zh_cn".into();
            app.update();
            assert_eq!(SelectionPanel::shown(&mut app), expected);
        }
    }

    /// A place to work at tells what it wants, what comes out, or how long it still takes.
    #[test]
    fn station_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = app.world().resource::<ClientContent>().0.clone();
        let pos = BlockPos(IVec3::ZERO);
        for (block, held, days, zh, en) in [
            (
                "quern",
                None,
                None,
                "石磨 · 手拿鹿角、骨头、玉米、谷粒来用",
                "Quern · Use it with Antler, Bone, Corn, Grain",
            ),
            (
                "quern",
                Some("grain"),
                None,
                "石磨 · 按住右键：谷粒 ×2 → 面粉 ×2",
                "Quern · Hold the right mouse button: Grain ×2 → Flour ×2",
            ),
            (
                "compost-bin",
                Some("rot"),
                None,
                "堆肥箱 · 按住右键放入 腐烂物 ×8",
                "Compost Bin · Hold the right mouse button to put in Rot ×8",
            ),
            (
                "compost-bin-full",
                None,
                Some(4),
                "发酵中的堆肥箱 · 还要 4 天",
                "Fermenting Compost Bin · Ready in 4 days",
            ),
            (
                "compost-bin-ready",
                None,
                None,
                "发好的堆肥箱 · 空着手取出 堆肥 ×4",
                "Finished Compost Bin · Take Compost ×4 with an empty hand",
            ),
        ] {
            let id =
                |code: &str| content.items.id(&format!("base:{code}")).unwrap();
            let stack =
                held.and_then(|code| ItemStack::fresh(id(code), 8, &content));
            let block = content.blocks.id(&format!("base:{block}")).unwrap();
            let world = app.world_mut();
            world.resource_mut::<ClientInventory>().inventory.hotbar[0] = stack;
            world.insert_resource(Aim::Station { pos, block, days });
            for (language, expected) in [("zh_cn", zh), ("en_us", en)] {
                let world = app.world_mut();
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                app.update();
                assert_eq!(SelectionPanel::shown(&mut app), expected);
            }
        }
    }

    /// A container tells how fast its food spoils, and what is wrong with a cellar.
    #[test]
    fn container_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let blocks = &app.world().resource::<ClientContent>().0.blocks;
        let [vessel, planks] = ["storage-vessel", "planks"]
            .map(|code| blocks.id(&format!("base:{code}")).unwrap());
        let at = BlockPos(IVec3::new(-3, 60, 12));
        let sides = [
            ("屋顶", "above"),
            ("地面", "below"),
            ("北面", "to the north"),
            ("南面", "to the south"),
            ("东面", "to the east"),
            ("西面", "to the west"),
        ];
        let faces = [
            Face::Up,
            Face::Down,
            Face::North,
            Face::South,
            Face::East,
            Face::West,
        ];
        let walls = faces.into_iter().zip(sides).map(|(face, (zh, en))| {
            (
                Some(Place::Wall(face, planks, at)),
                format!(
                    "储物罐 · 不是地窖：{zh}是木板 (-3, 60, 12) · 腐烂 0.50×"
                ),
                en,
            )
        });
        let others = [
            (None, "储物罐", "Storage Vessel"),
            (
                Some(Place::Elsewhere),
                "储物罐 · 腐烂 0.50×",
                "Storage Vessel",
            ),
            (Some(Place::Cellar), "储物罐 · 地窖 · 腐烂 0.50×", "Cellar"),
            (
                Some(Place::Draft(at)),
                "储物罐 · 不是地窖：漏风 (-3, 60, 12) · 腐烂 0.50×",
                "(-3, 60, 12)",
            ),
            (
                Some(Place::Large),
                "储物罐 · 不是地窖：太大，每边最多 32 格 · 腐烂 0.50×",
                "too large",
            ),
            (
                Some(Place::Sunlight(at)),
                "储物罐 · 不是地窖：有阳光 (-3, 60, 12) · 腐烂 0.50×",
                "(-3, 60, 12)",
            ),
        ];
        let others = others.map(|(place, zh, en)| (place, zh.to_owned(), en));
        for (place, zh, en) in others.into_iter().chain(walls) {
            app.insert_resource(Aim::Container {
                pos: at,
                block: vessel,
                keeping: place.map(|place| Keeping {
                    rate: 0.5.into(),
                    place,
                }),
            });
            for language in ["zh_cn", "en_us"] {
                let world = app.world_mut();
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                app.update();
                let world = app.world_mut();
                let mut label =
                    world.query_filtered::<&Text, With<SelectionText>>();
                let words = SelectionPanel::words(label.single(world).unwrap());
                if language == "zh_cn" {
                    assert_eq!(words, zh);
                } else {
                    assert!(words.contains(en), "{words}");
                }
            }
        }
    }

    /// The words for a pot follow its fire, the language and the hand, and rest otherwise.
    #[test]
    fn labels_rest_without_a_change() {
        let mut session = crate::tests::Harness::bundled(None);
        let world = session.0.world_mut();
        world.insert_resource(crate::i18n::Lang::bundled());
        world.resource_mut::<crate::Settings>().language = "zh_cn".into();
        session.0.update();
        let mut label = session
            .0
            .world_mut()
            .query_filtered::<&mut Text, With<SelectionText>>();
        let pit = |fuel_minutes| {
            let pos = BlockPos(IVec3::ZERO);
            let top = None;
            Aim::Pit {
                pos,
                kind: Hearth::Pit,
                lit: true,
                replica: Some(
                    FirePit::builder()
                        .pos(pos)
                        .fuel_minutes(fuel_minutes)
                        .top(top)
                        .build(),
                ),
            }
        };
        let mut step = |change: &dyn Fn(&mut World)| {
            let world = session.0.world_mut();
            label.single_mut(world).unwrap().0 = "old".into();
            change(world);
            // The crosshair of this session points nowhere, so aim behind its back.
            world.run_system_cached(SelectionPanel::update).unwrap();
            label.single(world).unwrap().0.clone()
        };
        let aim = |minutes| {
            move |world: &mut World| {
                world.resource_mut::<Aim>().set_if_neq(pit(minutes));
            }
        };
        assert_eq!(step(&aim(60)), "火塘 · 燃料 1.0 小时");
        assert_eq!(step(&aim(60)), "old");
        assert_eq!(step(&aim(30)), "火塘 · 燃料 0.5 小时");
        let english = |world: &mut World| {
            world.resource_mut::<crate::Settings>().language = "en_us".into();
        };
        assert_eq!(step(&english), "Fire Pit · Fuel 0.5 h");
        assert_eq!(step(&|_| {}), "old");
        // Whatever the hands hold can change what is left to do.
        let hands = |world: &mut World| {
            world.resource_mut::<ClientInventory>().set_changed();
        };
        assert_eq!(step(&hands), "Fire Pit · Fuel 0.5 h");
    }

    /// Any part of a scaffold tells how to extend the column and how to get it back.
    #[test]
    fn column_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = app.world().resource::<ClientContent>().0.clone();
        let scaffold = content.blocks.id("base:scaffold").unwrap();
        app.insert_resource(Aim::Column(scaffold));
        let world = app.world_mut();
        let mut label = world.query_filtered::<&Text, With<SelectionText>>();
        for (language, expected) in [
            ("zh_cn", "脚手架 · 右键加高，拆最底段整列收回"),
            (
                "en_us",
                "Scaffold · Right click to build higher, break the lowest to \
                 reclaim all",
            ),
        ] {
            let world = app.world_mut();
            world.resource_mut::<crate::Settings>().language = language.into();
            app.update();
            assert_eq!(
                SelectionPanel::words(label.single(app.world()).unwrap()),
                expected
            );
        }
    }

    /// A sign tells which button writes on it.
    #[test]
    fn sign_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = app.world().resource::<ClientContent>().0.clone();
        let block = content.blocks.id("base:sign-west").unwrap();
        let pos = BlockPos(IVec3::ZERO);
        app.insert_resource(Aim::Sign { pos, block });
        for (language, expected) in [
            ("zh_cn", "告示牌 · 右键写字"),
            ("en_us", "Sign · Right click to write"),
        ] {
            let world = app.world_mut();
            world.resource_mut::<crate::Settings>().language = language.into();
            app.update();
            let world = app.world_mut();
            let mut label =
                world.query_filtered::<&Text, With<SelectionText>>();
            assert_eq!(
                SelectionPanel::words(label.single(world).unwrap()),
                expected
            );
        }
    }

    /// A blank asks for a shape, then counts down and names a missing hammerstone.
    #[test]
    fn blank_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = app.world().resource::<ClientContent>().0.clone();
        let [chosen, struck] =
            [false, true].map(|struck| LiveBlank::axe(&content, struck));
        let new = LiveBlank {
            progress: None,
            ..chosen
        };
        let (blank, pattern) = chosen.pattern(&content).unwrap();
        let whole = pattern.todo(&blank).count();
        let stone = content.items.id("base:stone").unwrap();
        let mut label = app
            .world_mut()
            .query_filtered::<&Text, With<SelectionText>>();
        for (live, hammer, expected) in [
            (new, false, "石坯 · 右键选择形状".to_owned()),
            (new, true, "石坯 · 右键选择形状".to_owned()),
            (chosen, true, format!("石斧头 · 还剩 {whole} 格")),
            (struck, true, format!("石斧头 · 还剩 {} 格", whole - 1)),
            (
                struck,
                false,
                format!("石斧头 · 还剩 {} 格 · 主手拿石头来敲", whole - 1),
            ),
        ] {
            let world = app.world_mut();
            let mut player = world.resource_mut::<ClientInventory>();
            player.inventory.hotbar[0] = hammer
                .then(|| ItemStack::fresh(stone, 1, &content))
                .flatten();
            // A hammerstone in the other hand does not help.
            player.inventory.offhand = ItemStack::fresh(stone, 1, &content);
            world.insert_resource(Aim::Blank {
                pos: BlockPos(IVec3::ZERO),
                live,
            });
            app.update();
            assert_eq!(
                SelectionPanel::words(label.single(app.world()).unwrap()),
                expected
            );
        }
        let world = app.world_mut();
        world.resource_mut::<crate::Settings>().language = "en_us".into();
        app.update();
        let text = &label.single(app.world()).unwrap().0;
        assert!(text.starts_with("Stone Axe Head · "), "{text}");
        assert!(text.contains(&format!("{} left", whole - 1)), "{text}");
    }

    /// Clay names the layer in work and what it misses, in either language.
    #[test]
    fn clay_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = app.world().resource::<ClientContent>().0.clone();
        let pot = |layers, dabs| LiveBlank::pot(&content, layers, dabs);
        let lump = LiveBlank {
            progress: None,
            ..pot(0, &[])
        };
        let mut label = app
            .world_mut()
            .query_filtered::<&Text, With<SelectionText>>();
        for (live, hand, zh, en) in [
            (
                lump,
                "base:clay",
                "黏土坯 · 右键选择形状",
                "Clay Lump · Right click to choose a shape",
            ),
            (
                pot(0, &[]),
                "base:clay",
                "生花盆 · 第 1 层，共 7 层 · 还差 32 格",
                "Raw Flowerpot · Layer 1 of 7 · 32 to add",
            ),
            (
                pot(0, &[(7, 7)]),
                "base:clay",
                "生花盆 · 第 1 层，共 7 层 · 还差 23 格",
                "Raw Flowerpot · Layer 1 of 7 · 23 to add",
            ),
            (
                pot(6, &[]),
                "base:stone",
                "生花盆 · 第 7 层，共 7 层 · 还差 36 格 · 主手拿黏土来捏",
                "Raw Flowerpot · Layer 7 of 7 · 36 to add · Mold with clay in the main hand",
            ),
        ] {
            for (language, expected) in [("zh_cn", zh), ("en_us", en)] {
                let world = app.world_mut();
                let item = content.items.id(hand).unwrap();
                let mut player = world.resource_mut::<ClientInventory>();
                player.inventory.hotbar[0] =
                    ItemStack::fresh(item, 1, &content);
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                world.insert_resource(Aim::Blank {
                    pos: BlockPos(IVec3::ZERO),
                    live,
                });
                app.update();
                assert_eq!(
                    SelectionPanel::words(label.single(app.world()).unwrap()),
                    expected
                );
            }
        }
    }

    /// Every step of firing asks for the next one, in either language.
    #[test]
    fn kiln_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = app.world().resource::<ClientContent>().0.clone();
        let stages = content.kiln.clone().unwrap().stages;
        let cover = |index: usize| KilnStep::Cover(stages[index]);
        let pos = BlockPos(IVec3::ZERO);
        let mut label = app
            .world_mut()
            .query_filtered::<&Text, With<SelectionText>>();
        for (code, step, minutes, zh, en) in [
            (
                "storage-vessel-raw",
                KilnStep::Pit,
                None,
                "生储物罐 · 放进一格深的坑里烧",
                "Raw Storage Vessel · Fire it in a pit one block deep",
            ),
            (
                "flowerpot-raw",
                cover(0),
                None,
                "生花盆 · 盖上 8 份干草",
                "Raw Flowerpot · Cover with 8 dry grass",
            ),
            (
                "kiln-grass",
                cover(1),
                None,
                "坑窑 · 盖上 8 根树枝",
                "Pit Kiln · Cover with 8 sticks",
            ),
            (
                "kiln-sticks",
                cover(2),
                None,
                "坑窑 · 盖上 4 根原木",
                "Pit Kiln · Cover with 4 logs",
            ),
            // Rain leaves a kiln that has burned for a while in this state again.
            (
                "kiln-logs",
                KilnStep::Fire,
                Some(312),
                "坑窑 · 用火把或弓钻点火",
                "Pit Kiln · Light it with a torch or a bow drill",
            ),
            ("kiln-lit", KilnStep::Wait, None, "坑窑", "Pit Kiln"),
            (
                "kiln-lit",
                KilnStep::Wait,
                Some(312),
                "坑窑 · 还要烧 5.2 小时",
                "Pit Kiln · 5.2 h left to burn",
            ),
            (
                "kiln-lit",
                KilnStep::Wait,
                Some(1),
                "坑窑 · 还要烧 0.1 小时",
                "Pit Kiln · 0.1 h left to burn",
            ),
        ] {
            for (language, expected) in [("zh_cn", zh), ("en_us", en)] {
                let world = app.world_mut();
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                let code = format!("base:{code}");
                world.insert_resource(Aim::Kiln {
                    pos,
                    block: content.blocks.id(&code).unwrap(),
                    step,
                    replica: minutes.map(|fuel_minutes| {
                        FirePit::builder()
                            .pos(pos)
                            .fuel_minutes(fuel_minutes)
                            .build()
                    }),
                });
                app.update();
                assert_eq!(
                    SelectionPanel::words(label.single(app.world()).unwrap()),
                    expected
                );
            }
        }
    }

    /// A cutting tells its days, and what is wrong with the place, in either language.
    #[test]
    fn cutting_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = app.world().resource::<ClientContent>().0.clone();
        let block = content.blocks.id("base:strawberry-cutting").unwrap();
        let mut label = app
            .world_mut()
            .query_filtered::<&Text, With<SelectionText>>();
        for (climate, days, zh, en) in [
            (
                Climate::Suitable,
                9,
                "野草莓插条 · 气候合适，约 9 天后长成",
                "Wild Strawberry Cutting · Suits the climate, grows up in about 9 d",
            ),
            (
                Climate::TooCold,
                12,
                "野草莓插条 · 这里太冷，活不了 · 约 12 天后枯死",
                "Wild Strawberry Cutting · Too cold here to survive · Withers in about 12 d",
            ),
            (
                Climate::TooHot,
                1,
                "野草莓插条 · 这里太热，活不了 · 约 1 天后枯死",
                "Wild Strawberry Cutting · Too hot here to survive · Withers in about 1 d",
            ),
            (
                Climate::TooDry,
                3,
                "野草莓插条 · 这里太干，活不了 · 约 3 天后枯死",
                "Wild Strawberry Cutting · Too dry here to survive · Withers in about 3 d",
            ),
        ] {
            for (language, expected) in [("zh_cn", zh), ("en_us", en)] {
                let world = app.world_mut();
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                world.insert_resource(Aim::Cutting {
                    block,
                    climate,
                    days,
                });
                app.update();
                assert_eq!(
                    SelectionPanel::words(label.single(app.world()).unwrap()),
                    expected
                );
            }
        }
    }

    /// Animals show their names, and a carcass or a full pair of arms says what to do.
    #[test]
    fn animal_labels() {
        use voxelith_core::Sex;
        use voxelith_protocol::{AnimalLook, Carrying};
        let mut app = SelectionPanel::selection_app();
        app.update();
        let animals = &app.world().resource::<ClientContent>().0.animals;
        let species = animals.id("base:rabbit").unwrap();
        for (grown, dead, near, expected) in [
            (true, false, true, "兔 · 雌"),
            (false, false, true, "兔 · 幼崽"),
            (true, true, true, "兔 · 尸体 · 拿石刀按住右键屠宰"),
            (true, true, false, "兔 · 尸体"),
        ] {
            let sighted = Sighted::builder()
                .entity(Entity::PLACEHOLDER)
                .species(species)
                .grown(grown)
                .dead(dead)
                .sex(Sex::Female)
                .build();
            app.insert_resource(Aim::Animal { sighted, near });
            app.update();
            assert_eq!(SelectionPanel::shown(&mut app), expected);
        }
        // Whoever keeps animals sees what they lack.
        let animals = &app.world().resource::<ClientContent>().0.animals;
        let species = animals.id("base:cow").unwrap();
        let care = AnimalCare::builder()
            .generation(2)
            .weight(85)
            .fed(true)
            .watered(true)
            .expecting(false)
            .milk(true);
        let fine = care.clone().kept(true).build();
        let poor = AnimalCare::builder()
            .generation(2)
            .weight(85)
            .kept(true)
            .fed(false)
            .watered(false)
            .expecting(true)
            .milk(false)
            .led(true)
            .build();
        let ill = care.clone().kept(true).ill(true);
        let ill = ill.crowded(true).foul(true).build();
        for (care, expected) in [
            (
                ill,
                "牛 · 雌 · 第 2 代 · 肥瘦 85% · 病了，停产 · 圈里太挤，容易生病 · 粪便太多，容易生病 · 可以挤奶",
            ),
            (care.build(), "牛 · 雌"),
            (fine, "牛 · 雌 · 第 2 代 · 肥瘦 85% · 可以挤奶"),
            (
                poor,
                "牛 · 雌 · 第 2 代 · 肥瘦 85% · 饿了 · 没水喝 · 快有小的了 · 牵着",
            ),
        ] {
            let sighted = Sighted::builder()
                .entity(Entity::PLACEHOLDER)
                .species(species)
                .grown(true)
                .dead(false)
                .sex(Sex::Female)
                .care(Some(care))
                .build();
            let near = true;
            app.insert_resource(Aim::Animal { sighted, near });
            app.update();
            assert_eq!(SelectionPanel::shown(&mut app), expected);
        }
        // The line in the water matters more than whatever swims there.
        for (plenty, bites, expected) in [
            (Plenty::Many, false, "鱼很多 · 按住不放，浮漂一沉就松手"),
            (Plenty::None, false, "这里没有鱼"),
            (Plenty::Few, true, "咬钩了，松手！"),
        ] {
            app.insert_resource(OwnLine(Some(Angler {
                float: bevy::math::DVec3::ZERO,
                plenty,
                bites,
            })));
            app.update();
            assert_eq!(SelectionPanel::shown(&mut app), expected);
        }
        app.insert_resource(OwnLine::default());
        let look = AnimalLook {
            species: "base:rabbit".into(),
            sex: Sex::Male,
            grown: true,
        };
        app.insert_resource(Aim::Other);
        app.insert_resource(Arms(Some(Carrying { look, seconds: 7 })));
        app.update();
        assert_eq!(
            SelectionPanel::shown(&mut app),
            "抱着兔 · 7 秒后挣脱 · 按右键放下，对准空陷阱可以关进去"
        );
    }

    /// A hive tells what the bees still lack, and only a wild nest warns of its stings.
    #[test]
    fn hives_tell_what_they_lack() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let blocks = app.world().resource::<ClientContent>().0.blocks.clone();
        let id = |code: &str| blocks.id(&format!("base:{code}")).unwrap();
        let meadow = |flowers, colonies| Some(Meadow { flowers, colonies });
        let bees = "住着蜂的蜂箱";
        for (code, meadow, expected) in [
            ("skep", None, "蜂箱".to_owned()),
            ("skep", meadow(9, 0), "蜂箱 · 8 格内没有蜂群".into()),
            ("skep", meadow(7, 1), "蜂箱 · 花不够：7 / 8".into()),
            ("skep", meadow(8, 1), "蜂箱 · 等蜂住进来，花 8 / 8".into()),
            ("skep-bees", meadow(4, 0), format!("{bees} · 花不够：4 / 5")),
            (
                "skep-bees",
                meadow(6, 0),
                format!("{bees} · 正在攒蜜，花 6 / 5"),
            ),
            ("wild-beehive", None, "野蜂窝 · 拆开得蜜脾，会被蜇".into()),
        ] {
            app.insert_resource(Aim::Hive {
                pos: BlockPos(IVec3::ZERO),
                block: id(code),
                meadow,
            });
            app.update();
            assert_eq!(SelectionPanel::shown(&mut app), expected, "{code}");
        }
    }
}
