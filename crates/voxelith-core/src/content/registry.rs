use std::collections::HashMap;
use std::path::PathBuf;

use typed_builder::TypedBuilder;

use super::{BlockTint, Colormap, ContentError, RenderLayer};
use crate::BlockId;

#[derive(Debug, Clone, TypedBuilder)]
pub struct BlockDef {
    pub code: String,
    pub solid: bool,
    /// Built-in air has no mesh layer regardless of this default.
    #[builder(default)]
    pub render: RenderLayer,
    #[builder(default)]
    pub fluid: bool,
    /// Absolute paths in Face::ALL order, empty for built-in air.
    pub textures: [PathBuf; 6],
    /// Preserve the original texture colors for air and blocks without tint.
    #[builder(default)]
    pub tint: Option<BlockTint>,
}

#[derive(Debug, Clone)]
pub struct BlockRegistry {
    defs: Vec<BlockDef>,
    ids: HashMap<String, BlockId>,
    // Block ID negotiation must leave local colormap indices intact.
    colormaps: Vec<Colormap>,
}

impl BlockRegistry {
    // Reserve one canonical code for the invisible block at ID zero.
    const AIR: &str = "core:air";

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
                .solid(false)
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
        Ok(Self {
            defs,
            ids,
            colormaps,
        })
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
        // Retain every local map so even a partial block table keeps valid IDs.
        Self::from_ordered(defs, self.colormaps.clone())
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
