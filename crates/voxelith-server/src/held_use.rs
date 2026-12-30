//! Server-timed holds bind each bite, ignition, throw, batch of work or stretch with a pan to
//! the original hand and target.
use std::time::Duration;

use bevy::{
    ecs::{
        entity::EntityHashMap,
        query::QueryItem,
        schedule::ScheduleConfigs,
        system::{ScheduleSystem, SystemParam},
    },
    math::DVec3,
    prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockPos, BowDef, Content, Feat, GameMode, Gear, HeldSlot, Inventory,
    ItemDef, ItemId, ItemStack, Panful, UseAction,
};
use voxelith_protocol::{
    Carrying, Hold, HoldUse, Noise, PlayerPose, WorkStopped,
};

use crate::{
    ChunkMap, DropSpawn, Edits, PlayerInventory, PlayerVitals,
    edits::Reach,
    luck::Luck,
    movement::Gait,
    playlog::News,
    reports::Reports,
    session::Peers,
    wildlife::{Beasts, Handout, Voices},
    world::{Registry, Terrain},
};

/// All actions bind the same hand and timer, even while the other hand changes.
#[derive(Component, TypedBuilder)]
pub(crate) struct HeldUse {
    slot: HeldSlot,
    pub(crate) action: UseAction,
    #[builder(default)]
    elapsed: Duration,
    /// The button is up, which is when a bow shoots.
    #[builder(default)]
    released: bool,
    /// The animal that a hand works on. Another one takes the whole time again.
    #[builder(default)]
    animal: Option<Entity>,
    /// Whether the feet have moved since, even if they are back by now. Nobody washes a pan
    /// on the way.
    #[builder(default)]
    moved: bool,
}

/// What a player did to held actions since the last tick, with every start and end in order.
#[derive(Default)]
pub(crate) struct Presses(Vec<HoldUse>);

impl Presses {
    /// Tell whether the first thing that happened to a drawn bow was that the button went up. A string that first got another hand or target is only relaxed.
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
        (content, chunks): (&Content, &ChunkMap),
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
                let other = self.inventory.other_hand(slot);
                let other = self.inventory.held(other);
                UseAction::at(pos, block, (stack, other), content)?
            },
        };
        Some(HeldUse::builder().slot(slot).action(action).build())
    }
}

impl PlayerInventory {
    /// Tell whether the pan in the hand has something in it, and fill an empty one first.
    fn load_pan(&mut self, hold: &mut HeldUse, content: &Content) -> bool {
        // Another item in the hand is no business of this hold.
        if !hold.still_held(&self.inventory) {
            return false;
        }
        let UseAction::Pan { pan, .. } = &mut hold.action else {
            return false;
        };
        let def = content.items.def(pan.item);
        if def.is_some_and(|def| def.panful.is_some()) {
            return true;
        }
        let pays = self.mode == GameMode::Survival;
        let Some(full) = self.inventory.fill_pan(hold.slot, pays, content)
        else {
            return false;
        };
        *pan = full;
        self.queue_snapshot();
        true
    }

