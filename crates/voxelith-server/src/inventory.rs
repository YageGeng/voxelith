//! Authoritative inventory actions and private reconciliation.
use std::time::Duration;

use bevy::{math::DVec3, prelude::*};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockPos, ContainerMenu, GameMode, Inventory, InventoryAction, ItemContext,
    ItemStack, Outcome,
};
use voxelith_protocol::{
    ChestView, InventoryRequest, InventorySnapshot, PlayerPose,
};

use crate::{ChunkMap, Edits, HeldUse, session::Session};

/// Only the owning session receives this component's contents.
#[derive(Component, TypedBuilder)]
pub struct PlayerInventory {
    pub inventory: Inventory,
    pub mode: GameMode,
    /// The open chest, revalidated every tick against the live terrain.
    #[builder(default, setter(skip))]
    pub(crate) chest: Option<BlockPos>,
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
        chunks: Res<'_, ChunkMap>,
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
                    .chest(player.chest.map(|pos| ChestView {
                        pos,
                        slots: chunks.chest(pos),
                    }))
                    .build(),
            });
        }
    }

    /// Apply the same transition as prediction and route any overflow into the world.
    pub(crate) fn receive(
        mut commands: Commands<'_, '_>,
        mut edits: Edits<'_, '_>,
        sessions: Query<'_, '_, &Session>,
        mut players: Query<'_, '_, (&PlayerPose, &mut Self, Option<&HeldUse>)>,
        mut requests: MessageReader<'_, '_, FromClient<InventoryRequest>>,
    ) {
        for request in requests.read() {
            let ClientId::Client(client) = request.client_id else {
                continue;
            };
            let Ok(session) = sessions.get(client) else {
                continue;
            };
            let Ok((pose, mut player, hold)) = players.get_mut(session.player)
            else {
                continue;
            };
            // A rejected or redundant prediction still retires its sequence.
            player.ack = request.seq;
            player.acknowledge();
            // Retire predicted input even when death forbids the transition.
            if edits.is_dead(session.player) {
                continue;
            }
            let InventoryRequest { action, chest, .. } = &request.message;
            if action.uses_container() && *chest != player.chest {
                tracing::debug!(
                    "rejected inventory action from client {client}: aimed at {chest:?} instead of {:?}",
                    player.chest
                );
                continue;
            }
            if let (InventoryAction::Close, Some(pos)) = (action, player.chest)
            {
                tracing::debug!(
                    "closed the chest at {pos:?} for {}: requested by the player",
                    session.player
                );
            }
            let edited = match player.act(
                session.player,
                pose,
                action,
                &mut edits,
            ) {
                Ok(edited) => edited,
                Err(reason) => {
                    tracing::debug!(
                        "rejected inventory action from client {client}: {reason}"
                    );
                    continue;
                },
            };
            // Check every transition so swapping away and back within one tick
            // cannot restore a bite or ignition that has already been interrupted.
            if hold.is_some_and(|hold| !hold.still_held(&player.inventory)) {
                commands.entity(session.player).remove::<HeldUse>();
            }
            // Everyone looking into the same chest needs its new contents.
            if let Some(chest) = edited {
                for (_, mut viewer, _) in &mut players {
                    if viewer.chest == Some(chest) {
                        viewer.changed();
                    }
                }
            }
        }
    }

    /// Close chests that were broken, left behind or orphaned by a death.
    pub(crate) fn close_lost(
        mut edits: Edits<'_, '_>,
        mut players: Query<'_, '_, (Entity, &PlayerPose, &mut Self)>,
    ) {
        for (id, pose, mut player) in &mut players {
            let Some(pos) = player.chest else { continue };
            let Err(reason) = edits.container(id, pos) else {
                continue;
            };
            tracing::debug!("closed the chest at {pos:?} for {id}: {reason}");
            player
                .act(id, pose, &InventoryAction::Close, &mut edits)
                .expect("closing is always valid");
        }
    }

    /// Run one action against the open chest and report the chest it changed.
    fn act(
        &mut self,
        id: Entity,
        pose: &PlayerPose,
        action: &InventoryAction,
        edits: &mut Edits<'_, '_>,
    ) -> Result<Option<BlockPos>, &'static str> {
        if let InventoryAction::OpenChest(pos) = *action {
            edits.container(id, pos)?;
            tracing::debug!("opened the chest at {pos:?} for {id}");
            self.chest = Some(pos);
            // The answer carries the contents even when nothing else changed.
            self.changed();
            return Ok(None);
        }
        // Never store into a cell that stopped being a chest earlier in this tick.
        if let Some(pos) = self.chest
            && *action != InventoryAction::Close
        {
            edits.container(id, pos)?;
        }
        let before = self.chest.map(|pos| edits.terrain.chunks.chest(pos));
        let mut slots = before;
        let ctx = ItemContext {
            content: edits.content(),
            mode: self.mode,
        };
        let outcome = ContainerMenu {
            inventory: &mut self.inventory,
            chest: slots.as_mut(),
            ctx: &ctx,
        }
        .apply(action)
        .map_err(|reject| reject.0)?;
        let edited = self.chest.filter(|_| slots != before);
        if let Some((pos, slots)) = edited.zip(slots) {
            edits.terrain.chunks.set_chest(pos, slots);
        }
        if *action == InventoryAction::Close && self.chest.take().is_some() {
            self.changed();
        }
        if outcome != Outcome::Unchanged {
            self.changed();
        }
        if let Outcome::Thrown(stacks) = outcome {
            for stack in stacks {
                edits
                    .terrain
                    .drops
                    .writer
                    .write(DropSpawn::thrown(pose, action, stack));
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

    /// Throw from the eye on Q or release overflow at the feet on close.
    fn thrown(
        pose: &PlayerPose,
        action: &InventoryAction,
        stack: ItemStack,
    ) -> Self {
        let spawn = Self::builder().stack(stack);
        if matches!(
            action,
            InventoryAction::Drop { .. }
                | InventoryAction::DropCursor { .. }
                | InventoryAction::Throw { .. }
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
