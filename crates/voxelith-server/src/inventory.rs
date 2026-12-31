//! Authoritative inventory actions and private reconciliation.
use std::{iter, mem, time::Duration};

use bevy::{math::DVec3, platform::collections::HashSet, prelude::*};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockPos, Blow, ContainerMenu, Content, Feat, Force, GameMode, GarmentSlot,
    HeldSlot, Inventory, InventoryAction, ItemId, ItemStack, Pot, Shot,
    ToolKind, WeaponDef, Wear,
};
use voxelith_protocol::{
    Carrying, ChestView, InventoryRequest, InventorySnapshot, PlayerPose,
};

use crate::clock::MinuteTurn;
use crate::reports::Why;
use crate::streaming::Tell;
use crate::{
    ChunkMap, Edits, HeldUse, PlayerVitals, WorldClock,
    budget::{Request, Requests},
    deeds::Record,
    session::Session,
    spoilage::SettledHour,
    world::Registry,
};

/// Only the owning session receives this component's contents.
#[derive(Component, TypedBuilder)]
pub struct PlayerInventory {
    pub inventory: Inventory,
    pub mode: GameMode,
    /// The open chest, revalidated every tick against the live terrain.
    #[builder(default, setter(skip))]
    pub(crate) chest: Option<BlockPos>,
    #[builder(default, setter(skip))]
    ack: u32,
    /// What the next reply tells about a worn tool.
    #[builder(default, setter(skip))]
    worn: Option<Wear>,
    // Admission needs the same private flush as subsequent corrections.
    #[builder(default = true, setter(skip))]
    pending: bool,
}

/// Hand off drops to the item simulation without inserting them into player storage.
#[derive(Message, Clone, Debug, TypedBuilder)]
pub struct DropSpawn {
    pub pos: DVec3,
    pub stack: ItemStack,
    pub velocity: Vec3,
    #[builder(default = DropSpawn::PICKUP_DELAY)]
    pub pickup_delay: Duration,
    // Ordinary throws and mining rewards can still merge.
    #[builder(default)]
    pub keep_separate: bool,
    /// Whether it fell because its owner had no room, which counts only once.
    #[builder(default)]
    pub(crate) overflow: bool,
    /// Who threw it as a weapon, which hits others and sticks where it lands.
    #[builder(default, setter(strip_option))]
    pub(crate) thrower: Option<Entity>,
    /// How hard an arrow hits. A thrown weapon knows that by itself.
    #[builder(default, setter(strip_option))]
    pub(crate) force: Option<Force>,
}

/// The players as [`PlayerInventory::receive`] serves them.
type Requester<'a> = (
    &'a PlayerPose,
    &'a mut PlayerInventory,
    &'a mut Record,
    Option<&'a HeldUse>,
    Has<Carrying>,
);

impl PlayerInventory {
    /// Coalesce mutations and rejected predictions into one reply at the end of the tick.
    pub(crate) fn queue_snapshot(&mut self) {
        self.pending = true;
    }

    /// Tell whether anything may have changed since the last reply.
    pub(crate) fn has_news(&self) -> bool {
        self.pending
    }

    /// Take what an action uses up out of this hand, and return as much of it as was there.
    ///
    /// Everything that costs something goes through here, because creative players pay for
    /// nothing and keep what they hold.
    pub(crate) fn spend(
        &mut self,
        slot: HeldSlot,
        count: u16,
    ) -> Option<ItemStack> {
        if self.mode == GameMode::Survival {
            self.queue_snapshot();
            return self.inventory.take_held_count(slot, count);
        }
        let held = self.inventory.held(slot).copied();
        held.map(|held| ItemStack {
            count: held.count.min(count),
            ..held
        })
        .filter(|used| used.count > 0)
    }

    /// Turn one piece in this hand into something else, and return that if there is no
    /// room. Creative players get it on top.
    pub(crate) fn exchange(
        &mut self,
        slot: HeldSlot,
        stack: ItemStack,
        content: &Content,
    ) -> Result<Option<ItemStack>, Why> {
        let left = match self.mode {
            GameMode::Survival => {
                self.inventory.exchange(slot, stack, content)?
            },
            GameMode::Creative => self.inventory.insert(stack, content),
        };
        self.queue_snapshot();
        Ok(left)
    }

