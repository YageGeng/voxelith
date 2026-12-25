//! Authoritative dropped-item simulation and chunk snapshots.
use std::time::Duration;

use bevy::{
    ecs::system::SystemParam, math::DVec3, platform::collections::HashMap,
    prelude::*,
};
use bevy_replicon::prelude::Replicated;
use typed_builder::TypedBuilder;
use voxelith_core::{
    Aabb, BlockPos, CellState, Chunk, ChunkPos, SavedItem, WORLD_HEIGHT,
};
use voxelith_protocol::{DroppedItem, ItemPosition, PlayerPose};

use crate::{
    DropSpawn, PlayerInventory, PlayerVitals,
    deeds::Record,
    movement::Movement,
    playlog::{News, Note},
    session::Session,
    terrain::CellFilled,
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
    // Retain the actual supporting face, including off-centre slab contacts.
    #[builder(default, setter(skip))]
    resting: Option<(BlockPos, CellState)>,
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
                    .overflow(drop.overflow)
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
        world: &Movement<'_>,
        pos: DVec3,
        filled: BlockPos,
    ) -> Option<DVec3> {
        let mut parts = Vec::new();
        world.collision_boxes(filled, &mut parts);
        let free = |pos: DVec3| {
            let body = Aabb {
                min: pos - Self::HALF,
                max: pos + Self::HALF,
            };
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
            if body.age < body.pickup_delay {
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
        for (entity, mut position, _, mut body) in &mut sim.items {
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

    /// Push the items aside that a closing door or a new block has caught.
    fn make_room(&mut self) {
        for &CellFilled(cell) in self.filled.read() {
            for (_, mut position, _, mut body) in &mut self.items {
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
