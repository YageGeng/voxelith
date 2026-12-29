//! World-camera presentation is independent of the player's interaction ray.
use bevy::{
    core_pipeline::prepass::DepthPrepass,
    light::cluster::ClusterConfig,
    math::{DQuat, DVec3},
    prelude::*,
    render::view::{DebandDither, Tonemapping},
    shape::{Aabb3d, RayCast3d},
};
use voxelith_core::{Aabb, BlockPos};
use voxelith_protocol::{PlayerPose, Posture};

use crate::{
    Motion, Settings,
    chunks::TerrainQuery,
    input::{Action, Input},
    render::RenderOrigin,
};

/// Distinguish the terrain view from any overlay camera.
#[derive(Component)]
pub struct WorldCamera;

/// Keep an absolute eye for weather and the same fluid-surface test as the player.
#[derive(Component, Deref, PartialEq)]
pub(crate) struct CameraView {
    /// Stands upright below the camera, wherever the body is.
    #[deref]
    pose: PlayerPose,
    /// How far the camera is from the eye of the body, in blocks.
    pub(crate) away: f64,
}

/// How high the camera is above the feet. It glides there when the posture changes.
#[derive(Component)]
pub(crate) struct EyeLevel {
    height: f64,
    goal: Posture,
    /// Blocks per second on the way to the present goal.
    speed: f64,
}

impl From<Posture> for EyeLevel {
    /// Begin where the eye of this posture is.
    fn from(goal: Posture) -> Self {
        Self {
            height: goal.eye_height(),
            goal,
            speed: 0.,
        }
    }
}

impl EyeLevel {
    /// Every change of the posture takes this long, however far it is.
    const SECONDS: f64 = 0.15;

    /// Go on towards the eye of this posture at an even speed.
    fn advance(&mut self, goal: Posture, seconds: f64) {
        let way = goal.eye_height() - self.height;
        if self.goal != goal {
            self.goal = goal;
            self.speed = way.abs() / Self::SECONDS;
        }
        let step = self.speed * seconds;
        self.height += way.clamp(-step, step);
    }
}

/// A world always starts in first person.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Perspective {
    #[default]
    First,
    Back,
    Front,
}

impl Perspective {
    /// Resolve the key before pointer input so the front view cancels actions immediately.
    pub(crate) fn toggle(input: Res<'_, Input>, mut view: ResMut<'_, Self>) {
        if input.just_pressed(Action::TogglePerspective) {
            *view = match *view {
                Self::First => Self::Back,
                Self::Back => Self::Front,
                Self::Front => Self::First,
            };
        }
    }
}

impl WorldCamera {
    const DISTANCE: f32 = 4.;
    const CLEARANCE: f32 = 0.1;

    /// Spawn the gameplay camera without post-processing the unlit terrain.
    pub(crate) fn spawn(
        mut commands: Commands<'_, '_>,
        settings: Res<'_, Settings>,
        motion: Res<'_, Motion>,
    ) {
        commands.spawn((
            DespawnOnExit(crate::AppState::Session),
            Self,
            CameraView {
                pose: motion.pose,
                away: 0.,
            },
            EyeLevel::from(motion.pose.posture),
            Camera3d::default(),
            DistanceFog::default(),
            Projection::Perspective(PerspectiveProjection {
                fov: settings.fov.to_radians(),
                ..default()
            }),
            // Distant edges and plants are smaller than a pixel and would shimmer with
            // every step. The terrain shader counts on exactly four samples.
            Msaa::Sample4,
            // Provides the texture for the depth that water reads.
            DepthPrepass,
            ClusterConfig::Single,
            Tonemapping::None,
            DebandDither::Disabled,
        ));
    }

