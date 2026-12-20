//! Server-timed holds bind each bite or ignition to the original hand and target.
use std::time::Duration;

use bevy::{ecs::entity::EntityHashMap, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockPos, Content, FireState, FoodDef, GameMode, ItemId, ItemStack,
    PitAction, ToolKind, Vitals,
};
use voxelith_protocol::{Hold, HoldUse};

use crate::{
    Edits, PlayerInventory, PlayerVitals, session::Session, world::Registry,
};

/// Food count and freshness may change during a bite. Drill wear identifies the original tool.
#[derive(Component)]
pub(crate) enum HeldUse {
    Eat {
        slot: u8,
        item: ItemId,
        elapsed: Duration,
    },
    Ignite {
        slot: u8,
        pos: BlockPos,
        drill: ItemStack,
        elapsed: Duration,
    },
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
    /// Bind a press to the requested stack before inventory input can replace it.
    fn start_hold(
        &self,
        hold: Hold,
        state: &PlayerVitals,
        content: &Content,
    ) -> Option<HeldUse> {
        let Hold { slot, target } = hold;
        let stack = self.inventory.hotbar.get(usize::from(slot))?.as_ref()?;
        if state.vitals.dead.is_some() || stack.count == 0 {
            return None;
        }
        let def = content.items.def(stack.item)?;
        let elapsed = Duration::ZERO;
        match target {
            None if def.food.is_some() && state.can_eat(self.mode) => {
                Some(HeldUse::Eat {
                    slot,
                    item: stack.item,
                    elapsed,
                })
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
                Some(HeldUse::Ignite {
                    slot,
                    pos,
                    drill: *stack,
                    elapsed,
                })
            },
            _ => None,
        }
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
            // Selection is applied later this tick. Check the requested stack now,
            // then revalidate the selected hand and terrain before counting any time.
            let start = input
                .and_then(|hold| player.start_hold(hold, state, &registry.0));
            if let Some(start) = start {
                if interrupted
                    || current.is_none_or(|old| !old.continues(&start))
                {
                    commands.entity(id).insert(start);
                }
            } else if current.is_some() {
                commands.entity(id).remove::<Self>();
            }
        }
    }

    /// Compare only the identity of an action so a duplicate press costs no progress.
    fn continues(&self, next: &Self) -> bool {
        match (self, next) {
            (
                Self::Eat { slot, item, .. },
                Self::Eat {
                    slot: other,
                    item: food,
                    ..
                },
            ) => (slot, item) == (other, food),
            (
                Self::Ignite {
                    slot, pos, drill, ..
                },
                Self::Ignite {
                    slot: other,
                    pos: target,
                    drill: tool,
                    ..
                },
            ) => (slot, pos, drill) == (other, target, tool),
            _ => false,
        }
    }

    /// Validate the live pit every tick and spend wear only on the winning transition.
    pub(crate) fn ignite(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        mut edits: Edits<'_, '_>,
        mut players: Query<'_, '_, (Entity, &mut Self, &mut PlayerInventory)>,
    ) {
        for (id, mut action, mut player) in &mut players {
            let Self::Ignite {
                slot,
                pos,
                drill,
                elapsed,
            } = &mut *action
            else {
                continue;
            };
            let blocks = edits.terrain.fires.blocks;
            if player.inventory.selected == *slot
                && player.inventory.selected_stack() == Some(&*drill)
                && edits.target(id, *pos) == Ok(blocks.pit)
                && let Some(FireState::Pit { fuel_hours, .. }) = edits.terrain.chunks.fire(*pos)
                // The hold channel must still win the shared priority rule at completion.
                && let Some(PitAction::Ignite(_)) = blocks.choose(
                    false,
                    *fuel_hours,
                    None,
                    Some(drill),
                    &edits.content().items,
                )
            {
                *elapsed += time.delta();
                if *elapsed < FireState::IGNITE_DURATION {
                    continue;
                }
                edits.apply(*pos, Some(blocks.lit));
                // As with mining, creative tools never pay for a successful use.
                if player.mode == GameMode::Survival {
                    player.inventory.damage_selected();
                    player.changed();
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
            let Self::Eat {
                slot,
                item,
                elapsed,
            } = &mut *action
            else {
                continue;
            };
            if state.can_eat(player.mode)
                && player.inventory.selected == *slot
                && player
                    .inventory
                    .selected_stack()
                    .is_some_and(|held| held.item == *item)
                && let Some(food) =
                    registry.0.items.def(*item).and_then(|def| def.food)
            {
                // Exact fixed steps complete a bite without a floating-point tolerance.
                *elapsed += time.delta();
                if *elapsed < FoodDef::BITE_DURATION {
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
                        *elapsed = Duration::ZERO;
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
                slot: 0,
                target: None,
            })),
        });
        app.update();
        assert!(app.world().get::<HeldUse>(player).is_none());
    }
}
