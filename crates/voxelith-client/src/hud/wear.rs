//! Tell once when a tool is about to break, and when it does.
use bevy::prelude::*;
use voxelith_core::Wear;
use voxelith_protocol::InventorySnapshot;

use crate::{
    InventoryScreen,
    i18n::ItemNames,
    ui::{UiFont, palette},
};

/// The line about a tool above the hotbar, and the seconds for which it stays.
#[derive(Component)]
pub(super) struct WearNotice(f32);

impl WearNotice {
    const SECONDS: f32 = 4.;
    const COLOR: Color = Color::srgb_u8(0xFF, 0x8A, 0x7A);
    const EDGE: Color = Color::srgba(0.82, 0.24, 0.20, 0.65);

    /// Keep its line free at all times, so nothing else moves when it appears.
    pub(super) fn bundle(font: &UiFont) -> impl Bundle + use<> {
        (
            Self(0.),
            // An empty text has no height.
            Text::new(" "),
            font.at(16.),
            TextColor(Self::COLOR),
            Node {
                padding: UiRect::axes(px(10), px(4)),
                border: UiRect::all(px(1)),
                ..default()
            },
            BackgroundColor(palette::HUD.with_alpha(0.78)),
            BorderColor::all(Self::EDGE),
            Visibility::Hidden,
        )
    }

    /// Repeat what the server says about a tool, and count down the last remark.
    pub(super) fn update(
        time: Res<'_, Time>,
        screen: Res<'_, InventoryScreen>,
        names: ItemNames<'_>,
        mut news: MessageReader<'_, '_, InventorySnapshot>,
        notice: Single<'_, '_, (&mut Self, &mut Text, &mut Visibility)>,
    ) {
        let (mut notice, mut text, mut visibility) = notice.into_inner();
        // A tool can wear down in the crafting grid, so wait until the screen is closed.
        if notice.0 > 0. && *screen == InventoryScreen::Closed {
            notice.0 -= time.delta_secs();
        }
        for wear in news.read().filter_map(|snapshot| snapshot.worn) {
            let (key, item) = match wear {
                Wear::Low(item) => ("tool.low", item),
                Wear::Broken(item) => ("tool.broken", item),
            };
            if let Some(def) = names.content.0.items.def(item) {
                let item = [("item", names.locale.item(def).to_owned())];
                text.0 = names.locale.format(key, &item);
                notice.0 = Self::SECONDS;
            }
        }
        visibility.set_if_neq(if notice.0 > 0. {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;
    use voxelith_core::Inventory;

    use super::*;
    use crate::{ClientContent, tests::Harness};

    impl Harness {
        /// Deliver one snapshot with news about a tool.
        fn wear_news(&mut self, worn: Option<Wear>) {
            let snapshot = InventorySnapshot::builder()
                .ack(0)
                .inventory(Inventory::default())
                .mode(default())
                .worn(worn)
                .build();
            self.0.world_mut().write_message(snapshot);
            self.0.update();
        }

        /// Read the line while it is on the screen.
        fn wear_line(&mut self) -> Option<String> {
            let world = self.0.world_mut();
            let (text, visibility) = world
                .query_filtered::<(&Text, &Visibility), With<WearNotice>>()
                .single(world)
                .expect("one line");
            (*visibility != Visibility::Hidden).then(|| text.0.clone())
        }
    }

    /// The line shows for a few seconds of play, in either language.
    #[test]
    fn worn_tools_are_named() {
        let mut session = Harness::bundled(None);
        let step =
            TimeUpdateStrategy::ManualDuration(Duration::from_millis(200));
        session.0.insert_resource(step);
        session.0.insert_resource(crate::i18n::Lang::bundled());
        session.0.update();
        assert_eq!(session.wear_line(), None);
        let content = &session.0.world().resource::<ClientContent>().0;
        let axe = content.items.id("base:stone-axe").unwrap();
        for (language, wear, expected) in [
            ("zh_cn", Wear::Low(axe), "石斧快坏了"),
            ("zh_cn", Wear::Broken(axe), "石斧坏了"),
            ("en_us", Wear::Low(axe), "Stone Axe is about to break"),
            ("en_us", Wear::Broken(axe), "Stone Axe broke"),
        ] {
            let world = session.0.world_mut();
            world.resource_mut::<crate::Settings>().language = language.into();
            session.0.update();
            session.wear_news(Some(wear));
            // Ordinary snapshots do not clear it.
            session.wear_news(None);
            assert_eq!(session.wear_line().as_deref(), Some(expected));
            for _ in 0..20 {
                session.0.update();
            }
            assert_eq!(session.wear_line(), None);
        }
        // Over the crafting grid nobody would see it.
        *session.0.world_mut().resource_mut::<InventoryScreen>() =
            InventoryScreen::Backpack;
        session.wear_news(Some(Wear::Low(axe)));
        for _ in 0..40 {
            session.0.update();
        }
        assert!(session.wear_line().is_some());
    }
}
