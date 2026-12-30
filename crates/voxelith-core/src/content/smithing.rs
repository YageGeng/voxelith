//! Read the shapes that players can forge out of an ingot.
use std::collections::BTreeMap;

use serde::Deserialize;

use super::{
    ContentError, ItemRegistry, MetalBook,
    def::Remap,
    index::Index,
    pack::{PackFile, PackLoader},
};
use crate::{Bar, ItemId, Smithing, VoxelLayer};

/// One shape for the ingots of some metals, with its lowest layer first.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SmithingFile {
    layers: Vec<Vec<String>>,
    /// The finished piece of each metal, by the code of the ingot.
    outputs: BTreeMap<String, String>,
    #[serde(default = "SmithingFile::one")]
    count: u16,
}

impl SmithingFile {
    /// Most ingots become a single piece.
    fn one() -> u16 {
        1
    }
}

/// Every shape in pack and file order, which is also the order of the choice.
#[derive(Debug, Clone, Default)]
pub struct SmithingBook {
    shapes: Vec<Smithing>,
    /// Finds the shapes by the ingot of their metal.
    index: Index,
}

impl PackFile<'_> {
    /// Read the rows of all layers, the first of them at the northern edge of the anvil.
    fn bar(&self, layers: &[Vec<String>]) -> Result<Bar, ContentError> {
        let mut voxels = [[0; Bar::ROWS]; Bar::HEIGHT];
        let high = format!("expected 1 to {} layers", Bar::HEIGHT);
        let low = (1..=Bar::HEIGHT).contains(&layers.len());
        self.check([(low, "layers", high)])?;
        for (index, (rows, layer)) in layers.iter().zip(&mut voxels).enumerate()
        {
            let key = format!("layers[{index}]");
            let width = usize::from(VoxelLayer::SIZE);
            let shaped = rows.len() == Bar::ROWS
                && rows.iter().all(|row| {
                    row.len() == width
                        && row.bytes().all(|b| b"#.".contains(&b))
                });
            let reason = format!(
                "expected {} rows of {width} characters, # for a voxel and . for none",
                Bar::ROWS
            );
            self.check([(shaped, key, reason)])?;
            for (row, bits) in rows.iter().zip(layer) {
                let voxels = (0..).zip(row.bytes());
                *bits = voxels
                    .filter(|(_, key)| *key == b'#')
                    .fold(0, |bits, (x, _)| bits | 1 << x);
            }
        }
        let Some(bar) = Bar::stacked(voxels) else {
            let reason = "every voxel must lie on one of the layer below";
            return Err(self.invalid("layers", reason));
        };
        let [ground, ..] = bar.layers();
        let first = ground.voxels().take(1).collect();
        self.check([
            (
                !ground.is_empty(),
                "layers",
                "expected voxels in every layer",
            ),
            (
                ground.attached(&first) == ground,
                "layers",
                "the voxels on the anvil must share edges with each other",
            ),
            (
                bar.count() <= Bar::INGOT,
                "layers",
                "one ingot does not have so many voxels",
            ),
            // Only a blow finishes a piece, and none would help here.
            (
                bar != Bar::WHOLE,
                "layers",
                "a new ingot has this shape already",
            ),
        ])?;
        Ok(bar)
    }
}

impl SmithingBook {
    pub(super) const DIRECTORY: &'static str = "smithing";

    /// Read every shape once the metals are known.
    pub(super) fn load(
        packs: &[PackLoader],
        items: &ItemRegistry,
        metals: &MetalBook,
    ) -> Result<Self, ContentError> {
        let mut book = Self::default();
        for file in PackLoader::files(packs, Self::DIRECTORY)? {
            let raw: SmithingFile = file.read()?;
            let reason = "expected a finished piece for some metal";
            file.check([(!raw.outputs.is_empty(), "outputs", reason)])?;
            let goal = file.bar(&raw.layers)?;
            for (metal, output) in &raw.outputs {
                let key = format!("outputs.{metal}");
                let metal = file.item(key.clone(), metal, items)?;
                let output = file.product(&key, output, items)?;
                let limit = items.def(output).map_or(0, |def| def.max_stack);
                file.check([
                    (
                        metals.get(metal).is_some_and(|it| it.billet.is_some()),
                        &*key,
                        "expected the ingot of a metal that a hammer moves",
                    ),
                    // The output names the shape in messages and saves.
                    (
                        book.get(metal, output).is_none(),
                        &*key,
                        "the metal already has a shape for this item",
                    ),
                    (
                        (1..=limit).contains(&raw.count),
                        "count",
                        "expected at least one piece, and no more than a stack",
                    ),
                ])?;
                book.push(
                    Smithing::builder()
                        .metal(metal)
                        .output(output)
                        .count(raw.count)
                        .goal(goal)
                        .build(),
                );
            }
        }
        Ok(book)
    }

    /// Leave out the shapes whose metal or output the server does not know.
    pub(super) fn remapped(&self, ids: &Remap<'_>) -> Self {
        let mut book = Self::default();
        let known = self.shapes.iter().filter_map(|shape| {
            let mut shape = shape.clone();
            let Smithing {
                metal,
                output,
                count: _,
                goal: _,
            } = &mut shape;
            for item in [metal, output] {
                *item = (ids.item)(*item)?;
            }
            Some(shape)
        });
        known.for_each(|shape| book.push(shape));
        book
    }

    /// Add a shape to those of its metal.
    fn push(&mut self, shape: Smithing) {
        self.index.add(shape.metal.0, self.shapes.len());
        self.shapes.push(shape);
    }

    /// List every shape.
    pub fn all(&self) -> &[Smithing] {
        &self.shapes
    }

    /// List the shapes that the ingot of a metal can take.
    pub fn of(&self, metal: ItemId) -> impl Iterator<Item = &Smithing> {
        let places = self.index.places(metal.0).iter();
        places.filter_map(|&place| self.shapes.get(place))
    }

    /// Find a shape by its metal and its finished piece.
    pub fn get(&self, metal: ItemId, output: ItemId) -> Option<&Smithing> {
        self.of(metal).find(|shape| shape.output == output)
    }
}
