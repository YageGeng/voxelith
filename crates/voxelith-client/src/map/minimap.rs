//! The small map in the corner.
use bevy::prelude::*;

use super::{
    art::MapArt,
    canvas::{Arrow, Canvas, Plotter},
    easel::Layers,
    frame::{Frame, Zoom},
};
use crate::{
    AppState, DataDir, Settings,
    input::{Action, Input},
    ui::{Shown, palette},
};

/// What the frame around the small map consists of.
type Shell<'a> = (&'a mut Visibility, &'a Children);

/// The frame around the small map.
#[derive(Component)]
pub(crate) struct Minimap;

impl Minimap {
    /// The edge of the picture, which shows as many cells.
    const SIZE: u32 = 160;
    /// The room to the edges of the window, and to whatever comes below.
    pub(crate) const MARGIN: f32 = 14.;
    const BORDER: f32 = 2.;
    /// Everything of the map with its frame.
    const EDGE: f32 = Self::SIZE as f32 + 2. * Self::BORDER;
    /// Where there is room again below the map.
    pub(crate) const BELOW: f32 = Self::EDGE + 2. * Self::MARGIN;

    /// Put the map into the upper right corner, where nothing else ever is.
    pub(super) fn spawn(mut commands: Commands<'_, '_>, art: Res<'_, MapArt>) {
        let edge = px(Self::EDGE);
        commands
            .spawn((
                Self,
                DespawnOnExit(AppState::Session),
                Visibility::Hidden,
                Node {
                    position_type: PositionType::Absolute,
                    top: px(Self::MARGIN),
                    right: px(Self::MARGIN),
                    width: edge,
                    height: edge,
                    border: UiRect::all(px(Self::BORDER)),
                    ..default()
                },
                BorderColor::all(palette::EDGE),
            ))
            .with_children(|frame| {
                Plotter::spawn(frame, &art);
            });
    }

    /// Remember the choice for all worlds.
    pub(super) fn toggle(
        input: Res<'_, Input>,
        data: Option<Res<'_, DataDir>>,
        mut settings: ResMut<'_, Settings>,
    ) {
        if input.just_pressed(Action::ToggleMinimap) {
            settings.minimap = !settings.minimap;
            if let Some(data) = data {
                settings.store(&data);
            }
        }
    }

    /// Keep the player in the middle of the picture, as long as somebody wants to see it.
    pub(super) fn draw(
        settings: Res<'_, Settings>,
        minimap: Single<'_, '_, Shell<'_>, (With<Self>, Without<Arrow>)>,
        canvases: Query<'_, '_, (), With<Canvas>>,
        mut plotter: Plotter<'_, '_>,
    ) {
        let (mut visibility, children) = minimap.into_inner();
        visibility.set_if_neq(Visibility::shown(settings.minimap));
        if !settings.minimap {
            return;
        }
        // The picture only moves by whole cells, so a step does not paint it twice.
        let center = plotter.motion.pose.position.xz().floor() + 0.5;
        let size = UVec2::splat(Self::SIZE);
        let frame = Frame::around(center, size, Zoom::default());
        for canvas in children.iter().filter(|it| canvases.contains(*it)) {
            plotter.show(canvas, frame, Layers::ALL);
        }
    }
}
