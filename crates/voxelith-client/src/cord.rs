//! Hang ropes and fishing lines between the player and whatever is at the other end.
use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use voxelith_core::{BlockPos, ItemId};

use crate::{
    ClientLight,
    avatar::{Hand, LocalAvatar, Side},
    items::HeldItems,
    render::RenderOrigin,
    sky::Lightmap,
    view::{Perspective, WorldCamera},
};

/// Everything that decides where the hand of the player is, and how bright things are.
#[derive(SystemParam)]
pub(crate) struct Cords<'w, 's> {
    origin: Res<'w, RenderOrigin>,
    light: Res<'w, ClientLight>,
    lightmap: Res<'w, Lightmap>,
    view: Res<'w, Perspective>,
    camera: Single<
        'w,
        's,
        (&'static Transform, &'static Projection),
        With<WorldCamera>,
    >,
    held: HeldItems<'w, 's>,
    body: Query<'w, 's, &'static Visibility, With<LocalAvatar>>,
}

/// How a cord looks while it hangs.
pub(crate) struct Slack {
    pub segments: u8,
    /// How far the middle hangs down, in blocks.
    pub sag: f32,
    pub color: Vec3,
}

impl Cords<'_, '_> {
    /// Draw cords thicker than the frames around blocks, and thinner from far away.
    pub(crate) fn config(width: f32) -> GizmoConfig {
        GizmoConfig {
            line: GizmoLineConfig {
                width,
                perspective: true,
                joints: GizmoLineJoint::Miter,
                ..default()
            },
            ..default()
        }
    }

    /// Find where a cord leaves the item in one hand, or nothing while nobody sees it there.
    pub(crate) fn start(&self, side: Side, item: ItemId) -> Option<Vec3> {
        let first_person = *self.view == Perspective::First;
        let start = self.held.cord(Hand { side, first_person }, item)?;
        if !first_person {
            // The joints of a body that is out of sight stay where they were.
            let shown = self.body.iter().any(|it| *it != Visibility::Hidden);
            return shown.then_some(start);
        }
        let (camera, projection) = *self.camera;
        let Projection::Perspective(lens) = projection else {
            return Some(start);
        };
        let seen = camera.compute_affine().inverse().transform_point3(start);
        Some(camera.transform_point(Hand::in_world(seen, lens.fov)))
    }

    /// Find a joint of a figure in render space, wherever its clip has bent it.
    pub(crate) fn joint(&self, entity: Entity) -> Option<Vec3> {
        self.held.place(entity).map(|it| it.translation())
    }

    /// Bring a place in the world to where the camera sees it.
    pub(crate) fn relative(&self, at: DVec3) -> Vec3 {
        self.origin.relative(at)
    }

    /// Find the place in the world of a point that the camera sees.
    pub(crate) fn absolute(&self, at: Vec3) -> DVec3 {
        self.origin.0.as_dvec3() + at.as_dvec3()
    }

    /// Show a color in the light at a place, by day and by night.
    pub(crate) fn shade(&self, color: Vec3, at: DVec3) -> Color {
        let level = self.light.sample(BlockPos::from(at));
        let color = color * self.lightmap.shine(level);
        Color::linear_rgb(color.x, color.y, color.z)
    }

    /// Hang a cord between two places, which sags in the middle.
    pub(crate) fn hang<G: GizmoConfigGroup>(
        &self,
        gizmos: &mut Gizmos<'_, '_, G>,
        [from, to]: [Vec3; 2],
        slack: &Slack,
        lit: DVec3,
    ) {
        let at = |step: u8| {
            let share = f32::from(step) / f32::from(slack.segments);
            let drop = 4. * share * (1. - share) * slack.sag;
            from.lerp(to, share) - Vec3::Y * drop
        };
        let color = self.shade(slack.color, lit);
        gizmos.linestrip((0..=slack.segments).map(at), color);
    }
}