    /// Wash one stretch of what is in the pan, and list what comes to light in a world that is
    /// so many times as rich as usual. Creative players never get to the end of it.
    fn wash_pan(
        &mut self,
        hold: &mut HeldUse,
        (content, riches): (&Content, f32),
        rng: &mut fastrand::Rng,
    ) -> Vec<ItemId> {
        let UseAction::Pan { pan, .. } = &mut hold.action else {
            return Vec::new();
        };
        let load = content.items.def(pan.item);
        let load = load.and_then(|def| def.panful.as_ref());
        let wash = |load: &Panful| load.wash(riches, rng).collect();
        let finds = load.map(wash).unwrap_or_default();
        if self.mode == GameMode::Survival
            && let Some(rest) = self.inventory.rinse_pan(hold.slot, content)
        {
            *pan = rest;
            self.queue_snapshot();
        }
        finds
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
    world: Terrain<'w>,
    beasts: Beasts<'w, 's>,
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
            self.beasts.drops.write(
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
        (pose, player): (&PlayerPose, &mut PlayerInventory),
    ) {
        // The last use lasts until the animal comes off.
        let rope = player.inventory.held(slot);
        let left = rope.and_then(|it| it.durability);
        let last = left == Some(1) && player.mode == GameMode::Survival;
        if !self.beasts.untie(animal, id)
            && self.beasts.tether(animal, id, last)
            && !last
            && let Some(rest) = player.wear_one(slot, self.world.content())
        {
            self.beasts.drops.write(DropSpawn::at_feet(pose, rest));
        }
    }

    /// Hang the bell in the hand on an animal.
    fn hang(
        &mut self,
        (id, slot): (Entity, HeldSlot),
        animal: Entity,
        bell: ItemId,
        player: &mut PlayerInventory,
    ) {
        match self.beasts.hang(animal, id, bell) {
            Ok(()) => {
                player.spend(slot, 1);
            },
            Err(reason) => self.beasts.reports.refuse(id, "bell", None, reason),
        }
    }

    /// Milk an animal into the vessel in the hand, or get a kick. Tell whether it gave
    /// something.
    fn milk(
        &mut self,
        animal: Entity,
        vessel: ItemId,
        (id, pose, hold, mut player, mut state, gait): QueryItem<
            '_,
            '_,
            Handler<'static>,
        >,
    ) -> bool {
        let content = self.world.content();
        match self.beasts.milk(animal, id, vessel) {
            Some(Handout::Gift(milk)) => {
                tracing::debug!("{id} got {milk:?} from {animal}");
                if let Some(rest) = player.fill(hold.slot, milk, content) {
                    let drop = DropSpawn::at_feet(pose, rest);
                    let Beasts { reports, drops, .. } = &mut self.beasts;
                    reports.overflow(drops, id, drop);
                }
                return true;
            },
            Some(Handout::Kick(assault)) => {
                let body = (pose, gait.is_low());
                state.take(&assault, body, &mut player, content);
            },
            None => {},
        }
        false
    }

    /// Shear an animal with the shears in the hand, or get a kick. Tell whether it gave
    /// something.
    fn shear(
        &mut self,
        animal: Entity,
        (id, pose, hold, mut player, mut state, gait): QueryItem<
            '_,
            '_,
            Handler<'static>,
        >,
    ) -> bool {
        let content = self.world.content();
        match self.beasts.shear(animal, id) {
            Ok(Handout::Gift(wool)) => {
                player.wear(hold.slot, content);
                if let Some(rest) = player.inventory.insert(wool, content) {
                    let drop = DropSpawn::at_feet(pose, rest);
                    let Beasts { reports, drops, .. } = &mut self.beasts;
                    reports.overflow(drops, id, drop);
                }
                player.queue_snapshot();
                return true;
            },
            Ok(Handout::Kick(assault)) => {
                let body = (pose, gait.is_low());
                state.take(&assault, body, &mut player, content);
            },
            Err(reason) => {
                self.beasts.reports.refuse(id, "shear", None, reason);
            },
        }
        false
    }
}

impl HeldUse {
    /// The water begins to splash this long after the beginning of a stretch.
    const SPLASH: Duration = Duration::from_millis(200);
    /// The hammer comes down on a repair once in this time.
    const BLOWS: Duration = Duration::from_millis(500);

    /// Install all timed actions in the order of one tick.
    pub(crate) fn resolve() -> ScheduleConfigs<ScheduleSystem> {
        (
            Self::eat,
            Self::ignite,
            Self::throw,
            Self::process,
            Self::pour,
            Self::mend,
            Self::shoot,
            Self::handle,
            Self::pan,
        )
            .chain()
    }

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

    /// Tell a client that this has ended, which it cannot always foresee.
    pub(crate) fn stopped(
        &self,
        client: ClientId,
        crowded: bool,
    ) -> ToClients<WorkStopped> {
        ToClients {
            targets: SendTargets::Single(client),
            message: WorkStopped {
                hold: Hold {
                    slot: self.slot,
                    target: self.action.target(),
                },
                crowded,
            },
        }
    }

    /// Take note of a step.
    pub(crate) fn step(&mut self) {
        self.moved = true;
    }

    /// Let go of everything before a pause. No release would reach anybody in there.
    pub(crate) fn rest(
        mut commands: Commands<'_, '_>,
        holds: Query<'_, '_, Entity, With<Self>>,
    ) {
        for player in &holds {
            commands.entity(player).remove::<Self>();
        }
    }

    /// Start over with the next bite, batch or stretch while the button is still down.
    fn go_on(&mut self) {
        self.elapsed = Duration::ZERO;
    }

