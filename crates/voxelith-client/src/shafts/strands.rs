//! Draw belts and chains between their pulleys.
use bevy::{math::DVec3, mesh::MeshTag, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, Face, Strap};
use voxelith_protocol::ShaftPart;

use super::Shafts;
use crate::{ClientLight, render::RenderOrigin};

/// One of the two straight halves of a strap, which runs from pulley to pulley.
#[derive(Component, TypedBuilder)]
pub(super) struct Strand {
    network: u32,
    pos: BlockPos,
    /// The middle between both pulleys, from that of the first one, at the rim.
    middle: Vec3,
    /// The way that it runs while the shaft turns forward, with a length of one.
    along: Vec3,
    /// Lays the model, which goes from the north to the south, along its own way.
    lay: Quat,
    /// How far it is from pulley to pulley, in blocks.
    length: f32,
    /// The speed of the pulleys as a multiple of that of the network.
    turn: f32,
}

impl Strand {
    /// How far the strap lies from the shaft, in blocks.
    const RIM: f32 = 6.3 / 16.;
    /// The pattern of a strap comes back after so much of a block.
    const PERIOD: f32 = 0.25;

    /// List both halves of the strap on a part. Only one of its pulleys draws them.
    pub(super) fn of(
        network: u32,
        part: &ShaftPart,
        front: Face,
        strap: Strap,
    ) -> Vec<Self> {
        if strap.owner(part.pos) != part.pos {
            return Vec::new();
        }
        let way = strap.way.as_vec3();
        let along = way.normalize();
        let axis = front.normal().as_vec3().abs();
        let out = along.cross(axis);
        [1., -1.]
            .map(|side| {
                // The rim moves at right angles to the way out to it.
                let run = axis.cross(out * side);
                let lay = Mat3::from_cols(axis, along.cross(axis), along);
                Self::builder()
                    .network(network)
                    .pos(part.pos)
                    .middle(way / 2. + out * side * Self::RIM)
                    .along(run)
                    .lay(Quat::from_mat3(&lay))
                    .length(way.length())
                    .turn(part.turn)
                    .build()
            })
            .into()
    }

    /// Tell how many models in a row come closest to its length.
    #[expect(clippy::cast_sign_loss, reason = "no length is negative")]
    pub(super) fn blocks(&self) -> u8 {
        self.length.round().max(1.) as u8
    }

    /// Let every strand run with its pulleys. One that slips jumps up and down.
    pub(super) fn run(
        shafts: Res<'_, Shafts>,
        (origin, light): (Res<'_, RenderOrigin>, Res<'_, ClientLight>),
        time: Res<'_, Time>,
        mut all: Query<'_, '_, (&Self, &mut Transform, &mut MeshTag)>,
    ) {
        /// How far, in blocks, and how often in a second.
        const FLAP: (f32, f32) = (0.02, 60.);
        let (far, fast) = FLAP;
        let flap = (time.elapsed_secs_wrapped() * fast).sin() * far;
        for (it, mut place, mut level) in &mut all {
            let Some(wheel) = shafts.wheels.get(&it.network) else {
                continue;
            };
            let stretch = it.length / f32::from(it.blocks());
            let period = f64::from(Self::PERIOD * stretch);
            // The angle wraps only after a whole pattern, or the strap would jump.
            let run = wheel.angle * f64::from(it.turn * Self::RIM);
            let run = (run + period / 2.).rem_euclid(period) - period / 2.;
            let start = it.pos.0.as_dvec3() + DVec3::splat(0.5);
            let mut at =
                origin.relative(start) + it.middle + it.along * run as f32;
            if shafts.tense.get(&it.pos).is_some_and(|&share| share > 100) {
                at += it.lay * Vec3::Y * flap;
            }
            place.set_if_neq(
                Transform::from_translation(at)
                    .with_rotation(it.lay)
                    .with_scale(Vec3::new(1., 1., stretch)),
            );
            level.set_if_neq(MeshTag::new(
                u32::from(light.sample(it.pos)) | shafts.glow(it.pos),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::math::IVec3;
    use voxelith_core::{BlockId, ItemId};

    use super::*;

    /// Both halves touch the rims, lie side by side, and run opposite ways with their pulleys.
    #[test]
    fn strands_run_with_their_pulleys() {
        let part = ShaftPart::builder()
            .pos(BlockPos(IVec3::ZERO))
            .block(BlockId(1));
        let part = part.turn(1.).sides(0).build();
        let strap = |way| {
            let strap = Strap::builder().way(way).item(ItemId(1)).loss(0.05);
            strap.limit(1.).slips(true).build()
        };
        for (front, way) in [
            (Face::South, IVec3::new(3, -2, 0)),
            (Face::North, IVec3::new(0, 5, 0)),
            (Face::Up, IVec3::new(4, 0, -4)),
            (Face::East, IVec3::new(0, 2, 7)),
        ] {
            assert!(Strand::of(1, &part, front, strap(-way)).is_empty());
            let both = Strand::of(1, &part, front, strap(way));
            let [a, b] = &both[..] else { panic!("two") };
            assert!((a.along + b.along).length() < 1e-5);
            assert!((a.middle + b.middle - way.as_vec3()).length() < 1e-5);
            for it in [a, b] {
                let out = it.middle - way.as_vec3() / 2.;
                assert!((out.length() - Strand::RIM).abs() < 1e-5);
                assert!(out.dot(way.as_vec3()).abs() < 1e-4);
                // A point on the rim moves the same way when the shaft turns a little.
                let axis = front.normal().as_vec3().abs();
                let turned = Quat::from_axis_angle(axis, 0.01) * out;
                assert!((turned - out).normalize().dot(it.along) > 0.99);
                // The model is as long as the way, and its width lies along the shaft.
                let long = it.lay * Vec3::Z;
                assert!(long.dot(way.as_vec3().normalize()) > 0.999);
                assert!((it.lay * Vec3::X).dot(axis).abs() > 0.999);
            }
        }
    }
}
