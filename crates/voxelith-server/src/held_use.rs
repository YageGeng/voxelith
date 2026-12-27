//! Server-timed holds bind each bite, ignition, throw or batch of work to the original hand
//! and target.
use std::time::Duration;

use bevy::{ecs::entity::EntityHashMap, math::DVec3, prelude::*};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockPos, BowDef, Content, Feat, GameMode, HeldSlot, Inventory, ItemDef,
    ToolKind, UseAction,
};
use voxelith_protocol::{
    Carrying, Hold, HoldUse, Noise, PlayerPose, WorkStopped,
};

use crate::{
    ChunkMap, DropSpawn, Edits, PlayerInventory, PlayerVitals,
    deeds::Did,
    movement::Movement,
    playlog::{News, Note},
    session::Session,
    wildlife::{Fishery, Milking, Prey, Voices, Wildlife},
    world::Registry,
};

/// All actions bind the same hand and timer, even while the other hand changes.
#[derive(Component, TypedBuilder)]
pub(crate) struct HeldUse {
    slot: HeldSlot,
    action: UseAction,
    #[builder(default)]
    elapsed: Duration,
    /// The button is up, which is when a bow shoots.
    #[builder(default)]
    released: bool,
    /// The animal that a hand works on. Another one takes the whole time again.
    #[builder(default)]
    animal: Option<Entity>,
}

/// What a player did to held actions since the last tick, with every start and end in order.
#[derive(Default)]
pub(crate) struct Presses(Vec<HoldUse>);

impl Presses {
    /// Tell whether the first thing that happened to a drawn bow or a cast line was that the
    /// button went up. A string that first got another hand or target is only relaxed.
    fn let_go(&self, bow: &HeldUse) -> bool {
        let draw = HoldUse::Start(Hold {
            slot: bow.slot,
            target: None,
        });
        self.0.iter().find(|&&it| it != draw) == Some(&HoldUse::Release)
    }
}

impl PlayerInventory {
    /// Capture the original stack and pre-drain hunger before inventory input.
    fn prepare_hold(
        &self,
        hold: Hold,
        state: &PlayerVitals,
        content: &Content,
        chunks: &ChunkMap,
        carries: bool,
    ) -> Option<HeldUse> {
        let Hold { slot, target } = hold;
        // Selection travels separately and applies later this tick. All actions
        // must pass still_held against that selection before gaining any time.
        if state.vitals.dead.is_some() || carries {
            return None;
        }
        let stack =
            self.inventory.held(slot).filter(|stack| stack.count > 0)?;
        let def = content.items.def(stack.item)?;
        let action = match target {
            None if def.edible().is_some()
                && state.vitals.can_eat(self.mode) =>
            {
                UseAction::Eat(stack.item)
            },
            None if stack.usable_weapon(&content.items).is_some() => {
                UseAction::Throw(*stack)
            },
            // Nobody draws an empty string.
            None if let Some(bow) = stack.usable_bow(&content.items) => self
                .inventory
                .has_arrow(&bow, &content.items)
                .then_some(UseAction::Draw(*stack))?,
            // Only the next tick tells whether there is water in sight.
            None if stack.usable_rod(&content.items).is_some() => {
                UseAction::Fish(*stack)
            },
            // Whether a carcass is in sight changes every tick.
            None if let Some(action) = UseAction::handling(stack, content) => {
                action
            },
            Some(pos)
                if stack.usable_tool(&content.items)
                    == Some(ToolKind::Firestarter) =>
            {
                UseAction::Ignite { pos, drill: *stack }
            },
            Some(pos) => {
                let station = content.blocks.target(chunks.cell(pos)?);
                let processing = &content.processing;
                let process =
                    processing.find(station, Some(stack), &content.items)?;
                UseAction::Process {
                    pos,
                    item: stack.item,
                    duration: process.duration,
                }
            },
            None => return None,
        };
        Some(HeldUse::builder().slot(slot).action(action).build())
    }
}

