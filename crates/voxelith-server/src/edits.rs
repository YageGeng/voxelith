use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, Content, GameMode, ItemId, WorldBorder,
};
use voxelith_protocol::{BlockChanged, PlaceBlock, PlayerPose};

use crate::{
    ChunkMap, PlayerInventory, PlayerVitals, WorldClock, WorldSave,
    environment::Environment, session::Session, streaming::Interest,
    world::Registry,
};

#[derive(SystemParam)]
pub(crate) struct Edits<'w, 's> {
    // Removal offsets use the last published potential, never an unfinished job.
    environment: ResMut<'w, Environment>,
    // A removal belongs to the edit year even when overlay work is queued.
    clock: Res<'w, WorldClock>,
    save: Res<'w, WorldSave>,
    registry: Res<'w, Registry>,
    chunks: ResMut<'w, ChunkMap>,
    players: Query<'w, 's, (&'static PlayerPose, &'static PlayerVitals)>,
    clients: Query<'w, 's, (Entity, &'static Interest)>,
    changes: MessageWriter<'w, ToClients<BlockChanged>>,
}

impl Edits<'_, '_> {
    /// Let mining use the same definitions without exposing the resource wrapper.
    pub(crate) fn content(&self) -> &Content {
        &self.registry.0
    }

    /// Share one reach, border and residency check across placement and each mining tick.
    pub(crate) fn target(
        &self,
        player: Entity,
        pos: BlockPos,
    ) -> Result<BlockId, &'static str> {
        if !pos.in_world()
            || !WorldBorder(self.save.border()).contains_block(pos)
        {
            return Err("outside world");
        }
        let Ok((pose, state)) = self.players.get(player) else {
            return Err("player missing");
        };
        // Placement, harvest and both phases of mining share this gate.
        if state.vitals.dead.is_some() {
            return Err("player dead");
        }
        if !pose.can_reach(pos) {
            return Err("out of reach");
        }
        let chunk =
            self.chunks.0.get(&pos.chunk()).ok_or("chunk not loaded")?;
        Ok(chunk.get(pos.local()))
    }

    /// Publish a validated edit, resolving a mined cell through the M2b overlay rules.
    pub(crate) fn apply(&mut self, pos: BlockPos, placement: Option<BlockId>) {
        let chunk = self
            .chunks
            .0
            .get_mut(&pos.chunk())
            .expect("target validated in this system");
        let block = placement.unwrap_or_else(|| {
            let year = self.clock.time().date(&self.clock.calendar()).year;
            let current = chunk.get(pos.local());
            self.environment.break_block(pos, chunk, current, year)
        });
        // A later bush at this position must not inherit the removed plant's harvest.
        if !self.environment.simulation.bush.contains(block) {
            chunk.harvested.remove(&pos.local());
        }
        chunk.set_edited(pos.local(), block);
        // An edit can affect another cell by sheltering a surface or a lake.
        self.environment.edited(pos.chunk().0.xz());
        Interest::broadcast(
            &self.clients,
            &mut self.changes,
            pos.chunk(),
            BlockChanged { pos, block },
        );
    }

    /// Record the harvest and broadcast the green form as one player edit.
    pub(crate) fn harvest(
        &mut self,
        player: Entity,
        pos: BlockPos,
    ) -> Option<ItemId> {
        self.target(player, pos).ok()?;
        let bush = self.environment.simulation.bush;
        let date = self.clock.time().date(&self.clock.calendar());
        let chunk = self.chunks.0.get_mut(&pos.chunk())?;
        // Leave seasonal eligibility and history to the same rule as hourly replay.
        if !bush.pick(chunk, pos, date) {
            return None;
        }
        self.apply(pos, Some(bush.green));
        Some(bush.fruit)
    }

    /// Resolve the block from the predicted slot and charge it only after all checks.
    fn place(
        &mut self,
        player: Entity,
        request: PlaceBlock,
        inventory: &mut PlayerInventory,
    ) -> Result<(), &'static str> {
        let PlaceBlock { pos, slot } = request;
        let current = self.target(player, pos)?;
        let blocks = &self.registry.0.blocks;
        if current != BlockId::AIR
            && !blocks
                .def(current)
                .is_some_and(|def| def.fluid || def.replaceable)
        {
            return Err("occupied cell");
        }
        // Selection can arrive on a separate channel. Never redirect the cost.
        let slot = inventory
            .inventory
            .hotbar
            .get_mut(usize::from(slot))
            .ok_or("invalid placement slot")?;
        let block = slot
            .as_ref()
            .filter(|stack| stack.count > 0)
            .and_then(|stack| self.registry.0.items.def(stack.item))
            .and_then(|def| def.block)
            .ok_or("no block in placement slot")?;
        // Test only the proposed geometry so feet may touch a slab top.
        if self.players.iter().any(|(pose, _)| {
            PlayerPose::bounds_at(pose.position).intersects(|cell, out| {
                if cell == pos {
                    blocks.collision_boxes(block, pos, out);
                }
            })
        }) {
            return Err("player overlap");
        }
        if inventory.mode == GameMode::Survival {
            // The validated slot is still exclusively borrowed and nonempty.
            slot.take_if(|stack| {
                stack.count -= 1;
                stack.count == 0
            });
            inventory.changed();
        }
        self.apply(pos, Some(block));
        Ok(())
    }

    /// Reconcile placement predictions privately even when validation fails.
    pub fn receive(
        mut edits: Edits<'_, '_>,
        sessions: Query<'_, '_, &Session, With<Interest>>,
        mut inventories: Query<'_, '_, &mut PlayerInventory>,
        mut requests: MessageReader<'_, '_, FromClient<PlaceBlock>>,
    ) {
        for request in requests.read() {
            let ClientId::Client(client) = request.client_id else {
                continue;
            };
            let Ok(session) = sessions.get(client) else {
                continue;
            };
            let Ok(mut inventory) = inventories.get_mut(session.player) else {
                continue;
            };
            if let Err(reason) =
                edits.place(session.player, request.message, &mut inventory)
            {
                // Rejected placement predictions need a correction even without a sequence.
                inventory.acknowledge();
                tracing::debug!(
                    "rejected placement at {:?} from client {client}: {reason}",
                    request.pos
                );
            }
        }
    }
}
