use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockDef, BlockId, BlockPos, BlockRegistry, CellState, ChestSlots,
    Container, Content, DomeDef, Duct, Face, Facing, Feat, FireContent,
    FireState, GameMode, HeldSlot, ItemStack, PartKind, Ray, RetortDef,
    ToolKind, WorldBorder,
};
use voxelith_protocol::{Carrying, PlaceBlock, PlayerPose};

use crate::reports::Why;
use crate::{
    ChunkMap, ColumnLoader, DropSpawn, PlayerInventory, PlayerVitals,
    WorldClock, WorldRules,
    budget::{Request, Requests},
    environment::Environment,
    reports::Reports,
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
    // Every column has brought along whose land it is.
    loader: Res<'w, ColumnLoader>,
    // Share every committed write with fire and attachment handling.
    pub(crate) terrain: TerrainWriter<'w, 's>,
    players: Query<'w, 's, Reacher>,
    pub(crate) reports: Reports<'w>,
    stirred: MessageWriter<'w, Stirred>,
}

/// What decides how far the hands of a player go.
type Reacher = (&'static PlayerPose, &'static PlayerVitals, Has<Carrying>);

/// Look at what players may touch, without a way to change any of it.
#[derive(TypedBuilder)]
pub(crate) struct Reach<'a> {
    chunks: &'a ChunkMap,
    content: &'a Content,
    border: WorldBorder,
    land: &'a ColumnLoader,
    players: &'a Query<'a, 'a, Reacher>,
}

