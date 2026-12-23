//! Authoritative dropped-item simulation and chunk snapshots.
use std::time::Duration;

use bevy::{
    ecs::system::SystemParam, math::DVec3, platform::collections::HashMap,
    prelude::*,
};
use bevy_replicon::prelude::Replicated;
use typed_builder::TypedBuilder;
use voxelith_climate::GameTime;
use voxelith_core::{
    Aabb, BlockId, BlockPos, ChestSlots, Chunk, ChunkPos, Content, FireState,
    FoodDef, ItemContext, SavedItem, WORLD_HEIGHT,
};
use voxelith_protocol::{DroppedItem, ItemPosition, PlayerPose};
use voxelith_worldgen::EnvironmentModel;

use crate::{
    ChunkMap, DropSpawn, PlayerInventory, PlayerVitals, WorldClock,
    environment::Environment, fire::Fires, movement::Movement,
    session::Session, world::Registry,
};

/// Track live decay independently of the asynchronous overlay scheduler.
#[derive(Resource)]
pub(crate) struct SpoilageHour(pub i64);

/// Apply the current weather to a single interval of live or suspended game time.
pub(crate) struct Spoilage<'a> {
    model: &'a EnvironmentModel,
    time: GameTime,
    content: &'a Content,
}

impl<'a> Spoilage<'a> {
    const MINUTES_PER_HOUR: f32 = 60.;

    /// Borrow the weather model and item definitions shared with the running world.
    pub(crate) fn new(
        environment: &'a Environment,
        time: GameTime,
        content: &'a Content,
    ) -> Self {
        Self {
            model: &environment.simulation.model,
            time,
            // Aging applies equally in both modes, including to unowned drops.
            content,
        }
    }

    /// Convert complete hours at this position to fresh-equivalent minutes.
    fn minutes(&self, pos: DVec3, hours: i64) -> f32 {
        let cell = BlockPos(pos.floor().as_ivec3());
        let temperature = self.model.temperature(cell, self.time);
        // Multiply in floating point before ItemStack::age saturates to u32.
        hours as f32 * Self::MINUTES_PER_HOUR * FoodDef::rate(temperature)
    }

    /// Sample once per owner, including transient slots that may be open at logout.
    pub(crate) fn inventory(
        &self,
        player: &mut PlayerInventory,
        pos: DVec3,
        hours: i64,
    ) {
        if hours <= 0 {
            return;
        }
        let inv = &mut player.inventory;
        let mut minutes = None;
        let mut changed = false;
        for stack in inv
            .slots_mut()
            .flatten()
            .filter(|stack| stack.spoil.is_some())
        {
            let before = *stack;
            stack.age(
                *minutes.get_or_insert_with(|| self.minutes(pos, hours)),
                self.content,
            );
            // A saturated custom food timer may already be at its maximum.
            changed |= *stack != before;
        }
        if changed {
            player.queue_snapshot();
        }
    }

    /// Report whether a resident or suspended rack changed after food aging.
    fn rack(&self, pos: BlockPos, fire: &mut FireState, hours: i64) -> bool {
        let FireState::Pit {
            rack: Some(rack), ..
        } = fire
        else {
            return false;
        };
        if rack.stack.spoil.is_none() {
            return false;
        }
        let before = rack.stack;
        rack.stack
            .age(self.minutes(pos.0.as_dvec3(), hours), self.content);
        before != rack.stack
    }

    /// Report whether any stack in a resident or suspended chest changed.
    fn chest(&self, pos: BlockPos, chest: &mut ChestSlots, hours: i64) -> bool {
        let before = *chest;
        let mut minutes = None;
        for stack in chest.0.iter_mut().flatten() {
            if stack.spoil.is_some() {
                stack.age(
                    *minutes.get_or_insert_with(|| {
                        self.minutes(pos.0.as_dvec3(), hours)
                    }),
                    self.content,
                );
            }
        }
        *chest != before
    }

    /// Age suspended food before restoring or appending live entities.
    pub(crate) fn chunk(&self, pos: ChunkPos, chunk: &mut Chunk, hours: i64) {
        // Loaded snapshots are not yet indexed, so visit their own sparse fire map.
        for (&index, fire) in &mut chunk.fires {
            chunk.dirty |= self.rack(pos.block(index), fire, hours);
        }
        let Chunk { chests, dirty, .. } = chunk;
        for (&index, chest) in chests {
            *dirty |= self.chest(pos.block(index), chest, hours);
        }
        for item in &mut chunk.items {
            if item.stack.spoil.is_some() {
                let before = item.stack;
                item.stack.age(self.minutes(item.pos, hours), self.content);
                chunk.dirty |= item.stack != before;
            }
        }
    }

