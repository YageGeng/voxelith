//! Authoritative dropped-item simulation and chunk snapshots.
use std::time::Duration;

use bevy::{
    ecs::system::SystemParam,
    math::{BVec3, DVec3},
    platform::collections::HashMap,
    prelude::*,
};
use bevy_replicon::prelude::Replicated;
use typed_builder::TypedBuilder;
use voxelith_core::{
    Aabb, BlockPos, CellState, Chunk, ChunkPos, Hull, ItemStack, Ray,
    SavedItem, WORLD_HEIGHT,
};
use voxelith_protocol::{
    DroppedItem, ItemHeading, ItemPosition, Noise, PlayerPose,
};

use crate::{
    DropSpawn, PlayerInventory, PlayerVitals, WorldClock,
    combat::{Combat, Fighters},
    deeds::Record,
    movement::Movement,
    playlog::{News, Note},
    session::Session,
    terrain::CellFilled,
    wildlife::Prey,
    world::Registry,
};

/// A weapon that somebody threw. It sticks to the first surface instead of sliding.
#[derive(TypedBuilder)]
struct Flight {
    /// Nobody knows after a reload, which only a weapon at rest survives as one.
    #[builder(default)]
    thrower: Option<Entity>,
    damage: f32,
    /// Came from a bow, and can break in whatever it hits.
    #[builder(default)]
    arrow: bool,
    /// Nobody gets hurt any more once it has hit anything.
    spent: bool,
}

/// Motion and timers are server-only. Pickup delay is measured from birth.
#[derive(Component, TypedBuilder)]
pub struct ItemBody {
    pub velocity: Vec3,
    #[builder(default)]
    pub age: Duration,
    // Only the server needs the merge policy and its associated recovery window.
    pub keep_separate: bool,
    pickup_delay: Duration,
    /// Whether somebody already had no room for it.
    #[builder(default)]
    overflow: bool,
    /// An arrow that broke in a body and is gone at the end of its step.
    #[builder(default, setter(skip))]
    broken: bool,
    #[builder(default, setter(skip))]
    flight: Option<Flight>,
    // Retain the actual supporting face, including off-centre slab contacts.
    #[builder(default, setter(skip))]
    resting: Option<(BlockPos, CellState)>,
}

type MovingItem<'a> = (
    Entity,
    &'a mut ItemPosition,
    &'a mut DroppedItem,
    &'a mut ItemBody,
    Option<&'a mut ItemHeading>,
);

impl ItemBody {
    // Gentler than player gravity so thrown drops arc instead of slamming down.
    const GRAVITY: f32 = 16.;
    const FLUID_FALL_LIMIT: f32 = -1.;
    // Fraction of horizontal speed kept per second of ground contact; a 6 m/s
    // landing slides about 1.5 m before resting.
    const GROUND_RETENTION: f32 = 0.02;
    const PICKUP_RADIUS: f64 = 1.5;
    const LIFETIME: Duration = Duration::from_secs(600);
    const RECOVERY_WINDOW: Duration = Duration::from_secs(1800);
    const STOP_SPEED: f32 = 0.001;
    // Expand the replicated centre equally along each collision axis.
    const HALF: DVec3 = DVec3::splat(ItemPosition::HALF);
    // Keep an item that was pushed out of a block clear of rounding errors.
    const CLEARANCE: f64 = 1. / 1024.;

    /// Derive the same lifetime on first spawn and after a chunk reload.
    pub fn lifetime(&self) -> Duration {
        if self.keep_separate {
            Self::RECOVERY_WINDOW
        } else {
            Self::LIFETIME
        }
    }