impl Reach<'_> {
    /// Require a free hand for whatever a player wants to do. The dead have none.
    pub(crate) fn free_hand(
        state: &PlayerVitals,
        carries: bool,
    ) -> Result<(), Why> {
        // A lethal hit must also stop an ignition on its final tick.
        if state.vitals.dead.is_some() {
            return Err(Why::Rule("player dead"));
        }
        if carries {
            return Err(Why::Laden);
        }
        Ok(())
    }

    /// Share reach, border and residency checks across holds and terrain edits.
    ///
    /// Returns the block that a player aims at, which may stand in water. Nobody may change
    /// anything on the land of others, or use what they have there.
    pub(crate) fn target(
        &self,
        player: Entity,
        pos: BlockPos,
    ) -> Result<BlockId, Why> {
        let block = self.touch(player, pos)?;
        self.unclaimed(pos)?;
        Ok(block)
    }

    /// Run every check for the work on a block, and return the one that a player aims at.
    ///
    /// Only what the role of the block asks for needs a free sight as well.
    pub(crate) fn station(
        &self,
        player: Entity,
        pos: BlockPos,
    ) -> Result<BlockId, Why> {
        let block = self.whole(player, pos)?;
        if self.content.role(block).needs_sight() {
            self.exposed(player, pos)?;
        }
        Ok(block)
    }

    /// Look at a block within reach that no unloaded half keeps from being changed.
    pub(crate) fn whole(
        &self,
        player: Entity,
        pos: BlockPos,
    ) -> Result<BlockId, Why> {
        let block = self.target(player, pos)?;
        self.unhidden(pos)?;
        Ok(block)
    }

    /// Require land that belongs to nobody.
    pub(crate) fn unclaimed(&self, pos: BlockPos) -> Result<(), Why> {
        if self.land.is_claimed(pos) {
            return Err(Why::Claimed);
        }
        Ok(())
    }

    /// Run the same checks for whatever a player may do in the house of somebody else.
    pub(crate) fn touch(
        &self,
        player: Entity,
        pos: BlockPos,
    ) -> Result<BlockId, Why> {
        let cell = self.cell(pos)?;
        let Ok((pose, state, carries)) = self.players.get(player) else {
            return Err(Why::Rule("player missing"));
        };
        Self::free_hand(state, carries)?;
        if !pose.can_reach(pos) {
            return Err(Why::Rule("out of reach"));
        }
        Ok(self.content.blocks.target(cell))
    }

    /// Require that no wall is between a player and a cell. Animals are not to be reached
    /// through one, by hand or with bait.
    pub(crate) fn exposed(
        &self,
        player: Entity,
        pos: BlockPos,
    ) -> Result<(), Why> {
        let Ok((pose, ..)) = self.players.get(player) else {
            return Err(Why::Rule("player missing"));
        };
        let Self {
            chunks, content, ..
        } = self;
        let sight = pose.ray(pose.look());
        let block = chunks.block(pos);
        let wet = block.is_some_and(|it| content.blocks.is_fluid(it));
        let seen = if wet {
            chunks.surface(content, &sight)
        } else {
            chunks.aim(content, &sight)
        };
        if seen == Some(pos) {
            return Ok(());
        }
        // The sight can be a tick behind the click, so a free line to the cell will do. Water
        // shows its surface, or its own shore would hide it.
        let height = if wet { 0.95 } else { 0.25 };
        let way = pos.0.as_dvec3() + DVec3::new(0.5, height, 0.5) - pose.eye();
        let line = Ray {
            max_dist: way.length(),
            ..pose.ray(way)
        };
        if chunks.wall(content, &line).is_some_and(|at| at != pos) {
            return Err(Why::Rule("a block is in the way"));
        }
        Ok(())
    }

    /// Require that nothing hides the other half of a block that a player wants to change,
    /// or of anything above that may fall together with it.
    ///
    /// Otherwise one half would stay behind alone in the chunk that is not in memory.
    pub(crate) fn unhidden(&self, pos: BlockPos) -> Result<(), Why> {
        let blocks = &self.content.blocks;
        let mut at = pos;
        let mut next = Some(self.cell(pos)?.occupant());
        while let Some(block) = next {
            let half = self.chunks.half(at, block, blocks);
            if matches!(half, Some(Half::Unloaded(..))) {
                return Err(Why::Rule("the other half is not loaded"));
            }
            at.0 += IVec3::Y;
            next = self
                .chunks
                .cell(at)
                .map(|cell| blocks.standing(cell))
                .filter(|&id| blocks.def(id).is_some_and(BlockDef::stands));
        }
        Ok(())
    }

    /// Tell whether work that goes on to the cells beside it may change this one too. That
    /// leaves out the land of others, the edge of the world and whatever is not in memory.
    pub(crate) fn is_free(&self, pos: BlockPos) -> bool {
        self.unclaimed(pos).is_ok() && self.unhidden(pos).is_ok()
    }

    /// Read a cell that players may change, wherever they stand.
    pub(crate) fn cell(&self, pos: BlockPos) -> Result<CellState, Why> {
        if !pos.in_world() || !self.border.contains_block(pos) {
            return Err(Why::Rule("outside world"));
        }
        self.chunks.cell(pos).ok_or(Why::NotLoaded)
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
    ) -> Result<Container, Why> {
        let block = self.target(player, pos)?;
        if let Some(pot) = self.chunks.pot(pos) {
            return Ok(Container::pot(pot.open_slots()));
        }
        self.content
            .blocks
            .def(block)
            .and_then(|def| def.container)
            .ok_or(Why::Rule("not a container"))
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
        let blocks = &self.content.blocks;
        self.players
            .iter()
            .any(|(pose, ..)| Self::grows_into(blocks, pose, pos, [old, block]))
    }

    /// Tell the same for a single body and a cell with these blocks, the old one first.
    pub(crate) fn grows_into(
        blocks: &BlockRegistry,
        pose: &PlayerPose,
        pos: BlockPos,
        [old, block]: [BlockId; 2],
    ) -> bool {
        let body = pose.bounds();
        let touches = |block| {
            body.intersects(|at, out| {
                if at == pos {
                    blocks.collision_boxes(block, pos, out);
                }
            })
        };
        touches(block) && !touches(old)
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
                let Some(cell) = self.chunks.cell(pos) else {
                    return false;
                };
                let old = cell.occupant();
                let joined = self.content.blocks.joined(old, |side| {
                    let at = BlockPos(pos.0 + side.normal());
                    let placed = new(at).map(|(_, cell)| cell.block);
                    placed.or_else(|| self.chunks.block(at))
                });
                joined != old && self.overlaps_player(pos, joined, old)
            })
    }

    /// Work out what a cell becomes when a block goes into it, or why it has no room.
    fn fitted(&self, pos: BlockPos, block: BlockId) -> Result<CellState, Why> {
        let old = self.cell(pos)?;
        self.unhidden(pos)?;
        self.unclaimed(pos)?;
        let blocks = &self.content.blocks;
        if !blocks.makes_room(old) {
            return Err(Why::Rule("occupied cell"));
        }
        // A fence must not reach into a player beside it either.
        let block = blocks.joined(block, |side| {
            self.chunks.block(BlockPos(pos.0 + side.normal()))
        });
        // A pad occupies dry space on top of the water.
        let cell = blocks
            .placed(old, block)
            .ok_or("block does not suit the water in this cell")?;
        // A second copy would pay out the first one, which keeps all of its state.
        if cell == old {
            return Err(Why::Rule("the same block is already there"));
        }
        Ok(cell)
    }
}

