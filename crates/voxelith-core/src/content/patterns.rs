//! Read the shapes that players can strike out of stone or build up from clay.
use std::{num::NonZeroU8, sync::Arc};

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    BlockRegistry, ContentError, ItemDef, ItemRegistry, TagId,
    def::Remap,
    pack::{PackFile, PackLoader},
};
use crate::{BlockId, ItemId, Pattern, VoxelLayer, Work};

/// A shape to strike out of a stone plate.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoneFile {
    blank: String,
    pattern: Vec<String>,
    output: String,
}

/// A shape to build up from clay, with its lowest layer first.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClayFile {
    blank: String,
    layers: Vec<LayerFile>,
    output: String,
}

/// One layer, or several equal ones on top of each other.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LayerFile {
    rows: Vec<String>,
    repeat: Option<NonZeroU8>,
}

impl PackFile<'_> {
    /// Read a square picture into the middle of a layer, the first row at the northern edge.
    fn picture(
        &self,
        key: &str,
        rows: &[String],
    ) -> Result<VoxelLayer, ContentError> {
        let size = rows.len();
        for (index, row) in rows.iter().enumerate() {
            if row.len() != size || !row.bytes().all(|b| b"#.".contains(&b)) {
                return Err(self.invalid(
                    format!("{key}[{index}]"),
                    format!(
                        "expected {size} characters, # for a voxel and . for none"
                    ),
                ));
            }
        }
        // Both kinds of files allow no more rows than a cell has.
        let edge = (VoxelLayer::SIZE - size as u8) / 2;
        Ok((edge..)
            .zip(rows)
            .flat_map(|(z, row)| {
                (edge..)
                    .zip(row.bytes())
                    .filter(|(_, key)| *key == b'#')
                    .map(move |(x, _)| (x, z))
            })
            .collect())
    }
}

/// What a file says about a shape, until its blank and its output have IDs.
#[derive(TypedBuilder)]
pub(super) struct PatternLinks<'a> {
    file: PackFile<'a>,
    work: Work,
    blank: String,
    output: String,
    layers: Arc<[VoxelLayer]>,
}

impl<'a> PatternLinks<'a> {
    pub(super) const CLAY: &'static str = "clayforming";
    pub(super) const STONE: &'static str = "knapping";

    /// Read the shapes before the blocks, some of which take their form from them.
    pub(super) fn load(
        packs: &'a [PackLoader],
    ) -> Result<Vec<Self>, ContentError> {
        let mut links = Vec::new();
        for file in PackLoader::files(packs, Self::STONE)? {
            links.push(Self::stone(file)?);
        }
        for file in PackLoader::files(packs, Self::CLAY)? {
            links.push(Self::clay(file)?);
        }
        Ok(links)
    }

    /// Find the form of a clay pattern in the pack of a block that has the same one.
    pub(super) fn form(
        links: &[Self],
        file: &PackFile<'_>,
        name: &str,
    ) -> Result<Arc<[VoxelLayer]>, ContentError> {
        let path = file.asset(Self::CLAY, name, "json");
        links
            .iter()
            .find(|link| path.as_ref() == Some(&link.file.path))
            .map(|link| Arc::clone(&link.layers))
            .ok_or_else(|| {
                file.invalid("shape.pattern", format!("missing pattern {name}"))
            })
    }

    /// Read one shape of the size of the plate.
    fn stone(file: PackFile<'a>) -> Result<Self, ContentError> {
        let raw: StoneFile = file.read()?;
        let size = usize::from(Pattern::PLATE.max[0] - Pattern::PLATE.min[0]);
        if raw.pattern.len() != size {
            return Err(
                file.invalid("pattern", format!("expected {size} rows"))
            );
        }
        let kept = file.picture("pattern", &raw.pattern)?;
        Work::Knapping
            .check(kept, None)
            .map_err(|reason| file.invalid("pattern", reason))?;
        Ok(Self::builder()
            .file(file)
            .work(Work::Knapping)
            .blank(raw.blank)
            .output(raw.output)
            .layers([kept].into())
            .build())
    }

