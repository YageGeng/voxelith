//! All blocks of a session under their IDs, and the rules that need more than one of them.
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};

use glam::{DVec3, IVec3};
use typed_builder::TypedBuilder;

use super::{
    Berry, BlockArt, BlockDef, BlockMining, BlockSupport, Climb, Colormap,
    ContentError, ItemId, ToolKind, WaterUse, def::Remap,
};
use crate::{
    Aabb, BlockId, BlockPos, CHUNK_SIZE, CellState, ChunkCells, ChunkPos,
    Conveyor, Face, Facing, LocalIndex, ShapeBox, Work,
};

/// Share only ID-based attachment data with generators, independent of textures and drops.
#[derive(Debug, TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct BlockAttachments {
    rules: Box<[Option<BlockSupport>]>,
    kinds: Box<[BlockId]>,
    floors: Box<[bool]>,
    ceilings: Box<[bool]>,
    /// What empties the container above it, and has no top that could carry anything else.
    hoppers: Box<[bool]>,
    containers: Box<[bool]>,
}

impl From<&BlockRegistry> for BlockAttachments {
    /// Compile the final ID order once, with one shared table for all hanging plants.
    fn from(registry: &BlockRegistry) -> Self {
        let defs = &registry.defs;
        let kinds = registry.iter().map(|(id, _)| registry.kind(id));
        let ceilings = defs.iter().map(|def| def.solid_face(Face::Down));
        let hopper = |def: &BlockDef| def.conveys() == Some(Conveyor::Hopper);
        Self::builder()
            .rules(defs.iter().map(|def| def.support.clone()).collect())
            .kinds(kinds.collect())
            .floors(defs.iter().map(BlockDef::supports).collect())
            .ceilings(ceilings.collect())
            .hoppers(defs.iter().map(hopper).collect())
            .containers(defs.iter().map(|it| it.container.is_some()).collect())
            .build()
    }
}

impl BlockAttachments {
    /// Check the same contract for generated, placed, inner and restored blocks.
    ///
    /// A wall is neither below nor above, see [`BlockRegistry::leans`].
    pub fn is_attached(
        &self,
        block: BlockId,
        below: CellState,
        above: Option<BlockId>,
    ) -> bool {
        let Some(rule) = self.rules.get(usize::from(block.0)) else {
            return false;
        };
        let is = |table: &[bool], id: BlockId| {
            table.get(usize::from(id.0)) == Some(&true)
        };
        match rule {
            None => true,
            // A hopper has to be right below whatever it empties.
            Some(BlockSupport::Below) => below.blocks().any(|id| {
                is(&self.floors, id)
                    || is(&self.hoppers, id) && is(&self.containers, block)
            }),
            // A stem in water stands on the stem inside the cell below.
            Some(BlockSupport::BelowAny(ids)) => {
                below.blocks().any(|id| ids.contains(&id))
            },
            // Each vine may hang from its own kind without a solid bottom face, and so may
            // a rope from one that faces another way.
            Some(BlockSupport::Above | BlockSupport::Hang) => above
                .is_some_and(|id| {
                    let kind = |id: BlockId| self.kinds.get(usize::from(id.0));
                    kind(id) == kind(block)
                        || self.ceilings.get(usize::from(id.0)) == Some(&true)
                }),
            Some(BlockSupport::Wall) => false,
            Some(BlockSupport::AboveAny(ids)) => above.is_some_and(|id| {
                ids.contains(&id)
                    || self.ceilings.get(usize::from(id.0)) == Some(&true)
            }),
            Some(BlockSupport::Stack) => below.blocks().any(|id| {
                id == block || self.floors.get(usize::from(id.0)) == Some(&true)
            }),
        }
    }
}

#[derive(Debug, Clone, TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct BlockRegistry {
    // The loader fills in links and drops once everything has an ID.
    pub(super) defs: Vec<BlockDef>,
    ids: HashMap<String, BlockId>,
    // Block ID negotiation must leave local colormap indices intact.
    colormaps: Vec<Colormap>,
    // The raw satiety of each item by ID, to add up what plants feed after every change.
    #[builder(default)]
    pub(super) satiety: Arc<[f32]>,
    // Deferred pairs and negotiated IDs must be final before a lookup is compiled.
    #[builder(default)]
    attachments: OnceLock<Arc<BlockAttachments>>,
}