impl Edits<'_, '_> {
    /// Let mining use the same definitions without exposing the resource wrapper.
    pub(crate) fn content(&self) -> &Content {
        &self.terrain.registry.0
    }

    /// Judge what a player may touch by the terrain as it is right now.
    pub(crate) fn reach(&self) -> Reach<'_> {
        Reach::builder()
            .chunks(&self.terrain.chunks)
            .content(self.content())
            .border(WorldBorder(self.rules.border))
            .land(&self.loader)
            .players(&self.players)
            .build()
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
        terrain.chunks.set_chest(pos, slots, &terrain.registry.0);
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
            self.reports.did(player, Feat::Preserve);
        }
        if cellar.is_some() {
            self.reports.did(player, Feat::Cellar);
        }
    }

    /// Drop what a player had no room for, see [`Reports::overflow`].
    pub(crate) fn overflow(&mut self, player: Entity, drop: DropSpawn) {
        let drops = &mut self.terrain.drops.writer;
        self.reports.overflow(drops, player, drop);
    }

    /// Drop what found no room at the feet of a player, see [`Reports::no_room`].
    pub(crate) fn no_room(
        &mut self,
        player: Entity,
        pose: &PlayerPose,
        rest: impl IntoIterator<Item = ItemStack>,
    ) {
        let drops = &mut self.terrain.drops.writer;
        self.reports.no_room(drops, player, pose, rest);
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

    /// Bring the crop in a cell or on top of it up to this hour, before an edit depends on
    /// it. The hourly job can be late for both kinds.
    pub(crate) fn catch_up(&mut self, pos: BlockPos) {
        let column = pos.column();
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

    /// Require that no furnace around a cell, or on top of it, still waits for a part of itself
    /// to load. Only then it is known which of its walls the last firing has cracked, and until
    /// then nobody takes any of them away or puts this block there. A walled kiln has not turned
    /// its load into anything before that either, so nobody moves a raw piece in there.
    pub(crate) fn settled(
        &self,
        pos: BlockPos,
        block: BlockId,
    ) -> Result<(), Why> {
        let FireContent { retort, dome, .. } = self.terrain.fires.blocks;
        let blocks = &self.content().blocks;
        // The upper half of a door takes the lower one along.
        let half = blocks.def(block).and_then(BlockDef::partner);
        let half = half.map_or(block, |half| half.block);
        let part = [block, half].into_iter().any(|it| {
            let kind = blocks.kind(it);
            retort.is_some_and(|def| def.matters(kind))
                || dome.is_some_and(|def| def.matters(kind))
        });
        let raw = |block: BlockId| {
            let def = self.content().blocks.def(block);
            def.is_some_and(|def| def.fires().is_some())
        };
        let above = BlockPos(pos.0 + IVec3::Y);
        let border = WorldBorder(self.rules.border);
        let chunks = &self.terrain.chunks;
        // Of a furnace that nobody sees, only the right block can be a part.
        let comes = |middle| {
            border.contains_block(middle) && self.loader.awaits(middle, chunks)
        };
        let bakes = |grate| match chunks.fire(grate) {
            Some(FireState::Retort(inside)) => inside.worn > 0.,
            _ => {
                let lost = self.terrain.fires.weathered.get(&grate);
                lost.is_some_and(|it| *it > 0.) || part && comes(grate)
            },
        };
        // A raw piece belongs to a kiln only if it stands inside, bare or covered like in a pit.
        let there = self.terrain.cell(pos);
        let held = raw(block) || there.is_some_and(|it| raw(it.occupant()));
        let fires = |hearth| {
            let mut walls = DomeDef::walls_around(hearth);
            let mut chamber = DomeDef::chamber_around(hearth);
            let inside = held && chamber.any(|at| at == pos);
            let built = hearth == pos || walls.any(|at| at == pos);
            match chunks.fire(hearth) {
                // Everything else around it may go, or nobody could make room for its load.
                Some(FireState::Dome(dome)) => {
                    dome.fired.is_some() && (inside || built)
                },
                _ => (inside || built && part) && comes(hearth),
            }
        };
        let grates = retort.map(|_| RetortDef::grates_around(pos));
        let mut grates = grates.into_iter().flatten().chain([above]);
        let hearths = dome.map(|_| DomeDef::hearths_around(pos));
        let mut hearths = hearths.into_iter().flatten();
        if grates.any(bakes) || hearths.any(fires) {
            return Err(Why::Rule("some parts of the furnace are not loaded"));
        }
        // Whatever stands on this one falls with it, up to a hearth or a piece in a kiln.
        let falls = self
            .terrain
            .block(above)
            .filter(|&it| blocks.def(it).is_some_and(BlockDef::stands));
        falls.map_or(Ok(()), |it| self.settled(above, it))
    }

    /// Open or close a block with both of its halves, whoever asks for it.
    ///
    /// The caller checks the reach, so animals can use the same entry as players.
    pub(crate) fn toggle(&mut self, pos: BlockPos) -> Result<(), Why> {
        let cell = self.reach().cell(pos)?;
        let blocks = &self.content().blocks;
        let mut cells = vec![(pos, cell)];
        self.reach().unhidden(pos)?;
        match self.terrain.half(pos, cell.occupant()) {
            Some(Half::Found(at, half)) => cells.push((at, half)),
            Some(_) => return Err(Why::Rule("the other half is missing")),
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
            self.reach()
                .overlaps_player(at, cell.occupant(), BlockId::AIR)
        }) {
            return Err(Why::Overlap);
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
            let nothing = ChestSlots::default();
            self.terrain.chunks.set_chest(pos, nothing, content);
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
        self.refill_from(pos, |at| self.terrain.block(at))
    }

    /// Find what fills a gap between the blocks that a larger edit is about to leave.
    pub(crate) fn refill_from(
        &self,
        pos: BlockPos,
        around: impl Fn(BlockPos) -> Option<BlockId>,
    ) -> BlockId {
        let blocks = &self.environment.simulation.model.blocks;
        let water = |offset: IVec3| {
            let block = around(BlockPos(pos.0 + offset))?;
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

    /// Choose how a block faces when a player puts it down here.
    ///
    /// It looks the way that the player does. A shaft and whatever sits on one go on from the
    /// side that was clicked, if there is a look for that, and a tap belongs to the barrel
    /// there. A gearbox and a freewheel turn their arrow away from that side. A ladder leans on
    /// the wall that was clicked if that can hold it, and a rope goes on as it hangs above.
    fn turned(
        &self,
        player: Entity,
        pos: BlockPos,
        block: BlockId,
        clicked: Face,
    ) -> Option<BlockId> {
        let blocks = &self.content().blocks;
        let (pose, ..) = self.players.get(player).ok()?;
        let ahead = blocks.faced(block, Facing::from_yaw(pose.yaw))?;
        let def = blocks.def(block)?;
        // Machines stand beside their shaft, and everything else lies along it or sits on its
        // end.
        let part = self.content().power.part(block).filter(|it| {
            let hub =
                matches!(it.kind, PartKind::Rotor(_) | PartKind::Wheel(_));
            (it.through || hub)
                && def.facing().map(Face::from) == Some(it.front)
        });
        // Builders work their way from the mill to the machines, so what gives its power to
        // the front looks onwards from there.
        let onwards = part.is_some_and(|it| it.kind.is_directed());
        let front = if onwards { clicked } else { clicked.opposite() };
        let along = Facing::ALL
            .into_iter()
            .find(|&side| Face::from(side) == front)
            .and_then(|side| blocks.faced(block, side));
        if let Some(upright) = def.upright() {
            return Some(along.unwrap_or(upright));
        }
        let tap = matches!(def.duct(), Some(Duct::Tap | Duct::OpenTap));
        if tap || part.is_some() {
            return Some(along.unwrap_or(ahead));
        }
        if def.back().is_none() {
            return Some(ahead);
        }
        let above = self.terrain.cell(BlockPos(pos.0 + IVec3::Y));
        let above = above.map(CellState::occupant).filter(|&above| {
            def.is_rope() && blocks.kind(above) == blocks.kind(block)
        });
        let mut looks = above.into_iter().chain(along);
        let held = looks
            .find(|&look| self.terrain.is_attached(pos, look) == Some(true));
        Some(held.unwrap_or(ahead))
    }

    /// Resolve the block from the predicted slot and charge it only after all checks.
    fn place(
        &mut self,
        player: Entity,
        request: PlaceBlock,
        inventory: &mut PlayerInventory,
    ) -> Result<(), Why> {
        let PlaceBlock {
            pos: named,
            face,
            slot,
            expected_item,
        } = request;
        let blocks = &self.content().blocks;
        // Unlike a hold, a placement may arrive after another selection.
        // A swap can also arrive first. Match only the clicked item, not its count or age.
        let (block, cost) = inventory
            .inventory
            .held(slot)
            .filter(|stack| Some(stack.item) == expected_item)
            .and_then(|stack| self.content().lays(stack))
            .ok_or("no block in placement slot")?;
        // Somebody else may have built the column higher since the click.
        let pos = blocks
            .landing(block, named, |at| self.terrain.cell(at))
            .ok_or("no room at the end of the column or the rope")?;
        // The end of a rope can be far below the part in the hand.
        let rope = blocks.def(block).is_some_and(BlockDef::is_rope);
        self.reach()
            .target(player, if rope { named } else { pos })?;
        let block = self
            .turned(player, pos, block, face)
            .ok_or("the block lacks this direction")?;
        // Water puts out a lamp.
        let fluid = |cell: CellState| blocks.is_fluid(cell.block);
        let block = if self.terrain.cell(pos).is_some_and(fluid) {
            self.terrain.fires.blocks.drenched(block)
        } else {
            block
        };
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
            self.settled(at, part)?;
            cells.push((at, self.reach().fitted(at, part)?));
        }
        // An upper half stands on the lower one, which comes with it.
        if cells.iter().any(|&(at, cell)| {
            at.0 != pos.0 + IVec3::Y
                && self.terrain.is_attached(at, cell.occupant()) != Some(true)
        }) {
            return Err(Why::Rule("attachment requires valid support"));
        }
        if cells.iter().any(|&(at, cell)| {
            self.reach()
                .overlaps_player(at, cell.occupant(), BlockId::AIR)
        }) {
            return Err(Why::Overlap);
        }
        if self.reach().fences_overlap(&cells) {
            return Err(Why::Rule(
                "a fence beside it would reach into a player",
            ));
        }
        // Even creative players have only one of these, or they would copy its contents.
        let contents = match slot {
            HeldSlot::Basket => inventory.inventory.unload(),
            HeldSlot::Hotbar(_) | HeldSlot::Offhand => None,
        };
        let mut laid = None;
        if contents.is_some() {
            tracing::debug!("{player} put a basket down at {pos:?}");
            inventory.queue_snapshot();
        } else {
            // No inventory mutation occurs between validation and this withdrawal.
            let spent = inventory.spend(slot, cost);
            laid = Some(spent.ok_or("empty placement hand")?);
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
        let anvil = def.and_then(BlockDef::anvil);
        if def.is_some_and(|def| def.timed().is_some()) {
            self.tend(pos);
        }
        self.sow(player, pos, block);
        if anvil >= Some(BlockDef::HARD_ANVIL) {
            self.reports.did(player, Feat::Anvil);
        }
        if let Some(laid) = laid {
            self.lay_mould(pos, &laid);
            self.terrain.lay_rope(pos, &laid);
        }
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
            self.reports.refuse(player, "planting", Some(pos), reason);
            return;
        };
        inventory.spend(slot, 1);
        tracing::debug!("{player} planted {} at {pos:?}", def.code);
        self.apply(pos, cell);
    }

    /// Turn the block that the caller has targeted into what the tool makes of it, and a wide
    /// tool also the blocks to its left and right.
    ///
    /// Whatever has changed is added to `done`, where a second tool of this tick comes too
    /// late.
    pub(crate) fn work(
        &mut self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
        done: &mut Vec<BlockPos>,
    ) {
        let content = self.content();
        let tool = |inventory: &PlayerInventory| {
            let held = inventory.inventory.held(slot)?;
            Some((held.usable_tool(&content.items)?, held.item))
        };
        let begun = tool(inventory);
        let worked = |at| {
            let above = CellState::above(at, |at| self.terrain.cell(at))?;
            let block = self.terrain.block(at)?;
            let into = content.blocks.worked(block, begun?.0, above)?;
            Some((above, CellState::from(into)))
        };
        let Some((_, into)) = worked(pos) else {
            let reason = "the tool or whatever stands above does not allow it";
            self.reports.refuse(player, "work", Some(pos), reason);
            return;
        };
        let mut cells = vec![(pos, into)];
        inventory.wear(slot, content);
        let sweep = begun.and_then(|(_, item)| {
            let tool = content.items.def(item)?.tool.as_ref()?;
            Some(i32::from(tool.sweep))
        });
        let facing =
            self.players.get(player).ok().map(|(pose, ..)| {
                Face::from(Facing::from_yaw(pose.yaw)).normal()
            });
        let across = facing.map_or(IVec3::X, |it| IVec3::new(it.z, 0, it.x));
        let steps = 1..=sweep.unwrap_or(1) / 2;
        for step in steps.flat_map(|step| [step, -step]) {
            // Each cell costs one use, and a broken tool ends the row.
            if tool(inventory) != begun {
                break;
            }
            let at = BlockPos(pos.0 + across * step);
            if done.contains(&at) || !self.reach().is_free(at) {
                continue;
            }
            let Some((above, into)) = worked(at) else {
                continue;
            };
            // Nobody means the ground below a wall that stands beside the row.
            let cover = content.blocks.def(content.blocks.standing(above));
            if cover.is_some_and(|def| def.solid) {
                continue;
            }
            inventory.wear(slot, content);
            cells.push((at, into));
        }
        tracing::debug!("{player} worked on {cells:?} with a tool");
        done.extend(cells.iter().map(|(at, _)| at));
        self.apply_all(&cells);
    }

    /// Reconcile placement predictions privately even when validation fails.
    pub fn receive(
        mut edits: Edits<'_, '_>,
        mut inventories: Query<'_, '_, &mut PlayerInventory>,
        mut requests: Requests<'_, '_, PlaceBlock>,
    ) {
        for Request {
            player, message, ..
        } in requests.read()
        {
            let Ok(mut inventory) = inventories.get_mut(player) else {
                continue;
            };
            if let Err(reason) = edits.place(player, *message, &mut inventory) {
                // Rejected placement predictions need a correction even without a sequence.
                inventory.queue_snapshot();
                let pos = Some(message.pos);
                edits.reports.refuse(player, "placement", pos, reason);
            }
        }
    }
}
