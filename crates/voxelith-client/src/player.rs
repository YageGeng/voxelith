use crate::session::SessionResources;
use bevy::{
    ecs::system::SystemParam,
    input::mouse::AccumulatedMouseMotion,
    math::{DQuat, DVec3},
    prelude::*,
    window::{CursorGrabMode, CursorOptions},
};
use typed_builder::TypedBuilder;
use voxelith_core::{Aabb, BlockPos, CHUNK_SIZE, ChunkPos, Hull, ShapeBox};
use voxelith_protocol::{Correction, PlayerMove, PlayerPose};

use crate::{
    ClientSet, ClientState, Settings,
    animals::Arms,
    chunks::TerrainQuery,
    input::{Action, Input},
    view::{Perspective, WorldCamera},
    vitals::LocalVitals,
};

pub struct PlayerPlugin;

impl Plugin for PlayerPlugin {
    /// Sample once per frame and present the interpolated pose after targeting.
    fn build(&self, app: &mut App) {
        // The server uses this cadence to account for batched movement.
        app.session_resource::<MoveInput>()
            // Perspective belongs to a single world.
            .session_resource::<Perspective>()
            // Each session must send its first pose even when the spawn is unchanged.
            .session_resource::<LastSent>()
            .session_cleanup::<Motion>()
            .insert_resource(Time::<Fixed>::from_hz(PlayerPose::MOVEMENT_HZ))
            .add_systems(OnEnter(ClientState::Playing), WorldCamera::spawn)
            .add_systems(
                Update,
                (
                    Perspective::toggle.in_set(ClientSet::Input),
                    // Follow the origin established during mirroring.
                    WorldCamera::follow.in_set(ClientSet::Present),
                ),
            )
            .add_systems(
                RunFixedMainLoop,
                // Read this frame's replicas before sampling or running any fixed ticks.
                Motion::sample
                    .after(LocalVitals::sync)
                    .after(Arms::sync)
                    .in_set(RunFixedMainLoopSystems::BeforeFixedMainLoop)
                    .run_if(in_state(ClientState::Playing)),
            )
            .add_systems(
                FixedUpdate,
                // Freeze prediction during pauses and death while still reading corrections.
                Motion::simulate
                    .run_if(in_state(ClientState::Playing))
                    .run_if(LocalVitals::alive)
                    .run_if(not(crate::Paused::is_paused)),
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
        Some(PlayerMove(pose))
    }
}

#[derive(Resource, Default, Copy, Clone, TypedBuilder)]
#[builder(field_defaults(default))]
struct MoveInput {
    direction: DVec3,
    sprint: bool,
    /// An animal in the arms slows down on foot and in flight.
    laden: bool,
    toggle_fly: bool,
}

/// Sample keyboard and mouse against the same capture and survival state.
#[derive(SystemParam)]
struct Controls<'w, 's> {
    input: Res<'w, Input>,
    mouse: Res<'w, AccumulatedMouseMotion>,
    settings: Res<'w, Settings>,
    cursor: Single<'w, 's, &'static CursorOptions>,
    vitals: Res<'w, LocalVitals>,
    paused: Res<'w, crate::Paused>,
    arms: Res<'w, Arms>,
}

/// Local simulation is independent of the server's replicated pose.
/// The camera and avatar share interpolation without changing the authoritative eye.
#[derive(Resource, TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct Motion {
    pub pose: PlayerPose,
    // A spawn or authoritative correction has no previous prediction to blend.
    #[builder(default)]
    previous: Option<DVec3>,
    #[builder(default)]
    vertical_speed: f64,
    #[builder(default)]
    flying: bool,
    // Retain the actual downward contact, including successful automatic steps.
    #[builder(default)]
    pub(crate) grounded: bool,
    /// How high the feet were when something last carried them.
    #[builder(default = pose.position.y)]
    footing: f64,
    /// The part of the usual speed that the cold leaves over.
    #[builder(default = 1.)]
    pace: f64,
}

impl From<PlayerPose> for Motion {
    /// Start a session with the server's full saved pose and no residual motion.
    fn from(pose: PlayerPose) -> Self {
        Self::builder().pose(pose).build()
    }
}

/// Share the starting body and terrain probes across a single collision step.
struct StepTerrain<B, F> {
    hull: Hull,
    boxes: B,
    fluid: F,
}

impl<B: Fn(BlockPos, &mut Vec<Aabb>), F: Fn(BlockPos) -> bool>
    StepTerrain<B, F>
{
    /// Probe only for jumps and steps that actually need support.
    fn grounded(&self) -> bool {
        self.hull
            .sweep(DVec3::NEG_Y * Motion::GROUND_PROBE, &self.boxes)
            .1
            .y
    }

    /// Swimming uses whole fluid cells independently of collision shapes.
    fn wet(&self, body: Aabb) -> bool {
        body.enters(&self.fluid)
    }

    /// Prefer the ordinary slide unless a supported step travels farther horizontally.
    fn step_up(
        &self,
        delta: DVec3,
        slide: &(Hull, BVec3),
    ) -> Option<(Hull, bool)> {
        if !self.grounded() {
            return None;
        }
        // Low ceilings can limit the lift without ruling out a smaller step.
        let (raised, _) =
            self.hull.sweep(DVec3::Y * Motion::STEP_HEIGHT, &self.boxes);
        let over = raised.sweep(delta.with_y(0.), &self.boxes);
        if raised.progress(delta, &over) <= self.hull.progress(delta, slide) {
            return None;
        }
        // Settle from the actual lift to match the server's exact surface.
        let lift = raised.place.y - self.hull.place.y;
        let (down, hit) =
            over.0.sweep(DVec3::Y * (delta.y - lift), &self.boxes);
        Some((down, hit.y))
    }
}

impl Motion {
    /// Clear slabs and shallow snow while keeping full blocks impassable.
    // Only local movement prediction uses this step limit.
    const STEP_HEIGHT: f64 = 0.6;
    const GRAVITY: f64 = 32.;
    const JUMP: f64 = 9.;
    // Separate swimming speed and collision probes from the integration constants.
    const WATER_SPEED: f64 = 0.5;
    // Use the same contact tolerance as authoritative landings.
    const GROUND_PROBE: f64 = PlayerPose::GROUND_PROBE;
    const WADE_DEPTH: f64 = 1.;
    const WATER_GRAVITY: f64 = 8.;
    const SINK: f64 = 2.;
    const SWIM_UP: f64 = 3.;
    // Share the walk threshold with server-side sprint inference.
    const WALK: f64 = PlayerPose::WALK_SPEED;
    const SENSITIVITY: f32 = 0.002;

