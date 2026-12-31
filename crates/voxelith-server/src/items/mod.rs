//! Authoritative dropped-item simulation and chunk snapshots.
mod flight;
mod merging;

use flight::{Flight, Targets};
use merging::Loose;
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
    Aabb, BlockPos, CellState, Chunk, ChunkPos, Force, Gear, Hull, ItemDef,
    ItemStack, SavedItem, WORLD_HEIGHT,
};
use voxelith_protocol::{DroppedItem, ItemHeading, ItemPosition, PlayerPose};

use crate::{
    DropSpawn, PlayerInventory, PlayerVitals, WorldClock,
    deeds::Record,
    playlog::{News, Note},
    session::Session,
    terrain::CellFilled,
    world::{Registry, Terrain},
};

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
            let thrown = match def.and_then(ItemDef::gear) {
                Some(Gear::Spear(weapon)) => Some(Force {
                    damage: weapon.thrown * drop.stack.quality.force(),
                    level: weapon.level,
                }),
                _ => None,
            };
            let force = drop.force.or(thrown);
            let flight = drop.thrower.zip(force).map(|(thrower, force)| {
                Flight::builder()
                    .thrower(Some(thrower))
                    .force(force)
                    .arrow(drop.force.is_some())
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
            let flight = Flight::builder().force(Force::default());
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

    /// Locate the exact supporting face once on landing, even across cell edges.
    fn support(
        world: &Terrain<'_>,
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

    /// Find the nearest free place for an item inside the new form of a cell.
    ///
    /// A sweep ignores what it starts in, so the item would stay in there for good.
    fn squeezed(
        world: &Terrain<'_>,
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
        world: &Terrain<'_>,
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
        let cell = BlockPos::from(pos);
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

    /// Tell whether anybody can pick this stack up by now. Nobody catches a weapon in flight, or
    /// repairs one by picking it up.
    pub(crate) fn is_loose(&self, stack: &ItemStack) -> bool {
        let flies = self.flight.as_ref().is_some_and(|it| !it.spent);
        self.age >= self.pickup_delay && !flies && !Self::is_worn_out(stack)
    }

    /// Offer each remainder to nearby owners and acknowledge only actual transfers.
    pub(crate) fn pickup(
        mut commands: Commands<'_, '_>,
        (world, clock): (Terrain<'_>, Res<'_, WorldClock>),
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
            if !body.is_loose(&item.stack) {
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
                // Cold metal stacks with the rest at once.
                let mut found = item.stack;
                found.cool(clock.time().total_hours);
                let left = player.inventory.insert(found, world.content());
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
    world: Terrain<'w>,
    clock: Res<'w, WorldClock>,
    items: Query<'w, 's, MovingItem<'static>>,
    filled: MessageReader<'w, 's, CellFilled>,
    targets: Targets<'w, 's>,
}

impl ItemSimulation<'_, '_> {
    const MERGE_INTERVAL: Duration = Duration::from_millis(500);

    /// Step resident drops and collect merge candidates only on shared timer ticks.
    pub(crate) fn simulate(
        mut sim: ItemSimulation<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        mut elapsed: Local<'_, Duration>,
        mut active: Local<'_, Vec<Loose>>,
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
        let hours = sim.clock.time().total_hours;
        for (entity, mut position, item, mut body, heading) in &mut sim.items {
            // A stable supporting cell normally proves residency too. At seams
            // the containing and underlying chunks may be evicted independently.
            let sleeping = body.velocity == Vec3::ZERO
                && body.resting.is_some_and(|(support, cell)| {
                    let center = BlockPos::from(position.0);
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
                // Metal that has become cold is like any other. Only a merge writes that down,
                // since nobody else can tell the difference.
                let mut stack = item.stack;
                stack.cool(hours);
                // Exclude both donor and recipient roles before sorting.
                active.push(Loose {
                    entity,
                    at: position.0,
                    stack,
                });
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
                if BlockPos::from(position.0).0.chebyshev_distance(cell.0) > 1 {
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
            let chunk = BlockPos::from(pos.0).chunk();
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
            // Without a write the chunk goes on with the ages that the disk knows, or the
            // last copy would find nothing new.
            if chunk.dirty {
                for (old, (_, new)) in chunk.items.iter_mut().zip(items) {
                    old.age = new.age;
                }
            }
        } else {
            chunk.items.clear();
            chunk.items.extend(items.into_iter().map(|(_, item)| item));
            chunk.dirty = true;
        }
    }

    /// List what is left after the capture of all resident layers. It lies where no land is
    /// in memory, so no chunk can keep it yet.
    pub(crate) fn strays(self) -> Vec<SavedItem> {
        let items = self.groups.into_values().flatten();
        items.map(|(_, item)| item).collect()
    }
}
