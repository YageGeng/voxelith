//! Show the ropes between the player and the animals on the other end.
use bevy::prelude::*;
use voxelith_core::{HeldSlot, ToolKind};
use voxelith_protocol::LedBy;

use super::{Animal, AnimalModels};
use crate::{
    ClientContent, ClientInventory, ClientLight, Motion, WorldCamera,
    render::RenderOrigin, view::Perspective, vitals::LocalVitals,
};

/// The lines of all ropes. They are only drawn, so nothing of them stays behind.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub(super) struct Rope;

impl Rope {
    /// A rope this long hangs straight. A longer one has slipped off a moment ago.
    const LENGTH: f32 = 11.;
    const SEGMENTS: u8 = 12;
    const COLOR: Vec3 = Vec3::new(0.42, 0.32, 0.17);
    /// The hand in front of the camera, and the one of the visible body.
    const NEAR: Vec3 = Vec3::new(0.32, -0.3, -0.7);
    const BODY: Vec3 = Vec3::new(0.35, 0.95, -0.3);

    /// Draw ropes thicker than the frames around blocks, and thinner from far away.
    pub(super) fn config() -> GizmoConfig {
        GizmoConfig {
            line: GizmoLineConfig {
                width: 14.,
                perspective: true,
                joints: GizmoLineJoint::Miter,
                ..default()
            },
            ..default()
        }
    }

    /// Hang a rope from the hand to the neck of every animal that this player leads.
    // shortcut: nobody else is visible yet, so no rope of theirs is either.
    pub(super) fn draw(
        mut gizmos: Gizmos<'_, '_, Self>,
        (player, vitals, content): (
            Res<'_, ClientInventory>,
            Res<'_, LocalVitals>,
            Res<'_, ClientContent>,
        ),
        (models, origin): (Res<'_, AnimalModels>, Res<'_, RenderOrigin>),
        (light, motion, view): (
            Res<'_, ClientLight>,
            Res<'_, Motion>,
            Res<'_, Perspective>,
        ),
        camera: Single<'_, '_, &Transform, With<WorldCamera>>,
        animals: Query<'_, '_, (&Animal, &LedBy)>,
    ) {
        let bags = &player.inventory;
        let side = [bags.main_hand(), HeldSlot::Offhand]
            .into_iter()
            .zip([1., -1.])
            .find(|(hand, _)| {
                let tool = bags.held(*hand);
                tool.and_then(|it| it.usable_tool(&content.0.items))
                    == Some(ToolKind::Rope)
            });
        let Some((_, side)) = side else {
            return;
        };
        let side = Vec3::new(side, 1., 1.);
        let hand = if *view == Perspective::First {
            camera.transform_point(Self::NEAR * side)
        } else {
            let turn = Quat::from_rotation_y(motion.pose.yaw);
            origin.relative(motion.pose.position) + turn * (Self::BODY * side)
        };
        for (animal, holder) in &animals {
            let species = models.0.get(&animal.figure.look.species);
            let Some(species) = species.filter(|_| vitals.is(&holder.0)) else {
                continue;
            };
            let pose = animal.course.shown();
            let scale = species.model.scale(animal.figure.look.grown);
            let neck = Quat::from_rotation_y(pose.yaw)
                * Vec3::new(0., species.height, -0.4)
                * scale;
            let neck = origin.relative(pose.position) + neck;
            let long = hand.distance(neck);
            if long > Self::LENGTH {
                continue;
            }
            let cell = pose.position + bevy::math::DVec3::Y * 0.5;
            let level =
                light.sample(voxelith_core::BlockPos(cell.floor().as_ivec3()));
            let level = f32::from((level & 15).max(level >> 4)) / 15.;
            let color = Self::COLOR * level.max(0.15);
            let color = Color::linear_rgb(color.x, color.y, color.z);
            let sag = (Self::LENGTH - long) * 0.03;
            let at = |step: u8| {
                let share = f32::from(step) / f32::from(Self::SEGMENTS);
                let drop = 4. * share * (1. - share) * sag;
                hand.lerp(neck, share) - Vec3::Y * drop
            };
            gizmos.linestrip((0..=Self::SEGMENTS).map(at), color);
        }
    }
}
