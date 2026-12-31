//! Tell what is in a barrel, what comes of it, and what is missing for that.
use typed_builder::TypedBuilder;
use voxelith_core::{Barrel, BarrelStop, BlockId, Content, ItemId};

use super::{Insight, Label, retort::Dip};

/// What there is to know about the barrel under the crosshair.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub(in crate::hud) struct BarrelNews {
    pub(super) block: BlockId,
    pub(super) barrel: Barrel,
    /// The tenths of an hour for which the lid has to stay on.
    #[builder(default)]
    pub(super) tenths: Option<u32>,
    /// What the steel in the hand would get out of the water in there.
    #[builder(default)]
    pub(super) dip: Option<Dip>,
}

impl Label<'_> {
    /// From so many hours on a time reads better in days.
    const DAYS: f64 = 48.;

    /// Write a time in hours or in days.
    pub(super) fn span(&self, hours: f64) -> String {
        let short = |time: f64| {
            let tenths = (time * 10.).ceil() / 10.;
            tenths.to_string()
        };
        if hours >= Self::DAYS {
            let days = short(hours / voxelith_core::HOURS_PER_DAY);
            self.locale.format("barrel.days", &[("days", days)])
        } else {
            let hours = short(hours);
            self.locale.format("barrel.hours", &[("hours", hours)])
        }
    }

    /// Name some of an item, or so many liters of a liquid.
    fn amount(&self, item: ItemId, count: u16) -> Option<String> {
        let items = &self.content.items;
        let name = self.locale.item(items.def(item)?).to_owned();
        let args = [("name", name), ("count", count.to_string())];
        let key = if items.is_liquid(item) {
            "barrel.liters"
        } else {
            "barrel.pieces"
        };
        Some(self.locale.format(key, &args))
    }

    /// Name the text about a liquid that stands there by itself.
    fn idle(&self, liquid: ItemId) -> &'static str {
        let Content {
            liquids,
            steeping,
            items,
            ..
        } = self.content;
        let drunk = |full| {
            let def = items.def(full);
            def.is_some_and(|def| def.edible().is_some())
        };
        if steeping.all().iter().any(|it| it.liquid.0 == liquid) {
            "barrel.wants"
        } else if liquids.holding(liquid).any(|it| drunk(it.full)) {
            "barrel.drink"
        } else {
            "barrel.waste"
        }
    }

    /// Describe a barrel, from the first bucket to the finished piece.
    pub(super) fn barrel(&self) -> Option<Vec<String>> {
        let Insight::Barrel(BarrelNews {
            block,
            barrel,
            tenths,
            dip,
        }) = self.insight
        else {
            return None;
        };
        let locale = self.locale;
        let mut parts = vec![self.block(block)?];
        // Whoever comes with glowing steel wants to know nothing else.
        let bags = &self.player.inventory;
        if let Some((dip, held)) = dip.zip(bags.held(bags.main_hand())) {
            parts.extend(self.dip(held, dip));
            return Some(parts);
        }
        if barrel.is_empty() {
            parts.push(locale.text("barrel.empty").to_owned());
            return Some(parts);
        }
        if let Some(liquid) = barrel.liquid {
            let holds = self.content.blocks.def(block)?.barrel()?;
            let name = self.content.items.def(liquid.item)?;
            let args = [
                ("liquid", locale.item(name).to_owned()),
                ("count", liquid.count.to_string()),
                ("most", holds.to_string()),
            ];
            parts.push(locale.format("barrel.holds", &args));
        }
        if let Some(goods) = barrel.goods {
            parts.push(self.amount(goods.item, goods.count)?);
        }
        let brew = barrel.brew(self.content);
        let made = brew.map(|brew| brew.output());
        let made = made.map(|(item, count)| self.amount(item, count));
        if let Some(tenths) = tenths {
            let made = made.ok().flatten();
            parts.push(match made {
                Some(made) if tenths == 0 => {
                    locale.format("barrel.done", &[("made", made)])
                },
                Some(made) => {
                    let left = self.span(f64::from(tenths) / 10.);
                    let args = [("made", made), ("time", left)];
                    locale.format("barrel.left", &args)
                },
                None => locale.text("barrel.open").to_owned(),
            });
            if tenths > 0 {
                parts.push(locale.text("barrel.early").to_owned());
            }
            return Some(parts);
        }
        let count = |key: &str, count: u16| {
            locale.format(key, &[("count", count.to_string())])
        };
        parts.push(match brew {
            Ok(brew) => {
                let time = self.span(brew.steep.hours.into());
                let args = [("made", made.ok()??), ("time", time)];
                locale.format("barrel.seal", &args)
            },
            Err(BarrelStop::Few(missing)) => count("barrel.lacks", missing),
            Err(BarrelStop::Thin(missing)) => count("barrel.pour", missing),
            Err(BarrelStop::Uneven(each)) => count("barrel.each", each),
            // Plain water waits for something to go in, and wine for a bowl.
            Err(BarrelStop::Useless) if barrel.goods.is_none() => {
                locale.text(self.idle(barrel.liquid?.item)).to_owned()
            },
            // Whatever has just come out of the liquid is good for nothing else in it.
            Err(BarrelStop::Useless) => locale.text("barrel.take").to_owned(),
            // It is done with the last drop, or waits for the first one.
            Err(BarrelStop::Dry) => locale.text("barrel.drained").to_owned(),
            Err(stop) => locale.text(stop.key()).to_owned(),
        });
        Some(parts)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use bevy::prelude::*;
    use voxelith_core::{BlockPos, ItemStack};

    use super::*;
    use crate::{
        ClientContent,
        hud::selection::{SelectionPanel, SelectionText},
        interaction::Aim,
    };

    /// A label tells everything that somebody has to know for the next step.
    #[test]
    fn barrel_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
        let block = content.blocks.id("base:barrel").unwrap();
        let pos = BlockPos(IVec3::ZERO);
        app.insert_resource(Aim::Barrel { pos, block });
        let stack = |code: &str, count| {
            let id = content.items.id(&format!("base:{code}")).expect(code);
            ItemStack::fresh(id, count, &content)
        };
        let barrel = |liquid, goods| {
            Barrel::builder().liquid(liquid).goods(goods).build()
        };
        let hides = |liters| {
            barrel(stack("liquid-lime-water", liters), stack("raw-hide", 20))
        };
        for (barrel, tenths, zh, en) in [
            (
                Barrel::default(),
                None,
                "木桶 · 空的，倒进液体",
                "Barrel · Empty, pour something in",
            ),
            (
                barrel(stack("liquid-water", 20), None),
                None,
                "木桶 · 淡水 20 / 50 升 · 放进要泡的东西",
                "Barrel · Fresh Water 20 / 50 liters · Put something in to soak",
            ),
            (
                barrel(stack("liquid-mead", 9), None),
                None,
                "木桶 · 蜜酒 9 / 50 升 · 用碗打出来喝",
                "Barrel · Mead 9 / 50 liters · Fill a bowl to drink it",
            ),
            (
                barrel(stack("liquid-sour-milk", 9), None),
                None,
                "木桶 · 酸奶水 9 / 50 升 · 没有用了，拆掉木桶倒掉",
                "Barrel · Sour Milk 9 / 50 liters · Good for nothing, break the barrel to get rid of it",
            ),
            (
                hides(40),
                None,
                "木桶 · 石灰水 40 / 50 升 · 生皮 ×20 · 潜行空手右键封桶：20 小时出泡软的皮 ×20",
                "Barrel · Limewater 40 / 50 liters · Raw Hide ×20 · Sneak and right click with an empty hand to close it: Soaked Hide ×20 in 20 h",
            ),
            (
                hides(30),
                None,
                "木桶 · 石灰水 30 / 50 升 · 生皮 ×20 · 还差 10 升",
                "Barrel · Limewater 30 / 50 liters · Raw Hide ×20 · 10 more liters needed",
            ),
            (
                barrel(stack("liquid-lime-water", 6), stack("soaked-hide", 7)),
                None,
                "木桶 · 石灰水 6 / 50 升 · 泡软的皮 ×7 · 空手右键取出来",
                "Barrel · Limewater 6 / 50 liters · Soaked Hide ×7 · Right click with an empty hand to take it out",
            ),
            (
                barrel(None, stack("soaked-hide", 7)),
                None,
                "木桶 · 泡软的皮 ×7 · 空手右键取出来，或者倒进液体",
                "Barrel · Soaked Hide ×7 · Right click with an empty hand to take it out, or pour a liquid in",
            ),
            (
                hides(40),
                Some(35),
                "木桶 · 石灰水 40 / 50 升 · 生皮 ×20 · 封着，3.5 小时后出泡软的皮 ×20 · 潜行空手右键提前打开，时间白费",
                "Barrel · Limewater 40 / 50 liters · Raw Hide ×20 · Closed, Soaked Hide ×20 in 3.5 h · Sneak and right click with an empty hand to open it early and lose the time",
            ),
            (
                hides(40),
                Some(0),
                "木桶 · 石灰水 40 / 50 升 · 生皮 ×20 · 泡软的皮 ×20 好了，空手右键打开",
                "Barrel · Limewater 40 / 50 liters · Raw Hide ×20 · Soaked Hide ×20 done, right click with an empty hand to open",
            ),
            (
                barrel(stack("liquid-water", 50), stack("honey", 25)),
                Some(1000),
                "木桶 · 淡水 50 / 50 升 · 蜂蜜 ×25 · 封着，4.2 天后出蜜酒 50 升 · 潜行空手右键提前打开，时间白费",
                "Barrel · Fresh Water 50 / 50 liters · Honey ×25 · Closed, Mead 50 liters in 4.2 days · Sneak and right click with an empty hand to open it early and lose the time",
            ),
        ] {
            let news = BarrelNews::builder().block(block).barrel(barrel);
            let news = news.tenths(tenths).build();
            app.insert_resource(Insight::Barrel(news));
            for (language, expected) in [("zh_cn", zh), ("en_us", en)] {
                let world = app.world_mut();
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                app.update();
                let world = app.world_mut();
                let mut label =
                    world.query_filtered::<&Text, With<SelectionText>>();
                let text = SelectionPanel::words(label.single(world).unwrap());
                assert_eq!(text, expected);
            }
        }
    }
}
