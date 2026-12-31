//! Move what goes up and down: the arms of helve hammers, and whatever hangs on a crank.
use std::{f32::consts::PI, f64::consts::TAU};

use bevy::{math::DVec3, mesh::MeshTag, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockDef, BlockPos, Content, Face, Slide, Task, approach};
use voxelith_protocol::{EngineState, Noise, ShaftPart, WorldNoise};

use super::{Drivetrain, Shafts, Turning};
use crate::{ClientLight, render::RenderOrigin};

/// The long arm of a helve hammer, which the cams of its shaft lift and let go.
#[derive(Component, TypedBuilder)]
pub(super) struct HelveArm {
    network: u32,
    pub(super) pos: BlockPos,
    /// Turns the model, which looks to the north, the way that the block looks.
    lay: Quat,
    /// The anvil that it hits.
    anvil: BlockPos,
    /// The speed of its shaft as a multiple of that of the network.
    turn: f32,
    cams: f32,
    /// By which share of a stroke its cams sit ahead.
    phase: f32,
    /// The angle of the network at the last blow, in radians. Nothing before anybody has heard
    /// one.
    #[builder(default)]
    struck: Option<f64>,
    /// How high it is, from the anvil to the highest point.
    #[builder(default = 1.)]
    pub(super) lift: f32,
}

impl HelveArm {
    /// Where the arm turns within its block, from the middle and in blocks.
    pub(super) const PIVOT: Vec3 = Vec3::new(0., 9. / 16., 6. / 16.);
    /// How far a cam lifts the arm, in radians.
    const HIGHEST: f32 = 0.35;
    /// The share of the time between two blows in which it goes up. The rest is the fall.
    const RISE: f32 = 0.84;
    /// How quickly it comes to rest without any work.
    const EASE: f32 = 0.25;

    /// Look at a part with an arm.
    pub(super) fn new(
        network: u32,
        part: &ShaftPart,
        content: &Content,
    ) -> Self {
        let ahead = content.blocks.def(part.block).and_then(BlockDef::facing);
        let ahead = Face::from(ahead.unwrap_or_default());
        let cams = content.power.machine(part.block).map(|it| it.task);
        let (cams, phase) = match cams {
            Some(Task::Beats { cams, phase, .. }) => (cams, phase),
            _ => (1., 0.),
        };
        Self::builder()
            .network(network)
            .pos(part.pos)
            .lay(Turning::lay(ahead))
            .anvil(BlockPos(part.pos.0 + ahead.normal()))
            .turn(part.turn.abs())
            .cams(cams)
            .phase(phase)
            .build()
    }

    /// Tell how high the arm is at some share of the time from one blow to the next.
    fn height(share: f32) -> f32 {
        if share < Self::RISE {
            let up = share / Self::RISE;
            // It leaves the anvil and comes to a stop without a jerk.
            up * up * (3. - 2. * up)
        } else {
            let down = (share - Self::RISE) / (1. - Self::RISE);
            1. - down * down
        }
    }

    /// Move every arm along with its shaft. Each blow that the server tells about begins the
    /// next stroke, and an arm without any work rests in the air.
    pub(super) fn swing(
        shafts: Res<'_, Shafts>,
        (origin, light): (Res<'_, RenderOrigin>, Res<'_, ClientLight>),
        time: Res<'_, Time>,
        train: Drivetrain<'_, '_>,
        mut noises: MessageReader<'_, '_, WorldNoise>,
        mut all: Query<'_, '_, (&mut Self, &mut Transform, &mut MeshTag)>,
    ) {
        let blows = noises.read().filter(|it| it.noise == Noise::Helve);
        let blows: Vec<_> =
            blows.map(|it| it.position - DVec3::Y * 0.5).collect();
        for (mut arm, mut place, mut level) in &mut all {
            let Some(wheel) = shafts.wheels.get(&arm.network) else {
                continue;
            };
            // Another hammer can beat on the same anvil from another side.
            let side = (arm.pos.0 - arm.anvil.0).as_dvec3();
            let middle = arm.anvil.0.as_dvec3() + DVec3::splat(0.5);
            let own = |it: &DVec3| {
                BlockPos::from(*it) == arm.anvil
                    && (it - middle).dot(side) > Noise::SIDE / 2.
            };
            if blows.iter().any(own) {
                arm.struck = Some(wheel.angle);
            }
            let news = train.at(arm.pos).and_then(|it| it.engine);
            if news == Some(EngineState::Working) {
                let turned = (wheel.angle - arm.struck.unwrap_or(0.)).abs();
                let strokes = turned * f64::from(arm.turn * arm.cams) / TAU;
                // Too far away to hear them, two hammers still take turns.
                let ahead = arm.struck.map_or(arm.phase, |_| 0.);
                let strokes = strokes + f64::from(ahead);
                arm.lift = Self::height(strokes.fract() as f32);
            } else {
                let ease = approach(time.delta_secs(), Self::EASE);
                arm.lift += (1. - arm.lift) * ease;
            }
            let swing = Quat::from_rotation_x(Self::HIGHEST * arm.lift);
            let middle = arm.pos.0.as_dvec3() + DVec3::splat(0.5);
            let hung = arm.lay * (Self::PIVOT - swing * Self::PIVOT);
            let at = origin.relative(middle) + hung;
            place.set_if_neq(
                Transform::from_translation(at).with_rotation(arm.lay * swing),
            );
            level.set_if_neq(MeshTag::new(light.sample(arm.pos).into()));
        }
    }
}