    /// Locate the feet using floor division even on the negative side of spawn.
    pub(crate) fn chunk(&self) -> ChunkPos {
        BlockPos::from(self.pose.position).chunk()
    }

    /// Integrate one fixed interval, sliding along blocked axes.
    fn step(
        &mut self,
        input: MoveInput,
        dt: f64,
        boxes: impl Fn(BlockPos, &mut Vec<Aabb>),
        is_fluid: impl Fn(BlockPos) -> bool,
        is_climbable: impl Fn(BlockPos) -> bool,
    ) {
        if input.toggle_fly {
            self.flying = !self.flying;
            self.vertical_speed = 0.;
        }
        let hull = PlayerPose::hull_at(self.pose.position);
        let body = hull.bounds();
        let climbing = !self.flying && body.enters(&is_climbable);
        let descending = input.direction.y < 0.;
        let terrain = StepTerrain {
            hull,
            boxes: |pos: BlockPos, out: &mut Vec<Aabb>| {
                boxes(pos, out);
                // Whatever is climbable carries a body from below, but lets it in from
                // every other side, and from above as well on request.
                if !descending
                    && f64::from(pos.0.y + 1) <= body.min.y
                    && is_climbable(pos)
                {
                    out.push(ShapeBox::FULL.to_aabb(pos));
                }
            },
            fluid: is_fluid,
        };
        let delta = if self.flying {
            self.fly(input, dt)
        } else {
            self.walk(input, &terrain, climbing, dt)
        };
        self.arrive(delta, &terrain, climbing);
    }

    /// Turn a direction of the keys by the view, in simulation precision even though the
    /// angle is f32.
    fn turned(&self, direction: DVec3) -> DVec3 {
        DQuat::from_rotation_y(f64::from(self.pose.yaw)) * direction
    }

    /// Find the way of one interval through the air.
    fn fly(&mut self, input: MoveInput, dt: f64) -> DVec3 {
        self.pose.sneaking = false;
        // The server slows a frozen or laden body down in the air as well.
        let load = if input.laden { PlayerPose::LADEN } else { 1. };
        self.turned(input.direction).normalize_or_zero()
            * PlayerPose::FLY_SPEED
            * load
            * self.pace
            * dt
    }

    /// Find the way of one interval on foot, in water or on a ladder, and bend down or
    /// straighten up for it.
    fn walk(
        &mut self,
        input: MoveInput,
        terrain: &StepTerrain<
            impl Fn(BlockPos, &mut Vec<Aabb>),
            impl Fn(BlockPos) -> bool,
        >,
        climbing: bool,
        dt: f64,
    ) -> DVec3 {
        let direction = self.turned(input.direction);
        let wet = terrain.wet(terrain.hull.bounds());
        // The same key leads down in water, on ladders and in the air.
        // Nobody bends down in a jump, but a step of one block down straightens nobody up.
        if self.grounded {
            self.footing = self.pose.position.y;
        }
        let low = self.grounded || self.pose.sneaking;
        let descending = input.direction.y < 0.;
        self.pose.sneaking = descending && !wet && !climbing && low;
        let speed = if self.pose.sneaking {
            PlayerPose::SNEAK_SPEED
        } else if input.sprint && !input.laden {
            PlayerPose::SPRINT_SPEED
        } else {
            Self::WALK
        };
        let mut delta =
            direction.with_y(0.).normalize_or_zero() * speed * self.pace * dt;
        if wet {
            delta *= Self::WATER_SPEED;
        }
        delta.y = if climbing {
            self.vertical_speed = 0.;
            input.direction.y * PlayerPose::CLIMB_SPEED * dt
        } else {
            self.vertical_delta(terrain, wet, direction.y > 0., delta, dt)
        };
        delta
    }

    /// Slide or step as far as the terrain allows, and take note of what the feet meet.
    fn arrive(
        &mut self,
        delta: DVec3,
        terrain: &StepTerrain<
            impl Fn(BlockPos, &mut Vec<Aabb>),
            impl Fn(BlockPos) -> bool,
        >,
        climbing: bool,
    ) {
        let slide = terrain.hull.sweep(delta, &terrain.boxes);
        let (level, blocked) = slide;
        // Never step during flight or when rising through a jump.
        let step = if !self.flying && delta.y <= 0. && (blocked.x || blocked.z)
        {
            terrain.step_up(delta, &slide)
        } else {
            None
        };
        let (Hull { place: feet, .. }, vertical_hit) =
            step.unwrap_or((level, blocked.y));
        // A ceiling contact also resets vertical speed but cannot start a walking pose.
        self.grounded =
            climbing || !self.flying && vertical_hit && delta.y < 0.;
        self.pose.position = feet;
        // Below that step it is a fall.
        let fallen = self.footing - feet.y;
        if !self.grounded && fallen > 1. + Self::GROUND_PROBE {
            self.pose.sneaking = false;
        }
        if vertical_hit {
            self.vertical_speed = 0.;
        }
    }

