use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use glam::Vec3Swizzles;
use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    Berry, BlockModel, BlockTint, Climate, Colormap, ColormapId, ContentError,
    DropEntry, ItemGrip, Particles, TextureRef, ToolKind,
};
use crate::{
    Aabb, BlockId, BlockPos, BlockShape, CHUNK_SIZE, CellState, ChunkCells,
    ChunkPos, Face, Facing, LocalIndex, SplitMix64, Work,
};

/// Separate face visibility from collision and fluid behavior.
#[derive(Deserialize, Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum RenderLayer {
    #[default]
    Opaque,
    Cutout,
    // Cards that show both sides. Plants and full blocks with models get this layer.
    #[serde(skip)]
    Foliage,
    Translucent,
    // Only the fluid flag selects this layer.
    #[serde(skip)]
    Fluid,
}

impl RenderLayer {
    /// Select the translucent atlas independently of each layer's blend mode.
    pub const fn uses_translucent_atlas(self) -> bool {
        matches!(self, Self::Fluid | Self::Translucent)
    }

    /// Visit every possible mesh slot when retiring a chunk.
    pub const ALL: [Self; 5] = [
        Self::Opaque,
        Self::Cutout,
        Self::Foliage,
        Self::Translucent,
        Self::Fluid,
    ];
}

/// How a block gets along with water in its own cell.
#[derive(Deserialize, Copy, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum WaterUse {
    /// Push the water out. A block that needs support stays on dry land instead.
    #[default]
    #[serde(skip)]
    Displaces,
    /// Stand on dry land as well as inside water.
    Holds,
    /// Live inside water only.
    Needs,
}

/// What a block stores, in full rows of slots.
#[derive(Deserialize, Copy, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Container {
    pub slots: u8,
    /// Multiplies the speed at which the food inside spoils.
    #[serde(default = "Container::default_spoilage")]
    pub spoilage: f32,
}

impl Container {
    /// The most slots that a block may have to be carried on the back.
    pub const CARRIED_SLOTS: usize = 12;
    /// The longest row that fits on the screen.
    const COLUMNS: u8 = 9;

    /// Spoil food as fast as in a bag.
    fn default_spoilage() -> f32 {
        1.
    }

    /// Lay the slots out in three rows, or in two if three do not come out even.
    pub fn rows(self) -> u8 {
        if self.slots.is_multiple_of(3) { 3 } else { 2 }
    }

    /// Count the slots in each of these rows.
    pub fn columns(self) -> u8 {
        self.slots / self.rows()
    }

    /// Check for full rows that fit on the screen.
    pub(super) fn has_full_rows(self) -> bool {
        self.slots.is_multiple_of(self.rows())
            && (1..=Self::COLUMNS).contains(&self.columns())
    }
}

/// The other half of a block that takes two cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Partner {
    pub block: BlockId,
    /// The side on which the other half stands.
    pub side: Face,
}

/// How a stub turns into the plant again, or a cutting into a bush.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Regrowth {
    pub into: BlockId,
    /// The shortest and the longest time that it takes.
    pub days: [f32; 2],
    /// What is left of a cutting in the wrong climate. A stub grows anywhere.
    pub withers_into: Option<BlockId>,
}

impl Regrowth {
    /// Settle the time of one plant by where and when it was cut or planted, in world
    /// hours.
    ///
    /// Neighbours of the same hour therefore grow one after another.
    #[expect(
        clippy::cast_sign_loss,
        reason = "only the bits of a position enter its hash"
    )]
    pub fn due(&self, pos: BlockPos, cut: u32) -> f64 {
        let [x, y, z] = pos.0.to_array().map(|axis| u64::from(axis as u32));
        let place = SplitMix64(x | z << 32).draw();
        let draw = SplitMix64(place ^ (y | u64::from(cut) << 32)).draw();
        let fraction = f64::from((draw >> 32) as u32) / f64::from(u32::MAX);
        let [min, max] = self.days.map(f64::from);
        f64::from(cut) + (min + (max - min) * fraction) * 24.
    }

    /// Judge a place by its annual means, which alone decide what becomes of a cutting.
    pub fn climate(
        &self,
        blocks: &BlockRegistry,
        temperature: f32,
        rain: f32,
    ) -> Climate {
        let bush = self.withers_into.and_then(|_| blocks.def(self.into));
        bush.and_then(|bush| bush.berry.as_ref())
            .map_or(Climate::Suitable, |berry| {
                berry.habitat.judge(temperature, rain)
            })
    }

    /// Tell a cutting, which can wither, from the stub of a plant.
    pub fn is_cutting(&self) -> bool {
        self.withers_into.is_some()
    }

    /// Name what stands here once the time is up.
    pub fn outcome(&self, climate: Climate) -> BlockId {
        match self.withers_into {
            Some(dead) if climate != Climate::Suitable => dead,
            _ => self.into,
        }
    }
}

