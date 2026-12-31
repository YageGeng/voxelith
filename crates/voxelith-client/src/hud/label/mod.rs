//! Tell what the thing under the crosshair needs next.
mod animal;
mod barrel;
mod dome;
mod fire;
mod insight;
mod metal;
mod place;
mod power;
mod retort;
mod smithing;
mod work;

use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, Content};

use crate::{
    ClientInventory, i18n::Locale, interaction::Aim, smithing::Hammering,
};
pub(super) use insight::Insight;

/// Everything that decides how a target is described. Each part of a description stands on
/// its own, so that a long one can break between them.
#[derive(TypedBuilder)]
pub(super) struct Label<'a> {
    content: &'a Content,
    locale: &'a Locale<'a>,
    player: &'a ClientInventory,
    insight: Insight,
    /// How the player uses a hammer.
    hammering: Hammering,
    /// Whether this world lets a label tell where something is.
    places: bool,
}

impl Label<'_> {
    /// Name a block.
    fn block(&self, block: BlockId) -> Option<String> {
        let def = self.content.blocks.def(block)?;
        Some(self.locale.block(def).to_owned())
    }

    /// Describe what needs some work for as long as the crosshair stays on it.
    pub(super) fn target(&self, aim: &Aim) -> Option<Vec<String>> {
        let hint = |block, key| {
            Some(vec![self.block(block)?, self.locale.text(key).to_owned()])
        };
        if let Insight::Shaft(news) = self.insight {
            return self.shaft(aim, &news);
        }
        match *aim {
            Aim::Pit {
                kind, lit, replica, ..
            } => self.hearth(kind, lit, replica),
            Aim::Retort { .. } => self.retort(aim),
            Aim::Dome { .. } => self.dome(aim),
            Aim::Station { block, .. } => self.station(block),
            Aim::Hive { block, .. } => self.hive(block),
            Aim::Kiln { block, step, .. } => self.kiln(block, step),
            Aim::Pile { .. } => self.pile(),
            Aim::Mould { .. } => self.mould(),
            Aim::Barrel { .. } => self.barrel(),
            Aim::Blank { live, .. } => self.blank(live),
            Aim::Anvil { block, stack, .. } => self.anvil(block, stack),
            Aim::Cutting { block, .. } => self.cutting(block),
            Aim::Container { block, .. } => self.container(block),
            Aim::Animal { sighted, near } => self.animal(sighted, near),
            Aim::Wild { name, ripe, .. } => {
                hint(name, if ripe { "wild.ripe" } else { "wild.young" })
            },
            Aim::Bellows { block, flaw, .. } => {
                hint(block, flaw.unwrap_or("bellows.push"))
            },
            Aim::Column(block) => hint(block, "column.use"),
            Aim::Rope(block) => hint(block, "rope.use"),
            Aim::Sign { block, .. } => hint(block, "sign.use"),
            Aim::Trader { block, .. } => hint(block, "trade.use"),
            Aim::Trap { block, .. } => hint(block, "trap.use"),
            _ => self.glowing(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use bevy::prelude::*;
    use voxelith_core::{BlockPos, Hearth};
    use voxelith_protocol::FirePit;

    use super::*;
    use crate::{
        ClientContent,
        hud::selection::{SelectionPanel, SelectionText},
    };

    impl SelectionPanel {
        /// Read the label on the screen.
        pub(crate) fn shown(app: &mut App) -> String {
            let world = app.world_mut();
            let mut label =
                world.query_filtered::<&Text, With<SelectionText>>();
            Self::words(label.single(world).expect("one label"))
        }

        /// Read a label as one line, wherever it breaks.
        pub(in crate::hud) fn words(text: &Text) -> String {
            text.0.replace('\n', Self::SEPARATOR)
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
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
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
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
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
}
