//! The label above the hotbar: the chosen slot, or what the crosshair is on.
use bevy::prelude::*;
use voxelith_core::ItemId;

use super::{
    Notice,
    label::{Insight, Label},
};
use crate::{
    ClientInventory,
    animals::Arms,
    fishing::OwnLine,
    i18n::ItemNames,
    interaction::Aim,
    map::Chart,
    smithing::Hammering,
    ui::{Slot, UiFont, palette},
};

/// Everything that the bottom label tells about besides the chosen slot.
type News<'w> = (
    Res<'w, Aim>,
    Res<'w, Insight>,
    Res<'w, Arms>,
    Res<'w, Notice>,
    Res<'w, OwnLine>,
    Res<'w, Chart>,
    Res<'w, Hammering>,
);

/// Marker and visibility timer for the bottom block-name label.
#[derive(Component)]
pub(crate) struct SelectionPanel {
    timer: Timer,
    // A slot may change item without a digit or wheel event.
    last: Option<(u8, ItemId)>,
    // The notice and the slot behind the text, once there is one.
    shown: Option<(Option<&'static str>, Option<u8>)>,
}

#[derive(Component)]
pub(crate) struct SelectionText;

impl SelectionPanel {
    /// Duration in seconds that the block-name label stays visible.
    const VISIBLE_SECONDS: f32 = 2.0;
    const FONT: f32 = 20.;
    const PADDING: f32 = 16.;
    /// What stands between the parts of a label.
    pub(super) const SEPARATOR: &str = " · ";

    /// Limit the width for a row of this many slots, so that long instructions break before
    /// they reach a hint in the corner.
    fn width(count: u8) -> f32 {
        Slot::span(count) + 24.
    }

    /// Break a label that is too long for a line, but only between its parts.
    ///
    /// A part that is too long on its own still breaks wherever the text allows it.
    fn fold(parts: &[String], width: f32) -> String {
        // Chinese letters fill a square. The others stay below these shares on average.
        let measure = |text: &str| {
            let widths = text.chars().map(|c| match c {
                ' ' => 0.25,
                c if c.is_ascii() => 0.58,
                _ => 1.,
            });
            widths.sum::<f32>() * Self::FONT
        };
        let mut folded = String::new();
        let mut used = 0.;
        for part in parts {
            let size = measure(part);
            let joined = used + measure(Self::SEPARATOR) + size;
            if folded.is_empty() {
                used = size;
            } else if joined > width {
                folded.push('\n');
                used = size;
            } else {
                folded.push_str(Self::SEPARATOR);
                used = joined;
            }
            folded.push_str(part);
        }
        folded
    }

    /// Lay out the label, which starts without any text.
    pub(super) fn bundle(font: &UiFont, count: u8) -> impl Bundle + use<> {
        (
            Self {
                last: None,
                shown: None,
                timer: Timer::from_seconds(
                    Self::VISIBLE_SECONDS,
                    TimerMode::Once,
                ),
            },
            Node {
                padding: UiRect::axes(px(Self::PADDING), px(9)),
                max_width: px(Self::width(count)),
                ..default()
            },
            BackgroundColor(palette::HUD.with_alpha(0.8)),
            Visibility::Visible,
            children![(
                SelectionText,
                Text::default(),
                // The same label now displays Chinese pit details.
                font.at(Self::FONT),
                TextLayout::justify(Justify::Center)
            )],
        )
    }

