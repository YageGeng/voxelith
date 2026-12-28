//! Server-timed holds bind each bite, ignition, throw or batch of work to the original hand
//! and target.
use std::time::Duration;

use bevy::{
    ecs::{entity::EntityHashMap, query::QueryItem, system::SystemParam},
    math::DVec3,
    prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockPos, BowDef, Content, Feat, GameMode, Gear, HeldSlot, Inventory,
    ItemDef, ItemId, ItemStack, UseAction,
};
use voxelith_protocol::{
    Carrying, Hold, HoldUse, Noise, PlayerPose, WorkStopped,
};

use crate::{
    ChunkMap, DropSpawn, Edits, PlayerInventory, PlayerVitals,
    edits::Reach,
    fire::Fires,
    luck::Luck,
    movement::{Gait, Movement},
    playlog::{News, Note},
    reports::Reports,
    session::Session,
    wildlife::{Beasts, Fishery, Milking, Voices},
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

/// How far a held action has got after another tick.
#[derive(PartialEq, Eq)]
enum Progress {
    /// It needs more time.
    Waiting,
    Done,
    /// The hand or the target does not allow it any more.
    Broken,
}

impl PlayerInventory {
    /// Take one piece of food or one portion out of this hand, and return it together with
    /// a vessel that finds no room.
    fn bite(
        &mut self,
        slot: HeldSlot,
        content: &Content,
    ) -> Option<(ItemStack, Option<ItemStack>)> {
        let stack = *self.inventory.held(slot)?;
        // Creative players keep the food, so nothing can be left of it.
        let pays = self.mode == GameMode::Survival;
        let over = match stack.leftover(content).filter(|_| pays) {
            // The rest of a crock stays in the hand.
            Some(rest) if rest.meal.is_some() => self
                .exchange(slot, rest, content)
                .expect("the food is in the hand"),
            // The bowl may fall back into the hand that has let go of it.
            rest => {
                self.spend(slot, 1);
                rest.and_then(|bowl| self.inventory.insert(bowl, content))
            },
        };
        self.queue_snapshot();
        Some((stack, over))
    }

    /// Capture the original stack and pre-drain hunger before inventory input.
    fn prepare_hold(
        &self,
        hold: Hold,
        state: &PlayerVitals,
        (content, fires, chunks): (&Content, &Fires, &ChunkMap),
        carries: bool,
    ) -> Option<HeldUse> {
        let Hold { slot, target } = hold;
        // Selection travels separately and applies later this tick. All actions
        // must pass still_held against that selection before gaining any time.
        Reach::free_hand(state, carries).ok()?;
        let stack =
            self.inventory.held(slot).filter(|stack| stack.count > 0)?;
        let action = match target {
            // Only the next ticks tell whether water or an animal is in sight.
            None => {
                let hungry = state.vitals.can_eat(self.mode);
                let action = UseAction::bare(stack, hungry, content)?;
                // Nobody draws an empty string.
                self.inventory
                    .feeds(action, &content.items)
                    .then_some(action)?
            },
            Some(pos) => {
                let block = content.blocks.target(chunks.cell(pos)?);
                UseAction::at(pos, block, stack, content, &fires.blocks)?
            },
        };
        Some(HeldUse::builder().slot(slot).action(action).build())
    }
}

impl PlayerVitals {
    /// Take in one piece of food, and tell how much it has filled the stomach. A full one
    /// wastes the rest, and some food makes sick.
    fn digest(
        &mut self,
        stack: &ItemStack,
        content: &Content,
        rng: &mut fastrand::Rng,
    ) -> Option<f32> {
        let gain = stack.nourishment(content)?;
        let before = self.vitals.satiety;
        self.vitals.eat(&gain);
        let food = content.items.def(stack.item).and_then(ItemDef::edible);
        if let Some(sickness) = food.and_then(|food| food.plain()?.sickness)
            && rng.f32() < sickness.chance
        {
            tracing::debug!("got sick from {stack:?}");
            self.vitals.sicken(sickness.hours);
        }
        Some(self.vitals.satiety - before)
    }
}

/// Everything that work on an animal needs besides the player who does it.
#[derive(SystemParam)]
pub(crate) struct Handling<'w, 's> {
    world: Movement<'w>,
    beasts: Beasts<'w, 's>,
    drops: MessageWriter<'w, DropSpawn>,
    // The deeds of a hunter have a way of their own in here, see [`Beasts`].
    notes: MessageWriter<'w, Note>,
}

/// A player with a hold on an animal.
type Handler<'a> = (
    Entity,
    &'a PlayerPose,
    &'a mut HeldUse,
    &'a mut PlayerInventory,
    &'a mut PlayerVitals,
    &'a Gait,
);

