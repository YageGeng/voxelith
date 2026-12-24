//! Read the shapes that players can strike out of a blank.
use std::path::Path;

use serde::Deserialize;

use super::{
    BlockRegistry, ContentError, ItemDef, ItemRegistry, PackLoader, TagId,
};
use crate::{BlockId, ItemId, Pattern, VoxelLayer};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PatternFile {
    blank: String,
    pattern: Vec<String>,
    output: String,
}

impl PatternFile {
    /// Read the rows into the middle of a layer, the first one at the northern edge.
    fn kept(&self, file: &Path) -> Result<VoxelLayer, ContentError> {
        let [west, _, north] = Pattern::PLATE.min;
        let size = usize::from(Pattern::PLATE.max[0] - west);
        if self.pattern.len() != size {
            return Err(ContentError::invalid(
                file,
                "pattern",
                format!("expected {size} rows"),
            ));
        }
        for (index, row) in self.pattern.iter().enumerate() {
            if row.len() != size || !row.bytes().all(|b| b"#.".contains(&b)) {
                return Err(ContentError::invalid(
                    file,
                    format!("pattern[{index}]"),
                    format!(
                        "expected {size} characters, # to keep and . to strike off"
                    ),
                ));
            }
        }
        Ok((north..)
            .zip(&self.pattern)
            .flat_map(|(z, row)| {
                (west..)
                    .zip(row.bytes())
                    .filter(|(_, key)| *key == b'#')
                    .map(move |(x, _)| (x, z))
            })
            .collect())
    }
}

/// Every shape in pack and file order, which is also the order of the choice.
#[derive(Debug, Clone)]
pub struct PatternBook {
    patterns: Vec<Pattern>,
    // Tags keep their local IDs through every negotiation.
    hammer: Option<TagId>,
}

impl PatternBook {
    /// The tag of everything that can strike a blank.
    const HAMMER: &str = "hammerstone";

    /// Resolve each file after its blank and its output have IDs.
    pub(super) fn load(
        packs: &[PackLoader],
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<Self, ContentError> {
        let mut patterns: Vec<Pattern> = Vec::new();
        for pack in packs {
            for file in pack.json_files("knapping", true)? {
                let raw: PatternFile = PackLoader::read_json(&file)?;
                let code = PackLoader::qualified(&pack.id, &raw.blank);
                let blank = blocks
                    .id(&code)
                    .filter(|&id| blocks.is_blank(id))
                    .ok_or_else(|| {
                        ContentError::invalid(
                            &file,
                            "blank",
                            format!("{code} is not a block with knapping"),
                        )
                    })?;
                let output =
                    items.resolve(&file, "output", &pack.id, &raw.output)?;
                let pattern = Pattern::new(blank, output, raw.kept(&file)?)
                    .map_err(|reason| {
                        ContentError::invalid(&file, "pattern", reason)
                    })?;
                // The output names the pattern in messages and saves.
                if patterns
                    .iter()
                    .any(|p| (p.blank, p.output) == (blank, output))
                {
                    return Err(ContentError::invalid(
                        &file,
                        "output",
                        "the blank already has a pattern for this item",
                    ));
                }
                patterns.push(pattern);
            }
        }
        Ok(Self {
            patterns,
            hammer: items.tag(Self::HAMMER),
        })
    }

    /// Leave out local patterns whose blank or output the server does not know.
    pub(super) fn remapped(
        &self,
        block: impl Fn(BlockId) -> Option<BlockId>,
        item: impl Fn(ItemId) -> Option<ItemId>,
    ) -> Self {
        let patterns = self
            .patterns
            .iter()
            .filter_map(|&(mut pattern)| {
                pattern.blank = block(pattern.blank)?;
                pattern.output = item(pattern.output)?;
                Some(pattern)
            })
            .collect();
        Self {
            patterns,
            hammer: self.hammer,
        }
    }

    /// List the shapes that a kind of blank can take.
    pub fn of(&self, blank: BlockId) -> impl Iterator<Item = &Pattern> {
        self.patterns.iter().filter(move |p| p.blank == blank)
    }

    /// Find the shape of a blank by its finished piece.
    pub fn get(&self, blank: BlockId, output: ItemId) -> Option<&Pattern> {
        self.of(blank).find(|pattern| pattern.output == output)
    }

    /// Check whether a player can strike a blank with this item.
    pub fn is_hammer(&self, item: &ItemDef) -> bool {
        self.hammer.is_some_and(|tag| item.tags.contains(&tag))
    }
}
