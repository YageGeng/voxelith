//! Let water fall onto the wheels that it turns from above.
use bevy::{math::DVec3, mesh::MeshTag, prelude::*};
use voxelith_core::{BlockPos, Content};
use voxelith_protocol::{ShaftPace, ShaftParts, WheelView};

use super::Drivetrain;
use crate::{ClientLight, render::RenderOrigin};

/// The water between the end of a channel and the buckets of a wheel.
#[derive(Component)]
#[require(Visibility)]
pub(super) struct Stream {
    pos: BlockPos,
}

impl Stream {
    /// The end of the channel, from the middle of the wheel and in blocks: so far up, and so far
    /// ahead that the water falls past it.
    const EDGE: [f32; 2] = [2., 0.7];
    /// The water jumps from one shape to the next so often in a second.
    const FLICKERS: f32 = 8.;

    /// Stand above a wheel, whether it has any water or not.
    pub(super) fn new(pos: BlockPos) -> Self {
        Self { pos }
    }

    /// Tell whether the water of the first wheel here would turn it the other way round than its
    /// numbers say. The server only knows how all parts turn against each other.
    pub(super) fn turns_back(
        parts: &ShaftParts,
        pace: &ShaftPace,
        content: &Content,
    ) -> Option<bool> {
        let wet = |it: &&WheelView| it.kw > 0.;
        let wheel = pace.wheels.iter().find(wet)?;
        let top = wheel.site.top.ok()?;
        let part = parts.parts.iter().find(|it| it.pos == wheel.pos)?;
        let axis = content.power.part(part.block)?.front.normal().abs();
        // Around the positive axis the top moves this way.
        let ahead = axis.cross(IVec3::Y).dot(top) as f32;
        Some(ahead * part.turn < 0.)
    }

    /// Show the water of those wheels that get some from above, and let it flicker.
    pub(super) fn fall(
        (origin, light): (Res<'_, RenderOrigin>, Res<'_, ClientLight>),
        time: Res<'_, Time>,
        train: Drivetrain<'_, '_>,
        mut all: Query<
            '_,
            '_,
            (&Self, &mut Transform, &mut Visibility, &mut MeshTag),
        >,
    ) {
        for (it, mut place, mut shows, mut level) in &mut all {
            let wheel = train.wheel(it.pos);
            let wheel = wheel.filter(|it| it.site.over && it.kw > 0.);
            let top = wheel.and_then(|it| it.site.top.ok());
            let Some(top) = top else {
                shows.set_if_neq(Visibility::Hidden);
                continue;
            };
            shows.set_if_neq(Visibility::Inherited);
            let [up, ahead] = Self::EDGE;
            let top = top.as_vec3();
            let middle = it.pos.0.as_dvec3() + DVec3::splat(0.5);
            let at = origin.relative(middle) + Vec3::Y * up + top * ahead;
            // The model falls to the north. Every other moment shows its mirror image.
            let lay = Quat::from_rotation_arc(Vec3::NEG_Z, top);
            let beat = time.elapsed_secs_wrapped() * Self::FLICKERS / 2.;
            let side = if beat.fract() < 0.5 { 1. } else { -1. };
            place.set_if_neq(
                Transform::from_translation(at)
                    .with_rotation(lay)
                    .with_scale(Vec3::new(side, 1., 1.)),
            );
            let above = BlockPos(it.pos.0 + IVec3::Y);
            level.set_if_neq(MeshTag::new(light.sample(above).into()));
        }
    }
}