    /// Forget the heat of whatever has gone cold in the bags and in the chests that somebody
    /// looks into, once per game minute. Nothing else has to count it down, but cold ingots
    /// would not stack.
    pub(crate) fn cool(
        clock: Res<'_, WorldClock>,
        mut chunks: ResMut<'_, ChunkMap>,
        mut players: Query<'_, '_, &mut Self>,
        mut minute: Local<'_, MinuteTurn>,
    ) {
        let hours = clock.time().total_hours;
        if !minute.turned(&clock.time()) {
            return;
        }
        let open: HashSet<_> =
            players.iter().filter_map(|player| player.chest).collect();
        let cooled: HashSet<_> = open
            .into_iter()
            .filter(|&chest| chunks.cool_chest(chest, hours))
            .collect();
        for mut player in &mut players {
            // Most bags hold nothing hot, and nobody has to hear of those.
            if player.bypass_change_detection().inventory.cool(hours)
                || player.chest.is_some_and(|it| cooled.contains(&it))
            {
                player.queue_snapshot();
            }
        }
    }

    /// Charge a survival player for one use of the tool in this hand.
    pub(crate) fn wear(&mut self, slot: HeldSlot, content: &Content) {
        if self.mode != GameMode::Survival {
            return;
        }
        let before = self.inventory.held(slot).copied();
        self.inventory.damage_held(slot);
        let after = self.inventory.held(slot).copied();
        self.note_wear(before, after, content);
        self.queue_snapshot();
    }

    /// Charge a survival player for one use of a tool that comes in bundles. The rest of the
    /// bundle goes into the bags as it is, and whatever finds no room there is returned.
    pub(crate) fn wear_one(
        &mut self,
        slot: HeldSlot,
        content: &Content,
    ) -> Option<ItemStack> {
        let survives = self.mode == GameMode::Survival;
        let held = self.inventory.held(slot).filter(|_| survives);
        let others = held.map_or(0, |held| held.count.saturating_sub(1));
        let rest = self.inventory.take_held_count(slot, others);
        // The one in the hand is worn by now, so the others do not go back to it.
        self.wear(slot, content);
        rest.and_then(|rest| self.inventory.insert(rest, content))
    }

    /// Break the rope whose last use is over, wherever in the bags it is by now.
    // shortcut: whoever drops it in time can lead one more animal with it.
    pub(crate) fn break_rope(&mut self, content: &Content) {
        let is_last = |stack: &ItemStack| {
            stack.durability == Some(1)
                && stack.usable_tool(&content.items) == Some(ToolKind::Rope)
        };
        let mut slots = self.inventory.slots_mut();
        let found = slots.find(|cell| cell.as_ref().is_some_and(is_last));
        let Some(cell) = found else {
            return;
        };
        let rope = *cell;
        // All ropes of a bundle are equally worn, but only one of them breaks.
        if let Some(stack) = cell {
            stack.count -= 1;
        }
        cell.take_if(|stack| stack.count == 0);
        drop(slots);
        self.note_wear(rope, None, content);
        self.queue_snapshot();
    }

    /// Fill as many empty vessels of this hand as there are, and return the full ones that
    /// find no room in the bags. Whatever has no vessel is lost.
    pub(crate) fn fill(
        &mut self,
        slot: HeldSlot,
        mut full: ItemStack,
        content: &Content,
    ) -> Option<ItemStack> {
        full.count = self.spend(slot, full.count)?.count;
        self.queue_snapshot();
        self.inventory.insert(full, content)
    }

    /// Weaken a blow by what the player holds and wears, and wear that down. Returns the
    /// rest, and whether a shield has met it.
    pub(crate) fn parry(
        &mut self,
        blow: Blow,
        content: &Content,
    ) -> (f32, bool) {
        // The clothes only wear down by the hour, so any other change is one of the armor.
        let worn = |it: &Inventory| {
            iter::once(it.offhand)
                .chain(it.garments)
                .collect::<Vec<_>>()
        };
        let before = worn(&self.inventory);
        let result = self.inventory.parry(blow, content);
        for (before, after) in before.into_iter().zip(worn(&self.inventory)) {
            if before != after {
                self.note_wear(before, after, content);
                self.queue_snapshot();
            }
        }
        result
    }

    /// Wear down the clothes on every living body at the turn of an hour, also in a night
    /// that passes in one tick.
    pub(crate) fn wear_hourly(
        clock: Res<'_, WorldClock>,
        settled: Res<'_, SettledHour>,
        registry: Res<'_, Registry>,
        mut players: Query<'_, '_, (&mut Self, &PlayerVitals)>,
    ) {
        let passed = clock.time().whole_hours() - settled.0;
        // Nothing gets any newer after somebody has set the clock back.
        if passed <= 0 {
            return;
        }
        let hours = u16::try_from(passed).unwrap_or(u16::MAX);
        for (mut player, state) in &mut players {
            // Nobody wears anything out while waiting for a new life.
            if state.vitals.dead.is_none() {
                player.wear_garments(hours, &registry.0);
            }
        }
    }