    /// Find the nearest solid hit from the eight corners around the near plane.
    fn distance(
        eye: DVec3,
        rotation: DQuat,
        lens: &PerspectiveProjection,
        solids: &mut Vec<Aabb>,
        boxes: impl Fn(BlockPos, &mut Vec<Aabb>),
    ) -> f64 {
        let height = lens.near * (lens.fov * 0.5).tan();
        let half = Vec3::new(height * lens.aspect_ratio, height, lens.near);
        let direction = rotation * DVec3::Z;
        // Visit each cell in the short sweep just once, even when all rays cross it.
        let end = eye + direction * f64::from(Self::DISTANCE);
        let radius = f64::from(half.length());
        let min = (eye.min(end) - radius).floor().as_ivec3();
        let max = (eye.max(end) + radius).floor().as_ivec3();
        // Keep the sweep allocation between frames, never its previous wall contacts.
        solids.clear();
        for z in min.z..=max.z {
            for y in min.y..=max.y {
                for x in min.x..=max.x {
                    boxes(BlockPos(IVec3::new(x, y, z)), solids);
                }
            }
        }
        let axis = Dir3::new(direction.as_vec3()).expect("unit camera axis");
        let rays: [_; 8] = std::array::from_fn(|i| {
            let sign = |mask: usize| if i & mask == 0 { -1. } else { 1. };
            let offset = half * Vec3::new(sign(1), sign(2), sign(4));
            RayCast3d::new(rotation.as_quat() * offset, axis, Self::DISTANCE)
        });
        let mut length = Self::DISTANCE;
        for solid in solids {
            // Subtract in world precision before using Bevy's local-space intersection.
            let bounds = Aabb3d::from_min_max(
                (solid.min - eye).as_vec3(),
                (solid.max - eye).as_vec3(),
            );
            for ray in &rays {
                if let Some(hit) = ray.aabb_intersection_at(&bounds) {
                    length = length.min(hit - Self::CLEARANCE);
                }
            }
        }
        f64::from(length.max(0.))
    }