    /// Read all layers of one shape, each on top of the last.
    fn clay(file: PackFile<'a>) -> Result<Self, ContentError> {
        let raw: ClayFile = file.read()?;
        let mut layers = Vec::new();
        for (index, LayerFile { rows, repeat }) in raw.layers.iter().enumerate()
        {
            let key = format!("layers[{index}].rows");
            // Only an even picture has its middle in the middle of the cell.
            let size = 2..=usize::from(VoxelLayer::SIZE);
            if !size.contains(&rows.len()) || !rows.len().is_multiple_of(2) {
                return Err(file
                    .invalid(key, "expected an even number of 2 to 16 rows"));
            }
            let layer = file.picture(&key, rows)?;
            Work::Clay
                .check(layer, layers.last().copied())
                .map_err(|reason| file.invalid(key, reason))?;
            let count = repeat.map_or(1, NonZeroU8::get);
            layers.extend(std::iter::repeat_n(layer, count.into()));
        }
        if !(1..=usize::from(VoxelLayer::SIZE)).contains(&layers.len()) {
            let count = layers.len();
            return Err(file.invalid(
                "layers",
                format!("expected 1 to 16 layers, got {count}"),
            ));
        }
        Ok(Self::builder()
            .file(file)
            .work(Work::Clay)
            .blank(raw.blank)
            .output(raw.output)
            .layers(layers.into())
            .build())
    }
}

/// Every shape in pack and file order, which is also the order of the choice.
#[derive(Debug, Clone)]
pub struct PatternBook {
    patterns: Vec<Pattern>,
    // Tags keep their local IDs through every negotiation.
    hammer: Option<TagId>,
    clay: Option<TagId>,
}

impl PatternBook {
    /// The tag of everything that can strike a stone blank.
    const HAMMER: &str = "hammerstone";
    /// The tag of everything that can be pressed onto a lump of clay.
    const CLAY: &str = "clay";

    /// Resolve each file after its blank and its output have IDs.
    pub(super) fn link(
        links: Vec<PatternLinks<'_>>,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<Self, ContentError> {
        let mut book = Self {
            patterns: Vec::new(),
            hammer: items.tag(Self::HAMMER),
            clay: items.tag(Self::CLAY),
        };
        for link in links {
            let PatternLinks { file, work, .. } = link;
            let blank = file.block("blank", &link.blank, blocks)?;
            if blocks.work(blank) != Some(work) {
                let reason = match work {
                    Work::Knapping => "expected a block with work knapping",
                    Work::Clay => "expected a block with work clay",
                };
                return Err(file.invalid("blank", reason));
            }
            let output = file.product("output", &link.output, items)?;
            // The output names the pattern in messages and saves.
            if book.get(blank, output).is_some() {
                return Err(file.invalid(
                    "output",
                    "the blank already has a pattern for this item",
                ));
            }
            book.patterns.push(
                Pattern::builder()
                    .blank(blank)
                    .output(output)
                    .work(work)
                    .layers(link.layers)
                    .build(),
            );
        }
        Ok(book)
    }

    /// Leave out local patterns whose blank or output the server does not know.
    pub(super) fn remapped(&self, ids: &Remap<'_>) -> Self {
        let patterns = self.patterns.iter().filter_map(|pattern| {
            let mut pattern = pattern.clone();
            let Pattern {
                blank,
                output,
                work: _,
                layers: _,
            } = &mut pattern;
            *blank = (ids.block)(*blank)?;
            *output = (ids.item)(*output)?;
            Some(pattern)
        });
        Self {
            patterns: patterns.collect(),
            // Tags keep their local IDs in every registry.
            ..*self
        }
    }

    /// List every shape.
    pub(super) fn all(&self) -> impl Iterator<Item = &Pattern> {
        self.patterns.iter()
    }

    /// List the shapes that a kind of blank can take.
    pub fn of(&self, blank: BlockId) -> impl Iterator<Item = &Pattern> {
        self.patterns.iter().filter(move |p| p.blank == blank)
    }

    /// Find the shape of a blank by its finished piece.
    pub fn get(&self, blank: BlockId, output: ItemId) -> Option<&Pattern> {
        self.of(blank).find(|pattern| pattern.output == output)
    }

    /// Check whether a player can do this work with an item.
    pub fn is_tool(&self, item: &ItemDef, work: Work) -> bool {
        let tag = match work {
            Work::Knapping => self.hammer,
            Work::Clay => self.clay,
        };
        tag.is_some_and(|tag| item.tags.contains(&tag))
    }
}
