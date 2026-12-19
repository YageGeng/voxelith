use bevy::{
    input::mouse::AccumulatedMouseMotion,
    math::{DQuat, DVec3},
    prelude::*,
    render::view::{DebandDither, Tonemapping},
    window::{CursorGrabMode, CursorOptions},
};
use voxelith_core::{BlockPos, ChunkPos};
use voxelith_protocol::{Correction, PlayerMove, PlayerPose};

use crate::{boot::ClientState, chunks::TerrainQuery, render::RenderOrigin};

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
                    // Follow the origin established during mirroring.
                    .in_set(crate::climate::ClientSet::Present)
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
    direction: DVec3,
    sprint: bool,
    toggle_fly: bool,
}

/// Local simulation is independent of the server's replicated pose.
#[derive(Resource)]
pub struct Motion {
    pub pose: PlayerPose,
    vertical_speed: f64,
    flying: bool,
}

impl From<DVec3> for Motion {
    /// Start at the accepted feet position, looking slightly below the horizon.
    fn from(position: DVec3) -> Self {
        // Position-only callers retain the original default orientation.
        Self::from(PlayerPose {
            position,
            yaw: 0.,
            pitch: -0.265,
        })
    }
}

impl From<PlayerPose> for Motion {
    /// Start a session with the server's full saved pose and no residual motion.
    fn from(pose: PlayerPose) -> Self {
        Self {
            pose,
            vertical_speed: 0.,
            flying: false,
        }
    }
}

impl Motion {
    const GRAVITY: f64 = 32.;
    const JUMP: f64 = 9.;
    // Separate swimming speed and collision probes from the integration constants.
    const WATER_SPEED: f64 = 0.5;
    const GROUND_PROBE: f64 = 0.001;
    const WADE_DEPTH: f64 = 1.;
    const WATER_GRAVITY: f64 = 8.;
    const SINK: f64 = 2.;
    const SWIM_UP: f64 = 3.;
    const WALK: f64 = 4.3;
    // Tuned up from 5.6 after playtesting; must stay below the server's
    // 20 blocks/s horizontal movement budget.
    const SPRINT: f64 = 8.0;
    const FLY: f64 = 10.;
    const SENSITIVITY: f32 = 0.002;

    /// Locate the feet using floor division even on the negative side of spawn.
    pub fn chunk(&self) -> ChunkPos {
        BlockPos(self.pose.position.floor().as_ivec3()).chunk()
    }

    /// Integrate one fixed interval, sliding along blocked axes.
    fn step(
        &mut self,
        input: MoveInput,
        dt: f64,
        is_solid: impl Fn(BlockPos) -> bool,
        is_fluid: impl Fn(BlockPos) -> bool,
    ) {
        if input.toggle_fly {
            self.flying = !self.flying;
            self.vertical_speed = 0.;
        }
        let body = PlayerPose::bounds_at(self.pose.position);
        // Rotate in simulation precision even though the input angle is f32.
        let rotation = DQuat::from_rotation_y(f64::from(self.pose.yaw));
        let mut direction = rotation * input.direction;
        let delta = if self.flying {
            direction.normalize_or_zero() * Self::FLY * dt
        } else {
            let jump = direction.y > 0.;
            direction.y = 0.;
            let wet = body.intersects(&is_fluid);
            let speed = if input.sprint {
                Self::SPRINT
            } else {
                Self::WALK
            };
            let mut delta = direction.normalize_or_zero() * speed * dt;
            if wet {
                delta *= Self::WATER_SPEED;
            }
            // Continue a stroke against a one-block bank until the feet clear it.
            // Without this extension air gravity stops the climb just above water.
            let climbing = !wet
                && jump
                && self.vertical_speed > 0.
                && PlayerPose::bounds_at(
                    self.pose.position - DVec3::Y * Self::WADE_DEPTH,
                )
                .intersects(is_fluid)
                && body.sweep(delta, &is_solid).1.any();
            delta.y = if wet || climbing {
                self.swim(jump, dt)
            } else {
                // Probe only when jumping so the first tick after spawn can jump too.
                if jump
                    && self.vertical_speed == 0.
                    && body
                        .sweep(DVec3::NEG_Y * Self::GROUND_PROBE, &is_solid)
                        .1
                        .y
                {
                    self.vertical_speed = Self::JUMP;
                }
                // Integrate average velocity so the apex is independent of tick size.
                let rise =
                    (self.vertical_speed - 0.5 * Self::GRAVITY * dt) * dt;
                self.vertical_speed -= Self::GRAVITY * dt;
                rise
            };
            delta
        };
        let (applied, blocked) = body.sweep(delta, is_solid);
        self.pose.position += applied;
        if blocked.y {
            self.vertical_speed = 0.;
        }
    }