    /// Publish drops from both mining and inventory operations in their creation tick.
    pub(crate) fn spawn(
        mut commands: Commands<'_, '_>,
        registry: Res<'_, Registry>,
        mut requests: MessageReader<'_, '_, DropSpawn>,
    ) {
        for drop in requests.read() {
            // Players may fly past the world, but only a layer can store an item.
            let mut pos = drop.pos;
            pos.y = pos
                .y
                .clamp(Self::HALF.y, f64::from(WORLD_HEIGHT) - Self::HALF.y);
            let def = registry.0.items.def(drop.stack.item);
            let weapon = def.and_then(|def| def.weapon);
            let damage = drop.damage.or(weapon.map(|it| it.thrown));
            let flight = drop.thrower.zip(damage).map(|(thrower, damage)| {
                Flight::builder()
                    .thrower(Some(thrower))
                    .damage(damage)
                    .arrow(drop.damage.is_some())
                    .spent(false)
                    .build()
            });
            let mut body = Self::builder()
                .velocity(drop.velocity)
                .keep_separate(drop.keep_separate)
                .pickup_delay(drop.pickup_delay)
                .overflow(drop.overflow)
                .build();
            body.flight = flight;
            let heading = body
                .flight
                .is_some()
                .then(|| ItemHeading(drop.velocity.normalize_or_zero()));
            let mut item = commands.spawn((
                Replicated,
                ItemPosition(pos),
                DroppedItem { stack: drop.stack },
                body,
            ));
            if let Some(heading) = heading {
                item.insert(heading);
            }
        }
    }

    /// Restore only durable state, with no residual throw impulse.
    pub(crate) fn restore(commands: &mut Commands<'_, '_>, saved: &SavedItem) {
        // The save caught a weapon on its last flight.
        if Self::is_worn_out(&saved.stack) {
            return;
        }
        let mut body = Self::builder()
            .velocity(Vec3::ZERO)
            .keep_separate(saved.keep_separate)
            .pickup_delay(DropSpawn::PICKUP_DELAY)
            .build();
        // Clamp against the restored policy before converting large saved ages.
        body.age = Duration::from_secs_f32(
            saved.age.min(body.lifetime().as_secs_f32()),
        );
        // The first step looks for the block that holds it, so a lost one lets it fall.
        let stuck = saved.stuck.filter(|way| way.is_normalized());
        body.flight = stuck.map(|_| {
            let flight = Flight::builder().damage(0.);
            flight.spent(true).build()
        });
        let mut item = commands.spawn((
            Replicated,
            ItemPosition(saved.pos),
            DroppedItem { stack: saved.stack },
            body,
        ));
        if let Some(way) = stuck {
            item.insert(ItemHeading(way));
        }
    }

    /// Tell whether this is a thrown weapon that has come to rest.
    fn is_stuck(&self) -> bool {
        self.flight.is_some() && self.velocity == Vec3::ZERO
    }

    /// Locate the exact supporting face once on landing, even across cell edges.
    fn support(
        world: &Movement<'_>,
        pos: DVec3,
    ) -> Option<(BlockPos, CellState)> {
        let min = pos - Self::HALF;
        let max = pos + Self::HALF;
        let y = min.y.ceil() as i32 - 1;
        let mut boxes = Vec::new();
        for z in min.z.floor() as i32..max.z.ceil() as i32 {
            for x in min.x.floor() as i32..max.x.ceil() as i32 {
                let at = BlockPos(IVec3::new(x, y, z));
                boxes.clear();
                world.collision_boxes(at, &mut boxes);
                if boxes.iter().any(|face| {
                    // Shape heights are exact sixteenths at world coordinates.
                    face.max.y.to_bits() == min.y.to_bits()
                        && min.xz().cmplt(face.max.xz()).all()
                        && max.xz().cmpgt(face.min.xz()).all()
                }) {
                    return Some((at, world.cell(at)?));
                }
            }
        }
        None
    }

    /// Recognize a weapon that breaks as soon as it lands.
    fn is_worn_out(stack: &ItemStack) -> bool {
        stack.durability == Some(0)
    }

    /// Bound everything that a stuck weapon touches on any side.
    fn grasp(pos: DVec3) -> [DVec3; 2] {
        let reach = Self::HALF + Self::CLEARANCE;
        [pos - reach, pos + reach]
    }

    /// List the cells around a stuck weapon that can hold it.
    fn holders(pos: DVec3) -> impl Iterator<Item = BlockPos> {
        let [from, to] = Self::grasp(pos).map(|end| end.floor().as_ivec3());
        (from.y..=to.y).flat_map(move |y| {
            (from.z..=to.z).flat_map(move |z| {
                (from.x..=to.x).map(move |x| BlockPos(IVec3::new(x, y, z)))
            })
        })
    }

