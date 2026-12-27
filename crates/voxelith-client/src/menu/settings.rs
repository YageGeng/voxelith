use super::{
    DataDir, MenuAction, MenuScreen, Paused, Settings, SliderKind, Toggle,
    widgets::Controls,
};

use bevy::prelude::*;

impl MenuScreen {
    /// Group live settings by purpose while retaining the paused scene if present.
    pub(super) fn settings(
        mut commands: Commands<'_, '_>,
        controls: Controls<'_>,
        paused: Option<Res<'_, Paused>>,
    ) {
        Self::Settings.page(
            &mut commands,
            paused.is_some_and(|p| p.0),
            MenuScreen::SETTINGS_WIDTH,
            |panel| {
                let font = &controls.font;
                font.heading(panel, "menu.settings");
                font.section(panel, "settings.graphics");
                for kind in
                    [SliderKind::View, SliderKind::Fov, SliderKind::Brightness]
                {
                    controls.slider(panel, kind);
                }
                font.section(panel, "settings.display");
                for kind in [Toggle::Fullscreen, Toggle::Vsync] {
                    controls.toggle(panel, kind);
                }
                controls.slider(panel, SliderKind::Scale);
                controls.language(panel);
                font.section(panel, "settings.sound");
                controls.slider(panel, SliderKind::Volume);
                font.section(panel, "settings.controls");
                controls.slider(panel, SliderKind::Sensitivity);
                controls.toggle(panel, Toggle::Invert);
                font.section(panel, "settings.hints");
                controls.toggle(panel, Toggle::Hints);
                controls.reset_hints(panel);
                font.button(panel, "menu.done", MenuAction::Done, true);
            },
        );
    }

    /// Save once on exit for both the Done button and Escape.
    pub(super) fn save_settings(
        settings: Res<'_, Settings>,
        data: Res<'_, DataDir>,
    ) {
        settings.store(&data);
    }
}