/// Resolve artwork before publishing the face mask to mesh workers.
#[derive(Clone, Debug)]
pub struct BlockOverlay {
    pub faces: [bool; 6],
    pub texture: PathBuf,
    pub tint: bool,
}

/// A block's required neighbor, expressed in the current registry's ID space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockSupport {
    /// Rest on a solid block with a complete top face.
    Below,
    /// Rest on one of these blocks regardless of its geometry.
    BelowAny(Box<[BlockId]>),
    /// Hang from a solid bottom face or another block of the same kind.
    Above,
    /// Rest on a complete top face or on another block of the same kind.
    Stack,
}

#[derive(Debug, Clone, TypedBuilder)]
pub struct BlockDef {
    pub code: String,
    pub solid: bool,
    // Mining and drops use the same runtime IDs as the rest of the pack.
    #[builder(default = 1.0)]
    pub hardness: f32,
    #[builder(default)]
    pub tool: Option<ToolKind>,
    #[builder(default)]
    pub tier: u8,
    #[builder(default)]
    pub drops: Vec<DropEntry>,
    // Air uses the same geometry defaults but never emits collision boxes.
    #[builder(default)]
    pub shape: BlockShape,
    #[builder(default)]
    pub replaceable: bool,
    /// Built-in air has no mesh layer regardless of this default.
    #[builder(default)]
    pub render: RenderLayer,
    #[builder(default)]
    pub fluid: bool,
    #[builder(default)]
    pub water: WaterUse,
    /// Whether the cards of a plant move with the current.
    #[builder(default)]
    pub sways: bool,
    /// Resolved skylight attenuation, independent of collision.
    pub light_opacity: u8,
    // Only placed-block properties survive item registration.
    #[builder(default)]
    pub light_emission: u8,
    /// Omission leaves the block independent of both vertical neighbors.
    #[builder(default)]
    pub support: Option<BlockSupport>,
    /// The other half, without which this one cannot stay.
    #[builder(default)]
    pub partner: Option<Partner>,
    /// The code of the block that this one is only another look of.
    #[builder(default)]
    pub look_of: Option<String>,
    /// Every look from the same file: one per [`Facing`], or one per set of joined sides
    /// as a mask with a bit per facing.
    #[builder(default)]
    pub looks: Arc<[BlockId]>,
    /// Where this block faces, if players can turn it.
    #[builder(default)]
    pub facing: Option<Facing>,
    /// Blocks of the same group reach out to each other.
    #[builder(default)]
    pub connects: Option<Arc<str>>,
    /// What a right click turns this block into, and back again.
    #[builder(default)]
    pub toggles: Option<BlockId>,
    /// Whether air and rain get through, whatever the shape looks like.
    #[builder(default)]
    pub porous: bool,
    /// Bodies inside this block hold on to it instead of falling.
    #[builder(default)]
    pub climbable: bool,
    /// Players can sleep on either half of this block and return to it after death.
    #[builder(default)]
    pub bed: bool,
    /// Players can write on the front of this block, which always has a facing.
    #[builder(default)]
    pub sign: bool,
    /// How well the block keeps the warmth in, from zero to one.
    #[builder(default)]
    pub insulation: f32,
    /// The stub that stays when a player breaks either half of this plant.
    #[builder(default)]
    pub cut_into: Option<BlockId>,
    /// What this stub or cutting becomes after a few days with room above it.
    #[builder(default)]
    pub regrows: Option<Regrowth>,
    /// The fruit of this bush, whether it is ripe or not.
    #[builder(default)]
    pub berry: Option<Berry>,
    /// The satiety of everything raw that this plant yields on average, with its fruit
    /// in season and the root under its stub.
    #[builder(default)]
    pub food: f32,
    /// Store items and show them on a right click.
    #[builder(default)]
    pub container: Option<Container>,
    /// A player can take this container onto the back with everything in it.
    #[builder(default)]
    pub carried: bool,
    /// The height in pixels of the soil in which a plant may stand.
    #[builder(default)]
    pub soil: Option<u8>,
    /// Whether this block closes over the plants in its cell, as snow and ice do.
    #[builder(default)]
    pub buries: bool,
    /// Whether this plant can stand in a pot.
    #[builder(default)]
    pub potted: bool,
    /// The craft that gives this blank its shape, voxel by voxel.
    #[builder(default)]
    pub work: Option<Work>,
    /// What a kiln makes of this raw piece.
    #[builder(default)]
    pub fires_into: Option<BlockId>,
    /// What a click with each kind of tool makes of this block.
    #[builder(default)]
    pub worked: Box<[(ToolKind, BlockId)]>,
    /// Covers a raw piece, which stays in the same cell until it is fired.
    #[builder(default)]
    pub kiln: bool,
    #[builder(default)]
    pub no_item: bool,
    /// The inventory icon may differ from the held, dropped and placed geometry.
    #[builder(default)]
    pub item_texture: Option<PathBuf>,
    /// The block item inherits its grip when the block prefix is registered.
    #[builder(default)]
    pub grip: ItemGrip,
    /// Rotate horizontal UVs by a position-dependent quarter turn count.
    #[builder(default)]
    pub random_rotation: bool,
    #[builder(default)]
    pub overlay: Option<BlockOverlay>,
    /// Absolute paths in Face::ALL order, empty for built-in air.
    pub textures: [TextureRef; 6],
    /// One override per retained box, including the implicit cube.
    #[builder(default = Box::new([None]))]
    pub part_textures: Box<[Option<TextureRef>]>,
    /// How far the artwork of each box is turned along with it.
    #[builder(default = Box::new([Facing::North]))]
    pub part_facings: Box<[Facing]>,
    /// Interchangeable forms of a plant or leaves, or decoration on another block.
    /// One of them appears at each position.
    #[builder(default)]
    pub models: Arc<[BlockModel]>,
    /// The topmost link of a stem shows these in place of `models`, one for one.
    #[builder(default)]
    pub tips: Arc<[BlockModel]>,
    /// Preserve the original texture colors for air and blocks without tint.
    #[builder(default)]
    pub tint: Option<BlockTint>,
    /// The colors of the haze that surrounds eyes inside this fluid.
    #[builder(default)]
    pub fog: Option<ColormapId>,
    /// What rises from a burning block, painted in this order.
    #[builder(default)]
    pub particles: Vec<Particles>,
}

