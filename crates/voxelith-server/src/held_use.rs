//! Server-timed holds bind each bite or ignition to the original hand and target.
use std::time::Duration;

use bevy::{ecs::entity::EntityHashMap, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    Content, FireState, FoodDef, GameMode, HeldSlot, Inventory, PitAction,
    ToolKind, UseAction, Vitals,
};
use voxelith_protocol::{Hold, HoldUse};

use crate::{
    Edits, PlayerInventory, PlayerVitals, session::Session, world::Registry,
};

/// Both actions bind the same hand and timer, even while the other hand changes.
#[derive(Component)]
pub(crate) struct HeldUse {
    slot: HeldSlot,
    action: UseAction,
    elapsed: Duration,
}

impl PlayerVitals {
    /// Check fullness both before passive hunger and immediately after a bite.
    fn can_eat(&self, mode: GameMode) -> bool {
        self.vitals.dead.is_none()
            && (mode == GameMode::Creative
                || self.vitals.satiety < Vitals::MAX_SATIETY)
    }
}

impl PlayerInventory {
    /// Capture the original stack and pre-drain hunger before inventory input.
    fn prepare_hold(
        &self,
        hold: Hold,
        state: &PlayerVitals,
        content: &Content,
    ) -> Option<HeldUse> {
        let Hold { slot, target } = hold;
        // Selection travels separately and applies later this tick. Both actions
        // must pass still_held against that selection before gaining any time.
        if state.vitals.dead.is_some() {
            return None;
        }
        let stack =
            self.inventory.held(slot).filter(|stack| stack.count > 0)?;
        let def = content.items.def(stack.item)?;
        let action = match target {
            None if def.food.is_some() && state.can_eat(self.mode) => {
                UseAction::Eat(stack.item)
            },
            // A missing tool definition or durability cannot start ignition.
            Some(pos)
                if def
                    .tool
                    .is_some_and(|tool| tool.kind == ToolKind::Firestarter)
                    && stack
                        .durability
                        .is_some_and(|remaining| remaining > 0) =>
            {
                UseAction::Ignite { pos, drill: *stack }
            },
            _ => return None,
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
        registry: Res<'_, Registry>,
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
            let start = input
                .and_then(|hold| player.prepare_hold(hold, state, &registry.0));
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

    /// Validate the live pit every tick and spend wear only on the winning transition.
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
            let blocks = edits.terrain.fires.blocks;
            if action.still_held(&player.inventory)
                && edits.target(id, pos) == Ok(blocks.pit)
                && let Some(FireState::Pit { fuel_hours, .. }) = edits.terrain.chunks.fire(pos)
                // The hold channel must still win the shared priority rule at completion.
                && let Some(PitAction::Ignite(_)) = blocks.choose(
                    false,
                    *fuel_hours,
                    None,
                    Some(&drill),
                    &edits.content().items,
                )
            {
                action.elapsed += time.delta();
                if action.elapsed < FireState::IGNITE_DURATION {
                    continue;
                }
                edits.apply(pos, Some(blocks.lit));
                // As with mining, creative tools never pay for a successful use.
                if player.mode == GameMode::Survival {
                    player.inventory.damage_held(action.slot);
                    player.queue_snapshot();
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
            (Entity, &mut Self, &mut PlayerInventory, &mut PlayerVitals),
        >,
    ) {
        for (id, mut action, mut player, mut state) in &mut players {
            // Ignition reads vitals through Edits, so only this system borrows them mutably.
            let UseAction::Eat(item) = action.action else {
                continue;
            };
            if state.can_eat(player.mode)
                && action.still_held(&player.inventory)
                && let Some(food) =
                    registry.0.items.def(item).and_then(|def| def.food)
            {
                // Exact fixed steps complete a bite without a floating-point tolerance.
                action.elapsed += time.delta();
                if action.elapsed < FoodDef::BITE_DURATION {
                    continue;
                }
                if let Some(stack) = player.inventory.take_held(action.slot) {
                    if player.mode == GameMode::Survival {
                        state.vitals.eat(
                            food.satiety
                                * food
                                    .freshness(stack.spoil.unwrap_or_default()),
                        );
                    }
                    player.queue_snapshot();
                    // Taking one item can only leave the original food or an empty slot.
                    if state.can_eat(player.mode)
                        && player.inventory.held(action.slot).is_some()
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

    use voxelith_core::{BlockRegistry, Content, Inventory, ItemStack};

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
            .add_message::<FromClient<HoldUse>>()
            .add_systems(Update, HeldUse::receive);
        let player = app
            .world_mut()
            .spawn((
                PlayerInventory::builder()
                    .inventory(inventory)
                    .mode(GameMode::Survival)
                    .build(),
                PlayerVitals::from(Vitals::respawned()),
            ))
            .id();
        let client = app
            .world_mut()
            .spawn(Session {
                player,
                last_move: None,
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