    /// Find a block that a stuck weapon touches on any side.
    fn touched(
        world: &Movement<'_>,
        pos: DVec3,
    ) -> Option<(BlockPos, CellState)> {
        let [min, max] = Self::grasp(pos);
        let mut boxes = Vec::new();
        Self::holders(pos)
            .find(|&at| {
                boxes.clear();
                world.collision_boxes(at, &mut boxes);
                boxes.iter().any(|part| {
                    min.cmplt(part.max).all() && max.cmpgt(part.min).all()
                })
            })
            .and_then(|at| Some((at, world.cell(at)?)))
    }

    /// Carry a thrown weapon through one server step and stop it at the first surface.
    fn fly(&mut self, world: &Movement<'_>, mut pos: DVec3, dt: f32) -> DVec3 {
        // Another block may have taken the place of the one that held it.
        if self.velocity == Vec3::ZERO {
            self.resting = Self::touched(world, pos);
            // The block that holds it can arrive later than the weapon itself.
            if self.resting.is_some()
                || Self::holders(pos).any(|at| world.is_missing(at))
            {
                return pos;
            }
        }
        // A sweep moves along one axis after another, so only short ones follow the path
        // around the corner of a block.
        let path = self.velocity.length() * dt;
        #[expect(clippy::cast_sign_loss, reason = "at least one step")]
        let steps = (path / ItemPosition::HALF as f32).ceil().max(1.) as u16;
        let dt = dt / f32::from(steps);
        for _ in 0..steps {
            let (next, blocked) = self.advance(world, pos, dt);
            pos = next;
            if blocked.any() {
                self.velocity = Vec3::ZERO;
                self.resting = Self::touched(world, pos);
                break;
            }
        }
        pos
    }

    /// Find the nearest free place for an item inside the new form of a cell.
    ///
    /// A sweep ignores what it starts in, so the item would stay in there for good.
    fn squeezed(
        world: &Movement<'_>,
        pos: DVec3,
        filled: BlockPos,
    ) -> Option<DVec3> {
        let mut parts = Vec::new();
        world.collision_boxes(filled, &mut parts);
        let free = |pos: DVec3| {
            let body = Hull::centered(pos, Self::HALF).bounds();
            !body.intersects(|cell, out| world.collision_boxes(cell, out))
        };
        if free(pos) {
            return None;
        }
        let reach = Self::HALF + Self::CLEARANCE;
        let shifts = parts.iter().flat_map(|part| {
            [part.min - reach - pos, part.max + reach - pos]
                .into_iter()
                .flat_map(|way| {
                    [DVec3::X, DVec3::Y, DVec3::Z].map(|axis| way * axis)
                })
        });
        shifts
            .map(|shift| (shift.length_squared(), pos + shift))
            .filter(|&(_, pos)| world.resident(pos) && free(pos))
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
            .map(|(_, pos)| pos)
    }