impl Handling<'_, '_> {
    /// Cut a carcass up, which leaves everything beside it.
    fn butcher(
        &mut self,
        (id, slot): (Entity, HeldSlot),
        carcass: Entity,
        player: &mut PlayerInventory,
    ) {
        let Some((at, yields)) = self.beasts.butcher(carcass, id) else {
            return;
        };
        player.wear(slot, self.world.content());
        for stack in yields {
            self.drops.write(
                DropSpawn::builder()
                    .pos(at + DVec3::Y * 0.3)
                    .stack(stack)
                    .velocity(Vec3::Y)
                    .build(),
            );
        }
    }

    /// Tie an animal to the rope in the hand. The same rope lets go of the one that hangs
    /// on it.
    fn tether(
        &mut self,
        (id, slot): (Entity, HeldSlot),
        animal: Entity,
        player: &mut PlayerInventory,
    ) {
        // The last use lasts until the animal comes off.
        let rope = player.inventory.held(slot);
        let left = rope.and_then(|it| it.durability);
        let last = left == Some(1) && player.mode == GameMode::Survival;
        if !self.beasts.untie(animal, id)
            && self.beasts.tether(animal, id, last)
            && !last
        {
            player.wear(slot, self.world.content());
        }
    }

    /// Milk an animal into the vessel in the hand, or get a kick.
    fn milk(
        &mut self,
        animal: Entity,
        vessel: ItemId,
        (id, pose, hold, mut player, mut state, gait): QueryItem<
            '_,
            '_,
            Handler<'static>,
        >,
    ) {
        let content = self.world.content();
        match self.beasts.milk(animal, id, vessel) {
            Some(Milking::Milk(milk)) => {
                tracing::debug!("{id} got {milk:?} from {animal}");
                if let Some(rest) = player.fill(hold.slot, milk, content) {
                    DropSpawn::at_feet(pose, rest).overflow(
                        id,
                        &mut self.drops,
                        &mut self.notes,
                    );
                }
            },
            Some(Milking::Kick(assault)) => {
                let body = (pose, gait.is_low());
                state.take(&assault, body, &mut player, content);
            },
            None => {},
        }
    }
}

impl HeldUse {
    /// Let another tick of the action pass, if the hand still holds what it began with and
    /// everything else allows it. Every timed action goes through here.
    fn progress(
        &mut self,
        inventory: &Inventory,
        allowed: bool,
        time: &Time<Fixed>,
    ) -> Progress {
        if !allowed || !self.still_held(inventory) {
            return Progress::Broken;
        }
        // Exact fixed steps complete an action without a floating-point tolerance.
        self.elapsed += time.delta();
        if self.elapsed < self.action.duration() {
            Progress::Waiting
        } else {
            Progress::Done
        }
    }

    /// Start over with the next bite or batch while the button is still down.
    fn go_on(&mut self) {
        self.elapsed = Duration::ZERO;
    }