    /// Wear down the clothes on a survival player's body by some hours.
    fn wear_garments(&mut self, hours: u16, content: &Content) {
        if self.mode != GameMode::Survival {
            return;
        }
        let before = self.inventory.garments;
        // Only blows harm the armour.
        for part in GarmentSlot::CLOTHES {
            let Some(slot) = self.inventory.garments.get_mut(part.index())
            else {
                continue;
            };
            slot.take_if(|stack| {
                let left = stack.durability.as_mut();
                left.is_some_and(|left| {
                    *left = left.saturating_sub(hours);
                    *left == 0
                })
            });
        }
        let after = self.inventory.garments;
        if after == before {
            return;
        }
        for (before, after) in before.into_iter().zip(after) {
            self.note_wear(before, after, content);
        }
        self.queue_snapshot();
    }

    /// Take a weapon out of this hand to throw it, which costs a survival player one use.
    ///
    /// The last use still counts, so the weapon breaks only where it lands.
    pub(crate) fn launch(
        &mut self,
        slot: HeldSlot,
        content: &Content,
    ) -> Option<ItemStack> {
        let before = self.inventory.take_held(slot)?;
        let mut stack = before;
        if self.mode == GameMode::Survival {
            stack.damage();
            self.note_wear(Some(before), Some(stack), content);
        }
        self.queue_snapshot();
        Some(stack)
    }

    /// Tell the owner that a tool broke away from the hand.
    pub(crate) fn broke(&mut self, item: ItemId) {
        self.worn = Some(Wear::Broken(item));
        self.queue_snapshot();
    }

    /// Keep the latest news about a tool for the next reply. One blow can wear several layers of
    /// armor down, and then a broken one matters more than a worn one.
    fn note_wear(
        &mut self,
        before: Option<ItemStack>,
        after: Option<ItemStack>,
        content: &Content,
    ) {
        if let Some(wear) = Wear::between(before, after, &content.items) {
            tracing::debug!("a tool wore down: {wear:?}");
            let broken = matches!(self.worn, Some(Wear::Broken(_)));
            if !broken || matches!(wear, Wear::Broken(_)) {
                self.worn = Some(wear);
            }
        }
    }

    /// Hand over one fresh item, or return it when there is no room.
    pub(crate) fn give(
        &mut self,
        item: ItemId,
        content: &Content,
    ) -> Option<ItemStack> {
        let stack = ItemStack::fresh(item, 1, content).expect("known item");
        self.queue_snapshot();
        self.inventory.insert(stack, content)
    }

    /// Publish one final state per owner, including unchanged rejection corrections.
    pub(crate) fn flush(
        sessions: Query<'_, '_, (Entity, &Session)>,
        mut players: Query<'_, '_, &mut Self>,
        chunks: Res<'_, ChunkMap>,
        mut replies: MessageWriter<'_, ToClients<InventorySnapshot>>,
    ) {
        for (client, session) in &sessions {
            let Ok(mut player) = players.get_mut(session.player) else {
                continue;
            };
            if !player.pending {
                continue;
            }
            player.pending = false;
            replies.tell(
                client,
                InventorySnapshot::builder()
                    .ack(player.ack)
                    .inventory(player.inventory.clone())
                    .mode(player.mode)
                    .worn(player.worn.take())
                    .chest(player.chest.and_then(|pos| {
                        Some(
                            ChestView::builder()
                                .pos(pos)
                                .block(chunks.cell(pos)?.occupant())
                                .slots(chunks.chest(pos))
                                .pot(chunks.pot(pos).map(Pot::open_slots))
                                .build(),
                        )
                    }))
                    .build(),
            );
        }
    }

