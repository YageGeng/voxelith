//! Read the shapes that players can forge out of an ingot.
use std::collections::BTreeMap;

use serde::Deserialize;

use super::{
    ContentError, ItemRegistry, MetalBook,
    def::Remap,
    index::{Book, Entry},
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
    /// How many ingots go into one shape.
    #[serde(default = "SmithingFile::single")]
    ingots: u8,
    /// Whether a helve hammer makes it as well.
    #[serde(default)]
    helve: bool,
}

impl SmithingFile {
    /// Most ingots become a single piece.
    fn one() -> u16 {
        1
    }

    /// Most pieces are made of a single ingot.
    fn single() -> u8 {
        1
    }
}

/// Every shape in pack and file order, which is also the order of the choice.
pub type SmithingBook = Book<Smithing>;

impl Entry for Smithing {
    /// Finds the shapes by the ingot of their metal.
    fn keys(&self) -> impl Iterator<Item = u16> {
        std::iter::once(self.metal.0)
    }

    /// Leave out the shapes whose metal or output the server does not know.
    fn remapped(&self, ids: &Remap<'_>) -> Option<Self> {
        let mut shape = self.clone();
        let Self {
            metal,
            output,
            count: _,
            ingots: _,
            refines: _,
            helve: _,
            goal: _,
        } = &mut shape;
        for item in [metal, output] {
            *item = (ids.item)(*item)?;
        }
        Some(shape)
    }
}

impl PackFile<'_> {
    /// Read the rows of all layers, the first of them at the northern edge of the anvil.
    fn bar(
        &self,
        layers: &[Vec<String>],
        ingots: u8,
    ) -> Result<Bar, ContentError> {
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
                bar.count() <= u32::from(ingots) * Bar::INGOT,
                "layers",
                "the ingots do not have so many voxels",
            ),
            // Otherwise somebody finishes it before the last one has joined.
            (
                bar.count() > (u32::from(ingots) - 1) * Bar::INGOT,
                "ingots",
                "fewer ingots are enough for this shape",
            ),
            // Only a blow finishes a piece, and none would help here.
            (
                bar != Bar::ingots(ingots.into()),
                "layers",
                "new ingots have this shape already",
            ),
        ])?;
        Ok(bar)
    }
}

impl SmithingBook {
    pub(super) const DIRECTORY: &'static str = "smithing";
    /// The voxels of so many ingots still fit into their number.
    const MOST: u8 = 6;

    /// Read every shape once the metals are known.
    pub(super) fn load(
        packs: &[PackLoader],
        items: &ItemRegistry,
        metals: &MetalBook,
    ) -> Result<Self, ContentError> {
        let mut book = Self::default();
        for metal in metals.all().iter().filter(|it| it.bloom.is_some()) {
            book.push(
                Smithing::builder()
                    .metal(metal.ingot)
                    .output(metal.ingot)
                    .count(1)
                    .refines(true)
                    .goal(Bar::WHOLE)
                    .build(),
            );
        }
        for file in PackLoader::files(packs, Self::DIRECTORY)? {
            let raw: SmithingFile = file.read()?;
            let reason = "expected a finished piece for some metal";
            file.check([(!raw.outputs.is_empty(), "outputs", reason)])?;
            file.check([(
                (1..=SmithingBook::MOST).contains(&raw.ingots),
                "ingots",
                "expected 1 to 6 ingots",
            )])?;
            let goal = file.bar(&raw.layers, raw.ingots)?;
            // It drives all of the metal into place, and has nowhere to put any that is left.
            let whole = goal.count() == Bar::INGOT && raw.ingots == 1;
            let reason = "a helve hammer needs exactly the metal of one ingot";
            file.check([(!raw.helve || whole, "helve", reason)])?;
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
                    // It would have more metal than went into it.
                    (
                        metals
                            .of_piece(output)
                            .is_none_or(|it| !it.is_bloom(output)),
                        &*key,
                        "only a furnace makes blooms",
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
                        .ingots(raw.ingots)
                        .helve(raw.helve)
                        .goal(goal)
                        .build(),
                );
            }
        }
        Ok(book)
    }

    /// List the shapes that the ingot of a metal can take.
    pub fn of(&self, metal: ItemId) -> impl Iterator<Item = &Smithing> {
        self.about(metal.0).filter(|shape| !shape.refines)
    }

    /// Find out how a bloom of a metal becomes an ingot.
    pub fn refining(&self, metal: ItemId) -> Option<&Smithing> {
        self.about(metal.0).find(|shape| shape.refines)
    }

    /// Find a shape by its metal and its finished piece.
    pub fn get(&self, metal: ItemId, output: ItemId) -> Option<&Smithing> {
        self.of(metal).find(|shape| shape.output == output)
    }
}