    /// Settle the previous hour before the loader publishes any caught-up stacks.
    pub(crate) fn hourly(
        environment: Res<'_, Environment>,
        (clock, mut settled): (Res<'_, WorldClock>, ResMut<'_, SpoilageHour>),
        // Pair the resident index with the chunks it addresses.
        (mut chunks, fires): (ResMut<'_, ChunkMap>, Res<'_, Fires>),
        registry: Res<'_, Registry>,
        mut players: Query<'_, '_, (&PlayerPose, &mut PlayerInventory)>,
        mut drops: Query<'_, '_, (&ItemPosition, &mut DroppedItem)>,
    ) {
        let hour = clock.time().whole_hours();
        if hour == settled.0 {
            return;
        }
        // A clock rewind starts a new interval without reversing any decay.
        let hours = hour.saturating_sub(settled.0);
        settled.0 = hour;
        if hours <= 0 {
            return;
        }
        let decay = Spoilage::new(&environment, clock.time(), &registry.0);
        // Only resident racks participate here. The loader settles new ones separately.
        for pos in fires.pits() {
            if let Some((fire, dirty)) = chunks.fire_mut(pos) {
                *dirty |= decay.rack(pos, fire, hours);
            }
        }
        let mut spoiled = Vec::new();
        for (&layer, chunk) in &mut chunks.0 {
            for (&index, chest) in &mut chunk.chests {
                let pos = layer.block(index);
                if decay.chest(pos, chest, hours) {
                    chunk.dirty = true;
                    spoiled.push(pos);
                }
            }
        }
        for (pose, mut player) in &mut players {
            if player.chest.is_some_and(|pos| spoiled.contains(&pos)) {
                player.queue_snapshot();
            }
            decay.inventory(&mut player, pose.position, hours);
        }
        for (pos, mut drop) in &mut drops {
            // Avoid dirtying replicated non-food components.
            if drop.stack.spoil.is_some() {
                let mut aged = *drop;
                aged.stack.age(decay.minutes(pos.0, hours), decay.content);
                drop.set_if_neq(aged);
            }
        }
    }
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
    // Retain the actual supporting face, including off-centre slab contacts.
    #[builder(default, setter(skip))]
    resting: Option<(BlockPos, BlockId)>,
}