    /// Integrate one step against the same collision boxes as a player, and tell which axes
    /// were blocked.
    fn advance(
        &mut self,
        world: &Movement<'_>,
        mut pos: DVec3,
        dt: f32,
    ) -> (DVec3, BVec3) {
        let boxes =
            |cell, out: &mut Vec<Aabb>| world.collision_boxes(cell, out);
        let mut hull = Hull::centered(pos, Self::HALF);
        // Inventory overflow starts exactly at the feet. Lift its centre out
        // of the floor because sweeps intentionally ignore initial overlaps.
        if self.age.is_zero() && hull.bounds().intersects(boxes) {
            let raised =
                Hull::centered(pos + DVec3::Y * Self::HALF.y, Self::HALF);
            if !raised.bounds().intersects(boxes) {
                hull = raised;
                pos = raised.place;
            }
        }
        let cell = BlockPos(pos.floor().as_ivec3());
        // Commit velocity only if the entire step can enter resident terrain.
        let mut velocity = self.velocity;
        velocity.y -= Self::GRAVITY * dt;
        if world.is_fluid(cell) {
            velocity.y = velocity.y.max(Self::FLUID_FALL_LIMIT);
        }
        let wanted = velocity.as_dvec3() * f64::from(dt);
        // Nothing ever loads beyond the border, so whatever gets there just falls down.
        let motion = world.confine(&hull.bounds(), wanted);
        if motion != wanted {
            velocity = velocity.with_x(0.).with_z(0.);
        }
        let (Hull { place: next, .. }, blocked) = hull.sweep(motion, boxes);
        // Keep ownership in a resident chunk even when a fast fall skips a cell. A weapon
        // also waits for the wall ahead, since a sweep ignores what it starts in.
        if !world.resident(next)
            || self.flight.is_some()
                && Self::holders(next).any(|at| world.is_missing(at))
        {
            // Nothing ever loads above the world, so let the throw fall back.
            if next.y >= f64::from(WORLD_HEIGHT) {
                self.velocity.y = 0.;
            }
            return (pos, BVec3::FALSE);
        }
        if blocked.y && velocity.y < 0. {
            let friction = Self::GROUND_RETENTION.powf(dt);
            velocity.x *= friction;
            velocity.z *= friction;
        }
        self.velocity = Vec3::select(blocked, Vec3::ZERO, velocity);
        // Friction approaches zero asymptotically. Sleep only on a verified floor.
        if blocked.y
            && velocity.y < 0.
            && self.velocity.length_squared() < Self::STOP_SPEED.powi(2)
        {
            self.resting = Self::support(world, next);
            self.velocity = Vec3::ZERO;
        }
        (next, blocked)
    }

    /// Offer each remainder to nearby owners and acknowledge only actual transfers.
    pub(crate) fn pickup(
        mut commands: Commands<'_, '_>,
        world: Movement<'_>,
        mut items: Query<
            '_,
            '_,
            (Entity, &ItemPosition, &mut DroppedItem, &mut Self),
        >,
        sessions: Query<'_, '_, &Session>,
        mut players: Query<
            '_,
            '_,
            (
                &PlayerPose,
                &mut PlayerInventory,
                &PlayerVitals,
                &mut Record,
            ),
        >,
        mut notes: MessageWriter<'_, Note>,
    ) {
        for (entity, pos, mut item, mut body) in &mut items {
            // Nobody catches a weapon in flight, or repairs one by picking it up.
            let flies = body.flight.as_ref().is_some_and(|it| !it.spent);
            if body.age < body.pickup_delay
                || flies
                || Self::is_worn_out(&item.stack)
            {
                continue;
            }
            for session in &sessions {
                let Ok((pose, mut player, state, mut record)) =
                    players.get_mut(session.player)
                else {
                    continue;
                };
                // A corpse cannot collect its own drops after the pickup delay.
                if state.vitals.dead.is_some()
                    || pos.0.distance_squared(pose.position)
                        > Self::PICKUP_RADIUS.powi(2)
                    || !world.resident(pos.0)
                {
                    continue;
                }
                let left = player.inventory.insert(item.stack, world.content());
                if left.is_some() && !body.overflow {
                    body.overflow = true;
                    notes.write(Note {
                        player: session.player,
                        news: News::Full,
                    });
                }
                if left.is_some_and(|stack| stack.count == item.stack.count) {
                    continue;
                }
                player.queue_snapshot();
                // In a skipped night it can spoil before the tick is over.
                record.discover(&player, world.content());
                let Some(stack) = left else {
                    commands.entity(entity).despawn();
                    break;
                };
                item.stack = stack;
            }
        }
    }
}

/// Borrow the same resident terrain and live drops for movement and merging.
#[derive(SystemParam)]
pub(crate) struct ItemSimulation<'w, 's> {
    commands: Commands<'w, 's>,
    world: Movement<'w>,
    items: Query<'w, 's, MovingItem<'static>>,
    filled: MessageReader<'w, 's, CellFilled>,
    targets: Targets<'w, 's>,
}

/// Everybody whom a thrown weapon can hit, or who hears that it broke.
#[derive(SystemParam)]
struct Targets<'w, 's> {
    clock: Res<'w, WorldClock>,
    players: Fighters<'w, 's>,
    prey: Prey<'w, 's>,
    rng: Local<'s, fastrand::Rng>,
}

impl Targets<'_, '_> {
    /// How many arrows out of three survive a hit.
    const SURVIVORS: u8 = 2;

