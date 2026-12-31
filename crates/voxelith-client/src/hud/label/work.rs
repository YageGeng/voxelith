//! Tell what the hands can do at the thing under the crosshair.
use voxelith_core::{BlockId, HeldSlot, Ingredient, ItemId, StoreKind, Work};

use super::{Insight, Label};
use crate::blanks::LiveBlank;

impl Label<'_> {
    /// List what goes in or comes out.
    fn list(&self, items: &[(ItemId, u16)]) -> String {
        let names = items.iter().filter_map(|&(item, count)| {
            let name = self.locale.item(self.content.items.def(item)?);
            Some(format!("{name} ×{count}"))
        });
        names.collect::<Vec<_>>().join(" + ")
    }

    /// Tell what a station waits for, or what it makes of the stack in the main hand.
    pub(super) fn station(&self, block: BlockId) -> Option<Vec<String>> {
        let (content, locale) = (self.content, self.locale);
        let mut parts = vec![self.block(block)?];
        // Of a trough everybody wants to know how long it lasts.
        if let Some(store) = content.stables.stock(block)
            && store.level > 0
            && store.kind.is_trough()
        {
            let portions = f32::from(store.level) * store.portions;
            let portions = [("count", portions.to_string())];
            let key = if store.kind == StoreKind::Water {
                "trough.water"
            } else {
                "trough.feed"
            };
            parts.push(locale.format(key, &portions));
        }
        if content.blocks.is_timed(block) {
            let Insight::Days(days) = self.insight else {
                return None;
            };
            let days = [("days", days.to_string())];
            parts.push(locale.format("station.waits", &days));
            return Some(parts);
        }
        let inventory = &self.player.inventory;
        // A click tries both hands as well, but whatever the main one holds has its own use
        // first, and an empty one takes something out. Some things have none, yet a missing hint does less harm than a wrong one.
        let main = inventory.held(inventory.main_hand());
        let taken = content.processing.find(block, None, &content.items);
        let work = [inventory.main_hand(), HeldSlot::Offhand];
        let work = work.into_iter().find_map(|slot| {
            let held = inventory.held(slot)?;
            let process =
                content.processing.find(block, Some(held), &content.items)?;
            let turn = slot != HeldSlot::Offhand
                || (main.is_none() && taken.is_none())
                || (process.tool.is_some()
                    && process.is_wielded(main, &content.items));
            turn.then_some((process, held, slot))
        });
        if let Some((process, held, slot)) = work
            && let Some(input) = process.input
        {
            let made: Vec<_> =
                process.made_of(Some(held.item), &content.items).collect();
            let args = [
                ("input", self.list(&[(held.item, input.count)])),
                ("made", self.list(&made)),
            ];
            // Filling a bin gives nothing yet.
            parts.push(if made.is_empty() {
                locale.format("station.fill", &args)
            } else {
                locale.format("station.make", &args)
            });
            let other = inventory.held(inventory.other_hand(slot));
            if let Some(Ingredient::Tool(kind, tier)) = process.tool
                && !process.is_wielded(other, &content.items)
            {
                let tool = locale.text(kind.key()).to_owned();
                let args = [("tool", tool), ("tier", tier.to_string())];
                parts.push(locale.format("station.other_hand", &args));
            }
            if let Insight::Tub(tub) = self.insight
                && !process.is_caught(tub, Some(held), content)
            {
                parts.push(locale.text("press.tub").to_owned());
            }
            return Some(parts);
        }
        // Only a hand with nothing for this place wonders what it can take out.
        if let Some(process) = taken {
            let made = [("made", self.list(&process.outputs))];
            parts.push(locale.format("station.take", &made));
            return Some(parts);
        }
        parts.extend(self.wanted(block));
        Some(parts)
    }

    /// So many names fit into one label. The handbook has them all.
    const WANTED: usize = 7;

    /// Name what a station takes. Nothing more goes into a full trough.
    fn wanted(&self, block: BlockId) -> Option<String> {
        let (content, locale) = (self.content, self.locale);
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
                        locale.tag(tag)
                    },
                    Ingredient::Tool(..) => return None,
                })
            })
            .collect();
        wanted.dedup();
        if wanted.is_empty() {
            return None;
        }
        let more = wanted.len() > Self::WANTED;
        wanted.truncate(Self::WANTED);
        let wanted = wanted.join(locale.text("handbook.comma"));
        let key = if more {
            "station.wants_more"
        } else {
            "station.wants"
        };
        Some(locale.format(key, &[("items", wanted)]))
    }

    /// Count the voxels that are left to do, and ask for what the main hand has to hold.
    pub(super) fn blank(&self, live: LiveBlank) -> Option<Vec<String>> {
        let (content, locale) = (self.content, self.locale);
        if live.progress.is_none() {
            let choose = locale.text("knapping.choose");
            return Some(vec![self.block(live.block)?, choose.to_owned()]);
        }
        let (blank, pattern) = live.pattern(content)?;
        let output = content.items.def(blank.output)?;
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
        if !self.player.inventory.can_work(content, pattern.work) {
            parts.push(locale.text(hand).to_owned());
        }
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
        ClientContent, ClientInventory,
        hud::selection::{SelectionPanel, SelectionText},
        interaction::Aim,
    };

    /// A place to work at tells what it wants, what comes out, or how long it still takes.
    #[test]
    fn station_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
        let pos = BlockPos(IVec3::ZERO);
        for (block, held, days, zh, en) in [
            (
                "quern",
                None,
                None,
                "石磨 · 手拿鹿角、骨头、水泥熟料、玉米、谷粒、石灰石块、贝壳等来用",
                "Quern · Use it with Antler, Bone, Cement Clinker, Corn, Grain, Limestone Chunk, Seashells and more",
            ),
            (
                "quern",
                Some("grain"),
                None,
                "石磨 · 按住右键：谷粒 ×2 → 面粉 ×2",
                "Quern · Hold the right mouse button: Grain ×2 → Flour ×2",
            ),
            (
                "crushing-stone",
                None,
                None,
                "砸矿台 · 手拿铝土矿块、矿块、钛铁矿块、橄榄石块、石英碎片来用",
                "Crushing Stone · Use it with Bauxite Chunk, Ore chunks, Ilmenite Chunk, Olivine Chunk, Quartz Shard",
            ),
            (
                "crushing-stone",
                Some("chunk-gold-rich"),
                None,
                "砸矿台 · 按住右键：自然金矿块（富） ×1 → 金粒 ×3 · 另一只手拿 2 级以上的锤",
                "Crushing Stone · Hold the right mouse button: Rich Native Gold ×1 → Gold Nugget ×3 · Hold a tier 2 or better tool in the other hand: Hammer",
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
            world.insert_resource(Aim::Station { pos, block });
            world.insert_resource(days.map_or(Insight::None, Insight::Days));
            for (language, expected) in [("zh_cn", zh), ("en_us", en)] {
                let world = app.world_mut();
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                app.update();
                assert_eq!(SelectionPanel::shown(&mut app), expected);
            }
        }
    }

    /// Ore can be in either hand, as long as the hammer is in the other one.
    #[test]
    fn either_hand_brings_the_ore() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
        let stack = |code: &str| {
            let item = content.items.id(&format!("base:{code}")).unwrap();
            ItemStack::fresh(item, 1, &content)
        };
        let block = content.blocks.id("base:crushing-stone").unwrap();
        let [ore, hammer] = ["chunk-gold-rich", "copper-hammer"].map(stack);
        for (main, off) in [(ore, hammer), (hammer, ore)] {
            let world = app.world_mut();
            let mut player = world.resource_mut::<ClientInventory>();
            player.inventory.hotbar[0] = main;
            player.inventory.offhand = off;
            let pos = BlockPos(IVec3::ZERO);
            world.insert_resource(Aim::Station { pos, block });
            app.update();
            assert_eq!(
                SelectionPanel::shown(&mut app),
                "砸矿台 · 按住右键：自然金矿块（富） ×1 → 金粒 ×3"
            );
        }
    }

    /// A click puts the planks down instead of grinding the grain in the other hand, so the
    /// label does not promise any flour.
    #[test]
    fn the_main_hand_comes_first() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
        let stack = |code: &str| {
            let item = content.items.id(&format!("base:{code}")).unwrap();
            ItemStack::fresh(item, 2, &content)
        };
        let block = content.blocks.id("base:quern").unwrap();
        let grinds = "石磨 · 按住右键：谷粒 ×2 → 面粉 ×2";
        let wants =
            "石磨 · 手拿鹿角、骨头、水泥熟料、玉米、谷粒、石灰石块、贝壳等来用";
        for (main, expected) in [(None, grinds), (stack("planks"), wants)] {
            let world = app.world_mut();
            let mut player = world.resource_mut::<ClientInventory>();
            player.inventory.hotbar[0] = main;
            player.inventory.offhand = stack("grain");
            let pos = BlockPos(IVec3::ZERO);
            world.insert_resource(Aim::Station { pos, block });
            app.update();
            assert_eq!(SelectionPanel::shown(&mut app), expected);
        }
    }

    /// A blank asks for a shape, then counts down and names a missing hammerstone.
    #[test]
    fn blank_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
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
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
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
}