impl HeldUse {
    /// Resolve the last use or release before this tick's passive satiety drain.
    pub(crate) fn receive(
        mut commands: Commands<'_, '_>,
        (registry, chunks): (Res<'_, Registry>, Res<'_, ChunkMap>),
        sessions: Query<'_, '_, &Session>,
        mut players: Query<
            '_,
            '_,
            (
                &PlayerInventory,
                &PlayerVitals,
                Option<&mut Self>,
                Has<Carrying>,
            ),
        >,
        mut requests: MessageReader<'_, '_, FromClient<HoldUse>>,
        mut latest: Local<'_, EntityHashMap<Presses>>,
    ) {
        for request in requests.read() {
            if let ClientId::Client(client) = request.client_id
                && let Ok(session) = sessions.get(client)
            {
                let presses = latest.entry(session.player).or_default();
                presses.0.push(request.message);
            }
        }
        // A press right after a shot has to wait until the arrow is gone.
        let mut waiting = Vec::new();
        for (id, presses) in latest.drain() {
            // A release or retarget followed by a new press in one tick still breaks continuity.
            let interrupted =
                presses.0.iter().any(|it| Some(it) != presses.0.first());
            let input = match presses.0.last() {
                Some(&HoldUse::Start(hold)) => Some(hold),
                _ => None,
            };
            let Ok((player, state, current, carries)) = players.get_mut(id)
            else {
                continue;
            };
            // Retransmissions preserve time only for the same hand, stack and target.
            let start = input.and_then(|hold| {
                player.prepare_hold(hold, state, &registry.0, &chunks, carries)
            });
            // Letting go of a bow is what shoots, and that of a rod is what brings the fish.
            // Any other change only relaxes the string.
            let mut current = current;
            if let Some(old) = &mut current
                && matches!(old.action, UseAction::Draw(_) | UseAction::Fish(_))
                && presses.let_go(old)
            {
                old.released = true;
                if let Some(hold) = input {
                    waiting.push((id, Presses(vec![HoldUse::Start(hold)])));
                }
                continue;
            }
            if let Some(start) = start {
                if interrupted
                    || current.is_none_or(|old| {
                        old.slot != start.slot || old.action != start.action
                    })
                {
                    // No line stays in the water for another hand or another press.
                    Fishery::reel_in(&mut commands, id);
                    commands.entity(id).insert(start);
                }
            } else if current.is_some() {
                commands.entity(id).remove::<Self>();
            }
        }
        latest.extend(waiting);
    }

    /// Authorize the original hand after inventory input and on every subsequent tick.
    pub(crate) fn still_held(&self, inventory: &Inventory) -> bool {
        // Share the comparison with prediction, including intermediate inventory transitions.
        inventory.still_holds(self.slot, self.action)
    }

    /// Validate the live pit or kiln every tick and charge only whoever lights it.
    pub(crate) fn ignite(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        mut edits: Edits<'_, '_>,
        mut players: Query<'_, '_, (Entity, &mut Self, &mut PlayerInventory)>,
    ) {
        for (id, mut action, mut player) in &mut players {
            let UseAction::Ignite { pos, drill } = action.action else {
                continue;
            };
            if action.still_held(&player.inventory)
                && edits.can_ignite(id, pos, &drill)
            {
                action.elapsed += time.delta();
                if action.elapsed < action.action.duration() {
                    continue;
                }
                edits.light(id, pos);
                // As with mining, creative tools never pay for a successful use.
                player.wear(action.slot, edits.content());
            }
            commands.entity(id).remove::<Self>();
        }
    }

    /// Check the station and the hand every tick, and hand over one batch after the other
    /// for as long as the material lasts.
    pub(crate) fn process(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        mut edits: Edits<'_, '_>,
        mut players: Query<
            '_,
            '_,
            (Entity, &PlayerPose, &mut Self, &mut PlayerInventory),
        >,
        sessions: Query<'_, '_, (Entity, &Session)>,
        mut stops: MessageWriter<'_, ToClients<WorkStopped>>,
    ) {
        for (id, pose, mut action, mut player) in &mut players {
            let UseAction::Process { pos, duration, .. } = action.action else {
                continue;
            };
            let slot = action.slot;
            // A station that has changed may take longer, so it needs a new press.
            let ready = |edits: &Edits<'_, '_>, player: &PlayerInventory| {
                let process = edits.batch(id, pos, slot, player)?;
                (process.duration == duration)
                    .then_some(())
                    .ok_or("the station has changed")
            };
            let mut crowded = false;
            if let Err(reason) = ready(&edits, &player) {
                edits.refuse(id, "process", Some(pos), reason);
                crowded = reason == Edits::CROWDED;
            } else if action.still_held(&player.inventory) {
                action.elapsed += time.delta();
                if action.elapsed < duration {
                    continue;
                }
                edits.process(id, pose, pos, slot, &mut player);
                // The hand goes on by itself for as long as the material lasts.
                if action.still_held(&player.inventory)
                    && ready(&edits, &player).is_ok()
                {
                    action.elapsed = Duration::ZERO;
                    continue;
                }
            }
            commands.entity(id).remove::<Self>();
            // The client cannot always tell, such as when new material arrives just after
            // the last batch, and would go on until the button is up.
            let own = sessions.iter().find(|(_, it)| it.player == id);
            if let Some((client, _)) = own {
                stops.write(ToClients {
                    targets: SendTargets::Single(client.into()),
                    message: WorkStopped {
                        hold: Hold {
                            slot,
                            target: Some(pos),
                        },
                        crowded,
                    },
                });
            }
        }
    }