    /// Move a thrown weapon until it hits somebody or sticks, and tell where it points.
    fn carry(
        &mut self,
        world: &Movement<'_>,
        body: &mut ItemBody,
        from: DVec3,
        dt: f32,
    ) -> (DVec3, Option<Vec3>) {
        let before = body.velocity;
        let mut next = body.fly(world, from, dt);
        // It sticks the way it came, and points down once it falls again.
        let way = before.try_normalize().or(body.velocity.try_normalize());
        if let Some(Flight {
            thrower,
            damage,
            arrow,
            spent,
        }) = &mut body.flight
            && !*spent
            && let Some(thrower) = *thrower
        {
            let stop = self.hit(world, thrower, *damage, [from, next]);
            *spent = stop.is_some() || body.resting.is_some();
            if *arrow && *spent {
                self.prey.noise(Noise::ArrowHit, stop.unwrap_or(next));
            }
            if let Some(stop) = stop {
                body.broken = *arrow && self.rng.u8(..3) >= Self::SURVIVORS;
                next = stop;
                body.velocity = Vec3::ZERO;
                body.resting = None;
            }
        }
        (next, way)
    }

    /// Tell the thrower that the weapon broke where it landed.
    fn lose(&mut self, body: &ItemBody, stack: ItemStack) {
        let thrower = body.flight.as_ref().and_then(|flight| flight.thrower);
        tracing::debug!("{stack:?} broke after a throw by {thrower:?}");
        if let Some(thrower) = thrower
            && let Ok((_, _, mut inventory, ..)) = self.players.get_mut(thrower)
        {
            inventory.broke(stack.item);
        }
    }

    /// Hit the first player or animal between two points and tell where the weapon stops.
    fn hit(
        &mut self,
        world: &Movement<'_>,
        thrower: Entity,
        damage: f32,
        [from, to]: [DVec3; 2],
    ) -> Option<DVec3> {
        let path = to - from;
        let line = Ray {
            origin: from,
            dir: path.try_normalize()?,
            max_dist: path.length(),
        };
        let person = Combat::target(thrower, &line, &self.players);
        let (distance, target) = [person, self.prey.target(&line)]
            .into_iter()
            .flatten()
            .min_by(|(a, _), (b, _)| a.total_cmp(b))?;
        if let Ok((_, pose, mut inventory, mut state, _)) =
            self.players.get_mut(target)
        {
            let now = self.clock.elapsed;
            let body = (pose, self.prey.is_low(target));
            // What counts for a shield is the flight, not where it touches the body.
            let behind = pose.position - line.dir;
            let blow = (damage, behind);
            let hurt = state.strike(blow, now, body, &mut inventory, world);
            tracing::debug!(
                "a weapon thrown by {thrower} hit {target}, hurting: {hurt}"
            );
        } else {
            self.prey.strike(target, thrower, damage);
        }
        Some(from + line.dir * distance)
    }
}

impl ItemSimulation<'_, '_> {
    const MERGE_INTERVAL: Duration = Duration::from_millis(500);
    const MERGE_RADIUS: f64 = 1.;

