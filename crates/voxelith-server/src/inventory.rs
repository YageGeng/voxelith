//! Authoritative inventory actions and private reconciliation.
use std::time::Duration;

use bevy::{math::DVec3, prelude::*};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockPos, GameMode, Inventory, InventoryAction, ItemContext, ItemStack,
    Outcome,
};
use voxelith_protocol::{InventoryRequest, InventorySnapshot, PlayerPose};

use crate::{PlayerVitals, session::Session, world::Registry};

/// Only the owning session receives this component's contents.
#[derive(Component, TypedBuilder)]
pub struct PlayerInventory {
    pub inventory: Inventory,
    pub mode: GameMode,
    #[builder(default, setter(skip))]
    revision: u32,
    #[builder(default, setter(skip))]
    ack: u32,
    // Admission needs the same private flush as subsequent corrections.
    #[builder(default = Pending::Ack, setter(skip))]
    pending: Pending,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    Clean,
    Ack,
    Changed,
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
}

impl PlayerInventory {
    /// Preserve any unflushed changes when a later request needs only an acknowledgement.
    pub(crate) fn acknowledge(&mut self) {
        if self.pending == Pending::Clean {
            self.pending = Pending::Ack;
        }
    }

    /// Coalesce all inventory mutations into one revision at the end of the tick.
    pub(crate) fn changed(&mut self) {
        self.pending = Pending::Changed;
    }

    /// Publish one final state per owner, including unchanged rejection corrections.
    pub(crate) fn flush(
        sessions: Query<'_, '_, (Entity, &Session)>,
        mut players: Query<'_, '_, &mut Self>,
        mut replies: MessageWriter<'_, ToClients<InventorySnapshot>>,
    ) {
        for (client, session) in &sessions {
            let Ok(mut player) = players.get_mut(session.player) else {
                continue;
            };
            match player.pending {
                Pending::Clean => continue,
                Pending::Ack => {},
                Pending::Changed => {
                    player.revision = player.revision.wrapping_add(1)
                },
            }
            player.pending = Pending::Clean;
            replies.write(ToClients {
                targets: SendTargets::Single(client.into()),
                message: InventorySnapshot::builder()
                    .ack(player.ack)
                    .revision(player.revision)
                    .inventory(player.inventory.clone())
                    .mode(player.mode)
                    .build(),
            });
        }
    }

    /// Apply the same transition as prediction and route any overflow into the world.
    pub(crate) fn receive(
        registry: Res<'_, Registry>,
        sessions: Query<'_, '_, &Session>,
        mut players: Query<'_, '_, (&PlayerPose, &mut Self, &PlayerVitals)>,
        mut requests: MessageReader<'_, '_, FromClient<InventoryRequest>>,
        mut drops: MessageWriter<'_, DropSpawn>,
    ) {
        for request in requests.read() {
            let ClientId::Client(client) = request.client_id else {
                continue;
            };
            let Ok(session) = sessions.get(client) else {
                continue;
            };
            let Ok((pose, mut player, state)) = players.get_mut(session.player)
            else {
                continue;
            };
            let ctx = ItemContext {
                content: &registry.0,
                mode: player.mode,
            };
            // A rejected or redundant prediction still retires its sequence.
            player.ack = request.seq;
            player.acknowledge();
            // Retire predicted input even when death forbids the transition.
            if state.vitals.dead.is_some() {
                continue;
            }
            let action = &request.message.action;
            match player.inventory.apply(action, &ctx) {
                Ok(Outcome::Unchanged) => {},
                Ok(outcome) => {
                    player.changed();
                    if let Outcome::Thrown(stacks) = outcome {
                        for stack in stacks {
                            drops.write(DropSpawn::thrown(pose, action, stack));
                        }
                    }
                },
                Err(reason) => tracing::debug!(
                    "rejected inventory action from client {client}: {reason}"
                ),
            }
        }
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

    /// Throw from the eye on Q or release overflow at the feet on close.
    fn thrown(
        pose: &PlayerPose,
        action: &InventoryAction,
        stack: ItemStack,
    ) -> Self {
        let spawn = Self::builder().stack(stack);
        if matches!(
            action,
            InventoryAction::Drop { .. } | InventoryAction::DropCursor
        ) {
            // Match the client camera's yaw, pitch and negative-Z forward axis.
            let look = Quat::from_rotation_y(pose.yaw)
                * Quat::from_rotation_x(pose.pitch)
                * Vec3::NEG_Z;
            spawn
                .pos(pose.eye())
                .velocity(look * Self::THROW_SPEED + Vec3::Y * Self::THROW_LIFT)
                .pickup_delay(Self::THROW_DELAY)
                .build()
        } else {
            spawn.pos(pose.position).velocity(Vec3::ZERO).build()
        }
    }
}
