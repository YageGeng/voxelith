//! Server-timed food use, bound to the requested slot and original item kind.
use std::time::Duration;

use bevy::{ecs::entity::EntityHashMap, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{FoodDef, GameMode, ItemId, Vitals};
use voxelith_protocol::UseItem;

use crate::{PlayerInventory, PlayerVitals, session::Session, world::Registry};

/// Keep elapsed seconds across repeated holds, never across a change of food.
#[derive(Component)]
pub(crate) struct Eating {
    slot: u8,
    item: ItemId,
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

impl Eating {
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
        mut requests: MessageReader<'_, '_, FromClient<UseItem>>,
        mut latest: Local<'_, EntityHashMap<Option<u8>>>,
    ) {
        for request in requests.read() {
            if let ClientId::Client(client) = request.client_id
                && let Ok(session) = sessions.get(client)
            {
                latest.insert(session.player, request.message.0);
            }
        }
        for (id, slot) in latest.drain() {
            let Ok((player, state, eating)) = players.get(id) else {
                continue;
            };
            // Selection may arrive in the same batch. Validate it after inventory input.
            let held = slot.and_then(|slot| {
                let stack =
                    player.inventory.hotbar.get(usize::from(slot))?.as_ref()?;
                // Reject non-food before issuing even a transient component insertion.
                registry.0.items.def(stack.item)?.food?;
                Some((slot, stack.item))
            });
            if let Some((slot, item)) = held
                && state.can_eat(player.mode)
            {
                if eating.is_none_or(|old| (old.slot, old.item) != (slot, item))
                {
                    commands.entity(id).insert(Self {
                        slot,
                        item,
                        elapsed: Duration::ZERO,
                    });
                }
            } else if eating.is_some() {
                commands.entity(id).remove::<Self>();
            }
        }
    }

    /// Check the live stack each tick and use its freshness at completion.
    pub(crate) fn tick(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        registry: Res<'_, Registry>,
        mut players: Query<
            '_,
            '_,
            (Entity, &mut Self, &mut PlayerInventory, &mut PlayerVitals),
        >,
    ) {
        for (id, mut eating, mut player, mut state) in &mut players {
            if state.can_eat(player.mode)
                && player.inventory.selected == eating.slot
                && player
                    .inventory
                    .selected_stack()
                    .is_some_and(|held| held.item == eating.item)
                && let Some(food) =
                    registry.0.items.def(eating.item).and_then(|def| def.food)
            {
                // Exact fixed steps complete a bite without a floating-point tolerance.
                eating.elapsed += time.delta();
                if eating.elapsed < FoodDef::BITE_DURATION {
                    continue;
                }
                if let Some(stack) = player.inventory.take_selected() {
                    if player.mode == GameMode::Survival {
                        state.vitals.eat(
                            food.satiety
                                * food
                                    .freshness(stack.spoil.unwrap_or_default()),
                        );
                    }
                    player.changed();
                    // Taking one item can only leave the original food or an empty slot.
                    if state.can_eat(player.mode)
                        && player.inventory.selected_stack().is_some()
                    {
                        eating.elapsed = Duration::ZERO;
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
            .add_message::<FromClient<UseItem>>()
            .add_systems(Update, Eating::receive);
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
            message: UseItem(Some(0)),
        });
        app.update();
        assert!(app.world().get::<Eating>(player).is_none());
    }
}