    /// Resolve the last use or release before this tick's passive satiety drain.
    pub(crate) fn receive(
        mut commands: Commands<'_, '_>,
        (registry, fires, chunks): (
            Res<'_, Registry>,
            Res<'_, Fires>,
            Res<'_, ChunkMap>,
        ),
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
                let world = (&*registry.0, &*fires, &*chunks);
                player.prepare_hold(hold, state, world, carries)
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
            let allowed = edits.can_ignite(id, pos, &drill);
            match action.progress(&player.inventory, allowed, &time) {
                Progress::Waiting => continue,
                Progress::Done => {
                    edits.light(id, pos);
                    // As with mining, creative tools never pay for a successful use.
                    player.wear(action.slot, edits.content());
                },
                Progress::Broken => {},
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
            let UseAction::Process {
                pos,
                process: begun,
                ..
            } = action.action
            else {
                continue;
            };
            let slot = action.slot;
            // A station that has changed does something else, so it needs a new press.
            let ready = |edits: &Edits<'_, '_>, player: &PlayerInventory| {
                let process = edits.batch(id, pos, slot, player)?;
                (process.id == begun)
                    .then_some(())
                    .ok_or("the station has changed")
            };
            let obstacle = ready(&edits, &player).err();
            if let Some(reason) = obstacle {
                edits.reports.refuse(id, "process", Some(pos), reason);
            }
            let allowed = obstacle.is_none();
            match action.progress(&player.inventory, allowed, &time) {
                Progress::Waiting => continue,
                Progress::Done => {
                    edits.process(id, pose, pos, slot, &mut player);
                    // The hand goes on by itself for as long as the material lasts.
                    if action.still_held(&player.inventory)
                        && ready(&edits, &player).is_ok()
                    {
                        action.go_on();
                        continue;
                    }
                },
                Progress::Broken => {},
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
                        crowded: obstacle == Some(Edits::CROWDED),
                    },
                });
            }
        }
    }

    /// Keep the string drawn, and shoot along the present sight once it is let go.
    pub(crate) fn shoot(
        mut commands: Commands<'_, '_>,
        (time, world): (Res<'_, Time<Fixed>>, Movement<'_>),
        mut voices: Voices<'_, '_>,
        mut players: Query<'_, '_, Handler<'_>>,
        (mut reports, mut drops): (Reports<'_>, MessageWriter<'_, DropSpawn>),
        mut rng: Local<'_, Luck>,
    ) {
        for (id, pose, mut action, mut player, state, gait) in &mut players {
            let UseAction::Draw(bow) = action.action else {
                continue;
            };
            let held = action.still_held(&player.inventory)
                && state.vitals.dead.is_none();
            if held && !action.released {
                action.elapsed += time.delta();
                continue;
            }
            commands.entity(id).remove::<Self>();
            let content = world.content();
            let Some(Gear::Bow { bow, .. }) =
                bow.usable_gear(&content.items).filter(|_| held)
            else {
                continue;
            };
            let Some(shot) = bow.release(action.elapsed) else {
                continue;
            };
            let eye = BlockPos::from(pose.eye());
            if world.cell(eye).is_none() {
                let reason = "chunk not loaded";
                reports.refuse(id, "shoot", Some(eye), reason);
                continue;
            }
            let arrow = player.inventory.take_arrow(bow, &content.items);
            let Some(arrow) = arrow else { continue };
            player.wear(action.slot, content);
            player.queue_snapshot();
            let moving = if gait.is_moving() {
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
            drops.write(DropSpawn::shot(pose, arrow, id, (shot, way)));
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
        (mut reports, mut drops): (Reports<'_>, MessageWriter<'_, DropSpawn>),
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
            let gear = rod.usable_gear(&content.items).filter(|_| held);
            if let Some(Gear::Rod(rod)) = gear {
                let out = fishery.has_line(id);
                if !hold.released
                    && (out && fishery.watch(id, pose, rod)
                        || !out && fishery.cast(id, pose, rod))
                {
                    continue;
                }
                let catch = hold.released.then(|| fishery.land(id, pose, rod));
                if let Some(fish) = catch.flatten() {
                    tracing::debug!("{id} caught {fish:?}");
                    player.wear(hold.slot, content);
                    if let Some(rest) = player.give(fish, content) {
                        let drop = DropSpawn::at_feet(pose, rest);
                        reports.overflow(&mut drops, id, drop);
                    }
                    reports.did(id, Feat::Fish);
                }
            }
            Fishery::reel_in(&mut commands, id);
            commands.entity(id).remove::<Self>();
        }
    }

    /// Work on the animal in sight, dead or alive, and hand over what comes of it.
    pub(crate) fn handle(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        mut handling: Handling<'_, '_>,
        mut players: Query<'_, '_, Handler<'_>>,
    ) {
        for mut handler in &mut players {
            let (id, pose, hold, player, state, _) = &mut handler;
            let (id, action, slot) = (*id, hold.action, hold.slot);
            if !action.needs_animal() {
                continue;
            }
            let sight = pose.ray(pose.look());
            let dead = matches!(action, UseAction::Butcher(_));
            let animal = handling.beasts.in_reach(&handling.world, sight, dead);
            if animal.is_some() && hold.animal != animal {
                hold.animal = animal;
                hold.go_on();
            }
            let allowed = animal.is_some() && state.vitals.dead.is_none();
            let progress = hold.progress(&player.inventory, allowed, &time);
            if progress == Progress::Waiting {
                continue;
            }
            if progress == Progress::Done
                && let Some(animal) = animal
            {
                match action {
                    UseAction::Butcher(_) => {
                        handling.butcher((id, slot), animal, player);
                    },
                    UseAction::Tether(_) => {
                        handling.tether((id, slot), animal, player);
                    },
                    UseAction::Milk(vessel) => {
                        handling.milk(animal, vessel, handler);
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
        (time, world): (Res<'_, Time<Fixed>>, Movement<'_>),
        mut players: Query<'_, '_, Handler<'_>>,
        (mut reports, mut drops): (Reports<'_>, MessageWriter<'_, DropSpawn>),
    ) {
        for (id, pose, mut action, mut player, state, _) in &mut players {
            if !matches!(action.action, UseAction::Throw(_)) {
                continue;
            }
            let alive = state.vitals.dead.is_none();
            let progress = action.progress(&player.inventory, alive, &time);
            if progress == Progress::Waiting {
                continue;
            }
            if progress == Progress::Done {
                let eye = BlockPos::from(pose.eye());
                if world.cell(eye).is_none() {
                    let reason = "chunk not loaded";
                    reports.refuse(id, "throw", Some(eye), reason);
                } else if let Some(stack) =
                    player.launch(action.slot, world.content())
                {
                    tracing::debug!("{id} threw {stack:?} from {eye:?}");
                    drops.write(DropSpawn::launched(pose, stack, id));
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
        mut players: Query<'_, '_, Handler<'_>>,
        mut rng: Local<'_, Luck>,
        (mut reports, mut drops): (Reports<'_>, MessageWriter<'_, DropSpawn>),
    ) {
        let content = &registry.0;
        for (id, pose, mut action, mut player, mut state, _) in &mut players {
            // Ignition reads vitals through Edits, so only this system borrows them mutably.
            let UseAction::Eat(item) = action.action else {
                continue;
            };
            let food = content.items.def(item).and_then(ItemDef::edible);
            let hungry = food.is_some() && state.vitals.can_eat(player.mode);
            let progress = action.progress(&player.inventory, hungry, &time);
            if progress == Progress::Waiting {
                continue;
            }
            if progress == Progress::Done
                && let Some((eaten, over)) = player.bite(action.slot, content)
            {
                if player.mode == GameMode::Survival
                    && let Some(gain) = state.digest(&eaten, content, &mut rng)
                {
                    reports.note(id, News::Satiety(gain.into()));
                }
                if food.is_some_and(|food| food.is_meal()) {
                    tracing::debug!("{id} ate the meal {eaten:?}");
                    reports.did(id, Feat::Meal);
                }
                if let Some(over) = over {
                    let drop = DropSpawn::at_feet(pose, over);
                    reports.overflow(&mut drops, id, drop);
                }
                if state.vitals.can_eat(player.mode)
                    && action.still_held(&player.inventory)
                {
                    action.go_on();
                    continue;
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
        app.insert_resource(Fires::try_from(&content).unwrap())
            .insert_resource(Registry(Arc::new(content)))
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
