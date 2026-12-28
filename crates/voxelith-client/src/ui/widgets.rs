//! Buttons, text fields, scrollbars and pictures shared by menus and in-game screens.
use bevy::{
    picking::hover::Hovered,
    prelude::*,
    text::{EditableText, TextCursorStyle},
    ui::InteractionDisabled,
    ui_widgets::{
        Button, ControlOrientation, Scrollbar, ScrollbarDragState,
        ScrollbarThumb, TextInput,
    },
};

use super::{UiFont, palette};
use crate::atlas::PixelArt;

/// A small picture of the interface that is part of the program.
pub(crate) struct Embedded(pub(crate) &'static [u8]);

impl Embedded {
    /// Lay out a small picture beside a line of text without scaling its pixels.
    pub(crate) fn beside_text() -> Node {
        Node {
            width: px(16),
            height: px(16),
            flex_shrink: 0.,
            ..default()
        }
    }

    /// Upload the picture without smoothing its pixels.
    pub(crate) fn load(self, images: &mut Assets<Image>) -> Handle<Image> {
        let image = image::load_from_memory(self.0)
            .expect("the embedded picture is valid");
        images.add(PixelArt(image))
    }
}

impl UiFont {
    /// Use Bevy's text widget for native composition, caret positioning and Tab focus.
    pub(crate) fn editor(
        &self,
        value: &str,
        size: f32,
        node: Node,
    ) -> impl Bundle + use<> {
        (
            TextInput,
            EditableText::new(value),
            TextCursorStyle {
                color: palette::GOLD,
                ..default()
            },
            self.at(size),
            TextLayout::no_wrap(),
            Node {
                min_width: px(0),
                overflow: Overflow::clip_x(),
                border: UiRect::all(px(1)),
                ..node
            },
            BorderColor::all(palette::EDGE),
            BackgroundColor(palette::DARK),
        )
    }
}

/// The scrollbar of a list or a page, which hides while everything fits.
pub(crate) struct ScrollTrack;

impl ScrollTrack {
    /// Put a bar with its thumb wherever the node says.
    pub(crate) fn spawn<'a>(
        parent: &'a mut ChildSpawnerCommands<'_>,
        target: Entity,
        node: Node,
    ) -> EntityCommands<'a> {
        parent.spawn((
            Scrollbar::new(target, ControlOrientation::Vertical, 20.),
            Visibility::Hidden,
            Node {
                position_type: PositionType::Absolute,
                ..node
            },
            BackgroundColor(palette::DARK),
            children![(
                ScrollbarThumb::default(),
                BackgroundColor(palette::MUTED)
            )],
        ))
    }

    /// Let the measured overflow control each bar, including when its list collapses.
    pub(super) fn sync(
        areas: Query<'_, '_, &ComputedNode, Changed<ComputedNode>>,
        mut bars: Query<'_, '_, (&Scrollbar, &mut Visibility, &Children)>,
        mut thumbs: Query<'_, '_, &mut ScrollbarDragState>,
    ) {
        for (bar, mut visibility, children) in &mut bars {
            let Ok(area) = areas.get(bar.target) else {
                continue;
            };
            let height = area.size().y;
            if height > 0. && area.content_size().y > height {
                visibility.set_if_neq(Visibility::Inherited);
                continue;
            }
            visibility.set_if_neq(Visibility::Hidden);
            // Closing the overlay can capture the pointer before Bevy sees the release.
            for &child in children {
                if let Ok(mut thumb) = thumbs.get_mut(child)
                    && thumb.dragging
                {
                    thumb.dragging = false;
                }
            }
        }
    }
}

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
