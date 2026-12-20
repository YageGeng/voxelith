use super::{MenuAction, MenuScreen, UiFont};
use crate::Failure;
use bevy::prelude::*;

impl MenuScreen {
    /// Retain the gameplay camera beneath the pause veil.
    pub(super) fn pause(mut commands: Commands<'_, '_>, font: Res<'_, UiFont>) {
        Self::Pause.page(
            &mut commands,
            true,
            MenuScreen::PAUSE_WIDTH,
            |panel| {
                font.button(panel, "继续游戏", MenuAction::Resume, true);
                font.button(panel, "设置", MenuAction::Settings, true);
                font.button(
                    panel,
                    "保存并退出到主菜单",
                    MenuAction::SaveAndQuit,
                    true,
                );
            },
        );
    }

    /// Block further interaction until the server finishes its final write.
    pub(super) fn saving(
        mut commands: Commands<'_, '_>,
        font: Res<'_, UiFont>,
        // Rejected admissions have no gameplay camera to render the saving page.
        camera: Query<'_, '_, (), With<Camera3d>>,
    ) {
        Self::Saving.page(
            &mut commands,
            !camera.is_empty(),
            MenuScreen::SAVING_WIDTH,
            |panel| {
                panel.spawn((Text::new("正在保存…"), font.at(24.)));
            },
        );
    }

    /// Clear offline failures too, so a later session can watch for disconnects.
    pub(super) fn clear_failure(mut commands: Commands<'_, '_>) {
        commands.remove_resource::<Failure>();
    }

    /// Use an independent camera because admission can fail before gameplay starts.
    pub(super) fn failed(
        mut commands: Commands<'_, '_>,
        font: Res<'_, UiFont>,
        failure: Res<'_, Failure>,
        session: Option<Res<'_, State<crate::ClientState>>>,
    ) {
        Self::Failed.page(
            &mut commands,
            false,
            MenuScreen::FAILURE_WIDTH,
            |panel| {
                panel.spawn((
                    Text::new(&failure.0),
                    font.at(19.),
                    TextLayout::linebreak(LineBreak::AnyCharacter),
                ));
                // Offline failures return directly to the list that opened the dialog.
                let label = if session.is_some() {
                    "返回主菜单"
                } else {
                    "返回世界列表"
                };
                font.button(panel, label, MenuAction::Back, true);
            },
        );
    }
}
