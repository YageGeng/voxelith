//! Hang ropes and fishing lines between the player and whatever is at the other end.
use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use voxelith_core::BlockPos;

use crate::{
    ClientLight, Motion,
    render::RenderOrigin,
    view::{Perspective, WorldCamera},
};

/// Everything that decides where the hand of the player is, and how bright things are.
#[derive(SystemParam)]
pub(crate) struct Cords<'w, 's> {
    origin: Res<'w, RenderOrigin>,
    light: Res<'w, ClientLight>,
    motion: Res<'w, Motion>,
    view: Res<'w, Perspective>,
    camera: Single<'w, 's, &'static Transform, With<WorldCamera>>,
}

/// The hand that holds a cord: in front of the camera, and on the visible body.
pub(crate) struct Hold {
    pub near: Vec3,
    pub body: Vec3,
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

    /// Find the hand of the player, on the right or mirrored to the left.
    pub(crate) fn hand(&self, hold: &Hold, right: bool) -> Vec3 {
        let side = Vec3::new(if right { 1. } else { -1. }, 1., 1.);
        if *self.view == Perspective::First {
            return self.camera.transform_point(hold.near * side);
        }
        let pose = &self.motion.pose;
        let turn = Quat::from_rotation_y(pose.yaw);
        self.origin.relative(pose.position) + turn * (hold.body * side)
    }

    /// Bring a place in the world to where the camera sees it.
    pub(crate) fn relative(&self, at: DVec3) -> Vec3 {
        self.origin.relative(at)
    }

    /// Darken a color by the light at a place, though never to black.
    pub(crate) fn shade(&self, color: Vec3, at: DVec3) -> Color {
        let level = self.light.sample(BlockPos(at.floor().as_ivec3()));
        let level = f32::from((level & 15).max(level >> 4)) / 15.;
        let color = color * level.max(0.15);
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