impl BlockRegistry {
    /// The most parts of one rope that hang below each other.
    pub const LONGEST_ROPE: usize = 32;

    // Reserve one canonical code for the invisible block at ID zero.
    pub(super) const AIR: &str = "core:air";

    /// Resolve shipped packs independently of the executable's working directory.
    pub const BUNDLED_CONTENT: &str =
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/content");

    /// Yield definitions in negotiated ID order, including built-in air.
    pub fn iter(&self) -> impl Iterator<Item = (BlockId, &BlockDef)> {
        // Construction already checked that every index fits in a BlockId.
        (0..=u16::MAX).map(BlockId).zip(&self.defs)
    }

    /// Reserve ID zero and index the remaining definitions in the given order.
    pub(super) fn from_ordered(
        mut defs: Vec<BlockDef>,
        colormaps: Vec<Colormap>,
    ) -> Result<Self, ContentError> {
        defs.insert(
            0,
            BlockDef::builder()
                .code(Self::AIR.into())
                .no_item(true)
                .solid(false)
                // Air bypasses the pack's opaque cube default.
                .light_opacity(0)
                .mining(BlockMining::builder().hardness(-1.).build())
                .art(BlockArt::builder().textures(Default::default()).build())
                .build(),
        );
        let mut ids = HashMap::with_capacity(defs.len());
        for (index, def) in defs.iter().enumerate() {
            let id = u16::try_from(index).map_err(|source| {
                ContentError::InvalidRegistry(format!(
                    "block ID {index} exceeds u16 capacity: {source}"
                ))
            })?;
            if ids.insert(def.code.clone(), BlockId(id)).is_some() {
                return Err(ContentError::InvalidRegistry(format!(
                    "duplicate block {}",
                    def.code
                )));
            }
        }
        Ok(Self::builder()
            .defs(defs)
            .ids(ids)
            .colormaps(colormaps)
            .build())
    }

    /// Iterate in ID order when building a column's tint cache.
    pub fn colormaps(&self) -> &[Colormap] {
        &self.colormaps
    }

    /// Look up a fully qualified block code.
    pub fn id(&self, code: &str) -> Option<BlockId> {
        self.ids.get(code).copied()
    }

    /// Resolve a runtime ID, rejecting out-of-range values.
    pub fn def(&self, id: BlockId) -> Option<&BlockDef> {
        self.defs.get(usize::from(id.0))
    }

    /// Finish a definition whose references had to wait for other IDs.
    pub(super) fn def_mut(&mut self, id: BlockId) -> &mut BlockDef {
        self.defs
            .get_mut(usize::from(id.0))
            .expect("registered block")
    }

    /// Find the berry of a bush in either of its forms.
    pub fn berry(&self, id: BlockId) -> Option<&Berry> {
        self.def(id)?.berry()
    }

    /// Recognize a cutting or a filled bin, whose time left the players want to know.
    pub fn is_timed(&self, id: BlockId) -> bool {
        self.def(id).is_some_and(|def| {
            def.becomes.is_some()
                || def.regrows().is_some_and(|it| it.is_cutting())
        })
    }

    /// Expose the compact immutable lookup without keeping the full registry alive.
    pub fn attachments(&self) -> &Arc<BlockAttachments> {
        self.attachments.get_or_init(|| Arc::new(self.into()))
    }

    /// Delegate live checks to the same ID table as world generation.
    pub fn is_attached(
        &self,
        block: BlockId,
        below: CellState,
        above: Option<BlockId>,
    ) -> bool {
        self.attachments().is_attached(block, below, above)
    }

    /// Check for a liquid, which flows around the blocks made for it.
    pub fn is_fluid(&self, id: BlockId) -> bool {
        self.def(id).is_some_and(|def| def.fluid)
    }

    /// Look up a block as it is while it is shut.
    ///
    /// Only the look that holds the air counts as shut. A gate has none, so it stays as it is.
    pub fn shut(&self, id: BlockId) -> Option<&BlockDef> {
        let def = self.def(id)?;
        // Rooms ask this about every cell of their air, and hardly any block is porous.
        if !def.porous {
            return Some(def);
        }
        let other = def.toggles().and_then(|id| self.def(id));
        Some(other.filter(|other| !other.porous).unwrap_or(def))
    }

