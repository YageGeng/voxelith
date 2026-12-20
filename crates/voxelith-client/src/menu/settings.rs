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
                font.heading(panel, "设置");
                font.section(panel, "画面");
                for kind in
                    [SliderKind::View, SliderKind::Fov, SliderKind::Brightness]
                {
                    controls.slider(panel, kind);
                }
                font.section(panel, "显示");
                for kind in [Toggle::Fullscreen, Toggle::Vsync] {
                    controls.toggle(panel, kind);
                }
                controls.slider(panel, SliderKind::Scale);
                font.section(panel, "操作");
                controls.slider(panel, SliderKind::Sensitivity);
                controls.toggle(panel, Toggle::Invert);
                font.button(panel, "完成", MenuAction::Done, true);
            },
        );
    }

    /// Save once on exit for both the Done button and Escape.
    pub(super) fn save_settings(
        settings: Res<'_, Settings>,
        data: Res<'_, DataDir>,
    ) {
        let path = data.settings();
        if let Err(err) = settings.save(&path) {
            tracing::warn!("cannot save {}: {err}", path.display());
        }
    }
}
