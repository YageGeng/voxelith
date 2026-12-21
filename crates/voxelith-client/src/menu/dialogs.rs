use super::{
    Field, Form, MenuAction, MenuScreen, UiFont, WorldActions, Worlds,
};
use crate::i18n::LocalizedText;
use bevy::prelude::*;

impl Worlds {
    /// Name the selected folder explicitly when no readable metadata is available.
    pub(super) fn confirm_delete(
        mut commands: Commands<'_, '_>,
        font: Res<'_, UiFont>,
        worlds: Res<'_, Self>,
    ) {
        let Some(entry) = worlds.selected() else {
            return;
        };
        let name = entry.summary.as_ref().map_or(&entry.folder, |s| &s.name);
        MenuScreen::ConfirmDelete.page(
            &mut commands,
            false,
            MenuScreen::DIALOG_WIDTH,
            |panel| {
                panel.spawn((
                    LocalizedText::from("worlds.delete_question")
                        .with("name", name.clone()),
                    font.at(20.),
                    TextLayout::linebreak(LineBreak::AnyCharacter),
                ));
                font.actions(
                    panel,
                    &[
                        ("menu.delete", MenuAction::ConfirmDelete, true),
                        ("menu.cancel", MenuAction::Back, true),
                    ],
                );
            },
        );
    }

    /// Prefill the display name while preserving the original directory identity.
    pub(super) fn rename(
        mut commands: Commands<'_, '_>,
        font: Res<'_, UiFont>,
        worlds: Res<'_, Self>,
    ) {
        let Some(summary) =
            worlds.selected().and_then(|e| e.summary.as_ref().ok())
        else {
            return;
        };
        MenuScreen::Rename.page(
            &mut commands,
            false,
            MenuScreen::DIALOG_WIDTH,
            |panel| {
                font.heading(panel, "menu.rename");
                font.field(panel, "create.name", Field::Name, &summary.name);
                font.actions(
                    panel,
                    &[
                        ("menu.confirm", MenuAction::ConfirmRename, true),
                        ("menu.cancel", MenuAction::Back, true),
                    ],
                );
            },
        );
    }
}

impl WorldActions<'_> {
    /// Apply a dialog action, leaving a blank rename open for both Enter and clicks.
    pub(super) fn confirm(
        &self,
        action: MenuAction,
        form: &Form<'_, '_>,
    ) -> Option<Result<(), voxelith_server::ServerError>> {
        let entry = self.worlds.selected()?;
        let catalog = self.data.catalog();
        if action == MenuAction::ConfirmDelete {
            return Some(catalog.delete(&entry.dir));
        }
        let name = form.text(Field::Name);
        (!name.is_empty()).then(|| catalog.rename(&entry.dir, &name))
    }
}