    /// Continue a swim stroke over a bank, otherwise integrate the jump and gravity.
    fn vertical_delta(
        &mut self,
        terrain: &StepTerrain<
            impl Fn(BlockPos, &mut Vec<Aabb>),
            impl Fn(BlockPos) -> bool,
        >,
        wet: bool,
        jump: bool,
        horizontal: DVec3,
        dt: f64,
    ) -> f64 {
        if wet {
            return self.swim(jump, dt);
        }
        if jump && self.vertical_speed > 0. {
            // Air gravity would cut the stroke short just above the waterline.
            let below = PlayerPose::bounds_at(
                self.pose.position - DVec3::Y * Self::WADE_DEPTH,
            );
            if terrain.wet(below)
                && terrain.hull.sweep(horizontal, &terrain.boxes).1.any()
            {
                return self.swim(true, dt);
            }
        }
        if jump && self.vertical_speed == 0. && terrain.grounded() {
            self.vertical_speed = Self::JUMP;
        }
        // Average velocity keeps the apex independent of tick size.
        let rise = (self.vertical_speed - 0.5 * Self::GRAVITY * dt) * dt;
        self.vertical_speed -= Self::GRAVITY * dt;
        rise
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

    /// Expose the movement mode to key binding conditions.
    pub(crate) fn is_flying(&self) -> bool {
        self.flying
    }

    /// Tell whether the body is bent down, for the camera and the avatar.
    pub(crate) fn is_sneaking(&self) -> bool {
        self.pose.sneaking
    }

    /// Apply corrections and sample mouse and keyboard once per rendered frame.
    fn sample(
        mut motion: ResMut<'_, Self>,
        mut input: ResMut<'_, MoveInput>,
        (mut corrections, mut last): (
            MessageReader<'_, '_, Correction>,
            ResMut<'_, LastSent>,
        ),
        controls: Controls<'_, '_>,
    ) {
        let Controls {
            input: actions,
            mouse,
            settings,
            cursor,
            vitals,
            paused,
            arms,
        } = controls;
        if let Some(correction) = corrections.read().last() {
            tracing::debug!(
                "server correction from predicted {:?} to {:?}",
                motion.pose.position,
                correction.position
            );
            // Never interpolate back through a rejected prediction.
            motion.previous = None;
            motion.pose.position = correction.position;
            motion.vertical_speed = 0.;
            motion.grounded = false;
            // The refused move may have been a turn, which nothing else would send again.
            last.0 = None;
        }
        // Pause and death stop simulation while the fixed clock's overstep still wraps.
        // Retire the last step once so the camera, avatar and held light stay still.
        let frozen = paused.0 || vitals.dead().is_some();
        if frozen && motion.previous.is_some() {
            motion.previous = None;
        }
        // Apply corrections even while frozen. Inventory and death release
        // capture later in Update, so block their input during this sample.
        if frozen
            || actions.just_pressed(Action::ToggleInventory)
            || cursor.grab_mode != CursorGrabMode::Locked
            || actions.pressed(Action::Back)
        {
            *input = default();
            return;
        }
        // Preserve the original radians per pixel at the default sensitivity.
        let sensitivity = Self::SENSITIVITY * settings.sensitivity;
        let vertical = if settings.invert_y {
            -mouse.delta.y
        } else {
            mouse.delta.y
        };
        motion.pose.yaw -= mouse.delta.x * sensitivity;
        motion.pose.pitch = (motion.pose.pitch - vertical * sensitivity)
            .clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
        let down = |action| f64::from(actions.pressed(action));
        input.direction = DVec3::new(
            down(Action::MoveRight) - down(Action::MoveLeft),
            down(Action::Jump) - down(Action::Descend),
            down(Action::MoveBack) - down(Action::MoveForward),
        );
        input.sprint = actions.pressed(Action::Sprint);
        input.laden = arms.0.is_some();
        // A frame may run zero or several fixed ticks. Consume each toggle once.
        input.toggle_fly ^= actions.just_pressed(Action::ToggleFly);
    }

    /// Wait for real terrain before integrating, but always send the first pose.
    fn simulate(
        mut motion: ResMut<'_, Self>,
        mut input: ResMut<'_, MoveInput>,
        time: Res<'_, Time<Fixed>>,
        (terrain, vitals): (TerrainQuery<'_>, Res<'_, LocalVitals>),
        mut last: ResMut<'_, LastSent>,
        mut moves: MessageWriter<'_, PlayerMove>,
    ) {
        // Even a stalled tick must retire the previous movement interval.
        motion.previous = Some(motion.pose.position);
        // The server allows a body in the cold no more than this.
        motion.pace = vitals.meters.as_ref().map_or(1., |vitals| vitals.pace());
        // Whoever comes back beside a seam can already reach into a layer that is still on
        // its way, and has to wait for whatever is there to stand on.
        let feet = motion.pose.position;
        let mut body = PlayerPose::bounds_at(feet);
        body.min.y -= Self::GROUND_PROBE;
        let below = BlockPos::from(feet - DVec3::Y * f64::from(CHUNK_SIZE));
        if !terrain.awaits(below) && !body.enters(|pos| terrain.awaits(pos)) {
            motion.step(
                *input,
                time.delta_secs_f64(),
                |pos, out| terrain.obstacles(pos, out),
                |pos| terrain.fluid(pos),
                |pos| terrain.climbable(pos),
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

    /// Blend translation in world precision, leaving mouse look at the current angle.
    pub(crate) fn interpolated(&self, fixed: &Time<Fixed>) -> PlayerPose {
        let mut pose = self.pose;
        if let Some(previous) = self.previous {
            pose.position =
                previous.lerp(pose.position, fixed.overstep_fraction_f64());
        }
        pose
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ClientContent,
        chunks::{ClientChunks, WorldBounds},
        render::RenderOrigin,
        tests::Harness,
    };

    use voxelith_core::{
        BlockId, CHUNK_LAYERS, ChunkCells, ChunkStorage, WORLD_HEIGHT,
    };

    /// Verify the projection on the gameplay camera after spawning it.
    #[test]
    fn camera_fov_is_70_degrees() {
        let mut app = App::new();
        app.init_resource::<Settings>()
            // World-camera setup now retains a full-precision initial eye.
            .insert_resource(Motion::from(Harness::pose()))
            .add_systems(Startup, WorldCamera::spawn);
        app.update();
        let world = app.world_mut();
        let projection = world
            .query_filtered::<&Projection, With<WorldCamera>>()
            .single(world)
            .unwrap();
        let Projection::Perspective(perspective) = projection else {
            unreachable!("gameplay requires a perspective camera")
        };
        assert!((perspective.fov - 70_f32.to_radians()).abs() < f32::EPSILON);
    }

    impl Motion {
        /// Supply a flat cube floor for the movement regression tests.
        fn floor(pos: BlockPos, out: &mut Vec<Aabb>) {
            if pos.0.y == 0 {
                out.push(ShapeBox::FULL.to_aabb(pos));
            }
        }
    }

    /// Drive a player against a single step with optional overhead clearance.
    struct StepCourse {
        motion: Motion,
        input: MoveInput,
        low_ceiling: bool,
    }

    impl StepCourse {
        /// Start on the floor with the leading edge touching the obstacle.
        fn new() -> Self {
            Self {
                motion: Motion::from(
                    PlayerPose::builder()
                        .position(DVec3::new(0.7, 1., 0.5))
                        .yaw(0.)
                        .pitch(0.)
                        .build(),
                ),
                input: MoveInput::builder().direction(DVec3::X).build(),
                low_ceiling: false,
            }
        }

        /// Run one fixed tick against a step whose height is in sixteenths.
        fn advance(&mut self, height: u8) -> DVec3 {
            let obstacle = ShapeBox {
                min: [0; 3],
                max: [16, height, 16],
            };
            self.motion.step(
                self.input,
                1. / 60.,
                |pos, out| {
                    Motion::floor(pos, out);
                    if pos.0 == IVec3::new(1, 1, 0) {
                        out.push(obstacle.to_aabb(pos));
                    } else if self.low_ceiling && pos.0.y == 3 {
                        out.push(ShapeBox::FULL.to_aabb(pos));
                    }
                },
                |_| false,
                |_| false,
            );
            self.motion.pose.position
        }
    }

    /// Fences and closed gates stop walkers but not jumpers, and open ones let them through.
    #[test]
    fn fences_can_only_be_jumped() {
        let blocks = crate::tests::Harness::pack().blocks.clone();
        for (code, walks, jumps) in [
            ("fence-sticks-ns", false, true),
            ("fence-planks-ns", false, true),
            ("fence-gate-east", false, true),
            ("fence-gate-open-east", true, true),
            // The upper half of a door leaves no way over it.
            ("door-east", false, false),
            ("door-open-east", true, true),
        ] {
            let block = blocks.id(&format!("base:{code}")).expect(code);
            let upper =
                blocks.def(block).unwrap().half(voxelith_core::Face::Up);
            for (jump, passes) in [(false, walks), (true, jumps)] {
                let mut course = StepCourse::new();
                course.input.direction.y = f64::from(u8::from(jump));
                for _ in 0..120 {
                    course.motion.step(
                        course.input,
                        1. / 60.,
                        |pos, out| {
                            Motion::floor(pos, out);
                            // The line goes on in both directions.
                            let block = match (pos.0.x, pos.0.y) {
                                (1, 1) => Some(block),
                                (1, 2) => upper,
                                _ => None,
                            };
                            if let Some(block) = block {
                                blocks.collision_boxes(block, pos, out);
                            }
                        },
                        |_| false,
                        |_| false,
                    );
                }
                let x = course.motion.pose.position.x;
                assert_eq!(x > 2.3, passes, "{code} jump={jump}: {x}");
            }
        }
    }

    /// A thin layer must support the feet without losing walking speed.
    #[test]
    fn steps_onto_snow_layer() {
        let expected = DVec3::new(0.7 + Motion::WALK / 60., 1.125, 0.5);
        assert_eq!(StepCourse::new().advance(2), expected);
    }

    /// Settle on the half block in the same tick as the horizontal move.
    #[test]
    fn steps_onto_slab() {
        let mut course = StepCourse::new();
        let expected = DVec3::new(0.7 + Motion::WALK / 60., 1.5, 0.5);
        assert_eq!(course.advance(8), expected);
        assert!(course.motion.vertical_speed.abs() < f64::EPSILON);
    }

    /// The closest representable heights straddle the 0.6-block limit.
    #[test]
    fn step_height_limit() {
        let expected = DVec3::new(0.7 + Motion::WALK / 60., 1.5625, 0.5);
        assert_eq!(StepCourse::new().advance(9), expected);
        assert_eq!(StepCourse::new().advance(10), DVec3::new(0.7, 1., 0.5));
    }

    /// A failed climb must preserve the ordinary slide along a wall.
    #[test]
    fn does_not_step_onto_full_block() {
        let mut course = StepCourse::new();
        course.input.direction += DVec3::Z;
        let slide = Motion::WALK / 60. * std::f64::consts::FRAC_1_SQRT_2;
        let expected = DVec3::new(0.7, 1., 0.5 + slide);
        assert!(course.advance(16).abs_diff_eq(expected, 1e-12));
    }

    /// Nobody walks along a wall into a place that the server refuses, whether the way there
    /// is flat or leads over a slab or some snow next to the wall.
    #[test]
    fn walls_never_hold_whoever_slides_along() {
        for plane in [1, 2, 4, 512, 8_388_608, -511] {
            let low = |pos: BlockPos, height: u8, out: &mut Vec<Aabb>| {
                Motion::floor(pos, out);
                let along = pos.0.x == plane && pos.0.y >= 1;
                let top = if pos.0.z >= 1 { 16 } else { height };
                if along && top > 0 && (top == 16 || pos.0.y == 1) {
                    let part = ShapeBox {
                        min: [0; 3],
                        max: [16, top, 16],
                    };
                    out.push(part.to_aabb(pos));
                }
            };
            for height in [0, 2, 8] {
                let boxes = |pos, out: &mut Vec<Aabb>| low(pos, height, out);
                for yaw in [3.576_278_7e-6, 6e-6, 0.002, 0.004, 0.012, 0.1, 1.5]
                {
                    for away in [0., 1e-9, 0.000_286_665_921_571_9, 0.0071, 0.1]
                    {
                        let x = f64::from(plane) - 0.3 - away;
                        let mut motion = Motion::from(
                            PlayerPose::builder()
                                .position(DVec3::new(x, 1., 0.62))
                                .yaw(yaw)
                                .pitch(0.)
                                .build(),
                        );
                        let mut walk = |direction| {
                            let input = MoveInput::builder()
                                .direction(direction)
                                .build();
                            motion.step(
                                input,
                                1. / 60.,
                                boxes,
                                |_| false,
                                |_| false,
                            );
                            let feet = motion.pose.position;
                            let body = PlayerPose::bounds_at(feet);
                            assert!(!body.intersects(boxes), "{feet} {yaw}");
                            feet
                        };
                        for _ in 0..90 {
                            walk(DVec3::Z);
                        }
                        // Whoever turns away is free at once.
                        let from = walk(DVec3::ZERO);
                        let back = walk(DVec3::NEG_X);
                        assert!(back.x < from.x - 0.004, "{from} {back}");
                    }
                }
            }
        }
    }

    /// Pushing into a wall costs nothing of the way along it.
    #[test]
    fn a_wall_lets_a_body_slide_at_full_speed() {
        let ways = [
            (0., DVec3::X + DVec3::Z),
            (std::f32::consts::FRAC_PI_4, DVec3::Z),
        ];
        for plane in [1, 2, 4, 512, 8_388_608, -511] {
            let boxes = |pos: BlockPos, out: &mut Vec<Aabb>| {
                Motion::floor(pos, out);
                if pos.0.x == plane && pos.0.y >= 1 {
                    out.push(ShapeBox::FULL.to_aabb(pos));
                }
            };
            for (yaw, direction) in ways {
                let from = DVec3::new(f64::from(plane) - 0.31, 1., 0.5);
                let start = || {
                    Motion::from(
                        PlayerPose::builder()
                            .position(from)
                            .yaw(yaw)
                            .pitch(0.)
                            .build(),
                    )
                };
                let (mut motion, mut free) = (start(), start());
                let input = MoveInput::builder().direction(direction).build();
                for _ in 0..60 {
                    let none = |_| false;
                    motion.step(input, 1. / 60., boxes, none, none);
                    free.step(input, 1. / 60., Motion::floor, none, none);
                    let feet = motion.pose.position;
                    assert_eq!(feet.z, free.pose.position.z, "{plane} {yaw}");
                    // The first frame covers the hundredth of a block that is left.
                    let gap = f64::from(plane) - 0.3 - feet.x;
                    assert!(gap.abs() < 1e-8, "{plane} {yaw} {gap}");
                }
            }
        }
    }

    /// Where a slab and a wall meet, two ways of the same length lead along different axes.
    /// Rounding must not make the way over the slab the longer one.
    #[test]
    fn a_corner_lifts_nobody_who_gains_nothing() {
        for (x, z) in [(512, 8), (8_388_608, 8), (2, 29_000_000)] {
            let boxes = |pos: BlockPos, out: &mut Vec<Aabb>| {
                Motion::floor(pos, out);
                let top = if pos.0.z >= z { 16 } else { 8 };
                if pos.0.x >= x && (pos.0.y == 1 || pos.0.y > 1 && top == 16) {
                    let part = ShapeBox {
                        min: [0; 3],
                        max: [16, top, 16],
                    };
                    out.push(part.to_aabb(pos));
                }
            };
            let from = DVec3::new(f64::from(x) - 0.3, 1., f64::from(z) - 0.3);
            let mut motion = Motion::from(
                PlayerPose::builder()
                    .position(from)
                    .yaw(0.)
                    .pitch(0.)
                    .build(),
            );
            let input =
                MoveInput::builder().direction(DVec3::X + DVec3::Z).build();
            for _ in 0..60 {
                motion.step(input, 1. / 60., boxes, |_| false, |_| false);
            }
            let feet = motion.pose.position;
            assert_eq!((feet.x, feet.y), (from.x, 1.), "{feet}");
            assert!(feet.z > from.z + 3., "{feet}");
        }
    }

    /// Even flying down against the floor must not trigger a climb.
    #[test]
    fn no_step_while_flying() {
        let mut course = StepCourse::new();
        course.input.toggle_fly = true;
        course.input.direction -= DVec3::Y;
        assert_eq!(course.advance(8), DVec3::new(0.7, 1., 0.5));
    }

    /// Zero vertical speed at the start of a fall does not imply support.
    #[test]
    fn no_step_while_airborne() {
        let mut course = StepCourse::new();
        course.motion.pose.position.y = 1.1;
        let feet = course.advance(8);
        assert!(feet.y < 1.1);
        assert!((feet.x - 0.7).abs() < f64::EPSILON);
    }

    /// A 0.2-block head gap allows one snow layer but prevents a slab climb.
    #[test]
    fn step_respects_low_ceiling() {
        let mut course = StepCourse::new();
        course.low_ceiling = true;
        assert_eq!(course.advance(8), DVec3::new(0.7, 1., 0.5));
        let expected = DVec3::new(0.7 + Motion::WALK / 60., 1.125, 0.5);
        assert_eq!(course.advance(2), expected);
    }

    /// Idle ticks are silent while each independent pose component triggers a move.
    #[test]
    fn sends_first_pose_and_only_changes() {
        let mut last = LastSent::default();
        let mut pose = PlayerPose::builder()
            .position(DVec3::ZERO)
            .yaw(0.)
            .pitch(0.)
            .build();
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
        let start = DVec3::new(-0.5, 64., 0.5);
        let mut time = Time::<Fixed>::from_hz(60.);
        time.advance_by(time.timestep());
        let mut app = App::new();
        app.init_resource::<ClientChunks>()
            .insert_resource(WorldBounds {
                view_radius: 1,
                border: voxelith_core::WorldBorder(100),
            })
            .init_resource::<LastSent>()
            .insert_resource(LocalVitals {
                name: String::new(),
                meters: None,
                warmth: default(),
            })
            .init_resource::<MoveInput>()
            // Use the block table produced by normal client startup.
            .insert_resource(ClientContent(crate::tests::Harness::pack()))
            .init_resource::<crate::blanks::Blanks>()
            .insert_resource(time)
            .insert_resource(Motion::from(
                PlayerPose::builder()
                    .position(start)
                    .yaw(0.)
                    .pitch(0.)
                    .build(),
            ))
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
            let content = crate::tests::Harness::pack();
            let id = content.blocks.id(block).unwrap();
            let mut chunks = ClientChunks::default();
            chunks.0.insert(
                ChunkPos(IVec3::ZERO),
                ChunkStorage::Uniform(id).into(),
            );
            let mut time = Time::<Fixed>::from_hz(60.);
            time.advance_by(time.timestep());
            let mut app = App::new();
            app.insert_resource(chunks)
                .insert_resource(ClientContent(content))
                .init_resource::<crate::blanks::Blanks>()
                .insert_resource(WorldBounds {
                    view_radius: 1,
                    border: voxelith_core::WorldBorder(10),
                })
                .insert_resource(Motion::from(
                    PlayerPose::builder()
                        .position(DVec3::splat(8.))
                        .yaw(0.)
                        .pitch(0.)
                        .build(),
                ))
                .insert_resource(
                    MoveInput::builder().direction(direction).build(),
                )
                .insert_resource(time)
                .init_resource::<LastSent>()
                .insert_resource(LocalVitals {
                    name: String::new(),
                    meters: None,
                    warmth: default(),
                })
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

    /// Every move carries the posture. Nobody sneaks in flight or bends down in a jump, but
    /// a step down keeps a body low.
    #[test]
    fn bodies_bend_down_only_on_the_ground() {
        for (flying, grounded, sneaking, expected) in [
            (false, true, false, true),
            (false, false, false, false),
            (false, false, true, true),
            (true, false, true, false),
        ] {
            // There is only air, so the body falls from the first step on.
            let mut pool = Pool::new("core:air", DVec3::NEG_Y);
            let world = pool.0.world_mut();
            let mut motion = world.resource_mut::<Motion>();
            motion.flying = flying;
            motion.grounded = grounded;
            motion.pose.sneaking = sneaking;
            pool.advance(1);
            let world = pool.0.world_mut();
            let mut sent = world.resource_mut::<Messages<PlayerMove>>();
            let postures: Vec<_> =
                sent.drain().map(|it| it.0.sneaking).collect();
            assert_eq!(postures, [expected], "{flying} {grounded} {sneaking}");
            let motion = world.resource::<Motion>();
            let dip = PlayerPose::EYE_HEIGHT
                - (motion.pose.eye().y - motion.pose.position.y);
            let low = if expected { PlayerPose::DIP } else { 0. };
            assert!((dip - low).abs() < 1e-9);
        }
    }

    /// Sneaking over an edge ends with the first block of the fall.
    #[test]
    fn long_falls_straighten_a_body() {
        let mut pool = Pool::new("core:air", DVec3::NEG_Y);
        let world = pool.0.world_mut();
        world.resource_mut::<Motion>().grounded = true;
        let start = world.resource::<Motion>().pose.position.y;
        for _ in 0..35 {
            pool.advance(1);
            let pose = pool.0.world().resource::<Motion>().pose;
            let fallen = start - pose.position.y;
            let low = fallen <= 1. + Motion::GROUND_PROBE;
            assert_eq!(pose.sneaking, low, "{fallen}");
        }
        let pose = pool.0.world().resource::<Motion>().pose;
        assert!(start - pose.position.y > 2. && !pose.sneaking, "{pose:?}");
    }

    /// An animal in the arms slows down everything that the server measures.
    #[test]
    fn nobody_outruns_the_server_with_an_animal() {
        for (flying, limit) in [
            (false, PlayerPose::WALK_SPEED),
            (true, PlayerPose::FLY_SPEED * PlayerPose::LADEN),
        ] {
            let mut pool = Pool::new("core:air", DVec3::X);
            let start = pool.0.world().resource::<Motion>().pose.position;
            let world = pool.0.world_mut();
            world.resource_mut::<Motion>().flying = flying;
            let mut input = world.resource_mut::<MoveInput>();
            input.sprint = true;
            input.laden = true;
            // A tenth of a second stays clear of the walls.
            let speed = pool.advance(6).xz().distance(start.xz()) * 10.;
            assert!((speed - limit).abs() < 0.05, "{speed}, not {limit}");
        }
    }

    /// Render halfway through a real movement tick without delaying the look angle.
    #[test]
    fn camera_interpolates_between_fixed_steps() {
        let mut pool = Pool::new("core:air", DVec3::X);
        let start = pool.0.world().resource::<Motion>().pose.position;
        let end = pool.advance(1);
        assert!(end.x > start.x);
        let world = pool.0.world_mut();
        world.init_resource::<RenderOrigin>();
        // Exercise the real camera bundle, including its projection and absolute eye.
        world.init_resource::<Settings>();
        world.init_resource::<Perspective>();
        world.init_resource::<Time>();
        world.run_system_once(WorldCamera::spawn).unwrap();
        world.resource_mut::<Motion>().pose.yaw = 1.;
        let mut fixed = world.resource_mut::<Time<Fixed>>();
        let half = fixed.timestep() / 2;
        fixed.accumulate_overstep(half);
        use bevy::ecs::system::RunSystemOnce;
        world.run_system_once(WorldCamera::follow).unwrap();
        let camera = world
            .query_filtered::<&Transform, With<WorldCamera>>()
            .single(world)
            .unwrap();
        let eye = start.lerp(end, 0.5) + DVec3::Y * PlayerPose::EYE_HEIGHT;
        assert!(camera.translation.abs_diff_eq(eye.as_vec3(), 1e-6));
        assert!(camera.rotation.abs_diff_eq(Quat::from_rotation_y(1.), 1e-6));
        assert_eq!(world.resource::<Motion>().pose.position, end);
    }

    /// Death freezes a falling player's view while still accepting server corrections.
    #[test]
    fn death_freezes_interpolation() {
        use bevy::time::TimeUpdateStrategy;
        use std::time::Duration;
        use voxelith_core::{DamageCause, Vitals};
        use voxelith_protocol::{PlayerName, ReplicatedVitals};

        let mut session = Harness::bundled(None);
        let feet = session.0.world().resource::<Motion>().pose.position;
        let chunk = BlockPos::from(feet).chunk();
        session.block(chunk, BlockId::AIR);
        let app = &mut session.0;
        app.update();
        // Sample at a different rate from physics so the overstep keeps changing.
        app.insert_resource(TimeUpdateStrategy::ManualDuration(
            Duration::from_micros(6_900),
        ));
        for _ in 0..12 {
            app.update();
        }
        let motion = app.world().resource::<Motion>();
        let position = motion.pose.position;
        assert!(position.y < feet.y && motion.vertical_speed < 0.);

        let mut dead = Vitals::fresh();
        dead.health = 0.;
        dead.dead = Some(DamageCause::Fall);
        app.world_mut()
            .spawn((PlayerName("Player".into()), ReplicatedVitals(dead)));
        app.update();
        for _ in 0..8 {
            app.update();
            let world = app.world();
            let motion = world.resource::<Motion>();
            let pose = motion.interpolated(world.resource());
            assert_eq!(pose.position, position);
        }
        app.world_mut().write_message(Correction { position: feet });
        app.update();
        assert_eq!(app.world().resource::<Motion>().pose.position, feet);
    }

    /// The server may have dropped a turn along with too many moves. Nothing else would send
    /// it again while the player stands still.
    #[test]
    fn a_correction_sends_the_whole_pose_again() {
        use bevy::time::TimeUpdateStrategy;
        let mut session = Harness::bundled(None);
        let position = session.0.world().resource::<Motion>().pose.position;
        // No land has arrived yet, so the player stays in the air.
        let app = &mut session.0;
        let mut sent = |correction: Option<Correction>| {
            app.world_mut()
                .resource_mut::<Messages<PlayerMove>>()
                .clear();
            if let Some(correction) = correction {
                app.world_mut().write_message(correction);
            }
            let step = std::time::Duration::from_millis(20);
            app.insert_resource(TimeUpdateStrategy::ManualDuration(step));
            app.update();
            let mut moves =
                app.world_mut().resource_mut::<Messages<PlayerMove>>();
            moves.drain().last().map(|it| it.0)
        };
        for _ in 0..5 {
            sent(None);
        }
        assert_eq!(sent(None), None);
        let last = sent(Some(Correction { position }));
        let pose = app.world().resource::<Motion>().pose;
        assert_eq!(last, Some(pose));
    }

    /// Jump remains effective when only the edge of the body touches water.
    #[test]
    fn swim_up_in_water() {
        let mut pool = Pool::new("core:air", DVec3::Y);
        let world = pool.0.world_mut();
        let water = world
            .resource::<ClientContent>()
            .0
            .blocks
            .id("base:water-fresh")
            .unwrap();
        let pos = BlockPos(IVec3::new(7, 8, 7));
        let mut chunks = world.resource_mut::<ClientChunks>();
        let cells = chunks.0.get_mut(&pos.chunk()).unwrap();
        cells.set(pos.local(), water.into());
        assert!((pool.advance(10).y - 8.5).abs() < 1e-6);
    }

    /// Hold forward and jump through the waterline and onto a one-block bank.
    #[test]
    fn swim_onto_bank() {
        let mut motion = Motion::from(
            PlayerPose::builder()
                .position(DVec3::new(0.7, 7.5, 0.5))
                .yaw(0.)
                .pitch(0.)
                .build(),
        );
        let input = MoveInput::builder().direction(DVec3::X + DVec3::Y).build();
        for _ in 0..60 {
            motion.step(
                input,
                1. / 60.,
                |p, out| {
                    if p.0.x >= 1 && p.0.y <= 8 {
                        out.push(ShapeBox::FULL.to_aabb(p));
                    }
                },
                |p| p.0.x < 1 && p.0.y < 8,
                |_| false,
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

    /// A frozen body predicts the same slow steps and flight that the server allows.
    #[test]
    fn the_cold_slows_every_step() {
        let distance = |chill_hours, flying| {
            let mut pool = Pool::new("base:water-fresh", DVec3::NEG_X);
            let mut vitals = voxelith_core::Vitals::fresh();
            vitals.chill_hours = chill_hours;
            let world = pool.0.world_mut();
            world.resource_mut::<LocalVitals>().meters = Some(vitals);
            world.resource_mut::<Motion>().flying = flying;
            8. - pool.advance(20).x
        };
        for flying in [false, true] {
            let [warm, frozen] = [0., 3.1].map(|hours| distance(hours, flying));
            assert!((frozen / warm - 0.75).abs() < 1e-6, "{frozen} {warm}");
        }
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

    /// No shoulder and no head gets into a layer that has not arrived, as it may be damaged.
    #[test]
    fn bodies_wait_beside_unknown_layers() {
        let size = f64::from(CHUNK_SIZE);
        let body = PlayerPose::bounds_at(DVec3::ZERO);
        for (axis, step) in [(0, IVec3::X), (1, IVec3::Y)] {
            let mut pool = Pool::new("core:air", step.as_dvec3());
            let world = pool.0.world_mut();
            world.resource_mut::<WorldBounds>().border.0 = 100;
            let mut motion = world.resource_mut::<Motion>();
            motion.pose.position = DVec3::splat(size - 2.5);
            motion.flying = true;
            let edge = size - body.max[axis];
            let feet = pool.advance(60)[axis];
            assert!((feet - edge).abs() < 1e-6, "{feet} at {edge}");
            pool.0.world_mut().resource_mut::<ClientChunks>().0.insert(
                ChunkPos(step),
                ChunkStorage::Uniform(BlockId::AIR).into(),
            );
            assert!(pool.advance(10)[axis] > edge + 0.1);
        }
    }

    /// Whoever stands on something beyond a seam neither falls nor jumps before it is there.
    #[test]
    fn bodies_in_an_unknown_layer_stay() {
        let size = f64::from(CHUNK_SIZE);
        let top = CHUNK_LAYERS - 1;
        // On top of the world only the ground below the shoulder is missing.
        for (layer, height) in [(0, 8.5), (top, f64::from(WORLD_HEIGHT))] {
            let mut pool = Pool::new("core:air", DVec3::Y);
            let start = DVec3::new(size - 0.1, height, 8.5);
            let own = ChunkPos(IVec3::Y * layer);
            let air = ChunkCells::from(ChunkStorage::Uniform(BlockId::AIR));
            let world = pool.0.world_mut();
            world.resource_mut::<WorldBounds>().border.0 = 100;
            world.resource_mut::<Motion>().pose.position = start;
            let mut chunks = world.resource_mut::<ClientChunks>();
            chunks.0.insert(own, air.clone());
            assert_eq!(pool.advance(30), start);
            // Both sides turn out to be air, where nobody can jump.
            let mut chunks = pool.0.world_mut().resource_mut::<ClientChunks>();
            chunks.0.insert(ChunkPos(own.0 + IVec3::X), air);
            assert!(pool.advance(1).y < start.y);
        }
    }

    /// Yaw rotates horizontal input while pitch never changes walking speed.
    #[test]
    fn diagonal_sprint_follows_yaw() {
        let mut motion = Motion::from(
            PlayerPose::builder()
                .position(DVec3::Y)
                .yaw(0.)
                .pitch(0.)
                .build(),
        );
        motion.pose.yaw = std::f32::consts::FRAC_PI_2;
        let input = MoveInput::builder()
            .direction(DVec3::X + DVec3::NEG_Z)
            .sprint(true)
            .build();
        motion.step(input, 1., Motion::floor, |_| false, |_| false);
        let expected = DVec3::Y
            + (DVec3::NEG_X + DVec3::NEG_Z).normalize()
                * PlayerPose::SPRINT_SPEED;
        assert!(motion.pose.position.distance(expected) < 0.001);
    }

    /// Walking for one second must cover the specified distance without sinking.
    #[test]
    fn walk_speed_on_ground() {
        let mut motion = Motion::from(
            PlayerPose::builder()
                .position(DVec3::Y)
                .yaw(0.)
                .pitch(0.)
                .build(),
        );
        for _ in 0..60 {
            motion.step(
                MoveInput::builder().direction(DVec3::NEG_Z).build(),
                1. / 60.,
                Motion::floor,
                |_| false,
                |_| false,
            );
        }
        assert!(motion.pose.position.distance(DVec3::new(0., 1., -4.3)) < 0.05);
    }

    /// Each tick must advance the far coordinate by a fraction of a block.
    #[test]
    fn walk_one_second_far_from_origin() {
        let start = DVec3::new(29_000_000., 1., 0.);
        let mut motion = Motion::from(
            PlayerPose::builder()
                .position(start)
                .yaw(0.)
                .pitch(0.)
                .build(),
        );
        let input = MoveInput::builder().direction(DVec3::X).build();
        for _ in 0..60 {
            motion.step(input, 1. / 60., Motion::floor, |_| false, |_| false);
        }
        assert!(
            (motion.pose.position - start).abs_diff_eq(DVec3::X * 4.3, 0.01)
        );
    }

    /// Compare the sampled peak with the ballistic height and check landing.
    #[test]
    fn jump_apex() {
        let mut motion = Motion::from(
            PlayerPose::builder()
                .position(DVec3::Y)
                .yaw(0.)
                .pitch(0.)
                .build(),
        );
        let mut peak = 0_f64;
        for tick in 0..60 {
            let direction = if tick == 0 { DVec3::Y } else { DVec3::ZERO };
            motion.step(
                MoveInput::builder().direction(direction).build(),
                1. / 60.,
                Motion::floor,
                |_| false,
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
        let mut motion = Motion::from(
            PlayerPose::builder()
                .position(DVec3::Y * 10.)
                .yaw(0.)
                .pitch(0.)
                .build(),
        );
        let toggle = MoveInput::builder().toggle_fly(true).build();
        motion.step(default(), 0.1, |_, _| {}, |_| false, |_| false);
        let start = motion.pose.position;
        motion.step(toggle, 0.1, |_, _| {}, |_| false, |_| false);
        motion.step(default(), 0.1, |_, _| {}, |_| false, |_| false);
        assert_eq!(motion.pose.position, start);
        motion.step(toggle, 0.1, |_, _| {}, |_| false, |_| false);
        assert!(motion.pose.position.y < start.y);
    }

    /// A column of four parts on the floor, with nothing else around it.
    struct Climb(Motion);

    impl Climb {
        const TOP: f64 = 5.;

        /// Put a player at this height into the middle of the column.
        fn at(y: f64) -> Self {
            Self(Motion::from(
                PlayerPose::builder()
                    .position(DVec3::new(0.5, y, 0.5))
                    .yaw(0.7)
                    .pitch(0.)
                    .build(),
            ))
        }

        /// Hold some keys for a while and return the height of the feet.
        fn hold(&mut self, keys: DVec3, ticks: usize) -> f64 {
            let input = MoveInput::builder().direction(keys).build();
            for _ in 0..ticks {
                self.0.step(
                    input,
                    1. / 60.,
                    Motion::floor,
                    |_| false,
                    |pos| {
                        pos.0.xz() == IVec2::ZERO && (1..5).contains(&pos.0.y)
                    },
                );
            }
            self.0.pose.position.y
        }

        /// Hold some keys and compare the height of the feet with this one.
        fn stays(&mut self, keys: DVec3, ticks: usize, y: f64) -> bool {
            (self.hold(keys, ticks) - y).abs() < 1e-9
        }
    }

    /// Jump and descend move at the climbing speed, and nobody falls in between.
    #[test]
    fn scaffolds_are_climbed_at_a_steady_speed() {
        let mut climb = Climb::at(1.);
        assert!((climb.hold(DVec3::Y, 60) - 4.).abs() < 1e-9);
        let rest = climb.hold(DVec3::ZERO, 1);
        assert!(climb.stays(DVec3::ZERO, 120, rest));
        // Both keys together cancel each other.
        assert!(climb.stays(DVec3::Y + DVec3::NEG_Y, 10, rest));
        assert!((climb.hold(DVec3::NEG_Y, 40) - 2.).abs() < 1e-9);
        // The floor stops the way down.
        assert!(climb.stays(DVec3::NEG_Y, 60, 1.));
        // Sideways it goes as fast as on the ground.
        let x = climb.0.pose.position;
        climb.hold(DVec3::Y, 30);
        climb.hold(DVec3::X, 1);
        let moved = climb.0.pose.position.xz().distance(x.xz());
        assert!((moved - Motion::WALK / 60.).abs() < 1e-9);
    }

    /// The top carries a player without the slightest move, until descend lets go of it.
    #[test]
    fn scaffolds_carry_players_on_top() {
        let mut climb = Climb::at(4.5);
        climb.hold(DVec3::Y, 11);
        climb.hold(DVec3::ZERO, 10);
        for _ in 0..120 {
            assert!(climb.stays(DVec3::ZERO, 1, Climb::TOP));
            assert!(climb.0.grounded);
        }
        // It is a floor to jump from and to land on, however fast.
        assert!(climb.hold(DVec3::Y, 1) > Climb::TOP);
        assert!(climb.hold(DVec3::ZERO, 15) > Climb::TOP + 1.);
        assert!(climb.stays(DVec3::ZERO, 60, Climb::TOP));
        let mut climb = Climb::at(40.);
        assert!(climb.stays(DVec3::ZERO, 180, Climb::TOP));
        // The first moment is a fall into the column, and the rest a steady climb.
        let below = climb.hold(DVec3::NEG_Y, 60);
        assert!((below - 2.).abs() < 0.1, "{below}");
    }

    /// Whoever leaves the column falls, and flight ignores it.
    #[test]
    fn scaffolds_let_go_of_whoever_leaves() {
        let mut climb = Climb::at(4.);
        climb.0.pose.yaw = 0.;
        climb.hold(DVec3::X, 30);
        assert!(climb.0.pose.position.x > 1.3);
        assert_eq!(climb.hold(DVec3::ZERO, 60), 1.);
        // Next to the column a jump is only a jump.
        let peak = (0..60).map(|_| climb.hold(DVec3::Y, 1)).fold(0., f64::max);
        assert!((peak - 2.27).abs() < 0.05, "{peak}");
        let mut climb = Climb::at(2.);
        climb.0.flying = true;
        let risen = climb.hold(DVec3::Y, 6);
        assert!((risen - 3.).abs() < 1e-9, "{risen}");
    }
}
