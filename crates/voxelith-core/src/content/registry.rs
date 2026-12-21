use std::{collections::HashMap, path::PathBuf};

use typed_builder::TypedBuilder;

use super::{
    BlockOverlay, BlockTint, Colormap, ContentError, DropEntry, RenderLayer,
    TextureRef, ToolKind,
};
use crate::{Aabb, BlockId, BlockPos, BlockShape, CellState, Face};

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
    /// Resolved skylight attenuation, independent of collision.
    pub light_opacity: u8,
    // Only placed-block properties survive item registration.
    #[builder(default)]
    pub light_emission: u8,
    #[builder(default)]
    pub needs_support: bool,
    /// The paired upper half declared by a two-block plant's lower half.
    #[builder(default)]
    pub upper: Option<BlockId>,
    /// The only lower half that can support this upper half.
    #[builder(default)]
    pub lower: Option<BlockId>,
    /// Preserve the upper role when a partial registry omits its lower half.
    #[builder(default, setter(skip))]
    pub(super) is_upper: bool,
    /// Store a chest of items and open it on a right click.
    #[builder(default)]
    pub container: bool,
    #[builder(default)]
    pub no_item: bool,
    /// A sprite override affects the item only, leaving the placed shape intact.
    #[builder(default)]
    pub item_texture: Option<PathBuf>,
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
    /// Preserve the original texture colors for air and blocks without tint.
    #[builder(default)]
    pub tint: Option<BlockTint>,
}

impl BlockDef {
    /// Snow can bury supported single plants and lower halves, never upper halves.
    pub fn buriable(&self) -> bool {
        // Partner availability can change during registry negotiation.
        self.shape.is_cross() && self.needs_support && !self.is_upper
    }

    /// Placement and passive attachment checks require the same complete solid top.
    pub fn supports(&self) -> bool {
        self.solid
            && !self.fluid
            && self.shape.covered_faces() & (1 << Face::Up as u8) != 0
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
                return Err(ContentError::DuplicateCode(def.code.clone()));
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

    /// Keep an upper half attached to its own lower half even when snow buries it.
    pub fn supports_above(&self, below: CellState, above: BlockId) -> bool {
        match self.def(above) {
            // An upper half with no negotiated partner has no valid support.
            Some(def) if def.is_upper => def.lower.is_some_and(|lower| {
                below.block == lower || below.buried == Some(lower)
            }),
            _ => self.def(below.block).is_some_and(BlockDef::supports),
        }
    }

    /// Append only solid geometry so callers can reuse their scratch buffer.
    pub fn collision_boxes(
        &self,
        id: BlockId,
        pos: BlockPos,
        out: &mut Vec<Aabb>,
    ) {
        if let Some(def) = self.def(id).filter(|def| def.solid) {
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
        // Keep local colormap indices, but translate both plant links to wire IDs.
        let mut registry = Self::from_ordered(defs, self.colormaps.clone())?;
        let remap = |id| registry.ids.get(&self.def(id)?.code).copied();
        for def in &mut registry.defs {
            // Partial registries must never point at an unrelated block in an old slot.
            def.upper = def.upper.and_then(remap);
            def.lower = def.lower.and_then(remap);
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