    /// Apply the same transition as prediction and route any overflow into the world.
    pub(crate) fn receive(
        mut commands: Commands<'_, '_>,
        mut edits: Edits<'_, '_>,
        mut players: Query<'_, '_, Requester<'_>>,
        mut requests: Requests<'_, '_, InventoryRequest>,
    ) {
        for (granted, request) in requests.read_all() {
            let Request {
                player: id,
                message,
                ..
            } = request;
            let Ok((pose, mut player, mut record, hold, carries)) =
                players.get_mut(id)
            else {
                continue;
            };
            // A rejected or redundant prediction still retires its sequence.
            player.ack = message.seq;
            player.queue_snapshot();
            // Retire predicted input even when death forbids the transition.
            if !granted || edits.reach().is_dead(id) {
                continue;
            }
            let InventoryRequest { action, chest, .. } = message;
            // Hands with an animal in them move nothing else.
            if carries && action.needs_hands() {
                let kind = "inventory action";
                edits.reports.refuse(id, kind, None, Why::Laden);
                continue;
            }
            if action.uses_container() && *chest != player.chest {
                let reason = "the container is closed";
                edits.reports.refuse(id, "container action", *chest, reason);
                continue;
            }
            if let (InventoryAction::Close, Some(pos)) = (action, player.chest)
            {
                tracing::debug!(
                    "closed the container at {pos:?} for {id}: requested by the player"
                );
            }
            let edited = match player.act(id, pose, action, &mut edits) {
                Ok(edited) => edited,
                Err(reason) => {
                    let kind = "inventory action";
                    edits.reports.refuse(id, kind, None, reason);
                    continue;
                },
            };
            // The next request of the same tick can already give the item away.
            record.discover(&player, edits.content());
            // Check every transition so swapping away and back within one tick
            // cannot restore a bite or ignition that has already been interrupted.
            if hold.is_some_and(|hold| !hold.still_held(&player.inventory)) {
                commands.entity(id).remove::<HeldUse>();
            }
            // Everyone looking into the same chest needs its new contents.
            if let Some(chest) = edited {
                for (_, mut viewer, ..) in &mut players {
                    if viewer.chest == Some(chest) {
                        viewer.queue_snapshot();
                    }
                }
            }
        }
    }

    /// Close containers that were broken, left behind or orphaned by a death.
    ///
    /// This runs before the requests of a tick and after its last edit. A request from a
    /// lost screen therefore never reaches another container in the same cell.
    pub(crate) fn close_lost(
        mut edits: Edits<'_, '_>,
        mut players: Query<'_, '_, (Entity, &PlayerPose, &mut Self)>,
    ) {
        let lost = mem::take(&mut edits.terrain.lost.0);
        for (id, pose, mut player) in &mut players {
            let Some(pos) = player.chest else { continue };
            let reason = if lost.contains(&pos) {
                Why::Rule("it left its cell")
            } else if let Err(reason) = edits.reach().container(id, pos) {
                reason
            } else {
                continue;
            };
            tracing::debug!(
                "closed the container at {pos:?} for {id}: {reason}"
            );
            player
                .act(id, pose, &InventoryAction::Close, &mut edits)
                .expect("closing is always valid");
            // Forced closes have no incoming request to schedule the correction.
            player.queue_snapshot();
        }
    }

