//! The buttons above the map.
use bevy::{prelude::*, ui_widgets::Activate};

use super::MapPage;
use crate::{
    Motion,
    menu::{MenuContext, Navigation},
    ui::Style,
};

/// The buttons above the map.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tool {
    Land,
    Marks,
    Readings,
    /// Go back to the player.
    Own,
    Done,
}

impl Tool {
    /// Every button from left to right.
    pub(super) const ALL: [Self; 5] = [
        Self::Land,
        Self::Marks,
        Self::Readings,
        Self::Own,
        Self::Done,
    ];

    /// Name the button in the language files.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Land => "map.land",
            Self::Marks => "map.marks",
            Self::Readings => "map.readings",
            Self::Own => "map.own",
            Self::Done => "menu.done",
        }
    }

    /// Set the layers that show apart from the hidden ones.
    pub(super) fn style(self, page: &MapPage) -> Style {
        let on = match self {
            Self::Land => page.layers.land,
            Self::Marks => page.layers.marks,
            Self::Readings => page.readings,
            Self::Own | Self::Done => false,
        };
        if on { Style::Selected } else { Style::Normal }
    }

    /// Carry out a click.
    pub(super) fn press(
        event: On<'_, '_, Activate>,
        tools: Query<'_, '_, &Self>,
        mut page: ResMut<'_, MapPage>,
        motion: Res<'_, Motion>,
        context: MenuContext<'_>,
        mut navigation: Navigation<'_, '_>,
    ) {
        let Ok(&tool) = tools.get(event.entity) else {
            return;
        };
        match tool {
            Self::Land => page.layers.land ^= true,
            Self::Marks => page.layers.marks ^= true,
            Self::Readings => page.readings ^= true,
            Self::Own => page.center = motion.pose.position.xz(),
            Self::Done => navigation.go_back(&context),
        }
    }

    /// Light up the layers that show, whoever has switched them on.
    pub(super) fn follow(
        page: Res<'_, MapPage>,
        mut tools: Query<'_, '_, (&Self, &mut Style)>,
    ) {
        for (tool, mut style) in &mut tools {
            style.set_if_neq(tool.style(&page));
        }
    }
}