    /// Keep the string drawn, and shoot along the present sight once it is let go.
    pub(crate) fn shoot(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        mut edits: Edits<'_, '_>,
        (wildlife, mut voices): (Res<'_, Wildlife>, Voices<'_, '_>),
        mut players: Query<
            '_,
            '_,
            (Entity, &PlayerPose, &mut Self, &mut PlayerInventory),
        >,
        mut rng: Local<'_, fastrand::Rng>,
    ) {
        for (id, pose, mut action, mut player) in &mut players {
            let UseAction::Draw(bow) = action.action else {
                continue;
            };
            let held =
                action.still_held(&player.inventory) && !edits.is_dead(id);
            if held && !action.released {
                action.elapsed += time.delta();
                continue;
            }
            commands.entity(id).remove::<Self>();
            let content = edits.content();
            let shot = bow
                .usable_bow(&content.items)
                .filter(|_| held)
                .and_then(|bow| Some((bow, bow.release(action.elapsed)?)));
            let Some((bow, shot)) = shot else { continue };
            let eye = BlockPos(pose.eye().floor().as_ivec3());
            if edits.terrain.cell(eye).is_none() {
                edits.refuse(id, "shoot", Some(eye), "chunk not loaded");
                continue;
            }
            let arrow = player.inventory.take_arrow(&bow, &content.items);
            let Some(arrow) = arrow else { continue };
            player.wear(action.slot, content);
            player.queue_snapshot();
            let moving = if wildlife.is_moving(id) {
                BowDef::MOVING_SPREAD
            } else {
                1.
            };
            // Tilt the arrow by any angle up to the spread, in any direction.
            let off = (shot.spread * moving).to_radians() * rng.f32();
            let look = pose.look().as_vec3();
            let tilt = look.any_orthonormal_vector();
            let roll = rng.f32() * std::f32::consts::TAU;
            let tilt = Quat::from_axis_angle(look, roll) * tilt;
            let way = Quat::from_axis_angle(tilt, off) * look;
            tracing::debug!("{id} shot {arrow:?} from {eye:?}: {shot:?}");
            voices.noise(Noise::BowShot, pose.eye());
            let drop = DropSpawn::shot(pose, arrow, id, (shot, way));
            edits.terrain.drops.writer.write(drop);
        }
    }

    /// Keep the line in the water for as long as the button is down, and pull it in then.
    pub(crate) fn fish(
        mut commands: Commands<'_, '_>,
        registry: Res<'_, Registry>,
        mut fishery: Fishery<'_, '_>,
        mut players: Query<
            '_,
            '_,
            (
                Entity,
                &PlayerPose,
                &Self,
                &mut PlayerInventory,
                &PlayerVitals,
            ),
        >,
        (mut deeds, mut drops): (
            MessageWriter<'_, Did>,
            MessageWriter<'_, DropSpawn>,
        ),
    ) {
        // Something else can have taken the button away.
        for player in fishery.anglers() {
            let holds = players.get(player).is_ok_and(|(_, _, hold, ..)| {
                matches!(hold.action, UseAction::Fish(_))
            });
            if !holds {
                Fishery::reel_in(&mut commands, player);
            }
        }
        let content = &registry.0;
        for (id, pose, hold, mut player, state) in &mut players {
            let UseAction::Fish(rod) = hold.action else {
                continue;
            };
            let held = hold.still_held(&player.inventory)
                && state.vitals.dead.is_none();
            let rod = rod.usable_rod(&content.items).filter(|_| held);
            if let Some(rod) = rod {
                let out = fishery.has_line(id);
                if !hold.released
                    && (out && fishery.watch(id, pose, &rod)
                        || !out && fishery.cast(id, pose, &rod))
                {
                    continue;
                }
                let catch = hold.released.then(|| fishery.land(id, pose, &rod));
                if let Some(fish) = catch.flatten() {
                    tracing::debug!("{id} caught {fish:?}");
                    player.wear(hold.slot, content);
                    if let Some(rest) = player.give(fish, content) {
                        drops.write(DropSpawn::at_feet(pose, rest));
                    }
                    deeds.write(Did {
                        player: id,
                        feat: Feat::Fish,
                    });
                }
            }
            Fishery::reel_in(&mut commands, id);
            commands.entity(id).remove::<Self>();
        }
    }

    /// Work on the animal in sight, dead or alive, and hand over what comes of it.
    pub(crate) fn handle(
        mut commands: Commands<'_, '_>,
        (time, world): (Res<'_, Time<Fixed>>, Movement<'_>),
        mut prey: Prey<'_, '_>,
        mut players: Query<
            '_,
            '_,
            (
                Entity,
                &PlayerPose,
                &mut Self,
                &mut PlayerInventory,
                &mut PlayerVitals,
            ),
        >,
        mut drops: MessageWriter<'_, DropSpawn>,
    ) {
        for (id, pose, mut hold, mut player, mut state) in &mut players {
            let action = hold.action;
            if !action.needs_animal() {
                continue;
            }
            let sight = pose.ray(pose.look());
            let dead = matches!(action, UseAction::Butcher(_));
            let animal = prey.in_reach(&world, sight, dead);
            if let Some(animal) = animal
                && hold.still_held(&player.inventory)
                && state.vitals.dead.is_none()
            {
                if hold.animal != Some(animal) {
                    hold.animal = Some(animal);
                    hold.elapsed = Duration::ZERO;
                }
                hold.elapsed += time.delta();
                if hold.elapsed < action.duration() {
                    continue;
                }
                let slot = hold.slot;
                match action {
                    UseAction::Butcher(_) => {
                        let cut = prey.butcher(animal, id);
                        if cut.is_some() {
                            player.wear(slot, world.content());
                        }
                        let (at, yields) = cut.unwrap_or_default();
                        for stack in yields {
                            let drop = DropSpawn::builder()
                                .pos(at + DVec3::Y * 0.3)
                                .stack(stack)
                                .velocity(Vec3::Y);
                            drops.write(drop.build());
                        }
                    },
                    // The same rope lets go of the animal that hangs on it.
                    UseAction::Tether(_) => {
                        // The last use lasts until the animal comes off.
                        let rope = player.inventory.held(slot);
                        let left = rope.and_then(|it| it.durability);
                        let last = left == Some(1)
                            && player.mode == GameMode::Survival;
                        if !prey.untie(animal, id)
                            && prey.tether(animal, id, last)
                            && !last
                        {
                            player.wear(slot, world.content());
                        }
                    },
                    UseAction::Milk(vessel) => {
                        match prey.milk(animal, id, vessel) {
                            Some(Milking::Milk(milk)) => {
                                let rest =
                                    player.fill(slot, milk, world.content());
                                if let Some(rest) = rest {
                                    drops.write(DropSpawn::at_feet(pose, rest));
                                }
                            },
                            Some(Milking::Kick(assault)) => {
                                let body = (pose, prey.is_low(id));
                                let content = world.content();
                                state.take(
                                    &assault,
                                    body,
                                    &mut player,
                                    content,
                                );
                            },
                            None => {},
                        }
                    },
                    _ => {},
                }
            }
            commands.entity(id).remove::<Self>();
        }
    }

    /// Let go of a weapon along the present sight once its owner has aimed long enough.
    pub(crate) fn throw(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        mut edits: Edits<'_, '_>,
        mut players: Query<
            '_,
            '_,
            (Entity, &PlayerPose, &mut Self, &mut PlayerInventory),
        >,
    ) {
        for (id, pose, mut action, mut player) in &mut players {
            if !matches!(action.action, UseAction::Throw(_)) {
                continue;
            }
            if action.still_held(&player.inventory) && !edits.is_dead(id) {
                action.elapsed += time.delta();
                if action.elapsed < action.action.duration() {
                    continue;
                }
                let eye = BlockPos(pose.eye().floor().as_ivec3());
                if edits.terrain.cell(eye).is_none() {
                    let reason = "chunk not loaded";
                    edits.refuse(id, "throw", Some(eye), reason);
                } else if let Some(stack) =
                    player.launch(action.slot, edits.content())
                {
                    tracing::debug!("{id} threw {stack:?} from {eye:?}");
                    let drop = DropSpawn::launched(pose, stack, id);
                    edits.terrain.drops.writer.write(drop);
                }
            }
            commands.entity(id).remove::<Self>();
        }
    }

    /// Check the live stack each tick and use its freshness at completion.
    pub(crate) fn eat(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        registry: Res<'_, Registry>,
        mut players: Query<
            '_,
            '_,
            (
                Entity,
                &PlayerPose,
                &mut Self,
                &mut PlayerInventory,
                &mut PlayerVitals,
            ),
        >,
        mut rng: Local<'_, fastrand::Rng>,
        (mut deeds, mut drops, mut notes): (
            MessageWriter<'_, Did>,
            MessageWriter<'_, DropSpawn>,
            MessageWriter<'_, Note>,
        ),
    ) {
        for (id, pose, mut action, mut player, mut state) in &mut players {
            // Ignition reads vitals through Edits, so only this system borrows them mutably.
            let UseAction::Eat(item) = action.action else {
                continue;
            };
            if state.vitals.can_eat(player.mode)
                && action.still_held(&player.inventory)
                && let Some(food) =
                    registry.0.items.def(item).and_then(ItemDef::edible)
            {
                // Exact fixed steps complete a bite without a floating-point tolerance.
                action.elapsed += time.delta();
                if action.elapsed < action.action.duration() {
                    continue;
                }
                let slot = action.slot;
                if let Some(stack) = player.inventory.held(slot).copied() {
                    // The rest of a crock stays in the hand.
                    let rest = stack.leftover(&registry.0);
                    let over = match rest {
                        Some(rest) if rest.meal.is_some() => player
                            .inventory
                            .exchange(slot, rest, &registry.0)
                            .expect("the food is in the hand"),
                        // The bowl may fall back into the hand that has let go of it.
                        rest => {
                            player.inventory.take_held(slot);
                            rest.and_then(|bowl| {
                                player.inventory.insert(bowl, &registry.0)
                            })
                        },
                    };
                    let gain = stack.nourishment(&registry.0);
                    if player.mode == GameMode::Survival
                        && let Some(gain) = gain
                    {
                        let before = state.vitals.satiety;
                        state.vitals.eat(&gain);
                        if let Some(sickness) = food.sickness
                            && rng.f32() < sickness.chance
                        {
                            tracing::debug!("{id} got sick from {stack:?}");
                            state.vitals.sicken(sickness.hours);
                        }
                        // A full stomach wastes the rest of the food.
                        let change = state.vitals.satiety - before;
                        let news = News::Satiety(change.into());
                        notes.write(Note { player: id, news });
                    }
                    if food.is_meal() {
                        tracing::debug!("{id} ate the meal {stack:?}");
                        let feat = Feat::Meal;
                        deeds.write(Did { player: id, feat });
                    }
                    if let Some(over) = over {
                        let mut drop = DropSpawn::at_feet(pose, over);
                        drop.overflow = true;
                        drops.write(drop);
                        let news = News::Full;
                        notes.write(Note { player: id, news });
                    }
                    player.queue_snapshot();
                    if state.vitals.can_eat(player.mode)
                        && action.still_held(&player.inventory)
                    {
                        action.elapsed = Duration::ZERO;
                        continue;
                    }
                }
            }
            commands.entity(id).remove::<Self>();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc};

    use voxelith_core::{BlockRegistry, Content, Inventory, ItemStack, Vitals};

    use super::*;

    /// Run receive alone so an erroneous insertion cannot be hidden by tick.
    #[test]
    fn non_food_never_starts_eating() {
        let content =
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
        let mut inventory = Inventory::default();
        let stick = content.items.id("base:stick").unwrap();
        inventory.hotbar[0] = ItemStack::fresh(stick, 1, &content);
        let mut app = App::new();
        app.insert_resource(Registry(Arc::new(content)))
            .insert_resource(ChunkMap(Default::default()))
            .add_message::<FromClient<HoldUse>>()
            .add_systems(Update, HeldUse::receive);
        let player = app
            .world_mut()
            .spawn((
                PlayerInventory::builder()
                    .inventory(inventory)
                    .mode(GameMode::Survival)
                    .build(),
                PlayerVitals::from(Vitals::fresh().respawned()),
            ))
            .id();
        let client = app
            .world_mut()
            .spawn(Session {
                player,
                allowance: default(),
                horizontal_motion: None,
            })
            .id();
        app.world_mut().write_message(FromClient {
            client_id: ClientId::Client(client),
            message: HoldUse::Start(Hold {
                // Keep this request on the selected hand to isolate the food check.
                slot: HeldSlot::Hotbar(0),
                target: None,
            }),
        });
        app.update();
        assert!(app.world().get::<HeldUse>(player).is_none());
    }
}
