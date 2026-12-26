//! Server-timed holds bind each bite, ignition, throw or batch of work to the original hand
//! and target.
use std::time::Duration;

use bevy::{ecs::entity::EntityHashMap, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockPos, Content, Feat, GameMode, HeldSlot, Inventory, ItemDef, ToolKind,
    UseAction,
};
use voxelith_protocol::{Hold, HoldUse, PlayerPose, WorkStopped};

use crate::{
    ChunkMap, DropSpawn, Edits, PlayerInventory, PlayerVitals,
    deeds::Did,
    playlog::{News, Note},
    session::Session,
    world::Registry,
};

/// All actions bind the same hand and timer, even while the other hand changes.
#[derive(Component)]
pub(crate) struct HeldUse {
    slot: HeldSlot,
    action: UseAction,
    elapsed: Duration,
}

impl PlayerInventory {
    /// Capture the original stack and pre-drain hunger before inventory input.
    fn prepare_hold(
        &self,
        hold: Hold,
        state: &PlayerVitals,
        content: &Content,
        chunks: &ChunkMap,
    ) -> Option<HeldUse> {
        let Hold { slot, target } = hold;
        // Selection travels separately and applies later this tick. All actions
        // must pass still_held against that selection before gaining any time.
        if state.vitals.dead.is_some() {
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
        Some(HeldUse {
            slot,
            action,
            elapsed: Duration::ZERO,
        })
    }
}

impl HeldUse {
    /// Resolve the last use or release before this tick's passive satiety drain.
    pub(crate) fn receive(
        mut commands: Commands<'_, '_>,
        (registry, chunks): (Res<'_, Registry>, Res<'_, ChunkMap>),
        sessions: Query<'_, '_, &Session>,
        players: Query<
            '_,
            '_,
            (&PlayerInventory, &PlayerVitals, Option<&Self>),
        >,
        mut requests: MessageReader<'_, '_, FromClient<HoldUse>>,
        mut latest: Local<'_, EntityHashMap<(Option<Hold>, bool)>>,
    ) {
        for request in requests.read() {
            if let ClientId::Client(client) = request.client_id
                && let Ok(session) = sessions.get(client)
            {
                // A release or retarget followed by a new press in one tick still breaks continuity.
                let input = request.message.0;
                latest
                    .entry(session.player)
                    .and_modify(|(last, interrupted)| {
                        *interrupted |= *last != input;
                        *last = input;
                    })
                    .or_insert((input, false));
            }
        }
        for (id, (input, interrupted)) in latest.drain() {
            let Ok((player, state, current)) = players.get(id) else {
                continue;
            };
            // Retransmissions preserve time only for the same hand, stack and target.
            let start = input.and_then(|hold| {
                player.prepare_hold(hold, state, &registry.0, &chunks)
            });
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
        mut notes: MessageWriter<'_, Note>,
        (mut deeds, mut drops): (
            MessageWriter<'_, Did>,
            MessageWriter<'_, DropSpawn>,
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
            message: HoldUse(Some(Hold {
                // Keep this request on the selected hand to isolate the food check.
                slot: HeldSlot::Hotbar(0),
                target: None,
            })),
        });
        app.update();
        assert!(app.world().get::<HeldUse>(player).is_none());
    }
}