/// Something that a crank moves up and down in every turn of its shaft.
#[derive(Component, TypedBuilder)]
pub(super) struct Slider {
    network: u32,
    pos: BlockPos,
    /// Turns the model, which looks to the north, the way that the block looks.
    lay: Quat,
    /// The speed of its shaft as a multiple of that of the network.
    turn: f32,
    /// How far it goes from the middle, in blocks.
    reach: f32,
}

impl Slider {
    /// Look at a part with a crank. The second one of a pair stands the other way around, and
    /// goes up while the first one goes down.
    pub(super) fn all(
        network: u32,
        part: &ShaftPart,
        slide: &Slide,
        content: &Content,
    ) -> impl Iterator<Item = Self> + use<> {
        let ahead = content.blocks.def(part.block).and_then(BlockDef::facing);
        let lay = Turning::lay(ahead.unwrap_or_default().into());
        let slider = |lay: Quat, reach: f32| {
            Self::builder()
                .network(network)
                .pos(part.pos)
                .lay(lay)
                .turn(part.turn)
                .reach(reach)
                .build()
        };
        let known = content.power.part(part.block).filter(|_| slide.pair);
        let first = known.map_or(1., |it| Self::rise(lay, it.front));
        let other = slide.pair.then(|| {
            let lay = lay * Quat::from_rotation_y(PI);
            slider(lay, -first * slide.reach)
        });
        std::iter::once(slider(lay, first * slide.reach)).chain(other)
    }

    /// Tell whether the first one of a pair goes up or down in the first quarter of a turn, so
    /// that it stays on its cam whichever way the block and its shaft look.
    ///
    /// The model of the pair shows the first one in the west. That of the shaft shows its cam
    /// in the north, where it points to the west, and the other one across from it.
    fn rise(lay: Quat, shaft: Face) -> f32 {
        let turned = Turning::lay(shaft);
        let axis = shaft.normal().as_vec3().abs();
        let above = (lay * Vec3::NEG_X).dot(turned * Vec3::NEG_Z);
        let lifts = axis.cross(turned * Vec3::NEG_X).y;
        (above * lifts).signum()
    }

    /// Follow the pin on the crank.
    pub(super) fn slide(
        shafts: Res<'_, Shafts>,
        (origin, light): (Res<'_, RenderOrigin>, Res<'_, ClientLight>),
        mut all: Query<'_, '_, (&Self, &mut Transform, &mut MeshTag)>,
    ) {
        for (it, mut place, mut level) in &mut all {
            let Some(wheel) = shafts.wheels.get(&it.network) else {
                continue;
            };
            let angle = wheel.angle_at(it.turn);
            let middle = it.pos.0.as_dvec3() + DVec3::splat(0.5);
            let at = origin.relative(middle)
                + Vec3::Y * angle.sin() as f32 * it.reach;
            place.set_if_neq(
                Transform::from_translation(at).with_rotation(it.lay),
            );
            let glow = shafts.glow(it.pos);
            level.set_if_neq(MeshTag::new(
                u32::from(light.sample(it.pos)) | glow,
            ));
        }
    }
}