impl BlockDef {
    /// The item tag of plants for pots.
    pub(super) const POTTED: &str = "potted";
    /// The light opacity of a block that lets nothing through.
    pub const OPAQUE: u8 = 15;

    /// Name the block whose item and text this one shares, which is usually itself.
    pub fn family(&self) -> &str {
        self.look_of.as_deref().unwrap_or(&self.code)
    }

    /// Name the other half if it stands on this side.
    pub fn half(&self, side: Face) -> Option<BlockId> {
        let partner = self.partner.filter(|half| half.side == side)?;
        Some(partner.block)
    }

    /// Check for a full block that stays where it is and keeps nothing else with it.
    pub(super) fn is_plain(&self) -> bool {
        self.solid
            && self.shape.is_full()
            && self.support.is_none()
            && self.partner.is_none()
            && self.facing.is_none()
            && self.toggles.is_none()
            && self.container.is_none()
            && self.soil.is_none()
            && self.work.is_none()
    }

    /// Check whether rain stops at this block instead of reaching the cell below.
    fn stops_rain(&self) -> bool {
        !self.porous && (self.solid || self.light_opacity != 0)
    }

    /// Check whether this block keeps the air from passing through one of its sides.
    pub fn seals(&self, face: Face) -> bool {
        self.fluid || !self.porous && self.solid_face(face)
    }

    /// List the sides that let no light through, as a mask in the order of [`Face::ALL`].
    ///
    /// Transmissive cubes, which include air, only weaken the light.
    pub fn dark_faces(&self) -> u8 {
        if self.shape.is_full() && self.light_opacity < Self::OPAQUE {
            0
        } else {
            self.shape.covered_faces()
        }
    }