    /// Resolve the last use or release before this tick's passive satiety drain.
    pub(crate) fn receive(
        mut commands: Commands<'_, '_>,
        (registry, chunks): (Res<'_, Registry>, Res<'_, ChunkMap>),
        peers: Peers<'_, '_>,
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
            if let Some(player) = peers.player(request.client_id) {
                let presses = latest.entry(player).or_default();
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
                let world = (&*registry.0, &*chunks);
                player.prepare_hold(hold, state, world, carries)
            });
            // Letting go of a bow is what shoots. Any other change only relaxes the string.
            let mut current = current;
            if let Some(old) = &mut current
                && matches!(old.action, UseAction::Draw(_))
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
                    // As with mining, creative tools never pay for a successful use.
                    if edits.light(id, pos) {
                        player.wear(action.slot, edits.content());
                    }
                },
                Progress::Broken => {
                    let barred = edits.reach().target(id, pos).err();
                    if let Some(reason) = barred {
                        edits.reports.refuse(id, "light", Some(pos), reason);
                    }
                },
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
        (peers, mut voices): (Peers<'_, '_>, Voices<'_, '_>),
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
                    if edits.process(id, pose, pos, slot, &mut player) {
                        let middle = pos.0.as_dvec3() + DVec3::splat(0.5);
                        voices.noise(Noise::Crushing, middle);
                    }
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
            if let Some(client) = peers.client(id) {
                let crowded = obstacle == Some(Edits::CROWDED);
                stops.write(action.stopped(client, crowded));
            }
        }
    }

    /// Check the crucible and the mould every tick, and move the metal at the very end. Whoever
    /// stops before that has poured nothing.
    pub(crate) fn pour(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        (mut edits, mut voices): (Edits<'_, '_>, Voices<'_, '_>),
        mut players: Query<'_, '_, (Entity, &mut Self, &mut PlayerInventory)>,
        peers: Peers<'_, '_>,
        mut stops: MessageWriter<'_, ToClients<WorkStopped>>,
    ) {
        for (id, mut action, mut player) in &mut players {
            let UseAction::Pour { pos, .. } = action.action else {
                continue;
            };
            let slot = action.slot;
            let ready = edits.can_cast(id, pos, slot, &player);
            if let Err(reason) = ready {
                edits.reports.refuse(id, "pour", Some(pos), reason);
            }
            match action.progress(&player.inventory, ready.is_ok(), &time) {
                Progress::Waiting => {
                    // Everybody nearby hears the stream from its beginning.
                    if action.elapsed == time.delta() {
                        let middle = pos.0.as_dvec3() + DVec3::splat(0.5);
                        voices.noise(Noise::Pouring, middle);
                    }
                    continue;
                },
                Progress::Done => edits.cast_metal(id, pos, slot, &mut player),
                Progress::Broken => {},
            }
            commands.entity(id).remove::<Self>();
            if let Some(client) = peers.client(id) {
                stops.write(action.stopped(client, false));
            }
        }
    }

    /// Hammer on a worn tool or on armor, which is as good as it gets at the very end. Whoever
    /// stops before that has spent nothing.
    pub(crate) fn mend(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        (mut edits, mut voices): (Edits<'_, '_>, Voices<'_, '_>),
        mut players: Query<'_, '_, (Entity, &mut Self, &mut PlayerInventory)>,
        peers: Peers<'_, '_>,
        mut stops: MessageWriter<'_, ToClients<WorkStopped>>,
    ) {
        for (id, mut action, mut player) in &mut players {
            let UseAction::Mend { pos, .. } = action.action else {
                continue;
            };
            let main = player.inventory.main_hand() == action.slot;
            let ready = edits.can_mend(id, pos, &player).map(|_| ());
            let ready = ready.and(main.then_some(()).ok_or("the other hand"));
            if let Err(reason) = ready {
                edits.reports.refuse(id, "mend", Some(pos), reason);
            }
            let before = action.elapsed;
            let progress =
                action.progress(&player.inventory, ready.is_ok(), &time);
            // One blow after the other, the first of them at once.
            let blow = |at: Duration| {
                at.as_nanos().div_ceil(HeldUse::BLOWS.as_nanos())
            };
            if progress != Progress::Broken
                && blow(before) != blow(action.elapsed)
            {
                let middle = pos.0.as_dvec3() + DVec3::splat(0.5);
                voices.noise(Noise::Hammer, middle);
            }
            match progress {
                Progress::Waiting => continue,
                Progress::Done => edits.mend(id, pos, &mut player),
                Progress::Broken => {},
            }
            commands.entity(id).remove::<Self>();
            if let Some(client) = peers.client(id) {
                stops.write(action.stopped(client, false));
            }
        }
    }

    /// Keep the string drawn, and shoot along the present sight once it is let go.
    pub(crate) fn shoot(
        mut commands: Commands<'_, '_>,
        (time, world): (Res<'_, Time<Fixed>>, Terrain<'_>),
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

    /// Work on the animal in sight, dead or alive, and hand over what comes of it.
    pub(crate) fn handle(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        mut handling: Handling<'_, '_>,
        mut players: Query<'_, '_, Handler<'_>>,
        (peers, mut stops): (
            Peers<'_, '_>,
            MessageWriter<'_, ToClients<WorkStopped>>,
        ),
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
            // Nobody gets ahead by holding on while there is nothing to take yet.
            let willing = !matches!(action, UseAction::Shear(_))
                || animal.is_none_or(|it| {
                    let bags = &player.inventory;
                    handling.beasts.can_shear(it, id, bags)
                });
            let allowed =
                animal.is_some() && willing && state.vitals.dead.is_none();
            let progress = hold.progress(&player.inventory, allowed, &time);
            if progress == Progress::Waiting {
                continue;
            }
            let stopped = |client| hold.stopped(client, false);
            let stopped = peers.client(id).map(stopped);
            // Neither a kick nor a refusal shows in what the client knows of the animal, nor
            // that a restless one has got out of sight here.
            let mut fair = progress == Progress::Done;
            if progress == Progress::Done
                && let Some(animal) = animal
            {
                match action {
                    UseAction::Butcher(_) => {
                        handling.butcher((id, slot), animal, player);
                    },
                    UseAction::Tether(_) => {
                        handling.tether((id, slot), animal, (pose, player));
                    },
                    UseAction::Milk(vessel) => {
                        fair = handling.milk(animal, vessel, handler);
                    },
                    UseAction::Shear(_) => {
                        fair = handling.shear(animal, handler);
                    },
                    UseAction::Hang(bell) => {
                        handling.hang((id, slot), animal, bell, player);
                    },
                    _ => {},
                }
            }
            if !fair {
                stops.write_batch(stopped);
            }
            commands.entity(id).remove::<Self>();
        }
    }

    /// Wash one stretch after the other in shallow water, and one load after the other, for as
    /// long as the bags have something for the pan.
    pub(crate) fn pan(
        (mut commands, mut voices): (Commands<'_, '_>, Voices<'_, '_>),
        (time, world): (Res<'_, Time<Fixed>>, Terrain<'_>),
        mut players: Query<'_, '_, Handler<'_>>,
        (peers, mut stops): (
            Peers<'_, '_>,
            MessageWriter<'_, ToClients<WorkStopped>>,
        ),
        (mut reports, mut drops): (Reports<'_>, MessageWriter<'_, DropSpawn>),
        mut rng: Local<'_, Luck>,
    ) {
        let content = world.content();
        for (id, pose, mut hold, mut player, mut state, _) in &mut players {
            if !matches!(hold.action, UseAction::Pan { .. }) {
                continue;
            }
            let steady = !hold.moved
                && pose.stands_in_water(
                    |at| world.is_fluid(at),
                    |at, out| world.collision_boxes(at, out),
                );
            let ready = state.vitals.dead.is_none()
                && steady
                && player.load_pan(&mut hold, content);
            match hold.progress(&player.inventory, ready, &time) {
                Progress::Waiting => {
                    // Nobody makes any noise by clicks alone.
                    if hold.elapsed == Self::SPLASH {
                        voices.noise(Noise::Panning, pose.position);
                    }
                    continue;
                },
                Progress::Done => {
                    if player.mode == GameMode::Survival
                        && let UseAction::Pan { pan, .. } = hold.action
                        && let Some((_, pan)) = content.items.pan(pan.item)
                    {
                        state.toil(pan.satiety);
                    }
                    let ground = (content, world.riches());
                    for item in player.wash_pan(&mut hold, ground, &mut rng) {
                        tracing::debug!("{id} washed out {item:?}");
                        if let Some(rest) = player.give(item, content) {
                            let drop = DropSpawn::at_feet(pose, rest);
                            reports.overflow(&mut drops, id, drop);
                        }
                    }
                    reports.did(id, Feat::Pan);
                    if player.load_pan(&mut hold, content) {
                        hold.go_on();
                        continue;
                    }
                },
                Progress::Broken => {
                    let reason = if steady {
                        "nothing to wash"
                    } else {
                        "no firm stand in shallow water"
                    };
                    let place = BlockPos::from(pose.position);
                    reports.refuse(id, "pan", Some(place), reason);
                },
            }
            commands.entity(id).remove::<Self>();
            if let Some(client) = peers.client(id) {
                stops.write(hold.stopped(client, false));
            }
        }
    }

    /// Let go of a weapon along the present sight once its owner has aimed long enough.
    pub(crate) fn throw(
        mut commands: Commands<'_, '_>,
        (time, world): (Res<'_, Time<Fixed>>, Terrain<'_>),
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

    use voxelith_core::{Inventory, ItemStack, Vitals};

    use super::*;
    use crate::session::Session;

    /// Run receive alone so an erroneous insertion cannot be hidden by tick.
    #[test]
    fn non_food_never_starts_eating() {
        let content = crate::tests::Harness::pack();
        let mut inventory = Inventory::default();
        let stick = content.items.id("base:stick").unwrap();
        inventory.hotbar[0] = ItemStack::fresh(stick, 1, &content);
        let mut app = App::new();
        app.insert_resource(Registry(content))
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
