use super::{MenuAction, MenuScreen, UiFont};
use crate::{
    Failure, WorldCamera,
    i18n::{Locale, LocalizedText},
};
use bevy::prelude::*;

impl MenuScreen {
    /// Retain the gameplay camera beneath the pause veil.
    pub(super) fn pause(mut commands: Commands<'_, '_>, font: Res<'_, UiFont>) {
        Self::Pause.page(
            &mut commands,
            true,
            MenuScreen::PAUSE_WIDTH,
            |panel| {
                font.button(panel, "pause.resume", MenuAction::Resume, true);
                font.button(panel, "menu.settings", MenuAction::Settings, true);
                font.button(
                    panel,
                    "pause.save_quit",
                    MenuAction::SaveAndQuit,
                    true,
                );
            },
        );
    }

    /// Offer the way back while the server loads the world.
    pub(super) fn connecting(
        mut commands: Commands<'_, '_>,
        font: Res<'_, UiFont>,
    ) {
        Self::Connecting.page(
            &mut commands,
            false,
            MenuScreen::SAVING_WIDTH,
            |panel| {
                panel.spawn((
                    LocalizedText::from("connecting.title"),
                    font.at(24.),
                ));
                font.button(panel, "menu.cancel", MenuAction::Back, true);
            },
        );
    }

    /// Block further interaction until the server finishes its final write.
    pub(super) fn saving(
        mut commands: Commands<'_, '_>,
        font: Res<'_, UiFont>,
        // Only an admitted world can render the saving page behind the menu.
        camera: Query<'_, '_, (), With<WorldCamera>>,
    ) {
        Self::Saving.page(
            &mut commands,
            !camera.is_empty(),
            MenuScreen::SAVING_WIDTH,
            |panel| {
                panel
                    .spawn((LocalizedText::from("pause.saving"), font.at(24.)));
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
        locale: Locale<'_>,
        session: Option<Res<'_, State<crate::ClientState>>>,
    ) {
        Self::Failed.page(
            &mut commands,
            false,
            MenuScreen::FAILURE_WIDTH,
            |panel| {
                panel.spawn((
                    Text::new(locale.text(&failure.0)),
                    font.at(19.),
                    TextLayout::linebreak(LineBreak::AnyCharacter),
                ));
                // Offline failures return directly to the list that opened the dialog.
                let label = if session.is_some() {
                    "failed.to_title"
                } else {
                    "failed.to_worlds"
                };
                font.button(panel, label, MenuAction::Back, true);
            },
        );
    }
}
