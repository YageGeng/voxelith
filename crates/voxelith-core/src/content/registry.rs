use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use glam::Vec3Swizzles;
use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    BlockModel, BlockTint, Colormap, ColormapId, ContentError, DropEntry,
    ItemGrip, Particles, TextureRef, ToolKind,
};
use crate::{
    Aabb, BlockId, BlockPos, BlockShape, CHUNK_SIZE, CellState, ChunkCells,
    ChunkPos, Face, LocalIndex, SplitMix64, Work,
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

/// How the stub of a cut plant turns into the plant again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Regrowth {
    pub into: BlockId,
    /// The shortest and the longest time that it takes.
    pub days: [f32; 2],
}

impl Regrowth {
    /// Settle the time of one stub by where and when it was cut, in world hours.
    ///
    /// Neighbours that were cut together therefore come back one after another.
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
    /// The paired upper half declared by a two-block plant's lower half.
    #[builder(default)]
    pub upper: Option<BlockId>,
    /// The only lower half that can support this upper half.
    #[builder(default)]
    pub lower: Option<BlockId>,
    /// The stub that stays when a player breaks either half of this plant.
    #[builder(default)]
    pub cut_into: Option<BlockId>,
    /// What this stub becomes after a few days with room above it.
    #[builder(default)]
    pub regrows: Option<Regrowth>,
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

    /// Resolve the same harvest target in the crosshair and the server's seasonal simulation.
    pub const RIPE_BUSH: &str = "base:berry-bush-blueberry-ripe";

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
                    self.def(cells.get(LocalIndex::new(x, height, z)))
                        .is_none_or(|def| def.solid || def.light_opacity != 0)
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
            def.upper = def.upper.and_then(remap);
            def.lower = def.lower.and_then(remap);
            def.fires_into = def.fires_into.and_then(remap);
            def.cut_into = def.cut_into.and_then(remap);
            def.regrows = def.regrows.and_then(|growth| {
                let into = remap(growth.into)?;
                Some(Regrowth { into, ..growth })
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
