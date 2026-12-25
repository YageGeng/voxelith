use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, CellState, Container, Content, GameMode, HeldSlot,
    ItemDef, ItemId, ToolKind, WorldBorder,
};
use voxelith_protocol::{PlaceBlock, PlayerPose};

use crate::{
    PlayerInventory, PlayerVitals, WorldClock, WorldRules,
    environment::Environment, session::Session, terrain::TerrainWriter,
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
    ///
    /// Returns the block that a player aims at, which may stand in water.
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
        let cell = self.terrain.cell(pos).ok_or("chunk not loaded")?;
        Ok(self.content().blocks.target(cell))
    }

    /// Report a death that must block every request from this player.
    pub(crate) fn is_dead(&self, player: Entity) -> bool {
        self.players
            .get(player)
            .is_ok_and(|(_, state)| state.vitals.dead.is_some())
    }

    /// Require a reachable container, both to open it and to keep it open.
    pub(crate) fn container(
        &self,
        player: Entity,
        pos: BlockPos,
    ) -> Result<Container, &'static str> {
        let block = self.target(player, pos)?;
        self.content()
            .blocks
            .def(block)
            .and_then(|def| def.container)
            .ok_or("not a container")
    }

    /// Publish a validated edit.
    pub(crate) fn apply(&mut self, pos: BlockPos, cell: CellState) {
        self.terrain.commit(&mut self.environment, pos, cell);
    }

    /// Take away what a player mined. Only survival players get anything out of it.
    pub(crate) fn mine(
        &mut self,
        pos: BlockPos,
        mode: GameMode,
        tool: Option<ToolKind>,
    ) {
        let left = self.uncover(pos);
        if mode == GameMode::Survival {
            self.terrain.spill(pos, left, pos, tool, true);
        }
        self.apply(pos, left);
    }

    /// Mine a cell through the snow and ice rules, and close the gap with water.
    pub(crate) fn uncover(&mut self, pos: BlockPos) -> CellState {
        if let Some(CellState { block, inner }) = self.terrain.cell(pos)
            && let Some(inner) = inner
            && let Some(def) = self.content().blocks.def(block)
        {
            // A kiln comes apart around its raw piece, which stays in the pit.
            if def.kiln {
                return inner.into();
            }
            // A plant cannot stay without the soil of its pot.
            if def.soil.is_some() {
                return self.refill(pos).into();
            }
        }
        let year = self.clock.time().date(&self.clock.calendar()).year;
        let chunk = self
            .terrain
            .chunks
            .0
            .get_mut(&pos.chunk())
            .expect("target validated in this system");
        let rest = self.environment.break_block(pos, chunk, year);
        if rest == BlockId::AIR.into() {
            self.refill(pos).into()
        } else {
            rest
        }
    }

    /// Find the still water that fills a gap, or air.
    ///
    /// The water above comes first, then the more common one of at least two sides.
    /// The water never moves on from there.
    fn refill(&self, pos: BlockPos) -> BlockId {
        let blocks = &self.environment.simulation.model.blocks;
        let water = |offset: IVec3| {
            let block = self.terrain.block(BlockPos(pos.0 + offset))?;
            // Seasonal ice is fresh water for the rest of the year.
            if block == blocks.ice {
                return Some(blocks.water);
            }
            self.content().blocks.is_fluid(block).then_some(block)
        };
        if let Some(above) = water(IVec3::Y) {
            return above;
        }
        let sides: Vec<_> = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z]
            .into_iter()
            .filter_map(water)
            .collect();
        let (fresh, other): (Vec<_>, Vec<_>) =
            sides.iter().partition(|&&id| id == blocks.water);
        match other.first() {
            _ if sides.len() < 2 => BlockId::AIR,
            Some(&salt) if other.len() > fresh.len() => salt,
            _ => blocks.water,
        }
    }

    /// Test only the proposed geometry so feet may touch a slab top.
    pub(crate) fn overlaps_player(
        &self,
        pos: BlockPos,
        block: BlockId,
    ) -> bool {
        self.players.iter().any(|(pose, _)| {
            PlayerPose::bounds_at(pose.position).intersects(|cell, out| {
                if cell == pos {
                    self.content().blocks.collision_boxes(block, pos, out);
                }
            })
        })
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
        self.apply(pos, bush.green.into());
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
            .and_then(ItemDef::placed)
            .ok_or("no block in placement slot")?;
        // Verify the cell and the required neighbor before charging the slot.
        // A pad occupies dry space on top of the water.
        let old = self.terrain.cell(pos).ok_or("chunk not loaded")?;
        let cell = blocks
            .placed(old, block)
            .ok_or("block does not suit the water in this cell")?;
        // A second copy would pay out the first one, which keeps all of its state.
        if cell == old {
            return Err("the same block is already there");
        }
        if self.terrain.is_attached(pos, block) != Some(true) {
            return Err("attachment requires valid support");
        }
        if self.overlaps_player(pos, block) {
            return Err("player overlap");
        }
        if inventory.mode == GameMode::Survival {
            // No inventory mutation occurs between validation and this withdrawal.
            inventory
                .inventory
                .take_held(slot)
                .ok_or("empty placement hand")?;
            inventory.queue_snapshot();
            // Loose stones or shells come out instead of vanishing, also from below
            // snow.
            let left = cell.vacated().into();
            self.terrain.displace(pos, cell, left, true);
        }
        self.apply(pos, cell);
        Ok(())
    }

    /// Put a plant from one hand into the pot that the caller has targeted.
    pub(crate) fn plant(
        &mut self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) {
        let content = self.content();
        let pot = self.terrain.cell(pos).expect("targeted pot");
        let held = inventory.inventory.held(slot);
        let held = held.filter(|stack| stack.count > 0);
        let Some((def, cell)) = held.and_then(|stack| {
            let def = content.items.def(stack.item)?;
            Some((def, content.blocks.planted(pot, def.block?)?))
        }) else {
            tracing::debug!(
                "{player} cannot plant into the pot at {pos:?}: it is taken or the hand holds nothing for it"
            );
            return;
        };
        if inventory.mode == GameMode::Survival {
            if inventory.inventory.take_held(slot).is_none() {
                tracing::debug!(
                    "{player} cannot plant into the pot at {pos:?}: empty hand"
                );
                return;
            }
            inventory.queue_snapshot();
        }
        tracing::debug!("{player} planted {} at {pos:?}", def.code);
        self.apply(pos, cell);
    }

    /// Reconcile placement predictions privately even when validation fails.
    pub fn receive(
        mut edits: Edits<'_, '_>,
        sessions: Query<'_, '_, &Session>,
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
