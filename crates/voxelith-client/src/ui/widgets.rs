//! Shared button construction and painting for menus and in-game prompts.
use bevy::{
    picking::hover::Hovered, prelude::*, ui::InteractionDisabled,
    ui_widgets::Button,
};

use super::palette;

/// Keep the surface and border consistent across buttons and other controls.
#[derive(Component, Default, Clone, Copy, PartialEq)]
#[require(Hovered, BackgroundColor, BorderColor)]
pub(crate) enum Style {
    #[default]
    Normal,
    Selected,
    Disabled,
}

type Repaint = Or<(Changed<Style>, Changed<Hovered>)>;

impl Style {
    /// Build a button and return it so the caller can attach its own observers.
    pub(crate) fn button<'a>(
        parent: &'a mut ChildSpawnerCommands<'_>,
        bundle: impl Bundle,
        enabled: bool,
        node: Node,
        content: impl FnOnce(&mut ChildSpawnerCommands<'_>),
    ) -> EntityCommands<'a> {
        let mut button = parent.spawn((
            Button,
            bundle,
            node,
            if enabled {
                Self::Normal
            } else {
                Self::Disabled
            },
        ));
        if !enabled {
            button.insert(InteractionDisabled);
        }
        button.with_children(content);
        button
    }

    /// Repaint only controls whose interaction state changed.
    pub(super) fn paint(
        mut controls: Query<
            '_,
            '_,
            (&Self, &Hovered, &mut BackgroundColor, &mut BorderColor),
            Repaint,
        >,
    ) {
        for (style, hover, mut fill, mut edge) in &mut controls {
            let (background, border) = match style {
                Self::Disabled => (palette::PANEL, palette::EDGE),
                Self::Selected => (palette::SELECTED, palette::GOLD),
                Self::Normal if hover.0 => (palette::HOVER, palette::GOLD),
                Self::Normal => (palette::DARK, palette::GOLD),
            };
            fill.set_if_neq(BackgroundColor(background));
            edge.set_if_neq(BorderColor::all(border));
        }
    }
}