    /// Check whether light passes one side of this block at full strength.
    pub fn passes_light(&self, face: Face) -> bool {
        self.light_opacity == 0 && self.dark_faces() & (1 << face as u8) == 0
    }

    /// Snow can bury ground-attached ground cover and lower halves.
    pub fn buriable(&self) -> bool {
        // Bushes, mushrooms, lily pads and hanging plants stay exposed. Only an
        // upper half has no models, even if negotiation omits its lower half.
        matches!(
            self.shape,
            BlockShape::Plant {
                floating: false,
                ..
            }
        ) && self.replaceable
            && matches!(
                self.support,
                Some(BlockSupport::Below | BlockSupport::BelowAny(_))
            )
            && !self.models.is_empty()
    }

    /// Both attachment directions require full coverage on the touching face.
    fn solid_face(&self, face: Face) -> bool {
        self.solid && self.shape.covered_faces() & (1 << face as u8) != 0
    }

    /// Recognize a block that needs something above it.
    pub fn hangs(&self) -> bool {
        matches!(self.support, Some(BlockSupport::Above))
    }

    /// Check whether this block falls once the ground below it is gone.
    pub fn stands(&self) -> bool {
        self.support.is_some() && !self.hangs()
    }

    /// Recognize a block that players pile up into columns.
    pub fn stacks(&self) -> bool {
        matches!(self.support, Some(BlockSupport::Stack))
    }

    /// Ordinary ground attachments also exclude fluids.
    pub fn supports(&self) -> bool {
        !self.fluid && self.solid_face(Face::Up)
    }
}

/// Share only ID-based attachment data with generators, independent of textures and drops.
#[derive(Debug)]
pub struct BlockAttachments {
    rules: Box<[Option<BlockSupport>]>,
    floors: Box<[bool]>,
    ceilings: Box<[bool]>,
}

impl From<&BlockRegistry> for BlockAttachments {
    /// Compile the final ID order once, with one shared table for all hanging plants.
    fn from(registry: &BlockRegistry) -> Self {
        let defs = &registry.defs;
        Self {
            rules: defs.iter().map(|def| def.support.clone()).collect(),
            floors: defs.iter().map(BlockDef::supports).collect(),
            ceilings: defs
                .iter()
                .map(|def| def.solid_face(Face::Down))
                .collect(),
        }
    }
}