    /// Limit even the first submerged tick after a long fall to the sink speed.
    fn swim(&mut self, jump: bool, dt: f64) -> f64 {
        if jump {
            self.vertical_speed = Self::SWIM_UP;
            return self.vertical_speed * dt;
        }
        let start = self.vertical_speed.max(-Self::SINK);
        self.vertical_speed =
            (start - Self::WATER_GRAVITY * dt).max(-Self::SINK);
        (start + self.vertical_speed) * 0.5 * dt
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
        let down = |key| f64::from(keys.pressed(key));
        input.direction = DVec3::new(
            down(KeyCode::KeyD) - down(KeyCode::KeyA),
            down(KeyCode::Space)
                - f64::from(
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
            motion.step(
                *input,
                time.delta_secs_f64(),
                |pos| terrain.solid(pos),
                |pos| terrain.fluid(pos),
            );
            // Match the server's continuous AABB limit, including flight above terrain.
            let limit = (f64::from(terrain.bounds.border.0)
                - PlayerPose::HALF_WIDTH)
                .max(0.);
            let feet = &mut motion.pose.position;
            feet.x = feet.x.clamp(-limit, limit);
            feet.z = feet.z.clamp(-limit, limit);
            input.toggle_fly = false;
        }
        if let Some(message) = last.changed(motion.pose) {
            moves.write(message);
        }
    }

    /// Share the world-space view rotation between picking and rendering.
    pub(crate) fn view_rotation(&self) -> DQuat {
        DQuat::from_rotation_y(f64::from(self.pose.yaw))
            * DQuat::from_rotation_x(f64::from(self.pose.pitch))
    }

    /// Spawn the gameplay camera without post-processing the unlit terrain.
    pub fn spawn(mut commands: Commands<'_, '_>) {
        // Re-entering play starts a new stream even at the same spawn.
        commands.insert_resource(LastSent::default());
        commands.spawn((
            Camera3d::default(),
            // MSAA can shade outside subpixel faces far beyond the atlas gutter.
            Msaa::Off,
            Tonemapping::None,
            DebandDither::Disabled,
        ));
    }

    /// Follow the final simulated pose before casting this frame's ray.
    pub fn follow(
        motion: Res<'_, Self>,
        origin: Res<'_, RenderOrigin>,
        mut camera: Single<'_, '_, &mut Transform, With<Camera3d>>,
    ) {
        // Defer even the initial transform until the spawn's origin is current.
        **camera =
            Transform::from_translation(origin.relative(motion.pose.eye()))
                .with_rotation(motion.view_rotation().as_quat());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        boot::Registry,
        chunks::{ClientChunks, WorldBounds},
    };
    use std::path::Path;
    use voxelith_core::{BlockId, BlockRegistry, ChunkStorage};

    /// Idle ticks are silent while each independent pose component triggers a move.
    #[test]
    fn sends_first_pose_and_only_changes() {
        let mut last = LastSent::default();
        let mut pose = Motion::from(DVec3::ZERO).pose;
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
        let start = DVec3::new(-0.5, 64., 0.5);
        let mut time = Time::<Fixed>::from_hz(60.);
        time.advance_by(time.timestep());
        let mut app = App::new();
        app.init_resource::<ClientChunks>()
            .insert_resource(WorldBounds {
                border: voxelith_core::WorldBorder(100),
            })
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

    /// Drive the fixed-step system against real negotiated block definitions.
    struct Pool(App);

    impl Pool {
        /// Keep the player in a single layer while exercising boundary and fluid queries.
        fn new(block: &str, direction: DVec3) -> Self {
            let registry =
                BlockRegistry::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                    .unwrap();
            let id = registry.id(block).unwrap();
            let mut chunks = ClientChunks::default();
            chunks.0.insert(
                ChunkPos(IVec3::ZERO),
                ChunkStorage::Uniform(id).into(),
            );
            let mut time = Time::<Fixed>::from_hz(60.);
            time.advance_by(time.timestep());
            let mut app = App::new();
            app.insert_resource(chunks)
                .insert_resource(Registry(registry))
                .insert_resource(WorldBounds {
                    border: voxelith_core::WorldBorder(10),
                })
                .insert_resource(Motion::from(DVec3::splat(8.)))
                .insert_resource(MoveInput {
                    direction,
                    ..default()
                })
                .insert_resource(time)
                .init_resource::<LastSent>()
                .add_message::<PlayerMove>()
                .add_systems(Update, Motion::simulate);
            Self(app)
        }

        /// Return the feet after a known number of 60 Hz steps.
        fn advance(&mut self, ticks: usize) -> DVec3 {
            for _ in 0..ticks {
                self.0.update();
            }
            self.0.world().resource::<Motion>().pose.position
        }
    }

    /// Jump remains effective when only the edge of the body touches water.
    #[test]
    fn swim_up_in_water() {
        let mut pool = Pool::new("core:air", DVec3::Y);
        let world = pool.0.world_mut();
        let water = world
            .resource::<Registry>()
            .0
            .id("base:water-fresh")
            .unwrap();
        let pos = BlockPos(IVec3::new(7, 8, 7));
        let mut chunks = world.resource_mut::<ClientChunks>();
        std::sync::Arc::make_mut(chunks.0.get_mut(&pos.chunk()).unwrap())
            .set(pos.local(), water);
        assert!((pool.advance(10).y - 8.5).abs() < 1e-6);
    }

    /// Hold forward and jump through the waterline and onto a one-block bank.
    #[test]
    fn swim_onto_bank() {
        let mut motion = Motion::from(DVec3::new(0.7, 7.5, 0.5));
        let input = MoveInput {
            direction: DVec3::X + DVec3::Y,
            ..default()
        };
        for _ in 0..60 {
            motion.step(
                input,
                1. / 60.,
                |p| p.0.x >= 1 && p.0.y <= 8,
                |p| p.0.x < 1 && p.0.y < 8,
            );
        }
        assert!(motion.pose.position.x > 1.);
        assert!(motion.pose.position.y >= 9.);
    }

    /// Check both initial acceleration and terminal speed in salt water.
    #[test]
    fn sinks_slowly_in_water() {
        let mut pool = Pool::new("base:water-salt", DVec3::ZERO);
        assert!((pool.advance(15).y - 7.75).abs() < 1e-6);
        assert!((pool.advance(60).y - 5.75).abs() < 1e-6);
    }

    /// Normalizing movement input must not cancel the water slowdown.
    #[test]
    fn half_speed_in_water() {
        let mut pool = Pool::new("base:water-fresh", DVec3::NEG_X);
        assert!((pool.advance(60).x - 5.85).abs() < 1e-6);
    }

    /// A missing neighbor cannot let the player body cross either wall.
    #[test]
    fn border_blocks_walking() {
        let mut pool = Pool::new("core:air", DVec3::X);
        assert!((pool.advance(30).x - 9.7).abs() < 1e-6);
        pool.0.world_mut().resource_mut::<Motion>().pose.position.x = -9.;
        pool.0.world_mut().resource_mut::<MoveInput>().direction = DVec3::NEG_X;
        pool.0.world_mut().resource_mut::<ClientChunks>().0.insert(
            ChunkPos(IVec3::NEG_X),
            ChunkStorage::Uniform(BlockId::AIR).into(),
        );
        assert!((pool.advance(15).x + 9.7).abs() < 1e-6);
    }

    /// Yaw rotates horizontal input while pitch never changes walking speed.
    #[test]
    fn diagonal_sprint_follows_yaw() {
        let mut motion = Motion::from(DVec3::Y);
        motion.pose.yaw = std::f32::consts::FRAC_PI_2;
        let input = MoveInput {
            direction: DVec3::X + DVec3::NEG_Z,
            sprint: true,
            ..default()
        };
        motion.step(input, 1., |p| p.0.y == 0, |_| false);
        let expected = DVec3::Y
            + (DVec3::NEG_X + DVec3::NEG_Z).normalize() * Motion::SPRINT;
        assert!(motion.pose.position.distance(expected) < 0.001);
    }

    /// Walking for one second must cover the specified distance without sinking.
    #[test]
    fn walk_speed_on_ground() {
        let mut motion = Motion::from(DVec3::Y);
        for _ in 0..60 {
            motion.step(
                MoveInput {
                    direction: DVec3::NEG_Z,
                    ..default()
                },
                1. / 60.,
                |p| p.0.y == 0,
                |_| false,
            );
        }
        assert!(motion.pose.position.distance(DVec3::new(0., 1., -4.3)) < 0.05);
    }

    /// Each tick must advance the far coordinate by a fraction of a block.
    #[test]
    fn walk_one_second_far_from_origin() {
        let start = DVec3::new(29_000_000., 1., 0.);
        let mut motion = Motion::from(start);
        let input = MoveInput {
            direction: DVec3::X,
            ..default()
        };
        for _ in 0..60 {
            motion.step(input, 1. / 60., |p| p.0.y == 0, |_| false);
        }
        assert!(
            (motion.pose.position - start).abs_diff_eq(DVec3::X * 4.3, 0.01)
        );
    }

    /// Compare the sampled peak with the ballistic height and check landing.
    #[test]
    fn jump_apex() {
        let mut motion = Motion::from(DVec3::Y);
        let mut peak = 0_f64;
        for tick in 0..60 {
            let direction = if tick == 0 { DVec3::Y } else { DVec3::ZERO };
            motion.step(
                MoveInput {
                    direction,
                    ..default()
                },
                1. / 60.,
                |p| p.0.y == 0,
                |_| false,
            );
            peak = peak.max(motion.pose.position.y - 1.);
        }
        assert!((peak - 1.27).abs() < 0.05);
        assert_eq!(motion.pose.position, DVec3::Y);
    }

    /// Toggling mid-fall must stop gravity until flight is turned off again.
    #[test]
    fn fly_toggle_ignores_gravity() {
        let mut motion = Motion::from(DVec3::Y * 10.);
        let toggle = MoveInput {
            toggle_fly: true,
            ..default()
        };
        motion.step(default(), 0.1, |_| false, |_| false);
        let start = motion.pose.position;
        motion.step(toggle, 0.1, |_| false, |_| false);
        motion.step(default(), 0.1, |_| false, |_| false);
        assert_eq!(motion.pose.position, start);
        motion.step(toggle, 0.1, |_| false, |_| false);
        assert!(motion.pose.position.y < start.y);
    }
}