    /// Step resident drops and collect merge candidates only on shared timer ticks.
    pub(crate) fn simulate(
        mut sim: ItemSimulation<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        mut elapsed: Local<'_, Duration>,
        mut active: Local<'_, Vec<(Entity, DVec3)>>,
    ) {
        if sim.items.is_empty() {
            *elapsed = Duration::ZERO;
            return;
        }
        sim.make_room();
        *elapsed += time.delta();
        let due = *elapsed >= Self::MERGE_INTERVAL;
        if due {
            *elapsed -= Self::MERGE_INTERVAL;
            active.clear();
        }
        for (entity, mut position, item, mut body, heading) in &mut sim.items {
            // A stable supporting cell normally proves residency too. At seams
            // the containing and underlying chunks may be evicted independently.
            let sleeping = body.velocity == Vec3::ZERO
                && body.resting.is_some_and(|(support, cell)| {
                    let center = BlockPos(position.0.floor().as_ivec3());
                    sim.world.cell(support) == Some(cell)
                        && ((support.chunk() == center.chunk()
                            && BlockPos(center.0 - IVec3::Y).chunk()
                                == center.chunk())
                            || sim.world.resident(position.0))
                });
            if !sleeping {
                body.resting = None;
                if !sim.world.resident(position.0) {
                    continue;
                }
                let dt = time.delta_secs();
                let next = if body.flight.is_some() {
                    let targets = &mut sim.targets;
                    let stack = item.stack;
                    let (next, way) =
                        targets.carry(&sim.world, &mut body, position.0, dt);
                    if let (Some(mut heading), Some(way)) = (heading, way) {
                        heading.set_if_neq(ItemHeading(way));
                    }
                    if body.broken {
                        sim.commands.entity(entity).despawn();
                        continue;
                    }
                    if body.resting.is_some() && ItemBody::is_worn_out(&stack) {
                        targets.lose(&body, stack);
                        sim.commands.entity(entity).despawn();
                        continue;
                    }
                    next
                } else {
                    body.advance(&sim.world, position.0, dt).0
                };
                position.set_if_neq(ItemPosition(next));
            }
            // Accumulate exact fixed steps, converting to seconds only at save boundaries.
            body.age += time.delta();
            if body.age >= body.lifetime() {
                sim.commands.entity(entity).despawn();
            } else if due && !body.keep_separate {
                // Exclude both donor and recipient roles before sorting.
                active.push((entity, position.0));
            }
        }
        if due {
            sim.merge(&mut active);
        }
    }

    /// Push the items aside that a closing door or a new block has caught.
    fn make_room(&mut self) {
        for &CellFilled(cell) in self.filled.read() {
            for (_, mut position, _, mut body, _) in &mut self.items {
                if BlockPos(position.0.floor().as_ivec3())
                    .0
                    .chebyshev_distance(cell.0)
                    > 1
                {
                    continue;
                }
                let next = ItemBody::squeezed(&self.world, position.0, cell);
                if let Some(next) = next {
                    tracing::debug!("pushed an item out of {cell:?}");
                    position.0 = next;
                    body.resting = None;
                }
            }
        }
    }

    /// Sort the centres along the axis on which they lie farthest apart, and name it.
    ///
    /// A fallen column of scaffolds has all of its parts at the same X and Z.
    fn line_up(active: &mut [(Entity, DVec3)]) -> usize {
        let places = active.iter().map(|&(_, pos)| pos);
        let low = places.clone().fold(DVec3::INFINITY, DVec3::min);
        let high = places.fold(DVec3::NEG_INFINITY, DVec3::max);
        let axis = (high - low).max_position();
        active.sort_unstable_by(|a, b| a.1[axis].total_cmp(&b.1[axis]));
        axis
    }

    /// Sweep sorted centres so distant drops never need a pair of mutable borrows.
    fn merge(&mut self, active: &mut [(Entity, DVec3)]) {
        let axis = Self::line_up(active);
        let mut remaining = &*active;
        while let Some((&(a, pos), tail)) = remaining.split_first() {
            remaining = tail;
            for &(b, other) in tail {
                if other[axis] - pos[axis] > Self::MERGE_RADIUS {
                    break;
                }
                if pos.distance_squared(other) > Self::MERGE_RADIUS.powi(2) {
                    continue;
                }
                let [
                    (_, _, mut target, mut body, _),
                    (_, _, mut donor, source, _),
                ] = self
                    .items
                    .get_many_mut([a, b])
                    .expect("distinct live drops");
                // Deferred despawns still appear in this query until the next system.
                if target.stack.count == 0 || donor.stack.count == 0 {
                    continue;
                }
                let Some(def) =
                    self.world.content().items.def(target.stack.item)
                else {
                    continue;
                };
                // Stage the weighted merge so full or incompatible drops do not
                // trigger Bevy change detection and redundant replication.
                let mut merged = target.stack;
                let moved = merged.merge_from(donor.stack, def.max_stack);
                if moved == 0 {
                    continue;
                }
                target.stack = merged;
                donor.stack.count -= moved;
                // Preserve both pickup waits before adopting the youngest age.
                let wait = body
                    .pickup_delay
                    .saturating_sub(body.age)
                    .max(source.pickup_delay.saturating_sub(source.age));
                body.age = body.age.min(source.age);
                body.pickup_delay = body.age + wait;
                if donor.stack.count == 0 {
                    self.commands.entity(b).despawn();
                }
            }
        }
    }
}

