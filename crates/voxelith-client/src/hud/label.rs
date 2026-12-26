//! Tell what the thing under the crosshair needs next.
use voxelith_core::{BlockId, Climate, KilnStep, Work};
use voxelith_protocol::FirePit;

use crate::{
    ClientInventory, blanks::LiveBlank, i18n::ItemNames, interaction::Aim,
};

impl Aim {
    /// Describe what needs some work for as long as the crosshair stays on it.
    pub(super) fn label(
        &self,
        names: &ItemNames<'_>,
        player: &ClientInventory,
    ) -> Option<String> {
        let parts = match *self {
            Self::Pit { replica, .. } => Self::pit(replica, names)?,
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
            Self::Column(block) | Self::Sign { block, .. } => {
                let def = names.content.0.blocks.def(block)?;
                let name = names.locale.block(def).to_owned();
                let key = if matches!(self, Self::Sign { .. }) {
                    "sign.use"
                } else {
                    "column.use"
                };
                vec![name, names.locale.text(key).to_owned()]
            },
            _ => return None,
        };
        Some(parts.join(" · "))
    }

    /// Show the fuel and the food on the rack. Finished food replaces both.
    fn pit(
        replica: Option<FirePit>,
        ItemNames { content, locale }: &ItemNames<'_>,
    ) -> Option<Vec<String>> {
        let mut parts = vec![locale.text("block.base.fire-pit").to_owned()];
        // The title stays bare until the replica arrives.
        let Some(FirePit {
            fuel_minutes, rack, ..
        }) = replica
        else {
            return Some(parts);
        };
        if let Some((stack, _)) = rack
            && content.0.items.def(stack.item)?.cooks_into.is_none()
        {
            parts.push(locale.text("pit.cooked").to_owned());
            return Some(parts);
        }
        if fuel_minutes > 0 {
            parts.push(locale.format("pit.fuel", &Self::hours(fuel_minutes)));
        }
        if let Some((_, percent)) = rack {
            let percent = [("percent", percent.to_string())];
            parts.push(locale.format("pit.cooking", &percent));
        }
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::prelude::*;
    use voxelith_core::{BlockPos, ItemStack};

    use super::*;
    use crate::{
        ClientContent,
        hud::{SelectionPanel, SelectionText},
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
        for (fuel_minutes, rack, expected) in [
            (150, Some((raw, 60)), "火塘 · 燃料 2.5 小时 · 烤制 60%"),
            (150, Some((cooked, 100)), "火塘 · 已烤熟"),
            (0, Some((cooked, 100)), "火塘 · 已烤熟"),
            (60, None, "火塘 · 燃料 1.0 小时"),
            (1, None, "火塘 · 燃料 0.1 小时"),
            (0, None, "火塘"),
        ] {
            app.insert_resource(Aim::Pit {
                pos,
                lit: true,
                replica: Some(FirePit {
                    pos,
                    fuel_minutes,
                    rack,
                }),
            });
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_secs(3));
            app.update();
            assert_eq!(label.single(app.world()).unwrap().0, expected);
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
            assert_eq!(label.single(app.world()).unwrap().0, expected);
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
            assert_eq!(label.single(world).unwrap().0, expected);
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
            assert_eq!(label.single(app.world()).unwrap().0, expected);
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
                assert_eq!(label.single(app.world()).unwrap().0, expected);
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
                    replica: minutes.map(|fuel_minutes| FirePit {
                        pos,
                        fuel_minutes,
                        rack: None,
                    }),
                });
                app.update();
                assert_eq!(label.single(app.world()).unwrap().0, expected);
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
                assert_eq!(label.single(app.world()).unwrap().0, expected);
            }
        }
    }
}
