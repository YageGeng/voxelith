use super::{MenuAction, MenuScreen, UiFont};
use crate::ui::palette;
use bevy::prelude::*;

impl MenuScreen {
    /// Anchor the version to the viewport independently of the centered title stack.
    pub(super) fn title(mut commands: Commands<'_, '_>, font: Res<'_, UiFont>) {
        Self::Title.page(
            &mut commands,
            false,
            MenuScreen::TITLE_WIDTH,
            |panel| {
                panel.spawn((
                    Text::new("Voxelith"),
                    font.at(64.),
                    TextColor(palette::GOLD),
                    TextShadow::default(),
                    Node {
                        align_self: AlignSelf::Center,
                        margin: UiRect::bottom(px(16)),
                        ..default()
                    },
                ));
                font.button(
                    panel,
                    "title.singleplayer",
                    MenuAction::Singleplayer,
                    true,
                );
                font.button(panel, "menu.settings", MenuAction::Settings, true);
                font.button(panel, "title.quit", MenuAction::Quit, true);
            },
        );
        commands.spawn((
            DespawnOnExit(Self::Title),
            GlobalZIndex(11),
            Text::new(env!("CARGO_PKG_VERSION")),
            font.at(UiFont::DETAIL),
            TextColor(palette::MUTED),
            Node {
                position_type: PositionType::Absolute,
                left: px(16),
                bottom: px(12),
                ..default()
            },
        ));
    }
}
