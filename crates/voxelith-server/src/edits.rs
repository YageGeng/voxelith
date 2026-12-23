use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, Content, GameMode, ItemId, WorldBorder,
};
use voxelith_protocol::{PlaceBlock, PlayerPose};

use crate::{
    PlayerInventory, PlayerVitals, WorldClock, WorldRules,
    environment::Environment, session::Session, streaming::Interest,
    terrain::TerrainWriter,
};

#[derive(SystemParam)]
pub(crate) struct Edits<'w, 's> {
    // Removal offsets use the last published potential, never an unfinished job.
    environment: ResMut<'w, Environment>,
    // A removal belongs to the edit year even when overlay work is queued.
    clock: Res<'w, WorldClock>,
    // Edit targets use the same border as movement and streaming.
    rules: Res<'w, WorldRules>,
    // Share every committed write with fire and attachment handling.
    pub(crate) terrain: TerrainWriter<'w, 's>,
    players: Query<'w, 's, (&'static PlayerPose, &'static PlayerVitals)>,
}

impl Edits<'_, '_> {
    /// Let mining use the same definitions without exposing the resource wrapper.
    pub(crate) fn content(&self) -> &Content {
        &self.terrain.registry.0
    }

    /// Share reach, border and residency checks across clicks, holds and terrain edits.
    pub(crate) fn target(
        &self,
        player: Entity,
        pos: BlockPos,
    ) -> Result<BlockId, &'static str> {
        if !pos.in_world()
            || !WorldBorder(self.rules.border).contains_block(pos)
        {
            return Err("outside world");
        }
        let Ok((pose, state)) = self.players.get(player) else {
            return Err("player missing");
        };
        // A lethal hit must also stop an ignition on its final tick.
        if state.vitals.dead.is_some() {
            return Err("player dead");
        }
        if !pose.can_reach(pos) {
            return Err("out of reach");
        }
        self.terrain.block(pos).ok_or("chunk not loaded")
    }

    /// Report a death that must block every request from this player.
    pub(crate) fn is_dead(&self, player: Entity) -> bool {
        self.players
            .get(player)
            .is_ok_and(|(_, state)| state.vitals.dead.is_some())
    }

    /// Require a reachable chest, both to open it and to keep it open.
    pub(crate) fn container(
        &self,
        player: Entity,
        pos: BlockPos,
    ) -> Result<(), &'static str> {
        let block = self.target(player, pos)?;
        self.content()
            .blocks
            .def(block)
            .is_some_and(|def| def.container)
            .then_some(())
            .ok_or("not a container")
    }

    /// Publish a validated edit, resolving a mined cell through the M2b overlay rules.
    pub(crate) fn apply(&mut self, pos: BlockPos, placement: Option<BlockId>) {
        let chunk = self
            .terrain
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
        self.terrain.write(pos, block);
        // An edit can affect another cell by sheltering a surface or a lake.
        self.environment.edited(pos.chunk().0.xz());
    }

    /// Record a pick after the interaction router has validated the target.
    pub(crate) fn harvest(
        &mut self,
        pos: BlockPos,
        block: BlockId,
    ) -> Option<ItemId> {
        let bush = self.environment.simulation.bush;
        // Skip calendar conversion for pit clicks. The pick still verifies the live ripe form.
        if !bush.contains(block) {
            return None;
        }
        let date = self.clock.time().date(&self.clock.calendar());
        let chunk = self.terrain.chunks.0.get_mut(&pos.chunk())?;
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
        let PlaceBlock {
            pos,
            slot,
            expected_item,
        } = request;
        let current = self.target(player, pos)?;
        let blocks = &self.content().blocks;
        if current != BlockId::AIR
            && !blocks
                .def(current)
                .is_some_and(|def| def.fluid || def.replaceable)
        {
            return Err("occupied cell");
        }
        // Unlike a hold, a placement may arrive after another selection.
        // A swap can also arrive first. Match only the clicked item, not its count or age.
        let block = inventory
            .inventory
            .held(slot)
            .filter(|stack| {
                stack.count > 0 && Some(stack.item) == expected_item
            })
            .and_then(|stack| self.content().items.def(stack.item))
            .and_then(|def| def.block)
            .ok_or("no block in placement slot")?;
        // Verify the required neighbor before charging the slot. Only ordinary
        // blocks may displace water; a pad occupies dry space on top of it.
        if blocks.def(block).is_some_and(|def| def.support.is_some())
            && (blocks.def(current).is_some_and(|def| def.fluid)
                || self.terrain.is_attached(pos, block) != Some(true))
        {
            return Err("attachment requires dry space and valid support");
        }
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
            // No inventory mutation occurs between validation and this withdrawal.
            inventory
                .inventory
                .take_held(slot)
                .ok_or("empty placement hand")?;
            inventory.queue_snapshot();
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
                inventory.queue_snapshot();
                tracing::debug!(
                    "rejected placement at {:?} from client {client}: {reason}",
                    request.pos
                );
            }
        }
    }
}