    /// Name the first look of a block, which stands for all of them.
    pub fn kind(&self, id: BlockId) -> BlockId {
        let state = self.def(id).and_then(|def| def.state.as_ref());
        let first = state.and_then(|state| state.looks.first());
        first.copied().unwrap_or(id)
    }

    /// Check whether a block can lean on this one, which stands on the side that it faces.
    pub fn leans(&self, block: BlockId, behind: BlockId) -> bool {
        let side = self.def(block).and_then(BlockDef::back);
        side.zip(self.def(behind))
            .is_some_and(|(side, wall)| wall.solid_face(side.opposite()))
    }

    /// Tell how bodies climb in a cell, on dry land as well as in water.
    pub fn climb(&self, cell: CellState) -> Option<Climb> {
        let def = self.def(cell.occupant()).filter(|def| def.climbable)?;
        Some(if def.back().is_some() {
            Climb::Line
        } else {
            Climb::Frame
        })
    }

    /// Check whether whatever a player aims at in a cell gives way to a new block.
    pub fn makes_room(&self, cell: CellState) -> bool {
        let current = self.target(cell);
        current == BlockId::AIR
            || self
                .def(current)
                .is_some_and(|def| def.fluid || def.replaceable)
    }

    /// Find the cell that a block goes into when a player puts it down in this one.
    ///
    /// A block that stacks goes on top of the whole column, whichever part of it the
    /// player names, and a rope below its last part. Nothing is returned if there is no
    /// room, or if the rope would get too long.
    pub fn landing(
        &self,
        block: BlockId,
        pos: BlockPos,
        cell: impl Fn(BlockPos) -> Option<CellState>,
    ) -> Option<BlockPos> {
        let def = self.def(block)?;
        // Ice hides the part inside from the player, but the column goes on through it.
        let same =
            |cell: CellState| self.kind(cell.occupant()) == self.kind(block);
        let mut end = pos;
        let named = self.kind(self.target(cell(pos)?)) == self.kind(block);
        if named && (def.stacks() || def.is_rope()) {
            let step = if def.stacks() { 1 } else { -1 };
            // No cell is loaded beyond the world, so the search ends there at the latest.
            while same(cell(end)?) {
                end.0.y += step;
            }
        }
        // The new part can also join two ropes, which count together.
        let long = def.is_rope() && {
            let parts = |step: i32| {
                (1..)
                    .map(move |i| BlockPos(end.0 + IVec3::Y * step * i))
                    .take_while(|&pos| cell(pos).is_some_and(same))
                    .take(Self::LONGEST_ROPE)
                    .count()
            };
            parts(1) + parts(-1) >= Self::LONGEST_ROPE
        };
        let fits = end == pos || self.makes_room(cell(end)?);
        (fits && !long).then_some(end)
    }

    /// Check whether rain stops at a block, for fires as well as for the drops on screen.
    pub fn stops_rain(&self, id: BlockId) -> bool {
        // Most cells under the sky are air, which needs no lookup.
        id != BlockId::AIR && self.def(id).is_none_or(BlockDef::stops_rain)
    }

    /// Check whether two blocks keep the rain and the air out alike, and are as good for a
    /// kiln. Nothing below or behind them notices when one takes the place of the other.
    pub fn shelters_alike(&self, one: BlockId, other: BlockId) -> bool {
        let shelter = |id| {
            let def = self.shut(id)?;
            let sealed = Face::ALL.map(|face| def.seals(face));
            Some((self.stops_rain(id), sealed, def.cellar_wall))
        };
        shelter(one) == shelter(other)
    }

    /// Check whether two blocks look alike to the air of a room and to the light that falls into
    /// it. A crop that grows a little taller changes nothing there.
    pub fn airs_alike(&self, one: BlockId, other: BlockId) -> bool {
        one == other
            || self
                .shut(one)
                .zip(self.shut(other))
                .is_some_and(|(one, other)| one.airs_like(other))
    }

    /// Choose the look of a block that a player puts down while facing this way.
    pub fn faced(&self, block: BlockId, facing: Facing) -> Option<BlockId> {
        let def = self.def(block)?;
        match &def.state {
            Some(state) if state.facing.is_some() => {
                state.looks.get(facing as usize).copied()
            },
            _ => Some(block),
        }
    }