    /// Move only the rendered view, preserving the current eye and aim for editing.
    pub(crate) fn follow(
        (time, fixed, paused): (
            Res<'_, Time>,
            Res<'_, Time<Fixed>>,
            Res<'_, crate::Paused>,
        ),
        motion: Res<'_, Motion>,
        origin: Res<'_, RenderOrigin>,
        perspective: Res<'_, Perspective>,
        // Borrow the collision scene and its reusable sweep storage together.
        (terrain, mut solids): (TerrainQuery<'_>, Local<'_, Vec<Aabb>>),
        camera: Single<
            '_,
            '_,
            (&mut Transform, &Projection, &mut CameraView, &mut EyeLevel),
            With<Self>,
        >,
    ) {
        let (mut transform, projection, mut view, mut level) =
            camera.into_inner();
        let mut pose = motion.interpolated(&fixed);
        // Glide to where the eye of the body already is.
        if !paused.0 {
            level.advance(pose.posture, time.delta_secs_f64());
        }
        pose.posture = Posture::Standing;
        pose.position.y += level.height - pose.posture.eye_height();
        // Use the same unfiltered mouse angles as the eye ray.
        let mut rotation = motion.pose.rotation();
        let mut away = 0.;
        if *perspective != Perspective::First
            && let Projection::Perspective(lens) = projection
        {
            if *perspective == Perspective::Front {
                // A half turn around local Y preserves the up axis even at the poles.
                rotation *= DQuat::from_rotation_y(std::f64::consts::PI);
            }
            away = Self::distance(
                pose.eye(),
                rotation,
                lens,
                &mut solids,
                |pos, out| terrain.collision_boxes(pos, out),
            );
            pose.position += rotation * DVec3::Z * away;
        }
        // A stationary camera does not need transform propagation on every frame.
        view.set_if_neq(CameraView { pose, away });
        transform.set_if_neq(
            Transform::from_translation(origin.relative(pose.eye()))
                .with_rotation(rotation.as_quat()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Motion, tests::Harness};
    use voxelith_core::ShapeBox;

    /// Drive the real world binding, including a held frame and the return to first person.
    #[test]
    fn perspective_cycles() {
        let Harness(mut app, _peer) = Harness::new();
        app.update();
        assert_eq!(*app.world().resource::<Perspective>(), Perspective::First);
        for expected in
            [Perspective::Back, Perspective::Front, Perspective::First]
        {
            Harness::press_key(&mut app, KeyCode::F5);
            app.update();
            app.update();
            assert_eq!(*app.world().resource::<Perspective>(), expected);
            Harness::release_key(&mut app, KeyCode::F5);
            app.update();
        }
        // A later world must not inherit the view selected just before leaving.
        app.insert_resource(Perspective::Front);
        app.world_mut()
            .resource_mut::<NextState<crate::AppState>>()
            .set(crate::AppState::MainMenu);
        app.update();
        assert!(!app.world().contains_resource::<Perspective>());
    }

    /// The eye glides between all postures in the same time, and never jumps.
    #[test]
    fn eyes_glide_between_all_postures() {
        let all = [Posture::Standing, Posture::Sneaking, Posture::Swimming];
        for from in all {
            for to in all {
                let mut level = EyeLevel::from(from);
                let way = to.eye_height() - from.eye_height();
                for step in 1..=20 {
                    level.advance(to, 0.01);
                    let part = (f64::from(step) / 15.).min(1.);
                    let height = from.eye_height() + way * part;
                    assert!((level.height - height).abs() < 1e-6, "{step}");
                }
            }
        }
        // Whoever turns around on the way does not jump either.
        let mut level = EyeLevel::from(Posture::Standing);
        level.advance(Posture::Swimming, 0.1);
        let before = level.height;
        level.advance(Posture::Standing, 0.01);
        assert!((0. ..0.1).contains(&(level.height - before)));
    }

    /// The terrain shader spreads plants over four samples and reads the depth behind water.
    #[test]
    fn camera_provides_samples_and_the_depth_behind_water() {
        let Harness(mut app, _peer) = Harness::bundled(None);
        app.update();
        let world = app.world_mut();
        let samples = world
            .query_filtered::<&Msaa, (With<WorldCamera>, With<DepthPrepass>)>()
            .single(world);
        assert_eq!(samples.unwrap(), &Msaa::Sample4);
    }

    /// Both orbit directions keep the eye centered and the camera upright at nonzero pitch.
    #[test]
    fn third_person_distances() {
        let Harness(mut app, _peer) = Harness::bundled(None);
        // An unmarked 3D camera must neither disable following nor move with the player.
        let other = app.world_mut().spawn(Camera3d::default()).id();
        for (view, offset, sign) in [
            (Perspective::First, 0., 1.),
            (Perspective::Back, -4., 1.),
            (Perspective::Front, 4., -1.),
        ] {
            app.insert_resource(view);
            app.update();
            let world = app.world_mut();
            let player = world.resource::<Motion>();
            let look = player.pose.look();
            let expected = (player.pose.eye() + look * offset).as_vec3();
            let camera = world
                .query_filtered::<&Transform, With<WorldCamera>>()
                .single(world)
                .unwrap();
            assert!(camera.translation.abs_diff_eq(expected, 1e-5), "{view:?}");
            assert!(
                camera
                    .forward()
                    .as_vec3()
                    .abs_diff_eq((look * sign).as_vec3(), 1e-5)
            );
            assert!(camera.up().y > 0.);
            assert_eq!(
                *world.get::<Transform>(other).unwrap(),
                Transform::IDENTITY
            );
        }
    }

    /// The near-plane corners must clear partial shapes and oblique tunnel walls.
    #[test]
    fn camera_stays_out_of_walls() {
        let lens = PerspectiveProjection {
            fov: 70_f32.to_radians(),
            aspect_ratio: 16. / 9.,
            ..default()
        };
        let eye = DVec3::new(0.5, 2.62, 0.5);
        // Reuse the same storage across different obstacles to catch stale contacts.
        let mut solids = Vec::new();
        let mut distance = |rotation, blocks: fn(IVec3) -> Option<ShapeBox>| {
            WorldCamera::distance(
                eye,
                rotation,
                &lens,
                &mut solids,
                |pos, out| {
                    if let Some(shape) = blocks(pos.0) {
                        out.push(shape.to_aabb(pos));
                    }
                },
            )
        };
        assert!((distance(DQuat::IDENTITY, |_| None) - 4.).abs() < 1e-6);
        let wall =
            distance(DQuat::IDENTITY, |p| (p.z == 2).then_some(ShapeBox::FULL));
        assert!((1.29..=1.401).contains(&wall), "{wall}");
        let tunnel = |p: IVec3| {
            (p.x != 0 || !(1..=2).contains(&p.y)).then_some(ShapeBox::FULL)
        };
        assert!((distance(DQuat::IDENTITY, tunnel) - 4.).abs() < 1e-6);
        let oblique = distance(DQuat::from_rotation_y(0.11), tunnel);
        assert!((3.0..3.45).contains(&oblique), "{oblique}");
        let ceiling = distance(DQuat::from_rotation_x(-0.65), tunnel);
        assert!((0.2..0.49).contains(&ceiling), "{ceiling}");
        let slab = |p: IVec3| {
            (p.z == 2 && p.y == 2).then_some(ShapeBox {
                min: [0; 3],
                max: [16, 8, 16],
            })
        };
        assert!((distance(DQuat::IDENTITY, slab) - 4.).abs() < 1e-6);
        let grazing = distance(DQuat::from_rotation_x(0.04), slab);
        assert!((1.28..1.43).contains(&grazing), "{grazing}");
    }
}
