use bevy::{
    input::mouse::AccumulatedMouseMotion,
    prelude::*,
    render::view::{DebandDither, Tonemapping},
    window::{CursorGrabMode, CursorOptions},
};
use voxelith_core::{BlockPos, ChunkPos};
use voxelith_protocol::{Correction, PlayerMove, PlayerPose};

use crate::{
    boot::ClientState,
    chunks::{ClientChunks, TerrainQuery},
};

pub struct PlayerPlugin;

impl Plugin for PlayerPlugin {
    /// Sample once per frame and follow the last fixed step before targeting.
    fn build(&self, app: &mut App) {
        app.insert_resource(Time::<Fixed>::from_hz(60.))
            .init_resource::<MoveInput>()
            .add_systems(OnEnter(ClientState::Playing), Motion::spawn)
            .add_systems(
                RunFixedMainLoop,
                Motion::sample
                    .in_set(RunFixedMainLoopSystems::BeforeFixedMainLoop)
                    .run_if(in_state(ClientState::Playing)),
            )
            .add_systems(
                FixedUpdate,
                Motion::simulate.run_if(in_state(ClientState::Playing)),
            )
            .add_systems(
                Update,
                Motion::follow
                    .after(ClientChunks::apply_messages)
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

#[derive(Resource, Default)]
struct LastSent(Option<PlayerPose>);

impl LastSent {
    /// Emit the initial pose and subsequent changes, including turns in place.
    fn changed(&mut self, pose: PlayerPose) -> Option<PlayerMove> {
        if self.0 == Some(pose) {
            return None;
        }
        self.0 = Some(pose);
        Some(PlayerMove {
            position: pose.position,
            yaw: pose.yaw,
            pitch: pose.pitch,
        })
    }
}

#[derive(Resource, Default, Copy, Clone)]
pub struct MoveInput {
    direction: Vec3,
    sprint: bool,
    toggle_fly: bool,
}

/// Local simulation is independent of the server's replicated pose.
#[derive(Resource)]
pub struct Motion {
    pub pose: PlayerPose,
    vertical_speed: f32,
    flying: bool,
}

impl From<Vec3> for Motion {
    /// Start at the accepted feet position, looking slightly below the horizon.
    fn from(position: Vec3) -> Self {
        Self {
            pose: PlayerPose {
                position,
                yaw: 0.,
                pitch: -0.265,
            },
            vertical_speed: 0.,
            flying: false,
        }
    }
}

impl Motion {
    const GRAVITY: f32 = 32.;
    const JUMP: f32 = 9.;
    const WALK: f32 = 4.3;
    // Tuned up from 5.6 after playtesting; must stay below the server's
    // 20 blocks/s horizontal movement budget.
    const SPRINT: f32 = 8.0;
    const FLY: f32 = 10.;
    const SENSITIVITY: f32 = 0.002;

    /// Locate the feet using floor division even on the negative side of spawn.
    pub fn chunk(&self) -> ChunkPos {
        BlockPos(self.pose.position.floor().as_ivec3()).chunk()
    }

    /// Integrate one fixed interval, sliding along blocked axes.
    fn step(
        &mut self,
        input: MoveInput,
        dt: f32,
        is_solid: impl Fn(BlockPos) -> bool,
    ) {
        if input.toggle_fly {
            self.flying = !self.flying;
            self.vertical_speed = 0.;
        }
        let body = PlayerPose::bounds_at(self.pose.position);
        let mut direction = input.direction;
        let delta = if self.flying {
            direction.normalize_or_zero() * Self::FLY * dt
        } else {
            // Probe only when jumping so the first tick after spawn can jump too.
            if direction.y > 0.
                && self.vertical_speed == 0.
                && body.sweep(Vec3::NEG_Y * 0.001, &is_solid).1.y
            {
                self.vertical_speed = Self::JUMP;
            }
            direction.y = 0.;
            let speed = if input.sprint {
                Self::SPRINT
            } else {
                Self::WALK
            };
            let mut delta = direction.normalize_or_zero() * speed * dt;
            // Integrate average velocity so the apex is independent of tick size.
            delta.y = (self.vertical_speed - 0.5 * Self::GRAVITY * dt) * dt;
            self.vertical_speed -= Self::GRAVITY * dt;
            delta
        };
        let world_delta = Quat::from_rotation_y(self.pose.yaw) * delta;
        let (applied, blocked) = body.sweep(world_delta, is_solid);
        self.pose.position += applied;
        if blocked.y {
            self.vertical_speed = 0.;
        }
    }

    /// Apply corrections and sample mouse and keyboard once per rendered frame.
    pub fn sample(
        mut motion: ResMut<'_, Self>,
        mut input: ResMut<'_, MoveInput>,
        mut corrections: MessageReader<'_, '_, Correction>,
        keys: Res<'_, ButtonInput<KeyCode>>,
        mouse: Res<'_, AccumulatedMouseMotion>,
        cursor: Single<'_, '_, &CursorOptions>,
    ) {
        if let Some(correction) = corrections.read().last() {
            motion.pose.position = correction.position;
            motion.vertical_speed = 0.;
        }
        if cursor.grab_mode != CursorGrabMode::Locked
            || keys.pressed(KeyCode::Escape)
        {
            *input = default();
            return;
        }
        motion.pose.yaw -= mouse.delta.x * Self::SENSITIVITY;
        motion.pose.pitch = (motion.pose.pitch
            - mouse.delta.y * Self::SENSITIVITY)
            .clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
        let down = |key| f32::from(keys.pressed(key));
        input.direction = Vec3::new(
            down(KeyCode::KeyD) - down(KeyCode::KeyA),
            down(KeyCode::Space)
                - f32::from(
                    keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]),
                ),
            down(KeyCode::KeyS) - down(KeyCode::KeyW),
        );
        input.sprint =
            keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
        // A frame may run zero or several fixed ticks. Consume each toggle once.
        input.toggle_fly ^= keys.just_pressed(KeyCode::KeyF);
    }

    /// Wait for real terrain before integrating, but always send the first pose.
    fn simulate(
        mut motion: ResMut<'_, Self>,
        mut input: ResMut<'_, MoveInput>,
        time: Res<'_, Time<Fixed>>,
        terrain: TerrainQuery<'_>,
        mut last: ResMut<'_, LastSent>,
        mut moves: MessageWriter<'_, PlayerMove>,
    ) {
        let own = motion.chunk();
        let below = ChunkPos(own.0 - IVec3::Y);
        // Out-of-world layers are air and never arrive over the wire.
        if [own, below]
            .into_iter()
            .all(|p| !p.in_world() || terrain.chunks.0.contains_key(&p))
        {
            motion.step(*input, time.delta_secs(), |pos| terrain.solid(pos));
            input.toggle_fly = false;
        }
        if let Some(message) = last.changed(motion.pose) {
            moves.write(message);
        }
    }

    /// Use the same eye and view direction for rendering and picking.
    fn view(&self) -> Transform {
        Transform::from_translation(self.pose.eye()).with_rotation(
            Quat::from_rotation_y(self.pose.yaw)
                * Quat::from_rotation_x(self.pose.pitch),
        )
    }

    /// Spawn the gameplay camera without post-processing the unlit terrain.
    pub fn spawn(mut commands: Commands<'_, '_>, motion: Res<'_, Self>) {
        // Re-entering play starts a new stream even at the same spawn.
        commands.insert_resource(LastSent::default());
        commands.spawn((
            Camera3d::default(),
            // MSAA can shade outside subpixel faces far beyond the atlas gutter.
            Msaa::Off,
            Tonemapping::None,
            DebandDither::Disabled,
            motion.view(),
        ));
    }

    /// Follow the final simulated pose before casting this frame's ray.
    pub fn follow(
        motion: Res<'_, Self>,
        mut camera: Single<'_, '_, &mut Transform, With<Camera3d>>,
    ) {
        **camera = motion.view();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{boot::Registry, chunks::ClientChunks};
    use std::path::Path;
    use voxelith_core::{BlockId, BlockRegistry, ChunkStorage};

    /// Idle ticks are silent while each independent pose component triggers a move.
    #[test]
    fn sends_first_pose_and_only_changes() {
        let mut last = LastSent::default();
        let mut pose = Motion::from(Vec3::ZERO).pose;
        assert!(last.changed(pose).is_some());
        assert!(last.changed(pose).is_none());
        pose.yaw += 1.;
        assert!(last.changed(pose).is_some());
        pose.pitch += 0.1;
        assert!(last.changed(pose).is_some());
        pose.position.x += 1.;
        assert!(last.changed(pose).is_some());
        assert!(last.changed(pose).is_none());
    }

    /// Pending snapshots must stop gravity even at a negative chunk boundary.
    #[test]
    fn waits_for_both_chunks_before_falling() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let start = Vec3::new(-0.5, 64., 0.5);
        let mut time = Time::<Fixed>::from_hz(60.);
        time.advance_by(time.timestep());
        let mut app = App::new();
        app.init_resource::<ClientChunks>()
            .init_resource::<LastSent>()
            .init_resource::<MoveInput>()
            .insert_resource(Registry(BlockRegistry::load(root).unwrap()))
            .insert_resource(time)
            .insert_resource(Motion::from(start))
            .add_message::<PlayerMove>()
            .add_systems(Update, Motion::simulate);
        for y in [2, 1] {
            app.update();
            assert_eq!(app.world().resource::<Motion>().pose.position, start);
            app.world_mut().resource_mut::<ClientChunks>().0.insert(
                ChunkPos(IVec3::new(-1, y, 0)),
                ChunkStorage::Uniform(BlockId::AIR).into(),
            );
        }
        app.update();
        assert!(app.world().resource::<Motion>().pose.position.y < start.y);
    }

    /// Yaw rotates horizontal input while pitch never changes walking speed.
    #[test]
    fn diagonal_sprint_follows_yaw() {
        let mut motion = Motion::from(Vec3::Y);
        motion.pose.yaw = std::f32::consts::FRAC_PI_2;
        let input = MoveInput {
            direction: Vec3::X + Vec3::NEG_Z,
            sprint: true,
            ..default()
        };
        motion.step(input, 1., |p| p.0.y == 0);
        let expected =
            Vec3::Y + (Vec3::NEG_X + Vec3::NEG_Z).normalize() * Motion::SPRINT;
        assert!(motion.pose.position.distance(expected) < 0.001);
    }

    /// Walking for one second must cover the specified distance without sinking.
    #[test]
    fn walk_speed_on_ground() {
        let mut motion = Motion::from(Vec3::Y);
        for _ in 0..60 {
            motion.step(
                MoveInput {
                    direction: Vec3::NEG_Z,
                    ..default()
                },
                1. / 60.,
                |p| p.0.y == 0,
            );
        }
        assert!(motion.pose.position.distance(Vec3::new(0., 1., -4.3)) < 0.05);
    }

    /// Compare the sampled peak with the ballistic height and check landing.
    #[test]
    fn jump_apex() {
        let mut motion = Motion::from(Vec3::Y);
        let mut peak = 0_f32;
        for tick in 0..60 {
            let direction = if tick == 0 { Vec3::Y } else { Vec3::ZERO };
            motion.step(
                MoveInput {
                    direction,
                    ..default()
                },
                1. / 60.,
                |p| p.0.y == 0,
            );
            peak = peak.max(motion.pose.position.y - 1.);
        }
        assert!((peak - 1.27).abs() < 0.05);
        assert_eq!(motion.pose.position, Vec3::Y);
    }

    /// Toggling mid-fall must stop gravity until flight is turned off again.
    #[test]
    fn fly_toggle_ignores_gravity() {
        let mut motion = Motion::from(Vec3::Y * 10.);
        let toggle = MoveInput {
            toggle_fly: true,
            ..default()
        };
        motion.step(default(), 0.1, |_| false);
        let start = motion.pose.position;
        motion.step(toggle, 0.1, |_| false);
        motion.step(default(), 0.1, |_| false);
        assert_eq!(motion.pose.position, start);
        motion.step(toggle, 0.1, |_| false);
        assert!(motion.pose.position.y < start.y);
    }
}