    /// Choose the look of a fence that joins the right neighbours.
    ///
    /// Any other block stays as it is, and so does a side without a known neighbour.
    pub fn joined<'a>(
        &'a self,
        block: BlockId,
        neighbor: impl Fn(Face) -> Option<BlockId>,
    ) -> BlockId {
        let state = |def: &'a BlockDef| def.state.as_ref();
        let gutter = self.def(block).is_some_and(|def| def.duct().is_some());
        let own = self.def(block).and_then(state);
        let Some(own) = own.filter(|own| own.facing.is_none()) else {
            return block;
        };
        let Some(now) = own.looks.iter().position(|&look| look == block) else {
            return block;
        };
        let mask = Facing::ALL.into_iter().fold(0, |mask, facing| {
            let bit = 1 << facing as usize;
            let side = Face::from(facing);
            let joins = match neighbor(side).and_then(|id| self.def(id)) {
                Some(next) => {
                    // A fence leans on a wall, and a channel opens into the water. A gutter
                    // takes it from there and out of a channel.
                    state(next).is_some_and(|it| it.connects == own.connects)
                        || if gutter {
                            next.fluid || next.flow().is_some()
                        } else if own.flow.is_some() {
                            next.fluid
                        } else {
                            next.solid_face(side.opposite())
                        }
                },
                None => now & bit != 0,
            };
            if joins { mask | bit } else { mask }
        });
        own.looks.get(mask).copied().unwrap_or(block)
    }

    /// Tell how fast the ground lets a player walk whose feet are here, by the same rule on both
    /// ends. A jump goes on as fast as the ground below it.
    pub fn footing(
        &self,
        feet: DVec3,
        block: impl Fn(BlockPos) -> Option<BlockId>,
    ) -> f64 {
        /// Feet stand just above the ground, and jumps are not higher than the other two.
        const BELOW: [f64; 3] = [0.1, 1., 2.];
        let ground = BELOW.into_iter().find_map(|down| {
            let def =
                self.def(block(BlockPos::from(feet - DVec3::Y * down))?)?;
            def.solid.then_some(def.pace)
        });
        ground.map_or(1., Into::into)
    }

    /// Check whether anything above a cell keeps the rain off it.
    ///
    /// A layer that is not loaded counts as a roof, so nothing gets wet unseen.
    pub fn is_sheltered<'a>(
        &self,
        pos: BlockPos,
        layer: impl Fn(ChunkPos) -> Option<&'a ChunkCells>,
    ) -> bool {
        let base = pos.chunk();
        let (x, y, z) = pos.local().xyz();
        ChunkPos::column_layers(base.column())
            .filter(|chunk| chunk.0.y >= base.0.y)
            .any(|chunk| {
                let Some(cells) = layer(chunk) else {
                    return true;
                };
                let start = if chunk == base { y + 1 } else { 0 };
                (start..CHUNK_SIZE as u8).any(|height| {
                    self.stops_rain(cells.get(LocalIndex::new(x, height, z)))
                })
            })
    }

    /// Tell how a player works on a blank. Every other block has no craft.
    pub fn work(&self, id: BlockId) -> Option<Work> {
        self.def(id)?.work()
    }

    /// Check whether the block of a cell may surround the thing inside.
    ///
    /// Water takes only the blocks made for it. Snow and ice also cover the plants of
    /// the land, but a slab or a chest would be locked away in them. A kiln is there for
    /// raw pottery, and a pot for small plants.
    pub fn encloses(&self, cell: CellState) -> bool {
        let Some(inner) = cell.inner else {
            return true;
        };
        self.def(cell.block).zip(self.def(inner)).is_some_and(
            |(outer, inner)| {
                if outer.is_kiln() {
                    return inner.fires_in_pit().is_some();
                }
                if outer.soil().is_some() {
                    return inner.is_potted();
                }
                let fits = inner.water != WaterUse::Displaces;
                if outer.fluid {
                    fits
                } else {
                    outer.buries
                        && (fits || inner.buriable())
                        && !inner.solid
                        && inner.container.is_none()
                }
            },
        )
    }

    /// Put a block into a cell, inside its water or in place of everything.
    ///
    /// Returns nothing for a plant that would leave its water or drown.
    pub fn placed(&self, old: CellState, block: BlockId) -> Option<CellState> {
        let def = self.def(block)?;
        match (self.is_fluid(old.block), def.water) {
            (false, WaterUse::Needs) => None,
            (true, WaterUse::Displaces) if def.support.is_some() => None,
            (true, WaterUse::Holds | WaterUse::Needs) => Some(CellState {
                block: old.block,
                inner: Some(block),
            }),
            _ => Some(block.into()),
        }
    }

    /// Put a plant into the soil of an empty pot.
    pub fn planted(&self, pot: CellState, plant: BlockId) -> Option<CellState> {
        self.def(pot.block)?.soil()?;
        let cell = CellState {
            inner: Some(plant),
            ..pot
        };
        (pot.inner.is_none() && self.encloses(cell)).then_some(cell)
    }

    /// Tell what a tool makes of a block, for the server and for the crosshair alike.
    ///
    /// Ground cover may fall off the new block. Anything else that could not stay on it
    /// forbids the work.
    pub fn worked(
        &self,
        block: BlockId,
        tool: ToolKind,
        above: CellState,
    ) -> Option<BlockId> {
        let worked = self.def(block)?.worked();
        let &(_, into) = worked.iter().find(|(kind, _)| *kind == tool)?;
        let top = self.standing(above);
        let def = self.def(top)?;
        let stays = !def.stands() || self.is_attached(top, into.into(), None);
        (stays || def.replaceable).then_some(into)
    }

    /// Name what a player aims at: the thing in the water, or else the block itself.
    pub fn target(&self, cell: CellState) -> BlockId {
        if self.is_fluid(cell.block) {
            cell.occupant()
        } else {
            cell.block
        }
    }

    /// Name the part of a cell that needs support: a kiln or a pot as a whole, or else
    /// whatever stands inside snow, water and ice.
    pub fn standing(&self, cell: CellState) -> BlockId {
        let holds = |def: &BlockDef| def.is_kiln() || def.soil().is_some();
        if self.def(cell.block).is_some_and(holds) {
            cell.block
        } else {
            cell.occupant()
        }
    }

    /// Append only solid geometry so callers can reuse their scratch buffer.
    pub fn collision_boxes(
        &self,
        cell: impl Into<CellState>,
        pos: BlockPos,
        out: &mut Vec<Aabb>,
    ) {
        let defs = cell.into().blocks().filter_map(|id| self.def(id));
        for def in defs.filter(|def| def.solid) {
            // No foot gets caught in the groove of a channel, whatever that looks like.
            if def.flow().is_some() {
                out.push(ShapeBox::FULL.to_aabb(pos));
                continue;
            }
            // Decorative flames must never support a player.
            out.extend(
                def.shape.collision_boxes().map(|part| part.to_aabb(pos)),
            );
        }
    }

    /// Return the ID table for a server welcome message.
    pub fn codes(&self) -> Vec<String> {
        self.defs.iter().map(|def| def.code.clone()).collect()
    }

    /// Pick the server's blocks in its order, reporting all unavailable codes together.
    ///
    /// The definitions still hold the IDs of this registry until somebody translates them.
    pub(super) fn select(
        &self,
        server_codes: &[String],
    ) -> Result<Self, ContentError> {
        let mut defs = Vec::new();
        let mut missing = Vec::new();
        for (index, code) in server_codes.iter().enumerate() {
            match self.id(code).and_then(|id| self.def(id)) {
                Some(def) if index != 0 => defs.push(def.clone()),
                Some(_) => {},
                None => missing.push(code.clone()),
            }
        }
        if !missing.is_empty() {
            return Err(ContentError::MissingBlocks(missing));
        }
        if server_codes.first().map(String::as_str) != Some(Self::AIR) {
            return Err(ContentError::InvalidRegistry(
                "ID zero must be core:air".into(),
            ));
        }
        // Local colormap indices stay valid.
        Self::from_ordered(defs, self.colormaps.clone())
    }

    /// Translate every ID in the definitions that came from another registry, and add up
    /// what they feed anew, because plants may have lost their fruit or their stub.
    pub(super) fn remap(
        &mut self,
        from: &Self,
        item: impl Fn(ItemId) -> Option<ItemId>,
        satiety: Arc<[f32]>,
    ) {
        let ids = Remap {
            block: &|id| self.ids.get(&from.def(id)?.code).copied(),
            item: &item,
        };
        for def in &mut self.defs {
            def.remap(&ids);
        }
        self.link_food(satiety);
    }

    /// Count all registered IDs, including air.
    pub fn len(&self) -> usize {
        self.defs.len()
    }

    /// Check whether the registry has any definitions.
    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }
}
