//! Tell what the metal on an anvil still needs.
use voxelith_core::{
    AnvilStop, AnvilView, BlockId, HammerMode, ItemStack, MendStop, Workpiece,
};

use super::{Insight, Label};

impl Label<'_> {
    /// Ask for metal on an empty anvil, or tell what to do with the piece on it.
    pub(super) fn anvil(
        &self,
        block: BlockId,
        stack: Option<ItemStack>,
    ) -> Option<Vec<String>> {
        let (content, locale) = (self.content, self.locale);
        let text = |key| locale.text(key).to_owned();
        let anvil = content.anvil(block, stack)?;
        let (piece, stack) = match (anvil.piece(), stack) {
            (Ok(piece), Some(stack)) => (piece, stack),
            (Err(stop), Some(_)) => {
                return Some(vec![self.block(block)?, text(stop.key())]);
            },
            (_, None) => {
                let hint = self.mending(&anvil);
                let hint = hint.unwrap_or_else(|| text(AnvilStop::Empty.key()));
                return Some(vec![self.block(block)?, hint]);
            },
        };
        let Some((shape, billet)) = piece.shape else {
            let name = locale.stack(&stack, content)?;
            let mut parts = vec![name, text(AnvilStop::Shape.key())];
            parts.extend(self.heat_of_metal(&piece));
            return Some(parts);
        };
        let output = content.items.def(shape.output)?;
        let mut parts = vec![locale.item(output).to_owned()];
        let (missing, extra) = shape.left(&billet.bar);
        let extra = if shape.refines {
            ("smithing.slag", extra)
        } else {
            ("smithing.extra", extra)
        };
        let wants = ("smithing.wants", shape.wants(&billet).into());
        for (key, count) in [("smithing.missing", missing), extra, wants] {
            if count > 0 {
                parts.push(locale.format(key, &[("count", count.to_string())]));
            }
        }
        if anvil.in_work(&self.player.inventory).is_ok() {
            let mode = text(self.hammering.key());
            parts.push(if self.hammering.mode == HammerMode::Push {
                let side =
                    [("side", text(self.hammering.side())), ("mode", mode)];
                locale.format("hammer.way", &side)
            } else {
                mode
            });
        } else {
            let tier = piece.metal.anvil;
            let key = AnvilStop::Hammer(tier).key();
            parts.push(locale.format(key, &[("tier", tier.to_string())]));
        }
        parts.extend(self.heat_of_metal(&piece));
        Some(parts)
    }

    /// Tell what it takes to repair the worn thing in the main hand, and what is left of it
    /// afterwards.
    fn mending(&self, anvil: &AnvilView<'_>) -> Option<String> {
        let (content, locale) = (self.content, self.locale);
        let bags = &self.player.inventory;
        let held = bags.held(bags.main_hand())?;
        let def = content.items.def(held.item)?;
        // Nobody asks about something new.
        held.durability
            .filter(|&left| Some(left) < held.lasts(def))?;
        let stop = bags.mending((anvil.tier, false), content)?;
        if let Err(stop @ (MendStop::Soft | MendStop::Whole)) = stop {
            return Some(locale.text(stop.key()).to_owned());
        }
        let (bits, count) = def.patch()?;
        let args = [
            ("count", count.to_string()),
            ("bits", locale.item(content.items.def(bits)?).to_owned()),
            ("uses", held.mended(content)?.durability?.to_string()),
        ];
        Some(locale.format("mend.use", &args))
    }

    /// Tell how hot the metal is, and how long that lasts or what to do about it.
    fn heat_of_metal(&self, piece: &Workpiece<'_>) -> Option<String> {
        // The title stays bare until the insight has caught up.
        let Insight::Heat { degrees, seconds } = self.insight else {
            return None;
        };
        let args = [
            ("degrees", degrees.to_string()),
            ("seconds", seconds.to_string()),
            ("forges", piece.metal.forges().to_string()),
        ];
        let key = if seconds > 0 {
            "smithing.hot"
        } else {
            AnvilStop::Cold.key()
        };
        Some(self.locale.format(key, &args))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use bevy::prelude::*;
    use voxelith_core::{BlockPos, Load, Smithing};

    use super::*;
    use crate::{
        ClientContent, ClientInventory, hud::selection::SelectionPanel,
        interaction::Aim, smithing::Hammering,
    };

    /// The label tells what is missing at every step, and what to do about it.
    #[test]
    fn anvil_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
        let id =
            |code: &str| content.items.id(&format!("base:{code}")).unwrap();
        let stack = |code| ItemStack::fresh(id(code), 1, &content).expect(code);
        let block = content.blocks.id("base:copper-anvil").unwrap();
        let ingot = stack("copper-ingot");
        let shape = content.smithing.get(ingot.item, id("copper-saw-blade"));
        let start = shape.map(Smithing::start).unwrap();
        let saw = ItemStack {
            load: Some(Load::Billet(start)),
            ..stack("copper-billet")
        };
        let hammer = stack("copper-hammer");
        let hot = Insight::Heat {
            degrees: 980,
            seconds: 88,
        };
        let cold = Insight::Heat {
            degrees: 530,
            seconds: 0,
        };
        let mut turned = Hammering::default();
        turned.mode = HammerMode::Push;
        turned.turn();
        for (metal, held, insight, hammering, zh, en) in [
            (
                None,
                hammer,
                Insight::None,
                Hammering::default(),
                "铜砧 · 主手拿烧热的锭，右键放上去",
                "Copper Anvil · Right click with a hot ingot in the main hand",
            ),
            (
                Some(ingot),
                hammer,
                hot,
                Hammering::default(),
                "铜锭 · 右键选择形状 · 980°C，还能打 88 秒",
                "Copper Ingot · Right click to choose a shape · 980°C, soft for 88 s",
            ),
            (
                Some(saw),
                hammer,
                hot,
                Hammering::default(),
                "铜锯条 · 还缺 16 格 · 多 8 格 · 重击 · 980°C，还能打 88 秒",
                "Copper Saw Blade · 16 missing · 8 too many · Flatten · 980°C, soft for 88 s",
            ),
            (
                Some(saw),
                hammer,
                hot,
                turned,
                "铜锯条 · 还缺 16 格 · 多 8 格 · 推料：往右 · 980°C，还能打 88 秒",
                "Copper Saw Blade · 16 missing · 8 too many · Push to the right · 980°C, soft for 88 s",
            ),
            (
                Some(saw),
                stack("stone-hammer"),
                cold,
                Hammering::default(),
                "铜锯条 · 还缺 16 格 · 多 8 格 · 主手拿 2 级以上的锤子 · 530°C，542°C 以上才打得动，回炉再烧",
                "Copper Saw Blade · 16 missing · 8 too many · Use a hammer of tier 2 or higher in the main hand · 530°C, too hard below 542°C, heat it again",
            ),
            (
                Some(stack("stick")),
                hammer,
                Insight::None,
                Hammering::default(),
                "铜砧 · 空手右键取下",
                "Copper Anvil · Right click with an empty hand to take it",
            ),
        ] {
            for (language, expected) in [("zh_cn", zh), ("en_us", en)] {
                let world = app.world_mut();
                let mut player = world.resource_mut::<ClientInventory>();
                player.inventory.hotbar[0] = Some(held);
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                world.insert_resource(insight);
                world.insert_resource(hammering);
                world.insert_resource(Aim::Anvil {
                    pos: BlockPos(IVec3::ZERO),
                    block,
                    stack: metal,
                });
                app.update();
                assert_eq!(SelectionPanel::shown(&mut app), expected);
            }
        }
    }
}