    /// Run one action against the open chest and report the chest it changed.
    fn act(
        &mut self,
        id: Entity,
        pose: &PlayerPose,
        action: &InventoryAction,
        edits: &mut Edits<'_, '_>,
    ) -> Result<Option<BlockPos>, Why> {
        if let InventoryAction::OpenChest(pos) = *action {
            edits.reach().container(id, pos)?;
            tracing::debug!("opened the container at {pos:?} for {id}");
            // What has gone cold in there stacks with everything else again.
            let hours = edits.clock.time().total_hours;
            let cooled = edits.terrain.chunks.cool_chest(pos, hours);
            self.chest = Some(pos);
            return Ok(cooled.then_some(pos));
        }
        // Whatever has gone cold since the last minute counts as cold for this as well.
        self.inventory.cool(edits.clock.time().total_hours);
        // Never store into a cell that stopped being a container earlier in this tick. Closing
        // moves nothing into or out of a chest, so it needs none of the slots.
        let container = match self.chest {
            Some(pos) if *action != InventoryAction::Close => {
                Some(edits.reach().container(id, pos)?)
            },
            _ => None,
        };
        let before = self.chest.map(|pos| edits.terrain.chunks.chest(pos));
        let pot = self
            .chest
            .is_some_and(|pos| edits.terrain.chunks.pot(pos).is_some());
        let mut slots = before;
        let grid = self.inventory.craft;
        let garments = self.inventory.garments;
        let mut menu = ContainerMenu::builder()
            .inventory(&mut self.inventory)
            .chest(slots.as_mut().map(|slots| slots.offered(container)))
            .pot(pot)
            .container(container)
            .content(edits.content())
            .build();
        let thrown = menu.apply(action, self.mode)?;
        let tools = menu.tools;
        if action.crafts() {
            // Whatever went into the product did not wear out.
            let cells = grid.into_iter().zip(self.inventory.craft).zip(tools);
            for ((before, after), _) in cells.filter(|(_, tool)| *tool) {
                self.note_wear(before, after, edits.content());
            }
        }
        if self.inventory.garments != garments {
            tracing::debug!("{id} now wears {:?}", self.inventory.garments);
            let worn = |part: GarmentSlot| {
                let slot = self.inventory.garments.get(part.index());
                slot.is_some_and(Option::is_some)
            };
            if GarmentSlot::CLOTHES.into_iter().all(worn) {
                edits.reports.did(id, Feat::Dress);
            }
            let items = &edits.content().items;
            let metal = |part: GarmentSlot| {
                let slot = self.inventory.garments.get(part.index());
                let stack = slot.copied().flatten();
                let def = stack.and_then(|stack| items.def(stack.item));
                def.is_some_and(|def| items.is_metal_armor(def))
            };
            let shines = GarmentSlot::ARMOR.into_iter().any(metal);
            let plated = GarmentSlot::ARMOR.into_iter().all(worn)
                && metal(GarmentSlot::Plate);
            if shines {
                edits.reports.did(id, Feat::Armor);
            }
            if plated {
                edits.reports.did(id, Feat::Plate);
            }
        }
        let edited = self.chest.filter(|_| slots != before);
        if let Some((pos, slots)) = edited.zip(slots) {
            edits.store(id, pos, slots);
        }
        if *action == InventoryAction::Close {
            self.chest = None;
        }
        for stack in thrown {
            if matches!(
                action,
                InventoryAction::Drop { .. }
                    | InventoryAction::DropCursor { .. }
                    | InventoryAction::Throw { .. }
            ) {
                let drop = DropSpawn::thrown(pose, stack);
                edits.terrain.drops.writer.write(drop);
            } else {
                edits.overflow(id, DropSpawn::at_feet(pose, stack));
            }
        }
        Ok(edited)
    }
}

impl DropSpawn {
    pub(crate) const PICKUP_DELAY: Duration = Duration::from_millis(500);
    const THROW_SPEED: f32 = 6.;
    const THROW_LIFT: f32 = 2.;
    const THROW_DELAY: Duration = Duration::from_millis(1500);

    const BLOCK_CENTER: DVec3 = DVec3::splat(0.5);

    /// Spawn a block reward at the cell center with the default upward impulse.
    pub(crate) fn at_block(pos: BlockPos, stack: ItemStack) -> Self {
        Self::builder()
            .pos(pos.0.as_dvec3() + Self::BLOCK_CENTER)
            .stack(stack)
            .velocity(Vec3::Y)
            .build()
    }

    /// Throw a stack from the eye, where the player looks.
    fn thrown(pose: &PlayerPose, stack: ItemStack) -> Self {
        // Narrow the shared eye direction to the item simulation's velocity precision.
        let look = pose.look().as_vec3();
        Self::builder()
            .pos(pose.eye())
            .stack(stack)
            .velocity(look * Self::THROW_SPEED + Vec3::Y * Self::THROW_LIFT)
            .pickup_delay(Self::THROW_DELAY)
            .build()
    }

    /// Throw a weapon from the eye exactly where the player looks.
    pub(crate) fn launched(
        pose: &PlayerPose,
        stack: ItemStack,
        thrower: Entity,
    ) -> Self {
        Self::builder()
            .pos(pose.eye())
            .stack(stack)
            .velocity(pose.look().as_vec3() * WeaponDef::THROW_SPEED)
            // Its owner needs time to walk there.
            .keep_separate(true)
            .thrower(thrower)
            .build()
    }

    /// Shoot an arrow from the eye, a little off the sight of the player.
    pub(crate) fn shot(
        pose: &PlayerPose,
        arrow: ItemStack,
        archer: Entity,
        (shot, way): (Shot, Vec3),
    ) -> Self {
        Self::builder()
            .pos(pose.eye())
            .stack(arrow)
            .velocity(way * shot.speed)
            .keep_separate(true)
            .thrower(archer)
            .force(shot.force)
            .build()
    }

    /// Let a stack fall right where the player stands.
    pub(crate) fn at_feet(pose: &PlayerPose, stack: ItemStack) -> Self {
        Self::builder()
            .pos(pose.position)
            .stack(stack)
            .velocity(Vec3::ZERO)
            .build()
    }
}
