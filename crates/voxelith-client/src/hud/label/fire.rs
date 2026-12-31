//! Tell what burns or cooks under the crosshair, and for how long.
use voxelith_core::{BlockId, Hearth, KilnStep, PitTop, Rack, Translations};
use voxelith_protocol::FirePit;

use super::{Insight, Label};
use crate::fires::PotNews;

impl Label<'_> {
    /// Round game minutes up to a tenth of an hour, so a live fire never shows zero.
    pub(super) fn hours(minutes: u16) -> [(&'static str, String); 1] {
        let hours = (f32::from(minutes) / 6.).ceil() / 10.;
        [("hours", format!("{hours:.1}"))]
    }

    /// Show the fuel and the food over the fire. Finished food replaces both.
    pub(super) fn hearth(
        &self,
        kind: Hearth,
        lit: bool,
        replica: Option<FirePit>,
    ) -> Option<Vec<String>> {
        let locale = self.locale;
        // Both forms go by the name of the cold one, since the rest tells what burns.
        let [cold, _] = self.content.fire.as_ref()?.looks(kind)?;
        let mut parts = vec![self.block(cold)?];
        // The title stays bare until the replica arrives.
        let Some(pit) = replica else {
            return Some(parts);
        };
        if kind == Hearth::Forge {
            parts.extend(self.forge(lit, &pit)?);
            return Some(parts);
        }
        if kind == Hearth::Bloomery {
            parts.extend(self.bloomery(lit, &pit)?);
            return Some(parts);
        }
        if let Some(warning) = self.too_cold(kind) {
            parts.push(warning);
            return Some(parts);
        }
        if let Some(PitTop::Rack(Rack { stack, .. })) = pit.top {
            let def = self.content.items.def(stack.item)?;
            if kind.product(def).is_none() {
                // Food can also rot in there, and then nobody should call it done.
                parts.push(if def.food.is_some() {
                    locale.text("pit.cooked").to_owned()
                } else {
                    locale.stack(&stack, self.content)?
                });
                return Some(parts);
            }
        }
        let pot = match &pit.top {
            Some(PitTop::Pot(pot)) => Some(PotNews::from((pot, self.content))),
            _ => None,
        };
        let done = matches!(pot, Some(PotNews::Ready { .. } | PotNews::Empty));
        if !done {
            parts.extend(self.heat(&pit, lit));
        }
        match pit.top {
            Some(PitTop::Rack(rack)) => {
                let percent = rack.percent(kind, self.content);
                let percent = [("percent", percent.to_string())];
                parts.push(locale.format("pit.cooking", &percent));
            },
            Some(PitTop::Pot(_)) => parts.extend(self.pot(pot?, lit)?),
            None if !lit && pit.ash > 0 => {
                let count = [("count", pit.ash.to_string())];
                parts.push(locale.format("pit.ash", &count));
            },
            None => {},
        }
        Some(parts)
    }

    /// Tell how long the fire lasts, and how far an oven has got.
    fn heat(&self, pit: &FirePit, lit: bool) -> Vec<String> {
        let locale = self.locale;
        let mut parts = Vec::new();
        if pit.fuel_minutes > 0 {
            let hours = Self::hours(pit.fuel_minutes);
            parts.push(locale.format("pit.fuel", &hours));
        }
        if let Some(heat) = pit.heat.filter(|_| lit) {
            let percent = [("percent", heat.to_string())];
            parts.push(if heat < 100 {
                locale.format("oven.heating", &percent)
            } else {
                locale.text("oven.hot").to_owned()
            });
        }
        parts
    }

    /// Tell what is in a pot, how far that is, and what is left to do.
    fn pot(&self, news: PotNews, lit: bool) -> Option<Vec<String>> {
        let locale = self.locale;
        let percent = |key, percent: f64| {
            locale.format(key, &[("percent", format!("{percent:.0}"))])
        };
        let mut parts = match news {
            // The open pot tells what to do about it.
            PotNews::Empty => {
                return Some(vec![locale.text("pot.empty").to_owned()]);
            },
            PotNews::Ready { stack, dry } => {
                let count = [("count", stack.count.to_string())];
                let key = if dry { "pot.pieces" } else { "pot.left" };
                let name = locale.stack(&stack, self.content)?;
                vec![name, locale.format(key, &count)]
            },
            PotNews::Cooking {
                meal,
                cooked,
                hours,
            } => {
                let done = (cooked / hours * 100.).floor();
                let name = locale.stack(&meal, self.content)?;
                vec![name, percent("pot.cooking", done)]
            },
            PotNews::Reducing(done) => {
                vec![percent("pot.reducing", done * 100.)]
            },
            PotNews::Wrong(_) => Vec::new(),
        };
        parts.extend(news.hint(lit, locale).map(str::to_owned));
        Some(parts)
    }

    /// Tell what a raw piece or a kiln needs next, or how long it still burns.
    pub(super) fn kiln(
        &self,
        block: BlockId,
        step: KilnStep,
    ) -> Option<Vec<String>> {
        let locale = self.locale;
        let mut parts = vec![self.block(block)?];
        match step {
            KilnStep::Pit => parts.push(locale.text("kiln.pit").to_owned()),
            KilnStep::Cover(stage) => {
                // Only the pack knows the words to count its material with.
                let code = &self.content.blocks.def(stage.block)?.code;
                let key = Translations::key("kiln", code);
                let count = [("count", stage.count.to_string())];
                parts.push(locale.format(&key, &count));
            },
            KilnStep::Fire => parts.push(locale.text("kiln.light").to_owned()),
            KilnStep::Dome(0) => {
                parts.push(locale.text("kiln.housed").to_owned());
            },
            KilnStep::Dome(needs) => {
                let degrees = [("degrees", needs.to_string())];
                parts.push(locale.format("kiln.dome", &degrees));
            },
            // The title stays bare until the replica arrives.
            KilnStep::Wait => {
                if let Insight::Fire(fire) = self.insight {
                    let hours = Self::hours(fire.fuel_minutes);
                    parts.push(locale.format("kiln.left", &hours));
                }
            },
        }
        Some(parts)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use std::time::Duration;

    use bevy::prelude::*;
    use voxelith_core::{BlockPos, ItemStack, Pot};

    use super::*;
    use crate::{
        ClientContent,
        hud::selection::{SelectionPanel, SelectionText},
        interaction::Aim,
    };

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
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
        let raw = |slots: [(&str, u16); 4], cooked_hours| Pot::Raw {
            slots: slots.map(|(code, count)| {
                let item = content.items.id(&format!("base:{code}"))?;
                ItemStack::fresh(item, count, &content)
            }),
            cooked_hours: Some(cooked_hours),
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
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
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

    /// Every step of firing asks for the next one, in either language.
    #[test]
    fn kiln_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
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
                });
                world.insert_resource(minutes.map_or(
                    Insight::None,
                    |fuel_minutes| {
                        let fire = FirePit::builder()
                            .pos(pos)
                            .fuel_minutes(fuel_minutes)
                            .build();
                        Insight::Fire(fire)
                    },
                ));
                app.update();
                assert_eq!(
                    SelectionPanel::words(label.single(app.world()).unwrap()),
                    expected
                );
            }
        }
    }
}