type MovingItem<'a> = (
    Entity,
    &'a mut ItemPosition,
    &'a mut DroppedItem,
    &'a mut ItemBody,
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
        mut requests: MessageReader<'_, '_, DropSpawn>,
    ) {
        for drop in requests.read() {
            // Players may fly past the world, but only a layer can store an item.
            let mut pos = drop.pos;
            pos.y = pos
                .y
                .clamp(Self::HALF.y, f64::from(WORLD_HEIGHT) - Self::HALF.y);
            commands.spawn((
                Replicated,
                ItemPosition(pos),
                DroppedItem { stack: drop.stack },
                Self::builder()
                    .velocity(drop.velocity)
                    .keep_separate(drop.keep_separate)
                    .pickup_delay(drop.pickup_delay)
                    .build(),
            ));
        }
    }

    /// Restore only durable state, with no residual throw impulse.
    pub(crate) fn restore(commands: &mut Commands<'_, '_>, saved: &SavedItem) {
        let mut body = Self::builder()
            .velocity(Vec3::ZERO)
            .keep_separate(saved.keep_separate)
            .pickup_delay(DropSpawn::PICKUP_DELAY)
            .build();
        // Clamp against the restored policy before converting large saved ages.
        body.age = Duration::from_secs_f32(
            saved.age.min(body.lifetime().as_secs_f32()),
        );
        commands.spawn((
            Replicated,
            ItemPosition(saved.pos),
            DroppedItem { stack: saved.stack },
            body,
        ));
    }

    /// Locate the exact supporting face once on landing, even across cell edges.
    fn support(
        world: &Movement<'_>,
        pos: DVec3,
    ) -> Option<(BlockPos, BlockId)> {
        let min = pos - Self::HALF;
        let max = pos + Self::HALF;
        let y = min.y.ceil() as i32 - 1;
        for z in min.z.floor() as i32..max.z.ceil() as i32 {
            for x in min.x.floor() as i32..max.x.ceil() as i32 {
                let cell = BlockPos(IVec3::new(x, y, z));
                let Some(block) = world.block(cell) else {
                    continue;
                };
                let Some(def) = world.content().blocks.def(block) else {
                    continue;
                };
                if def.solid
                    // A decorative flame cannot keep a resting drop suspended.
                    && def.shape.collision_boxes().any(|part| {
                        let face = part.to_aabb(cell);
                        // Shape heights are exact sixteenths at world coordinates.
                        face.max.y.to_bits() == min.y.to_bits()
                            && min.xz().cmplt(face.max.xz()).all()
                            && max.xz().cmpgt(face.min.xz()).all()
                    })
                {
                    return Some((cell, block));
                }
            }
        }
        None
    }

    /// Integrate one server step against the same collision boxes as a player.
    fn advance(
        &mut self,
        world: &Movement<'_>,
        mut pos: DVec3,
        dt: f32,
    ) -> DVec3 {
        let boxes =
            |cell, out: &mut Vec<Aabb>| world.collision_boxes(cell, out);
        let mut bounds = Aabb {
            min: pos - Self::HALF,
            max: pos + Self::HALF,
        };
        // Inventory overflow starts exactly at the feet. Lift its centre out
        // of the floor because sweeps intentionally ignore initial overlaps.
        if self.age.is_zero() && bounds.intersects(boxes) {
            let lift = DVec3::Y * Self::HALF.y;
            let raised = Aabb {
                min: bounds.min + lift,
                max: bounds.max + lift,
            };
            if !raised.intersects(boxes) {
                bounds = raised;
                pos += lift;
            }
        }
        let cell = BlockPos(pos.floor().as_ivec3());
        // Commit velocity only if the entire step can enter resident terrain.
        let mut velocity = self.velocity;
        velocity.y -= Self::GRAVITY * dt;
        if world.is_fluid(cell) {
            velocity.y = velocity.y.max(Self::FLUID_FALL_LIMIT);
        }
        let (applied, blocked) =
            bounds.sweep(velocity.as_dvec3() * f64::from(dt), boxes);
        // Keep ownership in a resident chunk even when a fast fall skips a cell.
        if !world.resident(pos + applied) {
            // Nothing ever loads above the world, so let the throw fall back.
            if (pos + applied).y >= f64::from(WORLD_HEIGHT) {
                self.velocity.y = 0.;
            }
            return pos;
        }
        if blocked.y && velocity.y < 0. {
            let friction = Self::GROUND_RETENTION.powf(dt);
            velocity.x *= friction;
            velocity.z *= friction;
        }
        self.velocity = Vec3::select(blocked, Vec3::ZERO, velocity);
        let next = pos + applied;
        // Friction approaches zero asymptotically. Sleep only on a verified floor.
        if blocked.y
            && velocity.y < 0.
            && self.velocity.length_squared() < Self::STOP_SPEED.powi(2)
        {
            self.resting = Self::support(world, next);
            self.velocity = Vec3::ZERO;
        }
        next
    }

    /// Offer each remainder to nearby owners and acknowledge only actual transfers.
    pub(crate) fn pickup(
        mut commands: Commands<'_, '_>,
        world: Movement<'_>,
        mut items: Query<
            '_,
            '_,
            (Entity, &ItemPosition, &mut DroppedItem, &Self),
        >,
        sessions: Query<'_, '_, &Session>,
        mut players: Query<
            '_,
            '_,
            (&PlayerPose, &mut PlayerInventory, &PlayerVitals),
        >,
    ) {
        for (entity, pos, mut item, body) in &mut items {
            if body.age < body.pickup_delay {
                continue;
            }
            for session in &sessions {
                let Ok((pose, mut player, state)) =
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
                let ctx = ItemContext {
                    content: world.content(),
                    mode: player.mode,
                };
                let left = player.inventory.insert(item.stack, &ctx);
                if left.is_some_and(|stack| stack.count == item.stack.count) {
                    continue;
                }
                player.queue_snapshot();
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
        *elapsed += time.delta();
        let due = *elapsed >= Self::MERGE_INTERVAL;
        if due {
            *elapsed -= Self::MERGE_INTERVAL;
            active.clear();
        }
        for (entity, mut position, _, mut body) in &mut sim.items {
            // A stable supporting cell normally proves residency too. At seams
            // the containing and underlying chunks may be evicted independently.
            let sleeping = body.velocity == Vec3::ZERO
                && body.resting.is_some_and(|(cell, block)| {
                    let center = BlockPos(position.0.floor().as_ivec3());
                    sim.world.block(cell) == Some(block)
                        && ((cell.chunk() == center.chunk()
                            && BlockPos(center.0 - IVec3::Y).chunk()
                                == center.chunk())
                            || sim.world.resident(position.0))
                });
            if !sleeping {
                body.resting = None;
                if !sim.world.resident(position.0) {
                    continue;
                }
                let next =
                    body.advance(&sim.world, position.0, time.delta_secs());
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

    /// Sweep sorted centres so distant drops never need a pair of mutable borrows.
    fn merge(&mut self, active: &mut [(Entity, DVec3)]) {
        active.sort_unstable_by(|a, b| a.1.x.total_cmp(&b.1.x));
        let mut remaining = &*active;
        while let Some((&(a, pos), tail)) = remaining.split_first() {
            remaining = tail;
            for &(b, other) in tail {
                if other.x - pos.x > Self::MERGE_RADIUS {
                    break;
                }
                if pos.distance_squared(other) > Self::MERGE_RADIUS.powi(2) {
                    continue;
                }
                let [(_, _, mut target, mut body), (_, _, mut donor, source)] =
                    self.items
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

pub(crate) type LiveItem<'a> =
    (Entity, &'a ItemPosition, &'a DroppedItem, &'a ItemBody);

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
        for (entity, pos, item, body) in items {
            let chunk = BlockPos(pos.0.floor().as_ivec3()).chunk();
            snapshots.groups.entry(chunk).or_default().push((
                entity,
                SavedItem::builder()
                    .pos(pos.0)
                    .stack(item.stack)
                    .age(body.age.as_secs_f32())
                    .keep_separate(body.keep_separate)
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