pub(crate) type LiveItem<'a> = (
    Entity,
    &'a ItemPosition,
    &'a DroppedItem,
    &'a ItemBody,
    Option<&'a ItemHeading>,
);

/// Group once per save boundary, including entities that crossed chunk seams.
#[derive(Default)]
pub(crate) struct ItemSnapshots {
    groups: HashMap<ChunkPos, Vec<(Entity, SavedItem)>>,
    // Autosaves skip aging alone, but the last copy in memory must not lose it.
    last_copy: bool,
}

impl From<&Query<'_, '_, LiveItem<'_>>> for ItemSnapshots {
    /// Classify by the current centre, using floor division at negative coordinates.
    fn from(items: &Query<'_, '_, LiveItem<'_>>) -> Self {
        let mut snapshots = Self::default();
        for (entity, pos, item, body, heading) in items {
            let stuck = heading.filter(|_| body.is_stuck());
            let chunk = BlockPos(pos.0.floor().as_ivec3()).chunk();
            snapshots.groups.entry(chunk).or_default().push((
                entity,
                SavedItem::builder()
                    .pos(pos.0)
                    .stack(item.stack)
                    .age(body.age.as_secs_f32())
                    .keep_separate(body.keep_separate)
                    .stuck(stuck.map(|heading| heading.0))
                    .build(),
            ));
        }
        snapshots
    }
}

impl ItemSnapshots {
    /// Treat elapsed age as a change, because these entities leave memory next.
    pub(crate) fn last_copy(mut self) -> Self {
        self.last_copy = true;
        self
    }

    /// Replace even an emptied list, retiring entities only on actual eviction.
    pub(crate) fn capture(
        &mut self,
        pos: ChunkPos,
        chunk: &mut Chunk,
        evict: Option<&mut Commands<'_, '_>>,
    ) {
        let items = self.groups.remove(&pos).unwrap_or_default();
        if let Some(commands) = evict {
            for (entity, _) in &items {
                commands.entity(*entity).despawn();
            }
        }
        // Preserve the idle-write optimization for ordinary drops. Death drops
        // must retain elapsed recovery time even across a crash.
        if chunk.items.len() == items.len()
            && chunk.items.iter().zip(&items).all(|(old, (_, new))| {
                // A replacement stack may look identical but have a different lifetime.
                old.pos == new.pos
                    && old.stack == new.stack
                    && old.keep_separate == new.keep_separate
                    && old.stuck == new.stuck
                    && (!(new.keep_separate || self.last_copy)
                        || old.age.to_bits() == new.age.to_bits())
            })
        {
            for (old, (_, new)) in chunk.items.iter_mut().zip(items) {
                old.age = new.age;
            }
        } else {
            chunk.items.clear();
            chunk.items.extend(items.into_iter().map(|(_, item)| item));
            chunk.dirty = true;
        }
    }

    /// Hand the remaining groups to shutdown after all resident layers were captured.
    pub(crate) fn unloaded(
        self,
    ) -> impl Iterator<Item = (ChunkPos, Vec<(Entity, SavedItem)>)> {
        self.groups.into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whichever way the drops lie in a row, a merge compares only direct neighbors.
    #[test]
    fn merging_follows_the_longest_axis() {
        for (axis, way) in DVec3::AXES.into_iter().enumerate() {
            // The other axes only add some noise below the merge radius.
            let mut drops: Vec<_> = (0..383)
                .map(|i| {
                    let noise = DVec3::splat(f64::from(i % 7) / 10.);
                    let pos = noise + way * f64::from(i * 5 % 383) * 2.;
                    (Entity::PLACEHOLDER, pos)
                })
                .collect();
            assert_eq!(ItemSimulation::line_up(&mut drops), axis);
            let steps = drops.array_windows().map(|[a, b]| b.1 - a.1);
            for step in steps {
                assert!(step[axis] > ItemSimulation::MERGE_RADIUS, "{step}");
            }
        }
    }
}