    /// Let what the crosshair is on override the slot label without extending its timeout.
    pub(super) fn update(
        time: Res<'_, Time>,
        player: Res<'_, ClientInventory>,
        (aim, insight, arms, notice, line, chart, hammering): News<'_>,
        names: ItemNames<'_>,
        mut text: Single<'_, '_, &mut Text, With<SelectionText>>,
        panel: Single<'_, '_, (&mut Self, &mut Visibility)>,
    ) {
        let (mut panel, mut visibility) = panel.into_inner();
        let bar = &player.inventory;
        // The transient selection label still follows the active hotbar slot.
        let selected = bar
            .held(bar.main_hand())
            .map(|stack| (bar.selected, stack.item));
        if panel.last != selected {
            panel.last = selected;
            panel.timer.reset();
        } else if !panel.timer.is_finished() {
            panel.timer.tick(time.delta());
        }
        let slot = selected.filter(|_| !panel.timer.is_finished());
        let source = (notice.key(), slot.map(|(slot, _)| slot));
        // The words for a pot take a look at its whole recipe.
        if panel.shown == Some(source)
            && !aim.is_changed()
            && !insight.is_changed()
            && !arms.is_changed()
            && !line.is_changed()
            && !hammering.is_changed()
            && !player.is_changed()
            && !names.locale.is_changed()
        {
            return;
        }
        panel.shown = Some(source);
        let (notice, slot) = source;
        // Nothing under the crosshair is as urgent as the reason for a lost bed.
        let locale = &names.locale;
        let words = Label::builder()
            .content(&names.content.0)
            .locale(locale)
            .player(&player)
            .insight(*insight)
            .hammering(*hammering)
            .places(chart.tells_places())
            .build();
        let label = notice
            .map(|key| vec![locale.text(key).to_owned()])
            .or_else(|| words.arms(&arms))
            .or_else(|| line.words(locale, &names.content.0))
            .or_else(|| words.target(&aim))
            .or_else(|| {
                let held = bar.held(bar.main_hand())?;
                let name = locale.stack(held, &names.content.0)?;
                Some(vec![format!("[{}]  {name}", (slot? + 1) % 10)])
            });
        visibility.set_if_neq(if label.is_some() {
            Visibility::Visible
        } else {
            Visibility::Hidden
        });
        if let Some(label) = label {
            let width =
                Self::width(bar.hotbar.len() as u8) - 2. * Self::PADDING;
            text.set_if_neq(Text(Self::fold(&label, width)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Hud;
    use super::*;
    use crate::{ClientContent, ClientState, tests::Harness};
    use std::time::Duration;
    use voxelith_core::{ItemStack, MapRule};

    /// A long label breaks between its parts, and leaves each of them in one piece.
    #[test]
    fn long_labels_break_between_parts() {
        let width = SelectionPanel::width(10) - 2. * SelectionPanel::PADDING;
        for (label, folded) in [
            (
                "火塘 · 燃料 2.9 小时 · 胡萝卜谷物粥 · 炖煮 3%",
                "火塘 · 燃料 2.9 小时 · 胡萝卜谷物粥\n炖煮 3%",
            ),
            (
                "Fire Pit · Fuel 2.9 h · Carrot and Grain Porridge · Cooking 3%",
                "Fire Pit · Fuel 2.9 h\nCarrot and Grain Porridge · Cooking 3%",
            ),
            (
                "Fire Pit · Fuel 1.0 h · Cooking 60%",
                "Fire Pit · Fuel 1.0 h · Cooking 60%",
            ),
            // One long part gets lines of its own.
            (
                "Scaffold · Right click to build higher, break the lowest to \
                 reclaim all · 10",
                "Scaffold\nRight click to build higher, break the lowest to \
                 reclaim all\n10",
            ),
            ("[1]  花岗岩", "[1]  花岗岩"),
        ] {
            let parts = label.split(SelectionPanel::SEPARATOR);
            let parts: Vec<_> = parts.map(str::to_owned).collect();
            assert_eq!(SelectionPanel::fold(&parts, width), folded);
        }
    }

    impl SelectionPanel {
        /// Populate the first and last slots to exercise ten-slot wraparound.
        pub(in crate::hud) fn selection_app() -> App {
            let content = crate::tests::Harness::pack();
            let mut player = ClientInventory::builder().mode(default()).build();
            for (slot, code) in [(0, "base:granite"), (9, "base:bricks")] {
                // Use stack defaults so non-food fixtures carry no spoilage.
                player.inventory.hotbar[slot] = Some(
                    ItemStack::builder()
                        .item(content.items.id(code).unwrap())
                        .count(1)
                        .build(),
                );
            }
            let mut app = App::new();
            // Install the texts without a time plugin, since tests advance the clock.
            app.insert_resource(
                crate::Settings::builder().language("zh_cn").build(),
            )
            .add_plugins((
                bevy::state::app::StatesPlugin,
                crate::SettingsPlugin,
            ))
            // Hotbar keys belong to a world that is being played.
            .insert_state(ClientState::Playing)
            .insert_resource(crate::i18n::Lang::bundled())
            .init_resource::<Time>()
            .init_resource::<Aim>()
            .init_resource::<Arms>()
            .init_resource::<OwnLine>()
            .init_resource::<Hammering>()
            .init_resource::<Insight>()
            .init_resource::<Notice>()
            .insert_resource(Chart::from(MapRule::Full))
            .init_resource::<crate::interaction::UseProgress>()
            .insert_resource(player)
            .insert_resource(ClientContent(content))
            .add_message::<voxelith_protocol::HoldUse>()
            .add_message::<voxelith_protocol::InventoryRequest>()
            // System family selection needs no asset store.
            .init_resource::<crate::ui::UiFont>()
            .init_resource::<Assets<Image>>()
            .add_systems(Startup, Hud::spawn)
            .add_systems(
                Update,
                (ClientInventory::hotkeys, SelectionPanel::update).chain(),
            );
            app
        }
    }

    /// The label follows real inventory slots, including digit zero.
    #[test]
    fn hotbar_uses_server_order_and_wraps() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let world = app.world_mut();
        let mut label = world.query_filtered::<&Text, With<SelectionText>>();
        assert_eq!(label.single(world).unwrap().0, "[1]  花岗岩");
        Harness::turn_wheel(&mut app, 1.);
        app.update();
        assert_eq!(label.single(app.world()).unwrap().0, "[0]  砖块");
        // Several notches in one frame all count, across the wrap.
        Harness::turn_wheel(&mut app, -2.);
        Harness::turn_wheel(&mut app, 1.);
        app.update();
        assert_eq!(
            app.world().resource::<ClientInventory>().inventory.selected,
            0
        );
        Harness::press_key(&mut app, KeyCode::Digit0);
        app.update();
        assert_eq!(
            app.world().resource::<ClientInventory>().inventory.selected,
            9
        );
    }

    /// The block-name label stays visible for two seconds after selection.
    #[test]
    fn block_name_hides_after_two_seconds() {
        // Use the same predicted selection path as the wraparound test.
        let mut app = SelectionPanel::selection_app();
        app.update();
        let mut panel = app
            .world_mut()
            .query_filtered::<&Visibility, With<SelectionPanel>>();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Visible);
        Harness::press_key(&mut app, KeyCode::Digit0);
        app.update();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Visible);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(1900));
        app.update();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Visible);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(200));
        app.update();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Hidden);
    }
}
