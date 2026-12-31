use crate::session::SessionResources;
use bevy::{
    ecs::system::SystemParam,
    input::mouse::AccumulatedMouseMotion,
    math::{DQuat, DVec3},
    prelude::*,
    window::{CursorGrabMode, CursorOptions},
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Aabb, BlockPos, BlockShape, CHUNK_SIZE, ChunkPos, Hull, ShapeBox,
};
use voxelith_protocol::{Correction, PlayerMove, PlayerPose, Posture};

use crate::{
    ClientContent, ClientInventory, ClientSet, ClientState, Settings,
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

impl MoveInput {
    /// Tell whether the keys ask for a sprint ahead, with both arms free. In water that is a
    /// swim.
    fn races(&self) -> bool {
        self.sprint && self.direction.z < 0. && !self.laden
    }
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
    /// How much faster the ground lets somebody walk. It does nothing for whoever swims or flies.
    #[builder(default = 1.)]
    ground: f64,
    /// Whether any part of the body was in water at the last step.
    #[builder(default)]
    wet: bool,
    /// Whether a ladder, a rope or a scaffold carried it then.
    #[builder(default)]
    climbing: bool,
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
    /// Tell whether there is room for a body of this posture right here.
    fn fits(&self, posture: Posture) -> bool {
        !posture.bounds(self.hull.place).intersects(&self.boxes)
    }

    /// Tell whether any part of the body is in water, which fills whole cells here,
    /// independently of collision shapes.
    fn is_wet(&self) -> bool {
        self.hull.bounds().enters(&self.fluid)
    }

    /// Tell whether the feet are in water that is two blocks deep, near its bottom or its
    /// surface alike.
    fn is_deep(&self) -> bool {
        let feet = BlockPos::from(self.hull.place);
        let beside = |step: IVec3| (self.fluid)(BlockPos(feet.0 + step));
        (self.fluid)(feet) && (beside(IVec3::Y) || beside(IVec3::NEG_Y))
    }

    /// List the cells at this height that a body with its feet here covers.
    fn footprint(&self, height: f64) -> impl Iterator<Item = BlockPos> {
        let body = self.hull.bounds();
        // Whoever only touches the next column is not in it.
        let low = body.min.floor().as_ivec3();
        let high = (body.max.ceil().as_ivec3() - 1).max(low);
        #[expect(clippy::cast_possible_truncation, reason = "within the world")]
        let y = height.floor() as i32;
        (low.x..=high.x).flat_map(move |x| {
            (low.z..=high.z).map(move |z| BlockPos(IVec3::new(x, y, z)))
        })
    }

    /// Find the surface of the water around the feet, unless it is out of reach for a head.
    /// The highest one counts for a body between two columns.
    fn surface(&self) -> Option<f64> {
        let feet = self.hull.place.y;
        let mut surface = None;
        for mut top in self.footprint(feet).filter(|&at| (self.fluid)(at)) {
            while (self.fluid)(BlockPos(top.0 + IVec3::Y)) {
                top = BlockPos(top.0 + IVec3::Y);
                if f64::from(top.0.y) - feet > PlayerPose::EYE_HEIGHT {
                    return None;
                }
            }
            surface = surface.max(Some(top.0.y));
        }
        let surface =
            f64::from(surface?) + f64::from(BlockShape::FLUID_SURFACE);
        (surface - feet <= PlayerPose::EYE_HEIGHT).then_some(surface)
    }

    /// Find where the feet of a swimmer are who floats with the eye above the surface. There
    /// is no such place if the surface is out of reach, or if something like ice covers it.
    fn waterline(&self) -> Option<f64> {
        let line = self.surface()? + Motion::FREEBOARD
            - Posture::Swimming.eye_height();
        let body = Posture::Swimming.bounds(self.hull.place.with_y(line));
        (!body.intersects(&self.boxes)).then_some(line)
    }

    /// Tell whether something ahead stops a body in water, or right above it, that a stroke
    /// upwards leads onto, with room to stand up there. A low roof leaves room for a low bank
    /// only, and nobody climbs a cliff.
    fn has_bank(&self, level: DVec3) -> bool {
        let slide = self.hull.sweep(level, &self.boxes);
        if !slide.1.any() || !self.fits(Posture::Standing) {
            return false;
        }
        let feet = self.hull.place;
        // Somebody who has just left the water still has it below.
        let surface = self.surface().or_else(|| {
            let mut below = self.footprint(feet.y - 1.);
            let water = below.find(|&at| (self.fluid)(at))?;
            Some(f64::from(water.0.y) + f64::from(BlockShape::FLUID_SURFACE))
        });
        let Some(surface) = surface else {
            return false;
        };
        let blocked = self.hull.progress(level, &slide);
        let upright = Posture::Standing.hull(feet);
        let steps = (surface + Motion::BANK - feet.y) / Motion::BANK_STEP;
        #[expect(clippy::cast_possible_truncation, reason = "a few steps")]
        let steps = steps.ceil() as i32;
        (1..=steps).any(|step| {
            let lift = DVec3::Y * Motion::BANK_STEP * f64::from(step);
            let (raised, _) = upright.sweep(lift, &self.boxes);
            let over = raised.sweep(level, &self.boxes);
            raised.progress(level, &over) > blocked
        })
    }

    /// Probe only for jumps and steps that actually need support.
    fn grounded(&self) -> bool {
        self.hull
            .sweep(DVec3::NEG_Y * Motion::GROUND_PROBE, &self.boxes)
            .1
            .y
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
    // Use the same contact tolerance as authoritative landings.
    const GROUND_PROBE: f64 = PlayerPose::GROUND_PROBE;
    const WATER_GRAVITY: f64 = 8.;
    const SINK: f64 = 2.;
    /// Strokes up and down are equally fast, so the way down is faster than sinking.
    const SWIM_UP: f64 = 3.;
    /// How far the eye of a swimmer stays above the surface.
    const FREEBOARD: f64 = 0.15;
    /// How deep the feet of somebody hang who treads water, with the head above it.
    const DRAFT: f64 = 1.27;
    /// Whoever looks down by more than this, about twelve degrees, leaves the surface.
    const LEVEL: f64 = -0.2;
    /// How high above the surface a bank may be to get onto it out of the water: one block
    /// higher than a bank level with the water, with some snow on it. Its height is found in
    /// steps.
    const BANK: f64 = 1.25;
    const BANK_STEP: f64 = 0.125;
    // Share the walk threshold with server-side sprint inference.
    const WALK: f64 = PlayerPose::WALK_SPEED;
    const SENSITIVITY: f32 = 0.002;

    /// Locate the feet using floor division even on the negative side of spawn.
    pub(crate) fn chunk(&self) -> ChunkPos {
        BlockPos::from(self.pose.position).chunk()
    }

    /// Integrate one fixed interval, sliding along blocked axes. A cell is climbable if a body
    /// that starts here can hold on to it.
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
        let hull = self.pose.hull();
        let body = hull.bounds();
        self.climbing = !self.flying && body.enters(&is_climbable);
        let descending = input.direction.y < 0.;
        let mut terrain = StepTerrain {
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
        self.wet = terrain.is_wet();
        let swims = self.settle(input, &terrain);
        terrain.hull = self.pose.hull();
        let delta = if self.pose.posture == Posture::Flying {
            self.fly(input, dt)
        } else if swims {
            self.swim(input, &terrain, dt)
        } else {
            self.walk(input, &terrain, dt)
        };
        self.arrive(delta, &terrain);
        // The server judges the posture by the place where the move ends, so it changes there
        // and not only with the next step.
        terrain.hull = self.pose.hull();
        self.wet = terrain.is_wet();
        let holds = match self.pose.posture {
            Posture::Swimming => {
                swims && self.wet || !terrain.fits(Posture::Standing)
            },
            Posture::Sneaking => !self.wet,
            _ => true,
        };
        if !holds {
            self.pose.posture = Posture::Standing;
        }
    }

    /// Hold the body as the keys, the water and the room here allow, and tell whether it
    /// swims.
    fn settle(
        &mut self,
        input: MoveInput,
        terrain: &StepTerrain<
            impl Fn(BlockPos, &mut Vec<Aabb>),
            impl Fn(BlockPos) -> bool,
        >,
    ) -> bool {
        // Nobody bends down in a jump, but a step of one block down straightens nobody up.
        if self.grounded {
            self.footing = self.pose.position.y;
        }
        let free = !self.flying && !self.climbing;
        let flat = self.pose.posture == Posture::Swimming;
        let swims =
            free && self.wet && input.races() && (flat || terrain.is_deep());
        let low = self.grounded || self.pose.posture == Posture::Sneaking;
        // The same key leads down in water, on ladders and in the air.
        let sneaks = free && !self.wet && low && input.direction.y < 0.;
        // Without room to stand a body stays flat, or lies down if it came to be there.
        let cramped =
            !terrain.fits(Posture::Standing) && terrain.fits(Posture::Swimming);
        self.pose.posture = if swims || cramped {
            Posture::Swimming
        } else if self.flying {
            Posture::Flying
        } else if sneaks {
            Posture::Sneaking
        } else {
            Posture::Standing
        };
        swims
    }

    /// Turn a direction of the keys by the view, in simulation precision even though the
    /// angle is f32.
    fn turned(&self, direction: DVec3) -> DVec3 {
        DQuat::from_rotation_y(f64::from(self.pose.yaw)) * direction
    }

    /// Find the way of one interval through the air.
    fn fly(&mut self, input: MoveInput, dt: f64) -> DVec3 {
        // The server slows a frozen or laden body down in the air as well.
        let load = if input.laden { PlayerPose::LADEN } else { 1. };
        self.turned(input.direction).normalize_or_zero()
            * PlayerPose::FLY_SPEED
            * load
            * self.pace
            * dt
    }

    /// Find the way of one interval through water with the body stretched out, wherever the
    /// view leads.
    ///
    /// Near the surface a swimmer who neither looks nor dives down floats up to it and stays
    /// there, with the eye in the air. Nothing else gets a swimmer above that line, except
    /// for a bank.
    fn swim(
        &mut self,
        input: MoveInput,
        terrain: &StepTerrain<
            impl Fn(BlockPos, &mut Vec<Aabb>),
            impl Fn(BlockPos) -> bool,
        >,
        dt: f64,
    ) -> DVec3 {
        let speed = PlayerPose::SWIM_SPEED * self.pace;
        let keys = input.direction.with_y(0.).normalize_or_zero() * speed;
        let mut way = self.pose.rotation() * keys;
        way.y =
            (way.y + input.direction.y * Self::SWIM_UP).clamp(-speed, speed);
        if let Some(line) = terrain.waterline() {
            let gap = line - self.pose.position.y;
            if input.direction.y >= 0. && self.pose.look().y >= Self::LEVEL {
                way = self.turned(keys);
                way.y = if terrain.has_bank(way * dt) {
                    Self::SWIM_UP
                } else {
                    (gap / dt).clamp(-Self::SWIM_UP, Self::SWIM_UP)
                };
            } else {
                way.y = way.y.min(gap.max(0.) / dt);
            }
        }
        self.vertical_speed = way.y;
        way * dt
    }

    /// Find the way of one interval on foot, upright in water or on a ladder.
    fn walk(
        &mut self,
        input: MoveInput,
        terrain: &StepTerrain<
            impl Fn(BlockPos, &mut Vec<Aabb>),
            impl Fn(BlockPos) -> bool,
        >,
        dt: f64,
    ) -> DVec3 {
        let direction = self.turned(input.direction);
        let speed = if self.wet {
            PlayerPose::WADE_SPEED
        } else if self.pose.posture != Posture::Standing {
            // Crawling is no faster than sneaking.
            PlayerPose::SNEAK_SPEED
        } else if input.sprint && !input.laden {
            PlayerPose::SPRINT_SPEED
        } else {
            Self::WALK
        };
        let ground = if self.wet { 1. } else { self.ground };
        let pace = self.pace * ground;
        let mut delta =
            direction.with_y(0.).normalize_or_zero() * speed * pace * dt;
        delta.y = if self.climbing {
            self.vertical_speed = 0.;
            input.direction.y * PlayerPose::CLIMB_SPEED * dt
        } else {
            self.vertical_delta(input, terrain, delta, dt)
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
            self.climbing || !self.flying && vertical_hit && delta.y < 0.;
        self.pose.position = feet;
        // Below that step it is a fall.
        let fallen = self.footing - feet.y;
        if !self.grounded
            && fallen > 1. + Self::GROUND_PROBE
            && self.pose.posture == Posture::Sneaking
        {
            self.pose.posture = Posture::Standing;
        }
        if vertical_hit {
            self.vertical_speed = 0.;
        }
    }

    /// Continue a stroke over a bank, otherwise integrate the jump and gravity.
    fn vertical_delta(
        &mut self,
        input: MoveInput,
        terrain: &StepTerrain<
            impl Fn(BlockPos, &mut Vec<Aabb>),
            impl Fn(BlockPos) -> bool,
        >,
        horizontal: DVec3,
        dt: f64,
    ) -> f64 {
        if self.wet {
            return self.tread(input.direction.y, terrain, horizontal, dt);
        }
        let jump = input.direction.y > 0.;
        // Whoever swims towards a bank gets onto it without a jump.
        if (jump || input.races())
            && self.vertical_speed > 0.
            && terrain.has_bank(horizontal)
        {
            // Air gravity would cut the stroke short just above the waterline.
            return self.stroke(Self::SWIM_UP, dt);
        }
        if jump && self.vertical_speed == 0. && terrain.grounded() {
            self.vertical_speed = Self::JUMP;
        }
        // Average velocity keeps the apex independent of tick size.
        let rise = (self.vertical_speed - 0.5 * Self::GRAVITY * dt) * dt;
        self.vertical_speed -= Self::GRAVITY * dt;
        rise
    }

    /// Go up or down in water with the body upright, or sink without either key.
    ///
    /// The way up ends with the head above the surface, except in front of a bank and for a
    /// hop from the ground of shallow water. Otherwise everybody could walk on water.
    fn tread(
        &mut self,
        way: f64,
        terrain: &StepTerrain<
            impl Fn(BlockPos, &mut Vec<Aabb>),
            impl Fn(BlockPos) -> bool,
        >,
        horizontal: DVec3,
        dt: f64,
    ) -> f64 {
        if way < 0. {
            return self.stroke(-Self::SWIM_UP, dt);
        }
        if way > 0. {
            let line = terrain.surface().map(|it| it - Self::DRAFT);
            let gap = line.map_or(f64::MAX, |it| it - terrain.hull.place.y);
            let stroke = Self::SWIM_UP * dt;
            if gap >= stroke
                || gap <= 0. && self.grounded
                || terrain.has_bank(horizontal)
            {
                return self.stroke(Self::SWIM_UP, dt);
            }
            // Come to rest exactly there, so that a body that keeps still sends no moves.
            if gap >= 0. || -gap <= stroke && self.vertical_speed <= 0. {
                self.vertical_speed = 0.;
                return gap;
            }
        }
        // Limit even the first submerged tick after a long fall to the sink speed.
        let start = self.vertical_speed.max(-Self::SINK);
        self.vertical_speed =
            (start - Self::WATER_GRAVITY * dt).max(-Self::SINK);
        (start + self.vertical_speed) * 0.5 * dt
    }

    /// Go up or down at an even speed.
    fn stroke(&mut self, speed: f64, dt: f64) -> f64 {
        self.vertical_speed = speed;
        speed * dt
    }

    /// Expose the movement mode to key binding conditions.
    pub(crate) fn is_flying(&self) -> bool {
        self.flying
    }

    /// Tell whether the body is bent down, for the camera and the avatar.
    pub(crate) fn is_sneaking(&self) -> bool {
        self.pose.posture == Posture::Sneaking
    }

    /// Tell whether any part of the body is in water.
    pub fn is_wet(&self) -> bool {
        self.wet
    }

    /// Tell whether a ladder, a rope or a scaffold carries the body.
    pub fn is_climbing(&self) -> bool {
        self.climbing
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
        (mut motion, mut input): (ResMut<'_, Self>, ResMut<'_, MoveInput>),
        time: Res<'_, Time<Fixed>>,
        terrain: TerrainQuery<'_>,
        (vitals, player, content): (
            Res<'_, LocalVitals>,
            Res<'_, ClientInventory>,
            Res<'_, ClientContent>,
        ),
        mut last: ResMut<'_, LastSent>,
        mut moves: MessageWriter<'_, PlayerMove>,
    ) {
        // Even a stalled tick must retire the previous movement interval.
        motion.previous = Some(motion.pose.position);
        // The server allows a body in the cold or in heavy armor no more than this.
        motion.pace = vitals.meters.as_ref().map_or(1., |vitals| vitals.pace())
            * player.inventory.pace(&content.0);
        motion.ground = terrain.footing(motion.pose.position);
        // Whoever comes back beside a seam can already reach into a layer that is still on
        // its way, and has to wait for whatever is there to stand on.
        let feet = motion.pose.position;
        let mut body = motion.pose.bounds();
        body.min.y -= Self::GROUND_PROBE;
        let below = BlockPos::from(feet - DVec3::Y * f64::from(CHUNK_SIZE));
        if !terrain.awaits(below) && !body.enters(|pos| terrain.awaits(pos)) {
            let before = motion.pose;
            motion.step(
                *input,
                time.delta_secs_f64(),
                |pos, out| terrain.obstacles(pos, out),
                |pos| terrain.fluid(pos),
                |pos| {
                    let climb = terrain.climb(pos);
                    climb.is_some_and(|it| before.grasps(pos, it))
                },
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
        BlockId, CHUNK_LAYERS, ChunkCells, ChunkStorage, ItemStack,
        WORLD_HEIGHT,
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
                            let body = motion.pose.bounds();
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
            .insert_resource(ClientInventory::builder().mode(default()).build())
            .init_resource::<crate::blanks::Blanks>()
            .init_resource::<crate::smithing::Anvils>()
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
                .insert_resource(
                    ClientInventory::builder().mode(default()).build(),
                )
                .init_resource::<crate::blanks::Blanks>()
                .init_resource::<crate::smithing::Anvils>()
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
        use Posture::{Flying, Sneaking, Standing};
        for (flying, grounded, posture, expected) in [
            (false, true, Standing, Sneaking),
            (false, false, Standing, Standing),
            (false, false, Sneaking, Sneaking),
            (true, false, Sneaking, Flying),
        ] {
            // There is only air, so the body falls from the first step on.
            let mut pool = Pool::new("core:air", DVec3::NEG_Y);
            let world = pool.0.world_mut();
            let mut motion = world.resource_mut::<Motion>();
            motion.flying = flying;
            motion.grounded = grounded;
            motion.pose.posture = posture;
            pool.advance(1);
            let world = pool.0.world_mut();
            let mut sent = world.resource_mut::<Messages<PlayerMove>>();
            let postures: Vec<_> =
                sent.drain().map(|it| it.0.posture).collect();
            assert_eq!(postures, [expected], "{flying} {grounded} {posture:?}");
            let motion = world.resource::<Motion>();
            let dip = PlayerPose::EYE_HEIGHT
                - (motion.pose.eye().y - motion.pose.position.y);
            let low = PlayerPose::EYE_HEIGHT - expected.eye_height();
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
            assert_eq!(pose.posture == Posture::Sneaking, low, "{fallen}");
        }
        let pose = pool.0.world().resource::<Motion>().pose;
        assert!(start - pose.position.y > 2., "{pose:?}");
        assert_eq!(pose.posture, Posture::Standing);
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
        world.init_resource::<crate::Paused>();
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
        let mut chunks = world.resource_mut::<ClientChunks>();
        // Two blocks deep, so that the surface is above the chest.
        for y in 8..=9 {
            let pos = BlockPos(IVec3::new(7, y, 7));
            let cells = chunks.0.get_mut(&pos.chunk()).unwrap();
            cells.set(pos.local(), water.into());
        }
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

    /// The fluids of the real pack slow a walk down.
    #[test]
    fn wading_is_slow() {
        let mut pool = Pool::new("base:water-fresh", DVec3::NEG_X);
        assert!((pool.advance(60).x - 5.8).abs() < 1e-6);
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

    /// Metal on the body slows it down as much as the server expects, wood does not.
    #[test]
    fn heavy_armor_slows_every_step() {
        let distance = |armor: &[&str]| {
            let mut pool = Pool::new("base:water-fresh", DVec3::NEG_X);
            let world = pool.0.world_mut();
            let content =
                std::sync::Arc::clone(&world.resource::<ClientContent>().0);
            let mut player = world.resource_mut::<ClientInventory>();
            for code in armor {
                let item = content.items.id(code).unwrap();
                let def = content.items.def(item).unwrap();
                let part = def.garment.as_ref().unwrap().slot.index();
                player.inventory.garments[part] =
                    ItemStack::fresh(item, 1, &content);
            }
            8. - pool.advance(20).x
        };
        let bare = distance(&[]);
        let [leather, chains, plates] =
            ["leather", "tin-bronze-chain", "iron-plate"]
                .map(|kind| format!("base:{kind}-armor"));
        for (armor, share) in [
            (&["base:wooden-armor"][..], 1.),
            (&["base:copper-scale-armor"], 0.95),
            (&[&*leather, &*chains], 0.9),
            (&[&*leather, &*chains, &*plates], 0.85),
        ] {
            let slow = distance(armor) / bare;
            assert!((slow - share).abs() < 1e-6, "{armor:?}: {slow}");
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
        let body = Posture::Standing.bounds(DVec3::ZERO);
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

    /// What fills a cell of a small pool in these tests.
    #[derive(Clone, Copy, PartialEq)]
    enum Cell {
        Air,
        Water,
        Rock,
    }

    /// A player in a world that is a rule for its cells.
    struct Swimmer<W> {
        motion: Motion,
        world: W,
    }

    impl MoveInput {
        /// Hold sprint and forward.
        fn swim() -> Self {
            Self::builder().direction(DVec3::NEG_Z).sprint(true).build()
        }
    }

    impl<W: Fn(IVec3) -> Cell> Swimmer<W> {
        /// Put somebody into this world who looks north, up or down by this angle.
        fn new(world: W, position: DVec3, pitch: f32) -> Self {
            let pose = PlayerPose::builder()
                .position(position)
                .yaw(0.)
                .pitch(pitch)
                .build();
            Self {
                motion: Motion::from(pose),
                world,
            }
        }

        /// List the solid boxes of a cell.
        fn rocks(world: &W, pos: BlockPos, out: &mut Vec<Aabb>) {
            if world(pos.0) == Cell::Rock {
                out.push(ShapeBox::FULL.to_aabb(pos));
            }
        }

        /// Hold the keys for some ticks, and never let the body get into a block, or the
        /// posture say anything else than the body does.
        fn hold(&mut self, input: MoveInput, ticks: usize) -> PlayerPose {
            for _ in 0..ticks {
                let Self { motion, world } = self;
                motion.step(
                    input,
                    1. / 60.,
                    |pos, out| Self::rocks(world, pos, out),
                    |pos| world(pos.0) == Cell::Water,
                    |_| false,
                );
                let pose = motion.pose;
                let stuck = pose
                    .bounds()
                    .intersects(|pos, out| Self::rocks(world, pos, out));
                assert!(!stuck, "{pose:?}");
                // The server asks at the end of every move whether a flat body belongs there.
                let room = !Posture::Standing
                    .bounds(pose.position)
                    .intersects(|pos, out| Self::rocks(world, pos, out));
                let flat = pose.posture == Posture::Swimming;
                assert!(!flat || motion.wet || !room, "{pose:?}");
            }
            self.motion.pose
        }

        /// Tell whether the eye is under water, as fog and breath see it.
        fn is_diving(&self) -> bool {
            let Self { motion, world } = self;
            let water = |pos: BlockPos| world(pos.0) == Cell::Water;
            motion.pose.eye_underwater(water)
        }
    }

    impl Cell {
        /// Fill so many cells above the rock at the bottom of the world with water.
        fn lake(pos: IVec3, top: i32) -> Self {
            match pos.y {
                ..=0 => Self::Rock,
                y if y <= top => Self::Water,
                _ => Self::Air,
            }
        }
    }

    /// One second of every way to move covers as much as the player is told. A road helps only
    /// on dry land.
    #[test]
    fn every_speed_is_what_it_says() {
        let input = |sprint, down| {
            MoveInput::builder()
                .direction(DVec3::NEG_Z - DVec3::Y * down)
                .sprint(sprint)
                .build()
        };
        for (depth, input, speed) in [
            (0, input(false, 0.), PlayerPose::WALK_SPEED),
            (0, input(true, 0.), PlayerPose::SPRINT_SPEED),
            (0, input(false, 1.), PlayerPose::SNEAK_SPEED),
            (1, input(false, 0.), PlayerPose::WADE_SPEED),
            // Nobody can swim where the water is only one block deep.
            (1, input(true, 0.), PlayerPose::WADE_SPEED),
            (3, input(false, 0.), PlayerPose::WADE_SPEED),
            (3, input(true, 0.), PlayerPose::SWIM_SPEED),
        ] {
            for ground in [1., 1.3] {
                let lake = |pos| Cell::lake(pos, depth);
                let feet = DVec3::new(0.5, 1., 0.5);
                let mut swimmer = Swimmer::new(lake, feet, 0.);
                swimmer.motion.ground = ground;
                let start = swimmer.hold(input, 5).position;
                let end = swimmer.hold(input, 60).position;
                let covered = start.xz().distance(end.xz());
                let speed = if depth == 0 { speed * ground } else { speed };
                let share = covered / speed;
                assert!((share - 1.).abs() < 0.01, "{speed}: {covered}");
            }
        }
    }

    /// A swimmer goes where the view leads, at the same speed in every direction.
    #[test]
    fn swimming_follows_the_view() {
        for pitch in [-1.5, -0.8, -0.3, 0., 0.5, 1.2] {
            let start = DVec3::new(0.5, 30., 0.5);
            let lake = |pos| Cell::lake(pos, 60);
            let mut swimmer = Swimmer::new(lake, start, pitch);
            let pose = swimmer.hold(MoveInput::swim(), 60);
            assert_eq!(pose.posture, Posture::Swimming);
            let way = pose.position - start;
            let expected = pose.look() * PlayerPose::SWIM_SPEED;
            assert!(way.distance(expected) < 0.04, "{pitch}: {way}");
        }
        // Jump and descend add to that, but no level speed.
        for (stroke, rise) in [(1., 3.), (-1., -3.)] {
            let start = DVec3::new(0.5, 30., 0.5);
            let lake = |pos| Cell::lake(pos, 60);
            let mut swimmer = Swimmer::new(lake, start, 0.);
            let mut input = MoveInput::swim();
            input.direction.y = stroke;
            let way = swimmer.hold(input, 60).position - start;
            assert!((way.y - rise).abs() < 0.03, "{way}");
            assert!((way.z + PlayerPose::SWIM_SPEED).abs() < 0.04, "{way}");
        }
    }

    /// The surface holds a swimmer with the eye above it, and only looking down or the key
    /// for it leads away.
    #[test]
    fn swimmers_float_at_the_surface() {
        let lake = |pos| Cell::lake(pos, 10);
        let surface = 10. + f64::from(BlockShape::FLUID_SURFACE);
        // Upright they come from below, with the eye at the surface or just below it.
        for (pitch, below) in [(0., 1.6), (-0.19, 1.), (1.5, 0.5), (0.7, -0.2)]
        {
            let feet = DVec3::new(0.5, surface - below, 0.5);
            let mut swimmer = Swimmer::new(lake, feet, pitch);
            swimmer.hold(MoveInput::swim(), 40);
            for _ in 0..60 {
                let mut input = MoveInput::swim();
                // Not even a stroke up leads out of the water.
                input.direction.y = f64::from(u8::from(pitch > 1.));
                let before = swimmer.motion.pose.position;
                let pose = swimmer.hold(input, 1);
                let eye = pose.eye().y - surface;
                assert!((eye - 0.15).abs() < 1e-6, "{pitch}: {eye}");
                assert!(!swimmer.is_diving() && swimmer.motion.is_wet());
                let speed = before.distance(pose.position) * 60.;
                assert!((speed - PlayerPose::SWIM_SPEED).abs() < 1e-6);
            }
            swimmer.motion.pose.pitch = -0.4;
            swimmer.hold(MoveInput::swim(), 30);
            assert!(swimmer.is_diving());
            swimmer.motion.pose.pitch = 0.;
            swimmer.hold(MoveInput::swim(), 60);
            assert!(!swimmer.is_diving());
            let mut dive = MoveInput::swim();
            dive.direction.y = -1.;
            swimmer.hold(dive, 30);
            assert!(swimmer.is_diving());
        }
        // Farther below nothing pulls a swimmer up who looks ahead.
        let feet = DVec3::new(0.5, surface - 2., 0.5);
        let pose = Swimmer::new(lake, feet, 0.).hold(MoveInput::swim(), 60);
        assert_eq!(pose.position.y, feet.y);
        // A roof of ice leaves no surface to go to.
        let ice = |pos: IVec3| match pos.y {
            11 => Cell::Rock,
            _ => Cell::lake(pos, 10),
        };
        let feet = DVec3::new(0.5, 9.2, 0.5);
        let mut swimmer = Swimmer::new(ice, feet, 0.);
        assert_eq!(swimmer.hold(MoveInput::swim(), 60).position.y, feet.y);
        assert!(swimmer.is_diving());
    }

    /// Upright in water, jump leads up, descend leads down and nothing means sinking.
    #[test]
    fn treading_water_goes_up_and_down() {
        let lake = |pos| Cell::lake(pos, 60);
        for (stroke, rise) in [(1., 3.), (0., -2.), (-1., -3.)] {
            let start = DVec3::new(0.5, 30., 0.5);
            let mut swimmer = Swimmer::new(lake, start, 0.);
            let direction = DVec3::new(1., stroke, 0.);
            let input = MoveInput::builder().direction(direction).build();
            swimmer.hold(input, 30);
            let from = swimmer.motion.pose.position;
            let pose = swimmer.hold(input, 60);
            assert_eq!(pose.posture, Posture::Standing);
            let way = pose.position - from;
            assert!((way.y - rise).abs() < 1e-6, "{way}");
            assert!((way.x - PlayerPose::WADE_SPEED).abs() < 1e-6, "{way}");
        }
    }

    /// Whoever treads water keeps the head above the surface and the chest below it, so nobody
    /// walks on water. In shallow water the same key is a hop.
    #[test]
    fn treading_water_keeps_the_chest_wet() {
        let lake = |pos| Cell::lake(pos, 10);
        let surface = 10. + f64::from(BlockShape::FLUID_SURFACE);
        for (feet, ahead) in [(5., 0.), (9.5, 0.), (5., 1.), (9.5, 1.)] {
            let start = DVec3::new(0.5, feet, 0.5);
            let mut swimmer = Swimmer::new(lake, start, 0.);
            let direction = DVec3::new(ahead, 1., 0.);
            let input = MoveInput::builder().direction(direction).build();
            for _ in 0..120 {
                let pose = swimmer.hold(input, 1);
                let above = pose.eye().y - surface;
                assert!(feet > 9. || above < 0.4, "{above}");
            }
            let from = swimmer.motion.pose.position;
            for _ in 0..60 {
                let pose = swimmer.hold(input, 1);
                let above = pose.eye().y - surface;
                assert!((0.3..0.4).contains(&above), "{above}");
                assert!(!swimmer.motion.grounded);
            }
            let way = swimmer.motion.pose.position.x - from.x;
            let expected = PlayerPose::WADE_SPEED * ahead;
            assert!((way - expected).abs() < 1e-6, "{way}");
            // A body that keeps still sends no moves.
            let still = swimmer.motion.pose;
            assert!(ahead != 0. || still == swimmer.hold(input, 9));
        }
        // The water of this puddle is one block deep.
        let puddle = |pos| Cell::lake(pos, 1);
        let mut wader = Swimmer::new(puddle, DVec3::new(0.5, 1., 0.5), 0.);
        let input = MoveInput::builder().direction(DVec3::Y).build();
        wader.hold(MoveInput::default(), 5);
        let top = (0..60)
            .map(|_| wader.hold(input, 1).position.y)
            .fold(0., f64::max);
        assert!((1.4..1.7).contains(&top), "{top}");
    }

    /// Only a sprint ahead with free arms is a swim, and whatever ends it lets the body stand.
    #[test]
    fn letting_go_of_the_keys_ends_a_swim() {
        let lake = |pos| Cell::lake(pos, 10);
        let mut walk = MoveInput::swim();
        walk.sprint = false;
        let mut back = MoveInput::swim();
        back.direction = DVec3::Z;
        let mut laden = MoveInput::swim();
        laden.laden = true;
        let mut fly = MoveInput::swim();
        fly.toggle_fly = true;
        for (input, speed) in [
            (walk, PlayerPose::WADE_SPEED),
            (back, PlayerPose::WADE_SPEED),
            (laden, PlayerPose::WADE_SPEED),
            (MoveInput::default(), 0.),
            (fly, PlayerPose::FLY_SPEED),
        ] {
            let feet = DVec3::new(0.5, 5., 0.5);
            let mut swimmer = Swimmer::new(lake, feet, 0.);
            let before = swimmer.hold(MoveInput::swim(), 10);
            assert_eq!(before.posture, Posture::Swimming);
            let after = swimmer.hold(input, 1);
            let expected = if input.toggle_fly {
                Posture::Flying
            } else {
                Posture::Standing
            };
            assert_eq!(after.posture, expected);
            let way = after.position.xz().distance(before.position.xz()) * 60.;
            assert!((way - speed).abs() < 1e-6, "{way} {speed}");
        }
        // On the bottom of a shallow pool nobody lies down, but whoever comes swimming
        // from the deep part goes on.
        let shelf = |pos: IVec3| match pos.z {
            ..=-3 if pos.y < 10 => Cell::Rock,
            _ => Cell::lake(pos, 10),
        };
        let mut swimmer = Swimmer::new(shelf, DVec3::new(0.5, 10., -5.), 0.);
        assert_eq!(
            swimmer.hold(MoveInput::swim(), 30).posture,
            Posture::Standing
        );
        let mut swimmer = Swimmer::new(shelf, DVec3::new(0.5, 9.5, 0.5), 0.);
        let pose = swimmer.hold(MoveInput::swim(), 120);
        assert_eq!(pose.posture, Posture::Swimming);
        assert!(pose.position.z < -6., "{pose:?}");
    }

    /// A gap of one block lets swimmers in, and nobody gets stuck there, wet or dry.
    #[test]
    fn low_channels_let_swimmers_through_and_out() {
        // A pool in the south, then a channel through the rock at its bottom that rises out
        // of the water in the middle, and a room in the north.
        for water in [-20, -8] {
            let world = |pos: IVec3| match (pos.y, pos.z) {
                (..=0, _) => Cell::Rock,
                (2.., -14..=-3) => Cell::Rock,
                (1, -14..=-3) if pos.z < water => Cell::Air,
                (_, ..=-15) if pos.z < water => Cell::Air,
                _ => Cell::lake(pos, 4),
            };
            let feet = DVec3::new(0.5, 1.2, 0.5);
            let mut swimmer = Swimmer::new(world, feet, 0.);
            swimmer.motion.pose.pitch = -0.3;
            let pose = swimmer.hold(MoveInput::swim(), 90);
            assert!((-6. ..-4.).contains(&pose.position.z), "{pose:?}");
            // Without any key the body stays where it is, flat on the ground.
            let pose = swimmer.hold(MoveInput::default(), 60);
            assert_eq!(pose.posture, Posture::Swimming);
            assert!((pose.position.y - 1.).abs() < 1e-6, "{pose:?}");
            // Back out again, upright as soon as there is room.
            let back = MoveInput::builder().direction(DVec3::Z).build();
            let mut other = Swimmer::new(world, pose.position, 0.);
            let pose = other.hold(back, 240);
            assert_eq!(pose.posture, Posture::Standing);
            assert!(pose.position.z > 0., "{pose:?}");
            // Through to the other side, partly at a crawl.
            let pose = swimmer.hold(MoveInput::swim(), 120);
            let dry = water == -8;
            let expected = if dry { -11. ..-8. } else { -15. ..-12. };
            assert!(expected.contains(&pose.position.z), "{pose:?}");
            if dry {
                let before = pose.position;
                let after = swimmer.hold(MoveInput::swim(), 30);
                assert_eq!(after.posture, Posture::Swimming);
                let way = before.distance(after.position) * 2.;
                assert!((way - PlayerPose::SNEAK_SPEED).abs() < 1e-6, "{way}");
                assert!(swimmer.motion.grounded && !swimmer.motion.is_wet());
            }
            swimmer.hold(MoveInput::swim(), 240);
            let pose = swimmer.hold(MoveInput::default(), 2);
            assert_eq!(pose.posture, Posture::Standing);
            assert!(pose.position.z < -14.3, "{pose:?}");
        }
    }

    /// Whoever keeps swimming towards a bank ends up standing on it. A cliff stops a swimmer
    /// without a bob.
    #[test]
    fn swimmers_get_onto_a_bank() {
        for depth in [1, 2, 6] {
            for height in 0..=2 {
                let shore = |pos: IVec3| match pos.z {
                    ..=-6 if pos.y <= depth + height => Cell::Rock,
                    _ => Cell::lake(pos, depth),
                };
                let feet = f64::from(depth) + 0.625;
                let start = DVec3::new(0.5, feet, 0.5);
                let mut swimmer = Swimmer::new(shore, start, -0.1);
                swimmer.motion.pose.posture = Posture::Swimming;
                swimmer.motion.pose.yaw = 0.3;
                let pose = swimmer.hold(MoveInput::swim(), 180);
                if height == 2 {
                    assert_eq!(pose.posture, Posture::Swimming);
                    assert!((pose.position.y - feet).abs() < 1e-6, "{pose:?}");
                    continue;
                }
                assert!(pose.position.z < -6.3, "{depth} {height} {pose:?}");
                assert_eq!(pose.position.y, f64::from(depth + height + 1));
                assert_eq!(pose.posture, Posture::Standing);
                assert!(swimmer.motion.grounded);
            }
        }
    }

    /// A roof two blocks above the land leaves room to get out of the water.
    #[test]
    fn low_roofs_let_swimmers_out() {
        for height in 0..=1 {
            let shore = |pos: IVec3| match pos.z {
                ..=-6 if pos.y <= 6 + height => Cell::Rock,
                ..=-6 if pos.y >= 9 + height => Cell::Rock,
                _ => Cell::lake(pos, 6),
            };
            let start = DVec3::new(0.5, 6.625, 0.5);
            let mut swimmer = Swimmer::new(shore, start, 0.);
            swimmer.motion.pose.posture = Posture::Swimming;
            let pose = swimmer.hold(MoveInput::swim(), 180);
            assert!(pose.position.z < -6.3, "{height} {pose:?}");
            assert_eq!(pose.position.y, f64::from(7 + height));
            assert_eq!(pose.posture, Posture::Standing);
        }
    }

    /// Nobody gets out of the water at a cliff, and holding the keys there ends in rest. A bank
    /// of one block is no cliff.
    #[test]
    fn cliffs_keep_waders_in_the_water() {
        let surface = 6. + f64::from(BlockShape::FLUID_SURFACE);
        // In the middle of the water, and with only one side of the body in it.
        for (height, x) in [0, 1, 2, 9]
            .into_iter()
            .flat_map(|height| [0.5, 1.1].map(|x| (height, x)))
        {
            let shore = |pos: IVec3| match pos.z {
                ..=-3 if pos.y <= 6 + height => Cell::Rock,
                _ if pos.x > 0 && pos.y > 0 => Cell::Air,
                _ => Cell::lake(pos, 6),
            };
            let start = DVec3::new(x, 4., 0.5);
            let mut wader = Swimmer::new(shore, start, 0.);
            let direction = DVec3::new(0., 1., -1.);
            let input = MoveInput::builder().direction(direction).build();
            let mut last = wader.motion.pose;
            for step in 0..300 {
                let pose = wader.hold(input, 1);
                if height > 1 {
                    assert!(pose.position.y < surface - 1.2, "{pose:?}");
                    assert!(step < 200 || pose == last, "{pose:?}");
                }
                last = pose;
            }
            let landed = last.position.z < -3.;
            assert_eq!(landed, height <= 1, "{height} {x}: {last:?}");
        }
    }

    /// Whoever runs off a cliff into a lake swims at once, and falls again behind the edge of
    /// a waterfall.
    #[test]
    fn dives_and_falls_change_the_posture() {
        // Rock in the south, a lake that ends at an edge in the north.
        let world = |pos: IVec3| match pos.z {
            1.. if pos.y < 25 => Cell::Rock,
            -10..=0 => Cell::lake(pos, 15),
            ..=-11 if pos.y < 5 => Cell::Rock,
            _ => Cell::Air,
        };
        let mut swimmer = Swimmer::new(world, DVec3::new(0.5, 25., 2.5), 0.);
        let mut wet = false;
        for _ in 0..400 {
            let pose = swimmer.hold(MoveInput::swim(), 1);
            wet |= swimmer.motion.is_wet();
            // The body is flat exactly while it is in the water.
            let flat = pose.posture == Posture::Swimming;
            let bound = pose.position.z > -10.4 && pose.position.y < 16.;
            assert!(!flat || bound, "{pose:?}");
        }
        let pose = swimmer.motion.pose;
        assert!(wet && pose.position.z < -12., "{pose:?}");
        assert_eq!((pose.position.y, pose.posture), (5., Posture::Standing));
    }

    /// Scaffolds carry a body in water as well, upright and without any swim.
    #[test]
    fn scaffolds_in_water_are_climbed() {
        let mut input = MoveInput::swim();
        input.direction = DVec3::Y;
        let pose = PlayerPose::builder()
            .position(DVec3::new(0.5, 1., 0.5))
            .yaw(0.)
            .pitch(0.)
            .build();
        let mut motion = Motion::from(pose);
        for _ in 0..30 {
            let column = |pos: BlockPos| pos.0.xz() == IVec2::ZERO;
            motion.step(input, 1. / 60., Motion::floor, |_| true, column);
        }
        assert!((motion.pose.position.y - 2.5).abs() < 1e-6);
        assert!(motion.is_climbing() && motion.is_wet());
        assert_eq!(motion.pose.posture, Posture::Standing);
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
        assert!(
            motion.pose.position.distance(DVec3::new(0., 1., -4.317)) < 0.04
        );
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
            (motion.pose.position - start).abs_diff_eq(DVec3::X * 4.317, 0.01)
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

    /// A rope or a ladder stops whoever falls right in front of it, but lets everybody pass
    /// who only brushes against it, and it is a way out at the top.
    #[test]
    fn ropes_carry_who_is_in_front_of_them() {
        let start = |x| {
            Motion::from(
                PlayerPose::builder()
                    .position(DVec3::new(x, 9., 0.5))
                    .yaw(0.)
                    .pitch(0.)
                    .build(),
            )
        };
        // The rope hangs beside a wall that is as high as its top.
        let boxes = |pos: BlockPos, out: &mut Vec<Aabb>| {
            Motion::floor(pos, out);
            if pos.0.x == -1 && (1..=6).contains(&pos.0.y) {
                out.push(ShapeBox::FULL.to_aabb(pos));
            }
        };
        let hold = |motion: &mut Motion, keys, ticks| {
            let input = MoveInput::builder().direction(keys).build();
            for _ in 0..ticks {
                let before = motion.pose;
                let climb = |pos: BlockPos| {
                    let rope =
                        pos.0.xz() == IVec2::ZERO && (3..=6).contains(&pos.0.y);
                    rope && before.grasps(pos, voxelith_core::Climb::Line)
                };
                motion.step(input, 1. / 60., boxes, |_| false, climb);
            }
            motion.pose.position
        };
        // At 1.2 the body still reaches into the cell of the rope.
        let mut passer = start(1.2);
        assert_eq!(hold(&mut passer, DVec3::ZERO, 120).y, 1.);
        // Falling into it from the side works in the middle of a rope as well.
        let mut faller = start(1.2);
        hold(&mut faller, DVec3::ZERO, 24);
        let caught = hold(&mut faller, DVec3::NEG_X, 12);
        assert!(caught.y > 3. && faller.is_climbing(), "{caught}");
        assert_eq!(hold(&mut faller, DVec3::ZERO, 60).y, caught.y);
        // Up over the edge, and back onto the rope and down.
        let ticks = (1..60)
            .find(|_| hold(&mut faller, DVec3::Y, 1).y >= 7.)
            .expect("the top");
        let speed = (7. - caught.y) * 60. / f64::from(ticks);
        assert!((speed - PlayerPose::CLIMB_SPEED).abs() < 0.2, "{speed}");
        assert_eq!(hold(&mut faller, DVec3::ZERO, 20).y, 7.);
        let away = hold(&mut faller, DVec3::NEG_X, 20);
        assert!(away.x < -0.3 && away.y > 6.999, "{away}");
        let back = hold(&mut faller, DVec3::X, 20);
        assert!((0. ..1.).contains(&back.x) && back.y > 6.999, "{back}");
        let down = hold(&mut faller, DVec3::NEG_Y, 60).y;
        assert!((down - 4.).abs() < 0.1, "{down}");
    }

    /// A real client and a real server, with land, a lake and land again to the north.
    #[derive(TypedBuilder)]
    struct Shore {
        app: App,
        server: App,
        /// The feet of a player at the beginning.
        home: DVec3,
        /// Client frames before the server gets anything, so that moves arrive in bursts.
        burst: usize,
        #[builder(default)]
        refusals: usize,
    }

    impl Shore {
        /// The lake lies between these blocks north of the beginning.
        const LAKE: std::ops::RangeInclusive<i32> = 5..=13;

        /// Shape the land around the spawn, and wait until the client knows it.
        fn new(dir: &std::path::Path, burst: usize) -> Self {
            use bevy::time::TimeUpdateStrategy;
            use voxelith_server::{ChunkMap, PlayerVitals, ServerPlugin};
            let (mut app, mut server, _) = Harness::placement_scene(dir);
            // The middle of a layer keeps the whole course within a small view.
            let spawn = app.world().resource::<Motion>().pose.position;
            let size = f64::from(CHUNK_SIZE);
            let middle = (spawn / size).floor() * size + size / 2.;
            let home = DVec3::new(middle.x + 0.5, spawn.y, middle.z + 10.5);
            let feet = home.floor().as_ivec3();
            let home = home.with_y(f64::from(feet.y));
            let blocks = Harness::pack();
            let [rock, water] = ["base:granite", "base:water-fresh"]
                .map(|code| blocks.blocks.id(code).unwrap());
            for (x, z) in
                (-3..=3_i32).flat_map(|x| (-3..=26).map(move |z| (x, z)))
            {
                for y in -7..=5 {
                    let wet = Self::LAKE.contains(&z) && (-4..0).contains(&y);
                    let block = match y {
                        _ if wet && x.abs() < 3 => water,
                        ..0 => rock,
                        _ => BlockId::AIR,
                    };
                    let at = BlockPos(feet + IVec3::new(x, y, -z));
                    ChunkMap::set_block(server.world_mut(), at, block);
                }
            }
            let step = TimeUpdateStrategy::ManualDuration(ServerPlugin::TICK);
            app.insert_resource(step);
            Harness::capture(&mut app);
            for _ in 0..20 {
                server.update();
                app.update();
            }
            let world = server.world_mut();
            let pose = PlayerPose::builder()
                .position(home)
                .yaw(0.)
                .pitch(0.)
                .build();
            let mut players =
                world.query::<(&mut PlayerPose, &mut PlayerVitals)>();
            let (mut place, mut state) =
                players.single_mut(world).expect("player");
            *place = pose;
            *state = voxelith_core::Vitals::fresh().into();
            *app.world_mut().resource_mut::<Motion>() = Motion::from(pose);
            Self::builder()
                .app(app)
                .server(server)
                .home(home)
                .burst(burst)
                .build()
        }

        /// Let half a second pass on both sides, and check that they agree after every burst.
        fn wait(&mut self) {
            for _ in 0..10_usize.div_ceil(self.burst) {
                for _ in 0..self.burst {
                    self.app.update();
                    let mut sent = self
                        .app
                        .world_mut()
                        .resource_mut::<Messages<Correction>>();
                    self.refusals += sent.drain().count();
                }
                for _ in 0..self.burst {
                    self.server.update();
                }
                assert_eq!(self.refusals, 0, "{:?}", self.pose());
                let world = self.server.world_mut();
                let mut poses = world.query::<&PlayerPose>();
                let pose = *poses.single(world).unwrap();
                assert_eq!(pose, self.pose());
            }
        }

        /// Read the prediction of the client.
        fn pose(&self) -> PlayerPose {
            self.app.world().resource::<Motion>().pose
        }

        /// Tell how far north the player is, and how high above the land.
        fn place(&self) -> (f64, f64) {
            let way = self.pose().position - self.home;
            (-way.z, way.y)
        }

        /// Read the air that the server leaves.
        fn air(&mut self) -> f32 {
            let world = self.server.world_mut();
            let mut states = world.query::<&voxelith_server::PlayerVitals>();
            states.single(world).unwrap().vitals.air
        }
    }

    /// Nobody is pulled back in flight, however long it takes and also through water.
    #[test]
    fn a_real_server_follows_a_flight() {
        let dir = tempfile::tempdir().unwrap();
        let mut shore = Shore::new(dir.path(), 1);
        shore.wait();
        Harness::press_key(&mut shore.app, KeyCode::KeyF);
        Harness::press_key(&mut shore.app, KeyCode::KeyW);
        // To and fro above the land first, and then below the surface of the lake.
        for turn in 0..16_u8 {
            let mut motion = shore.app.world_mut().resource_mut::<Motion>();
            motion.pose.yaw = f32::from(turn % 2) * std::f32::consts::PI;
            if turn == 11 {
                Harness::press_key(&mut shore.app, KeyCode::ShiftLeft);
            }
            shore.wait();
            assert_eq!(shore.pose().posture, Posture::Flying);
        }
        assert!(shore.place().1 < 0., "{:?}", shore.place());
    }

    /// Run into a lake, swim through it, dive, climb the other bank and run on: the server
    /// agrees with every step of a real client, also when a whole second arrives at once.
    #[test]
    fn a_real_server_follows_a_swim() {
        use voxelith_core::Vitals;
        for burst in [1, 7, 20] {
            let dir = tempfile::tempdir().unwrap();
            let mut shore = Shore::new(dir.path(), burst);
            shore.wait();
            for key in [KeyCode::KeyW, KeyCode::ControlLeft] {
                Harness::press_key(&mut shore.app, key);
            }
            let mut swum = false;
            for _ in 0..16 {
                shore.wait();
                swum |= shore.pose().posture == Posture::Swimming;
                assert!(shore.air() >= Vitals::MAX_AIR, "{:?}", shore.pose());
                if shore.place().0 > 14. {
                    break;
                }
            }
            // It stands on the other side, where the land is as high as here.
            let (north, high) = shore.place();
            assert!(swum && north > 14. && high < 0.2, "{north} {high}");
            Harness::release_key(&mut shore.app, KeyCode::ControlLeft);
            // Back into the lake, and down to its bottom.
            let mut motion = shore.app.world_mut().resource_mut::<Motion>();
            motion.pose.yaw = std::f32::consts::PI;
            while shore.place().0 > 11. {
                shore.wait();
            }
            let mut motion = shore.app.world_mut().resource_mut::<Motion>();
            motion.pose.pitch = -1.;
            Harness::press_key(&mut shore.app, KeyCode::ControlLeft);
            for _ in 0..3 {
                shore.wait();
            }
            assert_eq!(shore.pose().posture, Posture::Swimming);
            assert!(shore.place().1 < -2., "{:?}", shore.place());
            assert!(shore.air() < Vitals::MAX_AIR);
            // Look ahead and up again, and leave the lake where it began.
            let mut motion = shore.app.world_mut().resource_mut::<Motion>();
            motion.pose.pitch = 0.9;
            for _ in 0..20 {
                shore.wait();
                if shore.place().0 < 3. {
                    break;
                }
            }
            let (north, high) = shore.place();
            assert!(north < 3. && high < 0.2, "{north} {high}");
            assert_eq!(shore.pose().posture, Posture::Standing);
            Harness::release_key(&mut shore.app, KeyCode::ControlLeft);
            Harness::release_key(&mut shore.app, KeyCode::KeyW);
            shore.wait();
        }
    }
}
