use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockDef, BlockId, BlockPos, CellState, ChestSlots, Container, Content,
    Face, Facing, Feat, GameMode, HeldSlot, ItemDef, ItemStack, Ray, ShapeBox,
    ToolKind, WorldBorder,
};
use voxelith_protocol::{Carrying, PlaceBlock, PlayerPose};

use crate::{
    DropSpawn, PlayerInventory, PlayerVitals, WorldClock, WorldRules,
    deeds::Did,
    environment::Environment,
    playlog::{News, Note},
    session::Session,
    terrain::{CellFilled, TerrainWriter},
    wildlife::Stirred,
    world::Half,
};

#[derive(SystemParam)]
pub(crate) struct Edits<'w, 's> {
    // Removal offsets use the last published potential, never an unfinished job.
    pub(crate) environment: ResMut<'w, Environment>,
    // A removal belongs to the edit year even when overlay work is queued.
    pub(crate) clock: Res<'w, WorldClock>,
    // Edit targets use the same border as movement and streaming.
    rules: Res<'w, WorldRules>,
    // Share every committed write with fire and attachment handling.
    pub(crate) terrain: TerrainWriter<'w, 's>,
    players: Query<
        'w,
        's,
        (&'static PlayerPose, &'static PlayerVitals, Has<Carrying>),
    >,
    notes: MessageWriter<'w, Note>,
    deeds: MessageWriter<'w, Did>,
    stirred: MessageWriter<'w, Stirred>,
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
        let cell = self.cell(pos)?;
        let Ok((pose, state, carries)) = self.players.get(player) else {
            return Err("player missing");
        };
        // A lethal hit must also stop an ignition on its final tick.
        if state.vitals.dead.is_some() {
            return Err("player dead");
        }
        if carries {
            return Err("both arms carry an animal");
        }
        if !pose.can_reach(pos) {
            return Err("out of reach");
        }
        Ok(self.content().blocks.target(cell))
    }

    /// Require that no wall is between a player and a cell. Animals are not to be reached
    /// through one, by hand or with bait.
    pub(crate) fn exposed(
        &self,
        player: Entity,
        pos: BlockPos,
    ) -> Result<(), &'static str> {
        let Ok((pose, ..)) = self.players.get(player) else {
            return Err("player missing");
        };
        let content = self.content();
        let chunks = &self.terrain.chunks;
        let cell = |at| chunks.cell(at);
        let aimed = pose.ray(pose.look()).cast(|at, out| {
            if cell(at).is_some() {
                let blank = chunks.blank(at);
                return content.selection_boxes(at, blank, cell, out);
            }
            // Nobody can tell what is there.
            out.push(ShapeBox::FULL.to_aabb(at));
            at
        });
        if aimed.is_some_and(|hit| hit.pos == pos) {
            return Ok(());
        }
        // The sight can be a tick behind the click, so a free line to the cell will do.
        let way = pos.0.as_dvec3() + DVec3::new(0.5, 0.25, 0.5) - pose.eye();
        let line = Ray {
            max_dist: way.length(),
            ..pose.ray(way)
        };
        let wall = line.cast(|at, out| {
            match cell(at) {
                Some(cell) => content.blocks.collision_boxes(cell, at, out),
                None => out.push(ShapeBox::FULL.to_aabb(at)),
            }
            at
        });
        if wall.is_some_and(|hit| hit.pos != pos) {
            return Err("a block is in the way");
        }
        Ok(())
    }

    /// Require that nothing hides the other half of a block that a player wants to change,
    /// or of anything above that may fall together with it.
    ///
    /// Otherwise one half would stay behind alone in the chunk that is not in memory.
    pub(crate) fn unhidden(&self, pos: BlockPos) -> Result<(), &'static str> {
        let blocks = &self.content().blocks;
        let mut at = pos;
        let mut next = Some(self.cell(pos)?.occupant());
        while let Some(block) = next {
            if matches!(self.terrain.half(at, block), Some(Half::Unloaded(..)))
            {
                return Err("the other half is not loaded");
            }
            at.0 += IVec3::Y;
            next = self
                .terrain
                .cell(at)
                .map(|cell| blocks.standing(cell))
                .filter(|&id| blocks.def(id).is_some_and(BlockDef::stands));
        }
        Ok(())
    }

    /// Read a cell that players may change, wherever they stand.
    fn cell(&self, pos: BlockPos) -> Result<CellState, &'static str> {
        if !pos.in_world()
            || !WorldBorder(self.rules.border).contains_block(pos)
        {
            return Err("outside world");
        }
        self.terrain.cell(pos).ok_or("chunk not loaded")
    }

    /// Tell the playlog about something that only the caller sees.
    pub(crate) fn note(&mut self, player: Entity, news: News) {
        self.notes.write(Note { player, news });
    }

    /// Report something that the handbook may ask for.
    pub(crate) fn did(&mut self, player: Entity, feat: Feat) {
        self.deeds.write(Did { player, feat });
    }

    /// Put these things into a container, and note it if a player has stored food by that.
    pub(crate) fn store(
        &mut self,
        player: Entity,
        pos: BlockPos,
        slots: ChestSlots,
    ) {
        let terrain = &mut self.terrain;
        let before = terrain.chunks.chest(pos);
        terrain.chunks.set_chest(pos, slots);
        // A pot over a fire is no storage.
        if !slots.gained_food(&before) || terrain.chunks.pot(pos).is_some() {
            return;
        }
        let blocks = &terrain.registry.0.blocks;
        let keeps = terrain
            .chunks
            .cell(pos)
            .and_then(|cell| blocks.def(cell.occupant())?.container)
            .is_some_and(|container| container.spoilage < 1.);
        let cellar =
            terrain.rooms.note_cellar(pos, &mut terrain.chunks, blocks);
        if keeps {
            self.did(player, Feat::Preserve);
        }
        if cellar.is_some() {
            self.did(player, Feat::Cellar);
        }
    }

    /// Report an action that the rules forbid. Only the log tells the place.
    pub(crate) fn refuse(
        &mut self,
        player: Entity,
        action: &'static str,
        pos: Option<BlockPos>,
        reason: &'static str,
    ) {
        let place = pos.map(|pos| format!(" at {pos:?}")).unwrap_or_default();
        tracing::debug!(
            "rejected {action}{place} of player {player}: {reason}"
        );
        self.note(player, News::Refused(action, reason));
    }

    /// Drop what a player had no room for. It counts once, however long it lies there.
    pub(crate) fn overflow(&mut self, player: Entity, mut drop: DropSpawn) {
        drop.overflow = true;
        self.terrain.drops.writer.write(drop);
        self.note(player, News::Full);
    }

    /// Let the bees know that somebody takes something of theirs, if any live in this block.
    pub(crate) fn stir(
        &mut self,
        player: Entity,
        at: BlockPos,
        block: BlockId,
    ) {
        let bees = self.content().bees.as_ref();
        if bees.is_some_and(|bees| bees.is_colony(block)) {
            self.stirred.write(Stirred { player, at });
        }
    }

    /// Report a death that must block every request from this player.
    pub(crate) fn is_dead(&self, player: Entity) -> bool {
        self.players
            .get(player)
            .is_ok_and(|(_, state, _)| state.vitals.dead.is_some())
    }

    /// Require a reachable container or pot, both to open it and to keep it open.
    pub(crate) fn container(
        &self,
        player: Entity,
        pos: BlockPos,
    ) -> Result<Container, &'static str> {
        let block = self.target(player, pos)?;
        if let Some(pot) = self.terrain.chunks.pot(pos) {
            return Ok(Container::pot(pot.open_slots()));
        }
        self.content()
            .blocks
            .def(block)
            .and_then(|def| def.container)
            .ok_or("not a container")
    }

    /// Bring the crop in a cell or on top of it up to this hour, before an edit depends on
    /// it. The hourly job can be late for both kinds.
    pub(crate) fn catch_up(&mut self, pos: BlockPos) {
        let column = pos.chunk().0.xz();
        self.environment.catch_up(column, &mut self.terrain);
        for pos in [pos, BlockPos(pos.0 + IVec3::Y)] {
            let chunk = self.terrain.chunks.0.get(&pos.chunk());
            let Some((cell, picked)) = chunk.map(|chunk| {
                let picked = chunk.tended.get(&pos.local()).copied();
                (chunk.cell(pos.local()), picked)
            }) else {
                continue;
            };
            let plant = cell.occupant();
            let crop = self.content().blocks.crop(plant);
            let Some(wild) = crop.and_then(|crop| crop.wild) else {
                continue;
            };
            let form = wild.form(pos, self.clock.time().total_hours, picked);
            if [wild.ripe, wild.young].contains(&plant) && form != plant {
                self.apply(pos, cell.with_occupant(form));
            }
        }
    }

    /// Publish a validated edit.
    pub(crate) fn apply(&mut self, pos: BlockPos, cell: CellState) {
        self.apply_all(&[(pos, cell)]);
    }

    /// Publish edits that belong together, such as both halves of a door.
    pub(crate) fn apply_all(&mut self, cells: &[(BlockPos, CellState)]) {
        self.terrain.commit(&mut self.environment, cells);
        for &(pos, cell) in cells {
            let def = self.content().blocks.def(cell.occupant());
            if def.is_some_and(|def| def.solid) {
                self.terrain.filled.write(CellFilled(pos));
            }
        }
    }

    /// Open or close a block with both of its halves, whoever asks for it.
    ///
    /// The caller checks the reach, so animals can use the same entry as players.
    pub(crate) fn toggle(&mut self, pos: BlockPos) -> Result<(), &'static str> {
        let cell = self.cell(pos)?;
        let blocks = &self.content().blocks;
        let mut cells = vec![(pos, cell)];
        self.unhidden(pos)?;
        match self.terrain.half(pos, cell.occupant()) {
            Some(Half::Found(at, half)) => cells.push((at, half)),
            Some(_) => return Err("the other half is missing"),
            None => {},
        }
        for (_, cell) in &mut cells {
            let other = blocks
                .def(cell.occupant())
                .and_then(|def| def.toggles())
                .ok_or("the block neither opens nor closes")?;
            *cell = cell.with_occupant(other);
        }
        if cells.iter().any(|&(at, cell)| {
            self.overlaps_player(at, cell.occupant(), BlockId::AIR)
        }) {
            return Err("player overlap");
        }
        tracing::debug!("toggled the block at {pos:?}, before {cell:?}");
        self.apply_all(&cells);
        Ok(())
    }

    /// Take away what a player mined. Only survival players get anything out of it, except
    /// for a basket, which anybody can put on.
    pub(crate) fn mine(
        &mut self,
        pos: BlockPos,
        player: &mut PlayerInventory,
        tool: Option<ToolKind>,
    ) {
        let basket = self.basket(pos);
        let lifted =
            basket.is_some_and(|basket| self.lift(pos, basket, player));
        let stub = self.stub(pos);
        // Water fills both gaps of a pair from what surrounds them now, before either opens.
        let (pos, left) = stub.unwrap_or_else(|| (pos, self.uncover(pos)));
        let mut cells = vec![(pos, left)];
        if let Some(cell) = self.terrain.cell(pos)
            && cell.occupant() != left.occupant()
            && let Some(Half::Found(at, half)) =
                self.terrain.half(pos, cell.occupant())
        {
            let rest = match half.vacated() {
                BlockId::AIR => self.refill(at),
                around => around,
            };
            cells.push((at, rest.into()));
        }
        let pays = player.mode == GameMode::Survival || basket.is_some();
        if pays && !lifted {
            // The tool only hits one half. The other one falls out by itself.
            let hits = std::iter::once((tool, true));
            let hits = hits.chain(std::iter::repeat((None, false)));
            for (&(at, left), (tool, scatter)) in cells.iter().zip(hits) {
                self.terrain.spill(at, left, at, tool, scatter);
            }
        }
        self.apply_all(&cells);
        if stub.is_some() {
            self.tend(pos);
        }
    }

    /// Find the basket in a cell, as the item that goes on the back.
    fn basket(&self, pos: BlockPos) -> Option<ItemStack> {
        let content = self.content();
        let block = content.blocks.target(self.terrain.cell(pos)?);
        let def = content.blocks.def(block)?;
        def.container.filter(|container| container.carried)?;
        ItemStack::fresh(content.items.id(&def.code)?, 1, content)
    }

    /// Take a basket onto the player's back with its contents, before it leaves the cell.
    fn lift(
        &mut self,
        pos: BlockPos,
        basket: ItemStack,
        player: &mut PlayerInventory,
    ) -> bool {
        let content = &self.terrain.registry.0;
        let contents = self.terrain.chunks.chest(pos);
        let lifted = player.inventory.load(basket, &contents, content);
        if lifted {
            tracing::debug!("lifted the basket at {pos:?} with its contents");
            // Nothing is left to spill when the block goes.
            self.terrain.chunks.set_chest(pos, ChestSlots::default());
            player.queue_snapshot();
        }
        lifted
    }

    /// Mine a cell through the snow and ice rules, and close the gap with water.
    pub(crate) fn uncover(&mut self, pos: BlockPos) -> CellState {
        if let Some(CellState { block, inner }) = self.terrain.cell(pos)
            && let Some(inner) = inner
            && let Some(def) = self.content().blocks.def(block)
        {
            // A kiln comes apart around its raw piece, which stays in the pit.
            if def.is_kiln() {
                return inner.into();
            }
            // A plant cannot stay without the soil of its pot.
            if def.soil().is_some() {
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

    /// Tell whether a cell would grow into a player who has room beside the old block.
    ///
    /// Only the proposed geometry counts, so feet may touch a slab top.
    pub(crate) fn overlaps_player(
        &self,
        pos: BlockPos,
        block: BlockId,
        old: BlockId,
    ) -> bool {
        self.players.iter().any(|(pose, ..)| {
            let body = PlayerPose::bounds_at(pose.position);
            let touches = |block| {
                body.intersects(|at, out| {
                    if at == pos {
                        self.content().blocks.collision_boxes(block, pos, out);
                    }
                })
            };
            touches(block) && !touches(old)
        })
    }

    /// Tell whether a fence beside these new blocks would reach out into a player.
    fn fences_overlap(&self, cells: &[(BlockPos, CellState)]) -> bool {
        let new = |pos| cells.iter().find(|&&(at, _)| at == pos);
        let sides = Facing::ALL.map(|side| Face::from(side).normal());
        cells
            .iter()
            .flat_map(|(pos, _)| sides.map(|side| BlockPos(pos.0 + side)))
            .filter(|&pos| new(pos).is_none())
            .any(|pos| {
                let Some(cell) = self.terrain.cell(pos) else {
                    return false;
                };
                let old = cell.occupant();
                let joined = self.content().blocks.joined(old, |side| {
                    let at = BlockPos(pos.0 + side.normal());
                    let placed = new(at).map(|(_, cell)| cell.block);
                    placed.or_else(|| self.terrain.block(at))
                });
                joined != old && self.overlaps_player(pos, joined, old)
            })
    }

    /// Work out what a cell becomes when a block goes into it, or why it has no room.
    fn fitted(
        &self,
        pos: BlockPos,
        block: BlockId,
    ) -> Result<CellState, &'static str> {
        let old = self.cell(pos)?;
        self.unhidden(pos)?;
        let blocks = &self.content().blocks;
        if !blocks.makes_room(old) {
            return Err("occupied cell");
        }
        // A fence must not reach into a player beside it either.
        let block = blocks.joined(block, |side| {
            self.terrain.block(BlockPos(pos.0 + side.normal()))
        });
        // A pad occupies dry space on top of the water.
        let cell = blocks
            .placed(old, block)
            .ok_or("block does not suit the water in this cell")?;
        // A second copy would pay out the first one, which keeps all of its state.
        if cell == old {
            return Err("the same block is already there");
        }
        Ok(cell)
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
        let blocks = &self.content().blocks;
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
        let (pose, ..) =
            self.players.get(player).map_err(|_gone| "player missing")?;
        let block = blocks
            .faced(block, Facing::from_yaw(pose.yaw))
            .ok_or("the block lacks this direction")?;
        // Somebody else may have built the column higher since the click.
        let pos = blocks
            .landing(block, pos, |at| self.terrain.cell(at))
            .ok_or("no room on top of the column")?;
        self.target(player, pos)?;
        let mut parts = vec![(pos, block)];
        if let Some(half) = blocks.def(block).and_then(|def| def.partner()) {
            parts.push((BlockPos(pos.0 + half.side.normal()), half.block));
        }
        // The crops that this may replace drop what they are by now.
        for &(at, _) in &parts {
            self.catch_up(at);
        }
        // Verify every cell and its required neighbor before charging the slot.
        let mut cells = Vec::with_capacity(parts.len());
        for (at, part) in parts {
            cells.push((at, self.fitted(at, part)?));
        }
        // An upper half stands on the lower one, which comes with it.
        if cells.iter().any(|&(at, cell)| {
            at.0 != pos.0 + IVec3::Y
                && self.terrain.is_attached(at, cell.occupant()) != Some(true)
        }) {
            return Err("attachment requires valid support");
        }
        if cells.iter().any(|&(at, cell)| {
            self.overlaps_player(at, cell.occupant(), BlockId::AIR)
        }) {
            return Err("player overlap");
        }
        if self.fences_overlap(&cells) {
            return Err("a fence beside it would reach into a player");
        }
        // Even creative players have only one of these, or they would copy its contents.
        let contents = match slot {
            HeldSlot::Basket => inventory.inventory.unload(),
            HeldSlot::Hotbar(_) | HeldSlot::Offhand => None,
        };
        if contents.is_some() {
            tracing::debug!("{player} put a basket down at {pos:?}");
            inventory.queue_snapshot();
        } else if inventory.mode == GameMode::Survival {
            // No inventory mutation occurs between validation and this withdrawal.
            inventory
                .inventory
                .take_held(slot)
                .ok_or("empty placement hand")?;
            inventory.queue_snapshot();
        }
        if inventory.mode == GameMode::Survival {
            // Loose stones or shells come out instead of vanishing, also from below
            // snow.
            for &(at, cell) in &cells {
                let left = cell.vacated().into();
                self.terrain.displace(at, cell, left, true);
            }
        }
        self.apply_all(&cells);
        let def = self.content().blocks.def(block);
        if def.is_some_and(|def| def.regrows().is_some()) {
            self.tend(pos);
        }
        self.sow(player, pos, block);
        if let Some(contents) = contents {
            self.store(player, pos, contents);
        }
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
            let reason = "it is taken or the hand holds nothing for it";
            self.refuse(player, "planting", Some(pos), reason);
            return;
        };
        if inventory.mode == GameMode::Survival {
            if inventory.inventory.take_held(slot).is_none() {
                self.refuse(player, "planting", Some(pos), "empty hand");
                return;
            }
            inventory.queue_snapshot();
        }
        tracing::debug!("{player} planted {} at {pos:?}", def.code);
        self.apply(pos, cell);
    }

    /// Turn the block that the caller has targeted into what the tool makes of it, and
    /// tell whether that worked.
    pub(crate) fn work(
        &mut self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) -> bool {
        let content = self.content();
        let held = inventory.inventory.held(slot);
        let tool = held.and_then(|stack| stack.usable_tool(&content.items));
        let above = CellState::above(pos, |at| self.terrain.cell(at));
        let worked = tool.zip(above).and_then(|(tool, above)| {
            let block = self.terrain.block(pos)?;
            content.blocks.worked(block, tool, above)
        });
        let Some(into) = worked else {
            let reason = "the tool or whatever stands above does not allow it";
            self.refuse(player, "work", Some(pos), reason);
            return false;
        };
        tracing::debug!("{player} turned {pos:?} into {into:?} with a tool");
        inventory.wear(slot, content);
        self.apply(pos, into.into());
        true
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
                let pos = Some(request.pos);
                edits.refuse(session.player, "placement", pos, reason);
            }
        }
    }
}
