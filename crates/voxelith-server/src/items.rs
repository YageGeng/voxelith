//! Authoritative dropped-item simulation and chunk snapshots.
use std::time::Duration;

use bevy::{
    ecs::system::SystemParam, math::DVec3, platform::collections::HashMap,
    prelude::*,
};
use bevy_replicon::prelude::Replicated;
use typed_builder::TypedBuilder;
use voxelith_core::{
    Aabb, BlockId, BlockPos, Chunk, ChunkPos, ItemContext, SavedItem,
};
use voxelith_protocol::{DroppedItem, ItemPosition, PlayerPose};

use crate::{DropSpawn, PlayerInventory, movement::Movement, session::Session};

/// Motion and timers are server-only. Pickup delay is measured from birth.
#[derive(Component, TypedBuilder)]
pub struct ItemBody {
    pub velocity: Vec3,
    pub age: Duration,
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
    const GRAVITY: f32 = 20.;
    const FLUID_FALL_LIMIT: f32 = -1.;
    const GROUND_RETENTION: f32 = 0.1;
    const PICKUP_RADIUS: f64 = 1.5;
    const LIFETIME: Duration = Duration::from_secs(600);
    const STOP_SPEED: f32 = 0.001;
    const HALF: DVec3 = DVec3::splat(0.125);

    /// Publish drops from both mining and inventory operations in their creation tick.
    pub(crate) fn spawn(
        mut commands: Commands<'_, '_>,
        mut requests: MessageReader<'_, '_, DropSpawn>,
    ) {
        for drop in requests.read() {
            commands.spawn((
                Replicated,
                ItemPosition(drop.pos),
                DroppedItem { stack: drop.stack },
                Self::builder()
                    .velocity(drop.velocity)
                    .age(Duration::ZERO)
                    .pickup_delay(drop.pickup_delay)
                    .build(),
            ));
        }
    }

    /// Restore only durable state, with no residual throw impulse.
    pub(crate) fn restore(commands: &mut Commands<'_, '_>, saved: &SavedItem) {
        commands.spawn((
            Replicated,
            ItemPosition(saved.pos),
            DroppedItem { stack: saved.stack },
            Self::builder()
                .velocity(Vec3::ZERO)
                .age(Duration::from_secs_f32(
                    saved.age.min(Self::LIFETIME.as_secs_f32()),
                ))
                .pickup_delay(DropSpawn::PICKUP_DELAY)
                .build(),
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
                    && def.shape.boxes().iter().any(|part| {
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
        mut players: Query<'_, '_, (&PlayerPose, &mut PlayerInventory)>,
    ) {
        for (entity, pos, mut item, body) in &mut items {
            if body.age < body.pickup_delay {
                continue;
            }
            for session in &sessions {
                let Ok((pose, mut player)) = players.get_mut(session.player)
                else {
                    continue;
                };
                if pos.0.distance_squared(pose.position)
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
                player.changed();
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
            if body.age >= ItemBody::LIFETIME {
                sim.commands.entity(entity).despawn();
            } else if due {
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
                if target.stack.count == 0
                    || donor.stack.count == 0
                    || target.stack.item != donor.stack.item
                    || target.stack.durability != donor.stack.durability
                {
                    continue;
                }
                let Some(def) =
                    self.world.content().items.def(target.stack.item)
                else {
                    continue;
                };
                let moved = donor
                    .stack
                    .count
                    .min(def.max_stack.saturating_sub(target.stack.count));
                if moved == 0 {
                    continue;
                }
                target.stack.count += moved;
                donor.stack.count -= moved;
                // A newly thrown item cannot bypass its delay by merging.
                body.pickup_delay = body.pickup_delay.max(
                    body.age + source.pickup_delay.saturating_sub(source.age),
                );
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
pub(crate) struct ItemSnapshots(HashMap<ChunkPos, Vec<(Entity, SavedItem)>>);

impl From<&Query<'_, '_, LiveItem<'_>>> for ItemSnapshots {
    /// Classify by the current centre, using floor division at negative coordinates.
    fn from(items: &Query<'_, '_, LiveItem<'_>>) -> Self {
        let mut snapshots = Self::default();
        for (entity, pos, item, body) in items {
            let chunk = BlockPos(pos.0.floor().as_ivec3()).chunk();
            snapshots.0.entry(chunk).or_default().push((
                entity,
                SavedItem {
                    pos: pos.0,
                    stack: item.stack,
                    age: body.age.as_secs_f32(),
                },
            ));
        }
        snapshots
    }
}

impl ItemSnapshots {
    /// Replace even an emptied list, retiring entities only on actual eviction.
    pub(crate) fn capture(
        &mut self,
        pos: ChunkPos,
        chunk: &mut Chunk,
        evict: Option<&mut Commands<'_, '_>>,
    ) {
        let items = self.0.remove(&pos).unwrap_or_default();
        if let Some(commands) = evict {
            for (entity, _) in &items {
                commands.entity(*entity).despawn();
            }
        }
        // Age alone never warrants a terrain write. Keep it current in case
        // a later edit needs to serialize this chunk before the next autosave.
        if chunk.items.len() == items.len()
            && chunk.items.iter().zip(&items).all(|(old, (_, new))| {
                old.pos == new.pos && old.stack == new.stack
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
        self.0.into_iter()
    }
}