impl BlockAttachments {
    /// Check the same contract for generated, placed, inner and restored blocks.
    pub fn is_attached(
        &self,
        block: BlockId,
        below: CellState,
        above: Option<BlockId>,
    ) -> bool {
        let Some(rule) = self.rules.get(usize::from(block.0)) else {
            return false;
        };
        match rule {
            None => true,
            Some(BlockSupport::Below) => below
                .blocks()
                .any(|id| self.floors.get(usize::from(id.0)) == Some(&true)),
            // A stem in water stands on the stem inside the cell below.
            Some(BlockSupport::BelowAny(ids)) => {
                below.blocks().any(|id| ids.contains(&id))
            },
            // Each vine may hang from its own kind without a solid bottom face.
            Some(BlockSupport::Above) => above.is_some_and(|id| {
                id == block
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
    // Content remaps drop IDs together with the negotiated item registry.
    pub(super) defs: Vec<BlockDef>,
    ids: HashMap<String, BlockId>,
    // Block ID negotiation must leave local colormap indices intact.
    colormaps: Vec<Colormap>,
    // Deferred pairs and negotiated IDs must be final before a lookup is compiled.
    #[builder(default)]
    attachments: OnceLock<Arc<BlockAttachments>>,
}

impl BlockRegistry {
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
                .hardness(-1.)
                .solid(false)
                // Air bypasses the pack's opaque cube default.
                .light_opacity(0)
                .textures(Default::default())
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
        self.def(id)?.berry.as_ref()
    }

    /// Recognize a cutting, whose time left the players want to know.
    pub fn is_cutting(&self, id: BlockId) -> bool {
        let growth = self.def(id).and_then(|def| def.regrows);
        growth.is_some_and(|growth| growth.is_cutting())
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

    /// Check for a block that bodies can climb.
    pub fn is_climbable(&self, id: BlockId) -> bool {
        self.def(id).is_some_and(|def| def.climbable)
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
    /// player names. Nothing is returned if the column has no room above it.
    pub fn landing(
        &self,
        block: BlockId,
        pos: BlockPos,
        cell: impl Fn(BlockPos) -> Option<CellState>,
    ) -> Option<BlockPos> {
        if !self.def(block)?.stacks() || self.target(cell(pos)?) != block {
            return Some(pos);
        }
        let mut top = pos;
        // No cell is loaded above the world, so the search ends there at the latest.
        while self.target(cell(top)?) == block {
            top.0.y += 1;
        }
        self.makes_room(cell(top)?).then_some(top)
    }

    /// Check whether rain stops at a block, for fires as well as for the drops on screen.
    pub fn stops_rain(&self, id: BlockId) -> bool {
        // Most cells under the sky are air, which needs no lookup.
        id != BlockId::AIR && self.def(id).is_none_or(BlockDef::stops_rain)
    }

    /// Choose the look of a block that a player puts down while facing this way.
    pub fn faced(&self, block: BlockId, facing: Facing) -> Option<BlockId> {
        let def = self.def(block)?;
        if def.facing.is_none() {
            return Some(block);
        }
        def.looks.get(facing as usize).copied()
    }

    /// Choose the look of a fence that joins the right neighbours.
    ///
    /// Any other block stays as it is, and so does a side without a known neighbour.
    pub fn joined(
        &self,
        block: BlockId,
        neighbor: impl Fn(Face) -> Option<BlockId>,
    ) -> BlockId {
        let Some(def) = self.def(block).filter(|def| def.facing.is_none())
        else {
            return block;
        };
        let Some(now) = def.looks.iter().position(|&look| look == block) else {
            return block;
        };
        let mask = Facing::ALL.into_iter().fold(0, |mask, facing| {
            let bit = 1 << facing as usize;
            let side = Face::from(facing);
            let joins = match neighbor(side).and_then(|id| self.def(id)) {
                Some(next) => {
                    next.connects == def.connects
                        || next.solid_face(side.opposite())
                },
                None => now & bit != 0,
            };
            if joins { mask | bit } else { mask }
        });
        def.looks.get(mask).copied().unwrap_or(block)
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
        ChunkPos::column_layers(base.0.xz())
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
        self.def(id)?.work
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
                if outer.kiln {
                    return inner.fires_into.is_some();
                }
                if outer.soil.is_some() {
                    return inner.potted;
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
        self.def(pot.block)?.soil?;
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
        let worked = &self.def(block)?.worked;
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
        let holds = |def: &BlockDef| def.kiln || def.soil.is_some();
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

    /// Keep only the server's blocks, reporting all unavailable codes together.
    pub fn reordered(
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
        // Keep local colormap indices, but translate all block references to wire IDs.
        let mut registry = Self::from_ordered(defs, self.colormaps.clone())?;
        let remap = |id| registry.ids.get(&self.def(id)?.code).copied();
        for def in &mut registry.defs {
            // Partial registries must never point at an unrelated block in an old slot.
            def.partner = def.partner.and_then(|partner| {
                let block = remap(partner.block)?;
                Some(Partner { block, ..partner })
            });
            def.toggles = def.toggles.and_then(remap);
            // An incomplete set would give the remaining looks the wrong meaning.
            def.looks = def
                .looks
                .iter()
                .copied()
                .map(remap)
                .collect::<Option<_>>()
                .unwrap_or_default();
            def.fires_into = def.fires_into.and_then(remap);
            def.worked = def
                .worked
                .iter()
                .filter_map(|&(tool, into)| Some((tool, remap(into)?)))
                .collect();
            def.cut_into = def.cut_into.and_then(remap);
            def.regrows = def.regrows.and_then(|growth| {
                let into = remap(growth.into)?;
                let withers_into = match growth.withers_into {
                    Some(dead) => Some(remap(dead)?),
                    None => None,
                };
                Some(Regrowth {
                    into,
                    withers_into,
                    ..growth
                })
            });
            // Content translates the fruit once it knows the items.
            def.berry = def.berry.take().and_then(|mut berry| {
                berry.green = remap(berry.green)?;
                berry.ripe = remap(berry.ripe)?;
                Some(berry)
            });
            if let Some(BlockSupport::BelowAny(ids)) = &mut def.support {
                // An empty negotiated list allows nothing, unlike absent support.
                *ids = ids.iter().copied().filter_map(remap).collect();
            }
        }
        Ok(registry)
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
